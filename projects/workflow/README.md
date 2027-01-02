# CPT Workflow

`cpt-workflow --help` で設定ファイルを用意する前に呼び出し形式を確認できます。

Rust 製の業務進行 CLI。CPT の内部ライブラリへの依存はなく、既存の CPT CLI と版付き JSON を使います。CPT は Work、成果物の証跡、提出と人による受理を管理します。Workflow は CPT の Work の版と実行試行を、cpt の store（拡張 `workflow`、Work のコンパートメントの範囲）の表で関連付けます。

## 実行

```sh
cargo build --locked --release -p cpt -p cpt-workflow --bins

# 運用者が用意するもの
# - CPT のコンパートメントと、許可済みの writer 役割
# - <config>/ext/workflow.toml の [cpt] scopes に、そのコンパートメント
cd /path/to/compartment
/path/to/cpt work open --goal "資料の要約を作成" --artifact work/summary.md
/path/to/cpt-workflow /path/to/cpt "$PWD" run w1 writer
/path/to/cpt work review w1
```

`run` は人が開いた Work を対象とし、レシピで管理する Work は既存の `cpt work run` で扱います。受理・差し戻し・却下は CPT のレビューで行います。差し戻した場合は同じ Work ID を `run` に渡すと、新しい版として実行されます。

- `status w1` は CPT の Work の状態、試行の参照、判明している run ID、`ask` の所要時間を返します。
- `stop w1` は試行の参照から監査上の起動を一意に特定し、CPT の停止処理を呼びます。
- `submit w1` は起動成功が記録済みの試行で提出を再開します。実行直後に取得した指紋と照合し、提出までの変更を検知します。
- 起動結果が不明な場合は同じ版を再送しません。`status` で監査上の起動を確認します。
- `run` は実行予約を確定する前に記録用のリースを取得します。取得失敗時は元の計画が残るので、store の復旧後に同じ `run` を実行できます。書き込みの応答だけが失われた場合はリースの期限切れ（最長1時間）を待ちます。
- `retry w1` は、成功が確認されないまま終わった試行（起動が落ちた、成果物が揃わなかった）を退役させ、同じ版をもう一度 `run` できるようにします。監査に起動が1件以上あり、すべて終了（`ended` か `aborted`）している場合だけです。実行中かもしれない起動や、監査に見つからない起動は退役させません。監査で確かめた試行が、退役させる時点の試行と同じ参照であることも確かめます（2つの `retry` が同時に走り、片方が退役させた後に始まった新しい試行を、もう片方が古い試行の監査で退役させることはありません）。退役した試行は `retired_attempts` に run ID ごと残ります。

表は cpt が管理し、セッションからは読み書きできません。Work の本文、モデル応答、成果物本体は Workflow の表に保存せず、CPT 側の管理下に置きます。以前のジャーナル（`<operator-db>` の引数、設定の `journal`）は使いません。渡すと名前を挙げて断ります。CPT コマンドは運用者が指定した信頼済みバイナリの絶対パスで実行します。

## 性能

試行のキーはコンパートメントのパス、Work ID、版です。起動中も提出中もトランザクションを保持しません。cpt の store の1回のトランザクションで、読んだ状態がまだ同じであること（試行の段階、前工程の数）を確かめてから書きます。前工程は追加されるだけなので、数が同じなら同じ組です。途中で変わっていれば何も残さず、計画し直すよう答えます。成果物の指紋は CPT がストリーミングで計算します。起動応答を失った場合は、`cpt sessions --ref` でコンパートメントと参照に一致する起動を監査索引から取得します。状態と停止記録は監査上の情報です。起動が見つからない場合も、元の試行を自動で再送しません。

## 業務承認が必要な実行

`plan <work-id> <role>` は起動前に試行の参照と依頼の SHA-256 を返します。計画後の `run` は、役割と依頼が保存済みの計画と一致する場合にその試行を使います。[CPT Control](../control/README.md) に承認を登録すると、CPT の gate が起動時にも照合します。

## 検索したノートの版を指定する

```sh
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" search '契約更新手続き'
cpt-workflow "$CPT" "$COMPARTMENT_DIR" plan w1 writer --knowledge team note.md "$SHA256"
cpt-workflow "$CPT" "$COMPARTMENT_DIR" run w1 writer --knowledge team note.md "$SHA256"
```

`--knowledge` を省略した場合は従来の実行です。指定する場合は検索結果の `compartment`、`note`、`sha256` をそのまま渡します。CPT のセッション MCP を利用できる役割を選びます。シェルが無効でも使えます。旧版 CPT では従来の Unix 上の Claude Code 管理シェルが必要です。

ノートを読むプログラムは、提供する側（[projects/knowledge](../knowledge/README.md)「ほかのプログラムに提供する」）に任せられます。sha256 で固定したものだけが動きます。

```toml
# ext/workflow.toml
folder = "/absolute/tree/company-a"

[cpt]
scopes = ["company-a"]

[cpt.uses.read-note]
contract = "cpt.knowledge-read/1"
need = "optional"          # --knowledge を付けた実行には要る。付けない実行はそのまま動く
```

この宣言が無ければ、今までどおり次の設定で決まります。`knowledge_cli` と両方あるとエラーです。

`cpt-knowledge` を別の場所に置く場合は、CPT 設定ディレクトリの `ext/workflow.toml` に絶対パスを設定します。ファイルを変更した場合は、運用者端末で `cpt ext accept` を実行します。

```toml
knowledge_cli = "/opt/cpt-tools/bin/cpt-knowledge"
```

この設定は位置引数による呼び出しと `--settings` の両方で有効です。フィールドを省略した場合は `cpt` の実体と同じディレクトリの `cpt-knowledge` を使います。設定済みの CLI を起動できない場合、知識を指定した実行はエラーになり、設定の修正箇所を表示します。

Workflow は対象 Work と版を取得し、CPT の知識取得でノートのアクセスと現行版を確認します。確認に失敗した場合は起動を予約しません。担当タスクには参照と SHA-256 を渡します。セッションが `knowledge_read` を呼ぶと、CPT は現行版と照合して一致時に本文を返します。Workflow は `facts.knowledge_reads` の所有者、名前、ハッシュと、由来と書き込みの記録を検査します。読み取り記録が欠けると実行は失敗します。既に書かれたファイルは残ります。受理された成果物で実際にノートを使ったことは、人が確認して `cpt-knowledge used` で記録します。Workflow の表と診断出力に本文は保存されません。直接引用が適切な場合は、担当セッションに[引用の書式](../knowledge/README.md)も伝えます。

## Kyberion の既存 WorkItem の引き継ぎ

`cpt-kyberion-migrate` はこのパッケージの独立バイナリです。Kyberion の `pnpm work list-items` と `list-leases` を読み、CPT 側には Work を登録します。旧案件を終了する判断は、Kyberion の所有者が行います。

```json
{
  "source_instance": "kyberion-pilot",
  "kyberion_root": "/path/to/kyberion",
  "pnpm": "/absolute/bin/pnpm",
  "cpt": "/absolute/bin/cpt",
  "managed_root": "/path/to/cpt/tree",
  "compartment_folder": "/path/to/cpt/tree/company-a",
  "compartment": "company-a",
  "scope": {
    "tenant_slug": "tenant-a",
    "organization_id": "organization-a",
    "project_id": "project-a"
  },
  "items": [
    {
      "item_id": "WI-example",
      "artifact": "work/report.md",
      "acceptance": ["数値の根拠が記載されているか"]
    }
  ]
}
```

```sh
cpt-kyberion-migrate preview mapping.json
cpt-kyberion-migrate apply mapping.json "$PLAN_SHA256"
```

対象は入力した WorkItem に限定します。移行できるのは、元のテナント・組織・プロジェクトを確認でき、Kyberion 側で archive 済みで、未解放のリースや実行の所有権、Mission・Task や他の WorkItem との依存関係が見つからない案件です。子や依存関係がある案件は Kyberion 側で扱います。

`apply` は元の一覧とリースを再取得し、配布先・元の版・受理条件を含む計画の SHA-256 が一致する場合に登録します。CPT は元の ID と版のハッシュを Work の開設イベントに残します。同じ計画を再実行すると既存の Work ID を返し、同じ管理ツリーの別コンパートメントや違う版への重複登録は拒否します。登録後の起動と受理は通常の CPT 手続きを通ります。移行済みの参照を他の管理ツリーに再登録しない運用と、元案件を再開する場合の調整は案件所有者が担います。

受理されたテキスト成果物は、[Connections の `draft-work`](../connections/README.md) から受理イベントに結び付けて送信下書きにできます。

## 前工程の成果物を引き継ぐ

```sh
cpt-workflow "$CPT" "$COMPARTMENT_DIR" depend w2 w1 0
cpt-workflow "$CPT" "$COMPARTMENT_DIR" status w2
```

`depend` は w2 が w1 の成果物 criterion 0 を必要とすることを記録します。依存関係は同じコンパートメント内で、後続 Work を計画する前に設定します。循環は登録できません。CPT が最大128件の前工程の証跡を一括で照合します。

後続 Work の計画と起動では、CPT が前工程の受理イベントと成果物の SHA-256 を検証します。後続の依頼ハッシュには、その入力の受理イベントと版が含まれます。前工程が再受理されたら、未起動の後続 Work を `plan` し直すことで新しい試行参照を得られます。旧参照の承認は新しい試行に引き継がれません。後続 Work の実行後、提出前にも入力を再照合します。

移行と同時に Operator の作業一覧へ登録するには、`mapping.json` に次の項目を加えます。先に Control で移行先プロジェクトを登録してください。プロジェクト ID の変更は明示的に指定でき、テナント・組織・CPT 管理ツリー・コンパートメントが一致することを確認します。

```json
{
  "control": {
    "executable": "/absolute/bin/cpt-control",
    "project": "target-project",
    "actor": "operator"
  }
}
```

移行計画は登録先もハッシュに含めます。CPT が Work を開いた後に Control への登録に失敗した場合は、同じ計画を再適用すると既存の Work ID と開設ハッシュを使って登録を続けます。別プロジェクトへの既存の紐付けは、登録先の競合として報告されます。

Kyberion のコードとデータが別ディレクトリにある場合は、`source_data_root` にデータルートの絶対パスを指定します。省略時は `kyberion_root` を使います。Work Coordination の台帳に名前空間がある場合は `source_namespace` を指定します。移行 CLI は設定されたデータルートと名前空間を読み取りに使い、両方をプレビューとそのハッシュに含めます。

データルートを指定するときは、そこに `package.json` が必要です（中身は `{}` でかまいません）。Kyberion は `package.json` の無い `KYBERION_ROOT` を黙って無視し、コードのチェックアウト側のデータを読むためです。移行 CLI はこの場合、読む前に断ります。CPT や Kyberion のコマンドが失敗したときは、CPT の `cpt.error/1`（無ければ標準エラーの最後の行）を理由として表示します。

`source_instance` は台帳ごとに異なる値を指定し、同じ台帳の配置を変えても維持します。CPT はこの値と WorkItem ID の組み合わせで移行済みの項目を特定します。登録済みの項目について成果物パスや受理条件を変えた計画は、再プレビューしても既存登録への上書きとして拒否されます。

## 成果物の自動点検と人によるレビュー

運用者は `<config>/ext/workflow.toml` の `[checks.<名前>]` に点検を登録できます。
`criterion` は Work の成果物条件の番号（0 始まり）、`schema` は点検プログラムが返す JSON のスキーマ、`human` は人が確認する問いです。
`program`（実行可能なファイル）、`definition`（エクスポート済みの定義）、`dependencies`（任意の補助ファイル）には、管理ツリーの外にある運用者管理の絶対パスを指定します。設定を変更したら `cpt ext accept` を実行します。
議事録用の設定と定義の取り出し方は [meeting-minutes キット](../../kits/meeting-minutes/README.md#workflow-から議事録を点検する) にあります。

```sh
cpt-workflow "$CPT" "$COMPARTMENT_DIR" check w1 minutes
cpt-workflow "$CPT" "$COMPARTMENT_DIR" review-check w1 minutes
"$CPT" work review w1
```

`check` は検査を実行して結果を記録し、`review-check` は現在の Work とファイルに対応する検査結果と、人が確認する問いを表示します。`passed` は指摘なし、`findings` は指摘あり、`incomplete` は現行の確認に使える結果がない状態です。成果物や検査に使う設定・ファイルを更新したら、改めて `check` を実行します。作業を受理・差し戻し・却下する人は、検査結果と成果物を確認したうえで `cpt work review` で判定します。

別の kit も同じ手順を使えます。検査プログラムは `<成果物のコピー> --format <定義のコピー>` を受け取り、標準出力に `schema`、`ok`、`findings` を持つ JSON を返します。終了コード 0 は合格、1 は指摘ありで、各指摘には短い規則 ID の `rule` と行番号（該当しなければ null）の `line` を含めます。Workflow は規則 ID と行番号を保存します。本文や検査プログラムの標準エラーを保存しません。

検査プログラムは運用者の権限で動くため、運用者が管理するものを登録します。成果物と定義は各 4 MiB、実行時間は 10 秒、標準出力は 1 MiB、指摘は 128 件までです。上限超過やプロトコル不整合は `incomplete` になります。検査結果は実行ファイル、定義、宣言済みの補助ファイルの内容に結び付きます。インタープリターなど実行環境の更新後は再検査してください。

## レビュー通知

`cpt-workflow --settings "$CPT" request-review w1` は、提出済み Work の通知を `cpt dialog` に登録します。同じ Work の版で再試行すると、キューに残っている通知の ID を返します。運用者は `ext/workflow.toml` の `[cpt].scopes` に対象コンパートメントを登録します。通知の表示には Operator の `questions` を、Work の判定には従来の `review` を使います。

## Kyberion のテナントをコンパートメントにする

```sh
cpt-kyberion-migrate tenants preview /path/to/kyberion /path/to/cpt/tree /absolute/bin/cpt
cpt-kyberion-migrate tenants apply   /path/to/kyberion /path/to/cpt/tree /absolute/bin/cpt "$PLAN_SHA256"
```

`knowledge/personal/tenants/*.json` の有効なテナント（`default` を除く）を、同じ名前のコンパートメントとして `cpt new` で作ります。計画は preview の SHA-256 で固定し、既にあるコンパートメントは触りません。

- **作る：** `cpt new` と同じく、端末の人か、方針の `new` の live な規則があるプログラムだけが作れます。
- **出してよい先（allow）：** テナントの `provider_attestations` で学習利用なし（`training_use = "none"`）と証明された LLM（いまは `claude`）と、`writer` 役割（シェルなし・接続なし・`work/` だけ書く）を足したラベルを、`cpt label propose` で案として出します。ラベルの `allow` を広げるのは人の判断なので、移行 CLI はラベルを書きません。人が `cpt queue` で `apply` と一語答えると適用されます。`cpt new` が作ったままでないラベル（すでに編集されたもの）には案を出しません。
- 証明の根拠（`basis`）と表示名は、案のラベルのコメントと理由に残ります。改行などの制御文字は空白に置き換え、コメントから設定の行が生まれないようにします。

## 予定業務の登録率と本人介入率

`cargo install --locked --path projects/workflow --bin cpt-work-coverage` で導入します。
会社ごとに、カレンダーや案件台帳から今回の対象を用意します。月次業務は月を含めて、毎回別の参照にします。
Work の登録時に `cpt work open` の `--ref` と `--source-sha256` に参照と元資料の SHA-256 を渡します。

その会社のコンパートメント内で、セッションの外から実行します。

```sh
echo '{"compartment":"company-a","expected":["board/2026-12","close/2026-12"]}' | cpt-work-coverage
```

入力は 1 MiB 以内、参照は重複なしで最大 10,000 件です。参照には英数字と `._:/-` を 1〜128 文字使えます。
出力は [cpt.work-coverage/1](schemas/cpt.work-coverage-1.schema.json) です。

- `coverage` は予定件数のうち同じ参照で Work が登録された割合です。`missing` は未登録の参照です。完了や AI による発見の有無は判定しません。
- `person_opened` は本人が登録した件数です。`intervened` は登録後に本人の Work 操作（納品や判定など）が一度でも記録された件数です。`intervention_share` はこの件数を登録済み件数で割ります。未完了も含みます。
- 割合は 0〜1 で、分母が 0 なら null です。本人の判定には監査上の `person:` を使います。口頭の指示や別の経路での介入は含みません。

実行ごとに対象会社の監査記録を先頭から読みます。期間は予定リストで決まります。
参照のない Work や保存期間外の記録とは照合できません。監査行が 4 MiB を超えた場合や読み取りエラー時は集計を中止します。

定期実行には `cpt-work-coverage --check < plan.json` を使います。未登録がある場合と予定が空の場合は JSON を出して終了コード 3 を返します。通常は集計成功で 0、入力や取得の失敗で 1、引数や呼び出し方の誤りで 2 です。

- `intervened_refs` は登録後に本人が操作した予定業務の参照一覧です。
- `unreferenced_work` はその会社の Work 全体で参照を持たない件数です。予定期間外も含み、未登録件数には加算しません。
- `work inventory`（応答上限 16 MiB）で Work がなければ監査走査を省きます。登録時のハッシュが一致しない場合や集計中に新しい Work を検出した場合は再実行してください。繰り返す場合は監査記録の保持範囲と整合性を確認してください。

## 会社ごとに業務の登録経路と受理状況を確認する

対象会社のフォルダで、セッションの外から次を実行します。予定リストは不要です。

```sh
cpt-work-coverage --summary company-a
cpt-work-coverage --lifecycle company-a
```

日々の確認には `--summary` を使います。個別の Work ID は出力しません。
`statuses` で未完了・納品済み・受理・却下の内訳を確認し、納品済みが多ければ `--lifecycle` で `status` が `delivered` の Work を確認します。
`handoff_attempted` は引き渡しを試みた件数、`person_after_open` は登録後に本人が操作した件数、`with_recorded_person` は投入・登録・登録後のいずれかに本人の操作がある件数です。それぞれ Work ごとに 1 回数えます。

`--lifecycle` で返る [cpt.work-lifecycle/1](schemas/cpt.work-lifecycle-1.schema.json) の `works` は Work ID ごとの一覧です。
各行には現在の状態、登録経路、本人が提案を採用したか、本人が登録したか、登録後に本人が操作したか、エージェントへの引き渡しを試みたかが入ります。引き渡しの失敗も試行に含みます。目標、本文、担当者名、ファイルパスは出しません。

`origins` は登録経路別の Work 件数です。1 件の提案が複数の Work を生んだ場合はそれぞれ数えます。

- `scout` は同じ会社で登録前に採用された提案と、取込先・内容の SHA-256 が一致する投入記録を一意に照合でき、Work のファイル名も一致したものです。候補が複数ある場合は Intake に含めます。
- `intake` はそれ以外の Intake 名義の登録です。他社から転送された場合、転送元の記録は読みません。
- `other` はそれ以外の登録です。本人の登録や、案件を通じた登録も含みます。

`accepted` は現在受理済みの件数です。受理が取り消された業務は除きます。
`accepted_without_recorded_person` はそのうち、照合できた `intake put`（Scout 提案の採用を含む）・Work 登録・登録後の Work 操作のいずれにも本人の記録がない件数です。
`share_of_accepted` はこの件数を受理済み件数で割り、受理が 0 件なら null を返します。
取込前の資料作成、外部での承認、保持期間外の操作などは見えません。この値だけでは AI が自律完了したかを判断できません。

走査前後で Work 一覧が変わった場合は再実行してください。保持中の投入先は同一会社で最大 10 万パスです。同じパスと内容で監査を経ずにファイルを置き直した場合は区別できません。サマリーも監査記録を走査します。

## 本人の介入を調べて AI に改善案を依頼する

`cpt-work-coverage --summary company-a` の `interventions` で、本人が関わった業務を操作別に集計します。
`--lifecycle company-a` では Work ごとの内訳も確認できます。ここまでは AI を呼びません。

| 操作の記録 | 確認する点 |
|---|---|
| `proposal_taken`、`item_put`、`manual_open` | 提案の採用、資料の投入、業務の登録に人手が必要だったか |
| `manual_handoff`、`extra_rounds` | 本人が引き渡しを開始したか、作業回数を追加したか |
| `evidence_or_check`、`manual_delivery` | 証跡の登録・受入条件の確認や納品を本人が行ったか |
| `review_accept`、`review_reject`、`review_rework`、`acceptance_withdrawn` | 本人が受理・却下・差し戻し・受理取消を行ったか |
| `after_handoff_error` | 直前の引き渡しにエラーがあり、その後に本人が操作したか |
| `other_person_action` | その他の本人による Work 操作 |

同じ操作を繰り返した場合も 1 Work につき種類ごとに 1 件です。複数の操作に該当するため、各件数の合計は業務数を超えることがあります。操作の順序だけでは本人が介入した動機は分かりません。

AI に仮説と改善案を依頼する場合は、対象会社のラベルに次のような役割を用意します。会社で許可された LLM 接続が必要です。

```toml
[role.advisor]
write = []
connections = []
shell = false
devices = []
subagents = false
skills = []
```

対象会社のフォルダで、セッションの外から実行します。

```sh
cpt-work-coverage --propose company-a advisor
```

監査記録から依頼文に入れるのは業務総数、本人が関わった業務数、操作別の件数です。目標、ID、メモ、エラー本文は含めません。通常のエージェント起動に伴う作業ディレクトリや設定などは別途エージェントに渡ります。読み取り専用でも所属先のファイルを読む権限は残ります。

出力は [cpt.intervention-advice/1](schemas/cpt.intervention-advice-1.schema.json) です。
`evidence` は集計結果です。`proposals` には観測した操作 `signal`、その操作を記録した業務数 `affected_work`、原因の仮説 `hypothesis`、試す変更 `experiment`、効果と撤回条件の確認方法 `measure` が最大 3 件入ります。本人の判断が必要な業務では判断材料の準備を改善対象にします。提案は未検証の文章で、権限変更・規則変更・自動実行には使いません。

`status` で結果を区別できます。

- `no_interventions` では介入記録がないため AI を呼ばず、`run` は null です。
- `no_safe_proposal` では AI が提案を見送りました。根拠が弱い場合などが該当します。
- `proposed` では 1〜3 件の提案を返します。`affected_work` は監査集計から付けます。同じ業務が複数の提案に含まれることがあります。

介入があれば新しいセッションで 1 ターン依頼します。実行ごとに LLM の利用料が発生し得ます。AI の応答前後で業務一覧に差がある場合や、AI の回答が不正、実行記録が不足、書き込み・拒否・他社参照・他社由来の記録がある場合は終了コード 1 で提案を返しません。集計だけを確認するには `--summary` を使います。

### 本人の訂正の一覧（`--corrections`）

本人が差し戻した（`rework`）・却下した（`reject`）・受理を取り消した（`retract`）記録を、監査ログから古い順に一覧にします。規則（`policy:`）、cpt 自身の確認（`cpt`）、確認役の助言は含めません。手順の改善は desk の `[improve]` の領分で、ここは中身（知識や定義）を直す材料です。

```sh
cpt-work-coverage --corrections company-a              # すべて
cpt-work-coverage --corrections company-a --after 812  # 監査ログの 812 行より後だけ
```

出力は [cpt.work-corrections/1](schemas/cpt.work-corrections-1.schema.json) です。1件ごとに Work、種類、監査ログの行、判定した人、開いたレシピとその sha256、コンソールのレビュー回（`inbox/reviews/<stem>--<work>--review-NNN.json` のファイル名）、メモの sha256 が入ります。メモ・引用・直した行の本文は入れません。読むのは、そのコンパートメントのセッション（キュレーター）が `work_show` と `inbox/reviews/` から読みます。

- レビュー回は、その回を取り込んだ後の、同じ Work の最初の訂正に付けます。最後の訂正の後に取り込んだ回（取り込みが遅れたもの）は最後の訂正に付けます。ほかのコンパートメントから回送された回は数えません。
- メモもレビュー回も無い訂正（案件の打ち切りなど）は、学ぶものが無いので出しません。
- 1回に 200 件までです。それより多ければ `truncated` が true になるので、最後の `audit_line` を `--after` に渡して続きを読みます。監査ログは対象のコンパートメントの行だけを読み、ほかのコンパートメントの行が混じれば終了コード 1 で何も返しません。

知識の工場のキット（`kits/knowledge-factory`）の `correction-flags.py` が、この一覧をキュレーターへの旗にします。

#### ほかのプログラムに提供する（`provide`）

旗を作るプログラムは、`cpt-work-coverage` の場所を知らずに、約束 `cpt.work-corrections-read/1` で頼めます（[ほかの拡張の機能を使う](../../docs/extending.md)）。例えば `ext/work-coverage.toml` に書き、`cpt ext accept` で受け入れます。

```toml
[cpt]
scopes = ["company-a"]

[cpt.provides."cpt.work-corrections-read/1"]
command = ["/opt/cpt/cpt-work-coverage", "provide", "/opt/cpt/cpt"]
sha256 = "…"                               # shasum -a 256 /opt/cpt/cpt-work-coverage
```

要求は `after`（監査ログの行）だけです。答えは [cpt.work-corrections-read/1](schemas/cpt.work-corrections-read-1.schema.json) で、中身は `--corrections` と同じです。

## 顧客別の区画管理

[管理役の入力例](examples/steward.json) を管理ツリーの外の非公開ファイルにコピーし、実際の顧客別名、案件名、情報の分類、期限、読み手に置き換えます。下の構成診断と同じバイナリで実行します。

```sh
cpt-compartment-plan --steward < request.json
cpt-compartment-plan --steward --apply <apply_sha256> < request.json
cpt-compartment-plan --steward --tick < roster.json
```

- [入力](schemas/cpt.compartment-steward-1.schema.json) は 512 KiB、顧客は16件、各顧客の別名は16件までです。`clients` は運用者が管理する設定です。依頼文を入れるのは `what` だけです。引数に渡るので秘密は含めず、資料は運用者が確認した `file` に指定します。外部 MCP の Grant から管理操作はできません。
- 顧客・案件の別名を文中で照合します。英字の大小は区別しません。候補なしは `need_client`、複数なら `choose_client` で止まります。名前を省いたときは `client-<owner>` を提案します。既存名と重なれば `confirm_compartment`、同じ分類の既存候補があれば `review_reuse` を確認し、設定に区画名を明記してください。
- 「C社との契約確認と毎月の請求」では契約書の確認と当月の請求準備を別々に計画します。契約書が未指定なら `input` で資料を求めます。請求準備は `monthly: true` の場合だけです。停止・変更を示す語句があるときは `review_schedule` で止まり、設定は変更されません。添付資料を伴う月次請求だけの依頼は `check_billing_file` で止まります。資料の処理は別の依頼に分けてください。通常の仕事は CPT の仕事一覧から選びます。解釈は別名と語句によるため [結果](schemas/cpt.steward-plan-1.schema.json) の仕事・区画・送信先を確認してください。
- `actions` の希望する行の `apply_sha256` で1件だけ適用します。入力や計画が変わると再確認が必要です。区画の新設後に再計画すると、既存の `reader` との[読み取り許可](../../docs/reference/autonomy.md#agreement-link)も検討できます。別の契約があるときは方向・期限・範囲を確認してください。ID が重複した契約や、バックアップの禁止を明示していない契約では `review_agreement` を返します。実際の共有には下の成果物引き渡しを使います。
- 定期点検用の `roster.json` では `what` と `file` を取り除き、`managed_root` に `cpt guide` の同名の絶対パスを指定します。まず `--steward` だけで確認します。未完了数、未使用候補、統合候補、期限30日前からの見直し、期限後の引き継ぎ・終了候補を表示します。顧客期限はラベルの期限を延ばしません。終了・統合・削除は自動実行しません。
- 定期実行には運用者のタイマーから管理ルートで上の `--tick` を呼びます。登録済みの有効な区画だけに、UTC の年月で同一内容となる `solo-office` の請求準備 Work を作ります。既存の委任判定を通り、同月内の再実行は同じ Work に戻ります。AI 起動、送信、決済、読み取り許可の追加は行いません。`partial` は終了コード1です。登録した区画が見つからない場合も `partial` を返します。月次処理の失敗時は `check_monthly` の `reason` を確認します。AI を起動しない依頼の適用は90秒で打ち切ります。既に適用された操作がある場合は、区画ごとの結果と現状を確認し、必要な設定を直して再実行します。定期処理を止めるには `monthly` を false にするかタイマーを止めます。

## 依頼から区画を選ぶ

運用者または委任を受けたプログラムは、管理ツリーで [依頼例](examples/request.json) を使って計画できます。下の構成診断と同じバイナリを使います。通常の `cpt do` と外部 MCP の動作は変わりません。

```sh
cpt-compartment-plan --request < request.json
# ready のときだけ、変更内容と連携先を確認してから実行
cpt-compartment-plan --request --apply <plan_sha256> < request.json
```

[依頼](schemas/cpt.compartment-request-1.schema.json) は全体で 512 KiB までです。`what` は仕事の説明（1行、2048文字まで）です。CPT のコマンド引数に渡るため秘密を含めず、資料のパスは `file` に指定します。仕事と AI の指定には `task` と `llm` が使えます。運用者の管理下にある入力だけを使ってください。

1. `template` に既存の構成雛形を入れ、区画ごとの `boundaries` を記入します。`boundary` は今回の情報の所有者・閲覧範囲・保存方針です。分類は区画を選ぶための申告で、権限や実際の保存期限を設定する効果はありません。
2. 稼働中で、分類が1件以上あり、すべての分類が依頼と一致する区画を探します。複数なら `choose_scope` の候補から `select` を指定します。不適合な指定は `check_boundary` で止まります。
3. 候補がなければ `create` に指定した未作成の名前を使います。省略時や名前の衝突時は `need_scope` で止まります。新設候補を含めて最大16区画です。次回以降も再利用するには、例のように新設候補にも分類を記入しておきます。区画の一覧は依頼ごとに読み直します。
4. [結果](schemas/cpt.compartment-decision-1.schema.json) の `diagnosis` に構成と契約の確認結果、`plan` に [cpt do](../../docs/reference/start.md) の作業内容が出ます。`ready` なら `action` は新設の `create`、Kit・ラベル・定義を追加する `update`、そのまま使う `reuse` のいずれかです。適用対象は選んだ仕事1件です。既定では Work を開いて止まり、`"run":true` で AI に実行を依頼します。
5. 同じ入力を使い、結果の最上位の `plan_sha256` を渡します。入力のバイト列、診断結果、作業計画が変わった場合は再計画してください。ハッシュは同意や権限を与えません。セッション外で `new`、`config`、`label`、`define` など必要な委任がある範囲で進みます。途中まで適用されることがあります。別の取り込みと競合した場合は処理が終わるまで待ちます。失敗時は区画と Work を確認し、必要な操作だけを委任して計画を取り直します。
6. 連携には対象区画を端点とする `template.handoffs` を指定します。例では経理との契約が不足していても顧客内の報告作業は進められます。契約の変更やファイル共有は行いません。成果物の受理後、下の構成診断に開設ハッシュと受理条件番号を渡して引き渡しを進めます。

## 区画とキットの構成を診断する

管理ツリーの中で、運用者がテンプレートを渡します。顧客ごとに情報の所有者、許可する接続先、保持期限が同じなら、複数の仕事を同じ区画に置けます。これらが異なる経理や経営は別の区画にし、必要な引き渡しだけを記述します。[顧客のみ](examples/client.json) と [顧客・経理・経営](examples/client-office.json) の例をコピーし、区画名・キット名・契約 ID を自分の環境に合わせてください。

```sh
# ソースのルートでビルド
cargo build --locked -p cpt --bin cpt -p cpt-workflow --bin cpt-compartment-plan
repo=$PWD
cd /path/to/managed/tree
"$repo/target/debug/cpt-compartment-plan" < "$repo/projects/workflow/examples/client-office.json"

# 既存の管理ツリーから雛形 JSON を生成する（読み取り専用）
"$repo/target/debug/cpt-compartment-plan" --init > template.json
"$repo/target/debug/cpt-compartment-plan" < template.json
```

`--init` は `common` を除く最大 16 区画、各区画で採用・設定済みのキット（最大 32 件）と `cpt work inventory` の作業（最大 64 件）、有効な契約（最大 32 件）から `cpt.compartment-template/1` の雛形を標準出力へ出します。設定やファイルは変更しません。超過した項目は診断メッセージで通知します。

- [入力](schemas/cpt.compartment-template-1.schema.json)は生成時・読込時ともに最大 512 KiB、16 区画、各 32 キットと 64 件の Work、32 経路です。契約 ID は Work の参照と同じ文字集合です。同一契約で複数の成果物を扱うときは、送受信先を揃え、Work ID と条件番号の組ごとに経路を一つ記載します。結果の各行にも指定した `artifact` が出ます。
- [結果](schemas/cpt.compartment-plan-1.schema.json)の `next` は確認先です。`check_or_create` なら未作成・終了済み・名前違いを確認します。既存区画は `cpt guide` の段階とキットごとの不足条件を表示します。`check_install` はインストールの確認が必要です。`overview_unavailable` は一覧を取得できなかった状態です。Work と経路の診断は継続します。個別に `cpt kit status <kit> --compartment <name>` を確認してください。
- `handoffs` は契約の ID、向き、有効期間とフォルダーの存在を確認します。`check_file` でも個々のファイルが共有できるとは限りません。`cpt agreement list` で範囲を確認し、受理済みの成果物について運用者または委任規則で `cpt share` を判断します。受け手は `cpt check --as <reader> read <path>` で確認してください。次の区画への転送には元の情報の由来も適用されます。
- 引き渡し両側の作業を追うには各区画に `"track":[{"work":"w1","opened_sha256":"…"}]` を足します。各区画の `cpt work inventory` の開設ハッシュを指定してください。同じローカル ID でも開設が一致しなければ `unverified` です。作業の状態と版は確認時点の値です。2 件の Work の因果関係やファイルの到達は証明しません。

診断は設定変更、ファイル転送、Work 作成を行いません。終了コード 0 は診断完了、1 は取得・入力エラー、2 は呼び出し方の誤りです。

### 受理済みの成果物を指定して後続 Work を追う

`handoffs` の各経路に、必要な場合だけ次の項目を追加します。`opened_sha256` には送信元の `cpt work inventory` で確認した 64 桁の値を指定します。

```json
{"owner":"customer-a","reader":"accounting","agreement":"client-billing",
 "artifact":{"work":"w1","criterion":0,"opened_sha256":"<送信元の開設ハッシュ>"}}
```

- `review_handoff` なら、送信元の区画で `preview_args` を引数配列として `cpt` に渡し、内容を確認します。運用者または既存の share 規則に任せたプログラムが `apply_args` を同様に渡すと、[引き渡し](../../docs/reference/work.md#handoff) が実行されます。テンプレートの診断自体は共有を行いません。
- `review_handoff` で `copy_present` が true のときは共有先に同じ内容があり、後続 Work は未開設です。中断から再開するときも共有判断を通します。旧版でこの項目がなければ有無は不明です。
- `check_source` のときは実行引数を出しません。`reason` が `opening_mismatch` なら送信元の `cpt work inventory` で開設を照合し、`scope_mismatch` なら管理ツリー、送受信先、契約と対象の指定を確認します。`preview_unavailable` なら送信元で `cpt work handoff <work>:<criterion> <reader> <agreement>` を実行して受理状態、共有範囲や hold を確認します。`invalid_response` なら CLI の版と応答を確認します。
- 実行後に同じテンプレートを診断すると `follow_up` と `track_follow_up`（作業中）、`review_follow_up`（提出済みでレビュー待ち）、`completed`、`check_result`、`rejected` のいずれかが出ます。`check_result` は受理後の確認結果を検証できない状態です。

### 区画の分け方を見直す

入力の各区画に、扱う情報ごとの分類を最大 32 件まで任意で記載できます。各値は短い識別子です。

```json
{"name":"sales","kits":["report-writing"],"boundaries":[
  {"owner":"sales","access":"team","retention":"one-year"},
  {"owner":"sales","access":"private","retention":"one-year"}
]}
```

この例では閲覧範囲が異なるため、`boundary_review` に `review_split` と差のある項目 `access` が出ます。単一区分の区画同士で所有者、閲覧範囲、保存方針がすべて同じ場合は `review_merge` が出ます。未記載の区画は比較しません。分類は運用者の申告です。実際の権限や契約は個別に確認してください。診断は区画を作成・統合せず、契約も変更しません。

受理済み成果物の経路に `"target":{"kit":"report-writing","format":"followup-brief-md.v1"}` を追加すると、指定した kit で下書きを作成するための確認・適用引数が得られます。`artifact` も必須です。共有契約や導入状態の確認に失敗した場合、適用引数は出ません。

### Work の目的からノートを選ぶ

```sh
cpt-workflow "$CPT" "$COMPARTMENT_DIR" plan w1 writer --auto-knowledge "$PWD/policy.json"
cpt-workflow "$CPT" "$COMPARTMENT_DIR" run w1 writer --auto-knowledge "$PWD/policy.json"
```

[知識のポリシー](../knowledge/README.md)の絶対パスを指定します。Work の目的を空白で整えて標準入力で cpt-knowledge に渡し、推薦の先頭1件を従来の --knowledge と同じ手順で版照合して、担当者のタスクに読み取り手順を追加します。plan と run は各回に選び直します。目的が512文字を超える場合、適格な候補がない場合、または読み取り条件を満たさない場合は起動しません。

対象は cpt の隣または knowledge_cli に設定したプログラムを使う plan と run です。read-note 提供者を使う構成と、plan-project・run-approved は従来の固定版指定を使います。自動選定にも同じ読み取りと由来の検査が適用されます。

## 差し戻し後に別の担当へ切り替える

手動で開いた成果物付きの Work で、初稿と修正稿に別の役割を指定できます。例えば区画のラベルで `writer` と `editor` にそれぞれ使用可能な接続と成果物の書き込み範囲を設定します。接続を固定したい場合は各役割の `llms` を1件にします。

```sh
cpt-workflow /absolute/path/to/cpt "$PWD" plan w1 writer --rework-role editor
cpt-workflow /absolute/path/to/cpt "$PWD" run w1 writer --rework-role editor
```

初稿の `revision` は0で、`plan.role` は writer です。CPT が差し戻しを記録した後、同じコマンドで再計画すると revision は1以上、plan.role は editor になります。計画を確認してから同じ指定で実行してください。引数は呼び出しごとに指定します。知識を指定する場合はこのオプションの後に `--knowledge` または `--auto-knowledge` を置きます。

選ばれた役割の起動計画を CPT で確認します。元の会話は転送しません。修正担当は通常の Workflow と同じく目標、差し戻しの指摘、成果物の指定と前提資料を使います。役割が違っても同一区画の仕事なので、修正担当の接続先に渡せる情報かをあらかじめ確認してください。

失敗、保留、権限拒否は担当変更のきっかけになりません。試行の成否が不明なら status を確認します。計画済みの版と異なる担当で run すると停止します。プロジェクトの承認に使う plan-project と run-approved には指定できません。

### ローカルモデルで修正を試す

ツールが多いと書き込みを呼び出せないモデルには、修正専用の API 接続を用意できます。次は `connections.toml` の例です。

```toml
[local]
kind = "llm"
agent = "api"
model = "gemma4:e4b"
settings = { protocol = "openai", url = "http://127.0.0.1:11434/v1", file_tools_only = true, body = { temperature = 0, reasoning_effort = "none" } }
```

`editor` の `llms = ["local"]` とし、成果物への書き込みを許可してください。利用できる操作は Read、Write、Edit、List、Grep です。各操作には通常の権限チェックが適用されます。MCP による知識取得が必要な場合はこの設定を外してください。

## 受け入れ済みの仕事から担当を引き継ぐ

同じ区画で、似た仕事を担当した役割を使いたい場合に指定します。例えば w1 の修正稿を受け入れた後、別の手動 Work w2 の計画を作ります。

```sh
cpt-workflow /absolute/path/to/cpt "$PWD" plan w2 --role-from w1
```

出力の `plan.role` が `editor` で、現在の役割に設定された接続先と権限が今回の仕事に適していれば、通常の方法で実行します。

```sh
cpt-workflow /absolute/path/to/cpt "$PWD" run w2 editor
```

- 引き継ぎ元は通常の plan を経て Workflow が提出し、CPT で受け入れ済みの手動 Work です。プロジェクト用計画は対象外です。受け入れた版の成果物（1～128件）を計画時に確認し、提出時のハッシュと一致しない場合は停止します。
- 引き継ぐのは役割名だけです。モデルや接続は現在の設定に従います。元の会話、知識、承認や成果物は移しません。元の成果物が必要な場合は別途 depend で前提条件を指定してください。
- `--role-from` は plan 専用で、ほかの役割指定や知識選択との併用はできません。引き継ぎ元との継続的な依存関係は作りません。実行前に再確認する場合は同じ plan を再実行してください。

## 似た仕事から担当を探す

過去の Work ID が分からないときは、成果物を指定した未完了（open）の手動 Work を対象に照会できます。

```sh
cpt-workflow /absolute/path/to/cpt "$PWD" suggest-role w2
```

例えば `suggestion.source` が `w1`、`suggestion.role` が `editor` の場合、[担当を引き継ぐ手順](#受け入れ済みの仕事から担当を引き継ぐ)で `plan w2 --role-from w1` を実行できます。照会だけでは計画や試行を作らず、モデルも呼び出しません。計画時に受け入れ済み成果物を再確認します。

- 同じ区画・同じフォルダで通常の計画から提出した別の Work を、ID の大きい順に最大8件調べます。対象外の状態の Work もこの上限に含みます。受け入れ済みで成果物の拡張子と個数が一致し、提出時のハッシュを検証できた候補だけを使います。
- `similarity_percent` は目標文の先頭2,048文字を小文字化し、英数字や日本語などの文字と数字を残して連続3文字の集合を作り、共通要素数の2倍を両集合の要素数の和で割った割合です。共通要素3個以上かつ30%以上を候補とします。成功確率ではありません。定型句でも一致するため、仕事の内容を確認してください。
- 異なる役割が首位で同点なら `ambiguous`、候補なしなら `no_match` で、いずれも `suggestion` は null です。同じ役割の同点では大きい ID を優先します。`examined` は調査件数、`skipped` は取得や検証ができなかった件数です。
- `session_knowledge_read` は推薦した役割の現在の起動計画で CPT の知識取得が有効かを示します。null は不明です。false の場合は MCP による知識取得を必要とする仕事には使えません。起動計画を確認できない場合はエラーになります。
- `explanation` は推薦理由または保留理由を `ja` と `en` の両言語で返します。

[出力スキーマ](schemas/cpt.workflow-role-suggestion-1.schema.json)

### 似た仕事のレビュー結果を加味する

```sh
cpt-workflow /absolute/path/to/cpt "$PWD" suggest-role w2 --quality
```

通常の推薦と同じ最大8件を調べます。成果物の形式が一致し、類似度30%以上の仕事について、各 Work の通常計画から提出した直近16版までを役割別に集計します。各役割の現在の起動計画と終了済み実行の `connection_profile_sha256` が一致した版だけが対象です。未判定の版と、検証済みの受け入れ実績が検索範囲にない役割は照会しません。照合を試みて除外した版の件数は `excluded_profile_runs` に出ます。旧版で記録した実績、設定が変わった実績、取得できない実績は成功・失敗のどちらにも数えません。候補がなくなった場合は `--quality` を外して類似度のみで探せます。

照合範囲は接続名、エージェント、設定上のモデルと推論強度、役割名、接続の `settings`、Web・シェル・サブエージェントの可否、MCP サーバー名です。モデルの同名タグの中身、サーバー内部の設定、環境変数、外部の認証情報、権限やツール定義の全変更までは判別できません。この照合は推薦のためのもので、実行時の権限確認は引き続き CPT が行います。

推薦元は検証済みの受け入れ実績に限ります。その中で類似度の首位から5ポイント以内の候補を、次の順で比較します。上位の項目が同じ場合だけ次の項目を使います。

1. 補正後の受け入れ率が高い。判定済み件数は受け入れ・差し戻し・却下の合計です。少数の実績を過大評価しないため、`(受け入れ数 + 1) / (判定済み件数 + 2)` を使います。`adjusted_acceptance_bps` はこの値を1万倍して小数点以下を切り捨てた値です。例えば1件中1件は6,666、5件中4件は7,142で、後者を優先します。`acceptance_percent` は補正前の整数パーセントです。未判定の版や起動失敗は分母に含めません。
2. 差し戻し数が少ない。差し戻された版を提出した役割に数えます。
3. 目標文の類似度が高い。
4. 受け入れた実行の平均入力ピークが小さい。各実行の `cpt context` で全会話の1呼び出しあたりの最大入力トークン数を使います。累計トークンや料金は表しません。
5. 受け入れた実行の平均 `ask_ms` が短い。

平均は小数点以下を切り捨てます。候補のどれかで計測値が欠けた指標は全候補の比較から外し、欠けた平均は null で示します。異なる役割がなお同点なら推薦を保留します。

`quality` 配列は比較した候補を推薦順位で表示します。異なる役割が首位で並んだ場合は、先頭を自動で選ばず `reason` と `suggestion` を確認してください。同じ役割の行では集計値が重複します。件数が少ない場合、例えば1件中1件の受け入れでも100%になるため、率と件数を併せて確認してください。5ポイントの幅は初期設定です。指定を省略すると従来どおり類似度のみで選び、コンテクストの照会も行いません。

#### 品質を照合できなかったとき

`profile_exclusions` は除外した版の理由別の件数です。該当件数が0の項目は省略され、除外がなければ `{}` です。`skipped` は Work 単位、こちらは実行単位のため、両方の件数を足すと重複することがあります。

| 項目 | 意味 | 確認すること |
| --- | --- | --- |
| `changed_profile` | 現在と当時の設定が異なる | 意図した変更なら、現在の設定で受け入れ実績を作る |
| `missing_profile` | 照合用ハッシュがない、または形式が不正 | CPT のバージョンと実績の取得時期を確認する |
| `plan_unavailable` | 担当の起動計画を取得できない | 対象区画で `cpt run --print --role <role>` を確認する |
| `context_unavailable` | 終了済みの同一区画・同一実行の記録を確認できない | `cpt context <run>` で実行記録を確認する |

照合に成功して入力ピークだけが欠けている場合は受け入れ率に含めます。この場合の `mean_peak_input_tokens` は null です。
