# 署名つきの webhook で封筒を外部へ送る

従来、外部のエージェントへ HTTPS で送れるのは `kind = "http"` のチャンネルだけでした。秘密を Bearer でそのまま送り、封筒の ID を渡さないため、受け手は重複を見分けられず、cpt も送り直せませんでした。

- **ラベルに `kind = "webhook"` と書けます。** 同梱のプログラム `cpt-channel-webhook` が、封筒を `cpt.webhook/1` の JSON で POST します。秘密は送らず、時刻と本文の HMAC-SHA256 をヘッダーに付けます。
- **封筒の ID が本文に入ります。** 受け手がこの ID で重複を捨てるなら、`resend_by_id = true` と合わせて、取りこぼしを送り直せます（[channel-resend-by-id.md](channel-resend-by-id.md)）。

## 必要な対応

既存の設定は変わりません。使うときは `cargo install --path adapters/channel-webhook` で cpt の隣に入れます。設定と、受け手が確かめることは [adapters/channel-webhook/README.md](../../adapters/channel-webhook/README.md) にあります。
