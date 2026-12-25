# WASM の adapter / driver の fuel 上限を 5,000 万に変更

WASM の adapter と driver を 1 回呼ぶたびの計算量の上限を、2 億 fuel から 5,000 万 fuel に変えました。メモリの上限（64 MiB）、import なし、SHA-256 の pin、呼ぶたびに新しいインスタンスにする条件は変わりません。

- 以前は wasmi 0.40 の内部バイトコードに対する 2 億 fuel でした。wasmi 2 では fuel の単位が入力の Wasm 命令に対する安定したものへ変わり、同じ 2 億ではループするモジュールの停止が遅くなりました。
- 組み込みの Devin adapter で測った最も重い呼び出しは、wasmi 2 の単位で約 264 万 fuel でした。5,000 万はこの約 19 倍で、通常の adapter / driver には十分な余裕があります。ループだけを続けるモジュールは、30 秒を上限にする既存のテストでも fuel 切れで止まります。
- `cpt ext points` は新しい上限をそのまま `fuel` に出します。`cpt ext check` や実行時のエラーには、上限に達したモジュールに従来どおり `out of fuel` が出ます。

## 通らなくなるものと直し方

1 回の呼び出しで 5,000 万 fuel を超える自作の WASM adapter / driver は、`out of fuel` で失敗します。1 回の呼び出しで行う処理を減らすか、大きな入力を分割してください。組み込みの adapter / driver と同梱の WASM モジュールは、そのまま動きます。
