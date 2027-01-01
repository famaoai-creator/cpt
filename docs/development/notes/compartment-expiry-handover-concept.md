---
type: design-note
state: implemented
checked: 2027-01-01
---
# コンパートメントの期限と引き渡し（構想）

> 設計の記録です。仕様ではありません。現在の仕様は [期限・引き渡し・バックアップ・復元](../../reference/lifecycle.md)、残りの予定は [ロードマップ](../roadmap.md) にあります。

この文書は構想です。1（期限と猶予）、2（引き渡し）、3（つなぐ）を実装しました（[期限と猶予](../../reference/lifecycle.md#expiry)、[引き渡し](../../reference/lifecycle.md#handover)）。実装で変えた点は、各節の「実装では」に書きます。

実装のあとで変わった点：本文で「人だけ」と書いた、`until`・`grace` を延ばすことと宛先を書くことは、ラベルを広げる変更として `what = ["widen"]` の `label` 規則に任せられます。規則が無ければ今までどおり提案になります（[開発ポリシー](../../development-policy.md)の2）。

- **期限**：コンパートメントに最終日を持たせる。
- **引き渡し**：コンパートメントの中身を、検証できる形で外へ渡す。

どちらも、新しい「人だけの操作」は増やしません（[開発ポリシー](../../development-policy.md)の2）。中核には、どのツールにも当てはまる一般的な仕組みだけを足します。

## なぜ要るか

- 今の `cpt close` は、人か `close` の規則が、思い立ったときに実行するものです。期限が来たら閉じる仕組みはありません。そのため、短期の案件や検証用のコンパートメントが active のまま残り、接続先とセッションが開いたままになります。
- 契約には `until` があり、終わったあとは `holdings` / `dispose` で返却・破棄できます。ところが、**コンパートメントそのもの**の終わり方は、「閉じる（記憶と認証情報を消す）」「データも消す」の2つしかありません。顧客に成果物を返す、別の cpt ツリーへ移す、監査人に渡す、といった「渡してから閉じる」流れがありません。

## 1. 期限（ラベルの `until`）

### ラベル

```toml
# company-c/.label.toml
compartment = "company-c"
allow = ["claude"]
until = "2027-03-31"     # 最終日（UTC、当日を含む）。契約の until と同じ書き方と数え方
warn = "14d"             # 何日前から知らせるか（既定 14d）
grace = "3d"             # 期限のあとの、読むだけの猶予（既定はなし）
end = "close"            # 猶予が終わったら：stop（既定）| close | handover
```

- **書き方と数え方は、契約の `until` と同じにします。** 「今日」は、監査ログの最後の行の日付より前にしません（時計を戻しても、期限の切れたコンパートメントは戻りません）。判定には、契約と同じ `clock::today`（`src/clock.rs`）を使います。
- **`status` は増やしません。** 期限が切れたかどうかは、`status = active` と `until` から、使うたびに決めます。期限切れは「active でない」と同じ扱いになります。どのセッションも読み書きできず、このコンパートメントが持ち主・読む側のどちらである契約も止まります。今あるアクセスの判定（`access.rs`）に条件を1つ足すだけで済みます。
- **すでに動いているセッション**も、日付が変わったあとのツール呼び出しはフックが断ります（猶予があれば、読むだけに狭めます）。期限は日付で前もって分かるので、警告（下記）で十分に間に合わせられます。ここは、予算（動いているセッションは止めない）とは違う扱いです。予算は使った額で後から決まりますが、期限は情報を扱ってよい期間そのものだからです。

### 読むだけの猶予（`grace`）

`grace` を書くと、`until` の翌日から `grace` の日数のあいだ、コンパートメントは「読むだけ」になります。引き渡すものを確かめる、やり残しを見つけるといった、閉じる前の確認のための期間です。

- **猶予のあいだのセッションは、読むだけの役割と同じ扱いにします。** `shell = false`、`write = []`、接続先は LLM だけ（コネクタ、`web`、通信先は使えない）です。今ある役割の「狭める」判定をそのまま当てるので、新しい判定は作りません。新しく起動するセッションも、すでに動いているセッションも同じです。
- **契約は猶予のあいだも止まります。** 持ち主としても、読む側としても止まります。猶予は、自分のコンパートメントの中を見るためだけのものです。
- **cpt の判断は続けられます。** 提出済みの作業の accept（`out/` に版で残す）、`cpt share`、`cpt handover pack` は、猶予のあいだも、人か規則が行えます。期限の前に deliver された成果物を確定して渡せるようにするためです。セッションが新しく書くことはできません。
- **`end` の処理は猶予が終わってから行います。** 猶予が無ければ `until` の翌日です。
- 猶予を足す・延ばすのは、アクセスできる期間を広げる変更なので人だけです（提案に乗る）。縮める・消すのは規則でもできます。統制パックの `grace_max` で上限を決められます。
- 監査ログには、猶予に入ったこと（`compartment-grace`）と、猶予が終わったこと（`compartment-expired`）を1回ずつ残します。

### 誰が書けるか

| 変更 | 誰が | 仕組み |
|---|---|---|
| `until` を足す・早める | 人、または `label` の規則 | 狭める変更なので、今の `cpt label set` の規則でそのまま任せられる |
| `until` を延ばす・消す | 人だけ（エージェントやプログラムは提案） | 広げる変更なので、今の提案（`cpt queue` の `apply` / `reject`）に乗る |
| `cpt new <名前> --until …` | 人、または `new` の規則 | 期限付きで作る。規則に `until_max_days = 90` を書けば、規則で作るものには必ず期限を付けさせられる |
| `grace` を足す・延ばす | 人だけ（提案） | 読める期間を広げる変更のため |
| `grace` を縮める・消す | 人、または `label` の規則 | 狭める変更 |
| `end` を変える | `label` と同じ | `stop` → `close` → `handover` の順に「締める」とみなす。`handover` の宛先は別に人がラベルに書くので、`end` を変えるだけでは渡す先は増えない |

統制パックには `until_max_days`（規則で作るときの期限の上限、日数）と `grace_max_days`（猶予の上限、日数）を足せるようにします。パックは締める方向にだけ働きます。

### 知らせる

- **予定**：コンパートメントの `until` を、契約の `until` と同じく `cpt agenda` に `expires` として出します。今ある予定の見せ方を使い、時刻が来ても予定そのものは何も動かしません。
- **人の待ち行列**：`warn` の日数に入ったら、`cpt autonomy tick` が `cpt queue` に「期限が近い」という知らせを1回だけ置きます（コンパートメントと最終日ごとに1回。延ばしたら、新しい最終日でまた1回）。
- **セッション**：期限まで `warn` 以内なら、その旨をセッションへの案内に足します。エージェントは、成果物を急いで deliver するといった判断ができます。実装では、`SessionStart` フックには文を渡す道が無いので、起動時に渡す cpt の MCP サーバの説明に足しました。

### 期限が来たら

`cpt autonomy tick` が、猶予の終わったコンパートメントごとに `end` の指定どおりに進めます（猶予が無ければ、期限の翌日から）。

| `end` | すること |
|---|---|
| `stop` | 何もしない（アクセスが止まるだけ）。`cpt queue` に「閉じるか、延ばすか」の問いを置く |
| `close` | `close` の規則があれば `cpt close`（規則の `delete_data` に従う）。規則が無ければ `stop` と同じ問いを置く |
| `handover` | 引き渡し（下記の2）を済ませてから `close`。済んでいなければ、引き渡しを待つ問いを置く |

- 監査ログには、期限と猶予が終わったことを `compartment-expired`（コンパートメント、最終日、猶予、ラベルの SHA-256）として1回だけ残します。
- 動いているセッションがあれば、`cpt close` は今と同じく断ります。tick は次の回にもう一度試みます。

## 2. 引き渡し（`cpt handover`）

### 宛先はラベルに書く

宛先は、人がラベルに書きます。データを外へ出す先を増やすのは「ラベルの許可を広げること」で、人に残す操作だからです。宛先ごとに、何を渡してよいかも書きます。

```toml
# company-c/.label.toml
[handover.customer]
path = "/Volumes/handover/company-c"   # 管理対象外の絶対パス。ツリーの中は書けない（share/ を使う）
include = ["out"]                      # 渡してよいもの：out | knowledge | work | inbox | agenda | audit
```

- `path` はツリーの外でなければなりません。ツリーの中の別のコンパートメントへ渡すときは、今の `cpt share` と契約を使います。2つ目の経路は作りません。
- `include` に書けないものもあります。秘密（`cpt secret`）、エージェントの記憶、会話の記録です。これらは渡す先として書かれていても渡しません。

### 渡す

```sh
cpt handover plan company-c customer    # 何が入るか、何が断られるか（JSON: cpt.handover-plan/1）
cpt handover pack company-c customer    # 束を作って宛先に置く（任せる判断 handover）
cpt handover verify <束のフォルダ>       # 受け取った側でも、送った側でも使える検証
cpt handover list [company-c]           # 渡したものの台帳（監査ログから）
```

`pack` が作るのは、ふつうのフォルダです（依存を増やさないため、tar などには固めません）。

```
company-c-20270331-h1/
├─ manifest.json        cpt.handover/1：コンパートメント、宛先、作った時刻、判定者、ファイルごとの path・size・sha256・印
├─ files/out/…          include に書いたものの写し（版の付いた名前のまま）
├─ agenda.json          include に agenda があれば（cpt.agenda/1 の形）
└─ audit.jsonl          include に audit があれば、このコンパートメントに関わる行の抜粋
```

- **印の確かめは `cpt share` と同じにします。** 他のコンパートメントの印が付いたファイルは入れません。先に `cpt release` が要ります。`plan` の出力の `refused` に理由と一緒に出します。印の確かめは `share`（`src/life.rs`）と同じ関数を使います。
- **フィルタは `send` の段を通します。** 外へ出す点で送信と同じだからです。段は増やしません。hold になったものは入れず、`cpt queue` に並べます。
- **記録**：`handover-pack`（id、コンパートメント、宛先、`manifest.json` の SHA-256、ファイル数、判定者）を監査ログに残します。ファイルの中身は残しません。送った側の監査ログが、「いつ、誰の判断で、どの中身を渡したか」の証明になります。
- **束の中身は、作った時点の写しです。** 宛先のフォルダを後から書き換えられても、`cpt handover verify` が manifest と照らせば分かります。送った側では、監査ログの SHA-256 とも照らします。

### 任せる判断 `handover`

`autonomy.toml` の判断に `handover` を足します。開示にあたる判断なので、`share` と同じ安全装置を付けます。

```toml
[[rule]]
decision = "handover"
compartment = "company-c"
to = "customer"                 # ラベルの [handover.<名前>]
keys = ["checker"]              # 読むだけの役割が束の中身を読み、全員が OK のときだけ置く
mode = "shadow"                 # 新しい規則は影モードから
```

- パックの `keys_min = { handover = 2 }` で、鍵の最低数を決められます。
- `DELEGABLE` に `handover` を足し、Cedar の `context` には `to`、`include`、`files`（数）、`refused`（数）を渡します。
- セッションの中からは `pack` できません（人の操作と規則の判定だけ）。

### 受け取る（別の cpt ツリー）

受け取る側は、今ある取り込みの `drop` の源を使います。新しい入口は作りません。

```toml
# 受け取る側の company-c-archive/.label.toml
[intake.from-old]
kind = "drop"
handover = true     # 置かれたフォルダを cpt.handover/1 として検証してから取り込む
```

- 検証に通らない束（manifest と中身が合わない、知らない形）は取り込まず、`cpt queue` に理由と一緒に出します。
- 取り込んだ項目には、由来として `handover:<束の id>` を付けます。送った側のコンパートメント名は、受け取る側のツリーでは意味を持たないので、印にはしません。manifest に記録として残すだけです。

## 3. 期限と引き渡しをつなぐ（`end = "handover"`）

```
active ──until 到来──▶ 猶予（読むだけ。handover pack はここでもできる）──猶予の終わり──▶（アクセス停止）──handover pack──▶ 受領の確認 ──▶ cpt close [--delete-data]
```

- 猶予のあいだに束を作っておけば、猶予の終わりにそのまま close へ進めます。作っていなければ、tick が `handover` の規則で束を作ります。規則が無ければ、人に問います。
- `close` に進む条件は、**最後の束が、そのときの `out/` の中身をすべて含んでいること**です。束を作ったあとで `out/` が増えていれば、もう一度作ります。アクセスはもう止まっているので、ふつうは増えません。
- 受領の確認（`cpt handover ack <id>`）は、任せる判断 `handover` の一部として規則でも記録できます。確認が要るかは、ラベルの `[handover.<名前>] ack = true` で決めます。ack を求めない宛先なら、束を置いた時点で close に進みます。

### 引き渡す前に規則でデータを消させない

統制パックに `close_requires_handover = true` を書くと、**引き渡しの記録が無いまま、規則が `cpt close --delete-data` を行うこと**を断ります。

- 「引き渡しの記録がある」とは、上の close の条件と同じです。最後の束が、そのときの `out/` の中身をすべて含み、宛先が `ack` を求めるなら受領の確認も記録されていることです。
- 断るのは規則による `--delete-data` だけです。`--delete-data` を付けない close（記憶と認証情報を消すだけ）は、今までどおり規則で行えます。データはフォルダに残るので、後から引き渡せます。
- 人が端末で行う `cpt close --delete-data` は断りません（パックは規則を締めるもので、人の責任ある判断は止めない）。ただし、引き渡しの記録が無ければ、その旨を表示し、確認の入力を求めます。
- Cedar でも書けるように、`close` の判断の `context` に `handed_over`（真偽）を足します。パックの欄は、次の `forbid` と同じ意味です。

  ```cedar
  forbid (principal, action == Cpt::Action::"close", resource)
  when { context.delete_data && !context.handed_over };
  ```
- パックの欄は締める方向にだけ働きます。パックに書いていなくても、ラベルの `end = "handover"` が付いたコンパートメントでは、引き渡しの前に close へ進みません（上の条件）。

## 足すもの（まとめ）

| 置き場所 | 足すもの |
|---|---|
| `src/label.rs` | `until`、`warn`、`grace`、`end`、`[handover.<名前>]` の欄と検査（`keep.rs` と同じく、別の小さなモジュールで検査する） |
| `src/access.rs` | 期限切れを「active でない」とみなす条件を1つ（今の `status != Active` の判定の隣）。猶予のあいだは、読むだけの役割と同じ狭め方を当てる |
| `src/autonomy.rs`（判断の一覧 `DELEGABLE`）、`src/autonomy/policy.rs`（パックと規則の欄）、`src/autonomy/load.rs`（パックを規則に当てる、`keys_min`）、`src/autonomy/matching.rs`（`until_max_days`・`grace_max_days` の照合）、`src/autonomy/kernel.rs`（`close_requires_handover` の判定）、`src/expiry.rs` の `tick`（`cpt autonomy tick` は `src/cli/autonomy.rs`） | 判断 `handover`、tick での期限と猶予の処理、パックの `until_max_days`・`grace_max_days`・`keys_min.handover`・`close_requires_handover` |
| `src/cedar.rs`、`schemas/cpt-decisions.cedarschema` | `close` の `context.handed_over`、`handover` の `context`（`to`、`include`、`files`、`refused`） |
| `src/agenda.rs` | コンパートメントの `until` を `expires` として出す |
| `src/handover.rs`（新） | plan / pack / verify / list。印の確かめは `share`、フィルタは `send` の段のものを使う |
| `src/intake.rs` | `drop` の源の `handover = true` |
| `schemas/` | `cpt.handover-1`、`cpt.handover-plan-1` |
| 仕様の文書 | [ライフサイクル](../../reference/lifecycle.md#lifecycle)に期限と引き渡しを足す |
| `docs/formal` | 下の「形式モデル」の表のとおり |

引き渡しを `projects/` 側に置くことも考えました。しかし、印の確かめ・フィルタ・監査ログへの記録・任せる判断はどれも中核の仕組みです。外に置くと、中核の内部を読むか、同じ判定をもう1つ作ることになるので、中核に置きます。その代わり、宛先の種類（フォルダ以外、たとえばクラウドストレージ）を増やすときは中核に書かず、コマンド・ワーカー契約（`cpt.handover-put/1` のような形）の拡張として足します。

## 形式モデル（`docs/formal`）

期限・猶予・引き渡しは、時刻・状態の遷移・権限に関わります。実装と同じ変更で、次のモデルを直すか足し、`docs/formal/check_all.py` を通します。各モデルには、今までと同じく「直す前の形」も入れ、検査器が誤りを見つけられることを確かめます。

| モデル | 直す・足すこと | 確かめる性質 |
|---|---|---|
| boundaries/C4（`access.rs` の `decide`） | 期限と猶予をアクセスの判定に足す | 期限の翌日以降、どのセッションも書けず、外へ出せない。猶予のあいだは読むだけ。契約は持ち主・読む側のどちらの期限でも止まる |
| boundaries/C3（`cpt label set`） | `until`・`grace`・`end` を狭める向きの判定に足す | 規則は `until` を早める・`grace` を縮めることしかできない。人が同時に変えても、規則の書き込みで広がらない |
| 新しく：boundaries/C8（期限の時刻） | Z3 で、`clock::today` と `until`・`grace` の境目 | どの時刻・どのログの最後の日付でも、時計を戻して期限切れ・猶予から戻ることはない。`end` の処理は猶予の終わりより前に動かない |
| autonomy/A2（パックは締めるだけ） | `until_max_days`、`grace_max_days`、`keys_min.handover`、`close_requires_handover` | パックを足しても、規則に許すことは増えない |
| autonomy/A3（人だけの操作） | `until`・`grace` を延ばすこと、`[handover.*]` を書くこと | 規則・エージェント・プログラムからは、提案にしかならない |
| 新しく：autonomy/A10（期限から閉じるまで） | 明示状態の検査で、tick・`handover pack`・`ack`・`close`・人の延長が並行に動く | 引き渡しの記録が無いまま、規則による `--delete-data` は起きない（`close_requires_handover`）。`end = "handover"` では、`out/` をすべて含む束より前に close しない。2つの tick が重なっても `compartment-expired` は1回だけ |
| sessions（起動と終了） | 動いているセッションが日付をまたぐ | 日付が変わったあとのツール呼び出しは、猶予なら読むだけ、猶予が無ければ断る |

実装では（1の分）：新しく C8（`docs/formal/boundaries/c8_expiry_z3.py`）と A10（`docs/formal/autonomy/a10_expiry_tick.py`）を足しました。A10 で、tick が期限切れを読んでから閉じるまでのあいだに人が延ばすと閉じてしまう競合を見つけ、ラベルのロックの中で読み直してから規則に判断させるように直しました。C3・C4・A2・A3・sessions のモデルには手を入れていません。期限の欄の狭める向き（C3・A3）、アクセスの判定（C4）、パックの欄（A2）、日をまたぐセッション（sessions）は、テスト（`tests/expiry.rs`、`src/expiry.rs`、`src/autonomy/tests.rs`）で確かめています。2（引き渡し）の実装では、A2 に `until_max_days` と `close_requires_handover` を、A10 に `end = "handover"` の束づくりと削除を伴う close を足しました。A10 で、tick が引き渡し済みを確かめてから閉じるまでのあいだに受け入れが `out/` に書くと、束の持たないものを消してしまう競合を見つけました。受け入れ（`life::promote`）と `cpt close --delete-data` がラベルのロックを取るように直しました。

実装では（2・3の分）：
- 束の id は `<コンパートメント>-<日付>-h<n>` です。一時フォルダに作ってから名前を変えるので、途中の束が宛先に見えることはありません。
- 「引き渡し済み」は、宛先のどれかで最後の束が `out/` 全体のダイジェスト（ファイルの相対パスと SHA-256 の並び）と一致し、`ack = true` なら受領の確認があることです。`out/` のファイルを1つでも残した束は、`out/` を含むとはみなしません。
- `end = "handover"` には、`out` を渡す宛先が少なくとも1つ要ります（ラベルの検査で断ります）。
- tick は、猶予が終わった後に束を作ります。そのときはセッションが始まらないので、鍵のある `handover` の規則は束を作れません（人に知らせます）。鍵を使うときは、猶予のあいだに `cpt handover pack` で作ります。
- `close_requires_handover` は、tick ではデータを消さない close に切り替えて閉じます。`cpt close --delete-data` を規則で行おうとしたときは断ります。
- 人の端末での `cpt close --delete-data` は、引き渡していなければ警告を出し、今までと同じ名前の入力で確認します（このテストは端末が要るので、自動テストにはしていません）。
- 受け取る側では、束の作業の出どころ（`opened_by`）を `handover:<束の id>` にしました。

## テスト（文で表すもの）

- `a_compartment_past_its_until_refuses_every_session`
- `an_agreement_stops_when_either_compartment_expires`
- `turning_the_clock_back_does_not_reopen_an_expired_compartment`
- `a_rule_may_shorten_until_and_only_the_person_extends_it`
- `a_rule_made_compartment_carries_an_until_within_until_max`（実装では `until_max_days`）
- `the_agenda_shows_a_compartment_until_as_expires`
- `tick_closes_an_expired_compartment_only_with_a_close_rule`
- `handover_refuses_a_file_marked_by_another_compartment`
- `handover_never_packs_secrets_memory_or_transcripts`
- `handover_to_a_path_inside_the_tree_is_refused`
- `a_handover_rule_needs_its_keys_to_agree`
- `verify_finds_a_file_changed_after_pack`
- `a_drop_source_refuses_a_bundle_whose_manifest_does_not_match`
- `during_grace_a_session_reads_but_never_writes_or_reaches_out`
- `during_grace_agreements_stay_stopped`
- `during_grace_a_delivered_work_can_still_be_accepted_and_handed_over`
- `only_the_person_lengthens_grace`
- `end_runs_after_grace_not_at_until`
- `end_handover_closes_only_after_the_last_bundle_covers_out`
- `close_requires_handover_refuses_a_rule_deleting_data_before_handover`
- `close_requires_handover_still_lets_a_rule_close_without_deleting_data`
- `a_person_may_delete_data_before_handover_after_confirming`

許すことと断ることの両方を確かめます。

## 決めたこと

- **抜粋した監査ログの証明力：提案のまま。** 引き渡しの証明は、送った側の監査ログに残る manifest の SHA-256 が担います。抜粋（`audit.jsonl`）は読むための写しで、受け取った側だけでハッシュの鎖を検証できることは求めません。受け取った側だけで検証できる形（封印の情報と間の行のハッシュの列を付ける）は、要るときに足します。
- **`end` を変えることは「締める」とみなす。** 渡す先は `[handover.<名前>]` として別に人が書くので、`end` を変えるだけでは渡す先は増えないためです。
- **読むだけの猶予を設ける（`grace`）。** 上の「読むだけの猶予」の節のとおりです。既定はなし（期限の翌日にアクセスを止める）で、足す・延ばすのは人だけです。
- **引き渡す前のデータの削除は、パックで規則から禁じられるようにする（`close_requires_handover`）。** 上の「引き渡す前に規則でデータを消させない」の節のとおりです。
