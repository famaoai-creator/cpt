# コンパートメントの期限と引き渡し（構想）

この文書は構想です。まだ実装していません。コンパートメントの終わり方として、次の2つを今ある枠組みに足す案をまとめます。

- **期限**：コンパートメントに最終日を持たせる。
- **引き渡し**：コンパートメントの中身を、検証できる形で外へ渡す。

どちらも、新しい「人だけの操作」は増やしません（[開発ポリシー](development-policy.md)の2）。中核には、どのツールにも当てはまる一般的な仕組みだけを足します。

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
end = "close"            # 期限が来たら：stop（既定）| close | handover
```

- **書き方と数え方は、契約の `until` と同じにします。** 「今日」は、監査ログの最後の行の日付より前にしません（時計を戻しても、期限の切れたコンパートメントは戻りません）。判定には、契約と同じ `clock::today`（`src/clock.rs`）を使います。
- **`status` は増やしません。** 期限が切れたかどうかは、`status = active` と `until` から、使うたびに決めます。期限切れは「active でない」と同じ扱いになります。どのセッションも読み書きできず、このコンパートメントが持ち主・読む側のどちらである契約も止まります。今あるアクセスの判定（`access.rs`）に条件を1つ足すだけで済みます。
- **すでに動いているセッション**も、日付が変わったあとのツール呼び出しはフックが断ります。期限は日付で前もって分かるので、警告（下記）で十分に間に合わせられます。ここは、予算（動いているセッションは止めない）とは違う扱いです。予算は使った額で後から決まりますが、期限は情報を扱ってよい期間そのものだからです。

### 誰が書けるか

| 変更 | 誰が | 仕組み |
|---|---|---|
| `until` を足す・早める | 人、または `label` の規則 | 狭める変更なので、今の `cpt label set` の規則でそのまま任せられる |
| `until` を延ばす・消す | 人だけ（エージェントやプログラムは提案） | 広げる変更なので、今の提案（`cpt queue` の `apply` / `reject`）に乗る |
| `cpt new <名前> --until …` | 人、または `new` の規則 | 期限付きで作る。規則に `until_max = "90d"` を書けば、規則で作るものには必ず期限を付けさせられる |
| `end` を変える | `label` と同じ | `stop` → `close` → `handover` の順に「締める」とみなす（下記の「決めていないこと」） |

統制パックには `until_max`（規則で作る・延ばすときの上限）を足せるようにします。パックは締める方向にだけ働きます。

### 知らせる

- **予定**：コンパートメントの `until` を、契約の `until` と同じく `cpt agenda` に `expires` として出します。今ある予定の見せ方を使い、時刻が来ても予定そのものは何も動かしません。
- **人の待ち行列**：`warn` の日数に入ったら、`cpt autonomy tick` が `cpt queue` に「期限が近い」という知らせを1回だけ置きます（コンパートメントと最終日ごとに1回。延ばしたら、新しい最終日でまた1回）。
- **セッション**：`SessionStart` フックが、期限まで `warn` 以内なら、その旨をセッションへの案内に足します。エージェントは、成果物を急いで deliver するといった判断ができます。

### 期限が来たら

`cpt autonomy tick` が、期限の切れたコンパートメントごとに `end` の指定どおりに進めます。

| `end` | すること |
|---|---|
| `stop` | 何もしない（アクセスが止まるだけ）。`cpt queue` に「閉じるか、延ばすか」の問いを置く |
| `close` | `close` の規則があれば `cpt close`（規則の `delete_data` に従う）。規則が無ければ `stop` と同じ問いを置く |
| `handover` | 引き渡し（下記の2）を済ませてから `close`。済んでいなければ、引き渡しを待つ問いを置く |

- 監査ログには、期限が切れたことを `compartment-expired`（コンパートメント、最終日、ラベルの SHA-256）として1回だけ残します。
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
active ──until 到来──▶（アクセス停止）──handover pack──▶ 受領の確認 ──▶ cpt close [--delete-data]
```

- tick は、`handover` の規則で束を作ります。規則が無ければ、人に問います。
- `close` に進む条件は、**最後の束が、そのときの `out/` の中身をすべて含んでいること**です。束を作ったあとで `out/` が増えていれば、もう一度作ります。アクセスはもう止まっているので、ふつうは増えません。
- 受領の確認（`cpt handover ack <id>`）は、任せる判断 `handover` の一部として規則でも記録できます。確認が要るかは、ラベルの `[handover.<名前>] ack = true` で決めます。ack を求めない宛先なら、束を置いた時点で close に進みます。

## 足すもの（まとめ）

| 置き場所 | 足すもの |
|---|---|
| `src/label.rs` | `until`、`warn`、`end`、`[handover.<名前>]` の欄と検査（`keep.rs` と同じく、別の小さなモジュールで検査する） |
| `src/access.rs` | 期限切れを「active でない」とみなす条件を1つ（今の `status != Active` の判定の隣） |
| `src/autonomy.rs` | 判断 `handover`、tick での期限の処理、パックの `until_max`・`keys_min.handover` |
| `src/agenda.rs` | コンパートメントの `until` を `expires` として出す |
| `src/handover.rs`（新） | plan / pack / verify / list。印の確かめは `share`、フィルタは `send` の段のものを使う |
| `src/intake.rs` | `drop` の源の `handover = true` |
| `schemas/` | `cpt.handover-1`、`cpt.handover-plan-1` |
| README | 「ライフサイクル」に期限と引き渡しを足す |

引き渡しを `projects/` 側に置くことも考えました。しかし、印の確かめ・フィルタ・監査ログへの記録・任せる判断はどれも中核の仕組みです。外に置くと、中核の内部を読むか、同じ判定をもう1つ作ることになるので、中核に置きます。その代わり、宛先の種類（フォルダ以外、たとえばクラウドストレージ）を増やすときは中核に書かず、コマンド・ワーカー契約（`cpt.handover-put/1` のような形）の拡張として足します。

## テスト（文で表すもの）

- `a_compartment_past_its_until_refuses_every_session`
- `an_agreement_stops_when_either_compartment_expires`
- `turning_the_clock_back_does_not_reopen_an_expired_compartment`
- `a_rule_may_shorten_until_and_only_the_person_extends_it`
- `a_rule_made_compartment_carries_an_until_within_until_max`
- `the_agenda_shows_a_compartment_until_as_expires`
- `tick_closes_an_expired_compartment_only_with_a_close_rule`
- `handover_refuses_a_file_marked_by_another_compartment`
- `handover_never_packs_secrets_memory_or_transcripts`
- `handover_to_a_path_inside_the_tree_is_refused`
- `a_handover_rule_needs_its_keys_to_agree`
- `verify_finds_a_file_changed_after_pack`
- `a_drop_source_refuses_a_bundle_whose_manifest_does_not_match`
- `end_handover_closes_only_after_the_last_bundle_covers_out`

許すことと断ることの両方を確かめます。

## 決めていないこと

- **抜粋した監査ログの証明力。** 抜粋の行だけでは、ハッシュの鎖を受け取った側で検証できません（間の行が無いため）。今の案では、証明は送った側のログに残る manifest の SHA-256 が担います。受け取った側だけで検証できるようにするなら、抜粋と一緒に封印の情報と、間の行のハッシュだけを並べた列を渡す方法があります。大きさとの兼ね合いで決めます。
- **`end` を変えることは「締める」か。** `close` を `handover` に変えると、渡すことが増えます。ただし宛先は別に人がラベルに書くので、ここでは締める扱いにしています。迷うなら、`end` の変更はすべて人の操作にします。
- **期限切れの日の扱い。** 日付が変わった瞬間に、動いているセッションのツール呼び出しを断る今の案で、実際の作業に支障が無いか。必要なら `grace = "1d"`（閉じる前の、読むだけの猶予）を足します。
- **引き渡しのあとのデータ。** 束を置いたあと `cpt close --delete-data` まで進めるかどうかは、今は `close` の規則の `delete_data` に任せています。引き渡しの記録が無いまま `--delete-data` を規則で行うことを、パックで禁じられるようにするかを決めます。
