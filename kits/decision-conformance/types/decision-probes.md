# `cpt.decision-probes/1`（必須）

決定台帳の1つの案件（case）について、課題（issue）ごとに「決まった値を、コンパートメントのどのファイルのどこで読むか」を書く定義です。`decision-conform.py` が `cpt def show` で読みます。cpt は頭（`schema`、`name`）しか確かめません。残りは `decision-conform.py` が、ファイルを1つも読む前にすべて確かめ、1つでも誤りがあれば定義ごと断ります。

業務を選びません。照らす「実装」は、コード、デザインの定義（デザイントークンなど）、設定ファイル、文書のどれでもかまいません。

| キー | 型 | 意味 |
|---|---|---|
| `schema` | 文字 | `"cpt.decision-probes/1"` |
| `name` | 文字 | 定義の名前（例 `portal`） |
| `case` | 文字 | 台帳の案件の ID（`cpt decisions list <case>` の `<case>`） |
| `[[probe]]` | 表の配列 | 読む場所。200個まで。同じ課題に何個書いてもよい（コードと設定の両方など） |
| `[comparator."<課題>"]` | 表 | 任意。表記ゆれを同じとみなす対応 |

## `[[probe]]`

| キー | 型 | 意味 |
|---|---|---|
| `issue` | 文字 | 課題の ID（`I-0001`）。案件に無い課題（取り下げた課題を含む）を書くと断ります |
| `file` | 文字 | コンパートメントのフォルダからの相対パス。`..`・絶対パス・`.` で始まる部分（cpt の印、`.git`、`.env` など）は断ります。途中にリンクがあれば断ります。1 MiB まで、UTF-8 |
| 取り出し方（どれか1つ） | 文字 | 下の表 |
| `capture` | 文字 | 取り出したものを何として比べるか：`string`・`number`・`boolean`・`json`・`list`・`count`・`exists` |
| `flags` | 文字 | 任意。`regex` と `stale_if` に効く `i`（大文字小文字を区別しない）・`m`（`^`・`$` を行ごとに）・`s`（`.` が改行にも合う） |
| `stale_if` | 文字 | 任意。ファイルにこの正規表現が合えば、値が同じでも `stale`（古い根拠を引いている。例：改訂前の仕様書の版を書いたコメント） |
| `note` | 文字 | 任意。表に出す短い説明（「コード」「設定」など） |

| 取り出し方 | 読むもの | 使える `capture`（既定） |
|---|---|---|
| `json_pointer = "/color/primary"` | JSON ファイルの、RFC 6901 のポインターの値（`~1` は `/`、`~0` は `~`、数は配列の位置。`""` は全体） | すべて（`json`） |
| `toml_key = "logging.retention_days"` | TOML ファイルの、`.` でつないだキーの値（数の部分は配列の位置。日付と時刻は文字にする） | すべて（`json`） |
| `regex = '^TIMEOUT\s*=\s*(\d+)'` | テキストの、最初に合った所のただ1つのグループ（Python の正規表現、512文字まで） | すべて（`string`）。`exists`・`count` はグループ無しでもよい |
| `literal = "第12条（免責）"` | テキストにその文字列があるか（4096文字まで） | `exists`・`count`（`exists`） |

`capture` の意味：

- `string`・`number`・`boolean`：その値。`regex` では取り出した文字を数（`_` 区切り可）や `true`/`false` として読みます。JSON・TOML では値の型がそれでなければ照合できません（`unprobed`）。
- `json`：値そのもの（`regex` では取り出した文字を JSON として読む）。
- `list`：`regex` では合ったすべての所のグループの並び、JSON・TOML では配列。
- `count`：`regex`・`literal` は合った数、JSON・TOML は配列や表の要素の数。ファイルが無ければ 0。
- `exists`：見つかったか（ファイルが無ければ false）。

## 比べ方

決定の値（`cpt decisions list` の `value`。`--value` に書いたものが JSON として読めればその値、読めなければ文字）と、取り出した値を JSON として比べます。表の中のキーの順は問わず、`30.0` と `30` は同じです。型は区別します：`--value 30` は数、`--value '"30"'` は文字なので、`capture = "number"` で読んだ 30 は前者にだけ一致します。

`[comparator."I-0002"]` の `ignore_case = true` は大文字と小文字を区別しません。`same = [["UTF-8", "utf8"]]` は、同じ組の文字を同じとみなします（並び・表の中の文字にも効きます）。

## 判定

| 判定 | 意味 |
|---|---|
| `match` | 決定どおり |
| `conflict` | 実装の値が決定と違う |
| `stale` | `stale_if` が合った（値が同じでも） |
| `unprobed` | 決定はあるが照合できていない：その課題の probe が無い、ファイルが無い、合う所が無い、型が違う |
| `open` | 決定がまだ無い（`open`・`proposed`・`reopened`） |

`unprobed` は隠しません。数にも表にも出ます。

例：[`examples/decision-probes.toml`](../examples/decision-probes.toml)（架空のコンパートメント `example-co`。コード・デザイン定義・設定・文書の例と、照らすファイルの例 [`examples/example-co/`](../examples/example-co/)）
