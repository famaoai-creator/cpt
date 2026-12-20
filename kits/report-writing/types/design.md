# `cpt.design/1`（任意）

資料の HTML の見た目です。会議の議事録のキット（`meeting-minutes`）と同じ型で、同じ定義をそのまま使えます。型の全体は [meeting-minutes の types/design.md](../../meeting-minutes/types/design.md) にあります。

`render-report` が使うのは次のものだけです。

| キー | 意味 |
|---|---|
| `[tokens]` | `color_text`、`color_background`、`color_accent`、`color_muted`、`color_rule`（`#RGB` か `#RRGGBB`）、`font_body`、`font_heading`、`font_mono`、`size_base` |
| `footer` | ページの下の1行 |
| `[logo]` | `path`（`--assets` からの相対の PNG）、`sha256`、`alt`。1 MiB・縦横4,096ピクセルまで。ハッシュが合うものだけを HTML に埋め込む |

外部のものを読み込む値（`url(`、`@import`、`://`）、無効な色、知らないトークンは既定値に戻し、`ignored_tokens` に出します。知らない頭のキーは `ignored_fields` に出します。`guidance` と `examples` は読みません（議事録のキットの参照ノート用）。

例：[`examples/design.toml`](../examples/design.toml)
