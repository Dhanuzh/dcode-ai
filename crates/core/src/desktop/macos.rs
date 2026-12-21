//! macOS: `screencapture` for pictures, Quartz events for input, the
//! Accessibility API for windows and controls. Needs two permissions for the
//! terminal app dcode-ai runs in: Screen Recording and Accessibility
//! (System Settings › Privacy & Security).

use std::ffi::c_void;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::display::CGDisplay;
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGKeyCode, CGMouseButton, EventField,
    ScrollEventUnit,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::{CGPoint, CGSize};
use core_graphics::window::{
    copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements,
    kCGWindowListOptionOnScreenOnly,
};

use super::{Backend, Button, Capture, Element, Rect, Window};

type AXUIElementRef = CFTypeRef;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(
        el: AXUIElementRef,
        attr: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXUIElementSetAttributeValue(el: AXUIElementRef, attr: CFStringRef, value: CFTypeRef)
    -> i32;
    fn AXUIElementCopyElementAtPosition(
        app: AXUIElementRef,
        x: f32,
        y: f32,
        el: *mut AXUIElementRef,
    ) -> i32;
    fn AXUIElementGetPid(el: AXUIElementRef, pid: *mut i32) -> i32;
    fn AXUIElementPerformAction(el: AXUIElementRef, action: CFStringRef) -> i32;
    fn AXIsProcessTrusted() -> bool;
    fn AXValueGetValue(v: CFTypeRef, ty: u32, out: *mut c_void) -> bool;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, ty: u32) -> f64;
    fn CGPreflightScreenCaptureAccess() -> bool;
}

const AX_POINT: u32 = 1;
const AX_SIZE: u32 = 2;

/// When the agent last sent input (to tell its events from the user's).
static LAST_OURS: Mutex<Option<Instant>> = Mutex::new(None);
/// A button the agent holds (moves become drags).
static HELD: Mutex<Option<Button>> = Mutex::new(None);

fn ours() {
    if let Ok(mut t) = LAST_OURS.lock() {
        *t = Some(Instant::now());
    }
}

fn wrap(r: CFTypeRef) -> Option<CFType> {
    (!r.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(r) })
}

fn attr(el: &CFType, name: &str) -> Option<CFType> {
    let key = CFString::new(name);
    let mut v: CFTypeRef = std::ptr::null();
    let err = unsafe {
        AXUIElementCopyAttributeValue(el.as_CFTypeRef(), key.as_concrete_TypeRef(), &mut v)
    };
    if err == 0 { wrap(v) } else { None }
}

fn text(el: &CFType, name: &str) -> Option<String> {
    attr(el, name)?
        .downcast::<CFString>()
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty())
}

fn flag(el: &CFType, name: &str) -> Option<bool> {
    attr(el, name)?.downcast::<CFBoolean>().map(bool::from)
}

fn children(el: &CFType, name: &str) -> Vec<CFType> {
    let Some(v) = attr(el, name) else {
        return Vec::new();
    };
    if v.type_of() != CFArray::<CFType>::type_id() {
        return Vec::new();
    }
    let arr: CFArray<CFType> =
        unsafe { CFArray::wrap_under_get_rule(v.as_CFTypeRef() as CFArrayRef) };
    arr.iter().map(|c| c.clone()).collect()
}

fn frame(el: &CFType) -> Option<Rect> {
    let mut p = CGPoint::new(0.0, 0.0);
    let mut s = CGSize::new(0.0, 0.0);
    let pos = attr(el, "AXPosition")?;
    let size = attr(el, "AXSize")?;
    unsafe {
        if !AXValueGetValue(
            pos.as_CFTypeRef(),
            AX_POINT,
            &mut p as *mut CGPoint as *mut c_void,
        ) || !AXValueGetValue(
            size.as_CFTypeRef(),
            AX_SIZE,
            &mut s as *mut CGSize as *mut c_void,
        ) {
            return None;
        }
    }
    Some(Rect {
        x: p.x.round() as i32,
        y: p.y.round() as i32,
        w: s.width.round() as i32,
        h: s.height.round() as i32,
    })
}

fn pid_of(el: &CFType) -> Option<i32> {
    let mut pid = 0;
    (unsafe { AXUIElementGetPid(el.as_CFTypeRef(), &mut pid) } == 0).then_some(pid)
}

fn system() -> Option<CFType> {
    wrap(unsafe { AXUIElementCreateSystemWide() })
}

fn app(pid: i32) -> Option<CFType> {
    wrap(unsafe { AXUIElementCreateApplication(pid) })
}

fn front_app() -> Option<CFType> {
    attr(&system()?, "AXFocusedApplication")
}

/// The pid part of a window id (`<pid>` or `<pid>/<window number>`).
fn pid_part(id: &str) -> Option<i32> {
    id.split('/').next()?.parse().ok()
}

fn role_of(role: &str, subrole: Option<&str>) -> Option<&'static str> {
    Some(match (role, subrole) {
        (_, Some("AXSecureTextField")) => "edit",
        (_, Some("AXSearchField")) => "search field",
        ("AXButton", _) => "button",
        ("AXMenuButton" | "AXPopUpButton", _) => "pop-up button",
        ("AXCheckBox", _) => "checkbox",
        ("AXRadioButton", _) => "radio",
        ("AXTextField", _) => "edit",
        ("AXTextArea", _) => "text area",
        ("AXComboBox", _) => "combo box",
        ("AXLink", _) => "link",
        ("AXMenuItem", _) => "menu item",
        ("AXMenuBarItem", _) => "menu",
        ("AXSlider", _) => "slider",
        ("AXIncrementor", _) => "stepper",
        ("AXDisclosureTriangle", _) => "disclosure",
        ("AXRow", _) => "row",
        ("AXCell", _) => "cell",
        ("AXTab", _) => "tab",
        _ => return None,
    })
}

fn walk(el: &CFType, depth: u32, budget: &mut u32, out: &mut Vec<Element>) {
    if depth > 30 || *budget == 0 || out.len() >= 600 {
        return;
    }
    *budget -= 1;
    let ax_role = text(el, "AXRole").unwrap_or_default();
    let subrole = text(el, "AXSubrole");
    if let Some(role) = role_of(&ax_role, subrole.as_deref())
        && let Some(rect) = frame(el)
    {
        let name = text(el, "AXTitle")
            .or_else(|| text(el, "AXDescription"))
            .or_else(|| text(el, "AXPlaceholderValue"))
            .or_else(|| text(el, "AXHelp"))
            .unwrap_or_default();
        let password = subrole.as_deref() == Some("AXSecureTextField");
        let value = if password { None } else { text(el, "AXValue") };
        if !name.is_empty() || value.is_some() || matches!(role, "edit" | "text area" | "combo box")
        {
            out.push(Element {
                role: role.to_string(),
                name,
                value,
                rect,
                password,
                focused: flag(el, "AXFocused").unwrap_or(false),
                enabled: flag(el, "AXEnabled").unwrap_or(true),
            });
        }
    }
    for c in children(el, "AXChildren") {
        walk(&c, depth + 1, budget, out);
    }
}

fn source() -> Result<CGEventSource, String> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .map_err(|_| "couldn't create an input source (Accessibility permission?)".to_string())
}

fn post(e: CGEvent) {
    e.post(CGEventTapLocation::HID);
    ours();
}

fn keycode(name: &str) -> Option<CGKeyCode> {
    Some(match name {
        "a" => 0,
        "s" => 1,
        "d" => 2,
        "f" => 3,
        "h" => 4,
        "g" => 5,
        "z" => 6,
        "x" => 7,
        "c" => 8,
        "v" => 9,
        "b" => 11,
        "q" => 12,
        "w" => 13,
        "e" => 14,
        "r" => 15,
        "y" => 16,
        "t" => 17,
        "1" => 18,
        "2" => 19,
        "3" => 20,
        "4" => 21,
        "6" => 22,
        "5" => 23,
        "=" => 24,
        "9" => 25,
        "7" => 26,
        "-" => 27,
        "8" => 28,
        "0" => 29,
        "]" => 30,
        "o" => 31,
        "u" => 32,
        "[" => 33,
        "i" => 34,
        "p" => 35,
        "enter" | "return" => 36,
        "l" => 37,
        "j" => 38,
        "'" => 39,
        "k" => 40,
        ";" => 41,
        "\\" => 42,
        "," => 43,
        "/" => 44,
        "n" => 45,
        "m" => 46,
        "." => 47,
        "tab" => 48,
        "space" | " " => 49,
        "`" => 50,
        "backspace" => 51,
        "esc" | "escape" => 53,
        "delete" | "del" => 117,
        "home" => 115,
        "end" => 119,
        "pageup" | "pgup" => 116,
        "pagedown" | "pgdn" => 121,
        "left" | "arrowleft" => 123,
        "right" | "arrowright" => 124,
        "down" | "arrowdown" => 125,
        "up" | "arrowup" => 126,
        "f1" => 122,
        "f2" => 120,
        "f3" => 99,
        "f4" => 118,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f8" => 100,
        "f9" => 101,
        "f10" => 109,
        "f11" => 103,
        "f12" => 111,
        _ => return None,
    })
}

fn modifier(name: &str) -> Option<CGEventFlags> {
    Some(match name {
        "cmd" | "command" | "meta" | "super" | "win" => CGEventFlags::CGEventFlagCommand,
        "ctrl" | "control" => CGEventFlags::CGEventFlagControl,
        "alt" | "option" | "opt" => CGEventFlags::CGEventFlagAlternate,
        "shift" => CGEventFlags::CGEventFlagShift,
        _ => return None,
    })
}

pub struct Mac;

impl Mac {
    pub fn new() -> Result<Self, String> {
        Ok(Self)
    }
}

fn mouse_types(b: Button) -> (CGEventType, CGEventType, CGEventType, CGMouseButton) {
    match b {
        Button::Left => (
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseUp,
            CGEventType::LeftMouseDragged,
            CGMouseButton::Left,
        ),
        Button::Right => (
            CGEventType::RightMouseDown,
            CGEventType::RightMouseUp,
            CGEventType::RightMouseDragged,
            CGMouseButton::Right,
        ),
        Button::Middle => (
            CGEventType::OtherMouseDown,
            CGEventType::OtherMouseUp,
            CGEventType::OtherMouseDragged,
            CGMouseButton::Center,
        ),
    }
}

fn pointer() -> CGPoint {
    source()
        .ok()
        .and_then(|s| CGEvent::new(s).ok())
        .map(|e| e.location())
        .unwrap_or(CGPoint::new(0.0, 0.0))
}

fn num(d: &CFDictionary<CFString, CFType>, key: &str) -> Option<f64> {
    d.find(CFString::new(key))
        .and_then(|v| v.downcast::<CFNumber>())
        .and_then(|n| n.to_f64())
}

fn string(d: &CFDictionary<CFString, CFType>, key: &str) -> Option<String> {
    d.find(CFString::new(key))
        .and_then(|v| v.downcast::<CFString>())
        .map(|s| s.to_string())
}

/// On-screen app windows, front to back, from the window server.
fn cg_windows() -> Vec<(Window, u32)> {
    let Some(list) = copy_window_info(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID,
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in list.iter() {
        let d: CFDictionary<CFString, CFType> =
            unsafe { CFDictionary::wrap_under_get_rule(*item as CFDictionaryRef) };
        if num(&d, "kCGWindowLayer").unwrap_or(1.0) != 0.0 {
            continue;
        }
        let (Some(pid), Some(number)) = (num(&d, "kCGWindowOwnerPID"), num(&d, "kCGWindowNumber"))
        else {
            continue;
        };
        let rect = d
            .find(CFString::new("kCGWindowBounds"))
            .and_then(|v| v.downcast::<CFDictionary>())
            .map(|b| {
                let b: CFDictionary<CFString, CFType> =
                    unsafe { CFDictionary::wrap_under_get_rule(b.as_concrete_TypeRef()) };
                Rect {
                    x: num(&b, "X").unwrap_or(0.0) as i32,
                    y: num(&b, "Y").unwrap_or(0.0) as i32,
                    w: num(&b, "Width").unwrap_or(0.0) as i32,
                    h: num(&b, "Height").unwrap_or(0.0) as i32,
                }
            });
        let app = string(&d, "kCGWindowOwnerName").unwrap_or_default();
        let title = string(&d, "kCGWindowName").unwrap_or_default();
        if rect.is_some_and(|r| r.w < 40 || r.h < 40) {
            continue;
        }
        out.push((
            Window {
                id: format!("{}/{}", pid as i32, number as u32),
                title: if title.is_empty() { app.clone() } else { title },
                app,
                rect,
            },
            number as u32,
        ));
    }
    out
}

impl Backend for Mac {
    fn name(&self) -> &'static str {
        "macOS"
    }

    fn capture(&self, near: Option<&Window>) -> Result<Capture, String> {
        let displays = CGDisplay::active_displays().map_err(|e| format!("no displays ({e})"))?;
        let center = near.and_then(|w| w.rect).map(|r| r.center());
        let bounds = displays
            .iter()
            .map(|&d| CGDisplay::new(d).bounds())
            .find(|b| {
                center.is_some_and(|(x, y)| {
                    let (x, y) = (f64::from(x), f64::from(y));
                    x >= b.origin.x
                        && y >= b.origin.y
                        && x < b.origin.x + b.size.width
                        && y < b.origin.y + b.size.height
                })
            })
            .unwrap_or_else(|| CGDisplay::main().bounds());
        let area = Rect {
            x: bounds.origin.x as i32,
            y: bounds.origin.y as i32,
            w: bounds.size.width as i32,
            h: bounds.size.height as i32,
        };
        let file = std::env::temp_dir().join(format!("dcode-ai-shot-{}.png", std::process::id()));
        let status = std::process::Command::new("/usr/sbin/screencapture")
            .arg("-x")
            .arg(format!("-R{},{},{},{}", area.x, area.y, area.w, area.h))
            .arg("-t")
            .arg("png")
            .arg(&file)
            .status()
            .map_err(|e| format!("couldn't run screencapture: {e}"))?;
        let img = if status.success() {
            image::open(&file).map(|i| i.to_rgba8()).ok()
        } else {
            None
        };
        let _ = std::fs::remove_file(&file);
        let image = img.ok_or_else(|| {
            if unsafe { CGPreflightScreenCaptureAccess() } {
                "screencapture failed".to_string()
            } else {
                "Screen Recording permission missing: System Settings › Privacy & Security › Screen Recording — allow the terminal app dcode-ai runs in, then restart it".to_string()
            }
        })?;
        Ok(Capture { image, area })
    }

    fn foreground(&self) -> Option<Window> {
        let app_el = front_app()?;
        let pid = pid_of(&app_el)?;
        let app_name = text(&app_el, "AXTitle").unwrap_or_default();
        let win = attr(&app_el, "AXFocusedWindow");
        let title = win
            .as_ref()
            .and_then(|w| text(w, "AXTitle"))
            .unwrap_or_else(|| app_name.clone());
        Some(Window {
            id: pid.to_string(),
            title,
            app: app_name,
            rect: win.as_ref().and_then(frame),
        })
    }

    fn windows(&self) -> Result<Vec<Window>, String> {
        Ok(cg_windows().into_iter().map(|(w, _)| w).collect())
    }

    fn is_home(&self, id: &str, home: &str) -> bool {
        pid_part(id).is_some() && pid_part(id) == pid_part(home)
    }

    fn focus(&self, id: &str) -> Result<(), String> {
        let pid = pid_part(id).ok_or("bad window id")?;
        let a = app(pid).ok_or("no such app")?;
        let key = CFString::new("AXFrontmost");
        let err = unsafe {
            AXUIElementSetAttributeValue(
                a.as_CFTypeRef(),
                key.as_concrete_TypeRef(),
                CFBoolean::true_value().as_CFTypeRef(),
            )
        };
        if err != 0 {
            return Err(
                "macOS didn't let that app come forward (Accessibility permission?)".into(),
            );
        }
        // A particular window: raise the one with the same title.
        if id.contains('/')
            && let Some((w, _)) = cg_windows().into_iter().find(|(w, _)| w.id == id)
        {
            let raise = CFString::new("AXRaise");
            for aw in children(&a, "AXWindows") {
                if text(&aw, "AXTitle").as_deref() == Some(w.title.as_str()) {
                    unsafe {
                        AXUIElementPerformAction(aw.as_CFTypeRef(), raise.as_concrete_TypeRef());
                    }
                    break;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
        Ok(())
    }

    fn elements(&self, win: &Window) -> Vec<Element> {
        let Some(a) = pid_part(&win.id).and_then(app) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut budget = 4000;
        if let Some(w) = attr(&a, "AXFocusedWindow") {
            walk(&w, 0, &mut budget, &mut out);
        }
        // The menu bar is part of every app on macOS.
        if let Some(bar) = attr(&a, "AXMenuBar") {
            for item in children(&bar, "AXChildren") {
                walk(&item, 0, &mut budget, &mut out);
            }
        }
        out
    }

    fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
        let held = HELD.lock().ok().and_then(|h| *h);
        let (ty, button) = match held {
            Some(b) => {
                let (_, _, drag, button) = mouse_types(b);
                (drag, button)
            }
            None => (CGEventType::MouseMoved, CGMouseButton::Left),
        };
        let e = CGEvent::new_mouse_event(
            source()?,
            ty,
            CGPoint::new(f64::from(x), f64::from(y)),
            button,
        )
        .map_err(|_| "couldn't create a mouse event")?;
        post(e);
        Ok(())
    }

    fn button(&self, b: Button, down: bool) -> Result<(), String> {
        let (d, u, _, button) = mouse_types(b);
        let e = CGEvent::new_mouse_event(source()?, if down { d } else { u }, pointer(), button)
            .map_err(|_| "couldn't create a mouse event")?;
        post(e);
        if let Ok(mut h) = HELD.lock() {
            *h = down.then_some(b);
        }
        Ok(())
    }

    fn click(&self, x: i32, y: i32, b: Button, count: u8) -> Result<(), String> {
        self.move_to(x, y)?;
        std::thread::sleep(Duration::from_millis(30));
        let (d, u, _, button) = mouse_types(b);
        let at = CGPoint::new(f64::from(x), f64::from(y));
        // macOS counts a double click from the click state on the events.
        for i in 1..=i64::from(count.max(1)) {
            for ty in [d, u] {
                let e = CGEvent::new_mouse_event(source()?, ty, at, button)
                    .map_err(|_| "couldn't create a mouse event")?;
                e.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, i);
                post(e);
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Ok(())
    }

    fn scroll(&self, x: i32, y: i32, clicks: i32) -> Result<(), String> {
        self.move_to(x, y)?;
        std::thread::sleep(Duration::from_millis(30));
        let e = CGEvent::new_scroll_event(source()?, ScrollEventUnit::LINE, 1, clicks, 0, 0)
            .map_err(|_| "couldn't create a scroll event")?;
        post(e);
        Ok(())
    }

    fn key(&self, chord: &[String]) -> Result<(), String> {
        let mut flags = CGEventFlags::empty();
        let mut code = None;
        for k in chord {
            if let Some(m) = modifier(k) {
                flags |= m;
            } else {
                code = Some(keycode(k).ok_or_else(|| format!("unknown key \"{k}\""))?);
            }
        }
        // A bare modifier (e.g. "shift") presses that modifier key.
        let code = match code {
            Some(c) => c,
            None => match chord.first().map(String::as_str) {
                Some("cmd" | "command" | "meta" | "super" | "win") => 55,
                Some("shift") => 56,
                Some("alt" | "option" | "opt") => 58,
                Some("ctrl" | "control") => 59,
                _ => return Err("empty key".into()),
            },
        };
        for down in [true, false] {
            let e = CGEvent::new_keyboard_event(source()?, code, down)
                .map_err(|_| "couldn't create a key event")?;
            e.set_flags(flags);
            post(e);
            std::thread::sleep(Duration::from_millis(15));
        }
        Ok(())
    }

    fn text(&self, s: &str) -> Result<(), String> {
        for (i, line) in s.split('\n').enumerate() {
            if i > 0 {
                self.key(&["return".into()])?;
            }
            let units: Vec<u16> = line.encode_utf16().collect();
            for chunk in units.chunks(20) {
                let piece = String::from_utf16_lossy(chunk);
                for down in [true, false] {
                    let e = CGEvent::new_keyboard_event(source()?, 0, down)
                        .map_err(|_| "couldn't create a key event")?;
                    e.set_string(&piece);
                    post(e);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Ok(())
    }

    fn window_at(&self, x: i32, y: i32) -> Option<String> {
        let sys = system()?;
        let mut el: AXUIElementRef = std::ptr::null();
        let err = unsafe {
            AXUIElementCopyElementAtPosition(sys.as_CFTypeRef(), x as f32, y as f32, &mut el)
        };
        if err != 0 {
            return None;
        }
        let el = wrap(el)?;
        pid_of(&el).map(|p| p.to_string())
    }

    fn physical_input_ago(&self) -> Option<Duration> {
        // Seconds since any input reached the system, ours included.
        let idle = unsafe { CGEventSourceSecondsSinceLastEventType(1, u32::MAX) };
        if !idle.is_finite() || idle < 0.0 {
            return None;
        }
        let since_ours = LAST_OURS.lock().ok().and_then(|t| *t).map(|t| t.elapsed());
        match since_ours {
            // Input newer than ours (with a little slack) was the user's.
            Some(o) if idle + 0.15 >= o.as_secs_f64() => None,
            _ => Some(Duration::from_secs_f64(idle)),
        }
    }

    fn launch(&self, app_name: &str) -> Result<(), String> {
        let ok = std::process::Command::new("/usr/bin/open")
            .arg("-a")
            .arg(app_name)
            .status()
            .is_ok_and(|s| s.success())
            || std::process::Command::new("/usr/bin/open")
                .arg(app_name)
                .status()
                .is_ok_and(|s| s.success());
        if ok {
            Ok(())
        } else {
            Err(format!("macOS couldn't open \"{app_name}\""))
        }
    }

    fn notes(&self) -> Vec<String> {
        let mut n = Vec::new();
        if !unsafe { AXIsProcessTrusted() } {
            n.push("Accessibility permission missing: System Settings › Privacy & Security › Accessibility — allow your terminal app (needed to click, type and read controls).".into());
        }
        if !unsafe { CGPreflightScreenCaptureAccess() } {
            n.push("Screen Recording permission missing: System Settings › Privacy & Security › Screen Recording — allow your terminal app.".into());
        }
        n.push("Element numbers: the Accessibility API. Use cmd (not ctrl) for shortcuts.".into());
        n.push("Moving the mouse or typing pauses the agent. No highlight for point: it describes where things are.".into());
        n
    }
}
