# WASM の adapter が `detect` で機械にある LLM を示せるようになりました

`cpt llms` と LLM の自動採用は、これまで組み込みの adapter の `probe` と検出 sign だけを使っていました。今回、adapter の WebAssembly wire に任意要求 `detect` を足し、`connections.toml` で sha256 を固定して読み込んだ WASM adapter も同じ検出に参加できるようにしました。

- 新しい SDK（`cpt_adapter::wire::serve`）で作ったモジュールは、`Adapter::detect` の答えをそのまま返します。`capabilities` に `detect` が無い古いモジュールにはこの要求を送らず、これまでどおり sign なしとして扱います。
- 見つけたエージェントのプログラムは、WASM adapter の内部名ではなく、そのモジュールを使う接続名で示します。同じモジュールを複数の接続名で使うときは曖昧なので、自動採用の対象にはせず情報だけを出します。
- 自動採用は、あくまで `connections.toml` にある定義をもう一度読み、同じ `adapter`・`adapter_sha256`（または sign の雛形全体）と一致するときだけです。検出だけで新しい接続を書いたり、名前が同じだけの定義を許したりしません。
- WASM adapter の sign は、使う前に件数・ポート・パス・文字列を検査します。プログラムの probe は `--version` または `--help` の1引数だけを実行します。1つでも不正な sign があれば、その adapter の検出一覧は使いません。
- WASM adapter の sign で環境変数のプレースホルダーに値は入れません。秘密を cpt に出させないためです。接続の雛形では `${adapter}`・`${adapter_sha256}` に固定したモジュールの値が入るので、API キーなどは key command で渡してください。

## 移行

WASM adapter を検出に参加させるには、今の `cpt-adapter` でビルドし直し、`capabilities` に `detect` を含めて `adapter_sha256` を更新してください。`cpt_adapter::export!` を使っている adapter は、`Adapter::detect` を実装するだけです。再ビルドしないモジュールは、これまでどおり動きますが検出には参加しません。

料金の既定値と、サインイン経由のコネクターの一覧・操作は、引き続き組み込みの adapter に限ります。境界の表は [docs/extending.md](../extending.md) にあります。
