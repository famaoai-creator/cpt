---
type: decision
state: accepted
checked: 2027-01-02
---
# 規則の枠は規則の形で書き、足した後の全体と比べる

- **決めたこと**：AI に任せてよい規則の上限を、コンパートメントごとに `controls/rule-frames/<compartment>.toml` へ、`autonomy.toml` と同じ `[[rule]]` の形で書く。案を足した後に同じ判断を行う live の規則すべてを、1つの関数（`src/frame/rules.rs` の `judge`）で枠と比べる。件数と金額は合計で比べる。狭いと言い切れないものは枠の外とする。枠だけでは案に印が付くだけで、何も自動で適用しない。
- **理由**：`controls/` は人だけが受け入れるので、守り方を足さずに済む。規則と同じ形なら、書き方を新しく覚えなくてよい。案を1本ずつ比べると、小さな規則を重ねて超えられる。
- **採らなかった案**：ラベルの枠のファイルに書く（ラベルの形で読むので、古い cpt が枠全体を読めなくなる）。統制パックに書く（パックは人の規則も締めるが、枠は AI に任せる範囲で、人の規則は縛らない）。
- **残した限界**：Cedar の規則は比べられず、枠の外とする。Cedar から外した規則は、戻す案を区別できない。
- **いまの姿**：[判断の委任と統制](../../reference/autonomy.md#rule-frame)、モデルは `docs/formal/boundaries/rule_frame.py`、`rule_frame_taken.py`。外した規則を戻す案は、ラベルと[同じ考え方](taken-away-stays-away.md)で人に聞く。影モードで、`rule` の規則の答えを人の答えと比べられる。枠の中の案は、[期限付きで有効にできる](rules-in-effect-for-a-time.md)。
- **経緯**：[アクターへの統一の計画](../notes/actor-unification-plan.md)、[枠の中なら任せる決定](settings-delegated-within-a-frame.md)
- **出典**：2027-01-02 の運用者の依頼（計画の次の段階を進める）。形と置き場所は、その依頼の範囲で実装時に選んだ。
