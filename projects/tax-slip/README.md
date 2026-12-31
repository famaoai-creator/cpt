# cpt-tax-slip — 納付書を読む

税の納付書を読み、[cpt-payment](../payment/README.md) が払える形（`cpt.payment-document/1`）にして返します。支払いはせず、何も保存しません。納付番号は、このプログラムの外にはハッシュでしか出しません。

対象は、収納機関番号5桁・納付番号11桁または12桁・納付区分3桁の票です。形式が違う票は断ります。自治体、年度、期別、納期限、未納かどうかは読みません。別に確かめてください。

## 登録

`cargo build --locked -p cpt-tax-slip` でビルドし、`<config>/ext/tax-slip.toml` を書いて `cpt ext accept` で受け入れます。

```toml
[cpt]
scopes = ["demo"]

[cpt.provides."cpt.payment-document/1"]
command = ["/opt/cpt/cpt-tax-slip"]
sha256 = "…"                    # shasum -a 256 /opt/cpt/cpt-tax-slip
```

macOS で画像を読むときは、読み取りの補助プログラムをビルドし、その絶対パスと sha256 を `command` に足します。

```sh
swiftc projects/tax-slip/macos/scan.swift -o target/debug/cpt-tax-slip-scan
```

```toml
command = ["/opt/cpt/cpt-tax-slip", "--scanner", "/opt/cpt/cpt-tax-slip-scan", "…sha256…"]
```

補助プログラムの出力には納付番号が含まれます。直接起動したり、出力を保存したりしないでください。

## 渡し方

cpt-payment の `document` に、次のどちらかを渡します。

```json
{"photo": "/absolute/path/to/slip.heic"}
```

```json
{"typed": {"slip": {"agency":"00000","number":"00000000001","category":"000","tax_yen":12000}, "document_sha256": "…原本の sha256…"}}
```

番号は先頭のゼロを残し、区切りを外します。画像は端末の中だけで処理します。上限は 10 MiB、2400万画素、30秒です。読めるのは、確認した東京都の様式（255桁の QR が1個、12桁の納付番号、金額と納付番号の複数の印字）だけです。印字と QR の一致は、本物の証明にはなりません。`photo_unverified` は、別の様式、複数の QR、読み取りの失敗や不一致です。原本を見直し、必要なら手入力にしてください。
