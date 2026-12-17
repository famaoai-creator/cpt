//! `check_file` over PPTX bytes: each rule fires on a minimal broken deck and stays
//! quiet on a sound one. Decks are built here part by part, so each test names the one
//! defect it plants.

use cpt_document::fonts::{Fonts, Shared};
use cpt_document::{check_file, check_file_with, Finding};
use std::collections::BTreeMap;
use std::io::Write;

const P: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CT: &str = "application/vnd.openxmlformats-officedocument.presentationml";

fn rels(entries: &[(&str, &str, &str)]) -> String {
    let body: String = entries.iter().map(|(id, kind, target)| format!(r#"<Relationship Id="{id}" Type="{REL}/{kind}" Target="{target}"/>"#)).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{body}</Relationships>"#
    )
}

fn theme(minor_ea: &str, jpan: Option<&str>) -> String {
    let jpan = jpan.map(|f| format!(r#"<a:font script="Jpan" typeface="{f}"/>"#)).unwrap_or_default();
    format!(
        r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="t"><a:themeElements><a:fontScheme name="t"><a:majorFont><a:latin typeface="Arial"/><a:ea typeface="{minor_ea}"/><a:cs typeface=""/>{jpan}</a:majorFont><a:minorFont><a:latin typeface="Arial"/><a:ea typeface="{minor_ea}"/><a:cs typeface=""/>{jpan}</a:minorFont></a:fontScheme></a:themeElements></a:theme>"#
    )
}

/// A sound one-slide deck whose slide shape tree is `shapes`.
fn deck(shapes: &str) -> BTreeMap<String, String> {
    let mut parts = BTreeMap::new();
    let mut put = |name: &str, body: String| {
        parts.insert(name.to_string(), body);
    };
    put(
        "[Content_Types].xml",
        format!(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/presentation.xml" ContentType="{CT}.presentation.main+xml"/><Override PartName="/ppt/slides/slide1.xml" ContentType="{CT}.slide+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="{CT}.slideLayout+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="{CT}.slideMaster+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/></Types>"#
        ),
    );
    put("_rels/.rels", rels(&[("rId1", "officeDocument", "ppt/presentation.xml")]));
    put(
        "ppt/presentation.xml",
        format!(
            r#"<p:presentation {P}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/></p:presentation>"#
        ),
    );
    put(
        "ppt/_rels/presentation.xml.rels",
        rels(&[("rId1", "slideMaster", "slideMasters/slideMaster1.xml"), ("rId2", "slide", "slides/slide1.xml"), ("rId3", "theme", "theme/theme1.xml")]),
    );
    put(
        "ppt/slideMasters/slideMaster1.xml",
        format!(
            r#"<p:sldMaster {P}><p:cSld><p:spTree/></p:cSld><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#
        ),
    );
    put(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        rels(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"), ("rId2", "theme", "../theme/theme1.xml")]),
    );
    put("ppt/slideLayouts/slideLayout1.xml", format!(r#"<p:sldLayout {P}><p:cSld><p:spTree/></p:cSld></p:sldLayout>"#));
    put("ppt/slideLayouts/_rels/slideLayout1.xml.rels", rels(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]));
    put("ppt/theme/theme1.xml", theme("游ゴシック", None));
    put("ppt/slides/slide1.xml", format!(r#"<p:sld {P}><p:cSld><p:spTree>{shapes}</p:spTree></p:cSld></p:sld>"#));
    put("ppt/slides/_rels/slide1.xml.rels", rels(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")]));
    parts
}

fn zip(parts: &BTreeMap<String, String>) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let mut w = zip::ZipWriter::new(&mut out);
    for (name, body) in parts {
        w.start_file(name.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(body.as_bytes()).unwrap();
    }
    w.finish().unwrap();
    out.into_inner()
}

/// Checked with no fonts: every width is the model's, whatever this machine has.
fn check(parts: &BTreeMap<String, String>) -> Vec<Finding> {
    check_file_with("pptx", &zip(parts), &Shared::of(Fonts::none())).unwrap()
}

/// Checked with the fixture font folder (DejaVu Sans) as the machine's fonts.
fn check_with_fixture_fonts(parts: &BTreeMap<String, String>) -> Vec<Finding> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    check_file_with("pptx", &zip(parts), &Shared::of(Fonts::from_dirs(&[&dir]))).unwrap()
}

fn rules(findings: &[Finding]) -> Vec<(&str, &str)> {
    findings.iter().map(|f| (f.severity.as_str(), f.rule.as_str())).collect()
}

fn find<'a>(findings: &'a [Finding], rule: &str) -> &'a Finding {
    findings.iter().find(|f| f.rule == rule).unwrap_or_else(|| panic!("no {rule} in {findings:#?}"))
}

/// A text box (or a plain shape when `text_box` is false) at 1in, 1in.
fn shape(id: u32, w_in: f64, h_in: f64, text_box: bool, body_pr: &str, paragraphs: &str) -> String {
    let emu = |inches: f64| (inches * 914400.0) as i64;
    let tx = if text_box { r#" txBox="1""# } else { "" };
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Shape {id}"/><p:cNvSpPr{tx}/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="914400" y="914400"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody>{body_pr}<a:lstStyle/>{paragraphs}</p:txBody></p:sp>"#,
        emu(w_in),
        emu(h_in)
    )
}

fn para(text: &str, size_pt: u32) -> String {
    format!(r#"<a:p><a:r><a:rPr lang="ja-JP" sz="{}"/><a:t>{text}</a:t></a:r></a:p>"#, size_pt * 100)
}

#[test]
fn a_sound_deck_has_no_findings() {
    let findings = check(&deck(&shape(2, 6.0, 1.0, true, "<a:bodyPr/>", &para("短い見出し", 18))));
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn decks_cpt_renders_have_no_package_errors() {
    let (bytes, _) = cpt_document::render_markdown("# 報告書\n\nこれは本文です。\n\n## まとめ\n\n- 項目一\n", cpt_document::RenderTarget::Pptx, &[]).unwrap();
    let findings = check_file("pptx", &bytes).unwrap();
    assert!(findings.iter().all(|f| f.severity != "error"), "{findings:#?}");
    // Its theme names no East Asian font: Japanese text falls to each viewer's default.
    assert!(findings.iter().any(|f| f.rule == "ja-font-unset"), "{findings:#?}");
    // Placeholders and an autofit body are not judged, and say so.
    assert_eq!(find(&findings, "fit-unknown").severity, "info");
    assert!(!findings.iter().any(|f| f.rule == "text-overflow"));
}

#[test]
fn a_relationship_to_a_missing_part_is_an_error() {
    let mut parts = deck("");
    parts.insert("ppt/slides/_rels/slide1.xml.rels".into(), rels(&[("rId1", "slideLayout", "../slideLayouts/slideLayout9.xml")]));
    let findings = check(&parts);
    let f = find(&findings, "broken-rel");
    assert_eq!((f.severity.as_str(), f.part.as_deref()), ("error", Some("ppt/slides/_rels/slide1.xml.rels")));
    assert!(f.message.contains("ppt/slideLayouts/slideLayout9.xml"), "{}", f.message);
    assert_eq!(f.section.as_deref(), None);
}

#[test]
fn a_relationship_id_the_part_does_not_declare_is_an_error() {
    let pic = r#"<p:pic><p:nvPicPr><p:cNvPr id="4" name="Picture"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId9"/></p:blipFill><p:spPr/></p:pic>"#;
    let findings = check(&deck(pic));
    let f = find(&findings, "dangling-rid");
    assert_eq!((f.part.as_deref(), f.section.as_deref()), (Some("ppt/slides/slide1.xml"), Some("slide 1")));
    assert!(f.message.contains("rId9"));
}

#[test]
fn parts_without_a_content_type_are_errors() {
    let mut parts = deck("");
    let types = parts["[Content_Types].xml"].replace(&format!(r#"<Override PartName="/ppt/slides/slide1.xml" ContentType="{CT}.slide+xml"/>"#), "");
    parts.insert("[Content_Types].xml".into(), types);
    let findings = check(&parts);
    let f = find(&findings, "missing-content-type");
    assert_eq!(f.part.as_deref(), Some("ppt/slides/slide1.xml"), "a slide with only the xml default has the wrong type");

    parts.remove("[Content_Types].xml");
    let findings = check(&parts);
    assert_eq!(find(&findings, "missing-content-type").part.as_deref(), Some("[Content_Types].xml"));
}

#[test]
fn repeated_slide_ids_and_layout_ids_colliding_with_the_master_are_errors() {
    let mut parts = deck("");
    let p = parts["ppt/presentation.xml"].replace(r#"<p:sldId id="256" r:id="rId2"/>"#, r#"<p:sldId id="256" r:id="rId2"/><p:sldId id="256" r:id="rId2"/>"#);
    parts.insert("ppt/presentation.xml".into(), p);
    let findings = check(&parts);
    assert!(findings.iter().filter(|f| f.rule == "duplicate-slide-id").count() >= 2, "{findings:#?}");

    let mut parts = deck("");
    let m = parts["ppt/slideMasters/slideMaster1.xml"].replace("2147483649", "2147483648");
    parts.insert("ppt/slideMasters/slideMaster1.xml".into(), m);
    let findings = check(&parts);
    let f = find(&findings, "duplicate-slide-id");
    assert!(f.message.contains("repeats the id"), "{}", f.message);
}

#[test]
fn a_text_body_without_a_paragraph_is_an_error() {
    let empty =
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Empty"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/></p:txBody></p:sp>"#;
    let findings = check(&deck(empty));
    assert_eq!(rules(&findings), [("error", "empty-txbody")]);
}

#[test]
fn a_fractional_preset_adjust_is_an_error_and_an_integer_one_is_not() {
    let shape_with = |adj: &str| {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="R"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val {adj}"/></a:avLst></a:prstGeom></p:spPr></p:sp>"#
        )
    };
    assert_eq!(rules(&check(&deck(&shape_with("0.08")))), [("error", "non-integer-guide")]);
    assert!(check(&deck(&shape_with("8000"))).is_empty());
}

#[test]
fn line_spacing_written_as_a_percentage_is_suspect() {
    let p = |val: u32| format!(r#"<a:p><a:pPr><a:lnSpc><a:spcPct val="{val}"/></a:lnSpc></a:pPr><a:r><a:rPr sz="1800"/><a:t>Hello</a:t></a:r></a:p>"#);
    let findings = check(&deck(&shape(2, 6.0, 1.0, true, "<a:bodyPr/>", &p(1300))));
    assert_eq!(find(&findings, "line-spacing-suspect").severity, "warning");
    assert!(check(&deck(&shape(2, 6.0, 1.0, true, "<a:bodyPr/>", &p(130000)))).iter().all(|f| f.rule != "line-spacing-suspect"));
}

#[test]
fn unreferenced_parts_and_left_over_change_history_are_named() {
    let mut parts = deck("");
    parts.insert("ppt/media/unused.xml".into(), "<x/>".into());
    parts.insert("ppt/changesInfos/changesInfo1.xml".into(), "<x/>".into());
    let findings = check(&parts);
    let orphans: Vec<_> = findings.iter().filter(|f| f.rule == "orphan-part").map(|f| (f.severity.as_str(), f.part.as_deref().unwrap())).collect();
    assert_eq!(orphans, [("info", "ppt/changesInfos/changesInfo1.xml"), ("info", "ppt/media/unused.xml")]);
    assert_eq!(find(&findings, "changes-info-present").severity, "warning");
}

#[test]
fn a_part_that_does_not_parse_is_an_error() {
    let mut parts = deck("");
    parts.insert("ppt/slides/slide1.xml".into(), "<p:sld".into());
    assert_eq!(find(&check(&parts), "malformed-xml").part.as_deref(), Some("ppt/slides/slide1.xml"));
}

#[test]
fn packages_past_the_bounds_are_refused_not_checked() {
    let mut out = std::io::Cursor::new(Vec::new());
    let mut w = zip::ZipWriter::new(&mut out);
    for i in 0..4_001 {
        w.start_file(format!("p{i}.xml"), zip::write::SimpleFileOptions::default()).unwrap();
    }
    w.finish().unwrap();
    assert!(check_file("pptx", out.get_ref()).unwrap_err().contains("more than 4000 parts"));

    // A part that expands past 64 MiB: the read stops one byte past the bound.
    let mut out = std::io::Cursor::new(Vec::new());
    let mut w = zip::ZipWriter::new(&mut out);
    w.start_file("big.xml", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
    let chunk = vec![b' '; 1 << 20];
    for _ in 0..65 {
        w.write_all(&chunk).unwrap();
    }
    w.finish().unwrap();
    assert!(check_file("pptx", out.get_ref()).unwrap_err().contains("exceeds 64 MiB"));
}

#[test]
fn other_formats_have_no_byte_checks_yet() {
    assert!(check_file("docx", b"not even a zip").unwrap().is_empty());
}

#[test]
fn japanese_text_needs_an_east_asian_font_from_the_run_the_theme_or_its_japanese_script() {
    let text = shape(2, 6.0, 1.0, true, "<a:bodyPr/>", &para("日本語", 18));
    let with_theme = |ea: &str, jpan: Option<&str>| {
        let mut parts = deck(&text);
        parts.insert("ppt/theme/theme1.xml".into(), theme(ea, jpan));
        check(&parts)
    };
    let f = with_theme("", None);
    assert_eq!(rules(&f), [("warning", "ja-font-unset")]);
    assert!(f[0].message.contains("Shape 2"), "{}", f[0].message);
    assert!(with_theme("", Some("游ゴシック")).is_empty(), "a Japanese run uses the theme's Jpan font");
    assert!(with_theme("Meiryo", None).is_empty());

    let english = shape(2, 6.0, 1.0, true, "<a:bodyPr/>", r#"<a:p><a:r><a:rPr lang="en-US" sz="1800"/><a:t>日本語</a:t></a:r></a:p>"#);
    let mut parts = deck(&english);
    parts.insert("ppt/theme/theme1.xml".into(), theme("", Some("游ゴシック")));
    assert!(find(&check(&parts), "ja-font-unset").message.contains("not Japanese"));

    let named = shape(
        2,
        6.0,
        1.0,
        true,
        "<a:bodyPr/>",
        r#"<a:p><a:r><a:rPr lang="ja-JP" sz="1800"><a:ea typeface="BIZ UDPゴシック"/></a:rPr><a:t>日本語</a:t></a:r></a:p>"#,
    );
    let mut parts = deck(&named);
    parts.insert("ppt/theme/theme1.xml".into(), theme("", None));
    assert!(check(&parts).is_empty());
}

#[test]
fn text_taller_than_its_box_overflows_and_short_text_does_not() {
    // 2in wide, 0.5in high: 1.8in (7 full-width characters at 18pt) by 0.4in of text area.
    let long = check(&deck(&shape(2, 2.0, 0.5, true, "<a:bodyPr/>", &para("あいうえおかきくけこさしすせ", 18))));
    let f = find(&long, "text-overflow");
    assert_eq!((f.severity.as_str(), f.section.as_deref()), ("warning", Some("slide 1")));
    assert!(f.message.contains("2 line(s)"), "{}", f.message);
    assert!(check(&deck(&shape(2, 2.0, 0.5, true, "<a:bodyPr/>", &para("短い", 18)))).is_empty());
    // A box that grows to its text cannot overflow.
    let grows = check(&deck(&shape(2, 2.0, 0.5, true, "<a:bodyPr><a:spAutoFit/></a:bodyPr>", &para("あいうえおかきくけこさしすせ", 18))));
    assert!(grows.iter().all(|f| f.rule != "text-overflow"), "{grows:#?}");
}

#[test]
fn a_label_that_wraps_in_its_shape_is_an_unexpected_wrap() {
    let centred = r#"<a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="ja-JP" sz="1800"/><a:t>あいうえおかきくけこ</a:t></a:r></a:p>"#;
    let label = check(&deck(&shape(2, 2.0, 2.0, false, "<a:bodyPr/>", centred)));
    assert_eq!(rules(&label), [("warning", "unexpected-wrap")]);
    assert!(label[0].message.contains("estimated: no font named") || label[0].message.contains("estimated:"), "{}", label[0].message);
    // Left-aligned text with room below may wrap, in a text box or a plain shape.
    for text_box in [true, false] {
        let body = check(&deck(&shape(2, 2.0, 2.0, text_box, "<a:bodyPr/>", &para("あいうえおかきくけこ", 18))));
        assert!(body.is_empty(), "{body:#?}");
    }
    // A box sized to exactly its one line still may not wrap.
    let tight = check(&deck(&shape(2, 2.0, 0.42, false, "<a:bodyPr/>", &para("あいうえおかきくけこ", 18))));
    assert!(tight.iter().any(|f| f.rule == "unexpected-wrap"), "{tight:#?}");
}

#[test]
fn shapes_whose_size_is_inherited_are_fit_unknown_never_a_pass() {
    let placeholder = r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="91440"/></a:xfrm></p:spPr><p:txBody><a:bodyPr/><a:p><a:r><a:t>Far too long a title for a tiny box</a:t></a:r></a:p></p:txBody></p:sp>"#;
    let no_size = shape(3, 0.5, 0.1, true, "<a:bodyPr/>", "<a:p><a:r><a:t>no size written here</a:t></a:r></a:p>");
    let autofit = shape(4, 0.5, 0.1, true, "<a:bodyPr><a:normAutofit/></a:bodyPr>", &para("あいうえおかきくけこ", 18));
    let findings = check(&deck(&format!("{placeholder}{no_size}{autofit}")));
    assert_eq!(rules(&findings), [("info", "fit-unknown")]);
    let message = &findings[0].message;
    assert!(message.starts_with("3 text shape(s)"), "{message}");
    for why in ["font size inherited", "autofit"] {
        assert!(message.contains(why), "{message}");
    }
}

#[test]
fn a_placeholder_takes_its_box_and_size_from_the_layout_and_master() {
    // The slide's title writes neither size nor box: the layout's title has the box, the
    // master's title style the size (40pt). Ten full-width characters need 5.6in.
    let mut parts = deck(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="ja-JP"/><a:t>あいうえおかきくけこ</a:t></a:r></a:p></p:txBody></p:sp>"#,
    );
    let layout = |w_in: f64| {
        format!(
            r#"<p:sldLayout {P}><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{}" cy="685800"/></a:xfrm></p:spPr><p:txBody><a:bodyPr anchor="b"/><a:lstStyle/><a:p/></p:txBody></p:sp></p:spTree></p:cSld></p:sldLayout>"#,
            (w_in * 914400.0) as i64
        )
    };
    parts.insert(
        "ppt/slideMasters/slideMaster1.xml".into(),
        format!(
            r#"<p:sldMaster {P}><p:cSld><p:spTree/></p:cSld><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle><a:lvl1pPr><a:defRPr sz="4000"/></a:lvl1pPr></p:titleStyle></p:txStyles></p:sldMaster>"#
        ),
    );
    parts.insert("ppt/slideLayouts/slideLayout1.xml".into(), layout(4.0));
    let narrow = check(&parts);
    assert!(narrow.iter().any(|f| f.rule == "text-overflow"), "{narrow:#?}");
    parts.insert("ppt/slideLayouts/slideLayout1.xml".into(), layout(8.0));
    let wide = check(&parts);
    assert!(wide.iter().all(|f| !matches!(f.rule.as_str(), "text-overflow" | "unexpected-wrap" | "fit-unknown")), "{wide:#?}");
}

#[test]
fn fonts_found_here_are_measured_and_a_character_left_alone_is_named() {
    // DejaVu Sans at 20pt: "aaaa aaaa aaaa" is 7.99em and " b" takes it to 8.94em;
    // the text area is 8.5em (2.36in), so "b" falls alone to the second line.
    let text = r#"<a:p><a:r><a:rPr lang="en-US" sz="2000"><a:latin typeface="DejaVu Sans"/></a:rPr><a:t>aaaa aaaa aaaa b</a:t></a:r></a:p>"#;
    let other = r#"<a:p><a:r><a:rPr lang="en-US" sz="1200"><a:latin typeface="No Such Font"/></a:rPr><a:t>x</a:t></a:r></a:p>"#;
    let parts = deck(&format!("{}{}", shape(2, 8.5 * 20.0 / 72.0 + 0.2, 2.0, true, "<a:bodyPr/>", text), shape(3, 3.0, 1.0, true, "<a:bodyPr/>", other)));
    let measured = check_with_fixture_fonts(&parts);
    let f = find(&measured, "orphan-wrap");
    assert_eq!(f.severity, "warning");
    assert!(f.message.contains("\"b\" alone") && f.message.contains("measured with DejaVu Sans"), "{}", f.message);
    // A font a run names that the folder lacks is said; one it has is not.
    let missing = &find(&measured, "font-missing").message;
    assert!(missing.contains("\"No Such Font\"") && !missing.contains("DejaVu"), "{missing}");
    // Without the font the widths are estimated, and no orphan is claimed from an estimate.
    assert!(check(&parts).iter().all(|f| f.rule != "orphan-wrap"));
}

#[test]
fn a_written_break_before_a_closing_mark_is_named() {
    let p = r#"<a:p><a:r><a:rPr sz="1800"/><a:t>説明です</a:t></a:r><a:br/><a:r><a:rPr sz="1800"/><a:t>。次へ</a:t></a:r></a:p>"#;
    let findings = check(&deck(&shape(2, 6.0, 2.0, true, "<a:bodyPr/>", p)));
    let f = find(&findings, "kinsoku-explicit");
    assert_eq!(f.severity, "info");
    assert!(f.message.contains("line 2 starts with \"。\""), "{}", f.message);
    assert_eq!(findings.len(), 1, "{findings:#?}");
}

#[test]
fn the_check_report_carries_the_part_of_a_structural_finding() {
    let mut parts = deck("");
    parts.insert("ppt/slides/_rels/slide1.xml.rels".into(), rels(&[("rId1", "slideLayout", "../slideLayouts/missing.xml")]));
    let dir = tempfile::tempdir().unwrap();
    let bytes = zip(&parts);
    let path = dir.path().join("deck.pptx");
    std::fs::write(&path, &bytes).unwrap();
    let read = cpt_document::read_path(&path).unwrap();
    let report = cpt_document::summary::check_with_bytes(&read, &bytes).unwrap();
    assert_eq!(report["ok"], false);
    let f = report["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "broken-rel").unwrap();
    assert_eq!(f["part"], "ppt/slides/_rels/slide1.xml.rels");
    assert_eq!(f["severity"], "error");
}
