//! Reduced motion (Codex's `MotionMode`): no spinners, blinking or shimmer,
//! and streamed replies shown at once. On with `[ui] animations = false`,
//! `/motion off`, or when a screen reader is found at start — a reader
//! re-reads whatever changes on screen, so animation is noise to it.

use std::sync::atomic::{AtomicBool, Ordering};

static REDUCED: AtomicBool = AtomicBool::new(false);

/// Whether motion is reduced.
pub fn reduced() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

pub fn set_reduced(on: bool) {
    REDUCED.store(on, Ordering::Relaxed);
}

/// A spinner frame, or a still `●` in reduced motion.
pub fn frame<'a>(frames: &[&'a str], tick: usize) -> &'a str {
    frame_with(reduced(), frames, tick)
}

fn frame_with<'a>(reduced: bool, frames: &[&'a str], tick: usize) -> &'a str {
    if reduced || frames.is_empty() {
        "●"
    } else {
        frames[tick % frames.len()]
    }
}

/// Whether a screen reader is running (best effort, may take a moment:
/// call off the UI thread).
pub fn screen_reader_running() -> bool {
    detect()
}

#[cfg(windows)]
fn detect() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETSCREENREADER, SystemParametersInfoW};
    let mut enabled: windows_sys::core::BOOL = 0;
    // SAFETY: SPI_GETSCREENREADER writes one BOOL to this valid pointer.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETSCREENREADER,
            0,
            (&mut enabled as *mut windows_sys::core::BOOL).cast(),
            0,
        )
    };
    if ok != 0 && enabled != 0 {
        return true;
    }
    // Narrator doesn't set the flag.
    std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq Narrator.exe", "/NH"])
        .creation_flags_no_window()
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("Narrator.exe"))
        .unwrap_or(false)
}

#[cfg(windows)]
trait NoWindow {
    fn creation_flags_no_window(&mut self) -> &mut Self;
}

#[cfg(windows)]
impl NoWindow for std::process::Command {
    fn creation_flags_no_window(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0800_0000)
    }
}

#[cfg(target_os = "macos")]
fn detect() -> bool {
    std::process::Command::new("defaults")
        .args(["read", "com.apple.universalaccess", "voiceOverOnOffKey"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "1")
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn detect() -> bool {
    // Orca, the Linux screen reader, runs as a process of that name.
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return false;
    };
    dir.flatten().any(|e| {
        e.file_name()
            .to_str()
            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
            && std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == "orca")
    })
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn detect() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_stand_still_when_reduced() {
        let frames = ["a", "b", "c"];
        assert_eq!(frame_with(false, &frames, 4), "b");
        assert_eq!(frame_with(true, &frames, 4), "●");
    }
}
