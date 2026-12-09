//! Prefix rules for shell commands (`[[rules]]` in `policy.toml`):
//!
//! ```toml
//! [[rules]]
//! prefix = "git push"          # or ["git", "push"]
//! decision = "prompt"          # allow | prompt | forbid
//! reason = "pushes are reviewed first"
//! match = ["git push origin main"]
//! not_match = ["git status"]
//! ```
//!
//! A command is split at `&&`, `||`, `;`, `|` and newlines; each part is
//! split into words (quotes respected). A rule hits a part whose words start
//! with its prefix. `forbid` on any part wins, then `prompt`; `allow` only
//! when every part is allowed by a rule. The `match` / `not_match` examples
//! are checked when the file loads, so a rule that doesn't do what it says
//! fails loudly.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Prompt,
    Forbid,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
enum Prefix {
    Words(Vec<String>),
    Line(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct RawRule {
    prefix: Prefix,
    decision: Decision,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default, rename = "match")]
    matches: Vec<String>,
    #[serde(default)]
    not_match: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefixRule {
    pub prefix: Vec<String>,
    pub decision: Decision,
    pub reason: Option<String>,
    /// The file it came from.
    pub origin: String,
}

impl PrefixRule {
    /// The rule as shown to people: `git push` (forbid).
    pub fn label(&self) -> String {
        format!("`{}`", self.prefix.join(" "))
    }

    fn hits(&self, words: &[String]) -> bool {
        words.len() >= self.prefix.len() && words.iter().zip(&self.prefix).all(|(w, p)| w == p)
    }
}

/// Parse `[[rules]]` entries and check their examples.
pub fn parse(raw: Vec<toml::Value>, origin: &str) -> Result<Vec<PrefixRule>, String> {
    let mut out = Vec::new();
    for (i, v) in raw.into_iter().enumerate() {
        let r: RawRule = v.try_into().map_err(|e| format!("rules[{i}]: {e}"))?;
        let prefix = match r.prefix {
            Prefix::Words(w) => w,
            Prefix::Line(l) => words(&l),
        };
        if prefix.is_empty() {
            return Err(format!("rules[{i}]: empty prefix"));
        }
        let rule = PrefixRule {
            prefix,
            decision: r.decision,
            reason: r.reason,
            origin: origin.to_string(),
        };
        for ex in &r.matches {
            if !parts(ex).iter().any(|p| rule.hits(p)) {
                return Err(format!(
                    "rules[{i}] ({}): example `{ex}` in `match` doesn't match",
                    rule.label()
                ));
            }
        }
        for ex in &r.not_match {
            if parts(ex).iter().any(|p| rule.hits(p)) {
                return Err(format!(
                    "rules[{i}] ({}): example `{ex}` in `not_match` matches",
                    rule.label()
                ));
            }
        }
        out.push(rule);
    }
    Ok(out)
}

/// The decision for `command`, and the rule that made it. `None`: no rule
/// covers it (the mode decides).
pub fn evaluate<'a>(rules: &'a [PrefixRule], command: &str) -> Option<(Decision, &'a PrefixRule)> {
    if rules.is_empty() {
        return None;
    }
    let parts = parts(command);
    let mut worst: Option<(Decision, &PrefixRule)> = None;
    let mut all_allowed = !parts.is_empty();
    for p in &parts {
        // The most specific (longest) rule for this part.
        let hit = rules
            .iter()
            .filter(|r| r.hits(p))
            .max_by_key(|r| (r.prefix.len(), r.decision));
        match hit {
            Some(r) => {
                if r.decision != Decision::Allow {
                    all_allowed = false;
                }
                if worst.is_none_or(|(d, _)| r.decision > d) {
                    worst = Some((r.decision, r));
                }
            }
            None => all_allowed = false,
        }
    }
    match worst {
        Some((Decision::Allow, r)) if all_allowed => Some((Decision::Allow, r)),
        Some((Decision::Allow, _)) | None => None,
        other => other,
    }
}

/// `command` split into simple commands, each as words.
pub fn parts(command: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = command.chars().peekable();
    let (mut sq, mut dq) = (false, false);
    let flush = |cur: &mut String, out: &mut Vec<Vec<String>>| {
        let w = words(cur);
        if !w.is_empty() {
            out.push(w);
        }
        cur.clear();
    };
    while let Some(c) = chars.next() {
        match c {
            '\\' if !sq => {
                cur.push(c);
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            '\'' if !dq => {
                sq = !sq;
                cur.push(c);
            }
            '"' if !sq => {
                dq = !dq;
                cur.push(c);
            }
            ';' | '\n' | '|' | '&' if !sq && !dq => {
                // `2>&1`, `&>` are redirections, not separators.
                if c == '&' && (cur.ends_with('>') || chars.peek() == Some(&'>')) {
                    cur.push(c);
                    continue;
                }
                if matches!(c, '|' | '&') && chars.peek() == Some(&c) {
                    chars.next();
                }
                flush(&mut cur, &mut out);
            }
            _ => cur.push(c),
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// Shell-style words of one simple command (quotes removed, leading
/// `VAR=value` assignments and `sudo`-less wrappers kept as is).
pub fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let (mut sq, mut dq) = (false, false);
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if !sq => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                    in_word = true;
                }
            }
            '\'' if !dq => {
                sq = !sq;
                in_word = true;
            }
            '"' if !sq => {
                dq = !dq;
                in_word = true;
            }
            c if c.is_whitespace() && !sq && !dq => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            _ => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        out.push(cur);
    }
    // Leading env assignments (`FOO=1 cargo test`) don't name the program.
    let skip = out
        .iter()
        .take_while(|w| {
            w.split_once('=').is_some_and(|(k, _)| {
                !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
        })
        .count();
    out.drain(..skip);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(toml_text: &str) -> Result<Vec<PrefixRule>, String> {
        #[derive(Deserialize)]
        struct F {
            rules: Vec<toml::Value>,
        }
        let f: F = toml::from_str(toml_text).unwrap();
        parse(f.rules, "test")
    }

    const RULES: &str = r#"
[[rules]]
prefix = "git push"
decision = "prompt"
reason = "pushes are reviewed"
match = ["git push origin main", "cd x && git push"]
not_match = ["git status", "echo git push"]

[[rules]]
prefix = ["git", "push", "--force"]
decision = "forbid"
match = ["git push --force"]

[[rules]]
prefix = "git"
decision = "allow"

[[rules]]
prefix = "rm -rf"
decision = "forbid"
"#;

    #[test]
    fn prefixes_decide_per_part_and_the_strictest_wins() {
        let r = rules(RULES).unwrap();
        let d = |c: &str| evaluate(&r, c).map(|(d, _)| d);
        assert_eq!(d("git status"), Some(Decision::Allow));
        assert_eq!(d("git log | git diff"), Some(Decision::Allow));
        assert_eq!(d("git push origin main"), Some(Decision::Prompt));
        assert_eq!(d("git push --force"), Some(Decision::Forbid));
        assert_eq!(d("git status && rm -rf /"), Some(Decision::Forbid));
        // Allowed only when every part is: `ls` has no rule.
        assert_eq!(d("git status; ls"), None);
        assert_eq!(d("cargo test"), None);
        assert_eq!(d("FOO=1 git 'push' x"), Some(Decision::Prompt));
        assert_eq!(d("git status 2>&1"), Some(Decision::Allow));
        let (_, rule) = evaluate(&r, "git push").unwrap();
        assert_eq!(rule.reason.as_deref(), Some("pushes are reviewed"));
    }

    #[test]
    fn examples_are_checked_at_load() {
        let bad = rules(
            r#"
[[rules]]
prefix = "npm publish"
decision = "forbid"
match = ["npm install"]
"#,
        )
        .unwrap_err();
        assert!(bad.contains("`npm install` in `match`"), "{bad}");
        let bad = rules(
            r#"
[[rules]]
prefix = "npm"
decision = "allow"
not_match = ["npm publish"]
"#,
        )
        .unwrap_err();
        assert!(bad.contains("in `not_match` matches"), "{bad}");
        assert!(rules("[[rules]]\nprefix = \"\"\ndecision = \"allow\"").is_err());
        assert!(rules("[[rules]]\nprefix = \"x\"\ndecision = \"maybe\"").is_err());
    }
}
