# CPT Connections

Rust のプログラムチャンネルです。CPT の受信設定と送信封筒を使い、固定の HTTP エンドポイントに `cpt.channel/1` の JSON を渡します。実サービス固有の変換は、同じ契約を話す接続側で行います。

## 設定

```sh
cargo build --locked --release -p cpt -p cpt-connections --bins
```

CPT の `channels.toml` に、配置した実行ファイルの絶対パス、接続先、実行ファイルの SHA-256 を登録します。

```toml
[backend.business]
command = ["/absolute/bin/cpt-connections", "backend", "https://bridge.example/channel"]
sha256 = "<sha256 of the installed binary>"
```

コンパートメントの `.label.toml` に、チャンネル・許可する宛先・受信者の条件を設定します。

```toml
[channel.ops]
kind = "program"
backend = "business"
exact_review = true
to = ["ops-room"]
listen = ["ops-room"]
speakers = ["operator-1"]
inbox = "chat"

[intake.chat]
kind = "drop"
```

秘密は必要に応じてコンパートメントの CPT secret に置き、ラベルの `token` で名前を参照します。接続は HTTPS を使い、ローカル検証の場合はこの機械（`localhost`、`127.0.0.1`、`[::1]`）への HTTP も使えます。接続先からのリダイレクトを追いません。CPT は `channel poll` で受信を処理し、許された話者のメッセージを受信箱に保存します。最初の poll は読み取り位置の設定です。

## 下書き、確認、送信、照合

```sh
cpt-connections "$CPT" "$COMPARTMENT_DIR" draft work:w1:delivery:1 ops ops-room work/reply.txt
cpt-connections "$CPT" "$COMPARTMENT_DIR" inspect "$ENVELOPE_ID"
cpt-connections "$CPT" "$COMPARTMENT_DIR" confirm "$ENVELOPE_ID" "$REVIEW_SHA256" "$EXPIRES_AT"
cpt-connections "$CPT" "$COMPARTMENT_DIR" status "$ENVELOPE_ID"
```

下書きの参照は業務側で固定します。同じ参照・本文・宛先・由来なら既存の封筒 ID が返ります。異なる内容で同じ参照を再利用すると拒否されます。

`inspect` は本文と宛先、経路を表示し、5分間有効の指紋を返します。端末で実行する `confirm` はその指紋、現在の経路と実行ファイルのピン、由来、停止状態、封筒の状態を照合してから送信します。`exact_review` の封筒の本文は自動で質問チャンネルに転送されません。

接続先は送信時の `delivery_id` を受付側の記録に保存し、応答で `id` を返します。送信後の応答が途絶えた場合、封筒は `sending` のままです。接続先の受付記録で `delivery_id` を照合できた場合に、端末で `reconcile <envelope-id> <receipt-id>` を実行すると、送信リクエストを発行せずに確認した受領 ID を監査に記録します。`exact_review` の封筒は自動で送り直しません。

## 受理済み Work の成果物を送る

```sh
cpt-connections "$CPT" "$COMPARTMENT_DIR" draft-work ops ops-room w1 0
```

最後の引数は Work の成果物 criterion の番号です。下書きと送信監査に Work、受理イベント、成果物の SHA-256 が入ります。同じ受理イベントと宛先で下書きを繰り返すと、同じ封筒を返します。

確認から送信予約までに、受理取消・再受理、成果物の変更、由来の追加があれば、古い封筒の送信が止まります。送信予約と受理取消は同じ Work のロックで順序を決めます。送信予約後の通信は接続先の受領記録で照合できます。
