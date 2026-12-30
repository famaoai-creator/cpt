# 都税のカード納付に向けた確認と引き渡し

従来の scheduled-intake は予定に応じた Work の開設までを扱い、納付書ごとの確認状態は管理していませんでした。[納税キット](../../kits/tax-payment/README.md)と [cpt-payment](../../projects/payment/README.md) を追加しました。票の原本・金額・予定時刻を照合し、同一区画での重複案内を防ぎ、本人が確認した結果を記録できます。決済や未納照会は行いません。

既存設定の移行は不要です。利用する区画だけに payment の保存範囲と tax-review の取り込み設定を追加し、[運用手順](../operations.md)に従って登録を確認してください。
