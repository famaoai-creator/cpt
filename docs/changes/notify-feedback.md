# cpt-notify にフィードバック（人の反応の記録と方針変更の提案）を追加

## 以前の動作

通知判定層（`cpt-notify`）は決定と理由を台帳に記録していましたが、判定が当たっていたかを残す場所がありませんでした。知らせてよかったか、早すぎたか、黙って見落としたかを後から数えることができず、方針（`<config>/ext/notify.toml`）の調整は勘に頼るしかありませんでした。

## 新しい動作

中核（`src/`）は変更していません。`projects/notify` に次を追加しました。

- **人の反応の記録**: `cpt-notify feedback <fact-key|candidate-id> --verdict useful|too-early|too-late|unneeded|acted [--note <text>]` で、記録済みの決定に対する反応を区画ごとの台帳に残します。同じ事実への新しい記録が、その人の現在の評価になります。
- **観測**: `cpt-notify observe` が状態から反応を導出します。知らせる／まとめる判定の事実が候補でなくなれば `resolved`（本人が対応した証明ではありません）、7日たっても開いたままで人の反応がなければ `no_response` を、一度だけ記録します。
- **集計**: `cpt-notify report` が、有用率（人の評価のうち `useful` の割合、種類ごとにも）、反応の内訳、黙った決定の事後検証（理由コード別の件数、見落としの候補）を表示します。
- **方針変更の提案**: 同じ種類の事実3件以上に同じ訂正（`unneeded` / `too-early` / `too-late`）が付いたとき、`report` が方針ファイルの変更提案を差分（TOML断片）と根拠の件数つきで表示します。観測した反応、とくに沈黙（`no_response`）だけでは決して提案しません。**提案は自動適用しません**。方針が変わるのは、人が `notify.toml` を編集して `cpt ext accept` したときだけです。
- live の決定は、届いた（`delivered`）ものだけを観測します。
- 台帳のマイグレーション（step 3）で `feedback` テーブルと、決定への `candidate_id` / `fact_key` / `verdict` 列を追加しました。既存の決定の列は、記録済みの値から埋めます。反応の記録は180日残ります。
- スキーマ `cpt.notify-feedback/1`、`cpt.notify-report/1` を `projects/notify/schemas/` に追加しました。
- 形式モデル `docs/formal/projects/notify_judgment.py` に、方針は人の承認なしに変わらないこと（P7）と、人の訂正3件なしに提案が出ないこと（P8）を追加しました。

## 移行

既存の設定への影響はありません。台帳は次回実行時に自動でマイグレーションされます。`observe` は `tick` の後に定期実行すると、観測した反応が溜まります。
