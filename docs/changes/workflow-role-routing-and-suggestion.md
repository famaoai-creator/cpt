# Workflow の差し戻し担当指定と実績に基づく担当推薦

従来、差し戻し後の担当切り替えや過去の受け入れ済み Work からの役割引き継ぎ、類似 Work の検索は呼び出し側で手作業で行う必要がありました。

- `plan` / `run` に `--rework-role <role>` を追加しました。CPT が記録した差し戻し回数（`revision`）が 1 以上の版で指定した役割を使います。起動失敗や権限拒否では切り替えません。プロジェクト用計画（`plan-project` / `run-approved`）では使えません。
- `plan <work-id> --role-from <accepted-work-id>` を追加しました。同一区画で受け入れ済みの手動 Work の成果物ハッシュ（1〜128件）を再検証し、その版を担当した役割名だけを引き継ぎます。承認や過去の会話は引き継ぎません。
- `suggest-role <work-id> [--quality]`（スキーマ `cpt.workflow-role-suggestion/1`）を追加しました。同一区画・同形式の直近最大8件から目標文の3文字グラム類似度30%以上の候補を探し、`explanation` に `ja` と `en` の両言語で推薦・保留理由を返します。`--quality` 指定時は直近16版を現在の起動計画と `connection_profile_sha256` で照合し、ラプラス平滑化した受け入れ率（`adjusted_acceptance_bps`）、差し戻し数、類似度、平均入力ピーク、平均 `ask_ms` の順に比較します。照合できない版の除外理由は `profile_exclusions` に理由別件数で返ります。
- Workflow のストアに次回利用時、提出済み Work 検索用の索引（migration step 4: `submitted_by_work`）を自動追加します。

設定や保存済みデータの手動移行は不要です。オプションを省略した場合の既存動作は変わりません。使い方は [projects/workflow/README.md](../../projects/workflow/README.md#差し戻し後に別の担当へ切り替える) を参照してください。
