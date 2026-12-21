//! The Dive panel window (egui). One process per panel: JSON lines in on
//! stdin (what the agent does), JSON lines out on stdout (what the user
//! does). See [`super`] for the protocol.

use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Pos2, Rect, RichText,
    Sense, Shadow, Stroke, Vec2, ViewportCommand,
};
use serde_json::{Value, json};

const WIDTH: f32 = 392.0;
const GAP: f32 = 14.0;

// Colours: a dark glass card, one accent per state.
const BG: Color32 = Color32::from_rgba_premultiplied(16, 16, 22, 242);
const CARD: Color32 = Color32::from_rgba_premultiplied(30, 30, 40, 255);
const LINE: Color32 = Color32::from_rgba_premultiplied(255, 255, 255, 18);
const TEXT: Color32 = Color32::from_rgb(236, 236, 244);
const DIM: Color32 = Color32::from_rgb(150, 150, 168);
const RED: Color32 = Color32::from_rgb(239, 68, 68);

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
    closing: bool,
    changed_at: Option<Instant>,
}

impl Model {
    fn apply(&mut self, v: &Value) {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        match v["t"].as_str().unwrap_or("") {
            "state" => {
                self.state = s("state");
                self.status = s("text");
                self.changed_at = Some(Instant::now());
            }
            "task" => {
                self.task = s("text");
                self.reply.clear();
                self.rows.retain(|r| !matches!(r, Row::Step { .. }));
                self.rows.clear();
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
            "steer" => self.rows.push(Row::Steer(s("text"))),
            "reply" => self.reply = s("text"),
            "mic" => self.mic = v["on"].as_bool().unwrap_or(false),
            "speak" => self.speak = v["on"].as_bool().unwrap_or(false),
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

    fn headline(&self) -> String {
        if !self.status.is_empty() && self.state != "acting" {
            return self.status.clone();
        }
        match self.state.as_str() {
            "listening" => "Listening…",
            "thinking" => "Thinking…",
            "acting" => "Working…",
            "speaking" => "Speaking…",
            "approval" => "Needs your OK",
            "done" => "Done",
            "error" => "Something went wrong",
            _ if self.mic => "Listening…",
            _ => "Ready",
        }
        .to_string()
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
    collapsed: bool,
    placed: bool,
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
    let (x, y, h) = placement();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(dcode_ai_core::desktop::PANEL_TITLE)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_has_shadow(false)
        .with_active(false)
        .with_inner_size([WIDTH, h]);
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
                collapsed: false,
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

/// Where the panel goes: the right edge of the work area (Windows knows it
/// exactly; elsewhere the window is moved there on its first frame).
fn placement() -> (Option<f32>, Option<f32>, f32) {
    #[cfg(windows)]
    if let Some((x, y, h)) = win::work_area_right() {
        return (Some(x), Some(y), h);
    }
    (None, None, 720.0)
}

fn style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = BG;
    v.extreme_bg_color = CARD;
    v.selection.bg_fill = Color32::from_rgb(99, 102, 241);
    v.widgets.inactive.corner_radius = CornerRadius::same(10);
    v.widgets.hovered.corner_radius = CornerRadius::same(10);
    v.widgets.active.corner_radius = CornerRadius::same(10);
    ctx.set_visuals(v);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.button_padding = Vec2::new(10.0, 6.0);
    });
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
            let h = (size.y - 2.0 * GAP - 48.0).max(400.0);
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(WIDTH, h)));
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(
                size.x - WIDTH - GAP,
                GAP,
            )));
        }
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

        let full = ui.max_rect();
        let card = if self.collapsed {
            Rect::from_min_size(full.min, Vec2::new(full.width(), 76.0))
        } else {
            full
        };
        egui::Frame::new()
            .fill(BG)
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(CornerRadius::same(20))
            .shadow(Shadow {
                offset: [0, 6],
                blur: 24,
                spread: 0,
                color: Color32::from_black_alpha(90),
            })
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_min_size(card.size() - Vec2::splat(34.0));
                ui.set_max_size(card.size() - Vec2::splat(34.0));
                self.header(ui, &m, t, a1, a2);
                if self.collapsed {
                    return;
                }
                ui.add_space(6.0);
                if !m.task.is_empty() {
                    task_card(ui, &m.task);
                }
                let footer_h = 58.0;
                let reply_h = if m.reply.is_empty() { 0.0 } else { 150.0 };
                let steps_h = (ui.available_height() - footer_h - reply_h - 8.0).max(60.0);
                ui.allocate_ui(Vec2::new(ui.available_width(), steps_h), |ui| {
                    steps(ui, &m, t, a1);
                });
                if !m.reply.is_empty() {
                    reply_card(ui, &m.reply, reply_h);
                }
                self.footer(ui, &mut m, t);
            });

        let animating = m.busy() || m.mic || m.state == "listening";
        ctx.request_repaint_after(std::time::Duration::from_millis(if animating {
            16
        } else {
            50
        }));
    }
}

impl App {
    fn header(&mut self, ui: &mut egui::Ui, m: &Model, t: f32, a1: Color32, a2: Color32) {
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 48.0),
            Sense::click_and_drag(),
        );
        if resp.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if resp.double_clicked() {
            self.collapsed = !self.collapsed;
        }
        let p = ui.painter_at(rect.expand(8.0));
        orb(
            &p,
            Pos2::new(rect.left() + 24.0, rect.center().y),
            20.0,
            &m.state,
            m.mic,
            t,
            a1,
            a2,
        );
        let x = rect.left() + 56.0;
        p.text(
            Pos2::new(x, rect.top() + 4.0),
            Align2::LEFT_TOP,
            "DIVE",
            FontId::proportional(11.0),
            alpha(a1, 0.95),
        );
        let head = m.headline();
        let head = elide(&head, 34);
        p.text(
            Pos2::new(x, rect.top() + 20.0),
            Align2::LEFT_TOP,
            head,
            FontId::proportional(17.0),
            TEXT,
        );
        // Collapse and close.
        let btn = |ui: &mut egui::Ui, at: Pos2, kind: &str| {
            let r = Rect::from_center_size(at, Vec2::splat(26.0));
            let resp = ui.interact(r, ui.scope_id().with(kind), Sense::click());
            let fill = if resp.hovered() {
                Color32::from_white_alpha(28)
            } else {
                Color32::from_white_alpha(10)
            };
            let p = ui.painter();
            let c = r.center();
            p.circle_filled(c, 13.0, fill);
            let st = Stroke::new(1.6, DIM);
            let seg = |a: Vec2, b: Vec2| p.line_segment([c + a, c + b], st);
            match kind {
                "close" => {
                    seg(Vec2::new(-4.5, -4.5), Vec2::new(4.5, 4.5));
                    seg(Vec2::new(4.5, -4.5), Vec2::new(-4.5, 4.5));
                }
                "down" => {
                    seg(Vec2::new(-5.0, -2.5), Vec2::new(0.0, 2.5));
                    seg(Vec2::new(0.0, 2.5), Vec2::new(5.0, -2.5));
                }
                _ => {
                    seg(Vec2::new(-5.0, 2.5), Vec2::new(0.0, -2.5));
                    seg(Vec2::new(0.0, -2.5), Vec2::new(5.0, 2.5));
                }
            }
            resp.on_hover_text(match kind {
                "close" => "Close the panel",
                "down" => "Expand",
                _ => "Collapse",
            })
            .clicked()
        };
        let cy = rect.center().y;
        let fold = if self.collapsed { "down" } else { "up" };
        if btn(ui, Pos2::new(rect.right() - 46.0, cy), fold) {
            self.collapsed = !self.collapsed;
        }
        if btn(ui, Pos2::new(rect.right() - 13.0, cy), "close") {
            emit(json!({"t": "closed"}));
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui, m: &mut Model, t: f32) {
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                let busy = m.busy();
                let w = ui.available_width()
                    - if busy {
                        3.0 * 44.0 + 24.0
                    } else {
                        2.0 * 44.0 + 16.0
                    };
                let edit = egui::TextEdit::singleline(&mut self.input)
                    .hint_text(if busy {
                        "Change what it's doing…"
                    } else {
                        "Type or talk…"
                    })
                    .desired_width(w)
                    .margin(Margin::symmetric(12, 10))
                    .font(FontId::proportional(14.0));
                let resp = ui.add(edit);
                if resp.gained_focus() || resp.clicked() {
                    self.focus_for_typing(true);
                }
                if resp.lost_focus() {
                    if ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !self.input.trim().is_empty()
                    {
                        emit(json!({"t": "say", "text": self.input.trim()}));
                        m.rows.push(if busy {
                            Row::Steer(self.input.trim().to_string())
                        } else {
                            Row::You(self.input.trim().to_string())
                        });
                        self.input.clear();
                    }
                    self.focus_for_typing(false);
                }
                // Mic: pulses while listening.
                let on = m.mic;
                if round_button(ui, "mic", on, t, Color32::from_rgb(45, 212, 191)) {
                    m.mic = !on;
                    emit(json!({"t": "mic", "on": !on}));
                }
                if round_button(ui, "speaker", m.speak, t, Color32::from_rgb(251, 146, 60)) {
                    m.speak = !m.speak;
                    emit(json!({"t": "speak", "on": m.speak}));
                }
                if busy && round_button(ui, "stop", true, t, RED) {
                    emit(json!({"t": "stop"}));
                    m.state = "idle".into();
                    m.status = "Stopping…".into();
                }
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

fn elide(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut o: String = s.chars().take(n - 1).collect();
    o.push('…');
    o
}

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
    // Glow.
    for i in (1..=6).rev() {
        let k = i as f32 / 6.0;
        p.circle_filled(c, r + 10.0 * k, alpha(a1, 0.05 * (1.0 - k) + 0.02));
    }
    let breathe = (t * 1.6).sin() * 0.5 + 0.5;
    match state {
        "listening" => {
            for i in 0..3 {
                let ph = ((t * 0.9 + i as f32 / 3.0) % 1.0).max(0.0);
                p.circle_stroke(
                    c,
                    r + ph * 14.0,
                    Stroke::new(2.0, alpha(a1, 0.6 * (1.0 - ph))),
                );
            }
        }
        "thinking" | "acting" => {
            let n = 40;
            let start = t * 3.2;
            let pts: Vec<Pos2> = (0..=n)
                .map(|i| {
                    let a = start + i as f32 / n as f32 * std::f32::consts::PI * 1.2;
                    c + Vec2::angled(a) * (r + 5.0)
                })
                .collect();
            p.add(egui::Shape::line(pts, Stroke::new(2.5, alpha(a2, 0.9))));
        }
        _ if mic => {
            let ph = (t * 0.7) % 1.0;
            p.circle_stroke(
                c,
                r + ph * 10.0,
                Stroke::new(1.5, alpha(a1, 0.5 * (1.0 - ph))),
            );
        }
        _ => {}
    }
    // The ball: layered discs from the second colour to the first.
    let steps = 10;
    for i in 0..steps {
        let k = i as f32 / steps as f32;
        let off = Vec2::new(-r * 0.25 * k, -r * 0.3 * k);
        let rr = r * (1.0 - k * 0.55) * (1.0 + 0.04 * breathe);
        p.circle_filled(c + off, rr, mix(a2, a1, k + 0.1));
    }
    if state == "speaking" {
        for i in 0..5 {
            let x = c.x - 8.0 + i as f32 * 4.0;
            let h = 4.0 + ((t * 9.0 + i as f32 * 1.3).sin() * 0.5 + 0.5) * 10.0;
            p.line_segment(
                [Pos2::new(x, c.y - h / 2.0), Pos2::new(x, c.y + h / 2.0)],
                Stroke::new(2.0, Color32::WHITE),
            );
        }
    }
    p.circle_filled(
        c + Vec2::new(-r * 0.35, -r * 0.4),
        r * 0.22,
        Color32::from_white_alpha(70),
    );
}

fn task_card(ui: &mut egui::Ui, task: &str) {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("TASK").size(10.5).color(DIM));
            ui.label(RichText::new(elide(task, 300)).size(14.0).color(TEXT));
        });
    ui.add_space(4.0);
}

fn steps(ui: &mut egui::Ui, m: &Model, t: f32, a1: Color32) {
    if m.rows.is_empty() {
        ui.add_space(10.0);
        ui.label(
            RichText::new(if m.mic {
                "Say what to do. You can keep talking while it works."
            } else {
                "Type a task below, or turn on the mic and say it."
            })
            .size(13.0)
            .color(DIM),
        );
        return;
    }
    egui::ScrollArea::vertical()
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let last_step = m.rows.iter().rposition(|r| matches!(r, Row::Step { .. }));
            for (i, r) in m.rows.iter().enumerate() {
                match r {
                    Row::Step {
                        text, ok, result, ..
                    } => {
                        let running = ok.is_none() && Some(i) == last_step && m.busy();
                        ui.horizontal_top(|ui| {
                            let (dot, _) =
                                ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                            let col = match ok {
                                Some(false) => RED,
                                Some(true) => Color32::from_rgb(52, 211, 153),
                                None => a1,
                            };
                            let fill = if running {
                                alpha(col, 0.25 + 0.2 * ((t * 4.0).sin() * 0.5 + 0.5))
                            } else {
                                alpha(col, 0.18)
                            };
                            let p = ui.painter();
                            let c = dot.center();
                            p.circle_filled(c, 11.0, fill);
                            let st = Stroke::new(2.0, col);
                            match ok {
                                Some(true) => {
                                    p.line_segment(
                                        [c + Vec2::new(-4.5, 0.5), c + Vec2::new(-1.5, 3.5)],
                                        st,
                                    );
                                    p.line_segment(
                                        [c + Vec2::new(-1.5, 3.5), c + Vec2::new(4.5, -3.5)],
                                        st,
                                    );
                                }
                                Some(false) => {
                                    p.line_segment(
                                        [c + Vec2::new(-3.5, -3.5), c + Vec2::new(3.5, 3.5)],
                                        st,
                                    );
                                    p.line_segment(
                                        [c + Vec2::new(3.5, -3.5), c + Vec2::new(-3.5, 3.5)],
                                        st,
                                    );
                                }
                                None if running => {
                                    let pts: Vec<Pos2> = (0..=16)
                                        .map(|k| {
                                            c + Vec2::angled(t * 6.0 + k as f32 / 16.0 * 4.2) * 5.5
                                        })
                                        .collect();
                                    p.add(egui::Shape::line(pts, st));
                                }
                                None => {
                                    p.circle_filled(c, 3.0, col);
                                }
                            }
                            ui.vertical(|ui| {
                                let shown = if result.is_empty() { text } else { result };
                                let c = if running {
                                    mix(TEXT, a1, (t * 3.0).sin() * 0.25 + 0.25)
                                } else if ok.is_some() {
                                    Color32::from_rgb(200, 200, 214)
                                } else {
                                    TEXT
                                };
                                ui.label(RichText::new(shown).size(13.0).color(c));
                            });
                        });
                    }
                    Row::You(text) => {
                        bubble(ui, "You", text, Color32::from_rgb(56, 189, 248));
                    }
                    Row::Steer(text) => {
                        bubble(ui, "↪ Change", text, Color32::from_rgb(251, 191, 36));
                    }
                }
            }
        });
}

fn bubble(ui: &mut egui::Ui, who: &str, text: &str, col: Color32) {
    egui::Frame::new()
        .fill(alpha(col, 0.10))
        .stroke(Stroke::new(1.0, alpha(col, 0.35)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(who).size(10.5).color(col));
            ui.label(RichText::new(text).size(13.0).color(TEXT));
        });
}

fn reply_card(ui: &mut egui::Ui, reply: &str, h: f32) {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("REPLY").size(10.5).color(DIM));
            egui::ScrollArea::vertical()
                .max_height(h - 40.0)
                .id_salt("reply")
                .show(ui, |ui| {
                    for line in reply.lines() {
                        let l = line.trim_end();
                        if l.is_empty() {
                            ui.add_space(2.0);
                            continue;
                        }
                        let (txt, strong) = match l
                            .strip_prefix("#")
                            .map(|s| s.trim_start_matches('#').trim())
                        {
                            Some(h) => (h.to_string(), true),
                            None => (l.replace("**", "").replace('`', ""), false),
                        };
                        let txt = txt
                            .strip_prefix("- ")
                            .or_else(|| txt.strip_prefix("* "))
                            .map(|s| format!("•  {s}"))
                            .unwrap_or(txt);
                        let mut rt = RichText::new(txt).size(13.0).color(TEXT);
                        if strong {
                            rt = rt.strong();
                        }
                        ui.label(rt);
                    }
                });
        });
}

/// A round icon button drawn by hand (mic, speaker, stop).
fn round_button(ui: &mut egui::Ui, kind: &str, on: bool, t: f32, col: Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
    let p = ui.painter();
    let c = rect.center();
    if on && kind == "mic" {
        let ph = (t * 0.8) % 1.0;
        p.circle_stroke(
            c,
            20.0 + ph * 6.0,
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
        Color32::from_white_alpha(if resp.hovered() { 26 } else { 14 })
    };
    p.circle_filled(c, 20.0, fill);
    let ink = if kind == "stop" || on {
        Color32::WHITE
    } else {
        DIM
    };
    match kind {
        "stop" => {
            p.rect_filled(
                Rect::from_center_size(c, Vec2::splat(12.0)),
                CornerRadius::same(2),
                ink,
            );
        }
        "mic" => {
            p.rect_filled(
                Rect::from_center_size(c + Vec2::new(0.0, -3.0), Vec2::new(8.0, 13.0)),
                CornerRadius::same(4),
                ink,
            );
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 12.0);
                    c + Vec2::new(-7.0 * a.cos(), 1.0 + 6.0 * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, Stroke::new(1.6, ink)));
            p.line_segment(
                [c + Vec2::new(0.0, 7.0), c + Vec2::new(0.0, 10.0)],
                Stroke::new(1.6, ink),
            );
            if !on {
                p.line_segment(
                    [c + Vec2::new(-9.0, -9.0), c + Vec2::new(9.0, 9.0)],
                    Stroke::new(1.8, ink),
                );
            }
        }
        _ => {
            // Speaker.
            let body = [
                c + Vec2::new(-9.0, -3.5),
                c + Vec2::new(-5.0, -3.5),
                c + Vec2::new(0.0, -8.0),
                c + Vec2::new(0.0, 8.0),
                c + Vec2::new(-5.0, 3.5),
                c + Vec2::new(-9.0, 3.5),
            ];
            p.add(egui::Shape::convex_polygon(
                body.to_vec(),
                ink,
                Stroke::NONE,
            ));
            if on {
                for (i, rr) in [5.0f32, 9.0].iter().enumerate() {
                    let pts: Vec<Pos2> = (0..=10)
                        .map(|k| {
                            let a = -0.8 + 1.6 * k as f32 / 10.0;
                            c + Vec2::new(1.5, 0.0) + Vec2::angled(a) * *rr
                        })
                        .collect();
                    let a = 0.6 + 0.4 * ((t * 3.0 + i as f32).sin() * 0.5 + 0.5);
                    p.add(egui::Shape::line(pts, Stroke::new(1.6, alpha(ink, a))));
                }
            } else {
                p.line_segment(
                    [c + Vec2::new(4.0, -4.0), c + Vec2::new(10.0, 4.0)],
                    Stroke::new(1.6, ink),
                );
                p.line_segment(
                    [c + Vec2::new(10.0, -4.0), c + Vec2::new(4.0, 4.0)],
                    Stroke::new(1.6, ink),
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

    /// The right edge of the primary work area, in points: (x, y, height).
    pub fn work_area_right() -> Option<(f32, f32, f32)> {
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
        let gap = super::GAP;
        let x = r.right as f32 / scale - super::WIDTH - gap;
        let y = r.top as f32 / scale + gap;
        let h = (r.bottom - r.top) as f32 / scale - 2.0 * gap;
        Some((x, y, h))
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
            let ex = GetWindowLongPtrW(w, GWL_EXSTYLE);
            SetWindowLongPtrW(
                w,
                GWL_EXSTYLE,
                ex | (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST) as isize,
            );
        }
        hwnd
    }

    /// While the user types into the panel it may take the keyboard.
    pub fn set_activatable(hwnd: isize, on: bool) {
        if hwnd == 0 {
            return;
        }
        let w = hwnd as HWND;
        unsafe {
            let ex = GetWindowLongPtrW(w, GWL_EXSTYLE);
            let ex = if on {
                ex & !(WS_EX_NOACTIVATE as isize)
            } else {
                ex | WS_EX_NOACTIVATE as isize
            };
            SetWindowLongPtrW(w, GWL_EXSTYLE, ex);
            if on {
                SetForegroundWindow(w);
            }
        }
    }
}
