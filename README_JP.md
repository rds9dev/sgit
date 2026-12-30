# sgit

[English](README.md) | 日本語

gitをもっと分かりやすくするCLI。gituiみたいなTUIが苦手な人向け。
秘密情報（.env、鍵、トークンっぽい値）を見つけたら、警告で流さず止めます。

## インストール

Linux（x86_64/aarch64）と macOS（Intel/Apple Silicon）用。`~/.local/bin/sgit` に入れて、PATHも通します（bash/zsh/fish）。
リリースに `SHA256SUMS` がある場合はチェックサムを照合します（旧リリースにはないので、404のときだけ警告して続行します。取得に失敗した場合は中止します）。

```bash
curl -fsSL https://raw.githubusercontent.com/rds9dev/sgit/main/install.sh | sh
```

中身を見てから実行したい場合はこちら:

```bash
curl -fsSL -o install.sh https://raw.githubusercontent.com/rds9dev/sgit/main/install.sh
sh install.sh
```

バージョンを指定するなら `sh install.sh v1.1.0`。インストール先を変えるなら `SGIT_INSTALL_DIR=/path/to/bin`（絶対パスのみ）。

Debian/Ubuntu（x86_64/aarch64）なら、[Releases](https://github.com/rds9dev/sgit/releases) から `.deb`（`sgit_<バージョン>_amd64.deb` または `sgit_<バージョン>_arm64.deb`）をダウンロードして:

```bash
sudo apt install ./sgit_*_amd64.deb
```

`/usr/bin/sgit` に入ります。aptでは自動更新されないので、更新したいときは新しい `.deb` を入れてください。

Windows（PowerShell。入れたあとは cmd でも使えます）:

```powershell
irm https://raw.githubusercontent.com/rds9dev/sgit/main/install.ps1 | iex
```

`%LOCALAPPDATA%\Programs\sgit` に入れて、ユーザーのPATHに追加します。バージョン固定は先に `$env:SGIT_VERSION = "v1.1.0"`。

初回実行時に、短いセットアップ対話（言語・色・自動アップデート）が英語から始まります。`sgit setup` でいつでもやり直せます。スクリプト/AIエージェントには出ません（`--json`/`--yes`/非ターミナルでは省略、`SGIT_NO_SETUP=1` で無効化）。

## 使い方

```bash
sgit go                 # 追加→チェック→コミット→push を対話で一括
sgit status             # 今の状態
sgit add                # 変更を全部追加
sgit unstage            # ステージから全部外す（ファイル指定も可）
sgit commit -m "fix"    # コミット
sgit push
sgit pull
sgit log                # 履歴（コミットID付き）
sgit log --oneline      # ID+件名のみ
sgit log --graph        # ブランチグラフ
sgit stash              # stash一覧
sgit stash push -m wip  # 変更を一時退避（-uで未追跡も）
sgit stash pop          # 戻す
sgit diff               # 差分
sgit branch             # ブランチ一覧
sgit branch feature     # 切り替え（なければ作って切り替え）
sgit branch switch feature   # 既存ブランチへ切り替え
sgit branch create feature   # 新規作成して切り替え
sgit branch delete feature   # 削除
sgit scan               # ステージ済みの秘密情報チェックだけ
sgit scan --worktree    # 作業ツリーの変更をチェック
sgit scan --history     # 全履歴をチェック
sgit scan HEAD~3..HEAD  # 指定範囲のコミットをチェック
sgit hook install       # git commit / git push 直接利用にもチェックを入れる
sgit hook uninstall
sgit doctor             # 環境・設定の診断
sgit update             # 最新版へアップデート（SHA256照合あり）
sgit update --check     # 新しい版があるかだけ確認
sgit init               # GitHubにリポジトリ作成（非公開がデフォルト）
sgit init --public      # 公開で作る（確認あり）
sgit init --push        # 作ってpushまで（push前に秘密情報チェック）
sgit pr                 # Pull Request一覧
sgit pr create          # Pull Request作成
sgit issue              # Issue一覧
sgit setting lang en    # 表示言語を英語に
sgit setting color auto # 色: auto | always | never
sgit setting auto-update on  # 自動アップデート（1日1回、裏で確認）
sgit setup              # 初回セットアップ対話
sgit completion zsh     # シェル補完: bash|zsh|fish|powershell|cmd
sgit help push          # コマンドごとの使い方
```

スクリプトやAIエージェントからは確認なし＋JSONで:

```bash
sgit go --yes -m "fix bug" --json
sgit status --json
sgit scan --staged --json
```

`--yes` がない場合、確認が必要な操作（`go`、`init`）は非対話環境ではエラーになります。`--json` だけでは確認は省略されません（確認プロンプトでJSONを壊すこともありません）。
`init` は作成前に、リポジトリ名（owner/name）・公開範囲・ghアカウント・対象フォルダを表示して確認します。`--public` の確認は既定がNoです。
エラーJSONには安定した `error_code` と `command` が付きます。`blocked` は真偽値で、秘密情報で止まったときだけ `true` です。

終了コード: 0=成功、1=失敗（キャンセル・git失敗・コンフリクト含む）、2=使い方ミス／確認が必要、3=秘密情報でブロック（大きすぎてチェックできない場合含む）、4=リポジトリ外／gh未ログイン／リモートなし。

`sgit hook install` は `pre-commit`（ステージ済み）、`commit-msg`（コミットメッセージと作者情報）、`pre-push`（pushで送る範囲とローカル・リモート両方のブランチ/タグ名）を入れます。sgit以外が入れたフックは上書きも削除もしません。`--no-verify` で回避できるので、最終防衛ではなく事故防止です。

## 秘密情報チェックの範囲

- `commit` / `go` / `scan`: ステージ済みの追加行・ファイル名、コミットメッセージ
- `push` / `go` / `init --push`: push待ちの**全コミット**を1つずつ（追加行・追加ファイル名・コミットメッセージ・作者情報）とブランチ名。ファイル名やフォルダ名自体に入った秘密も止まります。途中で消した秘密も、履歴に残っていれば止まります。タグはpushしません（`push.followTags` 設定があっても送りません）
- `pr create` / `issue create`: タイトルと本文
- `init`: リポジトリ名と説明文
- push先は `ls-remote` で実在とSHAを確認します。push先が複数ある場合は全部確認し、どれか1つでもブランチがない／ローカルの追跡情報と食い違う場合は全履歴をチェックします（originのURL変更直後やpushurlの付け替えでも、未チェックの履歴は出ません）。push先を確認できないときはpushしません。pushはチェック済みのコミットSHAをそのまま送ります
- バイナリ扱いのファイルや `-diff` 属性が付いたファイルも中身を見ます。差分が大きすぎて全部見られない場合は、安全側に倒して止まります
- 秘密ファイルを消すコミットは止めません
- マージコンフリクトが未解決の間は `go` / `commit` / `push` を止めて案内します
- 出力（エラー・成功・JSON）では、見つけた秘密っぽい値をマスクします。`sgit diff` の人間向け表示だけは自分の作業ツリーとしてそのまま出します（JSONではマスクします）

チェックを上書きしたいときだけ `--allow-secrets` を付けてください。その場合も警告が出て、JSONに `allow_secrets` と `secret_findings_bypassed`（上書きした件数）が残ります。

## 検出の限界

パターンマッチ方式なので、万能ではありません。

- プレフィックス不明でも、ランダムな高エントロピー文字列（20文字以上、大小英字+数字、エントロピー4.5bit/文字以上）は検出します。hexダイジェスト・UUID・lockfileのintegrityハッシュは通ります。分割された秘密（`"ghp_" + "xxxx"` のような連結）や符号化された秘密（base64・hex・逆順・暗号化）は検出できません
- `go --dry-run` と `scan --worktree` の作業ファイルチェックは1ファイル5MBまでです。超えたら止まります。差分チェックは1件10MB・合計32MBまでで、超えたら止まります
- UTF-16/32のファイルは、BOMがある場合と、NULの分布からUTF-16と判定できる場合にデコードしてチェックします。BOMがあってデコードできない場合は止まります。判定できないバイナリの中身までは保証しません
- すでにpush済みの履歴は通常のpushチェック対象外です（`scan --history` では見られます）。pushしてしまった秘密は、消すだけでなく失効・ローテーションしてください
- 誤検出もあります。コミットする `.sgitignore`（`path:<glob>`、`kind:<kind>:<glob>`、メッセージ/ブランチ名向けは `label:<glob>`。`*` は1セグメント内、`**` は跨ぐ）で除外できます。有効なのはステージ/コミット済みのものだけで、コミット系チェックはindex、push/履歴チェックはtipコミットから読みます（未追跡の `.sgitignore` は効きません）。`path:` ルールはファイルパスにだけ一致し、コミットメッセージには一致しません。除外件数は出力とJSON（`sgitignore_suppressed`）に必ず出ます。読めない/大きすぎるファイルは除外できません。一回だけなら本当に安全なものに限り `--allow-secrets` で上書きしてください

## 認証

トークンは持ちません。GitHub連携は `gh auth login` 済みの gh コマンドに任せます。

## 設定

`~/.config/sgit/config.toml`（`XDG_CONFIG_HOME` が絶対パスならそちら。Windowsは `%APPDATA%\sgit\config.toml`）:

```toml
lang = "ja"
color = "auto"
auto_update = false
```

`auto_update = true` にすると、1日1回まで、コマンド実行の裏で最新版を確認してアップデートします（チェックサム照合あり）。既定はオフです。

## ビルド

```bash
cargo build --release
```

リリース版は Linux x86_64/aarch64（musl）、macOS x86_64/aarch64、Windows x86_64 向けです。依存クレートはありません。`sgit update` はOS/アーキに合うアセットを選びます。

## ライセンス

MIT
