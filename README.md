# sgit

gitをもっと分かりやすくするCLI。gituiみたいなTUIが苦手な人向け。
秘密情報（.env、鍵、トークンっぽい値）を見つけたら、警告で流さず止めます。

## インストール

Linux（x86_64）用。`~/.local/bin/sgit` に入れて、PATHも通します。
リリースに `SHA256SUMS` がある場合はチェックサムを照合します（旧リリースにはないので、その場合は警告して続行します）。

```bash
curl -fsSL https://raw.githubusercontent.com/rds9dev/safe-git-push/main/install.sh | sh
```

中身を見てから実行したい場合はこちら:

```bash
curl -fsSL -o install.sh https://raw.githubusercontent.com/rds9dev/safe-git-push/main/install.sh
sh install.sh
```

バージョンを指定するなら `sh install.sh v0.2.0`。インストール先を変えるなら `SGIT_INSTALL_DIR=/path/to/bin`（絶対パスのみ）。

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
sgit diff               # 差分
sgit branch             # ブランチ一覧
sgit branch feature     # 切り替え（なければ作って切り替え）
sgit branch switch feature   # 既存ブランチへ切り替え
sgit branch create feature   # 新規作成して切り替え
sgit branch delete feature   # 削除
sgit init               # GitHubにリポジトリ作成（非公開がデフォルト）
sgit init --public      # 公開で作る（確認あり）
sgit init --push        # 作ってpushまで（push前に秘密情報チェック）
sgit pr                 # Pull Request一覧
sgit pr create          # Pull Request作成
sgit issue              # Issue一覧
sgit setting lang en    # 表示言語を英語に
```

スクリプトやAIエージェントからは確認なし＋JSONで:

```bash
sgit go --yes -m "fix bug" --json
sgit status --json
```

`--yes` がない場合、確認が必要な操作（`go`、`init --public`）は非対話環境ではエラーになります。`--json` だけでは確認は省略されません。
エラーJSONには安定した `error_code` と `command` が付きます。

終了コード: 0=成功、1=失敗（キャンセル含む）、2=使い方ミス／確認が必要、3=秘密情報でブロック、4=リポジトリ外／gh未ログイン／リモートなし。

## 秘密情報チェックの範囲

- `commit` / `go`: ステージ済みの追加行・ファイル名、コミットメッセージ
- `push` / `go` / `init --push`: push待ちの**全コミット**を1つずつ（追加行・追加ファイル名・コミットメッセージ）。途中で消した秘密も、履歴に残っていれば止まります
- `pr create` / `issue create`: タイトルと本文
- `init`: 説明文
- バイナリ扱いのファイルや `-diff` 属性が付いたファイルも中身を見ます。差分が大きすぎて全部見られない場合は、安全側に倒して止まります
- 秘密ファイルを消すコミットは止めません

チェックを上書きしたいときだけ `--allow-secrets` を付けてください。

## 認証

トークンは持ちません。GitHub連携は `gh auth login` 済みの gh コマンドに任せます。

## 設定

`~/.config/sgit/config.toml`（`XDG_CONFIG_HOME` が絶対パスならそちら）:

```toml
lang = "ja"
```

## ビルド

```bash
cargo build --release
```

リリース版は x86_64-unknown-linux-musl の静的バイナリです。依存クレートはありません。

## ライセンス

MIT
