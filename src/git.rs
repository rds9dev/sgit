use crate::out;
use crate::scan::{self, Finding};
use std::process::{Command, Output};
use std::sync::Mutex;

static ROOT: Mutex<Option<String>> = Mutex::new(None);

pub fn set_root(root: &str) {
    if let Ok(mut slot) = ROOT.lock() {
        *slot = Some(root.to_string());
    }
    scan::load_sgitignore(root);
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
        // GIT_CONFIG_PARAMETERS is how -c options are passed to
        // child git processes; scrub it like GIT_CONFIG_COUNT.
        "GIT_CONFIG_PARAMETERS",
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
    // Replace refs must not make the scanned content differ from
    // the pushed content.
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1");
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

/// Run a git command whose exit code 1 means "absent / no" and any
/// other failure is a real error. Never fail open.
fn yes_no(args: &[&str]) -> Result<bool, String> {
    let output = run(args)?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(out::clean_error(
            String::from_utf8_lossy(&output.stderr).trim(),
        )),
    }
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
    if err.contains("not a git repository") {
        Ok(None)
    } else {
        // Bare repo, dubious ownership, corrupt repo, ...: a real
        // error, not "outside a repository".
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

pub fn has_head() -> Result<bool, String> {
    yes_no(&["rev-parse", "--verify", "--quiet", "HEAD"])
}

pub fn head_sha() -> Result<Option<String>, String> {
    let output = run(&["rev-parse", "--verify", "--quiet", "HEAD"])?;
    match output.status.code() {
        Some(0) => Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        )),
        Some(1) => Ok(None),
        _ => Err(out::clean_error(
            String::from_utf8_lossy(&output.stderr).trim(),
        )),
    }
}

pub fn has_origin() -> Result<bool, String> {
    let output = run(&["remote", "get-url", "origin"])?;
    if output.status.success() {
        return Ok(true);
    }
    let err = String::from_utf8_lossy(&output.stderr).to_string();
    if err.contains("No such remote") {
        Ok(false)
    } else {
        Err(out::clean_error(err.trim()))
    }
}

pub fn upstream_ref() -> Result<Option<String>, String> {
    let output = run(&[
        "rev-parse",
        "--abbrev-ref",
        "--symbolic-full-name",
        "@{u}",
    ])?;
    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Ok(if text.is_empty() { None } else { Some(text) });
    }
    let err = String::from_utf8_lossy(&output.stderr).to_string();
    if err.contains("no upstream")
        || err.contains("does not point to a branch")
        || err.contains("no such branch")
    {
        // Unborn branch (no commits yet) also lands here.
        Ok(None)
    } else {
        Err(out::clean_error(err.trim()))
    }
}

pub fn ahead_behind() -> Result<(usize, usize), String> {
    if upstream_ref()?.is_none() {
        return Ok((0, 0));
    }
    let text = out(&["rev-list", "--left-right", "--count", "HEAD...@{u}"])?;
    let mut parts = text.split_whitespace();
    let ahead = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let behind = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    Ok((ahead, behind))
}

/// Files with unresolved merge conflicts.
pub fn unmerged_files() -> Result<Vec<String>, String> {
    let text = out(&["ls-files", "-u", "-z", "--full-name"])?;
    let mut files: Vec<String> = Vec::new();
    for entry in text.split('\0').filter(|e| !e.is_empty()) {
        let path = entry.rsplit('\t').next().unwrap_or(entry).to_string();
        if !files.contains(&path) {
            files.push(path);
        }
    }
    Ok(files)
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

/// Files in a specific commit, pinned by SHA so a concurrent HEAD
/// move cannot change what was scanned.
pub fn files_at(sha: &str) -> Result<Vec<String>, String> {
    nul_list(&["ls-tree", "-r", "--name-only", "-z", sha])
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
    // UTF-16 file content arrives as ASCII bytes interleaved with
    // NULs. Removing the NULs restores the ASCII text (secret
    // shapes are ASCII) so it can be scanned like any other line.
    if output.stdout.contains(&0) {
        let stripped: Vec<u8> = output.stdout.iter().copied().filter(|b| *b != 0).collect();
        Ok(String::from_utf8_lossy(&stripped).to_string())
    } else {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }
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

pub const DETACHED: &str = "sgit:detached-head";
pub const DESTINATION_UNVERIFIED: &str = "sgit:destination-unverified:";
pub const HEAD_CHANGED: &str = "sgit:head-changed-during-scan";

/// What a push would send, verified against the actual push
/// destination. `head` is the exact SHA that was scanned; the push
#[derive(Debug, Clone)]
pub struct PushPlan {
    pub branch: String,
    pub head: String,
    pub remote_sha: Option<String>,
    pub commits: Vec<String>,
    /// True when the destination was checked with ls-remote.
    pub verified: bool,
    /// True when the whole history is scanned because the
    /// destination branch is absent or does not match local
    pub full_history: bool,
}

pub fn parse_ls_remote(text: &str, refname: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let sha = parts.next()?;
        let name = parts.next()?;
        if name == refname
            && (sha.len() == 40 || sha.len() == 64)
            && sha.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(sha.to_lowercase());
        }
    }
    None
}

fn rev_list(args: &[&str]) -> Result<Vec<String>, String> {
    let text = out(args)?;
    Ok(text
        .lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect())
}

/// Build the push plan. With an origin, every actual push
/// destination (all pushurls / pushInsteadOf included, via
pub fn push_plan() -> Result<PushPlan, String> {
    let branch = branch()?;
    if branch.is_empty() || !valid_branch_name(&branch)? {
        return Err(DETACHED.to_string());
    }
    let head = head_sha()?.ok_or_else(|| DETACHED.to_string())?;
    if !has_origin()? {
        return Ok(PushPlan {
            branch,
            commits: rev_list(&["rev-list", &head])?,
            head,
            remote_sha: None,
            verified: false,
            full_history: true,
        });
    }
    let push_urls: Vec<String> = out(&["remote", "get-url", "--push", "--all", "origin"])?
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if push_urls.is_empty() {
        return Err("origin push URL is empty".to_string());
    }
    let refname = format!("refs/heads/{branch}");
    let mut remote_shas: Vec<Option<String>> = Vec::new();
    for push_url in &push_urls {
        let output = run(&["ls-remote", push_url, &refname])?;
        if !output.status.success() {
            return Err(format!(
                "{}{}",
                DESTINATION_UNVERIFIED,
                out::clean_error(String::from_utf8_lossy(&output.stderr).trim())
            ));
        }
        remote_shas.push(parse_ls_remote(
            &String::from_utf8_lossy(&output.stdout),
            &refname,
        ));
    }
    let tracking = {
        let output = run(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/remotes/origin/{branch}"),
        ])?;
        match output.status.code() {
            Some(0) => Some(String::from_utf8_lossy(&output.stdout).trim().to_string()),
            Some(1) => None,
            _ => {
                return Err(out::clean_error(
                    String::from_utf8_lossy(&output.stderr).trim(),
                ))
            }
        }
    };
    // Incremental only if every destination agrees with tracking.
    let agreed = match &tracking {
        Some(local)
            if remote_shas
                .iter()
                .all(|r| r.as_deref() == Some(local.as_str())) =>
        {
            Some(local.clone())
        }
        _ => None,
    };
    let (commits, full_history) = match &agreed {
        Some(remote) => {
            if *remote == head {
                (Vec::new(), false)
            } else {
                (rev_list(&["rev-list", &format!("{remote}..{head}")])?, false)
            }
        }
        None => (rev_list(&["rev-list", &head])?, true),
    };
    // Report a single remote SHA only when all destinations agree
    // on one; otherwise null (they differ / some are absent).
    let remote_sha = match remote_shas.first() {
        Some(first) if remote_shas.iter().all(|r| r == first) => first.clone(),
        _ => None,
    };
    Ok(PushPlan {
        branch,
        head,
        remote_sha,
        commits,
        verified: true,
        full_history,
    })
}

/// Local estimate of unpushed commits (no network). Only for
/// display/dry-run guidance; never the basis for an actual push.
pub fn unpushed_commits_local() -> Result<Vec<String>, String> {
    let Some(head) = head_sha()? else {
        return Ok(Vec::new());
    };
    let branch = branch()?;
    if has_origin()? && !branch.is_empty() {
        let tracking = format!("refs/remotes/origin/{branch}");
        let output = run(&["rev-parse", "--verify", "--quiet", &tracking])?;
        if output.status.success() {
            return rev_list(&["rev-list", &format!("{tracking}..{head}")]);
        }
        if output.status.code() != Some(1) {
            return Err(out::clean_error(
                String::from_utf8_lossy(&output.stderr).trim(),
            ));
        }
    }
    rev_list(&["rev-list", &head])
}

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

fn scan_commits(commits: &[String], head: &str) -> Result<Vec<Finding>, String> {
    if commits.len() > 1000 {
        return Err(TOO_LARGE.to_string());
    }
    let mut findings = Vec::new();
    let mut budget = MAX_TOTAL_DIFF_BYTES;
    for commit in commits {
        let parent_output = run(&["rev-parse", "--verify", "--quiet", &format!("{commit}^")])?;
        let parent = match parent_output.status.code() {
            Some(0) => String::from_utf8_lossy(&parent_output.stdout)
                .trim()
                .to_string(),
            // Root commit: diff against the empty tree.
            Some(1) => EMPTY_TREE.to_string(),
            _ => {
                return Err(out::clean_error(
                    String::from_utf8_lossy(&parent_output.stderr).trim(),
                ))
            }
        };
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
        // Author/committer identity is published with the commit;
        // a token in user.name / user.email must not slip through.
        let identity = out(&[
            "log",
            "-1",
            "--format=%an%n%ae%n%cn%n%ce",
            commit,
        ])?;
        findings.extend(scan::scan_text(
            &identity,
            &format!("commit {short} author"),
        ));
    }
    findings.extend(scan::scan_file_names(&files_at(head)?, "tracked_secret"));
    Ok(scan::dedupe(scan::filter_ignored(findings)))
}

/// Scan every commit the verified push plan would send: added
/// lines, added file names and commit messages, plus the branch
pub fn scan_unpushed() -> Result<(Vec<Finding>, PushPlan), String> {
    let plan = push_plan()?;
    let mut findings = scan_commits(&plan.commits, &plan.head)?;
    // If HEAD or the branch moved while scanning, the scanned set
    // may no longer be what the user expects to push. Stop and
    // let them retry instead of pushing a stale snapshot.
    if head_sha()?.as_deref() != Some(plan.head.as_str()) || branch()? != plan.branch {
        return Err(HEAD_CHANGED.to_string());
    }
    findings.extend(scan::scan_text(&plan.branch, "(branch name)"));
    Ok((scan::dedupe(findings), plan))
}

pub fn valid_branch_name(name: &str) -> Result<bool, String> {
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
        return Ok(false);
    }
    if name
        .split('/')
        .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock"))
    {
        return Ok(false);
    }
    yes_no(&["check-ref-format", &format!("refs/heads/{name}")])
}

pub fn branch_exists(name: &str) -> Result<bool, String> {
    yes_no(&[
        "show-ref",
        "--verify",
        "--quiet",
        &format!("refs/heads/{name}"),
    ])
}

pub fn config_get(key: &str) -> Result<Option<String>, String> {
    let output = run(&["config", "--get", key])?;
    match output.status.code() {
        Some(0) => Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        )),
        Some(1) => Ok(None),
        _ => Err(out::clean_error(
            String::from_utf8_lossy(&output.stderr).trim(),
        )),
    }
}

pub fn push_urls() -> Result<Vec<String>, String> {
    if !has_origin()? {
        return Ok(Vec::new());
    }
    Ok(out(&["remote", "get-url", "--push", "--all", "origin"])?
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

pub fn hooks_dir() -> Result<String, String> {
    Ok(out(&["rev-parse", "--git-path", "hooks"])?.trim().to_string())
}

fn valid_rev(rev: &str) -> bool {
    !rev.is_empty()
        && !rev.starts_with('-')
        && !rev.contains(char::is_whitespace)
        && !rev.contains("..")
}

/// Scan an explicit commit set: a range (A..B, A...B) or a single
/// revision (that commit and its ancestors). Revision strings are
pub fn scan_range(spec: &str) -> Result<Vec<Finding>, String> {
    let commits = if let Some((a, b)) = spec.split_once("...") {
        if !valid_rev(a) || !valid_rev(b) {
            return Err(format!("invalid revision range: {spec}"));
        }
        rev_list(&["rev-list", &format!("{a}...{b}"), "--"])?
    } else if let Some((a, b)) = spec.split_once("..") {
        if !valid_rev(a) || !valid_rev(b) {
            return Err(format!("invalid revision range: {spec}"));
        }
        rev_list(&["rev-list", &format!("{a}..{b}"), "--"])?
    } else {
        if !valid_rev(spec) {
            return Err(format!("invalid revision: {spec}"));
        }
        // Resolve first so a typo is an error, not an empty scan.
        let sha = out(&["rev-parse", "--verify", "--quiet", &format!("{spec}^{{commit}}")])
            .map_err(|_| format!("unknown revision: {spec}"))?;
        rev_list(&["rev-list", sha.trim(), "--"])?
    };
    if commits.is_empty() {
        return Ok(Vec::new());
    }
    let head = commits[0].clone();
    scan_commits(&commits, &head)
}

pub fn scan_history() -> Result<Vec<Finding>, String> {
    let Some(head) = head_sha()? else {
        return Ok(Vec::new());
    };
    let commits = rev_list(&["rev-list", &head, "--"])?;
    scan_commits(&commits, &head)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_names() {
        assert!(valid_branch_name("feature").unwrap());
        assert!(valid_branch_name("feature/x-1").unwrap());
        assert!(!valid_branch_name("-foo").unwrap());
        assert!(!valid_branch_name("--upload-pack=touch").unwrap());
        assert!(!valid_branch_name("a..b").unwrap());
        assert!(!valid_branch_name("a b").unwrap());
        assert!(!valid_branch_name("").unwrap());
        assert!(!valid_branch_name("foo.lock").unwrap());
        assert!(!valid_branch_name("/foo").unwrap());
    }

    #[test]
    fn ls_remote_parsing() {
        let sha = "a".repeat(40);
        let text = format!("{sha}\trefs/heads/main\n");
        assert_eq!(
            parse_ls_remote(&text, "refs/heads/main"),
            Some(sha.clone())
        );
        assert_eq!(parse_ls_remote(&text, "refs/heads/other"), None);
        assert_eq!(parse_ls_remote("", "refs/heads/main"), None);
        assert_eq!(
            parse_ls_remote("notasha\trefs/heads/main\n", "refs/heads/main"),
            None
        );
    }
}
