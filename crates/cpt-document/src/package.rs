//! The OPC layer shared by OOXML formats: the zip's parts read under one set of bounds,
//! and the relationship and content-type parts that tie them together. Format meaning
//! (what a slide is) lives with each format's code.

use crate::xml::{self, Element, NS_CT, NS_PKG_RELS};
use std::collections::BTreeMap;
use std::io::Cursor;

/// Parts in one package. A deck with more is not something a person reviews.
pub const MAX_PARTS: usize = 4_000;
/// One part, uncompressed.
pub const MAX_PART_BYTES: usize = 64 * 1024 * 1024;
/// All parts together, uncompressed: the same ceiling as a document operation's input,
/// so a small zip cannot expand past what cpt would accept as a file.
pub const MAX_TOTAL_BYTES: usize = crate::ops::MAX_OP_INPUT_BYTES;

/// Every file entry of a zip package, in archive order, read within the bounds above.
pub fn zip_parts(input: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(input)).map_err(|e| format!("input is not a readable zip package: {e}"))?;
    if zip.len() > MAX_PARTS {
        return Err(format!("package has more than {MAX_PARTS} parts"));
    }
    let mut out = Vec::new();
    let mut remaining = MAX_TOTAL_BYTES;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|e| e.to_string())?;
        if !entry.is_file() {
            continue;
        }
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        let limit = remaining.min(MAX_PART_BYTES);
        let bytes = cpt_client::files::read_at_most(entry, limit as u64).map_err(|e| {
            if cpt_client::files::too_large(&e).is_none() {
                format!("{name}: {e}")
            } else if limit < MAX_PART_BYTES {
                format!("package parts exceed {} MiB uncompressed in total", MAX_TOTAL_BYTES >> 20)
            } else {
                format!("{name} exceeds {} MiB", MAX_PART_BYTES >> 20)
            }
        })?;
        remaining -= bytes.len();
        out.push((name, bytes));
    }
    Ok(out)
}

/// One relationship of a `.rels` part.
#[derive(Debug, Clone)]
pub struct Rel {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub external: bool,
}

pub fn parse_rels(root: &Element) -> Vec<Rel> {
    root.children_named(NS_PKG_RELS, "Relationship")
        .map(|r| Rel {
            id: r.attr("Id").unwrap_or_default().to_string(),
            kind: r.attr("Type").unwrap_or_default().to_string(),
            target: r.attr("Target").unwrap_or_default().to_string(),
            external: r.attr("TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("external")),
        })
        .collect()
}

/// `ppt/slides/slide1.xml` → `ppt/slides/_rels/slide1.xml.rels`.
pub fn rels_part_for(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// `ppt/slides/_rels/slide1.xml.rels` → `ppt/slides/slide1.xml`; `_rels/.rels` → `""` (the package).
pub fn source_of_rels(rels: &str) -> Option<String> {
    let (dir, file) = rels.rsplit_once("_rels/")?;
    if !dir.is_empty() && !dir.ends_with('/') {
        return None;
    }
    Some(format!("{dir}{}", file.strip_suffix(".rels")?))
}

/// The part a relationship target names, resolved against the source part's folder.
/// `None` when the target climbs out of the package.
pub fn resolve_target(source: &str, target: &str) -> Option<String> {
    let target = percent_decode(target);
    let (base, path) = match target.strip_prefix('/') {
        Some(absolute) => ("", absolute.to_string()),
        None => (source.rsplit_once('/').map_or("", |(dir, _)| dir), target),
    };
    let mut segments: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            s => segments.push(s),
        }
    }
    Some(segments.join("/"))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// `[Content_Types].xml`: extension defaults and part overrides (part names without the
/// leading `/`; extensions lowercase, as the part-name comparison is case-insensitive).
#[derive(Debug, Default)]
pub struct ContentTypes {
    pub defaults: BTreeMap<String, String>,
    pub overrides: BTreeMap<String, String>,
}

impl ContentTypes {
    pub fn parse(root: &Element) -> ContentTypes {
        let mut types = ContentTypes::default();
        for el in &root.children {
            match (el.ns.as_deref(), el.name.as_str()) {
                (Some(NS_CT), "Default") => {
                    if let (Some(ext), Some(ct)) = (el.attr("Extension"), el.attr("ContentType")) {
                        types.defaults.insert(ext.to_ascii_lowercase(), ct.to_string());
                    }
                }
                (Some(NS_CT), "Override") => {
                    if let (Some(name), Some(ct)) = (el.attr("PartName"), el.attr("ContentType")) {
                        types.overrides.insert(name.trim_start_matches('/').to_ascii_lowercase(), ct.to_string());
                    }
                }
                _ => {}
            }
        }
        types
    }

    pub fn of(&self, part: &str) -> Option<&str> {
        if let Some(ct) = self.overrides.get(&part.to_ascii_lowercase()) {
            return Some(ct);
        }
        // By the file name's extension, so `_rels/.rels` finds the `rels` default.
        let file = part.rsplit('/').next().unwrap_or(part);
        let ext = file.rsplit_once('.')?.1.to_ascii_lowercase();
        self.defaults.get(&ext).map(String::as_str)
    }
}

/// A package's parts by name, its relationship parts parsed once.
pub struct Package {
    pub parts: BTreeMap<String, Vec<u8>>,
    /// Relationships by rels part name; a rels part that does not parse is in `bad_rels`.
    pub rels: BTreeMap<String, Vec<Rel>>,
    pub bad_rels: Vec<(String, String)>,
}

impl Package {
    pub fn read(input: &[u8]) -> Result<Package, String> {
        let parts: BTreeMap<String, Vec<u8>> = zip_parts(input)?.into_iter().collect();
        let (mut rels, mut bad_rels) = (BTreeMap::new(), Vec::new());
        for (name, bytes) in &parts {
            if name.ends_with(".rels") {
                match xml::parse(bytes) {
                    Ok(root) => {
                        rels.insert(name.clone(), parse_rels(&root));
                    }
                    Err(why) => bad_rels.push((name.clone(), why)),
                }
            }
        }
        Ok(Package { parts, rels, bad_rels })
    }

    pub fn has(&self, name: &str) -> bool {
        self.parts.contains_key(name)
    }

    pub fn xml(&self, name: &str) -> Option<Result<Element, String>> {
        self.parts.get(name).map(|bytes| xml::parse(bytes))
    }

    /// The relationships of `part` (empty when it has none).
    pub fn rels_of(&self, part: &str) -> &[Rel] {
        self.rels.get(&rels_part_for(part)).map_or(&[], Vec::as_slice)
    }

    /// The part `part`'s relationship `id` points at.
    pub fn target_of(&self, part: &str, id: &str) -> Option<String> {
        let rel = self.rels_of(part).iter().find(|r| r.id == id && !r.external)?;
        resolve_target(part, &rel.target)
    }

    /// The first internal relationship of `part` whose type ends with `/{kind}`.
    pub fn related(&self, part: &str, kind: &str) -> Option<String> {
        let rel = self.rels_of(part).iter().find(|r| !r.external && r.kind.rsplit('/').next() == Some(kind))?;
        resolve_target(part, &rel.target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_resolve_against_the_source_folder_and_never_climb_out() {
        assert_eq!(resolve_target("ppt/slides/slide1.xml", "../slideLayouts/slideLayout1.xml").as_deref(), Some("ppt/slideLayouts/slideLayout1.xml"));
        assert_eq!(resolve_target("", "ppt/presentation.xml").as_deref(), Some("ppt/presentation.xml"));
        assert_eq!(resolve_target("ppt/slides/slide1.xml", "/ppt/media/a%20b.png").as_deref(), Some("ppt/media/a b.png"));
        assert_eq!(resolve_target("ppt/presentation.xml", "../../x.xml"), None);
        assert_eq!(rels_part_for("ppt/slides/slide1.xml"), "ppt/slides/_rels/slide1.xml.rels");
        assert_eq!(source_of_rels("ppt/slides/_rels/slide1.xml.rels").as_deref(), Some("ppt/slides/slide1.xml"));
        assert_eq!(source_of_rels("_rels/.rels").as_deref(), Some(""));
        assert_eq!(source_of_rels("ppt/x_rels/a.rels"), None);
    }

    #[test]
    fn content_types_fall_back_to_the_extension_default() {
        let root = xml::parse(br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="RELS" ContentType="r"/><Override PartName="/ppt/Slides/slide1.xml" ContentType="s"/></Types>"#).unwrap();
        let types = ContentTypes::parse(&root);
        assert_eq!(types.of("_rels/.rels"), Some("r"));
        assert_eq!(types.of("ppt/slides/slide1.xml"), Some("s"));
        assert_eq!(types.of("ppt/slides/slide2.xml"), None);
    }
}
