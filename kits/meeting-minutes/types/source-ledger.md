# `cpt.source-ledger/1`（任意）

そのコンパートメントで、**どの情報を、どのサービス（方法）から取り出せるか**の台帳です。コンパートメントごとにデータの置き場所が違うので、キットには入れず、コンパートメントごとに `cpt def add` で入れます。`materials-prep`（skill と `bin/materials-prep.py`）が読みます。cpt の中核はこの中身を解釈しません。台帳に無い場所からは取りません。台帳が無ければ、何も取りません。

| キー | 型 | 意味 |
|---|---|---|
| `schema` / `name` | 文字 | `"cpt.source-ledger/1"` と名前 |
| `[[source]]` | 表の配列 | 情報の種類1つずつ |
| `source.kind` | 文字 | 情報の種類（`meeting-deck`、`prior-minutes`、`agenda`、`glossary-source` など。小文字・数字・`-`・`_`、40文字まで）。取ったファイルの名前に入ります |
| `source.what` | 文字 | 人が読む説明（例「前回の議事録」） |
| `source.how` | 文字 | 取り方：`connector:<接続>:<探す道具>`、`file`、`person`（人に頼む）。ほかは断ります |
| `source.fetch` | 文字 | `connector:` のとき必須。見つけた1件を取る、同じ接続の道具（`{"id": …}` で呼ぶ） |
| `source.args` | 表 | `connector:` の探す道具の引数。文字の中に会議の値 `{title}`（件名）、`{date}`（開始日 `YYYY-MM-DD`）、`{event}`（イベント ID）を書けます。それ以外の `{…}` は断ります |
| `source.items` / `source.id` | 文字 | 探す道具の答えの、項目の並び（JSON pointer、既定 `/items`）と項目の ID（既定 `/id`） |
| `source.where` | 文字 | `file` のとき：コンパートメントの中のパス（ファイルかフォルダ）。外を指すと断ります |
| `source.take` | 数 | 何件まで取るか（0以上の整数。既定3、10を超えると10）。整数でなければ、その取り込み元は誤り（`errors`）です |
| `source.fresh` | 文字 | 会議の開始からどれだけ前までのものを使うか（`30d`、`12h`、`90m`）。古いものは `stale` に出し、取りません |
| `source.confirm` | 真偽 | `true` なら、探す前に人が確かめます（`cpt dialog` の確認が人の質問キューに入り、人が yes と答えるまで何も取りません） |
| `source.note` | 文字 | 任意 |

- **接続（コネクタ）**は `connections.toml` のもので、そのコンパートメントのラベルの `allow` が許し、道具が接続の `reads` にあるときだけ使えます（`cpt act read`）。サインイン（トークン）はコンパートメントの秘密（`cpt secret`）にあり、台帳にもキットにも書きません。
- **取る道具の答え**は `name` と `content_base64`（任意で `sha256`）を持つ形です。読み取り専用の Box の接続 `cpt-box`（`projects/box`）はこの形で答えます。
- **他のコンパートメントの資料**は、`cpt share` を通さずに載せません。台帳はそのコンパートメントの定義としてだけ読みます。

例：[`examples/source-ledger.toml`](../examples/source-ledger.toml)
