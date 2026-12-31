# 支払いの予定から結果の照合までを、払い方によらず追跡する

これまで cpt には支払いを扱う道具がなく、scheduled-intake の予定で確認用の Work を開くところまででした。次の3つを足しました。

- [cpt-payment](../../projects/payment/README.md)：支払いの共通の台帳です。請求の同一性、金額、時間枠、進み具合を持ちます。同じ請求は、どの手段でも一度しか走らせません。結果が分からないときは再送しません。手段は `ext/payment.toml` に接続の名前で登録し、送金の可否は `cpt act` の判断が決めます。
- [cpt-tax-slip](../../projects/tax-slip/README.md)：納付書を読み、cpt-payment に渡します。macOS では、確認済みの東京都の様式の画像を端末内で読めます。
- `cpt-browser bridge --procedure <名前>`：サイトごとの決まった手続きを、専用の接続として提供します（[projects/browser](../../projects/browser/README.md)）。最初の手続きは、F-REGI の納付画面で最後のボタンを押すことと、eLお支払サイトを開くことです。

[納税キット](../../kits/tax-payment/README.md)がこれらを組み合わせます。

既存の設定の移行は要りません。使う区画だけに登録を足してください。`cpt-browser` を更新したら `cpt-browser repair` を実行し、拡張を再読み込みします。古い拡張のままでは、手続きは何もせずに断ります。最後のボタンを押す接続は課金につながるので、`execute` を `irreversible` と宣言し、既存の委任規則に当たらないか確かめてください。本番の画面構成と決済は未検証です。
