//! The Dive panel window (egui). One process per panel: JSON lines in on
//! stdin (what the agent does), JSON lines out on stdout (what the user
//! does). See [`super`] for the protocol.

use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Pos2, Rect, RichText,
    Sense, Shadow, Stroke, Vec2, ViewportCommand,
};
use serde_json::{Value, json};

/// The card. The window is the card plus [`EDGE`] on each side, for the
/// shadow, and as tall as what it shows.
const CARD_W: f32 = 324.0;
const EDGE: f32 = 12.0;
const WIDTH: f32 = CARD_W + 2.0 * EDGE;
/// Inside the card, all round.
const PAD: f32 = 12.0;
const HEAD: f32 = 36.0;
const ROUND: f32 = 18.0;
/// Off Windows the panel starts at the top right: the agent can't move it
/// off what it wants to click there (see `make_way` in the desktop tool).
#[cfg(not(windows))]
const GAP: f32 = 4.0;
#[cfg(not(windows))]
const TOP: f32 = 36.0;
/// Steps shown before older ones fold into "+N earlier".
const STEPS: usize = 3;

// Colours: a dark glass card, one accent per state.
const BG: Color32 = Color32::from_rgba_premultiplied(20, 20, 26, 250);
const FIELD: Color32 = Color32::from_rgba_premultiplied(13, 13, 14, 14);
const LINE: Color32 = Color32::from_rgba_premultiplied(24, 24, 26, 26);
const TEXT: Color32 = Color32::from_rgb(240, 240, 246);
const SOFT: Color32 = Color32::from_rgb(196, 196, 210);
const DIM: Color32 = Color32::from_rgb(138, 138, 156);
const RED: Color32 = Color32::from_rgb(244, 82, 82);
const GREEN: Color32 = Color32::from_rgb(74, 222, 160);
const AMBER: Color32 = Color32::from_rgb(251, 191, 36);

/// Semibold, when the system has it (see [`fonts`]).
fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

fn plain(size: f32) -> FontId {
    FontId::proportional(size)
}

fn accent(state: &str) -> (Color32, Color32) {
    match state {
        "listening" => (
            Color32::from_rgb(45, 212, 191),
            Color32::from_rgb(34, 197, 94),
        ),
        "thinking" => (
            Color32::from_rgb(129, 140, 248),
            Color32::from_rgb(192, 132, 252),
        ),
        "acting" => (
            Color32::from_rgb(168, 85, 247),
            Color32::from_rgb(236, 72, 153),
        ),
        "speaking" => (
            Color32::from_rgb(251, 146, 60),
            Color32::from_rgb(244, 114, 182),
        ),
        "approval" => (
            Color32::from_rgb(251, 191, 36),
            Color32::from_rgb(249, 115, 22),
        ),
        "error" => (RED, Color32::from_rgb(190, 24, 93)),
        "done" => (
            Color32::from_rgb(52, 211, 153),
            Color32::from_rgb(56, 189, 248),
        ),
        _ => (
            Color32::from_rgb(99, 102, 241),
            Color32::from_rgb(56, 189, 248),
        ),
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn rgb(c: Color32) -> [f32; 3] {
    [c.r(), c.g(), c.b()].map(f32::from)
}

fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// 0 to 1, fast then slow.
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// `v` a step closer to `to`; whether it's still on its way.
fn glide(v: &mut f32, to: f32, k: f32, close: f32) -> bool {
    if (to - *v).abs() <= close {
        *v = to;
        return false;
    }
    *v += (to - *v) * k;
    true
}

/// What the drawing needs to know about this moment.
struct Look {
    t: f32,
    a1: Color32,
    a2: Color32,
    /// Seconds since the state last changed.
    since: f32,
}

/// A permission prompt, answered with the panel's buttons.
struct Ask {
    id: String,
    what: String,
    detail: String,
    always: String,
    at: Instant,
}

/// The buttons wake up this long after they appear, so a click meant for
/// what was there before can't answer.
const WAKE: Duration = Duration::from_millis(500);

/// A row, when it came and when its step finished.
struct Line {
    row: Row,
    born: Instant,
    done: Option<Instant>,
}

impl Line {
    fn new(row: Row) -> Self {
        Self {
            row,
            born: Instant::now(),
            done: None,
        }
    }
}

enum Row {
    Step {
        id: String,
        text: String,
        ok: Option<bool>,
        result: String,
    },
    You(String),
    Steer(String),
}

#[derive(Default)]
struct Model {
    state: String,
    status: String,
    task: String,
    rows: Vec<Line>,
    reply: String,
    reply_at: Option<Instant>,
    mic: bool,
    speak: bool,
    /// How loud the user is speaking right now (0–1).
    level: f32,
    closing: bool,
    ask: Option<Ask>,
    started: Option<Instant>,
    /// How long the task took, once it's over.
    took: Option<Duration>,
    /// Tasks to do again: saved ones by name, and what was asked before.
    saved: Vec<String>,
    recent: Vec<String>,
    /// The task just done can be saved.
    savable: bool,
    /// The name it was saved under.
    kept: String,
}

impl Model {
    fn apply(&mut self, v: &Value) {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        match v["t"].as_str().unwrap_or("") {
            "state" => {
                let new = s("state");
                if self.ask.is_some() {
                    // Other work goes on meanwhile; the question stays until
                    // it's answered or the run is over.
                    if !matches!(new.as_str(), "idle" | "done" | "error") {
                        return;
                    }
                    self.ask = None;
                }
                self.state = new;
                self.status = s("text");
                if matches!(self.state.as_str(), "done" | "error" | "idle" | "speaking")
                    && self.took.is_none()
                {
                    self.took = self.started.map(|t| t.elapsed());
                }
            }
            "ask" => {
                let id = s("id");
                if id.is_empty() {
                    self.answered();
                } else {
                    self.state = "approval".into();
                    self.ask = Some(Ask {
                        id,
                        what: s("what"),
                        detail: s("detail"),
                        always: s("always"),
                        at: Instant::now(),
                    });
                }
            }
            "task" => {
                self.ask = None;
                self.task = s("text");
                self.savable = false;
                self.kept.clear();
                self.reply.clear();
                self.rows.clear();
                self.started = Some(Instant::now());
                self.took = None;
            }
            "step" => {
                self.rows.push(Line::new(Row::Step {
                    id: s("id"),
                    text: s("text"),
                    ok: None,
                    result: String::new(),
                }));
                if self.rows.len() > 200 {
                    self.rows.remove(0);
                }
            }
            "done" => {
                let id = s("id");
                let title = self.running();
                let last = self.rows.len().saturating_sub(1);
                for (n, l) in self.rows.iter_mut().enumerate().rev() {
                    if let Row::Step {
                        id: i, ok, result, ..
                    } = &mut l.row
                        && *i == id
                    {
                        *ok = Some(v["ok"].as_bool().unwrap_or(true));
                        *result = s("text");
                        l.done = Some(Instant::now());
                        if title && n == last {
                            // It was the headline; it joins the list now.
                            l.born = Instant::now();
                        }
                        break;
                    }
                }
            }
            "you" => self.rows.push(Line::new(Row::You(s("text")))),
            "steer" => {
                self.reply.clear();
                self.rows.push(Line::new(Row::Steer(s("text"))));
            }
            "reply" => {
                if self.reply.is_empty() {
                    self.reply_at = Some(Instant::now());
                }
                self.reply = s("text");
            }
            "mic" => self.mic = v["on"].as_bool().unwrap_or(false),
            "speak" => self.speak = v["on"].as_bool().unwrap_or(false),
            "level" => self.level = v["v"].as_f64().unwrap_or(0.0) as f32,
            "close" => self.closing = true,
            "tasks" => {
                let list = |k: &str| {
                    let all = v[k].as_array().map(Vec::as_slice).unwrap_or_default();
                    all.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                };
                self.saved = list("saved");
                self.recent = list("recent");
            }
            "savable" => self.savable = true,
            "saved" => {
                self.savable = false;
                self.kept = s("name");
            }
            _ => {}
        }
    }

    /// The question is gone; the run goes on.
    fn answered(&mut self) {
        if self.ask.take().is_some() {
            self.state = "acting".into();
            self.status.clear();
        }
    }

    fn busy(&self) -> bool {
        matches!(
            self.state.as_str(),
            "thinking" | "acting" | "approval" | "speaking"
        )
    }

    /// The last step is under way: it's the headline, not a row.
    fn running(&self) -> bool {
        self.state == "acting"
            && matches!(
                self.rows.last(),
                Some(Line {
                    row: Row::Step { ok: None, .. },
                    ..
                })
            )
    }

    /// The bold line, and the quiet one under it.
    fn lines(&self) -> (String, String) {
        let last = self.rows.iter().rev().find_map(|l| match &l.row {
            Row::Step { text, ok: None, .. } => Some(text.clone()),
            _ => None,
        });
        let head = match self.state.as_str() {
            _ if self.level > 0.0 => "Hearing you…".into(),
            "acting" => last.unwrap_or_else(|| "Working…".into()),
            "approval" => "Needs your OK".into(),
            "done" => "Done".into(),
            "error" => "Something went wrong".into(),
            "speaking" => "Speaking…".into(),
            "thinking" if self.status == "Writing" => "Writing…".into(),
            "thinking" => "Thinking…".into(),
            _ if self.mic || self.state == "listening" => "Listening…".into(),
            _ if !self.status.is_empty() => self.status.clone(),
            _ => "Ready to dive".into(),
        };
        let sub = match self.state.as_str() {
            "approval" if self.ask.is_none() => "Answer in the terminal".into(),
            "approval" if self.task.is_empty() => String::new(),
            _ if !self.task.is_empty() => self.task.clone(),
            _ if self.mic => "Say what to do, any time".into(),
            _ => "Type a task, or press the mic".into(),
        };
        (head, sub)
    }

    fn steps(&self) -> usize {
        self.rows
            .iter()
            .filter(|l| matches!(l.row, Row::Step { .. }))
            .count()
    }

    fn time(&self) -> Option<String> {
        let d = self.took.or_else(|| self.started.map(|t| t.elapsed()))?;
        let s = d.as_secs();
        Some(format!("{}:{:02}", s / 60, s % 60))
    }
}

fn emit(v: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

struct App {
    model: Arc<Mutex<Model>>,
    input: String,
    /// Only the header.
    folded: bool,
    /// All steps, not just the last few.
    all: bool,
    #[cfg(not(windows))]
    placed: bool,
    /// The window height last asked for.
    height: f32,
    /// When it was first drawn, and when it started to fade out.
    born: Option<f32>,
    leave: Option<f32>,
    /// 1 unfolded, 0 folded, and between.
    open: f32,
    /// Height of the steps and reply, following their real one.
    body: f32,
    /// The card, as last drawn.
    card: f32,
    /// The accent colours, blending from state to state.
    tint: [[f32; 3]; 2],
    /// How strongly the lights round the edge show.
    run: f32,
    /// The state and headline shown, since when, and the headline before.
    state: (String, f32),
    head: (String, f32),
    was: String,
    /// When something last happened: a while later the panel holds still.
    last: f32,
    /// The panel's key works: closing the panel only hides it.
    #[cfg_attr(not(windows), allow(dead_code))]
    hot: Arc<AtomicBool>,
    /// The key was pressed.
    called: Arc<AtomicBool>,
    /// The text field takes the keyboard on the next frame.
    want_field: bool,
    /// Frames until it hides, when it starts hidden: the first ones make
    /// the window appear whatever it was told before.
    #[cfg(windows)]
    hide_in: u8,
    /// The question that Y, A and N answer (its id), since when. Only after
    /// the user pressed the panel's key while it was asking: until then keys
    /// belong to the app they're working in.
    answering: Option<(String, Instant)>,
    /// When the panel last had the keyboard, while it should.
    keyed: Instant,
    /// Dragged by hand: its place is kept once it's let go.
    #[cfg(not(windows))]
    moved: bool,
    /// Where on the panel the user holds it while dragging.
    #[cfg(windows)]
    held: Option<(i32, i32)>,
    #[cfg(windows)]
    hwnd: isize,
    typing: bool,
    /// `{"t":"shot","path":…}` (tests): save the next frame as a PNG.
    shot: Arc<Mutex<Option<String>>>,
}

/// Runs the panel until stdin closes or the user closes it.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    let hidden = std::env::args().any(|a| a == "--hidden");
    let model = Arc::new(Mutex::new(Model {
        state: "idle".into(),
        ..Default::default()
    }));
    let (x, y) = placement().unzip();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(dcode_ai_core::desktop::PANEL_TITLE)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_has_shadow(false)
        .with_active(false)
        .with_inner_size([WIDTH, START_H]);
    if let Some((x, y)) = x.zip(y) {
        viewport = viewport.with_position([x, y]);
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let m = Arc::clone(&model);
    let r = eframe::run_native(
        dcode_ai_core::desktop::PANEL_TITLE,
        options,
        Box::new(move |cc| {
            style(&cc.egui_ctx);
            #[cfg(windows)]
            let hwnd = win::setup(cc);
            // Lines from dcode-ai, on their own thread.
            let ctx = cc.egui_ctx.clone();
            let mm = Arc::clone(&m);
            let shot: Arc<Mutex<Option<String>>> = Arc::default();
            let shot2 = Arc::clone(&shot);
            let (hot, called): (Arc<AtomicBool>, Arc<AtomicBool>) = Default::default();
            #[cfg(windows)]
            let (hot2, called2) = (Arc::clone(&hot), Arc::clone(&called));
            std::thread::spawn(move || {
                let stdin = std::io::stdin();
                for line in stdin.lock().lines() {
                    let Ok(line) = line else { break };
                    if let Ok(v) = serde_json::from_str::<Value>(&line) {
                        if v["t"] == "shot" {
                            if let Ok(mut s) = shot.lock() {
                                *s = v["path"].as_str().map(str::to_string);
                            }
                        } else if v["t"] == "hotkey" {
                            #[cfg(windows)]
                            {
                                let keys = v["keys"].as_str().unwrap_or("").to_string();
                                let (ctx, called) = (ctx.clone(), Arc::clone(&called2));
                                let press = move || {
                                    win::summon(hwnd);
                                    called.store(true, Ordering::SeqCst);
                                    ctx.request_repaint();
                                };
                                let ok = win::hotkey(&keys, press);
                                hot2.store(ok, Ordering::SeqCst);
                                emit(
                                    json!({"t": "hotkey", "ok": ok || keys.is_empty(), "keys": keys}),
                                );
                            }
                        } else if v["t"] == "show" {
                            #[cfg(windows)]
                            win::show(hwnd);
                        } else if let Ok(mut g) = mm.lock() {
                            g.apply(&v);
                        }
                    }
                    ctx.request_repaint();
                }
                if let Ok(mut g) = mm.lock() {
                    g.closing = true;
                }
                ctx.request_repaint();
                // A hidden window draws no frames, so it can't fade out.
                std::thread::sleep(Duration::from_millis(800));
                std::process::exit(0);
            });
            emit(
                json!({"hello": super::HELLO, "protocol": super::PROTOCOL, "version": env!("CARGO_PKG_VERSION")}),
            );
            Ok(Box::new(App {
                model: m,
                input: String::new(),
                folded: false,
                all: false,
                height: START_H,
                born: None,
                leave: None,
                open: 1.0,
                body: 0.0,
                card: START_H - 2.0 * EDGE,
                tint: [accent("").0, accent("").1].map(rgb),
                run: 0.0,
                state: (String::new(), 0.0),
                head: (String::new(), 0.0),
                was: String::new(),
                last: 0.0,
                #[cfg(windows)]
                held: None,
                hot,
                called,
                want_field: false,
                #[cfg(windows)]
                hide_in: if hidden { 3 } else { 0 },
                answering: None,
                keyed: Instant::now(),
                #[cfg(not(windows))]
                moved: false,
                #[cfg(not(windows))]
                placed: false,
                #[cfg(windows)]
                hwnd,
                typing: false,
                shot: shot2,
            }))
        }),
    );
    r.map_err(|e| {
        let msg = e.to_string();
        emit(json!({"error": msg}));
        msg
    })
}

const START_H: f32 = 130.0;

/// Where the panel opens: the middle of the screen on Windows; elsewhere the
/// top right, where it's moved on its first frame.
fn placement() -> Option<(f32, f32)> {
    #[cfg(windows)]
    return win::middle();
    #[cfg(not(windows))]
    None
}

fn style(ctx: &egui::Context) {
    fonts(ctx);
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = Color32::from_rgb(34, 34, 42);
    v.window_stroke = Stroke::new(1.0, LINE);
    v.extreme_bg_color = Color32::TRANSPARENT;
    v.selection.bg_fill = Color32::from_rgb(79, 82, 200);
    v.text_cursor.stroke = Stroke::new(1.5, TEXT);
    ctx.set_visuals(v);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.spacing.item_spacing = Vec2::new(6.0, 6.0);
        s.spacing.scroll = egui::style::ScrollStyle::thin();
    });
}

/// The system's own interface font, regular and semibold; egui's built-in
/// one where there is none (and for characters it lacks).
fn fonts(ctx: &egui::Context) {
    let pick = |paths: &[&str]| paths.iter().find_map(|p| std::fs::read(p).ok());
    let regular = pick(&[
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ]);
    let semi = pick(&[
        "C:\\Windows\\Fonts\\seguisb.ttf",
        "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
    ]);
    let mut f = egui::FontDefinitions::default();
    let mut family = f
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some(b) = regular {
        f.font_data
            .insert("ui".into(), Arc::new(egui::FontData::from_owned(b)));
        family.insert(0, "ui".into());
        f.families.insert(FontFamily::Proportional, family.clone());
    }
    if let Some(b) = semi {
        f.font_data
            .insert("semi".into(), Arc::new(egui::FontData::from_owned(b)));
        family.insert(0, "semi".into());
    }
    f.families.insert(FontFamily::Name("bold".into()), family);
    ctx.set_fonts(f);
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let model = Arc::clone(&self.model);
        let Ok(mut m) = model.lock() else { return };
        let (t, dt) = ctx.input(|i| (i.time as f32, i.stable_dt.min(0.05)));
        let born = *self.born.get_or_insert(t);
        if m.closing && self.leave.is_none() {
            self.leave = Some(t);
        }
        let leave = self.leave.map_or(0.0, |l| (t - l) / 0.16);
        #[cfg(windows)]
        if leave >= 1.0 && !m.closing && self.hot.load(Ordering::SeqCst) {
            // Out of sight; its key brings it back.
            win::hide(self.hwnd);
            emit(json!({"t": "hidden"}));
            (self.leave, self.born) = (None, None);
            return;
        }
        if leave >= 1.0 {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            emit(json!({"t": "closed"}));
        }
        #[cfg(not(windows))]
        if !self.placed
            && let Some(size) = ctx.input(|i| i.viewport().monitor_size)
        {
            self.placed = true;
            // Where it was left, if that's still on the screen.
            let at = kept_place()
                .map(|(x, y)| Pos2::new(x as f32, y as f32))
                .filter(|p| Rect::from_min_size(Pos2::ZERO, size - Vec2::splat(80.0)).contains(*p))
                .unwrap_or(Pos2::new(size.x - WIDTH - GAP, TOP));
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(at));
        }
        #[cfg(not(windows))]
        if self.moved
            && ctx.input(|i| i.pointer.is_moving() && !i.pointer.any_down())
            && let Some(r) = ctx.input(|i| i.viewport().outer_rect)
        {
            self.moved = false;
            keep_place(r.min.x as i32, r.min.y as i32);
        }
        #[cfg(windows)]
        win::keep(self.hwnd, self.typing || self.answering.is_some());
        self.keyboard(ui, &mut m);
        if let Some(path) = self.shot.lock().ok().and_then(|mut s| s.take()) {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::ScreenshotCallback::new(
                move |img| {
                    let [w, h] = img.resolution();
                    let bytes: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                    let ok = image::RgbaImage::from_raw(w as u32, h as u32, bytes)
                        .is_some_and(|i| i.save(&path).is_ok());
                    emit(json!({"t": "shot", "ok": ok, "path": path}));
                },
            )));
        }
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut enter = ease((t - born) / 0.35);
        let mut anim = enter < 1.0 || self.leave.is_some();
        #[cfg(windows)]
        if self.hide_in > 0 {
            self.hide_in -= 1;
            (enter, anim, self.born) = (0.0, true, None);
            if self.hide_in == 0 {
                win::hide(self.hwnd);
            }
        }

        // The colours blend from one state to the next.
        if self.state.0 != m.state {
            self.state = (m.state.clone(), t);
            self.last = t;
        }
        let k = |speed: f32| 1.0 - (-dt * speed).exp();
        let (w1, w2) = accent(&m.state);
        for (now, want) in self.tint.iter_mut().zip([w1, w2].map(rgb)) {
            for (n, w) in now.iter_mut().zip(want) {
                anim |= glide(n, w, k(8.0), 0.6);
            }
        }
        let [a1, a2] = self
            .tint
            .map(|c| Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8));
        let look = Look {
            t,
            a1,
            a2,
            since: t - self.state.1,
        };
        let working = matches!(m.state.as_str(), "thinking" | "acting");
        // A question unfolds the card.
        let folded = self.folded && m.ask.is_none();
        anim |= glide(&mut self.run, f32::from(working), k(5.0), 0.01);
        anim |= glide(&mut self.open, f32::from(!folded), k(14.0), 0.004);
        if folded {
            self.focus_for_typing(false);
        }

        ui.set_opacity(enter * (1.0 - leave));
        let min = ui.max_rect().min + Vec2::new(EDGE, EDGE + (1.0 - enter) * 9.0);
        let grip = Rect::from_min_size(min, Vec2::new(CARD_W, self.card));
        anim |= self.drag(ui, grip);

        // Painted under the rest once the height is known.
        let back = ui.painter().add(egui::Shape::Noop);
        let at = |y: f32| {
            Rect::from_min_size(
                Pos2::new(min.x + PAD, y),
                Vec2::new(CARD_W - 2.0 * PAD, 2000.0),
            )
        };
        let part = |ui: &mut egui::Ui,
                    name: &str,
                    y: f32,
                    bottom: f32,
                    add: &mut dyn FnMut(&mut egui::Ui)| {
            let r = ui.scope_builder(egui::UiBuilder::new().id_salt(name).max_rect(at(y)), |ui| {
                let clip = Rect::from_min_max(
                    Pos2::new(min.x, f32::NEG_INFINITY),
                    Pos2::new(min.x + CARD_W, bottom),
                );
                ui.set_clip_rect(ui.clip_rect().intersect(clip));
                add(ui);
            });
            r.response.rect.height()
        };
        let mut y = min.y + PAD;
        part(ui, "head", y, y + HEAD + 8.0, &mut |ui| {
            anim |= self.header(ui, &m, &look);
        });
        y += HEAD;
        if self.open > 0.0 {
            let floor = y + self.card; // no lower than the card reaches
            let body = self.body;
            let full = part(
                ui,
                "body",
                y + 6.0,
                (y + 6.0 + body).min(floor),
                &mut |ui| {
                    ui.multiply_opacity(self.open);
                    if m.ask.is_some() {
                        anim |= ask(ui, &mut m, self.answering.is_some());
                        return;
                    }
                    anim |= self.steps(ui, &m, &look);
                    if !m.reply.is_empty() {
                        let age = m.reply_at.map_or(1.0, |r| r.elapsed().as_secs_f32());
                        anim |= age < 0.4;
                        ui.scope(|ui| {
                            ui.multiply_opacity(ease(age / 0.4));
                            reply(ui, &m.reply);
                            keep_task(ui, &mut m);
                        });
                    } else if m.rows.is_empty() && !m.busy() {
                        again(ui, &m);
                    }
                },
            );
            anim |= glide(&mut self.body, full, k(15.0), 0.4);
            let fy = y + 6.0 + self.body + self.body.min(6.0);
            let field = part(ui, "field", fy, f32::INFINITY, &mut |ui| {
                ui.multiply_opacity(self.open);
                self.field(ui, &mut m, &look);
            });
            y += (fy + field - y) * self.open;
        }
        let card = Rect::from_min_max(min, Pos2::new(min.x + CARD_W, y + PAD));
        self.card = card.height();
        self.edge(ui, back, card, &m, &look);

        // The window is a little ahead while the card grows, and fits it
        // exactly once it's still.
        let need = (card.bottom() - ui.max_rect().top() + EDGE).ceil();
        if need > self.height || (!anim && need < self.height) {
            self.height = if anim { need + 60.0 } else { need };
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(WIDTH, self.height)));
        }
        #[cfg(windows)]
        if self.held.is_none() {
            anim |= win::settle(self.hwnd, self.card, ctx.pixels_per_point(), k(12.0));
        }

        // Smooth while something moves; at rest it breathes for a while,
        // then sleeps (messages and the mouse wake it).
        if ctx.input(|i| i.pointer.is_moving()) {
            self.last = t;
        }
        let live = m.busy() || m.mic || m.state == "listening";
        if anim {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(match () {
                _ if live => 25,
                _ if t - self.last < 20.0 => 50,
                _ => 1000,
            }));
        }
    }
}

fn cut_at(mut job: egui::text::LayoutJob, width: f32) -> egui::text::LayoutJob {
    job.wrap = egui::text::TextWrapping {
        max_width: width.max(8.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    job
}

/// Text with a light passing over it.
fn shimmer(p: &egui::Painter, at: Pos2, text: &str, font: FontId, look: &Look, width: f32) {
    let mut job = egui::text::LayoutJob::default();
    let n = text.chars().count() as f32;
    let spot = (look.t * 0.55).fract() * (n + 24.0) - 12.0;
    let base = mix(TEXT, DIM, 0.45);
    let lit = mix(look.a1, Color32::WHITE, 0.75);
    let mut buf = [0u8; 4];
    for (i, c) in text.chars().enumerate() {
        let near = (-((i as f32 - spot) / 4.5).powi(2)).exp();
        job.append(
            c.encode_utf8(&mut buf),
            0.0,
            egui::TextFormat::simple(font.clone(), mix(base, lit, near)),
        );
    }
    let g = p.layout_job(cut_at(job, width));
    p.galley(at, g, TEXT);
}

/// Points round a rounded box, clockwise from its top left, a few apart.
fn outline(r: Rect, round: f32) -> Vec<Pos2> {
    use std::f32::consts::FRAC_PI_2;
    let mut out = Vec::new();
    let i = r.shrink(round);
    let corners = [
        i.left_top(),
        i.right_top(),
        i.right_bottom(),
        i.left_bottom(),
    ];
    for (n, c) in corners.iter().enumerate() {
        for s in 0..=6 {
            let a = FRAC_PI_2 * (n as f32 + 2.0 + s as f32 / 6.0);
            out.push(*c + Vec2::angled(a) * round);
        }
        let from = out[out.len() - 1];
        let to = corners[(n + 1) % 4] + Vec2::angled(FRAC_PI_2 * (n as f32 + 3.0)) * round;
        let steps = ((to - from).length() / 6.0).ceil().max(1.0) as usize;
        for s in 1..steps {
            out.push(from + (to - from) * (s as f32 / steps as f32));
        }
    }
    out
}

/// A soft light at `c`, kept inside the rounded box.
fn ambient(r: Rect, c: Pos2, reach: f32, col: Color32, strength: f32) -> egui::Shape {
    let (rings, around) = (8usize, 56usize);
    let core = r.shrink(ROUND);
    let inside = |p: Pos2| core.distance_to_pos(p) <= ROUND - 1.0;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(c, alpha(col, strength));
    let ends: Vec<f32> = (0..around)
        .map(|j| {
            let d = Vec2::angled(j as f32 / around as f32 * std::f32::consts::TAU);
            let mut far = 0.0;
            while far < reach && inside(c + d * (far + 1.0)) {
                far += 1.0;
            }
            far
        })
        .collect();
    for ring in 1..=rings {
        for (j, end) in ends.iter().enumerate() {
            let d = Vec2::angled(j as f32 / around as f32 * std::f32::consts::TAU);
            let far = (reach * ring as f32 / rings as f32).min(*end);
            let fade = (1.0 - far / reach).powi(2);
            mesh.colored_vertex(c + d * far, alpha(col, strength * fade));
        }
    }
    let at = |ring: usize, j: usize| (1 + (ring - 1) * around + j % around) as u32;
    for j in 0..around {
        mesh.add_triangle(0, at(1, j), at(1, j + 1));
        for ring in 1..rings {
            mesh.add_triangle(at(ring, j), at(ring + 1, j), at(ring + 1, j + 1));
            mesh.add_triangle(at(ring, j), at(ring + 1, j + 1), at(ring, j + 1));
        }
    }
    egui::Shape::mesh(mesh)
}

/// One line of text cut with "…" at `width`; returns its size.
fn text_line(
    p: &egui::Painter,
    at: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Vec2 {
    let job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    let g = p.layout_job(cut_at(job, width));
    let size = g.size();
    p.galley(at, g, color);
    size
}

impl App {
    /// Any empty part of the card moves the window. Buttons and text take
    /// drags themselves, or a press on them would start a move and lose the
    /// click.
    fn drag(&mut self, ui: &mut egui::Ui, card: Rect) -> bool {
        let resp = ui.interact(card, ui.scope_id().with("card"), Sense::click_and_drag());
        let head = |p: Pos2| p.y < card.top() + PAD + HEAD;
        if resp.double_clicked() && resp.interact_pointer_pos().is_some_and(head) {
            self.folded = !self.folded;
        }
        if resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        // Moved by hand on Windows: its own window drag takes the focus.
        #[cfg(windows)]
        {
            if resp.drag_started() {
                // The point that was pressed; the pointer has moved since.
                let scale = ui.ctx().pixels_per_point();
                self.held = ui
                    .input(|i| i.pointer.press_origin())
                    .map(|p| ((p.x * scale) as i32, (p.y * scale) as i32));
            }
            if !resp.dragged() && self.held.take().is_some() {
                win::remember(self.hwnd);
            }
            if let Some(at) = self.held {
                win::carry(self.hwnd, at);
            }
            self.held.is_some()
        }
        #[cfg(not(windows))]
        {
            if resp.drag_started() {
                self.moved = true;
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
            false
        }
    }

    /// The card itself: shadow, glass, a light behind the orb and the edge,
    /// with two lights running round it while the agent works.
    fn edge(
        &self,
        ui: &egui::Ui,
        back: egui::layers::ShapeIdx,
        card: Rect,
        m: &Model,
        look: &Look,
    ) {
        let round = CornerRadius::same(ROUND as u8);
        let beat = (look.t * 2.0).sin() * 0.5 + 0.5;
        let shadow = Shadow {
            offset: [0, 3],
            blur: 12,
            spread: 0,
            color: Color32::from_black_alpha(110),
        };
        let orb = card.min + Vec2::new(PAD + 18.0, PAD + HEAD / 2.0);
        let flash = (1.0 - look.since / 0.7).max(0.0);
        let strength = 0.13 + 0.07 * self.run * beat + 0.14 * flash;
        ui.painter().set(
            back,
            egui::Shape::Vec(vec![
                shadow.as_shape(card, round).into(),
                egui::epaint::RectShape::filled(card, round, BG).into(),
                ambient(card, orb, 150.0, mix(look.a1, look.a2, 0.4), strength),
            ]),
        );
        let p = ui.painter();
        let hot = matches!(m.state.as_str(), "approval" | "error");
        let line = if hot {
            alpha(look.a1, 0.4 + 0.35 * beat)
        } else if m.level > 0.0 {
            alpha(look.a1, 0.3 + 0.5 * m.level)
        } else {
            LINE
        };
        p.rect_stroke(
            card,
            round,
            Stroke::new(1.0, line),
            egui::StrokeKind::Inside,
        );
        if self.run <= 0.0 {
            return;
        }
        let pts = outline(card.shrink(0.5), ROUND - 0.5);
        let whole: f32 = (0..pts.len())
            .map(|i| (pts[(i + 1) % pts.len()] - pts[i]).length())
            .sum();
        let mut s = 0.0;
        for i in 0..pts.len() {
            let ends = [pts[i], pts[(i + 1) % pts.len()]];
            for (n, col) in [look.a1, look.a2].into_iter().enumerate() {
                let front = (look.t * 0.17 + n as f32 * 0.5).fract() * whole;
                let behind = (front - s).rem_euclid(whole);
                let tail = whole * 0.24;
                if behind < tail {
                    let a = (1.0 - behind / tail).powi(2) * self.run;
                    let lit = mix(col, Color32::WHITE, a * 0.45);
                    p.line_segment(ends, Stroke::new(4.0, alpha(col, a * 0.16)));
                    p.line_segment(ends, Stroke::new(1.5, alpha(lit, a)));
                }
            }
            s += (ends[1] - ends[0]).length();
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, m: &Model, look: &Look) -> bool {
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), HEAD), Sense::hover());
        let p = ui.painter().clone();
        let c = Pos2::new(rect.left() + 18.0, rect.center().y);
        // A small jump when the state changes.
        let jump = 1.6 * (look.since * 9.0).sin() * (-look.since * 6.0).exp();
        orb(&p, c, 13.0 + jump, m, look);
        if m.level > 0.0 {
            // Follows your voice.
            let r = 15.0
                + ui.ctx()
                    .animate_value_with_time(ui.scope_id().with("level"), m.level, 0.08)
                    * 6.0;
            p.circle_stroke(c, r, Stroke::new(2.0, Color32::from_rgb(45, 212, 191)));
        }

        // Fold and close, at the right.
        let cy = rect.top() + 10.0;
        let icon = |ui: &mut egui::Ui, x: f32, kind: &str, tip: &str| {
            let r = Rect::from_center_size(Pos2::new(x, cy), Vec2::splat(20.0));
            let resp = ui.interact(r, ui.scope_id().with(kind), Sense::click_and_drag());
            let on = ui
                .ctx()
                .animate_bool_with_time(resp.id, resp.hovered(), 0.12);
            let p = ui.painter();
            let c = r.center();
            p.circle_filled(
                c,
                6.0 + 4.0 * on,
                Color32::from_white_alpha((24.0 * on) as u8),
            );
            let st = Stroke::new(1.4, if resp.hovered() { TEXT } else { DIM });
            let seg = |a: [f32; 2], b: [f32; 2]| {
                p.line_segment([c + Vec2::from(a), c + Vec2::from(b)], st);
            };
            match kind {
                "close" => {
                    seg([-3.5, -3.5], [3.5, 3.5]);
                    seg([3.5, -3.5], [-3.5, 3.5]);
                }
                _ => {
                    // Turns over as the card folds.
                    let d = 1.8 - 3.6 * self.open;
                    seg([-3.8, -d], [0.0, d]);
                    seg([0.0, d], [3.8, -d]);
                }
            }
            resp.on_hover_text(tip).clicked()
        };
        let tip = if self.folded { "Expand" } else { "Fold" };
        let fold = icon(ui, rect.right() - 32.0, "fold", tip);
        let close = icon(ui, rect.right() - 10.0, "close", "Close");
        if fold {
            self.folded = !self.folded;
        }
        if close {
            // It fades out first (see `ui`).
            emit(json!({"t": "closed"}));
            self.leave.get_or_insert(look.t);
        }

        let (head, sub) = m.lines();
        let x = rect.left() + 44.0;
        let color = match m.state.as_str() {
            "approval" => AMBER,
            "error" => RED,
            _ => TEXT,
        };
        let w = rect.right() - 48.0 - x;
        if self.head.0 != head {
            self.was = std::mem::replace(&mut self.head, (head.clone(), look.t)).0;
            self.last = look.t;
        }
        // The new headline rises into place as the old one leaves.
        let age = (look.t - self.head.1) / 0.28;
        let e = ease(age);
        if e < 1.0 && !self.was.is_empty() {
            let mut p = p.clone();
            p.multiply_opacity((1.0 - e * 1.6).max(0.0));
            let at = Pos2::new(x, rect.top() - 7.0 * e);
            text_line(&p, at, &self.was, bold(13.5), color, w);
        }
        let mut hp = p.clone();
        hp.multiply_opacity(e);
        let at = Pos2::new(x, rect.top() + 7.0 * (1.0 - e));
        if matches!(m.state.as_str(), "thinking" | "acting") && m.level <= 0.0 {
            shimmer(&hp, at, &head, bold(13.5), look, w);
        } else {
            text_line(&hp, at, &head, bold(13.5), color, w);
        }
        // Time at the right of the second line.
        let mut w = rect.right() - 4.0 - x;
        if let Some(time) = m.time() {
            let g = p.layout_no_wrap(time, plain(11.0), DIM);
            w -= g.size().x + 8.0;
            p.galley(
                Pos2::new(rect.right() - 4.0 - g.size().x, rect.top() + 19.0),
                g,
                DIM,
            );
        }
        text_line(
            &p,
            Pos2::new(x, rect.top() + 18.5),
            &sub,
            plain(11.5),
            DIM,
            w,
        );
        age < 1.0 || look.since < 0.8
    }

    /// The latest steps, one line each; older ones behind "+N earlier".
    fn steps(&mut self, ui: &mut egui::Ui, m: &Model, look: &Look) -> bool {
        if m.rows.is_empty() {
            self.all = false;
            return false;
        }
        // Finished: the reply matters, the steps fold into their count.
        let over = !m.reply.is_empty();
        let keep = if over { 0 } else { STEPS };
        // The running step is the title already.
        let shown = &m.rows[..m.rows.len() - usize::from(m.running())];
        let hidden = shown.len().saturating_sub(keep);
        if hidden > 0 {
            let n = m.steps();
            let label = match (self.all, over) {
                (true, _) => "Hide steps".to_string(),
                (_, true) => format!("{n} step{}", if n == 1 { "" } else { "s" }),
                _ => format!("+{hidden} earlier"),
            };
            let (r, resp) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 16.0),
                Sense::click_and_drag(),
            );
            let col = if resp.hovered() { TEXT } else { DIM };
            let p = ui.painter();
            let c = Pos2::new(r.left() + 18.0, r.center().y);
            let st = Stroke::new(1.3, col);
            let (a, b, d) = if self.all {
                ([-3.5, -1.8], [0.0, 1.8], [3.5, -1.8])
            } else {
                ([-1.8, -3.5], [1.8, 0.0], [-1.8, 3.5])
            };
            p.line_segment([c + Vec2::from(a), c + Vec2::from(b)], st);
            p.line_segment([c + Vec2::from(b), c + Vec2::from(d)], st);
            let at = Pos2::new(r.left() + 44.0, r.top());
            text_line(p, at, &label, plain(11.5), col, 240.0);
            if resp.clicked() {
                self.all = !self.all;
            }
        }
        let rows = if self.all { shown } else { &shown[hidden..] };
        let Some(newest) = rows.last() else {
            return false;
        };
        // A new row pushes the list up from below.
        let age = newest.born.elapsed().as_secs_f32();
        let push = if hidden > 0 && !self.all {
            (1.0 - ease(age / 0.3)) * 21.0
        } else {
            0.0
        };
        let fresh = rows
            .iter()
            .filter_map(|l| l.done)
            .any(|d| d.elapsed().as_secs_f32() < 0.5);
        egui::ScrollArea::vertical()
            .id_salt("steps")
            .stick_to_bottom(true)
            .max_height(196.0)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for l in rows {
                    row(ui, l, m.busy(), look, push);
                }
            });
        fresh || age < 0.4
    }

    /// The text field, with the buttons in it.
    fn field(&mut self, ui: &mut egui::Ui, m: &mut Model, look: &Look) {
        let t = look.t;
        let busy = m.busy();
        let id = ui.scope_id();
        // Stop grows in when there's something to stop.
        let stop = ease(ui.ctx().animate_bool_with_time(id.with("stop"), busy, 0.2));
        let lit = ui
            .ctx()
            .animate_bool_with_time(id.with("lit"), self.typing, 0.15);
        egui::Frame::new()
            .fill(FIELD)
            .stroke(Stroke::new(
                1.0,
                alpha(mix(look.a1, Color32::WHITE, 0.3), 0.6 * lit),
            ))
            .corner_radius(CornerRadius::same(17))
            .inner_margin(Margin {
                left: 13,
                right: 4,
                top: 4,
                bottom: 4,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.set_height(26.0);
                    let buttons = (2.0 + stop) * 28.0;
                    let edit = egui::TextEdit::singleline(&mut self.input)
                        .hint_text(
                            RichText::new(if busy {
                                "Change what it's doing…"
                            } else {
                                "Ask it to do something…"
                            })
                            .color(DIM),
                        )
                        .desired_width(ui.available_width() - buttons - 4.0)
                        .frame(egui::Frame::NONE)
                        .margin(Margin::ZERO)
                        .text_color(TEXT)
                        .font(plain(12.5));
                    let resp = ui.add(edit);
                    if std::mem::take(&mut self.want_field) {
                        resp.request_focus();
                        self.focus_for_typing(true);
                    }
                    if self.typing && self.lost_keyboard(ui.ctx()) {
                        // The user went back to another app; the text stays.
                        resp.surrender_focus();
                    }
                    if resp.gained_focus() || resp.clicked() {
                        self.focus_for_typing(true);
                    }
                    if resp.lost_focus() {
                        let text = self.input.trim().to_string();
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !text.is_empty() {
                            // It shows once dcode-ai has it.
                            emit(json!({"t": "say", "text": text}));
                            self.input.clear();
                        }
                        self.focus_for_typing(false);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if stop > 0.0 && round_button(ui, "stop", true, t, RED, stop) && busy {
                            emit(json!({"t": "stop"}));
                            m.state = "idle".into();
                            m.status = "Stopping…".into();
                        }
                        if round_button(
                            ui,
                            "speaker",
                            m.speak,
                            t,
                            Color32::from_rgb(251, 146, 60),
                            1.0,
                        ) {
                            m.speak = !m.speak;
                            emit(json!({"t": "speak", "on": m.speak}));
                        }
                        if round_button(ui, "mic", m.mic, t, Color32::from_rgb(45, 212, 191), 1.0) {
                            m.mic = !m.mic;
                            emit(json!({"t": "mic", "on": m.mic}));
                        }
                    });
                });
            });
    }

    /// The panel never takes the keyboard from the app being driven, except
    /// while the user types into it.
    fn focus_for_typing(&mut self, on: bool) {
        if self.typing == on {
            return;
        }
        self.typing = on;
        self.keyed = Instant::now();
        #[cfg(windows)]
        win::set_activatable(self.hwnd, on);
    }

    /// Whether the panel should have the keyboard but another window took it
    /// (it needs a moment to get it in the first place).
    fn lost_keyboard(&mut self, ctx: &egui::Context) -> bool {
        if ctx.input(|i| i.viewport().focused) == Some(true) {
            self.keyed = Instant::now();
        }
        self.keyed.elapsed() > Duration::from_millis(500)
    }

    /// The panel's key was pressed, or keys answer a question.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn keyboard(&mut self, ui: &egui::Ui, m: &mut Model) {
        let ctx = ui.ctx();
        if self.called.swap(false, Ordering::SeqCst) {
            emit(json!({"t": "shown"}));
            self.leave = None;
            self.keyed = Instant::now();
            if let Some(a) = &m.ask {
                if self.typing {
                    self.typing = false;
                    ctx.memory_mut(|mem| mem.stop_text_input());
                }
                self.answering = Some((a.id.clone(), Instant::now()));
            } else if self.typing {
                // Pressed again: talk instead.
                ctx.memory_mut(|mem| mem.stop_text_input());
                self.focus_for_typing(false);
                m.mic = !m.mic;
                emit(json!({"t": "mic", "on": m.mic}));
            } else {
                self.folded = false;
                self.want_field = true;
            }
        }
        let Some((id, since)) = self.answering.clone() else {
            return;
        };
        let open = m.ask.as_ref().filter(|a| a.id == id);
        let answer = match open {
            None => None,
            Some(a) if since.elapsed() < WAKE || a.at.elapsed() < WAKE => return,
            Some(_) => ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if modifiers.is_none() || modifiers.shift_only() => match key {
                        egui::Key::Y => Some("yes"),
                        egui::Key::A => Some("always"),
                        egui::Key::N | egui::Key::Escape => Some("no"),
                        _ => None,
                    },
                    _ => None,
                })
            }),
        };
        if let Some(v) = answer {
            emit(json!({"t": "answer", "id": id, "v": v}));
            m.answered();
        }
        if answer.is_some() || open_gone(m, &id) || self.lost_keyboard(ctx) {
            self.answering = None;
            #[cfg(windows)]
            win::give_back(self.hwnd);
        }
    }
}

fn open_gone(m: &Model, id: &str) -> bool {
    m.ask.as_ref().is_none_or(|a| a.id != id)
}

/// Where the panel was left, on this machine.
fn place_file() -> Option<std::path::PathBuf> {
    dcode_ai_common::config::dcode_ai_home_dir().map(|d| d.join("dive-panel-at"))
}

fn kept_place() -> Option<(i32, i32)> {
    let s = std::fs::read_to_string(place_file()?).ok()?;
    let (x, y) = s.trim().split_once(',')?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

fn keep_place(x: i32, y: i32) {
    if let Some(p) = place_file() {
        let _ = p.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(p, format!("{x},{y}"));
    }
}

/// While nothing is going on: tasks to do again, with a click.
fn again(ui: &mut egui::Ui, m: &Model) {
    let saved = m.saved.iter().take(3).map(|s| (true, s));
    let recent = m.recent.iter().take(3).map(|s| (false, s));
    ui.spacing_mut().item_spacing.y = 1.0;
    for (is_saved, text) in saved.chain(recent) {
        let (r, resp) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 23.0),
            Sense::click_and_drag(),
        );
        let on = ui
            .ctx()
            .animate_bool_with_time(resp.id, resp.hovered(), 0.12);
        let p = ui.painter();
        p.rect_filled(
            r,
            CornerRadius::same(8),
            Color32::from_white_alpha((16.0 * on) as u8),
        );
        let col = mix(SOFT, TEXT, on);
        let c = Pos2::new(r.left() + 18.0, r.center().y);
        let st = Stroke::new(1.3, mix(DIM, TEXT, on));
        if is_saved {
            // Play.
            let pts = [[-3.0, -4.0], [4.0, 0.0], [-3.0, 4.0]].map(|a| c + Vec2::from(a));
            p.add(egui::Shape::closed_line(pts.to_vec(), st));
        } else {
            // A clock.
            p.circle_stroke(c, 5.0, st);
            p.line_segment([c, c - Vec2::new(0.0, 3.0)], st);
            p.line_segment([c, c + Vec2::new(2.4, 0.0)], st);
        }
        let at = Pos2::new(r.left() + 36.0, r.top() + 3.5);
        let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
        text_line(p, at, &one, plain(12.0), col, r.width() - 44.0);
        let (what, tip) = if is_saved {
            (json!({"t": "run", "name": text}), "Run this saved task")
        } else {
            (json!({"t": "again", "text": text}), "Do this again")
        };
        if resp.on_hover_text(tip).clicked() {
            emit(what);
        }
    }
}

/// Under the reply: keep the steps of the task just done.
fn keep_task(ui: &mut egui::Ui, m: &mut Model) {
    let text = if m.savable {
        "Save this task to run it again".to_string()
    } else if !m.kept.is_empty() {
        format!("Saved as “{}”", m.kept)
    } else {
        return;
    };
    let (r, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 18.0),
        Sense::click_and_drag(),
    );
    let col = match (m.savable, resp.hovered()) {
        (true, true) => TEXT,
        (true, false) => Color32::from_rgb(165, 170, 250),
        _ => GREEN,
    };
    let at = Pos2::new(r.left() + 6.0, r.top() + 1.0);
    text_line(ui.painter(), at, &text, bold(11.5), col, r.width() - 12.0);
    if m.savable && resp.clicked() {
        m.savable = false;
        // Its first words name it.
        let words: Vec<&str> = m.task.split_whitespace().take(6).collect();
        emit(json!({"t": "save", "name": words.join(" ")}));
    }
}

/// The status orb: a lit ball of the state's two colours, turning while the
/// agent works, with rings while it listens and bars while it speaks.
fn orb(p: &egui::Painter, c: Pos2, r: f32, m: &Model, look: &Look) {
    use std::f32::consts::TAU;
    let (state, mic) = (m.state.as_str(), m.mic);
    let Look { t, a1, a2, since } = *look;
    let working = matches!(state, "thinking" | "acting");
    let live = working || mic || matches!(state, "listening" | "speaking" | "approval");
    let beat = if live {
        (t * 2.4).sin() * 0.5 + 0.5
    } else {
        (t * 1.2).sin() * 0.5 + 0.5
    };
    let turn = t * if working { 2.2 } else { 0.35 };

    // One mesh: glow (transparent outside) and ball, coloured per point.
    let (rings, around) = (9usize, 48usize);
    let mut mesh = egui::Mesh::default();
    let shade = |k: f32, a: f32| {
        // Two colours swirled by angle, light from the top left.
        let swirl = ((a - turn + k * 1.6).sin() * 0.5 + 0.5).powf(1.2);
        let base = mix(a2, a1, swirl);
        let light = (-(a - TAU * 0.625).cos()).mul_add(-1.0, 0.0) * k;
        if light > 0.0 {
            mix(base, Color32::WHITE, light * 0.32)
        } else {
            mix(base, Color32::from_rgb(18, 12, 40), -light * 0.42)
        }
    };
    mesh.colored_vertex(c, mix(mix(a2, a1, 0.5), Color32::WHITE, 0.12));
    for i in 1..=rings {
        let k = i as f32 / rings as f32;
        for j in 0..around {
            let a = j as f32 / around as f32 * TAU;
            mesh.colored_vertex(c + Vec2::angled(a) * r * k, shade(k, a));
        }
    }
    // A soft edge, then the glow.
    let edge: [(f32, f32); 3] = [
        (r + 0.8, 0.30),
        (r + 3.0, 0.16 + 0.08 * beat),
        (r + 8.0, 0.0),
    ];
    for (rr, al) in edge {
        for j in 0..around {
            let a = j as f32 / around as f32 * TAU;
            mesh.colored_vertex(c + Vec2::angled(a) * rr, alpha(shade(0.6, a), al));
        }
    }
    let at = |ring: usize, j: usize| (1 + (ring - 1) * around + j % around) as u32;
    for j in 0..around {
        mesh.add_triangle(0, at(1, j), at(1, j + 1));
        for ring in 1..rings + edge.len() {
            mesh.add_triangle(at(ring, j), at(ring + 1, j), at(ring + 1, j + 1));
            mesh.add_triangle(at(ring, j), at(ring + 1, j + 1), at(ring, j + 1));
        }
    }
    p.add(egui::Shape::mesh(mesh));

    // A ring runs out when the state changes, and two arcs circle it while
    // it works.
    if since < 0.6 {
        let k = ease(since / 0.6);
        let ring = Stroke::new(1.6, alpha(a1, 0.7 * (1.0 - k)));
        p.circle_stroke(c, r + 9.0 * k, ring);
    }
    if working {
        for i in 0..2 {
            let front = t * 3.4 + i as f32 * TAU / 2.0;
            for s in 0..14 {
                let a = |s: usize| front - s as f32 * 0.11;
                let ends = [a(s), a(s + 1)].map(|a| c + Vec2::angled(a) * (r + 3.6));
                let fade = 1.0 - s as f32 / 14.0;
                let col = mix(if i == 0 { a1 } else { a2 }, Color32::WHITE, 0.35);
                p.line_segment(ends, Stroke::new(1.5, alpha(col, fade * 0.9)));
            }
        }
    }

    match state {
        _ if m.level > 0.0 => {
            // Bars that move with your voice.
            for i in 0..5 {
                let x = c.x - 6.0 + i as f32 * 3.0;
                let wave = (t * 11.0 + i as f32 * 1.7).sin() * 0.5 + 0.5;
                let h = 2.5 + m.level.min(1.0) * (4.0 + 8.0 * wave);
                p.line_segment(
                    [Pos2::new(x, c.y - h / 2.0), Pos2::new(x, c.y + h / 2.0)],
                    Stroke::new(1.7, Color32::WHITE),
                );
            }
        }
        "speaking" => {
            for i in 0..4 {
                let x = c.x - 5.25 + i as f32 * 3.5;
                let h = 3.0 + ((t * 9.0 + i as f32 * 1.3).sin() * 0.5 + 0.5) * 8.0;
                p.line_segment(
                    [Pos2::new(x, c.y - h / 2.0), Pos2::new(x, c.y + h / 2.0)],
                    Stroke::new(1.8, Color32::WHITE),
                );
            }
        }
        "done" => check(p, c, 1.15, Color32::WHITE, (since - 0.1) / 0.3),
        "error" | "approval" => {
            p.line_segment(
                [c + Vec2::new(0.0, -5.0), c + Vec2::new(0.0, 1.0)],
                Stroke::new(2.0, Color32::WHITE),
            );
            p.circle_filled(c + Vec2::new(0.0, 4.6), 1.3, Color32::WHITE);
        }
        _ if !working && (mic || state == "listening") => {
            for i in 0..2 {
                let ph = (t * 0.7 + i as f32 / 2.0) % 1.0;
                p.circle_stroke(
                    c,
                    r + ph * 6.0,
                    Stroke::new(1.4, alpha(a1, 0.7 * (1.0 - ph))),
                );
            }
        }
        _ => {}
    }
}

/// A check mark, drawn as far as `to` (0–1).
fn check(p: &egui::Painter, c: Pos2, k: f32, col: Color32, to: f32) {
    let [a, b, d] = [[-3.8, 0.4], [-1.2, 3.0], [3.8, -2.8]].map(|q| c + Vec2::from(q) * k);
    let to = ease(to);
    if to <= 0.0 {
        return;
    }
    let mut pts = vec![a, a + (b - a) * (to / 0.35).min(1.0)];
    if to > 0.35 {
        pts.push(b + (d - b) * ((to - 0.35) / 0.65));
    }
    p.add(egui::Shape::line(pts, Stroke::new(1.6 * k, col)));
}

/// One step, or something the user said, on one line (all of it on hover).
fn row(ui: &mut egui::Ui, line: &Line, busy: bool, look: &Look, push: f32) {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 19.0), Sense::hover());
    let e = ease(line.born.elapsed().as_secs_f32() / 0.3);
    let rect = rect.translate(Vec2::new(0.0, push + (1.0 - e) * 5.0));
    let mut p = ui.painter().clone();
    p.multiply_opacity(e);
    let p = &p;
    let c = Pos2::new(rect.left() + 18.0, rect.center().y);
    let done = line.done.map_or(9.0, |d| d.elapsed().as_secs_f32());
    let (text, color) = match &line.row {
        Row::Step {
            text, ok, result, ..
        } => {
            let shown = if result.is_empty() { text } else { result };
            match ok {
                Some(true) => {
                    check(p, c, 0.95, GREEN, (done - 0.08) / 0.3);
                    let k = ease(done / 0.45);
                    let ring = Stroke::new(1.3, alpha(GREEN, 0.6 * (1.0 - k)));
                    p.circle_stroke(c, 4.0 + 5.0 * k, ring);
                    (shown, SOFT)
                }
                Some(false) => {
                    let st = Stroke::new(1.5, RED);
                    for s in [1.0, -1.0] {
                        p.line_segment(
                            [c + Vec2::new(-3.0 * s, -3.0), c + Vec2::new(3.0 * s, 3.0)],
                            st,
                        );
                    }
                    (shown, SOFT)
                }
                None if busy => {
                    let pts: Vec<Pos2> = (0..=16)
                        .map(|k| c + Vec2::angled(look.t * 6.0 + k as f32 / 16.0 * 4.4) * 4.5)
                        .collect();
                    p.add(egui::Shape::line(pts, Stroke::new(1.6, look.a1)));
                    (shown, TEXT)
                }
                None => {
                    p.circle_filled(c, 2.0, DIM);
                    (shown, DIM)
                }
            }
        }
        Row::You(text) | Row::Steer(text) => {
            // A small speech bubble.
            let b = Rect::from_center_size(c - Vec2::new(0.0, 0.8), Vec2::new(10.0, 7.5));
            p.rect_filled(b, CornerRadius::same(3), AMBER);
            p.add(egui::Shape::convex_polygon(
                vec![
                    c + Vec2::new(-3.0, 2.5),
                    c + Vec2::new(0.5, 2.5),
                    c + Vec2::new(-3.0, 5.5),
                ],
                AMBER,
                Stroke::NONE,
            ));
            (text, AMBER)
        }
    };
    let at = Pos2::new(rect.left() + 44.0, rect.top() + 1.0);
    text_line(p, at, text, plain(12.5), color, rect.right() - 4.0 - at.x);
    if text.chars().count() > 38 {
        resp.on_hover_text(text.as_str());
    }
}

/// What the agent wants to do, and the three answers. Whether it's still
/// moving.
fn ask(ui: &mut egui::Ui, m: &mut Model, keys: bool) -> bool {
    let Some(a) = &m.ask else { return false };
    let age = a.at.elapsed();
    let awake = age >= WAKE;
    egui::Frame::new()
        .fill(FIELD)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(11, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new(&a.what).font(bold(12.5)).color(TEXT));
            if !a.detail.is_empty() {
                egui::ScrollArea::vertical()
                    .id_salt(("ask", &a.id))
                    .max_height(110.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let t = RichText::new(&a.detail)
                            .font(FontId::monospace(11.5))
                            .color(SOFT);
                        ui.add(egui::Label::new(t).wrap());
                    });
            }
        });
    ui.add_space(2.0);
    let mut answer = None;
    ui.horizontal(|ui| {
        let gap = 6.0;
        ui.spacing_mut().item_spacing.x = gap;
        let w = (ui.available_width() - 2.0 * gap) / 3.0;
        for (label, value, col) in [
            ("Accept", "yes", GREEN),
            ("Always allow", "always", Color32::from_rgb(129, 140, 248)),
            ("Reject", "no", RED),
        ] {
            // Its key, once keys answer.
            let label = match (keys, value) {
                (false, _) => label.to_string(),
                (_, "no") => "Reject  N".to_string(),
                (_, "yes") => "Accept  Y".to_string(),
                _ => "Always  A".to_string(),
            };
            if answer_button(ui, &label, w, col, value == "yes", awake) {
                answer = Some(value);
            }
        }
    });
    if !a.always.is_empty() {
        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 14.0), Sense::hover());
        let text = format!("Always allow: {}, this session", a.always);
        text_line(ui.painter(), r.min, &text, plain(10.5), DIM, r.width());
    }
    if let Some(v) = answer {
        emit(json!({"t": "answer", "id": a.id, "v": v}));
        m.answered();
        return true;
    }
    age < WAKE + Duration::from_millis(150)
}

fn answer_button(
    ui: &mut egui::Ui,
    label: &str,
    w: f32,
    col: Color32,
    main: bool,
    awake: bool,
) -> bool {
    let sense = if awake {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), sense);
    let ctx = ui.ctx();
    let over = ctx.animate_bool_with_time(resp.id.with("over"), awake && resp.hovered(), 0.12);
    let wake = ctx.animate_bool_with_time(resp.id.with("wake"), awake, 0.15);
    let press = resp.is_pointer_button_down_on();
    let mut p = ui.painter().clone();
    p.multiply_opacity(0.45 + 0.55 * wake);
    let r = rect.shrink(if press { 1.0 } else { 0.0 });
    let round = CornerRadius::same(10);
    let (fill, ink) = if main {
        (
            mix(col, Color32::WHITE, 0.2 * over),
            Color32::from_rgb(8, 32, 22),
        )
    } else {
        (
            alpha(col, 0.14 + 0.16 * over),
            mix(col, Color32::WHITE, 0.45),
        )
    };
    p.rect_filled(r, round, fill);
    p.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        label,
        bold(12.5),
        ink,
    );
    resp.clicked()
}

/// The answer, with light markdown.
fn reply(ui: &mut egui::Ui, reply: &str) {
    ui.add_space(2.0);
    egui::ScrollArea::vertical()
        .id_salt("reply")
        .max_height(190.0)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            egui::Frame::new()
                .inner_margin(Margin::symmetric(6, 0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for line in reply.lines() {
                        let l = line.trim_end();
                        if l.is_empty() {
                            ui.add_space(3.0);
                            continue;
                        }
                        let heading = l.starts_with('#');
                        let txt = l.trim_start_matches('#').trim();
                        let txt = txt.replace("**", "").replace('`', "");
                        let (indent, txt) =
                            match txt.strip_prefix("- ").or_else(|| txt.strip_prefix("* ")) {
                                Some(s) => (true, s.to_string()),
                                None => (false, txt),
                            };
                        let font = if heading { bold(12.5) } else { plain(12.5) };
                        let rt = RichText::new(txt).font(font).color(TEXT);
                        if indent {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 7.0;
                                let (d, _) =
                                    ui.allocate_exact_size(Vec2::new(5.0, 17.0), Sense::hover());
                                ui.painter().circle_filled(d.center(), 1.7, DIM);
                                ui.add(egui::Label::new(rt).wrap());
                            });
                        } else {
                            ui.label(rt);
                        }
                    }
                });
        });
}

/// A round icon button drawn by hand (mic, speaker, stop), `grow` of its
/// full size.
fn round_button(ui: &mut egui::Ui, kind: &str, on: bool, t: f32, col: Color32, grow: f32) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(26.0 * grow, 26.0), Sense::click_and_drag());
    let over = ui
        .ctx()
        .animate_bool_with_time(resp.id, resp.hovered(), 0.12);
    let press = ui.ctx().animate_bool_with_time(
        resp.id.with("press"),
        resp.is_pointer_button_down_on(),
        0.08,
    );
    let size = grow * (1.0 - 0.1 * press);
    let p = ui.painter();
    let c = rect.center();
    if on && kind == "mic" {
        let ph = (t * 0.8) % 1.0;
        p.circle_stroke(
            c,
            13.0 + ph * 3.0,
            Stroke::new(2.0, alpha(col, 0.6 * (1.0 - ph))),
        );
    }
    let fill = if kind == "stop" {
        mix(RED, Color32::WHITE, 0.15 * over)
    } else if on {
        alpha(col, 0.32 + 0.13 * over)
    } else {
        Color32::from_white_alpha((26.0 * over) as u8)
    };
    p.circle_filled(c, 13.0 * size, fill);
    let ink = if kind == "stop" || on {
        Color32::WHITE
    } else {
        DIM
    };
    match kind {
        "stop" => {
            p.rect_filled(
                Rect::from_center_size(c, Vec2::splat(7.80 * size)),
                CornerRadius::same(2),
                ink,
            );
        }
        "mic" => {
            p.rect_filled(
                Rect::from_center_size(c + Vec2::new(0.00, -1.95), Vec2::new(5.20, 8.45)),
                CornerRadius::same(3),
                ink,
            );
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 12.0);
                    c + Vec2::new(-4.6 * a.cos(), 0.65 + 3.9 * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, Stroke::new(1.2, ink)));
            p.line_segment(
                [c + Vec2::new(0.00, 4.55), c + Vec2::new(0.00, 6.50)],
                Stroke::new(1.2, ink),
            );
            if !on {
                p.line_segment(
                    [c + Vec2::new(-5.85, -5.85), c + Vec2::new(5.85, 5.85)],
                    Stroke::new(1.3, ink),
                );
            }
        }
        _ => {
            // Speaker.
            let body = [
                c + Vec2::new(-5.85, -2.27),
                c + Vec2::new(-3.25, -2.27),
                c + Vec2::new(0.00, -5.20),
                c + Vec2::new(0.00, 5.20),
                c + Vec2::new(-3.25, 2.27),
                c + Vec2::new(-5.85, 2.27),
            ];
            p.add(egui::Shape::convex_polygon(
                body.to_vec(),
                ink,
                Stroke::NONE,
            ));
            if on {
                for (i, rr) in [3.4f32, 6.0].iter().enumerate() {
                    let pts: Vec<Pos2> = (0..=10)
                        .map(|k| {
                            let a = -0.8 + 1.6 * k as f32 / 10.0;
                            c + Vec2::new(0.98, 0.00) + Vec2::angled(a) * *rr
                        })
                        .collect();
                    let a = 0.6 + 0.4 * ((t * 3.0 + i as f32).sin() * 0.5 + 0.5);
                    p.add(egui::Shape::line(pts, Stroke::new(1.2, alpha(ink, a))));
                }
            } else {
                p.line_segment(
                    [c + Vec2::new(2.60, -2.60), c + Vec2::new(6.50, 2.60)],
                    Stroke::new(1.2, ink),
                );
                p.line_segment(
                    [c + Vec2::new(6.50, -2.60), c + Vec2::new(2.60, 2.60)],
                    Stroke::new(1.2, ink),
                );
            }
        }
    }
    let tip = match kind {
        "mic" if on => "Mic on: talk any time, even while it works",
        "mic" => "Turn the mic on",
        "stop" => "Stop (same as Esc)",
        _ if on => "Replies are read aloud",
        _ => "Silent: turn on to hear replies",
    };
    resp.on_hover_text(tip).clicked()
}

#[cfg(windows)]
mod win {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    use std::sync::Mutex;
    use std::sync::atomic::{AtomicIsize, Ordering};

    /// The window that had the keyboard before the panel took it.
    static BEFORE: AtomicIsize = AtomicIsize::new(0);

    /// The thread that holds the panel's key: its id, and itself.
    type Holder = (u32, std::thread::JoinHandle<()>);
    static HOLDER: Mutex<Option<Holder>> = Mutex::new(None);

    /// Makes `keys` call `press` from any app, instead of the keys before
    /// (none: just drops those). Whether the keys are ours.
    pub fn hotkey(keys: &str, press: impl Fn() + Send + 'static) -> bool {
        let Ok(mut holder) = HOLDER.lock() else {
            return false;
        };
        if let Some((id, thread)) = holder.take() {
            unsafe { PostThreadMessageW(id, WM_QUIT, 0, 0) };
            let _ = thread.join();
        }
        let Some((mods, vk)) = super::super::keys::parse(keys) else {
            return false;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            let none = std::ptr::null_mut();
            let mut msg: MSG = std::mem::zeroed();
            // Gives the thread its message queue before anyone posts to it.
            PeekMessageW(&mut msg, none, WM_USER, WM_USER, PM_NOREMOVE);
            let ours = RegisterHotKey(none, 1, mods | MOD_NOREPEAT, vk) != 0;
            let _ = tx.send(ours.then(|| GetCurrentThreadId()));
            if !ours {
                return;
            }
            while GetMessageW(&mut msg, none, 0, 0) > 0 {
                if msg.message == WM_HOTKEY {
                    press();
                }
            }
            UnregisterHotKey(none, 1);
        });
        match rx.recv() {
            Ok(Some(id)) => {
                *holder = Some((id, thread));
                true
            }
            _ => false,
        }
    }

    pub fn hide(hwnd: isize) {
        unsafe { ShowWindow(hwnd as HWND, SW_HIDE) };
    }

    /// Shows it without taking the keyboard.
    pub fn show(hwnd: isize) {
        let w = hwnd as HWND;
        unsafe {
            if IsWindowVisible(w) == 0 {
                ShowWindow(w, SW_SHOWNOACTIVATE);
                super::emit(super::json!({"t": "shown"}));
            }
        }
    }

    /// The panel's key: shows it and gives it the keyboard (Windows allows
    /// that to whoever gets the key).
    pub fn summon(hwnd: isize) {
        show(hwnd);
        take(hwnd);
    }

    fn take(hwnd: isize) {
        keep(hwnd, true);
        unsafe {
            let now = GetForegroundWindow() as isize;
            if now != hwnd {
                BEFORE.store(now, Ordering::SeqCst);
                SetForegroundWindow(hwnd as HWND);
            }
        }
    }

    /// Hands the keyboard back to the window that had it, unless the user
    /// already went elsewhere.
    pub fn give_back(hwnd: isize) {
        let to = BEFORE.swap(0, Ordering::SeqCst) as HWND;
        unsafe {
            if GetForegroundWindow() as isize == hwnd && !to.is_null() && IsWindow(to) != 0 {
                SetForegroundWindow(to);
            }
        }
    }

    /// Keeps the place it was dragged to, for the next time it opens.
    pub fn remember(hwnd: isize) {
        let mut r = NOWHERE;
        if unsafe { GetWindowRect(hwnd as HWND, &mut r) } != 0 {
            super::keep_place(r.left, r.top);
        }
    }

    /// Where the panel opens, in points: the middle of the main screen, at
    /// its usual height while working (it grows downwards from there).
    pub fn middle() -> Option<(f32, f32)> {
        let mut r = NOWHERE;
        let ok =
            unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut RECT as *mut _, 0) };
        if ok == 0 {
            return None;
        }
        let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
        let x = (r.left + r.right) as f32 / 2.0 / scale - super::WIDTH / 2.0;
        let y = (r.top + r.bottom) as f32 / 2.0 / scale - 110.0;
        Some((x, y.max(r.top as f32 / scale)))
    }

    const NOWHERE: RECT = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    fn place(w: HWND, x: i32, y: i32) {
        let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        unsafe { SetWindowPos(w, std::ptr::null_mut(), x, y, 0, 0, how) };
    }

    /// Moves the window so that the pointer stays where it held it.
    pub fn carry(hwnd: isize, at: (i32, i32)) {
        let mut p = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut p) } != 0 {
            place(hwnd as HWND, p.x - at.0, p.y - at.1);
        }
    }

    /// Brings the card (`h` points tall) back a step when part of it is off
    /// the screen: dropped there, or grown past the edge. Whether it moved.
    pub fn settle(hwnd: isize, h: f32, scale: f32, k: f32) -> bool {
        let (w, mut r) = (hwnd as HWND, NOWHERE);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: NOWHERE,
            rcWork: NOWHERE,
            dwFlags: 0,
        };
        let ok = unsafe {
            GetWindowRect(w, &mut r) != 0
                && GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) != 0
        };
        if !ok {
            return false;
        }
        let px = |v: f32| (v * scale).round() as i32;
        let (edge, work) = (px(super::EDGE), mi.rcWork);
        let fit = |now: i32, size: i32, lo: i32, hi: i32| now.min(hi - size - edge).max(lo - edge);
        let to = (
            fit(r.left, px(super::CARD_W), work.left, work.right),
            fit(r.top, px(h), work.top, work.bottom),
        );
        if to == (r.left, r.top) {
            return false;
        }
        let step = |from: i32, to: i32| {
            let d = (to - from) as f32 * k;
            from + if d.abs() < 1.0 {
                (to - from).signum()
            } else {
                d as i32
            }
        };
        place(w, step(r.left, to.0), step(r.top, to.1));
        true
    }

    /// Hidden from screenshots (the agent never sees or clicks it), off the
    /// taskbar and Alt+Tab, and never activated by a click.
    pub fn setup(cc: &eframe::CreationContext<'_>) -> isize {
        let Ok(handle) = cc.window_handle() else {
            return 0;
        };
        let RawWindowHandle::Win32(h) = handle.as_raw() else {
            return 0;
        };
        let hwnd = h.hwnd.get();
        let w = hwnd as HWND;
        unsafe {
            // DCODE_AI_PANEL_VISIBLE=1 lets screenshots show it (testing).
            if std::env::var_os("DCODE_AI_PANEL_VISIBLE").is_none() {
                SetWindowDisplayAffinity(w, WDA_EXCLUDEFROMCAPTURE);
            }
        }
        no_border(w);
        keep(hwnd, false);
        // Where it was left; `settle` brings it back from a screen that's
        // no longer there.
        if let Some((x, y)) = super::kept_place() {
            place(w, x, y);
        }
        hwnd
    }

    /// Windows 11 draws a thin outline and rounds the corners of every
    /// window; around a see-through one that is a box around the card.
    fn no_border(w: HWND) {
        use windows_sys::Win32::Graphics::Dwm::*;
        for (what, value) in [
            (DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE),
            (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND as u32),
            (DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED as u32),
        ] {
            // Older Windows doesn't know the first two: nothing to undo.
            unsafe {
                DwmSetWindowAttribute(w, what as u32, &value as *const u32 as *const _, 4);
            }
        }
    }

    /// Off the taskbar and Alt+Tab, on top, and (unless the user types in
    /// it) never activated by a click. winit writes its own style when it
    /// shows the window, so this is checked on every frame.
    pub fn keep(hwnd: isize, typing: bool) {
        if hwnd == 0 {
            return;
        }
        let w = hwnd as HWND;
        unsafe {
            let ex = GetWindowLongPtrW(w, GWL_EXSTYLE);
            let mut want = (ex | (WS_EX_TOOLWINDOW | WS_EX_TOPMOST) as isize)
                & !((WS_EX_APPWINDOW | WS_EX_NOACTIVATE) as isize);
            if !typing {
                want |= WS_EX_NOACTIVATE as isize;
            }
            if want != ex {
                SetWindowLongPtrW(w, GWL_EXSTYLE, want);
            }
        }
    }

    /// While the user types into the panel it may take the keyboard.
    pub fn set_activatable(hwnd: isize, on: bool) {
        if hwnd == 0 {
            return;
        }
        if on {
            take(hwnd);
        } else {
            give_back(hwnd);
            keep(hwnd, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(lines: &[Value]) -> Model {
        let mut m = Model::default();
        for l in lines {
            m.apply(l);
        }
        m
    }

    #[test]
    fn a_question_stays_until_answered_or_the_run_ends() {
        let ask = json!({"t": "ask", "id": "c1", "what": "Run this command?", "detail": "ls"});
        let state = |s: &str| json!({"t": "state", "state": s, "text": ""});
        // Another tool working meanwhile doesn't hide it.
        let m = model(&[ask.clone(), state("acting")]);
        assert!(m.ask.is_some() && m.state == "approval");
        let m = model(&[ask.clone(), json!({"t": "ask", "id": ""})]);
        assert!(m.ask.is_none() && m.state == "acting");
        let m = model(&[ask.clone(), state("idle")]);
        assert!(m.ask.is_none() && m.state == "idle");
        // A newer question takes its place.
        let m = model(&[ask, json!({"t": "ask", "id": "c2", "what": "x"})]);
        assert_eq!(m.ask.unwrap().id, "c2");
    }
}
