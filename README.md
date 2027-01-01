# aiUsage

Claude Code・Google Antigravity CLI（AGY）の保存ログと、Codexの公式API・保存ログから、モデル別の利用量とAPI参考換算を`usage.csv`に出力するRust製CLIです。Codexは公式APIの日別総量にログの内訳を比例補正します。実行ファイルには単価表を同梱し、実行時にPython・Rust・APIキーは不要です。

## 必要なもの

- macOS（Apple Silicon / Intel）またはWindows x64
- AGY集計：Antigravity CLIの会話SQLite DB（ソース版）
- Claude集計：Claude Codeの保存ログ
- ChatGPT集計：PATH上の対応するCodex CLIと、Codexサービスへ接続できるログイン・インターネット接続（APIキーだけの認証には非対応）。Windowsはネイティブの`codex.exe`が必要です
- Codexの保存ログ（モデル別・入出力の推計用。なくても公式総量は「内訳不明」で出力）
- インストール・更新時のインターネット接続

配布版を使う場合はRust・Python・APIキーは不要です。管理者権限も必要ありません。ClaudeとAGYの集計はローカルで行います。ChatGPTの集計はログイン済みCodexの公式APIから日別総量を取得します。AI Usageは保存ログ・会話本文をAPIへ送信しません。Linuxでは[ソースからビルド](#ビルド検証)して使えます。

## はじめかた

### 1. インストールする

OSに合うコマンドを1回実行します。最新の正式リリースをダウンロードし、SHA-256とバージョンを確認してからインストールします。Rust・Pythonのインストールや初期設定は不要です。

#### macOS（ターミナル）

```sh
curl -fsSL https://raw.githubusercontent.com/ttokunaga-ja/aiUsage/main/install.sh | sh
```

Apple Silicon・Intel共通です。`~/.local/bin/aiUsage`へインストールし、使用しているシェルの設定ファイル（zshなら`~/.zshrc`）へPATHの設定を追加します。**新しいターミナルを開く**と`aiUsage`を使えます。

#### Windows x64（PowerShell）

```powershell
irm https://raw.githubusercontent.com/ttokunaga-ja/aiUsage/main/install.ps1 | iex
```

`%USERPROFILE%\.local\bin\aiUsage.exe`へインストールし、ユーザーPATHと現在のPowerShellのPATHへ追加します。そのまま`aiUsage`を使えます。Cランタイムは静的リンクしているため、追加のVC++ランタイムは不要です。

実行ファイルの検証や実行に失敗した場合は、既存の実行ファイルを置き換えません。

実行ファイルと`SHA256SUMS`を手動で取得する場合は、[最新のReleases](https://github.com/ttokunaga-ja/aiUsage/releases/latest)を利用できます。

### 2. 動作確認して集計する

macOS・Windowsともに同じコマンドです。

```sh
aiUsage --version
aiUsage --help
aiUsage claude 2026-09 --month
```

ClaudeとAGYの集計に追加設定は不要です。ChatGPTは、事前に使用するCodex CLIへ対象アカウントでログインしてください。AI Usageが新しいログインやAPIキー作成を行うことはありません。集計結果の`usage.csv`は**コマンドを実行したフォルダ**に保存されます。CSVを保存したいフォルダへ移動してから実行してください。

## 使い方

対象期間と集計単位を別々に指定します。期間は位置引数または`--from`・`--to`、集計単位は`--day`・`--month`・`--year`です。

```text
aiUsage <claude|chatgpt|agy> [対象期間] [--day|--month|--year] [--from 開始] [--to 終了]
```

| コマンド | 対象期間 | 出力単位 |
| --- | --- | --- |
| `aiUsage claude` | 取得できる全期間 | 全期間・モデル別 |
| `aiUsage claude --month` | 取得できる全期間 | 月別・モデル別 |
| `aiUsage claude --day` | 取得できる全期間 | 日別・モデル別 |
| `aiUsage chatgpt --year` | 取得できる全期間 | 年別・モデル別 |
| `aiUsage claude 2026-09 --month` | 2026年9月 | 月別・モデル別 |
| `aiUsage claude 2026-09 --day` | 2026年9月 | 日別・モデル別 |
| `aiUsage chatgpt 2026 --month` | 2026年 | 月別・モデル別 |
| `aiUsage chatgpt 2026-09` | 2026年9月 | 対象期間・モデル別 |
| `aiUsage chatgpt --month --from 2026-03 --to 2026-09` | 3〜9月 | 月別・モデル別 |

- `claude`はClaude Codeの保存ログ、`chatgpt`はCodexの公式日別総量と保存ログを対象とします。
- 対象期間・`--from`・`--to`は`YYYY`・`YYYY-MM`・`YYYY-MM-DD`で指定できます。日付と日・月・年の区切りはClaudeが日本時間（JST）、ChatGPTが公式APIに合わせたUTCです。従来のChatGPTのJST区切りから変更しています。
- `--from 2026-09`は9月1日から、`--to 2026-09`は9月末までを表します。終了に指定した日・月・年全体を含みます。
- `--from`のみなら指定期間の先頭から現在まで、`--to`のみなら取得できる最初から指定期間の末尾まで取得します。未来の期間末尾は実行時点で打ち切ります。
- 位置引数の対象期間と`--from`・`--to`は併用できません。集計単位は1つだけ指定できます。
- 集計単位を省略すると、対象期間を区切らずモデル別に集計します。期間も省略すると取得できる全期間になります。`--all`はありません。

### CSV形式

常に**コマンドを実行したフォルダ**の`usage.csv`へ保存します。モデル別の指定、出力先・ファイル名の指定はありません。同名のファイルがあれば上書きの警告を表示し、`y`/`yes`/`はい`で許可した場合のみ置き換えます。Enterのみ、その他の入力、入力終了では中止します。

1行は「サービス × 集計単位 × 期間 × モデル × 算定方法」の集計結果です。同じ月・モデルでも、比例推計とログ実測は別行になります。全ての集計単位で、UTF-8・同じ13列を使います。

```csv
サービス,集計単位,期間,集計開始,集計終了,区分,通常入力,キャッシュ読込,キャッシュ書込,出力,API参考換算USD,総トークン,算定方法
```

| 列 | 内容 |
| --- | --- |
| サービス | `claude`・`chatgpt`・`agy` |
| 集計単位 | `day`・`month`・`year`・`total` |
| 期間 | 日別`YYYY-MM-DD`、月別`YYYY-MM`、年別`YYYY`、分割なし`total` |
| 集計開始 | その行の対象範囲の開始日時（含む） |
| 集計終了 | その行の対象範囲の終了日時（含まない） |
| 区分 | ログに記録されたモデル名。配分できない公式総量は`内訳不明` |
| 通常入力・キャッシュ読込・キャッシュ書込・出力 | トークン数。`内訳不明`の行は空欄 |
| API参考換算USD | 同梱した単価での参考換算額。比例推計した行は金額も推計。換算できない場合は空欄 |
| 総トークン | 4項目の合計。`内訳不明`の行は公式APIの日別総量 |
| 算定方法 | `公式総量による比例推計`・`ログ実測`・`内訳不明` |

日時は`2026-09-01T00:00:00+09:00`のようなタイムゾーン付きISO 8601形式です。開始を省略した場合は、公式日別総量または有効なログの、取得できる最初の日時を開始に使います。ChatGPTは`2026-09-01T00:00:00+00:00`のようにUTCで出力します。日・月・年の範囲は指定した対象期間で切り取ります。9月15日から月別集計すれば、9月の行の開始は9月15日です。現在の月は実行時点で打ち切り、月途中の集計であることもCSVから判別できます。

合計行・コメント行・空の期間やモデルの行は出しません。対象期間に利用記録がなければヘッダーだけ保存します。行は期間順、同じ期間ではモデル名・算定方法順です。整数は桁区切りなし、USDは通貨記号なしの10進数で、USDは表示のための丸めをせず、比例補正のトークン数は総量を保つ整数に丸めます。確定したゼロは`0`、換算できない金額は空欄です。CSVのカンマ・引用符・改行は標準のCSVエスケープで扱います。

月別・モデル別の合計やキャッシュ比率は、CSVを表計算ソフトやプログラムで加工できます。複数CSVを結合する際は、再出力した同じ結果や期間の重なる結果を重ねて加算しないよう、サービス・集計単位・期間・集計開始・集計終了・区分・算定方法を確認してください。内訳不明を含む総量には「総トークン」列を使用し、4項目との二重加算を避けてください。

### Codexの公式総量による比例補正

`codex app-server`の公開メソッド[`account/usage/read`](https://learn.chatgpt.com/docs/app-server#7-token-usage-chatgpt)で、現在ログインしているアカウントの日別総量を読み取ります。公式の累計値を日別値に加算することはありません。`CODEX_HOME`を指定した場合、ログとCodex CLIのログイン先の両方に同じ環境変数が適用されます。ログが対象アカウントのものかを確認してください。ログのアカウントを自動判別・分離する機能はありません。同じ保存先で複数アカウントを使った場合、その構成比が混ざる可能性があります。OpenAI以外のproviderのログは、この公式集計の対象外として除外します。

1. 同じUTC日付の全ログを、モデル別・通常入力・キャッシュ読込・キャッシュ書込・出力に分けます。
2. 日ごとに`公式日別総量 ÷ ログ日別総量`を求め、全モデルの4項目を比例補正します。倍率が1未満なら減らします。公式総量が0の日は0になります。
3. 整数の最大剰余法で端数を配り、各日の合計を公式総量へ一致させます。ログの0項目は0のままです。
4. 補正した内訳からAPI参考換算を計算し、指定された日・月・年・全期間へ集計します。長文料金は元のリクエストの入力長で判定します。日ごとの倍率が異なるため、月全体を一律の倍率で補正しません。

ログにない利用も、取得できたログと同じモデル・入出力・キャッシュ構成だったという推計です。ログがない日、またはログ総量が0の日は、公式総量だけを`内訳不明`の行に出し、内訳4項目と金額を空欄にします。公式APIにまだ日別値がない日はログ実測のまま出し、端末へ表示します。**API未収録日は公式総量に含まれていないログ値が加わるため、期間全体が公式合計と一致するとは限りません。** 公式の総量と一致するのは、APIに収録された各UTC日付です。

APIが返す日別履歴の範囲・更新時刻はサービスに依存します。現在日もAPIに値があればその取得時点の総量へ補正します。APIの取得失敗、未対応のCodex、未ログイン、日別情報が取得不能の場合は中止し、既存CSVを保持します。API取得失敗を、公式総量0やログのみの成功として扱いません。

## 読み取る場所

| 指定 | 既定の保存ログ |
| --- | --- |
| `agy` | `~/.gemini/antigravity-cli/conversations/*.db` |
| `claude` | `~/.claude/projects/**/*.jsonl` |
| `chatgpt` | `~/.codex/sessions/`と`~/.codex/archived_sessions/`内の`*.jsonl`・`*.jsonl.zst` |

Codexが圧縮して保存した`.jsonl.zst`も、実行ファイル内でストリーム展開して読み取ります。外部の`zstd`コマンドや一時的な展開ファイルは不要です。同じ実行IDの通常ログ・圧縮ログが両方ある場合も、利用量記録を照合して重複加算を防ぎます。展開エラーや読み取り中の圧縮ファイルの変更を検出した場合は、CSVを保存せず中止します。元のログ・圧縮ファイルは変更しません。

`CLAUDE_CONFIG_DIR`または`CODEX_HOME`を設定している場合はそのフォルダを使用します。別のログ保存先を使う場合も、この環境変数で切り替えます。元のログ・設定・DBは書き換えません。会話本文はCSVに含めません。

### Antigravity CLI

ソース版で `aiUsage agy 2026-12 --month` を実行すると、日本時間で集計します。別の保存先には `AGY_HOME` で `conversations` の親を指定します。エディタ版の履歴とアカウントの残り利用枠は対象外です。

SQLiteを読み取り専用で開き、[agy-proto](https://docs.rs/agy-proto/0.2.5/agy_proto/usage/)でステップの利用量と生成記録のモデル名を照合します。応答IDの重複を除き、出力に含まれる推論トークンは再加算しません。モデル名を解決できない場合もトークン数を残します。Claudeの対応モデルには同梱単価を使い、単価や書込の有効期間が不明なら換算額を空欄にします。

AGYの `gemini-3.8-flash` は[Gemini APIのStandard料金](https://aistudio.google.com/docs/pricing#gemini-3.8-flash)のうちトークン分のみを、2027年1月1日（UTC）を境に切り替えます。別のモデル名に同一単価を推定適用しません。

## 集計と単価

Claudeは応答usageをリクエストID・メッセージID・モデルで重複排除し、ストリーミングの同一応答更新をまとめます。5分/1時間のキャッシュ書き込みをそれぞれの単価で換算します。

Codexは実行ID単位の累積カウンター差分を、直近リクエストusageと突合して集計します。期間の開始前の記録も読み、差分の起点として使います。同一実行のコピー・同一累積値の反復は加算しません。フォークの元実行IDと親の記録が残り、時刻・モデル・provider・カウンターが一致するコピー記録も除外します。別実行の親子やサブエージェントの独立した利用は加算します。入力からキャッシュを引いた値が通常入力です。推論トークンは出力に含まれているため再加算しません。

DBの会話累積値とスクリーンショットは使用しません。消えたログの復元は行いません。曖昧な累積値・不正な記録は除外して端末に件数を表示します。JSONLの各ファイルは読み取り開始時のサイズまで取得し、その後の追記は次回に含めます。読み取り中の切り詰め・置き換え・同サイズの書き換えを検知した場合は保存を中止します。

OpenAIとClaudeは2026-10-10確認のStandard API単価（GPT-6.1 Terraは2026-11-05確認）を全期間に適用します。過去の請求額・サブスク料金ではなく、トークン部分の参考換算です。モデル不明、単価未収録、必要なキャッシュTTLが欠けている場合は、トークン数は出力し、そのモデルのAPI参考換算USDを空欄にして端末に警告します。一部だけの換算額をモデル全体の金額として出しません。

Daybreak Blueの`gpt-daybreak-blue-latest`は、[公式モデル資料](https://developers.openai.com/api/docs/models/gpt-daybreak-blue-latest)で確認した参照先のAPI単価を使います。現在はGPT-5.6 SolのStandard単価です。エイリアスの参照先は変わり得るため、同梱価格表の確認日を基準とします。

Claude Haiku 5.5は、通常入力・キャッシュ読込・キャッシュ書込を合計したリクエストごとの入力が100,000トークンを超える場合、長文単価を適用します。Fable 5.1、Mythos 5／5.1も収録し、Sonnet 5.5のキャッシュ読込は100万トークンあたり0.10 USDです。

- [OpenAI公式料金表](https://developers.openai.com/api/docs/pricing)
- [Claude公式料金表](https://platform.claude.com/docs/en/about-claude/pricing)
- `data/openai-pricing.json` / `data/claude-pricing.json`をビルド時に埋め込みます。単価更新はソースの単価表を更新して再ビルドします。

大量ログの初回走査には時間がかかります。メモリにはusageのメタデータを保持し、会話本文は保持しません。

## ビルド・検証

ソースから使う場合はRustとGitを用意し、リポジトリを取得してビルドします。

```sh
git clone https://github.com/ttokunaga-ja/aiUsage.git
cd aiUsage
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

macOS/Linuxの実行ファイルは`target/release/aiUsage`、Windowsは`target/release/aiUsage.exe`です。このファイルをコピーして使えます。

ユーザー用のフォルダへコピーする場合：

macOS/Linux：

```sh
mkdir -p "$HOME/.local/bin"
install -m 755 target/release/aiUsage "$HOME/.local/bin/aiUsage"
```

Windows（PowerShell）：

```powershell
$bin = Join-Path $env:USERPROFILE '.local\bin'
New-Item -ItemType Directory -Path $bin -Force | Out-Null
Copy-Item -LiteralPath 'target\release\aiUsage.exe' -Destination (Join-Path $bin 'aiUsage.exe') -Force
```

ソースからコピーした場合は、コピー先をシェルまたはWindowsのユーザーPATHへ追加してください。

インストーラーの隔離検証では、`BIN_DIR`に絶対パスのテスト用フォルダを指定し、`AI_USAGE_INSTALL_NO_PATH=1`でシェル設定・ユーザーPATHの変更を省略できます。この変数は検証用です。通常のインストールでは指定せず、PATHを自動設定します。

Windows上のソース検証は`cmd.exe /c scripts\verify-windows.cmd`で再実行できます。配布版と同じMSVCツールチェーンで、整形・Clippy・テスト・リリースビルド・バージョン表示を検査します。Windows 11 Pro実機での結果は[Windows検証記録](docs/windows-verification.md)に記載しています。GitHub Actionsの通常検査もLinux・macOS・Windowsで実行する構成です。

## オプションとバージョン・更新

`-h` / `--help`で使い方、`-V` / `--version`で現在の版を表示します。バージョン表示は通信やCSV出力を行いません。

1文字の短縮オプションは`-h`、長い名前のオプションは`--month`のように記述します。期間オプションは現在、長い名前のみです。`-month`や`-update`の独自形式は採用していません。

`aiUsage update`で最新の公開リリースを取得し、実行ファイルを自動で置き換えます。単価表も実行ファイルに含まれるため、一緒に更新されます。

```sh
aiUsage update
```

GitHubの`ttokunaga-ja/aiUsage`の最新正式リリースから、macOSまたはWindows用のファイルと`SHA256SUMS`を取得します。SHA-256と新しい実行ファイルの`--version`を確認してから置き換えます。最新版の場合はそのまま終了します。通常の計測・`--version`では更新確認を行いません。

通信にはOSの`curl`を使用し、実行ファイルのあるフォルダへの書き込み権限が必要です。Windowsでは実行中の旧exeを退避して置き換え、失敗時には元へ戻します。残った退避ファイルの場所は表示します。CSVや保存ログは変更しません。

配布用の実行ファイルは[GitHub Releases](https://github.com/ttokunaga-ja/aiUsage/releases)から取得できます。公開するタグはCargoの版と一致する`vX.Y.Z`にします。リリースワークフローがOS別の実行ファイルと`SHA256SUMS`を作成します。

タグを公開したときに新しいリリースが作られます。`main`に入っただけの変更は`aiUsage update`の対象になりません。Linuxでは自動更新に対応していないため、新しいソースを取得して再ビルドします。

## アンインストール

```sh
aiUsage uninstall
```

実際に実行中の実行ファイルの絶対パスを表示し、`[y/N]`で確認します。`y`・`yes`・`はい`だけが削除を許可します。Enter・EOF・それ以外の入力では変更しません。確認を省略するオプションはありません。CSV・保存ログ・設定・PATH・共有binフォルダは残ります。

Windowsでは実行中のexeを同じフォルダの一意な退避ファイルへ移し、OS標準PowerShellで終了後の削除を予約します。表示するJSON記録の`status`が`deleted`なら削除完了、`scheduled`なら待機中、`failed`なら失敗です。削除完了を確認するまで記録を保管してください。失敗時はプロセス終了後に表示された退避ファイルだけを手動削除してください。元のパスに新しく置かれた実行ファイルは削除しません。ヘルパーの準備に失敗した場合は復元し、別のファイルが元の場所にある場合は上書きせず退避ファイルの場所を表示します。

手動で削除する場合：

macOS：

```sh
rm "$HOME/.local/bin/aiUsage"
```

Windows（PowerShell）：

```powershell
Remove-Item -LiteralPath (Join-Path $env:USERPROFILE '.local\bin\aiUsage.exe')
```

実行ファイルを削除すればアンインストールできます。出力済みのCSVとClaude Code / Codexの保存ログは残ります。`.local/bin`は他のツールも使うため、フォルダやPATHの項目をまとめて削除する必要はありません。

## ライセンス

[MIT](LICENSE)
