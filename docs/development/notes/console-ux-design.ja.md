---
type: design-note
state: implemented
checked: 2027-01-01
---
# Console を「ここだけで仕事が済む場所」にする設計案

> 設計の記録です。仕様ではありません。現在の仕様は [projects/console/README.md](../../../projects/console/README.md)、残りの予定は [ロードマップ](../roadmap.md) にあります。

状態：P0〜P6 を実装済み（§10、§11）。§1 の「いま」「今」は着手前の状態です。検討は 2026-12-10、前提は `origin/main`（8fe0887）。今日の画面、窓口（desk）との会話、成果物のレビュー、ライブ更新、拡張パネル自身の操作（`program`）が入った版です。

利用者の声：

- 設定で、意味の分からないパラメータを直接打たないといけない。
- モデルの候補が Claude のものしか出ない。
- 何をするために何を設定するのかが分からない。
- 拡張（projects/、kit）から設定を差し込み、反映されたかを確かめたい。
- 音声で指示したい。
- T3 Code のように、会話・Canvas・成果物を並べて見たい。
- kit を見て、動かして、結果を確かめるところまで Console でしたい。

この文書では、まず原因を確かめます。次に参考にした流れを整理し、開発ポリシー（[development-policy.md](../../development-policy.md)）を守る設計と、段階的な進め方を示します。案は別の観点（Fable のアドバイザー）でもレビューし、指摘を反映しました（§12）。

## 1. いまの原因（main でも残っているもの）

| 症状 | 原因（コード） | 分類 |
|---|---|---|
| モデルが Claude だけ | 中核の `src/context.rs` にモデル表が `const CLAUDE` として直書きされている。`cpt models` はそれを返すだけで、Console の候補（datalist）もそこから来る | **ポリシー §1 違反**（ツール固有の情報が中核にある） |
| エージェント・エフォートの候補が決め打ち | `app.js` の `AGENTS` と `EFFORTS` が直書き。アダプターの `Describe.efforts` を使っていない | 画面側に事実を持たせている |
| パラメータを直接打つ | LLM 契約の「使ってよいモデル」と、ロールの `llms`・`connections`・`write` がカンマ区切りの入力欄。運用者ファイル（`ext/*.toml`）は生の TOML 編集だけ | 選択肢の出どころ（cpt の JSON）はあるのに、フォームが使っていない |
| 何のための設定か分からない | 設定画面のタブが設定ファイルの単位（見た目・レイアウト・LLM・コンパートメント・運用者ファイル・キー・ファイル・拡張） | 入口が「ファイルの構造」で、「やりたいこと」になっていない |
| 反映されたか分からない | 保存後は「承認が必要です」のトーストだけ。承認待ちの一覧も、効いたかの確認もない | 状態が見えない |
| kit が見えない | Console に kit のパネルも操作もない。`cpt kit list/status` はすでにある | 画面がないだけ |

main ですでに解決しているもの：

- 会話は desk（`ext:desk-chat`）で、スレッドは `ext:desk` で見られる。
- 成果物はレビューで見られる。Markdown は行単位で、HTML はスクリプトを止めた枠（`/frame/<ticket>`、`sandbox` の CSP）で表示する。
- 変更はライブで反映される（`/api/events`）。

## 2. 参考にした流れ

| 参考 | 取り入れること | 避けること |
|---|---|---|
| macOS のシステム設定 | 左にサイドバーと検索、右にグループ化した行。`⌘,` で開く。既定値を良くし、詳細は奥に置く | 深い階層 |
| macOS の設定アシスタント、Windows の OOBE | 1画面に判断1つ。「あとで」と再開を必ず用意する | 強制の一本道、モーダルのウィザード |
| Windows 11 設定のホーム | 最初の画面に推奨のカードを置き、カードから設定へ直接移る。カードは3〜4枚まで | 宣伝のようなカード |
| Fluent の SettingsCard と SettingsExpander | 1行に見出し・説明・右端の操作を置く。詳細は行を開くと出る。生の TOML は最下段 | |
| Stripe、Linear のオンボーディングのチェックリスト | 各項目から、設定ページの同じフォームへ深いリンクで移る。ウィザード専用のフォームは作らない | 進捗率のゲーム化 |
| iOS の許可の事前説明 | 端末を開く前に「次は責任を引き受ける操作です」と一文で伝える | |
| Fluent の InfoBar | 状態は操作の横に常に出す。消えるトーストに頼らない | |
| T3 Code | スレッド・会話・差分を並べる。スレッドの見出しに、そのスレッドの権限のモードを出す | 何でも1画面に入れること |
| デザイン賞の評価軸（Apple Design Awards の Interaction、Inclusivity など） | キーボードだけで全部の操作ができる。スクリーンリーダー。色だけに頼らない状態表示。ja/en | 演出のための動き |

ここから Console の規則を5つ決めます。

1. **入口は「やりたいこと」にする。** ファイルや表の名前は奥に置く。
2. **選べるものは選ばせる。** 候補は画面に持たせず、cpt の JSON から取る。ないときだけ「その他（入力）」にする。モデル ID を最初に見せない。
3. **状態を操作の横に常に出す。** 状態は「下書き → 承認待ち → 有効」の3つ。
4. **生の編集は最後の手段として残す。** 今の TOML 編集は「詳細」に畳み、消さない。
5. **人だけの操作は端末へ送る。** そのとき、なぜ人なのかと、任せる場合に書く規則を添える（ポリシー §2・§5）。

## 3. 全体像

既存の仕組みは使い続けます。パネル（`cpt.panel/1`）、レイアウト、今日の画面、desk、レビュー、ライブ更新です。足すのは次の3つです。

| 画面 | 役割 | 中身 |
|---|---|---|
| 設定（作り直し） | やりたいこと別と項目別 | §4、§5 |
| キット（新しい組み込みパネル） | 一覧、準備、実行、結果 | §6 |
| 作業（今あるもののレイアウト） | 会話と Canvas | §7 |

```
┌ cpt ─────────────────────────────────────── ライブ ● 🎙 ⌘K ⚙ ┐
│ 今日 │ 作業 │ キット │ 予定 │ 判断 │ 記録                       │
├──────────────────────────────────────────────────────────────┤
│ 作業 = ext:desk（スレッド）＋ ext:desk-chat（会話）＋ レビュー（Canvas）│
│ ┌ スレッド ───┐┌ 会話 ─────────────────┐┌ Canvas ────────────┐ │
│ │ ● 議事録 #12 ││ 人: 12/9 定例の議事録を ││ minutes.md │ 見た目 │ │
│ │ ○ PR #48     ││ 窓口: writer で開きます ││ （行ごと・コメント） │ │
│ │              ││ 報告: 届きました       ││ 回 2 / 差し戻し 1  │ │
│ │              ││ [ 窓口に話す… 🎙 ⏎ ]   ││ [端末で判定する]   │ │
│ └──────────────┘└────────────────────────┘└────────────────────┘ │
└──────────────────────────────────────────────────────────────┘
```

## 4. 設定画面の作り直し

### 4.1 構成

```
┌ 設定 ───────────────────────────────────────────────────┐
│ 🔍 設定を検索          │ ホーム                          │
│ ─────────────          │ ┌ やりたいこと ───────────────┐ │
│ ◎ ホーム               │ │ 🗒 議事録（meeting-minutes） あと2つ › │
│ ─ やりたいこと ─       │ │ 🔧 Issue から PR まで        準備OK › │
│   （キットごとに1つ）  │ │ ＋ キットを探す                   › │
│ ─ 項目 ─               │ └─────────────────────────────┘ │
│   AI（LLM・モデル）    │ ┌ 承認待ち ───────────────────┐ │
│   コンパートメント     │ │ connections.toml, ext/voice.toml   │
│   音声・機器           │ │ 次は責任を引き受ける操作です [端末で] │
│   見た目・キー         │ └─────────────────────────────┘ │
│ ─ 詳細 ─               │ ┌ 確かめること ───────────────┐ │
│   運用者ファイル（生） │ │ ⚠ Codex: ログインが必要 [端末で]  │
│   console.toml（生）   │ └─────────────────────────────┘ │
└────────────────────────┴─────────────────────────────────┘
```

- 検索は、項目のラベル、説明、設定キー（`look.accent` など）、キット名を対象にします。既存のコマンドパレット（`ctrl+k`）にも同じ項目を出し、選ぶとその操作の場所へ移ります。
- 「承認待ち」は `cpt ext status` から作り、常に出しておきます。「確かめること」は `cpt llms` と `cpt-console check` から作ります。

### 4.2 AI（LLM・モデル）

今は「契約」「この機械で見つかった LLM」「コンテクストの窓」の3つに分かれています。これを1つの流れにします。

```
AI
 ├ この機械で使えるもの（cpt llms）
 │   Claude Code  ✓ 使える          [契約を作る]
 │   Codex        ⚠ ログインが必要  [端末でログイン]
 └ 契約（connections.toml）
     b-sonnet   Claude Code ・ 標準 ・ エフォート medium   [›]
       └ 開くと：
         エージェント     [Claude Code ▾]           ← cpt llms
         既定のモデル     ( 速い | 標準 | 深い ) ▸ ID を選ぶ  ← アダプターの models（tier 順）
         使ってよいモデル ☑ Sonnet 5.5 ☑ Haiku 5.5 ☐ Opus 5.5   ← 同上
         エフォート       [low | medium | high]      ← アダプターの efforts
         コンテクスト     1M ／ 出力 128k（アダプターの値。上書きは「詳細」）
```

- エージェントを変えると、モデルとエフォートの候補がそのエージェントのものに替わります。
- 最初は「速い・標準・深い」（`tier`）を見せ、モデル ID は開いたときだけ見せます。
- 「使ってよいモデル」が空なら「制限なし」と表示します（今の動きのまま）。

### 4.3 コンパートメント

- 「使ってよい LLM・接続」（`allow`）は、今のままチェックボックスにします。
- ロールの `llms` と `connections` は、そのコンパートメントの `allow` の中から選ぶチェックにします。ロールは狭めるだけなので、`allow` の外は候補に出しません。
- 「指定しない（狭めない）」と「何も許さない（空）」は、別の選択肢として出します。今の「空欄なら null」という分かりにくい規則はなくします。
- `write` はフォルダを候補から選び、ほかのフォルダは入力します。候補は `work/…`、`out/…`、レシピの `artifact` から作ります。
- **広げる変更と狭める変更は、色と文言を分けます。** 書き込み先、シェル、接続が広がるときは平易な言葉で示します。例：「このロールはシェルを使えるようになります」。

### 4.4 反映の表示（3つの状態）

```
下書き ──人が画面で保存（cpt が検査）──────────────────────▶ 有効
AI・プログラムが書いた変更、注意が要る変更 ──▶ 承認待ち ──人が cpt ext accept──▶ 有効
                                                    （注：次のセッションの起動から）
```

- 検査を通らなければ保存しません。理由はその欄の横に出します（ポリシー §5：何が起きたかと、どう直すか）。
- 「有効」は Console が覚えている値ではありません。毎回 `cpt ext status` と cpt の読み直しで確かめた結果です。たとえば `cpt connections` の項目や、`cpt kit status` の `adopted` を見ます。
- 起動時に読む設定（label、connections）には「動いているセッションには効かない」と注記します。

## 5. 拡張から設定を差し込む（候補の出どころと書き込みの道）

### 5.1 候補は cpt の JSON から取る

| 候補 | 出どころ | 今 |
|---|---|---|
| エージェント | `cpt agents`（アダプターの `Describe`） | `app.js` の `AGENTS` に直書き |
| モデル | アダプターの `model_limits`（`tier` を新設）と `models.toml`（`agent`・`tier` を新設）を `cpt agents` で | エージェントごとに分かれていなかった |
| エフォート | アダプターの `Describe.efforts`（既存） | `app.js` の `EFFORTS` に直書き |
| 接続・LLM 契約 | `cpt connections` | 使っている |
| コンパートメント・取り込み元 | `cpt label show`、`cpt intake status` | 使っている |

**中核の是正（P1、実装したもの）**：main ではすでに Claude の表が claude アダプターの `model_limits` に移っていたので、足したのは次の3つです。

- `ModelLimit` に閉じた値の `tier`（`fast`・`balanced`・`deep`、`cpt_adapter::TIERS`）を足しました。claude アダプターは名前から区分を出します（haiku→fast、sonnet→balanced、それ以外→deep）。WASM の wire は `#[serde(default)]` なので、古いモジュールは区分なしで応じます。
- `models.toml` の各行に `agent` と `tier` を書けるようにしました。アダプターがモデルを挙げないエージェントでも、運用者が一覧を足せます（`context` がない行は一覧のためだけの行で、窓の計算には使いません）。
- `cpt agents`（`cpt.agents/1`）を足しました。エージェントごとに、表示名・サインインの仕方・`efforts`・`models`（`models.toml` の行が先、そのあとアダプターの行。各行に `source`）を返します。Console の AI の画面はここだけを読みます。

`tier` を閉じた値にするのは、自由文が翻訳されず、古くなるからです。画面は「速い・標準・深い」と訳して出します。アダプターが挙げないモデルも「その他（入力）」で使えます。

### 5.2 運用者ファイルの書き込み道（main にすでにある）

main ではすでに `cpt config get` / `cpt config put`（`if_sha256` つき）があり、Console の `write_operator` はこれだけを使っています。フォームも、キットの依頼を足すのも、この道を通します。新しい中核の書き込み口は足していません。

### 5.3 フォームの定義（表示だけ）

プロジェクトが、自分の運用者ファイルの入力欄を宣言します。

- **形**：独自の書き方は作りません。`schemas/` と同じ JSON Schema の部分集合に、`x-choices-from`・`x-entry-choices-from`・`x-order`・`x-collapsed` を足すだけにします。選択肢は閉じた列挙で、`agents`、`llms`、`connections`、`compartments`、`compartment-folders`、`efforts`、`models`、`roles`、`channels`、`intakes` のどれかです。
- **必要な役割**：フォームは、プログラムがラベルに求める役割を `roles` で宣言できます。Console に特定の拡張の役割は書きません。足すときはキットの依頼と同じ道（`cpt label check` → 広がる内容の確認 → `cpt label edit`）を通します。
- **進み方**：入れる・項目を決めて有効にするの2つは、どのフォームでも同じ順と同じ表示です。承認は、待っている変更があるときだけ加わります。
- **表示と形の確かめ**：Console はフォームが名指しする鍵だけを書き、型・列挙・範囲・絶対パス・必須を確かめます。値がそのファイルとして正しいかは、それを読むプロジェクトが決めます（読むときに断ります）。プロジェクトは `[[form]]` に、sha256 で固定した検査（`check`、`cpt.settings-check-request/1` → `cpt.settings-check/1`）を登録できます。登録されていれば、コンソールは保存の前に尋ね、断られたら書きません。最初は `cpt-voice check-settings` です。
- **入れ方**：今の `console.panel.json` の contribution に `kind = "form"` を足します。入れ方（`cpt-console project-panel install`、`ext/console/` に固定、`cpt ext accept`）は増やしません（ポリシー §4）。
- **最初のもの**：`ext/voice.toml`（`projects/voice/console.form.json`）、`ext/media.toml`（`projects/playground/console.form.json`。`[[grants]]` と `[cpt]` は書かずに残す）、`ext/desk.toml`（`projects/desk/console.form.json`。窓口ごとの役割と `[cpt] scopes` を選ぶ）です。

## 6. キット

### 6.1 キットのページ＝やりたいことの手順（新しい仕組みは足さない）

`cpt kit status <名前> --compartment <c>` は、すでに次を返します。

- 要求（label・connections・autonomy）ごとの `adopted` と、採用する文面 `text`
- 必要な定義（`requires`）ごとの `need`、`why`、`present`

「あと2つ」はここから作れます。**キットに新しい宣言（`cpt.kit/3`、シナリオのファイル）は求めません。**（のちに `cpt.kit/3` は、キットが使う他の拡張の機能を示す `[uses]` のために使われました。シナリオではありません。） 確かめに使うのは、決まった種類だけです（`kit-installed`、`ext-accepted`、`kit-adopted`、`requires-present`、`llm-contract`）。任意のコマンドや JSON のパスは評価しません。

```
議事録（meeting-minutes v2）   コンパートメント [company-a ▾]        あと 2 つ
 ✓ 1. キットを入れる
 ✓ 2. 入った変更を承認する
 ● 3. 取り込み元と役割をラベルに足す           [差分を見る]
        ＋ 取り込み元 transcripts（drop）・materials（drop）
        ＋ レシピ minutes（1日10件まで）
        ＋ ロール minutes-writer：work/minutes に書く・シェルなし・接続なし
 ○ 4. 議事録の書式を決める（必須：cpt.minutes-format/1）   [書式を作る]
 ○ 5. 用語集（任意：cpt.glossary/1）                        [あとで]
 ─────────
 準備ができたら：文字起こしを置くと、議事録の作業が始まります   [ファイルを置く]
```

- **キットの要求文は信頼できない入力です。** 一括採用のボタンは作りません。それを置くと、キットが事実上許可を与えることになるからです。
- 採用は必ず `cpt label set` を通します（人が端末から起こした Console に限る）。広げる差分は §4.3 と同じように区別して見せます。
- connections と autonomy（規則）を書くのは人の責任です（ポリシー §2）。Console は差分を見せます（いまは画面から、接続は足し、規則は `cpt queue` に提案します）。規則なら「影モードで始まる」ことを添えます。

### 6.2 一覧と結果

- **一覧**：`cpt kit list` のカードです。説明、バージョン、コンパートメントごとの準備の状態、最近の結果を出します。
- **結果**：キットのレシピ（`[recipe.<名前>]`）が開いた Work を `cpt work list` で絞り、`board` 表示に並べます。レーンは実行中・届いた・差し戻し・済みです。カードを押すと、既存のレビュー（Canvas）が開きます。

### 6.3 実行

| 入口 | 出どころ | v1 |
|---|---|---|
| 取り込み元に置く | label の要求の `[intake.<名前>] kind = "drop"` | **する**。`cpt intake status` の `drop_into` に、レビューの回と同じ書き方で置く（一時ファイルに書いてからリンク）。そのあとは `cpt intake poll` が取り込み、監査ログに残す |
| キットのプログラム（`bin/*.py`） | kit.toml の `programs` | **v1 では端末のコマンドを示すだけ**。Console が任意のプログラムを起動する道具にならないようにする |
| 画面のついた操作が要るとき | キットがパネルのプログラムを出し、既存の `program` 操作を使う | 新しい仕組みは要らない。プログラムは承認制で sha256 で固定され、欄はパネルが宣言したものだけ |

## 7. 作業画面（会話・Canvas・成果物）

### 7.1 v1 は今ある部品を並べる

| 枠 | 中身 | 出どころ |
|---|---|---|
| スレッド | desk のスレッド。状態の点、役割、モデル。カードに**そのスレッドとのやりとり**（頼んだこと・起きたこと・報告）と「このスレッドと話す」 | `ext:desk` |
| 会話 | 人の発言、窓口の答え、スレッドの報告。入力欄は「窓口に話す」 | `ext:desk-chat`（`program` 操作） |
| Canvas | 成果物（Markdown は行ごと、HTML はスクリプトを止めた枠）、回の履歴、差し戻しの理由 | 既存のレビュー（`works` から開く） |

- 組み込みのレイアウト `desk`（「会話」、`g c`）として出します（`work` は既存の作業の表なので別の名前にしました）。新しい API は要りません。
- **会話は desk なしでもできないわけではありませんが、Console からは desk を通します。** desk の窓口に話すほか、スレッドに直接話せます（desk の `continue`：窓口を通らず、そのスレッドの `cpt ask` に続けて渡す）。人がスレッドに言ったことは `to:<スレッド>` としてスレッドの記録に残り、窓口の会話には混ぜません。
- T3 Code の「権限のモード」にあたるものとして、スレッドの見出しに効いているものを出します（コンパートメント、ロール、LLM 契約）。
- **判定（review、release、accept）のボタンは Canvas に置きません。**（その後、変わりました。人の許可がある画面では、レビューの画面に受け入れ・差し戻し・却下のボタンが出ます。）
- 一度に見せるのは1つのコンパートメントだけにし、出どころ（origin）を出します。

### 7.2 Console から `cpt ask` を直接起こさない

Console が ACP のストリームを持つと、Console がエージェントのホストになります。端末と並ぶ2つ目の道です。会話は desk（窓口、またはスレッドへ直接）を通します。動いている様子は、中核の一般的なイベントの口 `cpt ask --events`（`cpt.ask-event/1`：ターンの始まりと終わり、文の断片、道具の呼び出し。Claude Code・Codex・ACP を同じ語で）で受け取ります。desk はこれでスレッドが呼んだ道具を `live:<id>` としてスレッドの記録に残し、カードに出します。

## 8. 音声での指示

```
[🎙 押している間だけ録る]  ●0:04 ▁▃▅▂  →  文字起こし（この機械で）
   → 「窓口に話す」の欄に入る（直せる。自動では送らない）
```

- 部品は上の欄の 🎙 ボタンです（キーにも割り当てられます：コマンド `voice`、押している間だけ）。
- **押している間だけ録ります。** 切り替え式、声の検出（VAD）、呼びかけの言葉は使いません。「録音を始めるのは人」という原則（ポリシー §2）を守るためです。
- **ブラウザの Web Speech API は使いません。** Chrome は音声を Google に送るので、外への送信（egress）になります。
- 音声はブラウザの AudioContext で 16 kHz モノラルの PCM16 WAV にしてから送ります（ffmpeg への依存は作りません）。音声の受け口（`POST /api/voice`）だけ、上限を 60 秒分（約 1.9 MiB）にします。
- 文字起こしは **cpt-voice を通します。** cpt-voice の `voice.toml` の providers を使う、短い発話用のサブコマンド `cpt-voice --settings <cpt> transcribe-utterance <provider>`（標準入力に WAV、`cpt.voice-utterance/1`）を足しました。Console は cpt-voice をリンクせず、`ext/console.toml` の `[voice]` に**そのコマンドを sha256 で固定して**登録し、パネルのプログラムと同じように呼びます。`[voice]` が持つのは「どのプログラムを呼ぶか」だけで、文字起こしの設定（モデル・言語）は `voice.toml` だけにあります。2つ目の設定の道は作っていません。その後、`[voice]` の代わりに、提供する拡張に頼む `[cpt.uses.dictate]` も書けるようになりました。
- 音声は一時ファイルに置き、終わったらすぐ消します。監査ログにはハッシュだけを残します。応答に `Permissions-Policy: microphone=(self)` を付けます。
- 言葉からコマンドを推し量ること（意図の当てはめ）はしません。文字起こしは入力欄に入るだけです。

## 9. 依存と拡張点のまとめ

```
            人（GUI ・ テキスト ・ 押して話す）
     ┌──────▼──────────────────────────────────┐
     │ cpt-console                               │
     │  設定（作り直し）・キット（導出）・作業（並べる）│
     └──┬───────────┬──────────────┬─────────────┘
        │cpt の JSON │contribution   │プログラム
        ▼           ▼（panel/form）  ▼
       cpt      <config>/ext/       cpt-desk（会話）、cpt-voice（文字起こし）
     （中核）    console/…
        ▼
   アダプター（Describe：efforts・model_limits と tier）
```

| 拡張点 | 出すもの | 形 | 新設か |
|---|---|---|---|
| エージェント・モデル・エフォートの一覧 | アダプター、`models.toml` | `cpt agents`（`ModelLimit.tier`、`models.toml` の `agent`・`tier`） | `cpt agents` と `tier` を新設 |
| 権限を広げるかの判定 | 中核 | `cpt label check <c>`（`cpt.label-check/1`） | 新設（`cpt label set` と同じ判定） |
| 運用者ファイルの書き込み | 中核 | `cpt config get/put` | 既存 |
| パネル・操作 | プロジェクト、キット | `cpt.console-project-panel/1`、`program` 操作 | 既存 |
| フォーム | プロジェクト | 同じ contribution の `kind = "form"`（JSON Schema の部分集合） | Console の中で新設 |
| キットの準備・結果 | 中核 | `cpt kit list/status`、`cpt ext status`、`cpt work list`、`cpt intake status` | 既存（そこから作る） |
| 会話 | desk | `ext:desk`、`ext:desk-chat`、スレッドの `history` | スレッドの記録を desk に足す |
| 文字起こし | cpt-voice | `transcribe-utterance`、Console の `[voice]`（固定） | cpt-voice に足す |
| 設定の値の検査 | プロジェクト | `[[form]]` の `check`（`cpt.settings-check/1`） | Console の中で新設 |
| 動いている様子 | 中核 | `cpt ask --events`（`cpt.ask-event/1`） | 新設 |

中核の変更は、`cpt agents`（と `tier`）、`cpt label check`、`cpt ask --events` の3つです。どれも Console 専用ではない一般的な口です。

画面側は今と同じく、依存なし・ビルドなしの ES モジュールのままです。`app.js` から `settings.js`、`kits.js`、`voice.js` を分け、初めて使うときに読み込みます。

## 10. 進め方

| 段階 | 中身 | 中核 |
|---|---|---|
| P0 | 直書きをなくす（候補は `cpt llms` から）。SettingsCard・Expander 型の行、サイドバーと検索、パレットへの登録、承認待ちの常設、3つの状態の表示、ロールを `allow` から選ぶ、広げる変更の区別 | なし |
| P1 | `ModelLimit.tier`、`models.toml` の `agent`・`tier`、`cpt agents` | 小（是正） |
| P2 | キットのページ（一覧、準備、取り込み元に置く、結果）。`cpt kit list/status` から作る | なし |
| P3 | フォーム（voice）。書き込みは既存の `cpt config put` | なし |
| P4 | 作業のレイアウト（desk、desk-chat、レビューを並べる。見出しに効いているもの） | なし |
| P5 | 押して話す（cpt-voice の発話用サブコマンド、Console の `[voice]`） | なし |
| P6 | `cpt ask --events`、desk の `live:`、media のフォーム、フォームの検査 | 小 |
| 後で | プロジェクト独自のシナリオ | 必要になったとき |

どの段階でもポリシー §6 に従います。振る舞いごとにテストを足し、許すことと断ることの両方を確かめます。`cargo test`、`cargo clippy --all-targets`、README の更新も済ませます。テストの例：

- `the_choices_come_from_cpt_llms_not_from_the_page`
- `a_role_can_only_pick_from_the_compartments_allow`
- `a_kit_step_turns_green_only_when_cpt_reads_the_adopted_text`
- `a_kit_request_is_never_adopted_in_one_click`
- `the_model_list_comes_from_the_adapter_not_the_core`
- `voice_is_recorded_only_while_held_and_its_audio_is_not_kept`

## 11. 決まったこと

1. P0〜P5 をまとめて、main から切った `docs/console-ux-design` で実装しました（feat/session-handles には触れていません）。
2. 中核の書き込み口は足さず、既存の `cpt config put` を使います。
3. 会話は desk に寄せ、スレッドとも直接話せるようにしました（§7）。
4. その後に足したもの：`ext/media.toml` のフォーム、フォームの検査（`check`、cpt-voice の `check-settings`）、`cpt ask --events`（`cpt.ask-event/1`）と desk での利用。

## 12. レビューで変えたこと（Fable のアドバイザー）

| 最初の案 | 指摘 | 変えたこと |
|---|---|---|
| `cpt.kit/3` にシナリオを入れ、プロジェクトのシナリオのファイルも作る | 中核が Console の考え方を知ることになる。作りすぎ | キットのページは `cpt kit status` から作る。確かめる種類は閉じた語彙 |
| 確かめに cpt の任意のコマンドと JSON のパスを使う | 評価する道具が大きくなる | 閉じた語彙だけ |
| 反映の段階が6つ | 多すぎる | 3つ（下書き、承認待ち、有効）と注記 |
| モデルに自由文の `note` | 翻訳されず、古くなる | 閉じた値の `tier` |
| 独自のフォームの書き方 | 正しさの基準が2つになる | JSON Schema の部分集合で表示だけ。正否はプロジェクトの `check` |
| フォームを直接書く | 境界すれすれの書き込みの道が増える | `cpt config put` だけを通す（main にすでにあった） |
| Console の `[voice] command` | voice.toml と重なる2つ目の道 | cpt-voice の発話用サブコマンド。`[voice]` はそれを固定して呼ぶだけ |
| 声から意図を当てはめる | 当てが外れたときに困る | 削った |
| Console から `cpt ask` のストリーム | Console がエージェントのホストになる | desk に寄せる（main に会話の窓口が入っていたことも理由） |
| 3ペインを最初から | 大きい | 既存のパネルを並べるレイアウトから |

参考：[T3 Code（web interface）](https://www.mintlify.com/pingdotgg/t3code/guides/web-interface)、[A deep dive into T3 Code](https://flaviocopes.com/t3-code.md)、[Apple HIG: Settings](https://developer.apple.com/design/human-interface-guidelines/settings)、[Windows 11 の設定（Microsoft サポート）](https://support.microsoft.com/en-us/Windows/Experience/exploring-windows-settings)、[docs/development/notes/desk-concept.md](desk-concept.md)。
