# cpt-x402 — x402 で一つ買う

[cpt-payment](../payment/README.md) の支払い手段です。[x402](https://github.com/x402-foundation/x402) の版2に対応した売り手から、URL の中身を一つ、ドル建てのステーブルコイン（USDC など）で買います。

**本番のネットワークと、ほかの人の売り手では、まだ試していません。** 確かめたのは、仕様書の例の署名との一致と、試験用ネットワークでの[4通りの支払い](#base-sepolia-で試す)までです（売り手は自作）。使うときは、試験用のネットワーク（Base Sepolia、`eip155:84532`）から始めてください。

| できる | できない |
| --- | --- |
| `exact` 方式、EVM のネットワーク、EIP-3009 の送金 | ほかの方式（`upto` など）、Solana など、Permit2 |
| 運用者が書いた品目を、1件ずつ GET で買う | 売り手に言われた相手や値段での支払い、本文を送る買い物 |
| 1セント単位の値段 | 1セント未満の値段、ドル以外の通貨 |
| 署名した送金が期限内に一度だけ使えるようにする | 送った署名の取り消し、返金 |

x402 に対応していない相手（税、ふつうの請求書）には払えません。

## 設定

**専用の財布を新しく作り、失ってもよい額だけを入れてください。** この手段は秘密鍵を持つので、鍵が漏れれば中身はすべて失われます。cpt の金額の上限は、cpt を通した支払いにしか効きません。

1. `cargo build --locked -p cpt -p cpt-payment -p cpt-x402` でビルドします。
2. 買ってよいものを `<config>/x402.toml` に書きます。

   ```toml
   [tokens.usdc-test]                       # Base Sepolia の USDC
   network = "eip155:84532"
   asset = "0x036CbD53842c5426634e7929541eC2318f3dCF7e"
   name = "USDC"                            # コントラクトの EIP-712 の名前。本番の Base では "USD Coin"
   version = "2"
   decimals = 6

   [offers.market-data]
   url = "https://api.example.com/premium-data"
   token = "usdc-test"
   pay_to = "0x209693Bc6afc0C5328bA36FaF03C514EF312287C"
   ```

   `asset`・`name`・`version`・`decimals` はトークンの発行者の資料で、`pay_to` は売り手の資料で確かめてください。大文字と小文字の混ざったアドレスは、検査用の符号が合わなければ断ります。
3. 秘密鍵（32バイトの16進）を `cpt secret set <区画> x402` で入れます。
4. `connections.toml` に接続を足します。

   ```toml
   [pay-x402]
   kind = "connector"
   command = "/opt/cpt/cpt-x402"
   args = ["serve", "--offers", "/home/me/.config/cpt/x402.toml", "--out", "{work}"]
   env = { CPT_X402_KEY = "{secret:x402}" }
   hosts = ["api.example.com"]
   effects = { execute = "irreversible" }
   spend = { execute = { amount = "total", currency = "currency", to = "items.payee" } }
   asked_by = { execute = "payment" }
   ```
5. `<config>/ext/payment.toml` に手段を足し、`cpt ext accept` で受け入れます。

   ```toml
   [methods.x402]
   connection = "pay-x402"
   schemes = ["x402"]
   currencies = ["USD"]
   ```

規則に任せるときの相手先は、送金先の口座そのものです。まず `mode = "shadow"` で様子を見てください。

```toml
spend = { currency = "USD", each = 200, month = 1000, payees = ["x402:eip155:84532:0x209693Bc6afc0C5328bA36FaF03C514EF312287C"] }
```

## 買う

まず値段を聞きます。支払いはせず、秘密鍵も使いません。

```console
$ cpt-x402 quote --offers ~/.config/cpt/x402.toml market-data
{"amount":150,"currency":"USD","payee":"x402:eip155:84532:0x209693Bc6afc0C5328bA36FaF03C514EF312287C"}
```

この3つを `cpt-payment` の `plan` に書き、`execute` では `method` を `x402`、`reference` を品目の名前にします。`fee` は0です（送金の手数料は、売り手の側が払います）。`bill` には、何のための買い物かを決めた文字列（`x402:market-data:2027-01` など）の SHA-256 を入れます。同じ `bill` は二度買えません。

金額は1セントを1セント分のトークンとして数えます。トークンが1ドルの価値を保つかは確かめません。

## 何が起きるか

1. 売り手に値段を聞き直します。ネットワーク、トークン、送金先、金額のどれかが承認した内容と違えば、何も送らずエラーを返します。
2. 送金に署名します。使えるのは一度だけで、期限は、売り手の示す時間と試行の期限（120秒以内）の早いほうです。
3. 署名を一度だけ送り、答えを読みます。
   - 売り手が「この送金が済んだ」と答えたときだけ `reported` です。
   - それ以外は、断られたときも `unknown` です。**署名を受け取った売り手は、何と答えても、期限までは送金を実行できる**ためです。

接続の `{work}`（区画の `work/pay-x402/`）に、試行ごとに2つのファイルを残します。買った中身は、外から来た信頼できないデータとして扱ってください。

- `<試行>.json`：送る前に書く記録です。送金元、送金先、トークンの量、送金の番号（`nonce`）、期限、結果が入ります。秘密鍵と署名は入りません。同じ試行をもう一度頼まれても、この記録があれば送りません。
- `<試行>.body`：買った中身（8 MiB まで）です。受け取りに失敗しても、支払いは `reported` のままです。

### `unknown` になったら

期限（`valid_before`）を過ぎるまで待ち、ブロックチェーンの閲覧サイトで送金元の財布の履歴を見ます。`nonce` の一致する送金があれば `settle`、無ければ `not_paid` です。期限を過ぎた署名は、もう使えません。`transaction` があれば、その番号で探せます。

## Base Sepolia で試す

`tests/kit_cli/x402/trial.py` は、価値のない試験用の USDC で、実際のブロックチェーンに対して4通りを試します。売り手はこのプログラムが手元で演じ、送金は公開の仲介サーバー（`https://x402.org/facilitator`）が実行します。手数料用の ETH は要りません。

| 場合 | 売り手がすること | 期待する結果 |
| --- | --- | --- |
| `ok` | 送金を済ませて答える | `reported`。送金された |
| `lost` | 送金を済ませ、答えずに切る | 結果は不明のまま。送金された |
| `dropped` | 送金せずに切る | 結果は不明のまま。送金されない |
| `expired` | 期限が切れてから送金しようとする | 結果は不明のまま。送金されない |

送金されたかは、売り手の答えではなく、トークンのコントラクトに送金の番号（`nonce`）を聞いて確かめます。ネットワークは Base Sepolia に固定で、本番には向けられません。設定、規則、秘密は一時フォルダに作るので、ふだんの cpt には触れません。

1. 試験専用の財布を2つ作ります（払う側と受け取る側）。本番で使う鍵は使わないでください。
2. 払う側の鍵（32バイトの16進）をファイルに入れ、自分だけが読めるようにします。`CPT_X402_KEY="$(cat <ファイル>)" cpt-x402 address` で、その鍵のアドレスが出ます。
3. [Circle の配布ページ](https://faucet.circle.com/)で Base Sepolia を選び、そのアドレスに試験用の USDC をもらいます。4通りで0.04必要で、減るのは0.02です。
4. 次を実行します。全部で5分ほどかかります。

   ```sh
   cargo build --locked -p cpt -p cpt-payment -p cpt-x402
   python3 tests/kit_cli/x402/trial.py --key-file <ファイル> --pay-to <受け取る側のアドレス>
   ```

どれかが期待と違えば、終了コード1と `"passed": false` で知らせます。

2026-12-31 に実行した結果は、4通りとも期待どおりでした。

| 場合 | cpt-payment の状態 | コントラクトの答え | 取引 |
| --- | --- | --- | --- |
| `ok` | `reported` | 送金された | [`0x30e90318…`](https://sepolia.basescan.org/tx/0x30e90318240f8c77bb9f78baffc57187eb85e2d8047017b3e812bbd6e8354cde) |
| `lost` | `running`（期限後は `unknown`） | 送金された | [`0xe30d81e4…`](https://sepolia.basescan.org/tx/0xe30d81e467f701e5a694a6ef2cd8f3cbc633d0fcd11f1001224ce8e1f92b128b) |
| `dropped` | 同上 | 送金されていない | なし |
| `expired` | 同上 | 送金されていない | なし |

払う側の残高は、送金された2件分の0.02 USDCだけ減りました。

## 検証

```sh
cargo test --locked -p cpt-x402
cargo build --locked -p cpt -p cpt-payment -p cpt-x402
python3 -B -m unittest discover -s tests/kit_cli/x402 -v
python3 docs/formal/projects/stablecoin_purchase.py
```

署名は、仕様書の例（版2、5.2.1）が例の支払人に戻ることと、別の実装（`eth-account`）が作った署名と一致することを確かめています。
