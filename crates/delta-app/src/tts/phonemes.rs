//! Words to phonemes, in the alphabet the voice was trained on.
//!
//! The model ships a CMU-based lexicon covering a hundred thousand words
//! (`g2p/cmu_misaki_us.json`), already written in its own phoneme characters.
//! Words it has never seen fall back to spelling rules here, which is why the
//! model never has to guess at an empty token list.

use std::collections::HashMap;

/// Longest phoneme string one model call is asked for, so the style row always
/// has an entry (the packs hold one per token count up to 510).
const MAX_PHONEMES: usize = 350;

/// The phoneme alphabet and the word list, both read from the model repository.
pub struct Phonemes {
    vocab: HashMap<char, i64>,
    lexicon: HashMap<String, String>,
}

impl Phonemes {
    pub fn new(vocab: &str, lexicon: &str) -> Result<Self, String> {
        let alphabet: HashMap<String, i64> = serde_json::from_str(vocab)
            .map_err(|err| format!("the phoneme alphabet could not be read: {err}"))?;
        let vocab = alphabet
            .into_iter()
            .filter_map(|(key, id)| {
                let mut chars = key.chars();
                match (chars.next(), chars.next()) {
                    (Some(ch), None) => Some((ch, id)),
                    _ => None,
                }
            })
            .collect();

        let lexicon: HashMap<String, String> = serde_json::from_str(lexicon)
            .map_err(|err| format!("the word list could not be read: {err}"))?;

        Ok(Self { vocab, lexicon })
    }

    /// Text split into chunks the model can say in one call, joined at
    /// sentence ends and never longer than `MAX_PHONEMES`.
    pub fn chunks(&self, text: &str) -> Vec<String> {
        let mut chunks: Vec<String> = Vec::new();
        let mut current = String::new();

        for sentence in sentences(text) {
            let spoken = self.phonemize(sentence);
            let spoken = spoken.trim();
            if spoken.is_empty() {
                continue;
            }
            let length = spoken.chars().count();
            if !current.is_empty() && current.chars().count() + 1 + length > MAX_PHONEMES {
                chunks.push(std::mem::take(&mut current));
            }
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(spoken);
        }
        if !current.is_empty() {
            chunks.push(current);
        }

        chunks
            .into_iter()
            .flat_map(|chunk| split_long(&chunk))
            .collect()
    }

    /// The token ids one chunk runs the model with: a start token, the
    /// phonemes, an end token and a closing pad.
    pub fn tokens(&self, phonemes: &str) -> Vec<i64> {
        let mut tokens = vec![0];
        for ch in phonemes.chars() {
            if let Some(id) = self.vocab.get(&ch) {
                tokens.push(*id);
            } else if ch == '(' || ch == ')' {
                tokens.push(3);
            }
        }
        tokens.push(10);
        tokens.push(0);
        tokens
    }

    /// One sentence as phonemes, words separated by spaces.
    fn phonemize(&self, text: &str) -> String {
        let mut out = String::new();
        let mut word = String::new();

        for ch in text.chars() {
            if ch.is_alphanumeric() || ch == '\'' || ch == '-' {
                word.push(ch);
                continue;
            }
            if !word.is_empty() {
                self.push_word(&mut out, &word);
                word.clear();
            }
            match ch {
                '.' | '!' | '?' | ',' | ';' | ':' => out.push(ch),
                '\n' | '…' => out.push('.'),
                '—' | '–' => out.push(','),
                _ => {}
            }
        }
        if !word.is_empty() {
            self.push_word(&mut out, &word);
        }
        out
    }

    fn push_word(&self, out: &mut String, word: &str) {
        let lower = fold(word);
        if lower.is_empty() {
            return;
        }
        if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
        if let Some(spoken) = self.lexicon.get(&lower) {
            out.push_str(spoken);
            return;
        }
        if lower.contains('-') {
            let parts: Vec<String> = lower
                .split('-')
                .filter(|part| !part.is_empty())
                .map(|part| self.lexicon.get(part).cloned().unwrap_or_else(|| spelled(part)))
                .collect();
            out.push_str(&parts.join(" "));
            return;
        }
        if let Some(spoken) = self.lexicon.get(&lower.replace('\'', "")) {
            out.push_str(spoken);
            return;
        }
        out.push_str(&spelled(&lower));
    }
}

/// Sentence ends, and every line break, cut the text into pieces small enough
/// to join into chunks.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        if matches!(ch, '.' | '!' | '?' | ';' | '\n') {
            out.push(&text[start..index + ch.len_utf8()]);
            start = index + ch.len_utf8();
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// A chunk over the cap is cut on a word boundary, keeping every phoneme once.
fn split_long(chunk: &str) -> Vec<String> {
    if chunk.chars().count() <= MAX_PHONEMES {
        return vec![chunk.to_string()];
    }
    let mut pieces = Vec::new();
    let mut current = String::new();
    for word in chunk.split(' ') {
        let length = word.chars().count();
        if !current.is_empty() && current.chars().count() + 1 + length > MAX_PHONEMES {
            pieces.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() {
        pieces.push(current);
    }
    pieces
}

/// Lowercase, and accents folded to the plain letter: the lexicon is written
/// without them.
fn fold(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for ch in word.chars() {
        let plain = match ch {
            'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'Ç' | 'ç' => 'c',
            'È' | 'É' | 'Ê' | 'Ë' | 'è' | 'é' | 'ê' | 'ë' => 'e',
            'Ì' | 'Í' | 'Î' | 'Ï' | 'ì' | 'í' | 'î' | 'ï' => 'i',
            'Ñ' | 'ñ' => 'n',
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
            'Ù' | 'Ú' | 'Û' | 'Ü' | 'ù' | 'ú' | 'û' | 'ü' => 'u',
            'Ý' | 'Ÿ' | 'ý' | 'ÿ' => 'y',
            'ß' => 's',
            other => other,
        };
        for lower in plain.to_lowercase() {
            out.push(lower);
        }
    }
    out
}

/// Spelling rules for a word the lexicon has never seen. Not perfect English —
/// the lexicon covers all of it that matters — but always sayable.
fn spelled(word: &str) -> String {
    /// Longest match first, so `tion` beats `ti` beats `t`.
    const RULES: &[(&str, &str)] = &[
        ("tion", "ʃən"),
        ("sion", "ʒən"),
        ("cious", "ʃəs"),
        ("tious", "ʃəs"),
        ("ough", "O"),
        ("augh", "ɔ"),
        ("eigh", "A"),
        ("igh", "aI"),
        ("air", "ɛɹ"),
        ("are", "ɛɹ"),
        ("ear", "ɪɹ"),
        ("eer", "ɪɹ"),
        ("our", "aʊɹ"),
        ("oor", "ɔɹ"),
        ("ure", "jʊɹ"),
        ("ch", "ʧ"),
        ("sh", "ʃ"),
        ("th", "θ"),
        ("ph", "f"),
        ("wh", "w"),
        ("ck", "k"),
        ("ng", "ŋ"),
        ("qu", "kw"),
        ("gh", ""),
        ("kn", "n"),
        ("wr", "ɹ"),
        ("ee", "i"),
        ("ea", "i"),
        ("oo", "u"),
        ("ou", "aʊ"),
        ("ow", "aʊ"),
        ("oa", "O"),
        ("ai", "A"),
        ("ay", "A"),
        ("oi", "ɔI"),
        ("oy", "ɔI"),
        ("au", "ɔ"),
        ("aw", "ɔ"),
        ("ew", "u"),
        ("ie", "i"),
        ("ei", "A"),
        ("ey", "A"),
        ("ue", "u"),
        ("ui", "u"),
        ("ar", "ɑɹ"),
        ("er", "ɚ"),
        ("ir", "ɜɹ"),
        ("or", "ɔɹ"),
        ("ur", "ɜɹ"),
        ("a", "æ"),
        ("b", "b"),
        ("c", "k"),
        ("d", "d"),
        ("e", "ɛ"),
        ("f", "f"),
        ("g", "ɡ"),
        ("h", "h"),
        ("i", "ɪ"),
        ("j", "ʤ"),
        ("k", "k"),
        ("l", "l"),
        ("m", "m"),
        ("n", "n"),
        ("o", "ɑ"),
        ("p", "p"),
        ("q", "k"),
        ("r", "ɹ"),
        ("s", "s"),
        ("t", "t"),
        ("u", "ʌ"),
        ("v", "v"),
        ("w", "w"),
        ("x", "ks"),
        ("y", "i"),
        ("z", "z"),
        ("'", ""),
        ("0", "zero"),
        ("1", "one"),
        ("2", "two"),
        ("3", "three"),
        ("4", "four"),
        ("5", "five"),
        ("6", "six"),
        ("7", "seven"),
        ("8", "eight"),
        ("9", "nine"),
    ];

    let mut out = String::new();
    let mut rest = word;
    while !rest.is_empty() {
        // A final `e` is silent: it was there to open the vowel before it.
        if rest == "e" && !out.is_empty() {
            break;
        }
        let mut taken = false;
        for (pattern, say) in RULES {
            if rest.starts_with(pattern) {
                out.push_str(say);
                rest = &rest[pattern.len()..];
                taken = true;
                break;
            }
        }
        if !taken {
            // Not a letter the rules know (an emoji, a symbol): it is silent.
            let mut chars = rest.chars();
            chars.next();
            rest = chars.as_str();
        }
    }

    // `letter` would otherwise come out with a doubled consonant from the two
    // `t`s the table spells separately.
    let mut said = String::new();
    for ch in out.chars() {
        if !matches!(ch, 'ˈ' | 'ˌ' | 'ː') && said.chars().last() == Some(ch) {
            continue;
        }
        said.push(ch);
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOCAB: &str = r#"{" " :16,"a":43,"b":44,"d":46,"h":50,"k":53,"l":54,"o":57,
        "p":58,"s":61,"t":62,"w":65,"ɪ":102,"ə":83,"ɛ":86,"ɡ":92,"ɹ":123,"ɑ":69}"#;
    const LEXICON: &str = r#"{"hello": "həlˈO","world":"wˈɜɹld","the":"ðə"}"#;

    fn voice() -> Phonemes {
        Phonemes::new(VOCAB, LEXICON).expect("a voice")
    }

    #[test]
    fn known_words_come_from_the_lexicon() {
        assert_eq!(voice().phonemize("Hello"), "həlˈO");
    }

    #[test]
    fn unknown_words_are_spelled_and_never_empty() {
        let said = voice().phonemize("Zbigniew");
        assert!(!said.trim().is_empty(), "an unknown word still says something");
        assert_ne!(said, "zbigniew", "letters become phonemes, not letters");
        assert!(said.contains('ɪ'), "the vowel is a phoneme: {said}");
    }

    #[test]
    fn tokens_are_wrapped_in_start_and_end_markers() {
        let tokens = voice().tokens("ab");
        assert_eq!(tokens, vec![0, 43, 44, 10, 0]);
    }

    #[test]
    fn chunks_keep_sentences_together_and_under_the_cap() {
        let voice = voice();
        let long = "hello world. ".repeat(200);
        let chunks = voice.chunks(&long);
        assert!(chunks.len() > 1, "long text is split");
        for chunk in &chunks {
            assert!(
                chunk.chars().count() <= MAX_PHONEMES,
                "chunk over the cap: {}",
                chunk.chars().count()
            );
        }
    }

    #[test]
    fn punctuation_is_kept_between_words() {
        assert_eq!(voice().phonemize("Hello, world."), "həlˈO, wˈɜɹld.");
    }
}
