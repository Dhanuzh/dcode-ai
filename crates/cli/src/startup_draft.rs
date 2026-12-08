//! Type while the session starts (Codex's startup draft). While the provider,
//! MCP servers and tools come up, keys go into a one-line draft
//! (`› text · starting…`); the session opens with it in the prompt, or
//! sends it when you pressed Enter. Ctrl+C quits.
//!
//! On Unix only echo, line editing and signals are switched off (output
//! processing stays on, so anything printed meanwhile still starts at the
//! left edge); on Windows the console's raw mode does the same.

use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

/// What was typed before the session was ready.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    /// Enter was pressed: send it as soon as the session opens.
    pub send: bool,
}

struct Running {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<Draft>,
    #[cfg(unix)]
    saved: libc::termios,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);
static RESULT: Mutex<Option<Draft>> = Mutex::new(None);

/// Start taking keys (a terminal on both ends only).
pub fn start() {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return;
    }
    let Ok(mut running) = RUNNING.lock() else {
        return;
    };
    if running.is_some() {
        return;
    }
    #[cfg(unix)]
    let saved = {
        // SAFETY: plain termios calls on stdin with a zeroed, then filled, struct.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut t) != 0 {
                return;
            }
            let saved = t;
            t.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
            t.c_iflag &= !(libc::IXON | libc::ICRNL);
            t.c_cc[libc::VMIN] = 1;
            t.c_cc[libc::VTIME] = 0;
            if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &t) != 0 {
                return;
            }
            saved
        }
    };
    #[cfg(windows)]
    if crossterm::terminal::enable_raw_mode().is_err() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let thread = std::thread::spawn(move || read_keys(&flag));
    *running = Some(Running {
        stop,
        thread,
        #[cfg(unix)]
        saved,
    });
}

fn restore(#[cfg(unix)] saved: &libc::termios) {
    #[cfg(unix)]
    // SAFETY: restores the attributes read in `start`.
    unsafe {
        libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, saved);
    }
    #[cfg(windows)]
    let _ = crossterm::terminal::disable_raw_mode();
}

/// Stop taking keys and give the terminal back; what was typed is kept for
/// [`take`].
pub fn stop() {
    let Some(r) = RUNNING.lock().ok().and_then(|mut g| g.take()) else {
        return;
    };
    r.stop.store(true, Ordering::Relaxed);
    let draft = r.thread.join().unwrap_or_default();
    restore(
        #[cfg(unix)]
        &r.saved,
    );
    if let Ok(mut res) = RESULT.lock() {
        let prev = res.take().unwrap_or_default();
        *res = Some(Draft {
            text: prev.text + &draft.text,
            send: prev.send || draft.send,
        });
    }
}

/// Stop, and what was typed (nothing typed → `None`).
pub fn take() -> Option<Draft> {
    stop();
    RESULT
        .lock()
        .ok()
        .and_then(|mut r| r.take())
        .filter(|d| !d.text.trim().is_empty())
}

fn show(text: &str) {
    let width = crossterm::terminal::size()
        .map(|(w, _)| w as usize)
        .unwrap_or(80);
    let room = width.saturating_sub(18).max(10);
    let chars: Vec<char> = text.chars().filter(|c| *c != '\n').collect();
    let tail: String = chars[chars.len().saturating_sub(room)..].iter().collect();
    let mut out = std::io::stdout();
    let _ = write!(
        out,
        "\r\x1b[2K\x1b[2m›\x1b[0m {tail}\x1b[2m · starting…\x1b[0m"
    );
    let _ = out.flush();
}

fn read_keys(stop: &AtomicBool) -> Draft {
    let mut draft = Draft::default();
    let mut shown = false;
    while !stop.load(Ordering::Relaxed) {
        if !crossterm::event::poll(Duration::from_millis(40)).unwrap_or(false) {
            continue;
        }
        let Ok(ev) = crossterm::event::read() else {
            break;
        };
        if apply(&mut draft, &ev) == Step::Quit {
            // `_running`: on Windows `restore` needs nothing from it.
            if let Some(_running) = RUNNING.lock().ok().and_then(|mut g| g.take()) {
                restore(
                    #[cfg(unix)]
                    &_running.saved,
                );
            }
            let _ = write!(std::io::stdout(), "\r\x1b[2K");
            let _ = std::io::stdout().flush();
            std::process::exit(130);
        }
        if !draft.text.is_empty() || shown {
            show(&draft.text);
            shown = true;
        }
    }
    if shown {
        let _ = write!(std::io::stdout(), "\r\x1b[2K");
        let _ = std::io::stdout().flush();
    }
    draft
}

#[derive(Debug, PartialEq)]
enum Step {
    Go,
    Quit,
}

/// One key into the draft.
fn apply(draft: &mut Draft, ev: &Event) -> Step {
    match ev {
        Event::Key(k) if k.kind != KeyEventKind::Release => {
            let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
            match k.code {
                KeyCode::Char('c') if ctrl => return Step::Quit,
                KeyCode::Char('u') if ctrl => draft.text.clear(),
                KeyCode::Char('w') if ctrl => {
                    let t = draft.text.trim_end().to_string();
                    let cut = t.rfind(' ').map(|i| i + 1).unwrap_or(0);
                    draft.text.truncate(cut);
                }
                KeyCode::Char(c) if !ctrl && !draft.send => draft.text.push(c),
                KeyCode::Backspace if !draft.send => {
                    draft.text.pop();
                }
                KeyCode::Enter if k.modifiers.contains(KeyModifiers::SHIFT) => {
                    draft.text.push('\n')
                }
                KeyCode::Enter if !draft.text.trim().is_empty() => draft.send = true,
                KeyCode::Esc => {
                    draft.text.clear();
                    draft.send = false;
                }
                _ => {}
            }
        }
        Event::Paste(s) if !draft.send => draft.text.push_str(s),
        _ => {}
    }
    Step::Go
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEvent;

    fn key(code: KeyCode, m: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, m))
    }

    #[test]
    fn keys_build_the_draft() {
        let mut d = Draft::default();
        for c in "fix the tets".chars() {
            apply(&mut d, &key(KeyCode::Char(c), KeyModifiers::NONE));
        }
        apply(&mut d, &key(KeyCode::Backspace, KeyModifiers::NONE));
        apply(&mut d, &key(KeyCode::Backspace, KeyModifiers::NONE));
        apply(&mut d, &key(KeyCode::Char('s'), KeyModifiers::NONE));
        apply(&mut d, &key(KeyCode::Char('t'), KeyModifiers::NONE));
        assert_eq!(d.text, "fix the test");
        apply(&mut d, &key(KeyCode::Enter, KeyModifiers::NONE));
        assert!(d.send);
        // After Enter, typing waits for the session.
        apply(&mut d, &key(KeyCode::Char('x'), KeyModifiers::NONE));
        assert_eq!(d.text, "fix the test");
        assert_eq!(
            apply(&mut d, &key(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Step::Quit
        );
    }

    #[test]
    fn enter_on_nothing_sends_nothing() {
        let mut d = Draft::default();
        apply(&mut d, &key(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!d.send);
    }
}
