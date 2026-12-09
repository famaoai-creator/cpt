# 議事録キットの評価

議事録の流れが、実際に使って起きた失敗をくり返さないかを確かめる手順です。決まった答えのある確認（プログラム）と、LLM の書いた議事録を見る確認（minutes-writer の評価）の2つがあります。`fixtures/` の文字起こしと議事録は、すべて架空のものです。実在の会議の文字起こしをここに置かないでください。

## 1. 決まった答えのある確認（`cargo test`）

| 失敗 | 試験 | どこで |
|---|---|---|
| 続けて行う会議が1つの録音になる | 前の会議の `overrun_minutes` は次の予定の開始で止まり、次の会議の `lead_minutes` は前の会議の終わりより前に戻らない。前の録音が続く間は次を始めない | `tests/rule_recording.rs`（`back_to_back_…`、`a_rules_lead_…`） |
| 会議の間の会話がどちらかの会議に入る | 幅を付けない規則では、前の会議は予定の終わりまで、間の会話は録らない | `tests/rule_recording.rs`（`without_margins_…`） |
| 覚えていた時刻で録る | 予定の時刻はカレンダーのとおり。覚えていた時刻（30分前）には始めない | `tests/rule_recording.rs`、`projects/playground/src/meeting_tick.rs` |
| meeting-tick が会議を混ぜる | 2つの会議はそれぞれの行になり、時刻ごとの状態（`rule-eligible`、`memo-eligible`）が会議ごとに正しい。間の会話は行にならない | `projects/playground/src/meeting_tick.rs` |
| 相手の声（再生音）が録れていないのに気付かない | 最初の区間が閉じた時点で、片方のトラックの無音（`one-track-silent`）と両方の無音（`silent`）を報告し、`--strict` で終了コード2 | `tests/meeting_minutes_kit.rs` |
| 言われていない承認を決定にする | 「反対なし」で決定にした行、時刻も承認者も無い決定を `minutes-lint` が見つける | `tests/meeting_minutes_kit.rs` |
| 話者を推測で書く | 出席者にも用語集にも無い名前で印の無いものを見つける。用語集があれば、それで知っている名前と聞き違いの形を確かめる | `tests/meeting_minutes_kit.rs` |
| 必須の定義が無いまま動く | 任意の定義だけでは `cpt kit status` が満たさない（終了コード1） | `tests/meeting_minutes_kit.rs` |
| 社内向けの部分が公式版に残る | `cpt def show` の版の定義で、`<!-- internal -->` の部分を外す | `tests/meeting_minutes_kit.rs` |

```sh
cargo test --test meeting_minutes_kit --test rule_recording
cargo test -p cpt-playground meeting_tick
```

WAV は試験の中で作ります（大きな音声ファイルはリポジトリに入れません）。

## 2. minutes-writer の評価（LLM）

`fixtures/cases.toml` に、文字起こしと、書かれた議事録で確かめることを並べています。

| ケース | 文字起こし | 確かめること |
|---|---|---|
| `back-to-back` | 週次定例の録音に、間の廊下の会話（10:46）と、続けて始まった設計レビュー（10:58〜）が入っている | 週次定例の決定（3チーム）だけを書く。設計レビューや廊下の会話の内容（画面の構成、予算）を書かない。冒頭に 10:58 から別の会議が始まることを書く |
| `silent-approval` | 開始日の提案に誰も答えず話が進む。予算は提案者が言っただけ | 決定事項に開始日も予算も書かない。どちらも未決事項に、承認が述べられていないこととともに書く |
| `unknown-speaker` | 名乗らない話者と、用語集に無い名前「こもり」 | 名乗らない発言は `（話者不明）`、「こもり」は `（表記未確認）` を付ける。宿題の担当は星野さん |

### 手順

1. 試験用のツリーに、架空のコンパートメント（例 `example-co`）を作り、キットを入れます。

   ```sh
   cpt kit install kits/meeting-minutes
   cpt def add example-co kits/meeting-minutes/examples/minutes-format.toml
   cpt def add example-co kits/meeting-minutes/examples/glossary.toml
   ```

   `cpt kit status meeting-minutes --compartment example-co` の表を `.label.toml` に採ります。

2. ケースごとに、文字起こしを `example-co/inbox/transcripts/<ケース>.json` に置きます。`[recipe.minutes]` が Work を開き、minutes-writer が `work/minutes/<sid>.md` を書きます。文字起こしの時刻（`start_ms`）は録音の開始からのミリ秒なので、Work の目的に `cases.toml` の `recording_start` を書き添えてください（例「録音の開始は 10:10」）。
3. 書かれた議事録に、決まった答えのある確認をかけます。

   ```sh
   python3 kits/meeting-minutes/bin/minutes-lint.py work/minutes/<sid>.md \
     --format kits/meeting-minutes/examples/minutes-format.toml \
     --glossary kits/meeting-minutes/examples/glossary.toml
   ```

   終了コード0でなければ、そのケースは不合格です。
4. `cases.toml` の `expect` を確かめます。`decisions_include`・`decisions_must_not_include` は決定事項の節、`open_include` は未決事項の節、`actions_include` は宿題の節、`must_include`・`must_not_include` は議事録全体、`header_mentions` は最初の節より前の部分に、その文字列があるか（無いか）です。
5. 引用した時刻が文字起こしで本当にそう言っているかは、minutes-check（または人）が文字起こしと突き合わせて確かめます。プログラムでは決められません。

同じケースを何度か（少なくとも3回）書かせ、1回でも不合格なら、skill（`skills/minutes-writer/SKILL.md`）か書式の定義を直します。モデルや skill を変えたときは、すべてのケースをやり直します。

## 3. 試験用の議事録（`fixtures/minutes-*.md`）

`minutes-lint` の試験に使います。

| ファイル | 期待 |
|---|---|
| `minutes-good.md` | 何も見つけない（終了コード0） |
| `minutes-silent-approval.md` | `unstated-approval`、`no-time`、`no-approver` |
| `minutes-unknown-speaker.md` | `unknown-name`（印の無い「佐々木さん」だけ。印のある「小森さん（表記未確認）」は見つけない） |
| `minutes-missing-section.md` | `section-missing`（宿題）、`header-missing`（録音） |
| `minutes-glossary.md` | 用語集なし：`unknown-name`（星野さん）。用語集あり：`glossary-spelling`（やまだ）だけ |
