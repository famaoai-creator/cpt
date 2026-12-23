# 運用リファレンス

[入門](../README.md)で読み書きの判定を試した後、実際の作業に合わせて参照してください。コマンドの引数は `cpt help <コマンド>` でも確認できます。

## 最初の設定

やりたいことが決まっていれば `cpt do` から始められます（[やりたいことから始める](reference/start.md)）。仕組みを順に試すなら [最初の仕事](getting-started.md) です。`cpt guide` は管理ルートや作業区画がない段階でも使えます。既存環境では `cpt guide --compartment company-a`、導入済みのキットは `--kit meeting-minutes` も加えて確認します。

1. [管理ツリーとラベル](reference/access.md#layout)を確認し、顧客ごとに区画を用意します。
2. 共有する場合のみ、[契約](reference/access.md#agreement)に開示先と範囲を指定します。`cpt check` で共有対象と範囲外の両方を確認します。
3. [接続先](reference/network.md#allow)を必要なものに絞り、[隔離の限界](reference/agents.md#limits)を確認してから [`cpt run`](reference/agents.md#run) で起動します。
4. 判断を任せる場合は、[統制と規則](reference/autonomy.md#policy)を確認し、まず shadow で人の判断と比較します。

## 日々の確認

| 確認したいこと | 最初のコマンド | 詳細 |
|---|---|---|
| どの区画に属するか | `cpt which <path>` | [所属と読み書き](reference/access.md#rules) |
| 何が回答を待っているか | `cpt queue` | [質問への回答](reference/queue.md#ask) |
| どの作業に対応が必要か | `cpt work list`（提出済みは `--status delivered`） | [再試行と確認待ち](reference/work.md#run-work) |
| 案件がどこで止まったか | `cpt matter list` | [工程と遷移](reference/process.md#matter) |
| 書き込みが完了したか | `cpt act list` | [結果不明の扱い](reference/process.md#act) |
| 規則が何を決めたか | `cpt autonomy digest` | [判断の委任](reference/autonomy.md) |
| 監査記録が保たれているか | `cpt audit verify` | [監査ログ](reference/access.md#audit) |

## 機能別の仕様

- [区画の作成・契約・由来・監査](reference/access.md)
- [エージェントの起動と隔離](reference/agents.md)
- [文書・音声・画像の処理とツール](reference/media.md)
- [接続先とツールの権限](reference/network.md)
- [作業・取り込み・ループ](reference/work.md)
- [判断の委任と統制](reference/autonomy.md)
- [質問・送受信・保管期限](reference/queue.md)
- [案件・工程・書き込み・キット](reference/process.md)
- [フィルタ・判断・知識・決定](reference/records.md)
- [予定・会議・定義・機器](reference/agenda.md)
- [MCP・記憶・コネクタ・秘密](reference/connections.md)
- [期限・引き渡し・バックアップ・復元・予算](reference/lifecycle.md)

## 開発・連携

[コアと共通サービスの分担](core-model.md) · [公開 API と互換性](core-surface.md) · [拡張の作り方](extending.md) · [JSON Schema](../schemas/) · [形式検証](formal/README.md)

設計の背景は、[案件と工程](case-draft.md)、[窓口とスレッド](desk-concept.md)、[通信先の検査](egress-enforcement.md)、[知識の工場](knowledge-factory-plan.md)、[文書の読み取りと操作](document-media-port-plan.md)、[音声セッション](voice-concept.md)、[バックアップと復元](compartment-backup-restore-concept.md)を参照してください。
