# cpt-browser

この機械に入っている Chrome・Edge・Chromium を、DevTools プロトコルで動かす MCP サーバ（stdio）です。macOS と Linux ではパイプ（`--remote-debugging-pipe`）で話し、ポートを開きません。Windows では、今はこの機械の中だけの WebSocket（ポート）です。Rust だけで書いてあり、Node・npm・ブラウザのダウンロードは要りません。macOS・Windows・Linux で動きます。

```sh
cargo build --release -p cpt-browser
cpt-browser --profile <dir> --out <dir> [--proxy <url>] [--browser <path>] [--headless]
```

- `--profile`：このブラウザだけのプロファイル（必須）。本人が普段使うプロファイルは使いません。
- `--out`：画面の画像を置く場所（必須）。ダウンロードは `<out>/downloads/` に入ります。
- `--proxy`：すべての要求をここに送ります（この機械の番地も）。WebRTC が代理を通らずに UDP を送ることも止めます。cpt では `{proxy}` を渡します。
- `--browser`：ブラウザの場所。書かなければ、OS ごとの決まった場所（Windows は Program Files と LocalAppData、Linux は PATH。cpt と同じく、絶対パスのフォルダにある実行ビットの付いたファイルだけ）を探します。

cpt での使い方（コンパートメントごとのブラウザ、`hosts` と `{proxy}`、Windows では `personal = true`）は、cpt の README の「ブラウザ（`cpt-browser`）」にあります。

道具：`browser_navigate`、`browser_snapshot`、`browser_click`、`browser_type`、`browser_select`、`browser_press_key`、`browser_screenshot`、`browser_tabs`、`browser_switch_tab`、`browser_new_tab`、`browser_back`、`browser_wait`。要素は直前の `browser_snapshot` の参照（`e12`）で指し、CSS セレクタや任意のスクリプトは受け付けません。要素を読む処理と参照の表は、ページとは別の cpt の世界（isolated world）に置くので、ページのスクリプトがラベルを書き換えたり参照を別の要素に付け替えたりはできません。ブラウザが落ちたら、次の呼び出しで同じプロファイルのまま起動し直します。

テスト（`cargo test -p cpt-browser`）は、入っているブラウザを画面なしで動かします。ブラウザが無ければ飛ばします。

## 本人のブラウザ（Browser Bridge）

```sh
cpt-browser bridge --mailbox <dir> [--out <dir>]    # self のセッションの MCP サーバ（bridge_*）
cpt-browser host --mailbox <dir> --inbox <dir>      # 拡張の Native Messaging host（ブラウザが起動する）
cpt-browser install-host --extension-id <id> --mailbox <dir> --inbox <dir> [--dir <dir>]
```

`extension/` は、Kyberion の Browser Bridge 拡張（MV3）を cpt 用にしたものです（名前、host 名 `com.cpt.browser_bridge`、区分の選択を外し、特定サイトの権限を除きました）。host は Rust で、Node は要りません。受け付けるのは `ping`・`poll_requests`・`respond_request`・`watch_mailbox`・`keepalive`・`send_page`・`submit_inspection`、記録を流す `preflight`・`request_execution`・`extend_lease`・`submit_receipt`・`save_recording`、操作の画像の `store_artifact` で、ほか（手順のカタログ）は `not_supported` と答えます。危ない手のハッシュは、拡張の `canonicalJson`（キーを並べた JSON）と `run.rs` の `canonical` が同じ文字列を作ります。使い方は cpt の README の「本人のブラウザとつなぐ」にあります。
