---
type: decision
state: accepted
checked: 2027-01-01
---
# 音声の指示は、押している間だけ録り、この機械で文字にし、入力欄に入れるだけにする

- **理由**：録音を始めるのは人、という原則を守るため。ブラウザの音声認識は音声を外へ送る。言葉からコマンドを推し量ると、外れたときに困る。
- **採らなかった案**：切り替え式、声の検出、呼びかけの言葉、ブラウザの Web Speech API、声から意図を当てはめること。
- **いまの姿**：`projects/console/assets/voice.js` と `POST /api/voice`（`projects/console/src/server.rs`、60 秒まで）。文字起こしは登録した提供元（`[cpt.uses.dictate]` か `[voice]`）が行う。自動では送らない。仕様は [projects/console/README.md](../../../projects/console/README.md)「声で入力する」。
- **出典**：[console-ux-design.ja.md](../notes/console-ux-design.ja.md) §8、§12
