//! Package health of a PPTX: the structural defects that make PowerPoint offer to
//! repair a file, found from the file's bytes rather than from what a generator says
//! it wrote. Ported from Kyberion's `pptx-package` and the repair causes recorded
//! there (template ID collisions, empty text bodies, fractional preset adjusts).

use crate::check::Finding;
use crate::package::{resolve_target, source_of_rels, ContentTypes, Package};
use crate::xml::{Element, NS_A, NS_P, NS_R};
use std::collections::{BTreeMap, BTreeSet};

const CT_SLIDE: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
const CT_LAYOUT: &str = "application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml";
const CT_MASTER: &str = "application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml";
/// Line spacing under 10% is never intended: it is a percentage written where the
/// thousandths-of-a-percent unit belongs (1300 for 130000).
const LINE_SPACING_FLOOR: i64 = 10_000;
/// Slide ids are 256..2^31-1; master and layout ids share the space from 2^31 up.
const SLIDE_ID_MIN: i64 = 256;
const MASTER_ID_MIN: i64 = 2_147_483_648;

/// What a slide part is called in findings: `slide 3` in presentation order.
pub type SlideNames = BTreeMap<String, String>;

/// The slide parts of a deck in presentation order.
pub fn slide_order(pkg: &Package) -> Vec<String> {
    let Some(Ok(presentation)) = pkg.xml("ppt/presentation.xml") else { return Vec::new() };
    let Some(list) = presentation.child(NS_P, "sldIdLst") else { return Vec::new() };
    list.children_named(NS_P, "sldId").filter_map(|s| r_attr(s, "id")).filter_map(|rid| pkg.target_of("ppt/presentation.xml", rid)).collect()
}

fn r_attr<'a>(el: &'a Element, name: &str) -> Option<&'a str> {
    el.attrs.iter().find(|a| a.ns.as_deref() == Some(NS_R) && a.name == name).map(|a| a.value.as_str())
}

fn is_xml_part(name: &str, types: Option<&ContentTypes>) -> bool {
    name.ends_with(".xml") || name.ends_with(".rels") || types.and_then(|t| t.of(name)).is_some_and(|ct| ct.ends_with("+xml") || ct.ends_with("/xml"))
}

/// Run the package checks over a PPTX's bytes.
pub fn check_pptx_package(pkg: &Package) -> Vec<Finding> {
    let mut out = Vec::new();
    let names: SlideNames = slide_order(pkg).into_iter().enumerate().map(|(i, part)| (part, format!("slide {}", i + 1))).collect();
    let mut push = |severity: &str, rule: &str, part: &str, message: String| {
        let section = names.get(part).cloned();
        out.push(Finding::new(severity, rule, section, Some(part), message));
    };

    for (part, why) in &pkg.bad_rels {
        push("error", "malformed-xml", part, format!("the relationship part does not parse: {why}"));
    }

    // Relationships: every internal target must be a part of this package.
    for (rels, list) in &pkg.rels {
        let Some(source) = source_of_rels(rels) else { continue };
        for rel in list.iter().filter(|r| !r.external) {
            let id = if rel.id.is_empty() { "(no Id)" } else { rel.id.as_str() };
            if rel.target == "NULL" || rel.target.starts_with('#') || rel.target.contains("://") {
                // Producers write these; PowerPoint tolerates them.
                push("warning", "broken-rel", rels, format!("{id} → {} is a placeholder, not a part", rel.target));
                continue;
            }
            match resolve_target(&source, &rel.target) {
                Some(target) if pkg.has(&target) => {}
                Some(target) => push("error", "broken-rel", rels, format!("{id} → {} names the missing part {target}", rel.target)),
                None => push("error", "broken-rel", rels, format!("{id} → {} points outside the package", rel.target)),
            }
        }
    }

    // Content types: every part needs one, and slide-family parts the right one.
    let types = match pkg.xml("[Content_Types].xml") {
        None => {
            push("error", "missing-content-type", "[Content_Types].xml", "the package has no [Content_Types].xml".into());
            None
        }
        Some(Err(why)) => {
            push("error", "malformed-xml", "[Content_Types].xml", format!("the part does not parse: {why}"));
            None
        }
        Some(Ok(root)) => Some(ContentTypes::parse(&root)),
    };
    if let Some(types) = &types {
        for name in pkg.parts.keys().filter(|n| *n != "[Content_Types].xml") {
            let expected = family(name).map(|(_, ct)| ct);
            match (types.of(name), expected) {
                (None, _) => push("error", "missing-content-type", name, "no <Override> for the part and no <Default> for its extension".into()),
                (Some(actual), Some(expected)) if actual != expected => {
                    push("error", "missing-content-type", name, format!("content type is {actual}; expected {expected}"))
                }
                _ => {}
            }
        }
    }

    // The XML of every part: relationship ids, text bodies, preset adjusts, spacing.
    let mut ids: Vec<(i64, String)> = Vec::new();
    for name in pkg.parts.keys() {
        if name == "[Content_Types].xml" || name.ends_with(".rels") || !is_xml_part(name, types.as_ref()) {
            continue;
        }
        let root = match pkg.xml(name) {
            Some(Ok(root)) => root,
            Some(Err(why)) => {
                push("error", "malformed-xml", name, format!("the part does not parse: {why}"));
                continue;
            }
            None => continue,
        };
        let known: BTreeSet<&str> = pkg.rels_of(name).iter().map(|r| r.id.as_str()).collect();
        let mut dangling = BTreeSet::new();
        let mut empty_bodies = 0usize;
        let mut fractional = BTreeSet::new();
        let mut tight = BTreeSet::new();
        let text_part =
            family(name).is_some() || name.starts_with("ppt/notesSlides/") || name.starts_with("ppt/notesMasters/") || name.starts_with("ppt/handoutMasters/");
        for el in root.descendants() {
            for a in el.attrs.iter().filter(|a| a.ns.as_deref() == Some(NS_R) && !a.value.is_empty()) {
                if !known.contains(a.value.as_str()) {
                    dangling.insert(a.value.clone());
                }
            }
            if text_part && el.name == "txBody" && matches!(el.ns.as_deref(), Some(NS_P) | Some(NS_A)) && el.child(NS_A, "p").is_none() {
                empty_bodies += 1;
            }
            if el.is(NS_A, "gd") {
                if let Some(value) = el.attr("fmla").and_then(|f| f.strip_prefix("val ")) {
                    if value.trim().parse::<i64>().is_err() {
                        fractional.insert(format!("{}=\"val {value}\"", el.attr("name").unwrap_or("?")));
                    }
                }
            }
            if el.is(NS_A, "lnSpc") {
                if let Some(value) = el.child(NS_A, "spcPct").and_then(|p| p.attr("val")) {
                    if percent(value).is_some_and(|v| v < LINE_SPACING_FLOOR) {
                        tight.insert(value.to_string());
                    }
                }
            }
            if el.is(NS_P, "sldMasterId") || el.is(NS_P, "sldLayoutId") {
                ids.push((el.attr("id").and_then(|v| v.parse().ok()).unwrap_or(-1), format!("{name} <p:{} id=\"{}\">", el.name, el.attr("id").unwrap_or(""))));
            }
        }
        if !dangling.is_empty() {
            let list: Vec<_> = dangling.into_iter().collect();
            push("error", "dangling-rid", name, format!("{} used in the XML but the part's relationships have no such id", list.join(", ")));
        }
        if empty_bodies > 0 {
            push("error", "empty-txbody", name, format!("{empty_bodies} text body(ies) have no <a:p> paragraph (PowerPoint requires at least one)"));
        }
        if !fractional.is_empty() {
            let list: Vec<_> = fractional.into_iter().collect();
            push("error", "non-integer-guide", name, format!("preset adjust values must be integers: {}", list.join(", ")));
        }
        if !tight.is_empty() {
            let list: Vec<_> = tight.into_iter().collect();
            push("warning", "line-spacing-suspect", name, format!("line spacing {} is under 10% (the unit is 1/1000 %, so 130% is 130000)", list.join(", ")));
        }
        if name.starts_with("ppt/changesInfos/") {
            push("warning", "changes-info-present", name, "co-authoring change history is left in the file; it carries earlier slide content".into());
        }
    }

    slide_ids(pkg, &mut push);
    let mut seen = BTreeMap::new();
    for (id, at) in &ids {
        if *id < MASTER_ID_MIN || *id > u32::MAX as i64 {
            push("error", "duplicate-slide-id", part_of(at), format!("{at} is outside the master/layout id range {MASTER_ID_MIN}..{}", u32::MAX));
        }
        if let Some(first) = seen.insert(*id, at.clone()) {
            push("error", "duplicate-slide-id", part_of(at), format!("{at} repeats the id of {first} (master and layout ids must be unique together)"));
        }
    }

    // Reachability from the package root: a part nothing points at is left over.
    let reachable = reachable(pkg);
    for name in pkg.parts.keys() {
        if name == "[Content_Types].xml" || reachable.contains(name.as_str()) {
            continue;
        }
        if let Some(source) = name.ends_with(".rels").then(|| source_of_rels(name)).flatten() {
            if source.is_empty() || reachable.contains(source.as_str()) {
                continue;
            }
        }
        push("info", "orphan-part", name, "no relationship from the package root reaches this part".into());
    }
    out
}

fn part_of(at: &str) -> &str {
    at.split_once(' ').map_or(at, |(part, _)| part)
}

/// The part family a slide-structure part belongs to, with its required content type.
fn family(name: &str) -> Option<(&'static str, &'static str)> {
    let file = |dir: &str, stem: &str| {
        name.strip_prefix(dir)
            .and_then(|rest| rest.strip_prefix(stem))
            .and_then(|rest| rest.strip_suffix(".xml"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    if file("ppt/slides/", "slide") {
        Some(("slide", CT_SLIDE))
    } else if file("ppt/slideLayouts/", "slideLayout") {
        Some(("layout", CT_LAYOUT))
    } else if file("ppt/slideMasters/", "slideMaster") {
        Some(("master", CT_MASTER))
    } else {
        None
    }
}

/// `90%` (strict) or `90000` (transitional) as thousandths of a percent.
fn percent(value: &str) -> Option<i64> {
    match value.strip_suffix('%') {
        Some(p) => p.trim().parse::<f64>().ok().map(|v| (v * 1000.0) as i64),
        None => value.trim().parse().ok(),
    }
}

fn slide_ids(pkg: &Package, push: &mut impl FnMut(&str, &str, &str, String)) {
    const PART: &str = "ppt/presentation.xml";
    let Some(Ok(presentation)) = pkg.xml(PART) else { return };
    let Some(list) = presentation.child(NS_P, "sldIdLst") else { return };
    let known: BTreeSet<&str> = pkg.rels_of(PART).iter().map(|r| r.id.as_str()).collect();
    let (mut ids, mut rids) = (BTreeMap::new(), BTreeMap::new());
    for entry in list.children_named(NS_P, "sldId") {
        let id = entry.attr("id").unwrap_or("");
        match id.parse::<i64>() {
            Ok(n) if (SLIDE_ID_MIN..MASTER_ID_MIN).contains(&n) => {}
            _ => push("error", "duplicate-slide-id", PART, format!("slide id {id:?} is outside the valid range {SLIDE_ID_MIN}..{}", MASTER_ID_MIN - 1)),
        }
        *ids.entry(id.to_string()).or_insert(0) += 1;
        let rid = r_attr(entry, "id").unwrap_or("");
        *rids.entry(rid.to_string()).or_insert(0) += 1;
        if !known.contains(rid) {
            push("error", "dangling-rid", PART, format!("<p:sldId r:id=\"{rid}\"> has no relationship in ppt/_rels/presentation.xml.rels"));
        }
    }
    for (id, n) in ids.into_iter().filter(|(_, n)| *n > 1) {
        push("error", "duplicate-slide-id", PART, format!("slide id {id} appears {n} times in <p:sldIdLst>"));
    }
    for (rid, n) in rids.into_iter().filter(|(_, n)| *n > 1) {
        push("error", "duplicate-slide-id", PART, format!("relationship {rid} is used by {n} <p:sldId> entries"));
    }
}

fn reachable(pkg: &Package) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut queue = vec![String::new()];
    while let Some(part) = queue.pop() {
        for rel in pkg.rels_of(&part).iter().filter(|r| !r.external) {
            if let Some(target) = resolve_target(&part, &rel.target) {
                if pkg.has(&target) && seen.insert(target.clone()) {
                    queue.push(target);
                }
            }
        }
    }
    seen
}
