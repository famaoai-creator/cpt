//! A small namespace-resolved element tree for the package checks.
//!
//! The checks look at element and attribute names by namespace, not by prefix: a
//! producer may bind DrawingML to any prefix, and a check that matched `a:` would pass
//! such a file without looking. The tree is bounded (elements, depth) because parts come
//! from the file being checked. DTDs are refused: OOXML has none, and refusing them
//! leaves no entity expansion to bound.

use quick_xml::events::Event;
use quick_xml::name::ResolveResult;

pub const NS_P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
pub const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const NS_PKG_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub const NS_CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

/// Elements per part: a slide with this many is not a slide anyone checks by hand.
const MAX_ELEMENTS: usize = 2_000_000;
/// Nesting depth: recursion over the tree must not exhaust the stack.
const MAX_DEPTH: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr {
    pub ns: Option<String>,
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Default)]
pub struct Element {
    pub ns: Option<String>,
    pub name: String,
    pub attrs: Vec<Attr>,
    pub children: Vec<Element>,
    /// Character data directly inside this element, entity references resolved.
    pub text: String,
}

impl Element {
    pub fn is(&self, ns: &str, name: &str) -> bool {
        self.name == name && self.ns.as_deref() == Some(ns)
    }

    /// The value of an unqualified attribute (OOXML's plain attributes have no namespace).
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.ns.is_none() && a.name == name).map(|a| a.value.as_str())
    }

    pub fn child(&self, ns: &str, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.is(ns, name))
    }

    pub fn children_named<'a>(&'a self, ns: &'a str, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.is(ns, name))
    }

    /// The first element at this path of child names in one namespace.
    pub fn path(&self, ns: &str, names: &[&str]) -> Option<&Element> {
        names.iter().try_fold(self, |el, name| el.child(ns, name))
    }

    /// Every element of the subtree, this one first, depth first.
    pub fn descendants(&self) -> Vec<&Element> {
        let mut out = Vec::new();
        let mut stack = vec![self];
        while let Some(el) = stack.pop() {
            out.push(el);
            stack.extend(el.children.iter().rev());
        }
        out
    }
}

/// Parse one XML part. Errors name what was wrong; the caller adds the part name.
pub fn parse(bytes: &[u8]) -> Result<Element, String> {
    let text = std::str::from_utf8(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)).map_err(|_| "not UTF-8 XML".to_string())?;
    let mut reader = quick_xml::reader::NsReader::from_str(text);
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let mut count = 0usize;
    loop {
        let at = reader.buffer_position();
        let (resolved, event) = reader.read_resolved_event().map_err(|e| format!("malformed XML after byte {at}: {e}"))?;
        let ns = match resolved {
            ResolveResult::Bound(ns) => Some(ns.as_ref().to_string()),
            ResolveResult::Unbound => None,
            ResolveResult::Unknown(prefix) => return Err(format!("undeclared namespace prefix {:?}", prefix)),
        };
        match event {
            Event::Start(start) | Event::Empty(start) if root.is_some() => {
                let _ = start;
                return Err("content after the root element".into());
            }
            Event::Start(ref start) | Event::Empty(ref start) => {
                count += 1;
                if count > MAX_ELEMENTS {
                    return Err(format!("more than {MAX_ELEMENTS} elements"));
                }
                if stack.len() >= MAX_DEPTH {
                    return Err(format!("elements nested deeper than {MAX_DEPTH}"));
                }
                let mut el = Element { ns, name: start.local_name().as_ref().to_string(), ..Element::default() };
                for attr in start.attributes() {
                    let attr = attr.map_err(|e| format!("malformed attribute: {e}"))?;
                    let key = attr.key;
                    if key.as_ref() == "xmlns" || key.as_ref().starts_with("xmlns:") {
                        continue;
                    }
                    let (resolved, local) = reader.resolver().resolve_attribute(key);
                    let ans = match resolved {
                        ResolveResult::Bound(ns) => Some(ns.as_ref().to_string()),
                        ResolveResult::Unbound => None,
                        ResolveResult::Unknown(prefix) => return Err(format!("undeclared namespace prefix {:?}", prefix)),
                    };
                    let value = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0).map_err(|e| format!("malformed attribute value: {e}"))?.into_owned();
                    el.attrs.push(Attr { ns: ans, name: local.as_ref().to_string(), value });
                }
                if matches!(event, Event::Start(_)) {
                    stack.push(el);
                } else {
                    close(el, &mut stack, &mut root);
                }
            }
            Event::End(_) => {
                let el = stack.pop().ok_or("unbalanced end tag")?;
                close(el, &mut stack, &mut root);
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml_content(quick_xml::XmlVersion::Implicit1_0));
                }
            }
            Event::CData(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml_content(quick_xml::XmlVersion::Implicit1_0));
                }
            }
            Event::GeneralRef(r) => {
                let resolved = match r.resolve_char_ref().map_err(|e| format!("bad character reference: {e}"))? {
                    Some(c) => c.to_string(),
                    None => {
                        let name = r.xml_content(quick_xml::XmlVersion::Implicit1_0).into_owned();
                        quick_xml::escape::resolve_predefined_entity(&name).ok_or_else(|| format!("undefined entity &{name};"))?.to_string()
                    }
                };
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&resolved);
                }
            }
            Event::DocType(_) => return Err("a DTD is not allowed in an OOXML part".into()),
            Event::Eof => break,
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) => {}
        }
    }
    if !stack.is_empty() {
        return Err("unclosed element at end of part".into());
    }
    root.ok_or_else(|| "no root element".into())
}

fn close(el: Element, stack: &mut [Element], root: &mut Option<Element>) {
    match stack.last_mut() {
        Some(parent) => parent.children.push(el),
        None => *root = Some(el),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_resolve_by_namespace_not_by_prefix() {
        let xml = br#"<?xml version="1.0"?><x:sld xmlns:x="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:q="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><d:t q:id="rId1" sz="1800">A&amp;B&#x3042;</d:t></x:sld>"#;
        let root = parse(xml).unwrap();
        assert!(root.is(NS_P, "sld"));
        let t = &root.children[0];
        assert!(t.is(NS_A, "t"));
        assert_eq!(t.text, "A&Bあ");
        assert_eq!(t.attr("sz"), Some("1800"));
        assert_eq!(t.attr("id"), None, "a namespaced attribute is not a plain one");
        assert!(t.attrs.iter().any(|a| a.ns.as_deref() == Some(NS_R) && a.value == "rId1"));
    }

    #[test]
    fn dtds_unbalanced_tags_and_undeclared_prefixes_are_errors() {
        assert!(parse(b"<!DOCTYPE x [<!ENTITY a \"b\">]><x>&a;</x>").unwrap_err().contains("DTD"));
        assert!(parse(b"<x><y></x>").is_err());
        assert!(parse(b"<p:x/>").unwrap_err().contains("undeclared"));
        assert!(parse(b"<x/><y/>").is_err());
        let deep = format!("{}{}", "<a>".repeat(MAX_DEPTH + 1), "</a>".repeat(MAX_DEPTH + 1));
        assert!(parse(deep.as_bytes()).unwrap_err().contains("deeper"));
    }
}
