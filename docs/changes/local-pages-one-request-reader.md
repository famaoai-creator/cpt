# この機械のページは、要求を1つの実装で読む

コンソール（`cpt-console`）とコンパニオン（`cpt-companion`）は、ループバックの HTTP 要求の読み取りと「このページ自身からの要求か」の判定を、`cpt_client::http` の1つの実装で行うようになりました（`read_head`、`read_body`、`local_page`、`listen`）。鍵やチケットの比較は `cpt_client::same_bytes`（長さ以外を時間から漏らさない比較）の1つです。中核の許可の照合（`src/console.rs`、`src/external.rs`）も同じ関数を使います。

どちらも以前より緩くはなっていません。変わる点は次のとおりです。

- コンパニオンは、本文を読む前に、Host・Origin・`Sec-Fetch-Site` と鍵を確かめます。以前は本文（最大 8 MiB）を読んでから確かめていました。GET は鍵が無くても静的なページを返しますが、本文は受け取りません（`Content-Length` が 0 でない GET は 413）。
- コンソールのヘッダーは64個までです（以前は100個）。どちらも1行 8 KiB までです。
- 本文が上限を超える要求は 413 で断ります（コンソールは以前 400 でした）。
- `Content-Length` は数字だけを受け付け、重複と `Transfer-Encoding` は 400 で断ります。

対応は要りません。同梱のページと拡張は、どれもこの範囲で動きます。自作のクライアントが GET に本文を付けている、または65個以上のヘッダーを送っている場合は、それをやめてください。

検査したモデル：[docs/formal/projects/local_page_request.py](../formal/projects/local_page_request.py)
