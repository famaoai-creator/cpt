---
type: roadmap
state: current
checked: 2027-01-01
---
# ロードマップ

まだ実装されていないものの一覧です。並びは優先順位ではなく、期限も決めていません。足し方と消し方は[書き方](README.md#書き方)にあります。

## 決まっていないこと

進める前に、人が方針を決めるものです。

| 項目 | いまの状態と次にすること | 出典 |
|---|---|---|
| キットの検査で秘密の値と照合する | フィルタの段 `kit` は秘密の形だけを見る。全コンパートメントの秘密の値との照合に広げるかを、鍵の設計とあわせて決める | [変更](../changes/kit-publish.md) |
| git の索引への公開 | `cpt-kit-index-git` は publish を断る。認証の設計が要る | [変更](../changes/kit-publish.md) |
| 工程の再ピンを規則に任せるか | 進行中の案件の振る舞いが変わるので、`label` の判断に乗せるか別の判断にするかを決める | [記録](notes/kit-sharing-concept.md) の6 |
| キットの fetch と install を規則の判断に乗せるか | どちらも任せる判断を通らず、セッションの外のプログラムなら動かせる（フィルタの印が付いたものの fetch は人だけ）。どこまで任せるかを決める | [記録](notes/kit-sharing-concept.md) の6 |
| バックアップの世代の場所を節約する | 構想にあるハードリンクは未実装で、世代ごとにすべて写す。要るかどうかを決める | [記録](notes/compartment-backup-restore-concept.md) の1 |
| 6-3（C4）合意の読み取りの、確認と読み取りの隙間 | フックが許可してからツールが読むまでに内容が変わり得る（5手の反例）。検査したバイトを直接渡す方式と、管理外の読み取りを防ぐ統合を検討する。 | [handoff](notes/formal-handoff.md)、[boundaries](../formal/boundaries/README.md) |
| 8-2（A3）起動元との関係を失ったプロセス | 変数を消し、親プロセスの鎖からも外れて端末を持つプロセスは、人と区別できない。同じ理由で、[規則の受け入れの記録](decisions/policy-in-force-as-accepted.md)を書き換えるプロセスも止められない。OS ごとの隔離と実行権限の分離を検討する。 | [handoff](notes/formal-handoff.md)、[autonomy](../formal/autonomy/README.md) |
| 秘密の保管庫とツリーの結び付け | 囲いの外で、自分で書いた監査ログの別ツリーを cpt に読ませるプロセスは、起動を名乗れる。保管庫に cpt 自身の秘密を置くかを決める。 | [connections](../reference/connections.md)、[変更記録](../changes/bridge-caller-proof.md) |
| URL から取った内容を外の engine に渡すか | 今は組み込みの engine だけで読む。渡してよいかを決める。 | [document](notes/document-media-port-plan.md) |

## 予定

やると書かれていて、まだ無いものです。

| 項目 | いまの状態と次にすること | 出典 |
|---|---|---|
| 「人だけ」の指定を、名指しした規則に任せる | 判定者の名前の読み書きは一つの型にまとめた。規則の枠は印まである（下の行）。拡張の確認と選択は `what = ["choice"]`、本人指定の質問は `what = ["reserved"]`、Scout が本人に残した案は `what = ["scout:reserved"]` の規則に任せられる。フィルタの印は `filter` の `what = ["flag:<種類>"]` の規則に任せられる。次に、`from = "operator"` の事実を任せる | [計画](notes/actor-unification-plan.md)、[決定](decisions/decide-by-authority-not-by-person.md) |
| 責任者までたどる表示と、枠の中でしたことのまとめた報告 | 枠の受け入れの記録はある。判断から規則、枠、責任者までを読む口と、枠ごとの報告を足す | [決定](decisions/responsible-is-who-accepted-the-frame.md) |
| 枠の中で広げた設定の延長を任せる | 今は、切れたものをもう一度足す案を人に聞く。使われたかを調べる方法を決めてから、規則に任せる | [決定](decisions/widening-renewed-by-use.md) |
| 秘密で止まった内容を、AI が除いて作り直す | 今は止めて人を待つ。作った側に、値を出さずに手がかりを返す口を足す | [決定](decisions/secret-found-is-remade-without-it.md) |
| 規則の枠の中なら、規則を有効にすることも任せる | 枠の印、外した規則を戻す案の区別、影モードでの人の答えとの比較まである。影モードの結果を見てから、別の AI の確認と期限を付けて任せる | [記録](notes/settings-steward-concept.md)、[決定](decisions/frame-written-as-a-label.md) |
| 枠の中で任せる設定の変更を、実際の案件で確かめて広げる | 狭めるだけの案と、足すだけの案（期限付き）は、規則を live にすれば自動で適用する。自動で狭めた変更を人がどれだけ戻すか、鍵の AI がどれだけ正しく止めるかを見る。その後、役割や件数を広げる案、規則を有効にすることも枠の中なら任せる | [記録](notes/settings-steward-concept.md)、[決定](decisions/settings-delegated-within-a-frame.md)、[決定](decisions/narrowing-applied-by-rule.md)、[決定](decisions/widening-applied-for-a-time.md)、[決定](decisions/taken-away-stays-away.md) |
| 人への質問と取り込みの運用を測る | 合成した案件でしか試していない。同種の実案件で、初稿までの時間、人の回答回数、差し戻し、期限超過を比べる。 | [note](notes/actor-delegation-concept.md) |
| コンパートメントをまたぐ案件（v2） | 未実装。A 社の案件が契約に沿った封筒を出し、B 社が受信箱で受けて自分の案件を開く形で設計する。 | [note](notes/case-draft.md) |
| キュレーターの定期点検と直す順番 | 退役の候補を報告する手順は skill にあるが、レシピ `curate` は旗が来たときしか開かない。定期に開く入口と、計測で順番を決める手順を足す。 | [note](notes/knowledge-factory-plan.md) |
| キュレーターが直した効果の測定 | レシピの版の比較（`cpt-knowledge compare`・`measure`）はあるが、知識を直した後の受理率を測って戻す手順は無い。 | [note](notes/knowledge-factory-plan.md) |
| 工程の中で知識の候補を作る（distill） | 未実装。工程の完了の手前に作業を挟み、候補を `inbox/flags/` に置く。 | [note](notes/knowledge-factory-plan.md) |
| キットの公開に鍵を使う | 鍵はコンパートメントの中しか読めず、鍵を名指す規則は publish を決められない。成果物を鍵に読ませる置き場を設計する | [記録](notes/kit-sharing-concept.md)、[変更](../changes/kit-publish.md) |
| 更新後の影のピンの案を `cpt queue` に出す | `cpt kit upgrade` は案を出力に書くだけで、人がラベルに写す。一語で答えられる提案にする | [記録](notes/kit-sharing-concept.md) の1c |
| キットの導入・更新の形式モデル | `src/kit.rs` はモデルにしていない。控え・写し・ずれの状態を明示状態で検査する | [記録](notes/kit-sharing-concept.md)、[境界のモデル](../formal/boundaries/README.md) |
| 取り込みの `pull` で任意の MCP を読む | 読めるのはサインイン経由のコネクタだけ。セッション外の起動・秘密の注入・再試行を別に設計する | [記録](notes/ext-seam-alignment-plan.md) |
| desk：出来事で起きるスレッドと複数の窓口を実モデルで評価する | 実装と偽のサーバーでの確認はある。`eval/desk-pilot.py --team --local-port` の実モデル検証は執筆と査読の1件だけなので、この2つの場面を足して測る。 | [desk-concept](notes/desk-concept.md) |
| desk：スレッドごとの費用を見せる | `projects/desk` は費用を扱っていない。`cpt cost --by` にも会話の区分は無い（`run`・`work` などはある）ので、スレッドの起動と結び付けて一覧とカードに出す。 | [desk-concept](notes/desk-concept.md) |
| Console：スレッドの見出しに LLM 契約を出す | カードに出るのは区画・役割・ターン数・状態まで（`projects/desk/src/panel.rs`）。効いている LLM 契約を足す。 | [console-ux-design](notes/console-ux-design.ja.md) §7.1 |
| Console：キットを探して入れる | 画面の案には「キットを探す」があるが、いまは端末の `cpt kit install` を案内するだけ。画面から探して入れる操作を足す。 | [console-ux-design](notes/console-ux-design.ja.md) §4.1 |
| コンパニオン：VRM の 3D 表示 | 差し替えの口（`window.CptCompanionRenderers`、`--renderer-plugin`）はあるが、`three-vrm` のプラグインは無い。作ってつなぐ。 | [companion-concept](notes/companion-concept.md) §5 |
| コンパニオン：話す顔の動画ワーカー | `video-worker` は参考画像を表示するだけ。GPU 環境向けの動画生成ワーカーを作り、同じ口からつなぐ。 | [companion-concept](notes/companion-concept.md) §5 |
| PDF の編集の拡張 | ページの重ね合わせ、redaction の操作、span をまたぐ・回転した・Unicode の置換、本当の alpha の透かし、複雑な shaping が無い。 | [document](notes/document-media-port-plan.md) |
| PowerPoint のスライドの差し替え | 今あるのは文字の置換とスライドを除く操作だけ。 | [document](notes/document-media-port-plan.md) |
| 文書の生成の拡張 | brief から design を作る compiler、`layout` の解釈、design の画像が無い。`layout` は保持するだけ。 | [document](notes/document-media-port-plan.md) |
| 文書の検査の拡張 | DOCX と XLSX のパッケージ検査、描画しての確認、part 単位の往復の比較を足す。ファイルそのものの検査は今は PPTX だけ。 | [document](notes/document-media-port-plan.md) |
| OCR の対象と情報 | 文字のあるページの中の画像の OCR と、確からしさ・言語の情報を足す。 | [document](notes/document-media-port-plan.md) |
| URL の読み取りと OCR・画像・保存の組み合わせ | `cpt read <URL>` は `--ocr`、`--images`、`-o`、`--into` を断る。組み合わせと、判定つきで管理フォルダに残す道を足す。 | [document](notes/document-media-port-plan.md) |
| `pdf_oxide` の overlay の不具合の還元 | 画像の押印だけ `lopdf` で避けている。upstream への報告と修正の状況は未確認。 | [document](notes/document-media-port-plan.md) |
| 音声モデルの比較 | 同じ素材で、段階型と全二重、ローカルとクラウドを比べる。クラウドの実接続の品質・費用・通信断は未計測。 | [voice](notes/voice-concept.md) |
| 音声の実機検証 | 実会議の音、EventKit と LaunchAgent 経由の収録、ヘッドセットの誤停止率、ライブのエコーと同時発話、デバイスごとの失効の挙動を確かめる。計測の記録は macOS だけ。 | [voice](notes/voice-concept.md) |
| 音声ワーカーの通信の閉じ込め | 送信先の照合はワーカーへ渡す条件だけで、ワーカーの通信は運用者の権限で動く。送信先に絞る仕組みを作る。 | [voice](notes/voice-concept.md) |
| 音声プロバイダーの機能の申告 | 設定の `modes` だけを照合している。部分・確定結果、時刻、取消・再開、待機復帰をアダプターが申告し、待機・収音停止・終了を別の状態にする。 | [voice](notes/voice-concept.md) |
| 全二重の推論委譲とツール実行 | モデルからの委譲の要求は今はエラー。cpt の gate と任せる判断を通して操作できるようにする。 | [voice](notes/voice-concept.md) |
| 音声セッションへの映像入力 | Voice は映像を受け取らない。音声とは別の許可で足す。 | [voice](notes/voice-concept.md) |

## 条件がそろえば

実測や要求が出てから進めるものです。

| 項目 | いまの状態と次にすること | 出典 |
|---|---|---|
| 正式な作業の割り当て（引き受け、返上、期限、`assign` などの判断） | 未実装。担当不明による重複、引き受けの証明、旧担当の起動拒否が必要になったら、人だけの操作の棚卸し（段階 0）から始める。 | [note](notes/actor-delegation-concept.md) |
| 入力資料が変わったときの扱い（版を固定・最新に追従・影響を判断） | 今は違いを示すだけ。実際に修正が必要だった割合、二重実行、判断待ちの時間を比べてから自動化の範囲を決める。 | [note](notes/actor-delegation-concept.md) |
| 質問を能力で回答役に振り分ける | 今は区画の規則が回答役を指定する。複数の専門役が要る例が出たら、試行数・引き継ぎ率・誤回答を今の規則と比べる。 | [note](notes/actor-delegation-concept.md) |
| 機能の提供者の順番（`provider = [..]`）とその場の選択（`choices`） | 未実装（`provider` は1つの名前だけ）。Voice での利用で使いにくい所が無かったときに進む。 | [note](notes/capability-use-concept.md) |
| セッションの記録の要約を読む連携機能、型の語彙 | 未実装。差し戻しの理由だけでは原因が分からないなど、実測で必要と分かったものだけ中核に足す。 | [note](notes/knowledge-factory-plan.md) |
| `cpt new` と `cpt kit adopt` の2段で足りるかの確認 | 2段の流れは動くが、使ってみた評価は未記録。足りなければコンパートメントの始め方を別に検討する。 | [note](notes/compartment-config-simplification-plan.md) |
| フォルダ以外への引き渡し | 引き渡しの宛先はフォルダだけ。要求があれば、中核に書かずワーカー契約で足す | [記録](notes/compartment-expiry-handover-concept.md) |
| 受け取った側だけで監査ログの抜粋を検証する | 今の抜粋は読むための写し。要るときに、封印の情報と間の行のハッシュを付ける | [記録](notes/compartment-expiry-handover-concept.md) |
| WASM adapter の hosted コネクタ | 発見と操作は組み込みの adapter だけ。新しいベンダーの要求があれば、名前・ホーム・隔離の設計と形式モデルを先に作る | [記録](notes/ext-seam-alignment-plan.md) |
| connector・device・gate・直接指定の engine のコマンド固定 | pin の欄が無く `unsupported` と出る。起動時にも同じファイルを検証できる設計と互換性試験が備わったら足す | [記録](notes/ext-seam-alignment-plan.md) |
| 画像・動画生成の WASM 化 | `MediaJob` を宣言できるのは組み込みの adapter だけ。資格情報の対応の承認と、hook での同じ pin の検証が要る | [記録](notes/ext-seam-alignment-plan.md) |
| 外部の秘密の保管先（Vault など） | 今は OS の保管庫とファイルだけ。名前空間・認証・失効・削除の再試行・ログへの非露出を検証してから足す | [記録](notes/ext-seam-alignment-plan.md) |
| PostgreSQL / Aurora の Store | 契約にはあるが、指定すると拒否する。複数ホストの運用などの要求があれば、分離・SQL の制限・同時消費の試験と一緒に足す | [記録](notes/ext-seam-alignment-plan.md) |
| Console：プロジェクト独自のシナリオ | 未実装。キットのページの決まった手順で足りなくなったときに検討する。 | [console-ux-design](notes/console-ux-design.ja.md) §10 |
| 9 MCP コネクタと ChatGPT アプリの併用 | Codex の設定に cpt 以外の MCP サーバーがあると `chatgpt_tools` / `chatgpt_call` を断る。Codex の app-server に設定のサーバーを読ませない方法ができれば外せる。 | [handoff](notes/formal-handoff.md)、[connections](../reference/connections.md) |
| 利用上限の共有 | 利用上限の断りはコンパートメントごとに数えるため、同じ契約を使う別のコンパートメントも1回ずつ断られてから止まる。直す予定は書かれていない。 | [work](../formal/work/README.md) |
| 文書の parser の別 process 化 | 今は cpt と同じ process で動く。panic や資源の使い切りを分ける必要が出たら行う。 | [document](notes/document-media-port-plan.md) |
| 支払い手段の `status` | 手段に結果を照会する口が無く、`check` は `cpt act` の記録だけを読む。照会できる手段を最初に足すときに入れる案。 | [payment](notes/payment-concept.md) |
| ほかのエージェント決済の仕様 | Stripe の Shared Payment Token、Delegated Payment Spec、AP2、MPP は未実装。版が定まり、使いたい相手が決まってから作る。 | [payment](notes/payment-concept.md) |
| 支払いの本番での確認 | F-REGI の本番の画面構成と決済、x402 の本番ネットワークと他者の売り手は未検証。使う前に確かめる。 | [変更記録](../changes/payment-ledger-and-methods.md)、[cpt-x402](../../projects/x402/README.md) |
| 人間向けの文書 | 人には AI が伝えるので、後に回した。AI の説明だけでは足りない場面が分かったら、その分だけ書く。 | [決定](decisions/people-hear-it-from-the-ai.md) |
