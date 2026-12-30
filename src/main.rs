mod config;
mod extra;
mod git;
mod out;
mod scan;
mod text;
mod update;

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
    worktree: bool,
    history: bool,
    check: bool,
    delete: bool,
    push: bool,
    help: bool,
    version: bool,
    oneline: bool,
    graph: bool,
    untracked: bool,
    message: Option<String>,
    title: Option<String>,
    body: Option<String>,
    description: Option<String>,
    lang: Option<Lang>,
    message_file: Option<String>,
    ref_names: Vec<String>,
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
    /// Last suppressed count already reported on stderr, so a
    /// command that scans several times reports it once.
    suppressed_printed: Cell<usize>,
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
    /// fail_code with extra JSON fields (e.g. command suggestions).
    /// The plain-text output is the same as fail_code.
    fn fail_code_extra(&self, code: u8, error_code: &str, msg: &str, extra_json: &str) -> ExitCode {
        if self.opts.json {
            println!(
                "{{\"ok\":false,\"command\":{},\"blocked\":false,\"error\":{},\"error_code\":{},\"exit_code\":{},{extra_json}}}",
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
    fn print_suppressed(&self) {
        let n = scan::suppressed_count();
        if n > self.suppressed_printed.get() {
            self.suppressed_printed.set(n);
            eprintln!(
                "{}: {n}",
                out::yellow(self.color, self.t("sgitignore_suppressed"))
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
                "{{\"ok\":false,\"command\":{},\"blocked\":true,\"error\":{},\"error_code\":\"secret_blocked\",\"findings\":{},\"sgitignore_suppressed\":{},\"exit_code\":3{}}}",
                out::json_str(&self.command),
                out::json_str(self.t("secret_blocked")),
                self.findings_json(findings),
                scan::suppressed_count(),
                extra_json.map(|e| format!(",{e}")).unwrap_or_default()
            );
        } else {
            eprintln!("{}", out::red(self.color, self.t("secret_blocked")));
            self.print_findings(findings);
            self.print_suppressed();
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
            "\"allow_secrets\":{},\"secret_findings_bypassed\":{},\"sgitignore_suppressed\":{}",
            self.opts.allow_secrets,
            self.allow_bypassed.get(),
            scan::suppressed_count()
        )
    }
    fn scan_error(&self, e: &str) -> ExitCode {
        if e == git::TOO_LARGE {
            return self.blocked(&[Finding {
                file: "(diff)".to_string(),
                line: None,
                kind: "scan_too_large",
                is_path: false,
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
        // Message/name checks use the index snapshot's rules,
        // the same rules the staged check will use. Outside a
        // repository (init description/name) there are no rules.
        if git::root_is_set() {
            if let Err(e) = git::load_sgitignore_index() {
                return Err(self.scan_error(&e));
            }
        } else {
            scan::set_sgitignore(None);
        }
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
            "--worktree" => opts.worktree = true,
            "--history" => opts.history = true,
            "--check" => opts.check = true,
            "--push" => opts.push = true,
            "-d" | "--delete" => opts.delete = true,
            "--oneline" => opts.oneline = true,
            "--graph" => opts.graph = true,
            "-u" | "--include-untracked" => opts.untracked = true,
            "--help" | "-h" => opts.help = true,
            "--version" | "-V" => opts.version = true,
            "-m" | "--message" => opts.message = Some(value(&mut i)?),
            "--message-file" => opts.message_file = Some(value(&mut i)?),
            "--ref" => opts.ref_names.push(value(&mut i)?),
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
        "log" => (0, &["count", "oneline", "graph"]),
        "diff" => (0, &["staged"]),
        "branch" => (2, &["delete", "allow-secrets"]),
        "init" => (
            1,
            &["allow-secrets", "public", "private", "push", "description"],
        ),
        "pr" | "issue" => (1, &["allow-secrets", "title", "body", "message"]),
        "setting" | "settings" | "config" => (2, &[]),
        "scan" => (
            1,
            &[
                "allow-secrets",
                "staged",
                "worktree",
                "history",
                "message-file",
                "ref",
            ],
        ),
        "hook" | "hooks" => (1, &[]),
        "doctor" => (0, &[]),
        "setup" => (0, &[]),
        "completion" | "completions" => (1, &[]),
        "stash" => (2, &["message", "include-untracked", "allow-secrets"]),
        "update" => (1, &["check"]),
        "help" => (1, &[]),
        "version" | "" => (0, &[]),
        _ => return Ok(()),
    };
    let used: &[(&str, bool)] = &[
        ("allow-secrets", o.allow_secrets),
        ("public", o.public),
        ("private", o.private),
        ("dry-run", o.dry_run),
        ("staged", o.staged),
        ("worktree", o.worktree),
        ("history", o.history),
        ("check", o.check),
        ("delete", o.delete),
        ("push", o.push),
        ("message", o.message.is_some()),
        ("title", o.title.is_some()),
        ("body", o.body.is_some()),
        ("description", o.description.is_some()),
        ("count", o.count_set),
        ("oneline", o.oneline),
        ("graph", o.graph),
        ("include-untracked", o.untracked),
        ("message-file", o.message_file.is_some()),
        ("ref", !o.ref_names.is_empty()),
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

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev2: Vec<usize> = vec![0; b.len() + 1];
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            // Adjacent transposition ("statsu" -> "status") counts as one edit.
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                cur[j] = cur[j].min(prev2[j - 2] + 1);
            }
        }
        std::mem::swap(&mut prev2, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Close command names for a typo, nearest first, at most three.
fn suggest_commands(input: &str) -> Vec<&'static str> {
    let input = input.to_lowercase();
    let limit = if input.chars().count() <= 2 { 1 } else { 2 };
    let mut scored: Vec<(usize, &'static str)> = extra::COMMANDS
        .iter()
        .map(|cmd| (edit_distance(&input, cmd), *cmd))
        .filter(|(d, _)| *d <= limit)
        .collect();
    scored.sort();
    scored.truncate(3);
    scored.into_iter().map(|(_, cmd)| cmd).collect()
}

/// Short unknown-command error: the error, any suggestions, and a
/// pointer to `sgit help`. The full help text is only for
/// `sgit` / `sgit help` / `--help`.
fn unknown_command_message(lang: Lang, input: &str) -> String {
    let mut msg = format!("{}: {input}", text::tr(lang, "unknown_command"));
    let suggestions = suggest_commands(input);
    if !suggestions.is_empty() {
        msg.push_str(&format!(
            "\n  {}: {}",
            text::tr(lang, "did_you_mean"),
            suggestions.join(", ")
        ));
    }
    msg.push_str(&format!("\n{}", text::tr(lang, "see_help")));
    msg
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
  sgit log [-n 10] [--oneline|--graph] 履歴（コミットID付き）
  sgit stash [push|list|pop|apply|drop] 変更を一時退避
  sgit diff [--staged]    差分を見る
  sgit branch [name]      一覧、または切り替え（なければ作る）
  sgit branch switch|create|delete <name>
  sgit init [name]        GitHubにリポジトリ作成（非公開がデフォルト、--publicで公開、--pushでpushも。作成前に確認あり）
  sgit pr [list|create]   Pull Request
  sgit issue [list|create] Issue
  sgit scan [--staged|--worktree|--history|<範囲>] 秘密情報チェックだけ実行（既定はステージ済み）
  sgit hook install|uninstall|status  git直接利用にもチェックを入れる（pre-commit/commit-msg/pre-push）
  sgit doctor             環境・設定の診断
  sgit update [--check]   最新版へアップデート
  sgit setting [lang ja|en|color auto|always|never|auto-update on|off] 設定
  sgit setup              初回セットアップ（言語・色・自動アップデート）
  sgit completion bash|zsh|fish|powershell|cmd  シェル補完を出力
  sgit help <command>     コマンドごとの使い方

共通オプション:
  --yes            確認なしで実行（AI・スクリプト向け。これがないと確認が必要な操作は非対話環境でエラー）
  --json           JSONで出力（エラーには error_code が付きます）
  --allow-secrets  秘密情報チェックを上書き（本当に安全なときだけ）
  --dry-run        goの予行演習（何も変更しない）
  --lang ja|en     表示言語

秘密情報チェックは、ステージ済みの変更だけでなく、push待ちの全コミット（追加行・ファイル名・コミットメッセージ・作者情報）とブランチ名に対して行います。push先は全部ls-remoteで確認し、どれか食い違えば全履歴をチェックします。タグはpushしません。ランダムな高エントロピー文字列も検出します。分割・符号化された秘密は検出できません。誤検出は .sgitignore（path:<glob>、ステージ/コミット済みのものだけ有効）で除外でき、除外件数は表示されます。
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
  sgit log [-n 10] [--oneline|--graph] history with commit ids
  sgit stash [push|list|pop|apply|drop] shelve changes for later
  sgit diff [--staged]    show diff
  sgit branch [name]      list, or switch (creating it if needed)
  sgit branch switch|create|delete <name>
  sgit init [name]        create a GitHub repo (private by default, --public to publish, --push to also push; confirms first)
  sgit pr [list|create]   pull requests
  sgit issue [list|create] issues
  sgit scan [--staged|--worktree|--history|<range>] run only the secret check (staged by default)
  sgit hook install|uninstall|status  check plain git commit/push too (pre-commit/commit-msg/pre-push)
  sgit doctor             diagnose environment and settings
  sgit update [--check]   update to the latest release
  sgit setting [lang ja|en|color auto|always|never|auto-update on|off] settings
  sgit setup              first-run setup (language, color, auto update)
  sgit completion bash|zsh|fish|powershell|cmd  print shell completions
  sgit help <command>     usage for one command

Common options:
  --yes            run without confirmation (for AI agents and scripts; without it, operations that need confirmation fail in non-interactive shells)
  --json           JSON output (errors carry a stable error_code)
  --allow-secrets  override the secret check (only when really safe)
  --dry-run        rehearse `go` without changing anything
  --lang ja|en     display language

The secret check covers staged changes, every unpushed commit (added lines, file names, commit messages and author identity) and the branch name. Every push destination is verified with ls-remote; on any mismatch the whole history is scanned. Tags are never pushed. Random high-entropy strings are flagged too. Split or encoded secrets cannot be detected. False positives can be excluded via .sgitignore (path:<glob>; only the staged/committed copy applies); suppressions are counted and reported.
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
        git::load_sgitignore_index()?;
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
    let (ahead, behind) = match git::ahead_behind_for(&branch) {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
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
    if let Err(e) = git::load_sgitignore_index() {
        return ctx.scan_error(&e);
    }
    let tracked_secrets = scan::scan_file_names(&tracked, "tracked_secret");
    let conflicted = match git::unmerged_files() {
        Ok(v) => v,
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    let detached = branch.is_empty();
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"status\",\"branch\":{},\"detached\":{},\"ahead\":{},\"behind\":{},\"staged\":{},\"unstaged\":{},\"untracked\":{},\"conflicted\":{},\"tracked_secrets\":{},\"sgitignore_suppressed\":{}}}",
            out::json_str(&out::clean(&branch)),
            detached,
            ahead,
            behind,
            masked_json_list(&staged),
            masked_json_list(&unstaged),
            masked_json_list(&untracked),
            masked_json_list(&conflicted),
            masked_json_list(&tracked_secrets.iter().map(|f| f.file.clone()).collect::<Vec<_>>()),
            scan::suppressed_count(),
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
    ctx.print_suppressed();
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
            "{{\"ok\":true,\"command\":\"add\",\"staged\":{},\"blocked\":{},\"findings\":{},\"sgitignore_suppressed\":{}}}",
            masked_json_list(&staged),
            blocked,
            ctx.findings_json(&findings),
            scan::suppressed_count()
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
        ctx.print_suppressed();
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
                ctx.print_suppressed();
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
            ctx.print_suppressed();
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
                ctx.print_suppressed();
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
    // Graph output is presentation text; JSON still carries the
    // structured commit list below plus the masked graph.
    let graph_text = if ctx.opts.graph {
        match git::out(&[
            "log",
            &count,
            "--graph",
            "--decorate",
            "--pretty=format:%h %s",
        ]) {
            Ok(v) => Some(v),
            Err(e) => {
                return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")))
            }
        }
    } else {
        None
    };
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
            "{{\"ok\":true,\"command\":\"log\",\"oneline\":{},\"graph\":{},\"commits\":[{}]}}",
            ctx.opts.oneline,
            graph_text
                .as_ref()
                .map(|g| out::json_str(&out::clean(g)))
                .unwrap_or_else(|| "null".to_string()),
            items.join(",")
        );
        return ExitCode::SUCCESS;
    }
    if let Some(graph) = &graph_text {
        for line in graph.lines() {
            println!("{}", out::clean(line));
        }
        return ExitCode::SUCCESS;
    }
    for line in text.lines() {
        let mut p = line.splitn(4, '\t');
        let id = p.next().unwrap_or("");
        let date = p.next().unwrap_or("");
        let author = p.next().unwrap_or("");
        let subject = p.next().unwrap_or("");
        if ctx.opts.oneline {
            println!(
                "{} {}",
                out::yellow(ctx.color, id),
                out::clean(subject)
            );
        } else {
            println!(
                "{} {} {} {}",
                out::yellow(ctx.color, id),
                out::cyan(ctx.color, date),
                out::clean(author),
                out::clean(subject)
            );
        }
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
    if !ctx.opts.json {
        ctx.print_suppressed();
    }
    ExitCode::SUCCESS
}

fn cmd_branch(ctx: &Ctx, args: &[String]) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    // `branch delete` with no name is a usage error, never a
    // branch literally named "delete" (use branch create --
    // delete for that). Same for switch/create and bare -d.
    if args.len() == 1
        && matches!(args[0].as_str(), "switch" | "create" | "delete")
        && !ctx.opts.delete
    {
        return ctx.usage("branch switch|create|delete <name>");
    }
    if args.is_empty() && ctx.opts.delete {
        return ctx.usage("branch -d <name>");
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
                ctx.print_suppressed();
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
                ctx.print_suppressed();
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
        if let Err(e) = git::load_sgitignore_index() {
            return ctx.scan_error(&e);
        }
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
            ctx.print_suppressed();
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
                    "{{\"ok\":true,\"command\":\"go\",\"action\":\"none\",\"blocked\":false,\"error_code\":null,{}}}",
                    ctx.allow_json()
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
                    "{{\"ok\":true,\"command\":\"go\",\"action\":\"none\",\"blocked\":false,\"ahead\":0,\"behind\":{},\"error_code\":null,{}}}",
                    behind,
                    ctx.allow_json()
                );
            } else {
                println!("{}", out::green(ctx.color, ctx.t("no_changes")));
                if behind > 0 {
                    println!("{}", ctx.t("behind_hint"));
                }
                ctx.print_suppressed();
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
        ctx.print_suppressed();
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
                        ctx.print_suppressed();
                    }
                    ExitCode::SUCCESS
                }
                Err(code) => code,
            }
        }
        other => ctx.usage(&format!("{} {other}", ctx.t("unknown_command"))),
    }
}

fn cmd_setup(ctx: &Ctx) -> ExitCode {
    // --yes (and --json) never start the dialog, even on a TTY.
    let interactive = !ctx.opts.json
        && !ctx.opts.yes
        && std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal();
    if !interactive {
        if !ctx.opts.yes {
            return ctx.fail_code(2, "confirmation_required", ctx.t("setup_need_terminal"));
        }
        // Keep existing choices; only fill in what is missing.
        // Language: --lang wins, then existing, then English.
        let (existing_lang, existing_color, existing_auto) = config::existing_setup();
        let lang = ctx.opts.lang.or(existing_lang).unwrap_or(Lang::En);
        let color = existing_color.unwrap_or(config::ColorMode::Auto);
        let auto_update = existing_auto.unwrap_or(false);
        return match config::save_setup(lang, color, auto_update) {
            Ok(path) => {
                if ctx.opts.json {
                    println!(
                        "{{\"ok\":true,\"command\":\"setup\",\"lang\":{},\"color\":{},\"auto_update\":{},\"path\":{}}}",
                        out::json_str(lang.code()),
                        out::json_str(color.code()),
                        auto_update,
                        out::json_str(&out::clean(&path.to_string_lossy()))
                    );
                } else {
                    println!(
                        "{}: lang={} color={} auto_update={} ({})",
                        out::green(ctx.color, ctx.t("setup_done_msg")),
                        lang.code(),
                        color.code(),
                        if auto_update { "on" } else { "off" },
                        out::clean(&path.to_string_lossy())
                    );
                }
                ExitCode::SUCCESS
            }
            Err(e) => ctx.fail_code(1, "config_failed", &e),
        };
    }
    match extra::run_setup_dialog_lang(ctx.opts.lang) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => ctx.fail_code(1, "config_failed", &e),
    }
}

fn cmd_completion(ctx: &Ctx, args: &[String]) -> ExitCode {
    let Some(shell) = args.first() else {
        return ctx.usage("completion bash|zsh|fish|powershell|cmd");
    };
    let Some(script) = extra::completion_script(&shell.to_ascii_lowercase()) else {
        return ctx.usage("completion bash|zsh|fish|powershell|cmd");
    };
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"completion\",\"shell\":{},\"script\":{}}}",
            out::json_str(&shell.to_ascii_lowercase()),
            out::json_str(&script)
        );
    } else {
        print!("{script}");
        if !script.ends_with('\n') {
            println!();
        }
    }
    ExitCode::SUCCESS
}

fn valid_stash_ref(r: &str) -> bool {
    // stash@{<digits>} only: never an option, never another ref.
    let Some(inner) = r.strip_prefix("stash@{").and_then(|s| s.strip_suffix('}')) else {
        return false;
    };
    !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit())
}

fn cmd_stash(ctx: &Ctx, args: &[String]) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    let action = args.first().map(|s| s.as_str()).unwrap_or("list");
    let target = args.get(1).map(|s| s.as_str());
    let git_fail = |ctx: &Ctx, e: String| {
        ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")))
    };
    match action {
        "list" => {
            if target.is_some() {
                return ctx.usage("stash list");
            }
            let text = match git::out(&["stash", "list", "--pretty=format:%gd%x09%gs"]) {
                Ok(v) => v,
                Err(e) => return git_fail(ctx, e),
            };
            let entries: Vec<(&str, &str)> = text
                .lines()
                .filter(|l| !l.is_empty())
                .map(|l| l.split_once('\t').unwrap_or((l, "")))
                .collect();
            if ctx.opts.json {
                let items: Vec<String> = entries
                    .iter()
                    .map(|(r, subject)| {
                        format!(
                            "{{\"ref\":{},\"subject\":{}}}",
                            out::json_str(r),
                            out::json_str(&out::clean(subject))
                        )
                    })
                    .collect();
                println!(
                    "{{\"ok\":true,\"command\":\"stash\",\"action\":\"list\",\"stashes\":[{}]}}",
                    items.join(",")
                );
            } else if entries.is_empty() {
                println!("{}", ctx.t("stash_empty"));
            } else {
                for (r, subject) in entries {
                    println!("{} {}", out::yellow(ctx.color, r), out::clean(subject));
                }
            }
            ExitCode::SUCCESS
        }
        "push" => {
            if target.is_some() {
                return ctx.usage("stash push [-m msg] [-u]");
            }
            if let Some(msg) = &ctx.opts.message {
                if let Err(code) = ctx.scan_message("(stash message)", msg) {
                    return code;
                }
            }
            let mut git_args: Vec<&str> = vec!["stash", "push"];
            if ctx.opts.untracked {
                git_args.push("--include-untracked");
            }
            if let Some(msg) = &ctx.opts.message {
                git_args.push("-m");
                git_args.push(msg);
            }
            match git::run(&git_args) {
                Ok(output) if output.status.success() => {
                    let text = String::from_utf8_lossy(&output.stdout).to_string();
                    if text.contains("No local changes") {
                        return ctx.fail_code(1, "nothing_to_stash", ctx.t("stash_nothing"));
                    }
                    if ctx.opts.json {
                        println!(
                            "{{\"ok\":true,\"command\":\"stash\",\"action\":\"push\",\"output\":{},\"sgitignore_suppressed\":{}}}",
                            out::json_str(&out::clean(text.trim())),
                            scan::suppressed_count()
                        );
                    } else {
                        print!("{}", out::clean(&text));
                        println!("{}", out::green(ctx.color, ctx.t("stash_saved")));
                        ctx.print_suppressed();
                    }
                    ExitCode::SUCCESS
                }
                Ok(output) => git_fail(
                    ctx,
                    out::clean_error(String::from_utf8_lossy(&output.stderr).trim()),
                ),
                Err(e) => git_fail(ctx, e),
            }
        }
        "pop" | "apply" | "show" => {
            if let Some(r) = target {
                if !valid_stash_ref(r) {
                    return ctx.usage("stash pop|apply|show [stash@{n}]");
                }
            }
            let mut git_args: Vec<&str> = vec!["stash", action];
            if action == "show" {
                git_args.push("-p");
            }
            if let Some(r) = target {
                git_args.push(r);
            }
            match git::run(&git_args) {
                Ok(output) if output.status.success() => {
                    let text = String::from_utf8_lossy(&output.stdout).to_string();
                    if ctx.opts.json {
                        println!(
                            "{{\"ok\":true,\"command\":\"stash\",\"action\":{},\"output\":{}}}",
                            out::json_str(action),
                            out::json_str(&out::clean(text.trim()))
                        );
                    } else {
                        // show is a diff of your own changes; still
                        // mask secret shapes like JSON diff does.
                        print!("{}", out::clean(&text));
                        if action != "show" {
                            println!(
                                "{}",
                                out::green(
                                    ctx.color,
                                    ctx.t(if action == "pop" {
                                        "stash_popped"
                                    } else {
                                        "stash_applied"
                                    })
                                )
                            );
                        }
                    }
                    ExitCode::SUCCESS
                }
                Ok(output) => {
                    let detail = format!(
                        "{}{}",
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    );
                    git_fail(ctx, out::clean_error(detail.trim()))
                }
                Err(e) => git_fail(ctx, e),
            }
        }
        "drop" => {
            let r = target.unwrap_or("stash@{0}");
            if !valid_stash_ref(r) {
                return ctx.usage("stash drop [stash@{n}]");
            }
            match ctx.confirm_default(
                &format!("{} {r} ", ctx.t("stash_drop_confirm")),
                false,
            ) {
                Ok(true) => {}
                Ok(false) => return ctx.cancelled(false),
                Err(code) => return code,
            }
            match git::out(&["stash", "drop", r]) {
                Ok(text) => {
                    if ctx.opts.json {
                        println!(
                            "{{\"ok\":true,\"command\":\"stash\",\"action\":\"drop\",\"ref\":{},\"output\":{}}}",
                            out::json_str(r),
                            out::json_str(&out::clean(text.trim()))
                        );
                    } else {
                        println!(
                            "{} {}",
                            out::green(ctx.color, ctx.t("stash_dropped")),
                            r
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => git_fail(ctx, e),
            }
        }
        _ => ctx.usage("stash [push|list|pop|apply|drop|show]"),
    }
}

fn cmd_setting(ctx: &Ctx, args: &[String]) -> ExitCode {
    match args.len() {
        0 => {}
        2 if args[0] == "auto-update" || args[0] == "auto_update" => {
            let on = match args[1].as_str() {
                "on" | "true" | "yes" | "1" => true,
                "off" | "false" | "no" | "0" => false,
                _ => return ctx.usage("auto-update: on or off"),
            };
            return match config::save_auto_update(on) {
                Ok(path) => {
                    if ctx.opts.json {
                        println!(
                            "{{\"ok\":true,\"command\":\"setting\",\"auto_update\":{},\"path\":{}}}",
                            on,
                            out::json_str(&out::clean(&path.to_string_lossy()))
                        );
                    } else {
                        println!(
                            "{}: {} = {} ({})",
                            out::green(ctx.color, ctx.t("setting_saved")),
                            ctx.t("setting_auto_update"),
                            ctx.t(if on { "on" } else { "off" }),
                            out::clean(&path.to_string_lossy())
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => ctx.fail_code(1, "config_failed", &e),
            };
        }
        2 if args[0] == "color" => {
            let Some(mode) = config::ColorMode::parse(&args[1]) else {
                return ctx.usage("color: auto, always or never");
            };
            return match config::save_color(mode) {
                Ok(path) => {
                    if ctx.opts.json {
                        println!(
                            "{{\"ok\":true,\"command\":\"setting\",\"color\":{},\"path\":{}}}",
                            out::json_str(mode.code()),
                            out::json_str(&out::clean(&path.to_string_lossy()))
                        );
                    } else {
                        println!(
                            "{}: {} = {} ({})",
                            out::green(ctx.color, ctx.t("setting_saved")),
                            ctx.t("setting_color"),
                            mode.code(),
                            out::clean(&path.to_string_lossy())
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => ctx.fail_code(1, "config_failed", &e),
            };
        }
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
        _ => return ctx.usage("setting [lang ja|en|color auto|always|never|auto-update on|off]"),
    }
    let path = config::config_path();
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"setting\",\"lang\":{},\"color\":{},\"auto_update\":{},\"path\":{}}}",
            out::json_str(ctx.lang.code()),
            out::json_str(config::load_color().code()),
            config::load_auto_update(),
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
        println!("{}: {}", ctx.t("setting_color"), config::load_color().code());
        println!(
            "{}: {}",
            ctx.t("setting_auto_update"),
            ctx.t(if config::load_auto_update() { "on" } else { "off" })
        );
        println!("sgit setting lang ja|en / sgit setting color auto|always|never / sgit setting auto-update on|off");
    }
    ExitCode::SUCCESS
}

fn scan_report(ctx: &Ctx, mode: &str, findings: Vec<Finding>) -> ExitCode {
    let findings = scan::dedupe(findings);
    if !findings.is_empty() && ctx.opts.allow_secrets {
        ctx.warn_allow(&findings);
    }
    let blocked = !findings.is_empty() && !ctx.opts.allow_secrets;
    if ctx.opts.json {
        println!(
            "{{\"ok\":{},\"command\":\"scan\",\"mode\":{},\"blocked\":{},\"error_code\":{},\"findings\":{},\"exit_code\":{}, {}}}",
            !blocked,
            out::json_str(mode),
            blocked,
            if blocked { "\"secret_blocked\"" } else { "null" },
            ctx.findings_json(&findings),
            if blocked { 3 } else { 0 },
            ctx.allow_json()
        );
    } else if findings.is_empty() {
        println!("{}", out::green(ctx.color, ctx.t("scan_clean")));
        ctx.print_suppressed();
    } else {
        eprintln!("{}", out::red(ctx.color, ctx.t("secret_blocked")));
        ctx.print_findings(&findings);
        ctx.print_suppressed();
        for hint in ctx.blocked_hints(&findings) {
            eprintln!("{hint}");
        }
    }
    if blocked {
        ExitCode::from(3)
    } else {
        ExitCode::SUCCESS
    }
}

fn cmd_scan(ctx: &Ctx, args: &[String]) -> ExitCode {
    let root = match ctx.require_repo() {
        Ok(r) => r,
        Err(code) => return code,
    };
    let modes = ctx.opts.staged as u8
        + ctx.opts.worktree as u8
        + ctx.opts.history as u8
        + ctx.opts.message_file.is_some() as u8;
    if modes > 1 || (modes == 1 && !args.is_empty()) {
        return ctx.usage(
            "scan [--staged|--worktree|--history|--message-file <file>|<rev-range>] [--ref <ref>]...",
        );
    }
    if !ctx.opts.ref_names.is_empty() && args.is_empty() {
        return ctx.usage("scan <rev-range> --ref <ref>...");
    }
    // commit-msg hook mode: scan the raw message file plus the
    // author/committer identity that will be published. The
    // hook cannot know git's cleanup mode: `git commit -m
    // '# secret'` keeps the '#' line in the commit, so
    // stripping comment lines / the scissors cut here would
    // let exactly that through. Fail closed on the raw text.
    if let Some(path) = &ctx.opts.message_file {
        if let Err(e) = git::load_sgitignore_index() {
            return ctx.scan_error(&e);
        }
        let raw = match std::fs::read(path) {
            Ok(v) if v.len() <= 1_000_000 => String::from_utf8_lossy(&v).to_string(),
            Ok(_) => {
                return ctx.blocked(&[Finding {
                    file: "(commit message)".to_string(),
                    line: None,
                    kind: "scan_too_large",
                    is_path: false,
                }])
            }
            Err(e) => {
                return ctx.fail_code(
                    1,
                    "scan_failed",
                    &format!("{}: {e}", ctx.t("scan_failed")),
                )
            }
        };
        let mut findings = scan::scan_text(&raw, "(commit message)");
        let mut identity: Vec<String> = Vec::new();
        for name in [
            "GIT_AUTHOR_NAME",
            "GIT_AUTHOR_EMAIL",
            "GIT_COMMITTER_NAME",
            "GIT_COMMITTER_EMAIL",
        ] {
            if let Ok(v) = std::env::var(name) {
                if !v.trim().is_empty() {
                    identity.push(v);
                }
            }
        }
        if identity.is_empty() {
            for key in ["user.name", "user.email"] {
                if let Ok(Some(v)) = git::config_get(key) {
                    identity.push(v);
                }
            }
        }
        findings.extend(scan::scan_text(&identity.join("\n"), "(author)"));
        return scan_report(ctx, "message", findings);
    }
    if let Some(spec) = args.first() {
        return match git::scan_range(spec) {
            Ok(mut findings) => {
                // pre-push hook: the ref names themselves are
                // published too (branch/tag names), scan them
                // like sgit push. Both the local ref and the
                // remote ref matter: `git push origin
                // main:refs/heads/<secret>` publishes the
                // remote name even though the local one is clean.
                for ref_name in &ctx.opts.ref_names {
                    let short = ref_name
                        .strip_prefix("refs/heads/")
                        .map(|n| (n, "(branch name)"))
                        .or_else(|| {
                            ref_name
                                .strip_prefix("refs/tags/")
                                .map(|n| (n, "(tag name)"))
                        })
                        .unwrap_or((ref_name.as_str(), "(ref name)"));
                    findings.extend(scan::scan_text(short.0, short.1));
                }
                scan_report(ctx, "range", findings)
            }
            Err(e) => ctx.scan_error(&e),
        };
    }
    if ctx.opts.history {
        return match git::scan_history() {
            Ok(findings) => scan_report(ctx, "history", findings),
            Err(e) => ctx.scan_error(&e),
        };
    }
    if ctx.opts.worktree {
        if let Err(e) = git::load_sgitignore_index() {
            return ctx.scan_error(&e);
        }
        let entries = match git::status_entries() {
            Ok(v) => v,
            Err(e) => {
                return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed")))
            }
        };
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
        return scan_report(ctx, "worktree", findings);
    }
    match staged_findings(ctx) {
        Ok(findings) => scan_report(ctx, "staged", findings),
        Err(code) => code,
    }
}

const HOOK_MARKER: &str = "# sgit-managed hook";
const HOOK_KINDS: [&str; 3] = ["pre-commit", "commit-msg", "pre-push"];

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn hook_script(kind: &str) -> String {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "sgit".to_string());
    // Git hooks run under sh even on Windows; forward slashes work
    // there, backslashes would be eaten as escapes.
    let exe = exe.replace('\\', "/");
    let run = if exe.contains('\n') {
        "sgit".to_string()
    } else {
        format!(
            "if command -v sgit >/dev/null 2>&1; then sgit \"$@\"; else {} \"$@\"; fi",
            shell_quote(&exe)
        )
    };
    let header = format!("#!/bin/sh\n{HOOK_MARKER}\n# sgit-hook-version: 3\n");
    match kind {
        "pre-commit" => format!("{header}{run}\n").replace("\"$@\"", "scan --staged"),
        "commit-msg" => {
            format!("{header}{run}\n").replace("\"$@\"", "scan --message-file \"$1\"")
        }
        _ => {
            // git feeds "<local-ref> <local-sha> <remote-ref>
            // <remote-sha>" lines on stdin. Scan exactly what
            // each ref update sends, plus the ref name itself.
            // Deletions (all-zero local sha) send nothing.
            format!(
                "{header}status=0\nwhile read -r local_ref local_sha remote_ref remote_sha; do\n  case \"$local_sha\" in *[!0]*|'') ;; *) continue ;; esac\n  if [ -z \"$remote_sha\" ] || ! printf '%s' \"$remote_sha\" | grep -q '[^0]'; then\n    range=\"$local_sha\"\n  else\n    range=\"$remote_sha..$local_sha\"\n  fi\n  {run} || status=1\ndone\nexit $status\n"
            )
            .replace(
                "\"$@\"",
                "scan \"$range\" --ref \"$local_ref\" --ref \"$remote_ref\"",
            )
        }
    }
}

/// True for exactly what shell_quote() produces: single-quoted,
/// with embedded quotes escaped as '\'' and nothing else.
fn is_shell_quoted(s: &str) -> bool {
    let Some(mut rest) = s
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    else {
        return false;
    };
    while let Some(at) = rest.find('\'') {
        if !rest[at..].starts_with("'\\''") {
            return false;
        }
        rest = &rest[at + 4..];
    }
    true
}

/// True for a generated run line invoking sgit with exactly
/// `args`: either the plain form, or the PATH-with-fallback
/// form carrying a shell-quoted exe path.
fn is_hook_run_line(line: &str, args: &str) -> bool {
    if line == format!("sgit {args}") {
        return true;
    }
    let Some(rest) = line.strip_prefix(&format!(
        "if command -v sgit >/dev/null 2>&1; then sgit {args}; else "
    )) else {
        return false;
    };
    match rest.strip_suffix(&format!(" {args}; fi")) {
        Some(quoted) => is_shell_quoted(quoted),
        None => false,
    }
}

/// A hook is sgit's only when the whole file is exactly a
/// known generated template: shebang + marker + a known
/// version line (2 or 3; absent = legacy) + the exact body
/// that version generated. A foreign hook that merely
/// mentions the marker, or copies the header and adds its
/// own lines, is foreign and is never overwritten/deleted.
fn is_sgit_hook(body: &str) -> bool {
    let lines: Vec<&str> = body.lines().collect();
    if lines.len() < 3 || lines[0] != "#!/bin/sh" || lines[1] != HOOK_MARKER {
        return false;
    }
    let (version, body_lines) = match lines[2] {
        "# sgit-hook-version: 2" => (2, &lines[3..]),
        "# sgit-hook-version: 3" => (3, &lines[3..]),
        _ => (0, &lines[2..]),
    };
    // pre-commit / commit-msg: a single run line.
    if body_lines.len() == 1 {
        return is_hook_run_line(body_lines[0], "scan --staged")
            || is_hook_run_line(body_lines[0], "scan --message-file \"$1\"");
    }
    // pre-push: the exact generated loop. Version 3 also
    // scans the remote ref name; version 2 / legacy scanned
    // only the local ref (or, oldest, no ref at all).
    const PRE_PUSH_FIXED: [&str; 8] = [
        "status=0",
        "while read -r local_ref local_sha remote_ref remote_sha; do",
        "  case \"$local_sha\" in *[!0]*|'') ;; *) continue ;; esac",
        "  if [ -z \"$remote_sha\" ] || ! printf '%s' \"$remote_sha\" | grep -q '[^0]'; then",
        "    range=\"$local_sha\"",
        "  else",
        "    range=\"$remote_sha..$local_sha\"",
        "  fi",
    ];
    if body_lines.len() != 11
        || body_lines[..8] != PRE_PUSH_FIXED
        || body_lines[9] != "done"
        || body_lines[10] != "exit $status"
    {
        return false;
    }
    let Some(run) = body_lines[8]
        .strip_prefix("  ")
        .and_then(|l| l.strip_suffix(" || status=1"))
    else {
        return false;
    };
    if version == 3 {
        is_hook_run_line(
            run,
            "scan \"$range\" --ref \"$local_ref\" --ref \"$remote_ref\"",
        )
    } else {
        is_hook_run_line(run, "scan \"$range\" --ref \"$local_ref\"")
            || is_hook_run_line(run, "scan \"$range\"")
    }
}

fn hook_state(path: &std::path::Path) -> &'static str {
    // lstat first: symlinks, directories and special files are
    // foreign and are never read (a FIFO would block) or
    // removed. Any read failure other than "missing" is also
    // foreign, so install/uninstall can never clobber it.
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return "none",
        Err(_) => return "foreign",
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return "foreign";
    }
    match std::fs::read(path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(body) if is_sgit_hook(&body) => "sgit",
            _ => "foreign",
        },
        Err(_) => "foreign",
    }
}

fn cmd_hook(ctx: &Ctx, args: &[String]) -> ExitCode {
    let root = match ctx.require_repo() {
        Ok(r) => r,
        Err(code) => return code,
    };
    let action = args.first().map(|s| s.as_str()).unwrap_or("status");
    if !matches!(action, "install" | "uninstall" | "status") {
        return ctx.usage("hook install|uninstall|status");
    }
    let dir = match git::hooks_dir() {
        Ok(d) => {
            let path = std::path::Path::new(&d);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                std::path::Path::new(&root).join(path)
            }
        }
        Err(e) => return ctx.fail_code(1, "git_failed", &format!("{}: {e}", ctx.t("git_failed"))),
    };
    if action == "install" && dir.exists() && !dir.is_dir() {
        return ctx.fail_code(
            1,
            "hook_failed",
            &format!(
                "hooks path is not a directory: {} (core.hooksPath?)",
                out::clean(&dir.to_string_lossy())
            ),
        );
    }
    let mut done: Vec<String> = Vec::new();
    let mut foreign: Vec<String> = Vec::new();
    for kind in HOOK_KINDS {
        let path = dir.join(kind);
        let state = hook_state(&path);
        match action {
            "install" => {
                if state == "foreign" {
                    foreign.push(kind.to_string());
                    continue;
                }
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    return ctx.fail_code(1, "hook_failed", &e.to_string());
                }
                // Re-check right before writing: never write
                // through a symlink that appeared meanwhile.
                if hook_state(&path) == "foreign" {
                    foreign.push(kind.to_string());
                    continue;
                }
                if let Err(e) = std::fs::write(&path, hook_script(kind)) {
                    return ctx.fail_code(1, "hook_failed", &e.to_string());
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(
                        &path,
                        std::fs::Permissions::from_mode(0o755),
                    );
                }
                done.push(kind.to_string());
            }
            "uninstall" => {
                if state == "sgit" {
                    match std::fs::remove_file(&path) {
                        Ok(()) => done.push(kind.to_string()),
                        Err(e) => return ctx.fail_code(1, "hook_failed", &e.to_string()),
                    }
                } else if state == "foreign" {
                    foreign.push(kind.to_string());
                }
            }
            _ => {}
        }
    }
    // Report the state after the operation, not before it.
    let states: Vec<String> = HOOK_KINDS
        .iter()
        .map(|kind| format!("\"{kind}\":\"{}\"", hook_state(&dir.join(kind))))
        .collect();
    let ok = foreign.is_empty();
    if ctx.opts.json {
        println!(
            "{{\"ok\":{},\"command\":\"hook\",\"action\":{},\"hooks\":{{{}}},\"done\":{},\"foreign\":{},\"dir\":{}}}",
            ok,
            out::json_str(action),
            states.join(","),
            masked_json_list(&done),
            masked_json_list(&foreign),
            out::json_str(&out::clean(&dir.to_string_lossy()))
        );
    } else {
        match action {
            "install" if !done.is_empty() => {
                println!("{}: {}", out::green(ctx.color, ctx.t("hook_installed")), done.join(", "));
                println!("{}", ctx.t("hook_note"));
            }
            "uninstall" if !done.is_empty() => {
                println!("{}: {}", out::green(ctx.color, ctx.t("hook_removed")), done.join(", "));
            }
            "uninstall" => println!("{}", ctx.t("hook_none")),
            _ => {
                for kind in HOOK_KINDS {
                    println!("{kind}: {}", hook_state(&dir.join(kind)));
                }
            }
        }
        for kind in &foreign {
            eprintln!("{}: {kind}", out::yellow(ctx.color, ctx.t("hook_foreign")));
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// Working-tree .sgitignore as doctor sees it. The file is
/// untrusted (a cloned repo can ship a symlink to /dev/zero),
/// so it is only read when lstat says regular file within
/// the size cap, and even then the read itself is capped.
enum WorktreeSgitignore {
    Absent,
    Present(String),
    /// Exists but must not be read: symlink, special file,
    /// oversized, non-UTF-8 or unreadable.
    Unreadable,
}

fn read_worktree_sgitignore(path: &std::path::Path) -> WorktreeSgitignore {
    use std::io::Read as _;
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return WorktreeSgitignore::Absent
        }
        Err(_) => return WorktreeSgitignore::Unreadable,
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 65_536 {
        return WorktreeSgitignore::Unreadable;
    }
    let mut bytes = Vec::new();
    match std::fs::File::open(path)
        .and_then(|f| f.take(65_537).read_to_end(&mut bytes))
    {
        Ok(_) if bytes.len() <= 65_536 => match String::from_utf8(bytes) {
            Ok(content) => WorktreeSgitignore::Present(content),
            Err(_) => WorktreeSgitignore::Unreadable,
        },
        _ => WorktreeSgitignore::Unreadable,
    }
}

struct Check {
    name: &'static str,
    status: &'static str,
    detail: String,
}

fn cmd_doctor(ctx: &Ctx) -> ExitCode {
    let mut checks: Vec<Check> = Vec::new();
    let mut add = |name, status, detail: String| checks.push(Check { name, status, detail });
    add("version", "ok", format!("sgit {}", env!("CARGO_PKG_VERSION")));
    match Command::new("git").arg("--version").output() {
        Ok(o) if o.status.success() => add(
            "git",
            "ok",
            String::from_utf8_lossy(&o.stdout).trim().to_string(),
        ),
        _ => add("git", "error", "git not found".to_string()),
    }
    match gh_command(&["--version"]).output() {
        Ok(o) if o.status.success() => {
            let authed = gh_command(&["auth", "status"])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            add(
                "gh",
                if authed { "ok" } else { "warn" },
                if authed {
                    "logged in".to_string()
                } else {
                    "not logged in (gh auth login)".to_string()
                },
            );
        }
        _ => add("gh", "warn", "gh not found (init/pr/issue need it)".to_string()),
    }
    match git::repo_root() {
        Ok(Some(root)) => {
            git::set_root(&root);
            add("repo", "ok", out::clean(&root));
            match git::branch() {
                Ok(b) if b.is_empty() => {
                    add("branch", "warn", "detached HEAD".to_string())
                }
                Ok(b) => add("branch", "ok", out::clean(&b)),
                Err(e) => add("branch", "error", e),
            }
            match git::push_urls() {
                Ok(urls) if urls.is_empty() => {
                    add("origin", "warn", "no origin remote".to_string())
                }
                Ok(urls) => add(
                    "origin",
                    "ok",
                    urls.iter()
                        .map(|u| out::clean(u))
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
                Err(e) => add("origin", "error", e),
            }
            if let Ok(Some(v)) = git::config_get("push.followTags") {
                if v == "true" {
                    add(
                        "push.followTags",
                        "warn",
                        "true (sgit push still never sends tags)".to_string(),
                    );
                }
            }
            if let Ok(dir) = git::hooks_dir() {
                let path = std::path::Path::new(&dir);
                let dir = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    std::path::Path::new(&root).join(path)
                };
                for kind in HOOK_KINDS {
                    let state = hook_state(&dir.join(kind));
                    add(
                        match kind {
                            "pre-commit" => "hook pre-commit",
                            "commit-msg" => "hook commit-msg",
                            _ => "hook pre-push",
                        },
                        match state {
                            "sgit" => "ok",
                            "foreign" => "warn",
                            _ => "warn",
                        },
                        match state {
                            "sgit" => "sgit".to_string(),
                            "foreign" => "not installed by sgit".to_string(),
                            _ => "not installed (sgit hook install)".to_string(),
                        },
                    );
                }
            }
            {
                // Rules come from the index snapshot. A
                // working-tree .sgitignore that is not staged
                // does nothing; say so instead of staying silent.
                let worktree_path = std::path::Path::new(&root).join(".sgitignore");
                let worktree = read_worktree_sgitignore(&worktree_path);
                match git::load_sgitignore_index() {
                    Ok(state) if !state.present => match worktree {
                        WorktreeSgitignore::Present(_) => add(
                            ".sgitignore",
                            "warn",
                            "present in working tree but not staged/tracked: ignored (stage it to apply)".to_string(),
                        ),
                        WorktreeSgitignore::Unreadable => add(
                            ".sgitignore",
                            "warn",
                            "working-tree .sgitignore is a symlink/special/oversized file: not read, no rules applied".to_string(),
                        ),
                        WorktreeSgitignore::Absent => {
                            add(".sgitignore", "ok", "none".to_string())
                        }
                    },
                    Ok(state) => {
                        let differs = match (&worktree, &state.content) {
                            (WorktreeSgitignore::Present(w), Some(c)) => w != c,
                            (WorktreeSgitignore::Absent, Some(_)) => true,
                            (WorktreeSgitignore::Unreadable, _) => true,
                            _ => false,
                        };
                        if state.invalid > 0 {
                            add(
                                ".sgitignore",
                                "warn",
                                format!(
                                    "{} rules, {} invalid lines (ignored, fail closed){}",
                                    state.rules,
                                    state.invalid,
                                    if differs { "; unstaged changes not applied" } else { "" }
                                ),
                            );
                        } else if differs {
                            add(
                                ".sgitignore",
                                "warn",
                                format!(
                                    "{} rules (index); unstaged changes not applied",
                                    state.rules
                                ),
                            );
                        } else {
                            add(
                                ".sgitignore",
                                "ok",
                                format!("{} rules (index)", state.rules),
                            );
                        }
                    }
                    Err(e) => add(".sgitignore", "error", e),
                }
            }
        }
        Ok(None) => add("repo", "warn", "not a git repository".to_string()),
        Err(e) => add("repo", "error", e),
    }
    let config_path = config::config_path();
    add(
        "config",
        if config_path.is_some() { "ok" } else { "warn" },
        format!(
            "lang={}, color={}, auto_update={}, path={}",
            ctx.lang.code(),
            config::load_color().code(),
            config::load_auto_update(),
            config_path
                .map(|p| out::clean(&p.to_string_lossy()))
                .unwrap_or_else(|| "-".to_string())
        ),
    );
    let problems = checks.iter().filter(|c| c.status != "ok").count();
    let errors = checks.iter().filter(|c| c.status == "error").count();
    if ctx.opts.json {
        let items: Vec<String> = checks
            .iter()
            .map(|c| {
                format!(
                    "{{\"name\":{},\"status\":{},\"detail\":{}}}",
                    out::json_str(c.name),
                    out::json_str(c.status),
                    out::json_str(&out::clean(&c.detail))
                )
            })
            .collect();
        println!(
            "{{\"ok\":{},\"command\":\"doctor\",\"problems\":{},\"checks\":[{}]}}",
            errors == 0,
            problems,
            items.join(",")
        );
    } else {
        for c in &checks {
            let mark = match c.status {
                "ok" => out::green(ctx.color, "ok  "),
                "warn" => out::yellow(ctx.color, "warn"),
                _ => out::red(ctx.color, "err "),
            };
            println!("[{mark}] {}: {}", c.name, out::clean(&c.detail));
        }
        println!(
            "{}",
            if problems == 0 {
                out::green(ctx.color, ctx.t("doctor_ok"))
            } else {
                out::yellow(ctx.color, ctx.t("doctor_problems"))
            }
        );
    }
    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn cmd_update(ctx: &Ctx, args: &[String]) -> ExitCode {
    if ctx.opts.check && !args.is_empty() {
        return ctx.usage("update --check (no version) or update [version]");
    }
    if ctx.opts.check {
        return match update::latest_tag() {
            Ok(tag) => {
                let available = update::parse_version(&tag)
                    .map(|v| v.newer_than(&update::current()))
                    .unwrap_or(false);
                if ctx.opts.json {
                    println!(
                        "{{\"ok\":true,\"command\":\"update\",\"check\":true,\"current\":{},\"latest\":{},\"update_available\":{}}}",
                        out::json_str(env!("CARGO_PKG_VERSION")),
                        out::json_str(&out::clean(&tag)),
                        available
                    );
                } else if available {
                    println!("{}: {} (sgit update)", ctx.t("update_available"), out::clean(&tag));
                } else {
                    println!("{}: {}", ctx.t("update_current"), env!("CARGO_PKG_VERSION"));
                }
                ExitCode::SUCCESS
            }
            Err(e) => ctx.fail_code(1, "update_failed", &format!("{}: {e}", ctx.t("update_failed"))),
        };
    }
    match update::run(args.first().map(|s| s.as_str())) {
        Ok(update::Outcome::UpToDate { latest }) => {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"update\",\"updated\":false,\"current\":{},\"latest\":{}}}",
                    out::json_str(env!("CARGO_PKG_VERSION")),
                    out::json_str(&out::clean(&latest))
                );
            } else {
                println!("{}: {}", ctx.t("update_current"), env!("CARGO_PKG_VERSION"));
            }
            ExitCode::SUCCESS
        }
        Ok(update::Outcome::Updated { from, to }) => {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"update\",\"updated\":true,\"from\":{},\"to\":{}}}",
                    out::json_str(&out::clean(&from)),
                    out::json_str(&out::clean(&to))
                );
            } else {
                println!(
                    "{}: {} -> {}",
                    out::green(ctx.color, ctx.t("update_done")),
                    out::clean(&from),
                    out::clean(&to)
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => ctx.fail_code(1, "update_failed", &format!("{}: {e}", ctx.t("update_failed"))),
    }
}

/// With auto_update on, at most once a day a detached `sgit update`
/// runs in the background. The foreground command never waits on
fn maybe_auto_update(command: &str) {
    if matches!(command, "update" | "help" | "version" | "" | "setup" | "completion" | "completions")
        || std::env::var_os("SGIT_AUTO_UPDATE_CHILD").is_some()
        || !config::load_auto_update()
    {
        return;
    }
    let Some(state) = config::state_path("last-update-check") else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let last: u64 = std::fs::read_to_string(&state)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    if now.saturating_sub(last) < 24 * 60 * 60 {
        return;
    }
    if let Some(dir) = state.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&state, now.to_string()).is_err() {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe)
            .arg("update")
            .env("SGIT_AUTO_UPDATE_CHILD", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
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
    let mut ctx = Ctx {
        lang,
        opts,
        color,
        command: command.clone(),
        allow_used: Cell::new(false),
        allow_bypassed: Cell::new(0),
        suppressed_printed: Cell::new(0),
    };
    scan::reset_suppressed();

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
        // `sgit help <command>` / `sgit <command> --help` topic help.
        let topic = if command == "help" {
            positional.first().map(|s| s.as_str())
        } else if ctx.opts.help && !command.is_empty() {
            Some(command.as_str())
        } else {
            None
        };
        if let Some(topic) = topic {
            return match extra::help_topic(lang, topic) {
                Some(text) => {
                    if ctx.opts.json {
                        println!(
                            "{{\"ok\":true,\"command\":\"help\",\"topic\":{},\"help\":{}}}",
                            out::json_str(topic),
                            out::json_str(&text)
                        );
                    } else {
                        print!("{text}");
                    }
                    ExitCode::SUCCESS
                }
                None => ctx.usage(&format!("help: unknown command {topic}")),
            };
        }
        if ctx.opts.json {
            // --json always means JSON, even for bare help.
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
    // First run: interactive setup (language/color/auto-update),
    // English first. Never for agents/scripts: --json, --yes and
    // non-terminal shells skip it, as do setup/completion/doctor/
    // update/setting themselves. SGIT_NO_SETUP=1 opts out.
    if !matches!(
        command.as_str(),
        "setup" | "completion" | "completions" | "doctor" | "update" | "setting"
            | "settings" | "config"
    ) && !ctx.opts.json
        && !ctx.opts.yes
        && std::env::var_os("SGIT_NO_SETUP").is_none()
        && std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal()
        && !config::setup_done()
    {
        if let Ok((chosen_lang, chosen_color, _, _)) = extra::run_setup_dialog() {
            if ctx.opts.lang.is_none() {
                ctx.lang = chosen_lang;
            }
            ctx.color = chosen_color != config::ColorMode::Never
                && std::env::var_os("NO_COLOR").is_none();
        }
    }
    maybe_auto_update(&command);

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
        "scan" => cmd_scan(&ctx, &positional),
        "hook" | "hooks" => cmd_hook(&ctx, &positional),
        "doctor" => cmd_doctor(&ctx),
        "update" => cmd_update(&ctx, &positional),
        "setup" => cmd_setup(&ctx),
        "completion" | "completions" => cmd_completion(&ctx, &positional),
        "stash" => cmd_stash(&ctx, &positional),
        other => {
            let suggestions = suggest_commands(other);
            let suggestions_json = suggestions
                .iter()
                .map(|s| out::json_str(s))
                .collect::<Vec<_>>()
                .join(",");
            ctx.fail_code_extra(
                2,
                "unknown_command",
                &unknown_command_message(lang, other),
                &format!("\"suggestions\":[{suggestions_json}]"),
            )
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
    fn hook_signature_recognition() {
        // Every hook this build generates is recognized.
        for kind in HOOK_KINDS {
            assert!(is_sgit_hook(&hook_script(kind)), "{kind}");
        }
        assert!(hook_script("pre-push")
            .contains("scan \"$range\" --ref \"$local_ref\" --ref \"$remote_ref\""));
        // Previous generated versions (exact templates).
        assert!(is_sgit_hook(
            "#!/bin/sh\n# sgit-managed hook\n# sgit-hook-version: 2\nsgit scan --staged\n"
        ));
        assert!(is_sgit_hook(
            "#!/bin/sh\n# sgit-managed hook\n# sgit-hook-version: 3\nsgit scan --message-file \"$1\"\n"
        ));
        // Legacy generated hook (no version line).
        assert!(is_sgit_hook(
            "#!/bin/sh\n# sgit-managed hook\nsgit scan --staged\n"
        ));
        // Foreign hooks merely mentioning the marker.
        assert!(!is_sgit_hook(
            "#!/bin/sh\n# sgit-managed hook\necho my-hook\n"
        ));
        assert!(!is_sgit_hook(
            "#!/bin/sh\necho hi # sgit-managed hook\n"
        ));
        assert!(!is_sgit_hook("# sgit-managed hook\nsgit scan --staged\n"));
        assert!(!is_sgit_hook(""));
        // Copied header + own lines is foreign, even with a
        // version line that prefix-matches a known one.
        assert!(!is_sgit_hook(
            "#!/bin/sh\n# sgit-managed hook\n# sgit-hook-version: 3\necho mine\n"
        ));
        assert!(!is_sgit_hook(
            "#!/bin/sh\n# sgit-managed hook\n# sgit-hook-version: 30\nsgit scan --staged\n"
        ));
        assert!(!is_sgit_hook(
            "#!/bin/sh\n# sgit-managed hook\n# sgit-hook-version: 3\nsgit scan --staged\necho mine\n"
        ));
        // Version/body combinations that were never generated.
        let v3_pre_push = hook_script("pre-push");
        assert!(!is_sgit_hook(
            &v3_pre_push.replace("# sgit-hook-version: 3", "# sgit-hook-version: 2")
        ));
        assert!(!is_sgit_hook(&v3_pre_push.replace(
            " --ref \"$remote_ref\"",
            ""
        )));
    }

    #[test]
    fn multiple_ref_options_accumulate() {
        let (_, positional, opts) = parse_args(&[
            "scan".into(),
            "a..b".into(),
            "--ref".into(),
            "refs/heads/main".into(),
            "--ref".into(),
            "refs/heads/secret".into(),
        ])
        .unwrap();
        assert_eq!(positional, ["a..b"]);
        assert_eq!(
            opts.ref_names,
            ["refs/heads/main", "refs/heads/secret"]
        );
    }

    #[test]
    fn worktree_sgitignore_read_is_capped_and_no_symlink() {
        let dir = std::env::temp_dir().join(format!(
            "sgit-doctor-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".sgitignore");
        assert!(matches!(
            read_worktree_sgitignore(&path),
            WorktreeSgitignore::Absent
        ));
        std::fs::write(&path, "path:docs/**\n").unwrap();
        assert!(matches!(
            read_worktree_sgitignore(&path),
            WorktreeSgitignore::Present(ref c) if c == "path:docs/**\n"
        ));
        std::fs::write(&path, "x".repeat(65_537)).unwrap();
        assert!(matches!(
            read_worktree_sgitignore(&path),
            WorktreeSgitignore::Unreadable
        ));
        std::fs::remove_file(&path).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/dev/zero", &path).unwrap();
            assert!(matches!(
                read_worktree_sgitignore(&path),
                WorktreeSgitignore::Unreadable
            ));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_command_suggests_close_names() {
        assert_eq!(suggest_commands("gp"), ["go"]);
        assert_eq!(suggest_commands("statsu").first(), Some(&"status"));
        assert_eq!(suggest_commands("comit"), ["commit"]);
        assert!(suggest_commands("xyzqq").is_empty());
        assert!(suggest_commands("pul").len() <= 3);
    }

    #[test]
    fn unknown_command_message_is_short() {
        let msg = unknown_command_message(Lang::Ja, "gp");
        assert_eq!(
            msg,
            "知らないコマンドです: gp\n  もしかして: go\n詳しくは: sgit help"
        );
        // No full help text in the error.
        assert!(!msg.contains("使い方:"));
        assert!(msg.lines().count() <= 3);
        let msg = unknown_command_message(Lang::En, "xyzqq");
        assert_eq!(msg, "Unknown command: xyzqq\nSee: sgit help");
        // Full help still exists for `sgit` / `sgit help` / `--help`.
        assert!(help(Lang::Ja).contains("使い方:"));
        assert!(help(Lang::En).lines().count() > 20);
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
            suppressed_printed: Cell::new(0),
        };
        assert!(validate(&ctx, &positional).is_err());
    }
}
