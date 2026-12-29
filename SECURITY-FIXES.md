# セキュリティ修正の記録

監査で見つかった問題への対応状況。悪用手順は書かない。

## 未リリース（0.2.0後の追加レビュー対応）

タグ／リリースはまだ打っていない。以下はmainに入った分。

### 対応済み

- push先の実在検証: `push` / `go` / `init --push` は、実際のpush先（pushurl・pushInsteadOf込みで `remote get-url --push`）を `ls-remote` で確認する。push先ブランチがない、またはSHAがローカルのremote-trackingと食い違う場合は全履歴をスキャンする。確認できない場合はpushしない。pushはスキャン済みコミットSHAをrefspecに使うので、スキャン後に作られたコミットは送られない。`init --push` は作成後に再スキャンしてからpushする（ghの `--push` は使わない）。
- プレースホルダ判定の厳格化: `test-<実秘密>` / `your-<実秘密>` / `$<実秘密>` / `config.<実秘密>` のような前方一致の回避は通らない。全体が定型文（your-token、test-key、example-password等）か、環境変数・設定参照の形（`${API_KEY}`、`$API_KEY`、`config.api_key`）のときだけプレースホルダ扱い。
- トークン境界の緩和: `xghp_...` のように英数字1文字がくっついても検出する。特徴的なプレフィックスは語中でも検出する（`task-...` のような誤検出は避ける）。
- UTF-16/32: BOM、またはNUL分布から判定できるUTF-16はデコードしてスキャンする。差分内のUTF-16内容もスキャンする。BOMがあってデコードできない場合はブロックする。
- マスクの共通化: 出力マスクはスキャンと同じパターン集を使う。webhookパス中のトークン、`access_token=` 等のクエリ、Bearer/Basic、JWT、AKIA/ASIA、代入値、URL内認証情報をマスクする。成功出力（コミットメッセージ・log・ブランチ名・ファイル名リスト等）にも適用する。ANSI/OSCエスケープは除去する（diffの色だけ残す）。
- config: 既存configの読取失敗（NotFound以外）では保存を中止し、空で上書きしない。tmpファイル名は予測不能にした。
- ブランチ名・リポジトリ名もスキャン対象。`init` は作成前にowner/name・公開範囲・ghアカウント・対象フォルダを表示して確認する（publicは既定No）。`--public --private` 同時指定はexit 2。`git init` 等の副作用は検証・確認の後。リポジトリルート≠cwdのときは警告し、対象はルートにする。
- 確認プロンプト: `--json` 時はプロンプトを出さず確認必須エラー（JSONを壊さない）。stdoutが非TTYでも確認不可。プロンプトはstderrへ。
- fail-openの除去: `ok()` 系ヘルパを廃止し、「不在」と「git失敗」を区別してスキャン経路で伝播する。`repo_root` は「not a git repository」のときだけリポジトリ外扱い（bare・所有権エラー等はエラー）。
- マージコンフリクト中は `go` / `commit` / `push` と、引数なし `add`（全解決扱いになるため）を止めて案内する。`status` にコンフリクト一覧を出す。
- `install.sh`: チェックサム取得は404のときだけ警告して続行し、それ以外（5xx・ネットワーク等）は中止。stagingは `mktemp`。
- 差分パース: `+++` ヘッダはヘッダ領域でのみ判定する（追加行 `++password=...` の回避不可）。引用パスをデコードする。`\ No newline` で行番号を進めない。
- 代入キー拡充: 複数形、passphrase、pwd、db_pass、session_cookie、webhook_url、型注釈（`password: str =`）、添字（`config["password"] =`）、XML要素、Basic認証、Authorizationヘッダ。逆に public_key / sort_key / cache_key / password_hash 等の誤検出は除外。
- ファイル名判定: `.bak` 等を剥がして再判定。`client_secret_*.json`、`auth.json`、`*.p8`、`*.asc` 等を追加。`id_` は既知の鍵名に絞り、`id_card.png` 等は誤検出しない。
- パターン追加: `hf_`、`ya29.`、`gsk_`、`xai-`、`sk_test_` 等、Discord `/api/v10/webhooks/`、Slack webhook、Bearer/Basic（大文字小文字問わず）。
- 終了コード: 3は秘密ブロックとtoo-largeのみ。git失敗・スキャン失敗は1。`go --dry-run` はコミットメッセージもスキャンする。JSONの `blocked` は真偽値に統一し、エラーには `error_code` が付く。`--allow-secrets` 時は警告＋JSONに `allow_secrets` / `secret_findings_bypassed` が残る。
- `go` で変更がなくても、push待ちがあればpushし、リモートがなければその旨を案内して非0で終わる（「変更なし」で成功にしない）。
- 非UTF-8引数はpanicせずexit 2。
- `diff` は未追跡ファイルの件数と一覧を併記する。JSONのdiffはマスクする。
- READMEに検出限界（分割・符号化・5MB上限・UTF-16対応範囲）を明記。ブロック時の案内は状況別（追跡済み／値／メッセージ・名前／too-large）。

### 判断事項

- `init` はprivateでも確認必須にした（外部にリポジトリを作る操作のため）。スクリプトからは `--yes` が必要。ghアカウントが取得できない場合は作成前に中止する。
- push先を `ls-remote` で確認できない（オフライン等）場合はpushしない。`go` ではコミット済みの旨を表示して止まる。
- 人間向け `sgit diff` は自分の作業ツリーとしてマスクしない（OSC等のエスケープは除去）。JSONのdiffはマスクする。
- チェックサムなし旧リリースの続行は404のときだけに狭めた（0.2.0の判断を変更）。
- バージョンは上げていない（タグ／リリース時に上げる）。

### 未対応・既知の限界

- 分割・符号化（base64・hex・逆順・暗号化）された秘密、未知形式の秘密は検出できない。
- UTF-16判定できないバイナリの中身は保証しない。
- 非UTF-8のファイル名はlossy変換される場合がある。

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
