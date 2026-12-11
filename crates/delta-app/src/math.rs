//! TeX to Unicode for display-only math.
//!
//! Notes stay plain markdown: a `$…$` or `$$…$$` run keeps every character in
//! the buffer, so the caret mapping never moves. The drawn text is this
//! converter's output, painted in place of the hidden source. It covers the
//! math people write in notes — Greek letters, operators, fractions, roots,
//! powers and subscripts — not the whole TeX language.

/// Convert one TeX run (the text between the dollars) to Unicode.
pub fn to_unicode(tex: &str) -> String {
    let chars: Vec<char> = tex.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        match ch {
            '\\' => {
                let (name, next) = command(&chars, i + 1);
                i = next;
                match name.as_str() {
                    "frac" | "dfrac" | "tfrac" => {
                        let (top, after_top) = group(&chars, i);
                        let (bottom, after_bottom) = group(&chars, after_top);
                        i = after_bottom;
                        out.push_str(&fraction(&top, &bottom));
                    }
                    "sqrt" => {
                        let (body, after) = group(&chars, i);
                        i = after;
                        out.push('√');
                        out.push_str(&wrap(&to_unicode(&body)));
                    }
                    "text" | "mathrm" | "mathbf" | "mathit" | "operatorname" => {
                        let (body, after) = group(&chars, i);
                        i = after;
                        out.push_str(&to_unicode(&body));
                    }
                    "left" | "right" | "big" | "Big" | "bigl" | "bigr" => {
                        // The delimiter after these is printed by itself.
                    }
                    _ => {
                        if let Some(symbol) = symbol(&name) {
                            out.push_str(symbol);
                        } else {
                            // An unknown command keeps its name, so a typo shows.
                            out.push_str(&name);
                        }
                    }
                }
            }
            '^' | '_' => {
                let script = ch == '^';
                let (body, after) = group(&chars, i + 1);
                i = after;
                let text = to_unicode(&body);
                out.push_str(&script_text(&text, script));
            }
            '{' | '}' => {
                i += 1;
            }
            '*' => {
                // `*` only multiplies in TeX when it is written; keep it.
                out.push('·');
                i += 1;
            }
            _ => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

/// A command name starting at `start`, and the index after it.
fn command(chars: &[char], start: usize) -> (String, usize) {
    let mut i = start;
    let mut name = String::new();
    while i < chars.len() && chars[i].is_ascii_alphabetic() {
        name.push(chars[i]);
        i += 1;
    }
    if name.is_empty() && i < chars.len() {
        // `\,` `\;` `\{` and friends are single-character commands.
        name.push(chars[i]);
        i += 1;
    }
    (name, i)
}

/// A braced group, or the single next character, and the index after it.
fn group(chars: &[char], start: usize) -> (String, usize) {
    let mut i = start;
    if chars.get(i) == Some(&'{') {
        let mut depth = 0usize;
        let mut body = String::new();
        while i < chars.len() {
            match chars[i] {
                '{' => {
                    depth += 1;
                    if depth > 1 {
                        body.push('{');
                    }
                }
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return (body, i + 1);
                    }
                    body.push('}');
                }
                other => body.push(other),
            }
            i += 1;
        }
        return (body, i);
    }
    match chars.get(i) {
        Some(&ch) => (ch.to_string(), i + 1),
        None => (String::new(), i),
    }
}

fn fraction(top: &str, bottom: &str) -> String {
    format!("{}⁄{}", wrap(&to_unicode(top)), wrap(&to_unicode(bottom)))
}

/// Parenthesise a part that has more than one term.
fn wrap(text: &str) -> String {
    let simple = text.chars().count() <= 1
        || text
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '√' || ch == 'π');
    if simple {
        text.to_string()
    } else {
        format!("({text})")
    }
}

fn script_text(text: &str, superscript: bool) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        let mapped = if superscript {
            superscript_char(ch)
        } else {
            subscript_char(ch)
        };
        match mapped {
            Some(mapped) => out.push(mapped),
            // No Unicode form (a whole word, say): mark it the TeX way.
            None => return format!("{}{text}", if superscript { "^" } else { "_" }),
        }
    }
    out
}

fn superscript_char(ch: char) -> Option<char> {
    Some(match ch {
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
        '-' => '⁻',
        '=' => '⁼',
        '(' => '⁽',
        ')' => '⁾',
        'n' => 'ⁿ',
        'i' => 'ⁱ',
        _ => return None,
    })
}

fn subscript_char(ch: char) -> Option<char> {
    Some(match ch {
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
        '-' => '₋',
        '=' => '₌',
        '(' => '₍',
        ')' => '₎',
        'a' => 'ₐ',
        'e' => 'ₑ',
        'o' => 'ₒ',
        'x' => 'ₓ',
        'i' => 'ᵢ',
        'n' => 'ₙ',
        _ => return None,
    })
}

/// Greek letters and the operators a note usually needs.
fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ε",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "φ",
        "varphi" => "φ",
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
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "iint" => "∬",
        "oint" => "∮",
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "div" => "÷",
        "cdot" => "·",
        "ast" => "∗",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "propto" => "∝",
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" => "⇔",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "supset" => "⊃",
        "subseteq" => "⊆",
        "supseteq" => "⊇",
        "cup" => "∪",
        "cap" => "∩",
        "emptyset" => "∅",
        "forall" => "∀",
        "exists" => "∃",
        "neg" => "¬",
        "land" => "∧",
        "lor" => "∨",
        "therefore" => "∴",
        "because" => "∵",
        "angle" => "∠",
        "perp" => "⊥",
        "parallel" => "∥",
        "degree" => "°",
        "circ" => "∘",
        "ldots" | "dots" => "…",
        "cdots" => "⋯",
        "quad" | "qquad" | "," | ";" | ":" | "!" | " " => " ",
        "{" => "{",
        "}" => "}",
        "%" => "%",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        "prime" => "′",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::to_unicode;

    #[test]
    fn greek_letters_and_operators_read_as_symbols() {
        assert_eq!(to_unicode("\\alpha + \\beta \\le \\pi"), "α + β ≤ π");
        assert_eq!(to_unicode("\\sum_{i=1}^{n} x_i"), "∑ᵢ₌₁ⁿ xᵢ");
    }

    #[test]
    fn a_fraction_and_a_root_keep_their_parts() {
        assert_eq!(to_unicode("\\frac{a}{b}"), "a⁄b");
        assert_eq!(to_unicode("\\frac{1}{x + 1}"), "1⁄(x + 1)");
        assert_eq!(to_unicode("\\sqrt{2}"), "√2");
    }

    #[test]
    fn a_word_that_has_no_script_form_stays_readable() {
        assert_eq!(to_unicode("x^{max}"), "x^max");
        assert_eq!(to_unicode("a_1 + a_2"), "a₁ + a₂");
    }

    #[test]
    fn ordinary_text_passes_through() {
        assert_eq!(to_unicode("E = mc^2"), "E = mc²");
        assert_eq!(to_unicode("\\text{if } x > 0"), "if  x > 0");
    }
}
