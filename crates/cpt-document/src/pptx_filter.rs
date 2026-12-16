//! Removing slides from a pptx at the package level. office_oxide's editable package
//! cannot drop parts, and a slide whose bytes stay in the file is not removed — it is
//! hidden. So this rewrites the zip: the slide part, its rels, its notes slide, the
//! presentation relationship and the content-type override all go. XML is edited as
//! text; anything that does not look like mainstream PresentationML is an error,
//! never a guess.

use std::io::{Cursor, Write};

const MAX_PARTS: usize = 4_000;
const MAX_PART_BYTES: usize = 64 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;

fn zip_parts(input: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(input)).map_err(|e| format!("input is not a readable zip package: {e}"))?;
    if zip.len() > MAX_PARTS {
        return Err(format!("package has more than {MAX_PARTS} parts"));
    }
    let mut out = Vec::new();
    let mut total = 0usize;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|e| e.to_string())?;
        if !entry.is_file() {
            continue;
        }
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        let remaining = MAX_TOTAL_BYTES.saturating_sub(total);
        let limit = MAX_PART_BYTES.min(remaining);
        let bytes = cpt_client::files::read_at_most(entry, limit as u64).map_err(|e| {
            if cpt_client::files::too_large(&e).is_some() {
                format!("{name} exceeds package size limit")
            } else {
                format!("{name}: {e}")
            }
        })?;
        total += bytes.len();
        out.push((name, bytes));
    }
    Ok(out)
}

/// One `<p:sldId .../>` entry: its relationship id and the exact text span.
struct SlideEntry {
    rid: String,
    start: usize,
    end: usize,
}

fn slide_entries(presentation: &str) -> Result<Vec<SlideEntry>, String> {
    let lst_start = presentation.find("<p:sldIdLst").ok_or("presentation.xml has no p:sldIdLst — not mainstream PresentationML")?;
    let lst_end = presentation[lst_start..].find("</p:sldIdLst>").map(|i| lst_start + i).ok_or("p:sldIdLst is not closed")?;
    let mut entries = Vec::new();
    let mut pos = lst_start;
    while let Some(rel) = presentation[pos..lst_end].find("<p:sldId ") {
        let start = pos + rel;
        let end = presentation[start..lst_end].find("/>").map(|i| start + i + 2).ok_or("a p:sldId entry is not self-closed")?;
        let text = &presentation[start..end];
        let rid = text.split("r:id=\"").nth(1).and_then(|rest| rest.split('"').next()).ok_or("a p:sldId entry has no r:id")?.to_string();
        entries.push(SlideEntry { rid, start, end });
        pos = end;
    }
    if entries.is_empty() {
        return Err("p:sldIdLst has no p:sldId entries".into());
    }
    Ok(entries)
}

/// The rId → part target map of a .rels file, as (rid, target) pairs in file order.
fn rels_entries(rels: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = rels;
    while let Some(i) = rest.find("<Relationship ") {
        let end = rest[i..].find("/>").map(|j| i + j + 2).unwrap_or(rest.len());
        let entry = &rest[i..end];
        let attr = |name: &str| entry.split(&format!("{name}=\"")).nth(1).and_then(|r| r.split('"').next()).map(str::to_string);
        if let (Some(id), Some(target)) = (attr("Id"), attr("Target")) {
            out.push((id, target));
        }
        rest = &rest[end..];
    }
    out
}

fn part_exists(parts: &[(String, Vec<u8>)], name: &str) -> bool {
    parts.iter().any(|(n, _)| n == name)
}

/// Remove the slides `remove` (1-based, presentation order) from a pptx.
/// Returns the rewritten package and how many slides remain.
pub fn pptx_remove_slides(input: &[u8], remove: &[usize]) -> Result<(Vec<u8>, usize), String> {
    if remove.is_empty() {
        return Err("no slides to remove".into());
    }
    let mut parts = zip_parts(input)?;
    let presentation_index = parts.iter().position(|(n, _)| n == "ppt/presentation.xml").ok_or("no ppt/presentation.xml — not a pptx")?;
    let presentation = String::from_utf8(parts[presentation_index].1.clone()).map_err(|_| "presentation.xml is not UTF-8".to_string())?;
    let entries = slide_entries(&presentation)?;
    let total = entries.len();
    for &slide in remove {
        if slide == 0 || slide > total {
            return Err(format!("slide {slide} does not exist (the deck has {total} slides)"));
        }
    }
    if remove.len() >= total {
        return Err("removing those slides would leave an empty deck".into());
    }

    let rels_index = parts.iter().position(|(n, _)| n == "ppt/_rels/presentation.xml.rels").ok_or("no presentation.xml.rels")?;
    let rels = String::from_utf8(parts[rels_index].1.clone()).map_err(|_| "presentation.xml.rels is not UTF-8".to_string())?;
    let rel_map = rels_entries(&rels);

    // Which parts go: the slide, its rels file, its notes slide and the notes rels.
    let mut drop_parts: Vec<String> = Vec::new();
    let mut drop_rids: Vec<String> = Vec::new();
    for &slide in remove {
        let entry = &entries[slide - 1];
        drop_rids.push(entry.rid.clone());
        let (_, target) =
            rel_map.iter().find(|(id, _)| id == &entry.rid).ok_or_else(|| format!("{} has no relationship in presentation.xml.rels", entry.rid))?;
        let slide_part = format!("ppt/{}", target.trim_start_matches('/').trim_start_matches("ppt/"));
        drop_parts.push(slide_part.clone());
        let rels_name = |part: &str| {
            let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
            format!("{dir}/_rels/{file}.rels")
        };
        let slide_rels = rels_name(&slide_part);
        if let Some((_, bytes)) = parts.iter().find(|(n, _)| n == &slide_rels) {
            let slide_rels_text = String::from_utf8_lossy(bytes);
            for (_, target) in rels_entries(&slide_rels_text) {
                if target.contains("notesSlide") {
                    let notes = format!("ppt/{}", target.trim_start_matches('/').trim_start_matches("../").trim_start_matches("ppt/"));
                    let notes = if target.starts_with("../") { format!("ppt/{}", target.trim_start_matches("../")) } else { notes };
                    drop_parts.push(notes.clone());
                    drop_parts.push(rels_name(&notes));
                }
            }
        }
        drop_parts.push(slide_rels);
    }

    // presentation.xml: drop the sldId entries (descending so spans stay valid).
    let mut new_presentation = presentation.clone();
    let mut spans: Vec<(usize, usize)> = remove.iter().map(|&s| (entries[s - 1].start, entries[s - 1].end)).collect();
    spans.sort_unstable();
    for (start, end) in spans.into_iter().rev() {
        new_presentation.replace_range(start..end, "");
    }
    parts[presentation_index].1 = new_presentation.into_bytes();

    // presentation.xml.rels: drop the relationship entries for the removed slides.
    let mut new_rels = rels.clone();
    for rid in &drop_rids {
        if let Some(i) = new_rels.find(&format!("Id=\"{rid}\"")) {
            let start = new_rels[..i].rfind("<Relationship ").ok_or("rels entry start not found")?;
            let end = new_rels[i..].find("/>").map(|j| i + j + 2).ok_or("rels entry end not found")?;
            new_rels.replace_range(start..end, "");
        }
    }
    parts[rels_index].1 = new_rels.into_bytes();

    // [Content_Types].xml: drop the overrides of removed parts.
    if let Some(ct_index) = parts.iter().position(|(n, _)| n == "[Content_Types].xml") {
        let mut ct = String::from_utf8(parts[ct_index].1.clone()).map_err(|_| "[Content_Types].xml is not UTF-8".to_string())?;
        for part in &drop_parts {
            let needle = format!("PartName=\"/{part}\"");
            if let Some(i) = ct.find(&needle) {
                if let (Some(start), Some(end)) = (ct[..i].rfind("<Override "), ct[i..].find("/>").map(|j| i + j + 2)) {
                    ct.replace_range(start..end, "");
                }
            }
        }
        parts[ct_index].1 = ct.into_bytes();
    }

    parts.retain(|(name, _)| !drop_parts.iter().any(|d| d == name));
    let remaining = total - remove.len();
    if !part_exists(&parts, "ppt/presentation.xml") {
        return Err("internal error: presentation part lost".into());
    }

    let mut out = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut out);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in &parts {
            writer.start_file(name, options).map_err(|e| e.to_string())?;
            writer.write_all(bytes).map_err(|e| e.to_string())?;
        }
        writer.finish().map_err(|e| e.to_string())?;
    }
    Ok((out.into_inner(), remaining))
}
