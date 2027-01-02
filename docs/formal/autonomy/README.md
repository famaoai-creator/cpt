# 任せる判断と承認のモデル検査（autonomy）

人が規則に任せる判断（`person_or_rule`）と、それを止める統制（hold、ブレーカー、影モード、統制パック、gate）、人だけの操作、人に回る提案（proposal）を、モデルにして検査したものです。M2〜M4（録音の規則）で扱った部分は除きます。

- 方法は [../README.md](../README.md) と同じです。モデルはコードを読んで手で書いた抽象で、1つの手はコードの1つの不可分な処理（1回のシステムコール、1つのロックの中）です。
- どのモデルも、直す前のコードか、頼っている確かめを1行外した変更（mutation）でも動かし、反例が出ることを確かめています。

## 実行

```sh
cd docs/formal/autonomy
python3 a1_hold_breaker.py
uv run --no-project --with z3-solver python a2_packs_narrow_z3.py   # Z3 を使います
python3 a3_person_only.py
python3 a4_proposals.py
python3 a5_builtin_rules.py
python3 a6_loops.py
python3 a7_named_zone.py
python3 a9_loop_never_started.py
python3 a10_expiry_tick.py
python3 a11_key_engine.py
python3 a12_backup_dispose.py
python3 a13_restore_sessions.py
python3 a14_rule_unhold.py
```

どれも、期待どおりなら終了コード0です。

## モデルと結果

番号の無いモデルは、この表でなく自分のファイルの先頭に説明があります（[一覧の出し方](../README.md#モデルの一覧と新しいモデルの足し方)）。

| モデル | 対象 | 性質 | 結果 |
|---|---|---|---|
| A1 | `src/autonomy/decide.rs` の `consider`（`gather` と `src/autonomy/kernel.rs` の `decide`）、`record`、`src/autonomy/oversight.rs` の `check`、`failures_in_a_row`、`src/autonomy/holds.rs` の `hold`、`src/cli/decide.rs` の `by_rule` | 2つの tick が同じ規則で決める間に、人が hold・不一致・抜き取りの不同意をしても、H〜E が成り立つ | 誤りを2つ見つけて直しました（下記）。直した後は 534 状態（失敗のブレーカーは 15 状態）すべてで成り立ちます |
| A2 | `src/autonomy/load.rs` の `load`、`fold`、`src/autonomy/kernel.rs` の `decide`、`src/autonomy/decide.rs` の `record`、`src/cedar.rs`、`src/gate.rs` の `ask` | 統制パックと gate は締めるだけ：パックを足しても、どの規則・どの依頼でも結果が広がらない（人 < 影 < live で抜き取りあり < live）。ブレーカーの上限も上がらない。`until_max_days` と `spend_max` はきつい方を取り、`close_requires_handover` は引き渡しの前の削除を、`close_requires_backup` はバックアップの無い削除を、`backup_requires_owner_consent` は申告で入れるバックアップを、人に戻すだけ | 1つの規則について、パック3つまでで証明しました。`until_max_days` を大きい方で畳む版と、`spend_max` で上限を置き換える版では反例が出ます。誤りを2つ見つけて直しました（下記）。最初に一致した規則で鍵が足りなければ人に回します。3規則と2パックで、最低数を上げても判断が広がらないことを確認しました |
| A3 | `src/main.rs` の `person`・`people_only`・`under_a_session`、`src/cli/decide.rs` の `person_or_rule`、`src/proposal.rs` の `decide`、`src/cli/setup.rs` と `src/label.rs` の `set` | 方針 §2 の人だけの操作（規則を書く・承認する、`cpt ext generation register`、一括の `cpt ext accept`、`cpt console grant`、`cpt audit restore`、外部 MCP クライアントの実際の設定と `revoke --all`、方針・拡張・外部 MCP 設定の提案の適用）は、規則にもセッションにもできない。広げると決めていない書き込み（狭める規則）は、ラベルを広げない | 6つの呼び手と16通りの環境のすべてで成り立ちます。ラベルの競合を見つけて直しました。直した後は 9 状態すべてで成り立ちます。`label::set` は書き手の名前ではなく、広げると決めたか（`may_widen`：人か、`what = ["widen"]` の規則）で確かめます |
| A4 | `src/queue.rs` の `answer`（回答の受け付けは `crates/cpt-services/src/queue.rs` の `Question::answer_gate`）、`src/proposal.rs` の `decide`・`policy_with`・`audited` | 提案は1回だけ、提案されたとおりに、見ていない変更の上には書かない | 誤りを見つけて直しました。直した後は 27 状態（質問の取り合いが無くても 32 状態）すべてで成り立ちます。ラベル、方針、拡張の対象・変更前の版・提案者・文面の一致は 144 状態で確認しました。文面だけの照合では反例が出ます |
| A5 | `src/autonomy/policy.rs` の `builtin_rules`、`src/autonomy/load.rs` の `load`、`src/autonomy/matching.rs` の `matches`、`src/autonomy/kernel.rs` の `decide`、`src/cli/decide.rs` の `knowledge_by` | cpt の組み込みの規則（`default-knowledge-used`）は、プログラムからの `cpt knowledge used` だけを決める。人が `knowledge` の規則を書いたとき（別のコンパートメント向けでも）、パックが禁じたとき、hold の間は決めない。パックの影モードはこの規則にも効く | 人の方針4通り×パック3通り×hold×種類×呼び手の 96 通りすべてで成り立ちます。`only` を外した版（レシピの採用まで通る）、人の規則があっても足す版、パックの禁止を見ない版では反例が出ます |
| A6 | `crates/cpt-services/src/loops.rs` の `Record`、`src/queue.rs` の `inform_loop`、`src/loops.rs` の `run`・`launch`・`update`・`inform_stalled`・`watch`、`src/cli/loops.rs` | OS が繰り返し動かすループ：同じループのプログラムは1つずつ、hold の後に始まるのはロックを持っていた1つだけ、timeout を超えて動かない、止まったことは1回の停止につき1度だけ知らせる、記録の更新は失われない | 最初の版は hold をロックの前に確かめていました。そのため、確かめを通った2つの実行が、hold の後に順に両方始まりました。モデルで見つけて直しました。直した後は、監視を含めて 2630 状態すべてで成り立ちます。ロックなし、timeout なし、知らせの件名の確かめなし、記録をロックなしで書く版では、反例が出ます。ループの監視（`cpt loop watch`）を足し、監視と実行が同時に知らせても1度だけ、監視が見た停止は必ず知らせることも確かめます。監視のない版（止まった後に実行が来なければ誰も知らせない）では反例が出ます。同じ停止を異なる終了コードで観測した2者の順序も列挙し、通知を作った側だけが ID を報告することを確認します。文面の一致を要求する版と、ロック前の照会に頼る版には反例が出ます。 |
| A7 | `src/autonomy/zone.rs` の `Zone::offset_at`・`Policy::local`（`tz` に地域の名前） | 規則の `daily` と `hours` は、判断したその時点の地域の時刻で数える。夏時間が始まる前に規則を読み込んだプロセスでも同じ | 32048 状態すべてで成り立ちます。読み込んだときの時差を使い続ける版では、夏時間の後の判断が前の日として記録される反例（9手）が出ます |
| A9 | `crates/cpt-services/src/loops.rs` の `Record::stall`（OS が一度も起動しないループ） | 登録から2周期（と1分）たっても一度も起動していないループは、監視が見た時点で人に知らせる。起動したループを「起動していない」とは言わない | 278 状態すべてで成り立ちます。`stall_after` だけで数える以前の版では、2周期を過ぎても知らせない反例（8手）が出ます |
| A10 | `src/expiry.rs` の `tick`・`once`、`src/cli/autonomy.rs` の `autonomy_tick`、`src/label.rs` の `lock`・`set`、`src/handover.rs` の `pack`・`handed_over`、`src/life.rs` の `promote` | コンパートメントの期限：2つの tick と、人が期限を延ばすことが同時に起きても、`compartment-expired` は1回だけ記録し、延ばしたコンパートメントを規則が閉じない。引き渡しの終わり方では、束の持たない `out/` を消さない | 印（`<state>/expiry/<c>@<until>.expired`）を作ってから記録し、閉じる前にラベルのロックの中で読み直す形で、150 状態すべてで成り立ちます。ログを見てから書く版では2回記録する反例が、読んだときの判断のまま閉じる版では延ばしたものを閉じる反例が出ます。この競合はモデルで見つけ、実装を直しました。人がラベルを手で編集する場合は限界として残ります（C3 と同じ）。`end = "handover"` では、tick の束づくりと削除を伴う close に、受け入れ（`out/` に書く）が並ぶ場合も調べます。`out/` に束の持たないものがあるまま削除しないことが、26 状態すべてで成り立ちます。受け入れがロックを取らない版と、ロックの前に見たまま閉じる版では反例が出ます。この競合もモデルで見つけ、受け入れ（`life::promote`）と `cpt close --delete-data` がラベルのロックを取るように直しました |
| A11 | `crates/cpt-services/src/judgment.rs` の `tally`・`Engines::counts`、`src/judgment.rs` の `other_engine`・`refresh`、`src/cli/decide.rs` の `turn_keys`、`src/autonomy/decide.rs` の `gather`、`src/autonomy/kernel.rs` の `decide`、`src/autonomy/policy.rs` の `KeyRecord::short` | 鍵の成績を求める規則が live で決めるのは、答えた鍵を動かすもの（役割のモデル、判定プログラム）自身が、そこでその成績を積んでいるときだけ（J1） | `engines.json` が壊れる手を含めて 164 状態すべてで成り立ちます。何が答えたかを分けない以前の版では、モデルを替えた後に前のモデルの成績で決める反例（5手）が出ます。成績は分けるが、答えたものと成績の持ち主を比べない変種でも、替えた直後の1件で決める反例（5手）が出ます。壊れた `engines.json` を「まだ何も残していない」と読む H-1 より前の版では、別のモデルの成績で live に決める反例（6手）が出ます。直した後は `other_engine` と `refresh` が誤りを返し、人が決めます |
| A12 | `src/backup.rs` の `plan`・`pack`・`remove_part`、`src/dispose.rs` の `dispose`、`src/label.rs` の `lock` | 契約が終わり、その破棄がバックアップに届くまでのあいだにバックアップを作っても、破棄が完了したあとに契約の部分を持つ世代は残らない | バックアップと破棄がともにコンパートメントのラベルのロックを取り、バックアップがロックの中で契約を読み直す形で、82 状態すべてで成り立ちます。ロックを取らない版、ロックは取るが計画したまま書く版、読み直すがロックを取らない版では、どれも破棄の後に部分が残る反例（9手）が出ます。実装は最初から直した形で書きました |
| A13 | `src/restore.rs` の `restore`・`put`、`src/life.rs` の `start`・`confirm_start`・`set_status`、`src/label.rs` の `lock` | 復元（`--replace`、`--as`）は、セッションが動いているあいだにファイルを書かない。`--missing` は、その間にセッションが書いたファイルを上書きしない | `--replace` は、ラベルのロックの中で実行中のセッションを確かめ、ラベルを `restoring` にしてからもう一度確かめる形で、113 状態すべてで成り立ちます。一度だけ確かめる版、`restoring` にしても確かめ直さない版では、セッションが動くあいだに書く反例（5手、6手）が出ます。`--missing` は、一時の名前で丸ごと書いてから、何も無いときだけ一手で置く形で 12 状態すべてで成り立ち、「無いことを見てから書く」版では上書きの反例（3手）が出ます。実装は最初から直した形で書きました |
| A14 | `src/main.rs` の `cpt unhold`、`src/autonomy/kernel.rs` の `decide`、`src/autonomy/holds.rs` の `unhold_refused`・`unhold_by_rule`（`what` の範囲の照合は `cpt_core::pattern`。照合そのものは [permission_wildcard.py](permission_wildcard.py)） | 規則が hold を解いても、人の歯止めは残る。K：規則は `all`、`decision:unhold`、hold を解く規則（自分を含む）への hold を解かない。N：規則が決めた後に置かれた hold を、その判断で解かない。S：`decision:unhold` の hold のあいだ、規則は何も解かない | 2770 状態すべてで成り立ちます。解くときにその範囲の hold を確かめずに消す版（`cpt unhold` をそのまま使う形）では、人が解いて置き直した hold を規則が解く反例（4手）が出ます。この競合はモデルで見つけ、決めたときに見た hold だけを、ロックの中で歯止めを確かめ直して解くように（`unhold_by_rule`）しました。`unhold_refused` を外した版では、ブレーカーが止めた別の解除の規則を解く反例（4手）が出ます |

A1 の性質は次のとおりです。

- H：hold がかかっている間に live の行を足さない
- B：ブレーカーが働いた（上限に達した不同意や失敗を書いた）後に、live の行を足さない
- B'：すべて止まったとき、働いたブレーカーは規則を hold している
- S：人と続けて一致した件数がパックの下限に足りない間は、live の行を足さない
- D：1日の live の行は `daily` 以下（録音以外の判断）
- E：作用（受理、振り分け、回答など）は Live の結果の後にだけ起きる

A3 は `autonomy init`、`autonomy check`、一括の `ext accept`、`ext generation register`、`console grant`、`audit restore` と権限に関わる提案の適用を検査します。`console grant` は端末が必要です。`NEVER`（`policy`、`ratify`、`admin`、`ext`）が `DELEGABLE` と `ASKED` のどちらにも含まれないことを `src/autonomy.rs` から確かめます。保留解除、秘密の設定、ラベルの拡大は条件付きで委任できます。

## 見つかったもの

### 直したもの

1. **ブレーカーの hold が別のロックだった（A1 の B、B'）。** `check` は不同意を書いてロックを放し、`hold` がもう一度ロックを取って hold を書いていました。`failures_in_a_row` も同じです。そのため次の反例があります（4手）。
   1. 人が抜き取りに不同意し、ブレーカーが働く（ロック1）。
   2. tick の `consider` が Ready live を返す。
   3. 鍵が答える。
   4. `record` が hold を見ずに live の行を足す（まだ hold が無い）。

   また、ロック1の後でプロセスが落ちると hold は書かれず、失敗のブレーカーでは次に成功した実行が数を0に戻すので、規則は live のまま決め続けます（3手）。直した後は、1つのロックの中で hold を先に書き、それから不同意や失敗の数を書きます。間で落ちても、残るのは「hold はあるが不同意は書かれていない」で、止まる側です。テスト：`a_failure_that_trips_the_breaker_holds_the_rule_even_if_its_count_is_not_written`。

2. **影から live に移る確かめが `consider` だけだった（A1 の S）。** パックの `shadow_agreed_min` は `consider` で数えるだけで、ロックの中の `record` では数え直していませんでした。鍵が答える数分の間に、人が待っていた影の判断に不一致と答えても、その判断は live になります（4手）。直した後は、`record` がロックの中で数え直し、足りなければ影の行として記録します。テスト：`a_rule_that_waits_for_agreed_shadow_decisions_is_checked_again_when_it_records`。

3. **パックのブレーカーの上限が既定値を緩めていた（A2）。** `load` は上限を `Option` のまま最小にしていたので、方針に `[breaker]` が無いとき、パックの `failures = 5` が既定の3を置き換えていました（不同意も同じで、既定は1）。直した後は、方針の値か既定値との最小にします。テスト：`a_packs_breaker_limit_tightens_the_default_and_never_loosens_it`。

4. **規則がラベルを広げ戻せた（A3）。** `cpt label set` は狭めるかどうかを読んだときのラベルで確かめ、`label::set` は読み直して（`was` を）確かめてから置き換えていましたが、確かめと置き換えの間にロックがありませんでした。反例（5手）：
   1. 規則が `allow = ["web"]`（claude を外す）を、いまの `["claude", "web"]` に対して狭めると判断する。
   2. `person_or_rule` で規則が決める。
   3. `set` が読み、`was` が合う。
   4. 人が `["claude"]`（web を外す）に狭める。
   5. 規則が `["web"]` で置き換える：人が外した web を、規則が戻した。

   直した後は、`label::set` が `<root>/.cpt/label/<コンパートメント>.lock` の中で読み、`was` と「いまのラベルより広げないか」を確かめ、置き換えます。テスト：`a_narrowing_is_checked_against_the_label_it_replaces_not_the_one_it_was_decided_on`。

5. **同じ版に対する2つの提案が互いを消した（A4 の N）。** `proposal::decide` は提案を読むとき、方針の版を確かめて書くとき、Applied にするときで、別々に処理していました。ターミナルとコンソールから2つの方針の提案を同時に apply すると、どちらも同じ版 B を読んで確かめに通り、後の書き込みが先の規則を消します（8手）。監査ログには両方の `policy-changed` が残ります。直した後は、読む・確かめる・書く・Applied にするを、提案のロックの中の1つの処理にしました。テスト：`two_policy_proposals_written_against_one_policy_answered_at_once_apply_one_and_refuse_the_other`（直す前のコードでは2回目で失敗します）。

6. **規則の鍵が不足すると、後続の規則が判断を引き継いだ（A2）。** 鍵が1・2・3個で順に live・shadow・live の規則が一致するとき、最初の規則と代替候補だけを比べる実装では、最低数を2から3に上げると shadow から live に広がります。TOML と Cedar のどちらも、最初に一致した規則の鍵が足りなければ人に回します。理由は判断ごとに `keys_short` に残します。`first_match` は3規則の一致条件と順位を固定し、2つ目のパックで最低数を強めた場合を調べます。規則を飛ばす版と最初の規則だけを比較する版に反例が出ます。実装は `tightening_two_packs_cannot_promote_the_third_rule` と `a_short_cedar_rule_reserves_its_place_only_when_it_matches` で確認します。


## 前提と限界

- **A1**：autonomy のロック（`<state>/autonomy/.lock`）の中の処理を、1つの手として扱っています。hold、`person_decided`、`check`、`record` はどれもこのロックの中で書きます。`consider` と鍵の間はロックの外です。判断の作用（受理など）は `record` の後で、ロックの外で起きます。`record` が Live を返した後にかかった hold は、その判断を取り消しません（判断が hold より先です）。
- **A2**：Cedar のパックの forbid と `@then("shadow")` は、依頼ごとに真か偽の値として扱っています（中身の条件は任意）。`daily` は1つの規則の live の数で、パックの有無で変わらないものとしています。抜き取りは同じハッシュの値を、パックの有無の両方で比べています。gate はコアが許した後にだけ聞かれることを前提にしています（`src/hook.rs`、`src/mcp.rs`、`src/cli/launch.rs`）。
- **A3**：セッションは自分のプロセスの木から抜け出せないこと（親をたどって `cpt run` の起動に行き着くこと）と、設定のフォルダ（`<config>`）を書けないことを前提にしています。二重 fork などで起動の外に出たプロセスが、`CPT_*` の変数を消し、端末を持つと、`person()` は人と区別できません。ラベルを人がエディタで直接書き換えることは、ロックの外なので扱っていません。
- **A4**：同じツリーの監査記録を信頼し、適用時に対象と版を含めて照合します。表示から回答までの間については、人が見た文面を書き換え、見た後に元へ戻すと、適用されるのは監査された文面で、人が見た文面ではありません。`ext::accept_file` は書いた後にディスクのファイルのハッシュを取るので、その間に人が手でファイルを書き換えると、その内容を受け入れます。
- **A11**：鍵は1つ、コンパートメントと判断も1つです。集計（refresh）は不可分な1手としています（`refresh.lock` の中）。鍵が答えたものは、その起動の記録の接続先、モデル、エフォートで見分けます。モデルやエフォートを指定しない起動は、指定したものしか分からないので、接続先の既定が替わったことは見分けられません。比べるのは `key_record` を書いた規則だけで、Cedar のパックだけが成績を読む規則は、次の集計まで前の成績を読みます（モデルの外）。
- **A12**：契約は1つ、バックアップは2回（順に）、破棄は1回です。宛先が外れていて届かない世代（`unreached`）は、破棄を完了とせず次の回に回すので、モデルでは扱いません。人がバックアップの宛先のファイルを手で消すことや、写しを別に取ることは、モデルの外です（`cpt backup verify` が、ログに記録の無い欠けを見つけます）。
- **A13**：セッションは2回まで始まり、復元は1回です。`--as` は、作ったばかりのコンパートメントで `--replace` と同じ手順を踏むので、`--replace` のモデルで代えます。close と復元はどちらもラベルのロックの中で動くので、互いの途中に割り込みません（モデルでは扱いません）。復元が戻さないもの（破棄した部分、終わった契約、別の名前への契約の情報）と、時計が戻らないことは、状態の競合ではなく1回の判定なので、`tests/restore.rs` で確かめます。

### OS ジョブの登録状態

`a7_schedule_registration.py` はジョブごとのロック内の登録・解除を一操作として、定義ファイル、OS の登録、表示・監査の結果を照合します。10 の到達状態で性質が成立しました。旧方式では「登録失敗の直後に show」と「登録後に解除が拒否される」の各2手で反例が出ます。OS への照会自体が正しいことは前提で、CPT 外から同時にジョブを書き換える場合は扱いません。

### A15 拡張の質問への回答

`python3 docs/formal/autonomy/a15_dialog_answer.py` で、質問を鍵に見せる時点と回答を返す時点を分けて検査します。規則、質問の種類、管理ツリー、本人指定、論点を決める質問か、他区画の情報、受け入れ済みの登録の変化、実行の由来、live の有無、答えが選択肢にあるかを組み合わせた 17,280 通りのうち、回答が渡るのは 8 通りです（本人指定の有無それぞれに、自由記述が2、確認と選択が1ずつ）。本人指定の質問は、`what` で `reserved` を名指しした規則だけが答えます。確認と選択は、`what` で選択を名指しした規則だけが答え、影モードでは鍵の選択を比較用に残すだけで誰にも渡しません（4 通り）。その比較に数えるのは運用者自身の答えだけで、尋ねた拡張が持ち帰った答えは数えません。16 個の検査を一つずつ外すと、それぞれ反例が出ます。

同じ質問が開いたままで、鍵は読み取り専用で ANSWER を返すと仮定します。実際の回答の正しさ、検査の合間に登録を元に戻す操作、最終検査と書き込みの間の競合は扱いません。

### A16 チャンネルでの本人の選択と表示範囲

`python3 docs/formal/autonomy/a16_dialog_channel.py` で、管理ツリー、質問の状態、本人指定、他区画の情報、登録、チャンネルの許可、拡張名、返信者、選択肢の 512 通りを検査します。全件で表示と回答の条件が成立しました。旧処理のように本文だけを隠す、催促で本人指定を見落とす、選択を自由記述として読む場合を含む6つの変異で、それぞれ反例が出ます。

表示用拡張には既に対象区画の許可があり、チャンネルから届いた本人 ID は正しいと仮定します。各時点の判定を扱い、チャンネル事業者による本人認証や検査と書き込みの間の設定変更は扱いません。

### A17 判断の確定と再試行

`python3 docs/formal/autonomy/a17_queue_commit.py` で、同じ質問を二つの実行者が読んだ後、一方が先に処理を開始する場合を検査します。ツリー、版、未回答状態、規則、役割、登録、保留の有無と、起動前の失敗・影モード・空回答・判断の留保・回答の組み合わせは640通りです。検査の省略、二重実行、誤った再試行など11個の変異でそれぞれ反例が出ます。

ロックと状態の保存は正しく機能すると仮定しています。ファイルの読み書きや、最終検査と回答保存の間の設定変更はモデルの対象外です。
