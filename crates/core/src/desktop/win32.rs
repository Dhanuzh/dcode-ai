//! Windows: GDI capture, `SendInput`, low-level hooks to tell the user's
//! own input from ours, UI Automation for the controls, and a click-through
//! layered window for `point`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use image::RgbaImage;
use windows::Win32::Foundation::{
    COLORREF, CloseHandle, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateSolidBrush, DIB_RGB_COLORS, DT_LEFT, DT_NOPREFIX, DT_WORDBREAK,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetDIBits, GetMonitorInfoW,
    HGDIOBJ, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, MonitorFromWindow, PAINTSTRUCT, ReleaseDC, SRCCOPY, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w};

use super::{Backend, Button, Capture, Element, Rect, Window};

/// Marks our own input in `dwExtraInfo` ("dcai").
const MARKER: usize = 0x6463_6169;

fn start() -> Instant {
    static S: OnceLock<Instant> = OnceLock::new();
    *S.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    start().elapsed().as_millis() as u64 + 1
}

/// When the user last used the mouse or keyboard (ms since `start`; 0 =
/// never), outside dcode-ai's own window.
static LAST_PHYSICAL: AtomicU64 = AtomicU64::new(0);
/// Esc-Esc presses so far, and when the last single Esc was.
static ESCAPES: AtomicU64 = AtomicU64::new(0);
static LAST_ESC: AtomicU64 = AtomicU64::new(0);
/// dcode-ai's own top-level window.
static HOME: AtomicIsize = AtomicIsize::new(0);
/// What the user last did: 1 mouse move, 2 click or wheel, 3 key; and the
/// last physical pointer position (x << 32 | y), to ignore sensor jitter.
static LAST_KIND: AtomicU64 = AtomicU64::new(0);
static LAST_PT: AtomicU64 = AtomicU64::new(u64::MAX);
/// Keys held down by the user (auto-repeat isn't new input).
static HELD: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

fn note_physical(kind: u64) {
    LAST_PHYSICAL.store(now_ms(), Ordering::Relaxed);
    LAST_KIND.store(kind, Ordering::Relaxed);
}

/// The Dive panel (dcode-ai's own; clicks and typing there are the user
/// steering, not taking over).
static PANEL: AtomicIsize = AtomicIsize::new(0);

fn find_panel() {
    let t = HSTRING::from(super::PANEL_TITLE);
    let h = unsafe { FindWindowW(PCWSTR::null(), &t) }.map_or(0, |h| h.0 as isize);
    PANEL.store(h, Ordering::Relaxed);
}

fn is_panel(h: HWND) -> bool {
    let p = PANEL.load(Ordering::Relaxed);
    p != 0 && h.0 as isize == p
}

fn home_in_front() -> bool {
    let h = HOME.load(Ordering::Relaxed);
    let f = unsafe { GetForegroundWindow() };
    (h != 0 && f.0 as isize == h) || is_panel(f)
}

/// Whether a screen point is over the Dive panel.
fn over_panel(pt: POINT) -> bool {
    if PANEL.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let w = unsafe { WindowFromPoint(pt) };
    !w.0.is_null() && is_panel(unsafe { GetAncestor(w, GA_ROOT) })
}

unsafe extern "system" fn mouse_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let ev = unsafe { &*(l.0 as *const MSLLHOOKSTRUCT) };
        let ours =
            ev.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0 || ev.dwExtraInfo == MARKER;
        if !ours && !home_in_front() && !over_panel(ev.pt) {
            if w.0 as u32 == WM_MOUSEMOVE {
                let packed = ((ev.pt.x as u32 as u64) << 32) | ev.pt.y as u32 as u64;
                let last = LAST_PT.swap(packed, Ordering::Relaxed);
                let (lx, ly) = ((last >> 32) as u32 as i32, last as u32 as i32);
                if last == u64::MAX || (ev.pt.x - lx).abs() + (ev.pt.y - ly).abs() >= 4 {
                    note_physical(1);
                } else {
                    // Jitter: keep the old point so slow drift still adds up.
                    LAST_PT.store(last, Ordering::Relaxed);
                }
            } else {
                note_physical(2);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

unsafe extern "system" fn key_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let ev = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        let ours = ev.flags.0 & (LLKHF_INJECTED.0 | LLKHF_LOWER_IL_INJECTED.0) != 0
            || ev.dwExtraInfo == MARKER;
        let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        // Auto-repeat of a key already down isn't new input.
        let repeat = HELD.lock().is_ok_and(|mut held| {
            if down {
                if held.contains(&ev.vkCode) {
                    return true;
                }
                held.push(ev.vkCode);
            } else {
                held.retain(|k| *k != ev.vkCode);
            }
            false
        });
        if !ours && !repeat && down && !home_in_front() {
            let now = now_ms();
            note_physical(3);
            if down && ev.vkCode == u32::from(VK_ESCAPE.0) {
                let last = LAST_ESC.load(Ordering::Relaxed);
                if last != 0 && now - last <= 350 {
                    ESCAPES.fetch_add(1, Ordering::Relaxed);
                    LAST_ESC.store(0, Ordering::Relaxed);
                } else {
                    LAST_ESC.store(now, Ordering::Relaxed);
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// The hooks need a thread with a message loop.
fn start_hooks() {
    std::thread::Builder::new()
        .name("dcode-desktop-hooks".into())
        .spawn(|| unsafe {
            let module = GetModuleHandleW(PCWSTR::null())
                .ok()
                .map(|m| HINSTANCE(m.0));
            let _m = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0);
            let _k = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), module, 0);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        })
        .ok();
}

pub struct Win32;

impl Win32 {
    pub fn new() -> Result<Self, String> {
        unsafe {
            // Physical pixels everywhere, so captures, input and UI
            // Automation rectangles agree on scaled displays.
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let _ = start();
        start_hooks();
        Ok(Self)
    }
}

fn hwnd_of(id: &str) -> Option<HWND> {
    let v = usize::from_str_radix(id.trim_start_matches("0x"), 16).ok()?;
    (v != 0).then_some(HWND(v as *mut _))
}

fn id_of(h: HWND) -> String {
    format!("{:x}", h.0 as usize)
}

fn rect(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    }
}

fn title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn app_of(h: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(p);
        if ok.is_err() {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let file = path.rsplit('\\').next().unwrap_or(&path);
        file.strip_suffix(".exe")
            .or_else(|| file.strip_suffix(".EXE"))
            .unwrap_or(file)
            .to_string()
    }
}

fn window(h: HWND) -> Window {
    let mut r = RECT::default();
    let rect = unsafe { GetWindowRect(h, &mut r) }.ok().map(|_| rect(r));
    Window {
        id: id_of(h),
        title: title(h),
        app: app_of(h),
        rect,
    }
}

fn cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED,
            &mut v as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_ok()
        && v != 0
}

unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> BOOL {
    let out = unsafe { &mut *(l.0 as *mut Vec<HWND>) };
    unsafe {
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.0.is_null());
        if IsWindowVisible(h).as_bool()
            && !owned
            && ex & WS_EX_TOOLWINDOW.0 == 0
            && !cloaked(h)
            && !title(h).is_empty()
        {
            out.push(h);
        }
    }
    BOOL(1)
}

fn send(inputs: &[INPUT]) -> Result<(), String> {
    let n = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if n as usize == inputs.len() {
        Ok(())
    } else {
        Err("Windows refused the input (an app running as administrator ignores input from apps that aren't)".into())
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MARKER,
            },
        },
    }
}

fn key_input(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MARKER,
            },
        },
    }
}

/// A key name as a virtual key, plus whether it needs Shift.
fn vk_of(name: &str) -> Option<(VIRTUAL_KEY, bool)> {
    let vk = match name {
        "ctrl" | "control" => VK_CONTROL,
        "shift" => VK_SHIFT,
        "alt" | "option" => VK_MENU,
        "win" | "windows" | "super" | "meta" | "cmd" | "command" => VK_LWIN,
        "enter" | "return" => VK_RETURN,
        "tab" => VK_TAB,
        "esc" | "escape" => VK_ESCAPE,
        "backspace" => VK_BACK,
        "delete" | "del" => VK_DELETE,
        "insert" | "ins" => VK_INSERT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" | "pgup" => VK_PRIOR,
        "pagedown" | "pgdn" => VK_NEXT,
        "up" | "arrowup" => VK_UP,
        "down" | "arrowdown" => VK_DOWN,
        "left" | "arrowleft" => VK_LEFT,
        "right" | "arrowright" => VK_RIGHT,
        "space" => VK_SPACE,
        "printscreen" | "prtsc" => VK_SNAPSHOT,
        "menu" | "apps" | "contextmenu" => VK_APPS,
        "capslock" => VK_CAPITAL,
        _ => {
            if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok())
                && (1..=24).contains(&n)
            {
                return Some((VIRTUAL_KEY(VK_F1.0 + n - 1), false));
            }
            let mut chars = name.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                return None;
            };
            let mut buf = [0u16; 2];
            let units = c.encode_utf16(&mut buf);
            if units.len() != 1 {
                return None;
            }
            let scan = unsafe { VkKeyScanW(units[0]) };
            if scan == -1 {
                return None;
            }
            let shift = (scan >> 8) & 1 != 0;
            return Some((VIRTUAL_KEY((scan & 0xff) as u16), shift));
        }
    };
    Some((vk, false))
}

fn extended(vk: VIRTUAL_KEY) -> bool {
    matches!(
        vk,
        VK_INSERT
            | VK_DELETE
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_UP
            | VK_DOWN
            | VK_LEFT
            | VK_RIGHT
            | VK_LWIN
            | VK_APPS
            | VK_SNAPSHOT
    )
}

fn key_event(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) } as u16;
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if extended(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    key_input(vk, scan, flags)
}

#[allow(non_upper_case_globals)]
fn role_of(ct: UIA_CONTROLTYPE_ID) -> Option<&'static str> {
    Some(match ct {
        UIA_ButtonControlTypeId => "button",
        UIA_SplitButtonControlTypeId => "button",
        UIA_CheckBoxControlTypeId => "checkbox",
        UIA_RadioButtonControlTypeId => "radio",
        UIA_ComboBoxControlTypeId => "combo box",
        UIA_EditControlTypeId => "edit",
        UIA_DocumentControlTypeId => "document",
        UIA_HyperlinkControlTypeId => "link",
        UIA_ListItemControlTypeId => "list item",
        UIA_MenuItemControlTypeId => "menu item",
        UIA_TabItemControlTypeId => "tab",
        UIA_TreeItemControlTypeId => "tree item",
        UIA_DataItemControlTypeId => "row",
        UIA_SliderControlTypeId => "slider",
        UIA_SpinnerControlTypeId => "spinner",
        UIA_HeaderItemControlTypeId => "column header",
        _ => return None,
    })
}

fn uia_elements(h: HWND) -> windows::core::Result<Vec<Element>> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        // An app that hangs must not hang the agent.
        if let Ok(u2) = uia.cast::<IUIAutomation2>() {
            let _ = u2.SetConnectionTimeout(2000);
            let _ = u2.SetTransactionTimeout(2000);
        }
        let root = uia.ElementFromHandle(h)?;
        let cache = uia.CreateCacheRequest()?;
        for p in [
            UIA_NamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_IsEnabledPropertyId,
            UIA_IsPasswordPropertyId,
            UIA_HasKeyboardFocusPropertyId,
            UIA_ValueValuePropertyId,
        ] {
            cache.AddProperty(p)?;
        }
        let visible =
            uia.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))?;
        let cond = uia.CreateAndCondition(&uia.ControlViewCondition()?, &visible)?;
        let found = root.FindAllBuildCache(TreeScope_Descendants, &cond, &cache)?;
        let mut out = Vec::new();
        for i in 0..found.Length()? {
            let Ok(e) = found.GetElement(i) else { continue };
            let Some(role) = e.CachedControlType().ok().and_then(role_of) else {
                continue;
            };
            let Ok(r) = e.CachedBoundingRectangle() else {
                continue;
            };
            let name = e.CachedName().map(|b| b.to_string()).unwrap_or_default();
            let value = e
                .GetCachedPropertyValue(UIA_ValueValuePropertyId)
                .ok()
                .map(|v| v.to_string())
                .filter(|v| !v.is_empty());
            // Unnamed panes of an editor are noise; unnamed edits are not.
            if name.trim().is_empty() && value.is_none() && !matches!(role, "edit" | "combo box") {
                continue;
            }
            out.push(Element {
                role: role.to_string(),
                name: name.trim().to_string(),
                value,
                rect: rect(r),
                password: e.CachedIsPassword().is_ok_and(|b| b.as_bool()),
                focused: e.CachedHasKeyboardFocus().is_ok_and(|b| b.as_bool()),
                enabled: e.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true),
            });
            if out.len() >= 600 {
                break;
            }
        }
        Ok(out)
    }
}

/// Text in a picture, line by line, with the recognizer built into Windows
/// (in the languages the user has set up; nothing leaves the computer).
fn ocr(img: &RgbaImage) -> windows::core::Result<Vec<(String, Rect)>> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
    // Small interface text reads much better enlarged.
    let most = OcrEngine::MaxImageDimension()?.max(1);
    let k = (f64::from(most) / f64::from(img.width().max(img.height()))).min(2.0);
    let (w, h) = (
        (f64::from(img.width()) * k) as u32,
        (f64::from(img.height()) * k) as u32,
    );
    let mut big = image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle);
    for px in big.pixels_mut() {
        px.0.swap(0, 2);
    }
    let data = DataWriter::new()?;
    data.WriteBytes(big.as_raw())?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &data.DetachBuffer()?,
        BitmapPixelFormat::Bgra8,
        w as i32,
        h as i32,
    )?;
    let mut out = Vec::new();
    for line in engine.RecognizeAsync(&bitmap)?.join()?.Lines()? {
        let (mut l, mut t, mut r, mut d) = (f32::MAX, f32::MAX, 0f32, 0f32);
        for word in line.Words()? {
            let b = word.BoundingRect()?;
            l = l.min(b.X);
            t = t.min(b.Y);
            r = r.max(b.X + b.Width);
            d = d.max(b.Y + b.Height);
        }
        let px = |v: f32| (f64::from(v) / k).round() as i32;
        let text = line.Text()?.to_string();
        if r > l && !text.trim().is_empty() {
            let at = Rect {
                x: px(l),
                y: px(t),
                w: px(r - l),
                h: px(d - t),
            };
            out.push((text, at));
        }
    }
    Ok(out)
}

impl Backend for Win32 {
    fn name(&self) -> &'static str {
        "Windows"
    }

    fn capture(&self, near: Option<&Window>) -> Result<Capture, String> {
        unsafe {
            let mon = match near.and_then(|w| hwnd_of(&w.id)) {
                Some(h) => MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST),
                None => MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),
            };
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(mon, &mut mi).as_bool() {
                return Err("couldn't read the screen size".into());
            }
            let area = rect(mi.rcMonitor);
            let (w, h) = (area.w, area.h);
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(mem, HGDIOBJ(bmp.0));
            let blit = BitBlt(
                mem,
                0,
                0,
                w,
                h,
                Some(screen),
                area.x,
                area.y,
                SRCCOPY | CAPTUREBLT,
            );
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut buf = vec![0u8; (w * h * 4) as usize];
            let lines = GetDIBits(
                mem,
                bmp,
                0,
                h as u32,
                Some(buf.as_mut_ptr() as *mut _),
                &mut bi,
                DIB_RGB_COLORS,
            );
            SelectObject(mem, old);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            blit.map_err(|e| format!("screen copy failed: {e}"))?;
            if lines == 0 {
                return Err("screen copy failed".into());
            }
            for px in buf.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
                px[3] = 255;
            }
            let image = RgbaImage::from_raw(w as u32, h as u32, buf).ok_or("bad screen size")?;
            Ok(Capture { image, area })
        }
    }

    fn foreground(&self) -> Option<Window> {
        let h = unsafe { GetForegroundWindow() };
        (!h.0.is_null()).then(|| window(h))
    }

    fn windows(&self) -> Result<Vec<Window>, String> {
        let mut hs: Vec<HWND> = Vec::new();
        unsafe { EnumWindows(Some(collect), LPARAM(&mut hs as *mut Vec<HWND> as isize)) }
            .map_err(|e| e.to_string())?;
        Ok(hs.into_iter().map(window).collect())
    }

    fn focus(&self, id: &str) -> Result<(), String> {
        let h = hwnd_of(id).ok_or("bad window id")?;
        let front = || unsafe { GetForegroundWindow() } == h;
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            // Windows lets a background process take the foreground only
            // in some cases; try the ways it allows, checking after each.
            let _ = SetForegroundWindow(h);
            if !front() {
                // Windows lets the process that sent the last input take
                // the foreground. F24 does nothing in apps (Alt would
                // open the menu bar of the window that gets it).
                let _ = send(&[key_event(VK_F24, false), key_event(VK_F24, true)]);
                std::thread::sleep(Duration::from_millis(30));
                let _ = SetForegroundWindow(h);
            }
            if !front() {
                let fg = GetForegroundWindow();
                let theirs = GetWindowThreadProcessId(fg, None);
                let ours = GetCurrentThreadId();
                let _ = AttachThreadInput(ours, theirs, true);
                let _ = BringWindowToTop(h);
                let _ = SetForegroundWindow(h);
                let _ = AttachThreadInput(ours, theirs, false);
            }
            if !front() {
                SwitchToThisWindow(h, true);
            }
            for _ in 0..10 {
                if front() {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        Err(format!(
            "Windows kept \"{}\" in front; click on the window you want instead",
            self.foreground().map(|w| w.title).unwrap_or_default()
        ))
    }

    fn elements(&self, win: &Window) -> Vec<Element> {
        let Some(h) = hwnd_of(&win.id) else {
            return Vec::new();
        };
        // UI Automation is COM; run it on a thread of its own with a time
        // limit, so a stuck app costs at most a few seconds.
        let (tx, rx) = std::sync::mpsc::channel();
        let raw = h.0 as usize;
        std::thread::spawn(move || {
            let _ = tx.send(uia_elements(HWND(raw as *mut _)).unwrap_or_default());
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default()
    }

    fn read_text(&self, img: &RgbaImage) -> Vec<(String, Rect)> {
        // On a thread of its own, like the controls above.
        let (tx, rx) = std::sync::mpsc::channel();
        let img = img.clone();
        std::thread::spawn(move || {
            let _ = tx.send(ocr(&img).unwrap_or_default());
        });
        rx.recv_timeout(Duration::from_secs(4)).unwrap_or_default()
    }

    fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
        unsafe {
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2);
            let nx = ((x - vx) as i64 * 65535 / (vw - 1) as i64) as i32;
            let ny = ((y - vy) as i64 * 65535 / (vh - 1) as i64) as i32;
            send(&[mouse(
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                nx,
                ny,
                0,
            )])
        }
    }

    fn button(&self, b: Button, down: bool) -> Result<(), String> {
        let f = match (b, down) {
            (Button::Left, true) => MOUSEEVENTF_LEFTDOWN,
            (Button::Left, false) => MOUSEEVENTF_LEFTUP,
            (Button::Right, true) => MOUSEEVENTF_RIGHTDOWN,
            (Button::Right, false) => MOUSEEVENTF_RIGHTUP,
            (Button::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
            (Button::Middle, false) => MOUSEEVENTF_MIDDLEUP,
        };
        send(&[mouse(f, 0, 0, 0)])
    }

    fn scroll(&self, x: i32, y: i32, clicks: i32) -> Result<(), String> {
        self.move_to(x, y)?;
        std::thread::sleep(Duration::from_millis(30));
        send(&[mouse(
            MOUSEEVENTF_WHEEL,
            0,
            0,
            (clicks * WHEEL_DELTA as i32) as u32,
        )])
    }

    fn key(&self, chord: &[String]) -> Result<(), String> {
        let mut keys = Vec::new();
        for k in chord {
            let (vk, shift) = vk_of(k).ok_or_else(|| format!("unknown key \"{k}\""))?;
            if shift && !keys.contains(&VK_SHIFT) {
                keys.insert(0, VK_SHIFT);
            }
            keys.push(vk);
        }
        let mut inputs: Vec<INPUT> = keys.iter().map(|&k| key_event(k, false)).collect();
        inputs.extend(keys.iter().rev().map(|&k| key_event(k, true)));
        send(&inputs)
    }

    fn text(&self, s: &str) -> Result<(), String> {
        // Long text goes in through the clipboard: editors (WinUI,
        // Electron) garble Unicode keys that come faster than they draw.
        if s.chars().count() > 24
            && clipboard::paste(s, || self.key(&["ctrl".into(), "v".into()])).is_ok()
        {
            return Ok(());
        }
        let mut keys: Vec<[INPUT; 2]> = Vec::new();
        for c in s.chars() {
            match c {
                '\n' => keys.push([key_event(VK_RETURN, false), key_event(VK_RETURN, true)]),
                '\r' => {}
                '\t' => keys.push([key_event(VK_TAB, false), key_event(VK_TAB, true)]),
                _ => {
                    let mut buf = [0u16; 2];
                    for &u in c.encode_utf16(&mut buf).iter() {
                        keys.push([
                            key_input(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE),
                            key_input(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
                        ]);
                    }
                }
            }
        }
        for pair in &keys {
            send(pair)?;
            std::thread::sleep(Duration::from_millis(30));
        }
        Ok(())
    }

    fn window_at(&self, x: i32, y: i32) -> Option<String> {
        let h = unsafe { WindowFromPoint(POINT { x, y }) };
        if h.0.is_null() {
            return None;
        }
        Some(id_of(unsafe { GetAncestor(h, GA_ROOT) }))
    }

    fn make_way(&self, points: &[(i32, i32)]) {
        let covered = || points.iter().any(|&(x, y)| over_panel(POINT { x, y }));
        find_panel();
        if !covered() {
            return;
        }
        let h = HWND(PANEL.load(Ordering::Relaxed) as *mut _);
        let mut r = RECT::default();
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let known = unsafe {
            GetWindowRect(h, &mut r).is_ok()
                && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi)
                    .as_bool()
        };
        let rect = |r: RECT| Rect {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        };
        if !known {
            return;
        }
        let Some((x, y)) = super::aside(rect(r), rect(mi.rcWork), points) else {
            return;
        };
        // A short glide, so the user sees where it went.
        for i in 1..=10 {
            let k = 1.0 - (1.0 - i as f32 / 10.0).powi(3);
            let at = |from: i32, to: i32| from + ((to - from) as f32 * k).round() as i32;
            unsafe {
                let _ = SetWindowPos(
                    h,
                    None,
                    at(r.left, x),
                    at(r.top, y),
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
            std::thread::sleep(Duration::from_millis(14));
        }
        for _ in 0..20 {
            if !covered() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn is_home(&self, id: &str, home: &str) -> bool {
        id == home || hwnd_of(id).is_some_and(is_panel)
    }

    fn set_home(&self, id: &str) {
        if let Some(h) = hwnd_of(id) {
            HOME.store(h.0 as isize, Ordering::Relaxed);
        }
    }

    fn physical_input_ago(&self) -> Option<Duration> {
        find_panel();
        let t = LAST_PHYSICAL.load(Ordering::Relaxed);
        (t != 0).then(|| Duration::from_millis(now_ms().saturating_sub(t)))
    }

    fn physical_kind(&self) -> &'static str {
        match LAST_KIND.load(Ordering::Relaxed) {
            1 => "moved the mouse",
            2 => "clicked or scrolled",
            3 => "pressed a key",
            _ => "used the mouse or keyboard",
        }
    }

    fn escapes(&self) -> u64 {
        ESCAPES.load(Ordering::Relaxed)
    }

    fn launch(&self, app: &str) -> Result<(), String> {
        let r = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(app),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if r.0 as isize > 32 {
            Ok(())
        } else {
            Err(format!("Windows couldn't start \"{app}\""))
        }
    }

    fn highlight(&self, r: Option<Rect>, note: &str) -> Result<bool, String> {
        overlay::show(r, note);
        Ok(true)
    }

    fn notes(&self) -> Vec<String> {
        vec![
            "Element numbers: UI Automation (most apps; games and some custom-drawn apps share none — click by x, y there).".into(),
            "Input: SendInput. Apps running as administrator ignore it unless dcode-ai runs as administrator too.".into(),
            "Stop: moving the mouse or typing pauses the agent; Esc twice stops it.".into(),
        ]
    }
}

/// Text in through the clipboard, putting back the user's text after.
mod clipboard {
    use super::*;
    use windows::Win32::Foundation::{HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

    fn open() -> Result<(), String> {
        for _ in 0..10 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err("the clipboard is busy".into())
    }

    fn read() -> Option<Vec<u16>> {
        unsafe {
            let h = GetClipboardData(u32::from(CF_UNICODETEXT.0)).ok()?;
            let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            let v = std::slice::from_raw_parts(p, n).to_vec();
            let _ = GlobalUnlock(HGLOBAL(h.0));
            Some(v)
        }
    }

    fn write(text: &[u16]) -> Result<(), String> {
        unsafe {
            let mem =
                GlobalAlloc(GMEM_MOVEABLE, (text.len() + 1) * 2).map_err(|e| e.to_string())?;
            let p = GlobalLock(mem) as *mut u16;
            if p.is_null() {
                return Err("clipboard memory".into());
            }
            std::ptr::copy_nonoverlapping(text.as_ptr(), p, text.len());
            *p.add(text.len()) = 0;
            let _ = GlobalUnlock(mem);
            let _ = EmptyClipboard();
            SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(mem.0)))
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
    }

    pub fn paste(text: &str, ctrl_v: impl Fn() -> Result<(), String>) -> Result<(), String> {
        let units: Vec<u16> = text
            .replace("\r\n", "\n")
            .replace('\n', "\r\n")
            .encode_utf16()
            .collect();
        open()?;
        let old = read();
        let set = write(&units);
        let _ = unsafe { CloseClipboard() };
        set?;
        let pasted = ctrl_v();
        // Let the app read it before the user's text goes back.
        std::thread::sleep(Duration::from_millis(300));
        if open().is_ok() {
            match &old {
                Some(o) => {
                    let _ = write(o);
                }
                None => {
                    let _ = unsafe { EmptyClipboard() };
                }
            }
            let _ = unsafe { CloseClipboard() };
        }
        pasted
    }
}

/// The `point` highlight: a click-through, always-on-top window that isn't
/// captured in screenshots.
mod overlay {
    use super::*;
    use std::sync::Mutex;

    static HWND_RAW: AtomicIsize = AtomicIsize::new(0);
    static NOTE: Mutex<String> = Mutex::new(String::new());
    /// Size of the outlined box (the note goes below it).
    static BOX: Mutex<(i32, i32)> = Mutex::new((0, 0));
    /// Magenta is the transparent colour.
    const KEY: COLORREF = COLORREF(0x00FF00FF);
    const ORANGE: COLORREF = COLORREF(0x001F5AFF);
    const PAD: i32 = 6;
    const NOTE_H: i32 = 64;
    const NOTE_W: i32 = 360;
    const WM_SHOW: u32 = WM_APP + 1;

    unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(h, &mut ps);
                    let mut r = RECT::default();
                    let _ = GetClientRect(h, &mut r);
                    let key = CreateSolidBrush(KEY);
                    let orange = CreateSolidBrush(ORANGE);
                    FillRect(dc, &r, key);
                    let note = NOTE.lock().map(|n| n.clone()).unwrap_or_default();
                    let (bw, bh) = BOX.lock().map(|b| *b).unwrap_or((r.right, r.bottom));
                    let box_bottom = bh;
                    // A 4-px outline around the control.
                    for edge in [
                        RECT {
                            left: 0,
                            top: 0,
                            right: bw,
                            bottom: 4,
                        },
                        RECT {
                            left: 0,
                            top: bh - 4,
                            right: bw,
                            bottom: bh,
                        },
                        RECT {
                            left: 0,
                            top: 0,
                            right: 4,
                            bottom: bh,
                        },
                        RECT {
                            left: bw - 4,
                            top: 0,
                            right: bw,
                            bottom: bh,
                        },
                    ] {
                        FillRect(dc, &edge, orange);
                    }
                    if !note.is_empty() {
                        let mut nr = RECT {
                            left: 0,
                            top: box_bottom + 4,
                            right: NOTE_W,
                            bottom: r.bottom,
                        };
                        FillRect(dc, &nr, orange);
                        nr.left += 8;
                        nr.top += 6;
                        nr.right -= 8;
                        SetBkMode(dc, TRANSPARENT);
                        SetTextColor(dc, COLORREF(0x00FFFFFF));
                        let mut text: Vec<u16> = note.encode_utf16().collect();
                        DrawTextW(dc, &mut text, &mut nr, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
                    }
                    let _ = DeleteObject(HGDIOBJ(key.0));
                    let _ = DeleteObject(HGDIOBJ(orange.0));
                    let _ = EndPaint(h, &ps);
                    LRESULT(0)
                }
                WM_SHOW => {
                    if w.0 == 0 {
                        let _ = ShowWindow(h, SW_HIDE);
                    } else {
                        let r = &*(l.0 as *const Rect);
                        let _ = SetWindowPos(
                            h,
                            Some(HWND_TOPMOST),
                            r.x,
                            r.y,
                            r.w,
                            r.h,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                        let _ = InvalidateRect(Some(h), None, true);
                    }
                    LRESULT(0)
                }
                _ => DefWindowProcW(h, msg, w, l),
            }
        }
    }

    fn ensure() -> Option<HWND> {
        let raw = HWND_RAW.load(Ordering::Acquire);
        if raw != 0 {
            return Some(HWND(raw as *mut _));
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let module = GetModuleHandleW(PCWSTR::null())
                .ok()
                .map(|m| HINSTANCE(m.0));
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: module.unwrap_or_default(),
                lpszClassName: w!("dcode_ai_point"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let h = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                w!("dcode_ai_point"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                module,
                None,
            );
            let Ok(h) = h else {
                let _ = tx.send(0isize);
                return;
            };
            let _ = SetLayeredWindowAttributes(h, KEY, 255, LWA_COLORKEY);
            // Never in our own screenshots.
            let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
            let _ = tx.send(h.0 as isize);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        let raw = rx.recv_timeout(Duration::from_secs(3)).unwrap_or(0);
        if raw == 0 {
            return None;
        }
        HWND_RAW.store(raw, Ordering::Release);
        Some(HWND(raw as *mut _))
    }

    pub fn show(r: Option<Rect>, note: &str) {
        let Some(h) = ensure() else { return };
        if let Ok(mut n) = NOTE.lock() {
            *n = note.to_string();
        }
        match r {
            None => unsafe {
                let _ = PostMessageW(Some(h), WM_SHOW, WPARAM(0), LPARAM(0));
            },
            Some(r) => {
                if let Ok(mut b) = BOX.lock() {
                    *b = (r.w + 2 * PAD, r.h + 2 * PAD);
                }
                let full = Rect {
                    x: r.x - PAD,
                    y: r.y - PAD,
                    w: (r.w + 2 * PAD).max(if note.is_empty() { 0 } else { NOTE_W }),
                    h: r.h + 2 * PAD + if note.is_empty() { 0 } else { NOTE_H },
                };
                // SendMessage waits for the window thread, so `full` lives
                // long enough.
                unsafe {
                    SendMessageW(
                        h,
                        WM_SHOW,
                        Some(WPARAM(1)),
                        Some(LPARAM(&full as *const Rect as isize)),
                    );
                }
            }
        }
    }
}
