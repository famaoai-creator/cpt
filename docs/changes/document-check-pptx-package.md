# `cpt document check` が PPTX のファイルそのものを検査します

以前の `cpt document check` は、cpt が読み取った本文（canonical Markdown）だけを検査していました。図形の大きさ、フォント、パッケージの構造は見ないので、PowerPoint が「修復」を求めるファイルや、文字が枠からはみ出すスライドでも `ok: true` になることがありました。

PPTX では、読み取りと同じ入力のバイト列も検査するようにしました。判定と監査、ハッシュは今までどおりで、検査したバイト列は `input.sha256` のファイルと同じです。出力のスキーマは `cpt.document-check/1` のままで、`findings[].rule` が増え、構造の指摘には `findings[].part`（`ppt/slides/slide2.xml` など）が付きます。DOCX と XLSX の検査は今後です。

- パッケージの健全性（error）：`broken-rel`（関係の先の part が無い）、`dangling-rid`（XML の `r:id` が関係に無い）、`missing-content-type`、`duplicate-slide-id`（スライド ID の重複や範囲外、マスターとレイアウトの ID の衝突）、`empty-txbody`（段落の無いテキスト本体）、`non-integer-guide`（`fmla="val 0.08"` のような小数の調整値）、`malformed-xml`。
- 注意（warning）：`line-spacing-suspect`（行間が 10% 未満。130% を 1300 と書いた取り違え）、`changes-info-present`（共同編集の履歴が残っている）。
- 参考（info）：`orphan-part`（どこからも参照されない part）。
- 和文フォント（warning）：`ja-font-unset`。和文を含む文字に、文字・リストのスタイル・レイアウト・マスター・テーマのどこにも東アジアのフォントが無い場合です。テーマの日本語用フォント（`script="Jpan"`）は、文字の言語が日本語のときだけ使われたものとみなします。
- 文字あふれの見積もり（warning）：`text-overflow`（文字が図形の高さを超える）、`unexpected-wrap`（中央・右揃えの1行のラベルや、書いた行数ちょうどの枠で折り返す）、`orphan-wrap`（折り返した最後の行に1〜2文字だけが残る）。描画はしません。左揃えで下に余白のある文は、テキストボックスでも図形でも折り返してよいものとみなします。位置・大きさ・文字の大きさは図形そのものから読み、プレースホルダー（タイトルなど）はレイアウトとマスターから受け継ぎます。自動縮小（`normAutofit`）は、収まっているあいだは判断し、あふれて縮むときは判断しません。回転、縦書き、折り返し無し（`wrap="none"`）、表などは判断せず、スライドごとに `fit-unknown`（info）で数と理由を出します。判断できないものを pass にはしません。
- 文字の幅は、資料が指定したフォントがこの端末にあれば、そのフォントのファイルの字幅で測ります（和文は東アジアのフォント、ほかは欧文のフォント）。無いときは今までの見積もり（全角1文字＝1em、欧文は字種ごとの平均）です。BIZ UDPゴシック・Meiryo UI のようなかなの狭いフォントで、折り返さないものを折り返すと見積もっていたのを直しました。`BIZ UDPゴシック` と `BIZ UDPGothic` のような日本語名と英語名、`ＭＳ` と `MS` は同じフォントとして探します。どちらで測ったかは指摘の文面に出ます（`measured with Meiryo` / `estimated: …`）。`orphan-wrap` は測れたときだけ出します。
- 和文と欧文の間の空き：LibreOffice は和文と欧文の間に約¼字の空きを入れますが、PowerPoint は入れません。その空きの有無だけで結果が変わる折り返し・あふれは、warning ではなく info にし、そのことを文面に書きます。
- フォントの所在（info）：`font-missing`（資料が指定したフォントがこの端末に無い。その文字は見積もりで、この端末で描くと別のフォントに置き換わる）、`font-app-only`（PowerPoint for Mac の中のメイリオ・游ゴシック・Calibri のように、アプリの中にしか無い。幅はそのアプリでの見え方で測れるが、LibreOffice などほかのプログラムは置き換える）。描いて確かめる検査（段階3）は、置き換えがあると PowerPoint と同じ見え方になりません。
- 結果は端末にあるフォントで変わります。端末に左右されない結果が要るとき（テストなど）は、ライブラリの `check_file_with` に `Fonts::none()` を渡します。
- `kinsoku-explicit`（info）：人が入れた改行の直後が「。」「」」「ー」や小書きのかななど、行の先頭に来てはいけない文字で始まります。

`ok` は今までどおり error と warning が無いときに true です。そのため、今まで `ok: true` だった PPTX が `ok: false` になることがあります。たとえば `cpt document render --to pptx` の出力は、テーマに東アジアのフォントが無いので、和文を含むと `ja-font-unset` が出ます。

上限：part は 4,000 個、1つの part は展開して 64 MiB、合計は 256 MiB までです。超えたファイルは検査せずにエラーにします。同じ上限を `cpt document pptx filter` も使うので、展開した合計が 256 MiB を超える PPTX は `pptx filter` でもエラーになります。

詳しくは [文書と知覚の移植計画](../development/notes/document-media-port-plan.md) の「調べる」にあります。
