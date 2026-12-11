//! Git + Git LFS sync for a vault folder.
//!
//! A vault is just a folder, so it can be its own repository: notes, journals
//! and calendar events are committed as plain text, while images, audio and
//! other large assets travel through Git LFS. This module shells out to `git`
//! (no extra crates, no libgit2) and authenticates with a GitHub token passed
//! through an askpass helper, so the token never appears in the remote URL,
//! `.git/config`, the process arguments, or anything committed.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Files that go to Git LFS instead of the repository history. Notes,
/// journals and calendar events stay plain text so they diff and merge.
const LFS_PATTERNS: &[&str] = &[
    "*.png", "*.jpg", "*.jpeg", "*.gif", "*.webp", "*.avif", "*.heic", "*.bmp",
    "*.pdf", "*.zip", "*.tar", "*.gz", "*.7z", "*.dmg", "*.iso", "*.psd",
    "*.mp3", "*.wav", "*.flac", "*.ogg", "*.m4a", "*.aac",
    "*.mp4", "*.mov", "*.webm", "*.mkv", "*.avi",
    "*.ttf", "*.otf", "*.woff", "*.woff2", "*.ttc",
    "*.gguf", "*.onnx", "*.sqlite", "*.db",
];

const GITIGNORE_LINES: &[&str] = &["*.tmp-write"];

/// What the vault's repository looks like right now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitStatus {
    pub repo: bool,
    pub remote: Option<String>,
    pub branch: String,
    /// Files added, changed, deleted or untracked.
    pub changed: usize,
    pub ahead: u32,
    pub behind: u32,
}

impl GitStatus {
    pub fn connected(&self) -> bool {
        self.repo && self.remote.is_some()
    }

    pub fn clean(&self) -> bool {
        self.changed == 0 && self.ahead == 0
    }
}

/// What one sync did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    pub committed: usize,
    pub pulled: bool,
    pub branch: String,
}

/// Read the repository state. Never fails: an absent repo is just `repo:
/// false`, so the UI can always render something.
pub fn status(root: &Path) -> GitStatus {
    let mut status = GitStatus::default();
    if !root.join(".git").exists() {
        return status;
    }
    status.repo = true;

    if let Ok(output) = run_env(root, &["rev-parse", "--abbrev-ref", "HEAD"], None) {
        if output.status.success() {
            status.branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
        }
    }
    if let Ok(output) = run_env(root, &["remote", "get-url", "origin"], None) {
        if output.status.success() {
            let url = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !url.is_empty() {
                status.remote = Some(url);
            }
        }
    }
    if let Ok(output) = run_env(root, &["status", "--porcelain", "--branch"], None) {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            for line in text.lines() {
                if let Some(head) = line.strip_prefix("## ") {
                    let mut parts = head.splitn(2, "...");
                    if status.branch.is_empty() {
                        status.branch = parts.next().unwrap_or("").trim().to_string();
                    }
                    if let Some(tracking) = parts.next() {
                        if let Some(open) = tracking.find('[') {
                            let inside = tracking[open + 1..].trim_end_matches(']');
                            for part in inside.split(',') {
                                let part = part.trim();
                                if let Some(count) = part.strip_prefix("ahead ") {
                                    status.ahead = count.trim().parse().unwrap_or(0);
                                } else if let Some(count) = part.strip_prefix("behind ") {
                                    status.behind = count.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                } else if !line.trim().is_empty() {
                    status.changed += 1;
                }
            }
        }
    }
    status
}

/// Accept `owner/repo`, `github.com/owner/repo`, full URLs, `git@…` remotes and
/// local paths (handy for a private mirror or a test server).
pub fn normalize_remote(input: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    let lower = input.to_ascii_lowercase();
    for scheme in ["https://", "http://", "ssh://", "file://", "git@"] {
        if lower.starts_with(scheme) {
            return Some(input.to_string());
        }
    }
    if Path::new(input).is_absolute() || input.starts_with("./") || input.starts_with("../") {
        return Some(input.to_string());
    }

    let trimmed = input.trim_end_matches('/');
    let without_git = trimmed.strip_suffix(".git").unwrap_or(trimmed);
    let parts: Vec<&str> = without_git.split('/').collect();
    match parts.as_slice() {
        [owner, repo] if !owner.is_empty() && !repo.is_empty() => {
            Some(format!("https://github.com/{without_git}.git"))
        }
        [host, owner, repo]
            if host.eq_ignore_ascii_case("github.com")
                && !owner.is_empty()
                && !repo.is_empty() =>
        {
            Some(format!("https://github.com/{owner}/{repo}.git"))
        }
        _ => None,
    }
}

/// Turn a folder into a vault repository and push it to `remote`.
pub fn connect(root: &Path, remote: &str, token: &str) -> Result<SyncOutcome, String> {
    let remote = normalize_remote(remote).ok_or_else(|| {
        "Enter the repository as owner/repo or as a full https://… URL.".to_string()
    })?;
    let fresh = !root.join(".git").exists();
    if fresh {
        run_ok(root, &["init", "-b", "main"], None)?;
    }
    let has_origin = run_env(root, &["remote", "get-url", "origin"], None)
        .map(|output| output.status.success())
        .unwrap_or(false);
    if has_origin {
        run_ok(root, &["remote", "set-url", "origin", &remote], None)?;
    } else {
        run_ok(root, &["remote", "add", "origin", &remote], None)?;
    }
    // Without this refspec (which `git init` alone does not create) a fetch
    // leaves no `origin/<branch>` ref, so pulls would silently never happen.
    run_ok(
        root,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
        None,
    )?;
    ensure_identity(root)?;
    let token = if token.trim().is_empty() {
        None
    } else {
        Some(token.trim())
    };
    // An existing repository may use another default branch (`master`, say), so
    // adopt it instead of pushing a second branch next to the real history.
    if fresh {
        if let Some(branch) = remote_default_branch(root, token) {
            let _ = run_env(
                root,
                &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
                None,
            );
        }
    }
    if lfs_available() {
        let _ = run_env(root, &["lfs", "install", "--local"], None);
    }
    ensure_gitattributes(root, lfs_available())?;
    ensure_gitignore(root)?;
    sync(root, token.unwrap_or(""))
}

/// Commit everything, pull the GitHub copy with a rebase, then push. A conflict
/// aborts the rebase and reports it instead of leaving a half-merged vault.
pub fn sync(root: &Path, token: &str) -> Result<SyncOutcome, String> {
    if !root.join(".git").exists() {
        return Err("This vault is not a git repository yet — connect it first.".to_string());
    }
    let before = status(root);
    if before.remote.is_none() {
        return Err("No remote is configured for this vault.".to_string());
    }
    let trimmed = token.trim();
    let token = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    };

    run_ok(root, &["add", "-A"], token)?;
    let staged = run_ok(root, &["status", "--porcelain"], token)?;
    let files = staged.lines().filter(|line| !line.trim().is_empty()).count();
    if files > 0 {
        let message = format!(
            "vault sync {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M")
        );
        run_ok(root, &["commit", "-m", &message], token)?;
    }

    let branch = current_branch(root);
    if branch.is_empty() {
        return Err("The repository has no branch to sync.".to_string());
    }

    let mut pulled = false;
    if run_env(root, &["fetch", "origin"], token)
        .map(|output| output.status.success())
        .unwrap_or(false)
        && remote_branch_exists(root, &branch, token)
    {
        let output = run_env(
            root,
            &["pull", "--rebase", "--autostash", "origin", &branch],
            token,
        )?;
        if !output.status.success() {
            let _ = run_env(root, &["rebase", "--abort"], None);
            return Err(failure(
                "Could not merge the GitHub copy; edit the conflicting file and sync again",
                &output,
                token,
            ));
        }
        pulled = true;
    }

    let push = run_env(root, &["push", "-u", "origin", "HEAD"], token)?;
    if !push.status.success() {
        return Err(failure("Pushing to GitHub failed", &push, token));
    }

    Ok(SyncOutcome {
        committed: files,
        pulled,
        branch,
    })
}

pub fn lfs_available() -> bool {
    Command::new("git")
        .args(["lfs", "version"])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Where the GitHub token lives: the app config folder, deliberately outside
/// the vault so it can never be committed.
pub fn token_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("delta").join("github.json")
}

#[derive(Serialize, Deserialize, Default)]
struct GithubConfig {
    #[serde(default)]
    token: String,
}

pub fn load_token() -> Option<String> {
    let text = fs::read_to_string(token_path()).ok()?;
    let config: GithubConfig = serde_json::from_str(&text).ok()?;
    let token = config.token.trim().to_string();
    (!token.is_empty()).then_some(token)
}

/// Write the token with owner-only permissions.
pub fn save_token(token: &str) -> Result<(), String> {
    let path = token_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("creating {}: {err}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(&GithubConfig {
        token: token.trim().to_string(),
    })
    .map_err(|err| err.to_string())?;

    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .map_err(|err| format!("writing {}: {err}", path.display()))?;
    file.write_all(text.as_bytes())
        .map_err(|err| format!("writing {}: {err}", path.display()))?;
    Ok(())
}

fn ensure_identity(root: &Path) -> Result<(), String> {
    let configured = run_env(root, &["config", "user.email"], None)
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_default();
    if configured.is_empty() {
        run_ok(root, &["config", "user.email", "vault@localhost"], None)?;
        run_ok(root, &["config", "user.name", "Delta"], None)?;
    }
    Ok(())
}

fn ensure_gitattributes(root: &Path, lfs: bool) -> Result<bool, String> {
    if !lfs {
        return Ok(false);
    }
    let path = root.join(".gitattributes");
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mut added = String::new();
    if !existing.lines().any(|line| line.contains("filter=lfs")) {
        added.push_str("# Added by Delta: large vault assets live in Git LFS.\n");
    }
    for pattern in LFS_PATTERNS {
        let line = format!("{pattern} filter=lfs diff=lfs merge=lfs -text");
        if !existing.lines().any(|known| known.trim() == line) {
            added.push_str(&line);
            added.push('\n');
        }
    }
    if added.is_empty() {
        return Ok(false);
    }
    let mut text = existing;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&added);
    delta_core::vault::write_atomic(&path, &text).map_err(|err| err.to_string())?;
    Ok(true)
}

fn ensure_gitignore(root: &Path) -> Result<bool, String> {
    let path = root.join(".gitignore");
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mut added = String::new();
    for line in GITIGNORE_LINES {
        if !existing.lines().any(|known| known.trim() == *line) {
            added.push_str(line);
            added.push('\n');
        }
    }
    if added.is_empty() {
        return Ok(false);
    }
    let mut text = existing;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&added);
    delta_core::vault::write_atomic(&path, &text).map_err(|err| err.to_string())?;
    Ok(true)
}

fn current_branch(root: &Path) -> String {
    run_env(root, &["rev-parse", "--abbrev-ref", "HEAD"], None)
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|branch| !branch.is_empty() && branch != "HEAD")
        .unwrap_or_default()
}

fn remote_default_branch(root: &Path, token: Option<&str>) -> Option<String> {
    let output = run_env(root, &["ls-remote", "--symref", "origin", "HEAD"], token).ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("ref:") else {
            continue;
        };
        let target = rest.trim().split_whitespace().next()?;
        if let Some(branch) = target.strip_prefix("refs/heads/") {
            return Some(branch.to_string());
        }
    }
    None
}

fn remote_branch_exists(root: &Path, branch: &str, token: Option<&str>) -> bool {
    run_env(
        root,
        &["rev-parse", "--verify", "--quiet", &format!("origin/{branch}")],
        token,
    )
    .map(|output| output.status.success())
    .unwrap_or(false)
}

fn run_ok(root: &Path, args: &[&str], token: Option<&str>) -> Result<String, String> {
    let output = run_env(root, args, token)?;
    if !output.status.success() {
        return Err(failure("git failed", &output, token));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Run git with prompts disabled and, when a token is given, an askpass helper
/// that hands it to git and git-lfs. Network stalls are bounded with git's own
/// low-speed limits so a sync can never hang forever.
fn run_env(root: &Path, args: &[&str], token: Option<&str>) -> Result<Output, String> {
    let mut command = Command::new("git");
    command.current_dir(root);
    command.args([
        "-c",
        "credential.helper=",
        "-c",
        "http.lowSpeedLimit=1000",
        "-c",
        "http.lowSpeedTime=60",
    ]);
    command.args(args);
    command.env("GIT_TERMINAL_PROMPT", "0");

    let _askpass = match token {
        Some(token) if !token.is_empty() => {
            let (path, guard) = askpass_script()?;
            command
                .env("GIT_ASKPASS", &path)
                .env("GIT_USERNAME", "x-access-token")
                .env("RUSTVAULT_GIT_TOKEN", token);
            Some(guard)
        }
        _ => None,
    };

    command
        .output()
        .map_err(|err| format!("could not run git: {err}"))
}

struct TempScript(PathBuf);

impl Drop for TempScript {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn askpass_script() -> Result<(PathBuf, TempScript), String> {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "delta-askpass-{}-{}.sh",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    // GitHub accepts any user name with a personal access token as password.
    let script = "#!/bin/sh\ncase \"$1\" in\n  *sername*) printf '%s\\n' \"${GIT_USERNAME:-x-access-token}\" ;;\n  *) printf '%s\\n' \"$RUSTVAULT_GIT_TOKEN\" ;;\nesac\n";
    fs::write(&path, script).map_err(|err| format!("writing the askpass helper: {err}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&path)
            .map_err(|err| format!("setting up the askpass helper: {err}"))?
            .permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&path, permissions)
            .map_err(|err| format!("setting up the askpass helper: {err}"))?;
    }
    Ok((path.clone(), TempScript(path)))
}

fn failure(context: &str, output: &Output, token: Option<&str>) -> String {
    let mut text = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if text.is_empty() {
        text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    }
    if let Some(token) = token {
        if !token.is_empty() {
            text = text.replace(token, "***");
        }
    }
    let text: String = text.chars().take(400).collect();
    if text.is_empty() {
        format!("{context} (git exited with {:?})", output.status.code())
    } else {
        format!("{context} — {text}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "delta-sync-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn git_in(dir: &Path, args: &[&str]) -> Output {
        Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git runs")
    }

    #[test]
    fn remotes_are_normalised_from_the_shorthand() {
        assert_eq!(
            normalize_remote("ivan/notes").as_deref(),
            Some("https://github.com/ivan/notes.git")
        );
        assert_eq!(
            normalize_remote("ivan/notes.git").as_deref(),
            Some("https://github.com/ivan/notes.git")
        );
        assert_eq!(
            normalize_remote("github.com/ivan/notes").as_deref(),
            Some("https://github.com/ivan/notes.git")
        );
        assert_eq!(
            normalize_remote("https://github.com/ivan/notes").as_deref(),
            Some("https://github.com/ivan/notes")
        );
        assert_eq!(normalize_remote("   "), None);
        assert_eq!(normalize_remote("just-a-name"), None);
    }

    #[test]
    fn lfs_patterns_are_added_once() {
        let dir = temp_dir("attributes");
        assert!(ensure_gitattributes(&dir, true).unwrap());
        let first = fs::read_to_string(dir.join(".gitattributes")).unwrap();
        assert!(first.contains("*.png filter=lfs"));
        assert!(!ensure_gitattributes(&dir, true).unwrap());
        assert_eq!(first, fs::read_to_string(dir.join(".gitattributes")).unwrap());

        // Media-less sync: no LFS rules, no file.
        let plain = temp_dir("no-lfs");
        assert!(!ensure_gitattributes(&plain, false).unwrap());
        assert!(!plain.join(".gitattributes").exists());
    }

    #[test]
    fn a_vault_syncs_commits_and_pulls_through_a_remote() {
        let base = temp_dir("flow");
        let remote = base.join("remote.git");
        let remote_text = remote.display().to_string();

        // An existing repository that already has history on `master`:
        // connecting must adopt that branch instead of inventing `main`.
        let created = git_in(
            &base,
            &[
                "-c",
                "init.defaultBranch=master",
                "init",
                "--bare",
                &remote_text,
            ],
        );
        assert!(created.status.success(), "{:?}", created);
        let seed = base.join("seed");
        assert!(git_in(
            &base,
            &[
                "-c",
                "init.defaultBranch=master",
                "clone",
                &remote_text,
                seed.to_str().unwrap(),
            ],
        )
        .status
        .success());
        fs::write(seed.join("README.md"), "# Remote\n").unwrap();
        git_in(&seed, &["config", "user.email", "a@b.c"]);
        git_in(&seed, &["config", "user.name", "A"]);
        git_in(&seed, &["add", "-A"]);
        assert!(git_in(&seed, &["commit", "-m", "readme"]).status.success());
        assert!(git_in(&seed, &["push", "origin", "HEAD"]).status.success());

        let vault = base.join("vault");
        fs::create_dir_all(vault.join("notes")).unwrap();
        fs::write(vault.join("notes/one.md"), "# One\n").unwrap();

        let outcome = connect(&vault, &remote_text, "").unwrap();
        assert_eq!(
            outcome.committed, 3,
            "the note plus .gitattributes and .gitignore"
        );
        assert_eq!(outcome.branch, "master");
        assert!(outcome.pulled, "the existing history is pulled in");
        assert!(vault.join("README.md").exists());

        let check = status(&vault);
        assert!(check.connected());
        assert!(check.clean(), "{check:?}");

        // A second clone writes a journal day and pushes it.
        let other = base.join("other");
        let cloned = git_in(&base, &["clone", &remote_text, other.to_str().unwrap()]);
        assert!(cloned.status.success());
        fs::create_dir_all(other.join("journal")).unwrap();
        fs::write(other.join("journal/2026-11-25.md"), "day\n").unwrap();
        git_in(&other, &["config", "user.email", "a@b.c"]);
        git_in(&other, &["config", "user.name", "A"]);
        git_in(&other, &["add", "-A"]);
        assert!(git_in(&other, &["commit", "-m", "journal"]).status.success());
        assert!(git_in(&other, &["push", "origin", "HEAD"]).status.success());

        // The vault pulls that file and pushes its own change.
        fs::write(vault.join("notes/two.md"), "# Two\n").unwrap();
        let outcome = sync(&vault, "").unwrap();
        assert!(outcome.pulled);
        assert_eq!(outcome.committed, 1);
        assert!(
            vault.join("journal/2026-11-25.md").exists(),
            "the remote file should be pulled in"
        );

        let verify = base.join("verify");
        assert!(git_in(&base, &["clone", &remote_text, verify.to_str().unwrap()])
            .status
            .success());
        assert!(verify.join("notes/two.md").exists());
    }
}
