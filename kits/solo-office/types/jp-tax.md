# `cpt.jp-tax/1`（必須）

国が決めた数字です。プログラムには数字を書かず、すべてここから読みます。`sources` に出典を並べ、改正があったら出典を見直してから `cpt def change` で差し替えます。年の数字が無い年の計算は、古い数字を使わずに断ります。

| キー | 意味 |
|---|---|
| `sources` | 出典。`office tax` の答えにも付く |
| `holidays` | 祝日。支払日と申告期限を次の営業日に直すのに使う（土日と年末年始は書かなくてよい） |
| `[[consumption]] rate, from, until` | 消費税の率と使える期間 |
| `[[without_invoice]] from, until, percent` | インボイスの無い仕入れで控除できる割合 |
| `small_purchase_until` | 少額特例（1万円未満は帳簿だけ）の終わり |
| `[simplified_percent]` | 簡易課税のみなし仕入率 |
| `[small_asset]` | 少額減価償却資産の1つの上限（期間ごと）と年の上限 |
| `[[income_brackets]]` | 所得税の速算表 |
| `business_tax_exempt` | 個人事業税の事業主控除 |
| `[year.<年>]` | その年の付加される税、青色申告特別控除、使える消費税の計算方法、基礎控除 |

例：[`examples/jp-tax.toml`](../examples/jp-tax.toml)（2026-12-24 に確認）
