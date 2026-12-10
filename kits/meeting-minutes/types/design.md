# `cpt.design/1`（任意）

議事録 HTML、PowerPoint 表紙、参照ノート `DESIGN.md` が共通で読むデザイン定義です。HTML は定義がなくても既定の見た目で出力できます。

| キー | 型 | 意味 |
| --- | --- | --- |
| `schema` / `name` | 文字列 | `"cpt.design/1"` と定義名 |
| `[tokens]` | 表 | 色、書体、本文サイズ |
| `footer` | 文字列 | HTML と PowerPoint のフッター |
| `[guidance]` | 表 | `tone` に文体、`principles` と `avoid` にそれぞれ1行ずつの指針を列挙 |
| `[logo]` | 表 | `path` は `--assets` からの相対 PNG パス、`sha256` は64桁のハッシュ、`alt` は代替テキスト |
| `[[examples]]` | 表の配列 | 承認した作例の `owner`、`note`、`sha256`。参照を `DESIGN.md` に記載 |

色トークンは `color_text`、`color_background`、`color_accent`、`color_muted`、`color_rule` です。指定には `#RGB` または `#RRGGBB` を使います。書体は `font_body`、`font_heading`、`font_mono`、本文サイズは `size_base`（例 `"15px"`）です。PowerPoint 表紙は本文と見出しに指定された最初の書体を使い、表示環境に同じ書体がある場合に反映されます。表紙には見出し・副題・フッター用のサイズを使います。

外部リソースを参照するトークン、無効な色、未知のトークンは既定値を使い、`ignored_tokens` に記録します。未対応のルートキーは `ignored_fields` に記録します。指針、ロゴ、作例参照の構造が不正な場合は書き出し前に停止します。

ロゴの実体は最大 1 MiB、縦横それぞれ最大 4,096 ピクセルの PNG です。ファイルを SHA-256 で照合し、同じバイト列を HTML と PowerPoint に埋め込みます。HTML は外部ネットワークリソースを使わず、作例ノートの本文も取得しません。

- [基本の例](../examples/design.toml)
- [架空ブランドの例](../examples/branded-design.toml)
