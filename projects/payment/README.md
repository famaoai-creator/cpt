# cpt-payment — 支払いの共通の台帳

何を・いくら・いつまでに払うかと、その進み具合を区画ごとに記録します。請求の読み方と払い方は知りません。請求は別の拡張が読み、支払いは登録した手段（コネクタ）が `cpt act` の判断を経て行います。カード情報、認証コード、請求の番号は、台帳にも手段への依頼にも入りません。

| 受け持ち | だれが |
| --- | --- |
| 原本を読み、請求の同一性と金額を出す | `cpt.payment-document/1` を提供する拡張（[cpt-tax-slip](../tax-slip/README.md) など） |
| 一つの請求を、同時に二つの支払いで走らせず、結果が分かるまで再送しない | cpt-payment |
| してよいかを決める | `cpt act`（`autonomy.toml` の規則、または人の判断） |
| 実際に払う | `cpt.payment-method/1` を守るコネクタ（[cpt-browser の手続き](../browser/README.md)、[solo-office の総合振込](../../kits/solo-office/README.md)、[cpt-x402](../x402/README.md) など） |

請求書の管理や入金の記帳は帳簿の役目です。帳簿には、ここが返す `id` だけを控えてください。

## 設定

`cargo build --locked -p cpt -p cpt-payment` でビルドし、運用者が `<config>/ext/payment.toml` を書いて `cpt ext accept` で受け入れます。

```toml
[cpt]
scopes = ["demo"]

[cpt.uses.document]                     # 原本を読む拡張。手入力だけなら不要
contract = "cpt.payment-document/1"
need = "optional"

[methods.eltax]                         # 人が自分で払う場所を示すだけ
guide = "https://www.payment.eltax.lta.go.jp/"
schemes = ["jp-tax"]
currencies = ["JPY"]

[methods.fregi]                         # コネクタが払う
connection = "pay-fregi"
schemes = ["jp-tax"]
currencies = ["JPY"]
prepare = true
```

| 手段の項目 | 意味 |
| --- | --- |
| `connection` | `connections.toml` のコネクタの名前。`prepare` と `execute` のツールを呼びます |
| `guide` | 人が払う場所の https の URL。`connection` もあれば、その `prepare` で場所を開きます。`execute` は呼びません |
| `schemes` | 払える支払先の種類（`jp-tax:00000` の `jp-tax`） |
| `currencies`、`max_items` | 払える通貨と、一度に払える請求の数（既定は1） |
| `prepare` | 先に `prepare` で用意が要るか（人が入力するタブなど） |

`connection` のコネクタは、`execute` を必ず `irreversible` と宣言し、金額の場所を `spend = { execute = { amount = "total", currency = "currency", to = "items.payee" } }` と書いてください。`spend` があると、規則は金額の上限と相手先を書いたものだけが決めます（[金額を限って任せる](../../docs/reference/autonomy.md)）。コネクタ自身が本人の承認を確かめる手段（`solo-office` の総合振込）では、省いてもかまいません。コネクタは台帳を知りません。台帳を通さない呼び出しを断るため、`asked_by = { prepare = "payment", execute = "payment" }` も必ず書いてください（あるツールだけ。[書き込みの判断](../../docs/reference/process.md)）。cpt-payment は `payment` という名前で頼むので、設定は `ext/payment.toml` に置き、`scopes` に対象の区画を入れます。

## 操作

対象区画のフォルダで、セッションの外の運用プログラムから、標準入力に JSON を1件（64 KiB まで）渡します。請求の番号を引数・履歴・チャットに入れないでください。

```json
{
  "document": {"photo": "/absolute/path/to/slip.heic"},
  "do": {"op": "plan", "payment": {
    "schema": "cpt.payment-request/1", "compartment": "demo",
    "items": [{"payee": "jp-tax:00000", "bill": "…64桁…", "amount": 12000, "document_sha256": "…64桁…"}],
    "currency": "JPY", "fee": 123, "total": 12123,
    "not_before": "2027-01-04T08:30:00+09:00", "expires": "2027-01-04T09:00:00+09:00"
  }}
}
```

`document` は、読む拡張へそのまま渡す値です。`plan`・`prepare`・`execute`・`settle` に付けると原本を読み直し、`payment` と違えば `document_mismatch` で断ります。金額は通貨の最小単位の整数で、`total` は `items` と `fee` の合計です。時間枠は分単位で、開始を含み終了を含まない最大24時間です。納期限とは別に決めます。形は [schemas/](schemas/) にあります。

| op | 追加する項目 | 結果 |
| --- | --- | --- |
| `read` | `document` だけ | 読んだ `items` を返す。台帳は変えない |
| `plan` | `payment` | `planned`。`id`、`version`、予定の定義 `definition`、その識別子 `occurrence`、払える手段 `methods` を返す |
| `status` | `id` | 今の状態と `version` |
| `cancel` | `id`、`version` | `planned` か `prepared` を `cancelled` にし、請求を手放す。同じ請求は、新しい `plan` で登録できる |
| `prepare` | 下の6項目 | `prepared`。手段に用意を頼む。お金は動かない。やり直せる |
| `execute` | 下の6項目 | `running`。手段に一度だけ頼む。案内だけの手段は `open_manually` を返す |
| `check` | `id`、`version` | 頼んだ結果を `cpt act` の記録から読む。手段には何も頼まない |
| `not_paid` | `id`、`version`、`payment`、`unpaid_confirmed`、`reason` | 払われていないと確かめた `unknown` を、やり直せる状態に戻す。理由を `not_paid` に残す |
| `settle` | `id`、`version`、`payment`、`evidence`、`receipt_sha256` | `settled`。`evidence` は `receipt`・`statement`・`inquiry` のどれか |

`prepare` と `execute` の6項目は、`id` と `version`、`method`（手段の名前）、`reference`（ブラウザのセッションなど。無ければ `null`）、`occurrence`、`payment`、`unpaid_confirmed` と `service_available`（未納と受付を人が確かめたら `true`）です。`methods` が複数でも選びません。使う人が名指します。失敗しても別の手段には替えません。

成功は終了コード0、拒否は2と `error` です。`submitted` の `null` は、お金が動いたかもしれないという意味です。未納の証明には使えません。

## 状態

```text
planned ─ prepare → prepared ─ execute → running ─ 手段が払ったと答えた → reported ─ settle → settled
   └────────────── execute ───────────────┘ │  └ 期限までに分からない → unknown ─ settle → settled
                                             │                              └ not_paid → 元の状態
                                             └ 何も始まっていない → 元の状態（やり直せる）
```

- `running` は、手段に頼む前に書きます。頼んだ直後に落ちても、再送はしません。期限は `execute` から120秒以内で、予定の終了も超えません。
- `check` で元に戻るのは、始まっていないと分かったときだけです。手段がエラーを返した、判断が取り下げ・却下になった、接続経由と記録された試行で期限後も cpt に依頼の記録がない、のどれかです。
- `unknown` では、`attempt.act` を `cpt act show` で見て、支払先の履歴を確かめます。払われていないと確かめられたら `not_paid`、払われていたら `settle` です。手段がまだ動ける `running` の間は、どちらも断ります。
- `attempt.via_connector` は実行時に接続を使う予定だったかを示します。手動案内（`false`）と旧記録（項目なし）では、依頼の記録がないだけで未払いとは判断しません。設定を変更しても同じです。履歴で確認し、支払済みなら `settle`、未払いを確認できた場合だけ `not_paid` を使います。
- 更新には `status` などが返した `version` をそのまま使います。先の版を指定しても予約にはなりません。
- `store_unconfirmed_check_status`、`conflict_check_status`、出力の消失では、まず `status` を見ます。

一つの請求を持てる支払いは、同時に一つだけです。登録済みの請求を `plan` すると `already_registered` で断り、`detail` にその請求を持つ支払いの `id` を返します。`plan` の答えを失ったときも、これで見つかります。

一意性は、区画の台帳の中だけで守ります。ほかの区画、番号を変えた再発行、ほかの経路の支払いは見つけられません。hold は、受付時と、手段に頼む直前に確かめます。

## 手段を足す

`cpt.payment-method/1` を守る MCP コネクタを `connections.toml` に置き、`[methods.<名前>]` を足します。接続には上の `effects`・`spend`・`asked_by` を書きます。cpt と cpt-payment は変えません。

- `execute` は `attempt`、`reference`、`items`、`currency`、`fee`、`total`、`expires`（Unix 秒）を受け取ります。`attempt` は試行ごとに違うので、冪等キーに使えます。
- `isError` は、何も始まっておらず、この後も始まらないときだけ返します。`expires` を過ぎたら始めません。
- それ以外は、本文に JSON を返します。支払いが済んだと確認できたら `{"state":"reported"}`、それ以外は `{"state":"unknown"}` です。
- 払われたかは分からないが、その試行ではもう何もしないなら（ファイルを渡した、など）、`{"state":"unknown","ended":true}` を返します。期限を待たずに `unknown` になります。
- 接続の秘密は `connections.toml` の仕組みで渡します。依頼の引数では受け取りません。

検証は、リポジトリ直下で次を実行します。

```sh
cargo test --locked -p cpt-payment -p cpt-tax-slip
cargo build --locked -p cpt -p cpt-payment -p cpt-tax-slip -p cpt-browser
python3 -B -m unittest discover -s tests/kit_cli/tax-payment -v
```
