//! Plain markdown notes under `<vault>/notes/`.

use crate::vault::{write_atomic, Vault};
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Component, Path, PathBuf};
use walkdir::WalkDir;

/// One row in the notes sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteEntry {
    /// Path relative to `<vault>/notes/`.
    pub rel: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub depth: usize,
}

impl NoteEntry {
    pub fn title(&self) -> &str {
        self.name.strip_suffix(".md").unwrap_or(&self.name)
    }
}

/// A filename/content search result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub rel: PathBuf,
    pub title: String,
    pub snippet: String,
}

/// Reject absolute paths and `..` so callers cannot escape the notes folder.
pub fn safe_rel(rel: impl AsRef<Path>) -> Result<PathBuf> {
    let rel = rel.as_ref();
    if rel.as_os_str().is_empty() {
        bail!("empty note path");
    }
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        bail!("note path must stay inside the notes folder: {}", rel.display());
    }
    Ok(rel.to_path_buf())
}

pub fn list_notes(vault: &Vault) -> Result<Vec<NoteEntry>> {
    let root = vault.notes_dir();
    let mut entries = Vec::new();
    if !root.exists() {
        return Ok(entries);
    }

    for item in WalkDir::new(&root)
        .min_depth(1)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| {
            !entry
                .file_name()
                .to_str()
                .map(|name| name.starts_with('.'))
                .unwrap_or(false)
        })
    {
        let item = item?;
        let path = item.path();
        let rel = path
            .strip_prefix(&root)
            .with_context(|| format!("stripping {}", root.display()))?
            .to_path_buf();
        let depth = rel.components().count().saturating_sub(1);
        let is_dir = item.file_type().is_dir();

        if !is_dir && path.extension().and_then(|ext| ext.to_str()) != Some("md") {
            continue;
        }

        entries.push(NoteEntry {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default(),
            rel,
            is_dir,
            depth,
        });
    }

    entries.sort_by(|a, b| {
        a.rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect::<Vec<_>>()
            .cmp(
                &b.rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
                    .collect::<Vec<_>>(),
            )
    });

    Ok(entries)
}

pub fn read_note(vault: &Vault, rel: impl AsRef<Path>) -> Result<String> {
    let path = vault.notes_dir().join(safe_rel(rel)?);
    fs::read_to_string(&path).with_context(|| format!("reading note {}", path.display()))
}

pub fn write_note(vault: &Vault, rel: impl AsRef<Path>, content: &str) -> Result<PathBuf> {
    let path = vault.notes_dir().join(safe_rel(rel)?);
    write_atomic(&path, content)?;
    Ok(path)
}

/// Create a note, deriving a unique filename from `title` when needed.
pub fn create_note(vault: &Vault, title: &str, content: &str) -> Result<PathBuf> {
    let rel = unique_note_path(vault, title)?;
    let stem = rel
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| title.to_string());
    write_note(vault, &rel, &titled_content(content, &stem))?;
    Ok(rel)
}

/// A folder relative to `notes/`, where the empty path means the root itself.
fn folder_rel(folder: impl AsRef<Path>) -> Result<PathBuf> {
    if folder.as_ref().as_os_str().is_empty() {
        return Ok(PathBuf::new());
    }
    safe_rel(folder)
}

/// Create a note inside `folder` (relative to `notes/`), which may be nested or
/// the root itself.
pub fn create_note_in(vault: &Vault, folder: impl AsRef<Path>, title: &str, content: &str) -> Result<PathBuf> {
    let folder = folder_rel(folder)?;
    let base = sanitise_title(title);
    let root = vault.notes_dir().join(&folder);
    fs::create_dir_all(&root)?;

    let mut candidate = root.join(format!("{base}.md"));
    let mut counter = 2;
    while candidate.exists() {
        candidate = root.join(format!("{base} {counter}.md"));
        counter += 1;
        if counter > 500 {
            bail!("could not find a free filename for {title:?}");
        }
    }
    let rel = folder.join(candidate.file_name().unwrap());
    let stem = rel
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| base.clone());
    write_note(vault, &rel, &titled_content(content, &stem))?;
    Ok(rel)
}

/// Content for a new note, with its leading `# heading` matching the file name
/// that was actually allocated (`Untitled 2.md` gets `# Untitled 2`).
fn titled_content(content: &str, title: &str) -> String {
    let mut text = content.to_string();
    set_heading_title(&mut text, title);
    text
}

/// Rewrite a note's leading level-1 heading to `title`.
///
/// Only the first non-blank line is considered, and only when it is an H1 — a
/// note that starts with prose is left alone. Returns true when the text changed.
pub fn set_heading_title(text: &mut String, title: &str) -> bool {
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        offset += line.len();
        if body.trim().is_empty() {
            continue;
        }
        let trimmed = body.trim_start();
        let Some(rest) = trimmed.strip_prefix("# ") else {
            return false;
        };
        if rest.trim_end() == title {
            return false;
        }
        let start = offset - line.len() + (body.len() - trimmed.len());
        let end = offset - line.len() + body.trim_end().len();
        let replacement = format!("# {title}");
        text.replace_range(start..end, &replacement);
        return true;
    }
    false
}

/// Create a folder inside another folder (both relative to `notes/`), or at the
/// root when `parent` is empty.
pub fn create_folder_in(vault: &Vault, parent: impl AsRef<Path>, name: &str) -> Result<PathBuf> {
    let parent = folder_rel(parent)?;
    let rel = parent.join(safe_rel(PathBuf::from(sanitise_title(name)))?);
    fs::create_dir_all(vault.notes_dir().join(&rel))?;
    Ok(rel)
}

/// `Ideas` -> `notes/Ideas.md`, `Ideas 2.md`, ... whichever does not exist yet.
pub fn unique_note_path(vault: &Vault, title: &str) -> Result<PathBuf> {
    let base = sanitise_title(title);
    let root = vault.notes_dir();

    let mut candidate = root.join(format!("{base}.md"));
    let mut counter = 2;
    while candidate.exists() {
        candidate = root.join(format!("{base} {counter}.md"));
        counter += 1;
        if counter > 500 {
            bail!("could not find a free filename for {title:?}");
        }
    }
    Ok(PathBuf::from(candidate.file_name().unwrap()))
}

/// Folder names become path components, so strip separators and control chars.
pub fn sanitise_title(title: &str) -> String {
    let trimmed = title.trim().trim_end_matches(".md").trim();
    let cleaned: String = trimmed
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim_matches(['.', ' ']).to_string();
    if cleaned.is_empty() {
        "Untitled".to_string()
    } else {
        cleaned
    }
}

/// Create a folder, returning its path relative to `notes/`.
pub fn create_folder(vault: &Vault, name: &str) -> Result<PathBuf> {
    let rel = safe_rel(PathBuf::from(sanitise_title(name)))?;
    fs::create_dir_all(vault.notes_dir().join(&rel))?;
    Ok(rel)
}

pub fn rename_note(vault: &Vault, from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<PathBuf> {
    let from = vault.notes_dir().join(safe_rel(from)?);
    let to_rel = safe_rel(to)?;
    let to = vault.notes_dir().join(&to_rel);
    if !from.exists() {
        bail!("note does not exist: {}", from.display());
    }
    if to.exists() && from != to {
        bail!("a note already exists at {}", to_rel.display());
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(&from, &to).with_context(|| format!("renaming {}", from.display()))?;
    Ok(to_rel)
}

pub fn delete_note(vault: &Vault, rel: impl AsRef<Path>) -> Result<()> {
    let path = vault.notes_dir().join(safe_rel(rel)?);
    if path.exists() {
        fs::remove_file(&path).with_context(|| format!("deleting {}", path.display()))?;
    }
    Ok(())
}

/// Delete a folder (relative to `notes/`) and everything below it.
pub fn delete_folder(vault: &Vault, rel: impl AsRef<Path>) -> Result<()> {
    let path = vault.notes_dir().join(safe_rel(rel)?);
    if path.exists() {
        fs::remove_dir_all(&path).with_context(|| format!("deleting folder {}", path.display()))?;
    }
    Ok(())
}

/// Rename a folder (relative to `notes/`) while keeping its children.
pub fn rename_folder(vault: &Vault, from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<PathBuf> {
    let from_path = vault.notes_dir().join(safe_rel(from)?);
    let to_rel = safe_rel(to)?;
    let to_path = vault.notes_dir().join(&to_rel);
    if !from_path.is_dir() {
        bail!("folder does not exist: {}", from_path.display());
    }
    if to_path.exists() {
        bail!("a folder already exists at {}", to_rel.display());
    }
    if let Some(parent) = to_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(&from_path, &to_path).with_context(|| format!("renaming folder {}", from_path.display()))?;
    Ok(to_rel)
}

/// Case-insensitive search over filenames and bodies.
pub fn search_notes(vault: &Vault, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }

    let mut hits = Vec::new();
    for entry in list_notes(vault)? {
        if entry.is_dir {
            continue;
        }
        let title = entry.title().to_string();
        let mut snippet = String::new();
        let mut matched = title.to_lowercase().contains(&needle);

        if let Ok(body) = read_note(vault, &entry.rel) {
            if !matched {
                for line in body.lines() {
                    if line.to_lowercase().contains(&needle) {
                        matched = true;
                        snippet = trim_snippet(line, 120);
                        break;
                    }
                }
            } else if let Some(line) = body
                .lines()
                .find(|line| line.to_lowercase().contains(&needle))
            {
                snippet = trim_snippet(line, 120);
            }
        }

        if matched {
            if snippet.is_empty() {
                snippet = read_note(vault, &entry.rel)
                    .ok()
                    .map(|body| trim_snippet(body.lines().find(|l| !l.trim().is_empty()).unwrap_or(""), 120))
                    .unwrap_or_default();
            }
            hits.push(SearchHit {
                rel: entry.rel,
                title,
                snippet,
            });
            if hits.len() >= limit {
                break;
            }
        }
    }
    Ok(hits)
}

fn trim_snippet(line: &str, max: usize) -> String {
    let line = line.trim();
    if line.chars().count() <= max {
        return line.to_string();
    }
    let cut: String = line.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

#[cfg(test)]
mod folder_tests {
    use super::*;
    use crate::Vault;

    #[test]
    fn new_notes_take_the_allocated_file_name_as_their_heading() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let first = create_note(&vault, "Untitled", "# Untitled\n\n").unwrap();
        let second = create_note(&vault, "Untitled", "# Untitled\n\n").unwrap();
        assert_eq!(first, PathBuf::from("Untitled.md"));
        assert_eq!(second, PathBuf::from("Untitled 2.md"));
        assert_eq!(read_note(&vault, &second).unwrap(), "# Untitled 2\n\n");
    }

    #[test]
    fn heading_follows_the_file_name_but_prose_is_left_alone() {
        let mut text = "\n# Old title\n\nbody\n".to_string();
        assert!(set_heading_title(&mut text, "New title"));
        assert_eq!(text, "\n# New title\n\nbody\n");
        assert!(!set_heading_title(&mut text, "New title"));

        let mut prose = "Just a thought\n# not the title\n".to_string();
        assert!(!set_heading_title(&mut prose, "Name"));
        assert_eq!(prose, "Just a thought\n# not the title\n");
    }

    #[test]
    fn nested_folders_and_notes_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let outer = create_folder(&vault, "Projects").unwrap();
        let inner = create_folder_in(&vault, &outer, "Deep Work").unwrap();
        assert_eq!(inner, PathBuf::from("Projects/Deep Work"));

        let note = create_note_in(&vault, &inner, "Plan", "# Plan").unwrap();
        assert_eq!(note, PathBuf::from("Projects/Deep Work/Plan.md"));
        assert_eq!(read_note(&vault, &note).unwrap(), "# Plan");

        let entries = list_notes(&vault).unwrap();
        assert!(entries.iter().any(|e| e.rel == inner && e.is_dir));
        assert!(entries.iter().any(|e| e.rel == note && !e.is_dir));

        delete_folder(&vault, &outer).unwrap();
        assert!(!vault.notes_dir().join(&outer).exists());
    }
}
