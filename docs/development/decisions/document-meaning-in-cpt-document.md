---
type: decision
state: accepted
checked: 2027-01-01
---
# 文書の意味は `cpt-document` で決め、外の crate は低い層の engine としてだけ使う

- **理由**：記録なし。
- **いまの姿**：タイトル・非表示・ノート・表・警告・由来は [`crates/cpt-document`](../../../crates/cpt-document/src/model.rs) が決める。network client・ML・OCR の依存は入れず、OCR は頼まれたときだけ端末内の engine で行う。engine の依存は [Cargo.toml](../../../crates/cpt-document/Cargo.toml) で版を固定している。
- **出典**：[document-media-port-plan.md](../notes/document-media-port-plan.md)
