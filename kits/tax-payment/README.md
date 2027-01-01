# 固定資産税などの納付

納付書を読み、予定の時刻に確認用の Work を開き、本人の確認のうえで一度だけ納付に進みます。共通の台帳は [cpt-payment](../../projects/payment/README.md)、納付書の読み取りは [cpt-tax-slip](../../projects/tax-slip/README.md)、画面の操作は [cpt-browser](../../projects/browser/README.md)、予定は [scheduled-intake](../scheduled-intake/README.md) が受け持ちます。

`cpt do --what "固定資産税の納付" --json` で設定の案内を出します。「固定資産税の支払い」でも同じ案内を出します。案内を出すだけでは、起票も決済もしません。

ブラウザの初期設定や途中からの再開は、管理ツリーで `cpt-browser onboard` を実行します。接続時の承認は納付の実行許可とは別です。

個別に設定するときは、本人用の `self` がある管理ツリーで `cpt-browser doctor` を実行します。初回は `cpt-browser setup` で表示されたフォルダをブラウザに読み込み、更新時は `cpt-browser repair` と拡張の再読み込みを行います。再度 `doctor` で接続を確かめてください。

## 用意

1. `cpt kit install kits/scheduled-intake` と `cpt kit install kits/tax-payment` を実行します。対象区画のラベルに、このキットの `[intake.payment-review]` と `[recipe.payment-review]` を入れます。
2. `ext/payment.toml` と `ext/tax-slip.toml` を、それぞれの README のとおりに書きます。
3. `cpt ext accept` で受け入れます。

カード情報と本人認証は、必ず本人が自分の端末の公式の画面に入れます。セッションや cpt には渡しません。

## 一件の流れ

1. `read` で納付書を読み、自治体、税目、期別、金額を原本と見比べます。[東京都の案内](https://www.tax.metro.tokyo.lg.jp/tozei_nouzei)と公式の画面で、受付、利用料、合計を確かめます。別の経路での納付、口座振替、処理中がないことも確かめます。
2. `plan` で登録します。返った `definition` を TOML として保存し、`cpt def add demo /private/path/schedule.toml` のように予定を登録します。scheduled-intake の手順で、予定より前に最初の tick を実行します。最初の起動より前の予定は、自動では補われません。
3. 時刻が来たら `cpt intake poll --no-run` で確認用の Work を開き、予定の `occurrence` と台帳を照らします。予定が来たことは、支払いの許可にはなりません。
4. 下のどちらかの手段で `execute` を一度だけ実行します。
5. 完了メールか納付履歴を確かめ、その証跡の sha256 で `settle` します。結果が分からないうちは再送しません。
6. タイマーを外します。cron は毎年くり返し、残すと余分な Work が開きます。

## 手段1：本人が eLお支払サイトで払う

`guide` だけの手段は、`execute` で URL を一度だけ返します。ブラウザで開くところまで任せるなら、接続を足します。

```toml
# connections.toml
[pay-eltax]
kind = "connector"
command = "/opt/cpt/cpt-browser"
args = ["bridge", "--procedure", "eltax-guide", "--mailbox", "{secrets}/browser-bridge"]
personal = true
effects = { prepare = "reversible" }
asked_by = { prepare = "payment" }

# ext/payment.toml
[methods.eltax-tab]
connection = "pay-eltax"
guide = "https://www.payment.eltax.lta.go.jp/"
schemes = ["jp-tax"]
currencies = ["JPY"]
```

`reference` には、`bridge_open` で origin `https://www.payment.eltax.lta.go.jp` を開いたセッションの ID を渡します。タブが開いたら URL を確かめ、`bridge_close` で制御を終えてから入力します。

## 手段2：F-REGI の最後のボタンまで頼む

**実際に課金されます。** [公式の直接納付の手順](https://eltax.f-regi.com/fc/direct/payment/flow)のうち、確認画面の「納付手続き実行」だけを頼みます。本番の画面での動作は未確認です。

```toml
# connections.toml
[pay-fregi]
kind = "connector"
command = "/opt/cpt/cpt-browser"
args = ["bridge", "--procedure", "fregi-card", "--mailbox", "{secrets}/browser-bridge"]
personal = true
effects = { prepare = "reversible", execute = "irreversible" }
spend = { execute = { amount = "total", currency = "currency", to = "items.payee" } }
asked_by = { prepare = "payment", execute = "payment" }

# ext/payment.toml
[methods.fregi]
connection = "pay-fregi"
schemes = ["jp-tax"]
currencies = ["JPY"]
prepare = true
```

`spend` は必ず書いてください。書いておけば、前からある広い act の規則が支払いを決めることはありません。

`execute` は一件ごとの判断を勧めます。規則に任せるなら、`autonomy.toml` に金額の上限と納付先を書き、`shadow` で自分の判断と合うかを見てから `live` にします（[金額を限って任せる](../../docs/reference/autonomy.md)）。

```toml
[[rule]]
decision = "act"
compartment = "demo"
to = ["pay-fregi"]
tools = ["execute"]
irreversible = true
mode = "shadow"
spend = { currency = "JPY", each = 50000, month = 200000, payees = ["jp-tax:00000"] }   # 納付先は plan の items.payee
```

`asked_by` も必ず書いてください。頼めるのは cpt-payment だけになり、同じ区画のエージェントが台帳を通さずに `execute` を呼ぶと断ります。二重払いの防止は台帳にしかないので、`asked_by` の無いまま `live` にしないでください。

1. `bridge_open` で origin `https://eltax.f-regi.com` を開き、そのセッションの ID を `reference` にして `prepare` を実行します。
2. 本人が、開いたタブでサイトを確かめ、拡張のアクセスを許可し、QR 画像とカード情報を入れて確認画面まで進みます。録画や画面の取得はしないでください。
3. 確認画面のタブを前に出したまま、同じ `reference` で `execute` を実行します。判断待ちなら `call.act` を確かめます。`execute` から120秒を過ぎると、押さずに断ります。
4. 拡張は、画面の収納機関番号・納付番号・納付区分と、税額・利用料・合計を照らし、全部合うときだけ一度押します。合わなければ `call.status` が `not_started` になり、`reason` に理由が出ます。直して `execute` をやり直せます。
5. 押した後の本人認証は端末で済ませます。押したことは、納付の完了ではありません。期限が過ぎたら状態は `unknown` になります。完了メールか納付履歴で確かめてください。
