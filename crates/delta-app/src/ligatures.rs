//! Code ligatures.
//!
//! egui draws one glyph per character and never shapes text, so the font's own
//! `calt` ligatures would never fire. The note faces are patched instead: each
//! sequence the font ligates is a single glyph at a codepoint in plane 14, as
//! wide as the sequence is long (see `assets/fonts/ligatures.py`).
//!
//! Drawing that one glyph in place of the sequence is what `apply` does. The
//! characters the sequence loses are padded with a zero-width space, so the
//! drawn text keeps the same number of characters as the source. That matters:
//! the caret, the selection and the table column maths all count source
//! characters, and none of them has to change.

use crate::ligatures_data::LIGATURES;

/// Zero-width space: in the note faces it is one character with no advance.
const PAD: char = '\u{200b}';

/// Rewrite the whole job. The tests use this; the editor needs per-line
/// control, so it calls `apply_lines`.
#[cfg(test)]
fn apply(job: &mut egui::text::LayoutJob) {
    apply_lines(job, &[]);
}

/// Rewrite the job line by line, leaving the lines `skip` marks alone.
///
/// A table is a character grid: its pipes have to land on the same column in
/// every row, so a row of a table keeps its plain characters and the ligature
/// glyph never has to stand in for a cell's width.
pub fn apply_lines(job: &mut egui::text::LayoutJob, skip: &[bool]) {
    if job.text.is_empty() || job.sections.is_empty() {
        return;
    }

    let mut text = String::with_capacity(job.text.len() + 16);
    let mut sections = Vec::with_capacity(job.sections.len());
    let mut copied = 0usize;
    let mut line = 0usize;

    for section in &job.sections {
        let range = section.byte_range.clone();
        if range.start > copied {
            let gap = &job.text[copied..range.start];
            line += gap.matches('\n').count();
            text.push_str(gap);
        }
        let from = text.len();
        let chunk = &job.text[range.clone()];
        if skip.get(line).copied().unwrap_or(false) {
            text.push_str(chunk);
        } else {
            push(chunk, &mut text);
        }
        line += chunk.matches('\n').count();
        copied = range.end;

        let mut moved = section.clone();
        moved.byte_range = from..text.len();
        sections.push(moved);
    }
    if copied < job.text.len() {
        text.push_str(&job.text[copied..]);
    }

    job.text = text;
    job.sections = sections;
}

/// Append `source` with every ligature sequence collapsed into one character.
fn push(source: &str, out: &mut String) {
    let bytes = source.as_bytes();
    let mut at = 0usize;
    while at < bytes.len() {
        let mut hit = None;
        for (sequence, glyph) in LIGATURES {
            if bytes[at..].starts_with(sequence.as_bytes()) {
                hit = Some((*sequence, *glyph));
                break;
            }
        }
        match hit {
            Some((sequence, glyph)) => {
                out.push(glyph);
                for _ in 1..sequence.chars().count() {
                    out.push(PAD);
                }
                at += sequence.len();
            }
            None => {
                let ch = source[at..].chars().next().expect("a character boundary");
                out.push(ch);
                at += ch.len_utf8();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::text::LayoutJob;

    fn job_with(text: &str) -> LayoutJob {
        let mut job = LayoutJob::default();
        job.append(text, 0.0, egui::TextFormat::default());
        job
    }

    #[test]
    fn every_sequence_becomes_one_character() {
        for (sequence, glyph) in LIGATURES {
            let mut job = job_with(sequence);
            apply(&mut job);
            assert_eq!(
                job.text.chars().next(),
                Some(*glyph),
                "{sequence:?} draws its ligature glyph"
            );
        }
    }

    #[test]
    fn the_character_count_never_changes() {
        for text in ["a->b", "-->>= !=", "x=>y", "no ligature here", "|> <|"] {
            let mut job = job_with(text);
            apply(&mut job);
            assert_eq!(
                job.text.chars().count(),
                text.chars().count(),
                "{text:?} keeps its caret positions"
            );
        }
    }

    #[test]
    fn the_longest_sequence_wins() {
        let mut job = job_with("-->");
        apply(&mut job);
        let first = job.text.chars().next().unwrap();
        assert_eq!(
            first,
            LIGATURES
                .iter()
                .find(|(sequence, _)| *sequence == "-->")
                .map(|(_, glyph)| *glyph)
                .expect("--> is a ligature"),
            "--> is not drawn as -> followed by -"
        );
        assert_eq!(job.text.chars().count(), 3);
    }

    #[test]
    fn a_sequence_across_two_styles_stays_plain() {
        let mut job = LayoutJob::default();
        job.append("-", 0.0, egui::TextFormat::default());
        job.append(">", 0.0, egui::TextFormat::default());
        apply(&mut job);
        assert_eq!(job.text, "->");
    }

    #[test]
    fn the_padding_is_zero_width() {
        assert_eq!(PAD, '\u{200b}');
    }
}
