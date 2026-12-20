//! Slide text checks that need no renderer: the East Asian font a Japanese run will
//! use, a static estimate of whether text fits its shape, and line breaks a person
//! wrote before a character that may not start a line.
//!
//! The fit estimate is made only for shapes whose box and type size are written on the
//! shape itself. A placeholder or an autofit body takes its size from the layout, the
//! master or the renderer, so it is reported as `fit-unknown` and never passes by guess.

use crate::check::Finding;
use crate::check_package::slide_order;
use crate::fonts::{Found, Shared};
use crate::package::Package;
use crate::text_fit::{self, Faces, Glyphs, EMU_PER_INCH, LAST_LINE_SLACK_EM, LINE_FACTOR, POINTS_PER_INCH};
use crate::xml::{Element, NS_A, NS_P};
use std::collections::{BTreeMap, BTreeSet};

/// bodyPr defaults (ECMA-376 21.1.2.1.1): 0.1in left/right, 0.05in top/bottom.
const DEFAULT_INSETS_EMU: [f64; 4] = [45720.0, 91440.0, 45720.0, 91440.0];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub w: f64,
    pub h: f64,
}

/// One line a person wrote: a paragraph, or the part of one after an `<a:br>`.
#[derive(Debug, Clone)]
pub struct Line {
    pub text: String,
    pub size_pt: f64,
    pub bold: bool,
    pub latin: Option<String>,
    /// The East Asian font its Japanese is set in, when one is named.
    pub ea: Option<String>,
    /// Every character's width came from a font file on this machine.
    pub measured: bool,
    /// Its width unwrapped, inches.
    pub needs_in: f64,
    /// Measured, and it wraps differently without the Japanese–Latin space a renderer
    /// may add: what it does depends on the renderer.
    pub borderline: bool,
    /// Height of one rendered line of this text, inches.
    pub line_in: f64,
    /// How the model wraps it.
    pub wrapped: Vec<String>,
}

/// What the model expects of one text shape whose geometry and sizes are known.
#[derive(Debug, Clone)]
pub struct Model {
    pub lines: Vec<Line>,
    pub text_area: Rect,
    pub pad_top: f64,
    pub pad_bottom: f64,
    pub anchor: Anchor,
    pub required_in: f64,
    /// [`Model::required_in`] with Japanese and Latin set side by side.
    pub required_tight_in: f64,
    /// A wrap here is a defect: a one-line label set centred or right-aligned, or a box
    /// sized to exactly the lines written. Left-aligned text with room below may wrap.
    pub wrap_sensitive: bool,
    /// `spAutoFit`: the box grows to the text, so height is not a defect.
    pub grows: bool,
    pub max_size_pt: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Anchor {
    Top,
    Middle,
    Bottom,
}

/// One shape with text on a slide.
#[derive(Debug, Clone)]
pub struct TextShape {
    pub slide: usize,
    pub part: String,
    /// `"Title 1" (id 2)`.
    pub label: String,
    pub text: String,
    /// The estimate, or why the shape cannot be judged.
    pub model: Result<Model, &'static str>,
    /// Fonts its runs name (Latin and East Asian), theme references resolved.
    pub fonts: Vec<String>,
}

impl TextShape {
    pub fn section(&self) -> String {
        format!("slide {}", self.slide)
    }
}

/// Theme fonts the `+mn-ea` / `+mj-ea` references resolve to.
#[derive(Default)]
struct Theme {
    minor_ea: String,
    major_ea: String,
    minor_jpan: String,
    major_jpan: String,
    minor_latin: String,
    major_latin: String,
}

impl Theme {
    fn read(root: &Element) -> Theme {
        let scheme = root.path(NS_A, &["themeElements", "fontScheme"]);
        let face = |which: &str, slot: &str| {
            scheme.and_then(|s| s.child(NS_A, which)).and_then(|f| f.child(NS_A, slot)).and_then(|e| e.attr("typeface")).unwrap_or("").to_string()
        };
        let jpan = |which: &str| {
            scheme
                .and_then(|s| s.child(NS_A, which))
                .and_then(|f| f.children_named(NS_A, "font").find(|e| e.attr("script") == Some("Jpan")))
                .and_then(|e| e.attr("typeface"))
                .unwrap_or("")
                .to_string()
        };
        Theme {
            minor_ea: face("minorFont", "ea"),
            major_ea: face("majorFont", "ea"),
            minor_jpan: jpan("minorFont"),
            major_jpan: jpan("majorFont"),
            minor_latin: face("minorFont", "latin"),
            major_latin: face("majorFont", "latin"),
        }
    }
}

/// The parts a slide inherits from, parsed.
struct Context {
    layout: Option<Element>,
    master: Option<Element>,
    theme: Theme,
}

pub fn check_pptx_text(pkg: &Package, fonts: &Shared) -> Vec<Finding> {
    let default_style = pkg.xml("ppt/presentation.xml").and_then(Result::ok).and_then(|p| p.child(NS_P, "defaultTextStyle").cloned());
    let mut shapes = Vec::new();
    let mut findings = Vec::new();
    for (index, part) in slide_order(pkg).into_iter().enumerate() {
        let Some(Ok(slide)) = pkg.xml(&part) else { continue };
        let layout_part = pkg.related(&part, "slideLayout");
        let master_part = layout_part.as_deref().and_then(|l| pkg.related(l, "slideMaster"));
        let theme_part = master_part.as_deref().and_then(|m| pkg.related(m, "theme"));
        let parse = |p: Option<String>| p.and_then(|p| pkg.xml(&p)).and_then(Result::ok);
        let ctx = Context { layout: parse(layout_part), master: parse(master_part), theme: parse(theme_part).map(|t| Theme::read(&t)).unwrap_or_default() };
        let Some(tree) = slide.path(NS_P, &["cSld", "spTree"]) else { continue };
        let before = shapes.len();
        walk(tree, Transform::IDENTITY, &mut |sp, transform| {
            if let Some((shape, ja)) = text_shape(sp, transform, index + 1, &part, &ctx, default_style.as_ref(), fonts) {
                if let Some(message) = ja {
                    findings.push(Finding::new("warning", "ja-font-unset", Some(shape.section()), Some(&part), format!("{}: {message}", shape.label)));
                }
                shapes.push(shape);
            }
        });
        let section = format!("slide {}", index + 1);
        let mut unknown: BTreeMap<&str, usize> = BTreeMap::new();
        for shape in &shapes[before..] {
            for message in kinsoku_explicit(shape) {
                findings.push(Finding::new("info", "kinsoku-explicit", Some(section.clone()), Some(&part), format!("{}: {message}", shape.label)));
            }
            match &shape.model {
                Err(why) => *unknown.entry(why).or_default() += 1,
                Ok(model) => fit_findings(shape, model, &mut findings),
            }
        }
        if !unknown.is_empty() {
            let count: usize = unknown.values().sum();
            let why: Vec<String> = unknown.iter().map(|(why, n)| format!("{why} ({n})")).collect();
            findings.push(Finding::new(
                "info",
                "fit-unknown",
                Some(section),
                Some(&part),
                format!("{count} text shape(s) could not be judged for overflow without rendering: {}", why.join(", ")),
            ));
        }
    }
    findings.extend(font_findings(fonts, shapes.iter().flat_map(|s| s.fonts.iter().cloned())));
    findings
}

/// Fonts the deck names that this machine lacks or only an application carries. Their
/// fit is estimated (missing) or right for that application only (app-only), and a
/// renderer here substitutes them.
fn font_findings(fonts: &Shared, names: impl Iterator<Item = String>) -> Vec<Finding> {
    let found = crate::fonts::availability(fonts, names.collect::<BTreeSet<_>>());
    let list = |want: &dyn Fn(&Found) -> bool| found.iter().filter(|(_, f)| want(f)).map(|(n, _)| format!("\"{n}\"")).collect::<Vec<_>>();
    let mut out = Vec::new();
    let missing = list(&|f| *f == Found::Missing);
    if !missing.is_empty() {
        out.push(Finding::new(
            "info",
            "font-missing",
            None,
            None,
            format!("{} not on this machine: text set in them is fitted by estimate, and a render here substitutes them", missing.join(", ")),
        ));
    }
    let mut apps: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (n, f) in &found {
        if let Found::App(a) = f {
            apps.entry(a).or_default().push(format!("\"{n}\""));
        }
    }
    for (app, names) in apps {
        out.push(Finding::new(
            "info",
            "font-app-only",
            None,
            None,
            format!(
                "{} only inside {app} here: the fit is measured as {app} sets it, but other programs here (a LibreOffice render) substitute them",
                names.join(", ")
            ),
        ));
    }
    out
}

/// How a line's width was had, for a finding's message.
fn basis(line: &Line) -> String {
    let named: Vec<&str> = line.ea.iter().chain(line.latin.iter()).map(String::as_str).collect::<BTreeSet<_>>().into_iter().collect();
    match (line.measured, named.is_empty()) {
        (true, _) => format!("measured with {}", named.join(" / ")),
        (false, true) => "estimated: no font named".to_string(),
        (false, false) => format!("estimated: {} not measured here", named.join(" / ")),
    }
}

/// Last wrapped lines of at most this many characters are left alone.
const ORPHAN_CHARS: usize = 2;

/// Said of a finding that holds only where Japanese and Latin are spaced apart.
const BORDERLINE: &str =
    " — only where a renderer spaces Japanese and Latin apart (LibreOffice does); PowerPoint sets them side by side and keeps it on fewer lines";

fn fit_findings(shape: &TextShape, model: &Model, findings: &mut Vec<Finding>) {
    let emit = |findings: &mut Vec<Finding>, rule: &str, message: String, borderline: bool| {
        let (severity, tail) = if borderline { ("info", BORDERLINE) } else { ("warning", "") };
        findings.push(Finding::new(severity, rule, Some(shape.section()), Some(&shape.part), format!("{}: {message}{tail}", shape.label)));
    };
    let wrapped: Vec<&Line> = model.lines.iter().filter(|l| l.wrapped.len() > 1).collect();
    if model.wrap_sensitive {
        if let Some(first) = wrapped.first() {
            let needs = text_fit::width_em(&first.text, first.bold, first.latin.as_deref()) * first.size_pt / POINTS_PER_INCH;
            let needs = if first.measured { first.needs_in } else { needs };
            emit(
                findings,
                "unexpected-wrap",
                format!(
                    "\"{}\" needs {needs:.2}in but the text area is {:.2}in wide, so it wraps onto {} lines{} ({})",
                    excerpt(&first.text, 24),
                    model.text_area.w,
                    first.wrapped.len(),
                    if wrapped.len() > 1 { format!("; {} lines wrap in this shape", wrapped.len()) } else { String::new() },
                    basis(first)
                ),
                wrapped.iter().all(|l| l.borderline),
            );
        }
    } else {
        // A wrap may be meant; one that leaves a character or two alone is not. Only
        // measured widths say which characters fall to the last line.
        for line in wrapped.iter().filter(|l| l.measured) {
            let last = line.wrapped.last().map(|l| l.trim()).unwrap_or("");
            let count = last.chars().count();
            if count > 0 && count <= ORPHAN_CHARS && line.text.chars().count() > 2 * ORPHAN_CHARS {
                emit(
                    findings,
                    "orphan-wrap",
                    format!(
                        "\"{}\" wraps leaving \"{last}\" alone on line {} ({:.2}in of text in {:.2}in; {})",
                        excerpt(&line.text, 24),
                        line.wrapped.len(),
                        line.needs_in,
                        model.text_area.w,
                        basis(line)
                    ),
                    line.borderline,
                );
                break;
            }
        }
    }
    if !model.grows && model.required_in > allowance(model) + 0.005 {
        let count: usize = model.lines.iter().map(|l| l.wrapped.len()).sum();
        let borderline = model.lines.iter().any(|l| l.borderline) && model.required_tight_in <= allowance(model) + 0.005;
        emit(
            findings,
            "text-overflow",
            format!("{count} line(s) need {:.2}in but the text area is {:.2}in high, so text leaves the shape", model.required_in, model.text_area.h),
            borderline,
        );
    }
}

/// Height the text may take before it visibly leaves the box: the text area, the padding
/// on the side the anchor leaves free, and the last line's invisible leading.
pub fn allowance(model: &Model) -> f64 {
    let pad = match model.anchor {
        Anchor::Top => model.pad_bottom,
        Anchor::Bottom => model.pad_top,
        Anchor::Middle => 2.0 * model.pad_top.min(model.pad_bottom),
    };
    model.text_area.h + pad + LAST_LINE_SLACK_EM * model.max_size_pt / POINTS_PER_INCH
}

pub fn excerpt(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > max {
        format!("{}…", flat.chars().take(max).collect::<String>())
    } else {
        flat
    }
}

/// Lines a person broke before a character that may not start a line.
fn kinsoku_explicit(shape: &TextShape) -> Vec<String> {
    let mut out = Vec::new();
    for (i, line) in shape.text.split('\n').enumerate().skip(1) {
        if let Some(c) = line.chars().next().filter(|c| !c.is_ascii() && text_fit::no_line_start(*c)) {
            out.push(format!("line {} starts with \"{c}\" after a written line break", i + 1));
        }
    }
    out
}

/// How a group scales its children's sizes (`ext / chExt`, compounded through nesting).
#[derive(Debug, Clone, Copy)]
struct Transform {
    sx: f64,
    sy: f64,
    rotated: bool,
}

impl Transform {
    const IDENTITY: Transform = Transform { sx: 1.0, sy: 1.0, rotated: false };
}

/// The `cx`, `cy` of an `<a:ext>` or `<a:chExt>` child, EMU.
fn extent(xfrm: &Element, name: &str) -> Option<(f64, f64)> {
    let ext = xfrm.child(NS_A, name)?;
    let n = |a: &str| ext.attr(a).and_then(|v| v.parse::<f64>().ok());
    Some((n("cx")?, n("cy")?))
}

fn rotated(xfrm: &Element) -> bool {
    xfrm.attr("rot").and_then(|r| r.parse::<i64>().ok()).is_some_and(|r| r % 10_800_000 != 0)
}

fn walk(tree: &Element, transform: Transform, visit: &mut dyn FnMut(&Element, Transform)) {
    for child in &tree.children {
        if child.is(NS_P, "sp") {
            visit(child, transform);
        } else if child.is(NS_P, "grpSp") {
            let mut inner = transform;
            if let Some(xfrm) = child.path(NS_P, &["grpSpPr"]).and_then(|g| g.child(NS_A, "xfrm")) {
                inner.rotated |= rotated(xfrm);
                if let (Some((cx, cy)), Some((chcx, chcy))) = (extent(xfrm, "ext"), extent(xfrm, "chExt")) {
                    inner.sx *= if chcx > 0.0 { cx / chcx } else { 1.0 };
                    inner.sy *= if chcy > 0.0 { cy / chcy } else { 1.0 };
                }
            }
            walk(child, inner, visit);
        } else if child.is(NS_P, "graphicFrame") {
            visit(child, transform);
        }
    }
}

/// The placeholder a shape is: (type, idx). A missing type is `obj` (ST_PlaceholderType).
fn placeholder(sp: &Element) -> Option<(String, Option<String>)> {
    let ph = sp.path(NS_P, &["nvSpPr", "nvPr", "ph"])?;
    Some((ph.attr("type").unwrap_or("obj").to_string(), ph.attr("idx").map(str::to_string)))
}

fn is_title(kind: &str) -> bool {
    matches!(kind, "title" | "ctrTitle")
}

/// The placeholder shape of a layout or master this slide placeholder inherits from.
fn matching_placeholder<'a>(part: Option<&'a Element>, kind: &str, idx: Option<&str>, by_type_only: bool) -> Option<&'a Element> {
    let tree = part?.path(NS_P, &["cSld", "spTree"])?;
    let mut shapes = Vec::new();
    collect_sp(tree, &mut shapes);
    let normal = |k: &str| match k {
        "ctrTitle" => "title".to_string(),
        "subTitle" | "obj" => "body".to_string(),
        k => k.to_string(),
    };
    if !by_type_only {
        if let Some(idx) = idx {
            if let Some(found) = shapes.iter().find(|s| placeholder(s).is_some_and(|(_, i)| i.as_deref() == Some(idx))) {
                return Some(found);
            }
        }
    }
    shapes.into_iter().find(|s| placeholder(s).is_some_and(|(k, _)| normal(&k) == normal(kind)))
}

fn collect_sp<'a>(tree: &'a Element, out: &mut Vec<&'a Element>) {
    for child in &tree.children {
        if child.is(NS_P, "sp") {
            out.push(child);
        } else if child.is(NS_P, "grpSp") {
            collect_sp(child, out);
        }
    }
}

/// `lvlNpPr` of a list style for paragraph level `lvl` (0-based).
fn level(list: Option<&Element>, lvl: usize) -> Option<&Element> {
    list?.child(NS_A, &format!("lvl{}pPr", lvl + 1))
}

fn own_list(sp: &Element) -> Option<&Element> {
    sp.child(NS_P, "txBody").and_then(|b| b.child(NS_A, "lstStyle"))
}

/// The list-style levels a paragraph inherits from, nearest first, after its own
/// properties: the shape's list style, then (placeholders) the layout's and master's
/// placeholder and the master's text style, or (other shapes) the presentation default.
fn style_chain<'a>(sp: &'a Element, ctx: &'a Context, default_style: Option<&'a Element>, lvl: usize) -> Vec<&'a Element> {
    let mut chain = Vec::new();
    chain.extend(level(own_list(sp), lvl));
    match placeholder(sp) {
        Some((kind, idx)) => {
            chain.extend(level(matching_placeholder(ctx.layout.as_ref(), &kind, idx.as_deref(), false).and_then(own_list), lvl));
            chain.extend(level(matching_placeholder(ctx.master.as_ref(), &kind, None, true).and_then(own_list), lvl));
            let style = if is_title(&kind) {
                "titleStyle"
            } else if matches!(kind.as_str(), "dt" | "ftr" | "sldNum" | "hdr") {
                "otherStyle"
            } else {
                "bodyStyle"
            };
            chain.extend(level(ctx.master.as_ref().and_then(|m| m.path(NS_P, &["txStyles", style])), lvl));
        }
        None => chain.extend(level(default_style, lvl)),
    }
    chain
}

/// A run's text with its properties.
struct Run<'a> {
    text: String,
    rpr: Option<&'a Element>,
}

/// The paragraphs of a text body as runs, with `<a:br>` as a `\n` run.
fn paragraphs(body: &Element) -> Vec<(&Element, Vec<Run<'_>>)> {
    body.children_named(NS_A, "p")
        .map(|p| {
            let runs = p
                .children
                .iter()
                .filter_map(|c| match (c.ns.as_deref(), c.name.as_str()) {
                    (Some(NS_A), "r") | (Some(NS_A), "fld") => {
                        Some(Run { text: c.child(NS_A, "t").map(|t| t.text.clone()).unwrap_or_default(), rpr: c.child(NS_A, "rPr") })
                    }
                    (Some(NS_A), "br") => Some(Run { text: "\n".into(), rpr: c.child(NS_A, "rPr") }),
                    _ => None,
                })
                .collect();
            (p, runs)
        })
        .collect()
}

fn ppr_level(p: &Element) -> usize {
    p.child(NS_A, "pPr").and_then(|ppr| ppr.attr("lvl")).and_then(|l| l.parse::<usize>().ok()).unwrap_or(0).min(8)
}

/// A run property, from the run or the nearest level of its chain that sets it.
fn run_attr<'a>(rpr: Option<&'a Element>, chain: &[&'a Element], attr: &str) -> Option<&'a str> {
    rpr.and_then(|r| r.attr(attr)).or_else(|| chain.iter().find_map(|lvl| lvl.child(NS_A, "defRPr").and_then(|d| d.attr(attr))))
}

/// A run font slot (`latin`, `ea`) with a non-empty typeface, nearest first.
fn run_font<'a>(rpr: Option<&'a Element>, chain: &[&'a Element], slot: &str) -> Option<&'a str> {
    let face = |el: &'a Element| el.child(NS_A, slot).and_then(|f| f.attr("typeface")).filter(|t| !t.is_empty());
    rpr.and_then(face).or_else(|| chain.iter().find_map(|lvl| lvl.child(NS_A, "defRPr").and_then(face)))
}

fn truthy(v: Option<&str>) -> bool {
    matches!(v, Some("1") | Some("true"))
}

/// The East Asian font a Japanese run ends up with, or why it has none.
fn ea_font(rpr: Option<&Element>, chain: &[&Element], title: bool, theme: &Theme) -> Result<String, String> {
    let named = run_font(rpr, chain, "ea").unwrap_or(if title { "+mj-ea" } else { "+mn-ea" });
    let (face, jpan, which) = match named {
        "+mn-ea" => (&theme.minor_ea, &theme.minor_jpan, "minor"),
        "+mj-ea" => (&theme.major_ea, &theme.major_jpan, "major"),
        face => return Ok(face.to_string()),
    };
    if !face.is_empty() {
        return Ok(face.clone());
    }
    let lang = run_attr(rpr, chain, "lang").or_else(|| run_attr(rpr, chain, "altLang")).unwrap_or("");
    if !jpan.is_empty() && lang.to_ascii_lowercase().starts_with("ja") {
        return Ok(jpan.clone());
    }
    Err(if jpan.is_empty() {
        format!("the theme's {which} East Asian font is empty and no run, list style or master names one")
    } else {
        format!("the theme's {which} East Asian font is empty and the run's language is not Japanese, so its Japanese font \"{jpan}\" is not used")
    })
}

fn emu_attr(el: Option<&Element>, attr: &str) -> Option<f64> {
    el?.attr(attr)?.parse::<f64>().ok()
}

/// Line spacing as (multiplier, exact points) from a paragraph's properties.
fn spacing(ppr: Option<&Element>, chain: &[&Element], which: &str) -> Option<(Option<f64>, Option<f64>)> {
    let from = |p: &Element| {
        let s = p.child(NS_A, which)?;
        let pct = s.child(NS_A, "spcPct").and_then(|e| e.attr("val")).and_then(|v| v.trim_end_matches('%').parse::<f64>().ok()).map(|v| v / 100_000.0);
        let pts = s.child(NS_A, "spcPts").and_then(|e| e.attr("val")).and_then(|v| v.parse::<f64>().ok()).map(|v| v / 100.0);
        Some((pct, pts))
    };
    ppr.and_then(from).or_else(|| chain.iter().find_map(|l| from(l)))
}

/// Build one text shape and, when its Japanese runs have no East Asian font, why.
fn text_shape(
    sp: &Element,
    transform: Transform,
    slide: usize,
    part: &str,
    ctx: &Context,
    default_style: Option<&Element>,
    fonts: &Shared,
) -> Option<(TextShape, Option<String>)> {
    let nv = sp.child(NS_P, "nvSpPr").or_else(|| sp.child(NS_P, "nvGraphicFramePr"));
    let c_nv = nv.and_then(|n| n.child(NS_P, "cNvPr"));
    let label = format!("shape \"{}\" (id {})", c_nv.and_then(|c| c.attr("name")).unwrap_or(""), c_nv.and_then(|c| c.attr("id")).unwrap_or("?"));

    if sp.is(NS_P, "graphicFrame") {
        // Tables: cell text takes its style from the table style; only the font check runs.
        let mut text = String::new();
        let mut missing = None;
        for body in sp.descendants().into_iter().filter(|e| e.is(NS_A, "txBody")) {
            for (_, runs) in paragraphs(body) {
                for run in runs {
                    if run.text.chars().any(text_fit::is_japanese) && missing.is_none() {
                        missing = ea_font(run.rpr, &[], false, &ctx.theme).err();
                    }
                    text.push_str(&run.text);
                }
                text.push('\n');
            }
        }
        if text.trim().is_empty() {
            return None;
        }
        let shape = TextShape { slide, part: part.into(), label, text: text.trim_end().to_string(), model: Err("table"), fonts: Vec::new() };
        return Some((shape, missing.map(|m| format!("Japanese text in the table has no East Asian font: {m}"))));
    }

    let body = sp.child(NS_P, "txBody")?;
    let ph = placeholder(sp);
    let title = ph.as_ref().is_some_and(|(k, _)| is_title(k));
    let paras = paragraphs(body);
    let text = paras.iter().map(|(_, runs)| runs.iter().map(|r| r.text.as_str()).collect::<String>()).collect::<Vec<_>>().join("\n");
    if text.trim().is_empty() {
        return None;
    }

    let mut missing_ea: Option<String> = None;
    let mut named: BTreeSet<String> = BTreeSet::new();
    for (p, runs) in &paras {
        let chain = style_chain(sp, ctx, default_style, ppr_level(p));
        for run in runs.iter().filter(|r| !r.text.trim().is_empty()) {
            if run.text.chars().any(|c| !text_fit::is_fullwidth(c) && !c.is_whitespace()) {
                named.extend(latin_font(run.rpr, &chain, title, &ctx.theme));
            }
            if run.text.chars().any(text_fit::is_japanese) {
                match ea_font(run.rpr, &chain, title, &ctx.theme) {
                    Ok(face) => {
                        named.insert(face);
                    }
                    Err(why) => {
                        missing_ea.get_or_insert(why);
                    }
                }
            }
        }
    }
    let ja = missing_ea.map(|why| format!("Japanese text has no East Asian font ({why}); each viewer substitutes its own"));

    // A placeholder takes what it does not write from its layout's and master's.
    let inherited: Vec<&Element> = match &ph {
        Some((kind, idx)) => {
            [matching_placeholder(ctx.layout.as_ref(), kind, idx.as_deref(), false), matching_placeholder(ctx.master.as_ref(), kind, None, true)]
                .into_iter()
                .flatten()
                .collect()
        }
        None => Vec::new(),
    };
    let xfrm = std::iter::once(sp)
        .chain(inherited.iter().copied())
        .find_map(|s| s.child(NS_P, "spPr").and_then(|p| p.child(NS_A, "xfrm")).filter(|x| x.child(NS_A, "ext").is_some()));
    let rect = xfrm.and_then(|x| extent(x, "ext")).map(|(w, h)| Rect { w: w * transform.sx / EMU_PER_INCH, h: h * transform.sy / EMU_PER_INCH });
    let shape_ctx = ShapeCtx { sp, body, title, placeholder: ph.is_some(), inherited: &inherited, ctx, default_style, fonts };
    let model = model(&shape_ctx, &paras, xfrm, rect, transform);
    Some((TextShape { slide, part: part.into(), label, text, model, fonts: named.into_iter().collect() }, ja))
}

/// The Latin font a run is set in: its own, its list style's, else the theme's.
fn latin_font(rpr: Option<&Element>, chain: &[&Element], title: bool, theme: &Theme) -> Option<String> {
    let named = run_font(rpr, chain, "latin").unwrap_or(if title { "+mj-lt" } else { "+mn-lt" });
    let face = match named {
        "+mn-lt" => theme.minor_latin.clone(),
        "+mj-lt" => theme.major_latin.clone(),
        f => f.to_string(),
    };
    (!face.is_empty()).then_some(face)
}

/// One text shape and what it inherits.
struct ShapeCtx<'a> {
    sp: &'a Element,
    body: &'a Element,
    title: bool,
    placeholder: bool,
    /// The layout's and master's placeholder this one inherits from, nearest first.
    inherited: &'a [&'a Element],
    ctx: &'a Context,
    default_style: Option<&'a Element>,
    fonts: &'a Shared,
}

/// How the renderer fits text to the box.
#[derive(Clone, Copy, PartialEq)]
enum Fit {
    Fixed,
    /// `spAutoFit`: the box grows.
    Grows,
    /// `normAutofit`: the renderer shrinks text that overflows, by these factors once it has.
    Shrinks {
        font_scale: f64,
        line_reduction: f64,
    },
}

fn model(sc: &ShapeCtx, paras: &[(&Element, Vec<Run<'_>>)], xfrm: Option<&Element>, rect: Option<Rect>, transform: Transform) -> Result<Model, &'static str> {
    let rect = rect.ok_or(if sc.placeholder { "placeholder without a size on it, its layout or its master" } else { "no size on the shape" })?;
    if transform.rotated || xfrm.is_some_and(rotated) {
        return Err("rotated");
    }
    // bodyPr: the shape's, then (placeholders) the layout's and the master's.
    let body_prs: Vec<&Element> = std::iter::once(sc.body.child(NS_A, "bodyPr"))
        .chain(sc.inherited.iter().map(|s| s.child(NS_P, "txBody").and_then(|b| b.child(NS_A, "bodyPr"))))
        .flatten()
        .collect();
    let bp = |attr: &str| body_prs.iter().find_map(|b| b.attr(attr));
    if bp("vert").is_some_and(|v| v != "horz") {
        return Err("vertical text");
    }
    if bp("wrap") == Some("none") {
        return Err("no wrapping (wrap=\"none\")");
    }
    if bp("numCol").and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n > 1) {
        return Err("multi-column text");
    }
    let fit = body_prs
        .iter()
        .find_map(|b| {
            if let Some(n) = b.child(NS_A, "normAutofit") {
                let pct = |a: &str| n.attr(a).and_then(|v| v.parse::<f64>().ok()).map(|v| v / 100_000.0);
                Some(Fit::Shrinks { font_scale: pct("fontScale").unwrap_or(1.0), line_reduction: pct("lnSpcReduction").unwrap_or(0.0) })
            } else if b.child(NS_A, "spAutoFit").is_some() {
                Some(Fit::Grows)
            } else if b.child(NS_A, "noAutofit").is_some() {
                Some(Fit::Fixed)
            } else {
                None
            }
        })
        .unwrap_or(Fit::Fixed);
    let sppr = std::iter::once(sc.sp).chain(sc.inherited.iter().copied()).filter_map(|s| s.child(NS_P, "spPr"));
    let sppr: Vec<&Element> = sppr.collect();
    if sppr.first().and_then(|s| s.child(NS_A, "custGeom")).is_some() {
        return Err("custom geometry");
    }
    let geom = sppr.iter().find_map(|s| s.child(NS_A, "prstGeom"));
    let preset = geom.and_then(|g| g.attr("prst")).unwrap_or("rect");
    let adj = geom
        .and_then(|g| g.child(NS_A, "avLst"))
        .and_then(|l| l.children_named(NS_A, "gd").find(|g| matches!(g.attr("name"), Some("adj") | Some("adj1"))))
        .and_then(|g| g.attr("fmla"))
        .and_then(|f| f.strip_prefix("val "))
        .and_then(|v| v.trim().parse::<f64>().ok());
    let shape_insets = text_fit::preset_insets(preset, rect.w, rect.h, adj).ok_or("a preset shape the model does not know")?;
    let inset = |attr: &str, i: usize| bp(attr).and_then(|v| v.parse::<f64>().ok()).unwrap_or(DEFAULT_INSETS_EMU[i]) / EMU_PER_INCH;
    let body_insets = [inset("tIns", 0), inset("rIns", 1), inset("bIns", 2), inset("lIns", 3)];
    let anchor = match bp("anchor") {
        Some("ctr") => Anchor::Middle,
        Some("b") => Anchor::Bottom,
        _ => Anchor::Top,
    };
    let (font_scale, line_reduction) = match fit {
        Fit::Shrinks { font_scale, line_reduction } => (font_scale, line_reduction),
        _ => (1.0, 0.0),
    };

    let mut lines = Vec::new();
    let mut required_pt = 0.0;
    let mut tight_pt = 0.0;
    let mut authored_pt = 0.0;
    let mut align_sensitive = false;
    let mut margin_in: f64 = 0.0;
    let count = paras.len();
    for (i, (p, runs)) in paras.iter().enumerate() {
        let chain = style_chain(sc.sp, sc.ctx, sc.default_style, ppr_level(p));
        let ppr = p.child(NS_A, "pPr");
        let algn = ppr.and_then(|x| x.attr("algn")).or_else(|| chain.iter().find_map(|l| l.attr("algn")));
        align_sensitive |= matches!(algn, Some("ctr") | Some("r"));
        let mar_l = emu_attr(ppr, "marL").or_else(|| chain.iter().find_map(|l| emu_attr(Some(l), "marL"))).unwrap_or(0.0) / EMU_PER_INCH;
        margin_in = margin_in.max(mar_l);
        // Size: the run's own or the shape's list style; a placeholder's also from its
        // layout and master (that is where a title's size is). Never the presentation's
        // default for other shapes.
        let own = level(own_list(sc.sp), ppr_level(p));
        let own_chain: Vec<&Element> = if sc.placeholder { chain.clone() } else { own.into_iter().collect() };
        let size_of = |rpr: Option<&Element>| run_attr(rpr, &own_chain, "sz").and_then(|s| s.parse::<f64>().ok()).map(|s| s / 100.0 * font_scale);
        let (pct, exact) = spacing(ppr, &chain, "lnSpc").unwrap_or((Some(1.0), None));
        let pct = pct.map(|p| (p - line_reduction).max(0.1));
        let gap = |which: &str, size: f64| match spacing(ppr, &chain, which) {
            Some((_, Some(pts))) => pts,
            Some((Some(pct), None)) => pct * size,
            _ => 0.0,
        };
        // Split the paragraph's runs into written lines at <a:br>.
        let mut segments: Vec<Vec<&Run>> = vec![Vec::new()];
        for run in runs {
            if run.text == "\n" {
                segments.push(Vec::new());
            } else {
                segments.last_mut().expect("one segment").push(run);
            }
        }
        let end_size = size_of(p.child(NS_A, "endParaRPr"));
        let mut first_size = None;
        for segment in segments {
            let text: String = segment.iter().map(|r| r.text.as_str()).collect();
            let with_text: Vec<&&Run> = segment.iter().filter(|r| !r.text.is_empty()).collect();
            let size = if with_text.is_empty() {
                end_size.ok_or("an empty line's font size is inherited")?
            } else {
                with_text.iter().map(|r| size_of(r.rpr)).try_fold(0.0f64, |m, s| s.map(|s| m.max(s))).ok_or("font size inherited from the layout or master")?
            };
            first_size.get_or_insert(size);
            let bold = with_text.iter().any(|r| truthy(run_attr(r.rpr, &chain, "b")));
            let first_rpr = with_text.first().and_then(|r| r.rpr);
            let latin = latin_font(first_rpr, &chain, sc.title, &sc.ctx.theme);
            let ea = ea_font(first_rpr, &chain, sc.title, &sc.ctx.theme).ok();
            let latin_face = latin.as_deref().and_then(|n| sc.fonts.face(n, bold));
            let ea_face = ea.as_deref().and_then(|n| sc.fonts.face(n, bold));
            let faces = Faces { latin: latin_face.as_ref().map(|f| f as &dyn Glyphs), ea: ea_face.as_ref().map(|f| f as &dyn Glyphs), no_autospace: false };
            let line_pt = exact.unwrap_or(size * LINE_FACTOR * pct.unwrap_or(1.0));
            let area_w = rect.w - shape_insets[1] - shape_insets[3] - body_insets[1] - body_insets[3] - mar_l;
            let wrapped = text_fit::wrap_with(&text, area_w.max(0.01) * POINTS_PER_INCH / size, bold, latin.as_deref(), faces);
            let measured = !text.trim().is_empty() && faces.measures(&text);
            let tight = Faces { no_autospace: true, ..faces };
            let borderline = measured && text_fit::wrap_with(&text, area_w.max(0.01) * POINTS_PER_INCH / size, bold, latin.as_deref(), tight) != wrapped;
            let needs_in = text_fit::width_em_with(&text, bold, latin.as_deref(), faces) * size / POINTS_PER_INCH;
            required_pt += line_pt * wrapped.len() as f64;
            tight_pt += line_pt
                * if borderline {
                    text_fit::wrap_with(&text, area_w.max(0.01) * POINTS_PER_INCH / size, bold, latin.as_deref(), tight).len()
                } else {
                    wrapped.len()
                } as f64;
            authored_pt += line_pt;
            lines.push(Line { text, size_pt: size, bold, latin, ea, measured, needs_in, borderline, line_in: line_pt / POINTS_PER_INCH, wrapped });
        }
        let size = first_size.unwrap_or(0.0);
        let (before, after) = (if i > 0 { gap("spcBef", size) } else { 0.0 }, if i + 1 < count { gap("spcAft", size) } else { 0.0 });
        required_pt += before + after;
        tight_pt += before + after;
        authored_pt += before + after;
    }
    let text_area = Rect {
        w: (rect.w - shape_insets[1] - shape_insets[3] - body_insets[1] - body_insets[3] - margin_in).max(0.01),
        h: (rect.h - shape_insets[0] - shape_insets[2] - body_insets[0] - body_insets[2]).max(0.01),
    };
    let max_size_pt = lines.iter().map(|l| l.size_pt).fold(0.0, f64::max);
    let line_in = lines.iter().map(|l| l.line_in).fold(0.0, f64::max);
    let slack = LAST_LINE_SLACK_EM * max_size_pt / POINTS_PER_INCH;
    let room_for_wrap = text_area.h + slack + 1e-6 >= authored_pt / POINTS_PER_INCH + line_in;
    // One written line set centred or right is a label: it is meant to stay one line.
    // Several written lines, or left-aligned text with room below, may wrap.
    let label = lines.len() == 1 && align_sensitive;
    let model = Model {
        lines,
        text_area,
        pad_top: shape_insets[0] + body_insets[0],
        pad_bottom: shape_insets[2] + body_insets[2],
        anchor,
        required_in: required_pt / POINTS_PER_INCH,
        required_tight_in: tight_pt / POINTS_PER_INCH,
        wrap_sensitive: label || !room_for_wrap,
        grows: fit == Fit::Grows,
        max_size_pt,
    };
    // Shrinking text that overflows changes the sizes and the wraps: no longer judged.
    if matches!(fit, Fit::Shrinks { .. }) && model.required_in > allowance(&model) + 0.005 {
        return Err("autofit (the renderer shrinks the text)");
    }
    Ok(model)
}
