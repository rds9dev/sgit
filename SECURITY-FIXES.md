# セキュリティ修正の記録

監査で見つかった問題への対応状況。悪用手順は書かない。

## 未リリース（v1.0.0開発分）

タグ／リリースはまだ打っていない（yutoレビュー後）。

- 初回セットアップ対話（`sgit setup`、初回実行時に自動）: 英語から始まり、言語（en/ja）・色（auto/always/never、色見本付き）・自動アップデートを選ぶ。設定は1回の書き込みで保存（途中失敗で半端な設定を残さない）。`--json`/`--yes`/非ターミナルでは自動実行しない（エージェント・スクリプトを止めない）。`SGIT_NO_SETUP=1` で無効化。既存設定がある利用者は再プロンプトされない。
- マルチプラットフォーム配布: Linux x86_64/aarch64（musl）、macOS x86_64/aarch64、Windows x86_64 の5アセットを matrix ビルドし、SHA256SUMS は全アセット分を1ファイルにまとめる。タグが main の祖先か・バージョン一致かの検証は verify ジョブに分離。CIも ubuntu/macos/windows でテスト。`sgit update` と `install.sh`（Linux/macOS）・`install.ps1`（Windows）はOS/アーキに合うアセットを選び、チェックサム照合・tarメンバー検証は従来通り。Windowsの設定は `%APPDATA%\sgit\config.toml`、実行中exeの置換は退避→入替、フック内パスは `/` 区切りに変換。
- シェル補完 `sgit completion bash|zsh|fish|powershell|cmd`: cmd.exe にはプログラム補完がないため、cmd向け出力は doskey ショートカットのみで、その旨を明記（実補完はPowerShell）。
- `sgit help <command>` / `sgit <command> --help`: コマンド別ヘルプ（英/日）。未知トピックは exit 2。
- エントロピー検出: 既知プレフィックスがなくても、20文字以上・大小英字+数字・シャノンエントロピー4.5bit/文字以上・母音率が英語識別子らしくない文字列を検出する。hexダイジェスト（上限4.0bit）・UUID・lockfile integrity・data URI は除外。検出spanとマスクspanは同一関数を共有し、検出＝マスクを維持。大小英字を含まない未知形式（小文字+数字のみ等）は依然検出できない（誤検出回避とのトレードオフ）。
- `.sgitignore`: `path:<glob>` / `kind:<kind>:<glob>` で誤検出を除外。未知ディレクティブは無効（fail-closed）、`scan_failed`/`scan_too_large` は除外不可。除外は無言ではなく、件数を人間向け出力とJSON（`sgitignore_suppressed`）に必ず出す。doctorがルール数・無効行数を報告する。リポジトリにコミットされるファイルなので、除外の追加自体が差分として見える。
- `sgit log --oneline/--graph`、`sgit stash push|list|pop|apply|drop|show`: stash参照は `stash@{数字}` のみ許可（オプション注入不可）、dropは確認必須（既定No）、stashメッセージは秘密チェック、showのdiffはマスク表示。

### v1.0.0候補 総合レビュー（DeepSeek max）対応済み

- `.sgitignore` は作業ツリーから読まない。コミット系チェックはindex、push/履歴/範囲チェックはtipコミットから読む（未追跡ファイルで全スキャンを回避できない）。symlink/gitlink/コンフリクト状態の `.sgitignore` はルールなし（fail-closed）。doctorは不在/0ルール/未ステージを区別して常に報告する。
- `path:` ルールは実ファイルパスにだけ一致する（`path:*` でコミットメッセージを黙らせられない）。ラベル（コミットメッセージ・ブランチ名・作者）の除外は `label:<glob>` か明示的な `kind:` ルールのみ。全スキャン経路でフィルタ方針を統一した。
- 除外件数は成功時も含め全スキャン系コマンドの人間向け出力とJSON（`sgitignore_suppressed`）に必ず出す。同一findingの重複スキャンは1件として数える。
- マスク処理が未閉鎖引用符（don't等）で打ち切られない。代入検出・三重クォート判定も同様に継続する。
- エントロピー検出の除外はspan単位（SRI値そのもの・integrityキー値・data URIペイロードのみ）。integrity等を含む行の無関係な秘密は検出・マスクされる。
- フック保護: lstatでsymlink/ディレクトリ/特殊ファイルは読まずにforeign扱い、読み取りエラー・非UTF-8もforeign（上書き・削除しない）。sgit製判定は生成ヘッダ（shebang+マーカー+バージョン行、旧形式は生成本文）の署名一致のみ。`commit-msg` フックを追加し、メッセージと作者情報を検査。pre-pushはref名（ブランチ/タグ）も検査する。hook JSONは操作後の状態を返す。
- update: プレリリース比較をsemver規則に（rc.10 > rc.2）、タグURLは `https://github.com/rds9dev/sgit/releases/tag/` の完全一致のみ、バージョン文字列の文字種を制限（URL/端末注入不可）、SHA256SUMSの不正行はスキップし矛盾する重複は拒否、`update --check <version>` はusageエラー。tarの名前/型リスト件数一致と重複メンバーも検証する。
- `install.ps1` にtarメンバー型検証（`tar -tvzf`）と抽出後・宛先のsymlink/reparse point拒否を追加し、install.sh/updateと揃えた。`install.sh` はカスタムインストール先のPATH判定とバージョン形式検証（1.2.3abc拒否）を修正。
- `sgit branch delete|switch|create`（名前なし）と `branch -d`（名前なし）はusageエラー（同名ブランチを作らない。作るなら `branch create -- delete`）。
- `sgit setup --yes` はTTYでも対話しない。`--lang` 指定時は言語質問を省略し、非対話setupは既存設定（lang/color/auto_update）を保持する。対話の既定値も既存設定に従う。
- 言語フォールバック: SGIT_LANG → config → LC_ALL → LC_MESSAGES → LANG → 英語（LANG未設定で日本語にならない）。
- シェル補完: グローバルオプションがコマンドより前でもサブコマンド補完が効く。fish/PowerShellに setting/pr/issue/add/unstage と `--lang` 値補完を追加。
- `--json` はヘルプでもJSONを返す。ls-remoteには `--` を付け、`-` 始まりのpush URLは拒否する。
- 最適化: scan_commitsは親・メッセージ・作者情報を一括取得（コミットごと5プロセス→差分2プロセス）し、差分スキャンを並列化（合計32MB予算はアトミックに共有、超過はfail-closed）。globはDP化（指数バックトラックなし）。作業ツリースキャンも並列化。statusのgit呼び出しを削減。

### 判断事項（v1.0.0候補レビュー）

- 旧形式フック（バージョン行なし）は、生成本文（scan行）まで一致する場合のみsgit製として認識する。マーカー文字列だけを含む外国製フックはforeignとして残るため、旧sgitフックを手で編集していた場合は手動削除が要る。
- `.sgitignore` の変更はステージして初めてコミット系チェックに効く。push/履歴ではtipコミットの版が効くため、ルール追加と対象ファイルは同じコミットに入れるのが確実。
- `sgit update <version>` のダウングレード許可は従来通り（明示指定時のみ）。

### v1.0.0候補 再レビュー（low）残り6件 対応済み

- pre-pushフックはlocal_refだけでなくremote_ref（実際に公開される名前）も検査する。`sgit scan --ref` は複数指定可能。フック版は3に上げ、旧版（2/legacy）フックはinstallで更新される。
- commit-msgフックはメッセージファイルをrawのまま検査する。cleanupモードをフックから確定できず、`git commit -m '# <秘密>'` のようなコメント行形式の秘密が残るため、コメント行・scissors以降も含めてfail-closedに倒した（エディタのテンプレートコメントや `commit -v` の差分に秘密形の文字列があると止まる場合がある）。
- `sgit doctor` は作業ツリーの `.sgitignore` をlstatで通常ファイル・65,536バイト以下のときだけ読み、読み自体も上限付き。symlink（/dev/zero等）・特殊ファイル・過大・非UTF-8は読まずに警告する。
- 差分取得はstdoutを逐次読みし、1件10MB・合計32MBの上限を到達時点で判定して子プロセスをkillする（上限チェック前に全出力をバッファしない）。合計予算は保持前にチャージするため、並列スキャンでも保持する差分バイトは合計予算以内（別途、スレッドごとに読みチャンクと上限付きstderr先頭64KiB）。バッファはreserve_exactで伸ばしVec倍増による一時的な約2倍保持を避け、文字列化はNUL除去をin-place・有効UTF-8は確保を再利用する（無効UTF-8のlossy変換だけ保持量以下のコピーが一時的に増える）。
- 対称レンジ `A...B` は `B..A`（tip Aのルール）と `A..B`（tip Bのルール）に分けて検査する。片側tipの `.sgitignore` がもう片側の秘密を抑止しない。範囲のtipはSHAに解決して固定する（rev-list順序＝コミット日時に依存しない）。
- sgit製フック判定は生成テンプレート全体の完全一致のみ（既知バージョン行 2/3 またはlegacy＋その版が生成した本文ちょうど）。ヘッダをコピーして独自処理を足したフック、未知バージョン、版と本文の組み合わせ違いはforeignとして上書き・削除しない。手編集したsgitフックは手動削除が要る。

### v1.0.0候補 再々レビュー（low）軽微2件 対応済み

- 対称レンジ `A...B` の合計32MB予算は両側で共有する（片側ごとに新しい予算を作ると1コマンドで最大64MB受理してしまうため）。予算はコマンド単位で1つ作り、`scan_commits` の各部分へ同じものを渡す。
- `capped_diff` の一時保持を整理: バッファはreserve_exactで伸ばす（Vec倍増で一時的に約2倍にならない）、NUL除去はin-place、有効UTF-8の文字列化は確保を再利用する。無効UTF-8のlossy変換だけ保持量以下のコピーが一時的に増える点と、スレッドごとの読みチャンク・stderr先頭64KiBをドキュメントに明記した。

## v0.3.0（659bdb2、タグ未発行のままv1.0.0へ統合予定）

- `sgit scan`（--staged/--worktree/--history/<rev-range>）: チェックだけを単体実行できる。範囲指定は検証してから rev-list に渡し、オプション注入はできない。見つかれば exit 3。
- `sgit hook install/uninstall`: pre-commit（ステージ済み）と pre-push（送る範囲ちょうど）を入れる。sgit以外が入れたフックは上書き・削除しない。symlinkのフックも触らない。hooksPathがディレクトリでない場合は止める。--no-verify で回避可能な点はREADMEに明記。
- `sgit doctor`: git/gh/リポジトリ/origin（push先全部・マスク済み）/followTags/フック/設定を診断。ネットワークには出ない（gh auth status のローカル確認のみ）。
- `sgit update`: GitHub Releases から取得し、SHA256SUMS と照合してから置換する。照合できない・一致しない場合は入れない。tarの中身は想定ファイルのみ許可（install.sh と同じ）。最新版判定は releases/latest のリダイレクト（APIレート制限回避）。
- 自動アップデート: `auto_update = true`（既定オフ）のときだけ、1日1回まで裏で `sgit update` を実行する。前景コマンドはネットワークを待たない。
- リポジトリ名を safe-git-push から sgit へ追随（Cargo.toml / install.sh / README）。READMEは英語を正とし、日本語版 README_JP.md と相互リンク。

## 未リリース（0.2.0後の追加レビュー対応）

タグ／リリースはまだ打っていない。以下はmainに入った分。

### 追加レビュー第3回（DeepSeek）対応済み

- 複数push URL: `remote get-url --push --all` で全push先を取得し、全先を `ls-remote` で確認する。増分スキャンは全先がローカルのremote-trackingと一致したときだけ。どれか1つでもブランチ不在・不一致なら全履歴をスキャンし、どれか1つでも確認できなければpushしない。
- タグ: pushは `--no-follow-tags --no-mirror --no-tags` 明示。`push.followTags=true` や `remote.origin.mirror` があっても、スキャンしていないタグ等のrefは送らない。
- Unicode小文字化のバイト長変化（U+0130等）で認証ヘッダ検出・マスクがずれる問題: オフセットを使う検索は全てASCII小文字化に変更（Discord webhookのpanic経路含む）。
- マスクの追従: 代入のセパレータ解析と値スパンをスキャナと共通化。型注釈・Go/Java宣言・文字列プレフィックス（f/rb/r#""#）・三重クォート・`.=`・YAMLブロックスカラー・Digest認証もマスクする。`out::clean` は sanitize→mask の順にし、制御文字除去で再結合したトークンもマスクする。
- ファイル名・作者情報: パス全体（ディレクトリ名含む）を秘密値スキャンし `secret_in_path` としてブロック。push待ちコミットの author/committer 名・メールもスキャンする。
- プレースホルダ: 引用リテラル `"config.<秘密>"` / `"$<秘密>"` はコード参照として扱わず、尾部が明らかに名前（config.api_key、$API_KEY）のときだけ例外。単一ケースの長い英数字列（config.deadbeef1234567890、config.AAAA…）も名前扱いしない。繰り返し文字（aaaaaaaa）はプレースホルダにしない（xxxx/****/0000のみ）。
- パターン追加: YAMLブロックスカラー（複数行）、三重クォート複数行、接続文字列（connection_stringキー＋引用内のAccountKey=/Password=再帰スキャン）、パスワードなしURL userinfoのトークン、Digest/Proxy-Authorization、example/localhostホストでも実パスワードは検出（プレースホルダ値のみ除外）、GitLab/Notion/Docker/Linear等のトークンプレフィックス。
- TOCTOU: push計画の列挙（rev-list・ls-tree）は取得済みhead SHAに固定。スキャン中にHEAD/ブランチが動いたら止めて再実行を促す。
- symlink: `read_link` 失敗は scan_failed でブロック（fail-open除去）。
- 環境変数: `GIT_CONFIG_PARAMETERS` を除去し、`GIT_NO_REPLACE_OBJECTS=1` を設定（replace refでスキャン内容とpush内容がずれないように）。
- JSON: initの `root`、settingの `path` もマスクする。
- リリース: タグコミットが `origin/main` の祖先でなければリリースを止める（fetch-depth: 0＋merge-base検証）。
- ついでに、コミット前のリポジトリ（unborn branch）で origin があると `go` / `status` が落ちる問題を修正。

### 第3回レビューの再確認で見つかった残り

- AuthorizationのToken/ApiKey/api-keyスキーム: 検出はしていたがマスク対象外だった。スキーム一覧を `AUTH_SCHEMES` 定数に共通化し、検出＝マスクを保証（テスト追加）。
- 型注釈付き三重クォート複数行（`password: str = """` 等）がすり抜けていた。三重クォート開始判定を代入パーサ（`assignment_value_start`）再利用に変更し、型注釈・Go/Java宣言・文字列プレフィックスでも状態が入るようにした。
- diffスキャン: hunk境界（`@@`）でブロック/三重クォート状態をリセットし、前hunkの状態が次hunkに持ち越されないようにした。

### 第3回の判断事項

- `GIT_CONFIG_GLOBAL` / `GIT_CONFIG_SYSTEM` は除去しない。理由: 利用者が意図して置いた設定場所で、identity（user.name/email）がそこにある場合にコミットが壊れる。環境変数を制御できる攻撃者は `HOME` を差し替えて偽の `.gitconfig` を読ませることもできるため、GLOBAL/SYSTEMだけ除去しても防御にならない。`-c` 相当の注入経路である `GIT_CONFIG_PARAMETERS` / `GIT_CONFIG_COUNT` 系は除去する。
- リリースタグの保護（protected tag / environment承認）はGitHub側の設定で、コードでは完結しない。main祖先検証で「mainに入っていないコードのリリース」は止まるが、タグ作成権限を持つアカウント侵害そのものへの対策は、yutoがリポジトリ設定でタグ保護を有効化する必要がある。artifact attestation / 署名は未導入。
- example/localhostホストのURL認証情報も、値がプレースホルダでなければブロックする（開発用DBパスワードをコミットしている場合は `--allow-secrets` かプレースホルダ化が必要）。
- 引用リテラルの `config.<名前>` は名前らしい尾部だけ例外にしたため、`"config.myApiKey"` のようなcamelCase参照文字列はブロックされる場合がある（コード参照は引用なしで書く想定）。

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

- パターンマッチ＋エントロピー方式のため、大小英字を含まない未知形式や、分割・符号化された秘密は検出できない。
- マージコミットは第一親との差分で見る。マージで持ち込まれた内容は、元のコミットが push 待ちならそちらで検出される。
- すでに push 済みの履歴はスキャン対象外（push 済みの秘密は失効・ローテーションが必要）。
- チェックサムは署名ではない。リリース自体の信頼は GitHub アカウントの保護に依存する。
