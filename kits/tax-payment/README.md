# 納税の確認を Work にする

[scheduled-intake](../scheduled-intake/README.md) の時計と [cpt-payment](../../projects/payment/README.md) の区画別台帳を組み合わせます。予定の到来で開くのは確認用の Work です。

`cpt do --what "固定資産税の納付" --json` で設定案内を表示します。「固定資産税の支払い」で経理も候補になる場合は tax-payment を選びます。案内の表示では起票や決済を行いません。

1. 運用者が `cpt kit install kits/scheduled-intake` と `cpt kit install kits/tax-payment` を実行し、設定を確認して `cpt ext accept`。対象区画のラベルにはこのキットの `[intake.tax-review]` と `[recipe.tax-review]` を採ります。
2. cpt-payment の plan が返す definition の文字列を TOML として保存し、例えば `cpt def add demo /private/path/schedule.toml` で登録します。実際の区画とファイルを指定してください。
3. scheduled-intake の手順で定義の name を使い、予定より前に初回 tick を実行します。管理ツリー外の同じ SQLite を継続利用してください。初回起動より前の予定は自動で補われません。
4. `cpt intake poll --no-run` で確認用 Work を開きます。対象区画、source、schedule、発行時刻を確認し、イベントの occurrence と台帳を照合します。イベントは決済許可の根拠にはなりません。
5. 単発の予定が取り込まれたらタイマーを解除します。cron は毎年繰り返します。翌年のイベントでは元の票を引き渡せませんが、タイマーを残すと余分な Work が開きます。
