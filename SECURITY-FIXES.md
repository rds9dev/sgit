# セキュリティ修正の記録

監査で見つかった問題への対応状況。悪用手順は書かない。

## 0.2.0

### 対応済み

- push前の履歴スキャン: `push` / `go`（push待ちだけの経路も）/ `init --push` で、push待ちの全コミットを1つずつスキャンする（追加行・追加ファイル名・コミットメッセージ）。最終状態だけを見る net diff はやめた。`init --public` は確認必須（`--yes` で省略可、非対話で `--yes` なしはエラー）。
- ブランチ名: push は `refs/heads/<branch>:refs/heads/<branch>` の明示 refspec。`-` で始まる名前は拒否。detached HEAD は専用エラー。
- オプション検証: `--dry-run` などコマンド専用オプションの誤用、余分な位置引数、未知のサブコマンド（`setting` 含む）は exit 2。パースエラーも `--json` 時は JSON。
- diff取得: `--text --no-textconv --no-ext-diff` を付け、バイナリ扱いや `-diff` 属性で中身を隠せないようにした。差分が上限（1件10MB / 合計32MB）を超えたらブロックする（fail-closed）。
- スキャン系の git 失敗は成功に化けさせず、ブロック／エラーにする。`log` / `diff` / `branch` の失敗も同様。
- 確認の省略は `--yes` のみ。`--json` や非TTYは暗黙の yes にしない。確認プロンプトで EOF は No。キャンセルは非0。`go` でリモートがない場合も非0（コミット済みならその旨を表示）。
- 秘密パターンの拡充: Discord bot token / webhook、Stripe（`sk_live_` / `rk_live_` / `whsec_`）、JWT、URL内認証情報、Telegram、npm、SendGrid、GitHub（`ghu_` / `ghs_` / `ghr_`）、Slack（`xapp-` 等）、AWS（`ASIA`）。代入形式は `token` 単体・`*_token` / `*_key` / `*_secret` / `*_password` 等のキー、JSON形式、未クォート値（YAML / .env形式）、`:=`、バッククォートに対応。プレースホルダ判定は値全体で行い、部分一致での回避はできない。プレフィックスは語境界を見て誤検出を避ける。
- ファイル名パターンの拡充: `.envrc`、`*.env`、`secrets.yaml` / `secrets.json`、`credentials.yml`、`service_account.json`、`firebase-adminsdk-*.json`、`.git-credentials`、`.pgpass`、`.htpasswd`、`.pypirc`、`kubeconfig`、`terraform.tfstate` / `*.tfvars`、`*.ppk` / `*.kdbx` / `*.ovpn`、`id_*` 全種。秘密ファイルの削除コミットはブロックしない。追跡ファイル一覧はサブディレクトリからでもリポジトリ全体を見る。status は `--porcelain -z` でパースする。
- メッセージ類のスキャン: コミットメッセージ、PR/Issue のタイトル・本文、リポジトリ説明文。git/gh のエラー表示では URL 内認証情報と既知トークン形式をマスクし、制御文字を除去する。
- config: `HOME` / `XDG_CONFIG_HOME` は絶対パスのみ採用。symlink 越しに上書きしない。0600、既存の他行を保持、アトミック書き込み。
- `install.sh`: バージョン形式の検証（`vX.Y.Z` 系のみ）、`SGIT_INSTALL_DIR` の検証（絶対パス、シェルで意味を持つ文字を拒否）、tar メンバーの検証（想定ファイルのみ、symlink / `..` 拒否）、curl は https のみ＋タイムアウト、OS チェック、宛先 symlink 拒否＋アトミック配置、チェックサム照合（不一致は中止）。
- GitHub Actions: CI は `permissions: contents: read`、`persist-credentials: false`、`--locked`。リリースはビルド／リリースのジョブ分割で権限を最小化し、`cargo test` とタグ／`Cargo.toml` バージョン一致チェック、`SHA256SUMS` の添付を行う。アクションは全てコミットSHAに固定した（2026-12-29 時点の最新リリース）。
- その他: `add` で秘密をステージした場合は JSON に `blocked: true` を明示。`GIT_DIR` 系・`GH_REPO` などの環境変数を子プロセスから除去。`add` / `unstage` は `--literal-pathspecs`。

### 判断事項

- チェックサムがない旧リリース: `install.sh` は警告して続行する。理由: 旧バージョン指定インストールを壊さないため。GitHub への HTTPS 接続自体は検証されており、署名なしチェックサムは改竄対策としては限定的。`SHA256SUMS` があるのに一致しない場合は必ず中止する。
- `add` 自体はブロックしない（ステージはローカル操作）。JSON の `blocked` と警告で知らせ、`commit` / `push` で止める。
- 追跡済み秘密ファイルが HEAD にある場合、無関係なコミットも止まる。削除コミットだけは通る。

### 未対応・既知の限界

- パターンマッチ方式のため、未知形式の秘密や分割・符号化された秘密は検出できない。
- マージコミットは第一親との差分で見る。マージで持ち込まれた内容は、元のコミットが push 待ちならそちらで検出される。
- すでに push 済みの履歴はスキャン対象外（push 済みの秘密は失効・ローテーションが必要）。
- チェックサムは署名ではない。リリース自体の信頼は GitHub アカウントの保護に依存する。
- Windows / macOS / ARM 向けバイナリはない。
