use std::process::{Command, Output};

pub fn run(args: &[&str]) -> Result<Output, String> {
    Command::new("git")
        .args(args)
        .output()
        .map_err(|e| format!("git: {e}"))
}

pub fn out(args: &[&str]) -> Result<String, String> {
    let output = run(args)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

pub fn ok(args: &[&str]) -> bool {
    run(args).map(|o| o.status.success()).unwrap_or(false)
}

pub fn repo_root() -> Option<String> {
    out(&["rev-parse", "--show-toplevel"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn branch() -> String {
    out(&["branch", "--show-current"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn head_short() -> String {
    out(&["rev-parse", "--short", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn has_origin() -> bool {
    ok(&["remote", "get-url", "origin"])
}

pub fn has_upstream() -> bool {
    ok(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])
}

pub fn ahead_behind() -> (usize, usize) {
    if !has_upstream() {
        return (0, 0);
    }
    let text = out(&["rev-list", "--left-right", "--count", "HEAD...@{u}"])
        .unwrap_or_default();
    let mut parts = text.split_whitespace();
    let ahead = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let behind = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (ahead, behind)
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub index: char,
    pub worktree: char,
    pub path: String,
}

pub fn status_entries() -> Vec<Entry> {
    let text = out(&["status", "--porcelain=v1", "-uall"]).unwrap_or_default();
    let mut entries = Vec::new();
    for line in text.lines() {
        if line.len() < 4 {
            continue;
        }
        let mut chars = line.chars();
        let index = chars.next().unwrap_or(' ');
        let worktree = chars.next().unwrap_or(' ');
        let rest = &line[3..];
        let path = match rest.rsplit_once(" -> ") {
            Some((_, new)) => new.to_string(),
            None => rest.trim_matches('"').to_string(),
        };
        entries.push(Entry { index, worktree, path });
    }
    entries
}

fn nul_list(args: &[&str]) -> Vec<String> {
    out(args)
        .map(|text| {
            text.split('\0')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default()
}

pub fn staged_files() -> Vec<String> {
    nul_list(&["diff", "--cached", "--name-only", "-z"])
}

pub fn tracked_files() -> Vec<String> {
    nul_list(&["ls-files", "-z"])
}

pub fn staged_diff() -> String {
    out(&["diff", "--cached", "--unified=0", "--no-color"]).unwrap_or_default()
}

pub fn push_diff() -> String {
    if has_upstream() {
        out(&["diff", "@{u}..HEAD", "--unified=0", "--no-color"]).unwrap_or_default()
    } else if ok(&["rev-parse", "HEAD"]) {
        let empty = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
        out(&["diff", empty, "HEAD", "--unified=0", "--no-color"]).unwrap_or_default()
    } else {
        String::new()
    }
}
