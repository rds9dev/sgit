use crate::out;
use crate::scan::{self, Finding};
use std::process::{Command, Output};
use std::sync::Mutex;

static ROOT: Mutex<Option<String>> = Mutex::new(None);

pub fn set_root(root: &str) {
    if let Ok(mut slot) = ROOT.lock() {
        *slot = Some(root.to_string());
    }
}

fn root() -> Option<String> {
    ROOT.lock().ok().and_then(|slot| slot.clone())
}

/// Environment that could silently point git/gh at a different repository
/// or inject config. Removed for every child process.
pub fn scrub_env(cmd: &mut Command) {
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_NAMESPACE",
        "GIT_PREFIX",
        "GIT_CONFIG",
        "GIT_CONFIG_COUNT",
        "GIT_EXTERNAL_DIFF",
        "GIT_PAGER",
        "GH_REPO",
    ] {
        cmd.env_remove(name);
    }
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        if name.starts_with("GIT_CONFIG_KEY_") || name.starts_with("GIT_CONFIG_VALUE_") {
            cmd.env_remove(name.as_ref());
        }
    }
    cmd.env("GIT_TERMINAL_PROMPT", "0");
}

pub fn run(args: &[&str]) -> Result<Output, String> {
    let mut cmd = Command::new("git");
    scrub_env(&mut cmd);
    if let Some(root) = root() {
        cmd.arg("-C").arg(root);
    }
    cmd.args(["-c", "core.quotepath=false"]);
    cmd.args(args);
    cmd.output().map_err(|e| format!("git: {e}"))
}

pub fn out(args: &[&str]) -> Result<String, String> {
    let output = run(args)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        Err(out::clean_error(
            String::from_utf8_lossy(&output.stderr).trim(),
        ))
    }
}

pub fn ok(args: &[&str]) -> bool {
    run(args).map(|o| o.status.success()).unwrap_or(false)
}

/// Ok(None) means "not a repository"; Err means git itself failed.
pub fn repo_root() -> Result<Option<String>, String> {
    let output = run(&["rev-parse", "--show-toplevel"])?;
    if output.status.success() {
        let root = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if root.is_empty() {
            return Ok(None);
        }
        return Ok(Some(root));
    }
    let err = String::from_utf8_lossy(&output.stderr).to_string();
    if err.contains("not a git repository") || output.status.code() == Some(128) {
        Ok(None)
    } else {
        Err(out::clean_error(err.trim()))
    }
}

pub fn branch() -> Result<String, String> {
    Ok(out(&["branch", "--show-current"])?.trim().to_string())
}

pub fn head_short() -> String {
    out(&["rev-parse", "--short", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn has_head() -> bool {
    ok(&["rev-parse", "--verify", "--quiet", "HEAD"])
}

pub fn has_origin() -> bool {
    ok(&["remote", "get-url", "origin"])
}

pub fn upstream_ref() -> Option<String> {
    out(&[
        "rev-parse",
        "--abbrev-ref",
        "--symbolic-full-name",
        "@{u}",
    ])
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
}

pub fn ahead_behind() -> Result<(usize, usize), String> {
    if upstream_ref().is_none() {
        return Ok((0, 0));
    }
    let text = out(&["rev-list", "--left-right", "--count", "HEAD...@{u}"])?;
    let mut parts = text.split_whitespace();
    let ahead = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let behind = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    Ok((ahead, behind))
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub index: char,
    pub worktree: char,
    pub path: String,
}

pub fn status_entries() -> Result<Vec<Entry>, String> {
    let text = out(&["status", "--porcelain=v1", "-z", "-uall"])?;
    let mut entries = Vec::new();
    let mut fields = text.split('\0').peekable();
    while let Some(field) = fields.next() {
        if field.len() < 4 {
            continue;
        }
        let bytes = field.as_bytes();
        let index = bytes[0] as char;
        let worktree = bytes[1] as char;
        let path = field[3..].to_string();
        if index == 'R' || index == 'C' || worktree == 'R' || worktree == 'C' {
            let _ = fields.next();
        }
        entries.push(Entry {
            index,
            worktree,
            path,
        });
    }
    Ok(entries)
}

fn nul_list(args: &[&str]) -> Result<Vec<String>, String> {
    let text = out(args)?;
    Ok(text
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect())
}

/// Staged files that would be added/modified (deletions excluded, so
/// committing the removal of a secret file is allowed).
pub fn staged_files() -> Result<Vec<String>, String> {
    nul_list(&[
        "diff",
        "--cached",
        "--name-only",
        "-z",
        "--diff-filter=d",
    ])
}

pub fn staged_any() -> Result<bool, String> {
    let output = run(&["diff", "--cached", "--quiet"])?;
    match output.status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(out::clean_error(
            String::from_utf8_lossy(&output.stderr).trim(),
        )),
    }
}

pub fn tracked_files() -> Result<Vec<String>, String> {
    nul_list(&["ls-files", "-z", "--full-name"])
}

pub fn head_files() -> Result<Vec<String>, String> {
    if !has_head() {
        return Ok(Vec::new());
    }
    nul_list(&["ls-tree", "-r", "--name-only", "-z", "HEAD"])
}

pub const MAX_DIFF_BYTES: usize = 10_000_000;
pub const MAX_TOTAL_DIFF_BYTES: usize = 32_000_000;
pub const TOO_LARGE: &str = "sgit:diff-too-large";

fn capped_diff(args: &[&str], budget: &mut usize) -> Result<String, String> {
    let output = run(args)?;
    if !output.status.success() {
        return Err(out::clean_error(
            String::from_utf8_lossy(&output.stderr).trim(),
        ));
    }
    if output.stdout.len() > MAX_DIFF_BYTES || output.stdout.len() > *budget {
        return Err(TOO_LARGE.to_string());
    }
    *budget -= output.stdout.len();
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

const DIFF_FLAGS: &[&str] = &[
    "--unified=0",
    "--no-color",
    "--text",
    "--no-textconv",
    "--no-ext-diff",
    "--diff-filter=d",
];

pub fn staged_diff() -> Result<String, String> {
    let mut budget = MAX_TOTAL_DIFF_BYTES;
    let mut args = vec!["diff", "--cached"];
    args.extend(DIFF_FLAGS);
    capped_diff(&args, &mut budget)
}

/// Commits that a push would send: everything reachable from HEAD that is
/// not already on origin (or the upstream, or anything, in that order).
pub fn unpushed_commits() -> Result<Vec<String>, String> {
    if !has_head() {
        return Ok(Vec::new());
    }
    let text = if has_origin() {
        out(&["rev-list", "HEAD", "--not", "--remotes=origin"])?
    } else if upstream_ref().is_some() {
        out(&["rev-list", "@{u}..HEAD"])?
    } else {
        out(&["rev-list", "HEAD"])?
    };
    Ok(text.lines().map(|s| s.trim().to_string()).collect())
}

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Scan every unpushed commit individually: added lines, added file
/// names and the commit message. A secret added in one commit and
/// removed in the next is still caught, unlike a net diff.
pub fn scan_unpushed() -> Result<Vec<Finding>, String> {
    let commits = unpushed_commits()?;
    if commits.len() > 1000 {
        return Err(TOO_LARGE.to_string());
    }
    let mut findings = Vec::new();
    let mut budget = MAX_TOTAL_DIFF_BYTES;
    for commit in &commits {
        let parent = out(&["rev-parse", "--verify", "--quiet", &format!("{commit}^")])
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| EMPTY_TREE.to_string());
        let mut args = vec!["diff", &parent, commit];
        args.extend(DIFF_FLAGS);
        let diff = capped_diff(&args, &mut budget)?;
        findings.extend(scan::scan_diff(&diff));
        let names = nul_list(&[
            "diff",
            "--name-only",
            "-z",
            "--diff-filter=d",
            &parent,
            commit,
        ])?;
        findings.extend(scan::scan_file_names(&names, "secret_file"));
        let message = out(&["log", "-1", "--format=%B", commit])?;
        let short: String = commit.chars().take(7).collect();
        findings.extend(scan::scan_text(
            &message,
            &format!("commit {short} message"),
        ));
    }
    findings.extend(scan::scan_file_names(&head_files()?, "tracked_secret"));
    Ok(scan::dedupe(findings))
}

pub fn valid_branch_name(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('-')
        || name.starts_with('.')
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with(".lock")
        || name == "@"
        || name.contains("..")
        || name.contains("//")
        || name.contains("@{")
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\'))
    {
        return false;
    }
    if name
        .split('/')
        .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock"))
    {
        return false;
    }
    ok(&[
        "check-ref-format",
        &format!("refs/heads/{name}"),
    ])
}

pub fn branch_exists(name: &str) -> bool {
    ok(&[
        "show-ref",
        "--verify",
        "--quiet",
        &format!("refs/heads/{name}"),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_names() {
        assert!(valid_branch_name("feature"));
        assert!(valid_branch_name("feature/x-1"));
        assert!(!valid_branch_name("-foo"));
        assert!(!valid_branch_name("--upload-pack=touch"));
        assert!(!valid_branch_name("a..b"));
        assert!(!valid_branch_name("a b"));
        assert!(!valid_branch_name(""));
        assert!(!valid_branch_name("foo.lock"));
        assert!(!valid_branch_name("/foo"));
    }
}
