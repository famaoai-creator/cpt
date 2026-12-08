# cpt-console

人が cpt とやり取りするためのコンソールです。画面（GUI、この機械のブラウザで開くページ）とテキスト表示があり、**設定ファイルは1つ（`<config>/console.toml`）を共有します**。TUI を作るときも同じ設定・同じパネルの型を使います。

```sh
cpt-console init          # <config>/console.toml を、説明つきで書く
cpt-console check         # 設定の問題、見つけた cpt・ツリー・コンパートメント・パネル
cpt-console gui           # GUI（127.0.0.1 のみ。アドレスを表示してブラウザで開く）
cpt-console show work     # レイアウトをテキストで（TUI の出発点）
cpt-console panel decisions --json   # パネル1つを cpt.panel/1 で
```

管理ツリーの中（またはその下）で起動します。`root` / `cpt` は設定でも指定できます。

## 骨格

| 層 | 中身 | ファイル |
|---|---|---|
| 設定 | 見た目・レイアウト・キー。GUI からも書き換えられる（コメントは残る） | `src/config.rs`, `console.example.toml` |
| モデル | パネルの形 `cpt.panel/1`（table / tiles / list / timeline / calendar / text / error / a2ui と拡張の型）と、できること（action） | `src/model.rs` |
| 組み込みパネル | cpt の JSON から作る：summary, queue, questions, works, sessions, context, decisions, agreements, holds, agenda, cost, audit, extensions | `src/panels.rs` |
| 拡張 | パネルを書くプログラム、表示スクリプト、端末の開き方（`ext/console.toml`、承認制） | `src/extension.rs` |
| 操作 | 顔から来た action をここでもう一度確かめて実行 | `src/actions.rs` |
| 顔 | GUI（`src/server.rs` + `assets/`）、テキスト（`src/text.rs`） | |
| 部品 | Kyberion の UI キット（A2UI `kyberion-base` の描画部品、KDS のトークンと CSS）の写し | `assets/kyberion-ui/`, `src/ui_assets.rs`, `tools/sync-kyberion-ui.py` |

cpt はプログラムとして呼びます（リンクしません）。どのパネルもセッションの外で人が読めるものだけを読み、何も決めません。

## 設定（`<config>/console.toml`、GUI と TUI で共通）

運用者の承認は要りません：**何を動かすかは書けない**からです（プログラムは下の `ext/console.toml`）。GUI の「設定」から、テーマ・密度・アクセント色・文字の大きさ・言語・更新間隔・最初のレイアウト・レイアウトの編集・ファイルの直接編集ができます。保存の前に検査し、通らないものは書きません。

```toml
start = "overview"
tabs = ["overview", "work", "agenda", "decisions", "sessions", "audit"]
locale = "ja"                 # ja | en

[look]
theme = "auto"                # auto | light | dark | 自分のテーマ
style = "standard"            # KDS のスタイル：standard | editorial | midnight-signal | graphite-executive | aurora | paper-minimal
density = "comfortable"       # comfortable | compact
accent = "#2f6fed"
font_scale = 1.0

[refresh]
seconds = 15

[keys]                        # どの顔でも同じキー。"g o" のように続けて押すものも
"g o" = "layout overview"
"ctrl+k" = "palette"

[theme.calm]                  # テーマ：base と、変えたい色（bg surface raised fg muted line accent ok warn bad info）
base = "dark"
colors = { bg = "#14181f", accent = "#5fb3a1" }

[layout.overview]             # レイアウト：列数と、パネルの並び
title = "概要"
columns = 12
[[layout.overview.panel]]
use = "queue"                 # 組み込みパネル、または ext:<名前>
span = 7                      # 幅（列）
rows = 2                      # 高さ
filter = { compartment = "company-a" }
refresh = 30                  # このパネルだけの更新間隔
options = { lines = 80 }      # パネルごとの指定
```

キーで使えるコマンド：`layout <名前>`, `refresh`, `pause`, `search`, `palette`, `help`, `settings`, `theme`, `compartment`, `focus-next`, `focus-prev`, `drawer-close`。

## 拡張（`<config>/ext/console.toml`、承認制）

cpt が管理する運用者のファイルです。`cpt ext accept` で人が承認するまで何も動かず、プログラムとスクリプトは sha256 で固定します。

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

[terminal]                    # 端末の開き方（なければ OS の端末）。{script} に実行する行が入る
command = ["/usr/bin/open", "-a", "iTerm", "{script}"]

[cpt]
surface = true                # 拡張からの質問に GUI で答える（console.toml に surface = "console"）
scopes = ["company-a"]
```

- **パネルのプログラム**は標準入力で `{"schema":"cpt.panel-request/1","panel":…,"filter":…,"options":…,"locale":…,"compartment":…}` を受け取り、`cpt.panel/1` を1つ書きます。ツリーのフォルダで、環境変数を消して動き、1 MiB・タイムアウトで打ち切ります。書いたものは検査します（色調・列の種類・action の種類）。
- **パネルのファイル**は `[[panel]]` に `file` と `sha256` を指定します。`file` と `command` はどちらか一方を指定します。`sha256` は 64 桁の十六進数です（大文字でも照合できます）。`file` は絶対パス、または `ext/console.toml` からの相対パスです（`..` で外へは出られません）。Console は最大 1 MiB の `cpt.panel/1` を読み、読んだ bytes そのもののハッシュとパネルの内容を検査します。ファイルのパネルは静的です：filter・compartment・locale の request は渡されません。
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
2. panel 本体を `<config>/ext/console/panels/<project>.json` にコピーします。checkout の絶対パスは登録に残りません。
3. `<config>/ext/console.toml` に `[[panel]] name = "project-<project>"` を登録し、`file = "console/panels/<project>.json"` と sha256 を書きます。同じ panel は二重に追加せず、前の登録を置き換えます。登録ファイルは cpt と同じ 256 KiB 上限で読みます。
4. `<config>/console.toml` に `[layout.projects]` とその panel を追加します。新しく作る layout のタイトルは `locale` に合わせます。すでに配置されていれば変えません。登録だけ行いたいときは `cpt-console project-panel install --no-layout ...` を使います。

`<config>/ext/` の下は cpt が governed files として fingerprint するので、コピー後の panel や登録が変わると `cpt ext status` に出て、人が `cpt ext accept` するまで自動利用は止まります。`install` は承認しません。panel を置く governed folder が実フォルダではなくリンクや普通のファイルだった場合、install は拒否します。fingerprint の対象外へ panel が逃げるのを防ぐためです。

`project-panel check` は contribution 自体の検査に加えて、現在の登録状態を表示します。表示する sha256 は元ファイルの見た目ではなく、install が書く正規化した panel JSON のハッシュです。

- `not-installed`: まだ登録されていません
- `current`: 登録済み asset と sha256 が contribution と一致しています
- `update-available`: contribution・asset・pin のどれかがずれています。同じコマンドで再 install できます
- `asset-missing`: 登録だけ残っていて asset がありません
- `registration-conflict`: 同じ panel 名が別の file を指しています。install 前に `<config>/ext/console.toml` を確認してください

あわせて `governed accepted` / `governed pending` を表示します。`current` でも `pending` の間は、人が変更を見て `cpt ext accept` するまで使えません。

パネルを更新するときは同じコマンドで再 install し、差分を確認して `cpt ext accept` します。GUI の Projects タブ、`cpt-console show projects`、個別の `cpt-console panel ext:project-documents --json` で表示できます。`panel.hint` は GUI とテキスト表示の両方に出ます。コマンド例に `$CPT` などの placeholder を含めるときは、hint で実際の値に置き換えることを案内してください。

静的パネルはプロジェクトの入口やコマンド案内に向きます。compartment や filter に応じた live data を出すパネルは、上記の `command` panel としてプロジェクト側に実装してください。独自の描画が必要な場合は `[[view]]` を使います。

## 画面の部品（Kyberion の UI キット）

GUI の部品と見た目は Kyberion の UI キットの写しです（`assets/kyberion-ui/`、MIT）。

- 依存なし・ビルドなしの ES モジュールで、DOM は createElement/textContent だけで組みます（innerHTML を使わない）。`/ui/<file>` で配り、CSP は `script-src 'self'` のままです。
- 色はすべてキットのトークン（`--kb-ui-*`）です。`look.theme`（light/dark）、`look.style`（KDS スタイル）、`[theme.<name>]` の色がトークンを上書きします。
- 写しの出どころ（コミット）と各ファイルの sha256 は `assets/kyberion-ui/SOURCE.json` にあり、テストが照合します。手で直さず、取り込み直します：

```sh
projects/console/tools/sync-kyberion-ui.py /path/to/kyberion
```

## 予定（`agenda` パネルと `calendar` 表示）

`agenda` パネルは `cpt agenda` を `calendar` 表示（月・週・一覧）で出します。期限切れは赤、24時間以内の期限は黄、予定は青、契約の終わりは灰色です。バッジの数は「期限切れ・24時間以内」で、概要のタイルにもなります。パネルの `options = { from = "…", to = "…" }` で読む範囲を広げられます。人の許可がある（`cpt-console gui` を端末から人が許した）ときだけ、「予定を足す」「済みにする」「変える」「取りやめる」が出ます。日時の欄（`datetime`）は日付だけでも、時刻を入れればブラウザのタイムゾーンを付けて渡します。

取り込んだカレンダーからの候補（`cpt agenda` の `proposals`）は点線で出ます。人の許可があれば「受け入れる」（件名・日時を直してから）と「見送る」、見るだけの画面ではそのコマンドのコピーです。

`calendar` 表示は拡張のパネルも使えます：`{"type": "calendar", "entries": [{"key", "start", "end"?, "title", "subtitle"?, "tone"?, "badges"?, "compartment"?, "pending"?, "actions"?, "detail"?}]}`（`pending`：まだ予定ではない候補、点線）。`start`/`end` は `YYYY-MM-DD`（その日まる1日）か、ゾーン付きの RFC 3339 です。

## 人の判断は端末で

- cpt の判断（`cpt queue answer`）、作業の判定（`cpt work review`）、承認（`cpt ext accept`）は**画面から答えません**。「端末で…」を押すと、そのコンパートメントのフォルダで決まったコマンドだけを入れた端末が開きます（許すコマンドは `src/actions.rs` の一覧）。
- 画面から実行するのは、拡張の質問への答え（登録した surface として `cpt dialog`。cpt が答えてよい質問かを確かめます）と、理由を添えた `cpt stop` / `cpt hold` だけです。
- ほかのコンパートメントの情報を含む質問は、内容を出さずに「待っている」ことだけを示します。

## GUI の守り

127.0.0.1 だけで待ち受け、Host が違う要求（DNS rebinding）と他サイトからの要求（Origin）は断ります。アドレスの `#k=…` の鍵がないと API は答えません（`#` の後ろなので送られも記録されもしません）。CSP は `script-src 'self'`（インラインのスクリプトなし）、データはすべて textContent で描き、HTML として読みません。
