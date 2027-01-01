# CPT Knowledge

`cpt-knowledge --help` で設定ファイルを用意する前に呼び出し形式を確認できます。

コンパートメントの知識を探し、指定版を取得する Rust CLI です。

```sh
cargo build --locked --release -p cpt -p cpt-knowledge --bins
cpt-knowledge /absolute/path/to/cpt /path/to/compartment search '契約手続き'
cpt-knowledge /absolute/path/to/cpt /path/to/compartment resolve <owner> <note> <sha256> <work-ref>
```

CPT の `knowledge snapshot` が、選択されたコンパートメントと共通知識の現行ノートにアクセス判定を適用します。対象は 1 MiB 以下の UTF-8 Markdown とテキストです。検索は大文字小文字を区別しない部分一致です。日本語では漢字・カタカナ間にある一部の助詞の有無も照合します。「契約更新手続き」なら「契約の更新手続き」も候補になり、そのまま一致する候補を先に返します。助詞だけの検索語には候補を返しません。どちらの一致方法でもファイル名の一致を重く評価し、同点の場合は所有者とノート名で順序を決めます。skill のファイル（`skills/`・`skills-<エージェント>/`）は、エージェントが自分で読み込むものなので、ほかのノートの後に並べます。結果は最大20件で、本文、絶対パスを含めず、版のハッシュと由来を返します。

`resolve` は CPT に指定したノートだけを再照会し、現行版のハッシュが一致した場合に本文を返します。取得記録は呼出元の参照、由来、版を含みます。業務で実際に使用したかは、受理済み成果物に対する利用記録で扱います。検索は毎回現在のノートをストリーミングし、別コンパートメントと共有する索引や永続キャッシュを持ちません。実行者は取得した本文を同じ情報境界で扱う運用者プロセスです。

### ほかのプログラムに提供する（`provide`）

Voice の会議メモや Workflow の `--knowledge` は、`cpt-knowledge` の場所を知らずに、約束の名前で頼めます（[ほかの拡張の機能を使う](../../docs/extending.md)）。`ext/knowledge.toml` に、提供するものを書きます。

```toml
[cpt]
scopes = ["company-a"]

[cpt.provides."cpt.knowledge-find/1"]      # 探す（search と同じ処理）
command = ["/opt/cpt/cpt-knowledge", "/opt/cpt/cpt", ".", "provide"]
sha256 = "…"                               # shasum -a 256 /opt/cpt/cpt-knowledge

[cpt.provides."cpt.knowledge-read/1"]      # 版を指定して読む（resolve と同じ処理）
command = ["/opt/cpt/cpt-knowledge", "/opt/cpt/cpt", ".", "provide"]
sha256 = "…"
```

`command` の `.` は、頼んだプログラムがいるコンパートメントのフォルダーです。そこがどのコンパートメントかは cpt に尋ね、頼まれたものと違えば断ります。1つの登録で、`scopes` のどのコンパートメントにも使えます。

## 受理済み成果物での利用記録

実際に使われたノートの版を人が確認したときは、端末から記録できます。

```sh
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" used w1 0 <owner> <note> <sha256>
```

CPT は、現行の受理イベント、対象成果物の指紋、取得可能な知識の版と由来を照合します。証跡には受理イベントの行番号、成果物とノートのハッシュ、確認者を記録します。同じ組み合わせの記録を繰り返しても既存の証跡を返します。検索・取得の記録と、実際の利用を人が確認した記録は、別々の操作で取得できます。

引用を許可された資料を直接引用する場合、次の形式で原文の1行とノートの SHA-256 を記載できます。行頭の `> ` より後は、インデントも含めてノートと一致させます。ハッシュには原資料から作成したノート全体の値を使います。

```md
> 引用する行
[cpt-note:<ノートのSHA-256>]
```

`used` が新しい証跡を作るとき、1 MiB 以下の UTF-8 成果物からこの組を探します。該当すると `citation.kind` は `exact-line` になり、ノートの行番号 `note_line` と成果物の引用行番号 `artifact_line` を1始まりで記録します。複数の一致がある場合はノートの先頭に近い行を優先し、同じ行の引用は成果物の先頭に近いものを選びます。本文は証跡に含めません。引用がない場合やファイルが対象外の場合は `citation` を省略します。引用の文脈や要約の正しさはレビューで確認してください。

## 要約と原文の1行を比較する

```sh
printf '%s\n' '売上成長率17％' | cpt-knowledge "$CPT" "$COMPARTMENT_DIR" check-claim policy.json "$OWNER" "$NOTE" "$SHA256" 11
```

最後の引数はノート先頭から数えた1始まりの行番号です。標準入力に1文を渡します（最大8192バイト、2048文字）。対象は現行版とハッシュが一致し、ポリシーで確認済みかつ有効期限内のノートです。入力と本文は出力せず、主張のハッシュ、参照元、共通概念数、判定を返します。

| verdict | 読み方 |
|---|---|
| `exact` | 前後の空白を除いて一致 |
| `possible_paraphrase` | 辞書の概念が2種類以上あり、検出した概念の集合、数量と方向の特徴が一致 |
| `quantity_mismatch` | 数値、符号、対応する単位または出現順に差がある |
| `polarity_mismatch` | 否定や増減を示す語の有無が異なる |
| `insufficient` | 比較に使える共通概念が足りない |

例えば、同義語群に `["売上","revenue"]` と `["成長率","growth"]` を設定すると、原文が `Revenue growth 17%` の場合に上の主張は言い換え候補です。数量は符号、%・倍・件・年月日、万円・万人などの複合単位や数字の前の通貨記号（$・€・£・¥）を区別します。主体、期間、因果関係、単位換算や否定の対象は文脈で確認してください。すべての結果で `requires_review` が真になり、採用や利用の記録は更新しません。

## 手順の改訂比較と採用後の測定

```sh
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" compare reply@1 reply@2 0 "$SPLIT_SEQ" > comparison.json
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" adopt comparison.json
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" measure reply@2
```

比較は同じレシピの異なる版が開いた Work を、監査シーケンスで分けて行います。開始と分割の番号は含み、各区間の終端は含みません。集計する状態は比較時の監査位置に固定します。初回受理率は初回受理数を受理・却下済み件数で割った値です。保留中件数、差し戻し回数、引き継ぎ回数も併記します。評価は観測した集団の比較です。

採用時には、比較を同じ監査位置で再計算し、候補の定義 SHA-256 が現在の CPT 設定と一致することを確認します。端末の人が採用を記録します。この操作は運用者が設定したレシピ版を採用として記録するもので、ラベルの設定自体は変更しません。採用後の測定対象は、採用記録より後に開いた、採用時と同じ定義ハッシュの Work です。同じ版番号で定義が変わった入力は別件数として表示します。

定義ハッシュはレシピ設定を対象にします。役割の指示やモデル設定を変えるときは、運用者がレシピ版も上げて比較対象を区別します。

## 比較結果を CPT の状態ストアに保存する

`ext/knowledge.toml` の `[cpt].scopes` に対象コンパートメントを登録します。

```sh
cpt-knowledge --settings "$CPT" compare-save reporting@1 reporting@2 0 100
cpt-knowledge --settings "$CPT" comparison company-a "$COMPARISON_SHA256"
cpt-knowledge --settings "$CPT" adopt-saved company-a "$COMPARISON_SHA256"
```

保存結果は管理ツリーとコンパートメントに分離されます。採用時は比較を再計算し、既存の採用確認を通します。JSON ファイルを使う `compare` と `adopt` も利用できます。

## 原本と照合できる抜粋を別の仕事で探す

[OKF](https://okf.md/) の Markdown に CPT の追加項目を付けた `excerpt/1` を使います。例では同じ区画で扱える公開資料の2〜4行目を抜き出します。行番号は1から始まり、終端を含みます。

```sh
cpt-knowledge draft metric '国内市場規模' report-01 2 4 < report.txt
```

標準出力に原文を含む候補が出ます。秘密を含む入力やログに残る出力先は避けてください。入力は UTF-8 のプレーンテキストで最大1 MiB、1万行、出力も最大1 MiB です。原本全体の SHA-256 を改行の変換前に計算します。抜粋は改行を LF にそろえ、行末の空白とタブを除き、Markdown のコードブロックにします。空の抜粋、抜粋中の制御文字、範囲外の行は断ります。

候補の内容、出典、利用条件を確認し、区画の通常の知識編集手順でそのまま `knowledge/market.md` として保存した場合、別の仕事で次のように照合できます。原本は同じ情報境界で保持してください。CLI は登録や由来の付与を代行しません。

```sh
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" select metric report-01 '市場規模' < report.txt
```

`select` は閲覧できる現行の .md を対象に、型・出典 ID・原本とノート内の表題・行番号から再生成した結果が完全に一致するものを検索します。最大20件の参照が返ります。結果の compartment、note、sha256 を上記の resolve に渡し、新しい仕事の参照を指定してください。照合後に版が変われば再検索します。

表題や行の選択は作成者による判断です。照合は真偽、鮮度、使用許諾を判定しません。手編集で書式を変えたものや一般の OKF 文書も従来の search で探せます。select は汎用 YAML 検証器ではありません。

## 段落を自動抽出して Knowledge Factory に提案する

```sh
cpt-knowledge extract metric report-01 '市場規模' < report.txt
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" propose metric report-01 '市場規模' < report.txt
```

空行または空白だけの行で段落を区切ります。指定した語を行内に含む段落がちょうど一つなら、その段落全体を抜粋し、語を表題にします。大文字小文字を区別します。該当なし、複数一致の場合は投入しません。語を絞るか、行指定の draft を使ってください。

extract は候補を標準出力に返します。propose は同じ抽出を行い、[Knowledge Factory](../../kits/knowledge-factory/README.md) の flags に確認用の旗を置き、CPT の受付記録を返します。両コマンドは個別に入力を読みます。プレビュー後に原本を変更すると提案内容も変わります。

propose はセッション外の運用者用です。指定区画に持ち込める資料だけを入力してください。標準入力に元区画の由来情報は付きません。抜粋は一時ファイルを経て区画の受信箱に残ります。引数には秘密を含めないでください。旗全体で最大256 KiBです。同じ内容の旗が残っている間は再投入が拒否されます。受付で失敗した場合は再試行の前に受信箱を確認してください。

## タスクから概念を抽出し、確認済みの版を推薦する

たとえば「売上の成長率を調べる」という仕事で、英語の資料からも該当箇所を探せます。運用者が管理する区画別の `policy.json` を次の内容で用意します。ノートや取り込み資料が指定したポリシーを使わないでください。

```json
{
  "concepts": [["売上", "revenue"], ["成長率", "growth rate"]],
  "max_age_days": 30,
  "reviewed": []
}
```

```sh
printf 'Revenue alone\n\nRevenue growth rate was 5%%.\n' |
  cpt-knowledge semantic-extract metric report-01 policy.json '売上の成長率を調べる'
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" semantic-propose metric report-01 policy.json '売上の成長率を調べる' < report.txt
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" graph policy.json
```

1. 同じ配列の語を一つの概念とみなし、先頭の語を小文字化したものを表示名にします。英数字と下線は語の途中で一致させません。タスクと共通の概念数が最大の段落を抜粋します。例では2概念が一致する第2段落です。同じ語の反復は加点せず、同点の首位や一致なしでは提出しません。表題は共通する概念のうち設定順で最初の表示名です。語の否定、複雑な文意や未登録の類義語の推論は行いません。
2. 採用されたノートの原本・出典・適用条件を確認したら、`graph.nodes` にある所有者・ノート名・ノートの版と資料の基準日を、運用者または信頼する確認プログラムが `reviewed` に記録します。以下は1件分の例です。ハッシュには実際のノートの値を使います。原本のハッシュとは別です。

```json
{"owner":"demo","note":"market.md","sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","as_of":"2026-12-20"}
```

3. 次の仕事では以下を使います。引数はプロセス一覧に出るため、タスクには秘密を含めないでください。

```sh
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" recommend policy.json '売上の成長率を調べる'
```

`matches` は、閲覧可能で版が一致し、UTC の今日と基準日の差が0〜30日（両端を含む、この例の場合）で、一つ以上の概念が一致するノートです。共通概念数の多い順、次に新しい順、所有者・ノート名順に最大20件です。各結果を resolve で再照会してください。未確認の候補への切り替えはありません。運用者の確認記録が信頼の起点です。CPT の承認や事実の真偽を自動で判定する機能はありません。

`graph` は両コマンドで返ります。graph コマンド単独ではタスクの絞り込みを行わず、matches は空です。

- `nodes` は閲覧できるノートの配列です。概念、版、経過日数、状態を含み、本文は含みません。状態は未確認 `unreviewed`、版変更 `changed`、未来日 `future`、期限切れ `stale`、期間内 `current` です。未確認と版変更では経過日数は null です。
- `links` は `from` から `to` への有向辺です。どちらも今回の nodes 配列の0始まりの位置です。同じ所有者・同じフォルダーの閲覧可能な Markdown ノートへの単独行のリストリンク（例 `- [用語](terms.md)` または `* [用語](terms.md)`）を対象にします。リンクの存在によって確認状態は変わりません。
- 設定は最大256 KiB、1〜32概念、各1〜8語（各64文字まで）、確認記録は512件まで。タスクは1行512文字まで。グラフは毎回作成し、512ノート、本文・ノート名・由来の合計32 MiB、1ノート32リンク先を超えればエラーになります。

### 検索結果の読み方

- `select` は、原本から再現した抜粋本文に対して検索します。表題・ファイル名・出典だけから探すときは `search` を使い、必要に応じて原本と照合してください。
- `recommend` の `selection.concepts` はタスクに対応した概念です。`selection.relevant_by_status` はそのいずれかと一致したノートの状態別件数です。空のオブジェクトなら一致なし、`{"changed":1}` なら一致した1件の版が変わっています。再確認してから確認記録を更新してください。`eligible` は推薦可能な総数、`truncated` は上位20件に絞ったかどうかを示します。
- 概念の照合では、先頭の YAML ヘッダー、末尾の `# Citations` 以降、バッククォートやチルダで囲むコード例、単独行のリストリンクを除きます。OKF の原文抜粋は字下げされた本文なので照合対象です。対応する Markdown の記法は上記に限定されます。改行の正規化は照合時だけ行い、版の判定には元のバイト列を使います。
- `reviewed[0].sha256` のような設定エラーの番号は0から始まります。SHA-256 は大文字と小文字のどちらでも指定できます。

### 確認記録の更新と再確認

```sh
# 抜粋の採用を承認した場合。AS_OF は資料の基準日（YYYY-MM-DD）
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" review-excerpt policy.json "$OWNER" "$NOTE" "$SHA256" "$AS_OF" metric report < original.txt > policy.next.json

# 複数の確認済みの版をまとめて反映する場合
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" sync-reviews policy.json < approved.json > policy.next.json
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" refresh policy.json
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" compare-notes policy.json market.md forecast.md
```

`review-excerpt` は運用者または委任された確認プログラムが採用を承認した後に使います。現行版と原文を照合し、種別、資料 ID、原文のハッシュ、行範囲、抜粋の内容が一致した場合に更新案を出力します。資料の信頼性と利用権は承認時に確認してください。

`approved.json` は運用者か委任された確認プログラムが出した、確認済みの版と資料の基準日の配列です。例は `[{"sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","as_of":"2026-12-20"}]` です。ハッシュはノートの実際の版に置き換えます。sync-reviews は現行の閲覧可能なノートを照合し、所有者と名前を補って reviewed を作成・更新します。同一内容が複数ある場合は owner と note も指定します。1〜512件、入力と出力はそれぞれ最大256 KiBです。重複、版違い、見えないノートが一つでもあれば全体を断ります。成功時の出力を設定の管理手順で採用します。元のファイルに直接リダイレクトするとシェルが中身を消すため出力先は別名にしてください。

refresh は起動時にこの区画の stale と changed をまとめて flags に投入します。対象がない場合は queued が false です。compare-notes は異なるローカルノート2件の比較を依頼します。受信箱にはノート名・版・状態を記録します。最新の curator スキルと flags の取り込み設定が必要です。担当エージェントが日付、定義、単位などを確認し、矛盾か文脈の違いかを変更報告書に記録します。両コマンドとも再購入や承認の自動更新は行いません。重複した旗は同じ名前で再投入できません。

### グラフの表示と連続検索

```sh
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" graph-html policy.json > graph.html
printf '%s\n' '{"task":"売上の成長率"}' '{"task":"売上"}' |
  cpt-knowledge "$CPT" "$COMPARTMENT_DIR" recommend-stream policy.json
```

graph.html をブラウザーで開くと、語・状態で一覧を絞り、参照元、参照先、同じ概念のノートに移動できます。外部通信はありません。出力時点のノート名、版、概念は HTML に残るため同じ情報境界で保管してください。

recommend-stream は1プロセス最大64件の JSON 行を順に処理し、1行ずつ応答します。各入力は最大8192バイト。毎回 CPT から閲覧できるノートを取得してハッシュを検査し、版が変わらないものは前回の概念とリンクをメモリから再利用します。件数は graph.reused です。設定変更・UTC の日付変更で索引を作り直し、削除・閲覧不可のノートは次の応答に残しません。永続索引は作りません。エラー時はその行で終了します。単一の JSON を渡す recommend-input はグラフを省略します。
