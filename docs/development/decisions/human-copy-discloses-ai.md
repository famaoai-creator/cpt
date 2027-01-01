---
type: decision
state: accepted
checked: 2027-01-01
---
# 人のコピーのキャラクターは、AI である表示と本人の同意の参照が無ければ読み込まない

- **理由**：人のコピーを本人と混同させないため。
- **いまの姿**：`ai_proxy = true`、`badge_text`、空でない `consent_ref` を読み込みのときに求める（`projects/companion/src/pack.rs`）。表示側も `ai_proxy` が `true` でないイベントを捨てる（`projects/companion/adapters/companion-client.mjs`）。テストは `projects/companion/tests/companion_tests.rs` の `human_copy_requires_consent_ref_and_ai_proxy_true`。
- **出典**：[companion-concept.md](../notes/companion-concept.md) §4.1、§6
