# 非機能レビューの指摘への対応（エラーの種別、状態ファイル、出口ゲート、hook の走査）

[非機能レビュー（2026-12-24）](../reviews/nonfunctional-review-2026-12-24.md) の指摘のうち、安全と運用に効くものを直しました。対応した指摘と残した指摘の一覧は、レビューの「7. 対応状況」にあります。

## 通らなくなるもの

- **Work の goal・check・question に制御文字があると、Work を開けません。** 人が端末で読んで check を実行するので、画面を動かす文字（ESC、単独の CR、U+2028 など）を断ります。タブと改行（LF、CRLF）は使えます。上限は goal が 64 KiB、check と question が各 16 KiB、条件は 256 個です。エラーは `a check of the work has a control character (U+001B); write it without` の形です。該当の文字を除いて開き直してください。`cpt work open`、MCP の `work_open`、外部 MCP、intake のレシピのどれから開いても同じ検査です。
- **読めない状態ファイルを、空として読んで上書きしなくなりました。** 対象は次のファイルです。
  - `<state>/loops/<名前>.json` と `_watch.json`
  - `<state>/orchestrate/<コンパートメント>/<work>.json`
  - `<state>/filter/<コンパートメント>.json`
  - matter の shadow と pulled の記録

  壊れている、権限が無い、16 MiB を超えるときは、ファイル名と直し方をエラーで返します。直すか、消してください（消すと、ループは予定の入れ直し、orchestrate は最初からの計画、filter は全件の再検査になります）。ファイルが無い場合は、今までどおり空として扱います。
- **コンソールは、別サイトからの要求をすべて断ります。** `Sec-Fetch-Site` が `same-origin` と `none` 以外（`same-site` を含む）は 403 です。今までは `cross-site` だけを断っていました。`cpt-companion` と同じ基準です。コンソール自身のページと、人が開いたアドレスは今までどおり通ります。
- **コンソールは、`Transfer-Encoding`、二重の `Content-Length`、数でない `Content-Length` を 400 で断ります。**

## 変わる出力

- **`delegate`（外部 MCP）**: 答えを伏せるとき、`error` を `null` にし、`facts` の `written`・`denied`・`read_from_others` を空にします。伏せた件数は `facts.withheld` に出ます。`derived_from` は今までどおりです。送信フィルタと由来の検査は、答えに加えて `error` と `facts` のパス・理由にも掛かります（ファイル名や拒否されたパスは、セッションが選べる文字列だからです）。
- **監査ログに書けないエラー**: どのコマンドから出ても `kind` が `audit_log` になり、文言に見る場所と `cpt audit verify` が入ります。終了コードは 2 のままです。
- **監査の索引が壊れているエラー**: `the audit log's index is damaged (...)` と言い、ログ本体の不整合とは区別します。`cpt audit verify` で索引を作り直せます。
- **設定・状態フォルダが分からないエラー**: `HOME is not set` の代わりに、どちらのフォルダかと、設定する変数（`CPT_CONFIG_DIR`、`CPT_STATE_DIR`、`HOME`）を言います。
- **`cpt loop run`**: 出力に開始時刻 `at`（RFC 3339）が入ります。止まったループを人に知らせる処理が失敗したときは `inform_error` に理由が入ります（今までは無言でした）。
- **`cpt loop status`**: 記録が読めないループは `stalled` に理由が出て、終了コードが 1 になります。
- **`cpt autonomy tick`**:
  - バックアップの規則があるとき、ラベルが読めないフォルダを `not_done` として報告します。
  - 開いているセグメントが上限を超えていれば封印します（今までは `cpt run` と手動だけでした）。
- **`cpt work review`**: check と question は、制御文字をエスケープして表示します。
- **`cpt-operator`**: 呼び出した `cpt-control`・`cpt-workflow` が失敗したとき、終了コードとエラー出力の末尾を伝えます。

## 変わる挙動

- **hook**: 1 回の呼び出しで、管理ツリーのコンパートメント一覧を 1 度だけ取ります（今までは最大 3 度）。判定は変わりません。
- **WebAssembly の adapter**:
  - セッション自身の adapter が `instructions` で示した指示ファイルを、起動時の検査と由来の印の対象にします。
  - `connections.toml` が足した adapter の `own_env` と `credentials` で始まる環境変数を、どのエージェントの起動時にも渡しません。
- **コンソール**: Host・Origin・キーの検査を、本文を読む前に行います。
- **`cpt tools` の導入**: ダウンロードは接続 30 秒、全体 30 分で打ち切ります。
- **知識ファイル**（flag、promote）: 一時ファイルに書いてから置き換えます。
