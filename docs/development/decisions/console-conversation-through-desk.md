---
type: decision
state: accepted
checked: 2027-01-01
---
# Console の会話は desk を通し、Console は会話のために `cpt ask` を起こさない

- **理由**：Console がエージェントのストリームを持つと、Console がエージェントのホストになり、端末と並ぶ2つ目の道ができる。
- **採らなかった案**：Console から `cpt ask` のストリームを直接受ける。
- **いまの姿**：会話の画面は `ext:desk` と `ext:desk-chat`（[projects/console/README.md](../../../projects/console/README.md)「会話」）。スレッドにも desk の `continue` で直接話せる。動いている様子は desk が `cpt ask --events` から記録する。`cpt ask` を Console が呼ぶのは、質問の回答を採点する `projects/console/src/panels/answer_metrics/checks.rs` だけ。
- **出典**：[console-ux-design.ja.md](../notes/console-ux-design.ja.md) §7.2、§11
