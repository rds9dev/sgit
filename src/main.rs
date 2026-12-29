mod config;
mod git;
mod out;
mod scan;
mod text;

use scan::Finding;
use std::cell::Cell;
use std::io::{BufRead, IsTerminal, Write};
use std::process::{Command, ExitCode};
use text::Lang;

#[derive(Default)]
struct Opts {
    yes: bool,
    json: bool,
    allow_secrets: bool,
    public: bool,
    private: bool,
    dry_run: bool,
    staged: bool,
    delete: bool,
    push: bool,
    help: bool,
    version: bool,
    message: Option<String>,
    title: Option<String>,
    body: Option<String>,
    description: Option<String>,
    lang: Option<Lang>,
    count: usize,
    count_set: bool,
}

struct Ctx {
    lang: Lang,
    opts: Opts,
    color: bool,
    command: String,
    /// Set when --allow-secrets actually overrode a finding, so the
    /// success output can leave a trace of the override.
    allow_used: Cell<bool>,
    allow_bypassed: Cell<usize>,
}

impl Ctx {
    fn t(&self, key: &str) -> &'static str {
        text::tr(self.lang, key)
    }
    fn fail_code(&self, code: u8, error_code: &str, msg: &str) -> ExitCode {
        if self.opts.json {
            println!(
                "{{\"ok\":false,\"command\":{},\"blocked\":false,\"error\":{},\"error_code\":{},\"exit_code\":{}}}",
                out::json_str(&self.command),
                out::json_str(&out::clean(msg)),
                out::json_str(error_code),
                code
            );
        } else {
            eprintln!("{} {}", out::red(self.color, "error:"), out::clean(msg));
        }
        ExitCode::from(code)
    }
    fn usage(&self, msg: &str) -> ExitCode {
        self.fail_code(2, "usage", &format!("{}: {msg}", self.t("usage_error")))
    }
    fn require_repo(&self) -> Result<String, ExitCode> {
        match git::repo_root() {
            Ok(Some(root)) => {
                git::set_root(&root);
                Ok(root)
            }
            Ok(None) => Err(self.fail_code(4, "not_a_repo", self.t("not_a_repo"))),
            Err(e) => Err(self.fail_code(1, "git_failed", &format!("{}: {e}", self.t("git_failed")))),
        }
    }
    fn print_findings(&self, findings: &[Finding]) {
        for f in findings {
            let where_ = match f.line {
                Some(n) => format!("{}:{n}", out::clean(&f.file)),
                None => out::clean(&f.file),
            };
            println!(
                "  {} {} ({})",
                out::red(self.color, "!"),
                where_,
                self.t(f.kind)
            );
        }
    }
    fn findings_json(&self, findings: &[Finding]) -> String {
        let items: Vec<String> = findings
            .iter()
            .map(|f| {
                let line = f.line.map(|n| n.to_string()).unwrap_or_else(|| "null".into());
                format!(
                    "{{\"file\":{},\"line\":{},\"kind\":{}}}",
                    out::json_str(&out::clean(&f.file)),
                    line,
                    out::json_str(f.kind)
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    }
    fn blocked(&self, findings: &[Finding]) -> ExitCode {
        self.blocked_extra(findings, None)
    }
    fn blocked_extra(&self, findings: &[Finding], extra_json: Option<&str>) -> ExitCode {
        if self.opts.json {
            println!(
                "{{\"ok\":false,\"command\":{},\"blocked\":true,\"error\":{},\"error_code\":\"secret_blocked\",\"findings\":{},\"exit_code\":3{}}}",
                out::json_str(&self.command),
                out::json_str(self.t("secret_blocked")),
                self.findings_json(findings),
                extra_json.map(|e| format!(",{e}")).unwrap_or_default()
            );
        } else {
            eprintln!("{}", out::red(self.color, self.t("secret_blocked")));
            self.print_findings(findings);
            for hint in self.blocked_hints(findings) {
                eprintln!("{hint}");
            }
        }
        ExitCode::from(3)
    }
    /// Guidance depends on what was found: a tracked file, a value,
    /// a message/name, or something too large to scan.
    fn blocked_hints(&self, findings: &[Finding]) -> Vec<&'static str> {
        let mut hints: Vec<&'static str> = Vec::new();
        let mut push = |key: &'static str| {
            let hint = self.t(key);
            if !hints.contains(&hint) {
                hints.push(hint);
            }
        };
        for f in findings {
            match f.kind {
                "tracked_secret" => push("secret_hint_tracked"),
                "secret_file" => push("secret_hint_file"),
                "secret_in_path" => push("secret_hint_path"),
                "scan_too_large" => push("secret_hint_too_large"),
                "scan_failed" => push("secret_hint_value"),
                _ => {
                    if f.file.starts_with('(') || f.file.contains(" message") {
                        push("secret_hint_message");
                    } else {
                        push("secret_hint_value");
                    }
                }
            }
        }
        if hints.is_empty() {
            hints.push(self.t("secret_hint"));
        }
        hints
    }
    /// --allow-secrets override: warn on stderr (JSON on stdout
    /// stays clean) and remember it for the success output.
    fn warn_allow(&self, findings: &[Finding]) {
        if findings.is_empty() {
            return;
        }
        let first = !self.allow_used.get();
        self.allow_used.set(true);
        self.allow_bypassed
            .set(self.allow_bypassed.get() + findings.len());
        if first {
            eprintln!(
                "{}",
                out::yellow(self.color, self.t("allow_secrets_warning"))
            );
            if !self.opts.json {
                self.print_findings(findings);
            }
        }
    }
    fn allow_json(&self) -> String {
        format!(
            "\"allow_secrets\":{},\"secret_findings_bypassed\":{}",
            self.opts.allow_secrets,
            self.allow_bypassed.get()
        )
    }
    fn scan_error(&self, e: &str) -> ExitCode {
        if e == git::TOO_LARGE {
            return self.blocked(&[Finding {
                file: "(diff)".to_string(),
                line: None,
                kind: "scan_too_large",
            }]);
        }
        if e == git::HEAD_CHANGED {
            return self.fail_code(1, "head_changed", self.t("head_changed"));
        }
        if e == git::DETACHED {
            return self.fail_code(1, "detached_head", self.t("detached_head"));
        }
        if let Some(detail) = e.strip_prefix(git::DESTINATION_UNVERIFIED) {
            return self.fail_code(
                1,
                "destination_unverified",
                &format!("{}: {detail}", self.t("push_destination_unverified")),
            );
        }
        // A git/scan failure is a failure (1), not a secret block
        // (3). It still stops the operation: fail closed.
        self.fail_code(1, "scan_failed", &format!("{}: {e}", self.t("scan_failed")))
    }
    fn check_unmerged(&self) -> Result<(), ExitCode> {
        match git::unmerged_files() {
            Ok(files) if files.is_empty() => Ok(()),
            Ok(files) => Err(self.fail_code(
                1,
                "unmerged_conflicts",
                &format!("{} ({})", self.t("unmerged"), files.join(", ")),
            )),
            Err(e) => Err(
                self.fail_code(1, "git_failed", &format!("{}: {e}", self.t("git_failed")))
            ),
        }
    }
    /// Only --yes skips confirmation. --json never prompts (the
    /// JSON on stdout must stay parseable), and neither stdin nor
    /// stdout being a non-terminal can confirm. The prompt goes to
    /// stderr. Needing confirmation without a terminal is an
    /// error, never an implicit yes.
    fn confirm(&self, prompt: &str) -> Result<bool, ExitCode> {
        self.confirm_default(prompt, true)
    }
    fn confirm_default(&self, prompt: &str, default_yes: bool) -> Result<bool, ExitCode> {
        if self.opts.yes {
            return Ok(true);
        }
        if self.opts.json
            || !std::io::stdin().is_terminal()
            || !std::io::stdout().is_terminal()
        {
            return Err(self.fail_code(2, "confirmation_required", self.t("need_yes")));
        }
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(0) => Ok(false),
            Ok(_) => Ok(parse_confirm_answer(&line, default_yes)),
            Err(_) => Ok(false),
        }
    }
    fn cancelled(&self, staged: bool) -> ExitCode {
        let msg = if staged {
            self.t("cancelled_staged")
        } else {
            self.t("cancelled")
        };
        if self.opts.json {
            println!(
                "{{\"ok\":false,\"command\":{},\"blocked\":false,\"error\":{},\"error_code\":\"cancelled\",\"exit_code\":1}}",
                out::json_str(&self.command),
                out::json_str(msg)
            );
        } else {
            println!("{msg}");
        }
        ExitCode::from(1)
    }
    fn ask(&self, prompt: &str) -> String {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        line.trim().to_string()
    }
    fn scan_message(&self, label: &str, text: &str) -> Result<(), ExitCode> {
        let findings = scan::scan_text(text, label);
        if findings.is_empty() {
            Ok(())
        } else if self.opts.allow_secrets {
            self.warn_allow(&findings);
            Ok(())
        } else {
            Err(self.blocked(&findings))
        }
    }
}

fn parse_confirm_answer(line: &str, default_yes: bool) -> bool {
    let answer = line.trim().to_lowercase();
    if answer.is_empty() {
        default_yes
    } else {
        answer == "y" || answer == "yes"
    }
}

fn parse_args(args: &[String]) -> Result<(String, Vec<String>, Opts), String> {
    let mut opts = Opts {
        count: 10,
        ..Default::default()
    };
    let mut command: Option<String> = None;
    let mut positional: Vec<String> = Vec::new();
    let mut literal = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if literal {
            if command.is_none() {
                command = Some(arg.clone());
            } else {
                positional.push(arg.clone());
            }
            i += 1;
            continue;
        }
        let value = |i: &mut usize| -> Result<String, String> {
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--" => literal = true,
            "--yes" | "-y" => opts.yes = true,
            "--json" => opts.json = true,
            "--allow-secrets" => opts.allow_secrets = true,
            "--public" => opts.public = true,
            "--private" => opts.private = true,
            "--dry-run" => opts.dry_run = true,
            "--staged" | "--cached" => opts.staged = true,
            "--push" => opts.push = true,
            "-d" | "--delete" => opts.delete = true,
            "--help" | "-h" => opts.help = true,
            "--version" | "-V" => opts.version = true,
            "-m" | "--message" => opts.message = Some(value(&mut i)?),
            "--title" => opts.title = Some(value(&mut i)?),
            "--body" => opts.body = Some(value(&mut i)?),
            "--description" => opts.description = Some(value(&mut i)?),
            "--lang" => {
                let v = value(&mut i)?;
                opts.lang = Lang::parse(&v);
                if opts.lang.is_none() {
                    return Err(format!("--lang: ja or en ({v})"));
                }
            }
            "-n" | "--count" => {
                let v = value(&mut i)?;
                opts.count = v.parse().map_err(|_| format!("-n: number ({v})"))?;
                if opts.count == 0 || opts.count > 10000 {
                    return Err(format!("-n: 1-10000 ({v})"));
                }
                opts.count_set = true;
            }
            s if s.starts_with('-') && s.len() > 1 => {
                return Err(format!("unknown option: {s}"));
            }
            s => {
                if command.is_none() {
                    command = Some(s.to_string());
                } else {
                    positional.push(s.to_string());
                }
            }
        }
        i += 1;
    }
    Ok((command.unwrap_or_default(), positional, opts))
}

/// Reject options and positional arguments that do not belong to the
/// command instead of silently ignoring them.
fn validate(ctx: &Ctx, positional: &[String]) -> Result<(), ExitCode> {
    let o = &ctx.opts;
    let mut bad: Vec<&str> = Vec::new();
    let (max_pos, allow): (usize, &[&str]) = match ctx.command.as_str() {
        "go" => (0, &["allow-secrets", "dry-run", "message"]),
        "status" | "pull" => (0, &[]),
        "add" | "unstage" => (usize::MAX, &[]),
        "commit" => (0, &["allow-secrets", "message"]),
        "push" => (0, &["allow-secrets"]),
        "log" => (0, &["count"]),
        "diff" => (0, &["staged"]),
        "branch" => (2, &["delete", "allow-secrets"]),
        "init" => (
            1,
            &["allow-secrets", "public", "private", "push", "description"],
        ),
        "pr" | "issue" => (1, &["allow-secrets", "title", "body", "message"]),
        "setting" | "settings" | "config" => (2, &[]),
        "help" | "version" | "" => (0, &[]),
        _ => return Ok(()),
    };
    let used: &[(&str, bool)] = &[
        ("allow-secrets", o.allow_secrets),
        ("public", o.public),
        ("private", o.private),
        ("dry-run", o.dry_run),
        ("staged", o.staged),
        ("delete", o.delete),
        ("push", o.push),
        ("message", o.message.is_some()),
        ("title", o.title.is_some()),
        ("body", o.body.is_some()),
        ("description", o.description.is_some()),
        ("count", o.count_set),
    ];
    for (name, is_used) in used {
        if *is_used && !allow.contains(name) {
            bad.push(name);
        }
    }
    if !bad.is_empty() {
        let names: Vec<String> = bad.iter().map(|n| format!("--{n}")).collect();
        return Err(ctx.usage(&format!(
            "{}: {}",
            names.join(", "),
            ctx.command
        )));
    }
    if ctx.command == "init" && o.public && o.private {
        return Err(ctx.usage("--public and --private cannot be used together"));
    }
    if positional.len() > max_pos {
        return Err(ctx.usage(&format!(
            "too many arguments for {}: {}",
            ctx.command,
            positional[max_pos..].join(" ")
        )));
    }
    Ok(())
}

fn help(lang: Lang) -> String {
    match lang {
        Lang::Ja => "\
sgit - gitをもっと分かりやすく。秘密情報の誤pushも止めます。

使い方:
  sgit go                 追加→チェック→コミット→push を対話で一括
  sgit status             今の状態を見る
  sgit add [file...]      変更を追加（省略で全部）
  sgit unstage [file...]  ステージから外す（省略で全部）
  sgit commit -m \"msg\"    コミット
  sgit push / pull        push / pull
  sgit log [-n 10]        履歴（コミットID付き）
  sgit diff [--staged]    差分を見る
  sgit branch [name]      一覧、または切り替え（なければ作る）
  sgit branch switch|create|delete <name>
  sgit init [name]        GitHubにリポジトリ作成（非公開がデフォルト、--publicで公開、--pushでpushも。作成前に確認あり）
  sgit pr [list|create]   Pull Request
  sgit issue [list|create] Issue
  sgit setting [lang ja|en] 設定

共通オプション:
  --yes            確認なしで実行（AI・スクリプト向け。これがないと確認が必要な操作は非対話環境でエラー）
  --json           JSONで出力（エラーには error_code が付きます）
  --allow-secrets  秘密情報チェックを上書き（本当に安全なときだけ）
  --dry-run        goの予行演習（何も変更しない）
  --lang ja|en     表示言語

秘密情報チェックは、ステージ済みの変更だけでなく、push待ちの全コミット（追加行・ファイル名・コミットメッセージ・作者情報）とブランチ名に対して行います。push先は全部ls-remoteで確認し、どれか食い違えば全履歴をチェックします。タグはpushしません。分割・符号化された秘密や未知形式は検出できません。
"
        .to_string(),
        Lang::En => "\
sgit - git, but friendlier. Blocks secret leaks before you push.

Usage:
  sgit go                 add -> check -> commit -> push, interactively
  sgit status             show current state
  sgit add [file...]      stage changes (all if omitted)
  sgit unstage [file...]  unstage changes (all if omitted)
  sgit commit -m \"msg\"    commit
  sgit push / pull        push / pull
  sgit log [-n 10]        history with commit ids
  sgit diff [--staged]    show diff
  sgit branch [name]      list, or switch (creating it if needed)
  sgit branch switch|create|delete <name>
  sgit init [name]        create a GitHub repo (private by default, --public to publish, --push to also push; confirms first)
  sgit pr [list|create]   pull requests
  sgit issue [list|create] issues
  sgit setting [lang ja|en] settings

Common options:
  --yes            run without confirmation (for AI agents and scripts; without it, operations that need confirmation fail in non-interactive shells)
  --json           JSON output (errors carry a stable error_code)
  --allow-secrets  override the secret check (only when really safe)
  --dry-run        rehearse `go` without changing anything
  --lang ja|en     display language

The secret check covers staged changes, every unpushed commit (added lines, file names, commit messages and author identity) and the branch name. Every push destination is verified with ls-remote; on any mismatch the whole history is scanned. Tags are never pushed. Split or encoded secrets and unknown formats cannot be detected.
"
        .to_string(),
    }
}

/// JSON file lists are masked like every other output: a file
/// named after a token must not leak through status/add JSON.
fn masked_json_list(items: &[String]) -> String {
    out::json_list(&items.iter().map(|f| out::clean(f)).collect::<Vec<_>>())
}

fn staged_findings(ctx: &Ctx) -> Result<Vec<Finding>, ExitCode> {
    let run = || -> Result<Vec<Finding>, String> {
        let mut findings = scan::scan_file_names(&git::staged_files()?, "secret_file");
        findings.extend(scan::scan_file_names(&git::tracked_files()?, "tracked_secret"));
        findings.extend(scan::scan_diff(&git::staged_diff()?));
        Ok(scan::dedupe(findings))
    };
    run().map_err(|e| ctx.scan_error(&e))
}

fn unpushed_findings(ctx: &Ctx) -> Result<(Vec<Finding>, git::PushPlan), ExitCode> {
    git::scan_unpushed().map_err(|e| ctx.scan_error(&e))
}

fn cmd_status(ctx: &Ctx) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    let entries = match git::status_entries() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let branch = match git::branch() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let (ahead, behind) = match git::ahead_behind() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    // Without an upstream, ahead/behind is unknown; fall back to the
    // local remote-tracking estimate for display.
    let ahead = if ahead == 0 {
        match git::unpushed_commits_local() {
            Ok(v) => v.len(),
            Err(_) => ahead,
        }
    } else {
        ahead
    };
    let tracked = match git::tracked_files() {
        Ok(v) => v,
        Err(e) => return ctx.scan_error(&e),
    };
    let staged: Vec<String> = entries
        .iter()
        .filter(|e| e.index != ' ' && e.index != '?')
        .map(|e| e.path.clone())
        .collect();
    let unstaged: Vec<String> = entries
        .iter()
        .filter(|e| e.worktree != ' ' && e.index != '?')
        .map(|e| e.path.clone())
        .collect();
    let untracked: Vec<String> = entries
        .iter()
        .filter(|e| e.index == '?')
        .map(|e| e.path.clone())
        .collect();
    let tracked_secrets = scan::scan_file_names(&tracked, "tracked_secret");
    let conflicted = match git::unmerged_files() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let detached = branch.is_empty();
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"status\",\"branch\":{},\"detached\":{},\"ahead\":{},\"behind\":{},\"staged\":{},\"unstaged\":{},\"untracked\":{},\"conflicted\":{},\"tracked_secrets\":{}}}",
            out::json_str(&out::clean(&branch)),
            detached,
            ahead,
            behind,
            masked_json_list(&staged),
            masked_json_list(&unstaged),
            masked_json_list(&untracked),
            masked_json_list(&conflicted),
            masked_json_list(&tracked_secrets.iter().map(|f| f.file.clone()).collect::<Vec<_>>()),
        );
        return ExitCode::SUCCESS;
    }
    println!(
        "{}: {}",
        out::bold(ctx.color, ctx.t("branch")),
        out::cyan(
            ctx.color,
            if detached {
                "(detached HEAD)".to_string()
            } else {
                out::clean(&branch)
            }
            .as_str(),
        )
    );
    if ahead > 0 {
        println!("{}: {ahead}", ctx.t("ahead"));
    }
    if behind > 0 {
        println!("{}: {behind}", ctx.t("behind"));
    }
    if entries.is_empty() {
        println!("{}", out::green(ctx.color, ctx.t("clean")));
    }
    for (label, files, color) in [
        ("staged", &staged, "32"),
        ("unstaged", &unstaged, "33"),
        ("untracked", &untracked, "36"),
    ] {
        if !files.is_empty() {
            println!("\n{}", out::bold(ctx.color, ctx.t(label)));
            for f in files {
                println!("  {}", out::paint(ctx.color, color, &out::clean(f)));
            }
        }
    }
    if !conflicted.is_empty() {
        println!("\n{}", out::red(ctx.color, ctx.t("conflicted")));
        for f in &conflicted {
            println!("  {}", out::clean(f));
        }
        println!("{}", ctx.t("unmerged"));
    }
    if !tracked_secrets.is_empty() {
        println!("\n{}", out::red(ctx.color, ctx.t("tracked_secret")));
        ctx.print_findings(&tracked_secrets);
    }
    ExitCode::SUCCESS
}

/// Resolve user paths against the current directory so commands still
/// work from a subdirectory while git runs at the repository root.
fn absolute_paths(paths: &[String]) -> Result<Vec<String>, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("cwd: {e}"))?;
    Ok(paths
        .iter()
        .map(|p| {
            let path = std::path::Path::new(p);
            if path.is_absolute() {
                p.clone()
            } else {
                cwd.join(path).to_string_lossy().to_string()
            }
        })
        .collect())
}

fn cmd_add(ctx: &Ctx, paths: &[String]) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    if paths.is_empty() {
        // `add -A` during a merge conflict would mark every
        // conflict resolved without looking at it.
        if let Err(code) = ctx.check_unmerged() {
            return code;
        }
    }
    let result = if paths.is_empty() {
        git::out(&["add", "-A"])
    } else {
        let absolute = match absolute_paths(paths) {
            Ok(v) => v,
            Err(e) => return ctx.fail_code(1, "git_failed", &e),
        };
        let mut args = vec!["--literal-pathspecs", "add", "--"];
        args.extend(absolute.iter().map(|s| s.as_str()));
        git::out(&args)
    };
    if let Err(e) = result {
        return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")));
    }
    let staged = match git::staged_files() {
        Ok(v) => v,
        Err(e) => return ctx.scan_error(&e),
    };
    let findings = match staged_findings(ctx) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let blocked = !findings.is_empty();
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"add\",\"staged\":{},\"blocked\":{},\"findings\":{}}}",
            masked_json_list(&staged),
            blocked,
            ctx.findings_json(&findings)
        );
    } else {
        println!(
            "{}",
            out::green(
                ctx.color,
                if paths.is_empty() {
                    ctx.t("added_all")
                } else {
                    ctx.t("added")
                }
            )
        );
        for f in &staged {
            println!("  {}", out::green(ctx.color, &out::clean(f)));
        }
        if blocked {
            println!("{}", out::yellow(ctx.color, ctx.t("secret_blocked")));
            ctx.print_findings(&findings);
            for hint in ctx.blocked_hints(&findings) {
                println!("{hint}");
            }
        }
    }
    ExitCode::SUCCESS
}

fn cmd_unstage(ctx: &Ctx, paths: &[String]) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    let before = match git::staged_files() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let has_head = match git::has_head() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let result = if has_head {
        if paths.is_empty() {
            git::out(&["restore", "--staged", "--", "."])
        } else {
            let absolute = match absolute_paths(paths) {
            Ok(v) => v,
            Err(e) => return ctx.fail_code(1, "git_failed", &e),
        };
            let mut args = vec!["--literal-pathspecs", "restore", "--staged", "--"];
            args.extend(absolute.iter().map(|s| s.as_str()));
            git::out(&args)
        }
    } else if paths.is_empty() {
        git::out(&["rm", "--cached", "-r", "--ignore-unmatch", "--", "."])
    } else {
        let absolute = match absolute_paths(paths) {
            Ok(v) => v,
            Err(e) => return ctx.fail_code(1, "git_failed", &e),
        };
        let mut args = vec![
            "--literal-pathspecs",
            "rm",
            "--cached",
            "-r",
            "--ignore-unmatch",
            "--",
        ];
        args.extend(absolute.iter().map(|s| s.as_str()));
        git::out(&args)
    };
    if let Err(e) = result {
        return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")));
    }
    let after = match git::staged_files() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let unstaged: Vec<String> = before
        .iter()
        .filter(|f| !after.contains(f))
        .cloned()
        .collect();
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"unstage\",\"unstaged\":{},\"staged\":{}}}",
            masked_json_list(&unstaged),
            masked_json_list(&after)
        );
    } else {
        println!("{}", out::green(ctx.color, ctx.t("unstaged_files")));
        for f in &unstaged {
            println!("  {}", out::clean(f));
        }
    }
    ExitCode::SUCCESS
}

fn do_commit(ctx: &Ctx, message: &str) -> Result<String, ExitCode> {
    git::out(&["commit", "-m", message]).map_err(|e| {
        ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")))
    })?;
    Ok(git::head_short())
}

enum PushOutcome {
    Pushed,
    NoRemote,
}

/// Push exactly the SHA that was scanned (plan.head), never
/// whatever HEAD happens to point at by now.
fn do_push(ctx: &Ctx, plan: &git::PushPlan) -> Result<PushOutcome, ExitCode> {
    match git::has_origin() {
        Ok(true) => {}
        Ok(false) => return Ok(PushOutcome::NoRemote),
        Err(e) => {
            return Err(
                ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")))
            )
        }
    }
    let refspec = format!("{}:refs/heads/{}", plan.head, plan.branch);
    let expected_upstream = format!("refs/remotes/origin/{}", plan.branch);
    let upstream = git::upstream_ref().map_err(|e| {
        ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")))
    })?;
    // --no-follow-tags / --no-mirror / --no-tags: config such as
    // push.followTags=true or remote.origin.mirror must never
    // send refs (tags) that were not scanned. Only the scanned
    // branch refspec goes out.
    let result = if upstream.as_deref() == Some(expected_upstream.as_str()) {
        git::out(&[
            "push",
            "--no-follow-tags",
            "--no-mirror",
            "--no-tags",
            "origin",
            &refspec,
        ])
    } else {
        git::out(&[
            "push",
            "-u",
            "--no-follow-tags",
            "--no-mirror",
            "--no-tags",
            "origin",
            &refspec,
        ])
    };
    result.map_err(|e| ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))))?;
    Ok(PushOutcome::Pushed)
}

fn cmd_commit(ctx: &Ctx) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    if let Err(code) = ctx.check_unmerged() {
        return code;
    }
    let Some(message) = ctx.opts.message.clone() else {
        return ctx.fail_code(2, "need_message", ctx.t("need_message"));
    };
    match git::staged_any() {
        Ok(true) => {}
        Ok(false) => return ctx.fail_code(1, "nothing_staged", ctx.t("nothing_staged")),
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    }
    if let Err(code) = ctx.scan_message("(commit message)", &message) {
        return code;
    }
    let findings = match staged_findings(ctx) {
        Ok(v) => v,
        Err(code) => return code,
    };
    if !findings.is_empty() {
        if ctx.opts.allow_secrets {
            ctx.warn_allow(&findings);
        } else {
            return ctx.blocked(&findings);
        }
    }
    match do_commit(ctx, &message) {
        Ok(hash) => {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"commit\",\"commit\":{},\"message\":{},\"blocked\":false,{}}}",
                    out::json_str(&hash),
                    out::json_str(&out::clean(&message)),
                    ctx.allow_json()
                );
            } else {
                println!(
                    "{} {hash} {}",
                    out::green(ctx.color, ctx.t("committed")),
                    out::clean(&message)
                );
            }
            ExitCode::SUCCESS
        }
        Err(code) => code,
    }
}

fn cmd_push(ctx: &Ctx) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    if let Err(code) = ctx.check_unmerged() {
        return code;
    }
    match git::has_origin() {
        Ok(true) => {}
        Ok(false) => return ctx.fail_code(4, "no_remote", ctx.t("no_remote")),
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    }
    match git::has_head() {
        Ok(true) => {}
        Ok(false) => return ctx.fail_code(2, "need_commit", ctx.t("need_commit")),
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    }
    // Verified against the actual push destination (ls-remote);
    // an unverifiable destination stops the push.
    let (findings, plan) = match unpushed_findings(ctx) {
        Ok(v) => v,
        Err(code) => return code,
    };
    if plan.commits.is_empty() {
        // Already up to date: nothing would be sent, so findings
        // (e.g. a tracked secret file already on the remote) are a
        // warning, not a block.
        if ctx.opts.json {
            println!(
                "{{\"ok\":true,\"command\":\"push\",\"pushed\":false,\"up_to_date\":true,\"branch\":{},\"commit\":{},\"blocked\":false,\"findings\":{}, {}}}",
                out::json_str(&out::clean(&plan.branch)),
                out::json_str(&plan.head),
                ctx.findings_json(&findings),
                ctx.allow_json()
            );
        } else {
            println!("{}", out::green(ctx.color, ctx.t("no_changes")));
            if !findings.is_empty() {
                ctx.print_findings(&findings);
                for hint in ctx.blocked_hints(&findings) {
                    println!("{hint}");
                }
            }
        }
        return ExitCode::SUCCESS;
    }
    if !findings.is_empty() {
        if ctx.opts.allow_secrets {
            ctx.warn_allow(&findings);
        } else {
            return ctx.blocked(&findings);
        }
    }
    match do_push(ctx, &plan) {
        Ok(PushOutcome::Pushed) => {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"push\",\"pushed\":true,\"branch\":{},\"commit\":{},\"destination_verified\":{},\"full_history_scanned\":{},\"remote_sha_before\":{},\"blocked\":false,{}}}",
                    out::json_str(&out::clean(&plan.branch)),
                    out::json_str(&plan.head),
                    plan.verified,
                    plan.full_history,
                    plan.remote_sha
                        .as_ref()
                        .map(|sha| out::json_str(sha))
                        .unwrap_or_else(|| "null".to_string()),
                    ctx.allow_json()
                );
            } else {
                println!("{}", out::green(ctx.color, ctx.t("pushed")));
            }
            ExitCode::SUCCESS
        }
        Ok(PushOutcome::NoRemote) => ctx.fail_code(4, "no_remote", ctx.t("no_remote")),
        Err(code) => code,
    }
}

fn cmd_pull(ctx: &Ctx) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    match git::branch() {
        Ok(b) if b.is_empty() => {
            return ctx.fail_code(1, "detached_head", ctx.t("detached_head"))
        }
        Ok(_) => {}
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    }
    match git::out(&["pull"]) {
        Ok(text) => {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"pull\",\"output\":{}}}",
                    out::json_str(&out::clean(text.trim()))
                );
            } else {
                print!("{}", out::clean(&text));
                println!("{}", out::green(ctx.color, ctx.t("pulled")));
            }
            ExitCode::SUCCESS
        }
        Err(e) => ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    }
}

fn cmd_log(ctx: &Ctx) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    let count = format!("-{}", ctx.opts.count);
    let text = match git::out(&[
        "log",
        &count,
        "--date=short",
        "--pretty=format:%h%x09%ad%x09%an%x09%s",
    ]) {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    if ctx.opts.json {
        let items: Vec<String> = text
            .lines()
            .filter(|l| !l.is_empty())
            .map(|line| {
                let mut p = line.splitn(4, '\t');
                format!(
                    "{{\"id\":{},\"date\":{},\"author\":{},\"subject\":{}}}",
                    out::json_str(p.next().unwrap_or("")),
                    out::json_str(p.next().unwrap_or("")),
                    out::json_str(&out::clean(p.next().unwrap_or(""))),
                    out::json_str(&out::clean(p.next().unwrap_or("")))
                )
            })
            .collect();
        println!(
            "{{\"ok\":true,\"command\":\"log\",\"commits\":[{}]}}",
            items.join(",")
        );
        return ExitCode::SUCCESS;
    }
    for line in text.lines() {
        let mut p = line.splitn(4, '\t');
        let id = p.next().unwrap_or("");
        let date = p.next().unwrap_or("");
        let author = p.next().unwrap_or("");
        let subject = p.next().unwrap_or("");
        println!(
            "{} {} {} {}",
            out::yellow(ctx.color, id),
            out::cyan(ctx.color, date),
            out::clean(author),
            out::clean(subject)
        );
    }
    ExitCode::SUCCESS
}

fn cmd_diff(ctx: &Ctx) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    let mut args = vec!["diff", "--no-ext-diff", "--no-textconv"];
    if ctx.opts.staged {
        args.push("--cached");
    }
    if ctx.color {
        args.push("--color=always");
    }
    let text = match git::out(&args) {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let untracked: Vec<String> = match git::status_entries() {
        Ok(entries) => entries
            .iter()
            .filter(|e| e.index == '?')
            .map(|e| e.path.clone())
            .collect(),
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    if ctx.opts.json {
        // JSON diff goes to scripts/agents: mask secret shapes and
        // strip escape sequences. The human terminal diff below is
        // the user's own working tree and stays readable.
        println!(
            "{{\"ok\":true,\"command\":\"diff\",\"staged\":{},\"diff\":{},\"untracked_count\":{},\"untracked\":{}}}",
            ctx.opts.staged,
            out::json_str(&out::clean(&text)),
            untracked.len(),
            masked_json_list(&untracked)
        );
    } else {
        if text.is_empty() {
            println!("{}", ctx.t("no_changes"));
        } else {
            print!("{}", out::sanitize_keep_color(&text));
        }
        if !untracked.is_empty() {
            println!(
                "{}: {}",
                ctx.t("untracked_not_shown"),
                untracked.len()
            );
            for f in &untracked {
                println!("  {}", out::clean(f));
            }
        }
    }
    ExitCode::SUCCESS
}

fn branch_result(ctx: &Ctx, name: &str, created: bool, deleted: bool) -> ExitCode {
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"branch\",\"branch\":{},\"created\":{},\"deleted\":{},\"blocked\":false,{}}}",
            out::json_str(&out::clean(name)),
            created,
            deleted,
            ctx.allow_json()
        );
    } else if deleted {
        println!(
            "{} {}",
            out::green(ctx.color, ctx.t("deleted_branch")),
            out::clean(name)
        );
    } else if created {
        println!(
            "{} {}",
            out::green(ctx.color, ctx.t("switched")),
            out::clean(name)
        );
    } else {
        println!(
            "{} {}",
            out::green(ctx.color, ctx.t("switched_existing")),
            out::clean(name)
        );
    }
    ExitCode::SUCCESS
}

fn cmd_branch(ctx: &Ctx, args: &[String]) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    let (action, name): (&str, Option<&str>) = match args.len() {
        0 => ("list", None),
        1 if args[0] == "list" && !ctx.opts.delete => ("list", None),
        1 if ctx.opts.delete => ("delete", Some(&args[0])),
        1 => ("switch-or-create", Some(&args[0])),
        2 if matches!(args[0].as_str(), "switch" | "create" | "delete") => {
            if ctx.opts.delete {
                return ctx.usage("-d with branch subcommand");
            }
            (args[0].as_str(), Some(&args[1]))
        }
        _ => return ctx.usage("branch [switch|create|delete] <name>"),
    };

    if action == "list" {
        let text = match git::out(&["branch", "--format=%(refname:short)"]) {
            Ok(v) => v,
            Err(e) => {
                return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")))
            }
        };
        let branches: Vec<String> = text.lines().map(|s| s.to_string()).collect();
        let current = match git::branch() {
            Ok(v) => v,
            Err(e) => {
                return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")))
            }
        };
        if ctx.opts.json {
            println!(
                "{{\"ok\":true,\"command\":\"branch\",\"current\":{},\"detached\":{},\"branches\":{}}}",
                out::json_str(&out::clean(&current)),
                current.is_empty(),
                out::json_list(
                    &branches.iter().map(|b| out::clean(b)).collect::<Vec<_>>()
                )
            );
        } else {
            if current.is_empty() {
                println!("{} (detached HEAD)", out::green(ctx.color, "*"));
            }
            for b in &branches {
                if *b == current {
                    println!(
                        "{} {}",
                        out::green(ctx.color, "*"),
                        out::bold(ctx.color, &out::clean(b))
                    );
                } else {
                    println!("  {}", out::clean(b));
                }
            }
        }
        return ExitCode::SUCCESS;
    }

    let name = name.unwrap();
    match git::valid_branch_name(name) {
        Ok(true) => {}
        Ok(false) => {
            return ctx.fail_code(
                2,
                "invalid_branch",
                &format!("{}: {}", ctx.t("invalid_branch"), out::clean(name)),
            )
        }
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    }
    let exists = match git::branch_exists(name) {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    // A new branch name is published on push: scan it now.
    // (Switching to / deleting an existing branch stays allowed;
    // push scans the name again.)
    if !exists && action != "delete" {
        if let Err(code) = ctx.scan_message("(branch name)", name) {
            return code;
        }
    }
    let (result, created, deleted) = match action {
        "delete" => {
            if !exists {
                return ctx.fail_code(1, "branch_not_found", ctx.t("branch_not_found"));
            }
            (git::out(&["branch", "-d", "--", name]), false, true)
        }
        "switch" => {
            if !exists {
                return ctx.fail_code(1, "branch_not_found", ctx.t("branch_not_found"));
            }
            (git::out(&["switch", "--", name]), false, false)
        }
        "create" => {
            if exists {
                return ctx.fail_code(1, "branch_exists", ctx.t("branch_exists"));
            }
            (git::out(&["switch", "-c", name]), true, false)
        }
        _ => {
            if exists {
                (git::out(&["switch", "--", name]), false, false)
            } else {
                (git::out(&["switch", "-c", name]), true, false)
            }
        }
    };
    match result {
        Ok(_) => branch_result(ctx, name, created, deleted),
        Err(e) => ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    }
}

fn go_finish(
    ctx: &Ctx,
    hash: &str,
    message: &str,
    plan: Option<&git::PushPlan>,
) -> ExitCode {
    let outcome = match plan {
        Some(plan) => do_push(ctx, plan),
        None => Ok(PushOutcome::NoRemote),
    };
    match outcome {
        Ok(PushOutcome::Pushed) => {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"go\",\"commit\":{},\"pushed\":true,\"blocked\":false,{}}}",
                    if hash.is_empty() {
                        "null".to_string()
                    } else {
                        out::json_str(hash)
                    },
                    ctx.allow_json()
                );
            } else {
                if !hash.is_empty() {
                    println!(
                        "{} {hash} {}",
                        out::green(ctx.color, ctx.t("committed")),
                        out::clean(message)
                    );
                }
                println!("{}", out::green(ctx.color, ctx.t("pushed")));
            }
            ExitCode::SUCCESS
        }
        Ok(PushOutcome::NoRemote) => {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":false,\"command\":\"go\",\"commit\":{},\"pushed\":false,\"blocked\":false,\"error\":{},\"error_code\":\"no_remote\",\"exit_code\":4,{}}}",
                    if hash.is_empty() {
                        "null".to_string()
                    } else {
                        out::json_str(hash)
                    },
                    out::json_str(if hash.is_empty() {
                        ctx.t("no_remote")
                    } else {
                        ctx.t("no_remote_committed")
                    }),
                    ctx.allow_json()
                );
            } else {
                if !hash.is_empty() {
                    println!(
                        "{} {hash} {}",
                        out::green(ctx.color, ctx.t("committed")),
                        out::clean(message)
                    );
                }
                eprintln!(
                    "{}",
                    out::yellow(
                        ctx.color,
                        if hash.is_empty() {
                            ctx.t("no_remote")
                        } else {
                            ctx.t("no_remote_committed")
                        }
                    )
                );
            }
            ExitCode::from(4)
        }
        Err(code) => code,
    }
}

fn cmd_go(ctx: &Ctx) -> ExitCode {
    let root = match ctx.require_repo() {
        Ok(r) => r,
        Err(code) => return code,
    };
    if let Err(code) = ctx.check_unmerged() {
        return code;
    }
    let entries = match git::status_entries() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let (ahead, behind) = match git::ahead_behind() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let has_origin = match git::has_origin() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let has_head = match git::has_head() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let branch = match git::branch() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let interactive =
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal() && !ctx.opts.json;

    if ctx.opts.dry_run {
        let files: Vec<String> = entries
            .iter()
            .filter(|e| e.worktree != 'D' && e.index != 'D')
            .map(|e| e.path.clone())
            .collect();
        let tracked = match git::tracked_files() {
            Ok(v) => v,
            Err(e) => return ctx.scan_error(&e),
        };
        let mut findings = scan::scan_file_names(&files, "secret_file");
        findings.extend(scan::scan_file_names(&tracked, "tracked_secret"));
        findings.extend(scan::scan_working_files(&root, &files));
        if let Some(message) = &ctx.opts.message {
            findings.extend(scan::scan_text(message, "(commit message)"));
        }
        let mut unpushed = 0usize;
        if has_head {
            match unpushed_findings(ctx) {
                Ok((v, plan)) => {
                    unpushed = plan.commits.len();
                    findings.extend(v);
                }
                Err(code) => return code,
            }
        } else if !branch.is_empty() {
            findings.extend(scan::scan_text(&branch, "(branch name)"));
        }
        let findings = scan::dedupe(findings);
        let blocked = !findings.is_empty() && !ctx.opts.allow_secrets;
        if !findings.is_empty() && ctx.opts.allow_secrets {
            ctx.warn_allow(&findings);
        }
        if ctx.opts.json {
            println!(
                "{{\"ok\":{},\"command\":\"go\",\"dry_run\":true,\"files\":{},\"blocked\":{},\"error_code\":{},\"findings\":{},\"ahead\":{},\"behind\":{},\"unpushed\":{},\"has_remote\":{},\"branch\":{},\"exit_code\":{}, {}}}",
                !blocked,
                masked_json_list(&files),
                blocked,
                if blocked {
                    "\"secret_blocked\""
                } else {
                    "null"
                },
                ctx.findings_json(&findings),
                ahead,
                behind,
                unpushed,
                has_origin,
                out::json_str(&out::clean(&branch)),
                if blocked { 3 } else { 0 },
                ctx.allow_json()
            );
        } else {
            println!("{}", out::bold(ctx.color, ctx.t("dry_run")));
            println!("{}:", ctx.t("would_commit"));
            for f in &files {
                println!("  {}", out::clean(f));
            }
            if unpushed > 0 {
                println!("{}: {unpushed}", ctx.t("ahead"));
            }
            if behind > 0 {
                println!("{}", ctx.t("behind_hint"));
            }
            if !has_origin && (has_head || !entries.is_empty()) {
                println!("{}", ctx.t("no_remote"));
            }
            if findings.is_empty() {
                println!("{}", out::green(ctx.color, ctx.t("scan_ok")));
            } else {
                ctx.print_findings(&findings);
                for hint in ctx.blocked_hints(&findings) {
                    println!("{hint}");
                }
            }
        }
        if blocked {
            return ExitCode::from(3);
        }
        return ExitCode::SUCCESS;
    }

    if entries.is_empty() {
        if !has_head {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"go\",\"action\":\"none\",\"blocked\":false,\"error_code\":null}}"
                );
            } else {
                println!("{}", out::green(ctx.color, ctx.t("no_changes")));
                println!("{}", ctx.t("need_commit"));
            }
            return ExitCode::SUCCESS;
        }
        if !has_origin {
            // Commits exist but there is nowhere to push them:
            // that is not "no changes".
            return ctx.fail_code(4, "no_remote", ctx.t("no_remote"));
        }
        let (findings, plan) = match unpushed_findings(ctx) {
            Ok(v) => v,
            Err(code) => return code,
        };
        if plan.commits.is_empty() {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"go\",\"action\":\"none\",\"blocked\":false,\"ahead\":0,\"behind\":{},\"error_code\":null}}",
                    behind
                );
            } else {
                println!("{}", out::green(ctx.color, ctx.t("no_changes")));
                if behind > 0 {
                    println!("{}", ctx.t("behind_hint"));
                }
            }
            return ExitCode::SUCCESS;
        }
        if !findings.is_empty() {
            if ctx.opts.allow_secrets {
                ctx.warn_allow(&findings);
            } else {
                return ctx.blocked(&findings);
            }
        }
        match ctx.confirm(ctx.t("go_confirm_push_only")) {
            Ok(true) => {}
            Ok(false) => return ctx.cancelled(false),
            Err(code) => return code,
        }
        return go_finish(ctx, "", "", Some(&plan));
    }

    if has_origin && branch.is_empty() {
        return ctx.fail_code(1, "detached_head", ctx.t("detached_head"));
    }
    if interactive {
        let _ = cmd_status(ctx);
    }
    match ctx.confirm(ctx.t("go_confirm_add")) {
        Ok(true) => {}
        Ok(false) => return ctx.cancelled(false),
        Err(code) => return code,
    }
    let message = match &ctx.opts.message {
        Some(m) => m.clone(),
        None if interactive => {
            let m = ctx.ask(ctx.t("go_ask_message"));
            if m.is_empty() {
                return ctx.fail_code(2, "need_message", ctx.t("need_message"));
            }
            m
        }
        None => return ctx.fail_code(2, "need_message", ctx.t("need_message")),
    };
    if let Err(code) = ctx.scan_message("(commit message)", &message) {
        return code;
    }
    if has_origin && !branch.is_empty() {
        if let Err(code) = ctx.scan_message("(branch name)", &branch) {
            return code;
        }
    }
    if let Err(e) = git::out(&["add", "-A"]) {
        return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")));
    }
    let findings = match staged_findings(ctx) {
        Ok(v) => v,
        Err(code) => return code,
    };
    if !findings.is_empty() {
        if ctx.opts.allow_secrets {
            ctx.warn_allow(&findings);
        } else {
            return ctx.blocked(&findings);
        }
    }
    match ctx.confirm(ctx.t("go_confirm_push")) {
        Ok(true) => {}
        Ok(false) => return ctx.cancelled(true),
        Err(code) => return code,
    }
    let hash = match do_commit(ctx, &message) {
        Ok(h) => h,
        Err(code) => return code,
    };
    if !has_origin {
        return go_finish(ctx, &hash, &message, None);
    }
    // Verified scan of everything the push would send, including
    // commits that were already waiting. The push then sends
    // exactly the scanned SHA.
    let (findings, plan) = match unpushed_findings(ctx) {
        Ok(v) => v,
        Err(code) => {
            if !ctx.opts.json {
                eprintln!("{}", ctx.t("committed_not_pushed"));
            }
            return code;
        }
    };
    if !findings.is_empty() {
        if ctx.opts.allow_secrets {
            ctx.warn_allow(&findings);
        } else {
            if !ctx.opts.json {
                eprintln!("{}", ctx.t("committed_not_pushed"));
            }
            return ctx.blocked_extra(
                &findings,
                Some(&format!("\"commit\":{}", out::json_str(&hash))),
            );
        }
    }
    go_finish(ctx, &hash, &message, Some(&plan))
}

fn gh_command(args: &[&str]) -> Command {
    gh_command_in(args, None)
}

fn gh_command_in(args: &[&str], dir: Option<&str>) -> Command {
    let mut cmd = Command::new("gh");
    git::scrub_env(&mut cmd);
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    cmd.args(args);
    cmd
}

fn gh_available(ctx: &Ctx) -> Result<(), ExitCode> {
    match gh_command(&["--version"]).output() {
        Ok(o) if o.status.success() => {}
        _ => return Err(ctx.fail_code(4, "gh_missing", ctx.t("gh_missing"))),
    }
    match gh_command(&["auth", "status"]).output() {
        Ok(o) if o.status.success() => Ok(()),
        _ => Err(ctx.fail_code(4, "gh_not_authed", ctx.t("gh_not_authed"))),
    }
}

fn run_gh(ctx: &Ctx, args: &[&str]) -> Result<String, ExitCode> {
    run_gh_in(ctx, args, None)
}

fn run_gh_in(ctx: &Ctx, args: &[&str], dir: Option<&str>) -> Result<String, ExitCode> {
    let output = gh_command_in(args, dir)
        .output()
        .map_err(|e| ctx.fail_code(4, "gh_missing", &format!("gh: {e}")))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let err = out::clean_error(String::from_utf8_lossy(&output.stderr).trim());
        Err(ctx.fail_code(1, "gh_failed", &format!("{}: {err}", ctx.t("gh_failed"))))
    }
}

fn cmd_init(ctx: &Ctx, args: &[String]) -> ExitCode {
    // Everything is validated and confirmed before any side effect
    // (git init, gh repo create). --public + --private is rejected
    // in validate() before we get here.
    let cwd = match std::env::current_dir() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("cwd: {e}")),
    };
    let existing_root = match git::repo_root() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let root = existing_root.clone().unwrap_or_else(|| cwd.to_string_lossy().to_string());
    let root_differs = existing_root.as_ref().map(|r| {
        let root_canon = std::fs::canonicalize(r).unwrap_or_else(|_| std::path::PathBuf::from(r));
        let cwd_canon = std::fs::canonicalize(&cwd).unwrap_or_else(|_| cwd.clone());
        root_canon != cwd_canon
    }).unwrap_or(false);
    if existing_root.is_some() {
        git::set_root(&root);
        match git::has_origin() {
            Ok(true) => return ctx.fail_code(1, "origin_exists", ctx.t("origin_exists")),
            Ok(false) => {}
            Err(e) => {
                return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")))
            }
        }
        if let Err(code) = ctx.check_unmerged() {
            return code;
        }
    }
    if let Some(desc) = &ctx.opts.description {
        if let Err(code) = ctx.scan_message("(description)", desc) {
            return code;
        }
    }
    let name = args.first().cloned().unwrap_or_else(|| {
        std::path::Path::new(&root)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "repo".to_string())
    });
    if name.starts_with('-')
        || name.is_empty()
        || name.chars().any(|c| c.is_control() || c == ' ')
        || name.split('/').any(|part| part.is_empty() || part == "." || part == "..")
        || name.split('/').count() > 2
    {
        return ctx.usage(&format!("invalid repository name: {}", out::clean(&name)));
    }
    if let Err(code) = ctx.scan_message("(repository name)", &name) {
        return code;
    }
    if ctx.opts.push {
        if existing_root.is_none() {
            return ctx.fail_code(2, "need_commit", ctx.t("need_commit"));
        }
        match git::has_head() {
            Ok(true) => {}
            Ok(false) => return ctx.fail_code(2, "need_commit", ctx.t("need_commit")),
            Err(e) => {
                return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")))
            }
        }
        match git::branch() {
            Ok(b) if b.is_empty() => {
                return ctx.fail_code(1, "detached_head", ctx.t("detached_head"))
            }
            Ok(_) => {}
            Err(e) => {
                return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")))
            }
        }
        // Pre-confirmation scan of the whole history (no origin yet,
        // so everything would be sent). Re-scanned after creation
        // against the real destination before pushing.
        let (findings, _plan) = match unpushed_findings(ctx) {
            Ok(v) => v,
            Err(code) => return code,
        };
        if !findings.is_empty() {
            if ctx.opts.allow_secrets {
                ctx.warn_allow(&findings);
            } else {
                return ctx.blocked(&findings);
            }
        }
    }
    if let Err(code) = gh_available(ctx) {
        return code;
    }
    let account = match run_gh(ctx, &["api", "user", "--jq", ".login"]) {
        Ok(v) => v.trim().to_string(),
        Err(code) => return code,
    };
    let owner = name
        .split_once('/')
        .map(|(owner, _)| owner.to_string())
        .unwrap_or_else(|| account.clone());
    let repo_name = name.rsplit('/').next().unwrap_or(&name).to_string();
    let full_name = format!("{owner}/{repo_name}");
    let visibility_label = ctx.t(if ctx.opts.public {
        "visibility_public"
    } else {
        "visibility_private"
    });
    if !ctx.opts.json {
        eprintln!("{}: {}", ctx.t("init_repo"), out::clean(&full_name));
        eprintln!("{}: {}", ctx.t("init_visibility"), visibility_label);
        eprintln!("{}: {}", ctx.t("init_account"), out::clean(&account));
        eprintln!("{}: {}", ctx.t("init_root"), out::clean(&root));
        if root_differs {
            eprintln!("{}", out::yellow(ctx.color, ctx.t("init_root_warning")));
        }
    } else if root_differs {
        eprintln!("{}", ctx.t("init_root_warning"));
    }
    // Creating an external repository always confirms (unless
    // --yes). Public defaults to No.
    let confirm_result = if ctx.opts.public {
        ctx.confirm_default(ctx.t("init_confirm_public"), false)
    } else {
        ctx.confirm(ctx.t("init_confirm"))
    };
    match confirm_result {
        Ok(true) => {}
        Ok(false) => return ctx.cancelled(false),
        Err(code) => return code,
    }

    // Side effects start here.
    if existing_root.is_none() {
        if let Err(e) = git::out(&["init", "-b", "main"]) {
            return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")));
        }
        match git::repo_root() {
            Ok(Some(new_root)) => git::set_root(&new_root),
            _ => git::set_root(&root),
        }
    }
    let visibility = if ctx.opts.public { "--public" } else { "--private" };
    let mut gh_args = vec![
        "repo",
        "create",
        &name,
        visibility,
        "--source=.",
        "--remote=origin",
    ];
    if let Some(desc) = &ctx.opts.description {
        gh_args.push("--description");
        gh_args.push(desc);
    }
    // Note: no gh --push. The push goes through the verified scan
    // below, against the destination that was just created.
    let text = match run_gh_in(ctx, &gh_args, Some(&root)) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let mut pushed = false;
    if ctx.opts.push {
        let (findings, plan) = match unpushed_findings(ctx) {
            Ok(v) => v,
            Err(code) => {
                if !ctx.opts.json {
                    eprintln!("{}", ctx.t("init_created_not_pushed"));
                }
                return code;
            }
        };
        if !findings.is_empty() && !ctx.opts.allow_secrets {
            if !ctx.opts.json {
                eprintln!("{}", ctx.t("init_created_not_pushed"));
            }
            return ctx.blocked_extra(
                &findings,
                Some(&format!(
                    "\"repo\":{},\"visibility\":{},\"pushed\":false",
                    out::json_str(&out::clean(&full_name)),
                    out::json_str(if ctx.opts.public { "public" } else { "private" })
                )),
            );
        }
        if !findings.is_empty() {
            ctx.warn_allow(&findings);
        }
        match do_push(ctx, &plan) {
            Ok(PushOutcome::Pushed) => pushed = true,
            Ok(PushOutcome::NoRemote) => {
                return ctx.fail_code(4, "no_remote", ctx.t("no_remote"))
            }
            Err(code) => {
                if !ctx.opts.json {
                    eprintln!("{}", ctx.t("init_created_not_pushed"));
                }
                return code;
            }
        }
    }
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"init\",\"repo\":{},\"owner\":{},\"account\":{},\"visibility\":{},\"pushed\":{},\"blocked\":false,\"output\":{},\"root\":{},\"root_differs_from_cwd\":{}, {}}}",
            out::json_str(&out::clean(&full_name)),
            out::json_str(&out::clean(&owner)),
            out::json_str(&out::clean(&account)),
            out::json_str(if ctx.opts.public { "public" } else { "private" }),
            pushed,
            out::json_str(&out::clean(text.trim())),
            out::json_str(&out::clean(&root)),
            root_differs,
            ctx.allow_json()
        );
    } else {
        print!("{}", out::clean(&text));
        println!(
            "{} {} ({})",
            out::green(ctx.color, ctx.t("repo_created")),
            out::clean(&full_name),
            visibility_label
        );
        if pushed {
            println!("{}", out::green(ctx.color, ctx.t("pushed")));
        }
    }
    ExitCode::SUCCESS
}

fn cmd_pr_issue(ctx: &Ctx, kind: &str, args: &[String]) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    if let Err(code) = gh_available(ctx) {
        return code;
    }
    let action = args.first().map(|s| s.as_str()).unwrap_or("list");
    match action {
        "list" => {
            if ctx.opts.title.is_some() || ctx.opts.body.is_some() || ctx.opts.message.is_some() {
                return ctx.usage("--title/--body/-m with list");
            }
            if ctx.opts.json {
                let fields = "number,title,state,url";
                match run_gh(ctx, &[kind, "list", "--limit", "20", "--json", fields]) {
                    Ok(text) => {
                        println!(
                            "{{\"ok\":true,\"command\":{},\"blocked\":false,\"items\":{}}}",
                            out::json_str(kind),
                            out::clean(text.trim())
                        );
                        ExitCode::SUCCESS
                    }
                    Err(code) => code,
                }
            } else {
                match run_gh(ctx, &[kind, "list", "--limit", "20"]) {
                    Ok(text) => {
                        print!("{}", out::clean(&text));
                        ExitCode::SUCCESS
                    }
                    Err(code) => code,
                }
            }
        }
        "create" => {
            let title = ctx
                .opts
                .title
                .clone()
                .or_else(|| ctx.opts.message.clone())
                .or_else(|| {
                    if kind == "pr" {
                        git::out(&["log", "-1", "--pretty=%s"])
                            .ok()
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                    } else {
                        None
                    }
                });
            let Some(title) = title else {
                return ctx.fail_code(2, "need_title", ctx.t("need_title"));
            };
            let body = ctx.opts.body.clone().unwrap_or_default();
            if let Err(code) = ctx.scan_message("(title)", &title) {
                return code;
            }
            if let Err(code) = ctx.scan_message("(body)", &body) {
                return code;
            }
            match run_gh(ctx, &[kind, "create", "--title", &title, "--body", &body]) {
                Ok(text) => {
                    if ctx.opts.json {
                        println!(
                            "{{\"ok\":true,\"command\":{},\"url\":{},\"blocked\":false,{}}}",
                            out::json_str(kind),
                            out::json_str(&out::clean(text.trim())),
                            ctx.allow_json()
                        );
                    } else {
                        print!("{}", out::clean(&text));
                    }
                    ExitCode::SUCCESS
                }
                Err(code) => code,
            }
        }
        other => ctx.usage(&format!("{} {other}", ctx.t("unknown_command"))),
    }
}

fn cmd_setting(ctx: &Ctx, args: &[String]) -> ExitCode {
    match args.len() {
        0 => {}
        2 if args[0] == "lang" => {
            let Some(lang) = Lang::parse(&args[1]) else {
                return ctx.usage("lang: ja or en");
            };
            return match config::save_lang(lang) {
                Ok(path) => {
                    if ctx.opts.json {
                        println!(
                            "{{\"ok\":true,\"command\":\"setting\",\"lang\":{},\"path\":{}}}",
                            out::json_str(lang.code()),
                            out::json_str(&out::clean(&path.to_string_lossy()))
                        );
                    } else {
                        println!(
                            "{}: {} = {} ({})",
                            out::green(ctx.color, ctx.t("setting_saved")),
                            ctx.t("setting_lang"),
                            lang.code(),
                            out::clean(&path.to_string_lossy())
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => ctx.fail_code(1, "config_failed", &e),
            };
        }
        _ => return ctx.usage("setting [lang ja|en]"),
    }
    let path = config::config_path();
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"setting\",\"lang\":{},\"path\":{}}}",
            out::json_str(ctx.lang.code()),
            path.as_ref()
                .map(|p| out::json_str(&out::clean(&p.to_string_lossy())))
                .unwrap_or_else(|| "null".to_string())
        );
    } else {
        println!("{}: {}", ctx.t("setting_lang"), ctx.lang.code());
        println!(
            "{}: {}",
            ctx.t("setting_path"),
            path.as_ref()
                .map(|p| out::clean(&p.to_string_lossy()))
                .unwrap_or_else(|| "-".to_string())
        );
        println!("sgit setting lang ja|en");
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    // args_os: a non-UTF-8 argument is a usage error (exit 2),
    // never a panic from std::env::args.
    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let json_hint = raw_args.iter().any(|a| a == "--json");
    let mut args: Vec<String> = Vec::with_capacity(raw_args.len());
    for raw in raw_args {
        match raw.into_string() {
            Ok(v) => args.push(v),
            Err(_) => {
                if json_hint {
                    println!(
                        "{{\"ok\":false,\"command\":\"\",\"blocked\":false,\"error\":\"argument is not valid UTF-8\",\"error_code\":\"usage\",\"exit_code\":2}}"
                    );
                } else {
                    eprintln!("error: argument is not valid UTF-8");
                }
                return ExitCode::from(2);
            }
        }
    }
    let lang_hint = args
        .windows(2)
        .find(|w| w[0] == "--lang")
        .and_then(|w| Lang::parse(&w[1]));
    let (command, positional, opts) = match parse_args(&args) {
        Ok(v) => v,
        Err(e) => {
            if json_hint {
                println!(
                    "{{\"ok\":false,\"command\":\"\",\"blocked\":false,\"error\":{},\"error_code\":\"usage\",\"exit_code\":2}}",
                    out::json_str(&out::clean(&e))
                );
            } else {
                eprintln!("error: {}", out::clean(&e));
            }
            return ExitCode::from(2);
        }
    };
    let lang = opts.lang.or(lang_hint).unwrap_or_else(config::load_lang);
    let color = out::color_enabled(opts.json);
    let ctx = Ctx {
        lang,
        opts,
        color,
        command: command.clone(),
        allow_used: Cell::new(false),
        allow_bypassed: Cell::new(0),
    };

    if ctx.opts.version || command == "version" {
        if let Err(code) = validate(&ctx, &positional) {
            return code;
        }
        if ctx.opts.json {
            println!(
                "{{\"ok\":true,\"command\":\"version\",\"version\":{}}}",
                out::json_str(env!("CARGO_PKG_VERSION"))
            );
        } else {
            println!("sgit {}", env!("CARGO_PKG_VERSION"));
        }
        return ExitCode::SUCCESS;
    }
    if ctx.opts.help || command.is_empty() || command == "help" {
        if !command.is_empty() {
            if let Err(code) = validate(&ctx, &positional) {
                return code;
            }
        }
        if ctx.opts.json && command == "help" {
            println!(
                "{{\"ok\":true,\"command\":\"help\",\"help\":{}}}",
                out::json_str(&help(lang))
            );
        } else {
            print!("{}", help(lang));
        }
        return ExitCode::SUCCESS;
    }

    if let Err(code) = validate(&ctx, &positional) {
        return code;
    }

    match command.as_str() {
        "status" => cmd_status(&ctx),
        "add" => cmd_add(&ctx, &positional),
        "unstage" => cmd_unstage(&ctx, &positional),
        "commit" => cmd_commit(&ctx),
        "push" => cmd_push(&ctx),
        "pull" => cmd_pull(&ctx),
        "log" => cmd_log(&ctx),
        "diff" => cmd_diff(&ctx),
        "branch" => cmd_branch(&ctx, &positional),
        "go" => cmd_go(&ctx),
        "init" => cmd_init(&ctx, &positional),
        "pr" => cmd_pr_issue(&ctx, "pr", &positional),
        "issue" => cmd_pr_issue(&ctx, "issue", &positional),
        "setting" | "settings" | "config" => cmd_setting(&ctx, &positional),
        other => {
            if ctx.opts.json {
                ctx.fail_code(
                    2,
                    "unknown_command",
                    &format!("{}: {other}", ctx.t("unknown_command")),
                )
            } else {
                ctx.fail_code(
                    2,
                    "unknown_command",
                    &format!("{}: {other}\n{}", ctx.t("unknown_command"), help(lang)),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_answers() {
        assert!(parse_confirm_answer("\n", true));
        assert!(!parse_confirm_answer("\n", false));
        assert!(parse_confirm_answer("y\n", false));
        assert!(parse_confirm_answer("yes\n", false));
        assert!(!parse_confirm_answer("n\n", true));
        assert!(!parse_confirm_answer("no\n", true));
        assert!(!parse_confirm_answer("whatever\n", true));
    }

    #[test]
    fn public_and_private_together_is_usage_error() {
        let (command, positional, opts) =
            parse_args(&["init".into(), "--public".into(), "--private".into()]).unwrap();
        let ctx = Ctx {
            lang: Lang::En,
            opts,
            color: false,
            command,
            allow_used: Cell::new(false),
            allow_bypassed: Cell::new(0),
        };
        assert!(validate(&ctx, &positional).is_err());
    }
}
