# 別の拡張の機能を「あれば使う」と宣言し、使えるかを確かめられます

拡張の登録（`<config>/ext/<名前>.toml`）の `[cpt]` に、提供する機能（`provides`）と、使ってよい機能（`uses`）を約束の名前で書けるようになりました。`cpt ext resolve <拡張> <用途> --compartment <c>` が、使えるか、使えないなら何が理由かを答えます。`cpt ext check` は、すべての用途を `uses` に出します。書き方は [extending.md](../extending.md) の「ほかの拡張の機能を使う」、理由は[設計の文書](../development/notes/capability-use-concept.md)にあります。

いまは宣言と確認だけです。`cpt-meeting`、Playground、Console はまだこれを使わず、Voice の設定は今までどおりです。

今の登録ファイルは、そのまま読めます。対応は要りません。`provides` か `uses` を書くときは、次の3点に気を付けてください。

- **古い cpt では読めなくなります。** `[cpt]` の知らない項目は断られるためです。先に cpt を更新し、古い cpt に戻すときはこの2つの項目を消してください。
- **`cpt ext check` が終了コード 1 になることがあります。** `need = "required"` の用途が使えないときと、`provides` のプログラムが `sha256` と違うときです。プログラムを入れ直したら `sha256` を直し、`cpt ext accept` で受け入れてください。
- **セッションの案（`cpt ext propose`）には書けません。** これらを持つ登録を案で置き換えることもできません。人が書いてください。

検査したモデル：[docs/formal/boundaries/capability_use.py](../formal/boundaries/capability_use.py)
