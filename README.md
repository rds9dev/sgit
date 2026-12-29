# sgit

gitをもっと分かりやすくするCLI。gituiみたいなTUIが苦手な人向け。
秘密情報（.env、鍵、トークンっぽい値）を見つけたら、警告で流さず止めます。

## インストール

Linux（x86_64）用。`~/.local/bin/sgit` に入れて、PATHも通します。

```bash
curl -fsSL https://raw.githubusercontent.com/rds9dev/safe-git-push/main/install.sh | sh
```

中身を見てから実行したい場合はこちら:

```bash
curl -fsSL -o install.sh https://raw.githubusercontent.com/rds9dev/safe-git-push/main/install.sh
sh install.sh
```

バージョンを指定するなら `sh install.sh v0.1.0`。

## 使い方

```bash
sgit go                 # 追加→チェック→コミット→push を対話で一括
sgit status             # 今の状態
sgit add                # 変更を全部追加
sgit commit -m "fix"    # コミット
sgit push
sgit pull
sgit log                # 履歴（コミットID付き）
sgit diff               # 差分
sgit branch             # ブランチ一覧
sgit branch feature     # 作って切り替え
sgit init               # GitHubにリポジトリ作成（非公開がデフォルト）
sgit init --public      # 公開で作る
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

終了コード: 0=成功、1=失敗、2=使い方ミス、3=秘密情報でブロック、4=リポジトリ外／gh未ログイン。

## 認証

トークンは持ちません。GitHub連携は `gh auth login` 済みの gh コマンドに任せます。

## 設定

`~/.config/sgit/config.toml`:

```toml
lang = "ja"
```

## ビルド

```bash
cargo build --release
```

リリース版は x86_64-unknown-linux-musl の静的バイナリです。

## ライセンス

MIT
