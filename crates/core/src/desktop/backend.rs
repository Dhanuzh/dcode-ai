//! What every desktop backend provides, and the types they share.

use std::time::Duration;

use image::RgbaImage;
use serde::{Deserialize, Serialize};

/// A rectangle in desktop input coordinates (or picture pixels, where said).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }

    pub fn area(&self) -> i64 {
        i64::from(self.w.max(0)) * i64::from(self.h.max(0))
    }
}

/// One control in the front window.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Element {
    /// `button`, `edit`, `link`, `menu item`…
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub rect: Rect,
    pub password: bool,
    pub focused: bool,
    pub enabled: bool,
}

impl Element {
    pub fn label(&self) -> String {
        let mut s = format!("{} \"{}\"", self.role, clip(&self.name, 80));
        if let Some(v) = &self.value
            && !self.password
            && !v.is_empty()
            && v != &self.name
        {
            s.push_str(&format!(" = \"{}\"", clip(v, 60)));
        }
        if self.password {
            s.push_str(" (password)");
        }
        if self.focused {
            s.push_str(" (focused)");
        }
        if !self.enabled {
            s.push_str(" (disabled)");
        }
        s
    }
}

/// A top-level window.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Window {
    pub id: String,
    pub title: String,
    /// Program name, e.g. `notepad`, `WindowsTerminal`, `Safari`.
    pub app: String,
    pub rect: Option<Rect>,
}

impl Window {
    pub fn describe(&self) -> String {
        if self.app.is_empty() {
            format!("\"{}\"", clip(&self.title, 100))
        } else {
            format!("\"{}\" ({})", clip(&self.title, 100), self.app)
        }
    }

    /// A terminal or shell window: typing there runs commands.
    pub fn is_terminal(&self) -> bool {
        let app = self.app.to_lowercase();
        let app = app.trim_end_matches(".exe");
        const TERMINALS: &[&str] = &[
            "windowsterminal",
            "wt",
            "openconsole",
            "conhost",
            "cmd",
            "powershell",
            "pwsh",
            "wsl",
            "bash",
            "mintty",
            "alacritty",
            "wezterm-gui",
            "wezterm",
            "kitty",
            "terminal",
            "iterm2",
            "ghostty",
            "warp",
            "hyper",
            "tabby",
            "gnome-terminal-server",
            "gnome-terminal",
            "konsole",
            "xterm",
            "tilix",
            "terminator",
            "xfce4-terminal",
            "foot",
            "urxvt",
            "st",
        ];
        TERMINALS.contains(&app)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// A screenshot and the desktop area (input coordinates) it shows.
pub struct Capture {
    pub image: RgbaImage,
    pub area: Rect,
}

/// One OS's screen, input and accessibility.
pub trait Backend: Send + Sync {
    fn name(&self) -> &'static str;
    /// The screen `near` is on (the main one without it).
    fn capture(&self, near: Option<&Window>) -> Result<Capture, String>;
    fn foreground(&self) -> Option<Window>;
    fn windows(&self) -> Result<Vec<Window>, String>;
    fn focus(&self, id: &str) -> Result<(), String>;
    /// The controls of `win`, in input coordinates.
    fn elements(&self, win: &Window) -> Vec<Element>;
    /// Lines of text in a picture and where they are in it (empty where this
    /// OS has no text recognition we can use).
    fn read_text(&self, _img: &RgbaImage) -> Vec<(String, Rect)> {
        Vec::new()
    }
    fn move_to(&self, x: i32, y: i32) -> Result<(), String>;
    fn button(&self, b: Button, down: bool) -> Result<(), String>;
    fn click(&self, x: i32, y: i32, b: Button, count: u8) -> Result<(), String> {
        self.move_to(x, y)?;
        std::thread::sleep(Duration::from_millis(30));
        for i in 0..count.max(1) {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(60));
            }
            self.button(b, true)?;
            std::thread::sleep(Duration::from_millis(25));
            self.button(b, false)?;
        }
        Ok(())
    }
    /// `clicks` > 0 scrolls up.
    fn scroll(&self, x: i32, y: i32, clicks: i32) -> Result<(), String>;
    /// A chord such as `["ctrl", "s"]` (lower case names).
    fn key(&self, chord: &[String]) -> Result<(), String>;
    fn text(&self, s: &str) -> Result<(), String>;
    /// The top-level window under a point.
    fn window_at(&self, x: i32, y: i32) -> Option<String>;
    /// Moves the Dive panel off these points if it covers one, so the
    /// action reaches what is under it.
    fn make_way(&self, _points: &[(i32, i32)]) {}
    /// Whether window id `id` belongs to the home window `home`.
    fn is_home(&self, id: &str, home: &str) -> bool {
        id == home
    }
    /// Remember dcode-ai's own window (input there is the user steering the
    /// agent, not a takeover).
    fn set_home(&self, _id: &str) {}
    /// How long ago the user (not the agent) last used the mouse or
    /// keyboard, when known.
    fn physical_input_ago(&self) -> Option<Duration>;
    /// What the user did last, for the pause message.
    fn physical_kind(&self) -> &'static str {
        "used the mouse or keyboard"
    }
    /// How many times the user has pressed Esc twice (0 where unknown).
    fn escapes(&self) -> u64 {
        0
    }
    fn launch(&self, app: &str) -> Result<(), String>;
    /// Highlight a rectangle with a note for the user (`None` clears).
    /// False where this desktop can't draw.
    fn highlight(&self, _r: Option<Rect>, _note: &str) -> Result<bool, String> {
        Ok(false)
    }
    /// Notes for `status`: permissions, limits.
    fn notes(&self) -> Vec<String> {
        Vec::new()
    }
}

pub fn clip(s: &str, max: usize) -> String {
    let s = s.replace(['\n', '\r'], " ");
    if s.chars().count() <= max {
        s
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}
