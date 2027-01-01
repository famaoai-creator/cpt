---
type: design-note
state: implemented
checked: 2027-01-01
---
# コンパートメントのバックアップと復元（構想）

> 設計の記録です。仕様ではありません。現在の仕様は [期限・引き渡し・バックアップ・復元](../../reference/lifecycle.md)、残りの予定は [ロードマップ](../roadmap.md) にあります。

この文書は構想です。共通の下回り（`src/bundle.rs`）、バックアップ（1〜4、[バックアップ](../../reference/lifecycle.md#backup)）、復元（5、同じ文書の「復元」）を実装しました。構想と違うところは、最後の「実装では」に書いています。

実装のあとで変わった点：本文で「人だけ」と書いた操作のうち、宛先と申告を書くこと（ラベルを広げる変更）は `what = ["widen"]` の `label` 規則に、`--replace` の復元（閉じたコンパートメントの開き直しを含む）は `what = ["replace"]` の `restore` 規則に任せられます。人だけで残るのは `cpt audit restore` です（[開発ポリシー](../../development-policy.md)の2）。

- **バックアップ**：コンパートメントの中身を、あとで戻せる形でツリーの外へ写す。
- **復元**：写したものを、今の状態と矛盾しない形でツリーへ戻す。

引き渡し（[期限と引き渡し](compartment-expiry-handover-concept.md)の2）と同じく、新しい「人だけの操作」は増やしません（[開発ポリシー](../../development-policy.md)の2）。中核には、どのツールにも当てはまる一般的な仕組みだけを足します。暗号化やクラウドストレージのようなツール固有のものは、拡張の入口から足します。

## なぜ要るか

- 今の cpt には、ディスクの故障、誤った削除、マシンの移行に備える仕組みがありません。監査ログには封印と刈り込み（`cpt audit prune`）がありますが、ツリーの中にあるだけです。ログの先頭のハッシュを「どこか別の場所に控えておけば」改ざんが分かる、と `src/audit.rs` に書いてありますが、その控えを作る道具もありません。
- 引き渡しの束（`cpt handover pack`）を代わりに使うことはできません。束は**相手に見せてよいもの**だけを入れます（他のコンパートメントの印が付いたファイル、秘密、エージェントの記憶、会話の記録は入らない）。バックアップは**自分のための**写しなので、範囲が違います。

## 引き渡しとの関係：共通の下回り（`bundle`）

引き渡しとバックアップは、「中身を選ぶ・目録を作る・壊れない書き方で置く・あとで照らす・監査ログに残す」の下回りが同じです。同じ処理を二か所に書かないため、引き渡しの実装（`src/handover.rs`）から下回りを切り出し、両方が使う一つのモジュールにします。

| 下回り（`src/bundle.rs`、新） | 今の置き場所 | 引き渡し | バックアップ |
|---|---|---|---|
| 目録（`files[{path,size,sha256}]`、各部分のダイジェスト） | `handover.rs` の `Entry`、`out_digest` | そのまま | そのまま。部分（下記）ごとに分ける |
| 書き方（一時フォルダに作ってから名前を変える。計画の SHA-256 と照らし直す） | `handover::pack` | そのまま | そのまま |
| 検証（欠け・変更・余分。送った側の監査ログとの照合） | `handover::verify` | そのまま | 復元の前に必ず通す |
| 列挙 | `life::plain_files` | そのまま | そのまま |
| 監査ログに残す（束の id、manifest の SHA-256、判定者） | `handover-pack` の行 | そのまま | `backup` の行 |
| 受け取りの検査（検証してから、目録にあるものだけ置く） | `intake.rs` の `handover = true` | そのまま | 復元の取り込みに使う |

違うのは、上に載る判断です。

| | 引き渡し | バックアップ |
|---|---|---|
| 相手 | 他人（顧客、監査人、別のツリー） | 自分（同じ持ち主） |
| 他のコンパートメントの印が付いたもの | 入れない（`cpt release` が先） | 契約が許せば入れる。破棄が届くように分けて置く（下記の3） |
| フィルタの `send` の段 | 通す | 通さない（外へ見せるのではない）。代わりに宛先は人だけが書く |
| 秘密・記憶・会話の記録 | 入れない | 秘密は入れない（名前の一覧だけ）。記憶と会話の記録は、ラベルで選べば入れる |
| 戻り道 | 相手の intake（一方向） | `cpt restore`（同じツリー、または移行先のツリー） |

manifest の形も共通にします。`cpt.bundle/1` を土台にして、`kind`（`handover` / `backup`）と、種類ごとの欄を足します。今の `cpt.handover/1` は読めるままにします（`verify` が両方を受け付ける）。

## 1. バックアップ（`cpt backup`）

### 宛先はラベルに書く

データをツリーの外へ出す先を増やすのは「ラベルの許可を広げること」なので、引き渡しの宛先と同じく人が書きます。

```toml
# company-c/.label.toml
[backup.nas]
path = "/Volumes/nas/cpt-backup/company-c"   # 管理対象外の絶対パス（引き渡しと同じ検査）
include = ["inbox", "work", "out", "defs", "knowledge", "agenda"]   # 既定は label を含むすべての領域
memory = false        # エージェントの記憶と会話の記録も写すか（既定 false）
every = "1d"          # tick が作る間隔（書かなければ、人か規則が作るときだけ）
keep = 14             # この宛先に残す世代の数（古いものから消す）
```

- `path` の検査は引き渡しと同じ関数を使います（ツリーの外、`..` なし、絶対パス）。
- **ラベル（`.label.toml`）は必ず入れます。** 復元したときに、どの許可で動いていたかが分からなくなるためです。
- **秘密は入れません。** OS の鍵束（`src/secrets.rs`）にあり、写すと鍵束の外に平文が出るからです。名前の一覧だけを manifest に書き、復元のあとで人がもう一度入れます（`cpt secret set`）。
- **監査ログはコンパートメントのバックアップに入れません。** ツリー全体で一本の鎖なので、別に写します（下記の4）。

### 作る

```sh
cpt backup plan company-c nas     # 何が入るか、どの契約の情報を含むか（JSON: cpt.backup-plan/1）
cpt backup pack company-c nas     # 世代を作って宛先に置く（任せる判断 backup）
cpt backup verify <世代のフォルダ>  # 引き渡しの verify と同じ関数
cpt backup list [company-c]       # 作った世代の台帳（監査ログから）
```

```
company-c-20270331-b3/
├─ manifest.json            cpt.bundle/1（kind = backup）：コンパートメント、宛先、時刻、判定者、
│                           部分ごとの目録とダイジェスト、秘密の名前、作ったときの監査ログの先頭
├─ own/                     このコンパートメントだけの情報（label、inbox、work、out、…）
├─ agreements/<契約>/        その契約の印が付いたファイル（下記の3）
└─ memory/                  memory = true のとき、エージェントの記憶と会話の記録
```

- **作ったときの監査ログの先頭（行の番号とハッシュ）を manifest に書きます。** これが、復元のときに「この世代のあとに何が起きたか」を監査ログから読む起点になります。
- **増分は作りません（最初は）。** 世代はそれぞれ完全な写しです。前の世代と同じ SHA-256 のファイルは、同じ宛先の中ならハードリンクで置いて場所を節約します（できなければ写す）。（ハードリンクは未実装。`bundle::write` は毎回すべて写します）
- 記録：`backup`（id、コンパートメント、宛先、manifest の SHA-256、ファイル数、含む契約の一覧、判定者）。

### 宛先の種類を増やすとき

中核が書くのは、ふつうのフォルダだけです。暗号化（age など）、クラウドストレージ、restic のようなバックアップ道具への受け渡しは、中核に書かず、ワーカー契約 `cpt.bundle-put/1` として拡張で足します。引き渡しの「フォルダ以外の宛先」と同じ契約にします。

- 契約の操作は `put`（世代を置く）、`list`（置いてある世代）、`get`（世代を取り出す）、`remove-part`（世代の一部分を消す。下記の3で使う）の4つです。
- `remove-part` を持たない拡張には、契約の情報を含む世代を置けません（破棄が届かないため）。

## 2. 任せる判断 `backup` と tick

```toml
[[rule]]
decision = "backup"
compartment = "company-c"
to = "nas"
mode = "shadow"
```

- `DELEGABLE` に `backup` を足します。引き渡しと違い、相手に見せるものではないので、鍵（`keys`）は求めません（書けば使える）。
- Cedar の `context` には `to`、`include`、`memory`、`files`（数）、`agreements`（含む契約の数）、`claimed`（申告で入れる契約の数）、`owner_consent`（含む契約すべてに持ち主の `backup = true` があるか）を渡します。
- ラベルに `every` があれば、`cpt autonomy tick` が、最後の世代から `every` 経った宛先で `backup` の規則に判断させます。規則が無ければ何もしません（知らせもしない。バックアップは人の都合で作ってよい）。
- 古い世代を消すこと（`keep`）は、狭める向きの変更なので規則でもできます。消すたびに監査ログに残します。
- セッションの中からは作れません（人の操作と規則の判定だけ）。
- 統制パックに `close_requires_backup = true` を足せるようにします。**最後の世代が今の中身を含んでいないとき、規則による `cpt close --delete-data` を断ります**。引き渡しの `close_requires_handover` と同じ作りで、Cedar では `context.backed_up` を見る `forbid` と同じ意味です。

## 3. 他のコンパートメントの情報（契約の印）

バックアップの難しいところは、契約で見せてもらった情報（`derived_from` の印が付いたファイル、それを読んだエージェントの記憶と会話）が、ツリーの外の写しに残ることです。今の cpt では、契約が終わると `cpt agreement dispose` で持っているものを消せます（`src/dispose.rs`）。写しが外にあると、その破棄が届きません。

- **入れてよいことの根拠は、読む側の人の申告で足ります。** 組織で NDA を結んでも、cpt のランタイムは個人ごとに動き、守られたかどうかは監査ログで後から確かめる作りです。そこで、相手の契約の縛り（「複製してよいか」）は、持ち主が前もって cpt に書くことまでは求めず、読む側の人が「この契約ではバックアップしてよい」と申告すれば入れます。申告は記録に残り、後から検査できます。

  ```toml
  # 読む側の company-c/.label.toml
  [backup.nas.claims]
  acme-nda = "NDA 第5条：社内の保管設備への複製は可"   # 契約の id = 根拠（人が書く文）
  ```

  - 申告はラベルの `[backup.<名前>.claims]` に人が書きます。外へ出すものを増やす変更なので、宛先と同じく人だけが書き、規則・エージェント・プログラムからは提案になります（今の `cpt label set` と提案の仕組みのまま）。
  - 世代を作るたびに、含めた契約ごとに申告の文とその SHA-256 を `backup` の行に残します。持ち主から問い合わせがあれば、`cpt backup list` と監査ログで「いつ、誰の申告で、どの世代に入れたか」を示せます。
  - 持ち主が契約に `backup = true` を書いていれば、申告は要りません（持ち主の事前の同意）。持ち主が `backup = false` と書いていれば、申告があっても入れません（持ち主のはっきりした禁止が勝つ）。どちらも書いていなければ、申告で決まります。
  - 申告の無い契約の情報は、引き渡しと同じく入れず、`plan` の `refused` に理由と一緒に出します。
  - 組織として申告を認めないなら、統制パックに `backup_requires_owner_consent = true` を書きます。規則が作る世代では、持ち主の `backup = true` が無い契約の情報を入れません。Cedar では `context.owner_consent` を見る `forbid` と同じ意味です。
  - 申告で入れても、破棄は下のとおり必ず届かせます。申告は「持ってよい」ことの根拠で、契約が終わったあとまで持つことの根拠にはなりません。
- **契約ごとに分けて置きます**（`agreements/<契約>/`）。manifest は部分ごとに目録とダイジェストを持つので、一つの部分を消しても残りは検証できます。
- **破棄はバックアップにも届かせます。** `dispose::holdings` は、監査ログの `backup` の行から、その契約の情報を含む世代を数えて出します。`dispose` は、ツリーの中を消したあと、それぞれの世代から `agreements/<契約>/` を消し（拡張の宛先なら `remove-part`）、監査ログに `backup-part-removed` を残します。届かなかった世代（宛先が外れている、拡張が答えない）は `cpt queue` に出し、次の tick でもう一度試みます。破棄は「全部届いた」ときに完了と記録します。
- 消した部分を `verify` は「欠け」ではなく「破棄済み」と読みます（監査ログの `backup-part-removed` と照らす）。

## 4. 監査ログのバックアップ（`cpt backup audit`）

監査ログはツリー全体で一本の鎖なので、コンパートメントとは別に写します。

```sh
cpt backup audit nas     # <config>/backup.toml に人が書いた宛先へ
```

- **封印済みの区切り（`.cpt/audit/seg-*.jsonl`）は二度と変わらないので、まだ写していないものだけを写します。** 封印の一覧（`seals.jsonl`）と、開いている区切りの写し、そのときの先頭（行の番号とハッシュ）を置きます。
- これがそのまま、`src/audit.rs` に書いてある「先頭のハッシュを別の場所に控える」ことになります。ツリーの中のログが一貫して書き換えられても、控えと照らせば分かります（`cpt audit verify --against <宛先>`）。
- 宛先は、運用者の設定（`<config>/backup.toml`。`autonomy.toml` と同じく人が管理するファイル）に人が書きます。ツリー全体のものなので、ラベルには書きません。判断 `backup` の規則で、`prune` と同じく `compartment = "*"` として任せられます。

## 5. 復元（`cpt restore`）

復元は、状態を巻き戻す操作です。cpt は時刻と監査ログを「戻らないもの」として使っているので、**巻き戻すのはファイルだけ**にし、事実の記録（監査ログ）と時刻は戻しません。

### 守ること

1. **監査ログは戻しません。** 復元は、監査ログの末尾に `restore`（世代の id、manifest の SHA-256、戻したファイルの一覧、判定者）を足すことで記録します。古い鎖で上書きすると、その後に起きた引き渡し・受領・契約の終了・破棄が消えるからです。
2. **時計は戻りません。** `clock::today` は監査ログの最後の日付より前にならないので、復元のあとも今日のままです。世代のラベルにある `until` は、今日と比べ直します。期限の過ぎたラベルを戻せば、戻したとたんに期限切れか猶予です（期限を延ばすのは今までどおり人だけ）。
3. **破棄したものは戻しません。** 世代を作ったあとに `dispose` した契約の部分は、世代に残っていても戻しません（監査ログの `dispose` と照らす）。契約が終わっている部分も戻しません。
4. **印は付け直します。** 印（`derived_from`）は監査ログに「パスごと」に記録されています。戻したファイルには、manifest に書いた印を、戻した先のパスで監査ログに付け直します（`restore` の行に含める）。印の無いファイルとして戻ることはありません。
5. **秘密は戻しません。** 名前の一覧を出し、人がもう一度入れます。

### 3つの戻し方

```sh
cpt restore plan <世代> [--as <新しい名前>] [--missing]   # 何が戻るか、何が戻らないか（cpt.restore-plan/1）
cpt restore <世代> --as company-c-restored               # 新しいコンパートメントとして戻す
cpt restore <世代> --missing                             # 今のコンパートメントに、無いファイルだけ戻す
```

| 戻し方 | すること | 誰が |
|---|---|---|
| `--as <新しい名前>`（既定） | 新しいコンパートメントを作り、世代の中身を置く。今のコンパートメントには触らない。比べてから、人が要るものを移す | `new` と同じ（人、または `new` の規則）。契約は引き継がない（契約は持ち主と読む側の名前で結ばれるため。要るなら結び直す） |
| `--missing` | 今のコンパートメントに、無くなったファイルだけを戻す。ある同じ名前のファイルは上書きしない（違えば `name.restored-<世代>.ext` として隣に置く） | 判断 `restore` の規則で任せられる（広げない：今のラベルの許可のまま、無いものを足すだけ） |
| `--replace` | 今の中身を世代の中身に置き換える | 人だけ。今の中身は先に新しい世代として写してから置き換える（戻せる置き換えにする） |

- **閉じたコンパートメントを戻すことは、開き直すことです**。人だけの操作にします（広げる変更）。`--as` で別の名前として戻すのは、閉じたものを開き直すことにはならないので、上の表のとおりです。
- `out/` は今までどおり版で残る領域なので、`--missing` でも `--replace` でも、今ある版を上書きせず、無い版だけを足します。
- **動いているセッションがあれば断ります。** ラベルのロック（`label::lock`）の中で、セッションが無いことを確かめてから書きます。close・受け入れ・引き渡しと同じロックです。
- 戻すファイルは、`bundle` の検証に通ったものだけです。検証に通らない世代は戻さず、理由を出します。

### 別のツリーへ移す（マシンの移行）

新しいマシンのツリーへ移すときは、監査ログのバックアップ（4）を新しいツリーの監査ログとして置いてから、コンパートメントの世代を `--as` なしで戻します。

- 新しいツリーに監査ログがまだ無いときだけ、`cpt audit restore <宛先>` で監査ログを置けます（人だけ）。鎖を検証し、最後に `audit-restored`（元の先頭、宛先、判定者）を足します。**すでに監査ログのあるツリーには置けません**（鎖を二本にしない）。
- 監査ログのバックアップより後に起きたこと（元のマシンで最後に写したあとの行）は失われます。`audit-restored` の行に「この先頭までしか無い」と書くので、欠けがあることは記録に残ります。

## 足すもの（まとめ）

| 置き場所 | 足すもの |
|---|---|
| `src/bundle.rs`（新） | 目録・書き方・検証・列挙。`handover.rs` から切り出す |
| `src/handover.rs` | `bundle` を使うように直す（振る舞いは変えない） |
| `src/backup.rs`（新） | plan / pack / verify / list / 世代の整理 / 監査ログの写し |
| `src/restore.rs`（新） | plan / `--as` / `--missing` / `--replace`。印の付け直し、破棄済みの除外 |
| `src/label.rs` | `[backup.<名前>]`（`path`、`include`、`memory`、`every`、`keep`、`claims`）と検査。宛先や申告を足す・変えるのは広げる変更 |
| `src/agreement.rs` | `backup = true` / `false`（持ち主が書く。書かなければ読む側の申告で決まる） |
| `src/dispose.rs` | `holdings` に世代を数え、`dispose` で世代の契約の部分を消す |
| `src/autonomy.rs`（判断の一覧 `DELEGABLE`、`OPT_IN` の `restore`・`replace`）、`src/autonomy/policy.rs`・`src/autonomy/load.rs`（パックの `close_requires_backup`）、`src/autonomy/kernel.rs`（その判定）、`src/cli/backup.rs` の `backups_tick`（tick の `every`） | 判断 `backup` と `restore`、tick の `every`、パックの `close_requires_backup` |
| `src/cedar.rs`、`schemas/cpt-decisions.cedarschema` | `backup`・`restore` の `context`、`close` の `context.backed_up` |
| `schemas/` | `cpt.bundle-1`、`cpt.backup-plan-1`、`cpt.restore-plan-1`、`cpt.bundle-put-1`（ワーカー契約） |
| 仕様の文書 | [ライフサイクル](../../reference/lifecycle.md#lifecycle)にバックアップと復元を足す |
| `docs/formal` | 下の「形式モデル」の表のとおり |

## 形式モデル（`docs/formal`）

| モデル | 直す・足すこと | 確かめる性質 |
|---|---|---|
| 新しく：autonomy/A12（世代と破棄） | 明示状態の検査で、`backup pack`・`dispose`・`restore`・契約の終わりが並行に動く | 破棄が完了と記録されたあと、その契約の情報はどの世代にもツリーにも無い。復元は破棄済みのものを戻さない。破棄と同時に作った世代にも残らない（作る側が契約の状態をロックの中で読み直す） |
| 新しく：autonomy/A13（復元とセッション） | 復元・セッションの起動・close・受け入れが並行に動く | 動いているセッションのあるコンパートメントは書き換えない。`--replace` の前の写しが必ずある。閉じたコンパートメントを規則が開かない |
| boundaries/C8（期限の時刻） | 復元を足す | 復元のあとも `clock::today` は戻らず、期限切れ・猶予から戻らない |
| audit（監査ログ） | `cpt audit restore` を足す | 監査ログのあるツリーには置けない。置いたあとも鎖が切れない |
| autonomy/A2（パックは締めるだけ） | `close_requires_backup`、`backup_requires_owner_consent` | パックを足しても、規則に許すことは増えない |
| autonomy/A3（人だけの操作） | 宛先と申告を書くこと、`--replace`、閉じたものの開き直し、`cpt audit restore` | 規則・エージェント・プログラムからは、提案にしかならない |

## テスト（文で表すもの）

- `the_handover_bundle_and_a_backup_share_one_manifest_and_verify`
- `a_backup_never_holds_secrets_only_their_names`
- `a_backup_leaves_out_an_agreements_information_without_a_claim_or_the_owners_consent`
- `a_persons_claim_lets_an_agreements_information_into_a_backup_and_is_recorded`
- `the_owners_backup_false_wins_over_a_claim`
- `backup_requires_owner_consent_makes_a_rule_ignore_claims`
- `a_rule_cannot_add_a_claim_only_propose_it`
- `disposing_an_agreement_removes_its_part_from_every_backup`
- `dispose_is_complete_only_when_every_backup_was_reached`
- `verify_reads_a_removed_part_as_disposed_not_missing`
- `a_backup_to_a_path_inside_the_tree_is_refused`
- `tick_backs_up_every_day_only_with_a_backup_rule`
- `restore_never_rewrites_the_audit_log`
- `restore_does_not_bring_back_what_was_disposed`
- `a_restored_file_carries_its_origin_again`
- `restoring_an_expired_label_leaves_the_compartment_expired`
- `restore_missing_never_overwrites_and_places_a_differing_file_beside`
- `restore_replace_is_the_persons_and_backs_up_first`
- `restore_refuses_while_a_session_runs`
- `a_rule_never_reopens_a_closed_compartment_by_restore`
- `audit_restore_refuses_a_tree_that_has_a_log`
- `close_requires_backup_refuses_a_rule_deleting_data_without_a_current_backup`

許すことと断ることの両方を確かめます。

## 決めたこと

- **契約の情報をバックアップに入れる条件：読む側の人の申告でよい。** 組織で NDA を結んでも、ランタイムは個人ごとに動き、後からの検査に頼る作りなので、それと揃えます。持ち主の事前の同意（`backup = true`）までは求めず、申告を記録して後から検査できるようにします（上の3）。持ち主のはっきりした禁止（`backup = false`）と、統制パックの `backup_requires_owner_consent` で締められます。
- **既定の戻し方：提案のまま。** `--as`（新しいコンパートメントとして戻し、今のものに触らない）を既定にし、`--missing` を規則で任せられるようにします。`--replace` は人だけです。
- **エージェントの記憶と会話の記録：提案のまま。** 既定では入れず、ラベルの `memory = true` で入れます。入れるときは、契約の情報を含む部分を契約ごとに分けて置きます。
- **暗号化：提案のまま。** 中核はふつうのフォルダだけを書き、暗号化やクラウドは拡張（`cpt.bundle-put/1`）で足します。
- **作る順：提案のまま。** `bundle` の切り出し（振る舞いを変えない）、バックアップと監査ログの写し、復元の3つの PR です。

実装では（`bundle` の切り出し）：
- 目録の項目（`Entry`）、書き方（`bundle::write`：一時フォルダに書き、計画の SHA-256 と照らし直してから名前を変える）、確かめ方（`bundle::check`：欠け・変更・余分）、フォルダのダイジェスト（`bundle::digest`）、ツリーの外かどうか（`bundle::outside`）、宛先の検査（`bundle::check_place`）を `src/bundle.rs` に移しました。`handover.rs` はそれを使うだけになりました。
- 宛先の名前の検査は、開発ポリシーのとおり `cpt::name::check` を使うようにしました。先頭の `-`・`_`、64文字以上、Windows の機器名は通らなくなります（[引き渡し](../../reference/lifecycle.md#handover)に書きました）。
- manifest の形（`cpt.handover/1`）は変えていません。`cpt.bundle/1` は、バックアップを足すときに定めます。

実装では（バックアップ）：
- manifest は `cpt.bundle/1` を別に作らず、`cpt.backup/1`（`kind = "backup"`）にしました。下回りは `bundle` で共通なので、形を一つにまとめる必要が出たときに足します。
- `memory`（エージェントの記憶と会話の記録）は、記憶の PR で入れるようにしました（下の「実装では（記憶）」）。
- 判断 `backup` は鍵（`keys`）を取りません。相手に見せるものではないためです。
- 2つ以上の契約の情報を持つファイルは入れません。どちらの破棄でも、そのファイルだけを消せないためです。
- 破棄が届かなかった世代（宛先がいま無い）は、`cpt agreement dispose` と tick の結果の `backups.unreached` に出し、次の dispose でもう一度試みます。`cpt queue` には置いていません。
- 監査ログの写しは、`compartment = "*"` の `backup` の規則があるとき、tick が1日1回行います。写した先に `head.json`（行の数と先頭のハッシュ）を置きます。控えとの照合は `cpt audit verify --against <宛先>` で、写しの最後の行と封印をツリーのログと照らします。次の写しは、前の写しから続いていないログで写しを上書きしません。
- 宛先の種類を増やすワーカー契約（`cpt.bundle-put/1`）は、あとの PR で足しました（下の「実装では（拡張の宛先）」）。
- 形式モデルは A12（世代づくりと破棄）を足し、A2 にパックの `close_requires_backup` と `backup_requires_owner_consent` を足しました。A12 は、世代づくりと破棄がともにラベルのロックを取り、世代づくりがロックの中で契約を読み直す形で成り立ちます。ロックが無い版、読み直さない版では反例が出ます。A13（復元）は復元と一緒に足します。

実装では（復元）：
- 戻し方を書かずに `cpt restore <世代>` とすると、`--as <世代の名前>`（新しいコンパートメント）になります。
- `--as` で別の名前に戻すとき、契約の情報は入れません（契約は名前で結ばれるため）。同じ名前（ツリーにまだ無いとき。新しいツリーへの移行）なら、契約が有効なかぎり戻します。
- 破棄したかどうかは、世代を作ったあとの監査ログの `dispose` の行で見ます。ツリーの中に消すものが無い破棄も分かるように、`cpt agreement dispose` が、消す前に `dispose` の行（`event = "dispose"`）を一つ残すようにしました。ファイルごとの行は今までどおりです。
- ラベルの状態に `restoring` を足しました。`--replace` と `--as` は、ラベルのロックの中でセッションを確かめ、`restoring` にしてからもう一度確かめます（close の `closing` と同じ手順。形式モデル A13）。`--replace` が途中で止まったら、もう一度 `--replace` を実行すれば続きから戻せます。
- `--missing` は、ファイルを一時の名前で丸ごと書いてから、何も無いときだけ一手で（ハードリンクで）置きます。そのあいだにセッションが書いたものは上書きしません（A13）。
- `--replace` は、世代の宛先（`[backup.<名前>]`）へ今の中身を先に写します。今のラベルにその宛先が無いとき、または先に写す世代に入らないもの（申告の無い契約の情報など）を消すことになるときは断ります。先に写した世代は、宛先の `keep` で古いものを消しません（戻そうとしている世代を残すため。次のバックアップで整理します）。
- コンパートメントの中で、リンクでフォルダの外へ出る場所には書きません。
- 印の付け直しは、契約ごとに `write` の行（`derived_from` つき、`event = "restored"`）を、ファイルを置く前に足します。そのあと置けなかったファイル（その間に現れたもの）にも印は残ります。印は多く付く向きにだけずれます。
- 形式モデルは、A13 を足し、A3 の人だけの操作に `cpt restore --replace` と `cpt audit restore` を足しました（今の A3 では、規則に任せられるようになった `--replace` は外れています）。C8（期限の時刻）と監査ログのモデルは直していません。復元は時計を進めも戻しもせず（`clock::today` は監査ログの最後の日付より前にならない）、`cpt audit restore` は監査ログの無いツリーにしか置けないので、どちらも状態の競合ではなく1回の判定として `tests/restore.rs` で確かめています。

実装では（記憶）：
- 入れる場所は adapter が決めます。`cpt_adapter::Describe` に `memory`（エージェントのフォルダからの相対パス。`/` で終わればフォルダ）を足し、Claude Code は `projects/`、Codex は `sessions/` と `history.jsonl` を示します。ほかの組み込みの adapter と、`memory` を書かない WebAssembly の adapter は何も示さず、その記憶は入りません。サインインや設定はどの adapter も示さないので入りません。
- 契約の情報を含むかは、破棄の一覧（`dispose::holdings`）と同じ見つけ方です。その契約を取り込んだ会話の記録と、印の付いた記憶のファイルを `agreements/<契約>/memory/…` に置きます。どのセッションのものとも言えない記憶は、コンパートメントのセッションが一度も他の情報を取り込んでいないときだけ入れます。取り込んだことがあれば、破棄で見つけられないので `refused` に出します。
- 「バックアップ済み」（`covers`）はラベルと領域だけで決めます。記憶の一部が入らなくても、領域がすべて入っていればバックアップ済みです。
- 戻すときは、戻す先のコンパートメントのエージェントのフォルダへ、無いファイルだけを足します。記憶は `--replace` でも上書きしません（動いていないセッションの記憶でも、置き換えると印の付いた中身と印が合わなくなるため）。
- 形式モデルは足していません。記憶の写しは領域の写しと同じロックと読み直しの中で作るので、A12・A13 の形は変わりません。

実装では（拡張の宛先）：
- 契約の操作は、`put`（世代を運ぶ）と `remove`（契約の部分、または世代全体を消す）の2つにしました。構想の `list` と `get` は入れていません。戻すときは、ワーカーの道具で世代をふつうのフォルダに取り出してから `cpt restore` を使います。ワーカーはどれも `remove` を持つので、「`remove-part` を持たない拡張には契約の情報を置けない」という区別は要らなくなりました。
- ワーカーは運用者の `<config>/backup.toml` の `[put.<名前>]` に書きます（`command` は絶対パス、`sha256` は必須、`env` は `CPT_PUT_*` などの設定だけ、`timeout_secs` は最大 3600）。ラベルの宛先は `put = "<名前>"` で選び、足す・変えるのはラベルを広げる変更です。`backup.toml` は `cpt ext` が見る運用者のファイルに加えました。
- 世代はまずふつうのフォルダ（`path`）に書き、そのあとラベルのロックの中でワーカーに渡します。渡す前に `backup-put` を、答えのあとに `backup-put-done` を残します。ワーカーが ok と答えなければ、`cpt backup pack` はエラーで、その世代は「バックアップ済み」に数えません。
- 破棄は、`backup-put` の行から、ワーカーに渡した契約の部分を探します（世代のフォルダが `keep` で消えたあとも）。ワーカーが ok と答えてから `backup-put-part-removed` を残します。答えなければ `unreached` に出し、次の破棄でもう一度頼みます。そのため `cpt agreement dispose`（と tick の破棄）は、運用者のフォルダを受け取るようにしました。
- 宛先での世代の整理（`keep`）は、ワーカーに頼みません。宛先の保存期間は、そのストレージの仕組みで決めます。破棄はそのあとも頼むので、ワーカーは「無いものを消す」にも ok と答えます。
- Cedar の判断 `backup` の `context` に `put`（ワーカーの名前）を足しました。
- 同梱の例 `cpt-bundle-put-folder`（`adapters/bundle-put-folder/`）は、別のフォルダへ写します（一時の名前で丸ごと写してから名前を変える）。
- 形式モデルは [a14_bundle_put.py](../../formal/autonomy/a14_bundle_put.py) を足しました。ワーカーが持つ写しは、いつも監査ログが「渡して、まだ消していない」と言うものです。答えのあとで記録する版、確かめる前に消したと記録する版、ロックの外でワーカーを動かす版では反例が出ます。
