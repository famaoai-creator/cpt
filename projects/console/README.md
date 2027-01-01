# cpt-console

人が cpt とやり取りするためのコンソールです。画面（GUI、この機械のブラウザで開くページ）とテキスト表示があり、**設定ファイルは1つ（`<config>/console.toml`）を共有します**。TUI を作るときも同じ設定・同じパネルの型を使います。

リポジトリのルートで `cargo install --locked --path .` と `cargo install --locked --path projects/console` を実行します。[管理ルート](../../docs/getting-started.md) に移動してから、初回は下の順に実行します。設定のホームには `cpt guide` と同じ区画の診断が出ます。プログラムの検出後に、対象区画での認証と実行も確認してください。

```sh
cpt-console init          # <config>/console.toml を、説明つきで書く
cpt-console check         # 設定の問題、見つけた cpt・ツリー・コンパートメント・パネル
cpt-console gui           # GUI（127.0.0.1 のみ。アドレスを表示してブラウザで開く）
cpt-console show work     # レイアウトをテキストで（TUI の出発点）
cpt-console panel decisions --json   # パネル1つを cpt.panel/1 で
cpt-console review <c> <work>        # 成果物のレビューの回の履歴（--reason で最新の回の差し戻し理由）
```

管理ツリーの中（またはその下）で起動します。`root` / `cpt` は設定でも指定できます。

### コネクタ

本人の端末から起動した GUI の「設定 → コネクタ」で、区画ごとの候補、許可、認証情報の不足を確認します。ローカルの診断では MCP サーバーを起動しません。「サインイン先も確認」を選ぶとアプリ一覧を問い合わせます。接続を選択して変更案を確認し、反映します。解除は区画の許可だけを外します。認証情報が足りないとき（LLM とチャネルの分も含みます）は、本人の手順を順に示します。発行する画面のリンクは `connections.toml` の `[secret_help.<名前>]` に書いたもので、承認済みのときだけ出します。「入力窓で登録」を押すと、この機械に OS の入力窓が1つずつ開きます（`cpt secret setup <区画> --window`）。値は cpt が窓から直接受け取り、Console には登録した名前だけを返します。窓を出せない環境では「端末で登録」を使い、終わったら「再診断」で確かめます。[診断と再設定](../../docs/reference/connections.md#コネクタの初期設定と診断)

### アドレスの鍵

GUI のページは、起動のたびに変わるランダムな鍵つきのアドレス（`/#k=…`）で開きます。鍵は `#` の後ろにあるのでネットワークには送られず、サーバーは `X-Cpt-Console` ヘッダで照合します。端末に表示されるアドレスをそのまま開いてください。鍵なし・古い鍵で開くと、ページは何も出さずに止まるのではなく、鍵の説明と貼り付け欄を出します。鍵つきのアドレスか鍵だけを貼ると、その場で開き直せます。

## 骨格

| 層 | 中身 | ファイル |
|---|---|---|
| 設定 | 見た目・レイアウト・キー。GUI からも書き換えられる（コメントは残る） | `src/config.rs`, `console.example.toml` |
| モデル | パネルの形 `cpt.panel/1`（table / tiles / list / timeline / calendar / board / text / error / a2ui と拡張の型）と、できること（action） | `src/model.rs` |
| 組み込みパネル | cpt の JSON から作る：today, next, delegation, matters, recipes, knowledge, outside, summary, queue, questions, works, sessions, context, decisions, agreements, holds, agenda, cost, audit, extensions。一日の分（rules, loops, budget）は `src/panels/day.rs`、使いこなすための分（next, delegation, matters, recipes, knowledge, outside）は `src/panels/master.rs` | `src/panels.rs`, `src/panels/` |
| 拡張 | パネルを書くプログラム、表示スクリプト、端末の開き方（`ext/console.toml`、承認制） | `src/extension.rs` |
| 操作 | 顔から来た action をここでもう一度確かめて実行 | `src/actions.rs` |
| レビュー | Work の成果物のレビュー：回を新しいファイルで1つずつ書く、履歴、描いたページの枠 | `src/review.rs` |
| 顔 | GUI（`src/server.rs` + `assets/`）、テキスト（`src/text.rs`） | |
| 部品 | Kyberion の UI キット（A2UI `kyberion-base` の描画部品、KDS のトークンと CSS）の写し | `assets/kyberion-ui/`, `src/ui_assets.rs`, `tools/sync-kyberion-ui.py` |

cpt はプログラムとして呼びます（リンクしません）。どのパネルもセッションの外で人が読めるものだけを読み、何も決めません。

## 設定（`<config>/console.toml`、GUI と TUI で共通）

運用者の承認は要りません：**何を動かすかは書けない**からです（プログラムは下の `ext/console.toml`）。GUI の「設定」から、テーマ・密度・アクセント色・文字の大きさ・言語・更新間隔・最初のレイアウト・レイアウトの編集・ファイルの直接編集ができます。保存の前に検査し、通らないものは書きません。設定の画面全体は下の「設定の画面」にあります。

```toml
start = "today"
tabs = ["today", "desk", "work", "agenda", "delegate", "grow", "watch"]
locale = "ja"                 # ja | en

[look]
theme = "auto"                # auto | light | dark | 自分のテーマ
style = "standard"            # KDS のスタイル：standard | editorial | midnight-signal | graphite-executive | aurora | paper-minimal
density = "comfortable"       # comfortable | compact（compact は行・隙間を詰め、1画面の情報量を上げます）
accent = "#2f6fed"
font_scale = 1.0

[refresh]
seconds = 15

[keys]                        # どの顔でも同じキー。"g w" のように続けて押すものも
"g w" = "layout work"
"ctrl+k" = "palette"

[theme.calm]                  # テーマ：base と、変えたい色（bg surface raised fg muted line accent ok warn bad info）
base = "dark"
colors = { bg = "#14181f", accent = "#5fb3a1" }

[layout.work]                 # レイアウト：列数と、パネルの並び
title = "仕事"
about = "頼んだ仕事がどこまで進んだか"  # 何をするタブか。上に一行で出ます
columns = 12
[[layout.work.panel]]
use = "queue"                 # 組み込みパネル、または ext:<名前>
span = 7                      # 幅（列）
rows = 2                      # 高さ
filter = { compartment = "company-a" }
refresh = 30                  # このパネルだけの更新間隔
options = { lines = 80 }      # パネルごとの指定
```

キーで使えるコマンド：`layout <名前>`, `refresh`, `pause`, `search`, `palette`, `help`, `settings`, `theme`, `compartment`, `focus-next`, `focus-prev`, `drawer-close`, `kits`（キットの画面。既定は `g k`）, `gadget`（小窓）, `voice`（押している間だけ録音。下の「声で入力する」）。

## 設定の画面

左の欄に検索、「ホーム」、「やりたいこと」（入っているキット）、項目（AI・コンパートメント・音声と機器・見た目・レイアウト・キー）、詳細（運用者のファイル・console.toml・拡張）が並びます。検索は項目の名前と、その中の言葉（「エフォート」「マイク」など）で絞ります。

- **ホーム**：初めて使うときの順番（コンパートメントを作る → 使える AI を確かめる → そのコンパートメントで AI を許す）を、cpt の答えからできた所まで示します。あわせて、キットごとの準備の残り、**承認を待っている変更**（設定画面の上に1か所だけ出し、端末から起動したコンソールなら「承認する」で、何が変わるかを項目ごとに見てから `cpt ext accept --shown`）、確かめること（ログインが要る LLM、契約のない LLM、設定の問題）を出します。
- **AI**：選べるものは cpt が答えます（`cpt agents`：エージェントごとのエフォートと、アダプターの示すモデルに `models.toml` の分を足したもの。モデルには区分 `fast`・`balanced`・`deep` があります）。契約を作るときはエージェントを先に選び、モデルは区分→ID の順に選びます。一覧にない ID は「その他」で入力します。「使ってよいモデル」は「制限しない」か、選んだものだけです。画面はエージェント名・モデル名・エフォートを一つも持っていません。アダプターがモデル一覧を示さないエージェントは、`models.toml` に `agent`・`tier`（コンテクストが分かれば `context`・`output`）を登録すると選択肢に出ます。
- **コンパートメント**：「新しいコンパートメント」から `cpt new` と同じ作成ができます（allow が空の安全な状態で作られ、監査ログに残ります）。既存のコンパートメントでは、allow はチェックで選び、役割は allow の中から「狭めない／選ぶ／何も使わない」の3つで選びます（空欄が「指定しない」か「何も許さない」かを迷わせません）。拡張の設定フォームが役割を求めるときは、その拡張の名前が付いたボタンが、必要な役割の下書きを足します（保存と権限を広げる確認は変わりません）。保存の前に cpt に何を広げるかを尋ね（`cpt label check`）、広げる変更は赤で示してもう一度確かめます。
- **音声・機器**：押して話すの状態と登録の例、プロジェクトが出した設定フォーム（下の「拡張の設定フォーム」）。

人がこの画面で決めて保存した変更は、その1回で有効になります（監査ログには、その人の承認として残ります）。対象は、その保存が書いたファイルだけです。`cpt ext accept <ファイル> --sha256` で、書いた中身のまま承認します。次のときは有効にせず、今までどおり内容を見せて承認を待ちます：承認されていない中身の上に書いたとき、保存の間に別のプログラムが書いたとき、AI の制限を決めるファイル（gate、統制パック、フィルターなど）を変えたとき、注意が要る変更（元に戻せない操作を足すなど）、差分をすべては示せないとき（プログラムなど）。待つときは、その理由も画面に出します。途中で失敗したときは、書けたものを示し、書けた分は同じ決まりで有効にします。AI やプログラムが書いた変更も承認を待ちます（モデル：`docs/formal/boundaries/c15_accept_own_save.py`）。

変更の横には状態を出します：**下書き**（まだ保存していない）→ **承認待ち**（上の場合だけ。`cpt ext status` が変わったと言っている）→ **有効**（cpt が読み直して同じと言った）。有効になった設定は、次にセッションを起動したときから効きます。

### やりたいことから頼む

上の「＋ 依頼」の最初のタブ「やりたいこと」に、してほしいことを書き、使うファイルがあれば置きます（30 MiB まで。PDF や Word も使えます）。cpt が合う仕事と必要な準備を示すので、「この内容で始める」を押すと、準備から下書きまで進みます。できた下書きは「あなたを待つこと」に出ます。キットや区画の設定を先に知っている必要はありません。中身は [`cpt do`](../../docs/reference/start.md) で、見るだけの画面では計画まで見られます。

## キット（`g k`、設定の「やりたいこと」）

入っているキットごとに1ページです。ページは cpt の答え（`cpt kit list`、`cpt kit status`、`cpt ext status`、`cpt work list`）から毎回作り、コンソールは状態を持ちません。キットの形式も足していません。

他の拡張を利用する手順では、用途名と契約、必須か任意か、利用を妨げている理由を確認できます。「コピー」はその用途だけの追記案です。登録を新しく作るときは対象区画の指定も含みます。保存後にページを更新してから次の用途を追加してください。既存の用途と契約が異なる場合は該当する設定を修正し、`cpt ext status` で差分を確認してから承認します。

1. **準備**：キットを入れる → 入った変更を承認する → 依頼（ラベル・接続・任せる規則）を足す → 必要な定義がある、の順のチェックリストです。足りない手順にはそれぞれの操作が付きます。一度に全部を足すボタンはありません。
2. **依頼を足す**：何が足されるかを言葉で示し（取り込み元・レシピ・役割、書ける場所・シェル・接続）、全文も見られます。いまの設定に**足りないものだけを足し**、人が決めた値は上書きしません（同じ鍵に違う値があれば、その鍵を名指しして断ります）。ラベルは `cpt label set`（人の操作、`was` 付き）、接続と規則は `cpt config put` で書き、承認を待ちます。広げる変更は、広げる内容を見せてから、もう一度確かめます。
3. **始める**：準備が終わると、キットのラベルにある `drop` の取り込み元ごとにファイルを渡せます（512 KiB までのテキスト）。置き場所は `cpt intake status` が言うフォルダーで、コンパートメントのフォルダーの中だけ、同じ名前があれば書きません。次の `cpt intake poll` で作業が始まります。
4. **作業**：キットのレシピで開いた作業を、レビュー待ちを先に並べます。「開く」で成果物のレビューを開きます。

## 会話（`desk` レイアウト、`g c`）

左から、desk のスレッド（`ext:desk`）、desk との会話（`ext:desk-chat`）、成果物（`works`）です。会話は desk を通るほか、スレッドのカードの「このスレッドと話す」で、そのスレッドに直接話せます。カードには、そのスレッドに頼んだこと・起きたこと・報告が順に出ます。desk のパネルは cpt-desk のもので、登録するまでは長いエラーではなく、`ext/console.toml` に書く形と `cpt ext accept` の順序をパネルに出し、登録画面を開く操作を付けます（承認待ちで登録自体を読めないときは、未登録ではなくその旨を出します）（[projects/desk/README.md](../desk/README.md)）。登録済みのプログラムが失敗したときは、標準エラーに出た診断をそのままヒントに残し、その拡張に設定フォームがあれば「フォームで設定する」操作を付けます。拡張自身の設定ファイルがまだ無いときは、赤い障害ではなく設定手順として出し、そのフォームを開いた状態にします。

## 拡張（`<config>/ext/console.toml`、承認制）

cpt が管理する運用者のファイルです。`cpt ext accept` で人が承認するまで何も動かず、プログラムとスクリプトは sha256 で固定します。設定 › 拡張では、desk・desk-chat・音声入力の登録を画面から書けます。書く時点ではプログラムを実行せず、sha256 を計算してピン留めし、保存と同時に有効にします（[設定の画面](#設定の画面)）。desk と desk-chat は両方そろって使うものなので、「窓口の2つを一度に登録」で1回の変更として書けます。アップデートなどでピン留めしたプログラムが変わったときは実行せず、パネルには登録の更新手順を出します。意図したアップデートなら設定 › 拡張で登録を書き直してください（同じ名前の置き換え）。覚えのない変更なら、書き直す前にプログラムの変更元を確かめます。

```toml
[[panel]]                     # パネルを書くプログラム：レイアウトでは use = "ext:crm"
name = "crm"
title = "CRM"
command = ["/opt/crm/bin/crm-panel"]
sha256 = "…"
timeout = 10

[[view]]                      # GUI に新しい表示の型を足すスクリプト：view.type = "gantt"
name = "gantt"
script = "/opt/crm/gantt.js"
sha256 = "…"

# Windows の {script} は PowerShell、それ以外は POSIX シェルで実行します。
[terminal]                    # 端末の開き方（なければ OS の端末）。{script} に実行する行が入る
command = ["/usr/bin/open", "-a", "iTerm", "{script}"]

[[form]]                      # プロジェクトの設定フォーム（project-panel install が書く）
name = "project-voice"
file = "console/forms/voice.json"
sha256 = "…"

[voice]                       # 押して話す：16 kHz モノラル WAV を標準入力に受け、cpt.voice-utterance/1 を返すプログラム
command = ["/abs/cpt-voice", "--settings", "/abs/cpt", "transcribe-utterance", "local"]
sha256 = "…"                  # cpt-voice の sha256
timeout = 60

# [voice] の代わりに、提供する拡張（Voice など）に頼む。両方あるとどちらも使いません
[cpt.uses.dictate]
contract = "cpt.voice-dictate/1"
need = "optional"

[cpt]
surface = true                # 拡張からの質問に GUI で答える（console.toml に surface = "console"）
scopes = ["company-a"]
```

- **パネルのプログラム**は標準入力で `{"schema":"cpt.panel-request/1","panel":…,"filter":…,"options":…,"locale":…,"compartment":…}` を受け取り、`cpt.panel/1` を1つ書きます。ツリーのフォルダで、環境変数を消して動き、1 MiB・タイムアウトで打ち切ります。書いたものは検査します（色調・列の種類・action の種類）。
- **パネルのファイル**は `[[panel]]` に `file` と `sha256` を指定します。`file` と `command` はどちらか一方を指定します。`sha256` は 64 桁の十六進数です（大文字でも照合でき、小文字にそろえて扱います）。`file` は絶対パス、または `ext/console.toml` からの相対パスです（`..` で外へは出られません）。Console は最大 1 MiB の `cpt.panel/1` を読み、読んだ bytes そのもののハッシュとパネルの内容を検査します。ファイルのパネルは静的です：filter・compartment・locale の request は渡されません。
- **表示スクリプト**は `CptConsole.registerView(type, (el, view, ctx) => …)` / `registerCell(kind, fn)` / `CptConsole.h(...)` / `CptConsole.kb(type, props, ...子)`（キットの部品1つ）/ `CptConsole.renderA2UI(el, components, {onAction})` を使います。固定した sha256 と違えば配りません。
- **スクリプトなしで部品を使う**：パネルのプログラムは `{"type": "a2ui", "components": [...], "text": "…"}` を書けます。部品は Kyberion の `kyberion-base` カタログ（`ui:*`、平らな一覧で子は id で指す、500 個まで）。`{"id": "cpt.action", "payload": {"index": n}}` の action はそのパネルの `actions[n]` を実行し、それ以外の action は何もしません。テキストの顔は `text` を出します。

### プロジェクトのパネルを追加する

各プロジェクトは `projects/<名前>/console.panel.json` に、自分の静的パネルを **contribution** として置けます。これはそのまま実行対象の `cpt.panel/1` ではなく、プロジェクト名と種類を持つ `cpt.console-project-panel/1` です。

```json
{
  "schema": "cpt.console-project-panel/1",
  "project": "documents",
  "kind": "static",
  "panel": {
    "schema": "cpt.panel/1",
    "title": "Documents",
    "hint": "コマンド中の $CPT などは実際の値に置き換えます。",
    "view": { "type": "list", "items": [] }
  }
}
```

登録は Console のコマンドで行います。

```sh
cpt-console project-panel check projects/documents/console.panel.json
cpt-console project-panel install projects/documents/console.panel.json
# まとめて入れるとき（shell がファイル列挙を行い、Console は与えられたファイルだけを読む）:
cpt-console project-panel install projects/*/console.panel.json
# 変更内容を見て、端末で:
cpt ext accept
```

`install` は次を行います。

1. batch 内のすべての contribution を先に読み、project 名・kind・`cpt.panel/1` の内容を検査します。1つでも不正なら、どの panel も書きません。同じ project を2つ同時に渡すこともできません。
2. panel 本体を `<config>/ext/console/panels/<project>.json` に置きます（2 と 3 は cpt に頼んで書きます：`cpt config put`）。checkout の絶対パスは登録に残りません。
3. `<config>/ext/console.toml` に `[[panel]] name = "project-<project>"` を登録し、`file = "console/panels/<project>.json"` と sha256 を書きます。同じ panel は二重に追加せず、前の登録を置き換えます。登録ファイルは cpt と同じ 256 KiB 上限で読みます。
4. `<config>/console.toml` に `[layout.projects]` とその panel を追加します。新しく作る layout のタイトルは `locale` に合わせます。すでに配置されていれば変えません。登録だけ行いたいときは `cpt-console project-panel install --no-layout ...` を使います。

コンソールは cpt の設定フォルダーに自分では書きません。登録の読み書きも、GUI の「設定」で LLM の契約（`connections.toml`）やモデルの大きさ（`models.toml`）を変えるのも、運用者のファイルの直接編集も、`cpt config get` と `cpt config put` を通します。cpt が、運用者のファイルであること、リンクを通らないこと、cpt がそのファイルを読むときの読み方で読めることを確かめ、まとめて書きます。読んだあとに別の書き手が変えていれば、上書きしません（画面の直接編集も登録も、読んだときの sha256 を `if_sha256` で渡します。無かったファイルは `""`）。cpt の答えに書いた場所が無ければ、保存できたとは言いません。

`<config>/ext/` の下は cpt が governed files として fingerprint するので、コピー後の panel や登録が変わると `cpt ext status` に出て、人が `cpt ext accept` するまで自動利用は止まります。`install` は承認しません。panel を置く governed folder が実フォルダではなくリンクだった場合、cpt が拒否します。fingerprint の対象外へ panel が逃げるのを防ぐためです。

`project-panel check` は contribution 自体の検査に加えて、現在の登録状態を表示します。表示する sha256 は元ファイルの見た目ではなく、install が書く正規化した panel JSON のハッシュです。

- `not-installed`: まだ登録されていません
- `current`: 登録済み asset と sha256 が contribution と一致しています
- `update-available`: contribution・asset・pin のどれかがずれています。同じコマンドで再 install できます
- `asset-missing`: 登録だけ残っていて asset がありません
- `registration-conflict`: 同じ panel 名が別の file を指しています。install 前に `<config>/ext/console.toml` を確認してください

あわせて `governed accepted` / `governed pending` を表示します。`current` でも `pending` の間は、人が変更を見て `cpt ext accept` するまで使えません。

パネルを更新するときは同じコマンドで再 install し、差分を確認して `cpt ext accept` します。GUI の Projects タブ、`cpt-console show projects`、個別の `cpt-console panel ext:project-documents --json` で表示できます。`panel.hint` は GUI とテキスト表示の両方に出ます。コマンド例に `$CPT` などの placeholder を含めるときは、hint で実際の値に置き換えることを案内してください。

### 拡張の設定フォーム（`console.form.json`）

プロジェクトは、自分の運用者のファイル（`ext/<名前>.toml`）を画面で選んで設定できるように、`projects/<名前>/console.form.json`（`kind = "form"`）を置けます。入れ方はパネルと同じです（`cpt-console project-panel install projects/voice/console.form.json`、そのあと `cpt ext accept`）。本体は `ext/console/forms/<project>.json` に置かれ、`[[form]]` として sha256 で固定されます。レイアウトには足しません。

このコンソールのそばにプロジェクトがある配布形では、「設定 › 音声・機器」の「入れられる設定フォーム」にも並びます。そこから入れる場合も同じで、フォームはデータとして読むだけでプログラムは実行せず、登録とフォーム本体は `cpt config put` を通して書かれ、そのまま有効になります。

```json
{ "schema": "cpt.console-project-panel/1", "project": "voice", "kind": "form",
  "form": { "file": "ext/voice.toml", "title": { "ja": "音声", "en": "Voice" },
            "schema": { "type": "object", "properties": {
              "folder": { "type": "string", "x-path": true },
              "providers": { "type": "object", "additionalProperties": { "type": "object", "properties": {
                "adapter": { "type": "string", "enum": ["whisper-cpp", "command"] } } } } } } } }
```

- フォームが使えるのは JSON Schema の一部だけです：`type`・`title`・`description`・`enum`・`minimum`・`maximum`・`default`・`required`・`properties`・`additionalProperties`（名前付きの表の集まり）・`items`、それに `x-path`（絶対パス）・`x-order`（画面に出す順番、0〜1000）・`x-collapsed`（詳細な object を畳んで出す）・`x-entry-choices-from`（表に足す項目名の選択肢）・`x-choices-from`（`agents`・`llms`・`connections`・`compartments`・`compartment-folders`・`efforts`・`models`・`roles`・`channels`・`intakes`：選択肢を cpt の答えから出します）。項目は 200 まで、深さ 4 までです。ほかの鍵があれば入れません。
- どのフォームも、「フォームを入れる → 項目を決めて有効にする」の同じ順で進み、画面にいまの手順を出します。承認の手順は、待っている変更があるときだけ加わり、設定画面の上の「承認する」に1か所だけ出します。保存前の入力は、ほかの設定ページを開いても、設定画面を閉じるまで残ります。必須の項目が空なら、保存せずに項目の名前を出します。入れたフォームか、登録したパネルのプログラム（`cpt-<プロジェクト>`）の設定が途中なら、ほかの設定ページの上にも「まだ使えません」と次の手順を出し、続きのフォームを開けます。コンパートメントを選ぶ以外に決めることがないフォーム（いまは desk）には「まとめて有効にする」が出ます。使うコンパートメントを選び、行うこと（足す役割、書く設定、登録するパネル）を確かめると、フォーム・役割・設定・パネルを一度に書いて有効にします。先に役割と設定を確かめ、通らなければ何も書きません。まだ設定していないフォームに新しい版があれば、先に更新する手順になります。状態を持つ範囲（`[cpt] scopes`）だけを選んでコンパートメントの項目がない設定は、動かないので有効とは出さず、保存もしません。足りない項目は「この項目を足す」でまとめて足せます。
- コンパートメントごとの表に項目を足すと、選択肢が1つしかない必須の項目と、フォームに `[cpt] scopes` があればその範囲が入ります。すでに入っている値は変えません。
- `form.roles` に、プログラムがラベルに求める役割を書けます（`{"name": "writer", "title": {...}, "write": ["work"], "shell": false, "field": "roles"}`、10 まで）。`write` は必須で（`[]` は書き込みなし）、接続は持たせません。`field` は、役割の名前を入れる項目です。足りない役割は、項目の中の「役割を作る」で、広がる権限を見せて確かめてからラベルに足します。すでにある役割は変えません。
- 画面は**フォームが名指しする鍵だけ**を書き換え、ファイルのほかの部分とコメントは残します。値を空にするとその鍵を消します。保存は `cpt config put`（読んだときの sha256 付き）で行い、保存と同時に有効になります。値がそのファイルとして正しいかは、それを読むプロジェクトが決めます。
- 入っているフォームは「設定 › 音声・機器」に並びます。`roles` はコンパートメントのラベルにある役割、`compartment-folders` はコンパートメントのフォルダーから選べます。名前付きの表に項目を足すときも、選択肢があるときはブラウザーの prompt ではなく画面内の選択ダイアログで選びます。選択肢がまだ無ければ、フォームは手入力に切り替わり、必要ならコンパートメントの設定への案内を出します。
- `projects/desk/console.form.json` は `ext/desk.toml` のフォームです。コンパートメントごとの窓口（フォルダーとスレッドの役割）に加えて、desk が台帳を持つ `[cpt] scopes` も同じコンパートメントから選べます。承認待ちの変更がある間もフォームと値は見えますが、実行中の拡張としては読み込まれないため、保存は承認まで無効になります。
- **値が正しいかはプロジェクトが言います（任意）。** `ext/console.toml` の `[[form]]` に、検査のプログラムを sha256 で固定して書くと、コンソールは保存の前にそれに尋ねます。標準入力に `cpt.settings-check-request/1`（ファイル名、新しい本文、その JSON）を渡し、`cpt.settings-check/1`（`ok` と、鍵ごとの `problems`）を受け取ります。断られたら書かず、鍵と理由を出します。検査が答えなければ、これも書きません。再 install しても `check` と `check_sha256` は残ります。

  ```toml
  [[form]]
  name = "project-voice"
  file = "console/forms/voice.json"
  sha256 = "…"
  check = ["/abs/cpt-voice", "check-settings"]   # cpt-voice は voice.toml を、自分が読むときと同じに確かめます
  check_sha256 = "…"                              # cpt-voice の sha256
  ```

- `projects/playground/console.form.json` は `ext/media.toml`（`cpt capture-audio` の録り方：区間の長さ、保存の形、スリープ防止、残す日数、規則の録音、画面）のフォームです。会議ごとの許可（`[[grants]]`）と `[cpt]` は書かず、そのまま残します。

静的パネルはプロジェクトの入口やコマンド案内に向きます。compartment や filter に応じた live data を出すパネルは、上記の `command` panel としてプロジェクト側に実装してください。独自の描画が必要な場合は `[[view]]` を使います。

## 画面の部品（Kyberion の UI キット）

GUI の部品と見た目は Kyberion の UI キットの写しです（`assets/kyberion-ui/`、MIT）。

- 依存なし・ビルドなしの ES モジュールで、DOM は createElement/textContent だけで組みます（innerHTML を使わない）。`/ui/<file>` で配り、CSP は `script-src 'self'` のままです。
- 色はすべてキットのトークン（`--kb-ui-*`）です。`look.theme`（light/dark）、`look.style`（KDS スタイル）、`[theme.<name>]` の色がトークンを上書きします。
- 写しの出どころ（コミット）と各ファイルの sha256 は `assets/kyberion-ui/SOURCE.json` にあり、テストが照合します。手で直さず、取り込み直します：

```sh
projects/console/tools/sync-kyberion-ui.py /path/to/kyberion
```

## タブは目的で分かれています

コマンドの種類ではなく、cpt を使って何をしたいかで分けています。

| タブ | キー | 何をするか | パネル |
|---|---|---|---|
| 今日 `today` | `g t` | あなたを待つことを片付け、次に効く一手を選ぶ | today, queue, next, activity, agenda |
| 会話 `desk` | `g c` | 窓口と話し、頼んだことの成り行きを見る | ext:desk, ext:desk-chat, works |
| 仕事 `work` | `g w` | 頼んだ仕事がどこまで進み、何を待っているか | artifacts, matters, works, questions |
| 予定 `agenda` | `g a` | 期限と予定、取り込んだ候補 | agenda |
| 任せる `delegate` | `g d` | 手で決めていることを影で試し、一致したら規則に任せる | delegation, rules, loops, holds |
| 育てる `grow` | `g l` | 仕事の型と知識を直し、次から一回で通るようにする | recipes, knowledge, decisions |
| 見守る `watch` | `g s` | 動いているもの、使った分、外との出入り、記録 | sessions, context, cost, budget, outside, audit, extensions, agreements |

タブの件数は、そのパネルがあるタブに出ます。タブの名前を変えても、パネルを別のタブへ移しても付いていきます。

### 次の一手（`next`）

いまの使い方を cpt の答えから読み、次にやると効くことを急ぐ順に6件まで出します。止まっているもの、いま片付くこと、これから楽になること、一度だけの準備、の順です。どれも理由と、押せばそこへ行くか始まるボタンが付きます。

### 任せ方（`delegation`）

判断を「あなたが決めている → 影で試している → 任せている」の段に並べ、止めているものを別の欄に出します。

方針がまだなければ「始める」で作ります。「ひとつずつ任せる」（既定）は規則なしで始め、すべてあなたが決めます。「日々の判断を任せる」を選ぶと、受理・差し戻し・振り分け・送信などの規則がすぐに決め始めます。

1. **影で試す**：この30日に手で決めた判断から選びます。書くのは、そのコンパートメントのその判断だけの影の規則です。確認すると、`cpt autonomy propose` の提案と、それへのあなたの「適用する」までを続けて行います。適用できなかった提案は「あなたを待つこと」に残ります。影の規則は記録するだけです。対象は、答えを影と比べられる受理・差し戻し・振り分け・送信・書き込みです。統制パックが規則に任せることを禁じている判断や、鍵を求めている判断には、ボタンの代わりに理由を出します。
2. **任せる**：あなたの答えと5回続けて一致すると勧めます（`cpt autonomy mode <規則> live`）。足りないうちは「早めに任せる」と表示し、そのことを確認に出します。統制パックがすべてを影に留めているとき（`live = false`）は出しません。パックが一致の回数（`shadow_agreed_min`）を求めているときは、任せたあともその回数だけ続けて一致するまで影のままで、確認にそう出します。
3. **止める・影に戻す**：いつでもできます。影に戻すと、「続けて一致」は 0 から数え直します。コンパートメントや判断ごとの保留で止まっている規則も「止めている」に出し、解くのは保留のパネルで行います。止めた規則は、保留を解くまで live にできません。

### ほかのパネル

- **案件（`matters`）**：`cpt matter list`。判断を待つ・進んでいる・止めている・終わった。止める、打ち切る（理由つき）。
- **仕事の型の成績（`recipes`）**：`cpt work stats`。3件以上判定し、一回で受理が半分に満たない型を先頭に出します。
- **知識（`knowledge`）**：`cpt knowledge list` と `health`。提案を共通に取り入れる、問題の報告があるメモを見つける。
- **外とのつながり（`outside`）**：届いたか分からない書き込み（`cpt act settle`）、送る前のメッセージ（本文は出しません。全文の確認が要るチャンネルの分は、端末で使う `cpt send inspect` のコマンドを渡します）、外のプログラムへの許可（`cpt mcp revoke`。この管理ツリーの分だけ）。

- **使った分（`cost`）**：`cpt cost`。直近30日の実行ごとの費用です（`options = { days = 90 }` で1〜366日）。合計と、高い実行への偏りを1文で出し、下に日ごとの費用、1件ごとの費用の分布、役割・モデル・仕事・区画ごとの内訳を並べます。棒や行を押すと、該当する実行だけが一覧に残ります。条件は重ねられ、もう一度押すか条件の「×」で外れます。料金の分からない分は0円とせず「不明」とします。`cpt-console panel cost` は文と、費用の高い20件を出します。

### 表をグラフで絞り込む（`explore`）

`cpt.panel/1` の表に `explore` を書くと、GUI は行を足し合わせてグラフにし、押した部分の行だけを残します。組み込みの `cost` と同じ部品で、パネルのプログラムやファイルからも使えます。グラフを描かない顔は、文と表を出します。

```json
{ "type": "table",
  "columns": [{ "key": "cost", "label": "費用", "kind": "money" }, { "key": "day", "label": "日付" }, { "key": "team", "label": "チーム" }],
  "rows": [{ "key": "1", "cells": { "cost": 12.3, "day": "2026-12-20", "team": "A" } }],
  "explore": { "lead": "今月は$12.30", "note": "補足（省略可）", "measure": "cost", "unit": "USD",
               "days": { "key": "day", "since": "2026-12-01", "until": "2026-12-30" }, "groups": ["team"] } }
```

`measure`・`days.key`・`groups` は列の `key` です。`days`（366日まで）と `groups` は省けます。列の種類 `money` は金額（小数2桁）で、`null` は「不明」と出し、合計に入れません。

### 前の `console.toml` を使っているとき

書いてあるレイアウトは変えません。設定 › レイアウトの「目的別のタブを足せます」で「足す」を押すと、新しい標準のタブとキーが入ります。置き換えたり外したりするのは、前の標準から一度も変えていないレイアウトだけです。レイアウトを書いていないファイルは新しいタブになり、`start` や `tabs`、キーにある `overview`・`decisions`・`sessions`・`audit` は、それぞれ今日・育てる・見守る・見守るとして読みます。

## 今日の画面（`today` レイアウト）

最初に開く画面です（設計と調べた製品は [docs/development/notes/console-day-ui.md](../../docs/development/notes/console-day-ui.md)）。

| 枠 | パネル | ここでできること |
|---|---|---|
| 今日 | `today` | ほかの枠の数をタイルで。0 でないものから片付ける。押すと、その枠がこの画面にあればそこへ移り、なければそれがあるタブへ |
| あなたを待つこと | `queue` | 答える・受理する・送る・差し戻す・提案された規則を適用する（人の許可があるとき） |
| 次の一手 | `next` | 上の「次の一手」 |
| いま動いているもの | `activity` | 実行中のセッション、いまの動き（エージェントの動作を新しい順に）、進行中の作業、ループ |
| 予定 | `agenda` | 期限・予定・候補。足す・済みにする・変える |

`today` レイアウトはどのコンソールにもあります。古い `console.toml` を読んでも足し（`tabs` があれば先頭に、キー `g t` と `a` は空いていれば）、自分で書いた `[layout.today]` はそのまま使います。

キー：`g t` で今日へ、`j`/`k` でパネル間、↑↓ で行・カードの間、`a` で選んだ行の最初の操作、Enter で詳細。

## 探す・移動する（コマンドパレットと絞り込み）

- **コマンドパレット（`ctrl+k`）**は、Raycast や VS Code のあいまい検索と同じ流儀です。入力のすべての語が、ラベルや関連語に**飛び飛びの文字として**当たれば候補になり（例：「コンa」で「コンパートメントで絞る: company-a」）、語の先頭・連続・完全一致ほど上に並び、当たった文字は色で示します。何も入れなければ、レイアウト・コンパートメント・パネル・設定・キット・操作の順に全部を出します。
- 候補は4種類です。**移動**（レイアウト・コンパートメントの切り替え、いまの画面のパネルへの直行）、**設定の各項目**（設定画面と同じ関連語で探せます。「モデル」で AI の項目など）、**キット**、そして**いま画面に出ている項目**（表の行・一覧・タイムライン・ボードのカード。開くとパネルに移ってその詳細を出します）。画面の項目は、探しているレイアウトに載っているものだけです。
- キーは `↑↓`（`ctrl+n`/`ctrl+p` も）で選び、Enter で実行します。マウスを乗せても選べます。
- **パネルの絞り込み**は `/`（またはパネルの頭の ⌕）で開きます。行が多いパネルでは最初から出ています。語を空白で並べると、そのすべてを含む行だけが残ります（順序は自由）。入れると「残った数/全体」を右に示し、Esc は1回目で文字を消し、2回目で畳みます。
- **キー操作（`?`）**は、移動・パネル・画面の3つの束に分けて、コマンドの内部名ではなくパレットと同じ言葉で出します。
- サイドバーにはコンパートメントが並びます。1つもなければ、その場から設定 › コンパートメントの作成へ行けます。足元には `ctrl+k` の案内を出しています。
- 設定の問題（赤い帯）は、押すと直す場所（設定のホーム）へ行きます。

[回答の品質と費用](../../docs/reference/queue-evaluation.md)（`answer_metrics`）は保管中の質問について正答率、採点率、引き継ぎ率、回答時間、推定費用を区画ごとに表示します。

作業一覧（`works`）の「資料・保存先」と成果物のレビュー画面で、入力資料の変更・消失・確認不能、別の作業との保存先の重複を確認できます。レビュー画面は従来どおり Markdown 成果物と `[intake.reviews]`（`kind = "drop"`）が必要です。「現在」は画面が読み込んだ時点の照合です。起動前・提出時・受理時の警告は、資料が元に戻っていても残ります。空欄は一致の保証にはなりません。訂正後に同じ保存先の作業が複数あれば、判定前に各作業と対象資料を確認してください。[照合範囲と上限](../../docs/reference/work.md#input-observations)も参照してください。

本人として操作するとき、セッションからの通常の自由記述質問には Queue カードまたはトリアージで複数行のメモを返せます。Enter で改行し、「回答を返す」または Ctrl / ⌘ + Enter で回答します。小窓でも同じメモを返せますが、送るのは「回答を返す」を押したときだけです。論点の決定を伴う質問は、決定への影響を確認してから答えてください。

未送信のメモは、同じカードの更新時と、同じトリアージ内で前後の質問へ移るときに画面内で保持します。カードとトリアージの間では共有しません。カードが消えたり、表示を切り替えたり、トリアージを閉じたりすると失われます。後日使う資料は別途区画内に保存してください。

時間のかかる操作（窓口のまとめ役の答えは数十秒かかります）は、終わるまで「実行中：<操作>…」を出します。時刻の欄は、cpt が UNIX 秒で返すもの（`cpt queue` の `created` など）も RFC 3339 に直して出します。

画面を実際に開いて確かめるには、連続運転の評価が残したツリーを使えます（`python3 eval/desk-soak.py --ticks 24 --keep <新しいフォルダ>`、[eval/README.md](../../eval/README.md)）。


## 変わったらすぐ（ライブ）

コンソールは cpt の監査ログを追い（`cpt audit follow`）、行が増えると、開いている画面に「どのコンパートメントで何かが変わった」とだけ知らせます（`GET /api/events`、server-sent events。中身は送りません）。画面はそれを受けて、パネルを読み直します。読み直しは、いつもの更新と同じ API と確かめを通ります。

コンソールのサーバーは、4xx・5xx で答えた要求と、受け付けられなかった接続を、標準エラーに1行ずつ書きます（`cpt-console: 403 POST /api/act: <理由>`）。書くのは状態・メソッド・パス（クエリ文字列は除く）だけで、キー、ヘッダー、本文は書きません。接続が上限に達したとき、スレッドを作れないときは、接続を切らずに 503 で答えます。内部のロックが壊れたときは 503 で `restart cpt-console` と答えます（自分では直しません）。ブラウザーが読まなくなった接続への書き込みは 30 秒で打ち切ります。`GET /api/health` は、動いていれば `{"ok":true}`、再起動が必要なら 503 を返します。ほかの `/api/` と同じくコンソールのキーが必要で、cpt のコマンドは呼びません。

- cpt が変えるもの（作業、判断、送信、保留、拡張の保存先）はすべて監査ログに載るので、組み込みのパネルも拡張のパネルも、コンソールに何を出すかを教えなくても追従します。
- 続けて来た変化は1回の読み直しにまとめます。読み直し中のパネルは、終わってからもう一度読みます。
- 見ているコンパートメントと違う変化では読み直しません。止めている間（一時停止、タブが隠れている）は読まず、戻ったときに全部を読み直します。
- つながっている間は、上部の更新時刻の横に「ライブ」と出ます。切れたら、1秒から30秒まで間をあけてつなぎ直します。定期の更新（`refresh.seconds`）も、つながっていないときの備えとして残ります。
- 読み直しが自分の行を生んで回り続けないように、何も変えない操作は記録しません（何も適用しない `migrate` は監査ログに書きません）。

## 表示 `board` と、拡張パネル自身の操作（`program`）

`board` は、カードをレーンに分けて並べる表示です（拡張パネルも使えます）：`{"type": "board", "lanes": [{"key", "title", "tone"?, "items": [<list の item>]}], "empty"?}`。レーンは12まで、カードは合わせて2000まで。レーンの色（`tone`）が点とカードの端に出ます。

拡張パネル（プログラム）は、自分の操作を出せます：`{"kind": "program", "label", "panel": <登録名>, "name": <操作名>, "fields": [<欄>], "confirm"?, "tone"?}`。押されると、コンソールは次を行います。

1. そのパネルをもう一度動かし、いまもその `name` の操作が出ているかを確かめる（画面から来た内容は信用しない）。
2. そのとき宣言された欄だけを受け付ける（宣言のない欄・4000字を超える文・制御文字・選択肢にない値・欠けた必須欄は断る）。
3. パネルのリクエストに `"action": {"name", "input"}` を添えてもう一度動かし、答えのパネル（`hint` が結果の知らせ）を表示する。

プログラムはふだんの拡張パネルと同じ制限で動き、人の許可（`CPT_CONSOLE_GRANT`）は受け取りません。人だけの cpt の操作は、これまでどおり `person` の操作です。

## 予定（`agenda` パネルと `calendar` 表示）

`agenda` パネルは `cpt agenda` を `calendar` 表示（月・週・一覧）で出します。期限切れは赤、24時間以内の期限は黄、予定は青、契約の終わりは灰色です。バッジの数は「期限切れ・24時間以内」で、概要のタイルにもなります。パネルの `options = { from = "…", to = "…" }` で読む範囲を広げられます。人の許可がある（`cpt-console gui` を端末から人が許した）ときだけ、「予定を足す」「済みにする」「変える」「取りやめる」が出ます。日時の欄（`datetime`）は日付だけでも、時刻を入れればブラウザのタイムゾーンを付けて渡します。

取り込んだカレンダーからの候補（`cpt agenda` の `proposals`）は点線で出ます。人の許可があれば「受け入れる」（件名・日時を直してから）と「見送る」、見るだけの画面ではそのコマンドのコピーです。

`calendar` 表示は拡張のパネルも使えます：`{"type": "calendar", "entries": [{"key", "start", "end"?, "title", "subtitle"?, "tone"?, "badges"?, "compartment"?, "pending"?, "actions"?, "detail"?}]}`（`pending`：まだ予定ではない候補、点線）。`start`/`end` は `YYYY-MM-DD`（その日まる1日）か、ゾーン付きの RFC 3339 です。

## 成果物のレビュー（`review`）

作業パネルで届いた（`delivered`）Work には「レビューする」が出ます。成果物の Markdown（レシピの `artifact` の `.md`。議事録なら `work/minutes/<sid>.md`）を1行ずつ出し、同じ名前の `.html`（`render-minutes` などで描いたもの）が横にあれば「見た目を見る」で枠の中に出します。

- **直す・コメントする**：行をクリックして書き直し、行の中の文を選んで「選んだ文にコメント」（キーボードで押したときは、そのときの選択を使います。選択は1回使うと消えます）。保存すると **新しいレビューの回** を1つ書きます。前の回は上書きしません。
- **置き場所**：そのコンパートメントの取り込み元 `reviews`（ラベルに `[intake.reviews]` `kind = "drop"`。レシピは付けない）の、cpt が示すフォルダ（`cpt intake status` の `drop_into`）に `<名前>--<work>--review-NNN.json`。Work の id が名前に入るので、同じファイル名の成果物（`work/minutes/s1.md` と `work/summary/s1.md`）でも回は混ざりません。数えるのも出すのも、中身の `work` と `artifact` がその Work と成果物のものだけです（前の形 `<名前>--review-NNN.json` も、中身がその Work を指していれば読みます）。回の番号は、ある回と、ログで答えた `## Round N` のうち大きいほうの次です。受信箱の保持期限（`[keep] inbox`）で古い回が消えても、ログで答えた番号を使い直しません。点で始まる一時ファイルに書いてから、名前が無いときだけリンクします。ほかの場所には書きません。`cpt intake poll` が取り込み、ハッシュを監査ログに残します。レシピが無いので Work は開きません（成果物1つに Work 1つ）。
- **中身**（`cpt.artifact-review/1`）：回、いつ、成果物の sha256（横の HTML があればその sha256）、コメント（`line`、選んだ文 `quote`、`note`、その行 `context`）、修正（`line`、`before`、`after`）、`"reviewer": "person"`。`before` と `context` はコンソールが読んだファイルから作り、画面が送ったものは使いません。
- **確かめること**：保存できるのは人の許可のあるコンソール（端末から `cpt-console gui`）だけです。画面を開いた後で成果物が変わっていたら保存せず開き直しを求めます。選んだ文がその行に無い、表の区切りやコメント行を直す、空のコメント、制御文字、多すぎる指摘（500件まで）は断ります。
- **判定**：差し戻しは今までどおり人の `cpt work review <id> --verdict rework`（このコンソールの「判定する」、または端末）です。最新の回から作った理由（「レビュー第N回（inbox/reviews/…）：コメントN件・本文の修正N件。すべてを … に反映し、…review-log.md の「## Round N」に…」）が、判定の欄にあらかじめ入っています。コピーもできます。
- **履歴**：「これまでのレビュー」に、回・いつ・コメント数・修正数・対応済みか（書き手が成果物の横の `<名前>.review-log.md` に `## Round N` を書いたか）・レビューした版の sha256 を出します。テキストでは `cpt-console review <コンパートメント> <work>`（`cpt.artifact-review-history/1`）、最新の回の理由だけなら `--reason`。
- **読むファイルの守り**：成果物、描いたページ、回、ログは、読むその時に、リンクでないこと、コンパートメントのフォルダの中で、その中に入れ子になった別のコンパートメント（`cpt label show` が示すもの）の中でないことを確かめ、開いたファイルが確かめたファイルと同じであること（Unix では dev・inode）を確かめてから読みます。画面を開いた後や枠のアドレスを渡した後でリンクに差し替えられたファイルは読みません。取り込み元のフォルダは、作る前と作った後に確かめます。
- **描いたページの守り**：枠のページは、API の鍵で取った1回限りのアドレス（60秒）で配り、`sandbox`（スクリプトは動かない）と `default-src 'none'`（何も読み込まない。インラインのスタイルだけ）の CSP を付けます。コンソールのページの CSP は `frame-src 'self'` だけ広げました。

議事録キットでの使い方は `kits/meeting-minutes/README.md` の「会議の後：レビューと更新」です。

## 設定の場所と起動

Console は、`cpt` と同じ設定フォルダー（`CPT_CONFIG_DIR`、なければ `~/.config/cpt`）を使います。専用の設定を持つツリーでは、その2つを合わせて起動します。

```sh
CPT_CONFIG_DIR=/abs/config CPT_STATE_DIR=/abs/state cpt-console gui
```

合っていないと、許可したはずの接続や登録したはずの拡張が「ない」ことになります。ツリーのラベルが許す接続をいまの設定が定めていないときは、起動した端末と画面の上に知らせます。使っている設定の場所は、画面の左下に出ます。

## 小窓（手前に置ける小さな窓）

上の 🐬 か、コマンドパレットの「小窓」で開きます。別の仕事をしながら、待っているものに気づいて答えるための窓です。常駐アプリは要りません。

- **案内役**が、判断待ち・保留・実行中の件数を伝えます。文は件数から決まった言葉で作り、AI は使いません。
- **判断する**：トリアージ（`q`）と同じ部品で、1件ずつ答えます。取り消しにくいものは、もう一度確かめてから実行します。成果物のレビューや入力の多いものは、Console に移って行います。キーでの即答はできません（手前にある窓で、打ち間違いが判断にならないように）。待っているものがなくても押せます。「練習する」を押すと、作り物の1件で操作を試せます（どこにも送りません）。
- **よくある仕事**：`cpt do` ができることの一覧をボタンで並べます。押すと Console に計画が出て、始めるのはそこで人が決めます。
- **頼む**・**認証情報**・**Console を開く**：Console のその画面へ移ります。
- 開いたときと「たたむ」の後は、件数と、絞り込み中なら区画の名前だけを出します。中身は「判断する」を押すまで出ません。画面を共有しているときは、たたんでください。
- 許可・鍵・検査は Console のものをそのまま使い、小窓は何も保存しません。Console のタブを閉じると小窓も閉じます。
- 手前に固定できるのは Chrome と Edge です（Document Picture-in-Picture）。ほかのブラウザでは、固定されない小さな窓で開きます。

## 声で入力する（押して話す）

`ext/console.toml` に `[cpt.uses.dictate]`（または、プログラムを直接書く `[voice]`）を書くと、上の欄に 🎙 が出ます。押している間（またはキーを押している間）だけ録音し、離すと文字にして、直前にいた入力欄に入れます。入力欄がなければ、聞き取った文を見せます。**自動では送りません**：確かめて、送るのは人です。

- ブラウザーの音声認識（外部のサービスに音声を送るもの）は使いません。ページが録音を 16 kHz モノラルの WAV にし、自分のコンソール（`POST /api/voice`、60 秒まで）に送ります。コンソールは登録したプログラムだけを固定した sha256 で動かし、音声は保存しません。返すのは文字だけです。
- **`[cpt.uses.dictate]`** なら、どのプログラムが聞くかは提供する側（`ext/voice.toml` の `[cpt.provides."cpt.voice-dictate/1"]`）に1か所だけ書きます。だれに聞かせてよいかはコンパートメントごとに決まるので、先にコンパートメントを選んでから話します。選んでいなければ録音しません。使えないときは理由を出します（`cpt ext resolve console dictate --compartment <c>` と同じ）。`ext/console.toml` の `[cpt] scopes` に、使うコンパートメントを入れます。
- **`[voice]`** は今までどおり使えます。`cpt-voice transcribe-utterance <provider>` は会議の文字起こしと同じ `ext/voice.toml` のプロバイダーを使います（[projects/voice/README.md](../voice/README.md)）。プロバイダーは「設定 › 音声・機器」のフォームで設定できます。
- ページがブラウザーに求めてよいのはマイクだけです（`Permissions-Policy: microphone=(self)`。カメラ・位置・画面の取り込みは求めません）。

## 人の判断は、許可がある画面で

端末から `cpt-console gui` を起動すると、コンソールは `cpt console grant` を呼び、動いているあいだ人の代わりに動きます。標準入力が端末でないときと `--view-only` のときは見るだけです。`cpt console grant` 自体は人が端末で行う操作のままで、画面から自分に許可は出せません。

許可があるとき、画面が実行するのは `src/actions.rs` の `PERSON` だけです。`cpt queue answer`、`cpt work review`、`cpt ext accept`、`cpt agenda`（add、change、done、reopen、cancel、accept、decline）、`cpt unhold`、`cpt autonomy`（check、mode、init）、`cpt matter abandon`、`cpt act settle`、`cpt knowledge promote`、`cpt mcp revoke`、`cpt hold`、`cpt stop`、`cpt release`、`cpt decisions`（raise、propose、decide、confirm、reopen、withdraw、correct）です。

見るだけの画面はこれらを実行しません。「端末で…」は、`TERMINAL` に書いたコマンドだけを入れた端末を開きます（空の端末、`queue`、`sessions`、`work review`、`ext status`、`ext accept`、`decisions list`、`decisions show`、`send inspect`、`secret setup`）。理由を添えた `cpt stop` と `cpt hold` は、許可が無くても画面から実行します（中核の外のプログラムに許されている操作です）。

登録した surface が答えてよい拡張の質問は、許可が無くても `cpt dialog` で答えます。ほかのコンパートメントの情報を含む質問は、許可が無い画面では内容を出さずに「待っている」ことだけを示します。

## GUI の守り

127.0.0.1 だけで待ち受け、要求の大きさは 1 MiB まで（押して話すの音声だけは 60 秒分まで）です。Host が違う要求（DNS rebinding）と他サイトからの要求（Origin）は断ります。アドレスの `#k=…` の鍵がないと API は答えません（`#` の後ろなので送られも記録されもしません）。CSP は `script-src 'self'`（インラインのスクリプトなし）、データはすべて textContent で描き、HTML として読みません。

## 本人用の機器から仕事を始める

設定の「コンパートメント」で新規作成時に「本人用」を選べます。設定ホームの「入力から仕事まで」で作業先、入力元、受け手、手動のレシピを確認できます。初回の設定例を開き、必要な設定を各区画のラベルに追記します。保存後や作業先を変更した後は「経路を再確認」で作業先の期限と受け取り設定を更新してください。入力元は最初の6件を表示し、残りは展開できます。本人用の指定が重複している場合や停止中の区画に残っている場合は、録音例を表示しません。表示だけで録音・撮影は始まりません。[機器の設定と確認手順](../../docs/reference/agenda.md#device)
