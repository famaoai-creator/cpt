---
type: decision
state: accepted
checked: 2027-01-01
---
# キットの更新は、使われているピンの参照先と、人が直した写しを書き換えない

- **理由**：ピンの外れた工程や源は案件を止める。直したものを上書きすると個人化が失われる。
- **採らなかった案**：差分をまとめる道具を中核に持つこと。中核は差分を示すだけで、まとめるのはエージェントの仕事にする。
- **いまの姿**：工程の新版は別ファイルとして置き、影のピンの案を出す。プログラムと skill は、配られたままの控え（`upstream/`）と同じものだけを置き換え、違うものは `drift` として報告する。実装は [src/kit/customize.rs](../../../src/kit/customize.rs)、仕様は[キットを個人化し、更新を取り込む](../../reference/process.md#kit-customize)、テストは [tests/kit.rs](../../../tests/kit.rs)。
- **出典**：[キットの個人化と市場](../notes/kit-sharing-concept.md)
