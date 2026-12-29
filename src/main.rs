mod config;
mod git;
mod out;
mod scan;
mod text;

use scan::Finding;
use std::io::{BufRead, IsTerminal, Write};
use std::process::{Command, ExitCode};
use text::Lang;

#[derive(Default)]
struct Opts {
    yes: bool,
    json: bool,
    allow_secrets: bool,
    public: bool,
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
}

struct Ctx {
    lang: Lang,
    opts: Opts,
    color: bool,
}

impl Ctx {
    fn t(&self, key: &str) -> &'static str {
        text::tr(self.lang, key)
    }
    fn fail(&self, code: u8, msg: &str) -> ExitCode {
        if self.opts.json {
            println!(
                "{{\"ok\":false,\"error\":{},\"exit_code\":{}}}",
                out::json_str(msg),
                code
            );
        } else {
            eprintln!("{} {msg}", out::red(self.color, "error:"));
        }
        ExitCode::from(code)
    }
    fn require_repo(&self) -> Result<String, ExitCode> {
        git::repo_root().ok_or_else(|| self.fail(4, self.t("not_a_repo")))
    }
    fn print_findings(&self, findings: &[Finding]) {
        for f in findings {
            let where_ = match f.line {
                Some(n) => format!("{}:{n}", f.file),
                None => f.file.clone(),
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
                    out::json_str(&f.file),
                    line,
                    out::json_str(f.kind)
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    }
    fn blocked(&self, command: &str, findings: &[Finding]) -> ExitCode {
        if self.opts.json {
            println!(
                "{{\"ok\":false,\"command\":{},\"blocked\":\"secret\",\"findings\":{},\"exit_code\":3}}",
                out::json_str(command),
                self.findings_json(findings)
            );
        } else {
            eprintln!("{}", out::red(self.color, self.t("secret_blocked")));
            self.print_findings(findings);
            eprintln!("{}", self.t("secret_hint"));
        }
        ExitCode::from(3)
    }
    fn confirm(&self, prompt: &str) -> bool {
        print!("{prompt}");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).is_err() {
            return false;
        }
        let answer = line.trim().to_lowercase();
        answer.is_empty() || answer == "y" || answer == "yes"
    }
    fn ask(&self, prompt: &str) -> String {
        print!("{prompt}");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        line.trim().to_string()
    }
}

fn parse_args(args: &[String]) -> Result<(String, Vec<String>, Opts), String> {
    let mut opts = Opts { count: 10, ..Default::default() };
    let mut command: Option<String> = None;
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let value = |i: &mut usize| -> Result<String, String> {
            *i += 1;
            args.get(*i).cloned().ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--yes" | "-y" => opts.yes = true,
            "--json" => opts.json = true,
            "--allow-secrets" => opts.allow_secrets = true,
            "--public" => opts.public = true,
            "--private" => opts.public = false,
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

fn help(lang: Lang) -> String {
    match lang {
        Lang::Ja => "\
sgit - gitをもっと分かりやすく。秘密情報の誤pushも止めます。

使い方:
  sgit go                 追加→チェック→コミット→push を対話で一括
  sgit status             今の状態を見る
  sgit add [file...]      変更を追加（省略で全部）
  sgit commit -m \"msg\"    コミット
  sgit push / pull        push / pull
  sgit log [-n 10]        履歴（コミットID付き）
  sgit diff [--staged]    差分を見る
  sgit branch [name]      一覧、または作って切り替え
  sgit init [name]        GitHubにリポジトリ作成（非公開がデフォルト、--publicで公開）
  sgit pr [list|create]   Pull Request
  sgit issue [list|create] Issue
  sgit setting [lang ja|en] 設定

共通オプション:
  --yes            確認なしで実行（AI・スクリプト向け）
  --json           JSONで出力
  --allow-secrets  秘密情報チェックを上書き（本当に安全なときだけ）
  --dry-run        goの予行演習（何も変更しない）
  --lang ja|en     表示言語
"
        .to_string(),
        Lang::En => "\
sgit - git, but friendlier. Blocks secret leaks before you push.

Usage:
  sgit go                 add -> check -> commit -> push, interactively
  sgit status             show current state
  sgit add [file...]      stage changes (all if omitted)
  sgit commit -m \"msg\"    commit
  sgit push / pull        push / pull
  sgit log [-n 10]        history with commit ids
  sgit diff [--staged]    show diff
  sgit branch [name]      list, or create and switch
  sgit init [name]        create a GitHub repo (private by default, --public to publish)
  sgit pr [list|create]   pull requests
  sgit issue [list|create] issues
  sgit setting [lang ja|en] settings

Common options:
  --yes            run without confirmation (for AI agents and scripts)
  --json           JSON output
  --allow-secrets  override the secret check (only when really safe)
  --dry-run        rehearse `go` without changing anything
  --lang ja|en     display language
"
        .to_string(),
    }
}

fn staged_findings() -> Vec<Finding> {
    let mut findings = scan::scan_file_names(&git::staged_files(), "secret_file");
    findings.extend(scan::scan_file_names(&git::tracked_files(), "tracked_secret"));
    findings.extend(scan::scan_diff(&git::staged_diff()));
    scan::dedupe(findings)
}

fn cmd_status(ctx: &Ctx) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    let entries = git::status_entries();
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
    let (ahead, behind) = git::ahead_behind();
    let tracked_secrets = scan::scan_file_names(&git::tracked_files(), "tracked_secret");
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"status\",\"branch\":{},\"ahead\":{},\"behind\":{},\"staged\":{},\"unstaged\":{},\"untracked\":{},\"tracked_secrets\":{}}}",
            out::json_str(&git::branch()),
            ahead,
            behind,
            out::json_list(&staged),
            out::json_list(&unstaged),
            out::json_list(&untracked),
            out::json_list(&tracked_secrets.iter().map(|f| f.file.clone()).collect::<Vec<_>>()),
        );
        return ExitCode::SUCCESS;
    }
    println!(
        "{}: {}",
        out::bold(ctx.color, ctx.t("branch")),
        out::cyan(ctx.color, &git::branch())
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
                println!("  {}", out::paint(ctx.color, color, f));
            }
        }
    }
    if !tracked_secrets.is_empty() {
        println!("\n{}", out::red(ctx.color, ctx.t("tracked_secret")));
        ctx.print_findings(&tracked_secrets);
    }
    ExitCode::SUCCESS
}

fn cmd_add(ctx: &Ctx, paths: &[String]) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    let result = if paths.is_empty() {
        git::out(&["add", "-A"])
    } else {
        let mut args = vec!["add", "--"];
        args.extend(paths.iter().map(|s| s.as_str()));
        git::out(&args)
    };
    if let Err(e) = result {
        return ctx.fail(1, &format!("{}: {e}", ctx.t("git_failed")));
    }
    let staged = git::staged_files();
    let findings = staged_findings();
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"add\",\"staged\":{},\"findings\":{}}}",
            out::json_list(&staged),
            ctx.findings_json(&findings)
        );
    } else {
        println!(
            "{}",
            out::green(
                ctx.color,
                if paths.is_empty() { ctx.t("added_all") } else { ctx.t("added") }
            )
        );
        for f in &staged {
            println!("  {}", out::green(ctx.color, f));
        }
        if !findings.is_empty() {
            println!("{}", out::yellow(ctx.color, ctx.t("secret_blocked")));
            ctx.print_findings(&findings);
        }
    }
    ExitCode::SUCCESS
}

fn do_commit(ctx: &Ctx, message: &str) -> Result<String, ExitCode> {
    git::out(&["commit", "-m", message])
        .map_err(|e| ctx.fail(1, &format!("{}: {e}", ctx.t("git_failed"))))?;
    Ok(git::head_short())
}

fn do_push(ctx: &Ctx) -> Result<bool, ExitCode> {
    if !git::has_origin() {
        return Ok(false);
    }
    let branch = git::branch();
    let result = if git::has_upstream() {
        git::out(&["push"])
    } else {
        git::out(&["push", "-u", "origin", &branch])
    };
    result.map_err(|e| ctx.fail(1, &format!("{}: {e}", ctx.t("git_failed"))))?;
    Ok(true)
}

fn cmd_commit(ctx: &Ctx) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    let Some(message) = ctx.opts.message.clone() else {
        return ctx.fail(2, ctx.t("need_message"));
    };
    if git::staged_files().is_empty() {
        return ctx.fail(1, ctx.t("nothing_staged"));
    }
    let findings = staged_findings();
    if !findings.is_empty() && !ctx.opts.allow_secrets {
        return ctx.blocked("commit", &findings);
    }
    match do_commit(ctx, &message) {
        Ok(hash) => {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"commit\",\"commit\":{},\"message\":{}}}",
                    out::json_str(&hash),
                    out::json_str(&message)
                );
            } else {
                println!("{} {hash} {message}", out::green(ctx.color, ctx.t("committed")));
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
    let mut findings = scan::scan_file_names(&git::tracked_files(), "tracked_secret");
    findings.extend(scan::scan_diff(&git::push_diff()));
    let findings = scan::dedupe(findings);
    if !findings.is_empty() && !ctx.opts.allow_secrets {
        return ctx.blocked("push", &findings);
    }
    match do_push(ctx) {
        Ok(true) => {
            if ctx.opts.json {
                println!("{{\"ok\":true,\"command\":\"push\",\"pushed\":true}}");
            } else {
                println!("{}", out::green(ctx.color, ctx.t("pushed")));
            }
            ExitCode::SUCCESS
        }
        Ok(false) => ctx.fail(4, ctx.t("no_remote")),
        Err(code) => code,
    }
}

fn cmd_pull(ctx: &Ctx) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    match git::out(&["pull"]) {
        Ok(text) => {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"pull\",\"output\":{}}}",
                    out::json_str(text.trim())
                );
            } else {
                print!("{text}");
                println!("{}", out::green(ctx.color, ctx.t("pulled")));
            }
            ExitCode::SUCCESS
        }
        Err(e) => ctx.fail(1, &format!("{}: {e}", ctx.t("git_failed"))),
    }
}

fn cmd_log(ctx: &Ctx) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    let count = format!("-{}", ctx.opts.count.max(1));
    let text = git::out(&[
        "log",
        &count,
        "--date=short",
        "--pretty=format:%h%x09%ad%x09%an%x09%s",
    ])
    .unwrap_or_default();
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
                    out::json_str(p.next().unwrap_or("")),
                    out::json_str(p.next().unwrap_or(""))
                )
            })
            .collect();
        println!("{{\"ok\":true,\"command\":\"log\",\"commits\":[{}]}}", items.join(","));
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
            author,
            subject
        );
    }
    ExitCode::SUCCESS
}

fn cmd_diff(ctx: &Ctx) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    let mut args = vec!["diff"];
    if ctx.opts.staged {
        args.push("--cached");
    }
    if ctx.color {
        args.push("--color=always");
    }
    let text = git::out(&args).unwrap_or_default();
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"diff\",\"staged\":{},\"diff\":{}}}",
            ctx.opts.staged,
            out::json_str(&text)
        );
    } else if text.is_empty() {
        println!("{}", ctx.t("no_changes"));
    } else {
        print!("{text}");
    }
    ExitCode::SUCCESS
}

fn cmd_branch(ctx: &Ctx, args: &[String]) -> ExitCode {
    if let Err(code) = ctx.require_repo() {
        return code;
    }
    if let Some(name) = args.first() {
        let result = if ctx.opts.delete {
            git::out(&["branch", "-d", name])
        } else {
            git::out(&["switch", "-c", name])
        };
        return match result {
            Ok(_) => {
                if ctx.opts.json {
                    println!(
                        "{{\"ok\":true,\"command\":\"branch\",\"branch\":{},\"deleted\":{}}}",
                        out::json_str(name),
                        ctx.opts.delete
                    );
                } else if ctx.opts.delete {
                    println!("{} {name}", out::green(ctx.color, ctx.t("deleted_branch")));
                } else {
                    println!("{} {name}", out::green(ctx.color, ctx.t("switched")));
                }
                ExitCode::SUCCESS
            }
            Err(e) => ctx.fail(1, &format!("{}: {e}", ctx.t("git_failed"))),
        };
    }
    let text = git::out(&["branch", "--format=%(refname:short)"]).unwrap_or_default();
    let branches: Vec<String> = text.lines().map(|s| s.to_string()).collect();
    let current = git::branch();
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"branch\",\"current\":{},\"branches\":{}}}",
            out::json_str(&current),
            out::json_list(&branches)
        );
    } else {
        for b in &branches {
            if *b == current {
                println!("{} {}", out::green(ctx.color, "*"), out::bold(ctx.color, b));
            } else {
                println!("  {b}");
            }
        }
    }
    ExitCode::SUCCESS
}

fn cmd_go(ctx: &Ctx) -> ExitCode {
    let root = match ctx.require_repo() {
        Ok(r) => r,
        Err(code) => return code,
    };
    let entries = git::status_entries();
    let (ahead, _) = git::ahead_behind();
    let interactive = !ctx.opts.yes && !ctx.opts.json && std::io::stdin().is_terminal();

    if entries.is_empty() && ahead == 0 && !ctx.opts.dry_run {
        if ctx.opts.json {
            println!("{{\"ok\":true,\"command\":\"go\",\"action\":\"none\"}}");
        } else {
            println!("{}", out::green(ctx.color, ctx.t("no_changes")));
        }
        return ExitCode::SUCCESS;
    }

    if ctx.opts.dry_run {
        let files: Vec<String> = entries
            .iter()
            .filter(|e| e.worktree != 'D' && e.index != 'D')
            .map(|e| e.path.clone())
            .collect();
        let mut findings = scan::scan_file_names(&files, "secret_file");
        findings.extend(scan::scan_file_names(&git::tracked_files(), "tracked_secret"));
        findings.extend(scan::scan_working_files(&root, &files));
        let findings = scan::dedupe(findings);
        if ctx.opts.json {
            println!(
                "{{\"ok\":{},\"command\":\"go\",\"dry_run\":true,\"files\":{},\"findings\":{}}}",
                findings.is_empty() || ctx.opts.allow_secrets,
                out::json_list(&files),
                ctx.findings_json(&findings)
            );
        } else {
            println!("{}", out::bold(ctx.color, ctx.t("dry_run")));
            println!("{}:", ctx.t("would_commit"));
            for f in &files {
                println!("  {f}");
            }
            if findings.is_empty() {
                println!("{}", out::green(ctx.color, ctx.t("scan_ok")));
            } else {
                ctx.print_findings(&findings);
            }
        }
        if !findings.is_empty() && !ctx.opts.allow_secrets {
            return ExitCode::from(3);
        }
        return ExitCode::SUCCESS;
    }

    if !entries.is_empty() && interactive {
        let _ = cmd_status(ctx);
        if !ctx.confirm(ctx.t("go_confirm_add")) {
            println!("{}", ctx.t("cancelled"));
            return ExitCode::SUCCESS;
        }
    }

    let message = match &ctx.opts.message {
        Some(m) => m.clone(),
        None if interactive && !entries.is_empty() => {
            let m = ctx.ask(ctx.t("go_ask_message"));
            if m.is_empty() {
                return ctx.fail(2, ctx.t("need_message"));
            }
            m
        }
        None if entries.is_empty() => String::new(),
        None => return ctx.fail(2, ctx.t("need_message")),
    };

    let mut hash = String::new();
    if !entries.is_empty() {
        if let Err(e) = git::out(&["add", "-A"]) {
            return ctx.fail(1, &format!("{}: {e}", ctx.t("git_failed")));
        }
        let findings = staged_findings();
        if !findings.is_empty() && !ctx.opts.allow_secrets {
            return ctx.blocked("go", &findings);
        }
        if interactive && !ctx.confirm(ctx.t("go_confirm_push")) {
            println!("{}", ctx.t("cancelled"));
            return ExitCode::SUCCESS;
        }
        hash = match do_commit(ctx, &message) {
            Ok(h) => h,
            Err(code) => return code,
        };
    }

    match do_push(ctx) {
        Ok(pushed) => {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"go\",\"commit\":{},\"pushed\":{}}}",
                    if hash.is_empty() {
                        "null".to_string()
                    } else {
                        out::json_str(&hash)
                    },
                    pushed
                );
            } else {
                if !hash.is_empty() {
                    println!("{} {hash} {message}", out::green(ctx.color, ctx.t("committed")));
                }
                if pushed {
                    println!("{}", out::green(ctx.color, ctx.t("pushed")));
                } else {
                    println!("{}", out::yellow(ctx.color, ctx.t("no_remote")));
                }
            }
            ExitCode::SUCCESS
        }
        Err(code) => code,
    }
}

fn gh_available(ctx: &Ctx) -> Result<(), ExitCode> {
    match Command::new("gh").arg("--version").output() {
        Ok(o) if o.status.success() => {}
        _ => return Err(ctx.fail(4, ctx.t("gh_missing"))),
    }
    match Command::new("gh").args(["auth", "status"]).output() {
        Ok(o) if o.status.success() => Ok(()),
        _ => Err(ctx.fail(4, ctx.t("gh_not_authed"))),
    }
}

fn run_gh(ctx: &Ctx, args: &[&str]) -> Result<String, ExitCode> {
    let output = Command::new("gh")
        .args(args)
        .output()
        .map_err(|e| ctx.fail(4, &format!("gh: {e}")))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(ctx.fail(1, &format!("{}: {err}", ctx.t("gh_failed"))))
    }
}

fn cmd_init(ctx: &Ctx, args: &[String]) -> ExitCode {
    if let Err(code) = gh_available(ctx) {
        return code;
    }
    if git::repo_root().is_none() {
        if let Err(e) = git::out(&["init", "-b", "main"]) {
            return ctx.fail(1, &format!("{}: {e}", ctx.t("git_failed")));
        }
    }
    if git::has_origin() {
        return ctx.fail(1, ctx.t("origin_exists"));
    }
    let name = args.first().cloned().unwrap_or_else(|| {
        std::env::current_dir()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_else(|| "repo".to_string())
    });
    let visibility = if ctx.opts.public { "--public" } else { "--private" };
    let mut gh_args = vec!["repo", "create", &name, visibility, "--source=.", "--remote=origin"];
    if let Some(desc) = &ctx.opts.description {
        gh_args.push("--description");
        gh_args.push(desc);
    }
    if ctx.opts.push {
        gh_args.push("--push");
    }
    match run_gh(ctx, &gh_args) {
        Ok(text) => {
            if ctx.opts.json {
                println!(
                    "{{\"ok\":true,\"command\":\"init\",\"repo\":{},\"visibility\":{},\"output\":{}}}",
                    out::json_str(&name),
                    out::json_str(if ctx.opts.public { "public" } else { "private" }),
                    out::json_str(text.trim())
                );
            } else {
                print!("{text}");
                println!(
                    "{} {} ({})",
                    out::green(ctx.color, ctx.t("repo_created")),
                    name,
                    ctx.t(if ctx.opts.public { "visibility_public" } else { "visibility_private" })
                );
            }
            ExitCode::SUCCESS
        }
        Err(code) => code,
    }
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
            if ctx.opts.json {
                let fields = "number,title,state,url";
                match run_gh(ctx, &[kind, "list", "--limit", "20", "--json", fields]) {
                    Ok(text) => {
                        println!(
                            "{{\"ok\":true,\"command\":{},\"items\":{}}}",
                            out::json_str(kind),
                            text.trim()
                        );
                        ExitCode::SUCCESS
                    }
                    Err(code) => code,
                }
            } else {
                match run_gh(ctx, &[kind, "list", "--limit", "20"]) {
                    Ok(text) => {
                        print!("{text}");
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
                return ctx.fail(2, ctx.t("need_title"));
            };
            let body = ctx.opts.body.clone().unwrap_or_default();
            match run_gh(ctx, &[kind, "create", "--title", &title, "--body", &body]) {
                Ok(text) => {
                    if ctx.opts.json {
                        println!(
                            "{{\"ok\":true,\"command\":{},\"url\":{}}}",
                            out::json_str(kind),
                            out::json_str(text.trim())
                        );
                    } else {
                        print!("{text}");
                    }
                    ExitCode::SUCCESS
                }
                Err(code) => code,
            }
        }
        other => ctx.fail(2, &format!("{}: {other}", ctx.t("unknown_command"))),
    }
}

fn cmd_setting(ctx: &Ctx, args: &[String]) -> ExitCode {
    if args.len() >= 2 && args[0] == "lang" {
        let Some(lang) = Lang::parse(&args[1]) else {
            return ctx.fail(2, "lang: ja or en");
        };
        return match config::save_lang(lang) {
            Ok(path) => {
                if ctx.opts.json {
                    println!(
                        "{{\"ok\":true,\"command\":\"setting\",\"lang\":{},\"path\":{}}}",
                        out::json_str(lang.code()),
                        out::json_str(&path.to_string_lossy())
                    );
                } else {
                    println!(
                        "{}: {} = {} ({})",
                        out::green(ctx.color, ctx.t("setting_saved")),
                        ctx.t("setting_lang"),
                        lang.code(),
                        path.display()
                    );
                }
                ExitCode::SUCCESS
            }
            Err(e) => ctx.fail(1, &e),
        };
    }
    let path = config::config_path();
    if ctx.opts.json {
        println!(
            "{{\"ok\":true,\"command\":\"setting\",\"lang\":{},\"path\":{}}}",
            out::json_str(ctx.lang.code()),
            out::json_str(&path.to_string_lossy())
        );
    } else {
        println!("{}: {}", ctx.t("setting_lang"), ctx.lang.code());
        println!("{}: {}", ctx.t("setting_path"), path.display());
        println!("sgit setting lang ja|en");
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, positional, opts) = match parse_args(&args) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let lang = opts.lang.unwrap_or_else(config::load_lang);
    let color = out::color_enabled(opts.json);
    let ctx = Ctx { lang, opts, color };

    if ctx.opts.version || command == "version" {
        println!("sgit {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if ctx.opts.help || command.is_empty() || command == "help" {
        print!("{}", help(lang));
        return ExitCode::SUCCESS;
    }

    match command.as_str() {
        "status" => cmd_status(&ctx),
        "add" => cmd_add(&ctx, &positional),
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
        other => ctx.fail(2, &format!("{}: {other}\n{}", ctx.t("unknown_command"), help(lang))),
    }
}
