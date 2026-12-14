use cpt_document::ops;
use cpt_document::read_path;

fn text_pdf_bytes(text: &str) -> Vec<u8> {
    let mut pdf = pdf_oxide::api::Pdf::from_text(text).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one.pdf");
    pdf.save(&path).unwrap();
    std::fs::read(&path).unwrap()
}

fn write_tmp(bytes: &[u8], ext: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("doc.{ext}"));
    std::fs::write(&path, bytes).unwrap();
    (dir, path)
}

fn merged_three_pages() -> Vec<u8> {
    let one = text_pdf_bytes("Alpha page");
    let two = text_pdf_bytes("Beta page");
    let three = text_pdf_bytes("Gamma page");
    ops::pdf_merge(&[&one, &two, &three]).unwrap().0
}

#[test]
fn pdf_merge_then_extract_and_reorder_roundtrip() {
    let merged = merged_three_pages();
    assert_eq!(ops::pdf_page_count(&merged).unwrap(), 3);

    let (extracted, _) = ops::pdf_select(&merged, &[1], "extract").unwrap();
    assert_eq!(ops::pdf_page_count(&extracted).unwrap(), 1);
    let (_d, path) = write_tmp(&extracted, "pdf");
    let read = read_path(&path).unwrap();
    assert!(read.markdown.contains("Beta page"), "{}", read.markdown);
    assert!(!read.markdown.contains("Alpha page"));

    // reorder 3,1,2: the new first page is the old third.
    let (reordered, report) = ops::pdf_select(&merged, &[2, 0, 1], "reorder").unwrap();
    assert!(report.changed["page_count"].as_u64() == Some(3));
    let (_d, path) = write_tmp(&reordered, "pdf");
    let read = read_path(&path).unwrap();
    let gamma = read.markdown.find("Gamma page").unwrap();
    let alpha = read.markdown.find("Alpha page").unwrap();
    let beta = read.markdown.find("Beta page").unwrap();
    assert!(gamma < alpha && alpha < beta, "order is gamma, alpha, beta: {}", read.markdown);
}

#[test]
fn pdf_delete_keeps_the_complement() {
    let merged = merged_three_pages();
    let (deleted, _) = ops::pdf_delete(&merged, &[1]).unwrap();
    assert_eq!(ops::pdf_page_count(&deleted).unwrap(), 2);
    let (_d, path) = write_tmp(&deleted, "pdf");
    let read = read_path(&path).unwrap();
    assert!(!read.markdown.contains("Beta page"));
    assert!(read.markdown.contains("Alpha page"));
    assert!(read.markdown.contains("Gamma page"));

    let err = ops::pdf_delete(&merged, &[0, 1, 2]).unwrap_err();
    assert!(err.contains("empty"), "{err}");
}

#[test]
fn pdf_rotate_and_metadata_change_the_document() {
    let one = text_pdf_bytes("rotating text");
    let (rotated, _) = ops::pdf_rotate(&one, 90, None).unwrap();
    assert_ne!(rotated, one, "rotation rewrites the document");
    let err = ops::pdf_rotate(&one, 45, None).unwrap_err();
    assert!(err.contains("90"), "{err}");

    let (meta, report) = ops::pdf_metadata(&one, &[("title".into(), "新しい題名".into()), ("author".into(), "著者".into())]).unwrap();
    assert!(report.changed["fields"].as_array().unwrap().len() == 2);
    let (_d, path) = write_tmp(&meta, "pdf");
    let read = read_path(&path).unwrap();
    assert_eq!(read.document.title.as_deref(), Some("新しい題名"));

    let err = ops::pdf_metadata(&one, &[("bogus".into(), "x".into())]).unwrap_err();
    assert!(err.contains("unknown metadata field"), "{err}");
}

#[test]
fn page_spec_parses_ranges_and_validates_bounds() {
    assert_eq!(ops::parse_page_spec("1-3,5", 10).unwrap(), vec![0, 1, 2, 4]);
    assert_eq!(ops::parse_page_spec("2,2,3", 5).unwrap(), vec![1, 2], "duplicates collapse");
    assert!(ops::parse_page_spec("0", 5).is_err());
    assert!(ops::parse_page_spec("6", 5).unwrap_err().contains("does not exist"));
    assert!(ops::parse_page_spec("3-1", 5).is_err());
    assert!(ops::parse_page_spec("abc", 5).is_err());
    assert!(ops::parse_page_spec("", 5).is_err());
}

#[test]
fn password_protected_pdf_is_an_actionable_error_for_operations() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain.pdf");
    let encrypted = dir.path().join("encrypted.pdf");
    let mut pdf = pdf_oxide::api::Pdf::from_text("secret").unwrap();
    pdf.save(&plain).unwrap();
    let mut pdf = pdf_oxide::api::Pdf::open(&plain).unwrap();
    pdf.save_encrypted(&encrypted, "secret", "owner").unwrap();
    let bytes = std::fs::read(&encrypted).unwrap();
    let err = ops::pdf_rotate(&bytes, 90, None).unwrap_err();
    assert!(err.contains("password-protected"), "{err}");
}

#[test]
fn pptx_replace_text_roundtrips_through_the_reader() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.pptx");
    let mut writer = office_oxide::pptx::write::PptxWriter::new();
    let slide = writer.add_slide();
    slide.set_title("2025年 売上計画");
    slide.add_text("前年比 110%");
    writer.save(&path).unwrap();
    let input = std::fs::read(&path).unwrap();

    let (out, report) = ops::office_replace_text(&input, "pptx", &[("2025年".into(), "2026年".into()), ("110%".into(), "125%".into())]).unwrap();
    assert_eq!(report.changed["replacements"].as_u64(), Some(2));
    std::fs::write(&path, &out).unwrap();
    let read = read_path(&path).unwrap();
    assert!(read.markdown.contains("2026年 売上計画"), "{}", read.markdown);
    assert!(read.markdown.contains("前年比 125%"));
    assert!(!read.markdown.contains("2025年"));

    let err = ops::office_replace_text(&input, "pptx", &[("存在しない".into(), "x".into())]).unwrap_err();
    assert!(err.contains("did not occur"), "{err}");
    let err = ops::office_replace_text(&input, "pptx", &[("".into(), "x".into())]).unwrap_err();
    assert!(err.contains("empty"), "{err}");
}

#[test]
fn docx_replace_text_roundtrips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("doc.docx");
    office_oxide::create::create_from_markdown("# 契約書\n\n甲は乙に対し 100万円 を支払う。\n", office_oxide::DocumentFormat::Docx, &path).unwrap();
    let input = std::fs::read(&path).unwrap();
    let (out, _) = ops::office_replace_text(&input, "docx", &[("100万円".into(), "150万円".into())]).unwrap();
    std::fs::write(&path, &out).unwrap();
    let read = read_path(&path).unwrap();
    assert!(read.markdown.contains("150万円"), "{}", read.markdown);
}

#[test]
fn xlsx_set_cell_roundtrips_with_typed_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    let mut wb = office_oxide::xlsx::write::XlsxWriter::new();
    {
        let mut sheet = wb.add_sheet("集計");
        sheet.set_cell(0, 0, office_oxide::xlsx::write::CellData::String("項目".into()));
        sheet.set_cell(0, 1, office_oxide::xlsx::write::CellData::String("値".into()));
    }
    wb.save(&path).unwrap();
    let input = std::fs::read(&path).unwrap();

    let sets = vec![ops::CellSet { sheet: 1, cell: "A2".into(), value: "売上".into() }, ops::CellSet { sheet: 1, cell: "B2".into(), value: "42.5".into() }];
    let (out, report) = ops::xlsx_set_cells(&input, &sets).unwrap();
    assert_eq!(report.changed["cells"].as_u64(), Some(2));
    std::fs::write(&path, &out).unwrap();
    let read = read_path(&path).unwrap();
    assert!(read.markdown.contains("売上"), "{}", read.markdown);
    assert!(read.markdown.contains("42.5"), "a numeric value stays numeric: {}", read.markdown);

    let err = ops::xlsx_set_cells(&input, &[ops::CellSet { sheet: 0, cell: "A1".into(), value: "x".into() }]).unwrap_err();
    assert!(err.contains("1-based"), "{err}");
}

fn three_slide_deck() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.pptx");
    let mut writer = office_oxide::pptx::write::PptxWriter::new();
    let s1 = writer.add_slide();
    s1.set_title("第一 最初");
    s1.set_notes("秘密のメモ一");
    let s2 = writer.add_slide();
    s2.set_title("第二 中間");
    s2.set_notes("秘密のメモ二");
    let s3 = writer.add_slide();
    s3.set_title("第三 最後");
    writer.save(&path).unwrap();
    std::fs::read(&path).unwrap()
}

#[test]
fn pptx_remove_slides_drops_content_and_bytes() {
    let input = three_slide_deck();
    let (out, report) = ops::pptx_remove_slides(&input, &[2]).unwrap();
    assert_eq!(report.changed["slides"].as_u64(), Some(2));

    // The removed slide's bytes — its text and its notes — must not survive anywhere.
    // Zip parts are deflate-compressed, so inspect the parts themselves, not raw bytes.
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&out)).unwrap();
    let mut names = Vec::new();
    let mut all_text = String::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).unwrap();
        names.push(entry.name().unwrap().to_string());
        if entry.name().unwrap().ends_with(".xml") {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut entry, &mut text).unwrap();
            all_text.push_str(&text);
        }
    }
    assert!(names.iter().all(|n| !n.contains("slide2.xml")), "the second slide's parts are gone: {names:?}");
    assert!(!all_text.contains("第二 中間"), "slide text is gone");
    assert!(!all_text.contains("秘密のメモ二"), "speaker notes bytes are gone");
    assert!(all_text.contains("秘密のメモ一"), "remaining slides keep their notes");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("filtered.pptx");
    std::fs::write(&path, &out).unwrap();
    let read = read_path(&path).unwrap();
    assert_eq!(read.document.sections.len(), 2, "{:?}", read.document.sections);
    assert!(read.markdown.contains("第一 最初"), "{}", read.markdown);
    assert!(read.markdown.contains("第三 最後"));
    assert!(!read.markdown.contains("第二 中間"));
}

#[test]
fn pptx_remove_slides_validates_range_and_nonempty() {
    let input = three_slide_deck();
    assert!(ops::pptx_remove_slides(&input, &[4]).unwrap_err().contains("does not exist"));
    assert!(ops::pptx_remove_slides(&input, &[0]).is_err());
    assert!(ops::pptx_remove_slides(&input, &[1, 2, 3]).unwrap_err().contains("empty"));
    assert!(ops::pptx_remove_slides(&input, &[]).is_err());
}

#[test]
fn pdf_stamp_png_places_an_image_on_pages() {
    let one = text_pdf_bytes("stamped page");
    let png = include_bytes!("fixtures/pixel.png");
    let err = ops::pdf_stamp_png(&one, b"not a png", 36.0, 36.0, 100.0, 100.0, None).unwrap_err();
    assert!(err.contains("PNG"), "{err}");

    let (out, report) = ops::pdf_stamp_png(&one, png, 36.0, 36.0, 100.0, 100.0, None).unwrap();
    assert!(report.changed["pages"].as_array().unwrap().contains(&serde_json::json!(1)));
    assert!(out.starts_with(&one), "the stamp is an incremental update: original bytes stay intact");
    assert!(out.len() > one.len());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stamped.pdf");
    std::fs::write(&path, &out).unwrap();
    let read = read_path(&path).unwrap();
    assert_eq!(read.document.images.len(), 1, "the stamp is an embedded image now");
    assert!(read.markdown.contains("stamped page"), "the text itself is untouched");
}

#[test]
fn pdf_stamp_png_is_registered_and_renders_with_alpha() {
    let input = text_pdf_bytes("stamped page");
    let png = include_bytes!("fixtures/pixel.png");
    let (out, _) = ops::pdf_stamp_png(&input, png, 36.0, 36.0, 100.0, 100.0, None).unwrap();

    let object_doc = lopdf::Document::load_mem(&out).unwrap();
    let page_id = *object_doc.get_pages().get(&1).unwrap();
    let page = object_doc.get_dictionary(page_id).unwrap();
    let resources = page.get(b"Resources").unwrap().as_dict().unwrap();
    let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
    let (name, image_ref) =
        xobjects.iter().find_map(|(name, obj)| obj.as_reference().ok().map(|r| (name.clone(), r))).expect("the stamp XObject is registered");
    assert!(String::from_utf8_lossy(&name).starts_with("CptIm"));
    let image_stream = object_doc.get_object(image_ref).unwrap().as_stream().unwrap();
    assert_eq!(image_stream.dict.get(b"Subtype").unwrap().as_name().unwrap(), b"Image");
    assert!(image_stream.dict.get(b"SMask").is_ok(), "the rgba fixture keeps an alpha soft mask");

    let doc = pdf_oxide::PdfDocument::from_bytes(out).unwrap();
    let options = pdf_oxide::rendering::RenderOptions::with_dpi(72).as_raw();
    let rendered = pdf_oxide::rendering::render_page(&doc, 0, &options).unwrap();
    assert_eq!(rendered.data.len(), (rendered.width * rendered.height * 4) as usize);
    let pixel = |x: u32, y: u32| {
        let i = ((y * rendered.width + x) * 4) as usize;
        (rendered.data[i], rendered.data[i + 1], rendered.data[i + 2], rendered.data[i + 3])
    };
    // The fixture is one semi-transparent red pixel. At the stamp centre it must
    // composite to pink over the white page; without the SMask it would be opaque red.
    let centre_y = rendered.height - 86;
    let (r, g, b, a) = pixel(86, centre_y);
    assert_eq!(a, 255, "the page background is opaque: {:?}", (r, g, b, a));
    assert!(r > 240, "red channel: {:?}", (r, g, b, a));
    assert!((80..=190).contains(&g) && (80..=190).contains(&b), "alpha-composited green/blue channels: {:?}", (r, g, b, a));
    let outside = pixel(20, 20);
    assert!(outside.0 > 240 && outside.1 > 240 && outside.2 > 240, "outside the stamp remains white: {outside:?}");
}

fn inherited_resources_pdf() -> Vec<u8> {
    use lopdf::{dictionary, Document, Object, Stream};

    let mut doc = Document::with_version("1.7");
    let resources_id = doc.add_object(dictionary! {
        "ProcSet" => vec![Object::Name(b"PDF".to_vec()), Object::Name(b"ImageB".to_vec())],
    });
    let mut page_ids = Vec::new();
    for _ in 0..2 {
        let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
        // Keep the contents in an indirect array so the test covers the
        // append-without-rewriting branch used for real multi-stream pages.
        let contents_id = doc.add_object(vec![Object::Reference(content_id)]);
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => Object::Null, // replaced below, once the Pages node exists
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => contents_id,
        });
        page_ids.push(page_id);
    }
    let pages_id = doc.add_object(dictionary! {
        "Type" => "Pages",
        "Kids" => page_ids.iter().copied().map(Object::Reference).collect::<Vec<_>>(),
        "Count" => page_ids.len() as i64,
        "Resources" => resources_id,
    });
    for page_id in &page_ids {
        doc.get_object_mut(*page_id).unwrap().as_dict_mut().unwrap().set("Parent", pages_id);
    }
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn pdf_stamp_png_copies_inherited_resources_instead_of_mutating_shared_ones() {
    let input = inherited_resources_pdf();
    let source = lopdf::Document::load_mem(&input).unwrap();
    assert_eq!(source.get_pages().len(), 2, "the synthetic page tree is readable");

    let png = include_bytes!("fixtures/pixel.png");
    let (out, _) = ops::pdf_stamp_png(&input, png, 36.0, 36.0, 100.0, 100.0, Some(&[0])).unwrap();
    let stamped = lopdf::Document::load_mem(&out).unwrap();
    let page1 = *stamped.get_pages().get(&1).unwrap();
    let page2 = *stamped.get_pages().get(&2).unwrap();
    let page1 = stamped.get_dictionary(page1).unwrap();
    let page2 = stamped.get_dictionary(page2).unwrap();

    let resources1 = page1.get(b"Resources").unwrap().as_dict().unwrap();
    assert!(resources1.get(b"ProcSet").is_ok(), "inherited entries are copied to the stamped page");
    assert!(resources1.get(b"XObject").is_ok(), "the stamp is on the stamped page");
    assert!(page2.get(b"Resources").is_err(), "the unstamped page still inherits the unchanged parent resources");

    let pages_id = page1.get(b"Parent").unwrap().as_reference().unwrap();
    let parent = stamped.get_dictionary(pages_id).unwrap();
    let parent_resources_ref = parent.get(b"Resources").unwrap().as_reference().unwrap();
    let parent_resources = stamped.get_object(parent_resources_ref).unwrap().as_dict().unwrap();
    assert!(parent_resources.get(b"XObject").is_err(), "the shared/inherited resource object was not mutated");
}

fn rgba_pattern_png() -> Vec<u8> {
    let mut image = image::RgbaImage::new(3, 2);
    // Top row: opaque red, half-alpha green, fully transparent blue.
    image.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    image.put_pixel(1, 0, image::Rgba([0, 255, 0, 128]));
    image.put_pixel(2, 0, image::Rgba([0, 0, 255, 0]));
    // Bottom row: opaque white, half-alpha black, opaque yellow.
    image.put_pixel(0, 1, image::Rgba([255, 255, 255, 255]));
    image.put_pixel(1, 1, image::Rgba([0, 0, 0, 128]));
    image.put_pixel(2, 1, image::Rgba([255, 255, 0, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn pdf_stamp_png_decodes_multirow_predictor_data_when_rendered() {
    let input = text_pdf_bytes("predictor probe");
    let png = rgba_pattern_png();
    let (out, _) = ops::pdf_stamp_png(&input, &png, 100.0, 100.0, 3.0, 2.0, None).unwrap();

    let doc = pdf_oxide::PdfDocument::from_bytes(out).unwrap();
    let options = pdf_oxide::rendering::RenderOptions::with_dpi(72).as_raw();
    let rendered = pdf_oxide::rendering::render_page(&doc, 0, &options).unwrap();
    let mut red = false;
    let mut light_green = false;
    let mut gray = false;
    let mut yellow = false;
    for y in 685..700 {
        for x in 98..106 {
            let i = ((y * rendered.width + x) * 4) as usize;
            if i + 2 >= rendered.data.len() {
                continue;
            }
            let (r, g, b) = (rendered.data[i], rendered.data[i + 1], rendered.data[i + 2]);
            red |= r > 200 && g < 80 && b < 80;
            light_green |= (90..=180).contains(&r) && g > 220 && (90..=180).contains(&b);
            gray |= (90..=180).contains(&r) && (90..=180).contains(&g) && (90..=180).contains(&b) && (r as i16 - g as i16).abs() < 8;
            yellow |= r > 200 && g > 200 && b < 80;
        }
    }
    assert!(red, "opaque red pixel decoded");
    assert!(light_green, "half-alpha green composited over white");
    assert!(gray, "half-alpha black composited over white");
    assert!(yellow, "opaque yellow pixel decoded");
}

#[test]
fn pdf_stamp_png_appends_to_an_already_incremental_pdf() {
    let base = inherited_resources_pdf();
    let loaded = lopdf::Document::load_mem(&base).unwrap();
    let page_id = *loaded.get_pages().get(&1).unwrap();
    let mut first_update = lopdf::IncrementalDocument::create_from(base, loaded);
    first_update.opt_clone_object_to_new_document(page_id).unwrap();
    let mut twice_bytes = Vec::new();
    first_update.save_to(&mut twice_bytes).unwrap();
    let twice = lopdf::Document::load_mem(&twice_bytes).unwrap();
    assert!(twice_bytes.windows(5).any(|w| w == b"/Prev"), "the fixture itself has an xref chain");
    assert!(twice.revision_count() >= 2, "the fixture itself has two revisions");

    let (out, _) = ops::pdf_stamp_png(&twice_bytes, include_bytes!("fixtures/pixel.png"), 36.0, 36.0, 100.0, 100.0, None).unwrap();
    assert!(out.starts_with(&twice_bytes), "the second update preserves both earlier revisions");
    let roundtrip = lopdf::Document::load_mem(&out).unwrap();
    assert_eq!(roundtrip.get_pages().len(), 2);
}

#[test]
fn pdf_stamp_png_rejects_encrypted_input_before_writing() {
    let input = text_pdf_bytes("secret stamp target");
    let (encrypted, _) = cpt_document::ops::pdf_encrypt(&input, "openpw", "ownerpw").unwrap();
    let err = ops::pdf_stamp_png(&encrypted, include_bytes!("fixtures/pixel.png"), 36.0, 36.0, 100.0, 100.0, None).unwrap_err();
    assert!(err.contains("encrypted") || err.contains("decrypt"), "{err}");
}

#[test]
fn pdf_stamp_png_rejects_a_decompression_bomb_before_decoding() {
    let input = text_pdf_bytes("bomb target");
    let mut png = include_bytes!("fixtures/pixel.png").to_vec();
    // IHDR width/height start at byte 16. The checksum is intentionally not
    // updated: dimension validation must happen before the decoder sees it.
    png[16..20].copy_from_slice(&5000_u32.to_be_bytes());
    png[20..24].copy_from_slice(&5000_u32.to_be_bytes());
    let err = ops::pdf_stamp_png(&input, &png, 36.0, 36.0, 100.0, 100.0, None).unwrap_err();
    assert!(err.contains("too large"), "{err}");
}

#[test]
fn png_dimensions_reads_ihdr() {
    assert_eq!(ops::png_dimensions(include_bytes!("fixtures/scan.png")), Some((100, 60)));
    assert_eq!(ops::png_dimensions(b"nope"), None);
}

#[test]
fn pdf_encrypt_roundtrip_and_decrypt() {
    let input = text_pdf_bytes("secret page");
    let (encrypted, _) = cpt_document::ops::pdf_encrypt(&input, "openpw", "ownerpw").unwrap();
    // The encrypted bytes are not a plaintext-readable PDF for the reader contract.
    assert_ne!(encrypted, input);
    // Encrypting with no passwords refuses.
    assert!(cpt_document::ops::pdf_encrypt(&input, "", "").is_err());
}

#[test]
fn pdf_decrypt_of_plain_pdf_is_a_clean_copy() {
    let input = text_pdf_bytes("plain page");
    let (out, _) = cpt_document::ops::pdf_decrypt(&input).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain.pdf");
    std::fs::write(&path, &out).unwrap();
    let read = cpt_document::read_path(&path).unwrap();
    assert_eq!(read.document.format, "pdf");
}

#[test]
fn pdf_decrypt_with_password_opens_an_open_password_pdf() {
    let input = text_pdf_bytes("secret page");
    let (encrypted, _) = ops::pdf_encrypt(&input, "openpw", "ownerpw").unwrap();
    assert!(ops::pdf_decrypt(&encrypted).unwrap_err().contains("open password"));
    assert!(ops::pdf_decrypt_with_password(&encrypted, Some("wrong")).unwrap_err().contains("incorrect"));

    let (decrypted, _) = ops::pdf_decrypt_with_password(&encrypted, Some("openpw")).unwrap();
    let (_d, path) = write_tmp(&decrypted, "pdf");
    let read = read_path(&path).unwrap();
    assert!(read.markdown.contains("secret page"), "{}", read.markdown);
}

#[test]
fn pdf_replace_text_rewrites_a_span_and_preserves_other_pages() {
    let one = text_pdf_bytes("Alpha total 100 USD");
    let two = text_pdf_bytes("Alpha appendix");
    let merged = ops::pdf_merge(&[&one, &two]).unwrap().0;

    let (out, report) = ops::pdf_replace_text(&merged, &[("Alpha".into(), "Beta".into())], Some(&[0])).unwrap();
    assert_eq!(report.changed["replacements"].as_u64(), Some(1));
    assert_eq!(report.changed["pages"].as_array().unwrap().len(), 1);
    let (_d, path) = write_tmp(&out, "pdf");
    let read = read_path(&path).unwrap();
    assert!(read.markdown.contains("Beta total 100 USD"), "{}", read.markdown);
    assert!(read.markdown.contains("Alpha appendix"), "the unselected page is unchanged: {}", read.markdown);
}

#[test]
fn pdf_replace_text_is_strict_about_unicode_and_missing_matches() {
    let input = text_pdf_bytes("Alpha total");
    let err = ops::pdf_replace_text(&input, &[("Alpha".into(), "社外秘".into())], None).unwrap_err();
    assert!(err.contains("WinAnsi"), "{err}");
    let err = ops::pdf_replace_text(&input, &[("not present".into(), "x".into())], None).unwrap_err();
    assert!(err.contains("single extracted"), "{err}");
    let err = ops::pdf_replace_text(&input, &[("Alpha".into(), "".into())], None).unwrap_err();
    assert!(err.contains("redaction"), "{err}");
}

#[test]
fn pdf_watermark_text_adds_vector_artwork() {
    let input = text_pdf_bytes("watermarked page");
    let font = include_bytes!("fixtures/DejaVuSans.ttf");
    let (out, report) = ops::pdf_watermark_text(&input, "CONFIDENTIAL", font, 48.0, 0.25, 45.0, None).unwrap();
    assert_eq!(report.changed["pages"].as_array().unwrap().len(), 1);
    let (_d, path) = write_tmp(&out, "pdf");
    let read = read_path(&path).unwrap();
    assert!(read.markdown.contains("watermarked page"), "the original text is untouched");
    assert_eq!(read.document.images.len(), 0, "the watermark is vector artwork, not an image");
    let lossy = String::from_utf8_lossy(&out);
    assert!(lossy.contains("/Subtype /Watermark"), "the artifact is tagged as a watermark");
    assert!(
        lossy.contains(
            " cm
"
        ),
        "the vector text carries its rotation transform"
    );
    assert!(report.warnings.iter().any(|w| w.contains("vector artwork")));
}

#[test]
fn pdf_watermark_text_validates_font_coverage_and_bounds() {
    let input = text_pdf_bytes("watermarked page");
    let font = include_bytes!("fixtures/DejaVuSans.ttf");
    let err = ops::pdf_watermark_text(&input, "社外秘", font, 48.0, 0.25, 45.0, None).unwrap_err();
    assert!(err.contains("no glyph"), "{err}");
    assert!(ops::pdf_watermark_text(&input, "X", b"not a font", 48.0, 0.25, 45.0, None).unwrap_err().contains("TTF/OTF"));
    assert!(ops::pdf_watermark_text(&input, "", font, 48.0, 0.25, 45.0, None).is_err());
    assert!(ops::pdf_watermark_text(&input, "X", font, 5.0, 0.25, 45.0, None).is_err());
    assert!(ops::pdf_watermark_text(&input, "X", font, 48.0, 0.0, 45.0, None).is_err());
}

#[test]
fn overlay_defaults_and_page_selection() {
    let pdf = text_pdf_bytes("target");
    let (pdf, _) = ops::pdf_merge(&[&pdf, &pdf]).unwrap();
    let stamp = ops::Stamp::parse(None, None, None, None).unwrap();
    let png = include_bytes!("fixtures/scan.png");
    let (_, report) = stamp.apply(&pdf, png, Some("2")).unwrap();
    assert_eq!(report.changed["pages"], serde_json::json!([2]));
    assert_eq!(report.changed["x"], 36.0);
    assert_eq!(report.changed["y"], 36.0);
    assert_eq!(report.changed["width"], 144.0);
    assert!((report.changed["height"].as_f64().unwrap() - 86.4).abs() < 0.001);
    assert!(stamp.apply(&pdf, png, Some("3")).unwrap_err().contains("does not exist"));

    let mark = ops::Watermark::parse("DRAFT", None, None, None).unwrap();
    let (_, report) = mark.apply(&pdf, include_bytes!("fixtures/DejaVuSans.ttf"), None).unwrap();
    assert_eq!(report.changed["pages"], serde_json::json!([1, 2]));
    assert_eq!(report.changed["size"], 48.0);
    assert_eq!(report.changed["degrees"], 45.0);
    assert!((report.changed["opacity"].as_f64().unwrap() - 0.2).abs() < 0.001);
    assert!(!report.warnings.is_empty());
}

#[test]
fn overlay_rejects_invalid_parameters_before_loading_documents() {
    for height in ["0", "-1", "NaN", "inf", "2001", "x", "1e-9"] {
        assert!(ops::Stamp::parse(None, None, None, Some(height)).unwrap_err().contains("--height"));
    }
    assert!(ops::Stamp::parse(Some("-10"), None, Some("2000"), Some("1")).is_ok());
    assert!(ops::Stamp::parse(None, Some("1000001"), None, None).unwrap_err().contains("--y"));
    assert!(ops::Watermark::parse("DRAFT", None, Some("0"), None).unwrap_err().contains("--opacity"));
    assert!(ops::Watermark::parse("DRAFT", Some("201"), None, None).unwrap_err().contains("--size"));
    assert!(ops::Watermark::parse("DRAFT", None, None, Some("NaN")).unwrap_err().contains("--degrees"));
    assert!(ops::Watermark::parse(&"字".repeat(200), Some("6"), Some("0.01"), Some("-45")).is_ok());
    assert!(ops::Watermark::parse(&"字".repeat(201), None, None, None).is_err());
}

#[test]
fn stamp_reports_color_depth_conversion() {
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb16(2, 1).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let stamp = ops::Stamp::parse(None, None, None, None).unwrap();
    let (_, report) = stamp.apply(&text_pdf_bytes("target"), png.get_ref(), None).unwrap();
    assert_eq!(report.changed["height"], 72.0);
    assert!(report.warnings.iter().any(|warning| warning.contains("16-bit")));
}

#[test]
fn overlay_page_selection_rejects_empty_or_invalid_indices_and_collapses_overlap() {
    let pdf = text_pdf_bytes("one");
    let png = include_bytes!("fixtures/pixel.png");
    for pages in [&[][..], &[usize::MAX][..]] {
        assert!(ops::pdf_stamp_png(&pdf, png, 0., 0., 20., 20., Some(pages)).is_err());
    }
    let font = include_bytes!("fixtures/DejaVuSans.ttf");
    let (_, report) = ops::pdf_watermark_text(&pdf, "TEST", font, 24., 0.5, 0., Some(&[0, 0])).unwrap();
    assert_eq!(report.changed["pages"], serde_json::json!([1]));
    let mark = ops::Watermark::parse("TEST", None, None, None).unwrap();
    assert!(mark.apply(&pdf, font, Some("2")).unwrap_err().contains("does not exist"));
    assert_eq!(ops::parse_page_spec("3-5,2-4,1", 5).unwrap(), [2, 3, 4, 1, 0]);
}
