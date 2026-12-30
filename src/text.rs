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
            "秘密情報っぽいものが見つかったので止めました。",
            "Stopped: something that looks like a secret was found.",
        ),
        "secret_hint" => (
            "そのファイルを .gitignore に入れて `sgit unstage <file>` で外すか、本当に安全なら --allow-secrets を付けてください。すでにコミット済みの場合は履歴から消す必要があります。",
            "Add the file to .gitignore and unstage it with `sgit unstage <file>`, or pass --allow-secrets if it is really safe. If it is already committed, it must be removed from history.",
        ),
        "secret_file" => ("機密ファイル", "secret file"),
        "secret_value" => ("秘密情報っぽい値", "possible secret value"),
        "tracked_secret" => ("追跡済みの機密ファイル", "tracked secret file"),
        "secret_in_path" => ("ファイル名・パス内の秘密情報", "secret in file name/path"),
        "secret_hint_path" => (
            "ファイル名やフォルダ名自体に秘密情報が入っています。名前を変えてください。すでにコミット済みの場合は履歴から消す必要があります。",
            "The file or folder name itself contains a secret. Rename it. If it is already committed, it must be removed from history.",
        ),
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
            "リモート（origin）がありません。pushできません。`sgit init` でGitHubにリポジトリを作れます。",
            "No remote (origin), so nothing was pushed. Use `sgit init` to create a GitHub repo.",
        ),
        "no_remote_committed" => (
            "コミットはしましたが、リモート（origin）がないのでpushしていません。`sgit init --push` でGitHubにリポジトリを作ってpushできます。",
            "Committed, but not pushed: there is no remote (origin). Use `sgit init --push` to create a GitHub repo and push.",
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
        "switched_existing" => ("ブランチを切り替えました", "Switched to branch"),
        "unstaged_files" => ("ステージから外しました。", "Unstaged."),
        "detached_head" => (
            "detached HEAD状態です（ブランチにいません）。`sgit branch <name>` でブランチを作ってからpushしてください。",
            "Detached HEAD: you are not on a branch. Create one with `sgit branch <name>` before pushing.",
        ),
        "head_changed" => (
            "チェック中にHEADが変わったので止めました。もう一度実行してください。",
            "HEAD changed during the secret check, so this was stopped. Please run it again.",
        ),
        "invalid_branch" => ("そのブランチ名は使えません", "Invalid branch name"),
        "branch_not_found" => ("そのブランチはありません", "Branch not found"),
        "branch_exists" => ("そのブランチはすでにあります", "Branch already exists"),
        "need_yes" => (
            "確認が必要ですが、対話できない環境です。--yes を付けてください。",
            "Confirmation is required but this is not an interactive terminal. Pass --yes.",
        ),
        "usage_error" => ("使い方の間違いです", "Usage error"),
        "scan_failed" => (
            "秘密情報チェックに失敗したので止めました（安全側に倒します）。",
            "The secret check failed, so this was stopped to be safe.",
        ),
        "scan_too_large" => ("大きすぎてチェックできません", "too large to scan"),
        "public_confirm" => (
            "公開（public）リポジトリとして作ります。誰でも見られます。いいですか？ [y/N] ",
            "Create this as a public repository? Anyone will be able to see it. [y/N] ",
        ),
        "go_confirm_push_only" => (
            "push待ちのコミットをpushしますか？ [Y/n] ",
            "Push the waiting commits? [Y/n] ",
        ),
        "need_commit" => (
            "まだコミットがありません。先に `sgit go` か `sgit commit` でコミットしてください。",
            "There are no commits yet. Commit first with `sgit go` or `sgit commit`.",
        ),
        "cancelled_staged" => (
            "やめました。追加済みの変更はステージに残っています（`sgit unstage` で外せます）。",
            "Cancelled. Staged changes remain staged (undo with `sgit unstage`).",
        ),
        "committed_not_pushed" => (
            "コミットは済んでいますが、pushは止めました。",
            "The commit was made, but the push was stopped.",
        ),
        "deleted_branch" => ("ブランチを消しました", "Deleted branch"),
        "setting_saved" => ("設定を保存しました", "Saved setting"),
        "setting_lang" => ("言語", "Language"),
        "setting_path" => ("設定ファイル", "Config file"),
        "need_title" => (
            "タイトルが必要です。--title \"タイトル\" を付けてください。",
            "A title is required. Add --title \"title\".",
        ),
        "unknown_command" => ("知らないコマンドです", "Unknown command"),
        "did_you_mean" => ("もしかして", "Did you mean"),
        "see_help" => ("詳しくは: sgit help", "See: sgit help"),
        "unknown_flag" => ("知らないオプションです", "Unknown option"),
        "secret_hint_tracked" => (
            "追跡済みの機密ファイルです。リポジトリから消して履歴も書き換えるか、本当に安全なら --allow-secrets を付けてください。すでにpush済みなら、その秘密は失効・ローテーションしてください。",
            "This is a tracked secret file. Remove it from the repository and rewrite history, or pass --allow-secrets if it is really safe. If it was already pushed, revoke/rotate the secret.",
        ),
        "secret_hint_value" => (
            "値そのものを消して、環境変数などに移してください。本物の秘密なら失効・ローテーションもしてください。本当に安全なら --allow-secrets を付けられます。",
            "Remove the value itself and move it to an environment variable or similar. If it is a real secret, revoke/rotate it too. Pass --allow-secrets only if it is really safe.",
        ),
        "secret_hint_message" => (
            "コミットメッセージ／ブランチ名／リポジトリ名に秘密っぽい文字列が入っています。名前やメッセージを変えてください（コミット済みなら履歴の書き換えが必要です）。",
            "A commit message, branch name or repository name contains something secret-shaped. Rename it or edit the message (rewriting history if already committed).",
        ),
        "secret_hint_file" => (
            "そのファイルを .gitignore に入れて `sgit unstage <file>` で外すか、削除してください。本当に安全なら --allow-secrets を付けられます。",
            "Add the file to .gitignore and unstage it with `sgit unstage <file>`, or delete it. Pass --allow-secrets only if it is really safe.",
        ),
        "secret_hint_too_large" => (
            "大きすぎて全部チェックできないので止めました。ファイルを分割するか、.gitignore に入れてください。",
            "Stopped because this is too large to check completely. Split the file or add it to .gitignore.",
        ),
        "allow_secrets_warning" => (
            "警告: --allow-secrets により秘密情報チェックを上書きして進めます。",
            "Warning: proceeding with --allow-secrets, overriding the secret check.",
        ),
        "unmerged" => (
            "マージコンフリクトが未解決です。コンフリクトを直して `sgit add <file>` で解決済みにしてから、もう一度実行してください。",
            "There are unresolved merge conflicts. Fix the conflicts, mark them resolved with `sgit add <file>`, then run this again.",
        ),
        "conflicted" => ("コンフリクト中", "Conflicted"),
        "init_confirm" => (
            "この内容でGitHubにリポジトリを作りますか？ [Y/n] ",
            "Create this GitHub repository? [Y/n] ",
        ),
        "init_confirm_public" => (
            "公開（public）リポジトリとして作ります。誰でも見られます。いいですか？ [y/N] ",
            "Create this as a public repository? Anyone will be able to see it. [y/N] ",
        ),
        "init_repo" => ("リポジトリ", "Repository"),
        "init_visibility" => ("公開範囲", "Visibility"),
        "init_account" => ("ghアカウント", "gh account"),
        "init_root" => ("対象フォルダ", "Folder"),
        "init_root_warning" => (
            "注意: 今いるフォルダではなく、リポジトリのルートが対象です。",
            "Note: the repository root, not the current folder, is the target.",
        ),
        "init_created_not_pushed" => (
            "リポジトリは作りましたが、pushは止めました。",
            "The repository was created, but the push was stopped.",
        ),
        "behind_hint" => (
            "リモートの方が進んでいます。`sgit pull` してください。",
            "The remote is ahead. Run `sgit pull`.",
        ),
        "untracked_not_shown" => (
            "未追跡ファイルは差分に含まれません",
            "Untracked files are not included in the diff",
        ),
        "push_destination_unverified" => (
            "push先を確認できなかったので止めました（ネットワークや認証を確認してください）。",
            "Stopped because the push destination could not be verified (check network/auth).",
        ),
        "git_failed" => ("gitが失敗しました", "git failed"),
        "gh_failed" => ("ghが失敗しました", "gh failed"),
        "scan_clean" => ("秘密情報は見つかりませんでした。", "No secrets found."),
        "hook_installed" => ("フックを入れました", "Installed hooks"),
        "hook_removed" => ("フックを外しました", "Removed hooks"),
        "hook_foreign" => (
            "sgitが入れたものではないフックがあるので触りません",
            "A hook not installed by sgit exists; leaving it alone",
        ),
        "hook_none" => ("sgitのフックは入っていません。", "No sgit hooks installed."),
        "hook_note" => (
            "git commit / git push を直接使ってもチェックが走ります（--no-verify で回避できます）。",
            "Plain `git commit` / `git push` are checked too (--no-verify bypasses this).",
        ),
        "doctor_ok" => ("問題ありません。", "All good."),
        "doctor_problems" => ("直した方がいい点があります。", "Some things need attention."),
        "update_current" => ("最新です", "Up to date"),
        "update_done" => ("アップデートしました", "Updated"),
        "update_failed" => ("アップデートに失敗しました", "Update failed"),
        "update_available" => ("新しいバージョンがあります", "A new version is available"),
        "setting_auto_update" => ("自動アップデート", "Auto update"),
        "on" => ("オン", "on"),
        "off" => ("オフ", "off"),
        "setting_color" => ("色", "Color"),
        "high_entropy" => ("ランダムな文字列（秘密情報かも）", "high-entropy string (possible secret)"),
        "sgitignore_suppressed" => (
            ".sgitignore により除外された検出",
            "findings suppressed by .sgitignore",
        ),
        "setup_done_msg" => ("セットアップ完了", "Setup complete"),
        "setup_need_terminal" => (
            "セットアップは対話ターミナルで実行してください（--yes でデフォルト保存もできます）。",
            "Run setup in an interactive terminal (or pass --yes to save defaults).",
        ),
        "stash_saved" => ("stashしました。", "Stashed."),
        "stash_empty" => ("stashはありません。", "No stashes."),
        "stash_nothing" => ("stashする変更がありません。", "Nothing to stash."),
        "stash_popped" => ("stashを戻しました。", "Stash popped."),
        "stash_applied" => ("stashを適用しました。", "Stash applied."),
        "stash_dropped" => ("stashを消しました", "Dropped stash"),
        "stash_drop_confirm" => (
            "このstashを消しますか？ 元に戻せません。 [y/N] ",
            "Drop this stash? This cannot be undone. [y/N] ",
        ),
        _ => ("", ""),
    };
    match lang {
        Lang::Ja => ja,
        Lang::En => en,
    }
}
