# Desk（窓口）

人が話す相手は1つです。窓口（desk）のまとめ役が、仕事をスレッドに分け、スレッドを続け、結果を人に伝えます。考え方は [窓口とスレッドの構想](../../docs/desk-concept.md) にあります。

- **常にいるのは台帳と許可です。プロセスではありません。** 
  - `say` は1つの発言に答えて終わり、`tick`（OS のタイマーから）は待っているスレッドを進めて終わります。
  - スレッドの台帳と会話の記録は `cpt store`（拡張 `desk`、スコープはコンパートメント）にあります。
- **まとめ役は書きません。**
  - まとめ役は、ラベルの役割（既定 `coordinator`）として `cpt ask` で動きます。その役割は `write = []` と `shell = false` でなければなりません。desk は起動のたびにラベルで確かめ、違えば断ります。
  - まとめ役が返すのは、JSON の計画1つです（`reply` と `actions`：`open`・`continue`・`close`）。desk がそれを確かめてから実行します。
  - JSON でない答えは、行動のない返事として扱います。
  - desk は、スレッドの役割ごとに「どこに書けるか、シェルがあるか」をラベルから読み、まとめ役に渡します（例：`writer: writes work/; no shell`）。まとめ役は、その仕事ができる役割を選びます。
- **仕上がったスレッドは開いたままです。**
  - 続きの依頼は、同じスレッドを同じ会話で続けます。
  - スレッドを閉じるのは、人の発言に答えるときだけです。スレッドの報告に答えるターンの `close` は、desk が断ります（実モデルでは、報告のたびにスレッドを閉じたため）。
  - 報告に答えるターンが失敗しても、人への最初の返事とスレッドの仕事は残ります。答えの `report_error` に理由が入ります。
- **スレッドは、人が設定に並べた役割で動きます。**
  - スレッドの1ターンは、`cpt ask --role <役割> [--resume <会話>]` の1回です。何を書けるかは、その役割が決めます（cpt のフックと隔離がそのまま効きます）。
  - 設定にない役割、まとめ役自身の役割、7つ目以降の行動、ない・動いているスレッドへの行動は断り、断った理由をまとめ役に返します。

```toml
# <config>/ext/desk.toml
folder = "/abs/tree/acme"       # コンパートメントのフォルダ
compartment = "acme"
coordinator = "coordinator"     # 書かず、シェルを持たない役割
roles = ["writer", "improver"]  # スレッドが動ける役割（coordinator は入れない）
max_open = 8                    # 同時に開いておけるスレッド（1〜50）
max_turns = 3                   # 1回の say / tick で動かすスレッドのターン（1〜20）
daily_turns = 50                # 24時間のスレッドのターン（1〜1000）

[cpt]
scopes = ["acme"]
```

```sh
cpt-desk --settings "$CPT" say "来週の勉強会の案内文を書いて"   # まとめ役 → スレッド → まとめ役の報告
cpt-desk --settings "$CPT" tick          # 待っているスレッドを進める（OS のタイマーから。24/365）
cpt-desk --settings "$CPT" threads       # スレッドの一覧と状態
cpt-desk --settings "$CPT" thread t1     # 1つのスレッド（最後の報告、会話）
cpt-desk --settings "$CPT" log [n]       # 窓口の会話（人、desk、各スレッドの報告）
cpt-desk --settings "$CPT" close t1
```

## 24時間回す

`tick` は、cpt のループとして OS に登録します（README の「ループ」）。cpt が1つずつ動かし、hold で止め、止まったらコンパートメントのキューに知らせます。

```toml
# <config>/loops.toml
[loop.desk-acme]
compartment = "acme"
program = "/abs/path/cpt-desk"
args = ["--settings", "{cpt}", "tick"]
every = "5m"
```

```sh
cpt ext accept                              # 人：loops.toml を受け入れる
cpt loop schedule desk-acme install         # 人：OS に登録する
cpt loop status desk-acme                   # 最後の実行と、止まっていないか
```

## 上限と止め方

- **1つずつ。** 1つのコンパートメントで同時に動く `say`/`tick` は1つです（store の lane。プロセスが落ちても1時間で空きます）。重なったら `say` は断り、`tick` は `busy` と答えます。
- **スレッドの番。** スレッドは1ターンずつ動きます。状態は `queued` → `running` → `idle`/`failed` です。
  - 番は、store の条件付き更新で取ります。記録できるのは、そのとき番を持っている番だけです。
  - 途中でプロセスが落ちた番は、30分後に `interrupted` になります。ひとりでにやり直すことはなく、まとめ役か人の `continue` を待ちます（[形式モデル F8](../../docs/formal/projects/f8_desk_threads.py)）。
- **数の上限。** `max_turns`、`daily_turns`、`max_open` を超えた分は、次の `tick` に回すか、断ります。
  - まとめ役の報告の中で頼まれた行動は、その場では動かさず、次の `tick` で動かします。そのため、1回の呼び出しの中でループが続くことはありません。
- **止める。** `cpt hold` は誰でもかけられ、外すのは人です。
  - `all`、`compartment:<c>`、`ext:desk/<c>`：窓口全体が止まります。`say` は断り、`tick` は `held` と答えます。
  - `ext:desk/<c>/<スレッド>`：そのスレッドだけが止まります。

## 自律的な改善

- コンパートメントの中の改善は、AI が自分でしてかまいません。たとえば、`[role.improver]` に `write = ["roles"]` を与えて `roles` に並べておけば、まとめ役が改善のスレッドを開き、手順書（`roles/*.md`）を直せます。書いたものは、ほかの書き込みと同じく監査ログと由来の印に残ります。
- 全コンパートメントに共通のナレッジへ引き上げるのは、`cpt knowledge adopt` の判断です（人か、人が書いた規則が決めます）。desk はこれを行いません。

## 確かめたこと

- `cargo test -p cpt-desk`（6件）：
  - 窓口がスレッドを開き、動かし、報告する。次の発言で同じスレッドを、同じ会話で続ける。
  - 報告に答えるターンではスレッドを閉じず、人の発言で閉じる。
  - 役割の範囲をラベルから読む。
  - まとめ役の行動の制限。
  - 1回あたりと1日あたりの上限。
  - hold と lane。
  - 途中で落ちた番は、やり直さない。
- `eval/desk-pilot.py`：偽の OpenAI 互換サーバーを相手に、cpt の上で次を確かめます。
  - スレッドが `work/` に書け、ほかのコンパートメントには書けない。
  - 2回目の発言で、まとめ役とスレッドの会話が続く。
  - 自分の役割を開こうとする行動は断る。
  - スレッドと窓口の hold が効く。
  - 書ける役割をまとめ役にすると、起動を断る。
- 実モデル（Claude Code、2026-12-10）：5つの発言で評価しました。結果は [構想の「評価」](../../docs/desk-concept.md#評価実モデル) にあります。
