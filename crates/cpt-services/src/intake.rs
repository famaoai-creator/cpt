//! Extract bounded item lists and propose routing. The host authorizes delivery.
use serde::Deserialize;
use serde_json::Value;
/// The most items one poll takes from one source.
pub const ITEMS_LIMIT: usize = 500;
/// `[[intake.<name>.route]]`: items whose `field` contains one of `any` (without case) go
/// to compartment `to`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route<C> {
    pub to: C,
    pub field: String,
    /// Texts the field contains (without case). The field is often written by whoever
    /// sent the item: prefer `domains` for addresses.
    #[serde(default)]
    pub any: Vec<String>,
    /// Mail domains: the field's address (the one in `<...>` when there is one) is at one
    /// of them or below (`a.example` takes `x@a.example` and `x@mail.a.example`, not
    /// `x@a.example.evil.test` or a display name).
    #[serde(default)]
    pub domains: Vec<String>,
}

/// A JSON pointer as written (`id` is `/id`).
fn pointer(p: &str) -> String {
    if p.is_empty() || p.starts_with('/') {
        p.to_owned()
    } else {
        format!("/{p}")
    }
}

/// The text of `v` for an id or a route: a string, a number, or the strings of a list.
/// Not an object: joining its values would let one field (a display name) speak for
/// another (the address).
fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Array(a) => Some(a.iter().filter(|x| !x.is_object()).filter_map(text).collect::<Vec<_>>().join(" ")),
        _ => None,
    }
}

/// The mail addresses of a field: those in `<...>` when there are some (the display name
/// is the sender's to write), else every `local@domain` word.
pub fn addresses(t: &str) -> Vec<String> {
    let bracketed: Vec<&str> = t.split('<').skip(1).filter_map(|r| r.split_once('>').map(|(a, _)| a)).collect();
    let words: Vec<&str> = if bracketed.is_empty() { t.split(|c: char| c.is_whitespace() || ",;\"'()".contains(c)).collect() } else { bracketed };
    words
        .into_iter()
        .filter_map(|w| {
            let (local, domain) = w.trim().rsplit_once('@')?;
            let ok = |s: &str, extra: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c));
            (ok(local, ".+-_") && ok(domain, ".-") && domain.contains('.')).then(|| format!("{local}@{}", domain.to_lowercase()))
        })
        .collect()
}

fn at_domain(address: &str, domain: &str) -> bool {
    let d = domain.trim().trim_start_matches('@').to_lowercase();
    let Some((_, host)) = address.rsplit_once('@') else { return false };
    !d.is_empty() && (host == d || host.ends_with(&format!(".{d}")))
}

/// The compartment an item goes to by `routes`: `Ok(None)` stays; `Err(targets)` when
/// routes of several compartments match (it stays too).
pub fn route_of<C: Clone + PartialEq>(routes: &[Route<C>], item: &Value) -> Result<Option<C>, Vec<C>> {
    let mut hit: Vec<C> = Vec::new();
    for r in routes {
        let Some(value) = item.pointer(&pointer(&r.field)).and_then(text) else { continue };
        let by_text = r.any.iter().map(|a| a.trim().to_lowercase()).any(|a| !a.is_empty() && value.to_lowercase().contains(&a));
        let by_domain = addresses(&value).iter().any(|a| r.domains.iter().any(|d| at_domain(a, d)));
        if (by_text || by_domain) && !hit.contains(&r.to) {
            hit.push(r.to.clone());
        }
    }
    match hit.len() {
        0 => Ok(None),
        1 => Ok(hit.pop()),
        _ => Err(hit),
    }
}

/// The items of a tool's answer at `items`, with their ids.
pub fn items_of(answer: &Value, items: &str, id: &str) -> Result<(Vec<(String, Value)>, usize), String> {
    // An empty answer (`{}`) is how some tools say nothing matched: no items, not an error.
    // Any other answer without the list is one cpt cannot read.
    if answer.as_object().is_some_and(|o| o.is_empty()) {
        return Ok((Vec::new(), 0));
    }
    let list = answer.pointer(&pointer(items)).and_then(Value::as_array).ok_or_else(|| format!("the answer has no list at {items:?}"))?;
    let mut out = Vec::new();
    let mut no_id = 0;
    for v in list.iter().take(ITEMS_LIMIT) {
        match v.pointer(&pointer(id)).and_then(text).filter(|s| !s.is_empty()) {
            Some(i) => out.push((i, v.clone())),
            None => no_id += 1,
        }
    }
    Ok((out, no_id))
}
