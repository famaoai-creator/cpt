# cpt-browser

この機械に入っている Chrome・Edge・Chromium を、DevTools プロトコル（この機械の中だけの WebSocket）で動かす MCP サーバ（stdio）です。Rust だけで書いてあり、Node・npm・ブラウザのダウンロードは要りません。macOS・Windows・Linux で動きます。

```sh
cargo build --release -p cpt-browser
cpt-browser --profile <dir> --out <dir> [--proxy <url>] [--browser <path>] [--headless]
```

- `--profile`：このブラウザだけのプロファイル（必須）。本人が普段使うプロファイルは使いません。
- `--out`：画面の画像を置く場所（必須）。ダウンロードは `<out>/downloads/` に入ります。
- `--proxy`：すべての要求をここに送ります（この機械の番地も）。WebRTC が代理を通らずに UDP を送ることも止めます。cpt では `{proxy}` を渡します。
- `--browser`：ブラウザの場所。書かなければ、OS ごとの決まった場所（Windows は Program Files と LocalAppData、Linux は PATH）を探します。

cpt での使い方（`personal = true` で self だけ、`hosts` と `{proxy}`）は、cpt の README の「ブラウザ（`cpt-browser`、今は self だけ）」にあります。

道具：`browser_navigate`、`browser_snapshot`、`browser_click`、`browser_type`、`browser_select`、`browser_press_key`、`browser_screenshot`、`browser_tabs`、`browser_switch_tab`、`browser_new_tab`、`browser_back`、`browser_wait`。要素は直前の `browser_snapshot` の参照（`e12`）で指し、CSS セレクタや任意のスクリプトは受け付けません。

テスト（`cargo test -p cpt-browser`）は、入っているブラウザを画面なしで動かします。ブラウザが無ければ飛ばします。
