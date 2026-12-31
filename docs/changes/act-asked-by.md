# 1つの拡張だけが頼める書き込み（`asked_by`）

コネクタの道具ごとに、頼んでよい拡張を `connections.toml` で決められるようにしました（[書き込みの判断](../reference/process.md)）。

```toml
asked_by = { execute = "payment" }
```

支払いの上限つきの規則を `live` にすると、エージェントが `cpt-payment` の台帳を通さずに手段を直接呼んでも、上限の中なら通りました。上限は守られますが、二重払いは防げません。`asked_by` を書いた道具は、その拡張のほかからの呼び出しを、規則や人の承認があっても断ります。

- プログラムは `cpt act request … --ext <名前>` で名乗ります。登録（`<config>/ext/<名前>.toml`）を人が受け入れていて、`scopes` に区画があるときだけ通ります。
- **宣言を書かなければ、動きは変わりません。** 宣言した道具では、宣言より前に頼まれて待っている書き込みも作りません。`cpt act withdraw` で取り下げてください。
- `cpt-payment` は、いつも `--ext payment` で頼みます。**この版の `cpt-payment` には、この版以後の cpt が要ります。** `ext/payment.toml` を書き換えたあとは、`cpt ext accept` が済むまで支払いを頼めません。
- 使っている支払い手段の接続に、`asked_by = { prepare = "payment", execute = "payment" }` を足してください（あるツールだけ）。
- **前の版の cpt は `asked_by` を読まず、断りもしません。** 版を戻すと直接の呼び出しがまた通るので、先に支払いの規則を `shadow` に戻してください。
