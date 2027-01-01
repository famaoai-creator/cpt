---
type: decision
state: accepted
checked: 2027-01-01
---
# 音声セッションは独立した CPT Voice が持ち、中核はデバイスの許可と監査を持つ

- **理由**：記録なし。
- **いまの姿**：セッション・ワーカー・割り込みは [`projects/voice`](../../../projects/voice/README.md)、収音と再生の許可・照合・監査は中核（[`src/capture_io.rs`](../../../src/capture_io.rs) など）が持つ。Voice は `cpt` コマンドと `cpt_client` を通す。音声フレームごとに CLI を起動したり JSON にしたりせず、`cpt.voice-stream/1` のバイナリーで流す。
- **出典**：[voice-concept.md](../notes/voice-concept.md)
