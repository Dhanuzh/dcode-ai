//! The Dive panel window (egui). One process per panel: JSON lines in on
//! stdin (what the agent does), JSON lines out on stdout (what the user
//! does). See [`super`] for the protocol.

use std::io::{BufRead, Write};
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
const GAP: f32 = 4.0;
/// Below a maximized window's title bar, so its close button stays free.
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

fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0) as u8)
}

#[derive(Clone)]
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
    rows: Vec<Row>,
    reply: String,
    mic: bool,
    speak: bool,
    /// How loud the user is speaking right now (0–1).
    level: f32,
    closing: bool,
    started: Option<Instant>,
    /// How long the task took, once it's over.
    took: Option<Duration>,
}

impl Model {
    fn apply(&mut self, v: &Value) {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        match v["t"].as_str().unwrap_or("") {
            "state" => {
                self.state = s("state");
                self.status = s("text");
                if matches!(self.state.as_str(), "done" | "error" | "idle" | "speaking")
                    && self.took.is_none()
                {
                    self.took = self.started.map(|t| t.elapsed());
                }
            }
            "task" => {
                self.task = s("text");
                self.reply.clear();
                self.rows.clear();
                self.started = Some(Instant::now());
                self.took = None;
            }
            "step" => {
                self.rows.push(Row::Step {
                    id: s("id"),
                    text: s("text"),
                    ok: None,
                    result: String::new(),
                });
                if self.rows.len() > 200 {
                    self.rows.remove(0);
                }
            }
            "done" => {
                let id = s("id");
                for r in self.rows.iter_mut().rev() {
                    if let Row::Step {
                        id: i, ok, result, ..
                    } = r
                        && *i == id
                    {
                        *ok = Some(v["ok"].as_bool().unwrap_or(true));
                        *result = s("text");
                        break;
                    }
                }
            }
            "you" => self.rows.push(Row::You(s("text"))),
            "steer" => {
                self.reply.clear();
                self.rows.push(Row::Steer(s("text")));
            }
            "reply" => self.reply = s("text"),
            "mic" => self.mic = v["on"].as_bool().unwrap_or(false),
            "speak" => self.speak = v["on"].as_bool().unwrap_or(false),
            "level" => self.level = v["v"].as_f64().unwrap_or(0.0) as f32,
            "close" => self.closing = true,
            _ => {}
        }
    }

    fn busy(&self) -> bool {
        matches!(
            self.state.as_str(),
            "thinking" | "acting" | "approval" | "speaking"
        )
    }

    /// The bold line, and the quiet one under it.
    fn lines(&self) -> (String, String) {
        let last = self.rows.iter().rev().find_map(|r| match r {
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
            "approval" => "Answer in the terminal".into(),
            _ if !self.task.is_empty() => self.task.clone(),
            _ if self.mic => "Say what to do, any time".into(),
            _ => "Type a task, or press the mic".into(),
        };
        (head, sub)
    }

    fn steps(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| matches!(r, Row::Step { .. }))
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
    placed: bool,
    /// The window height last asked for.
    height: f32,
    #[cfg(windows)]
    hwnd: isize,
    typing: bool,
    /// `{"t":"shot","path":…}` (tests): save the next frame as a PNG.
    shot: Arc<Mutex<Option<String>>>,
}

/// Runs the panel until stdin closes or the user closes it.
pub fn run() -> Result<(), String> {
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
            std::thread::spawn(move || {
                let stdin = std::io::stdin();
                for line in stdin.lock().lines() {
                    let Ok(line) = line else { break };
                    if let Ok(v) = serde_json::from_str::<Value>(&line) {
                        if v["t"] == "shot" {
                            if let Ok(mut s) = shot.lock() {
                                *s = v["path"].as_str().map(str::to_string);
                            }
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
                placed: x.is_some(),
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

/// Where the panel goes: the top right corner of the work area (Windows
/// knows it exactly; elsewhere the window is moved there on its first frame).
fn placement() -> Option<(f32, f32)> {
    #[cfg(windows)]
    return win::work_area_right();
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
        if m.closing {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            emit(json!({"t": "closed"}));
        }
        if !self.placed
            && let Some(size) = ctx.input(|i| i.viewport().monitor_size)
        {
            self.placed = true;
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(
                size.x - WIDTH - GAP,
                TOP,
            )));
        }
        #[cfg(windows)]
        win::keep(self.hwnd, self.typing);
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
        let t = ctx.input(|i| i.time) as f32;
        let (a1, a2) = accent(&m.state);

        // Laid out as tall as it needs, then the window follows.
        let area = Rect::from_min_size(
            ui.max_rect().min + Vec2::splat(EDGE),
            Vec2::new(CARD_W, 2000.0),
        );
        let hot = matches!(m.state.as_str(), "approval" | "error");
        let border = if hot { alpha(a1, 0.55) } else { LINE };
        let used = ui
            .scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                egui::Frame::new()
                    .fill(BG)
                    .stroke(Stroke::new(1.0, border))
                    .corner_radius(CornerRadius::same(18))
                    .shadow(Shadow {
                        offset: [0, 3],
                        blur: 12,
                        spread: 0,
                        color: Color32::from_black_alpha(110),
                    })
                    .inner_margin(Margin::same(11))
                    .show(ui, |ui| {
                        ui.set_width(CARD_W - 24.0);
                        self.header(ui, &m, t, a1, a2);
                        if self.folded {
                            return;
                        }
                        self.steps(ui, &m, t, a1);
                        if !m.reply.is_empty() {
                            reply(ui, &m.reply);
                        }
                        self.field(ui, &mut m, t);
                    })
                    .response
                    .rect
            })
            .inner;
        let h = (used.height() + 2.0 * EDGE).ceil();
        if (h - self.height).abs() >= 1.0 {
            self.height = h;
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(WIDTH, h)));
        }

        // Smooth while something moves, asleep otherwise (messages and the
        // mouse wake it).
        let moving = m.busy() || m.mic || m.state == "listening";
        ctx.request_repaint_after(Duration::from_millis(if moving { 33 } else { 1000 }));
    }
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
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping {
        max_width: width.max(8.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let g = p.layout_job(job);
    let size = g.size();
    p.galley(at, g, color);
    size
}

impl App {
    fn header(&mut self, ui: &mut egui::Ui, m: &Model, t: f32, a1: Color32, a2: Color32) {
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
        // Not under the buttons: a drag starting there takes the mouse
        // release, and the click with it.
        let grip = rect.with_max_x(rect.right() - 46.0);
        let resp = ui.interact(grip, ui.scope_id().with("grip"), Sense::click_and_drag());
        if resp.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if resp.double_clicked() {
            self.folded = !self.folded;
        }
        let p = ui.painter().clone();
        let c = Pos2::new(rect.left() + 18.0, rect.center().y);
        orb(&p, c, 13.0, &m.state, m.mic, t, a1, a2);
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
            let resp = ui.interact(r, ui.scope_id().with(kind), Sense::click());
            let p = ui.painter();
            let c = r.center();
            if resp.hovered() {
                p.circle_filled(c, 10.0, Color32::from_white_alpha(24));
            }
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
                    let d = if self.folded { 1.8 } else { -1.8 };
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
            emit(json!({"t": "closed"}));
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }

        let (head, sub) = m.lines();
        let x = rect.left() + 44.0;
        let color = match m.state.as_str() {
            "approval" => AMBER,
            "error" => RED,
            _ => TEXT,
        };
        let w = rect.right() - 48.0 - x;
        text_line(&p, Pos2::new(x, rect.top()), &head, bold(13.5), color, w);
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
    }

    /// The latest steps, one line each; older ones behind "+N earlier".
    fn steps(&mut self, ui: &mut egui::Ui, m: &Model, t: f32, a1: Color32) {
        if m.rows.is_empty() {
            self.all = false;
            return;
        }
        // Finished: the reply matters, the steps fold into their count.
        let over = !m.reply.is_empty();
        let keep = if over { 0 } else { STEPS };
        // The running step is the title already.
        let running =
            m.state == "acting" && matches!(m.rows.last(), Some(Row::Step { ok: None, .. }));
        let shown = &m.rows[..m.rows.len() - usize::from(running)];
        let hidden = shown.len().saturating_sub(keep);
        if hidden > 0 {
            let n = m.steps();
            let label = match (self.all, over) {
                (true, _) => "Hide steps".to_string(),
                (_, true) => format!("{n} step{}", if n == 1 { "" } else { "s" }),
                _ => format!("+{hidden} earlier"),
            };
            let (r, resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), Sense::click());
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
        if rows.is_empty() {
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("steps")
            .stick_to_bottom(true)
            .max_height(196.0)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for r in rows {
                    row(ui, r, m.busy(), t, a1);
                }
            });
    }

    /// The text field, with the buttons in it.
    fn field(&mut self, ui: &mut egui::Ui, m: &mut Model, t: f32) {
        let busy = m.busy();
        egui::Frame::new()
            .fill(FIELD)
            .stroke(Stroke::new(
                1.0,
                if self.typing {
                    Color32::from_white_alpha(60)
                } else {
                    Color32::TRANSPARENT
                },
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
                    let buttons = if busy { 3.0 } else { 2.0 } * 28.0;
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
                        if busy && round_button(ui, "stop", true, t, RED) {
                            emit(json!({"t": "stop"}));
                            m.state = "idle".into();
                            m.status = "Stopping…".into();
                        }
                        if round_button(ui, "speaker", m.speak, t, Color32::from_rgb(251, 146, 60))
                        {
                            m.speak = !m.speak;
                            emit(json!({"t": "speak", "on": m.speak}));
                        }
                        if round_button(ui, "mic", m.mic, t, Color32::from_rgb(45, 212, 191)) {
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
        #[cfg(windows)]
        win::set_activatable(self.hwnd, on);
    }
}

/// The status orb: a lit ball of the state's two colours, turning while the
/// agent works, with rings while it listens and bars while it speaks.
#[allow(clippy::too_many_arguments)]
fn orb(
    p: &egui::Painter,
    c: Pos2,
    r: f32,
    state: &str,
    mic: bool,
    t: f32,
    a1: Color32,
    a2: Color32,
) {
    use std::f32::consts::TAU;
    let working = matches!(state, "thinking" | "acting");
    let live = working || mic || matches!(state, "listening" | "speaking" | "approval");
    let beat = if live {
        (t * 2.4).sin() * 0.5 + 0.5
    } else {
        0.3
    };
    let turn = if working { t * 2.2 } else { 0.9 };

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

    match state {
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
        "done" => check(p, c, 1.15, Color32::WHITE),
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

fn check(p: &egui::Painter, c: Pos2, k: f32, col: Color32) {
    let pts = [[-3.8, 0.4], [-1.2, 3.0], [3.8, -2.8]]
        .iter()
        .map(|q| c + Vec2::from(*q) * k)
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(1.6 * k, col)));
}

/// One step, or something the user said, on one line (all of it on hover).
fn row(ui: &mut egui::Ui, r: &Row, busy: bool, t: f32, a1: Color32) {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 19.0), Sense::hover());
    let p = ui.painter();
    let c = Pos2::new(rect.left() + 18.0, rect.center().y);
    let (text, color) = match r {
        Row::Step {
            text, ok, result, ..
        } => {
            let shown = if result.is_empty() { text } else { result };
            match ok {
                Some(true) => {
                    check(p, c, 0.95, GREEN);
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
                        .map(|k| c + Vec2::angled(t * 6.0 + k as f32 / 16.0 * 4.4) * 4.5)
                        .collect();
                    p.add(egui::Shape::line(pts, Stroke::new(1.6, a1)));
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

/// A round icon button drawn by hand (mic, speaker, stop).
fn round_button(ui: &mut egui::Ui, kind: &str, on: bool, t: f32, col: Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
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
        if resp.hovered() {
            mix(RED, Color32::WHITE, 0.15)
        } else {
            RED
        }
    } else if on {
        alpha(col, if resp.hovered() { 0.45 } else { 0.32 })
    } else {
        Color32::from_white_alpha(if resp.hovered() { 26 } else { 0 })
    };
    p.circle_filled(c, 13.0, fill);
    let ink = if kind == "stop" || on {
        Color32::WHITE
    } else {
        DIM
    };
    match kind {
        "stop" => {
            p.rect_filled(
                Rect::from_center_size(c, Vec2::splat(7.80)),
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
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// The top right corner of the primary work area, in points.
    pub fn work_area_right() -> Option<(f32, f32)> {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let ok =
            unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut RECT as *mut _, 0) };
        if ok == 0 {
            return None;
        }
        let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
        let x = r.right as f32 / scale - super::WIDTH - super::GAP;
        let y = r.top as f32 / scale + super::TOP;
        Some((x, y))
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
        keep(hwnd, on);
        if on {
            unsafe { SetForegroundWindow(hwnd as HWND) };
        }
    }
}
