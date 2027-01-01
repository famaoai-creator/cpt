---
type: design-note
state: implemented
checked: 2027-01-01
---
# 文書の読み取りと操作

> 設計の記録です。仕様ではありません。現在の仕様は [文書・音声・画像の処理とツール](../../reference/media.md)、残りの予定は [ロードマップ](../roadmap.md) にあります。

cpt は PDF・PowerPoint・Word・Excel・HTML・テキストやデータの形式を、自分で読み、調べ、直し、作ります。Kyberion の `read` と文書系の media 機能にあたるものです。使い方は運用リファレンスの「[知覚と生成](../../reference/media.md#read)」と「[文書を調べる・直す](../../reference/media.md#document)」にあります。この文書は、その仕組みと理由を書きます。

## 原則

- `cpt read` は読むだけです。書く操作（`patch`、`pdf ...`、`pptx filter`、`render`）は `cpt document` の別の操作にします。読むことと書くことを、判定と監査の上で分けておくためです。
- 答えの契約は `cpt.act/1` です。読んだ文字は `results[].text`（canonical Markdown）に入ります。構造の情報は `results[].document`（`cpt.document-read/1`）に足してあり、文字だけを使う consumer（`projects/documents` など）はそのまま動きます。
- 外の crate は低い層の engine としてだけ使います。タイトル、非表示、ノート、表、警告、由来といった意味は cpt 側（`crates/cpt-document`）で決めます。
- 入力は信用しない文書として扱います。サイズ、展開後のサイズ、ページやスライドの数、画像の数、出す文字の量に上限を置きます。
- 解析では network に出ません。OCR は頼まれたときだけ、この機械の中の engine で行います。
- 書く操作はすべて、入力と出力の hash、使った engine、警告を監査ログに残します。
- `cpt-document` の変換は、bytes を受け取って bytes を返す純粋な関数です。ファイルの読み書き、判定、監査は中核の `src/document.rs` と `src/perceive.rs` が持ちます。

## 構成

- `crates/cpt-document`：文書の model（`DocumentRead`）、canonical Markdown への変換、上限、警告。形式ごとに `office.rs`、`pdf.rs`、`html.rs`、`text.rs`、画像の取り出し（`images.rs`）、書く変換（`ops.rs`、`pdf_edit.rs`、`pdf_lowlevel.rs`、`pptx_filter.rs`）、生成（`render.rs`、`design.rs`）、検査（`check.rs`）。
- `src/perceive.rs`：組み込みの `internal:document` engine として `cpt-document` を呼びます。判定、監査、OCR、画像の書き出し、URL の取得もここです。
- `crates/cpt-document/src/command.rs` は書き込みの引数を読み、必要な入出力と変換をホストに渡します。
- `src/document.rs`：`cpt document` の操作を、判定・監査つきの書き込みとして実行します。
- `src/webread.rs`：URL を安全に取ってくる部分です。
- 外のツールを使う engine（`pdftotext`、Apple Vision、`tesseract` など）の表は、中核ではなく `crates/cpt-perception` の `engines` にあります。OCR に使う engine と、cpt の読み取りが失敗したときの代わりの engine は、表の `roles`（`ocr`、`fallback`）で決まります。中核は engine を名前で選びません。

依存は版を固定しています。`office_oxide 0.1.17`（Office）、`pdf_oxide 0.3.78`（PDF。`default-features = false`、`legacy-crypto` と `rendering` だけ）、`scraper`（HTML）、`csv`、`image`、`zip`、`ttf-parser`、`lopdf 0.48.0`（`default-features = false`）。network client、ML、OCR の依存は入っていません。cpt 側のコードは `#![forbid(unsafe_code)]` です。

## 読む（`cpt read`）

### 形式

- pptx / docx / xlsx / xlsm、旧形式の doc / xls / ppt（読むだけ）
- pdf
- html
- md / txt、csv / tsv、json / yaml

macOS でなくても、`textutil` なしで Office の文書を読めます。

- **PowerPoint**：スライドはファイル名の順ではなく、プレゼンテーションの順に読みます。非表示のスライドは読まずに警告にします。タイトル、本文、ノート、表、画像の情報を扱い、文書のプロパティのタイトルを最初の見出しより優先します。
- **Word**：見出しの段、段落、箇条書き、表、プロパティのタイトルを保ちます。隠し文字と変更履歴の削除は除きます。
- **Excel**：ブックのシートの順、非表示のシート、結合セル、数式の計算済みの値、表示形式、コメントとリンクを扱い、表として Markdown に出します。
- **HTML** は parser で Markdown にします。**CSV/TSV** は上限つきで表にします。**JSON/YAML** は読みやすい text として出します。
- **PDF**：メタデータのタイトル、ページごとの区切り（`---` と `<!-- Page N -->`）、アウトライン、表、リンク、フォームの欄の要約を扱います。上限は 1000 ページ、画像の情報 500 個、抜き出す文字 2MiB で、超えたら `truncated` と警告を返します。

### 読めないとき

- 開くのに password が要る PDF は、復号した写しを求める error にします。空の password で開ける（権限だけ鍵のかかった）PDF は、許された範囲を読み、警告を付けます。
- 文字の層がない（画像だけの）ページは、OCR を頼まれていなければ警告にします。文字の層が読めない（CID の対応がない）ときは、文字化けを出さず、警告つきの代わりの表示にします。
- cpt の PDF の読み取りが失敗したときは、`roles` が `fallback` の engine（組み込みでは `pdftotext`）で読みます。その前に `engine-fallback` を監査ログに書きます。最小の OOXML zip のための `internal:ooxml` も代わりとして残っています。

### 画像の取り出し（`--images <dir>`）

- pptx / docx / xlsx / xlsm の `*/media/` と、PDF のページの画像を取り出します。raster 形式（png / jpg / gif / bmp / tif / heic）だけで、magic bytes を確かめます。vector（EMF / WMF / SVG）は警告して飛ばします。
- 出すファイルの名前は cpt が付けます（`office-image-NNN.png`、`page-NNN-image-NNN.png`）。文書の中の path を使わないので、path traversal は起きません。
- 上限は 100 枚、1枚 16MiB、合計 64MiB、16M ピクセルです。PDF の RGB JPEG はそのまま、それ以外は PNG にし直します。
- 書き込みはフォルダとファイルごとに判定と監査を通します。セッションは自分のコンパートメントにだけ書け、上書きはしません。ファイルごとに `document-image`（内容の sha256、bytes、出どころ）を残します。

### OCR（`--ocr`）

- 頼まれたときだけ OCR します。頼まずに読んだ文書に画像があると、`digest` と `check` の警告が `--ocr` を案内します。
- `cpt-document` は OCR する画像を callback に渡し、`perceive.rs` が `roles` に `ocr` を持つこの機械の engine を、画像ごとに箱の中で動かします。使える engine がなければ error です。
- PDF は文字の層がないページを 200dpi で描いて OCR し、文字をそのページの位置に入れます。Office の画像は取り出して OCR し、`## Image text (OCR)` の節に足します。OCR する画像は 50 枚までです。
- OCR ごとに `document-ocr`（engine、画像の sha256、`network: false`）を監査ログに残します。結果は `document.ocr`（場所、出どころ、文字）に入ります。

### URL を読む（`cpt read https://...`）

- 公開されたアドレスだけに繋ぎます（private / loopback / link-local は断ります）。調べたアドレスにだけ接続するよう名前解決を固定し、リダイレクトは5回まで、hop ごとに調べ直します。上限は 32MiB です。
- セッションからは、そのコンパートメントのラベルの `allow` に `web` があるときだけ取りに行きます。ないときは繋ぐ前に断り、断ったことも監査に残します。取った記録（URL、状態、最後の URL、内容の hash、bytes、リダイレクト）も残します。
- 取った bytes は cpt の scratch にだけ置き、組み込みの `internal:document` engine だけで読みます。外の engine には渡しません。取得が持ち出しの道にならないようにするためです。
- 形式は `cpt-document` が Content-Type、リダイレクト後の URL のパスの拡張子、本文の先頭 1 KiB の順で判定します。CSV にも使われる `application/vnd.ms-excel` の場合は、対応する拡張子を優先し、なければ XLS として読みます。本文から推定するときは、PDF を先に識別し、空白類以外の ASCII 制御文字を含むデータはテキストとして扱いません。HTML は先頭の BOM、空白、コメントを除いた位置で文書型宣言か html 開始タグを確認します。
- URL には `-o`、`--images`、`--ocr`、`--into`、`--local` を付けられません。

## 調べる

`digest` と `check` では、ホストが入力の読み取り許可を確認し、監査とハッシュ計算を行います。`cpt-document` が読み取り結果を集計・検査します。`check` の `truncated` は読み取り時の省略を示します。`ok` は読み取れた範囲の検査結果です。読み取り時の警告は `reader_warnings` に分けて返します。どちらも入力ファイルを1つだけ指定します。

表示対象のスライドやシートが抽出結果に見つからない場合は `section-unavailable` で原本の確認を促します。`uneven-table` は節内の表番号と列数を示します。行番号は見出し行を1とし、Markdown の区切り行を数えません。

- `cpt document digest <file>` → `cpt.document-digest/1`：形式、タイトル、節の種類ごとの数、見出し、表、画像、OCR の数、警告、`truncated`、文字の統計、入力の hash。
- `cpt document check <file>` → `cpt.document-check/1`：読み取りの結果に対する決まった検査です。`empty-slide`、`dense-slide`（1200字を目安）、`untitled-slide`、`uneven-table`、`missing-title`、`image-no-alt`。重さは error / warning / info で、どこのことか（スライド N など）を付けます。error と warning がなければ `ok: true` です。
  - PPTX では、ホストが判定して読んだバイト列（`input.sha256` のもの）を `cpt-document` の `check_file` に渡し、ファイルそのものも検査します。構造の指摘には `part`（`ppt/slides/slide2.xml` など）を付けます。
  - パッケージ（`check_package.rs`）：`broken-rel`、`dangling-rid`、`missing-content-type`、`duplicate-slide-id`、`empty-txbody`、`non-integer-guide`、`malformed-xml` は error、`line-spacing-suspect`、`changes-info-present` は warning、`orphan-part` は info です。名前空間で要素を見るので、`a:` 以外の接頭辞で書かれた XML も同じに扱います。part は 4,000 個、1つ 64 MiB、合計 256 MiB までで、超えたら検査せずにエラーです。
  - スライドの文字（`check_pptx.rs`、幅の表は `text_fit.rs`、フォントは `fonts.rs`）：`ja-font-unset`（和文に東アジアのフォントが無い）、`text-overflow`、`unexpected-wrap`、`orphan-wrap` は warning、`kinsoku-explicit`、`fit-unknown`、`font-missing`、`font-app-only` は info です。幅の表は Kyberion の `protocol-text-fit`（全角 1em、和欧間 ¼em、内側の余白 0.1in / 0.05in、行の高さは大きさ × 1.2 × 行間、禁則）を移したもので、資料のフォントが端末にあればそのフォントの字幅で置き換えます（和欧間の空きの有無だけで変わる結果は info）。プレースホルダーはレイアウトとマスターから位置・大きさ・文字の大きさを受け継いで見積もり、回転、縦書き、折り返し無し、表、あふれて縮む自動調整は `fit-unknown` に数えます。
- `cpt document diff <before> <after>` → `cpt.document-diff/1`：両方を cpt が読むとおりに比べます。hash の一致、形式とタイトル、節・表・画像の数、canonical Markdown の行の差分を返します。ホストが両方の読み取りを判定・記録し、`cpt-document` が読み取り結果を比較します。
  - `identical` はファイル全体のバイト列が同じかを示します。差分が0件でも、書式だけが違う場合や比較範囲外に変更がある場合があります。
  - `read_truncated` は文書の読み取り段階での省略を、`text.line_limit_reached` は先頭2000行を超えて比較しなかった部分の有無を、それぞれ `before` と `after` で示します。片方でも2000行を超えると `text.truncated_input` が true になります。
  - 3行以上の一致で差分を区切り、`text.total_hunks` 件のうち最初の50件を表示します。残りがあれば `text.hunks_omitted` が true になります。追加・削除の行数には表示を省いた差分も含みます。

どれも読むだけで、入力は判定して監査に残します。

## 直す・作る

### 書く操作の共通の仕組み（`src/document.rs` の `run_op`）

- 入力を判定して読みます。セッションは管理フォルダの中しか読めません。
- 出力を書く前に判定します。出力には入力の由来の印とセッションの由来を引き継ぎます。
- 変換は純粋な関数なので、失敗しても何も残りません。
- 同じフォルダの一時ファイルに書き切ってから rename するので、途中のファイルは残りません。出力先のフォルダがなければ error です。上書きは `--force` のときだけで、直前にもう一度確かめます。
- `document-op` の監査（入力と出力の sha256、bytes、操作の detail と警告）を残し、`cpt.document-op/1` の受け取りを返します。入力の上限は 256MiB です。
- 書く操作も、他の書き込みと同じ判定で進みます。cpt は既定で人を待たずに進める前提です（`cpt autonomy init` の `autonomous`）。統制が要る利用者は `fsa` / `nist` のひな形、統制パック、Cedar の forbid で締めます。

### 操作

- **Office の text**：`cpt document patch <in> --replace find=replace` は pptx / docx の `<a:t>` / `<w:t>` だけを書き換え、画像など他の part はそのままにします。`--set-cell sheet:ref=value` は xlsx のセルを書きます（シートは1始まり、A1 形式、数・真偽・文字を推定）。
- **スライドを除く**：`cpt document pptx filter <in> --remove 2,4 -o <out>`。zip の package の段で、スライドの一覧、関係、スライドとノートの part、Content_Types の項目をすべて除きます。非表示にするだけでは機密のスライドの bytes が残るので、そうしません。見慣れない XML の構造は推測せず error にします。すべてを除くことはできません。`--slides` も同じ意味で受け付けます。
- **PDF のページ**：`pdf extract|delete|reorder --pages 1-3,5`、`pdf rotate --degrees 90`、`pdf merge`、`pdf metadata --set key=value`（title / author / subject / keywords / producer）。
- **PDF の暗号**：`pdf encrypt`（AES-256）と `pdf decrypt`。password は `--password` か `CPT_DOCUMENT_PASSWORD` で渡します。引数は process の一覧から見えるので、環境変数を勧めます。password は受け取りにも監査にも書きません。
- **押印・透かしの対象**：入力 PDF は1つです。`--pages 1-3,5` のように指定し、省略すると全ページが対象です。範囲が重なるページも1回だけ処理します。同じオプションの複数指定と、その操作で使えないオプションは入力の読み取り前に断ります。
- **PDF の画像の押印**：`pdf stamp --image <png>`。座標は point、原点は左下で、既定の位置は (36, 36)、幅は 144 です。幅と高さは 0 より大きく 2000 以下（小数点以下6桁でゼロになる値を除く）で、高さを省略したときだけ PNG の縦横比を保ちます。16 bit PNG を 8 bit に変換した場合は `result.detail.warnings` に記録します。PNG は操作の2つ目の入力として判定・監査します。
  - 書き込みは `lopdf` による incremental update です。入力の bytes をそのまま先頭に残し、既存の content stream を作り直さず、新しい画像・mask・content と、変えたページと resource だけを後ろに足します。無関係の object が書き直しで変わらないようにするためです。
  - 画像は8bit の DeviceGray / DeviceRGB の XObject として埋め、alpha は `/SMask` にします。16bit は8bit に落とし、警告にします。16,777,216 ピクセルを超える PNG は展開前に断ります。
  - 親から継いだ resource や、ページ間で共有される resource は直接変えず、対象のページに写してから名前（`/CptIm<N>`、ぶつかれば suffix つき）を足します。
  - 出力を読み直し、画像がページの resource に載ったことを確かめてから返します。暗号化された PDF と、xref が壊れて復元の走査が要る PDF は error にします。
  - この操作だけ `lopdf` を使うのは、`pdf_oxide 0.3.78` の overlay では画像の XObject と resource の登録が保存されず、描画されないためです。
- **PDF の限られた text の置換**：`pdf replace-text --replace find=replace [--pages]`。抜き出した1つの span の中の一致だけを置き換えます。元の span の範囲は destructive redaction で取り除き、置換後の文字を base-14 の font で描き直します。回転や変形のある span、span をまたぐ一致、WinAnsi に入らない置換、他の span と重なる場合、redaction が安全と判断できない場合は、出力を作らず error にします。空の置換は redaction と区別するため断ります。font の見た目は近似です。
- **PDF の透かし**：`pdf watermark --text ... --font <ttf|otf> [--size] [--opacity] [--degrees]`。既定値は 48 point、不透明度 0.2、回転角 45 度です。文字は1行200文字以内、サイズは 6〜200 point、不透明度は 0.01〜1 で、濃淡で近似します。渡された font の glyph の輪郭を `ttf-parser` で読み、vector の path として中央に描きます。font が持っていれば日本語も描けます。透かしは `/Watermark` の artifact で、選べる文字ではありません。font は2つ目の入力として判定・監査します。
- **生成**：`cpt document render <in.md|design.json> --to pptx|docx|xlsx|pdf -o <out> [--font ttf]`。
  - `.json` なら design、それ以外は Markdown として読みます（受け取りの `detail.input` に残ります）。入力の上限は 8MiB です。
  - Markdown は Office では `office_oxide` の IR を、PDF では `pdf_oxide` の builder を通します。
  - design は `cpt.document-design/1`（title、author、sections：種類、タイトル、段落、箇条書き、番号、表、ノート、layout）です。スライドのノートも埋め、`cpt read` で読み戻せます。Kyberion の design JSON（`slides`、slide の `body`）も読み替えて受け付けます。PDF は Markdown にして描きます。
  - PDF で日本語を描くには `--font` で TTF / OTF を渡します。組み込みの font は日本語を持たないので、渡さなければ警告が残ります。macOS の system font は TTC が多いので、TTF / OTF を用意します。

## 制限

- PNG の押印は raster の PNG だけです。ICC profile や gamma は正確には保ちません。
- 透かしの `--opacity` は、`pdf_oxide` が alpha の resource を出せないため灰色の濃さで近づけています。glyph を1つずつ並べるので、複雑な shaping が要る文字は描けません。font は TTF / OTF です（TTC は対象外）。
- PDF の置換は上の条件の範囲だけです。元の span の範囲に重なる絵は redaction で消えることがあります。
- design の `layout` は保持するだけで、まだ解釈しません。

## 今後

- PDF：ページの重ね合わせ（`merge_page` 相当、XObject form）、redaction の操作、span をまたぐ・回転した・Unicode の置換、本当の alpha の透かし、複雑な shaping。
- PowerPoint：スライドの差し替え。
- 生成：brief から design を作る compiler、layout の解釈、design の画像。
- 検査：DOCX と XLSX のパッケージ検査、描画しての確認（LibreOffice などをエンジンの契約で呼び、描いた行と見積もりを比べる）、往復で部品が落ちていないかの part 単位の比較。
- OCR：文字のあるページの中の画像の OCR、確からしさと言語の情報。
- URL：`--ocr` や `--images` との組み合わせ、取った内容を管理フォルダに残す判定つきの道、外の engine へ渡すかの判断。
- 堅さ：parser の panic や資源の使い切りを分けるため、必要なら別 process にします。
- `pdf_oxide` の overlay の不具合を upstream に報告・修正を還元します。
