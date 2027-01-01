//! One implementation of two operations on TOML text cpt manages (a compartment's label,
//! the operator's governed files): merging a fragment into a document, and removing named
//! parts of it. The same semantics decide whether a file already says what a fragment asks
//! ([`says`], as `cpt kit status` answers it), so a merge and the check never drift apart.
//!
//! The merge is add-only, idempotent, and never overwrites:
//!
//! * a scalar the document does not have is set; one it has with the same value is already
//!   there; one it has with a different value is a **conflict**, reported and left as it is
//!   (what a person customized is never silently narrowed back);
//! * the `allow` array is united (missing entries appended in the fragment's order); any other
//!   array of scalars is one value, as [`says`] compares it (`args` is ordered, and `write`
//!   says exactly what it says): a different one is a conflict and is left as it is;
//! * a table is merged key by key, a missing one inserted whole, keeping the fragment's
//!   own comments;
//! * an array of tables gains the elements it does not already have: an element that is
//!   there apart from what only narrows (keys the person may add, [`NARROWING`]) covers
//!   the asking one — a rule the person narrowed is not doubled by a kit asking it bare.
//!
//! What of the fragment the result still does not say is the edit's conflicts ([`edit`]):
//! the person resolves those; nothing is decided for them.

use serde::{Deserialize, Serialize};

/// The largest fragment or document a merge reads, as for the operator's files
/// ([`crate::ext::MAX_CONFIG_TEXT`]).
pub const MAX_MERGE_TEXT: usize = crate::ext::MAX_CONFIG_TEXT;
/// At most this many removals one edit names.
pub const MAX_REMOVALS: usize = 256;
/// At most this deep a removal's path or the merge's recursion goes (a guard against a
/// fragment nesting without end, not a limit anyone configures).
pub const MAX_DEPTH: usize = 32;

/// One part an edit removes: the key at `path` whole, or one `entry` of the array there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Removal {
    pub path: Vec<String>,
    #[serde(default)]
    pub entry: Option<String>,
}

/// A key where the document already says something different from the fragment: the merge
/// left it as it is, and it is the person's to resolve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// The key's place, dotted (`role.writer.shell`); for a whole table or array, its own place.
    pub path: String,
    /// What the document has there, rendered (`""` when it has nothing).
    pub existing: String,
    /// What the fragment asks, rendered.
    pub requested: String,
}

/// What an edit did.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// The document's text after the edit.
    pub text: String,
    /// Whether it differs from what it was.
    pub changed: bool,
    /// Where the merge added (a whole subtree's own place, or the leaf array it extended).
    pub added: Vec<String>,
    /// What the removals took away, as named (nothing when there was nothing to take).
    pub removed: Vec<String>,
    /// What of the fragment the result still does not say.
    pub conflicts: Vec<Conflict>,
}

/// What a person may add to a requested rule and still have it count: keys that only narrow
/// it. Anything else added makes it a different rule.
pub const NARROWING: &[&str] = &["keys", "key_record", "windows", "daily", "sample", "hours", "note", "id", "shadow_agreed", "via"];

/// Whether `have` already says everything `want` says: tables key by key, arrays of tables
/// element by element (each wanted element in `have`, with nothing added to it but what
/// narrows), the `allow` array entry-wise, other values equal.
pub fn says(have: &toml::Value, want: &toml::Value) -> bool {
    divergences_at(have, want, "").is_empty()
}

fn dotted(base: &str, key: &str) -> String {
    if base.is_empty() {
        key.to_owned()
    } else {
        format!("{base}.{key}")
    }
}

fn render(v: &toml::Value) -> String {
    match v {
        // Neither kind serializes as a document root; arrays render inline, tables compactly.
        toml::Value::Array(items) => format!("[{}]", items.iter().map(render).collect::<Vec<_>>().join(", ")),
        toml::Value::Table(_) => toml::to_string(v).unwrap_or_default().trim().replace('\n', " "),
        other => other.to_string(),
    }
}

/// The places of `want` `have` does not say, each with what is there and what is asked.
/// `path` is where the comparison started ("" for a whole document).
pub fn divergences(have: &toml::Value, want: &toml::Value) -> Vec<Conflict> {
    divergences_at(have, want, "")
}

fn divergences_at(have: &toml::Value, want: &toml::Value, path: &str) -> Vec<Conflict> {
    let mut out = Vec::new();
    match (have, want) {
        (toml::Value::Table(h), toml::Value::Table(w)) => {
            for (k, v) in w {
                let here = dotted(path, k);
                match h.get(k) {
                    Some(x) => {
                        if k == "allow" {
                            // The allow array says it entry by entry: extra entries narrow nothing.
                            if let (toml::Value::Array(h), toml::Value::Array(w)) = (x, v) {
                                let missing: Vec<&toml::Value> = w.iter().filter(|n| !h.contains(n)).collect();
                                if !missing.is_empty() {
                                    out.push(Conflict { path: here, existing: render(x), requested: render(v) });
                                }
                                continue;
                            }
                        }
                        out.extend(divergences_at(x, v, &here));
                    }
                    None => out.extend(missing_leaves(v, &here)),
                }
            }
        }
        (toml::Value::Array(h), toml::Value::Array(w)) if w.iter().all(toml::Value::is_table) => {
            for v in w {
                if !h.iter().any(|x| covers(x, v)) {
                    out.push(Conflict { path: path.to_owned(), existing: render(have), requested: render(want) });
                    break;
                }
            }
        }
        _ => {
            if have != want {
                out.push(Conflict { path: path.to_owned(), existing: render(have), requested: render(want) });
            }
        }
    }
    out
}

/// The leaves of `v` (a table the document has nothing of), each a conflict at its place.
fn missing_leaves(v: &toml::Value, path: &str) -> Vec<Conflict> {
    match v {
        toml::Value::Table(t) if !t.is_empty() => t.iter().flat_map(|(k, x)| missing_leaves(x, &dotted(path, k))).collect(),
        other => vec![Conflict { path: path.to_owned(), existing: String::new(), requested: render(other) }],
    }
}

/// Whether two values are the same TOML value (toml_edit's `Value` carries formatting and
/// has no `PartialEq`; what counts is the value, not how it is spaced).
fn value_eq(a: &toml_edit::Value, b: &toml_edit::Value) -> bool {
    use toml_edit::Value;
    match (a, b) {
        (Value::String(x), Value::String(y)) => x.value() == y.value(),
        (Value::Integer(x), Value::Integer(y)) => x.value() == y.value(),
        (Value::Float(x), Value::Float(y)) => x.value().to_bits() == y.value().to_bits(),
        (Value::Boolean(x), Value::Boolean(y)) => x.value() == y.value(),
        (Value::Datetime(x), Value::Datetime(y)) => x.value() == y.value(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| value_eq(a, b)),
        (Value::InlineTable(x), Value::InlineTable(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| value_eq(v, w))),
        _ => false,
    }
}

/// Whether the element `have` of an array of tables covers what the element `want` asks:
/// nothing of the wanted missing or different, and nothing added to it but what narrows. The
/// tools of a rule are a set: the same ones in another order are the same rule.
fn covers(have: &toml::Value, want: &toml::Value) -> bool {
    let (toml::Value::Table(h), toml::Value::Table(w)) = (have, want) else { return divergences_at(have, want, "").is_empty() };
    let set = |t: &toml::Table| {
        let mut t = t.clone();
        if let Some(toml::Value::Array(tools)) = t.get_mut("tools").filter(|_| t_is_rule(h)) {
            tools.sort_by_key(|x| x.as_str().map(str::to_owned));
        }
        toml::Value::Table(t)
    };
    divergences_at(&set(h), &set(w), "").is_empty() && h.keys().all(|k| w.contains_key(k) || NARROWING.contains(&k.as_str()))
}

/// A rule of the policy (`[[rule]]` says which decision it is for).
fn t_is_rule(t: &toml::Table) -> bool {
    t.contains_key("decision")
}

/// [`covers`], for elements of a document being edited. Merge dedups by the same rule, so a rule the
/// person narrowed is not doubled by a kit asking it bare — and merging never adds what the
/// document already says.
fn element_covers(have: &toml_edit::Table, want: &toml_edit::Table) -> bool {
    let (Ok(h), Ok(w)) = (toml_value_of(have), toml_value_of(want)) else { return false };
    covers(&h, &w)
}

/// A table as a semantic TOML value (for the coverage comparison; rendering loses the
/// formatting, which does not matter here). Rendered as a document of its own: a table's own
/// `to_string` leaves its sub-tables out.
fn toml_value_of(t: &toml_edit::Table) -> Result<toml::Value, String> {
    let mut root = t.clone();
    root.decor_mut().clear();
    toml::from_str(&toml_edit::DocumentMut::from(root).to_string()).map_err(|e| e.to_string())
}

/// The last place a table of `t` is printed at (toml_edit prints tables by position).
fn last_position(t: &toml_edit::Table) -> isize {
    let mut last = t.position().unwrap_or(0);
    for (_, item) in t.iter() {
        match item {
            toml_edit::Item::Table(x) => last = last.max(last_position(x)),
            toml_edit::Item::ArrayOfTables(a) => last = a.iter().map(last_position).fold(last, isize::max),
            _ => {}
        }
    }
    last
}

/// Move every table of `t` `by` places on, keeping their order: a fragment's tables are then
/// printed after all of the document's, so none comes between an element of an array of
/// tables and that element's sub-tables (which would hand them to the new element).
fn shift_positions(t: &mut toml_edit::Table, by: isize) {
    if let Some(p) = t.position() {
        t.set_position(Some(p + by));
    }
    for (_, item) in t.iter_mut() {
        match item {
            toml_edit::Item::Table(x) => shift_positions(x, by),
            toml_edit::Item::ArrayOfTables(a) => a.iter_mut().for_each(|x| shift_positions(x, by)),
            _ => {}
        }
    }
}

/// The same for a value that is an inline table.
fn inline_covers(have: &toml_edit::InlineTable, want: &toml_edit::InlineTable) -> bool {
    let mut h = toml_edit::Table::new();
    for (k, v) in have.iter() {
        h.insert(k, toml_edit::Item::Value(v.clone()));
    }
    let mut w = toml_edit::Table::new();
    for (k, v) in want.iter() {
        w.insert(k, toml_edit::Item::Value(v.clone()));
    }
    element_covers(&h, &w)
}

/// Edit `doc`: first take away what `removals` name, then merge `fragment` (TOML text) into
/// it, and say what of the fragment the result still does not say. The removals go first so
/// removing a key and merging it back in one edit is a replacement.
pub fn edit(doc: &str, fragment: Option<&str>, removals: &[Removal]) -> Result<Outcome, String> {
    if removals.len() > MAX_REMOVALS {
        return Err(format!("an edit removes at most {MAX_REMOVALS} parts; this one names {}", removals.len()));
    }
    if doc.len() > MAX_MERGE_TEXT {
        return Err(format!("the document is larger than {} MiB, the most a merge reads", MAX_MERGE_TEXT >> 20));
    }
    let mut document: toml_edit::DocumentMut = doc.parse().map_err(|e| format!("the document is not TOML: {e}"))?;
    let mut removed = Vec::new();
    for r in removals {
        if r.path.is_empty() || r.path.len() > MAX_DEPTH || r.path.iter().any(|s| s.is_empty()) {
            return Err("a removal's path is 1 to 32 key names".into());
        }
        if remove(&mut document, r) {
            removed.push(match &r.entry {
                Some(entry) => format!("{}:{entry}", r.path.join(".")),
                None => r.path.join("."),
            });
        }
    }
    let mut added = Vec::new();
    if let Some(fragment) = fragment {
        if fragment.len() > MAX_MERGE_TEXT {
            return Err(format!("the fragment is larger than {} MiB, the most a merge reads", MAX_MERGE_TEXT >> 20));
        }
        let mut frag: toml_edit::DocumentMut = fragment.parse().map_err(|e| format!("the fragment is not TOML: {e}"))?;
        shift_positions(frag.as_table_mut(), last_position(document.as_table()) + 1);
        merge_tables(document.as_table_mut(), frag.as_table(), "", &mut added, 0)?;
    }
    // Nothing added and nothing taken: the text as it was, not as toml_edit would print it
    // (line endings, a byte order mark, the final newline).
    let text = if added.is_empty() && removed.is_empty() { doc.to_owned() } else { document.to_string() };
    let conflicts = match fragment {
        Some(f) if !f.trim().is_empty() => {
            let want: toml::Value = toml::from_str(f).map_err(|e| format!("the fragment is not TOML: {e}"))?;
            let have: toml::Value = toml::from_str(&text).map_err(|e| format!("the merged document is not TOML: {e}"))?;
            divergences(&have, &want)
        }
        _ => Vec::new(),
    };
    Ok(Outcome { changed: text != doc, text, added, removed, conflicts })
}

/// Take the removal's key (or its array's entry) out of the document. Whether there was
/// anything to take; a path nothing has is not an error, so an edit is idempotent.
fn remove(doc: &mut toml_edit::DocumentMut, r: &Removal) -> bool {
    remove_in_table(doc.as_table_mut(), &r.path, &r.entry)
}

/// Follow `path` down the document's standard tables to the key it names and take it away.
fn remove_in_table(t: &mut toml_edit::Table, path: &[String], entry: &Option<String>) -> bool {
    let Some((first, rest)) = path.split_first() else { return false };
    if rest.is_empty() {
        return match entry {
            None => t.remove(first).is_some(),
            Some(e) => remove_entry_in(t, first, e),
        };
    }
    match t.get_mut(first) {
        Some(toml_edit::Item::Table(next)) => remove_in_table(next, rest, entry),
        Some(toml_edit::Item::Value(toml_edit::Value::InlineTable(next))) => remove_in_inline(next, rest, entry),
        _ => false,
    }
}

/// The same within an inline table, whose keys hold plain values.
fn remove_in_inline(t: &mut toml_edit::InlineTable, path: &[String], entry: &Option<String>) -> bool {
    let Some((first, rest)) = path.split_first() else { return false };
    if rest.is_empty() {
        return match entry {
            None => t.remove(first).is_some(),
            Some(e) => remove_entry_in_inline(t, first, e),
        };
    }
    match t.get_mut(first) {
        Some(toml_edit::Value::InlineTable(next)) => remove_in_inline(next, rest, entry),
        _ => false,
    }
}

/// Remove `entry` from the array at key `seg` of a standard table (all matching entries).
fn remove_entry_in(t: &mut toml_edit::Table, seg: &str, entry: &str) -> bool {
    let Some(toml_edit::Item::Value(toml_edit::Value::Array(arr))) = t.get_mut(seg) else { return false };
    remove_from_array(arr, entry)
}

fn remove_entry_in_inline(t: &mut toml_edit::InlineTable, seg: &str, entry: &str) -> bool {
    let Some(toml_edit::Value::Array(arr)) = t.get_mut(seg) else { return false };
    remove_from_array(arr, entry)
}

fn remove_from_array(arr: &mut toml_edit::Array, entry: &str) -> bool {
    let matches: Vec<usize> = arr
        .iter()
        .enumerate()
        .filter_map(|(i, v)| match v {
            toml_edit::Value::String(s) if s.value() == entry => Some(i),
            _ => None,
        })
        .collect();
    for i in matches.iter().rev() {
        arr.remove(*i);
    }
    !matches.is_empty()
}

/// Merge the fragment's table into the target's, key by key (see the module's semantics).
fn merge_tables(target: &mut toml_edit::Table, frag: &toml_edit::Table, base: &str, added: &mut Vec<String>, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("a fragment nests at most {MAX_DEPTH} tables deep"));
    }
    for (key, item) in frag.iter() {
        let here = dotted(base, key);
        match item {
            toml_edit::Item::None => {}
            toml_edit::Item::Table(frag_table) => match target.get_mut(key) {
                None => {
                    target.insert(key, item.clone());
                    added.push(here);
                }
                Some(toml_edit::Item::Table(t)) => merge_tables(t, frag_table, &here, added, depth + 1)?,
                Some(toml_edit::Item::Value(toml_edit::Value::InlineTable(t))) => merge_into_inline(t, frag_table, &here, added, depth + 1)?,
                // A table where the document has a value: a conflict the walk reports; the
                // document's value stands.
                Some(_) => {}
            },
            toml_edit::Item::ArrayOfTables(frag_aot) => {
                merge_array_of_tables(target, key, frag_aot, &here, added);
            }
            toml_edit::Item::Value(frag_value) => merge_value(target, key, frag_value, &here, added, depth)?,
        }
    }
    Ok(())
}

/// The fragment's table merged into an inline table the document already has.
fn merge_into_inline(target: &mut toml_edit::InlineTable, frag: &toml_edit::Table, base: &str, added: &mut Vec<String>, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("a fragment nests at most {MAX_DEPTH} tables deep"));
    }
    for (key, item) in frag.iter() {
        let here = dotted(base, key);
        match item {
            toml_edit::Item::None => {}
            toml_edit::Item::Table(frag_table) => match target.get_mut(key) {
                None => {
                    target.insert(key, table_to_inline(frag_table));
                    added.push(here);
                }
                Some(toml_edit::Value::InlineTable(t)) => merge_into_inline(t, frag_table, &here, added, depth + 1)?,
                Some(_) => {}
            },
            toml_edit::Item::ArrayOfTables(_) => {
                // An array of tables cannot live in an inline table; the divergence walk
                // reports it if the document's inline value is not what the fragment says.
            }
            toml_edit::Item::Value(frag_value) => merge_inline_value(target, key, frag_value, &here, added)?,
        }
    }
    Ok(())
}

/// A standard table as an inline one (for insertion into an inline parent).
fn table_to_inline(t: &toml_edit::Table) -> toml_edit::Value {
    let mut out = toml_edit::InlineTable::new();
    for (k, item) in t.iter() {
        match item {
            toml_edit::Item::Table(x) => {
                out.insert(k, table_to_inline(x));
            }
            toml_edit::Item::Value(v) => {
                out.insert(k, v.clone());
            }
            // Arrays of tables cannot be inline; what cannot be represented is not inserted,
            // and the divergence walk reports it.
            toml_edit::Item::ArrayOfTables(_) | toml_edit::Item::None => {}
        }
    }
    toml_edit::Value::InlineTable(out)
}

/// The fragment's array of tables united into the target's: elements it does not already
/// have, exactly compared.
fn merge_array_of_tables(target: &mut toml_edit::Table, key: &str, frag: &toml_edit::ArrayOfTables, here: &str, added: &mut Vec<String>) {
    match target.get_mut(key) {
        None => {
            target.insert(key, toml_edit::Item::ArrayOfTables(frag.clone()));
            added.push(here.to_owned());
        }
        Some(toml_edit::Item::ArrayOfTables(have)) => {
            let mut grew = false;
            for element in frag.iter() {
                if !have.iter().any(|x| element_covers(x, element)) {
                    have.push(element.clone());
                    grew = true;
                }
            }
            if grew {
                added.push(here.to_owned());
            }
        }
        Some(_) => {}
    }
}

/// The fragment's value merged at a standard table's key: scalars only when absent, the
/// `allow` array united, arrays of inline tables element-wise, inline tables key by key.
fn merge_value(target: &mut toml_edit::Table, key: &str, frag: &toml_edit::Value, here: &str, added: &mut Vec<String>, depth: usize) -> Result<(), String> {
    match target.get_mut(key) {
        None => {
            target.insert(key, toml_edit::Item::Value(frag.clone()));
            added.push(here.to_owned());
            Ok(())
        }
        Some(toml_edit::Item::Value(existing)) => merge_existing_value(key, existing, frag, here, added, depth),
        // A value where the document has a table or array of tables: conflict, reported.
        Some(_) => Ok(()),
    }
}

fn merge_inline_value(target: &mut toml_edit::InlineTable, key: &str, frag: &toml_edit::Value, here: &str, added: &mut Vec<String>) -> Result<(), String> {
    match target.get_mut(key) {
        None => {
            target.insert(key, frag.clone());
            added.push(here.to_owned());
            Ok(())
        }
        Some(existing) => merge_existing_value(key, existing, frag, here, added, 0),
    }
}

/// Merge `frag` into the value already at `key`: never overwrite, recurse into inline
/// tables, and add to an array only where [`says`] compares it entry by entry (`allow`, and
/// arrays of tables). Any other array is one value: adding to it would change what it says
/// and still not make it what the fragment asks.
fn merge_existing_value(
    key: &str,
    existing: &mut toml_edit::Value,
    frag: &toml_edit::Value,
    here: &str,
    added: &mut Vec<String>,
    depth: usize,
) -> Result<(), String> {
    match (existing, frag) {
        (toml_edit::Value::Array(have), toml_edit::Value::Array(want)) => {
            let allow = key == "allow";
            let tables = |a: &toml_edit::Array| a.iter().all(toml_edit::Value::is_inline_table);
            if !allow && !(tables(have) && tables(want)) {
                return Ok(());
            }
            let mut grew = false;
            for v in want.iter() {
                let covered = have.iter().any(|x| match (x, v) {
                    (toml_edit::Value::InlineTable(h), toml_edit::Value::InlineTable(w)) if !allow => inline_covers(h, w),
                    _ => value_eq(x, v),
                });
                if !covered {
                    // toml_edit 0.23 defers array formatting to rendering; a value cloned out of
                    // the fragment otherwise keeps the place it had there (the first one has no
                    // leading space). Give added entries the same simple shape push had before.
                    let prefix = if have.is_empty() { "" } else { " " };
                    have.push_formatted(v.clone().decorated(prefix, ""));
                    grew = true;
                }
            }
            if grew {
                added.push(here.to_owned());
            }
        }
        (toml_edit::Value::InlineTable(have), toml_edit::Value::InlineTable(want)) => {
            merge_inline_tables(have, want, here, added, depth + 1)?;
        }
        _ => {
            // Scalars never overwrite; the divergence walk reports a mismatch.
        }
    }
    Ok(())
}

fn merge_inline_tables(
    have: &mut toml_edit::InlineTable,
    want: &toml_edit::InlineTable,
    base: &str,
    added: &mut Vec<String>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("a fragment nests at most {MAX_DEPTH} tables deep"));
    }
    for (key, frag_value) in want.iter() {
        let here = dotted(base, key);
        match frag_value {
            toml_edit::Value::InlineTable(frag_inner) => match have.get_mut(key) {
                None => {
                    have.insert(key, frag_value.clone());
                    added.push(here);
                }
                Some(toml_edit::Value::InlineTable(existing_inner)) => merge_inline_tables(existing_inner, frag_inner, &here, added, depth + 1)?,
                Some(_) => {}
            },
            _ => match have.get_mut(key) {
                None => {
                    have.insert(key, frag_value.clone());
                    added.push(here);
                }
                Some(existing) => merge_existing_value(key, existing, frag_value, &here, added, depth)?,
            },
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(doc: &str, fragment: &str) -> Outcome {
        edit(doc, Some(fragment), &[]).unwrap()
    }

    #[test]
    fn a_missing_scalar_is_set_an_equal_one_stays_a_different_one_is_a_conflict() {
        let o = merged("a = 1\n", "b = 2\n");
        assert!(o.text.contains("b = 2") && o.text.contains("a = 1"), "{}", o.text);
        assert_eq!(o.conflicts, vec![]);
        assert_eq!(o.added, vec!["b"]);
        let o = merged("a = 1\n", "a = 1\n");
        assert!(!o.changed, "an equal scalar is already there");
        let o = merged("a = 1\n", "a = 2\n");
        assert!(!o.text.contains("a = 2") || o.text.contains("a = 1"), "never overwritten: {}", o.text);
        assert!(o.text.contains("a = 1"), "the document's value stands");
        assert_eq!(o.conflicts.len(), 1);
        assert_eq!((o.conflicts[0].path.as_str(), o.conflicts[0].existing.as_str()), ("a", "1"));
    }

    #[test]
    fn scalar_arrays_are_united_in_the_fragments_order() {
        let o = merged("allow = [\"claude\"]\n", "allow = [\"codex\", \"claude\"]\n");
        let v: toml::Value = toml::from_str(&o.text).unwrap();
        assert_eq!(v["allow"].as_array().unwrap().len(), 2);
        assert!(o.conflicts.is_empty(), "allow united: {:?}", o.conflicts);
    }

    #[test]
    fn an_array_other_than_allow_is_left_as_it_is_when_it_differs() {
        // `write` is compared exactly (only `allow` is entry-wise): nothing is added to the
        // person's array, and the conflict says it is not what the fragment asks.
        let o = merged("[role.x]\nwrite = [\"a\", \"extra\"]\n", "[role.x]\nwrite = [\"a\", \"b\"]\n");
        assert!(!o.changed && o.added.is_empty(), "{}", o.text);
        assert_eq!(o.conflicts.len(), 1, "{:?}", o.conflicts);
        assert_eq!(o.conflicts[0].path, "role.x.write");
        // An ordered one (a connector's args), also within an inline table.
        for (doc, frag) in [
            ("[dev]\nargs = [\"/my/dev.py\"]\n", "[dev]\nargs = [\"/my/dev.py\", \"/kit/dev.py\"]\n"),
            ("dev = { args = [\"-y\", \"a\"] }\n", "dev = { args = [\"b.js\"] }\n"),
            ("[dev]\nargs = []\n", "[dev]\nargs = [\"a\"]\n"),
        ] {
            let o = merged(doc, frag);
            assert_eq!(o.text, doc);
            assert_eq!(o.conflicts.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["dev.args"]);
        }
    }

    #[test]
    fn an_added_element_takes_no_sub_table_of_another() {
        let doc = "[[rule]]\nid = \"A\"\n\n[rule.sub]\nx = 1\n\n[other]\ny = 1\n";
        for (frag, sub) in [("[[rule]]\nid = \"B\"\n", None), ("[new]\nz = 1\n\n[[rule]]\nid = \"B\"\n\n[rule.sub]\nx = 2\n", Some(2))] {
            let o = merged(doc, frag);
            let v: toml::Value = toml::from_str(&o.text).unwrap_or_else(|e| panic!("{e}: {}", o.text));
            let rules = v["rule"].as_array().unwrap();
            assert_eq!(rules.len(), 2, "{}", o.text);
            assert_eq!(rules[0]["sub"]["x"].as_integer(), Some(1), "A keeps its own: {}", o.text);
            assert_eq!(rules[1].get("sub").map(|s| s["x"].as_integer().unwrap()), sub, "{}", o.text);
            assert_eq!(v["other"]["y"].as_integer(), Some(1));
            assert!(o.conflicts.is_empty(), "{:?}", o.conflicts);
            assert!(!merged(&o.text, frag).changed, "and not again");
        }
    }

    #[test]
    fn an_element_that_differs_only_in_a_sub_table_is_another_element() {
        let doc = "[[rule]]\nd = \"A\"\n\n[rule.sub]\nx = 1\n";
        let frag = "[[rule]]\nd = \"A\"\n\n[rule.sub]\nx = 2\n";
        let o = merged(doc, frag);
        let v: toml::Value = toml::from_str(&o.text).unwrap();
        assert_eq!(v["rule"].as_array().unwrap().len(), 2, "{}", o.text);
        assert!(o.conflicts.is_empty(), "{:?}", o.conflicts);
        assert!(!merged(&o.text, frag).changed);
        assert!(!merged(doc, doc).changed, "the same one is there already");
    }

    #[test]
    fn an_edit_that_does_nothing_leaves_the_text_byte_for_byte() {
        for doc in ["a = 1\r\n[t]\r\nb = 2\r\n", "\u{feff}a = 1\n", "a = 1"] {
            let o = edit(doc, Some("a = 1\n"), &[Removal { path: vec!["none".into()], entry: None }]).unwrap();
            assert!(!o.changed && o.text == doc, "{:?}", o.text);
            let o = merged(doc, "a = 2\n");
            assert!(!o.changed && o.text == doc && o.conflicts.len() == 1, "only a conflict: {:?}", o.text);
        }
    }

    #[test]
    fn tables_merge_key_by_key_and_a_missing_one_is_inserted_whole() {
        let doc = "compartment = \"b\"\n\n[intake.mail]\nkind = \"drop\"\n";
        let frag = "[intake.mail]\nseconds = 10\n\n[intake.new]\nkind = \"pull\"\n";
        let o = merged(doc, frag);
        let v: toml::Value = toml::from_str(&o.text).unwrap();
        assert_eq!(v["intake"]["mail"]["kind"].as_str(), Some("drop"));
        assert_eq!(v["intake"]["mail"]["seconds"].as_integer(), Some(10));
        assert_eq!(v["intake"]["new"]["kind"].as_str(), Some("pull"));
        assert!(o.conflicts.is_empty(), "{:?}", o.conflicts);
    }

    #[test]
    fn comments_of_the_document_and_the_fragment_are_kept() {
        let doc = "# mine\ncompartment = \"b\" # inline\n";
        let frag = "# about this intake\n[intake.mail]\nkind = \"drop\"\n";
        let o = merged(doc, frag);
        assert!(o.text.contains("# mine") && o.text.contains("# inline"), "document comments: {}", o.text);
        assert!(o.text.contains("# about this intake"), "fragment comments: {}", o.text);
    }

    #[test]
    fn a_table_where_a_value_is_and_a_value_where_a_table_is_are_conflicts() {
        let o = merged("x = 1\n", "[x]\ny = 2\n");
        assert!(!o.text.contains("y = 2"), "not inserted into a scalar: {}", o.text);
        assert_eq!(o.conflicts.len(), 1);
        let o = merged("[x]\ny = 2\n", "x = 1\n");
        let v: toml::Value = toml::from_str(&o.text).unwrap();
        assert!(v["x"].is_table(), "the table stands");
        assert_eq!(o.conflicts.len(), 1);
    }

    #[test]
    fn merging_is_idempotent_and_what_already_says_the_fragment_does_not_change() {
        let doc = "compartment = \"b\"\nallow = [\"claude\"]\n";
        let frag = "allow = [\"claude\", \"codex\"]\n[intake.mail]\nkind = \"drop\"\n";
        let once = merged(doc, frag);
        let twice = merged(&once.text, frag);
        assert!(!twice.changed, "second merge changes nothing");
        assert_eq!(once.conflicts, vec![]);
        // A document that already says the fragment is untouched.
        let o = merged(&once.text, frag);
        assert_eq!(o.text, once.text);
        // And after a clean merge the result says the fragment.
        let have: toml::Value = toml::from_str(&once.text).unwrap();
        let want: toml::Value = toml::from_str(frag).unwrap();
        assert!(says(&have, &want));
    }

    #[test]
    fn a_merge_creates_no_new_divergences() {
        // Whatever the fragment asked that the document already answered differently is a
        // conflict before and after; merging adds everything else, so it never creates one.
        let doc = "a = 1\n[t]\nx = 1\n";
        let frag = "a = 2\n[t]\nx = 9\ny = 1\n";
        let before = {
            let have: toml::Value = toml::from_str(doc).unwrap();
            let want: toml::Value = toml::from_str(frag).unwrap();
            divergences(&have, &want)
        };
        let o = merged(doc, frag);
        let before_paths: Vec<&str> = before.iter().map(|c| c.path.as_str()).collect();
        let mut after_paths: Vec<&str> = o.conflicts.iter().map(|c| c.path.as_str()).collect();
        after_paths.sort();
        // Before, `t.y` diverges only because the document lacks it; the merge adds it, so
        // it is gone after — while every divergence over present values (`a`, `t.x`) stays.
        assert_eq!(after_paths, vec!["a", "t.x"], "no new divergences, present-value ones persist");
        assert!(after_paths.iter().all(|p| before_paths.contains(p)), "after is a subset of before");
        let v: toml::Value = toml::from_str(&o.text).unwrap();
        assert_eq!(v["t"]["y"].as_integer(), Some(1), "the rest was still merged");
    }

    #[test]
    fn removals_take_tables_keys_and_array_entries_and_are_idempotent() {
        let doc = "compartment = \"b\"\nallow = [\"claude\", \"web\"]\n[role.old]\nshell = false\n";
        let removals = vec![
            Removal { path: vec!["role".into(), "old".into()], entry: None },
            Removal { path: vec!["allow".into()], entry: Some("web".into()) },
            Removal { path: vec!["no-such".into()], entry: None },
        ];
        let o = edit(doc, None, &removals).unwrap();
        let v: toml::Value = toml::from_str(&o.text).unwrap();
        let role_gone_or_empty = v.get("role").and_then(|r| r.as_table()).map(|t| !t.contains_key("old")).unwrap_or(true);
        assert!(role_gone_or_empty, "role.old gone: {}", o.text);
        assert_eq!(v["allow"].as_array().unwrap().len(), 1);
        assert_eq!(o.removed.len(), 2, "nothing-to-take is not listed: {:?}", o.removed);
        let again = edit(&o.text, None, &removals).unwrap();
        assert!(!again.changed, "removing again changes nothing");
    }

    #[test]
    fn removing_then_merging_is_a_replacement() {
        let doc = "[role.x]\nwrite = [\"a\", \"b\"]\nshell = false\n";
        let removals = vec![Removal { path: vec!["role".into(), "x".into()], entry: None }];
        let o = edit(doc, Some("[role.x]\nwrite = [\"a\"]\nshell = false\n"), &removals).unwrap();
        let v: toml::Value = toml::from_str(&o.text).unwrap();
        assert_eq!(v["role"]["x"]["write"].as_array().unwrap().len(), 1, "replaced: {}", o.text);
        assert!(o.conflicts.is_empty(), "{:?}", o.conflicts);
    }

    #[test]
    fn arrays_of_tables_gain_the_elements_they_do_not_have() {
        let doc = "";
        let frag = "[[rule]]\ndecision = \"act\"\n\n[[rule]]\ndecision = \"share\"\n";
        let o = merged(doc, frag);
        let v: toml::Value = toml::from_str(&o.text).unwrap();
        assert_eq!(v["rule"].as_array().unwrap().len(), 2);
        let o = merged(&o.text, "[[rule]]\ndecision = \"act\"\n");
        assert!(!o.changed, "an element already there is not doubled");
    }

    #[test]
    fn inline_tables_merge_key_by_key() {
        let doc = "[github]\neffects = { \"create\" = \"reversible\" }\n";
        let frag = "[github]\neffects = { \"merge\" = \"irreversible\" }\n";
        let o = merged(doc, frag);
        let v: toml::Value = toml::from_str(&o.text).unwrap();
        let effects = v["github"]["effects"].as_table().unwrap();
        assert!(effects.contains_key("create") && effects.contains_key("merge"), "{}", o.text);
    }

    #[test]
    fn says_matches_the_kit_status_semantics() {
        // Narrowing keys a person adds to a requested rule still count as adopted; other
        // additions do not.
        let have: toml::Value = toml::from_str("[[rule]]\ndecision = \"act\"\nkeys = [\"x\"]\n").unwrap();
        let want: toml::Value = toml::from_str("[[rule]]\ndecision = \"act\"\n").unwrap();
        assert!(says(&have, &want));
        let have: toml::Value = toml::from_str("[[rule]]\ndecision = \"act\"\nirreversible = true\n").unwrap();
        assert!(!says(&have, &want));
        // allow is entry-wise; other arrays are exact.
        let have: toml::Value = toml::from_str("allow = [\"a\", \"b\", \"c\"]\n").unwrap();
        let want: toml::Value = toml::from_str("allow = [\"a\", \"b\"]\n").unwrap();
        assert!(says(&have, &want));
        let have: toml::Value = toml::from_str("on = [\"a\", \"b\", \"c\"]\n").unwrap();
        let want: toml::Value = toml::from_str("on = [\"a\", \"b\"]\n").unwrap();
        assert!(!says(&have, &want));
    }

    #[test]
    fn a_rules_tools_in_another_order_are_the_same_rule_and_other_tools_are_not() {
        let doc = "[[rule]]\ndecision = \"act\"\ntools = [\"a\", \"b\", \"c\"]\n";
        let frag = |tools: &str| format!("[[rule]]\ndecision = \"act\"\ntools = [{tools}]\n");
        let have: toml::Value = toml::from_str(doc).unwrap();
        for (tools, same) in [("\"c\", \"a\", \"b\"", true), ("\"a\", \"b\"", false), ("\"a\", \"b\", \"d\"", false), ("\"a\", \"b\", \"c\", \"d\"", false)] {
            let want: toml::Value = toml::from_str(&frag(tools)).unwrap();
            assert_eq!(says(&have, &want), same, "{tools}");
            assert_eq!(!merged(doc, &frag(tools)).changed, same, "{tools}: the merge agrees");
        }
        // Order still counts where it means something.
        let have: toml::Value = toml::from_str("[[x]]\ntools = [\"a\", \"b\"]\n").unwrap();
        let want: toml::Value = toml::from_str("[[x]]\ntools = [\"b\", \"a\"]\n").unwrap();
        assert!(!says(&have, &want));
    }

    #[test]
    fn a_rule_the_person_narrowed_is_not_doubled_by_a_kit_asking_it_bare() {
        // The person added narrowing keys to the kit's rule; adopting the kit adds nothing.
        let doc = "[[rule]]\ndecision = \"act\"\nkeys = [\"x\"]\nnote = \"mine\"\n";
        let frag = "[[rule]]\ndecision = \"act\"\n";
        let o = merged(doc, frag);
        assert!(!o.changed, "covered already: {}", o.text);
        assert!(o.conflicts.is_empty(), "{:?}", o.conflicts);
        // What the kit asks beyond it is still added, once.
        let frag = "[[rule]]\ndecision = \"act\"\nirreversible = true\n";
        let o = merged(doc, frag);
        let v: toml::Value = toml::from_str(&o.text).unwrap();
        assert_eq!(v["rule"].as_array().unwrap().len(), 2, "irreversible makes it a different rule: added");
        let o = merged(&o.text, frag);
        assert!(!o.changed, "and not again");
    }

    #[test]
    fn entries_added_to_an_array_keep_the_arrays_spacing() {
        let o = merged("allow = [\"claude\"]\n", "allow = [\"codex\", \"web\"]\n");
        assert!(o.text.contains("allow = [\"claude\", \"codex\", \"web\"]"), "{}", o.text);
    }

    #[test]
    fn toml_1_1_syntax_in_a_fragment_is_read() {
        // The semantic parser (`toml`) already reads TOML 1.1; the edit parser must not
        // refuse the same fragment before the merge starts.
        let doc = "settings = {\n  first = \"a\",\n}\n";
        let frag = "when = 12:30\nescapes = \"a\\eb\\x41\"\nsettings = {\n  nested = \"x\",\n}\n";
        let o = merged(doc, frag);
        let v: toml::Value = toml::from_str(&o.text).unwrap_or_else(|e| panic!("{e}: {}", o.text));
        assert!(v.get("when").is_some(), "{}", o.text);
        assert_eq!(v["escapes"].as_str(), Some("a\u{1b}bA"), "{}", o.text);
        assert_eq!(v["settings"]["first"].as_str(), Some("a"), "{}", o.text);
        assert_eq!(v["settings"]["nested"].as_str(), Some("x"), "{}", o.text);
        assert!(o.conflicts.is_empty(), "{:?}", o.conflicts);
    }

    #[test]
    fn inputs_have_limits() {
        assert!(edit("", None, &vec![Removal { path: vec!["a".into()], entry: None }; 257]).is_err());
        assert!(edit("", None, &[Removal { path: vec![], entry: None }]).is_err());
        assert!(edit("", None, &[Removal { path: vec!["a".into(), "".into()], entry: None }]).is_err());
        let big = "x = 1\n".repeat(MAX_MERGE_TEXT);
        assert!(edit("", Some(&big), &[]).is_err(), "fragment too large");
        assert!(edit(&big, None, &[]).is_err(), "document too large");
        // A path deeper than the depth guard is refused.
        let deep: Vec<String> = (0..33).map(|i| format!("k{i}")).collect();
        assert!(edit("", None, &[Removal { path: deep, entry: None }]).is_err());
    }
}
