//! TeX math (`$…$`, `$$…$$` in replies) drawn as readable Unicode:
//! `\alpha` → α, `x^2` → x², `x_{i}` → xᵢ, `\frac{a}{b}` → a/b,
//! `\sqrt{x}` → √x. Anything it doesn't know stays as written.

/// `tex` as plain Unicode text.
pub(crate) fn to_unicode(tex: &str) -> String {
    let chars: Vec<char> = tex.chars().collect();
    let mut p = Parser { s: &chars, i: 0 };
    let out = p.sequence(None);
    // Collapse the runs of spaces TeX ignores.
    let mut tidy = String::with_capacity(out.len());
    let mut space = false;
    for c in out.trim().chars() {
        if c == ' ' {
            if !space {
                tidy.push(' ');
            }
            space = true;
        } else {
            tidy.push(c);
            space = false;
        }
    }
    tidy
}

struct Parser<'a> {
    s: &'a [char],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    /// Until `end` (consumed) or the end of input.
    fn sequence(&mut self, end: Option<char>) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if Some(c) == end {
                self.i += 1;
                return out;
            }
            match c {
                '\\' => out.push_str(&self.command()),
                '{' => {
                    self.i += 1;
                    out.push_str(&self.sequence(Some('}')));
                }
                '^' | '_' => {
                    self.i += 1;
                    let arg = self.argument();
                    out.push_str(&script(&arg, c == '^'));
                }
                '~' => {
                    self.i += 1;
                    out.push(' ');
                }
                '&' => {
                    // Alignment points: a space.
                    self.i += 1;
                    out.push(' ');
                }
                _ => {
                    self.i += 1;
                    out.push(c);
                }
            }
        }
        out
    }

    /// One argument: `{…}`, a command, or a single character.
    fn argument(&mut self) -> String {
        while self.peek() == Some(' ') {
            self.i += 1;
        }
        match self.peek() {
            Some('{') => {
                self.i += 1;
                self.sequence(Some('}'))
            }
            Some('\\') => self.command(),
            Some(c) => {
                self.i += 1;
                c.to_string()
            }
            None => String::new(),
        }
    }

    /// `\name` (or `\` + one symbol) at the cursor, rendered.
    fn command(&mut self) -> String {
        self.i += 1; // the backslash
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.i += 1;
        }
        if self.i == start {
            // `\,` `\;` `\{` `\\` …
            let Some(c) = self.peek() else {
                return String::new();
            };
            self.i += 1;
            return match c {
                ',' | ';' | ':' | '!' | ' ' => " ".into(),
                '\\' => "\n".into(),
                other => other.to_string(),
            };
        }
        let name: String = self.s[start..self.i].iter().collect();
        match name.as_str() {
            "frac" | "dfrac" | "tfrac" => {
                let a = self.argument();
                let b = self.argument();
                format!("{}/{}", group(&a), group(&b))
            }
            "sqrt" => {
                // `\sqrt[n]{x}`
                let root = if self.peek() == Some('[') {
                    self.i += 1;
                    let n = self.sequence(Some(']'));
                    script(&n, true)
                } else {
                    String::new()
                };
                let x = self.argument();
                format!("{root}√{}", group(&x))
            }
            "text" | "mathrm" | "mathbf" | "mathit" | "mathsf" | "mathtt" | "operatorname"
            | "textbf" | "textit" | "boldsymbol" | "mathcal" | "mathbb" => {
                let arg = self.argument();
                if name == "mathbb" {
                    arg.chars().map(double_struck).collect()
                } else {
                    arg
                }
            }
            "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "displaystyle" | "limits" => {
                // The delimiter that follows is drawn as itself.
                String::new()
            }
            "begin" | "end" => {
                // `\begin{aligned}`: drop the environment's name.
                let _ = self.argument();
                String::new()
            }
            "overline" | "bar" => format!("{}\u{305}", self.argument()),
            "hat" => format!("{}\u{302}", self.argument()),
            "vec" => format!("{}\u{20d7}", self.argument()),
            "dot" => format!("{}\u{307}", self.argument()),
            "tilde" => format!("{}\u{303}", self.argument()),
            _ => match symbol(&name) {
                Some(s) => s.to_string(),
                None => format!("\\{name}"),
            },
        }
    }
}

/// Wrap in parentheses unless it's one token.
fn group(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= 1 || s.chars().all(|c| c.is_alphanumeric() || c == '.') {
        s.to_string()
    } else {
        format!("({s})")
    }
}

/// `s` as superscript (`up`) or subscript characters, or `^(s)` / `_(s)`
/// when some character has no such form.
fn script(s: &str, up: bool) -> String {
    let mapped: Option<String> = s
        .chars()
        .map(|c| if up { superscript(c) } else { subscript(c) })
        .collect();
    match mapped {
        Some(m) if !m.is_empty() => m,
        _ => {
            let mark = if up { '^' } else { '_' };
            if s.chars().count() == 1 {
                format!("{mark}{s}")
            } else {
                format!("{mark}({s})")
            }
        }
    }
}

fn superscript(c: char) -> Option<char> {
    Some(match c {
        '0' => '⁰',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        '+' => '⁺',
        '-' | '−' => '⁻',
        '=' => '⁼',
        '(' => '⁽',
        ')' => '⁾',
        'n' => 'ⁿ',
        'i' => 'ⁱ',
        'a' => 'ᵃ',
        'b' => 'ᵇ',
        'c' => 'ᶜ',
        'd' => 'ᵈ',
        'e' => 'ᵉ',
        'f' => 'ᶠ',
        'g' => 'ᵍ',
        'h' => 'ʰ',
        'j' => 'ʲ',
        'k' => 'ᵏ',
        'l' => 'ˡ',
        'm' => 'ᵐ',
        'o' => 'ᵒ',
        'p' => 'ᵖ',
        'r' => 'ʳ',
        's' => 'ˢ',
        't' => 'ᵗ',
        'u' => 'ᵘ',
        'v' => 'ᵛ',
        'w' => 'ʷ',
        'x' => 'ˣ',
        'y' => 'ʸ',
        'z' => 'ᶻ',
        'T' => 'ᵀ',
        '′' => '′',
        '*' => '*',
        ' ' => ' ',
        _ => return None,
    })
}

fn subscript(c: char) -> Option<char> {
    Some(match c {
        '0' => '₀',
        '1' => '₁',
        '2' => '₂',
        '3' => '₃',
        '4' => '₄',
        '5' => '₅',
        '6' => '₆',
        '7' => '₇',
        '8' => '₈',
        '9' => '₉',
        '+' => '₊',
        '-' | '−' => '₋',
        '=' => '₌',
        '(' => '₍',
        ')' => '₎',
        'a' => 'ₐ',
        'e' => 'ₑ',
        'h' => 'ₕ',
        'i' => 'ᵢ',
        'j' => 'ⱼ',
        'k' => 'ₖ',
        'l' => 'ₗ',
        'm' => 'ₘ',
        'n' => 'ₙ',
        'o' => 'ₒ',
        'p' => 'ₚ',
        'r' => 'ᵣ',
        's' => 'ₛ',
        't' => 'ₜ',
        'u' => 'ᵤ',
        'v' => 'ᵥ',
        'x' => 'ₓ',
        ' ' => ' ',
        _ => return None,
    })
}

fn double_struck(c: char) -> char {
    match c {
        'R' => 'ℝ',
        'N' => 'ℕ',
        'Z' => 'ℤ',
        'Q' => 'ℚ',
        'C' => 'ℂ',
        'P' => 'ℙ',
        other => other,
    }
}

/// Named functions (`\sin`, `\log`, …) stay words.
const FUNCTIONS: &[&str] = &[
    "sin", "cos", "tan", "log", "ln", "exp", "lim", "max", "min", "sup", "inf", "det", "gcd",
    "arg", "deg", "dim", "ker", "mod", "sec", "csc", "cot", "sinh", "cosh", "tanh", "arcsin",
    "arccos", "arctan", "Pr",
];

fn symbol(name: &str) -> Option<&'static str> {
    if let Some(f) = FUNCTIONS.iter().find(|f| **f == name) {
        return Some(f);
    }
    Some(match name {
        // Greek
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" | "vartheta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" | "varrho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" | "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        // Relations and operators
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "simeq" => "≃",
        "propto" => "∝",
        "ll" => "≪",
        "gg" => "≫",
        "times" => "×",
        "cdot" => "·",
        "div" => "÷",
        "pm" => "±",
        "mp" => "∓",
        "ast" => "∗",
        "circ" => "∘",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "iint" => "∬",
        "oint" => "∮",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "cup" => "∪",
        "cap" => "∩",
        "emptyset" | "varnothing" => "∅",
        "forall" => "∀",
        "exists" => "∃",
        "neg" | "lnot" => "¬",
        "land" | "wedge" => "∧",
        "lor" | "vee" => "∨",
        "to" | "rightarrow" => "→",
        "leftarrow" | "gets" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "ldots" | "dots" | "cdots" => "…",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "prime" => "′",
        "degree" => "°",
        "angle" => "∠",
        "perp" => "⊥",
        "parallel" => "∥",
        "mid" => "∣",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        "quad" => "  ",
        "qquad" => "    ",
        "lvert" | "rvert" | "vert" => "|",
        "lVert" | "rVert" | "Vert" => "‖",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::to_unicode;

    #[test]
    fn common_math_reads_as_text() {
        for (tex, want) in [
            (r"x^2 + y^2 = r^2", "x² + y² = r²"),
            (r"a_{i+1} \le a_i", "aᵢ₊₁ ≤ aᵢ"),
            (r"\frac{1}{2}", "1/2"),
            (r"\frac{a+b}{c}", "(a+b)/c"),
            (r"\sqrt{x^2+1}", "√(x²+1)"),
            (
                r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
                "∑ᵢ₌₁ⁿ i = (n(n+1))/2",
            ),
            (r"\alpha \to \infty", "α → ∞"),
            (r"O(n \log n)", "O(n log n)"),
            (r"x \in \mathbb{R}", "x ∈ ℝ"),
            (r"\text{if } x > 0", "if x > 0"),
            // π has no superscript form.
            (r"e^{i\pi} + 1 = 0", "e^(iπ) + 1 = 0"),
            (r"\left( x \right)", "( x )"),
            (r"\unknown{x}", r"\unknownx"),
        ] {
            assert_eq!(to_unicode(tex), want, "{tex}");
        }
    }
}
