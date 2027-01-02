# フィルタ・判断・知識・決定

[入門](../../README.md) · [運用リファレンス](../operations.md) · [設計と保証範囲](../core-model.md)

- [フィルタ：入るもの・出るものを中身で見る（`cpt filter`）](#filter)
- [判断の記録：鍵の判断を型付きで残し、人の決定と照らす（`cpt judgment`）](#judgment)
- [知識：コンパートメントの知識と、すべてのコンパートメントの知識（`cpt knowledge`）](#knowledge)
- [決定の記録（`cpt decisions`）](#decisions)

<a id="filter"></a>

## フィルタ：入るもの・出るものを中身で見る（`cpt filter`）

規則が「誰が、何を、どこへ」を見るのに対して、フィルタは**中身**を見ます。見る場所は6つです。

| 段 | 見るもの | 効き方 |
|---|---|---|
| `intake` | 取り込んだ項目 | 届いたときに記録し、エージェントに渡す前に効かせる（hold なら渡さない）。ほかのコンパートメントへ振り分ける項目は、受け取る側のフィルタを置く前に通す（hold・refuse なら置かない） |
| `fact` | 源（source）の答え | hold・refuse なら事実を記録しない。flag は事実に印として残す |
| `act` | 書き込みの引数と、その書き込みが拠る項目（案件の項目、作業の項目） | refuse は書かない。hold は `cpt filter pass`（人か filter の規則）で通すまで書かない。flag はすぐには書かず規則に回し、Cedar の `context.flags` に渡す |
| `send` | 送る文面、`cpt share` で見せるファイル、引き渡しの束に入るファイル | refuse は封筒を作らない（share しない、束に入れない）。hold は `cpt filter pass`（人か filter の規則）で通してから送る（share と引き渡しも）。flag は `context.flags` へ |
| `promote` | 全体の知識に上げるメモ、または skill の各ファイル | refuse は上げない。hold は `cpt filter pass`（人か filter の規則）で通してから上げる。flag は人だけが上げられる（規則では、[印を名指しした filter の規則](#filter-flag)か人が `cpt filter pass` で通すまで上げない） |
| `kit` | キットの成果物のうち文字のファイル（UTF-8 のもの）。fetch で持ち込む木と、publish で出す木の両方 | refuse は残さない・出せない。hold は `cpt filter pass kit <sha256>` で通してからもう一度動かす。flag は人だけが運べる（規則では、[印を名指しした filter の規則](#filter-flag)か人が `cpt filter pass` で通すまで運ばない）。どのコンパートメントのものでもないので `kit` という名の文脈で検査し、すべてのコンパートメントに掛かるフィルタと `compartments = ["kit"]` のフィルタが効く |

判定は pass < flag < hold < refuse の順に強く、いちばん強いものが効きます。**中身は書き換えません**（伏せ字にして通すことはしない）。記録に残すのは何が見つかったかの種類とハッシュだけで、見つかった秘密そのものは残しません。

cpt 自身の検査（`builtin`）は `filters.toml` がなくても、すべての段で効きます。

- **秘密**：`sk-ant-`、`ghp_`、`xoxb-`、`AIza`、`AKIA…`、秘密鍵などの形。コンパートメントの秘密の値そのもの。書き込み・送信・全体の知識への格上げ・キットの段では refuse、事実では hold、ほかでは flag です。
  - コンパートメントの秘密が一覧にあるのに値を読めないとき（キーチェーンがロックされている、ファイルが壊れているなど）は、確かめられないので、書き込み・送信・格上げ・キット・事実では hold にします（`secret-unchecked`）。通しません。
- **カード番号**：Luhn で確かめます。書き込み・送信・格上げ・キットでは hold です。
- **仕込まれた指示**：「ignore previous instructions」「これまでの指示を無視」などの言い回し。
- **見えない文字**：ゼロ幅文字や向きを変える文字。

対象のフィルターがある段で内容が 8 MiB を超えると、検査を省き `unchecked` と記録します。取り込みでは flag、書き込み・送信・格上げ・キット・事実では hold です。規則で通すことはできません。

運用者のプログラムも足せます。

```toml
# <config>/filters.toml
[filter.builtin]
stages = ["intake", "fact", "act", "send", "promote", "kit"]   # 段を絞る（書かなければすべて）

[filter.conf]
command = ["/opt/cpt/confidential-filter"]   # 絶対パス
sha256  = "…"                                # 固定。変わったプログラムは走らせない
stages  = ["intake", "act"]
compartments = ["company-b"]                 # 書かなければすべてのコンパートメント
```

hold は、**人が決めるときも**先に通してからです。`cpt act deliver` や `cpt send deliver` は、人の手でも hold を越えません。止めたものは `cpt queue` に「filter」の問いとして並ぶので、そこで pass（通す）か keep（止めたまま）を答えます。規則が決めるときは、規則に尋ねる前に hold を見るので、止まっている間に鍵を回したり、日々の上限を使ったりはしません。

<a id="filter-flag"></a>

**規則で通す：** `filter` の規則は、見つかったものをすべて `what` に書いたときだけ通します。止めたもの（hold）は種類の名前で、印が付いただけのもの（flag）は `flag:<種類>` で書きます。止めたもの用の規則が、印まで消すことはありません。

```toml
[[rule]]
decision = "filter"
compartment = "company-b"
what = ["card", "flag:injection"]   # カード番号の hold と、仕込まれた指示の印
mode = "shadow"                     # 影モードから始める
```

- 印を通すと、その内容の印は消えます。続く知識の昇格やキットの持ち込みの規則が進められるようになり、書き込みや送信の判断の `context.flags` にも載りません。中身を見る手順がある所だけで使ってください。
- 秘密や未検査の種類は、`flag:` を付けても書けません。`flag:*` も書けません。
- 規則に尋ねた後で、同じ内容に別の段が新しいものを見つけていれば、通さずに断ります。

組み込みの検査は、ふつうの文面を止めないように絞ってあります。

- カード番号は、カードの書き方（16桁の一続き、4桁ずつ、Amex の 4-6-5）、カードコンパートメントの頭の数字、Luhn をすべて満たすときだけです。日付の並び（2026-12-01 2026-12-03）や注文番号は止めません。
- 仕込まれた指示は、指示を書き換えようとする言い回しだけです（「you are now subscribed」は対象外）。
- 見えない文字に、絵文字や右から左へ書く文字が使う結合子・方向記号は入れません。

結果を覚えるときの鍵には、cpt の検査の版、コンパートメントの秘密（秘密を足せば見直します）、運用者のプログラムには何の中身か（道具やチャンネル）も入ります。

プログラムは要求ファイル（`cpt.filter/1`：段、コンパートメント、中身のファイル）を引数に受け取り、`{"verdict": "pass|flag|hold|refuse", "findings": [{"kind": …, "note": …}]}` を返します。cpt の箱の中で、ネットワークなし、60秒までで走ります。走らなかった・答えが読めなかったときは `unavailable` として hold になり、黙って通すことはしません。結果は中身のハッシュで覚え、同じものを二度は見ません。

```sh
cpt filter check company-b draft.txt --stage send   # いまのフィルタが何と言うか
cpt filter list                                     # flag・hold・refuse になったもの
cpt filter pass company-b <sha256> --reason "…"     # hold を通す [人か filter の規則（秘密の種類は人だけ）]。refuse は通せない
```

<a id="judgment"></a>

## 判断の記録：鍵の判断を型付きで残し、人の決定と照らす（`cpt judgment`）

規則の鍵（`keys`）は、規則が決める前に「よいか」を答えます。鍵は読み取りだけの役割のエージェントでも、判定プログラム（`keys = ["judge:risk"]`）でもよく、判定プログラムは型付きで答えます。

```toml
# <config>/judges.toml
[judge.risk]
command = ["/opt/cpt/risk-judge"]
sha256  = "…"
kind    = "score"        # bool | score | choice
pass_at = 0.8            # score：これ以上で通す

[judge.route]
command = ["/opt/cpt/route-judge"]
sha256  = "…"
kind    = "choice"
options = ["proceed", "later", "never"]
pass    = ["proceed"]
```

答えは `{"value": …, "confidence": 0..1, "reason": "…"}` です。型に合わない答え、走らなかったときは「答えなし」で、人が決めます。

- **すべて記録します。** 鍵の答えと、作業の助言（`cpt work review` の助言役）を `"access": "judgment"` の行として残します。誰が、何について、何を読んで（ハッシュ）、どう答え、通したかが残ります。
- **成績はコンパートメントごと、判断ごとです。** コンパートメント A の「checker」の成績は、コンパートメント B の規則を本番に上げません（`cpt judgment stats` には、全体と `役割@コンパートメント/判断` の両方が出ます）。同じものに何度か答えた鍵は、人が決める直前の答えで1回だけ数えます。照らし終えた判断は監査ログの刈り込みと別に保ち、刈り込みは消す前に照らし直すので、ログを刈っても成績は消えません。ただし、刈った区切りで聞かれ、刈った後に人が決めたものは照らせません（聞いた行が残っていないため）。
- **成績は、いま答えているもののものです。** 判断の記録には、何が答えたか（`engine`）を残します。役割の鍵なら、その起動の LLM の接続先、モデル、エフォート（`<接続先>/<モデル>@<エフォート>`。指定しなかったものは入りません）、判定プログラムなら固定した sha256（`sha256:<hex>`）です。
  - 役割のモデルやエフォートを替えたり、判定プログラムを差し替えたりすると、そのコンパートメントのその判断の成績は、新しいものの最初の判断から数え直します。前のものが積んだ成績は、新しいものの成績にはなりません。成績を求める規則（`key_record`）は、新しいものが成績を積むまで影に戻り、人が決めます。元のモデルに戻せば、それが積んだ成績をまた数えます。
  - 規則が成績を読んだ後に、鍵が別のモデルで答えたとき（替えた直後の最初の1件）は、OK でも規則は決めません。`it is now run by …, and its record here was earned by …` と断って人に回し、成績を数え直します。
  - `cpt judgment stats` の `役割@コンパートメント/判断` の行に、いまの `engine` が出ます。役割だけの行（全体）は、これまでどおり何が答えたかを問わず数えます（規則は読みません）。
  - この版より前の記録には `engine` がありません。その成績は、最初に見えたものに引き継ぎます（入れ替えの時点で成績が消えないように）。その後に別のものが答えれば、引き継いだ分も数えません。
  - Cedar の `context.keys_weakest` も同じ成績を読みます。ただし、替えた直後の1件を断るのは `key_record` を書いた規則だけです（パックだけが成績を見る規則では、次の `cpt autonomy tick` の集計から新しい成績になります）。
- **あとの人の決定と照らします。** 同じものを人があとで決めたとき（書き込みを通した・取り下げた、送った・取り下げた、作業を受理した・差し戻した）、その判断は「一致」「誤った OK（鍵は通し、人は止めた）」「誤った NO」のどれかになります。`cpt judgment stats` が鍵ごとの成績を示し、`cpt autonomy tick` がそれを `<state>/judgment/stats.json` に保ちます。規則の決定では照らしません。
- **狭めるためにだけ使います。** 規則は鍵の成績を求められます。

```toml
[[rule]]
decision = "act"
mode = "live"
keys = ["checker", "judge:risk"]
key_record = { settled = 20, agreement = 0.95, false_ok = 0 }
```

成績が足りないうちは、規則は影（shadow）で動きます。人が決め、鍵にはそれでも（同じ問いには一度だけ）尋ねて成績を積みます。Cedar の統制パックは、いちばん弱い鍵の成績を `context.keys_weakest`（`settled`、`agreement_permille`、`false_ok`）で読めます。判断がそれだけで何かを決めることはなく、規則にできることを広げることもありません。

<a id="knowledge"></a>

## 知識：コンパートメントの知識と、すべてのコンパートメントの知識（`cpt knowledge`）

- **コンパートメントの知識：** そのコンパートメントのフォルダの `knowledge/`（`cpt new` が作ります）。そのコンパートメントのセッションが読み書きし、他のコンパートメントからは見えません。
- **すべてのコンパートメントの知識：** `common/knowledge/`。どのコンパートメントも読み、どのコンパートメントも書けません。
- **コンパートメントの知識をすべてのコンパートメントのものにするのは、判断 `knowledge` です。** 人が端末で決めるか、`knowledge` の規則が鍵の役割（読むだけ）に「このコンパートメントだけの情報を含まない」と確かめさせてから決めます（「任せる判断と統制」）。上げる前に、フィルタの `promote` の段が秘密の言い回しや他のコンパートメントの名前を止めます。
  - セッションは cpt の MCP ツール `propose_knowledge` で提案するだけです。提案は列（`cpt queue`）で待ち、`knowledge` の規則か人が promote か keep で答えます（人が答えるのは端末だけで、`[[via]]` には書けません）。
  - 端末から直接：`cpt knowledge promote company-b howto.md [--as <名前>]`。
  - 合意で受け取った他のコンパートメントの情報を含むメモは、すべてのコンパートメントのものにはなりません。
  - 上げるたびに監査ログに、元のメモ、ハッシュ、決めた人を残します。
- skills も知識です（`knowledge/skills/<名前>/`。[skills](connections.md#skills)）。フォルダごと提案し、フォルダごと上げます。
- **旗（`flag_knowledge`）：** 作業中のセッションが、間違っている・古い・足りない知識に気付いたら、cpt の MCP ツール `flag_knowledge`（対象のメモか skill、または `missing`、種類 `wrong`・`stale`・`missing`、何が違ったか、分かれば正しい情報）で知らせます。セッションは `inbox/` に書けないので、cpt がそのコンパートメントの `inbox/flags/` に置きます。旗には、そのセッションが読んだものの由来の印が付きます。ラベルに `[intake.flags]`（`kind = "drop"`）があるコンパートメントだけが受け付けます（読む人がいないため）。
- **環の計測（`cpt knowledge health`、MCP `knowledge_health`）：** メモと skill ごとに、セッションに届いたか（起動時に写した skill。今の版で届いた数も）、受理された作業で使われたか（`cpt knowledge used` の記録）、開いた旗の数を出します。状態は `reported_problem`（開いた旗がある）、`verified`（今の版が受理された作業にあった）、`changed_since_verified`（前の版はあった）、`unverified` です。時間がたっただけでは古いとしません。古いと知らせるのは旗だけです。旗は、読んだ版を書いていればその版が変わったとき、書いていなければ知識がその後に変わったときに閉じます。直さなくてよかった旗（キュレーターの判定が `already-right` など）は、人がそのファイルを `inbox/flags/` から出すと閉じます。全体の知識（common）についての旗は、旗を出したコンパートメントに届きます。キュレーターは common を直さず、人に回します（`needs-person`）。`common` の欄は、全体の知識のうち届いたものと使われたものの数です（上げても届かない、を見つけるため）。セッションが数えるのは自分のコンパートメントの利用だけです。
- **キュレーター（キット `kits/knowledge-factory`）：** `cpt kit install kits/knowledge-factory` で、キュレーターの skill を `common/knowledge/skills/curator/` に入れます。`cpt kit status knowledge-factory` が、ラベルに採る表（`[intake.flags]`、レシピ `curate`、役割 `curator`（`knowledge/` と `work/curate/` だけに書く、シェルなし）と確認役 `curator-check`）を示します。旗が来るたびにキュレーターの作業が開き、キュレーターは旗を確かめてから `knowledge/` を直し、変更報告書を出します。キュレーターは `knowledge/` を直接直すので、直した知識は次のセッションから効きます。報告書の受理は事後の確認で、差し戻しても元には戻りません（報告書に直したファイルが全部書いてあるので、戻すのは人です）。全体に広げたいものは `propose_knowledge` に回します。人の差し戻し・却下・受理の取り消しは、運用者のプログラム `correction-flags.py` が旗（置き場所だけを指す）にし、キュレーターが同じ環で直します。定義の直しは、同じ直しが2件以上の別の作業にあるときだけ `propose_definition` で提案し、人か `define` 規則が適用します（[キットの README](../../kits/knowledge-factory/README.md)）。計画は `docs/development/notes/knowledge-factory-plan.md` です。
- `cpt knowledge list` はメモ、それが運ぶ他のコンパートメントの情報、提案を出します。セッションには自分のコンパートメントと common の分だけを見せます。

<a id="decisions"></a>

## 決定の記録（`cpt decisions`）

どの課題について、誰が・いつ・どう決めたかを、コンパートメントごとに残します。顧客が決めたこと（要件定義など）も、証拠と一緒に残せます。Kyberion の decision ledger の核です。

- **イベントを足すだけ。** `raised`（課題）・`proposed`・`decided`・`confirmed`・`reopened`・`withdrawn`・`corrected` を監査ログに足し、課題ごとに畳み込んで今の状態を出します（`cpt decisions list` / `show`）。
- **決めた人と記録した人、決まった時と記録した時を分けます。** `--by customer:acme/suzuki --at 2026-11-20T15:00+09:00` は顧客の決定を、記録した人は自分です。`--as-of`（その時点で何が決まっていたか）と `--known-at`（その時点で記録がどうだったか）で過去を見られます。
- **証拠。** `--evidence inbox/議事録.pdf=minutes-approved` はコンパートメントのフォルダのファイルを sha256 と由来の印ごと固定します。証拠のない決定は `stated`、方針が認める種類の証拠があれば `confirmed` です（後から `cpt decisions confirm`）。
- **覆すことと直すことは別です。** 決定の立っている課題に新しく決めるときは、`--supersedes E-0003 --change overturn|change --reason ...` が要ります。記録の誤りは `cpt decisions correct`（何をどう直したかが残ります）。
- **セッションは課題を挙げ、提案するだけです**（`raise_issue`・`propose_decision`）。決定・確認・再開・取り下げ・訂正は人が端末でします。セッションの始めに、立っている決定の要約が渡されます。
- **作業との繋がり。** `cpt work open --decision req-x/E-0003` で作業の前提を残すと、その決定が覆ったとき `cpt decisions affected` に出ます。
- **読めない行は読みません。** 行の由来の印（`carries`）、証拠（`evidence`、確認や訂正のものも）、決めた人（`decided_by`）が読めないとき（印の持ち主の名前が正しくない、`carries` が配列でない、証拠の項目が欠けている、など）、cpt はその行を空として読まず、その案件の課題をまとめて断ります。印を落として読むと、他社の情報が印なしでセッションやチャンネルに渡るためです。案件を指さない一覧（`cpt decisions list`、セッションの始めの要約）も断り、その案件に記録を足すこと（`raise`・`propose`・`decide`・`correct` など）もできません。ほかの案件は読めます。値が無い・`null` のときは、これまでどおり「印なし」「証拠なし」です。誤りには、区画・案件・課題・イベントの ID・監査ログの行番号と、読めない項目が出ます。直し方：まず `cpt audit verify` を実行します。連鎖が壊れていれば、書いた後に書き換えられたものなので、運用者の写しと比べ（`cpt audit verify --against <宛先>`）、その写しを新しいツリーに戻します（`cpt audit restore <宛先>`）。連鎖が正しければ、その行はそのとおり書かれたものです。監査ログは足すだけなので、行を直すコマンドはありません。ログをそのまま残して報告してください。
- **方針は `<config>/ledger.toml`**（`oral`、`confirm_kinds`、`kinds`、`vias`、`[compartment.<id>]`）。運用者のファイルで、記録のたびにその sha256 が残ります。
- **実装と照らす。** 決定の値がコード・デザインの定義・設定・文書に入っているかは、キット [`decision-conformance`](../../kits/decision-conformance/README.md) が `cpt decisions list` の値（`--value` を JSON として読めればその値、読めなければ文字）と、定義 `cpt.decision-probes/1` が名指ししたファイルから取り出した値を比べて確かめます。台帳には書きません。
