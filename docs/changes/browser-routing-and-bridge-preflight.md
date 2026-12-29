# ブラウザと GUI の使い分け、Browser Bridge の事前診断

従来は、外部エージェント向けの手順にブラウザ用コネクタと GUI 用コネクタの使い分けがなく、Chromium 系のフォーム入力を OS レベルの GUI 操作で試す余地がありました。また `cpt-browser status` と `doctor` は `setup.lock` が無い時点で止まり、何が不足しているかを確認できませんでした。

- [接続](../reference/connections.md) に、専用プロファイルの `browser_*`、本人のログイン済みブラウザの `bridge_*`、ネイティブ GUI の `cpt-gui` の使い分けを追加しました。Chromium / Electron の文字入力は `browser_type` または `bridge_step` の `fill_ref` を使い、`cpt-gui` の文字入力では代用しません。
- `cpt-browser status` / `doctor` は、未設定でも CPT / self、Native Messaging host、ホスト起動設定、拡張ファイル、受信先、CPT の承認状態を個別に一覧します。設定済みの場合、診断から通信確認まで設定変更と同じロックを保持します。別の設定・診断が進行中なら終了後に再実行してください。前提が揃った場合だけ拡張との双方向通信を確認します。承認の保留は警告で示し、不足や通信失敗があるときは従来どおり終了コード2です。
- `doctor` は拡張の配置先、ID、メールボックス、受信先も表示します。Chrome・Edge・Chromium の旧 Kyberion Browser Bridge（`com.kyberion.browser_bridge`）のホスト登録が残っている場合は警告します。cpt は旧登録を削除・上書きしません。

既存の設定はそのまま使えます。移行は不要です。Browser Bridge をまだ設定していない場合は、本人用の `self`（`personal = true`）がある管理ツリーで `cpt-browser setup` を実行し、表示された拡張フォルダをブラウザに読み込んでください。設定済みで不足が出た場合は `cpt-browser repair` を確認してください。旧 Kyberion 版が警告された場合は、旧拡張を無効化し、警告に表示された旧ホスト登録を削除してください。`cpt-browser uninstall` / `uninstall-host` は旧ホスト名を解除しません。
