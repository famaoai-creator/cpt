# `cpt.edition/1`（任意）

同じ議事録から、読む人ごとの版（社内版、公式版など）を作る規則です。`render-minutes --edition` が読みます。版は同じ Work の成果物（受理した議事録）から作る派生物で、版ごとに Work は作りません。

| キー | 型 | 意味 |
|---|---|---|
| `schema` / `name` | 文字 | `"cpt.edition/1"` と名前（例 `internal`、`official`） |
| `audience` | 文字 | 読む人（説明用） |
| `banner` | 文字 | ページ上部の表示（例「公式版」） |
| `drop_sections` | 文字の配列 | 外す節の見出し（その下の小見出しごと外す） |
| `drop_marked` | 文字の配列 | 外す印。議事録の `<!-- internal -->` 〜 `<!-- /internal -->` で囲んだ部分を外す |
| `redact_terms` | 文字の配列 | 伏せる語 |
| `redact_with` | 文字 | 伏せた所に置く文字（既定 `■■■`） |

例：[`examples/edition-internal.toml`](../examples/edition-internal.toml)、[`examples/edition-official.toml`](../examples/edition-official.toml)
