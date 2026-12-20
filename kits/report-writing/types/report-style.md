# `cpt.report-style/1`（必須）

資料（取締役会資料、上位向けの進捗報告、提案書など）の書き方の規則です。`report-writer` と `report-check` の skill が読み、`report-lint` が機械で決められる部分を確かめます。cpt は頭（`schema`、`name`）しか確かめません。

規則は、人が資料を直すときの傾向（結論を先に、できていることを先に、完了と書くのは資料が完了と言うときだけ、など）を、コンパートメントごとに書き換えられる項目にしたものです。

| キー | 型 | 意味 |
|---|---|---|
| `schema` / `name` | 文字 | `"cpt.report-style/1"` と定義の名前（例 `default`） |
| `language` | 文字 | 資料の言語（例 `"ja"`） |
| `summary_first` | 真偽 | 結論を先に書く。真なら、どの種類も最初の節は `summary_section` |
| `summary_section` | 文字 | 結論の節の見出し（既定 `"要旨"`） |
| `header_fields` | 文字の配列 | 冒頭（最初の節より前）に `- 項目：値` で書く項目 |
| `kind_field` | 文字 | 冒頭で資料の種類を書く項目（既定 `"種類"`）。値は `[[kind]]` の `name` |
| `meeting_date_field` | 文字 | 冒頭で会議日を書く項目（既定 `"会議日"`。`YYYY-MM-DD`） |
| `unknown_mark` | 文字 | 分からないことの印（既定 `"【要確認】"`）。推測で埋めずにこの印を書く |
| `banned_phrases` | 文字の配列 | 使わない言い回し（例「前回報告」）。「」の中の引用は除く |
| `[title]` | 表 | `max_chars`（題の最大文字数）、`rule`（題の書き方の1文） |
| `[[kind]]` | 表の配列 | 資料の種類。下の表 |
| `[claims]` | 表 | `done_words`（完了を表す語。既定「完了」「済み」「実施済」「done」「completed」）、`plan_words`（計画を表す語。完了の語の直後にあれば計画として扱う：「完了予定」）、`rule`（1文） |
| `[tone]` | 表 | `alarm_words`（警告・煽りの言葉。「」の中は除く）、`rule`（1文。例：できていることを先に、課題は事実と対応で） |
| `[japanese]` | 表 | `rules`：日本語の規則を1行ずつ（例「主語と目的語を省かない」）。機械では確かめず、確認役が読む |
| `[dates]` | 表 | `not_before_meeting`：真なら、種類の `schedule_sections` の日付は会議日以降 |
| `[numbers]` | 表 | `as_in_sources`：真なら、数字は引用した資料に書いてあるとおり（計算・丸め・推測をしない） |
| `[[rule]]` | 表の配列 | 追加の規則。`text` に1文 |

`[[kind]]` の項目：

| キー | 型 | 意味 |
|---|---|---|
| `name` | 文字 | 種類の名前（例 `board`、`exec-update`、`proposal`） |
| `label` | 文字 | 人が読む名前（例「取締役会資料」） |
| `sections` | 文字の配列 | 節の見出しと順番（`## 見出し`）。上位向けの報告は「できていること」を課題より前に置く |
| `max_sections` | 整数 | 節の数の上限 |
| `max_pages` | 整数 | ページ数の目安（機械では確かめず、確認役が見る） |
| `schedule_sections` | 文字の配列 | 予定を書く節。`[dates]` の規則がかかる |

例：[`examples/report-style.toml`](../examples/report-style.toml)
