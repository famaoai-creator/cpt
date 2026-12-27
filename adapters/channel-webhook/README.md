# cpt-channel-webhook

`cpt send` の封筒を、署名を付けて HTTPS で外部のエージェントやサービスに渡すチャンネルのプログラムです。送るかどうか、フィルター、記録、送り直しは cpt が受け持ち、このプログラムは運ぶだけです。読む機能はありません。

## 設定

```sh
cargo install --path adapters/channel-webhook     # cpt の隣に入れる
openssl rand -hex 32                              # 受け手と共有する秘密を作る
cpt secret set company-b agent-hook               # その秘密を入れる（端末で人が入力）
```

```toml
# company-b/.label.toml
[channel.agent]
kind = "webhook"
token = "agent-hook"                              # 署名に使う秘密（32文字以上）
to = ["https://agent.example/cpt"]                # 送ってよい URL
resend_by_id = true                               # 受け手が下の約束を守るときだけ
```

- **URL：** https か、この機械（`localhost`・`127.0.0.1`・`[::1]`）への http だけです。200文字までで、資格情報、クエリ、フラグメントは書けません。URL は監査ログに残るので、パスにも秘密を入れないでください。
- **秘密：** 同じチャンネルの送信先は、同じ秘密を使います。受け手ごとに分けるなら、チャンネルを分けます。
- **`listen` と `questions` は書きません。** 書いても、このプログラムが断ります。

## 受け手の約束

1回の封筒につき、[`cpt.webhook/1`](schemas/cpt.webhook-1.schema.json) の JSON を POST します。ヘッダーは次の3つです。

| ヘッダー | 中身 |
|---|---|
| `X-Cpt-Timestamp` | 投稿した時刻（Unix 秒）。送り直しでは新しくなります |
| `X-Cpt-Signature` | `sha256=` と、`<時刻>.<本文>` の HMAC-SHA256（16進） |
| `X-Cpt-Delivery-Id` | 本文の `delivery_id` と同じ値。署名の対象は本文のほうなので、本文の値を使います |

受け手は次の順に確かめます。

1. 受け取ったままのバイト列で署名を確かめます。JSON を読み直して作った文字列では一致しません。比較は時間の一定な関数で行います。
2. 時刻が前後5分に収まることを確かめます。
3. 本文の `to` が自分の URL であることを確かめます。
4. `delivery_id` を2日間覚え、初めてのものだけを処理します。2回目からは処理せず、最初と同じ答えを返します。

```python
import hashlib, hmac, time

def signed(secret: str, headers, body: bytes) -> bool:
    stamp = headers["X-Cpt-Timestamp"]
    want = "sha256=" + hmac.new(secret.encode(), stamp.encode() + b"." + body, hashlib.sha256).hexdigest()
    return hmac.compare_digest(want, headers["X-Cpt-Signature"]) and abs(time.time() - int(stamp)) <= 300
```

受け取ったら 2xx を返します。`{"id": "..."}` を返すと、cpt がその値を受領 ID として記録します。返さなければ `delivery_id` を記録します。転送（3xx）には従わず、2xx 以外は届いたか分からないものとして扱います。cpt が送り直すのは `resend_by_id = true` のチャンネルだけです（[間隔と上限](../../docs/reference/queue.md#resend-by-id)）。
