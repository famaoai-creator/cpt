---
type: decision
state: accepted
checked: 2027-01-01
---
# 音声を外へ送るには、イベントの許可とラベルの `allow` の両方に送信先が要る

- **理由**：記録なし。
- **いまの姿**：連続収音・再生・外部送信・保存は別々の許可。Voice は外部接続の間、許可を確かめ直し、失効したらワーカーを止めて途中の応答 WAV を確定しない（[`projects/voice/src/stream.rs`](../../../projects/voice/src/stream.rs) の `ExternalPermit`、[仕様](../../../projects/voice/README.md#外部モデルの送信先)）。照合は CPT からワーカーへ渡す条件で、ワーカー自身の通信は囲っていない。
- **出典**：[voice-concept.md](../notes/voice-concept.md)
