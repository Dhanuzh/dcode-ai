//! Steps of a saved task on the machine whose desktop it is: how an action
//! is written down, and how it's found again later.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Backend, Element, Reply, State, act, acts, home_in_front, look};

/// How long a step waits for its window or control to appear.
const PATIENCE: Duration = Duration::from_secs(8);

fn same(a: &Element, role: &str, name: &str) -> bool {
    a.role == role && a.name == name
}

/// Controls whose place inside matters more than their name.
fn surface(role: &str) -> bool {
    matches!(
        role,
        "edit" | "document" | "list" | "table" | "tree" | "image" | "slider" | "pane"
    )
}

/// What `v` aims at, by name, or else as a spot in the window.
fn aim(b: &dyn Backend, st: &State, v: &Value) -> Option<(&'static str, Value)> {
    let look = st.look.as_ref()?;
    let by_name = |i: usize| {
        let e = &look.elements[i];
        let twins = |all: &[Element]| all.iter().filter(|x| same(x, &e.role, &e.name)).count();
        json!({
            "role": e.role, "name": e.name,
            "nth": twins(&look.elements[..i]), "of": twins(&look.elements),
        })
    };
    if let Some(n) = v["ref"].as_u64() {
        let i = usize::try_from(n).ok()?.checked_sub(1)?;
        look.elements.get(i)?;
        return Some(("target", by_name(i)));
    }
    let ((x, y), _) = super::target(st, v, b).ok()?;
    let hit = look
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| e.rect.contains(x, y))
        .min_by_key(|(_, e)| e.rect.area());
    if let Some((i, e)) = hit
        && !e.name.is_empty()
        && !surface(&e.role)
    {
        return Some(("target", by_name(i)));
    }
    let w = b.foreground()?.rect?;
    Some((
        "at",
        json!({"x": x - w.x, "y": y - w.y, "w": w.w, "h": w.h}),
    ))
}

/// An action about to run, as a step that can be found again. `None`: it
/// isn't worth keeping (or can't be told).
pub(super) fn write_down(b: &dyn Backend, st: &State, v: &Value) -> Option<Value> {
    let action = v["action"].as_str()?;
    if !acts(action) || matches!(action, "do" | "move") {
        return None;
    }
    let mut s = json!({"action": action});
    if let Some(w) = b.foreground() {
        s["in"] = json!({"app": w.app, "title": w.title});
    }
    for k in [
        "text",
        "submit",
        "key",
        "direction",
        "amount",
        "count",
        "button",
        "app",
    ] {
        if !v[k].is_null() {
            s[k] = v[k].clone();
        }
    }
    let aimed = v.get("ref").is_some() || v.get("x").is_some();
    if aimed {
        let (k, t) = aim(b, st, v)?;
        s[k] = t;
    }
    if action == "drag" {
        for k in ["from", "to"] {
            let (kind, t) = aim(b, st, &v[k])?;
            s[k] = json!({kind: t});
        }
    }
    if action == "type" {
        let look = st.look.as_ref();
        let into = match v["ref"].as_u64() {
            Some(n) => look.and_then(|l| l.elements.get(n as usize - 1)),
            None => look.and_then(|l| l.elements.iter().find(|e| e.focused)),
        };
        // Never written down.
        if into.is_some_and(|e| e.password || crate::dive::is_card_field(&e.name)) {
            return Some(json!({"action": "secret", "in": s["in"]}));
        }
    }
    Some(s)
}

/// After `focus`: which window it was, by program and title.
pub(super) fn note_focused(b: &dyn Backend, s: &mut Value) {
    if s["action"] == "focus"
        && let Some(w) = b.foreground()
    {
        s["to_window"] = json!({"app": w.app, "title": w.title});
    }
}

/// Where a written-down target is now, as `ref` or `x`/`y`.
fn find(b: &dyn Backend, st: &State, s: &Value) -> Result<Value, String> {
    let look = st.look.as_ref().ok_or("no picture of the screen")?;
    if let Some(role) = s["target"]["role"].as_str() {
        let t = &s["target"];
        let name = t["name"].as_str().unwrap_or("");
        let twins: Vec<usize> = (0..look.elements.len())
            .filter(|&i| same(&look.elements[i], role, name))
            .collect();
        let (nth, of) = (
            t["nth"].as_u64().unwrap_or(0) as usize,
            t["of"].as_u64().unwrap_or(1) as usize,
        );
        // A different number of them: any guess could be the wrong one.
        return match twins.get(nth) {
            Some(i) if twins.len() == of => Ok(json!({"ref": i + 1})),
            None if twins.is_empty() => Err(format!("{role} \"{name}\" isn't on the screen")),
            _ => Err(format!(
                "{role} \"{name}\" is there {} times, not {of}",
                twins.len()
            )),
        };
    }
    let at = &s["at"];
    let n = |k: &str| at[k].as_i64().map(|v| v as i32);
    let (Some(x), Some(y), Some(w), Some(h)) = (n("x"), n("y"), n("w"), n("h")) else {
        return Ok(json!({}));
    };
    let r = b
        .foreground()
        .and_then(|w| w.rect)
        .ok_or("the window has no position")?;
    if (r.w - w).abs() > 8 || (r.h - h).abs() > 8 {
        return Err("the window has another size, so the spot to click can't be told".into());
    }
    let to = |v: i32, from: i32, size: u32, len: i32| {
        f64::from(v - from) * f64::from(size) / f64::from(len.max(1))
    };
    Ok(json!({
        "x": to(r.x + x, look.area.x, look.size.0, look.area.w),
        "y": to(r.y + y, look.area.y, look.size.1, look.area.h),
    }))
}

/// Brings a window of `app` to the front; by title when it has several.
fn bring(b: &dyn Backend, w: &Value) -> Result<(), String> {
    let (app, title) = (
        w["app"].as_str().unwrap_or(""),
        w["title"].as_str().unwrap_or(""),
    );
    let all: Vec<_> = b.windows()?.into_iter().filter(|x| x.app == app).collect();
    let pick = match all.as_slice() {
        [] => return Err(format!("{app} isn't open")),
        [one] => one,
        many => many
            .iter()
            .find(|x| x.title == title)
            .ok_or_else(|| format!("{app} has several windows and none is \"{title}\""))?,
    };
    b.focus(&pick.id)
}

/// Does one written-down step, waiting for what it needs to appear.
pub(super) fn step(b: &dyn Backend, st: &mut State, s: &Value) -> Reply {
    let action = s["action"].as_str().unwrap_or("");
    if action == "secret" {
        return Reply::err("ask the user to type it themselves, then go on");
    }
    if let Err(e) = super::guard(b, st) {
        return Reply::err(e);
    }
    if action == "launch" {
        return act(b, st, s);
    }
    if action == "focus" {
        return match bring(b, &s["to_window"]) {
            Ok(()) => Reply::ok("Switched"),
            Err(e) => Reply::err(e),
        };
    }
    if !acts(action) || action == "do" {
        return Reply::err(format!("unknown step `{action}`"));
    }
    let app = s["in"]["app"].as_str().unwrap_or("");
    // An app with several windows: the same one as before, if it's there.
    let title = s["in"]["title"].as_str().unwrap_or("");
    if b.foreground()
        .is_some_and(|w| w.app == app && w.title != title)
        && let Ok(all) = b.windows()
        && let [one] = all
            .iter()
            .filter(|w| w.app == app && w.title == title)
            .collect::<Vec<_>>()[..]
    {
        let _ = b.focus(&one.id);
    }
    let start = Instant::now();
    let mut tried = false;
    loop {
        let late = start.elapsed() > PATIENCE;
        let front = b.foreground().map(|w| w.app).unwrap_or_default();
        let why = if front != app || home_in_front(b, st) {
            // A window that is still opening comes by itself; one that was
            // left behind has to be fetched.
            if !tried && start.elapsed() > Duration::from_millis(1500) {
                tried = true;
                let _ = bring(b, &s["in"]);
            }
            format!("{app} isn't in front ({front} is)")
        } else {
            let seen = look(b, st, true);
            if !seen.ok {
                return seen;
            }
            match ready(b, st, s, action) {
                Ok(v) => return act(b, st, &v),
                Err(e) => e,
            }
        };
        if late {
            return Reply::err(why);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The step as an action for the screen as it is now.
fn ready(b: &dyn Backend, st: &State, s: &Value, action: &str) -> Result<Value, String> {
    let mut v = s.clone();
    if action == "drag" {
        for k in ["from", "to"] {
            v[k] = find(b, st, &s[k])?;
        }
    } else if let Value::Object(at) = find(b, st, s)? {
        for (k, x) in at {
            v[k] = x;
        }
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use image::RgbaImage;

    use super::super::{Button, Capture, Rect, Window};
    use super::*;

    /// A desktop with one window, whose controls and clicks are plain data.
    #[derive(Default)]
    struct Fake {
        elements: Mutex<Vec<Element>>,
        clicks: Mutex<Vec<(i32, i32)>>,
        typed: Mutex<Vec<String>>,
        at: Mutex<(i32, i32)>,
    }

    const APP: Rect = Rect {
        x: 100,
        y: 100,
        w: 400,
        h: 300,
    };

    impl Backend for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn capture(&self, _: Option<&Window>) -> Result<Capture, String> {
            // Every click shows, so an action counts as having an effect.
            let n = self.clicks.lock().unwrap().len() as u8;
            let grey = image::Rgba([n.wrapping_mul(60), 0, 0, 255]);
            Ok(Capture {
                image: RgbaImage::from_pixel(640, 480, grey),
                area: Rect {
                    x: 0,
                    y: 0,
                    w: 640,
                    h: 480,
                },
            })
        }
        fn foreground(&self) -> Option<Window> {
            Some(Window {
                id: "1".into(),
                title: "List".into(),
                app: "notes".into(),
                rect: Some(APP),
            })
        }
        fn windows(&self) -> Result<Vec<Window>, String> {
            Ok(self.foreground().into_iter().collect())
        }
        fn focus(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn elements(&self, _: &Window) -> Vec<Element> {
            self.elements.lock().unwrap().clone()
        }
        fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
            *self.at.lock().unwrap() = (x, y);
            Ok(())
        }
        fn button(&self, _: Button, down: bool) -> Result<(), String> {
            if down {
                self.clicks.lock().unwrap().push(*self.at.lock().unwrap());
            }
            Ok(())
        }
        fn scroll(&self, _: i32, _: i32, _: i32) -> Result<(), String> {
            Ok(())
        }
        fn key(&self, _: &[String]) -> Result<(), String> {
            Ok(())
        }
        fn text(&self, s: &str) -> Result<(), String> {
            self.typed.lock().unwrap().push(s.into());
            Ok(())
        }
        fn window_at(&self, _: i32, _: i32) -> Option<String> {
            Some("1".into())
        }
        fn physical_input_ago(&self) -> Option<Duration> {
            None
        }
        fn launch(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    fn el(role: &str, name: &str, x: i32, y: i32) -> Element {
        Element {
            role: role.into(),
            name: name.into(),
            rect: Rect { x, y, w: 40, h: 20 },
            enabled: true,
            ..Element::default()
        }
    }

    #[test]
    fn a_step_finds_its_button_where_it_is_now() {
        let b = Fake::default();
        let mut st = State::default();
        let buttons = |dx: i32, names: &[&str]| {
            *b.elements.lock().unwrap() = names
                .iter()
                .enumerate()
                .map(|(i, n)| el("button", n, 120 + dx, 200 + 40 * i as i32))
                .collect();
        };
        buttons(0, &["Add", "Save", "Close"]);
        assert!(look(&b, &mut st, true).ok);
        let r = act(&b, &mut st, &json!({"action": "click", "ref": 2}));
        assert!(r.ok, "{}", r.text);
        let step2 = st.steps.pop().unwrap();
        assert_eq!(step2["target"]["name"], "Save");

        // Moved, with another number.
        buttons(90, &["Add", "New", "Extra", "Save"]);
        let r = step(&b, &mut st, &step2);
        assert!(r.ok, "{}", r.text);
        assert_eq!(b.clicks.lock().unwrap().last(), Some(&(230, 330)));

        // Two of them now: never a guess.
        buttons(0, &["Save", "Save", "Add"]);
        assert!(
            find(
                &b,
                &{
                    look(&b, &mut st, true);
                    st
                },
                &step2
            )
            .is_err()
        );
    }

    #[test]
    fn secrets_are_never_written_down() {
        let b = Fake::default();
        let mut st = State::default();
        let mut pw = el("edit", "Password", 120, 200);
        pw.password = true;
        *b.elements.lock().unwrap() = vec![pw, el("edit", "Card number", 120, 240)];
        assert!(look(&b, &mut st, true).ok);
        for n in [1, 2] {
            let v = json!({"action": "type", "ref": n, "text": "hunter2"});
            let s = write_down(&b, &st, &v).unwrap();
            assert_eq!(s["action"], "secret");
            assert!(!s.to_string().contains("hunter2"));
            assert!(!step(&b, &mut st, &s).ok);
        }
        assert!(b.typed.lock().unwrap().is_empty());
    }

    #[test]
    fn a_nameless_spot_needs_the_same_window_size() {
        let b = Fake::default();
        let mut st = State::default();
        assert!(look(&b, &mut st, true).ok);
        let v = json!({"action": "click", "x": 300, "y": 250});
        let mut s = write_down(&b, &st, &v).unwrap();
        assert_eq!(s["at"]["x"], 200);
        let at = find(&b, &st, &s).unwrap();
        assert_eq!(
            (at["x"].as_f64(), at["y"].as_f64()),
            (Some(300.0), Some(250.0))
        );
        s["at"]["w"] = json!(900);
        assert!(find(&b, &st, &s).is_err());
    }
}
