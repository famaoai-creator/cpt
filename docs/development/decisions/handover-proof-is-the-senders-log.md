---
type: decision
state: accepted
checked: 2027-01-01
---
# 引き渡しの証明は、送った側の監査ログに残る manifest の SHA-256 が担う

- **理由**：記録なし（受け取った側だけで検証できる形は「要るときに足す」とだけある）。
- **採らなかった案**：束に入れる監査ログの抜粋だけで、受け取った側がハッシュの鎖を検証できるようにすること。
- **いまの姿**：`handover-pack` の行に manifest の SHA-256 と判定者を残す。束に入る `audit.jsonl` は読むための写し。`cpt handover verify` は manifest と照らし、送った側では監査ログとも照らす。実装は [src/handover.rs](../../../src/handover.rs)、仕様は[引き渡し](../../reference/lifecycle.md#handover)。
- **出典**：[期限と引き渡し](../notes/compartment-expiry-handover-concept.md)
