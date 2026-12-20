# `cpt.minutes-format/1`（必須）

議事録の書き方の規則です。`minutes-writer` と `minutes-check` の skill が読みます。cpt は頭（`schema`、`name`）しか確かめません。

| キー | 型 | 意味 |
|---|---|---|
| `schema` | 文字 | `"cpt.minutes-format/1"` |
| `name` | 文字 | 定義の名前（例 `default`） |
| `language` | 文字 | 議事録の言語（例 `"ja"`） |
| `title` | 文字 | 見出しの形。`{date}`、`{meeting}` を置き換える |
| `sections` | 文字の配列 | 節の見出しと順番。書くことが無い節も「なし」と書いて残す |
| `header_fields` | 文字の配列 | 冒頭に書く項目（日時、場所、出席者、記録者など） |
| `time_citation` | 文字 | 時刻の引用の形。既定 `"[HH:MM]"`（会議開始からではなく時計の時刻） |
| `speaker_unknown` | 文字 | 話者が確かでないときの印。既定 `"（話者不明）"` |
| `decision_rule` | 文字 | 決定と書いてよい条件（既定：誰かがはっきり合意・承認を述べたときだけ） |
| `action_columns` | 文字の配列 | 宿題の表の列（例 `["内容", "担当", "期限", "根拠の時刻"]`） |
| `[[rule]]` | 表の配列 | 追加の規則。`text` に1文（例「敬称は さん に統一する」） |
| `decision_section` | 文字 | 任意。決定事項の節の見出し（既定 `"決定事項"`）。`minutes-lint` が承認の根拠を確かめる節 |
| `cited_sections` | 文字の配列 | 任意。どの行にも時刻を引用する節（既定：`sections` のうち `決定事項`・`宿題`・`未決事項`） |
| `honorific` | 文字 | 任意。人の名前に付ける敬称（既定 `"さん"`）。`minutes-lint` は `<名前><敬称>` を人の名前として確かめる |
| `unconfirmed_mark` | 文字 | 任意。表記を確かめていない名前の印（既定 `"（表記未確認）"`）。名前の敬称の直後に付ける |
| `silent_approval_phrases` | 文字の配列 | 任意。決定事項に書いてはいけない沈黙の言い回し（既定「反対なし」「異論なし」「no objection」など）。「」の中の発言は除く |
| `decision_case` | 文字 | 任意。決定台帳（`cpt decisions`）の案件の ID。書くと、書き手が `決定事項` の各行をこの案件へ提案する（`raise_issue`・`propose_decision`。決定にはしない。README「決定事項を台帳に提案する」） |
| `fillers` | 文字の配列 | 任意。文字起こしの整形版（Voice `transcribe-progress` の `.clean.md`）で消す言いよどみ。Voice の既定の一覧（えー、あのー、まあ、um など）に足す。日本語と複数語は句読点で区切られた句がまるごとのときだけ消し、原本は変えない。1語32文字まで |

例：[`examples/minutes-format.toml`](../examples/minutes-format.toml)
