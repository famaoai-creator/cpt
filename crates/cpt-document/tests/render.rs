use cpt_document::{read_path, render_markdown, RenderTarget};

const SAMPLE: &str = "# 報告書\n\nこれは本文です。\n\n## まとめ\n\n- 項目一\n- 項目二\n\n| name | value |\n| --- | --- |\n| alpha | 1 |\n";

fn roundtrip(target: RenderTarget, ext: &str) -> cpt_document::ReadOutput {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("out.{ext}"));
    let (bytes, report) = render_markdown(SAMPLE, target, &[]).unwrap();
    assert_eq!(report.format, target);
    std::fs::write(&path, &bytes).unwrap();
    read_path(&path).unwrap()
}

#[test]
fn docx_render_roundtrips_through_read() {
    let read = roundtrip(RenderTarget::Docx, "docx");
    assert_eq!(read.document.format, "docx");
    assert!(read.markdown.contains("報告書"), "{}", read.markdown);
    assert!(read.markdown.contains("これは本文です。"), "{}", read.markdown);
    assert!(read.markdown.contains("項目一"), "{}", read.markdown);
}

#[test]
fn pptx_render_roundtrips_through_read() {
    let read = roundtrip(RenderTarget::Pptx, "pptx");
    assert_eq!(read.document.format, "pptx");
    assert!(!read.document.sections.is_empty());
    assert!(read.markdown.contains("項目一"), "{}", read.markdown);
}

#[test]
fn xlsx_render_roundtrips_through_read() {
    let read = roundtrip(RenderTarget::Xlsx, "xlsx");
    assert_eq!(read.document.format, "xlsx");
    assert!(read.markdown.contains("alpha"), "{}", read.markdown);
}

#[test]
fn pdf_render_roundtrips_through_read() {
    let read = roundtrip(RenderTarget::Pdf, "pdf");
    assert_eq!(read.document.format, "pdf");
    assert!(read.markdown.contains("alpha"), "{}", read.markdown);
    assert_eq!(read.document.sections.len(), 1);
}

#[test]
fn pdf_render_without_fonts_notes_cjk_coverage() {
    let (_, report) = render_markdown("# hi", RenderTarget::Pdf, &[]).unwrap();
    assert!(report.notes.iter().any(|n| n.contains("--font")));
}

#[test]
fn unknown_target_is_an_error() {
    assert!(RenderTarget::parse("ppt").is_err());
}
