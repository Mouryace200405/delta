//! Completion while typing: note names after `[[`, tags after `#`.
//!
//! The list is drawn under the caret. A key that the list owns (Up, Down,
//! Enter, Tab, Escape) is taken out of the input *before* the editor sees it,
//! so Enter picks a row instead of adding a line break.

use crate::theme;
use egui::{Key, Modifiers, Order, Rounding, Stroke};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Link,
    Tag,
}

/// The token being typed: `[[` or `#`, where it starts and where it ends (char
/// offsets into the buffer).
#[derive(Clone, Copy, Default)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Default)]
struct Popup {
    token: Token,
    index: usize,
}

/// The completion that was just taken, so the list does not open again on the
/// text it wrote.
#[derive(Clone, Default)]
struct Closed {
    start: usize,
    query: String,
}

pub fn key(editor: egui::Id) -> egui::Id {
    editor.with("completion")
}

pub fn closed_key(editor: egui::Id) -> egui::Id {
    editor.with("completion-closed")
}

fn chars(buf: &str) -> Vec<char> {
    buf.chars().collect()
}

fn slice(buf: &str, from: usize, to: usize) -> String {
    buf.chars()
        .skip(from)
        .take(to.saturating_sub(from))
        .collect()
}

fn caret(ctx: &egui::Context, editor: egui::Id) -> Option<usize> {
    egui::widgets::text_edit::TextEditState::load(ctx, editor)
        .and_then(|state| state.cursor.char_range())
        .map(|range| range.primary.index)
}

fn set_caret(ctx: &egui::Context, editor: egui::Id, at: usize) {
    let mut state = egui::widgets::text_edit::TextEditState::load(ctx, editor).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(at),
            egui::text::CCursor::new(at),
        )));
    state.store(ctx, editor);
    ctx.memory_mut(|memory| memory.request_focus(editor));
    ctx.request_repaint();
}

/// The markdown token that holds the caret, if it is one worth completing.
pub fn token(buf: &str, caret: usize) -> Option<Token> {
    let all = chars(buf);
    let caret = caret.min(all.len());
    let line_start = all[..caret]
        .iter()
        .rposition(|ch| *ch == '\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let line: String = all[line_start..caret].iter().collect();
    let trimmed = line.trim_start();
    // Code and formulas are not prose: no completion inside them.
    if trimmed.starts_with("```") || trimmed.starts_with("$$") || trimmed.starts_with('|') {
        return None;
    }

    if let Some(open) = line.rfind("[[") {
        let after = &line[open + 2..];
        if !after.contains("]]") && !after.contains('|') && !after.contains('#') {
            return Some(Token {
                kind: Kind::Link,
                start: line_start + open,
                end: caret,
            });
        }
    }

    if let Some(hash) = line.rfind('#') {
        let before = &line[..hash];
        let body = &line[hash + 1..];
        let body_ok = body
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '/'));
        // A `#` at the start of a line opens a heading, not a tag.
        let tag_here = before
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_whitespace() || matches!(ch, '(' | '[' | ','));
        if body_ok && tag_here && !before.trim().is_empty() {
            return Some(Token {
                kind: Kind::Tag,
                start: line_start + hash,
                end: caret,
            });
        }
    }
    None
}

fn query_of(buf: &str, token: Token) -> String {
    slice(buf, token.start + if token.kind == Kind::Link { 2 } else { 1 }, token.end)
}

/// Everything the vault offers for one kind of token, cached for a while: a
/// vault of a few thousand notes must not be walked on every key press.
pub fn items(ctx: &egui::Context, root: &Path, kind: Kind) -> Vec<String> {
    let key = egui::Id::new(("completion-items", root, kind == Kind::Tag));
    let now = ctx.input(|input| input.time);
    if let Some((at, list)) = ctx.data(|data| data.get_temp::<(f64, Vec<String>)>(key)) {
        if now - at < 20.0 {
            return list;
        }
    }
    let list = scan(root, kind);
    ctx.data_mut(|data| data.insert_temp(key, (now, list.clone())));
    list
}

fn scan(root: &Path, kind: Kind) -> Vec<String> {
    let mut files: Vec<PathBuf> = Vec::new();
    walk(root, 0, &mut files);
    let mut out: Vec<String> = Vec::new();
    match kind {
        Kind::Link => {
            for file in files {
                if let Some(stem) = file.file_stem().map(|stem| stem.to_string_lossy().to_string()) {
                    out.push(stem);
                }
            }
        }
        Kind::Tag => {
            for file in files.iter().take(600) {
                let Ok(text) = std::fs::read_to_string(file) else {
                    continue;
                };
                for word in text.split_whitespace() {
                    let Some(tag) = word.strip_prefix('#') else {
                        continue;
                    };
                    let tag = tag.trim_end_matches(|ch: char| !ch.is_alphanumeric() && !matches!(ch, '-' | '_' | '/'));
                    if tag.is_empty() || !tag.chars().any(|ch| ch.is_alphabetic()) {
                        continue;
                    }
                    if !out.iter().any(|known| known.eq_ignore_ascii_case(tag)) {
                        out.push(tag.to_string());
                    }
                }
            }
        }
    }
    out.sort_by_key(|name| name.to_lowercase());
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 8 || out.len() >= 4000 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "assets" || name == "node_modules" {
            continue;
        }
        if path.is_dir() {
            walk(&path, depth + 1, out);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
}

/// The rows that match what has been typed, best prefix first.
pub fn matches(items: &[String], query: &str) -> Vec<String> {
    let query = query.to_lowercase();
    let mut out: Vec<String> = items
        .iter()
        .filter(|item| item.to_lowercase().contains(&query))
        .cloned()
        .collect();
    out.sort_by_key(|item| !item.to_lowercase().starts_with(&query));
    out
}

/// Take the keys the popup owns, before the editor reads them. Returns true
/// when the buffer or the caret changed, so this frame lays out fresh text.
pub fn step(ctx: &egui::Context, editor: egui::Id, buf: &mut String, root: &Path) -> bool {
    let Some(popup) = ctx.data(|data| data.get_temp::<Popup>(key(editor))) else {
        return false;
    };
    let Some(at) = caret(ctx, editor) else {
        return false;
    };
    if at != popup.token.end {
        ctx.data_mut(|data| data.remove_temp::<Popup>(key(editor)));
        return false;
    }
    let query = query_of(buf, popup.token);
    let list = matches(&items(ctx, root, popup.token.kind), &query);
    let mut index = popup.index.min(list.len().saturating_sub(1));

    if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::ArrowDown)) {
        index = (index + 1).min(list.len().saturating_sub(1));
        ctx.data_mut(|data| {
            data.insert_temp(key(editor), Popup { token: popup.token, index })
        });
        ctx.request_repaint();
        return false;
    }
    if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::ArrowUp)) {
        index = index.saturating_sub(1);
        ctx.data_mut(|data| {
            data.insert_temp(key(editor), Popup { token: popup.token, index })
        });
        ctx.request_repaint();
        return false;
    }
    if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
        ctx.data_mut(|data| data.remove_temp::<Popup>(key(editor)));
        return false;
    }
    let take = ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter))
        || ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Tab));
    if !take {
        return false;
    }
    let Some(pick) = list.get(index).cloned() else {
        ctx.data_mut(|data| data.remove_temp::<Popup>(key(editor)));
        return false;
    };
    accept(ctx, editor, buf, popup.token, &pick);
    true
}

/// Write a pick into the text at its token. Returns the new text and the caret
/// offset after the inserted words.
pub fn insert_pick(buf: &str, token: Token, pick: &str) -> (String, usize) {
    let mut all = chars(buf);
    // The typed query is replaced, not kept in front of the pick.
    let body_start = token.start + if token.kind == Kind::Link { 2 } else { 1 };
    let close = match token.kind {
        Kind::Link => {
            // Keep an existing `]]` instead of writing a second pair.
            let rest: String = all[token.end..].iter().collect();
            if rest.starts_with("]]") {
                ""
            } else {
                "]]"
            }
        }
        Kind::Tag => "",
    };
    let inserted: Vec<char> = format!("{pick}{close}").chars().collect();
    let tail = all.split_off(token.end);
    all.truncate(body_start);
    all.extend(inserted.iter().copied());
    all.extend(tail);
    (all.into_iter().collect(), body_start + inserted.len())
}

/// Write the picked name into the buffer and leave the caret after it.
fn accept(ctx: &egui::Context, editor: egui::Id, buf: &mut String, token: Token, pick: &str) {
    let (text, at) = insert_pick(buf, token, pick);
    *buf = text;
    set_caret(ctx, editor, at);
    let query = pick.to_string();
    ctx.data_mut(|data| {
        data.remove_temp::<Popup>(key(editor));
        data.insert_temp(closed_key(editor), Closed { start: token.start, query });
    });
}

/// Open the list for the token the caret is in, once the frame has laid out.
pub fn detect(ctx: &egui::Context, editor: egui::Id, buf: &str, root: &Path) {
    let Some(at) = caret(ctx, editor) else {
        return;
    };
    let Some(token) = token(buf, at) else {
        ctx.data_mut(|data| data.remove_temp::<Popup>(key(editor)));
        return;
    };
    let query = query_of(buf, token);
    if let Some(closed) = ctx.data(|data| data.get_temp::<Closed>(closed_key(editor))) {
        if closed.start == token.start && closed.query.eq_ignore_ascii_case(&query) {
            return;
        }
        ctx.data_mut(|data| data.remove_temp::<Closed>(closed_key(editor)));
    }
    if matches(&items(ctx, root, token.kind), &query).is_empty() {
        ctx.data_mut(|data| data.remove_temp::<Popup>(key(editor)));
        return;
    }
    let index = ctx
        .data(|data| data.get_temp::<Popup>(key(editor)))
        .filter(|popup| popup.token.start == token.start)
        .map(|popup| popup.index)
        .unwrap_or(0);
    ctx.data_mut(|data| data.insert_temp(key(editor), Popup { token, index }));
}

/// Draw the list under the caret. `at` is the caret's bottom-left in screen
/// points.
pub fn paint(ui: &mut egui::Ui, editor: egui::Id, buf: &mut String, root: &Path, at: egui::Pos2) {
    let Some(popup) = ui.data(|data| data.get_temp::<Popup>(key(editor))) else {
        return;
    };
    let query = query_of(buf, popup.token);
    let list = matches(&items(ui.ctx(), root, popup.token.kind), &query);
    if list.is_empty() {
        return;
    }
    let index = popup.index.min(list.len() - 1);
    let screen = ui.ctx().screen_rect();
    let width = 240.0f32;
    let pos = egui::pos2(
        at.x.clamp(screen.left() + 4.0, (screen.right() - width - 4.0).max(screen.left() + 4.0)),
        (at.y + 4.0).min(screen.bottom() - 160.0),
    );
    let mut picked: Option<String> = None;
    egui::Area::new(key(editor))
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ui.ctx(), |ui| {
            // Floating picker: shared elevation, hairline and floating radius.
            egui::Frame::none()
                .fill(theme::bg_elevated())
                .stroke(Stroke::new(1.0, theme::line_soft()))
                .rounding(theme::radius_floating())
                .shadow(theme::floating_shadow())
                .inner_margin(egui::Margin::same(4.0))
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (row, name) in list.iter().take(8).enumerate() {
                        let hot = row == index;
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(width, 18.0), egui::Sense::click());
                        if hot {
                            ui.painter().rect_filled(
                                rect,
                                Rounding::same(2.0),
                                theme::selection(),
                            );
                        }
                        let label = match popup.token.kind {
                            Kind::Link => format!("[[{name}]]"),
                            Kind::Tag => format!("#{name}"),
                        };
                        ui.painter().text(
                            rect.left_center() + egui::vec2(6.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            label,
                            egui::FontId::monospace(12.0),
                            if hot { theme::text() } else { theme::text_dim() },
                        );
                        if response.clicked() {
                            picked = Some(name.clone());
                        }
                    }
                });
        });
    if let Some(name) = picked {
        accept(ui.ctx(), editor, buf, popup.token, &name);
        ui.ctx().request_repaint();
    }
}

/// Drop the list when the editor loses focus.
pub fn close(ctx: &egui::Context, editor: egui::Id) {
    ctx.data_mut(|data| data.remove_temp::<Popup>(key(editor)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("delta-complete-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn two_open_brackets_start_a_note_name() {
        let text = "see [[Note";
        let tok = token(text, 10).expect("a link token");
        assert_eq!(tok.kind, Kind::Link);
        assert_eq!((tok.start, tok.end), (4, 10));
        assert_eq!(query_of(text, tok), "Note");
    }

    #[test]
    fn a_finished_link_is_not_completed_again() {
        assert!(token("[[Note]] and more", 10).is_none());
        assert!(token("[[Note|alias", 12).is_none());
    }

    #[test]
    fn a_hash_after_words_is_a_tag_and_one_at_the_start_is_a_heading() {
        let tag = token("a #ta", 5).expect("a tag token");
        assert_eq!(tag.kind, Kind::Tag);
        assert_eq!(tag.start, 2);
        assert!(token("# Heading", 9).is_none(), "a heading is not a tag");
        assert!(token("  ## Two", 8).is_none());
        // A code fence and a table cell are not prose.
        assert!(token("```\n# x", 7).is_none());
        assert!(token("| a #b", 6).is_none());
    }

    #[test]
    fn a_pick_writes_the_name_and_the_closing_brackets_once() {
        let text = "see [[No";
        let tok = token(text, text.chars().count()).expect("a token");
        let (done, at) = insert_pick(text, tok, "Note");
        assert_eq!(done, "see [[Note]]");
        assert_eq!(at, done.chars().count());

        // An existing pair is kept, not doubled.
        let text = "see [[No]]";
        let tok = token(text, 8).expect("a token");
        let (done, _) = insert_pick(text, tok, "Note");
        assert_eq!(done, "see [[Note]]");

        let text = "a #ta";
        let tok = token(text, 5).expect("a token");
        let (done, at) = insert_pick(text, tok, "task");
        assert_eq!(done, "a #task");
        assert_eq!(at, 7);
    }

    #[test]
    fn enter_takes_the_first_row_and_the_editor_never_sees_it() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let editor = egui::Id::new("completion-pick");
        let dir = temp_dir("pick");
        std::fs::write(dir.join("Alpha.md"), "x\n").expect("write");

        let mut buf = "see [[Al".to_string();
        let at = buf.chars().count();
        set_caret(&ctx, editor, at);
        detect(&ctx, editor, &buf, &dir);
        assert!(
            ctx.data(|data| data.get_temp::<Popup>(key(editor))).is_some(),
            "the list opens on a typed `[[`"
        );

        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        let mut changed = false;
        let _ = ctx.run(input, |_| {
            changed = step(&ctx, editor, &mut buf, &dir);
        });
        assert!(changed, "Enter picks the row");
        assert_eq!(buf, "see [[Alpha]]");
        assert!(
            ctx.data(|data| data.get_temp::<Popup>(key(editor))).is_none(),
            "the list closes when it is taken"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn matches_put_prefix_hits_first() {
        let items = vec!["Beta".to_string(), "Alphabet".to_string(), "Alpha".to_string()];
        assert_eq!(matches(&items, "alph"), vec!["Alphabet", "Alpha"]);
        assert!(matches(&items, "zz").is_empty());
    }

    #[test]
    fn the_vault_offers_its_note_names_and_its_tags() {
        let dir = temp_dir("scan");
        std::fs::create_dir_all(dir.join("sub")).expect("sub");
        std::fs::write(dir.join("Alpha.md"), "# Alpha\n\nthe #task and #work/one tags\n")
            .expect("write");
        std::fs::write(dir.join("sub/Beta.md"), "plain\n").expect("write");

        let names = scan(&dir, Kind::Link);
        assert_eq!(names, vec!["Alpha", "Beta"]);

        let tags = scan(&dir, Kind::Tag);
        assert!(tags.contains(&"task".to_string()), "{tags:?}");
        assert!(tags.contains(&"work/one".to_string()), "{tags:?}");
        assert!(!tags.contains(&"Alpha".to_string()), "a heading is not a tag");
        let _ = std::fs::remove_dir_all(dir);
    }
}
