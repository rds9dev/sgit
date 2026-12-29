use crate::out;
use crate::scan::{self, Finding};
use std::process::{Command, Output};
use std::sync::Mutex;

static ROOT: Mutex<Option<String>> = Mutex::new(None);

pub fn set_root(root: &str) {
    if let Ok(mut slot) = ROOT.lock() {
        *slot = Some(root.to_string());
    }
    // .sgitignore is deliberately not loaded here: rules come
    // from the snapshot being scanned (index / tip commit), so
    // an untracked working-tree .sgitignore cannot suppress
    // findings. See load_sgitignore_index / _commit.
}

pub fn root_is_set() -> bool {
    root().is_some()
}

/// State of the .sgitignore in a snapshot, for doctor output.
pub struct SgitignoreState {
    pub present: bool,
    pub rules: usize,
    pub invalid: usize,
    pub content: Option<String>,
}

fn load_sgitignore_snapshot(
    list_args: &[&str],
    show_spec: &str,
) -> Result<SgitignoreState, String> {
    let listing = out(list_args)?;
    let entries: Vec<&str> = listing.split('\0').filter(|e| !e.is_empty()).collect();
    if entries.is_empty() {
        scan::set_sgitignore(None);
        return Ok(SgitignoreState {
            present: false,
            rules: 0,
            invalid: 0,
            content: None,
        });
    }
    let mode = entries[0].split_whitespace().next().unwrap_or("");
    if entries.len() > 1 || !matches!(mode, "100644" | "100755") {
        // Conflict stages, a symlink or a gitlink named
        // .sgitignore: no rules, fail closed.
        scan::set_sgitignore(None);
        return Ok(SgitignoreState {
            present: true,
            rules: 0,
            invalid: 1,
            content: None,
        });
    }
    let output = run(&["show", show_spec])?;
    if !output.status.success() {
        return Err(out::clean_error(
            String::from_utf8_lossy(&output.stderr).trim(),
        ));
    }
    if output.stdout.len() > 65_536 {
        scan::set_sgitignore(None);
        return Ok(SgitignoreState {
            present: true,
            rules: 0,
            invalid: 1,
            content: None,
        });
    }
    match String::from_utf8(output.stdout) {
        Ok(content) => {
            let (rules, invalid) = scan::set_sgitignore(Some(&content));
            Ok(SgitignoreState {
                present: true,
                rules,
                invalid,
                content: Some(content),
            })
        }
        Err(_) => {
            scan::set_sgitignore(None);
            Ok(SgitignoreState {
                present: true,
                rules: 0,
                invalid: 1,
                content: None,
            })
        }
    }
}

/// Rules from the index: what the next commit would contain.
/// Used for staged/commit/worktree/message checks.
pub fn load_sgitignore_index() -> Result<SgitignoreState, String> {
    load_sgitignore_snapshot(
        &["ls-files", "-s", "-z", "--", ".sgitignore"],
        ":.sgitignore",
    )
}

/// Rules from a commit: the tip of what is being pushed or
/// scanned in history.
pub fn load_sgitignore_commit(sha: &str) -> Result<SgitignoreState, String> {
    load_sgitignore_snapshot(
        &["ls-tree", "-z", sha, "--", ".sgitignore"],
        &format!("{sha}:.sgitignore"),
    )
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

fn git_command(args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    scrub_env(&mut cmd);
    if let Some(root) = root() {
        cmd.arg("-C").arg(root);
    }
    cmd.args(["-c", "core.quotepath=false"]);
    cmd.args(args);
    cmd
}

pub fn run(args: &[&str]) -> Result<Output, String> {
    git_command(args)
        .output()
        .map_err(|e| format!("git: {e}"))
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
    ahead_behind_upstream()
}

fn ahead_behind_upstream() -> Result<(usize, usize), String> {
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

/// Charge `n` bytes against the shared diff budget. False
/// when it does not fit (fail closed).
fn charge_budget(budget: &std::sync::atomic::AtomicUsize, n: usize) -> bool {
    let mut remaining = budget.load(std::sync::atomic::Ordering::SeqCst);
    loop {
        let Some(next) = remaining.checked_sub(n) else {
            return false;
        };
        match budget.compare_exchange_weak(
            remaining,
            next,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        ) {
            Ok(_) => return true,
            Err(actual) => remaining = actual,
        }
    }
}

/// Run a diff, streaming stdout and enforcing the per-diff
/// cap and the shared total budget as bytes arrive. The
/// whole output is never buffered before the caps are
/// checked: on overflow the child is killed and the scan
/// fails closed. Bytes are charged to the budget before
/// being retained, so parallel scans together retain at
/// most the total budget of diff bytes, plus one read
/// chunk and the capped stderr head (64KiB) each. The
/// buffer is grown with reserve_exact so Vec doubling
/// cannot transiently hold ~2x, and conversion to String
/// reuses the same allocation (see diff_bytes_to_string);
/// only invalid UTF-8 falls back to a lossy copy, bounded
/// by the retained size.
fn capped_diff(
    args: &[&str],
    budget: &std::sync::atomic::AtomicUsize,
) -> Result<String, String> {
    use std::io::Read as _;
    use std::process::Stdio;
    let mut child = git_command(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git: {e}"))?;
    // Drain stderr (capped) on a side thread so a chatty git
    // cannot deadlock against a full stderr pipe.
    let stderr_thread = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            // Keep only the head for the error message, but
            // keep draining so git never blocks on stderr.
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match err.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if buf.len() < 65_536 {
                            let keep = n.min(65_536 - buf.len());
                            buf.extend_from_slice(&chunk[..keep]);
                        }
                    }
                }
            }
            buf
        })
    });
    let mut stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("git: no stdout".to_string());
        }
    };
    let mut bytes: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 65_536];
    let mut failure: Option<String> = None;
    loop {
        match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if bytes.len() + n > MAX_DIFF_BYTES || !charge_budget(budget, n) {
                    failure = Some(TOO_LARGE.to_string());
                    break;
                }
                // Grow exactly, not by doubling: capacity
                // stays at the charged length instead of
                // transiently reaching ~2x it.
                bytes.reserve_exact(n);
                bytes.extend_from_slice(&chunk[..n]);
            }
            Err(e) => {
                failure = Some(format!("git: {e}"));
                break;
            }
        }
    }
    if failure.is_some() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| format!("git: {e}"))?;
    let stderr = stderr_thread
        .and_then(|t| t.join().ok())
        .unwrap_or_default();
    if let Some(f) = failure {
        return Err(f);
    }
    if !status.success() {
        return Err(out::clean_error(
            String::from_utf8_lossy(&stderr).trim(),
        ));
    }
    Ok(diff_bytes_to_string(bytes))
}

/// Convert retained diff bytes without a second full copy:
/// NULs are removed in place and valid UTF-8 reuses the
/// allocation. UTF-16 file content arrives as ASCII bytes
/// interleaved with NULs; removing the NULs restores the
/// ASCII text (secret shapes are ASCII) so it can be
/// scanned like any other line. Only invalid UTF-8 takes
/// the lossy path, which allocates a replacement copy
/// bounded by the retained size.
fn diff_bytes_to_string(mut bytes: Vec<u8>) -> String {
    if bytes.contains(&0) {
        bytes.retain(|b| *b != 0);
    }
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(&e.into_bytes()).into_owned(),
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
    let budget = diff_budget();
    let mut args = vec!["diff", "--cached"];
    args.extend(DIFF_FLAGS);
    capped_diff(&args, &budget)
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
        if push_url.starts_with('-') {
            // A crafted pushurl must never be parsed as a git
            // option (--upload-pack=... and friends).
            return Err(format!(
                "{DESTINATION_UNVERIFIED}push URL starts with '-': {}",
                out::clean(push_url)
            ));
        }
        let output = run(&["ls-remote", "--", push_url, &refname])?;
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

/// Ahead/behind for status display, reusing the branch the
/// caller already resolved. Without an upstream, ahead is the
/// local remote-tracking estimate.
pub fn ahead_behind_for(branch: &str) -> Result<(usize, usize), String> {
    if upstream_ref()?.is_some() {
        return ahead_behind_upstream();
    }
    let Some(head) = head_sha()? else {
        return Ok((0, 0));
    };
    if has_origin()? && !branch.is_empty() {
        let tracking = format!("refs/remotes/origin/{branch}");
        let output = run(&["rev-parse", "--verify", "--quiet", &tracking])?;
        if output.status.success() {
            return Ok((rev_list(&["rev-list", &format!("{tracking}..{head}")])?.len(), 0));
        }
        if output.status.code() != Some(1) {
            return Err(out::clean_error(
                String::from_utf8_lossy(&output.stderr).trim(),
            ));
        }
    }
    Ok((rev_list(&["rev-list", &head])?.len(), 0))
}

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// One total diff budget for a whole scan command. Callers
/// that scan in several parts (the two sides of A...B) pass
/// the same budget to every part, so the 32MB total is per
/// command, not per part.
fn diff_budget() -> std::sync::atomic::AtomicUsize {
    std::sync::atomic::AtomicUsize::new(MAX_TOTAL_DIFF_BYTES)
}

fn scan_commits(
    commits: &[String],
    head: &str,
    budget: &std::sync::atomic::AtomicUsize,
) -> Result<Vec<Finding>, String> {
    if commits.len() > 1000 {
        return Err(TOO_LARGE.to_string());
    }
    // Rules from the tip commit being scanned/pushed, never
    // from the working tree.
    load_sgitignore_commit(head)?;
    if commits.is_empty() {
        let findings = scan::scan_file_names(&files_at(head)?, "tracked_secret");
        return Ok(scan::dedupe(scan::filter_ignored(findings)));
    }
    // Batch the per-commit metadata: parents in one rev-list,
    // message + identity in one log, instead of 3 processes
    // per commit. Commit ids come from rev-list output (hex),
    // never from user input.
    let mut parent_args: Vec<&str> = vec!["rev-list", "--parents", "--no-walk=unsorted"];
    parent_args.extend(commits.iter().map(|c| c.as_str()));
    let parents_text = out(&parent_args)?;
    let mut parents: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for line in parents_text.lines() {
        let mut parts = line.split_whitespace();
        if let Some(commit) = parts.next() {
            let parent = parts.next().unwrap_or(EMPTY_TREE).to_string();
            parents.insert(commit.to_string(), parent);
        }
    }
    let mut log_args: Vec<&str> = vec![
        "log",
        "--no-walk=unsorted",
        "-z",
        "--format=%H%x00%B%x00%an%x00%ae%x00%cn%x00%ce%x00",
    ];
    log_args.extend(commits.iter().map(|c| c.as_str()));
    let meta_text = out(&log_args)?;
    // Fields are NUL-separated, 7 per commit (the last is the
    // empty record terminator). Messages/names cannot contain
    // NUL, so this framing is unambiguous; anything else is a
    // hard error, not a skipped commit.
    let fields: Vec<&str> = meta_text.split('\0').collect();
    if fields.len() != commits.len() * 7 + 1 {
        return Err("could not read commit metadata".to_string());
    }
    let mut meta: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::new();
    for record in fields[..commits.len() * 7].chunks_exact(7) {
        let identity = format!(
            "{}\n{}\n{}\n{}",
            record[2], record[3], record[4], record[5]
        );
        meta.insert(
            record[0].to_string(),
            (record[1].to_string(), identity),
        );
    }
    if meta.len() != commits.len() || parents.len() != commits.len() {
        return Err("could not read commit metadata".to_string());
    }

    let scan_one = |commit: &String| -> Result<Vec<Finding>, String> {
        let parent = &parents[commit];
        let mut args = vec!["diff", parent.as_str(), commit.as_str()];
        args.extend(DIFF_FLAGS);
        let diff = capped_diff(&args, budget)?;
        let mut findings = scan::scan_diff(&diff);
        let names = nul_list(&[
            "diff",
            "--name-only",
            "-z",
            "--diff-filter=d",
            parent,
            commit,
        ])?;
        findings.extend(scan::scan_file_names(&names, "secret_file"));
        let short: String = commit.chars().take(7).collect();
        let (message, identity) = &meta[commit];
        findings.extend(scan::scan_text(
            message,
            &format!("commit {short} message"),
        ));
        // Author/committer identity is published with the
        // commit; a token in user.name / user.email must not
        // slip through.
        findings.extend(scan::scan_text(
            identity,
            &format!("commit {short} author"),
        ));
        Ok(findings)
    };
    // Diffs are the remaining per-commit processes; run them in
    // parallel chunks, preserving commit order in the result.
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8);
    let mut findings: Vec<Finding> = Vec::new();
    if threads <= 1 || commits.len() < 8 {
        for commit in commits {
            findings.extend(scan_one(commit)?);
        }
    } else {
        let chunk = commits.len().div_ceil(threads);
        let parts: Vec<Result<Vec<Finding>, String>> = std::thread::scope(|scope| {
            let scan_one = &scan_one;
            let handles: Vec<_> = commits
                .chunks(chunk)
                .map(|part| {
                    scope.spawn(move || {
                        let mut acc = Vec::new();
                        for commit in part {
                            acc.extend(scan_one(commit)?);
                        }
                        Ok(acc)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err("scan thread failed".to_string()))
                })
                .collect()
        });
        for part in parts {
            findings.extend(part?);
        }
    }
    findings.extend(scan::scan_file_names(&files_at(head)?, "tracked_secret"));
    Ok(scan::dedupe(scan::filter_ignored(findings)))
}

/// Scan every commit the verified push plan would send: added
/// lines, added file names and commit messages, plus the branch
pub fn scan_unpushed() -> Result<(Vec<Finding>, PushPlan), String> {
    let plan = push_plan()?;
    let mut findings = scan_commits(&plan.commits, &plan.head, &diff_budget())?;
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

fn resolve_commit(rev: &str) -> Result<String, String> {
    // Resolve first so a typo is an error, not an empty scan,
    // and so the tip whose .sgitignore applies is pinned by
    // SHA (rev-list order follows commit dates, so its first
    // entry is not reliably the tip).
    let sha = out(&[
        "rev-parse",
        "--verify",
        "--quiet",
        &format!("{rev}^{{commit}}"),
    ])
    .map_err(|_| format!("unknown revision: {rev}"))?;
    Ok(sha.trim().to_string())
}

/// Scan an explicit commit set: a range (A..B, A...B) or a
/// single revision (that commit and its ancestors). The
/// .sgitignore rules come from the tip being scanned. A
/// symmetric range A...B has two tips, so it is split into
/// B..A (tip A rules) and A..B (tip B rules): taking rules
/// from whichever side rev-list happens to list first would
/// let one side's rules suppress the other side's secrets.
pub fn scan_range(spec: &str) -> Result<Vec<Finding>, String> {
    if let Some((a, b)) = spec.split_once("...") {
        if !valid_rev(a) || !valid_rev(b) {
            return Err(format!("invalid revision range: {spec}"));
        }
        let tip_a = resolve_commit(a)?;
        let tip_b = resolve_commit(b)?;
        let only_a = rev_list(&["rev-list", &format!("{tip_b}..{tip_a}"), "--"])?;
        let only_b = rev_list(&["rev-list", &format!("{tip_a}..{tip_b}"), "--"])?;
        if only_a.len() + only_b.len() > 1000 {
            return Err(TOO_LARGE.to_string());
        }
        // One budget across both sides: scanning each side
        // with a fresh 32MB would accept 64MB in total for
        // a single command.
        let budget = diff_budget();
        let mut findings = Vec::new();
        if !only_a.is_empty() {
            findings.extend(scan_commits(&only_a, &tip_a, &budget)?);
        }
        if !only_b.is_empty() {
            findings.extend(scan_commits(&only_b, &tip_b, &budget)?);
        }
        return Ok(scan::dedupe(findings));
    }
    let (commits, tip) = if let Some((a, b)) = spec.split_once("..") {
        if !valid_rev(a) || !valid_rev(b) {
            return Err(format!("invalid revision range: {spec}"));
        }
        let tip = resolve_commit(b)?;
        let base = resolve_commit(a)?;
        (
            rev_list(&["rev-list", &format!("{base}..{tip}"), "--"])?,
            tip,
        )
    } else {
        if !valid_rev(spec) {
            return Err(format!("invalid revision: {spec}"));
        }
        let tip = resolve_commit(spec)?;
        (rev_list(&["rev-list", &tip, "--"])?, tip)
    };
    if commits.is_empty() {
        return Ok(Vec::new());
    }
    scan_commits(&commits, &tip, &diff_budget())
}

pub fn scan_history() -> Result<Vec<Finding>, String> {
    let Some(head) = head_sha()? else {
        return Ok(Vec::new());
    };
    let commits = rev_list(&["rev-list", &head, "--"])?;
    scan_commits(&commits, &head, &diff_budget())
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
    fn diff_budget_charging_and_streaming_cap() {
        let budget = std::sync::atomic::AtomicUsize::new(10);
        assert!(charge_budget(&budget, 4));
        assert!(!charge_budget(&budget, 7));
        assert!(charge_budget(&budget, 6));
        assert!(!charge_budget(&budget, 1));

        // Streaming: output larger than the remaining budget
        // is TOO_LARGE, not buffered-then-checked.
        let big = std::sync::atomic::AtomicUsize::new(MAX_TOTAL_DIFF_BYTES);
        let text = capped_diff(&["help", "-a"], &big).unwrap();
        assert!(!text.is_empty());
        let tiny = std::sync::atomic::AtomicUsize::new(4);
        assert_eq!(capped_diff(&["help", "-a"], &tiny).unwrap_err(), TOO_LARGE);

        // A...B scans both sides against one shared budget:
        // the second side must not get a fresh allowance.
        let first = capped_diff(&["help", "-a"], &big).unwrap();
        let remaining = big.load(std::sync::atomic::Ordering::SeqCst);
        // Charged raw bytes are at least the retained text
        // (NUL stripping can only shrink it).
        assert!(remaining <= MAX_TOTAL_DIFF_BYTES - first.len());
        let second = capped_diff(&["help", "-a"], &big).unwrap();
        assert!(!second.is_empty());
        assert!(big.load(std::sync::atomic::Ordering::SeqCst) < remaining);
    }

    #[test]
    fn diff_bytes_conversion() {
        // Valid UTF-8 passes through; UTF-16LE-style NULs are
        // stripped; invalid UTF-8 becomes replacement chars.
        assert_eq!(diff_bytes_to_string(b"plain\n".to_vec()), "plain\n");
        assert_eq!(
            diff_bytes_to_string(vec![b'p', 0, b'w', 0, b'\n', 0]),
            "pw\n"
        );
        assert_eq!(diff_bytes_to_string(vec![0xff, b'a']), "\u{fffd}a");
        assert_eq!(diff_bytes_to_string(Vec::new()), "");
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
