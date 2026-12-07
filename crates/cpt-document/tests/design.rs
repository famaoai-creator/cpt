use cpt_document::{parse_design, read_path, render_design, RenderTarget};

const DESIGN: &str = r#"{
  "schema": "cpt.document-design/1",
  "title": "販売計画",
  "author": "cpt",
  "sections": [
    {
      "kind": "slide",
      "title": "概要",
      "paragraphs": ["年間の販売計画を示す。"],
      "bullets": ["目標の共有", "四半期の進捗"],
      "notes": "最初に挨拶をする"
    },
    {
      "kind": "slide",
      "title": "数値",
      "table": [["指標", "値"], ["売上", "120"]]
    }
  ]
}"#;

#[test]
fn design_renders_pptx_with_notes_and_tables() {
    let design = parse_design(DESIGN).unwrap();
    assert_eq!(design.sections.len(), 2);
    let (bytes, _) = render_design(&design, RenderTarget::Pptx, &[]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.pptx");
    std::fs::write(&path, &bytes).unwrap();
    let read = read_path(&path).unwrap();
    assert_eq!(read.document.format, "pptx");
    assert_eq!(read.document.sections.len(), 2);
    assert!(read.markdown.contains("概要"), "{}", read.markdown);
    assert!(read.markdown.contains("目標の共有"), "{}", read.markdown);
    assert!(read.markdown.contains("発表者メモ") || read.markdown.contains("最初に挨拶をする"), "speaker notes round-trip: {}", read.markdown);
    assert!(read.markdown.contains("売上"), "{}", read.markdown);
}

#[test]
fn design_renders_docx() {
    let design = parse_design(DESIGN).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (bytes, _) = render_design(&design, RenderTarget::Docx, &[]).unwrap();
    let path = dir.path().join("out.docx");
    std::fs::write(&path, &bytes).unwrap();
    let read = read_path(&path).unwrap();
    assert!(read.markdown.contains("概要") || read.markdown.contains("目標の共有"), "docx: {}", read.markdown);
}

#[test]
fn design_renders_pdf_structure_with_latin_text() {
    // Without an embedded Unicode font the bundled fallback cannot cover CJK —
    // that is the documented `--font` gap. Structure is verified with latin text.
    let latin = r#"{"title": "Plan", "sections": [{"kind": "slide", "title": "Overview", "bullets": ["alpha", "beta"]}]}"#;
    let design = parse_design(latin).unwrap();
    let (bytes, _) = render_design(&design, RenderTarget::Pdf, &[]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.pdf");
    std::fs::write(&path, &bytes).unwrap();
    let read = read_path(&path).unwrap();
    assert_eq!(read.document.format, "pdf");
    assert!(read.markdown.contains("Overview"), "pdf: {}", read.markdown);
    assert!(read.markdown.contains("alpha"), "pdf: {}", read.markdown);
}

#[test]
fn kyberion_shape_slides_and_body_are_accepted() {
    let kyberion = r#"{
      "title": "Kyberion deck",
      "slides": [
        { "title": "First", "body": ["line one", "line two"] },
        { "title": "Second", "bullets": ["a", "b"] }
      ]
    }"#;
    let design = parse_design(kyberion).unwrap();
    assert_eq!(design.sections.len(), 2);
    assert_eq!(design.sections[0].kind.as_deref(), Some("slide"));
    assert_eq!(design.sections[0].paragraphs, vec!["line one".to_string(), "line two".to_string()]);
    let (bytes, _) = render_design(&design, RenderTarget::Pptx, &[]).unwrap();
    assert!(bytes.len() > 1000);
}

#[test]
fn empty_design_is_an_error() {
    assert!(parse_design(r#"{"sections": []}"#).is_err());
    assert!(parse_design("not json").is_err());
}

#[test]
fn check_flags_empty_and_dense_slides() {
    let dense_body = "x".repeat(1300);
    let json = format!(
        r#"{{"title":"t","sections":[{{"kind":"slide","title":"full","paragraphs":["{dense_body}"]}},{{"kind":"slide","title":"empty"}},{{"kind":"slide","paragraphs":["body"]}}]}}"#
    );
    let design = parse_design(&json).unwrap();
    let (bytes, _) = render_design(&design, RenderTarget::Pptx, &[]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.pptx");
    std::fs::write(&path, &bytes).unwrap();
    let read = read_path(&path).unwrap();
    let findings = cpt_document::check_read(&read);
    let rules: Vec<&str> = findings.iter().map(|f| f.rule.as_str()).collect();
    assert!(rules.contains(&"dense-slide"), "{rules:?}");
    assert!(rules.contains(&"empty-slide"), "{rules:?}");
    assert!(rules.contains(&"untitled-slide"), "{rules:?}");
    // A clean deck produces no warnings.
    let clean = parse_design(r#"{"title":"t","sections":[{"kind":"slide","title":"fine","bullets":["a"]}]}"#).unwrap();
    let (bytes, _) = render_design(&clean, RenderTarget::Pptx, &[]).unwrap();
    let path = dir.path().join("clean.pptx");
    std::fs::write(&path, &bytes).unwrap();
    let read = read_path(&path).unwrap();
    let findings = cpt_document::check_read(&read);
    assert!(!findings.iter().any(|f| f.severity == "warning"), "{findings:?}");
}
