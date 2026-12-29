use crate::config::{self, ColorMode};
use crate::out;
use crate::text::Lang;
use std::io::{BufRead, Write};
use std::path::PathBuf;

pub const COMMANDS: &[&str] = &[
    "go", "status", "add", "unstage", "commit", "push", "pull", "log", "diff",
    "branch", "init", "pr", "issue", "scan", "hook", "doctor", "update",
    "setting", "setup", "completion", "stash", "help", "version",
];

const OPTIONS: &[&str] = &[
    "--yes", "--json", "--allow-secrets", "--dry-run", "--staged", "--worktree",
    "--history", "--check", "--public", "--private", "--push", "--oneline",
    "--graph", "--include-untracked", "--help", "--version", "--lang",
    "--message", "--title", "--body", "--description", "--count",
    "--message-file", "--ref",
];

fn ask(prompt: &str) -> String {
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    line.trim().to_string()
}

/// First-run setup dialog. Starts in English, then follows the
/// chosen language. Color samples are shown in color (unless
/// NO_COLOR) so the choice is visible, not abstract.
pub fn run_setup_dialog() -> Result<(Lang, ColorMode, bool, PathBuf), String> {
    run_setup_dialog_lang(None)
}

/// Setup dialog. `preset_lang` (from --lang) skips the language
/// question. Defaults follow the existing config when there is
/// one, so re-running setup does not reset choices by accident.
pub fn run_setup_dialog_lang(
    preset_lang: Option<Lang>,
) -> Result<(Lang, ColorMode, bool, PathBuf), String> {
    let (existing_lang, existing_color, existing_auto) = config::existing_setup();
    let sample_color = std::env::var_os("NO_COLOR").is_none();
    let lang = match preset_lang {
        Some(lang) => {
            eprintln!(
                "{}",
                out::bold(
                    sample_color,
                    if lang == Lang::Ja {
                        "sgitへようこそ！セットアップしましょう。"
                    } else {
                        "Welcome to sgit! Let's set up a few things."
                    }
                )
            );
            lang
        }
        None => {
            eprintln!(
                "{}",
                out::bold(sample_color, "Welcome to sgit! Let's set up a few things.")
            );
            eprintln!("  {} English", out::cyan(sample_color, "[1]"));
            eprintln!("  {} Japanese / 日本語", out::cyan(sample_color, "[2]"));
            let default_ja = existing_lang
                .map(|l| l == Lang::Ja)
                .unwrap_or_else(config::locale_is_ja);
            loop {
                let answer = ask(&format!(
                    "Language [1/2] (default {}): ",
                    if default_ja { 2 } else { 1 }
                ));
                match answer.as_str() {
                    "" => break if default_ja { Lang::Ja } else { Lang::En },
                    "1" | "en" | "english" => break Lang::En,
                    "2" | "ja" | "jp" | "japanese" => break Lang::Ja,
                    _ => eprintln!("Please enter 1 or 2."),
                }
            }
        }
    };
    let ja = lang == Lang::Ja;
    eprintln!(
        "{}",
        if ja {
            "色の使い方を選んでください:"
        } else {
            "How should sgit use color?"
        }
    );
    eprintln!(
        "  {} {} {} {} {}",
        out::cyan(sample_color, "[1]"),
        if ja { "自動（ターミナルのときだけ）" } else { "auto (only in a terminal)" },
        out::green(sample_color, "ok"),
        out::yellow(sample_color, "warn"),
        out::red(sample_color, "error")
    );
    eprintln!(
        "  {} {}",
        out::cyan(sample_color, "[2]"),
        if ja { "常に色あり" } else { "always" }
    );
    eprintln!(
        "  {} {}",
        out::cyan(sample_color, "[3]"),
        if ja { "色なし" } else { "never" }
    );
    let default_color = existing_color.unwrap_or(ColorMode::Auto);
    let default_color_n = match default_color {
        ColorMode::Auto => 1,
        ColorMode::Always => 2,
        ColorMode::Never => 3,
    };
    let color = loop {
        let answer = ask(&format!(
            "{} [1/2/3] ({} {}): ",
            if ja { "色" } else { "Color" },
            if ja { "既定" } else { "default" },
            default_color_n
        ));
        match answer.as_str() {
            "" => break default_color,
            "1" | "auto" => break ColorMode::Auto,
            "2" | "always" => break ColorMode::Always,
            "3" | "never" => break ColorMode::Never,
            _ => eprintln!("{}", if ja { "1〜3で入力してください。" } else { "Please enter 1, 2 or 3." }),
        }
    };
    let default_auto = existing_auto.unwrap_or(false);
    let auto_update = loop {
        let answer = ask(&format!(
            "{} [{}]: ",
            if ja {
                "自動アップデートを有効にしますか？（1日1回、バックグラウンドで確認）"
            } else {
                "Enable auto update? (checked in the background, once a day)"
            },
            if default_auto { "Y/n" } else { "y/N" }
        ))
        .to_ascii_lowercase();
        match answer.as_str() {
            "" => break default_auto,
            "n" | "no" => break false,
            "y" | "yes" => break true,
            _ => eprintln!("{}", if ja { "y か n で入力してください。" } else { "Please enter y or n." }),
        }
    };
    let path = config::save_setup(lang, color, auto_update)?;
    let show = sample_color && color != ColorMode::Never;
    eprintln!(
        "{} lang={} color={} auto_update={} ({})",
        out::green(show, if ja { "セットアップ完了:" } else { "Setup complete:" }),
        lang.code(),
        color.code(),
        if auto_update { "on" } else { "off" },
        path.display()
    );
    eprintln!(
        "{}",
        if ja {
            "あとで変えるには: sgit setting / sgit setup"
        } else {
            "Change these later with: sgit setting / sgit setup"
        }
    );
    Ok((lang, color, auto_update, path))
}

pub fn completion_script(shell: &str) -> Option<String> {
    let commands = COMMANDS.join(" ");
    let options = OPTIONS.join(" ");
    match shell {
        "bash" => Some(format!(
            r#"# sgit bash completion: save and source this file, e.g.
#   sgit completion bash > ~/.local/share/bash-completion/completions/sgit
_sgit() {{
    local cur prev
    cur="${{COMP_WORDS[COMP_CWORD]}}"
    prev="${{COMP_WORDS[COMP_CWORD-1]}}"
    local commands="{commands}"
    local options="{options}"
    # Values for options that take one.
    case "$prev" in
        --lang) COMPREPLY=( $(compgen -W "ja en" -- "$cur") ); return ;;
        -m|--message|--title|--body|--description|-n|--count) return ;;
    esac
    # The command is the first non-option word; global options
    # (and their values) may come before it.
    local cmd="" i w
    for (( i=1; i<COMP_CWORD; i++ )); do
        w="${{COMP_WORDS[i]}}"
        case "$w" in
            --lang|-m|--message|--title|--body|--description|-n|--count) i=$((i+1)) ;;
            -*) ;;
            *) cmd="$w"; break ;;
        esac
    done
    if [[ -z "$cmd" ]]; then
        COMPREPLY=( $(compgen -W "$commands $options" -- "$cur") )
        return
    fi
    case "$cmd" in
        branch) COMPREPLY=( $(compgen -W "list switch create delete" -- "$cur") ) ;;
        hook) COMPREPLY=( $(compgen -W "install uninstall status" -- "$cur") ) ;;
        stash) COMPREPLY=( $(compgen -W "push list pop apply drop show" -- "$cur") ) ;;
        setting) COMPREPLY=( $(compgen -W "lang color auto-update ja en auto always never on off" -- "$cur") ) ;;
        completion) COMPREPLY=( $(compgen -W "bash zsh fish powershell cmd" -- "$cur") ) ;;
        pr|issue) COMPREPLY=( $(compgen -W "list create" -- "$cur") ) ;;
        add|unstage) COMPREPLY=( $(compgen -f -- "$cur") ) ;;
        *) COMPREPLY=( $(compgen -W "$options" -- "$cur") ) ;;
    esac
}}
complete -F _sgit sgit
"#
        )),
        "zsh" => Some(format!(
            r#"#compdef sgit
# sgit zsh completion: put this file on your fpath as _sgit, e.g.
#   sgit completion zsh > ~/.zsh/completions/_sgit
_sgit() {{
    local -a commands options
    commands=({commands})
    options=({options})
    # Values for options that take one.
    case $words[CURRENT-1] in
        --lang) _values 'language' ja en; return ;;
        -m|--message|--title|--body|--description|-n|--count) return ;;
    esac
    # The command is the first non-option word.
    local cmd="" i w
    for (( i=2; i<CURRENT; i++ )); do
        w=$words[i]
        case $w in
            --lang|-m|--message|--title|--body|--description|-n|--count) (( i++ )) ;;
            -*) ;;
            *) cmd=$w; break ;;
        esac
    done
    if [[ -z $cmd ]]; then
        _describe 'command' commands
        _describe 'option' options
        return
    fi
    case $cmd in
        branch) _values 'action' list switch create delete ;;
        hook) _values 'action' install uninstall status ;;
        stash) _values 'action' push list pop apply drop show ;;
        setting) _values 'setting' lang color auto-update ja en auto always never on off ;;
        completion) _values 'shell' bash zsh fish powershell cmd ;;
        pr|issue) _values 'action' list create ;;
        add|unstage) _files ;;
        *) _describe 'option' options ;;
    esac
}}
_sgit "$@"
"#
        )),
        "fish" => {
            let mut out = String::from("# sgit fish completion: sgit completion fish > ~/.config/fish/completions/sgit.fish\n");
            for c in COMMANDS {
                out.push_str(&format!("complete -c sgit -n __fish_use_subcommand -a {c}\n"));
            }
            for o in OPTIONS {
                out.push_str(&format!("complete -c sgit -l {}\n", o.trim_start_matches('-')));
            }
            out.push_str("complete -c sgit -n '__fish_seen_subcommand_from branch' -a 'list switch create delete'\n");
            out.push_str("complete -c sgit -n '__fish_seen_subcommand_from hook' -a 'install uninstall status'\n");
            out.push_str("complete -c sgit -n '__fish_seen_subcommand_from stash' -a 'push list pop apply drop show'\n");
            out.push_str("complete -c sgit -n '__fish_seen_subcommand_from completion' -a 'bash zsh fish powershell cmd'\n");
            out.push_str("complete -c sgit -n '__fish_seen_subcommand_from setting' -a 'lang color auto-update ja en auto always never on off'\n");
            out.push_str("complete -c sgit -n '__fish_seen_subcommand_from pr issue' -a 'list create'\n");
            out.push_str("complete -c sgit -n '__fish_seen_subcommand_from add unstage' -F\n");
            out.push_str("complete -c sgit -l lang -r -a 'ja en'\n");
            Some(out)
        }
        "powershell" | "pwsh" => Some(format!(
            r#"# sgit PowerShell completion: add to your $PROFILE:
#   sgit completion powershell | Out-String | Invoke-Expression
Register-ArgumentCompleter -CommandName sgit -ScriptBlock {{
    param($wordToComplete, $commandAst, $cursorPosition)
    $commands = @({commands_ps})
    $options = @({options_ps})
    $words = @($commandAst.ToString() -split '\s+' | Where-Object {{ $_ -ne '' }})
    # Values for options that take one.
    if ($words.Count -ge 2 -and $words[-1] -eq '--lang') {{
        @('ja','en') | Where-Object {{ $_ -like "$wordToComplete*" }} |
            ForEach-Object {{ [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }}
        return
    }}
    # The command is the first non-option word.
    $cmd = $null
    for ($i = 1; $i -lt $words.Count; $i++) {{
        $w = $words[$i]
        if ($w -in @('--lang','-m','--message','--title','--body','--description','-n','--count')) {{ $i++; continue }}
        if ($w.StartsWith('-')) {{ continue }}
        $cmd = $w; break
    }}
    $candidates = if (-not $cmd) {{ $commands + $options }} else {{
        switch ($cmd) {{
            'branch' {{ @('list','switch','create','delete') }}
            'hook' {{ @('install','uninstall','status') }}
            'stash' {{ @('push','list','pop','apply','drop','show') }}
            'setting' {{ @('lang','color','auto-update','ja','en','auto','always','never','on','off') }}
            'completion' {{ @('bash','zsh','fish','powershell','cmd') }}
            'pr' {{ @('list','create') }}
            'issue' {{ @('list','create') }}
            'add' {{ $options }}
            'unstage' {{ $options }}
            default {{ $options }}
        }}
    }}
    $candidates | Where-Object {{ $_ -like "$wordToComplete*" }} |
        ForEach-Object {{ [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }}
}}
"#,
            commands_ps = COMMANDS.iter().map(|c| format!("'{c}'")).collect::<Vec<_>>().join(","),
            options_ps = OPTIONS.iter().map(|c| format!("'{c}'")).collect::<Vec<_>>().join(","),
        )),
        // cmd.exe has no programmable completion. This batch file
        // only defines optional doskey shortcuts; for real
        // completion use PowerShell (sgit completion powershell).
        "cmd" => Some(
            "@echo off\r\n\
             rem sgit in cmd.exe: cmd has no programmable completion.\r\n\
             rem For completion, use PowerShell: sgit completion powershell\r\n\
             rem Optional doskey shortcuts (save as sgit.cmd and run it):\r\n\
             doskey gs=sgit status $*\r\n\
             doskey ggo=sgit go $*\r\n\
             doskey glog=sgit log $*\r\n\
             doskey gstash=sgit stash $*\r\n"
                .to_string(),
        ),
        _ => None,
    }
}

pub fn help_topic(lang: Lang, topic: &str) -> Option<String> {
    let ja = lang == Lang::Ja;
    let (en, jp): (&str, &str) = match topic {
        "go" => (
            "sgit go [--dry-run] [-m msg] [--yes] [--json] [--allow-secrets]\n  Stage everything, secret-check, commit and push, asking as it goes.\n  --dry-run rehearses without changing anything. Without --yes it\n  needs an interactive terminal.",
            "sgit go [--dry-run] [-m msg] [--yes] [--json] [--allow-secrets]\n  全部追加→秘密チェック→コミット→push を対話で一括。\n  --dry-run は予行演習。--yes なしでは対話ターミナルが必要。",
        ),
        "status" => (
            "sgit status [--json]\n  Branch, staged/unstaged/untracked files, ahead/behind.",
            "sgit status [--json]\n  ブランチ、ステージ済み/未ステージ/未追跡、ahead/behind。",
        ),
        "add" | "unstage" => (
            "sgit add [file...] / sgit unstage [file...]\n  Stage/unstage the given files, or everything if omitted.",
            "sgit add [file...] / sgit unstage [file...]\n  指定ファイルを追加/外す。省略で全部。",
        ),
        "commit" => (
            "sgit commit -m \"msg\" [--allow-secrets] [--json]\n  Secret-check staged changes and the message, then commit.",
            "sgit commit -m \"msg\" [--allow-secrets] [--json]\n  ステージ済みとメッセージをチェックしてコミット。",
        ),
        "push" => (
            "sgit push [--allow-secrets] [--json]\n  Verify every push destination, secret-check every unpushed\n  commit, then push exactly the scanned SHA. Tags never go.",
            "sgit push [--allow-secrets] [--json]\n  push先を全部確認し、push待ち全コミットをチェックしてから\n  チェック済みSHAをpush。タグは送らない。",
        ),
        "pull" => ("sgit pull [--json]\n  Pull from origin.", "sgit pull [--json]\n  origin から pull。"),
        "log" => (
            "sgit log [-n 10] [--oneline] [--graph] [--json]\n  History with commit ids. --oneline is id + subject only;\n  --graph draws the branch graph.",
            "sgit log [-n 10] [--oneline] [--graph] [--json]\n  コミットID付き履歴。--oneline はID+件名のみ、\n  --graph はブランチグラフ表示。",
        ),
        "diff" => (
            "sgit diff [--staged] [--json]\n  Working-tree diff (or staged with --staged). JSON diffs are\n  secret-masked; the terminal diff is your own tree as-is.",
            "sgit diff [--staged] [--json]\n  作業ツリーの差分（--staged でステージ済み）。JSONは\n  マスク済み、ターミナル表示はそのまま。",
        ),
        "branch" => (
            "sgit branch [name] | branch switch|create|delete <name>\n  List branches, or switch (creating if needed). New names are\n  secret-checked.",
            "sgit branch [name] | branch switch|create|delete <name>\n  一覧、または切り替え（なければ作る）。名前もチェック対象。",
        ),
        "stash" => (
            "sgit stash [list] | stash push [-m msg] [-u] | stash pop|apply|drop|show [stash@{n}]\n  Shelve local changes. -u also stashes untracked files.\n  drop asks first (or pass --yes).",
            "sgit stash [list] | stash push [-m msg] [-u] | stash pop|apply|drop|show [stash@{n}]\n  変更を一時退避。-u で未追跡も。drop は確認あり（--yes可）。",
        ),
        "scan" => (
            "sgit scan [--staged|--worktree|--history|<rev-range>] [--json] [--allow-secrets]\n  Run only the secret check. Exit 3 when something is found.\n  .sgitignore path:<glob> rules suppress false positives and\n  the suppressed count is reported.",
            "sgit scan [--staged|--worktree|--history|<範囲>] [--json] [--allow-secrets]\n  秘密チェックだけ実行。見つかれば終了コード3。\n  .sgitignore の path:<glob> で誤検出を除外でき、件数は表示される。",
        ),
        "hook" => (
            "sgit hook install|uninstall|status [--json]\n  pre-commit/commit-msg/pre-push hooks so plain git is checked too.\n  Foreign hooks are never overwritten. --no-verify bypasses.",
            "sgit hook install|uninstall|status [--json]\n  pre-commit/commit-msg/pre-push で素のgitもチェック。他人のフックは\n  上書きしない。--no-verify で回避可能。",
        ),
        "doctor" => (
            "sgit doctor [--json]\n  Diagnose git/gh, repo, remotes, hooks, config, .sgitignore.",
            "sgit doctor [--json]\n  git/gh、リポジトリ、リモート、フック、設定、.sgitignore の診断。",
        ),
        "update" => (
            "sgit update [--check] [version] [--json]\n  Update from GitHub Releases, SHA256 verified, for this\n  OS/architecture. A version argument may downgrade.",
            "sgit update [--check] [version] [--json]\n  GitHub Releases からSHA256照合付きで更新（このOS/アーキ用）。\n  バージョン指定でダウングレードも可。",
        ),
        "init" => (
            "sgit init [name] [--public|--private] [--push] [--description text] [--yes]\n  Create a GitHub repo via gh (private by default), confirming\n  owner/name, visibility, account and folder first.",
            "sgit init [name] [--public|--private] [--push] [--description text] [--yes]\n  gh 経由でGitHubリポジトリ作成（非公開が既定）。作成前に\n  owner/name・公開範囲・アカウント・フォルダを確認。",
        ),
        "pr" | "issue" => (
            "sgit pr [list|create] / sgit issue [list|create] [--title t] [--body b]\n  List or create via gh. Title/body are secret-checked.",
            "sgit pr [list|create] / sgit issue [list|create] [--title t] [--body b]\n  gh 経由で一覧/作成。タイトル・本文はチェック対象。",
        ),
        "setting" | "settings" | "config" => (
            "sgit setting [lang ja|en | color auto|always|never | auto-update on|off] [--json]\n  Show or change settings (~/.config/sgit/config.toml,\n  %APPDATA%\\sgit\\config.toml on Windows).",
            "sgit setting [lang ja|en | color auto|always|never | auto-update on|off] [--json]\n  設定の表示/変更（~/.config/sgit/config.toml、\n  Windowsは %APPDATA%\\sgit\\config.toml）。",
        ),
        "setup" => (
            "sgit setup [--yes] [--json]\n  Interactive first-run setup: language, color, auto update.\n  --yes saves defaults without asking.",
            "sgit setup [--yes] [--json]\n  初回セットアップ対話: 言語・色・自動アップデート。\n  --yes でデフォルト保存。",
        ),
        "completion" | "completions" => (
            "sgit completion bash|zsh|fish|powershell|cmd\n  Print a completion script for your shell. cmd.exe has no\n  programmable completion; its output is doskey shortcuts.",
            "sgit completion bash|zsh|fish|powershell|cmd\n  シェル補完スクリプトを出力。cmd.exe に補完機能はないため\n  doskey ショートカットを出す。",
        ),
        "help" => (
            "sgit help [command]\n  General help, or usage for one command.",
            "sgit help [command]\n  全体のヘルプ、またはコマンドごとの使い方。",
        ),
        "version" => ("sgit version / sgit --version", "sgit version / sgit --version"),
        _ => return None,
    };
    Some(format!("{}\n", if ja { jp } else { en }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completions_cover_shells() {
        for shell in ["bash", "zsh", "fish", "powershell", "cmd"] {
            let script = completion_script(shell).unwrap();
            assert!(script.contains("sgit"), "{shell}");
            assert!(script.contains("stash"), "{shell}");
        }
        assert!(completion_script("tcsh").is_none());
    }

    #[test]
    fn help_topics() {
        for cmd in COMMANDS {
            assert!(help_topic(Lang::En, cmd).is_some(), "{cmd}");
            assert!(help_topic(Lang::Ja, cmd).is_some(), "{cmd}");
        }
        assert!(help_topic(Lang::En, "nope").is_none());
    }
}
