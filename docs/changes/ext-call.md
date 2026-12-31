# Python などのプログラムも、ほかの拡張の機能を約束で使えます（`cpt ext call`）

`[cpt.uses]` で許された機能を呼べるのは、これまで Rust のプログラムだけでした。`cpt ext call` と Python の `Cpt.use` で、どの言語のプログラムからも呼べます。中で動くのは Rust のクライアントと同じ処理です。呼ぶたびに受け入れと範囲を確かめ、固定したプログラムの写しだけを、時間と大きさの上限つきで動かします。書き方は [extending.md](../extending.md) の「ほかの拡張の機能を使う」にあります。

付属のキットでは `knowledge-factory` が最初に使います。

- `cpt-work-coverage` が約束 `cpt.work-corrections-read/1`（本人の訂正の一覧）を提供できます（[書き方](../../projects/workflow/README.md)）。
- `correction-flags.py` は、`ext/knowledge-factory.toml` に `[cpt.uses.corrections]` があれば、その約束で頼みます。使えないときは理由を言って止まり、隣のプログラムには替えません。
- `kit.toml` は `cpt.kit/3` になり、`cpt kit status knowledge-factory --compartment <c>` が、足りない宣言と足す文面を示します。必須ではないので、`ready` と終了コードは変わりません。

ほかの付属のキットは、ほかの拡張のプログラムを約束で使っていないので、`[uses]` を書いていません。

## 必要な作業

- **何もしなければ、これまでと同じです。** 宣言が無ければ、`correction-flags.py` は今までどおり `cpt` の隣の `cpt-work-coverage`（または `--coverage`）を使います。
- **宣言したら、`--coverage` を外します。** 両方あると、どちらを使うか決めずにエラーにします。
- **新しい `knowledge-factory` を入れる前に cpt を更新します。** `cpt.kit/3` を知らない古い cpt は、このキットを断ります。
