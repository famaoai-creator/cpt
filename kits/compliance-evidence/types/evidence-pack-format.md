# `cpt.evidence-pack-format/1`（必須）

監査・コンプライアンス証跡パックの形式です。

- `controls`: 必ず扱う統制（audit chain、人の監督、backup、restore rehearsal、権限境界、コストなど）。
- `required_sections`: パックに必要な節。
- `required_evidence`: 必ず名前と根拠を出す証拠。
- `cadence` / `retention`: 周期と保存期間の運用上の目安。

この定義は証拠の形式であって、統制を自動的に合格にするものではありません。
