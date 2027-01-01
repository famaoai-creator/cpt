# WASM の adapter が `detect` で機械にある LLM を示せるようになりました

`cpt llms` と LLM の自動採用は、これまで組み込みの adapter の `probe` と検出 sign だけを使っていました。今回、adapter の WebAssembly wire に任意要求 `detect` を足し、`connections.toml` で sha256 を固定して読み込んだ WASM adapter も同じ検出に参加できるようにしました。

- 新しい SDK（`cpt_adapter::wire::serve`）で作ったモジュールは、`Adapter::detect` の答えをそのまま返します。`capabilities` に `detect` が無い古いモジュールにはこの要求を送らず、これまでどおり sign なしとして扱います。
- 見つけたエージェントのプログラムは、WASM adapter の内部名ではなく、そのモジュールを使う接続名で示します。同じモジュールを複数の接続名で使うときは曖昧なので、自動採用の対象にはせず、接続名を添えて情報だけを出します。モジュールの sign が提案した接続は、この数に入れません。提案を貼っても、元の接続はそのまま採用されます。
- 自動採用は、あくまで `connections.toml` にある定義をもう一度読み、同じ `adapter`・`adapter_sha256`（または sign の雛形全体）と一致するときだけです。検出だけで新しい接続を書いたり、名前が同じだけの定義を許したりしません。
- WASM adapter の sign は、使う前に件数・ポート・パス・文字列を検査します。プログラムの probe は `--version` または `--help` の1引数だけを実行します。1つでも不正な sign があれば、その adapter の検出一覧は使いません。
- WASM adapter の sign で環境変数のプレースホルダーに値は入れません。秘密を cpt に出させないためです。接続の雛形では `${adapter}`・`${adapter_sha256}` に固定したモジュールの値が入るので、API キーなどは key command で渡してください。
- 組み込みの adapter から作ったモジュールを足しても、組み込みの検出と自動採用は変わりません。同じ名前の sign は組み込みのものを1度だけ使い、同じプログラムを使う接続は組み込みと並べて示します。
- `adoption = "local-only"` は、接続に書かれたアドレスがすべてこの機械のものかどうかも確かめます。localhost のサーバーが答えても、接続がほかへ送るなら `not_local` として採用しません。

## 通らなくなるもの

WASM adapter の `install_paths` は、どれも `describe` の `program` と同じファイル名で終わり、16件までにしてください。cpt はそこにあるプログラムを起動するからです。外れるものがあると、`install_paths` 全体を使わず、理由を標準エラーと `cpt ext check` に出します。PATH にあるプログラムには影響しません。直すには、パスを `program` に合わせてモジュールを作り直し、`adapter_sha256` を更新します。

## 移行

WASM adapter を検出に参加させるには、今の `cpt-adapter` でビルドし直し、`capabilities` に `detect` を含めて `adapter_sha256` を更新してください。`cpt_adapter::export!` を使っている adapter は、`Adapter::detect` を実装するだけです。再ビルドしないモジュールは、これまでどおり動きますが検出には参加しません。

料金の既定値と、サインイン経由のコネクターの一覧・操作は、引き続き組み込みの adapter に限ります。境界の表は [docs/extending.md](../extending.md) にあります。
