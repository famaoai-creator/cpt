# 金額のある書き込みを、上限つきで規則に任せる

これまで `act` の規則は、接続・道具・取り消せるか・1日の件数だけを見て決め、引数の金額は見ませんでした。次の2つを足しました。

- `connections.toml` の `spend`：道具のどの引数が金額・通貨・相手先かを宣言します（[書き込みの判断](../reference/process.md)）。
- `autonomy.toml` の `act` の規則の `spend`：1回・1日・1か月の上限と、払ってよい相手を書きます（[金額を限って任せる](../reference/autonomy.md)）。統制パックは `[spend_max.<通貨>]` で上限を下げられ、Cedar は `context.spend` を読めます。

**宣言を書かなければ、動きは変わりません。** 宣言を足した道具では、次が変わります。

- 前からある規則（TOML も Cedar の permit も）は、その道具を決めなくなり、人に回ります。任せ続けるには、規則に `spend = { currency, each, month, payees }` を足します。
- 金額・通貨・相手先が読めない書き込みは断ります。宣言より前に頼まれて待っているものも同じです。`cpt act withdraw` で取り下げ、頼み直してください。

`cpt autonomy show` が出す `act` の規則の Cedar の文には、`context.spend` の条件が加わります。規則の id は変わりません。前の版の cpt は、規則の `spend` とパックの `spend_max` を知らない項目として断ります。版を戻すときは、先に外してください。
