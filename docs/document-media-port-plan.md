# Kyberion document/media capability port plan

Kyberion の `read` と document 系 media 機能を cpt に移植する。対象は PDF、PowerPoint、Word、Excel、HTML、text/data 形式で、読み取りを先に完成させ、その上に render/patch/digest/diff/preflight を段階的に載せる。

## 原則

- `cpt read` は read-only perception のままにする。render/patch/write は別の document operation にする。
- 既存の `cpt.act/1`、`results[0].text`、`projects/documents` の契約を壊さない。構造化情報は additive に追加する。
- 単純な PPTX の Markdown 出力は既存 golden test と互換に保つ。
- external crate は低レベル engine に限定し、Kyberion 相当の意味論（title、hidden、notes、table、warning、provenance）は cpt 側に実装する。
- 入力は untrusted document として扱い、サイズ、展開サイズ、section/page/sheet/slide 数、画像数、出力文字数に上限を置く。
- 解析時に network access しない。OCR は opt-in、既定は local OCR のみとし、外部 OCR は既存の data label permission に従う。
- write 系はすべて入力/出力 hash、engine/version、warning、check を記録する。
- cpt 側 wrapper は `#![forbid(unsafe_code)]` を維持する。依存 crate は feature を最小化し、Phase 0 で供給網と挙動を確認する。

## Phase 0 — dependency proof of concept と契約固定

目的: document parser の採用方針を確定し、後方互換の schema を固定する。

- `office_oxide 0.1.17` を Office の第一候補、`pdf_oxide 0.3.78` を PDF の第一候補として検証する。
- 日本語 docx/pptx/xlsx/pdf、破損ファイル、暗号化ファイル、巨大/悪意ある zip 構造、依存 tree、feature、network非依存を確認する。
- `cpt.document-read/1` と将来の `cpt.document-op/1` の形を定める。
- crate が要件を満たさない場合は、xlsx を `calamine`、docx/pptx を `zip` + `quick-xml`、PDF を既存 `pdftotext` fallback とする代替案に切り替える。

合格条件:

- 依存採否と feature 方針が決まる。
- 暗黙の network access や不要な ML/OCR 依存が入らない。
- structured output を追加しても既存 consumer が変更不要である。

## Phase 1 — OOXML / text / HTML read parity

目的: `pnpm kyberion read` 相当の文書読み取りを、cpt の governance の下で実現する。

対象:

- pptx / docx / xlsx / xlsm
- html
- md / txt
- csv / tsv
- json / yaml

可能なら legacy `doc` / `xls` / `ppt` は read-only bonus とし、write/render の対象にはしない。

実装:

- 新しい workspace crate `crates/cpt-document` を作る。
- `DocumentRead` model、canonical Markdown renderer、warning/table/image metadata、limits を実装する。
- `src/perceive.rs` の現在の素朴な OOXML 抽出を `cpt-document` へ委譲する。
- `results[0].text` は canonical Markdown のままにし、`results[0].document` に optional structured object を追加する。
- engine permission、実行前 audit、local-only builtin の扱いは変えない。

PPTX:

- slide 順はファイル名順ではなく presentation order にする。
- hidden slide は読まず warning にする。
- slide title、body、speaker notes、table、image metadata を扱う。
- core properties title を最初の heading より優先する。

DOCX:

- heading level、paragraph、list、table を保持する。
- core properties title を扱う。
- hidden text/tracked deletion は既定で除外する。

XLSX:

- workbook sheet order、hidden sheet、merged cells、formula cached value、number format、comments/hyperlinksを扱う。
- table-like output を Markdown に保持する。

HTML/text/data:

- HTML は parser ベースで Markdown 化する。
- CSV/TSV は size cap 付きで Markdown table にする。
- JSON/YAML は readable Markdown/code block にする。

合格条件:

- `cargo test` が通る。
- 既存 pptx golden output が変わらない。
- `projects/documents` を無修正で使える。
- macOS 以外でも `textutil` なしに docx/pptx/xlsx を読める。
- 破損 zip、huge XML、zip bomb が制限内で失敗する。
- 解析後に staging/scratch の残骸を残さない。

## Phase 2 — PDF read parity

- `pdf_oxide` を第一エンジンにし、失敗時は既存 `pdftotext` fallback を残す。
- page単位の Markdown/text、metadata title、outline、encrypted PDFの明示的error、scanned PDF判定を入れる。
- scanned page は warning とし、`--ocr` で render + local OCR に進む。

## Phase 3 — embedded images / OCR / URL read

- `--images <dir>` で embedded image を governed write として抽出する。
- 画像数、総bytes、path traversal、vector conversion を制限する。
- document embedded image と scanned PDF page に opt-in OCR を統合する。
- URL read は redirect、content type、size、data label、audit を含めて別途設計する。

## Phase 4 — digest / patch / PDF edit

- `cpt document digest/check/diff`。
- pptx slide text、patch、filter、replace slides。
- docx replace text、xlsx set cell。
- pdf split/merge/extract/delete/reorder/rotate/metadata/stamp、限定 text edit。
- write は事前判定、atomic write、input/output hash audit に従う。

## Phase 5 — render / design protocol

- Markdown/design JSON から pptx/docx/xlsx/pdf を生成する。
- Kyberion design JSON は compatibility adapter 経由で cpt design model に読み込む。
- 生成物は `cpt read` で読み戻し、round-trip golden test を持つ。

## Phase 6 — diff / preflight / visual validation / hardening

- OOXML package diff、slide text diff、cell diff。
- overflow、empty slide、missing image、font fallback、broken relationship の preflight。
- LibreOffice/poppler による rasterize と visual comparison。
- parser panic/resource exhaustion 隔离のため必要に応じて helper process 化する。

## Phase 0 result (2026-12-06)

- `office_oxide 0.1.17` を Phase 1 の Office engine として採用する。日本語 pptx/docx/xlsx、core properties title、speaker notes、hidden sheet、破損 zip、decompression-ratio 制限を確認した。external network/ML/OCR 依存はない。hidden slide は typed model で検出できるが、既定 Markdown は hidden を除外しないため、cpt側rendererで意味論を実装する。
- `pdf_oxide 0.3.78` は Phase 2 の第一候補として採用保留ではなく読み取り用途で採用する。LibreOffice生成の日本語PDFについて見出し・本文・表をMarkdown抽出できることを確認した。`default-features = false, features = ["legacy-crypto"]` では ML/OCR/network client は依存に入らない。PDF生成時のCJK fontは別途課題なので Phase 5 で扱う。
- Phase 1 では `office_oxide` だけを本体依存に入れる。PDF read engine は Phase 2 で追加し、既存 `pdftotext` fallback は残す。
- HTML は `scraper`、CSV/TSV は `csv` crate を使う。YAML/Markdown/text は readable text として扱い、YAML専用parserは入れない。

## Phase 1 implementation status (2026-12-06)

実装済み: `crates/cpt-document` を新設し、pptx/docx/xlsx/xlsm・legacy doc/xls/ppt・html/text/markdown/csv/tsv/json/yaml を canonical Markdown と `cpt.document-read/1` structured metadataへ変換する。`perceive.rs` には builtin `internal:document` engineを追加し、既存の `results[0].text` / `cpt.act/1` 契約は維持しつつ `results[0].document` を additive fieldとして追加した。`internal:ooxml` は fallback として残る。最小OOXML zipに対する従来互換fallbackも warning付きで残し、既存pptx golden outputを維持する。検証: `cargo test --workspace` 全件pass、`cargo clippy -p cpt-document --all-targets -- -D warnings` pass、`cargo clippy -p cpt --lib -- -D warnings` pass。

## Phase 2 implementation status (2026-12-06)

実装済み: `pdf_oxide 0.3.78` を `default-features = false, features = ["legacy-crypto"]` で `cpt-document` に追加し、PDFを canonical Markdown と `cpt.document-read/1` structured metadataへ変換する。metadata title、page構造、複数page separator (`---` + `<!-- Page N -->`)、outline、Markdown table、link annotation、form field summary、encrypted/scanned/unreadable text layerのwarningを扱う。open passwordが必要なPDFは decrypted copy を求める actionable error にする。empty user passwordで開けるowner/permissions locked PDFは許可範囲を読み、encrypted warningを付ける。scanned/image-only PDFはOCRを実行せず、document OCR未統合であることをwarningに出す。unreadable CID text layerはmojibakeをそのまま出さず、警告つきの占位表示にする。PDF parse failure時はbuiltin `pdftotext` engineをfallbackとして実行し、その実行前に `engine-fallback` audit eventを書く。untrusted PDFに対して1000ページ・500画像metadata・2MiB抽出textの上限を置き、超過時は `truncated` と warningを返す。

検証済み: LibreOffice生成の日本語PDFで metadata title・本文・表抽出、複数page separator、link annotation、owner/password encryption、image-only PDF warning、corrupt PDF error。`cargo test -p cpt-document --test read` 13件pass、`cargo test --workspace` 全件pass、`cargo clippy -p cpt-document --all-targets -- -D warnings` pass。依存treeにnetwork client/ML/OCR dependencyは入らない。

残課題: scanned PDFの実OCR、embedded image file抽出、PDF form field/outlineの網羅fixture、PDF parser failure時の pdftotext fallback success fixture。PDF生成時のCJK font品質はPhase 5で扱う。
## Phase 3 implementation status (2026-12-07)

実装済み:

- **embedded image抽出** (`cpt read --images <dir>`): `cpt_document::extract_images` が pptx/docx/xlsx/xlsm の `*/media/` parts と PDF page画像をメモリ内抽出する。raster形式 (png/jpg/gif/bmp/tif/heic) のみ、magic bytes検証つき、vector/EMF/WMF/SVGはwarningでskip。出力ファイル名は cpt側生成 (`office-image-NNN.png` / `page-NNN-image-NNN.png`) で package pathを一切使わないため path traversalは構造的にない。上限: 100画像・個別16MiB・総64MiB・16MP。PDF画像はRGB JPEGを原形保持し、それ以外はPNG再encode (CMYK JPEG等がviewerで開ける)。legacy doc/xls/ppt は非対応warning。write は `perceive::write_extracted_images` が実施し、directory/fileごとに `judge` + `hook::record` で事前audit、sessionは自分のcompartmentにのみ書け、overwriteはしない (`create_new`)。各ファイルに `document-image` audit event (content sha256, bytes, source) を残す。pdf_oxideの既定filterは8x8未満の画像(glyph fragment)を落とすことに注意。
- **opt-in OCR** (`cpt read --ocr`): callback設計 — `cpt_document::read_path_with_options` が `OcrImage` をcallbackに渡し、cpt側 (`perceive::apply_read_ocr`) が local OCR engine (apple-vision優先、tesseract fallback、どちらもなければerror) を画像ごとに1回ずつbox内実行する。PDFはtext layerのない/unmappableなページを pdf_oxide `rendering` feature (tiny-skia、network依存なし) で200dpi PNG renderしてOCRし、認識textをページ位置に挿入する (上限50ページ)。Office embedded imageは抽出してOCRし `## Image text (OCR)` sectionに追加する。OCR実行ごとに `document-ocr` audit event (engine, image sha256, network:false)。OCRなしの既定出力は一切変わらず、OCRがtextを返さなかった場合は "OCR yielded no text" warningに変わる。`document.ocr` は additive field (location/source/text)。外部OCRサービスは使わず、network分離はengine boxの既存機構に従う。
- **URL read** (`cpt read https://...`): `src/webread.rs` — public addressのみ (private/loopback/link-local拒否)、DNS pinning (検査済みaddressにのみ接続)、redirectは5回まで各hop再検証、32MiB上限、60s timeout。session実行時はsession compartmentのlabelに `web` allowが必要 (ない場合は接続前に拒否し拒否自体をaudit)。`connect` audit eventにURL、status、final URL、content hash、bytes、redirect数を記録。bytesはcptのscratchにのみ置き (managed treeには書かない)、builtin document engineのみで読み operator engineには渡さない (fetchがexfiltration pathにならないように)。content type → URL拡張子 → magic bytes sniffingの順で形式判定。-o/--images/--ocr/--into/--localとの組合せは現状不可。例: `cpt read https://example.com/` がcanonical Markdownを返すことを実機確認済み。

検証済み: cpt-document 20テストpass (extraction/OCR callback/magic mismatch含む)、`embedded_image_extraction_is_a_judged_and_audited_write` と `url_read_is_refused_without_the_web_connection_before_any_network` の統合テストpass、`cargo test --workspace` 全件pass、`cargo clippy -p cpt-document --all-targets -- -D warnings` / `cargo clippy -p cpt --lib -- -D warnings` pass。実機smoke: `cpt read https://example.com/` 成功、`cpt read --ocr scan.pdf` でapple-vision engineがbox内実行され "OCR yielded no text" warningに遷移することを確認 (noise画像のため認識textなしは正しい)。

残課題: text-bearing page上のPDF embedded image個別OCR (現状はtext layerなしページのrender OCRのみ)、OCR textのconfidence/言語metadata、URL readの--ocr/--images組合せ、fetched contentをmanaged treeに永続化する governed path (必要なら `--into` 拡張)、operator engineへのURL content委譲の可否判断。
## Phase 4 implementation status (2026-12-07, partial: operations foundation)

実装済み:

- **変換層** (`cpt-document::ops`): すべて純粋な bytes→bytes 変換で、I/O・governanceを持たない。`pdf_select` (extract/reorder、`extract_pages_to_bytes`で順序保持を検証済み)、`pdf_delete` (complement保持、空documentはerror)、`pdf_rotate` (全pageまたは指定page、90度倍数検証)、`pdf_merge` (`merge_from_bytes`)、`pdf_metadata` (title/author/subject/keywords/producer)、`office_replace_text` (pptx/docx、office_oxide edit layerで `<a:t>`/`<w:t>` のみ書き換え、画像等の他partは温存)、`xlsx_set_cells` (1-based sheet、A1 reference、number/bool/string型推定)、`parse_page_spec` (1-3,5形式、範囲検証)。password-protected PDFは actionable error。入力上限256MiB。
- **governance層** (`src/document.rs`): `run_op` は input read を `judge`+`hook::record` (sessionはmanaged tree内のみ)、output writeを事前判定し input の provenance tagとsession originを引き継いでauditしてから変換を実行する。writeは同一directoryのtemp siblingへの完全write後renameでatomic (partial fileは残らず、parent dir不在はerror、temp残骸なし)。overwriteは `--force` 必須で直前再検査あり。`document-op` audit eventに input/output sha256・bytes・detailを記録。receiptは `cpt.document-op/1`。
- **digest**: `cpt document digest` が `cpt.document-digest/1` を出力 — format/title/sections種別count/headings/tables/images/ocr segment数/warnings/truncated/text統計/input hash。read auditつき。
- **CLI**: `cpt document digest|patch|pdf extract|delete|reorder|rotate|merge|metadata` (`--replace find=replace`、`--set-cell sheet:ref=value`、`--pages 1-3,5`、`--degrees`、`--set key=value`、`--force`)。

検証済み: cpt-document 28テストpass (ops 8件: merge/extract/reorder/delete/rotate/metadata roundtrip、page spec validation、encrypted error、pptx/docx/xlsx patch roundtrip)、統合テスト `document_operations_are_judged_atomic_and_audited` (overwrite refusal、他compartment拒否、hash audit、temp残骸なし) と `document_digest_reports_structure_and_is_audited` pass、`cargo test --test parts` 24件pass、clippy `-D warnings` (cpt-document all-targets, cpt lib) pass。実機smoke: digest/extract/metadata/patch/overwrite拒否がCLIで動作し、patch後pptxを `cpt read` で読み戻して画像温存とtext置換を確認。

未実装 (Phase 4残り): pptx filter/replace slides、pdf stamp/watermark・限定text edit、`cpt document diff`、check/preflight。これらは次回以降。

注意: 作業中にユーザーが src/meeting_audio.rs / src/ledger.rs を並行編集しており、`cargo clippy --all-targets` の lib unit test target は `stream_tail_seconds` field 不足で現状compile error。これは cpt-document/document ops とは無関係のユーザー作業中変更で、本実装の対象外。
## Phase 4 implementation status (2026-12-07, second increment)

追加実装済み:

- **pptx slide filter** (`cpt document pptx filter <in> --slides 2,4 -o <out>`): `cpt-document::pptx_filter` が zip package レベルで slide を除去する。office_oxide の EditablePackage は part 除去を持たず、slide part を残す「非表示化」は機密slideのbytesが残るため不適格。sldIdLst entry・presentation.xml.rels・slide part・slide rels・notesSlide part+rels・Content_Types override をすべて除去し、mainstream でない XML 構造は推測せず error にする。テストで、除去slideの本文・speaker notes の bytes が package 内に残らないこと、残slideの notes が保持されること、reader roundtrip が通ることを検証済み。
- **pdf image stamp** (`cpt document pdf stamp <in> --image <png> [--pages spec] [--x/--y/--width/--height] -o <out>`): pdf_oxide `add_image_bytes_to_page` で PNG overlay。height 省略時は PNG の aspect ratio を保持。stamp image は operation の第2 input として read judged+audit される。座標は points、bottom-left 原点。
- **`cpt document diff <before> <after>`**: 両 input を governed read し `cpt.document-diff/1` を返す — identical/hash、format/title 一致、sections/tables/images counts、canonical Markdown の LCS line diff (hunks 上限50、2000行/側 cap、巨大入力は counts のみ)。write なし。

検証済み: cpt-document ops 12テストpass (slide filter byte除去、stamp image embedded検証)、統合テスト `document_diff_compares_as_cpt_reads_and_is_audited`・`pdf_stamp_runs_as_a_governed_operation`・`pptx_filter_removes_slides_as_a_governed_operation` pass、`cargo test --test parts` 27件pass、clippy `-D warnings` pass。実機smoke: stamp/diff/pptx filter validation error (1枚deckの全除去拒否) すべてCLIで動作。

Phase 4 残り: pptx replace slides、pdf 限定 text edit (pdf_oxide は document-level replace API を持たず、span分割textの安全な置換は困難なため慎重な設計が必要)、text watermark (pdf_oxideにtext描画APIなし)。check/preflight/visual validation は Phase 6。
## Phase 5 implementation status (2026-12-07, first increment)

実装済み:

- **Markdown → document render** (`cpt document render <in.md> --to pptx|docx|xlsx|pdf -o <out> [--font ttf]`): `cpt-document::render` が canonical Markdown を入力契約として bytes を生成する。Office は office_oxide の IR 経由 (`create_from_markdown_to_writer`)、PDF は pdf_oxide `PdfBuilder::from_markdown`。入力上限 8MiB。governed operation として input read 判定・atomic write・overwrite 制御・hash audit は Phase 4 と同じ。
- **PDF の CJK font**: `--font <ttf/otf>` で TrueType/OpenType bytes を埋め込み、bundled fallback がカバーしない Unicode (CJK) を描画できる。font は operation の第2 input として audit される。未指定時は notes に警告が残る。macOS の system font は TTC が多く、利用者が TTF/OTF を用意する運用。
- **round-trip 検証済み**: render した pptx/docx/xlsx/pdf を `cpt_document::read_path` で読み戻し、日本語本文・table・section 構造が保持されることをテストで確認 (6件)。
- **事故と復旧の記録**: 実装中に既存の private `render` モジュール (IR→Markdown renderer) を誤って上書きしたが、golden テスト (read 20件・parts 27件) が全件 pass する状態で再構築済み。テストが golden として機能した実例。

Phase 5 残り: versioned design JSON 入力 (`cpt.document-design/1`)、brief_to_design_protocol 相当の semantic compiler、slide/page/sheet の layout hint、speaker notes 出力、Kyberion design JSON adapter。
## Phase 5 implementation status (2026-12-07, second increment — design input)

実装済み:

- **`cpt.document-design/1` design model** (`cpt-document::design`): title/author/sections (kind, title, paragraphs, bullets, numbered, table, notes, layout hint)。office_oxide IR を直接構築し、section title → heading、speaker notes は `Section::speaker_notes` として埋め込む。render した pptx を `cpt read` で読み戻すと speaker notes まで round-trip することを検証済み。
- **Kyberion adapter**: top-level `slides` → `sections`、slide の `body` string/array → `paragraphs`、kind 未指定は `slide` とする tolerant な正規化。`parse_design` が受理。
- **CLI**: `cpt document render` の input が `.json` なら design、それ以外は Markdown として自動判別 (receipt の `detail.input` に記録)。
- PDF は canonical Markdown 経路で flatten。CJK は `--font` 未指定時に描画不可 (bundled fallback の既知制限) — テストは latin で構造検証、日本語は font 供給時の運用。

残課題 (Phase 5→6): brief→design semantic compiler、layout hint の解釈 (現在は carry のみ)、images in design、check/preflight、visual validation、pptx replace slides、pdf text edit/watermark (pdf_oxide API 制約)。

検証: cpt-document 44テスト全 pass (design 5件含む)、parts 27件 pass、cpt-document clippy clean、design JSON → pptx CLI で speaker notes round-trip を実機確認。`src/console.rs:124` に私の変更と無関係な既存 clippy warning あり (ユーザー並行作業ファイルのため未着手)。
## Phase 6 implementation status (2026-12-07, first increment — preflight)

実装済み:

- **cpt document check** → `cpt.document-check/1`。canonical read 上の deterministic preflight: empty-slide / dense-slide (1200文字 heuristic) / untitled-slide / uneven-table / missing-title / image-no-alt。severity は error/warning/info、finding は slide N 等の section label 付き。read-only で input は judged read。warning ゼロで ok: true。テストで empty/dense/untitled の検出と clean deck の warning ゼロを検証済み。cpt-document 45テスト・parts 27件 pass、clippy clean。

残課題: brief→design compiler、layout hint 解釈、design images、visual validation (rasterize比較)、pptx replace slides、pdf text edit/watermark (pdf_oxide制約)。
## Review cycle 1 (2026-12-07): feature / NFR / UX

実施内容: encrypt/decrypt 実装 (AES-256, bytes→bytes pure) + レビュー + 改善適用。

### Feature review

- Kyberion pypdf bridge との parity: merge/extract/delete/reorder/rotate/metadata/encrypt/decrypt 揃った。cpt は subprocess なしの native 実装で governance が一貫。
- cpt 独自: PNG image stamp (Kyberion は PDF ページ overlay のみ)、design JSON render + speaker notes round-trip、document check (preflight)、document diff、embedded image 抽出、opt-in OCR。
- 残ギャップ: PDF ページ overlay stamp (pdf_oxide に merge_page 相当なし — XObject form 埋め込みが必要で大規模)、pptx replace slides、visual validation、brief→design compiler、Kyberion layout_preflight の移植。

### NFR review

- セキュリティ: encrypt password は receipt/audit に残らないことを確認 (detail は algorithm/open_password bool のみ)。**argv 露出問題を発見し本サイクルで改善**: `--password` は ps で見えるため `CPT_DOCUMENT_PASSWORD` env fallback を追加し error message が env var を案内する。
- リソース上限: input cap 256MiB 一貫、encrypt/decrypt も同じ cap。
- 純粋性: ops/render/design/check は fs/network 非接触の bytes→bytes を維持 (encryption も save_to_bytes_with_options で確認)。
- 依存: pdf_oxide pinned、network/ML 依存なし継続。

### UX review

- CLI 一貫性: `pdf <op>` サブコマンド pattern は統一。`patch` は Office 専用だが名前に表れない — 軽微、usage で補足済み。
- render の .json 自動判別は暗黙的だが receipt `detail.input` に記録され audit 可能。
- error message は actionable (password-protected の指示、overwrite refusal、env var 案内) — smoke test で実際の出力を確認済み。
- 発見・未対応: `--password` を直接使った場合の argv 露出は利用者の選択として残る (env 推奨を error/usage に反映済み)。stdin 入力は pipe 運用と競合するため不採用。

### 改善適用済み (このサイクル)

1. pdf encrypt/decrypt 実装 + CLI + テスト (ops 14件 pass、実機で encrypt→read が actionable error、decrypt 動作確認)
2. CPT_DOCUMENT_PASSWORD env fallback

検証: cpt-document 47テスト・parts 27件全 pass、clippy clean。


## Phase 4 implementation status (2026-12-07, third increment — PDF decrypt/text edit/watermark)

追加実装済み:

- **password付きPDF decrypt**: `pdf_decrypt_with_password` を追加し、`cpt document pdf decrypt` が `--password` または `CPT_DOCUMENT_PASSWORD` を受け付ける。owner-lock/empty open passwordは従来通りpassword不要、open password付きはwrong passwordをactionable errorにする。passwordはreceipt/auditに書かない。
- **限定PDF text edit** (`cpt document pdf replace-text <in> --replace find=replace [--pages spec] -o <out>`): 抽出済みtext span内の一致だけを置き換える。元span領域はpdf_oxideのdestructive redactionで物理的に除去し、置換後textをbase-14 overlayとして描画する。空replacementはexplicit redactionと区別するため拒否。opaque redaction rectangleは描かず、optional content layerはkeepに限定する。対象外（rotated/transformed span、replacement結果がWinAnsiに入らない、跨span一致、composite font等でredaction engineが安全判定できない場合）は出力bytesを作らずerror。
- **font対応PDF text watermark** (`cpt document pdf watermark <in> --text ... --font <ttf|otf> [--pages spec] [--size 48] [--opacity 0.2] [--degrees 45] -o <out>`): 呼び出し側fontのglyph outlineを `ttf-parser` で読み、PDF vector pathとして中央配置・回転描画する。CJKはfont coverageがあれば描画できる。fontはoperationの第2 inputとしてread judged + hash auditされる。watermarkは `/Subtype /Watermark` artifactとして出力される。font raster化は採用せず、`ab_glyph`/`fontdue` は依存に入れなかった（`ttf-parser`はzero-unsafeで、既にpdf_oxideの transitive dependencyでもある）。
- CLI receipt/audit detail に operation warning を含め、近似実装や視覚専用であることが利用者に見えるようにした。

検証済み:

- `cargo test -p cpt-document`: 52件全pass（新規: password decrypt成功/失敗、replace-text page選択/WinAnsi制限/未一致、watermark vector出力/font coverage/bounds）。
- `cargo test --test parts`: 27件全pass。`cargo clippy -p cpt-document --all-targets -- -D warnings`: pass。`cargo clippy --bin cpt -- -D warnings -A clippy::unnecessary-map-or`: pass（strict実行はユーザー並行作業の `src/agenda.rs` の既存 `unnecessary_map_or` 3件で止まる）。
- temp compartmentでの実機CLI smoke: watermark / replace-text / encrypt / decrypt（`CPT_DOCUMENT_PASSWORD`）が exit 0。watermark receiptにはPDFとfont双方のinput hashが出る。
- poppler `pdftoppm` visual smoke: 45度の英語 `CONFIDENTIAL` watermark、水平の日本語 `社外秘` watermark、replace-text後の `watermark VISUAL probe` が実際に描画されることを確認した。

制限:

- replace-textは「1つの抽出span内で一致する」「非rotated/non-transformed」「置換後がWinAnsi」の条件付き。base-14 fontで描き直すためfont metrics/appearanceは近似。元span bbox内に重なる文字以外のartworkはdestructive redactionで除去され得る。他のtext spanと重なる場合は置換せずerrorにするpreflightを入れた。cross-span置換、CJK/Unicode置換、explicit redaction operationは未実装。
- watermarkはglyph outlineのvector artworkでありselectable textではない。opacityはpdf_oxideがalpha ExtGState resourceを公開しないためgray tint近似。glyph-by-glyph layoutなのでcomplex shapingが必要なscriptは未対応。fontはTTF/OTF（TTCは先頭faceとして読める場合があるが運用対象外）。
- 調査中に既知の上游問題を確認: pdf_oxide 0.3.78のoverlay additionsで `ImageContent` を使うと `/Im1 Do` は出るがimage XObject object/resource登録が保存されず、既存PNG stampはcanonical read上の画像数では分かる一方、popplerでは描画されないことを今回のprobeで確認した。watermarkはこの経路を使わずvector化した。PNG stamp自体はupstream修正または自前のXObject/incremental writer実装が必要。

残課題: pptx replace slides、PDF page overlay (`merge_page` 相当/XObject form)、PNG stampのvisual修正、explicit redaction操作、cross-span/rotated/Unicode PDF text edit、真のalpha watermark、complex shaping、brief→design semantic compiler、layout hint解釈、design images、rasterized visual validation、Kyberion `layout_preflight` 相当。

## Phase 4 implementation status (2026-12-07, fourth increment — visible PNG stamp)

追加実装済み:

- **PNG stamp の visual 修正** (`cpt document pdf stamp`): pdf_oxide 0.3.78 の editor overlay 経路が `/Im1 Do` だけを出し、image XObject object と page resource registration を serialize しない upstream bug を確認したため、この operation だけ `lopdf 0.47.0` (`default-features = false`) の低level object/incremental writerに切り替えた。`lopdf` 本体は `#![forbid(unsafe_code)]`。追加依存として `brotli-decompressor 5.x`（既存pdf_oxide側6.xと併存）、`ecb`、`rangemap` 等が入る。これは画像XObjectを安全に登録するための明示的な依存選択。
- **byte-preserving incremental update**: stamp出力は入力PDF bytesをprefixとして保持し、既存content streamをdecode/encodeせず、新しいimage/mask/content objectと変更page/resource objectだけをincremental updateとしてappendする。full object graph rewriteしないので、既存ページ内容や未関係objectの serialization drift を避ける。cross-referenceを復元scanでしか読めないPDFはincremental chainを作れないため、壊れた出力を作らずerrorにする。
- **正しい画像XObject**: PNGは8bit DeviceGray/DeviceRGB + FlateDecode、Predictor 15 DecodeParmsで埋め込み、alpha channelは `/SMask` grayscale imageとして登録する。複数行画像のpredictor decode、半透明alpha合成、image resource registrationをrendering testで確認した。16bit PNGは8bitへdownconvertされるためreceipt warningに出す。PNGはdecode前にIHDRを検査し、16,777,216 pixel超をdecompression bomb対策として拒否する。
- **resource copy-on-writeと名前衝突回避**: page tree祖先から継承した `/Resources` や、複数pageで共有される indirect resource/XObject dictionaryを直接変更せず、stamp対象page側へcopyしてからXObject名を追加する。`/CptIm<N>` が既存resourceと衝突する場合はsuffix付きの空き名を選ぶ。描画streamは `q ... cm /Name Do Q` を既存contentsの後ろにappendするだけで、既存operator列は再構築しない。
- **操作制限**: encrypted PDFは `cpt document pdf decrypt` 後のcopyを対象にする。出力はlopdfでparseし直し、対象pageのeffective resourcesにimage XObjectが登録されたことを確認してから返す。

検証済み:

- `cargo test -p cpt-document`: 58件全pass（ops 25件を含む）。新規testは、image XObject `/Resources` 登録、alpha付きrender、複数行PNG predictor decode、inherited/shared resources非破壊、indirect contents arrayへのappend、既存incremental update済みPDFへの追加append、encrypted input拒否、decompression bomb拒否、出力が入力bytesをprefixとして保持することをcoverする。
- `cargo test --test parts`: 27件全pass。`pdf_stamp_runs_as_a_governed_operation` でstamp画像が第2 inputとしてjudged/auditされることを確認。
- `cargo clippy -p cpt-document --all-targets -- -D warnings`: pass。`cargo clippy --bin cpt -- -D warnings -A clippy::unnecessary-map-or`: pass（strict実行はユーザー並行作業の `src/agenda.rs` の既存 `unnecessary_map_or` 3件で止まる）。
- temp compartmentでの実機CLI smoke: `cpt document pdf stamp` がexit 0、receiptにPDF/PNG双方のinput hash、`alpha: true`、`writer: lopdf-incremental-overlay` が出る。
- poppler `pdftoppm` visual smoke: 半透明赤PNGが実際に薄い赤矩形として描画され、中心pixelが `(255,128,128)`、stamp外が白のままであることを確認。出力PDFが入力PDF bytesをprefixとして保持することも確認した。

制限:

- PNG stampはraster PNG専用で、PDF page overlay (`merge_page` 相当) とは別機能のまま。ICC color profileやgammaはDevice color spaceへの変換で正確には保持されない。16bit PNGは8bitにdownconvertされる。
- encrypted inputはstampせず、先にdecryptする運用。xrefが壊れて復元scanが必要なPDFもincremental updateではなくerrorにする。
- alpha付きPNGは正しく `/SMask` として描画されるが、これは画像stampのalphaであり、前回のvector text watermarkの真のalpha化とは別の残課題。

残課題: pptx replace slides、PDF page overlay (`merge_page` 相当/XObject form)、explicit redaction操作、cross-span/rotated/Unicode PDF text edit、真のalpha vector watermark、complex shaping、brief→design semantic compiler、layout hint解釈、design images、rasterized visual validation、Kyberion `layout_preflight` 相当。pdf_oxide upstreamにはimage overlay serialization bugのreport/patch還元が望ましい。
