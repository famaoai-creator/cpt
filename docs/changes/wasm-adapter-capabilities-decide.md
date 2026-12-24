# WASM の adapter：持つ要求は `capabilities` で決まり、失敗は「無い」と読まない

WASM の adapter が後から足された要求（`program_version`、`usage_limit`、`explain_failure` など13個）を持つかどうかは、`describe` の `capabilities` だけで決まるようになりました。一覧に無い要求は送りません。一覧にある要求が失敗したら、それは失敗です。

- 以前は、モジュールの返すエラーの文面（`unknown variant` など）を照らして「この要求を知らない」と読んでいました。今、文面を読むのは `capabilities` を持たない古いモジュールだけです（その文面は、固定されたバイト列の中にあり変わりません）。
- 同梱の SDK（`cpt_adapter::wire::serve`）は、知らない要求に `{"err": ..., "kind": "unknown_request"}` と答えます。cpt はこの `kind` を読みます。
- 失敗しても先へ進める要求（`explain_failure`、`usage_limit`、`spilled_result`、`translate_hook`、`hosted`、`install_paths` など）が失敗すると、以前は黙って「言うことが無い」としていました。今は、要求ごとに1度だけ標準エラーに理由を書きます。`cpt ext check` は、モジュールが一覧に挙げたこれらの要求を小さな入力で1度ずつ呼び、失敗するものを `wrong` に出します（終了コード1）。
- `cpt ext check` の `warnings` は、WASM の adapter が公開していても cpt が組み込みの adapter にしか尋ねないもの（定価、検出、サインインのコネクター）を、代わりの書き方と一緒に出します。表は [docs/extending.md](../extending.md) にあります。
- WASM の adapter が `model_limits` で公開するモデルのウィンドウは、`cpt models` と文脈の計算で使われるようになりました。人の書いた値、組み込みの表の順に見て、どちらにも無いモデルだけです。`cpt models` の出力に `loaded` が増え、`source` は `adapter` になります。

## 通らなくなるものと直し方

- `capabilities` を返すのに、一覧に無い要求に答えていたモジュールは、その要求を呼ばれなくなります。`capabilities` に名前を足して、ビルドし直してください（`cpt_adapter::wire::CAPABILITIES` をそのまま返すのが簡単です）。同梱のモジュールと、今の SDK でビルドしたモジュールは、そのまま動きます。
- 一覧に挙げた要求が失敗するモジュールは、`cpt ext check` が終了コード1になります。エラーに出る要求を直してください。

`cpt ext list` は、プロセス、キット、証明のソルバーも出すようになりました（`kind` が `process`、`kit`、`proof-solver`）。あわせて、`cpt.fact/1`・`cpt.judgment/1`（要求と答え）、`cpt.ext/1`、`cpt.ext-points/1`、`cpt.ext-check/1` の JSON Schema を `schemas/` に足しました。
