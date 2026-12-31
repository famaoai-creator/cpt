# Python の共通の部品を1つにし、キットの版を上げました

キットとコネクターの Python には、同じ処理の写しが別々に書かれていました。正本を `crates/cpt-client/python/` に置き、使う側は同じファイルの写しを隣に持つ形にしました。写しが正本と同じことは試験が確かめます。

| ファイル | 受け持つもの | 使うもの |
|---|---|---|
| `cpt_client.py`（追加） | 渡されたファイル、記録、`cpt def show` の定義の読み方 | 定義をファイルで受け取る9つのキット |
| `cpt_connector.py`（新規） | MCP の入出力 | `cpt-mail-mcp.py`、`cpt-calendar-mcp.py`、`dev-mcp.py`、`transfer.py`、cpt-ai |
| `cpt_page.py`（新規） | デザイン、固定したロゴの照合、Markdown から HTML へのページ | `meeting-minutes`、`report-writing` |

## 変わること

- **議事録の HTML でコードブロックが使えます。** これまで ` ``` ` で囲んだ部分は段落になっていました。版（`cpt.edition/1`）の伏せ字は、コードブロックの中にも効きます。除く節の中のコードブロックに `#` で始まる行があると、そこから先が版に残っていましたが、残らないようにしました。
- **議事録の HTML のスタイルが少し変わります。** 資料のキットと同じものになり（コードの書体、印刷のときの見出し）、同じ議事録でも `sha256` は変わります。資料の HTML は変わりません。
- **`dev-mcp.py` は、クライアントが挙げた MCP の版で答えます。** これまではいつも `2024-11-05` でした。どのコネクターも、版を挙げないクライアントには `2025-06-18` で答えます。
- **コネクターは、読めない要求に `id` が null のエラーで答え、次を読みます。** 対象は、JSON でない行、1 MiB を超える行、文字列でも整数でもない `id` です。これまでは、黙って飛ばすもの、終わるもの、上限の無いもの（`dev-mcp.py`）がありました。道具の引数がオブジェクトでなければ、道具を動かさずに断ります。
- **定義や成果物が読めないときのエラーの文言が変わりました。** 終了コードは2のままです。文言は、ファイルの場所と、正しい渡し方（`cpt def show <c> <型> <名前> > file`）を示します。

`transfer.py` が、振込データを作ったかどうか分からない失敗に答えないことは変わりません（`cpt-payment` は結果を不明として扱い、払い直しません）。

## 必要な作業

- **入れてあるキットは、そのままで動きます。** 新しい版にするときは `cpt kit upgrade` を使い、`cpt ext accept` で受け入れます。`tax-payment` を除く15のキットの版が1つ上がりました。プログラムを固定（sha256）しているときは、新しい値に直します。
- **コネクターのプログラムを1つだけ別の場所に写して使っているときは、`cpt_connector.py` も隣に置きます。** 無いと `ModuleNotFoundError: No module named 'cpt_connector'` で起動しません。対象は `cpt-mail-mcp.py`、`cpt-calendar-mcp.py`、`dev-mcp.py`、`transfer.py` です。
- **キットの部品を自分のプログラムから読み込んでいるとき**は、読み込む先を変えます。`kitlib` の `read_text`・`load_record`・`load_def` と、`digestlib`・`reportlib` の `read_text`、`reportlib` の `load_def` は `cpt_client` に、`reportlib` の `load_design` は `cpt_page` に移りました。
