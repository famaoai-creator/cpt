# 会議メモと Workflow が、`cpt-knowledge` の場所を書かずにノートを読めます

Voice の会議メモは `ext/voice.toml` の `knowledge` に、Workflow は `ext/workflow.toml` の `knowledge_cli`（無ければ `cpt` の隣）に、`cpt-knowledge` の場所を頼っていました。約束 `cpt.knowledge-find/1`（探す）と `cpt.knowledge-read/1`（版を指定して読む）で頼めるようになり、動くプログラムは `ext/knowledge.toml` の1か所で、sha256 で固定して決まります。

**今の設定は、そのまま動きます。** 移すのは任意です。

## 移し方

1. cpt、`cpt-knowledge`、`cpt-voice`、`cpt-workflow` を先に更新します。
2. `ext/knowledge.toml` に提供の宣言を書きます（[projects/knowledge](../../projects/knowledge/README.md)「ほかのプログラムに提供する」）。
3. `ext/voice.toml` は `knowledge` を消し、`[cpt.uses.find-notes]` と `[cpt.uses.read-note]` を書きます。`ext/workflow.toml` は `knowledge_cli` を消し、`[cpt.uses.read-note]` を書きます。
4. `cpt ext accept` で受け入れ、`cpt ext check` で `ready` になることを確かめます。

古い書き方と新しい書き方が両方あるとエラーにします。

提供する側のプログラムを Rust で書くときは、`cpt_client::uses::provide` と `uses::end` を使えます。
