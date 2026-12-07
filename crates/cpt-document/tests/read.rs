use cpt_document::read_path;

#[test]
fn pptx_reads_core_title_notes_and_slide_structure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.pptx");
    let mut writer = office_oxide::pptx::write::PptxWriter::new();
    let meta = office_oxide::ir::Metadata { title: Some("Core title wins".into()), ..Default::default() };
    writer.set_metadata(&meta);
    let slide = writer.add_slide();
    slide.set_title("売上 & 利益 計画");
    slide.add_text("次");
    slide.set_notes("発表者メモ\n二行目");
    let slide2 = writer.add_slide();
    slide2.set_title("第二");
    slide2.add_bullet_list(&["項目一", "項目二"]);
    writer.save(&path).unwrap();

    let read = read_path(&path).unwrap();
    assert_eq!(read.document.format, "pptx");
    assert_eq!(read.document.title.as_deref(), Some("Core title wins"));
    assert_eq!(read.document.sections.len(), 2);
    assert!(read.document.sections[0].has_notes);
    assert!(read.markdown.starts_with("# Core title wins\n\n## slide 1\n"));
    assert!(read.markdown.contains("### 売上 & 利益 計画"));
    assert!(read.markdown.contains("### Speaker notes\n> 発表者メモ\n> 二行目"));
    assert!(read.markdown.contains("- 項目一\n- 項目二"));
}

#[test]
fn xlsx_formats_cells_and_skips_hidden_sheets_with_warning() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    let mut wb = office_oxide::xlsx::write::XlsxWriter::new();
    {
        let mut sheet = wb.add_sheet("表示");
        sheet.set_cell(0, 0, office_oxide::xlsx::write::CellData::String("名前".into()));
        sheet.set_cell(0, 1, office_oxide::xlsx::write::CellData::String("値".into()));
        sheet.set_cell(1, 0, office_oxide::xlsx::write::CellData::String("売上".into()));
        sheet.set_cell(1, 1, office_oxide::xlsx::write::CellData::Number(120.0));
    }
    {
        let mut hidden = wb.add_sheet("非表示");
        hidden.set_hidden(true);
        hidden.set_cell(0, 0, office_oxide::xlsx::write::CellData::String("見えない".into()));
    }
    wb.save(&path).unwrap();

    let read = read_path(&path).unwrap();
    assert!(read.markdown.contains("## 表示\n"));
    assert!(read.markdown.contains("| 名前 | 値 |"));
    assert!(read.markdown.contains("| 売上 | 120 |"));
    assert!(!read.markdown.contains("見えない"));
    assert!(read.markdown.contains("_Hidden sheets not read: 非表示_"));
    assert!(read.document.warnings.iter().any(|w| w == "hidden sheets not read: 非表示"));
    assert_eq!(read.document.sections.iter().map(|s| s.hidden).collect::<Vec<_>>(), vec![false, true]);
    assert_eq!(read.document.tables.len(), 1);
}

#[test]
fn docx_reads_headings_lists_and_tables_as_markdown() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.docx");
    office_oxide::create::create_from_markdown(
        "# 報告書\n\nこれは本文です。\n\n- 項目一\n- 項目二\n",
        office_oxide::DocumentFormat::Docx,
        &path,
    )
    .unwrap();
    let read = read_path(&path).unwrap();
    assert_eq!(read.document.format, "docx");
    assert!(read.markdown.contains("# 報告書"));
    assert!(read.markdown.contains("これは本文です。"));
    assert!(read.markdown.contains("- 項目一"));
    assert!(read.markdown.contains("- 項目二"));
}

#[test]
fn csv_json_and_html_have_deterministic_canonical_forms() {
    let dir = tempfile::tempdir().unwrap();

    let csv = dir.path().join("data.csv");
    std::fs::write(&csv, "name,value\nalpha,1\nbeta,2\n").unwrap();
    let read = read_path(&csv).unwrap();
    assert!(read.markdown.contains("| name | value |\n|---|---|\n| alpha | 1 |\n| beta | 2 |"));
    assert_eq!(read.document.tables.len(), 1);

    let json = dir.path().join("data.json");
    std::fs::write(&json, "{\"b\":1,\"a\":[true,null]}\n").unwrap();
    let read = read_path(&json).unwrap();
    assert!(read.markdown.contains("\n  \"b\": 1,\n  \"a\": ["));
    assert!(read.document.warnings.is_empty());

    let html = dir.path().join("page.html");
    std::fs::write(
        &html,
        "<html><head><title>題名</title><script>alert(1)</script></head><body><h1>見出し</h1><p>本文 <a href=\"https://example.test\">リンク</a></p><ul><li>一</li><li>二</li></ul></body></html>",
    )
    .unwrap();
    let read = read_path(&html).unwrap();
    assert_eq!(read.document.title.as_deref(), Some("題名"));
    assert!(read.markdown.starts_with("# 題名\n\n# 見出し"));
    assert!(read.markdown.contains("[リンク](https://example.test)"));
    assert!(read.markdown.contains("- 一\n- 二"));
    assert!(read.document.warnings.iter().any(|w| w.contains("<script>")));
}

#[test]
fn invalid_json_is_preserved_with_warning() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.json");
    std::fs::write(&path, "{not json\n").unwrap();
    let read = read_path(&path).unwrap();
    assert_eq!(read.markdown, "{not json\n");
    assert_eq!(read.document.warnings, vec!["JSON is not parseable — printed as-is"]);
}

#[test]
fn corrupt_binary_is_an_error_not_partial_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corrupt.pptx");
    std::fs::write(&path, b"not a zip").unwrap();
    let err = read_path(&path).unwrap_err();
    assert!(err.contains("corrupt.pptx"), "{err}");
}

fn write_text_pdf(path: &std::path::Path, text: &str) {
    let mut pdf = pdf_oxide::api::Pdf::from_text(text).unwrap();
    pdf.save(path).unwrap();
}

#[test]
fn pdf_reads_japanese_text_title_and_tables() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/japanese-table.pdf");
    let read = read_path(&path).unwrap();
    assert_eq!(read.document.format, "pdf");
    assert_eq!(read.document.title.as_deref(), Some("PDF題名"));
    assert_eq!(read.document.sections.len(), 1);
    assert!(read.markdown.starts_with("# PDF 題名\n"));
    assert!(read.markdown.contains("これは PDF の本文です。"));
    assert!(read.markdown.contains("| 名前 | 値 |\n|---|---|\n| 売上 | 120 |"));
    assert_eq!(read.document.tables.len(), 1);
    assert!(read.document.warnings.is_empty(), "{:?}", read.document.warnings);
}

#[test]
fn pdf_marks_multiple_pages_with_page_comments() {
    use pdf_oxide::editor::EditableDocument;
    let dir = tempfile::tempdir().unwrap();
    let one = dir.path().join("one.pdf");
    let two = dir.path().join("two.pdf");
    let multi = dir.path().join("multi.pdf");
    write_text_pdf(&one, "First page text");
    write_text_pdf(&two, "Second page text");
    let mut editor = pdf_oxide::api::Pdf::open_editor(&one).unwrap();
    editor.merge_from(&two).unwrap();
    editor.save(&multi).unwrap();

    let read = read_path(&multi).unwrap();
    assert_eq!(read.document.sections.len(), 2);
    assert!(read.markdown.contains("---\n<!-- Page 1 -->\n\nFirst page text"));
    assert!(read.markdown.contains("---\n<!-- Page 2 -->\n\nSecond page text"));
}

#[test]
fn password_protected_pdf_is_an_actionable_error() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain.pdf");
    let encrypted = dir.path().join("encrypted.pdf");
    write_text_pdf(&plain, "secret contents");
    let mut pdf = pdf_oxide::api::Pdf::open(&plain).unwrap();
    pdf.save_encrypted(&encrypted, "secret", "owner").unwrap();

    let err = read_path(&encrypted).unwrap_err();
    assert!(err.contains("password-protected"), "{err}");
    assert!(err.contains("decrypted copy"), "{err}");
}

#[test]
fn owner_locked_pdf_with_empty_open_password_is_read_with_warning() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain.pdf");
    let encrypted = dir.path().join("owner-locked.pdf");
    write_text_pdf(&plain, "owner locked contents");
    let mut pdf = pdf_oxide::api::Pdf::open(&plain).unwrap();
    pdf.save_encrypted(&encrypted, "", "owner").unwrap();

    let read = read_path(&encrypted).unwrap();
    assert!(read.markdown.contains("owner locked contents"), "{}", read.markdown);
    assert!(read.document.warnings.iter().any(|warning| warning.contains("PDF is encrypted")));
}

#[test]
fn image_only_pdf_is_structured_and_warns_that_ocr_is_not_enabled() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scan.pdf");
    let mut pdf = pdf_oxide::api::Pdf::from_image_bytes(include_bytes!("fixtures/pixel.png")).unwrap();
    pdf.save(&path).unwrap();

    let read = read_path(&path).unwrap();
    assert_eq!(read.document.sections.len(), 1);
    assert_eq!(read.document.images.len(), 1);
    assert!(read.document.warnings.iter().any(|warning| warning.contains("little or no extractable text")), "{:?}", read.document.warnings);
    assert!(read.document.warnings.iter().any(|warning| warning.contains("not OCR'd")));
}

#[test]
fn a_read_without_ocr_says_how_to_ask_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let pdf_path = dir.path().join("scan.pdf");
    let mut pdf = pdf_oxide::api::Pdf::from_image_bytes(include_bytes!("fixtures/pixel.png")).unwrap();
    pdf.save(&pdf_path).unwrap();
    let deck = dir.path().join("deck.pptx");
    pptx_with_image(&deck);

    for path in [&pdf_path, &deck] {
        let read = read_path(path).unwrap();
        let warnings = &read.document.warnings;
        assert!(warnings.iter().any(|w| w.contains("not OCR'd") && w.contains("--ocr")), "{warnings:?}");
        assert!(!warnings.iter().any(|w| w.contains("not enabled")), "OCR exists; the warning must not say it is missing: {warnings:?}");
    }
}

#[test]
fn corrupt_pdf_is_an_error_not_empty_markdown() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corrupt.pdf");
    std::fs::write(&path, b"not a pdf").unwrap();
    let err = read_path(&path).unwrap_err();
    assert!(err.contains("corrupt.pdf"), "{err}");
}

#[test]
fn pdf_preserves_inline_and_annotation_links() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/multipage-link.pdf");
    let read = read_path(&path).unwrap();
    assert_eq!(read.document.title.as_deref(), Some("Phase Plan"));
    assert!(read.markdown.contains("[specification link](https://example.com/specification)"));
    assert!(read.markdown.contains("- Link: https://example.com/specification"));
}

fn pptx_with_image(path: &std::path::Path) {
    let mut writer = office_oxide::pptx::write::PptxWriter::new();
    let slide = writer.add_slide();
    slide.set_title("図入り");
    slide.add_image(include_bytes!("fixtures/pixel.png").to_vec(), office_oxide::ir::ImageFormat::Png, 0, 0, 914400, 914400);
    writer.save(path).unwrap();
}

#[test]
fn office_embedded_images_extract_with_generated_safe_names() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.pptx");
    pptx_with_image(&path);

    let extracted = cpt_document::extract_images(&path).unwrap();
    assert_eq!(extracted.images.len(), 1, "{:?}", extracted.warnings);
    let image = &extracted.images[0];
    assert_eq!(image.format, "png");
    assert_eq!(image.suggested_name, "office-image-001.png");
    assert!(!image.suggested_name.contains('/'), "generated name never carries package paths");
    assert_eq!(image.bytes, include_bytes!("fixtures/pixel.png"));
}

#[test]
fn pdf_embedded_images_extract_as_viewable_rasters() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scan.pdf");
    let mut pdf = pdf_oxide::api::Pdf::from_image_bytes(include_bytes!("fixtures/scan.png")).unwrap();
    pdf.save(&path).unwrap();

    let extracted = cpt_document::extract_images(&path).unwrap();
    assert_eq!(extracted.images.len(), 1, "{:?}", extracted.warnings);
    let image = &extracted.images[0];
    assert!(image.suggested_name.starts_with("page-001-image-001."), "{}", image.suggested_name);
    assert!(image.bytes.starts_with(b"\x89PNG") || image.bytes.starts_with(b"\xff\xd8"), "extraction yields a png or jpeg a viewer opens");
}

#[test]
fn pdf_ocr_replaces_scanned_page_and_drops_not_enabled_warnings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scan.pdf");
    let mut pdf = pdf_oxide::api::Pdf::from_image_bytes(include_bytes!("fixtures/pixel.png")).unwrap();
    pdf.save(&path).unwrap();

    let mut calls = 0usize;
    let mut callback = |image: &cpt_document::OcrImage| -> Result<Option<String>, String> {
        calls += 1;
        assert_eq!(image.format, "png");
        assert!(image.bytes.starts_with(b"\x89PNG"), "rendered pages are png");
        assert!(image.bytes.len() > 100, "a 200 dpi page render is a real image");
        Ok(Some("スキャン認識テキスト".into()))
    };
    let read = cpt_document::read_path_with_options(&path, Some(&mut callback)).unwrap();
    assert_eq!(calls, 1);
    assert!(read.markdown.contains("スキャン認識テキスト"), "{}", read.markdown);
    assert_eq!(read.document.ocr.len(), 1);
    assert_eq!(read.document.ocr[0].location, "page 1");
    assert!(!read.document.warnings.iter().any(|w| w.contains(cpt_document::OCR_NOT_REQUESTED)), "{:?}", read.document.warnings);
}

#[test]
fn pdf_ocr_none_keeps_warnings_and_marks_no_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scan.pdf");
    let mut pdf = pdf_oxide::api::Pdf::from_image_bytes(include_bytes!("fixtures/pixel.png")).unwrap();
    pdf.save(&path).unwrap();

    let mut callback = |_image: &cpt_document::OcrImage| -> Result<Option<String>, String> { Ok(None) };
    let read = cpt_document::read_path_with_options(&path, Some(&mut callback)).unwrap();
    assert!(read.document.ocr.is_empty());
    assert!(read.document.warnings.iter().any(|w| w.contains("OCR yielded no text")), "{:?}", read.document.warnings);
}

#[test]
fn office_ocr_appends_image_text_section() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.pptx");
    pptx_with_image(&path);

    let mut callback = |image: &cpt_document::OcrImage| -> Result<Option<String>, String> {
        assert!(image.location.starts_with("ppt/media/"));
        Ok(Some("画像内の文字".into()))
    };
    let read = cpt_document::read_path_with_options(&path, Some(&mut callback)).unwrap();
    assert!(read.markdown.contains("## Image text (OCR)"), "{}", read.markdown);
    assert!(read.markdown.contains("画像内の文字"));
    assert_eq!(read.document.ocr.len(), 1);
    assert!(!read.document.warnings.iter().any(|w| w.contains(cpt_document::OCR_NOT_REQUESTED)), "{:?}", read.document.warnings);
}

#[test]
fn office_ocr_failure_is_a_warning_not_a_lost_document() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.pptx");
    pptx_with_image(&path);

    let mut callback = |_image: &cpt_document::OcrImage| -> Result<Option<String>, String> { Err("ocr engine exploded".into()) };
    let read = cpt_document::read_path_with_options(&path, Some(&mut callback)).unwrap();
    assert!(read.markdown.contains("図入り"), "the document itself is still read");
    assert!(read.document.warnings.iter().any(|w| w.contains("ocr engine exploded")), "{:?}", read.document.warnings);
}

#[test]
fn mismatched_image_bytes_are_not_extracted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.pptx");
    // An entry named .png whose bytes are not a png must not be written anywhere.
    let mut writer = office_oxide::pptx::write::PptxWriter::new();
    let slide = writer.add_slide();
    slide.add_image(b"not really a png".to_vec(), office_oxide::ir::ImageFormat::Png, 0, 0, 914400, 914400);
    writer.save(&path).unwrap();

    let extracted = cpt_document::extract_images(&path).unwrap();
    assert!(extracted.images.is_empty());
    assert!(extracted.warnings.iter().any(|w| w.contains("do not match")), "{:?}", extracted.warnings);
}
