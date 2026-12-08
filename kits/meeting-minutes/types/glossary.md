# `cpt.glossary/1`（任意）

文字起こしが間違えやすい人の名前や用語の正しい表記です。`minutes-writer` が直すときに、`minutes-check` が確かめるときに読みます。

| キー | 型 | 意味 |
|---|---|---|
| `schema` / `name` | 文字 | `"cpt.glossary/1"` と名前 |
| `[[term]]` | 表の配列 | 1語ずつ |
| `term.say` | 文字 | 文字起こしに出る形（聞こえ方、誤変換） |
| `term.means` | 文字 | 正しい表記 |
| `term.kind` | 文字 | `person`、`org`、`term` のどれか |
| `term.note` | 文字 | 任意。役職など、取り違えを防ぐ1行 |
| `fillers` | 文字の配列 | 任意。文字起こしの整形版（Voice `transcribe-progress` の `.clean.md`）で消す言いよどみ。Voice の既定の一覧（えー、あのー、まあ、um など）に足す。日本語と複数語は句読点で区切られた句がまるごとのときだけ消し、原本は変えない。1語32文字まで |

用語集に無い名前は推測で直さず、`speaker_unknown` の印か「（表記未確認）」を付けます。

例：[`examples/glossary.toml`](../examples/glossary.toml)
