//! What a note says out loud.
//!
//! The editor shows markdown; speech should not. This turns a buffer into the
//! words alone: heading hashes, emphasis markers, table pipes, link targets,
//! code fences and HTML go, the text they decorate stays. Numbers become words
//! because the voice reads words, and the model was trained on words.

/// The words a markdown buffer reads as.
pub fn speakable(markdown: &str) -> String {
    let lines: Vec<&str> = markdown.lines().collect();

    // YAML front matter, when the note opens with a `---` block.
    let mut start = 0;
    if !lines.is_empty() && lines[0].trim() == "---" {
        if let Some(end) = lines.iter().skip(1).take(40).position(|line| line.trim() == "---") {
            start = end + 2;
        }
    }

    let mut out: Vec<String> = Vec::new();
    let mut fence: Option<&str> = None;
    for line in lines.iter().skip(start) {
        let trimmed = line.trim_start();
        if let Some(marker) = fence {
            if trimmed.starts_with(marker) {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            fence = Some("```");
            continue;
        }
        if trimmed.starts_with("~~~") {
            fence = Some("~~~");
            continue;
        }
        if let Some(text) = line_text(line) {
            if !text.is_empty() {
                out.push(text);
            }
        }
    }

    tidy(&collapse(&expand_numbers(&out.join("\n"))))
}

/// One line of markdown as plain text, or `None` when it holds no words.
fn line_text(line: &str) -> Option<String> {
    let mut text = line.trim_start();

    // A rule is punctuation only.
    if is_rule(text) {
        return None;
    }

    // Headings: the hashes are a level, not words.
    let hashes = text.chars().take_while(|ch| *ch == '#').count();
    if hashes > 0 && text[hashes..].starts_with(' ') {
        text = &text[hashes..];
    }

    text = strip_markers(text);

    // A table row: cells, not pipes.
    if text.starts_with('|') {
        let cells: Vec<&str> = text
            .split('|')
            .map(str::trim)
            .filter(|cell| !cell.is_empty())
            .collect();
        if cells.is_empty() {
            return None;
        }
        if cells
            .iter()
            .all(|cell| cell.chars().all(|ch| matches!(ch, '-' | ':')))
        {
            return None;
        }
        let said = cells
            .iter()
            .map(|cell| inline(cell))
            .collect::<Vec<_>>()
            .join(", ");
        let said = said.trim().to_string();
        return if said.is_empty() { None } else { Some(said) };
    }

    let said = inline(text);
    let said = said.trim();
    if said.is_empty() {
        None
    } else {
        Some(said.to_string())
    }
}

/// Quotes, list markers and task boxes, taken away one layer at a time.
fn strip_markers(mut text: &str) -> &str {
    loop {
        let before = text.trim_start();
        let mut rest = before;

        if let Some(after) = rest.strip_prefix('>') {
            rest = after;
        }
        let mut cut = false;
        for marker in ["- [ ] ", "- [x] ", "- [X] ", "* [ ] ", "* [x] "] {
            if let Some(after) = rest.strip_prefix(marker) {
                rest = after;
                cut = true;
                break;
            }
        }
        if !cut {
            for marker in ["- ", "* ", "+ "] {
                if let Some(after) = rest.strip_prefix(marker) {
                    rest = after;
                    cut = true;
                    break;
                }
            }
        }
        if !cut {
            // Ordered lists: `1. ` and `12) `.
            let digits = rest.chars().take_while(|ch| ch.is_ascii_digit()).count();
            if digits > 0 {
                let tail = &rest[digits..];
                if let Some(after) = tail
                    .strip_prefix(". ")
                    .or_else(|| tail.strip_prefix(") "))
                {
                    rest = after;
                }
            }
        }

        if rest == before {
            return rest;
        }
        text = rest;
    }
}

/// A line of only `-`, `*` or `_` marks is a horizontal rule.
fn is_rule(text: &str) -> bool {
    let mut marks = 0;
    for ch in text.chars() {
        match ch {
            '-' | '*' | '_' => marks += 1,
            ' ' | '\t' => {}
            _ => return false,
        }
    }
    marks >= 3
}

/// Inline markdown: markers and targets out, the words they decorate in.
fn inline(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut index = 0;

    while index < chars.len() {
        let ch = chars[index];
        match ch {
            '`' => index += 1,
            '*' | '_' | '~' | '=' => index += 1,
            '\\' => {
                index += 1;
                if let Some(next) = chars.get(index) {
                    out.push(*next);
                    index += 1;
                }
            }
            '<' => {
                // An HTML tag or an autolink: both are markup, not words.
                if let Some(close) = chars[index..].iter().position(|c| *c == '>') {
                    index += close + 1;
                } else {
                    out.push('<');
                    index += 1;
                }
            }
            '!' if chars.get(index + 1) == Some(&'[') => {
                // An image: the alt text and the path both stay out of speech.
                index = skip_image(&chars, index + 1);
            }
            '[' => match inline_link(&chars, index) {
                Some((text, after)) => {
                    out.push_str(&text);
                    out.push(' ');
                    index = after;
                }
                None => {
                    out.push('[');
                    index += 1;
                }
            },
            _ => {
                out.push(ch);
                index += 1;
            }
        }
    }

    out
}

/// `[[wiki|alias]]`, `[text](target)`, `[text][ref]` and `[^1]`, starting at
/// the `[`. Returns the words to say and where to carry on from.
fn inline_link(chars: &[char], index: usize) -> Option<(String, usize)> {
    // `[^1]`: a footnote marker, never read out.
    if chars.get(index + 1) == Some(&'^') {
        let close = chars[index..].iter().position(|c| *c == ']')?;
        return Some((String::new(), index + close + 1));
    }

    // `[[Note]]` and `[[Note|alias]]`.
    if chars.get(index + 1) == Some(&'[') {
        if let Some(close) = find_pair(chars, index + 2) {
            let inner: String = chars[index + 2..close].iter().collect();
            let text = inner.rsplit('|').next().unwrap_or("").trim().to_string();
            return Some((text, close + 2));
        }
    }

    let close = chars[index..].iter().position(|c| *c == ']')? + index;
    let text: String = chars[index + 1..close].iter().collect();
    let after = close + 1;
    let end = match chars.get(after) {
        Some('(') => chars[after..]
            .iter()
            .position(|c| *c == ')')
            .map(|offset| after + offset + 1)
            .unwrap_or(after),
        Some('[') => chars[after..]
            .iter()
            .position(|c| *c == ']')
            .map(|offset| after + offset + 1)
            .unwrap_or(after),
        _ => after,
    };
    Some((text, end))
}

/// Where `]]` starts, for a wiki link that opened before `from`.
fn find_pair(chars: &[char], from: usize) -> Option<usize> {
    let mut at = from;
    while at + 1 < chars.len() {
        if chars[at] == ']' && chars[at + 1] == ']' {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// Skip `![alt](path)`, leaving the index after the closing paren.
fn skip_image(chars: &[char], bracket: usize) -> usize {
    let Some(close) = chars[bracket..].iter().position(|c| *c == ']') else {
        return bracket + 1;
    };
    let after = bracket + close + 1;
    if chars.get(after) != Some(&'(') {
        return after;
    }
    chars[after..]
        .iter()
        .position(|c| *c == ')')
        .map(|offset| after + offset + 1)
        .unwrap_or(after)
}

/// Spell out the numbers in already plain text.
fn expand_numbers(text: &str) -> String {
    text.split(' ')
        .map(expand_word)
        .collect::<Vec<_>>()
        .join(" ")
}

/// One whitespace-separated token: a number becomes words, other tokens pass
/// through with their punctuation and only their digits spelled out.
fn expand_word(word: &str) -> String {
    if !word.chars().any(|ch| ch.is_ascii_digit()) {
        return word.to_string();
    }

    let start = word
        .char_indices()
        .find(|(_, ch)| ch.is_ascii_digit() || *ch == '$')
        .map(|(at, _)| at)
        .unwrap_or(0);
    let end = word
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_ascii_digit())
        .map(|(at, ch)| at + ch.len_utf8())
        .unwrap_or(word.len());

    let head = &word[..start];
    let number = &word[start..end];
    let mut tail = word[end..].to_string();
    let mut suffix = String::new();
    if tail.contains('%') {
        tail = tail.replace('%', "");
        suffix.push_str(" percent");
    }

    let plain = number.trim_start_matches('$');
    let dollar = number.len() != plain.len();

    let spoken = if !plain.is_empty()
        && plain
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch == ',' || ch == '.')
    {
        number_words(plain)
    } else {
        // Mixed, like `mp3` or `v2`: read only the digits.
        let mut said = String::new();
        for ch in plain.chars() {
            if let Some(word) = digit_word(ch) {
                if !said.is_empty() {
                    said.push(' ');
                }
                said.push_str(word);
            }
        }
        said
    };

    if spoken.is_empty() {
        return format!("{head}{tail}");
    }
    if dollar {
        format!("{head}{spoken} dollars{suffix}{tail}")
    } else {
        format!("{head}{spoken}{suffix}{tail}")
    }
}

/// `1,204.5` -> `one thousand two hundred four point five`.
fn number_words(number: &str) -> String {
    let cleaned = number.replace(',', "");
    let (whole, fraction) = match cleaned.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (cleaned.as_str(), None),
    };

    let mut said = match whole.parse::<u64>() {
        Ok(value) if !whole.is_empty() => spell_int(value),
        _ => {
            let mut said = String::new();
            for ch in whole.chars() {
                if let Some(word) = digit_word(ch) {
                    if !said.is_empty() {
                        said.push(' ');
                    }
                    said.push_str(word);
                }
            }
            said
        }
    };
    if said.is_empty() {
        said.push_str("zero");
    }

    if let Some(fraction) = fraction {
        let digits: String = fraction
            .chars()
            .filter(|ch| ch.is_ascii_digit())
            .collect();
        if !digits.is_empty() {
            said.push_str(" point");
            for ch in digits.chars() {
                if let Some(word) = digit_word(ch) {
                    said.push(' ');
                    said.push_str(word);
                }
            }
        }
    }
    said
}

fn digit_word(ch: char) -> Option<&'static str> {
    Some(match ch {
        '0' => "zero",
        '1' => "one",
        '2' => "two",
        '3' => "three",
        '4' => "four",
        '5' => "five",
        '6' => "six",
        '7' => "seven",
        '8' => "eight",
        '9' => "nine",
        _ => return None,
    })
}

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];

const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

fn spell_int(value: u64) -> String {
    const SCALES: [&str; 5] = ["", " thousand", " million", " billion", " trillion"];
    if value < 20 {
        return ONES[value as usize].to_string();
    }
    if value < 100 {
        let tens = TENS[(value / 10) as usize];
        return match value % 10 {
            0 => tens.to_string(),
            ones => format!("{tens} {}", ONES[ones as usize]),
        };
    }

    let mut value = value;
    let mut parts: Vec<String> = Vec::new();
    let mut scale = 0;
    while value > 0 && scale < SCALES.len() {
        let group = value % 1000;
        if group > 0 {
            parts.push(format!("{}{}", under_thousand(group), SCALES[scale]));
        }
        value /= 1000;
        scale += 1;
    }
    parts.reverse();
    parts.join(" ")
}

fn under_thousand(value: u64) -> String {
    let hundreds = value / 100;
    let rest = value % 100;
    match (hundreds, rest) {
        (0, _) => spell_int(rest),
        (_, 0) => format!("{} hundred", ONES[hundreds as usize]),
        (_, rest) => format!("{} hundred {}", ONES[hundreds as usize], spell_int(rest)),
    }
}

/// No space before a full stop or a comma, however the text was assembled.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '.' | ',' | ';' | ':' | '!' | '?') {
            while out.ends_with(' ') {
                out.pop();
            }
        }
        out.push(ch);
    }
    out
}

/// One space between words, never two.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for ch in text.chars() {
        if ch == ' ' || ch == '\t' {
            space = true;
            continue;
        }
        if space && !out.is_empty() && ch != '\n' {
            out.push(' ');
        }
        space = false;
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_and_emphasis_read_as_words() {
        let said = speakable("# Title\n\nSome **bold** and *italic* and `code` words.");
        assert_eq!(said, "Title\nSome bold and italic and code words.");
        assert!(!said.contains('#'));
    }

    #[test]
    fn code_fences_are_not_read_out() {
        let said = speakable("Before.\n\n```rust\nfn main() {}\n```\n\nAfter.");
        assert_eq!(said, "Before.\nAfter.");
        assert!(!said.contains("fn main"));
    }

    #[test]
    fn links_keep_their_words_and_lose_their_targets() {
        let said = speakable("See [the docs](https://example.com/x) and [[Meeting|today's note]].");
        assert_eq!(said, "See the docs and today's note.");
        assert!(!said.contains("example.com"));
    }

    #[test]
    fn images_and_rules_disappear() {
        let said = speakable("a\n\n![](assets/pic.png)\n\n---\n\nb");
        assert_eq!(said, "a\nb");
    }

    #[test]
    fn lists_quotes_and_tasks_lose_their_markers() {
        let said = speakable("- one\n1. two\n> three\n- [ ] four");
        assert_eq!(said, "one\ntwo\nthree\nfour");
    }

    #[test]
    fn a_table_reads_as_its_cells() {
        let said = speakable("| Name | Age |\n| --- | --- |\n| Ada | 36 |");
        assert_eq!(said, "Name, Age\nAda, thirty six");
    }

    #[test]
    fn numbers_become_words() {
        assert_eq!(speakable("36"), "thirty six");
        assert_eq!(speakable("1,204.5"), "one thousand two hundred four point five");
        assert_eq!(speakable("2026"), "two thousand twenty six");
        assert_eq!(speakable("5%"), "five percent");
    }

    #[test]
    fn front_matter_is_not_read_out() {
        let said = speakable("---\ntitle: Notes\ntags: [a, b]\n---\n\nBody text.");
        assert_eq!(said, "Body text.");
    }

    #[test]
    fn html_is_dropped() {
        assert_eq!(speakable("a <span class=\"x\">b</span> c"), "a b c");
    }
}
