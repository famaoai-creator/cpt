# `cpt.design/1`（任意）

議事録 HTML の見た目です。`render-minutes` が読みます。無ければ素の HTML（黒字・白地・ゴシック）になります。

| キー | 型 | 意味 |
|---|---|---|
| `schema` / `name` | 文字 | `"cpt.design/1"` と名前 |
| `[tokens]` | 表 | 下のトークン。知らないトークンは無視して `ignored_tokens` に出す |
| `footer` | 文字 | ページ下の1行（例「社外秘」） |

トークン：`color_text`、`color_background`、`color_accent`、`color_muted`、`color_rule`（色）、`font_body`、`font_heading`、`font_mono`（書体の並び）、`size_base`（例 `"15px"`）。

- 値は色・書体名・大きさだけです。`url(`、`@import`、`://` を含む値は読み込みにあたるので使わず、`ignored_tokens` に出します。Web フォントや画像は埋め込みません。
- 出力は1つの HTML ファイルで、何も取りに行きません（Content-Security-Policy で読み込みを禁止）。

例：[`examples/design.toml`](../examples/design.toml)
