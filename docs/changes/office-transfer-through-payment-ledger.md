# 総合振込を、支払いの共通の台帳を通して作れるようにする

`solo-office` の `pay file` は、これまで振込データを直接作っていました。`ext/office.toml` に `payment` を書くと、[cpt-payment](../../projects/payment/README.md) に支払いを登録し、手段のコネクタ（`bin/transfer.py`）が作ります。同じ区画の別の手段と、同じ `bill` を二重に走らせることがなくなり、銀行の明細で払いが付くと台帳も `settled` になります。書かなければ、動きは今までと同じです。設定は [solo-office の README](../../kits/solo-office/README.md) にあります。支払いの承認は、どちらでも本人だけです。

`cpt-payment` の動きは、次のように変わりました。

- **`cancel` が請求を手放します。** 前は、取り消した請求を二度と登録できませんでした。`prepared` からも取り消せます。前の版で取り消した支払いは、請求を持ったままです。その請求を登録し直すと、前と同じに `already_registered` で断ります。
- **`not_paid` を足しました。** 払われていないと確かめた `unknown` を、やり直せる状態に戻します。前の README は `cpt act settle … not-made` を案内していましたが、手段が `unknown` と答えたときは cpt が断るため、戻せませんでした。
- **`already_registered` が、請求を持つ支払いの `id` を `detail` に返します。** 新しい支払いの `id` は乱数になり、請求からは決まりません。登録済みの `id` はそのまま使えます。
- 手段は `{"state":"unknown","ended":true}` と答えて、期限を待たずに試行を終えられます。
- 断ったときは、標準エラーにも `cpt.error/1` を書きます。標準出力と終了コードは変わりません。

キットの新しい版は `cpt kit install` で入れ直します。`payment` を使い始めた帳簿には `approved` と `pay-payment` の行が入るので、前の版のキットには戻さないでください。
