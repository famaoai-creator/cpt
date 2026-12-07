//! Low-level PDF object edits that pdf_oxide cannot currently write safely.
//!
//! lopdf is used only for byte-preserving incremental object edits: the input
//! bytes stay intact, existing page content streams are left untouched, and new
//! overlay streams/resources are appended as ordinary indirect objects.

use std::collections::HashSet;

use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream};
use pdf_oxide::writer::ImageData;

use crate::ops::{png_dimensions, OpReport, MAX_OP_INPUT_BYTES};

const MAX_STAMP_PIXELS: u64 = 16_777_216;

fn pdf_number(value: f32) -> String {
    let mut s = format!("{value:.6}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { "0".into() } else { s }
}

fn pdf_name(name: &str) -> Object {
    Object::Name(name.as_bytes().to_vec())
}

fn image_decode_parms(colors: u8, columns: u32) -> Dictionary {
    let mut parms = Dictionary::new();
    parms.set("Predictor", 15_i64);
    parms.set("Colors", i64::from(colors));
    parms.set("BitsPerComponent", 8_i64);
    parms.set("Columns", i64::from(columns));
    parms
}

fn image_stream(image: &ImageData, soft_mask: Option<ObjectId>) -> Stream {
    let mut dict = Dictionary::new();
    dict.set("Type", pdf_name("XObject"));
    dict.set("Subtype", pdf_name("Image"));
    dict.set("Width", i64::from(image.width));
    dict.set("Height", i64::from(image.height));
    dict.set("ColorSpace", pdf_name(image.color_space.pdf_name()));
    dict.set("BitsPerComponent", i64::from(image.bits_per_component));
    dict.set("Filter", pdf_name("FlateDecode"));
    dict.set("DecodeParms", image_decode_parms(image.color_space.components(), image.width));
    if let Some(mask) = soft_mask {
        dict.set("SMask", Object::Reference(mask));
    }
    Stream::new(dict, image.data.clone()).with_compression(false)
}

fn soft_mask_stream(image: &ImageData, mask: &[u8]) -> Stream {
    let mut dict = Dictionary::new();
    dict.set("Type", pdf_name("XObject"));
    dict.set("Subtype", pdf_name("Image"));
    dict.set("Width", i64::from(image.width));
    dict.set("Height", i64::from(image.height));
    dict.set("ColorSpace", pdf_name("DeviceGray"));
    dict.set("BitsPerComponent", 8_i64);
    dict.set("Filter", pdf_name("FlateDecode"));
    dict.set("DecodeParms", image_decode_parms(1, image.width));
    Stream::new(dict, mask.to_vec()).with_compression(false)
}

fn nearest_resources(document: &Document, page_id: ObjectId) -> Result<Dictionary, String> {
    let mut node = page_id;
    let mut seen = HashSet::new();
    loop {
        let dict = document.get_dictionary(node).map_err(|e| format!("page object {node:?}: {e}"))?;
        if let Ok(resources) = dict.get(b"Resources") {
            let (_, resources) = document.dereference(resources).map_err(|e| format!("page {node:?} resources: {e}"))?;
            return resources
                .as_dict()
                .cloned()
                .map_err(|e| format!("page {node:?} resources are not a dictionary: {e}"));
        }
        let Ok(parent) = dict.get(b"Parent").and_then(Object::as_reference) else {
            return Ok(Dictionary::new());
        };
        if !seen.insert(parent) {
            return Err(format!("page tree has a /Parent cycle at {parent:?}"));
        }
        if seen.len() > 64 {
            return Err("page tree /Parent chain is deeper than 64".into());
        }
        node = parent;
    }
}

fn xobject_name_exists(document: &Document, page_id: ObjectId, name: &str) -> Result<bool, String> {
    let resources = nearest_resources(document, page_id)?;
    let Ok(xobjects) = resources.get(b"XObject") else {
        return Ok(false);
    };
    let (_, xobjects) = document
        .dereference(xobjects)
        .map_err(|e| format!("page {page_id:?} XObject resources: {e}"))?;
    let xobjects = xobjects
        .as_dict()
        .map_err(|e| format!("page {page_id:?} /XObject is not a dictionary: {e}"))?;
    Ok(xobjects.get(name.as_bytes()).is_ok())
}

fn choose_image_name(document: &Document, page_map: &std::collections::BTreeMap<u32, ObjectId>, targets: &[usize], image_id: ObjectId) -> Result<String, String> {
    for suffix in 0..1024_u32 {
        let name = if suffix == 0 { format!("CptIm{}", image_id.0) } else { format!("CptIm{}_{suffix}", image_id.0) };
        let mut taken = false;
        for zero_based in targets {
            let page_number = (*zero_based + 1) as u32;
            let page_id = *page_map
                .get(&page_number)
                .ok_or_else(|| format!("page {} does not exist in the page tree", zero_based + 1))?;
            if xobject_name_exists(document, page_id, &name)? {
                taken = true;
                break;
            }
        }
        if !taken {
            return Ok(name);
        }
    }
    Err("could not allocate a collision-free XObject resource name".into())
}

fn has_image_resource(document: &Document, page_id: ObjectId, name: &str, image_id: ObjectId) -> Result<bool, String> {
    let resources = nearest_resources(document, page_id)?;
    let Ok(xobjects) = resources.get(b"XObject") else {
        return Ok(false);
    };
    let (_, xobjects) = document
        .dereference(xobjects)
        .map_err(|e| format!("page {page_id:?} XObject resources: {e}"))?;
    let xobjects = xobjects
        .as_dict()
        .map_err(|e| format!("page {page_id:?} /XObject is not a dictionary: {e}"))?;
    Ok(matches!(xobjects.get(name.as_bytes()), Ok(Object::Reference(id)) if *id == image_id))
}

fn append_page_content(incremental: &mut IncrementalDocument, page_id: ObjectId, content: Vec<u8>) -> Result<(), String> {
    incremental
        .opt_clone_object_to_new_document(page_id)
        .map_err(|e| format!("copying page {page_id:?} into the update failed: {e}"))?;
    let existing = {
        let page = incremental
            .new_document
            .get_object(page_id)
            .and_then(Object::as_dict)
            .map_err(|e| format!("page {page_id:?}: {e}"))?;
        page.get(b"Contents").ok().cloned()
    };
    let content_id = incremental
        .new_document
        .try_add_object(Stream::new(Dictionary::new(), content))
        .map_err(|e| format!("allocating the stamp content stream failed: {e}"))?;

    let replacement = match existing {
        None | Some(Object::Null) => Object::Reference(content_id),
        Some(Object::Array(mut array)) => {
            array.push(Object::Reference(content_id));
            Object::Array(array)
        },
        Some(Object::Reference(original)) => {
            let original_object = Object::Reference(original);
            let (_, target) = incremental
                .get_prev_documents()
                .dereference(&original_object)
                .map_err(|e| format!("page {page_id:?} contents: {e}"))?;
            match target {
                Object::Array(array) => {
                    let mut array = array.clone();
                    array.push(Object::Reference(content_id));
                    Object::Array(array)
                },
                Object::Stream(_) => Object::Array(vec![Object::Reference(original), Object::Reference(content_id)]),
                _ => return Err(format!("page {page_id:?} /Contents is neither a stream nor an array")),
            }
        },
        Some(Object::Stream(stream)) => {
            // Direct streams are unusual because PDF streams are indirect objects,
            // but preserve even that input by giving the original bytes an object id.
            let original_copy = incremental
                .new_document
                .try_add_object(stream)
                .map_err(|e| format!("copying the original direct content stream failed: {e}"))?;
            Object::Array(vec![Object::Reference(original_copy), Object::Reference(content_id)])
        },
        Some(_) => return Err(format!("page {page_id:?} /Contents is neither a stream nor an array")),
    };

    let page = incremental
        .new_document
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|e| format!("page {page_id:?}: {e}"))?;
    page.set("Contents", replacement);
    Ok(())
}

fn stamp_content(width: f32, height: f32, x: f32, y: f32, name: &str) -> Vec<u8> {
    format!(
        "q\n{} 0 0 {} {} {} cm\n/{} Do\nQ\n",
        pdf_number(width),
        pdf_number(height),
        pdf_number(x),
        pdf_number(y),
        name
    )
    .into_bytes()
}

/// Append a PNG image stamp without rewriting any existing page content.
///
/// This deliberately bypasses pdf_oxide's overlay-additions path: that path
/// emits `/Im1 Do` but does not write/register the image XObject. Here the
/// image (and optional alpha SMask) is a real indirect XObject, page resources
/// are copied before modification so shared/inherited resources are not
/// mutated, and the drawing stream is appended after the original contents in
/// an incremental update.
pub fn pdf_stamp_png_lowlevel(
    input: &[u8],
    png: &[u8],
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    pages: Option<&[usize]>,
) -> Result<(Vec<u8>, OpReport), String> {
    if input.len() > MAX_OP_INPUT_BYTES || png.len() > MAX_OP_INPUT_BYTES {
        return Err("input is larger than the operation cap".into());
    }
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("the stamp image must be a PNG".into());
    }
    let (pixel_width, pixel_height) = png_dimensions(png).ok_or("the stamp PNG has no readable IHDR dimensions")?;
    if pixel_width == 0 || pixel_height == 0 || u64::from(pixel_width) * u64::from(pixel_height) > MAX_STAMP_PIXELS {
        return Err(format!("the stamp PNG is too large ({pixel_width}x{pixel_height}; at most {MAX_STAMP_PIXELS} pixels)"));
    }
    for (name, value) in [("x", x), ("y", y), ("width", width), ("height", height)] {
        if !value.is_finite() || value.abs() > 1_000_000.0 {
            return Err(format!("stamp {name} must be a finite point coordinate"));
        }
    }
    if width <= 0.0 || height <= 0.0 || width > 2000.0 || height > 2000.0 {
        return Err("stamp width/height must be points in (0, 2000]".into());
    }
    let mut warnings = Vec::new();
    if png.get(24).copied() == Some(16) {
        warnings.push("the 16-bit PNG is reduced to 8 bits per component for PDF image embedding".to_owned());
    }
    let image = ImageData::from_png(png).map_err(|e| format!("the stamp PNG is not decodable: {e}"))?;

    let document = Document::load_mem(input).map_err(|e| format!("input is not a readable PDF: {e}"))?;
    if document.is_encrypted() {
        return Err("the pdf is encrypted. Run cpt document pdf decrypt first, then stamp the decrypted copy.".into());
    }
    if document.xref_start == 0 {
        return Err("the pdf has no usable cross-reference table; repair it before stamping".into());
    }
    let page_map = document.get_pages();
    let count = page_map.len();
    if count == 0 {
        return Err("the pdf has no pages".into());
    }
    let mut targets: Vec<usize> = match pages {
        Some(pages) => pages.to_vec(),
        None => (0..count).collect(),
    };
    targets.sort_unstable();
    targets.dedup();
    for &page in &targets {
        if page >= count {
            return Err(format!("page {} does not exist (document has {count} pages)", page + 1));
        }
    }

    let mut incremental = IncrementalDocument::create_from(input.to_vec(), document);
    let soft_mask_id = match image.soft_mask.as_deref() {
        Some(mask) => Some(
            incremental
                .new_document
                .try_add_object(soft_mask_stream(&image, mask))
                .map_err(|e| format!("allocating the PNG alpha mask object failed: {e}"))?,
        ),
        None => None,
    };
    let image_id = incremental
        .new_document
        .try_add_object(image_stream(&image, soft_mask_id))
        .map_err(|e| format!("allocating the PNG image object failed: {e}"))?;
    let image_name = choose_image_name(incremental.get_prev_documents(), &page_map, &targets, image_id)?;
    let content = stamp_content(width, height, x, y, &image_name);

    for zero_based in &targets {
        let page_number = (*zero_based + 1) as u32;
        let page_id = *page_map
            .get(&page_number)
            .ok_or_else(|| format!("page {} does not exist in the page tree", zero_based + 1))?;
        incremental
            .add_xobject(page_id, image_name.as_bytes(), image_id)
            .map_err(|e| format!("page {}: {e}", zero_based + 1))?;
        append_page_content(&mut incremental, page_id, content.clone()).map_err(|e| format!("page {}: {e}", zero_based + 1))?;
    }

    let mut output = Vec::new();
    incremental
        .save_to(&mut output)
        .map_err(|e| format!("saving the stamped PDF failed: {e}"))?;
    let roundtrip = Document::load_mem(&output)
        .map_err(|e| format!("the stamped PDF did not round-trip through the PDF object parser: {e}"))?;
    for zero_based in &targets {
        let page_number = (*zero_based + 1) as u32;
        let page_id = *page_map
            .get(&page_number)
            .ok_or_else(|| format!("page {} does not exist in the page tree", zero_based + 1))?;
        if !has_image_resource(&roundtrip, page_id, &image_name, image_id)? {
            return Err(format!("page {}: the stamp XObject was not registered", zero_based + 1));
        }
    }
    if output.len() > MAX_OP_INPUT_BYTES * 2 {
        return Err("the stamped PDF is larger than the output safety cap".into());
    }

    Ok((
        output,
        OpReport {
            warnings,
            changed: serde_json::json!({
                "pages": targets.iter().map(|p| p + 1).collect::<Vec<_>>(),
                "x": x,
                "y": y,
                "width": width,
                "height": height,
                "image_pixels": [image.width, image.height],
                "alpha": image.soft_mask.is_some(),
                "writer": "lopdf-incremental-overlay",
            }),
        },
    ))
}
