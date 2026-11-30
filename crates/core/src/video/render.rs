//! Renders an edit list into finished videos, one per cut:
//! - `long` (16:9): the recording sped up where it waits, zoomed toward what
//!   it clicks, cursor and click ripples, cards, captions → `video.mp4`
//!   (captioned) and `video-clean.mp4` (for uploading captions separately),
//!   `video.gif`, `captions.srt/.vtt`, `chapters.txt`, `thumbnail.png`.
//! - `short` (9:16): the same edit framed around the action, captions clear
//!   of what the apps cover → `short.mp4`, `short.srt/.vtt`,
//!   `short-thumbnail.png`, `short-review.png` (the covered edges shaded).
//!
//! Narration (your takes or the draft voice) is laid over generated music
//! that ducks under it; the video holds where a line needs longer than the
//! action takes. MP4s need `ffmpeg`; the GIF is made in Rust.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use image::{RgbImage, imageops};

use super::record::Privacy;
use super::record::{Saved, load};
use super::timeline::{Moment, Timeline};
use super::{Edl, Event, FrameInfo, Insert, Line, voice};

pub const FPS: f64 = 30.0;
const GIF_WIDTH: u32 = 640;
const GIF_MAX_SECONDS: f64 = 60.0;
const AUDIO_RATE: u32 = 44_100;
/// Pause after a line before the next may start.
const LINE_GAP: f64 = 0.35;

static FONT_BYTES: &[u8] = include_bytes!("../../assets/fonts/Inter-SemiBold.ttf");

fn font() -> FontRef<'static> {
    super::brand::font_bytes()
        .and_then(|b| FontRef::try_from_slice(b).ok())
        .unwrap_or_else(|| FontRef::try_from_slice(FONT_BYTES).expect("bundled font"))
}

/// Adwaita Mono (OFL), for code and terminal scenes.
static MONO_BYTES: &[u8] = include_bytes!("../../assets/fonts/AdwaitaMono-Regular.ttf");

fn mono() -> FontRef<'static> {
    FontRef::try_from_slice(MONO_BYTES).expect("bundled mono font")
}

/// A code excerpt or a terminal session: a window with its lines in a
/// monospace font (`$ ` lines of a terminal are commands, in colour).
fn code_card(w: u32, h: u32, f: &FontRef, ins: &Insert, fade: f32) -> RgbImage {
    let mut img = background(w, h);
    let m = mono();
    let (wf, hf) = (w as f32, h as f32);
    let terminal = ins.kind == "terminal";
    let lines: Vec<&str> = ins.items.iter().flat_map(|i| i.lines()).take(30).collect();
    let longest = lines
        .iter()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(10)
        .max(30);
    // As large as fits: the longest line across, the lines down.
    let px = (wf * 0.86 / (longest as f32 * 0.6))
        .min(hf * 0.72 / (lines.len().max(1) as f32 * 1.35))
        .clamp(10.0, hf * 0.05);
    let (x0, y0) = (wf * 0.06, hf * 0.14);
    let (x1, y1) = (
        wf * 0.94,
        (y0 + px * 1.35 * lines.len() as f32 + px * 2.6).min(hf * 0.95),
    );
    for y in y0 as i64..y1 as i64 {
        for x in x0 as i64..x1 as i64 {
            blend(&mut img, x, y, [14, 12, 20], 0.92);
        }
    }
    // Window bar: three dots and the title.
    let bar = px * 1.6;
    for (k, c) in [[255u8, 95, 86], [255, 189, 46], [39, 201, 63]]
        .iter()
        .enumerate()
    {
        let (cx, cy, r) = (x0 + px * (1.0 + k as f32 * 1.2), y0 + bar / 2.0, px * 0.32);
        for yy in (cy - r) as i64..=(cy + r) as i64 {
            for xx in (cx - r) as i64..=(cx + r) as i64 {
                let d = ((xx as f32 - cx).powi(2) + (yy as f32 - cy).powi(2)).sqrt();
                if d <= r {
                    blend(&mut img, xx, yy, *c, 1.0);
                }
            }
        }
    }
    let title = if ins.title.trim().is_empty() {
        if terminal { "terminal" } else { "code" }
    } else {
        ins.title.trim()
    };
    let tpx = px * 0.8;
    draw_text(
        &mut img,
        f,
        tpx,
        (wf - text_width(f, tpx, title)) / 2.0,
        y0 + bar / 2.0 + tpx * 0.35,
        title,
        [170, 165, 190],
        1.0,
    );
    let mut y = y0 + bar + px * 1.1;
    for l in &lines {
        let (color, text) = match (terminal, l.strip_prefix("$ ")) {
            (true, Some(cmd)) => {
                draw_text(&mut img, &m, px, x0 + px, y, "$", [120, 220, 140], 1.0);
                ([235, 235, 245], cmd)
            }
            (true, None) => ([170, 170, 185], *l),
            _ => ([220, 222, 235], *l),
        };
        let x = if terminal && l.starts_with("$ ") {
            x0 + px * 2.2
        } else {
            x0 + px
        };
        draw_text(&mut img, &m, px, x, y, text, color, 1.0);
        y += px * 1.35;
        if y > y1 - px * 0.5 {
            break;
        }
    }
    fade_all(&mut img, fade);
    img
}

/// What came out.
#[derive(Debug)]
pub struct Rendered {
    /// The main MP4 (the long cut, else the short).
    pub mp4: Option<PathBuf>,
    pub gif: PathBuf,
    pub srt: PathBuf,
    /// Length of the main cut, seconds.
    pub seconds: f64,
    /// Things worth knowing (no ffmpeg, no draft voice, …), joined.
    pub note: Option<String>,
    /// Every file written.
    pub files: Vec<PathBuf>,
}

/// A caption on screen, in finished-video seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub from: f64,
    pub to: f64,
    pub text: String,
}

fn ease(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Recording second for output second `ot` (the frame shown then).
pub fn source_time(edl: &Edl, ot: f64) -> f64 {
    frame_time(edl, &Timeline::new(edl, &[]), ot)
}

fn frame_time(edl: &Edl, tl: &Timeline, ot: f64) -> f64 {
    match tl.at(ot) {
        Moment::Frame(s) => s,
        Moment::Insert(i, _) => i.at,
        Moment::Title(_) => edl.segments.first().map(|s| s.from).unwrap_or(0.0),
        Moment::End(_) => edl.segments.last().map(|s| s.to).unwrap_or(0.0),
    }
}

/// Text size for a card of this shape.
fn card_px(w: u32, h: u32) -> f32 {
    (h as f32 * 0.075).min(w as f32 * 0.085)
}

fn background(w: u32, h: u32) -> RgbImage {
    if let Some((a, b)) = super::brand::current().and_then(|b| b.gradient()) {
        // The brand's colours, darkened a little so text stays readable.
        return RgbImage::from_fn(w, h, |x, y| {
            let k = (x as f32 / w as f32 * 0.4 + y as f32 / h as f32 * 0.6).clamp(0.0, 1.0);
            image::Rgb(
                [0, 1, 2].map(|i| ((a[i] as f32 + (b[i] as f32 - a[i] as f32) * k) * 0.8) as u8),
            )
        });
    }
    let mut img = RgbImage::new(w, h);
    for y in 0..h {
        let k = y as f32 / h as f32;
        for x in 0..w {
            let d = x as f32 / w as f32 * 0.3;
            let c = [
                (24.0 + 40.0 * (k + d)) as u8,
                (22.0 + 18.0 * (k + d)) as u8,
                (34.0 + 60.0 * (k + d)) as u8,
            ];
            img.put_pixel(x, y, image::Rgb(c));
        }
    }
    img
}

fn fade_all(img: &mut RgbImage, fade: f32) {
    if fade < 1.0 {
        for p in img.pixels_mut() {
            for v in &mut p.0 {
                *v = (*v as f32 * fade.max(0.0)) as u8;
            }
        }
    }
}

/// Centered lines of text starting at `y` (a baseline); returns the next.
fn centered(img: &mut RgbImage, f: &FontRef, px: f32, y: f32, text: &str, c: [u8; 3]) -> f32 {
    let w = img.width() as f32;
    let mut y = y;
    for l in wrap(f, px, text, w * 0.84) {
        let x = (w - text_width(f, px, &l)) / 2.0;
        draw_text(img, f, px, x, y, &l, c, 1.0);
        y += px * 1.25;
    }
    y
}

/// A recap card (`/recap`): a title, a date line, big numbers with their
/// labels in a grid, and badges along the bottom. 1200×675.
pub fn recap_card(
    title: &str,
    date: &str,
    stats: &[(String, String)],
    badges: &[String],
) -> RgbImage {
    let (w, h) = (1200u32, 675u32);
    let f = font();
    let mut img = RgbImage::from_fn(w, h, |x, y| {
        let k = (x as f32 / w as f32 * 0.5 + y as f32 / h as f32 * 0.5).clamp(0.0, 1.0);
        let (a, b) = ([58.0, 40.0, 120.0], [16.0, 22.0, 54.0]);
        image::Rgb([0, 1, 2].map(|i| (a[i] + (b[i] - a[i]) * k) as u8))
    });
    draw_text(&mut img, &f, 46.0, 64.0, 96.0, title, [245, 243, 255], 1.0);
    draw_text(&mut img, &f, 24.0, 66.0, 134.0, date, [190, 180, 230], 1.0);
    // Up to 6 numbers, 3 a row.
    let (cw, ch) = (340.0f32, 150.0f32);
    for (i, (value, label)) in stats.iter().take(6).enumerate() {
        let (cx, cy) = (
            64.0 + (i % 3) as f32 * (cw + 26.0),
            180.0 + (i / 3) as f32 * (ch + 24.0),
        );
        fill_round_rect(&mut img, (cx, cy, cw, ch), 18.0, [255, 255, 255], 0.08);
        draw_text(
            &mut img,
            &f,
            58.0,
            cx + 26.0,
            cy + 78.0,
            value,
            [255, 209, 102],
            1.0,
        );
        draw_text(
            &mut img,
            &f,
            22.0,
            cx + 28.0,
            cy + 120.0,
            label,
            [220, 214, 240],
            1.0,
        );
    }
    // Badges.
    let mut x = 64.0f32;
    let y = h as f32 - 52.0;
    for b in badges.iter().take(5) {
        let tw = text_width(&f, 20.0, b) + 32.0;
        if x + tw > w as f32 - 40.0 {
            break;
        }
        fill_round_rect(
            &mut img,
            (x, y - 30.0, tw, 42.0),
            21.0,
            [255, 209, 102],
            0.9,
        );
        draw_text(&mut img, &f, 20.0, x + 16.0, y - 2.0, b, [40, 28, 70], 1.0);
        x += tw + 12.0;
    }
    img
}

/// A title or end card.
fn card(w: u32, h: u32, f: &FontRef, title: &str, sub: &str, fade: f32) -> RgbImage {
    let mut img = background(w, h);
    let px = card_px(w, h);
    let lines = wrap(f, px, title, w as f32 * 0.84).len().max(1);
    let total = lines as f32 * px * 1.25;
    let y = centered(
        &mut img,
        f,
        px,
        h as f32 / 2.0 - total / 2.0 + px,
        title,
        [245, 243, 255],
    );
    if !sub.trim().is_empty() {
        centered(&mut img, f, px * 0.5, y + px * 0.2, sub, [190, 180, 230]);
    }
    super::brand::stamp(&mut img, 0.08, 1.0);
    fade_all(&mut img, fade);
    img
}

/// A card placed into the video: `section`, `bullets` or `quote`.
fn insert_card(w: u32, h: u32, f: &FontRef, ins: &Insert, fade: f32) -> RgbImage {
    let px = card_px(w, h);
    match ins.kind.as_str() {
        "code" | "terminal" => code_card(w, h, f, ins, fade),
        "bullets" => {
            let mut img = background(w, h);
            let (wf, hf) = (w as f32, h as f32);
            let left = wf * 0.1;
            let mut y = hf * 0.18 + px;
            for l in wrap(f, px * 0.9, &ins.title, wf * 0.8) {
                draw_text(&mut img, f, px * 0.9, left, y, &l, [245, 243, 255], 1.0);
                y += px * 1.15;
            }
            y += px * 0.5;
            let bpx = px * 0.6;
            for item in ins.items.iter().take(7) {
                let lines = wrap(f, bpx, item, wf * 0.74);
                for (k, l) in lines.iter().enumerate() {
                    if k == 0 {
                        draw_text(&mut img, f, bpx, left, y, "•", [180, 140, 255], 1.0);
                    }
                    draw_text(
                        &mut img,
                        f,
                        bpx,
                        left + bpx * 1.2,
                        y,
                        l,
                        [230, 228, 245],
                        1.0,
                    );
                    y += bpx * 1.3;
                }
                y += bpx * 0.35;
                if y > hf * 0.92 {
                    break;
                }
            }
            fade_all(&mut img, fade);
            img
        }
        "quote" => {
            let text = format!("“{}”", ins.title.trim().trim_matches(['"', '“', '”']));
            let by = ins
                .items
                .first()
                .map(|b| format!("— {b}"))
                .unwrap_or_default();
            card(w, h, f, &text, &by, fade)
        }
        _ => card(
            w,
            h,
            f,
            &ins.title,
            ins.items.first().map(String::as_str).unwrap_or(""),
            fade,
        ),
    }
}

/// Fills a rounded rectangle (anti-aliased corners).
fn fill_round_rect(
    img: &mut RgbImage,
    (x0, y0, w, h): (f32, f32, f32, f32),
    r: f32,
    c: [u8; 3],
    a: f32,
) {
    let r = r.min(w / 2.0).min(h / 2.0);
    for y in y0.floor().max(0.0) as i64..(y0 + h).ceil() as i64 {
        for x in x0.floor().max(0.0) as i64..(x0 + w).ceil() as i64 {
            let (fx, fy) = (x as f32 + 0.5 - x0, y as f32 + 0.5 - y0);
            let dx = (r - fx).max(fx - (w - r)).max(0.0);
            let dy = (r - fy).max(fy - (h - r)).max(0.0);
            let cover = if dx > 0.0 && dy > 0.0 {
                (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0)
            } else {
                let edge = fx.min(w - fx).min(fy).min(h - fy);
                (edge + 0.5).clamp(0.0, 1.0)
            };
            if cover > 0.0 {
                blend(img, x, y, c, a * cover);
            }
        }
    }
}

/// The caption: a rounded pill, the words lighting up as they are said
/// (`progress`, 0–1 through the caption). Shorts keep it clear of the
/// app's overlays: above the bottom quarter and left of the right-hand
/// buttons.
fn caption(img: &mut RgbImage, f: &FontRef, text: &str, portrait: bool, progress: f32) {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let (px, max_w, center, bottom) = if portrait {
        ((w * 0.052).max(16.0), w * 0.68, w * 0.46, h * 0.72)
    } else {
        ((h * 0.040).max(16.0), w * 0.72, w / 2.0, h * 0.94)
    };
    let lines: Vec<String> = wrap(f, px, text, max_w).into_iter().take(3).collect();
    if lines.is_empty() {
        return;
    }
    let (padx, pady) = (px * 0.75, px * 0.45);
    let tw = lines
        .iter()
        .map(|l| text_width(f, px, l))
        .fold(0.0, f32::max);
    let lh = px * 1.28;
    let bh = lines.len() as f32 * lh + pady * 2.0 - (lh - px);
    let (x0, y0) = (center - tw / 2.0 - padx, bottom - bh);
    fill_round_rect(
        img,
        (x0, y0, tw + 2.0 * padx, bh),
        px * 0.55,
        [14, 12, 22],
        0.78,
    );
    // Words said so far are white; the rest a soft grey.
    let total: usize = lines
        .iter()
        .map(|l| l.chars().count())
        .sum::<usize>()
        .max(1);
    let said = (progress.clamp(0.0, 1.0) * total as f32 * 1.08) as usize;
    let space = text_width(f, px, " ");
    let mut seen = 0usize;
    let mut base = y0 + pady + px * 0.82;
    for l in &lines {
        let mut x = center - text_width(f, px, l) / 2.0;
        for word in l.split(' ') {
            let n = word.chars().count();
            let color = if seen + n / 2 <= said {
                super::brand::current()
                    .and_then(|b| b.accent())
                    .unwrap_or([255, 255, 255])
            } else {
                [196, 192, 212]
            };
            draw_text(img, f, px, x, base, word, color, 1.0);
            x += text_width(f, px, word) + space;
            seen += n + 1;
        }
        base += lh;
    }
}

/// Shades the edges a 9:16 player covers (top bar, bottom text and
/// buttons, right-hand buttons) — for checking a short by eye.
fn shade_covered(img: &mut RgbImage) {
    let (w, h) = (img.width() as i64, img.height() as i64);
    for y in 0..h {
        for x in 0..w {
            let covered = y < h / 10 || y > h * 3 / 4 || x > w * 85 / 100;
            if covered {
                blend(img, x, y, [220, 40, 60], 0.35);
            }
        }
    }
}

/// A thumbnail: a frame with the title large over a dark fade.
fn thumbnail(mut img: RgbImage, f: &FontRef, title: &str) -> RgbImage {
    let (w, h) = (img.width(), img.height());
    for y in (h * 45 / 100)..h {
        let a = (y - h * 45 / 100) as f32 / (h as f32 * 0.55);
        for x in 0..w {
            blend(&mut img, x as i64, y as i64, [12, 10, 20], a * 0.88);
        }
    }
    let px = (h as f32 * 0.09).min(w as f32 * 0.1);
    let lines: Vec<String> = wrap(f, px, title, w as f32 * 0.86)
        .into_iter()
        .take(3)
        .collect();
    let mut y = h as f32 * 0.93 - (lines.len() as f32 - 1.0) * px * 1.15;
    for l in &lines {
        draw_text(&mut img, f, px, w as f32 * 0.06, y, l, [255, 255, 255], 1.0);
        y += px * 1.15;
    }
    img
}

fn blend(img: &mut RgbImage, x: i64, y: i64, c: [u8; 3], a: f32) {
    if x < 0 || y < 0 || x >= img.width() as i64 || y >= img.height() as i64 || a <= 0.0 {
        return;
    }
    let p = img.get_pixel_mut(x as u32, y as u32);
    let a = a.clamp(0.0, 1.0);
    for (v, c) in p.0.iter_mut().zip(c) {
        *v = (*v as f32 * (1.0 - a) + c as f32 * a) as u8;
    }
}

fn text_width(f: &FontRef, px: f32, s: &str) -> f32 {
    let sf = f.as_scaled(PxScale::from(px));
    let mut w = 0.0;
    let mut prev = None;
    for ch in s.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = prev {
            w += sf.kern(p, id);
        }
        w += sf.h_advance(id);
        prev = Some(id);
    }
    w
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    img: &mut RgbImage,
    f: &FontRef,
    px: f32,
    x: f32,
    baseline: f32,
    s: &str,
    c: [u8; 3],
    alpha: f32,
) {
    let sf = f.as_scaled(PxScale::from(px));
    let mut pen = x;
    let mut prev = None;
    for ch in s.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = prev {
            pen += sf.kern(p, id);
        }
        let g = id.with_scale_and_position(PxScale::from(px), ab_glyph::point(pen, baseline));
        if let Some(o) = f.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, cov| {
                blend(
                    img,
                    b.min.x as i64 + gx as i64,
                    b.min.y as i64 + gy as i64,
                    c,
                    cov * alpha,
                );
            });
        }
        pen += sf.h_advance(id);
        prev = Some(id);
    }
}

fn wrap(f: &FontRef, px: f32, s: &str, max: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for w in s.split_whitespace() {
        let next = if cur.is_empty() {
            w.to_string()
        } else {
            format!("{cur} {w}")
        };
        if text_width(f, px, &next) > max && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            cur = w.to_string();
        } else {
            cur = next;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// The arrow cursor at (x, y), `size` ≈ its height in pixels.
fn cursor(img: &mut RgbImage, x: f64, y: f64, size: f64) {
    const ARROW: [(f64, f64); 7] = [
        (0.0, 0.0),
        (0.0, 17.0),
        (4.0, 13.0),
        (7.0, 20.0),
        (9.5, 19.0),
        (6.5, 12.0),
        (12.0, 12.0),
    ];
    let k = size / 20.0;
    let pts: Vec<(f64, f64)> = ARROW.iter().map(|(a, b)| (x + a * k, y + b * k)).collect();
    let inside = |px: f64, py: f64| {
        let mut c = false;
        let mut j = pts.len() - 1;
        for i in 0..pts.len() {
            let (xi, yi) = pts[i];
            let (xj, yj) = pts[j];
            if (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi {
                c = !c;
            }
            j = i;
        }
        c
    };
    for py in (y - 2.0) as i64..(y + 21.0 * k) as i64 {
        for px in (x - 2.0) as i64..(x + 13.0 * k) as i64 {
            let (fx, fy) = (px as f64 + 0.5, py as f64 + 0.5);
            if inside(fx, fy) {
                let edge = [(-1.5, 0.0), (1.5, 0.0), (0.0, -1.5), (0.0, 1.5)]
                    .iter()
                    .any(|(dx, dy)| !inside(fx + dx, fy + dy));
                blend(
                    img,
                    px,
                    py,
                    if edge { [20, 20, 20] } else { [255, 255, 255] },
                    1.0,
                );
            }
        }
    }
}

fn ripple(img: &mut RgbImage, x: f64, y: f64, p: f64, max_r: f64) {
    let r = 6.0 + max_r * p;
    let a = ((1.0 - p) * 0.85) as f32;
    for py in (y - r - 3.0) as i64..(y + r + 3.0) as i64 {
        for px in (x - r - 3.0) as i64..(x + r + 3.0) as i64 {
            let d = ((px as f64 - x).powi(2) + (py as f64 - y).powi(2)).sqrt();
            let on = 1.0 - ((d - r).abs() / 3.0);
            if on > 0.0 {
                blend(img, px, py, [180, 140, 255], a * on as f32);
            }
        }
    }
}

fn srt_time(t: f64) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn vtt_time(t: f64) -> String {
    srt_time(t).replace(',', ".")
}

/// Captions as SRT.
pub fn srt_of(cues: &[Cue]) -> String {
    let mut out = String::new();
    for (n, c) in cues.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            n + 1,
            srt_time(c.from),
            srt_time(c.to),
            c.text.trim()
        ));
    }
    out
}

/// Captions as WebVTT.
pub fn vtt_of(cues: &[Cue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for c in cues {
        out.push_str(&format!(
            "{} --> {}\n{}\n\n",
            vtt_time(c.from),
            vtt_time(c.to),
            c.text.trim()
        ));
    }
    out
}

/// The edit list's own captions (no narration), in finished-video time.
pub fn caption_cues(edl: &Edl, tl: &Timeline) -> Vec<Cue> {
    let mut out = Vec::new();
    for c in &edl.captions {
        let a = (0..=20)
            .map(|i| c.from + (c.to - c.from) * i as f64 / 20.0)
            .find_map(|t| tl.output_time(t));
        let b = (0..=20)
            .rev()
            .map(|i| c.from + (c.to - c.from) * i as f64 / 20.0)
            .find_map(|t| tl.output_time(t));
        if let (Some(a), Some(b)) = (a, b)
            && b > a
        {
            out.push(Cue {
                from: a,
                to: b,
                text: c.text.trim().to_string(),
            });
        }
    }
    out
}

/// Captions as SRT, in finished-video time (the edit list's captions).
pub fn srt(edl: &Edl) -> String {
    srt_of(&caption_cues(edl, &Timeline::new(edl, &[])))
}

/// A spoken line split into caption-sized pieces (≤ 10 words, broken at
/// punctuation when it can), timed by their length.
fn line_cues(text: &str, from: f64, to: f64) -> Vec<Cue> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut chunks: Vec<String> = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for w in words {
        cur.push(w);
        let ends = w.ends_with(['.', ',', ';', ':', '!', '?']);
        if cur.len() >= 10 || (ends && cur.len() >= 4) {
            chunks.push(cur.join(" "));
            cur.clear();
        }
    }
    if !cur.is_empty() {
        if cur.len() < 3
            && let Some(last) = chunks.last_mut()
        {
            last.push(' ');
            last.push_str(&cur.join(" "));
        } else {
            chunks.push(cur.join(" "));
        }
    }
    let total: usize = chunks.iter().map(|c| c.len()).sum::<usize>().max(1);
    let mut t = from;
    chunks
        .into_iter()
        .map(|c| {
            let d = (to - from) * c.len() as f64 / total as f64;
            let cue = Cue {
                from: t,
                to: t + d,
                text: c,
            };
            t += d;
            cue
        })
        .collect()
}

/// A line's audio at 44.1 kHz (None = no audio, timed by its words).
type Spoken = (Option<std::sync::Arc<Vec<f32>>>, f64);

/// Finds each line's audio: your take, else the draft voice (per
/// `edl.voice`). Problems become notes, never failures.
fn line_audio(
    dir: &Path,
    edl: &Edl,
    line: &Line,
    lang: Option<&str>,
    notes: &mut Vec<String>,
) -> Spoken {
    let take = voice::take_path(dir, &line.id);
    let mut path = None;
    if lang.is_none() && matches!(edl.voice.as_str(), "auto" | "takes") && take.is_file() {
        path = Some(take);
    } else if matches!(edl.voice.as_str(), "auto" | "draft") {
        // What the voice says (respellings applied); a translation's draft
        // is filed apart from the original's.
        let mut said = line.clone();
        said.text = edl.spoken(&line.text);
        if let Some(lang) = lang {
            said.id = format!("{}-{lang}", line.id);
        }
        match voice::draft(dir, &said, &edl.draft_voice) {
            Ok(p) => path = Some(p),
            Err(e) => {
                let n = format!("no draft voice: {e}");
                if !notes.contains(&n) {
                    notes.push(n);
                }
            }
        }
    }
    let Some(path) = path else {
        return (None, voice::estimate_seconds(&line.text));
    };
    match voice::read_wav(&path) {
        Ok(pcm) => {
            let pcm = voice::trim_silence(&pcm);
            let mut audio = voice::resample(&pcm, AUDIO_RATE);
            level(&mut audio);
            let secs = audio.len() as f64 / AUDIO_RATE as f64;
            (Some(std::sync::Arc::new(audio)), secs)
        }
        Err(e) => {
            notes.push(e);
            (None, voice::estimate_seconds(&line.text))
        }
    }
}

/// Where recording second `t` plays, or the next kept moment after it:
/// (finished-video second, kept recording second).
fn place(edl: &Edl, tl: &Timeline, t: f64) -> (f64, f64) {
    if let Some(o) = tl.output_time(t) {
        return (o, t);
    }
    match edl.segments.iter().find(|s| s.from >= t) {
        Some(s) => (tl.output_time(s.from).unwrap_or(tl.body_end()), s.from),
        None => (
            tl.body_end(),
            edl.segments.last().map(|s| s.to).unwrap_or(0.0),
        ),
    }
}

/// The edit report (`/video check`): what the render would do and what
/// looks off, without rendering — the final length, narration longer than
/// its footage, lines and zooms in cut-away parts, zooms that merge,
/// anchors not found.
pub fn check(dir: &Path) -> Result<Vec<String>, String> {
    let s = load(dir)?;
    let mut edl = s.edl.clone();
    let missing = super::resolve_anchors(&mut edl, &s.texts);
    let edl = edl.normalized(s.duration);
    let mut out = Vec::new();
    let mut warn = 0;
    // How long each line takes to say: your take, a draft already made,
    // else an estimate.
    let secs_of = |l: &Line| -> (f64, &'static str) {
        for (p, what) in [
            (voice::take_path(dir, &l.id), "your take"),
            (voice::draft_path(dir, &l.id), "draft voice"),
        ] {
            if let Ok(pcm) = voice::read_wav(&p) {
                return (pcm.seconds(), what);
            }
        }
        (voice::estimate_seconds(&l.text), "estimate")
    };
    let lines: Vec<&Line> = edl.lines.iter().filter(|l| l.in_cut("long")).collect();
    let secs: Vec<f64> = lines.iter().map(|l| secs_of(l).0).collect();
    let (holds, _) = fit(&edl, &lines, &secs);
    let tl = Timeline::new(&edl, &holds);
    let footage: f64 = edl
        .segments
        .iter()
        .map(|g| (g.to - g.from) / g.speed.max(0.01))
        .sum();
    out.push(format!(
        "length: {} (recording {}, kept footage {}, narration holds {:.1} s, cards {:.1} s)",
        clock(tl.total()),
        clock(s.duration),
        clock(footage),
        holds.iter().map(|h| h.seconds).sum::<f64>(),
        edl.inserts
            .iter()
            .filter(|i| i.kind != "hold")
            .map(|i| i.seconds)
            .sum::<f64>(),
    ));
    if tl.total() > 600.0 {
        out.push("⚠ over 10 minutes — long for a tutorial; cut or speed up waiting parts".into());
        warn += 1;
    }
    let kept = |t: f64| edl.segments.iter().any(|g| t >= g.from && t < g.to);
    for (i, l) in lines.iter().enumerate() {
        if !edl.segments.is_empty() && !kept(l.at) {
            out.push(format!(
                "⚠ line {} (at {:.1} s) is in a cut-away part: it plays at the next kept moment",
                l.id, l.at
            ));
            warn += 1;
        }
        if let Some(h) = holds.iter().find(|h| {
            let next = lines.get(i + 1).map(|n| n.at).unwrap_or(f64::INFINITY);
            h.at >= l.at && h.at <= next
        }) {
            let (sec, what) = secs_of(l);
            out.push(format!(
                "⚠ line {} takes {:.1} s ({what}) — {:.1} s more than its footage: the picture holds (shorten the line or slow that part to avoid it)",
                l.id, sec, h.seconds
            ));
            warn += 1;
        }
    }
    let mut zooms = edl.zooms.clone();
    zooms.sort_by(|a, b| a.at.total_cmp(&b.at));
    for (i, z) in zooms.iter().enumerate() {
        if !edl.segments.is_empty() && !kept(z.at) {
            out.push(format!(
                "⚠ zoom {} (at {:.1} s) is in a cut-away part — it won't show",
                i + 1,
                z.at
            ));
            warn += 1;
        }
        if let Some(n) = zooms.get(i + 1) {
            let end = z.at + z.hold + 0.3;
            if n.at - super::motion::LEAD - end < super::motion::MERGE_GAP {
                out.push(format!(
                    "· zooms {} and {} ({:.1} s, {:.1} s) merge into one held zoom that pans between them",
                    i + 1,
                    i + 2,
                    z.at,
                    n.at
                ));
            }
        }
    }
    for m in &missing {
        out.push(format!("⚠ anchor not found on the page: {m}"));
        warn += 1;
    }
    if edl.cuts.iter().any(|c| c == "short") {
        out.push("· a 9:16 short is rendered too".into());
    }
    out.push(if warn == 0 {
        "✓ nothing looks off — /video render".into()
    } else {
        format!("{warn} thing(s) to look at — /video timeline shows where; /video nudge moves a line or zoom")
    });
    Ok(out)
}

/// Holds that give every line time to be said before the next begins (and
/// before the end card): (holds, each line's start).
fn fit(edl: &Edl, lines: &[&Line], secs: &[f64]) -> (Vec<Insert>, Vec<f64>) {
    let mut holds: Vec<Insert> = Vec::new();
    for i in 0..lines.len() {
        let tl = Timeline::new(edl, &holds);
        let (start, _) = place(edl, &tl, lines[i].at);
        let need = start + secs[i] + LINE_GAP;
        let (bound, at) = match lines.get(i + 1) {
            Some(next) => place(edl, &tl, next.at),
            None => (
                tl.body_end(),
                edl.segments.last().map(|s| s.to).unwrap_or(0.0),
            ),
        };
        if bound < need {
            holds.push(Insert {
                at,
                seconds: need - bound,
                kind: "hold".into(),
                title: String::new(),
                items: Vec::new(),
            });
        }
    }
    let tl = Timeline::new(edl, &holds);
    let starts = lines.iter().map(|l| place(edl, &tl, l.at).0).collect();
    (holds, starts)
}

fn clock(t: f64) -> String {
    let s = t.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Chapters from the lines' sections (the first starts at 0:00).
pub fn chapters(lines: &[&Line], starts: &[f64]) -> Vec<(f64, String)> {
    let mut out: Vec<(f64, String)> = Vec::new();
    for (l, s) in lines.iter().zip(starts) {
        let name = l.section.trim();
        if !name.is_empty() && out.last().is_none_or(|c| c.1 != name) {
            out.push((*s, name.to_string()));
        }
    }
    if let Some(first) = out.first_mut() {
        first.0 = 0.0;
    }
    out
}

pub fn chapters_text(ch: &[(f64, String)]) -> String {
    ch.iter()
        .map(|(t, n)| format!("{} {n}\n", clock(*t)))
        .collect()
}

/// Whether YouTube turns these into chapters: at least three, the first at
/// 0:00, each at least ten seconds long.
pub fn youtube_chapters_ok(ch: &[(f64, String)]) -> bool {
    ch.len() >= 3
        && ch.first().is_some_and(|c| c.0 == 0.0)
        && ch.windows(2).all(|w| w[1].0 - w[0].0 >= 10.0)
}

/// A ready-to-paste video description: title, what it shows, chapters as
/// YouTube timestamps.
pub fn description(edl: &Edl, ch: &[(f64, String)]) -> String {
    let mut out = String::new();
    let title = edl.title.trim();
    if !title.is_empty() {
        out.push_str(title);
        out.push_str("\n\n");
    }
    for part in [edl.subtitle.trim(), edl.end_text.trim()] {
        if !part.is_empty() {
            out.push_str(part);
            out.push_str("\n\n");
        }
    }
    if youtube_chapters_ok(ch) {
        out.push_str("Chapters:\n");
        out.push_str(&chapters_text(ch));
    } else if !ch.is_empty() {
        out.push_str("In this video:\n");
        for (_, name) in ch {
            out.push_str(&format!("- {name}\n"));
        }
    }
    out
}

/// Narration over the music, which ducks while a line is said.
/// A soft click: a short, quickly fading tick.
fn click_sound() -> Vec<f32> {
    let n = (AUDIO_RATE as f64 * 0.045) as usize;
    let mut seed = 0x2545_f491u32;
    (0..n)
        .map(|i| {
            let t = i as f32 / AUDIO_RATE as f32;
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = (seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
            let tone = (std::f32::consts::TAU * 2300.0 * t).sin();
            (tone * 0.6 + noise * 0.4) * (-t * 140.0).exp() * 0.22
        })
        .collect()
}

/// Levels a narration line: about the same loudness for every line (and
/// every voice), peaks kept below clipping.
fn level(audio: &mut [f32]) {
    let rms = (audio.iter().map(|v| v * v).sum::<f32>() / audio.len().max(1) as f32).sqrt();
    if rms < 1e-4 {
        return;
    }
    let peak = audio.iter().fold(0f32, |m, v| m.max(v.abs()));
    let gain = (0.12 / rms).min(0.92 / peak.max(1e-4)).clamp(0.25, 8.0);
    for v in audio.iter_mut() {
        *v *= gain;
    }
}

fn mix_audio(
    edl: &Edl,
    dir: &Path,
    placed: &[(f64, std::sync::Arc<Vec<f32>>)],
    clicks: &[f64],
    total: f64,
) -> Vec<i16> {
    let n = ((total + 0.2) * AUDIO_RATE as f64) as usize;
    let music = if edl.music.trim().eq_ignore_ascii_case("auto") {
        super::music::ambient(total + 0.2)
    } else {
        Vec::new()
    };
    let _ = dir;
    let mut voice_track = vec![0f32; n];
    let mut active = vec![false; n];
    for (start, audio) in placed {
        let s0 = (start * AUDIO_RATE as f64) as usize;
        for (k, v) in audio.iter().enumerate() {
            if let Some(slot) = voice_track.get_mut(s0 + k) {
                *slot += v * 0.95;
                active[s0 + k] = true;
            }
        }
    }
    if edl.click_sounds {
        let tick = click_sound();
        for c in clicks {
            let s0 = (c * AUDIO_RATE as f64) as usize;
            for (k, v) in tick.iter().enumerate() {
                if let Some(slot) = voice_track.get_mut(s0 + k) {
                    *slot += v;
                }
            }
        }
    }
    // Smooth ducking: 1.0 → 0.35 over ~0.25 s.
    let k = 1.0 / (0.25 * AUDIO_RATE as f32);
    let mut g = 1.0f32;
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let target = if active[i] { 0.35 } else { 1.0 };
        g += (target - g) * k * 4.0;
        let ml = music.get(i * 2).copied().unwrap_or(0) as f32 / 32768.0;
        let mr = music.get(i * 2 + 1).copied().unwrap_or(0) as f32 / 32768.0;
        let v = voice_track[i];
        out.push(((ml * g + v).clamp(-1.0, 1.0) * 32767.0) as i16);
        out.push(((mr * g + v).clamp(-1.0, 1.0) * 32767.0) as i16);
    }
    out
}

/// An ffmpeg process taking raw RGB frames on stdin, with `audio` (our
/// mix) and/or a music file mixed in.
/// H.264 encoders to try, best first: (ffmpeg name, its settings).
const HW_CODECS: &[(&str, &[&str])] = &[
    (
        "h264_videotoolbox",
        &["-c:v", "h264_videotoolbox", "-b:v", "12M", "-allow_sw", "1"],
    ),
    (
        "h264_nvenc",
        &[
            "-c:v",
            "h264_nvenc",
            "-preset",
            "p5",
            "-rc",
            "vbr",
            "-cq",
            "21",
            "-b:v",
            "0",
        ],
    ),
    ("h264_qsv", &["-c:v", "h264_qsv", "-global_quality", "22"]),
    (
        "h264_amf",
        &[
            "-c:v", "h264_amf", "-quality", "quality", "-rc", "cqp", "-qp_i", "20", "-qp_p", "22",
        ],
    ),
];

const SOFTWARE_CODEC: (&str, &[&str]) = (
    "libx264",
    &["-c:v", "libx264", "-preset", "veryfast", "-crf", "20"],
);

/// The H.264 encoder for this machine: a hardware one (NVENC, QuickSync,
/// VideoToolbox, AMF) when ffmpeg has it and a short test encode works,
/// else libx264. `DCODE_AI_ENCODER=libx264` (or a name) picks one. Found
/// once per run.
fn video_codec(bin: &Path) -> (&'static str, &'static [&'static str]) {
    static PICKED: std::sync::OnceLock<(&'static str, &'static [&'static str])> =
        std::sync::OnceLock::new();
    *PICKED.get_or_init(|| {
        let wanted = std::env::var("DCODE_AI_ENCODER").unwrap_or_default();
        if matches!(wanted.as_str(), "libx264" | "software" | "cpu") {
            return SOFTWARE_CODEC;
        }
        let listed = Command::new(bin)
            .args(["-hide_banner", "-encoders"])
            .stdin(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let works = |args: &[&str]| {
            Command::new(bin)
                .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
                .arg("testsrc2=s=640x360:r=30:d=0.5")
                .args(args)
                .args(["-pix_fmt", "yuv420p", "-f", "null", "-"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        HW_CODECS
            .iter()
            .filter(|(name, _)| wanted.is_empty() || wanted == *name)
            .find(|(name, args)| listed.contains(name) && works(args))
            .copied()
            .unwrap_or(SOFTWARE_CODEC)
    })
}

fn encoder(
    bin: &Path,
    (w, h): (u32, u32),
    fps: f64,
    audio: Option<&Path>,
    music_file: Option<&Path>,
    total: f64,
    out: &Path,
) -> Option<Child> {
    let mut cmd = Command::new(bin);
    cmd.args([
        "-y",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
    ])
    .args([
        "-s",
        &format!("{w}x{h}"),
        "-r",
        &format!("{fps}"),
        "-i",
        "-",
    ]);
    if let Some(a) = audio {
        cmd.arg("-i").arg(a);
    }
    if let Some(m) = music_file {
        cmd.args(["-stream_loop", "-1", "-i"]).arg(m);
    }
    let fade_at = (total - 2.5).max(0.0);
    let aac = ["-c:a", "aac", "-b:a", "160k"];
    match (audio.is_some(), music_file.is_some()) {
        (true, false) => {
            cmd.args(["-map", "0:v", "-map", "1:a"]).args(aac);
        }
        (false, true) => {
            cmd.args([
                "-filter_complex",
                &format!("[1:a]volume=0.3,afade=t=in:d=1,afade=t=out:st={fade_at:.2}:d=2.5[a]"),
                "-map",
                "0:v",
                "-map",
                "[a]",
            ])
            .args(aac);
        }
        (true, true) => {
            cmd.args([
                "-filter_complex",
                &format!(
                    "[2:a]volume=0.12,afade=t=in:d=1,afade=t=out:st={fade_at:.2}:d=2.5[m];\
[1:a][m]amix=inputs=2:duration=first:normalize=0[a]"
                ),
                "-map",
                "0:v",
                "-map",
                "[a]",
            ])
            .args(aac);
        }
        (false, false) => {}
    }
    cmd.args(["-t", &format!("{total:.3}")])
        .args(video_codec(bin).1)
        .args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"])
        .arg(out)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    cmd.spawn().ok()
}

struct Enc {
    child: Child,
    stdin: Option<std::process::ChildStdin>,
    out: PathBuf,
    failed: bool,
}

impl Enc {
    fn start(child: Option<Child>, out: PathBuf) -> Option<Self> {
        let mut child = child?;
        let stdin = child.stdin.take();
        Some(Self {
            child,
            stdin,
            out,
            failed: false,
        })
    }
    fn frame(&mut self, img: &RgbImage) {
        if let Some(s) = self.stdin.as_mut()
            && !self.failed
            && s.write_all(img.as_raw()).is_err()
        {
            self.failed = true;
        }
    }
    fn finish(mut self) -> Result<PathBuf, String> {
        drop(self.stdin.take());
        let o = self.child.wait_with_output().map_err(|e| e.to_string())?;
        if o.status.success() && !self.failed {
            Ok(self.out)
        } else {
            Err(format!(
                "ffmpeg failed: {}",
                String::from_utf8_lossy(&o.stderr)
                    .lines()
                    .last()
                    .unwrap_or("error")
            ))
        }
    }
}

/// The recording's frames, decoded on demand (the last two kept, for
/// dissolves between stills). One per drawing thread.
struct Frames<'a> {
    dir: &'a Path,
    frames: &'a [FrameInfo],
    first: &'a RgbImage,
    size: (u32, u32),
    cache: Vec<(usize, std::sync::Arc<RgbImage>)>,
}

impl<'a> Frames<'a> {
    fn fresh(&self) -> Frames<'a> {
        Frames {
            dir: self.dir,
            frames: self.frames,
            first: self.first,
            size: self.size,
            cache: Vec::new(),
        }
    }

    fn index(&self, s: f64) -> usize {
        self.frames
            .partition_point(|fr| fr.t <= s)
            .saturating_sub(1)
    }

    fn ratio(&self, idx: usize) -> f64 {
        let fr = &self.frames[idx];
        if fr.css_w > 0.0 {
            self.size.0 as f64 / fr.css_w
        } else {
            1.0
        }
    }

    fn image(&mut self, idx: usize) -> std::sync::Arc<RgbImage> {
        if let Some((_, img)) = self.cache.iter().find(|c| c.0 == idx) {
            return img.clone();
        }
        let (sw, sh) = self.size;
        let img = image::open(self.dir.join("raw").join(&self.frames[idx].file))
            .map(|i| i.to_rgb8())
            .unwrap_or_else(|_| {
                self.cache
                    .last()
                    .map(|c| (*c.1).clone())
                    .unwrap_or_else(|| self.first.clone())
            });
        let img = if img.dimensions() == (sw, sh) {
            img
        } else {
            imageops::resize(&img, sw, sh, imageops::FilterType::Triangle)
        };
        let img = std::sync::Arc::new(img);
        if self.cache.len() >= 2 {
            self.cache.remove(0);
        }
        self.cache.push((idx, img.clone()));
        img
    }
}

/// Everything a cut draws from.
struct Scene<'a> {
    edl: &'a Edl,
    clicks: Vec<&'a Event>,
    /// Clicks and typing with the element's size, for highlights.
    targets: Vec<&'a Event>,
    /// Keys pressed (recording second, key), for keycap badges.
    presses: Vec<(f64, String)>,
    /// When each marked action's page went away: (action time, end).
    ends: Vec<(f64, f64)>,
    privacy: &'a [Privacy],
    /// Stills mode: the camera drifts over each still, stills dissolve.
    stills: bool,
    duration: f64,
    /// A portrait frame's backdrop (with the title), by size.
    backdrops: std::sync::Mutex<HashMap<(u32, u32), RgbImage>>,
    /// The camera: scale and centre (CSS pixels) over recording time.
    camera: super::motion::Track,
    /// The cursor, smoothed.
    cursor: Option<super::motion::Track>,
    /// Backgrounds with the shadow baked in, by size.
    canvases: std::sync::Mutex<HashMap<(u32, u32), RgbImage>>,
    /// The recording's folder (for a background image).
    dir: &'a Path,
    /// The presenter's camera frames, if any.
    webcam: Option<Cam>,
}

/// Webcam frames extracted from the clip: `cam/000001.jpg`… at [`CAM_FPS`].
struct Cam {
    dir: PathBuf,
    count: usize,
    offset: f64,
    /// Pauses the clip ran through: (recording second, seconds).
    cuts: Vec<[f64; 2]>,
    corner: String,
    size: f64,
    circle: bool,
}

const CAM_FPS: f64 = 15.0;

/// Extracts the webcam clip's frames once (again when the clip changes).
fn webcam_frames(dir: &Path, edl: &Edl, notes: &mut Vec<String>) -> Option<Cam> {
    let cam = edl.webcam.as_ref()?;
    let clip = if Path::new(&cam.file).is_absolute() {
        PathBuf::from(&cam.file)
    } else {
        dir.join(&cam.file)
    };
    if !clip.is_file() {
        notes.push(format!("webcam clip {} not found", clip.display()));
        return None;
    }
    let out = dir.join("cam");
    let stamp = out.join(".from");
    let key = format!(
        "{}:{:?}",
        clip.display(),
        std::fs::metadata(&clip).and_then(|m| m.modified()).ok()
    );
    if std::fs::read_to_string(&stamp).ok().as_deref() != Some(key.as_str()) {
        let Some(bin) = super::ffmpeg() else {
            notes.push("the webcam needs ffmpeg — /video setup".into());
            return None;
        };
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).ok()?;
        let ok = std::process::Command::new(bin)
            .args(["-loglevel", "error", "-y", "-i"])
            .arg(&clip)
            .args(["-vf", &format!("fps={CAM_FPS},scale=-2:360"), "-q:v", "4"])
            .arg(out.join("%06d.jpg"))
            .stdin(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            notes.push("couldn't read the webcam clip".into());
            return None;
        }
        let _ = std::fs::write(&stamp, &key);
    }
    let count = std::fs::read_dir(&out)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jpg"))
        .count();
    (count > 0).then(|| Cam {
        dir: out,
        count,
        offset: cam.offset,
        cuts: cam.cuts.clone(),
        corner: cam.corner.clone(),
        size: cam.size.clamp(0.1, 0.5),
        circle: cam.shape != "rounded",
    })
}

/// The presenter bubble at recording second `s`, in a corner of `img`.
fn draw_cam(img: &mut RgbImage, cam: &Cam, s: f64) {
    // The clip kept running through pauses the video leaves out.
    let skipped: f64 = cam.cuts.iter().filter(|c| c[0] <= s).map(|c| c[1]).sum();
    let i = ((s - cam.offset + skipped) * CAM_FPS).floor();
    if i < 0.0 {
        return;
    }
    let i = (i as usize).min(cam.count - 1) + 1;
    let Ok(pic) = image::open(cam.dir.join(format!("{i:06}.jpg"))) else {
        return;
    };
    let pic = pic.to_rgb8();
    let (w, h) = img.dimensions();
    let d = ((h as f64 * cam.size) as u32).max(16);
    // Cover a d×d square from the middle of the clip.
    let k = (d as f64 / pic.width() as f64).max(d as f64 / pic.height() as f64);
    let (rw, rh) = (
        ((pic.width() as f64 * k).ceil() as u32).max(d),
        ((pic.height() as f64 * k).ceil() as u32).max(d),
    );
    let big = imageops::resize(&pic, rw, rh, imageops::FilterType::Triangle);
    let sq = imageops::crop_imm(&big, (rw - d) / 2, (rh - d) / 2, d, d).to_image();
    let m = (h as f64 * 0.035) as i64;
    let (x0, y0) = match cam.corner.as_str() {
        "top-left" => (m, m),
        "top-right" => (w as i64 - d as i64 - m, m),
        "bottom-left" => (m, h as i64 - d as i64 - m),
        _ => (w as i64 - d as i64 - m, h as i64 - d as i64 - m),
    };
    let r = d as f64 / 2.0;
    let corner_r = if cam.circle { r } else { d as f64 * 0.12 };
    let ring = (d as f64 * 0.025).max(2.0);
    for y in 0..d {
        for x in 0..d {
            let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
            // Distance outside the rounded square (a circle when the corner
            // radius is half the size).
            let qx = (corner_r - fx).max(fx - (d as f64 - corner_r)).max(0.0);
            let qy = (corner_r - fy).max(fy - (d as f64 - corner_r)).max(0.0);
            let out = (qx * qx + qy * qy).sqrt() - corner_r;
            let cover = (0.5 - out).clamp(0.0, 1.0) as f32;
            if cover <= 0.0 {
                continue;
            }
            // A thin white ring at the edge.
            let c = if out > -ring {
                [255, 255, 255]
            } else {
                sq.get_pixel(x, y).0
            };
            blend(img, x0 + x as i64, y0 + y as i64, c, cover);
        }
    }
}

impl Scene<'_> {
    /// When the page an action at `t` happened on went away.
    fn end_of(&self, t: f64) -> f64 {
        self.ends
            .iter()
            .find(|(at, _)| *at == t)
            .map(|(_, e)| *e)
            .unwrap_or(f64::INFINITY)
    }

    /// Boxes to pixelate at second `s` (CSS pixels): what was private just
    /// before and just after (the page changes between the two), and the
    /// edit list's own.
    fn blur_at(&self, s: f64) -> Vec<[f64; 4]> {
        let mut out: Vec<[f64; 4]> = Vec::new();
        if self.edl.privacy && !self.privacy.is_empty() {
            let i = self.privacy.partition_point(|p| p.t <= s);
            if i > 0 {
                out.extend(&self.privacy[i - 1].boxes);
            }
            if let Some(next) = self.privacy.get(i)
                && next.t - s < 5.0
            {
                out.extend(&next.boxes);
            }
            if i == 0 && out.is_empty() {
                // Before the first look: what it found then.
                out.extend(&self.privacy[0].boxes);
            }
        }
        out.extend(
            self.edl
                .blur
                .iter()
                .filter(|b| s >= b.from && s <= b.to)
                .map(|b| [b.x, b.y, b.w, b.h]),
        );
        out
    }
}

/// Pixelates a box (pixels) of `img`.
fn pixelate(img: &mut RgbImage, x: f64, y: f64, w: f64, h: f64) {
    let (iw, ih) = (img.width() as i64, img.height() as i64);
    let pad = 3.0;
    let (x0, y0) = (
        ((x - pad).floor() as i64).max(0),
        ((y - pad).floor() as i64).max(0),
    );
    let (x1, y1) = (
        ((x + w + pad).ceil() as i64).min(iw),
        ((y + h + pad).ceil() as i64).min(ih),
    );
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let block = ((iw as f64 / 110.0).max(6.0)) as i64;
    let mut by = y0;
    while by < y1 {
        let mut bx = x0;
        while bx < x1 {
            let (ex, ey) = ((bx + block).min(x1), (by + block).min(y1));
            let mut sum = [0u64; 3];
            let mut n = 0u64;
            for yy in by..ey {
                for xx in bx..ex {
                    let p = img.get_pixel(xx as u32, yy as u32).0;
                    for c in 0..3 {
                        sum[c] += p[c] as u64;
                    }
                    n += 1;
                }
            }
            let avg = image::Rgb([
                (sum[0] / n.max(1)) as u8,
                (sum[1] / n.max(1)) as u8,
                (sum[2] / n.max(1)) as u8,
            ]);
            for yy in by..ey {
                for xx in bx..ex {
                    img.put_pixel(xx as u32, yy as u32, avg);
                }
            }
            bx += block;
        }
        by += block;
    }
}

/// Outlines a box (pixels) and dims everything else by `dim` (0–1).
fn spotlight(img: &mut RgbImage, (x, y, w, h): (f64, f64, f64, f64), weight: f32) {
    if weight <= 0.0 {
        return;
    }
    let (iw, ih) = (img.width() as i64, img.height() as i64);
    let pad = 6.0;
    let (x0, y0, x1, y1) = (x - pad, y - pad, x + w + pad, y + h + pad);
    let dim = 0.07 * weight;
    let line = (iw as f64 / 400.0).max(2.0);
    for py in 0..ih {
        for px in 0..iw {
            let (fx, fy) = (px as f64 + 0.5, py as f64 + 0.5);
            let inside = fx >= x0 && fx <= x1 && fy >= y0 && fy <= y1;
            if !inside {
                blend(img, px, py, [10, 8, 20], dim);
            } else {
                let edge = (fx - x0).min(x1 - fx).min(fy - y0).min(y1 - fy);
                if edge < line {
                    blend(img, px, py, [167, 139, 250], 0.95 * weight);
                }
            }
        }
    }
}

/// A vertical frame: the page at full width in the upper middle, the title
/// above it, room for captions below — the usual layout of a short.
fn compose_portrait(sc: &Scene, fr: &mut Frames, s: f64, w: u32, h: u32, shutter: f64) -> RgbImage {
    let (sw, sh) = fr.size;
    let fh = ((w as f64 * sh as f64 / sw as f64) as u32 / 2 * 2).clamp(2, h);
    let inner = compose(sc, fr, s, w, fh, shutter);
    let mut out = {
        let mut cache = sc.backdrops.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .entry((w, h))
            .or_insert_with(|| {
                let mut bg = background(w, h);
                let f = font();
                let px = w as f32 * 0.07;
                let title = sc.edl.title.trim();
                if !title.is_empty() {
                    let lines = wrap(&f, px, title, w as f32 * 0.86).len().min(3) as f32;
                    let top = h as f32 * 0.4 - fh as f32 / 2.0;
                    let y = (top - lines * px * 1.25 - px * 0.6).max(px * 1.2) + px;
                    centered(&mut bg, &f, px, y, title, [245, 243, 255]);
                }
                bg
            })
            .clone()
    };
    let y0 = ((h as f64 * 0.4 - fh as f64 / 2.0).max(0.0)) as i64;
    imageops::overlay(&mut out, &inner, 0, y0);
    out
}

/// The camera's resting view for a content box (CSS pixels): scale and
/// centre. Fits the box's width with a margin; may crop some of a tall
/// box's height; never past 1.6×.
fn frame_box([x, y, w, h]: [f64; 4], css_w: f64, css_h: f64) -> [f64; 3] {
    if w <= 0.0 || h <= 0.0 {
        return [1.0, css_w / 2.0, css_h / 2.0];
    }
    let by_w = css_w / (w * 1.08);
    let by_h = css_h / (h * 1.08) * 1.35;
    let scale = by_w.min(by_h).clamp(1.0, 1.6);
    // Small gains aren't worth the crop.
    if scale < 1.08 {
        return [1.0, css_w / 2.0, css_h / 2.0];
    }
    // Keep the top of the content in view when it is taller than the view.
    let view_h = css_h / scale;
    let cy = if h > view_h {
        y + view_h / 2.0
    } else {
        y + h / 2.0
    };
    [scale, x + w / 2.0, cy]
}

/// When the picture changes a lot (more than a third of it, on small
/// grey thumbnails) within `within` seconds after `t`: another page came
/// in. The first such frame's time.
fn change_after(dir: &Path, frames: &[FrameInfo], t: f64, within: f64) -> Option<f64> {
    let thumb = |f: &FrameInfo| {
        image::open(dir.join("raw").join(&f.file))
            .ok()
            .map(|i| i.thumbnail_exact(48, 27).to_luma8())
    };
    let i0 = frames.partition_point(|f| f.t <= t).checked_sub(1)?;
    let a = thumb(&frames[i0])?;
    for f in frames[i0 + 1..].iter().take_while(|f| f.t <= t + within) {
        let Some(b) = thumb(f) else { continue };
        let changed = a
            .pixels()
            .zip(b.pixels())
            .filter(|(p, q)| (p.0[0] as i32 - q.0[0] as i32).abs() > 40)
            .count();
        if changed * 3 > (48 * 27) {
            return Some(f.t);
        }
    }
    None
}

/// Stills mode: whether a still was taken shortly before an action at `t`
/// (within 2 s — the still taken once the element was scrolled into view);
/// then `Some(time of the next still, if any)`.
fn still_before(frames: &[FrameInfo], t: f64) -> Option<Option<f64>> {
    let i = frames.iter().rposition(|f| f.t <= t + 0.05)?;
    (t - frames[i].t < 2.0).then(|| frames.get(i + 1).map(|f| f.t))
}

/// The camera's view of the source at second `s`: crop rectangle (source
/// pixels) for an output of aspect `aspect`.
fn view_rect(sc: &Scene, fr: &Frames, idx: usize, s: f64, aspect: f64) -> (f64, f64, f64, f64) {
    let (sw, sh) = fr.size;
    let ratio = fr.ratio(idx);
    let (bw, bh) = if sw as f64 / sh as f64 > aspect {
        (sh as f64 * aspect, sh as f64)
    } else {
        (sw as f64, sw as f64 / aspect)
    };
    let [scale, cx, cy] = sc.camera.at(s);
    // Stills: a slow push-in over each still, so a still never looks frozen.
    let drift = if sc.stills {
        let t0 = fr.frames[idx].t;
        let t1 = fr
            .frames
            .get(idx + 1)
            .map(|f| f.t)
            .unwrap_or(sc.duration)
            .max(t0 + 0.5);
        1.0 + 0.05 * ease((s - t0) / (t1 - t0))
    } else {
        1.0
    };
    let scale = (scale * drift).max(1.0);
    let cw = (bw / scale).clamp(2.0, sw as f64);
    let ch = (bh / scale).clamp(2.0, sh as f64);
    let x0 = (cx * ratio - cw / 2.0).clamp(0.0, sw as f64 - cw);
    let y0 = (cy * ratio - ch / 2.0).clamp(0.0, sh as f64 - ch);
    (x0, y0, cw, ch)
}

/// The recording at second `s`, framed for a `w`×`h` output: private parts
/// pixelated, the camera (spring-smoothed zoom and pan, motion blur while it
/// moves; in stills mode a slow drift and dissolves), the highlighted
/// element, cursor and click ripples. `shutter`: recording seconds one
/// output frame spans (for motion blur).
fn compose(sc: &Scene, fr: &mut Frames, s: f64, w: u32, h: u32, shutter: f64) -> RgbImage {
    let (sw, sh) = fr.size;
    if h > w && sw > sh {
        return compose_portrait(sc, fr, s, w, h, shutter);
    }
    let idx = fr.index(s);
    let ratio = fr.ratio(idx);
    let base = fr.image(idx);
    let blur = sc.blur_at(s);
    // Stills: dissolve from the previous still over the first 0.35 s.
    let dissolve = if sc.stills && idx > 0 {
        let k = (s - fr.frames[idx].t) / 0.35;
        (0.0..1.0).contains(&k).then_some(ease(k) as f32)
    } else {
        None
    };
    let src: std::borrow::Cow<RgbImage> = if blur.is_empty() && dissolve.is_none() {
        std::borrow::Cow::Borrowed(&*base)
    } else {
        let mut img = (*base).clone();
        if let Some(k) = dissolve {
            let prev = fr.image(idx - 1);
            for (p, q) in img.pixels_mut().zip(prev.pixels()) {
                for c in 0..3 {
                    p.0[c] = (q.0[c] as f32 * (1.0 - k) + p.0[c] as f32 * k) as u8;
                }
            }
        }
        for [x, y, bw, bh] in &blur {
            pixelate(&mut img, x * ratio, y * ratio, bw * ratio, bh * ratio);
        }
        std::borrow::Cow::Owned(img)
    };
    let aspect = w as f64 / h as f64;
    let (x0, y0, cw, ch) = view_rect(sc, fr, idx, s, aspect);
    let crop = |x0: f64, y0: f64, cw: f64, ch: f64| -> RgbImage {
        let view = imageops::crop_imm(
            &*src,
            x0.round() as u32,
            y0.round() as u32,
            (cw.round() as u32).max(1),
            (ch.round() as u32).max(1),
        )
        .to_image();
        if view.dimensions() == (w, h) {
            view
        } else {
            imageops::resize(&view, w, h, imageops::FilterType::Triangle)
        }
    };
    let mut img = crop(x0, y0, cw, ch);
    // Motion blur: while the camera moves, average the view across the
    // frame's shutter.
    // Not on stills: a still is sharp; blurring it while the camera moves
    // only smears the text.
    if sc.edl.motion_blur && !sc.stills && shutter > 0.0 {
        // Five looks across the shutter, averaged: a streak, not a double.
        let a = view_rect(sc, fr, idx, s - shutter * 0.5, aspect);
        let b = view_rect(sc, fr, idx, s + shutter * 0.5, aspect);
        let moved = (a.0 - b.0)
            .abs()
            .max((a.1 - b.1).abs())
            .max((a.2 - b.2).abs())
            .max((a.3 - b.3).abs());
        if moved * (w as f64 / cw) > 1.5 {
            let mut acc: Vec<u32> = img.as_raw().iter().map(|&v| v as u32).collect();
            for k in [-0.5, -0.25, 0.25, 0.5] {
                let r = view_rect(sc, fr, idx, s + shutter * k, aspect);
                let v = crop(r.0, r.1, r.2, r.3);
                for (a, b) in acc.iter_mut().zip(v.as_raw()) {
                    *a += *b as u32;
                }
            }
            for (p, a) in img.iter_mut().zip(acc) {
                *p = (a / 5) as u8;
            }
        }
    }
    let k = w as f64 / cw;
    let to_out = |px: f64, py: f64| ((px * ratio - x0) * k, (py * ratio - y0) * k);
    if sc.edl.highlight
        && let Some((e, wgt)) = sc
            .targets
            .iter()
            .filter_map(|e| {
                let d = s - e.t;
                if s >= sc.end_of(e.t) {
                    return None;
                }
                let wgt = if (-0.5..0.0).contains(&d) {
                    ease((d + 0.5) / 0.5)
                } else if (0.0..1.6).contains(&d) {
                    1.0
                } else if (1.6..2.0).contains(&d) {
                    1.0 - ease((d - 1.6) / 0.4)
                } else {
                    0.0
                };
                (wgt > 0.0).then_some((*e, wgt))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
    {
        let (cx, cy) = (e.x.unwrap_or(0.0), e.y.unwrap_or(0.0));
        let (ew, eh) = (e.w.unwrap_or(0.0), e.h.unwrap_or(0.0));
        let (ax, ay) = to_out(cx - ew / 2.0, cy - eh / 2.0);
        let (bx, by) = to_out(cx + ew / 2.0, cy + eh / 2.0);
        // Not for elements filling most of the frame.
        if (bx - ax) < w as f64 * 0.8 && (by - ay) < h as f64 * 0.8 {
            spotlight(&mut img, (ax, ay, bx - ax, by - ay), wgt as f32);
        }
    }
    for c in &sc.edl.callouts {
        let d = s - c.at;
        if d < 0.0 || d >= c.seconds || s >= sc.end_of(c.at) {
            continue;
        }
        let alpha = (ease(d / 0.25) * ease((c.seconds - d) / 0.25)) as f32;
        let (ox, oy) = to_out(c.x, c.y);
        let scale = ratio * k;
        draw_callout(
            &mut img,
            c,
            (ox, oy),
            (c.w * scale, c.h * scale),
            (w.min(h) as f64 / 720.0).max(0.6),
            alpha,
        );
    }
    if sc.edl.cursor {
        let unit = (w.min(h) as f64 / 720.0).max(0.6);
        let mut pressed = 1.0;
        for c in &sc.clicks {
            let p = (s - c.t) / 0.5;
            if (0.0..1.0).contains(&p) && s < sc.end_of(c.t) {
                let (ox, oy) = to_out(c.x.unwrap_or(0.0), c.y.unwrap_or(0.0));
                ripple(&mut img, ox, oy, p, 40.0 * unit);
            }
            // A quick press: the cursor dips as it clicks.
            let d = (s - c.t).abs();
            if d < 0.12 {
                pressed = 0.82 + 0.18 * (d / 0.12);
            }
        }
        if let Some(track) = &sc.cursor {
            let [px, py, _] = track.at(s);
            let (ox, oy) = to_out(px, py);
            cursor(&mut img, ox, oy, 40.0 * unit * pressed);
        }
    }
    img
}

/// The footage on its background: padding, rounded corners and a soft
/// shadow, the way screen-recording editors frame a recording.
fn on_canvas(sc: &Scene, inner_of: impl FnOnce(u32, u32) -> RgbImage, w: u32, h: u32) -> RgbImage {
    let bg = sc.edl.background.trim();
    if bg.is_empty() || bg.eq_ignore_ascii_case("none") || sc.edl.padding <= 0.0 {
        return inner_of(w, h);
    }
    let pad = sc.edl.padding;
    let iw = ((w as f64 * (1.0 - 2.0 * pad)) as u32 / 2 * 2).max(2);
    let ih = ((h as f64 * (1.0 - 2.0 * pad)) as u32 / 2 * 2).max(2);
    let (ox, oy) = ((w - iw) / 2, (h - ih) / 2);
    let radius = (h as f64 * 0.018).max(4.0);
    let mut out = {
        let mut cache = sc.canvases.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .entry((w, h))
            .or_insert_with(|| canvas(bg, sc.dir, w, h, (ox, oy, iw, ih), radius))
            .clone()
    };
    let inner = inner_of(iw, ih);
    // Paste with rounded corners (anti-aliased).
    for y in 0..ih {
        for x in 0..iw {
            let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
            let dx = (radius - fx).max(fx - (iw as f64 - radius)).max(0.0);
            let dy = (radius - fy).max(fy - (ih as f64 - radius)).max(0.0);
            let cover = if dx > 0.0 && dy > 0.0 {
                (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0)
            } else {
                1.0
            };
            if cover > 0.0 {
                let c = inner.get_pixel(x, y).0;
                blend(&mut out, (ox + x) as i64, (oy + y) as i64, c, cover as f32);
            }
        }
    }
    out
}

/// The background with the recording's shadow baked in.
fn canvas(
    bg: &str,
    dir: &Path,
    w: u32,
    h: u32,
    (ox, oy, iw, ih): (u32, u32, u32, u32),
    radius: f64,
) -> RgbImage {
    let mut img = if let Some(hex) = bg.strip_prefix('#')
        && hex.len() == 6
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        RgbImage::from_pixel(w, h, image::Rgb([(v >> 16) as u8, (v >> 8) as u8, v as u8]))
    } else if !bg.eq_ignore_ascii_case("gradient")
        && let Ok(pic) = image::open(if Path::new(bg).is_absolute() {
            PathBuf::from(bg)
        } else {
            dir.join(bg)
        })
    {
        // Cover the frame.
        let pic = pic.to_rgb8();
        let k = (w as f64 / pic.width() as f64).max(h as f64 / pic.height() as f64);
        let (rw, rh) = (
            (pic.width() as f64 * k).ceil() as u32,
            (pic.height() as f64 * k).ceil() as u32,
        );
        let big = imageops::resize(&pic, rw, rh, imageops::FilterType::Triangle);
        imageops::crop_imm(&big, (rw - w) / 2, (rh - h) / 2, w, h).to_image()
    } else {
        // A calm diagonal gradient, violet to deep blue, with a soft glow.
        RgbImage::from_fn(w, h, |x, y| {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let d = (u * 0.6 + v * 0.4).clamp(0.0, 1.0);
            let glow = (1.0 - ((u - 0.3).powi(2) + (v - 0.2).powi(2)).sqrt() * 1.6).max(0.0);
            let (c0, c1) = match super::brand::current().and_then(|b| b.gradient()) {
                Some((a, b)) => (a.map(|v| v as f32), b.map(|v| v as f32)),
                None => ([76.0, 52.0, 140.0], [24.0, 34.0, 82.0]),
            };
            image::Rgb(
                [0, 1, 2]
                    .map(|i| (c0[i] + (c1[i] - c0[i]) * d + glow * 40.0).clamp(0.0, 255.0) as u8),
            )
        })
    };
    // Soft shadow: a darkened rounded rectangle, spread and offset a little.
    let spread = (h as f64 * 0.03).max(6.0);
    let drop = h as f64 * 0.012;
    let (x0, y0) = (ox as f64, oy as f64 + drop);
    let (x1, y1) = (x0 + iw as f64, y0 + ih as f64);
    let ys = ((y0 - spread).max(0.0) as u32)..((y1 + spread).min(h as f64) as u32);
    for y in ys {
        for x in ((x0 - spread).max(0.0) as u32)..((x1 + spread).min(w as f64) as u32) {
            let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
            // Distance outside the rounded rectangle.
            let qx = (x0 + radius - fx).max(fx - (x1 - radius)).max(0.0);
            let qy = (y0 + radius - fy).max(fy - (y1 - radius)).max(0.0);
            let d = (qx * qx + qy * qy).sqrt() - radius;
            let a = if d <= 0.0 {
                0.45
            } else {
                0.45 * (1.0 - d / spread).max(0.0).powi(2)
            };
            if a > 0.0 {
                blend(&mut img, x as i64, y as i64, [0, 0, 0], a as f32);
            }
        }
    }
    img
}

/// Mixes `b` into `a` by `k` (0 = a, 1 = b).
fn crossfade(mut a: RgbImage, b: &RgbImage, k: f32) -> RgbImage {
    let k = k.clamp(0.0, 1.0);
    for (p, q) in a.pixels_mut().zip(b.pixels()) {
        for c in 0..3 {
            p.0[c] = (p.0[c] as f32 * (1.0 - k) + q.0[c] as f32 * k) as u8;
        }
    }
    a
}

/// Seconds of a crossfade between a card and the footage.
const XFADE: f64 = 0.45;
/// Seconds of the dissolve over a jump between kept stretches.
const CUT_FADE: f64 = 0.3;
/// Seconds a pressed key stays on screen.
const KEY_BADGE_SECONDS: f64 = 1.4;
/// Callout colour.
const CALLOUT: [u8; 3] = [255, 92, 56];

/// Keycaps for a key press (`Ctrl+Shift+P` → three caps), bottom centre,
/// pressed down for a moment, then fading out.
fn key_badge(img: &mut RgbImage, f: &FontRef, key: &str, since: f64) {
    let (w, h) = img.dimensions();
    let px = (h as f32 * 0.04).clamp(14.0, 48.0);
    let alpha = (ease(since / 0.12) * ease((KEY_BADGE_SECONDS - since) / 0.3)) as f32;
    if alpha <= 0.0 {
        return;
    }
    let caps: Vec<&str> = if key == "+" {
        vec!["+"]
    } else {
        key.split('+')
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .collect()
    };
    let pad = px * 0.55;
    let gap = px * 0.6;
    let widths: Vec<f32> = caps
        .iter()
        .map(|c| text_width(f, px, c).max(px * 0.9) + pad * 2.0)
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + gap * (caps.len().saturating_sub(1)) as f32;
    let cap_h = px * 1.9;
    // Pressed: the caps sit a little lower for the first moment.
    let dip = if since < 0.15 { px * 0.08 } else { 0.0 };
    let y = h as f32 * 0.74 + dip;
    let mut x = (w as f32 - total) / 2.0;
    for (i, (c, cw)) in caps.iter().zip(&widths).enumerate() {
        // Shadow, the cap's side, its top.
        fill_round_rect(
            img,
            (x, y + px * 0.18, *cw, cap_h),
            px * 0.4,
            [10, 12, 18],
            0.35 * alpha,
        );
        fill_round_rect(
            img,
            (x, y + px * 0.1 - dip, *cw, cap_h),
            px * 0.4,
            [58, 62, 74],
            0.95 * alpha,
        );
        fill_round_rect(
            img,
            (x, y - dip, *cw, cap_h - px * 0.12),
            px * 0.4,
            [32, 35, 44],
            0.95 * alpha,
        );
        let tw = text_width(f, px, c);
        draw_text(
            img,
            f,
            px,
            x + (cw - tw) / 2.0,
            y - dip + cap_h * 0.66,
            c,
            [240, 242, 248],
            alpha,
        );
        x += cw;
        if i + 1 < caps.len() {
            // On a small dark disc, so it shows on light and dark footage.
            let d = px * 0.95;
            fill_round_rect(
                img,
                (x + (gap - d) / 2.0, y + (cap_h - d) / 2.0, d, d),
                d / 2.0,
                [32, 35, 44],
                0.85 * alpha,
            );
            let pw = text_width(f, px * 0.8, "+");
            draw_text(
                img,
                f,
                px * 0.8,
                x + (gap - pw) / 2.0,
                y + cap_h / 2.0 + px * 0.28,
                "+",
                [240, 242, 248],
                alpha,
            );
            x += gap;
        }
    }
}

/// A round brush stroke from `a` to `b`.
fn stroke(img: &mut RgbImage, a: (f64, f64), b: (f64, f64), width: f64, c: [u8; 3], alpha: f32) {
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let r = width / 2.0;
    let x0 = (a.0.min(b.0) - r - 1.0).floor() as i64;
    let x1 = (a.0.max(b.0) + r + 1.0).ceil() as i64;
    let y0 = (a.1.min(b.1) - r - 1.0).floor() as i64;
    let y1 = (a.1.max(b.1) + r + 1.0).ceil() as i64;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            // Distance from the point to the segment.
            let t = if len > 0.0 {
                (((px - a.0) * (b.0 - a.0) + (py - a.1) * (b.1 - a.1)) / (len * len))
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (qx, qy) = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
            let dist = ((px - qx).powi(2) + (py - qy).powi(2)).sqrt();
            let cover = (r + 0.5 - dist).clamp(0.0, 1.0) as f32;
            if cover > 0.0 {
                blend(img, x, y, c, alpha * cover);
            }
        }
    }
}

/// One callout at output point `(x, y)` (a box of `size` around it).
fn draw_callout(
    img: &mut RgbImage,
    c: &super::Callout,
    (x, y): (f64, f64),
    (bw, bh): (f64, f64),
    unit: f64,
    alpha: f32,
) {
    let f = font();
    let px = (22.0 * unit) as f32;
    let line = 5.0 * unit;
    let (w, h) = img.dimensions();
    // Words in a pill at `(lx, ly)` (top-left), kept on screen.
    let label = |img: &mut RgbImage, lx: f64, ly: f64| {
        if c.text.trim().is_empty() {
            return;
        }
        let tw = text_width(&f, px, c.text.trim()) as f64;
        let (pw, ph) = (tw + 28.0 * unit, px as f64 * 1.8);
        let lx = lx.clamp(4.0, (w as f64 - pw - 4.0).max(4.0));
        let ly = ly.clamp(4.0, (h as f64 - ph - 4.0).max(4.0));
        fill_round_rect(
            img,
            (lx as f32, ly as f32, pw as f32, ph as f32),
            (ph / 2.0) as f32,
            CALLOUT,
            0.95 * alpha,
        );
        draw_text(
            img,
            &f,
            px,
            (lx + 14.0 * unit) as f32,
            (ly + ph * 0.68) as f32,
            c.text.trim(),
            [255, 255, 255],
            alpha,
        );
    };
    match c.shape.as_str() {
        "box" => {
            let (bw, bh) = (bw.max(40.0 * unit), bh.max(28.0 * unit));
            let (l, t, r, b) = (x - bw / 2.0, y - bh / 2.0, x + bw / 2.0, y + bh / 2.0);
            for (a, z) in [
                ((l, t), (r, t)),
                ((r, t), (r, b)),
                ((r, b), (l, b)),
                ((l, b), (l, t)),
            ] {
                stroke(img, a, z, line, CALLOUT, alpha);
            }
            label(img, l, t - px as f64 * 2.2);
        }
        "label" => {
            stroke(img, (x, y), (x, y), 12.0 * unit, CALLOUT, alpha);
            label(img, x + 14.0 * unit, y - px as f64 * 0.9);
        }
        _ => {
            // From up-left (or the other side near an edge) to the point.
            let dx = if x > w as f64 * 0.3 { -1.0 } else { 1.0 };
            let dy = if y > h as f64 * 0.3 { -1.0 } else { 1.0 };
            let tail = (x + dx * 120.0 * unit, y + dy * 80.0 * unit);
            let tip = (x + dx * 8.0 * unit, y + dy * 6.0 * unit);
            stroke(img, tail, tip, line, CALLOUT, alpha);
            let ang = (tip.1 - tail.1).atan2(tip.0 - tail.0);
            for side in [-0.5f64, 0.5] {
                let a = ang + std::f64::consts::PI + side;
                let end = (tip.0 + a.cos() * 22.0 * unit, tip.1 + a.sin() * 22.0 * unit);
                stroke(img, tip, end, line, CALLOUT, alpha);
            }
            let lx = if dx < 0.0 {
                tail.0 - text_width(&f, px, c.text.trim()) as f64 - 28.0 * unit
            } else {
                tail.0
            };
            label(img, lx, tail.1 - px as f64 * 0.9 + dy * 18.0 * unit);
        }
    }
}

/// The frame at finished-video second `ot`, without captions: the
/// footage on its background, cards crossfading into and out of it.
fn frame_at(
    sc: &Scene,
    tl: &Timeline,
    fr: &mut Frames,
    f: &FontRef,
    ot: f64,
    w: u32,
    h: u32,
) -> RgbImage {
    let edl = sc.edl;
    let fps_step = 1.0 / FPS;
    // The recording seconds one output frame spans (for motion blur).
    let shutter = |s: f64| match tl.at(ot + fps_step) {
        Moment::Frame(n) if n > s => (n - s).min(0.5),
        _ => 0.0,
    };
    let footage = |fr: &mut Frames, s: f64, sh: f64| -> RgbImage {
        let mut img = if h > w {
            compose(sc, fr, s, w, h, sh)
        } else {
            on_canvas(sc, |iw, ih| compose(sc, fr, s, iw, ih, sh), w, h)
        };
        if let Some(cam) = &sc.webcam {
            draw_cam(&mut img, cam, s);
        }
        if edl.key_badges
            && let Some((t, key)) = sc
                .presses
                .iter()
                .rev()
                .find(|(t, _)| s >= *t && s < t + KEY_BADGE_SECONDS)
        {
            key_badge(&mut img, f, key, s - t);
        }
        super::brand::stamp(&mut img, 0.055, 0.85);
        img
    };
    let first_s = edl.segments.first().map(|s| s.from).unwrap_or(0.0);
    let last_s = edl.segments.last().map(|s| s.to).unwrap_or(0.0);
    match tl.at(ot) {
        Moment::Title(l) => {
            let len = super::TITLE_SECONDS;
            // In from black, out by crossfading into the footage.
            let c = card(
                w,
                h,
                f,
                &edl.title,
                &edl.subtitle,
                (l / 0.35).min(1.0) as f32,
            );
            if l > len - XFADE {
                let k = ease((l - (len - XFADE)) / XFADE) as f32;
                crossfade(c, &footage(fr, first_s, 0.0), k)
            } else {
                c
            }
        }
        Moment::End(l) => {
            let len = super::END_SECONDS;
            let c = card(
                w,
                h,
                f,
                &edl.end_text,
                "",
                ((len - l) / 0.5).min(1.0) as f32,
            );
            if l < XFADE {
                let k = ease(l / XFADE) as f32;
                crossfade(footage(fr, last_s, 0.0), &c, k)
            } else {
                c
            }
        }
        Moment::Frame(s) => match tl.after_cut(ot) {
            Some((before, since)) if edl.cut_fades && since < CUT_FADE => {
                let from = footage(fr, (before - 0.02).max(0.0), 0.0);
                crossfade(
                    from,
                    &footage(fr, s, shutter(s)),
                    ease(since / CUT_FADE) as f32,
                )
            }
            _ => footage(fr, s, shutter(s)),
        },
        Moment::Insert(i, _) if i.kind == "hold" => footage(fr, i.at, 0.0),
        Moment::Insert(i, l) => {
            let c = insert_card(w, h, f, i, 1.0);
            if l < XFADE {
                crossfade(footage(fr, i.at, 0.0), &c, ease(l / XFADE) as f32)
            } else if l > i.seconds - XFADE {
                let k = ease((l - (i.seconds - XFADE)) / XFADE) as f32;
                crossfade(c, &footage(fr, i.at, 0.0), k)
            } else {
                c
            }
        }
    }
}

/// A grid of frames from the video (12), to check it at a glance.
fn contact_sheet(frames: &[RgbImage]) -> Option<RgbImage> {
    let first = frames.first()?;
    let (tw, th) = (
        320u32,
        (320.0 * first.height() as f64 / first.width() as f64) as u32,
    );
    let cols = 4u32;
    let rows = (frames.len() as u32).div_ceil(cols);
    let gap = 6;
    let mut sheet = RgbImage::from_pixel(
        cols * (tw + gap) + gap,
        rows * (th + gap) + gap,
        image::Rgb([20, 18, 28]),
    );
    for (i, f) in frames.iter().enumerate() {
        let t = imageops::resize(f, tw, th, imageops::FilterType::Triangle);
        let (c, r) = (i as u32 % cols, i as u32 / cols);
        imageops::overlay(
            &mut sheet,
            &t,
            (gap + c * (tw + gap)) as i64,
            (gap + r * (th + gap)) as i64,
        );
    }
    Some(sheet)
}

/// One cut, rendered.
struct CutOut {
    mp4: Option<PathBuf>,
    gif: Option<PathBuf>,
    srt: PathBuf,
    seconds: f64,
    files: Vec<PathBuf>,
}

/// How to render.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// A quick low-resolution draft (`preview.mp4`): long cut, 480 px,
    /// 12 fps, no GIF, no clean master.
    pub preview: bool,
    /// A translation (`translations.<lang>`): `video.<lang>.mp4`,
    /// `captions.<lang>.srt`.
    pub lang: Option<String>,
}

/// File names for one cut of one render.
struct Names {
    video: String,
    caps: String,
    gif: bool,
    clean: bool,
    extras: bool,
}

#[allow(clippy::too_many_arguments)]
fn render_cut(
    dir: &Path,
    cut: &str,
    sc: &Scene,
    fr: &mut Frames,
    spoken: &HashMap<String, Spoken>,
    names: &Names,
    fps: f64,
    notes: &mut Vec<String>,
    progress: &dyn Fn(String),
) -> Result<CutOut, String> {
    use rayon::prelude::*;
    let edl = sc.edl;
    let portrait = cut == "short";
    let (sw, sh) = fr.size;
    let (w, h) = if portrait {
        match edl.width {
            1080.. => (1080, 1920),
            720.. => (720, 1280),
            _ => (360, 640),
        }
    } else {
        let w = edl.width.min(sw) / 2 * 2;
        (
            w,
            ((w as f64 * sh as f64 / sw as f64) as u32 / 2 * 2).max(2),
        )
    };
    let f = font();
    let lines: Vec<&Line> = edl.lines.iter().filter(|l| l.in_cut(cut)).collect();
    let secs: Vec<f64> = lines
        .iter()
        .map(|l| spoken.get(&l.id).map(|s| s.1).unwrap_or(0.0))
        .collect();
    let (holds, starts) = fit(edl, &lines, &secs);
    let tl = Timeline::new(edl, &holds);
    let total = tl.total();
    let cues: Vec<Cue> = if lines.is_empty() {
        caption_cues(edl, &tl)
    } else {
        lines
            .iter()
            .zip(&starts)
            .zip(&secs)
            .flat_map(|((l, s), d)| line_cues(&l.text, *s, s + d))
            .collect()
    };
    let mut files = Vec::new();

    // Audio: narration over (ducked) generated music.
    let placed: Vec<(f64, std::sync::Arc<Vec<f32>>)> = lines
        .iter()
        .zip(&starts)
        .filter_map(|(l, s)| spoken.get(&l.id)?.0.clone().map(|a| (*s, a)))
        .collect();
    let music = edl.music.trim();
    let auto_music = music.eq_ignore_ascii_case("auto");
    let music_file = (!music.is_empty() && !auto_music && !music.eq_ignore_ascii_case("none"))
        .then(|| {
            let p = if Path::new(music).is_absolute() {
                PathBuf::from(music)
            } else {
                dir.join(music)
            };
            if !p.is_file() {
                notes.push(format!("music file {} not found — no music", p.display()));
            }
            p
        })
        .filter(|p| p.is_file());
    let ffmpeg = super::ffmpeg();
    let audio_path = dir.join(format!("{}-audio.wav", names.video));
    let clicks: Vec<f64> = sc
        .clicks
        .iter()
        .filter_map(|c| tl.output_time(c.t))
        .collect();
    let has_clicks = edl.click_sounds && !clicks.is_empty();
    let audio = if ffmpeg.is_some() && (auto_music || !placed.is_empty() || has_clicks) {
        super::music::write_wav(&audio_path, &mix_audio(edl, dir, &placed, &clicks, total))
            .map_err(|e| e.to_string())?;
        Some(audio_path.as_path())
    } else {
        None
    };
    let mut captioned = ffmpeg.as_ref().and_then(|bin| {
        let out = dir.join(format!("{}.mp4", names.video));
        Enc::start(
            encoder(bin, (w, h), fps, audio, music_file.as_deref(), total, &out),
            out,
        )
    });
    let mut clean = ffmpeg
        .as_ref()
        .filter(|_| !portrait && edl.clean_master && names.clean)
        .and_then(|bin| {
            let out = dir.join(format!("{}-clean.mp4", names.video));
            Enc::start(
                encoder(bin, (w, h), fps, audio, music_file.as_deref(), total, &out),
                out,
            )
        });
    if ffmpeg.is_some() && captioned.is_none() {
        notes.push("ffmpeg couldn't start".into());
    }
    if let Some(bin) = ffmpeg.as_ref()
        && captioned.is_some()
    {
        let (name, _) = video_codec(bin);
        if name != SOFTWARE_CODEC.0 {
            notes.push(format!("encoded on the GPU ({name})"));
        }
    }

    let make_gif = names.gif;
    let gif_every = (fps / 10.0).round().max(1.0) as usize;
    let gw = GIF_WIDTH.min(w) / 2 * 2;
    let gh = ((gw as f64 * h as f64 / w as f64) as u32).max(2);
    // GIF frames, with how many times each repeats (unchanged ones merge).
    let mut gif_frames: Vec<(Vec<u8>, u16)> = Vec::new();
    let n = (total * fps).ceil() as usize;
    let began = std::time::Instant::now();
    let mut last_pct = 0;
    let mut review: Option<RgbImage> = None;
    let mut contact: Vec<RgbImage> = Vec::new();
    let contact_every = (n / 12).max(1);
    // Frames are drawn on every core, a batch at a time, and written in order.
    const BATCH: usize = 16;
    let want_clean = clean.is_some();
    let mut i0 = 0;
    while i0 < n {
        let batch: Vec<usize> = (i0..(i0 + BATCH).min(n)).collect();
        let drawn: Vec<(Option<RgbImage>, RgbImage)> = batch
            .par_iter()
            .map_init(
                || fr.fresh(),
                |frl, &i| {
                    let ot = i as f64 / fps;
                    let img = frame_at(sc, &tl, frl, &f, ot, w, h);
                    let plain = want_clean.then(|| img.clone());
                    let mut img = img;
                    if let Some(c) = cues.iter().find(|c| ot >= c.from && ot < c.to) {
                        let progress = ((ot - c.from) / (c.to - c.from).max(0.01)) as f32;
                        caption(&mut img, &f, &c.text, portrait, progress);
                    }
                    (plain, img)
                },
            )
            .collect();
        for (&i, (plain, img)) in batch.iter().zip(drawn) {
            let ot = i as f64 / fps;
            if let (Some(e), Some(p)) = (clean.as_mut(), plain.as_ref()) {
                e.frame(p);
            }
            if let Some(e) = captioned.as_mut() {
                e.frame(&img);
            }
            if portrait && review.is_none() && i >= n / 2 {
                review = Some(img.clone());
            }
            if names.extras && i % contact_every == contact_every / 2 && contact.len() < 12 {
                contact.push(img.clone());
            }
            if make_gif && i % gif_every == 0 && ot <= GIF_MAX_SECONDS {
                let g = if (gw, gh) != (w, h) {
                    imageops::resize(&img, gw, gh, imageops::FilterType::Triangle)
                } else {
                    img
                }
                .into_raw();
                match gif_frames.last_mut() {
                    Some((prev, k)) if *prev == g => *k += 1,
                    _ => gif_frames.push((g, 1)),
                }
            }
            let pct = i * 100 / n.max(1);
            if pct >= last_pct + 5 {
                last_pct = pct;
                // Time left from the pace so far.
                let spent = began.elapsed().as_secs_f64();
                let left = if i > 0 {
                    spent * (n - i) as f64 / i as f64
                } else {
                    0.0
                };
                progress(format!(
                    "rendering the {cut} cut… {pct}% · about {} left",
                    if left >= 60.0 {
                        format!("{}m {:02}s", left as u64 / 60, left as u64 % 60)
                    } else {
                        format!("{}s", left.ceil() as u64)
                    }
                ));
            }
        }
        i0 += BATCH;
    }
    let mut mp4 = None;
    if let Some(e) = captioned {
        match e.finish() {
            Ok(p) => {
                files.push(p.clone());
                mp4 = Some(p);
            }
            Err(e) => notes.push(e),
        }
    }
    if let Some(e) = clean {
        match e.finish() {
            Ok(p) => files.push(p),
            Err(e) => notes.push(e),
        }
    }
    let _ = std::fs::remove_file(&audio_path);

    let mut gif = None;
    if make_gif {
        progress("making the GIF…".into());
        let p = dir.join(format!("{}.gif", names.video));
        let file = std::fs::File::create(&p).map_err(|e| e.to_string())?;
        let mut enc = gif::Encoder::new(std::io::BufWriter::new(file), gw as u16, gh as u16, &[])
            .map_err(|e| e.to_string())?;
        let _ = enc.set_repeat(gif::Repeat::Infinite);
        let step = (100.0 * gif_every as f64 / fps) as u16;
        for (rgb, k) in &gif_frames {
            let mut g = gif::Frame::from_rgb_speed(gw as u16, gh as u16, rgb, 20);
            g.delay = step.saturating_mul(*k);
            enc.write_frame(&g).map_err(|e| e.to_string())?;
        }
        files.push(p.clone());
        gif = Some(p);
    }
    let srt_path = dir.join(format!("{}.srt", names.caps));
    std::fs::write(&srt_path, srt_of(&cues)).map_err(|e| e.to_string())?;
    let vtt_path = dir.join(format!("{}.vtt", names.caps));
    std::fs::write(&vtt_path, vtt_of(&cues)).map_err(|e| e.to_string())?;
    files.push(srt_path.clone());
    files.push(vtt_path);
    if !names.extras {
        return Ok(CutOut {
            mp4,
            gif,
            srt: srt_path,
            seconds: total,
            files,
        });
    }
    let ch = chapters(&lines, &starts);
    if !portrait && !ch.is_empty() {
        let p = dir.join("chapters.txt");
        std::fs::write(&p, chapters_text(&ch)).map_err(|e| e.to_string())?;
        files.push(p);
    }
    if !portrait && names.extras {
        let p = dir.join("description.txt");
        std::fs::write(&p, description(edl, &ch)).map_err(|e| e.to_string())?;
        files.push(p);
    }
    if let Some(sheet) = contact_sheet(&contact) {
        let p = dir.join(if portrait {
            "short-contact.png"
        } else {
            "contact.png"
        });
        sheet.save(&p).map_err(|e| e.to_string())?;
        files.push(p);
    }

    // Thumbnail: the first zoomed action (or the middle), title over it.
    let s = edl
        .zooms
        .first()
        .map(|z| z.at + 0.3)
        .unwrap_or_else(|| frame_time(edl, &tl, total / 2.0));
    let (tw, th) = if portrait { (720, 1280) } else { (1280, 720) };
    let thumb_title = if edl.title.trim().is_empty() {
        edl.end_text.as_str()
    } else {
        edl.title.as_str()
    };
    // A short's frame already carries the title above the page.
    let t = if portrait {
        compose(sc, fr, s, tw, th, 0.0)
    } else {
        thumbnail(compose(sc, fr, s, tw, th, 0.0), &f, thumb_title)
    };
    let tp = dir.join(if portrait {
        "short-thumbnail.png"
    } else {
        "thumbnail.png"
    });
    t.save(&tp).map_err(|e| e.to_string())?;
    files.push(tp);
    if let Some(mut r) = review {
        shade_covered(&mut r);
        let rp = dir.join("short-review.png");
        r.save(&rp).map_err(|e| e.to_string())?;
        files.push(rp);
    }
    Ok(CutOut {
        mp4,
        gif,
        srt: srt_path,
        seconds: total,
        files,
    })
}

/// Renders `<dir>/edl.json`: every cut it asks for, with narration,
/// captions, chapters and thumbnails. Blocking; `progress` gets a few
/// status lines.
pub fn render(dir: &Path, progress: impl Fn(String)) -> Result<Rendered, String> {
    render_with(dir, &Options::default(), progress)
}

/// [`render`] with options: a quick preview, or a translation.
pub fn render_with(
    dir: &Path,
    opts: &Options,
    progress: impl Fn(String),
) -> Result<Rendered, String> {
    let Saved {
        frames,
        events,
        duration,
        edl,
        mode,
        privacy,
        focus,
        texts,
        ..
    } = load(dir)?;
    // Lines and zooms anchored to text on the page get their times first.
    let mut edl = edl;
    let unanchored = super::resolve_anchors(&mut edl, &texts);
    let mut edl = edl.normalized(duration);
    // The brand kit, for this render.
    let brand = super::brand::file_for(dir).and_then(|f| super::brand::load(&f).ok());
    if let Some(b) = &brand {
        if edl.subtitle.trim().is_empty() && !b.intro.trim().is_empty() {
            edl.subtitle = b.intro.clone();
        }
        if edl.end_text.trim().is_empty() && !b.outro.trim().is_empty() {
            edl.end_text = b.outro.clone();
        }
    }
    struct Unset;
    impl Drop for Unset {
        fn drop(&mut self) {
            super::brand::set(None);
        }
    }
    super::brand::set(brand);
    let _unset = Unset;
    if let Some(lang) = &opts.lang {
        edl = edl.in_language(lang).ok_or_else(|| {
            format!("no `{lang}` translation in the edit list — /video translate {lang}")
        })?;
    }
    if opts.preview {
        edl.width = edl.width.min(480);
        edl.cuts = vec!["long".into()];
    }
    if frames.is_empty() {
        return Err("the recording has no frames".into());
    }
    let first = image::open(dir.join("raw").join(&frames[0].file))
        .map_err(|e| e.to_string())?
        .to_rgb8();
    let mut fr = Frames {
        dir,
        frames: &frames,
        size: first.dimensions(),
        first: &first,
        cache: Vec::new(),
    };
    let stills = mode == super::record::Mode::Stills;
    // Stills: a click is marked only on the still taken just before it (the
    // element in view, where it was clicked) — never on an older still where
    // the page sat elsewhere, nor on the page the click opened.
    let shown = |t: f64| !stills || still_before(&frames, t).is_some();
    let unmarked = if stills {
        events
            .iter()
            .filter(|e| matches!(e.kind.as_str(), "click" | "type") && e.x.is_some() && !shown(e.t))
            .count()
    } else {
        0
    };
    // Any mode: a marker or zoom lets go when the picture changes a lot
    // (the click opened another page).
    let page_change = |t: f64| change_after(dir, &frames, t, 2.4);
    let marked: Vec<&Event> = events
        .iter()
        .filter(|e| matches!(e.kind.as_str(), "click" | "type") && e.x.is_some() && shown(e.t))
        .collect();
    let ends: Vec<(f64, f64)> = marked
        .iter()
        .map(|e| (e.t, page_change(e.t).unwrap_or(f64::INFINITY)))
        .collect();
    // The page's size in CSS pixels.
    let css_w = frames
        .iter()
        .map(|f| f.css_w)
        .find(|w| *w > 0.0)
        .unwrap_or(first.width() as f64);
    let css_h = css_w * first.height() as f64 / first.width() as f64;
    // Where the camera rests: the main content, framed (auto-frame), else
    // the whole page.
    let rest = {
        let boxes: Vec<(f64, [f64; 3])> = if edl.autoframe {
            focus
                .iter()
                .map(|f| (f.t, frame_box(f.b, css_w, css_h)))
                .collect()
        } else {
            Vec::new()
        };
        move |t: f64| -> [f64; 3] {
            boxes
                .iter()
                .rev()
                .find(|(ft, _)| *ft <= t + 0.3)
                .or(boxes.first())
                .map(|(_, v)| *v)
                .unwrap_or([1.0, css_w / 2.0, css_h / 2.0])
        }
    };
    let mut cam_notes = Vec::new();
    let webcam = webcam_frames(dir, &edl, &mut cam_notes);
    let sc = Scene {
        edl: &edl,
        clicks: marked
            .iter()
            .copied()
            .filter(|e| e.kind == "click")
            .collect(),
        targets: marked
            .iter()
            .copied()
            .filter(|e| e.w.is_some_and(|w| w > 0.0))
            .collect(),
        presses: events
            .iter()
            .filter(|e| e.kind == "press" && !e.label.trim().is_empty() && shown(e.t))
            .map(|e| (e.t, e.label.trim().to_string()))
            .collect(),
        ends,
        privacy: &privacy,
        stills,
        duration,
        backdrops: Default::default(),
        camera: {
            // A zoom holds while its page shows, then lets go as the next
            // page comes in.
            let mut e = edl.clone();
            e.zooms.retain_mut(|z| {
                if stills {
                    match still_before(&frames, z.at) {
                        Some(Some(n)) => z.hold = z.hold.min((n - z.at - 0.3).max(0.4)),
                        Some(None) => {}
                        None => return false,
                    }
                }
                if let Some(c) = page_change(z.at) {
                    z.hold = z.hold.min((c - z.at - 0.3).max(0.4));
                }
                true
            });
            super::motion::camera(&e, rest, duration + 1.0)
        },
        cursor: super::motion::cursor(
            &events
                .iter()
                .filter(|e| shown(e.t))
                .filter_map(|e| Some((e.t, e.x?, e.y?)))
                .collect::<Vec<_>>(),
            duration + 1.0,
        ),
        canvases: Default::default(),
        dir,
        webcam,
    };
    let mut notes: Vec<String> = cam_notes;
    if !unanchored.is_empty() {
        notes.push(format!(
            "anchors not found on the page (kept at their times): {}",
            unanchored.join(", ")
        ));
    }
    if unmarked > 0 {
        notes.push(format!(
            "{unmarked} click(s) have no still just before them (recorded before v1.0.74), so they \
are not marked or zoomed — /video redo <step> re-records one step"
        ));
    }
    let mut spoken: HashMap<String, Spoken> = HashMap::new();
    if !edl.lines.is_empty() && edl.voice != "none" {
        progress(format!("voicing {} lines…", edl.lines.len()));
    }
    for l in &edl.lines {
        let s = if edl.voice == "none" {
            (None, voice::estimate_seconds(&l.text))
        } else {
            line_audio(dir, &edl, l, opts.lang.as_deref(), &mut notes)
        };
        spoken.insert(l.id.clone(), s);
    }
    let fps = if opts.preview { 12.0 } else { FPS };
    let mut main: Option<CutOut> = None;
    let mut files = Vec::new();
    for (k, cut) in edl.cuts.iter().enumerate() {
        let short = cut == "short";
        let names = match (&opts.lang, opts.preview) {
            (_, true) => Names {
                video: "preview".into(),
                caps: "preview".into(),
                gif: false,
                clean: false,
                extras: false,
            },
            (Some(lang), _) => Names {
                video: format!("{}.{lang}", if short { "short" } else { "video" }),
                caps: format!("{}.{lang}", if short { "short" } else { "captions" }),
                gif: false,
                clean: false,
                extras: false,
            },
            (None, _) => Names {
                video: if short { "short" } else { "video" }.into(),
                caps: if short { "short" } else { "captions" }.into(),
                gif: k == 0,
                clean: true,
                extras: true,
            },
        };
        let out = render_cut(
            dir, cut, &sc, &mut fr, &spoken, &names, fps, &mut notes, &progress,
        )?;
        files.extend(out.files.iter().cloned());
        if main.is_none() {
            main = Some(out);
        }
    }
    let main = main.ok_or("no cuts to render")?;
    if super::ffmpeg().is_none() {
        notes.push("no ffmpeg, so no MP4, voice or music — `/video setup` downloads it (or install ffmpeg), then `/video render`".into());
    }
    if opts.lang.is_none() && !opts.preview {
        std::fs::write(
            dir.join("render.json"),
            serde_json::json!({
                "seconds": main.seconds,
                "files": files.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy()).collect::<Vec<_>>(),
                "notes": notes,
            })
            .to_string(),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(Rendered {
        mp4: main.mp4,
        gif: main.gif.unwrap_or_else(|| dir.join("video.gif")),
        srt: main.srt,
        seconds: main.seconds,
        note: (!notes.is_empty()).then(|| {
            let mut seen = std::collections::HashSet::new();
            notes.retain(|n| seen.insert(n.clone()));
            notes.join("; ")
        }),
        files,
    })
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;

#[cfg(test)]
mod look {
    use super::*;

    /// Writes sample frames to $DCODE_AI_LOOK (a folder) to eyeball the
    /// look: a card, a zoomed click with cursor, ripple and caption.
    #[test]
    #[ignore]
    fn sample_frames() {
        let Ok(out) = std::env::var("DCODE_AI_LOOK") else {
            return;
        };
        let f = font();
        let mut page = RgbImage::from_pixel(1280, 720, image::Rgb([248, 248, 252]));
        for y in 0..60 {
            for x in 0..1280 {
                page.put_pixel(x, y, image::Rgb([60, 64, 90]));
            }
        }
        draw_text(
            &mut page,
            &f,
            28.0,
            30.0,
            40.0,
            "Acme Projects",
            [255, 255, 255],
            1.0,
        );
        for y in 300..350 {
            for x in 540..740 {
                page.put_pixel(x, y, image::Rgb([90, 80, 220]));
            }
        }
        draw_text(
            &mut page,
            &f,
            22.0,
            565.0,
            333.0,
            "Create project",
            [255, 255, 255],
            1.0,
        );
        let c = card(
            1280,
            720,
            &f,
            "Creating a project in Acme",
            "a 30-second tour",
            1.0,
        );
        c.save(format!("{out}/card.png")).unwrap();
        let (scale, x, y) = (1.6, 640.0, 325.0);
        let cw = 1280.0 / scale;
        let ch = 720.0 / scale;
        let x0 = (x - cw / 2.0_f64).clamp(0.0, 1280.0 - cw);
        let y0 = (y - ch / 2.0_f64).clamp(0.0, 720.0 - ch);
        let view = imageops::crop_imm(&page, x0 as u32, y0 as u32, cw as u32, ch as u32).to_image();
        let mut img = imageops::resize(&view, 1280, 720, imageops::FilterType::Triangle);
        let k = 1280.0 / cw;
        ripple(&mut img, (640.0 - x0) * k, (325.0 - y0) * k, 0.4, 28.0);
        cursor(&mut img, (640.0 - x0) * k, (325.0 - y0) * k, 26.0);
        caption(
            &mut img,
            &f,
            "Click “Create project” to start a new one",
            false,
            0.5,
        );
        img.save(format!("{out}/zoom.png")).unwrap();
    }

    /// Renders the recording in `$DCODE_AI_RENDER_DIR` (a copy of a real
    /// one), for looking at the result: `cargo test --release -- --ignored
    /// render_a_folder`.
    #[test]
    #[ignore]
    fn render_a_folder() {
        let Ok(dir) = std::env::var("DCODE_AI_RENDER_DIR") else {
            return;
        };
        let r = render(Path::new(&dir), |p| eprintln!("{p}")).unwrap();
        eprintln!("{:?} · {:.1}s · note: {:?}", r.mp4, r.seconds, r.note);
    }
}

/// A recording's edit as a time bar for the terminal (`/video timeline`):
/// what is kept (and how fast), zooms, narration lines and cards, `cols`
/// wide; then each line and zoom with its time.
pub fn timeline_view(dir: &Path, cols: usize) -> Result<Vec<String>, String> {
    let s = load(dir)?;
    let mut edl = s.edl.clone();
    let _ = super::resolve_anchors(&mut edl, &s.texts);
    let edl = edl.normalized(s.duration);
    let cols = cols.clamp(40, 200);
    let span = s.duration.max(1.0);
    let col = |t: f64| {
        ((t / span) * (cols - 1) as f64)
            .round()
            .clamp(0.0, (cols - 1) as f64) as usize
    };
    // Kept footage: █ normal, ▒ faster, ░ slower, · cut.
    let mut kept = vec!['·'; cols];
    for g in &edl.segments {
        let c = if g.speed > 1.2 {
            '▒'
        } else if g.speed < 0.9 {
            '░'
        } else {
            '█'
        };
        for k in kept
            .iter_mut()
            .take(col(g.to).min(cols - 1) + 1)
            .skip(col(g.from))
        {
            *k = c;
        }
    }
    if edl.segments.is_empty() {
        kept = vec!['█'; cols];
    }
    let mut zoom = vec![' '; cols];
    for z in &edl.zooms {
        zoom[col(z.at)] = '▲';
    }
    let mut said = vec![' '; cols];
    for l in &edl.lines {
        said[col(l.at)] = '♪';
    }
    let mut cards = vec![' '; cols];
    for i in &edl.inserts {
        cards[col(i.at)] = if i.kind == "hold" { '⏸' } else { '▤' };
    }
    // A ruler with a time every ~10 columns.
    let mut ruler = vec![' '; cols + 8];
    let step = ((span / (cols as f64 / 12.0)).ceil()).max(1.0);
    let mut t = 0.0;
    while t <= span {
        let label = clock(t);
        let c = col(t);
        for (k, ch) in label.chars().enumerate() {
            if c + k < ruler.len() {
                ruler[c + k] = ch;
            }
        }
        t += step;
    }
    let row = |name: &str, v: &[char]| format!("{name:<6}{}", v.iter().collect::<String>());
    let mut out = vec![
        format!("      {}", ruler.iter().collect::<String>().trim_end()),
        row("kept", &kept),
        row("zoom", &zoom),
        row("lines", &said),
    ];
    if !edl.inserts.is_empty() {
        out.push(row("cards", &cards));
    }
    out.push("      █ kept  ▒ faster  ░ slower  · cut  ▲ zoom  ♪ narration  ▤ card  ⏸ hold".into());
    for l in &edl.lines {
        let text: String = l.text.chars().take(60).collect();
        out.push(format!(
            "♪ {:<14} {:>6}  {text}{}",
            l.id,
            clock(l.at),
            if l.anchor.is_empty() {
                String::new()
            } else {
                format!("  (at \"{}\")", l.anchor)
            }
        ));
    }
    for (i, z) in edl.zooms.iter().enumerate() {
        out.push(format!(
            "▲ zoom-{:<9} {:>6}  {:.1}× for {:.1} s",
            i + 1,
            clock(z.at),
            z.scale,
            z.hold
        ));
    }
    Ok(out)
}

/// Moves narration line `target` (its id) or `zoom-N` by `delta` seconds in
/// the saved edit list (an anchor on it is dropped: the time is yours now).
/// Something on the timeline that can be moved: a narration line (by id)
/// or a zoom (`zoom-N`, in time order).
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineItem {
    pub target: String,
    /// What it is: the line's words, or "zoom ×1.6".
    pub label: String,
    /// Recording second.
    pub at: f64,
}

/// The recording's length and its movable lines and zooms, in time order.
pub fn timeline_items(dir: &Path) -> Result<(f64, Vec<TimelineItem>), String> {
    let s = load(dir)?;
    let mut edl = s.edl.clone();
    let _ = super::resolve_anchors(&mut edl, &s.texts);
    let mut items: Vec<TimelineItem> = edl
        .lines
        .iter()
        .map(|l| TimelineItem {
            target: l.id.clone(),
            label: l.text.clone(),
            at: l.at,
        })
        .collect();
    let mut zooms = edl.zooms.clone();
    zooms.sort_by(|a, b| a.at.total_cmp(&b.at));
    for (i, z) in zooms.iter().enumerate() {
        items.push(TimelineItem {
            target: format!("zoom-{}", i + 1),
            label: format!("zoom ×{:.1}", z.scale),
            at: z.at,
        });
    }
    items.sort_by(|a, b| a.at.total_cmp(&b.at));
    Ok((s.duration, items))
}

/// Sets several lines and zooms (targets as [`timeline_items`] names them)
/// to new recording seconds in one save. Zoom numbers refer to the order
/// before any of them moved.
pub fn set_times(dir: &Path, moves: &[(String, f64)]) -> Result<Vec<String>, String> {
    let p = dir.join("edl.json");
    let mut edl: Edl =
        serde_json::from_str(&std::fs::read_to_string(&p).map_err(|e| format!("edl.json: {e}"))?)
            .map_err(|e| format!("edl.json: {e}"))?;
    let s = load(dir)?;
    let _ = super::resolve_anchors(&mut edl, &s.texts);
    edl.zooms.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut done = Vec::new();
    for (target, at) in moves {
        let at = at.clamp(0.0, s.duration);
        if let Some(n) = target
            .strip_prefix("zoom-")
            .and_then(|n| n.trim().parse::<usize>().ok())
        {
            let z = edl
                .zooms
                .get_mut(n.wrapping_sub(1))
                .ok_or_else(|| format!("no zoom {n}"))?;
            z.at = at;
            z.anchor.clear();
        } else {
            let l = edl
                .lines
                .iter_mut()
                .find(|l| l.id == *target)
                .ok_or_else(|| format!("no line `{target}`"))?;
            l.at = at;
            l.anchor.clear();
        }
        done.push(format!("{target} → {}", clock(at)));
    }
    std::fs::write(
        &p,
        serde_json::to_string_pretty(&edl).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(done)
}

pub fn nudge(dir: &Path, target: &str, delta: f64) -> Result<String, String> {
    let p = dir.join("edl.json");
    let mut edl: Edl =
        serde_json::from_str(&std::fs::read_to_string(&p).map_err(|e| format!("edl.json: {e}"))?)
            .map_err(|e| format!("edl.json: {e}"))?;
    let s = load(dir)?;
    let _ = super::resolve_anchors(&mut edl, &s.texts);
    let msg = if let Some(n) = target
        .strip_prefix("zoom-")
        .or_else(|| target.strip_prefix("zoom"))
        .and_then(|n| n.trim().parse::<usize>().ok())
    {
        edl.zooms.sort_by(|a, b| a.at.total_cmp(&b.at));
        let z = edl
            .zooms
            .get_mut(n.wrapping_sub(1))
            .ok_or_else(|| format!("no zoom {n} — /video timeline lists them"))?;
        z.at = (z.at + delta).clamp(0.0, s.duration);
        z.anchor.clear();
        format!("zoom {n} now at {}", clock(z.at))
    } else {
        let l = edl
            .lines
            .iter_mut()
            .find(|l| l.id == target)
            .ok_or_else(|| format!("no line `{target}` — /video timeline lists them"))?;
        l.at = (l.at + delta).clamp(0.0, s.duration);
        l.anchor.clear();
        format!("line {target} now at {}", clock(l.at))
    };
    std::fs::write(
        &p,
        serde_json::to_string_pretty(&edl).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(msg)
}

#[cfg(test)]
mod edit_tools_tests {
    use super::*;
    use crate::video::{Segment, Zoom};

    fn rec(dir: &Path, edl: &Edl, duration: f64) {
        std::fs::create_dir_all(dir.join("raw")).unwrap();
        image::RgbImage::new(64, 36)
            .save(dir.join("raw/f1.jpg"))
            .unwrap();
        let frames = vec![FrameInfo {
            t: 0.0,
            file: "f1.jpg".into(),
            css_w: 64.0,
        }];
        std::fs::write(
            dir.join("frames.json"),
            serde_json::to_string(&frames).unwrap(),
        )
        .unwrap();
        std::fs::write(dir.join("edl.json"), serde_json::to_string(edl).unwrap()).unwrap();
        std::fs::write(
            dir.join("meta.json"),
            format!("{{\"duration\":{duration}}}"),
        )
        .unwrap();
        std::fs::write(dir.join("events.json"), "[]").unwrap();
    }

    fn line(id: &str, at: f64, text: &str) -> Line {
        Line {
            id: id.into(),
            at,
            text: text.into(),
            section: String::new(),
            only: Vec::new(),
            anchor: String::new(),
        }
    }

    #[test]
    fn the_report_finds_what_looks_off() {
        let d = tempfile::tempdir().unwrap();
        let edl = Edl {
            title: String::new(),
            segments: vec![
                Segment {
                    from: 0.0,
                    to: 5.0,
                    speed: 1.0,
                },
                Segment {
                    from: 20.0,
                    to: 30.0,
                    speed: 1.0,
                },
            ],
            lines: vec![
                // A long line over 2 s of footage before the next one.
                line(
                    "intro",
                    0.5,
                    "This is a rather long sentence that takes quite a while to say out loud for sure.",
                ),
                line("lost", 10.0, "Said in a cut part."),
                line("end", 2.5, "Done."),
            ],
            zooms: vec![
                Zoom {
                    at: 22.0,
                    x: 1.0,
                    y: 1.0,
                    scale: 1.6,
                    hold: 1.0,
                    anchor: String::new(),
                },
                Zoom {
                    at: 23.5,
                    x: 1.0,
                    y: 1.0,
                    scale: 1.6,
                    hold: 1.0,
                    anchor: String::new(),
                },
                Zoom {
                    at: 12.0,
                    x: 1.0,
                    y: 1.0,
                    scale: 1.6,
                    hold: 1.0,
                    anchor: String::new(),
                },
            ],
            ..Default::default()
        };
        rec(d.path(), &edl, 30.0);
        let r = check(d.path()).unwrap().join("\n");
        assert!(r.contains("line lost") && r.contains("cut-away"), "{r}");
        assert!(r.contains("line intro takes"), "{r}");
        assert!(
            r.contains("zoom 1 (at 12.0 s) is in a cut-away part"),
            "{r}"
        );
        assert!(r.contains("merge into one held zoom"), "{r}");
        assert!(r.starts_with("length: "), "{r}");
    }

    #[test]
    fn the_timeline_and_nudges() {
        let d = tempfile::tempdir().unwrap();
        let edl = Edl {
            segments: vec![
                Segment {
                    from: 0.0,
                    to: 10.0,
                    speed: 1.0,
                },
                Segment {
                    from: 10.0,
                    to: 20.0,
                    speed: 3.0,
                },
            ],
            lines: vec![line("intro", 1.0, "Hi.")],
            zooms: vec![Zoom {
                at: 5.0,
                x: 1.0,
                y: 1.0,
                scale: 1.6,
                hold: 1.0,
                anchor: String::new(),
            }],
            ..Default::default()
        };
        rec(d.path(), &edl, 20.0);
        let v = timeline_view(d.path(), 60).unwrap().join("\n");
        assert!(
            v.contains('█') && v.contains('▒') && v.contains('▲') && v.contains('♪'),
            "{v}"
        );
        assert!(v.contains("intro") && v.contains("zoom-1"), "{v}");
        assert_eq!(
            nudge(d.path(), "intro", 1.5).unwrap(),
            "line intro now at 0:02"
        );
        assert_eq!(
            nudge(d.path(), "zoom-1", -2.0).unwrap(),
            "zoom 1 now at 0:03"
        );
        assert!(nudge(d.path(), "nope", 1.0).is_err());
        let saved: Edl =
            serde_json::from_str(&std::fs::read_to_string(d.path().join("edl.json")).unwrap())
                .unwrap();
        assert!((saved.lines[0].at - 2.5).abs() < 1e-9);
        assert!((saved.zooms[0].at - 3.0).abs() < 1e-9);
    }
}
