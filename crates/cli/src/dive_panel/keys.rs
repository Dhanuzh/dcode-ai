//! The key that brings the Dive panel up from any app (Windows).

/// Unless the user picks another.
pub const DEFAULT: &str = "ctrl+alt+d";

pub const ALT: u32 = 1;
pub const CTRL: u32 = 2;
pub const SHIFT: u32 = 4;
pub const WIN: u32 = 8;

/// `ctrl+alt+d` as Windows' modifier flags and key code. A plain key, or
/// one with only Shift, would take that key away from every app.
pub fn parse(keys: &str) -> Option<(u32, u32)> {
    let (mut mods, mut key) = (0, None);
    for part in keys.split('+').map(|p| p.trim().to_lowercase()) {
        match part.as_str() {
            "ctrl" | "control" => mods |= CTRL,
            "alt" => mods |= ALT,
            "shift" => mods |= SHIFT,
            "win" | "windows" | "super" => mods |= WIN,
            k if key.is_none() => key = Some(code(k)?),
            _ => return None,
        }
    }
    let key = key?;
    let f_key = (0x70..=0x87).contains(&key);
    (mods & (CTRL | ALT | WIN) != 0 || f_key).then_some((mods, key))
}

fn code(k: &str) -> Option<u32> {
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
        return (1..=24).contains(&n).then_some(0x6F + n);
    }
    match (k, k.as_bytes()) {
        ("space", _) => Some(0x20),
        (_, [c]) if c.is_ascii_alphanumeric() => Some(u32::from(c.to_ascii_uppercase())),
        _ => None,
    }
}

/// `Ctrl+Alt+D`.
pub fn pretty(keys: &str) -> String {
    keys.split('+')
        .map(|p| {
            let p = p.trim();
            let mut c = p.chars();
            c.next().map_or(String::new(), |f| {
                f.to_uppercase()
                    .chain(c.flat_map(char::to_lowercase))
                    .collect()
            })
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_keys_apps_can_spare() {
        assert_eq!(parse(DEFAULT), Some((CTRL | ALT, 0x44)));
        assert_eq!(parse("Win + Shift + Space"), Some((WIN | SHIFT, 0x20)));
        assert_eq!(parse("f9"), Some((0, 0x78)));
        for bad in [
            "d", "shift+d", "ctrl+", "ctrl", "ctrl+a+b", "ctrl+é", "f25", "",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(pretty(DEFAULT), "Ctrl+Alt+D");
    }
}
