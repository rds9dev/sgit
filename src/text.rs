#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lang {
    Ja,
    En,
}

impl Lang {
    pub fn parse(s: &str) -> Option<Lang> {
        match s.to_lowercase().as_str() {
            "ja" | "jp" | "japanese" => Some(Lang::Ja),
            "en" | "english" => Some(Lang::En),
            _ => None,
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ja => "ja",
            Lang::En => "en",
        }
    }
}

pub fn tr(lang: Lang, key: &str) -> &'static str {
    let (ja, en) = match key {
        "not_a_repo" => (
            "ここはgitリポジトリじゃありません。リポジトリの中で実行するか、`sgit init` で作ってください。",
            "Not a git repository. Run this inside a repo, or create one with `sgit init`.",
        ),
        "no_changes" => ("変更はありません。", "No changes."),
        "nothing_staged" => (
            "コミットするものがありません。先に `sgit add` するか、`sgit go` を使ってください。",
            "Nothing staged. Run `sgit add` first, or use `sgit go`.",
        ),
        "need_message" => (
            "コミットメッセージが必要です。-m \"メッセージ\" を付けてください。",
            "A commit message is required. Add -m \"message\".",
        ),
        "secret_blocked" => (
            "秘密情報っぽいものが見つかったので止めました。コミットもpushもしていません。",
            "Stopped: something that looks like a secret was found. Nothing was committed or pushed.",
        ),
        "secret_hint" => (
            "そのファイルを .gitignore に入れて `git restore --staged <file>` で外すか、本当に安全なら --allow-secrets を付けてください。",
            "Add the file to .gitignore and unstage it with `git restore --staged <file>`, or pass --allow-secrets if it is really safe.",
        ),
        "secret_file" => ("機密ファイル", "secret file"),
        "secret_value" => ("秘密情報っぽい値", "possible secret value"),
        "tracked_secret" => ("追跡済みの機密ファイル", "tracked secret file"),
        "branch" => ("ブランチ", "Branch"),
        "staged" => ("コミット予定", "Staged"),
        "unstaged" => ("未ステージの変更", "Unstaged changes"),
        "untracked" => ("新しいファイル", "Untracked files"),
        "clean" => ("作業ツリーはきれいです。", "Working tree is clean."),
        "ahead" => ("push待ちのコミット", "Commits waiting to push"),
        "behind" => ("pull待ちのコミット", "Commits waiting to pull"),
        "added_all" => ("すべての変更を追加しました。", "Added all changes."),
        "added" => ("追加しました。", "Added."),
        "committed" => ("コミットしました", "Committed"),
        "pushed" => ("pushしました。", "Pushed."),
        "pulled" => ("pullしました。", "Pulled."),
        "no_remote" => (
            "リモート（origin）がありません。コミットだけしました。`sgit init` でGitHubにリポジトリを作れます。",
            "No remote (origin). Committed only. Use `sgit init` to create a GitHub repo.",
        ),
        "go_confirm_add" => (
            "上の変更を全部追加して進めますか？ [Y/n] ",
            "Add all of the changes above and continue? [Y/n] ",
        ),
        "go_ask_message" => ("コミットメッセージ: ", "Commit message: "),
        "go_confirm_push" => (
            "コミットしてpushしますか？ [Y/n] ",
            "Commit and push? [Y/n] ",
        ),
        "cancelled" => ("やめました。", "Cancelled."),
        "dry_run" => (
            "ドライラン: 実際には何も変更していません。",
            "Dry run: nothing was changed.",
        ),
        "would_commit" => ("コミット予定のファイル", "Files that would be committed"),
        "scan_ok" => ("秘密情報チェック: OK", "Secret check: OK"),
        "gh_missing" => (
            "gh コマンドが見つかりません。GitHub CLIを入れて `gh auth login` してください。",
            "The gh command was not found. Install GitHub CLI and run `gh auth login`.",
        ),
        "gh_not_authed" => (
            "GitHubにログインしていません。`gh auth login` を実行してください。",
            "Not logged in to GitHub. Run `gh auth login`.",
        ),
        "origin_exists" => (
            "すでに origin が設定されています。",
            "origin is already set.",
        ),
        "repo_created" => ("リポジトリを作りました。", "Repository created."),
        "visibility_private" => ("非公開（private）", "private"),
        "visibility_public" => ("公開（public）", "public"),
        "current_branch" => ("現在のブランチ", "Current branch"),
        "switched" => ("ブランチを作って切り替えました", "Created and switched to branch"),
        "deleted_branch" => ("ブランチを消しました", "Deleted branch"),
        "setting_saved" => ("設定を保存しました", "Saved setting"),
        "setting_lang" => ("言語", "Language"),
        "setting_path" => ("設定ファイル", "Config file"),
        "need_title" => (
            "タイトルが必要です。--title \"タイトル\" を付けてください。",
            "A title is required. Add --title \"title\".",
        ),
        "unknown_command" => ("知らないコマンドです", "Unknown command"),
        "unknown_flag" => ("知らないオプションです", "Unknown option"),
        "git_failed" => ("gitが失敗しました", "git failed"),
        "gh_failed" => ("ghが失敗しました", "gh failed"),
        _ => ("", ""),
    };
    match lang {
        Lang::Ja => ja,
        Lang::En => en,
    }
}
