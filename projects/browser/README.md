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

同じ版の `cpt` と `cpt-browser` をインストールします。リポジトリから入れる場合は次の順です。

```sh
cargo install --locked --path . --bin cpt
cargo install --locked --path projects/browser
```

### 案内に沿って設定・再開

Chrome・Edge・Chromium を一度起動し、管理ツリーで `cpt-browser onboard` を実行します。
`cpt do "ブラウザ連携を設定する"` でも、棚にこのプロジェクトがあれば実行先を案内します。

1. 表示された CPT 本体、設定、状態の保存先を確認します。別の環境からホーム側の登録を見つけた場合は、今回だけ切り替えるかを選べます。`onboard --home` と `doctor --home` は明示的にホーム側の設定と状態を使います。シェルの設定は変更しません。
2. 不足があれば、本人用 self の作成やブラウザ接続の追加を確認します。macOS では拡張のフォルダと、標準の場所にある Chrome の拡張管理画面を開きます。拡張の読み込みは本人が行います。
3. **ブラウザ以外を含む承認待ちの全変更**を確認します。承認する場合のみ y を入力します。内容が変わると承認は失敗します。接続と承認の両方を再確認して終了します。元の依頼の実行や支払いは行いません。

途中で止まった場合も同じコマンドで続けられます。診断のみなら `cpt-browser doctor` を使います。
接続済みでも承認が保留の場合があります。既存の登録先が異なるときは、解除する前に保存先を確認してください。

### 個別に設定

1. Chrome・Edge・Chromium のいずれかを一度起動します。本人用の `self`（`personal = true`）がある管理ツリーに移動し、本人の端末で `cpt-browser setup` を実行します。
2. 表示されたフォルダを `chrome://extensions` または `edge://extensions` の「デベロッパーモード」→「パッケージ化されていない拡張機能を読み込む」で選択します。拡張は実行ファイルに同梱され、配置先は CPT 設定フォルダの `browser-bridge/extension` です。ID の転記は不要です。
3. 120秒以内に拡張が応答すると「接続済み」と表示されます。時間切れでも設定は残ります。読み込み後に `cpt-browser status` で再確認できます。接続確認はタブを開かず、ページも読みません。
4. `cpt ext status` で保留中の変更全体を確認し、承認できる場合に `cpt ext accept` を実行します。接続確認だけでは自律実行や各サイトの操作は許可されません。

| コマンド | 動作 |
|---|---|
| `cpt-browser status` | 未設定の場合も CPT・ホスト・拡張・受信先の各前提と承認状態、旧 Kyberion 版の登録を一覧します。すべて揃った場合だけ、拡張への問い合わせに5秒以内に応答があるか確認します。問題があるときは終了コード2です。 |
| `cpt-browser doctor` | `status` の確認に加え、配置先・ID・メールボックス・受信先を表示します。 |
| `cpt-browser repair` | 同梱ファイルとホストを再配置し、設定の不足分を追加します。対象ツリーと起動先を確認してから実行し、拡張を再読み込みします。 |
| `cpt-browser uninstall` | ブラウザのホスト登録を解除します。ブラウザ側で拡張を削除して再起動してください。CPT 設定、配置ファイル、受信内容は残ります。 |

接続設定とラベルは順に保存します。途中で止まった場合は原因を解消して再実行してください。異なる接続定義は自動で書き換えません。従来の cpt の手動登録から移行するときは旧拡張を無効化し、既存の登録を確認して `cpt-browser uninstall-host` で解除してから設定します。旧 Kyberion 版は host 名（`com.kyberion.browser_bridge`）が異なるため `uninstall-host` では解除されません。旧拡張を無効化し、移行する場合は各ブラウザの `NativeMessagingHosts/com.kyberion.browser_bridge.json`（Windows は対応するレジストリキー）を削除してください。旧拡張のサイト許可は引き継ぎません。

### 手動登録

```sh
cpt-browser bridge --mailbox <dir> [--out <dir>]    # self のセッションの MCP サーバ（bridge_*）
cpt-browser host --mailbox <dir> --inbox <dir>      # 拡張の Native Messaging host（ブラウザが起動する）
cpt-browser install-host --extension-id <id> --mailbox <dir> --inbox <dir> [--dir <dir>]
```

`extension/` は、Kyberion の Browser Bridge 拡張（MV3）を cpt 用にしたものです（名前、host 名 `com.cpt.browser_bridge`、区分の選択を外し、特定サイトの権限を除きました）。host は Rust で、Node は要りません。受け付けるのは `ping`・`poll_requests`・`respond_request`・`watch_mailbox`・`keepalive`・`send_page`・`submit_inspection`、記録を流す `preflight`・`request_execution`・`extend_lease`・`submit_receipt`・`save_recording`、操作の画像の `store_artifact` で、ほか（手順のカタログ）は `not_supported` と答えます。危ない手のハッシュは、拡張の `canonicalJson`（キーを並べた JSON）と `run.rs` の `canonical` が同じ文字列を作ります。使い方は cpt の README の「本人のブラウザとつなぐ」にあります。

### サイドパネルで AI の操作を見守る

[接続設定](../../docs/reference/connections.md)を済ませたら、self の AI に、たとえば「注文サイトで先月の注文を調べ、未発送分をまとめて。変更や購入はしないで」と頼みます。許す操作は接続設定と cpt の規則で制限します。手順の記録やパネルの常時表示は不要です。

1. AI は `bridge_open` で目的とサイトを指定し、タブを開くか選びます。セッションは既定で15分、最長60分です。
2. 「状況」で、目的、サイト、期限、直近の操作の結果を確認できます。完了はその一手の結果です。規則や人の判断を待つ操作は、拡張に配信されるまでここに出ません。
3. サイト許可で止まったら、表示されたサイトとタブを照合して「このタブを接続」を押します。認証待ちなら端末で認証します。サイト許可後は AI に再試行を頼みます。認証後や失敗・時間切れの場合は、二重実行を避けるため先に反映状況を確認します。
4. AI が `bridge_close` で終了するか期限が来ると一覧から消えます。タブの接続解除はセッションの終了やサイト許可の取り消しにはなりません。

パネルを開いている間は通常5秒ごとに確認します。25秒間更新がなければ古い一覧を隠し、自動応答の新規開始を止めます。「更新」で再確認できます。拡張アイコンの件数には、受信での要対応と、直近の操作が一時停止したセッションを含みます。

AI のタブ選択は、共有・記録用のタブを変更しません。タブ一覧はセッションのサイトに限定し、別サイトへの移動中のタブも除きます。タブ情報の URL からはクエリとフラグメントを除きます。撮影前後に別タブへの切り替えやサイトの変更を検出した場合、画像は保存しません。

「受信」はページ共有などの個別依頼、「送信」は本人から self へのページ送付、「記録」は本人が手順を保存・再生する場合に使います。

`poll_requests` は同じメールボックスの有効なセッションを最大20件まで `sessions` で返します。一部しか返せない場合は `sessions_incomplete` が立ちます。表示用の `last` は最後に配信された操作のツール名・操作名・状態・停止理由のコードだけです。入力値、取得内容、エラー本文、リースは一覧に含めません。1回の配信は50件かつ依頼部分が768 KiBまでです。収まらない依頼は次回以降に回します。単体で上限を超える依頼は入力を減らしてください。配信と応答はメールボックスごとに排他制御します。

パネルとワーカーのテストはリポジトリのルートで `node --test projects/browser/tests/*.test.mjs` を実行します。

## 都税のカード納付

決まったサイトの決まった手続きだけを任せるときは、`cpt-browser bridge --procedure <名前> --mailbox <dir>` を別の接続にします。出すツールは、手続きのサイトを開く `prepare` と、手続きを一度走らせる `execute` だけです。通常の bridge には出ません。

| 名前 | `prepare` | `execute` |
| --- | --- | --- |
| `eltax-guide` | eLお支払サイトを開く | なし |
| `fregi-card` | F-REGI の直接納付を開く | 確認画面が依頼と合えば「納付手続き実行」を一度押す |

手続きは拡張に同梱した関数です（`extension/procedures/`）。足すときは、関数と `manifest.json` の項目を1つ、`index.js` と `src/setup.rs` の一覧に1行ずつ足します。セッションや接続からコードは受け取りません。ホストは関数の sha256 を付けて頼み、読み込み直していない古い拡張は断ります。ツールのエラーは「何も始まらず、この後も始まらない」という意味です。始まったかもしれないときは `{"state":"unknown"}` を返します。使い方の例は[納税キット](../../kits/tax-payment/README.md)、依頼の形は [cpt-payment](../payment/README.md) にあります。
