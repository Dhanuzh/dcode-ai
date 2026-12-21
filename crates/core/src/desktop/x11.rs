//! Linux on X11: `GetImage` for pictures, XTest for input, EWMH properties
//! for windows. No element numbers yet (AT-SPI isn't read): the model clicks
//! by `x`, `y`. Wayland-only sessions aren't supported.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use image::RgbaImage;
use x11rb::connection::Connection;
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, EventMask, ImageFormat,
    StackMode,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use super::{Backend, Button, Capture, Element, Rect, Window};

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION: u8 = 6;

struct Atoms {
    client_list: u32,
    active: u32,
    name: u32,
    utf8: u32,
}

pub struct X11 {
    conn: Mutex<RustConnection>,
    root: u32,
    width: u16,
    height: u16,
    atoms: Atoms,
    last_ours: Mutex<Option<Instant>>,
}

fn e<E: std::fmt::Display>(err: E) -> String {
    format!("X11: {err}")
}

/// A key name as a keysym.
fn keysym(name: &str) -> Option<u32> {
    Some(match name {
        "enter" | "return" => 0xff0d,
        "tab" => 0xff09,
        "esc" | "escape" => 0xff1b,
        "backspace" => 0xff08,
        "delete" | "del" => 0xffff,
        "insert" | "ins" => 0xff63,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" | "pgup" => 0xff55,
        "pagedown" | "pgdn" => 0xff56,
        "left" | "arrowleft" => 0xff51,
        "up" | "arrowup" => 0xff52,
        "right" | "arrowright" => 0xff53,
        "down" | "arrowdown" => 0xff54,
        "space" => 0x20,
        "shift" => 0xffe1,
        "ctrl" | "control" => 0xffe3,
        "alt" | "option" => 0xffe9,
        "win" | "super" | "meta" | "cmd" | "windows" => 0xffeb,
        "menu" => 0xff67,
        "printscreen" => 0xff61,
        _ => {
            if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u32>().ok())
                && (1..=24).contains(&n)
            {
                return Some(0xffbe + n - 1);
            }
            let mut cs = name.chars();
            let (Some(c), None) = (cs.next(), cs.next()) else {
                return None;
            };
            return Some(char_keysym(c));
        }
    })
}

fn char_keysym(c: char) -> u32 {
    let cp = c as u32;
    if (0x20..0x7f).contains(&cp) || (0xa0..0x100).contains(&cp) {
        cp
    } else {
        0x0100_0000 | cp
    }
}

impl X11 {
    pub fn new() -> Result<Self, String> {
        if std::env::var_os("DISPLAY").is_none() {
            return Err(if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                "this is a Wayland session without X11; desktop control needs an X11 session (Wayland blocks screen capture and input from apps)".into()
            } else {
                "no display (DISPLAY isn't set)".into()
            });
        }
        let (conn, screen) = x11rb::connect(None).map_err(e)?;
        let s = &conn.setup().roots[screen];
        let (root, width, height) = (s.root, s.width_in_pixels, s.height_in_pixels);
        let atom = |n: &str| -> Result<u32, String> {
            Ok(conn
                .intern_atom(false, n.as_bytes())
                .map_err(e)?
                .reply()
                .map_err(e)?
                .atom)
        };
        let atoms = Atoms {
            client_list: atom("_NET_CLIENT_LIST")?,
            active: atom("_NET_ACTIVE_WINDOW")?,
            name: atom("_NET_WM_NAME")?,
            utf8: atom("UTF8_STRING")?,
        };
        Ok(Self {
            conn: Mutex::new(conn),
            root,
            width,
            height,
            atoms,
            last_ours: Mutex::new(None),
        })
    }

    fn c(&self) -> std::sync::MutexGuard<'_, RustConnection> {
        match self.conn.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    fn ours(&self) {
        if let Ok(mut t) = self.last_ours.lock() {
            *t = Some(Instant::now());
        }
    }

    fn fake(&self, ty: u8, detail: u8, x: i16, y: i16) -> Result<(), String> {
        let c = self.c();
        c.xtest_fake_input(ty, detail, 0, self.root, x, y, 0)
            .map_err(e)?;
        c.flush().map_err(e)?;
        drop(c);
        self.ours();
        Ok(())
    }

    fn prop_u32(&self, win: u32, prop: u32, ty: impl Into<u32>) -> Vec<u32> {
        let c = self.c();
        c.get_property(false, win, prop, ty.into(), 0, 4096)
            .ok()
            .and_then(|k| k.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }

    fn title(&self, win: u32) -> String {
        let c = self.c();
        let get = |prop: u32, ty: u32| {
            c.get_property(false, win, prop, ty, 0, 1024)
                .ok()
                .and_then(|k| k.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                .filter(|s| !s.is_empty())
        };
        get(self.atoms.name, self.atoms.utf8)
            .or_else(|| get(AtomEnum::WM_NAME.into(), AtomEnum::STRING.into()))
            .unwrap_or_default()
    }

    fn app(&self, win: u32) -> String {
        let c = self.c();
        c.get_property(false, win, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)
            .ok()
            .and_then(|k| k.reply().ok())
            .map(|r| {
                // "instance\0Class\0": the class names the program.
                let parts: Vec<String> = r
                    .value
                    .split(|b| *b == 0)
                    .filter(|p| !p.is_empty())
                    .map(|p| String::from_utf8_lossy(p).into_owned())
                    .collect();
                parts.first().cloned().unwrap_or_default()
            })
            .unwrap_or_default()
    }

    fn rect_of(&self, win: u32) -> Option<Rect> {
        let c = self.c();
        let g = c.get_geometry(win).ok()?.reply().ok()?;
        let t = c
            .translate_coordinates(win, self.root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        Some(Rect {
            x: i32::from(t.dst_x),
            y: i32::from(t.dst_y),
            w: i32::from(g.width),
            h: i32::from(g.height),
        })
    }

    fn window(&self, win: u32) -> Window {
        Window {
            id: format!("{win:x}"),
            title: self.title(win),
            app: self.app(win),
            rect: self.rect_of(win),
        }
    }

    fn keycode(&self, sym: u32) -> Option<(u8, bool)> {
        let c = self.c();
        let setup = c.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = c
            .get_keyboard_mapping(min, max - min + 1)
            .ok()?
            .reply()
            .ok()?;
        let per = map.keysyms_per_keycode as usize;
        for (i, syms) in map.keysyms.chunks(per.max(1)).enumerate() {
            if let Some(pos) = syms.iter().position(|&s| s == sym)
                && pos < 2
            {
                return Some((min + i as u8, pos == 1));
            }
        }
        None
    }

    /// Type a keysym that has no key, by putting it on a spare keycode for
    /// a moment.
    fn type_unmapped(&self, sym: u32) -> Result<(), String> {
        let (spare, per) = {
            let c = self.c();
            let setup = c.setup();
            let (min, max) = (setup.min_keycode, setup.max_keycode);
            let map = c
                .get_keyboard_mapping(min, max - min + 1)
                .map_err(e)?
                .reply()
                .map_err(e)?;
            let per = map.keysyms_per_keycode;
            let spare = map
                .keysyms
                .chunks(usize::from(per.max(1)))
                .rposition(|syms| syms.iter().all(|&s| s == 0))
                .map(|i| min + i as u8)
                .ok_or("no spare key to type that character")?;
            (spare, per)
        };
        let set = |sym: u32| -> Result<(), String> {
            let c = self.c();
            c.change_keyboard_mapping(1, spare, per, &vec![sym; usize::from(per)])
                .map_err(e)?;
            c.flush().map_err(e)
        };
        set(sym)?;
        std::thread::sleep(Duration::from_millis(20));
        self.fake(KEY_PRESS, spare, 0, 0)?;
        self.fake(KEY_RELEASE, spare, 0, 0)?;
        std::thread::sleep(Duration::from_millis(20));
        set(0)
    }
}

fn button_code(b: Button) -> u8 {
    match b {
        Button::Left => 1,
        Button::Middle => 2,
        Button::Right => 3,
    }
}

impl Backend for X11 {
    fn name(&self) -> &'static str {
        "Linux (X11)"
    }

    fn capture(&self, _near: Option<&Window>) -> Result<Capture, String> {
        let c = self.c();
        let r = c
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                0,
                0,
                self.width,
                self.height,
                !0,
            )
            .map_err(e)?
            .reply()
            .map_err(e)?;
        let (w, h) = (u32::from(self.width), u32::from(self.height));
        if r.data.len() < (w * h * 4) as usize {
            return Err("unsupported screen format (needs 24/32-bit colour)".into());
        }
        let mut buf = r.data;
        buf.truncate((w * h * 4) as usize);
        for px in buf.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }
        let image = RgbaImage::from_raw(w, h, buf).ok_or("bad screen size")?;
        Ok(Capture {
            image,
            area: Rect {
                x: 0,
                y: 0,
                w: w as i32,
                h: h as i32,
            },
        })
    }

    fn foreground(&self) -> Option<Window> {
        let w = *self
            .prop_u32(self.root, self.atoms.active, AtomEnum::WINDOW)
            .first()?;
        (w != 0).then(|| self.window(w))
    }

    fn windows(&self) -> Result<Vec<Window>, String> {
        Ok(self
            .prop_u32(self.root, self.atoms.client_list, AtomEnum::WINDOW)
            .into_iter()
            .map(|w| self.window(w))
            .filter(|w| !w.title.is_empty())
            .collect())
    }

    fn focus(&self, id: &str) -> Result<(), String> {
        let win = u32::from_str_radix(id, 16).map_err(|_| "bad window id")?;
        let c = self.c();
        let ev = ClientMessageEvent::new(32, win, self.atoms.active, [2u32, 0, 0, 0, 0]);
        c.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ev,
        )
        .map_err(e)?;
        c.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))
            .map_err(e)?;
        c.flush().map_err(e)?;
        drop(c);
        std::thread::sleep(Duration::from_millis(150));
        Ok(())
    }

    fn elements(&self, _win: &Window) -> Vec<Element> {
        Vec::new()
    }

    fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
        self.fake(MOTION, 0, x as i16, y as i16)
    }

    fn button(&self, b: Button, down: bool) -> Result<(), String> {
        self.fake(
            if down { BUTTON_PRESS } else { BUTTON_RELEASE },
            button_code(b),
            0,
            0,
        )
    }

    fn scroll(&self, x: i32, y: i32, clicks: i32) -> Result<(), String> {
        self.move_to(x, y)?;
        let b = if clicks > 0 { 4 } else { 5 };
        for _ in 0..clicks.unsigned_abs() {
            self.fake(BUTTON_PRESS, b, 0, 0)?;
            self.fake(BUTTON_RELEASE, b, 0, 0)?;
            std::thread::sleep(Duration::from_millis(15));
        }
        Ok(())
    }

    fn key(&self, chord: &[String]) -> Result<(), String> {
        let mut codes = Vec::new();
        for k in chord {
            let sym = keysym(k).ok_or_else(|| format!("unknown key \"{k}\""))?;
            let (code, shift) = self
                .keycode(sym)
                .ok_or_else(|| format!("no key for \"{k}\" on this keyboard"))?;
            if shift && let Some((s, _)) = self.keycode(0xffe1) {
                codes.insert(0, s);
            }
            codes.push(code);
        }
        for &c in &codes {
            self.fake(KEY_PRESS, c, 0, 0)?;
        }
        for &c in codes.iter().rev() {
            self.fake(KEY_RELEASE, c, 0, 0)?;
        }
        Ok(())
    }

    fn text(&self, s: &str) -> Result<(), String> {
        let shift = self.keycode(0xffe1).map(|(c, _)| c);
        for ch in s.chars() {
            let sym = match ch {
                '\n' => 0xff0d,
                '\t' => 0xff09,
                '\r' => continue,
                c => char_keysym(c),
            };
            match self.keycode(sym) {
                Some((code, needs_shift)) => {
                    let sh = shift.filter(|_| needs_shift);
                    if let Some(s) = sh {
                        self.fake(KEY_PRESS, s, 0, 0)?;
                    }
                    self.fake(KEY_PRESS, code, 0, 0)?;
                    self.fake(KEY_RELEASE, code, 0, 0)?;
                    if let Some(s) = sh {
                        self.fake(KEY_RELEASE, s, 0, 0)?;
                    }
                }
                None => self.type_unmapped(sym)?,
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        Ok(())
    }

    fn window_at(&self, x: i32, y: i32) -> Option<String> {
        // The top-level child of the root there is the window manager's
        // frame; the client window is inside it.
        let c = self.c();
        let t = c
            .translate_coordinates(self.root, self.root, x as i16, y as i16)
            .ok()?
            .reply()
            .ok()?;
        let frame = t.child;
        if frame == 0 {
            return None;
        }
        let clients: Vec<u32> = {
            let prop = c
                .get_property(
                    false,
                    self.root,
                    self.atoms.client_list,
                    AtomEnum::WINDOW,
                    0,
                    4096,
                )
                .ok()?
                .reply()
                .ok()?;
            prop.value32().map(|v| v.collect()).unwrap_or_default()
        };
        let mut stack = vec![(frame, 0)];
        while let Some((w, depth)) = stack.pop() {
            if clients.contains(&w) {
                return Some(format!("{w:x}"));
            }
            if depth < 3
                && let Ok(k) = c.query_tree(w)
                && let Ok(tree) = k.reply()
            {
                stack.extend(tree.children.into_iter().map(|ch| (ch, depth + 1)));
            }
        }
        Some(format!("{frame:x}"))
    }

    fn physical_input_ago(&self) -> Option<Duration> {
        let idle = {
            let c = self.c();
            c.screensaver_query_info(self.root)
                .ok()?
                .reply()
                .ok()?
                .ms_since_user_input
        };
        let idle = Duration::from_millis(u64::from(idle));
        let since_ours = self
            .last_ours
            .lock()
            .ok()
            .and_then(|t| *t)
            .map(|t| t.elapsed());
        match since_ours {
            Some(o) if idle + Duration::from_millis(150) >= o => None,
            _ => Some(idle),
        }
    }

    fn launch(&self, app: &str) -> Result<(), String> {
        std::process::Command::new(app)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(|_| ())
            .or_else(|_| {
                std::process::Command::new("gtk-launch")
                    .arg(app)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .map(|_| ())
            })
            .map_err(|err| format!("couldn't start \"{app}\": {err}"))
    }

    fn notes(&self) -> Vec<String> {
        vec![
            "No element numbers on Linux yet: click by x, y on the picture.".into(),
            "Moving the mouse or typing pauses the agent. No highlight for point: it describes where things are.".into(),
        ]
    }
}
