//! A form for an extension's settings file: a project says which keys of its own
//! `<config>/ext/<name>.toml` a person sets, and how (a small subset of JSON Schema), so the
//! console shows choices and fields instead of the raw TOML.
//!
//! The form only *shows*: what holds is still decided where the file is read (cpt when it
//! takes the text, the project when it runs). The console writes the values into the
//! current text (keeping the person's comments and every key the form does not name) and
//! hands it to cpt (`cpt config put`), like any change of an operator's file: nothing of it
//! is used until the person accepts it (`cpt ext accept`).
//!
//! ```json
//! { "file": "ext/voice.toml",
//!   "title": { "ja": "文字起こし", "en": "Transcription" },
//!   "schema": { "type": "object", "properties": {
//!     "folder": { "type": "string", "title": "録音フォルダー", "x-path": true },
//!     "providers": { "type": "object", "title": "方法", "additionalProperties": {
//!       "type": "object", "properties": {
//!         "adapter": { "type": "string", "enum": ["whisper-cpp", "command"] },
//!         "language": { "type": "string", "enum": ["ja", "en"] },
//!         "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": 3600 } } } } } } }
//! ```
//!
//! Keywords taken: `type` (string, integer, number, boolean, array of strings, object),
//! `title`, `description`, `enum`, `minimum`, `maximum`, `default`, `required`,
//! `properties`, `additionalProperties` (an object: a table of named tables, as
//! `[providers.<name>]`), `x-path` (an absolute path), `x-order` (how the page orders
//! fields), `x-collapsed` (an object first drawn closed), `x-entry-choices-from` (choices for a table entry's name), `x-choices-from` (choices cpt lists:
//! [`CHOICES_FROM`]). Anything else is refused, so a form never means more than the console
//! draws.
//!
//! A form may also say which roles of a compartment's label its program runs as (`roles`,
//! [`FormRole`]): the page offers to add the ones the label does not have, through cpt's own
//! label check, after showing what they widen.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use toml_edit::{value, Array, DocumentMut, Item, Table};

/// The lists a field may take its choices from (the console reads them from cpt).
pub const CHOICES_FROM: &[&str] =
    &["agents", "llms", "connections", "compartments", "compartment-folders", "efforts", "models", "roles", "channels", "intakes"];
const KEYWORDS: &[&str] = &[
    "type",
    "title",
    "description",
    "enum",
    "minimum",
    "maximum",
    "default",
    "required",
    "properties",
    "additionalProperties",
    "items",
    "x-path",
    "x-choices-from",
    "x-order",
    "x-collapsed",
    "x-entry-choices-from",
];
const MAX_FIELDS: usize = 200;
const MAX_DEPTH: usize = 4;
const MAX_ROLES: usize = 10;

/// A role the form's program needs in a compartment's label. What it may write is always
/// said (`[]` is nowhere) and it has no connection; it never says more than that.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FormRole {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Value>,
    pub write: Vec<String>,
    #[serde(default)]
    pub shell: bool,
    /// The field of a compartment's entry the role goes into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Form {
    /// The operator's file it sets, relative to cpt's config folder: `ext/<name>.toml`.
    pub file: String,
    /// `{"ja": "...", "en": "..."}` or one text.
    pub title: Value,
    #[serde(default)]
    pub description: Option<Value>,
    pub schema: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<FormRole>,
}

impl Form {
    /// Whether the form may be drawn and used: its file is an extension's settings file and
    /// its schema says only what the console draws.
    pub fn check(&self) -> Result<(), String> {
        let name = self.file.strip_prefix("ext/").and_then(|f| f.strip_suffix(".toml")).unwrap_or_default();
        if !cpt_client::name::ok(name) || name == "console" {
            return Err(format!("file {:?}: a form sets one extension's settings, ext/<name>.toml (not ext/console.toml, nor cpt's own files)", self.file));
        }
        if !(self.title.is_string() || self.title.is_object()) {
            return Err("title: a text, or {\"ja\": ..., \"en\": ...}".into());
        }
        if self.schema["type"] != "object" || !self.schema["properties"].is_object() {
            return Err("schema: an object with properties".into());
        }
        let mut n = 0;
        check_schema(&self.schema, "schema", 0, &mut n)?;
        self.check_roles()
    }

    fn check_roles(&self) -> Result<(), String> {
        if self.roles.is_empty() {
            return Ok(());
        }
        if self.roles.len() > MAX_ROLES {
            return Err(format!("roles: at most {MAX_ROLES}"));
        }
        let entries: Vec<&Value> = self.schema["properties"]
            .as_object()
            .into_iter()
            .flat_map(|p| p.values())
            .filter(|s| s["x-entry-choices-from"] == "compartments")
            .map(|s| &s["additionalProperties"]["properties"])
            .collect();
        if entries.is_empty() {
            return Err("roles: a form with roles has a table of compartments (x-entry-choices-from: compartments)".into());
        }
        for (i, r) in self.roles.iter().enumerate() {
            cpt_client::name::check("a role", &r.name)?;
            if self.roles[..i].iter().any(|x| x.name == r.name) {
                return Err(format!("roles: {} is there twice", r.name));
            }
            if r.title.as_ref().is_some_and(|v| !(v.is_string() || v.is_object())) {
                return Err(format!("roles.{}.title: a text, or {{\"ja\": ..., \"en\": ...}}", r.name));
            }
            if let Some(f) = &r.field {
                if !entries.iter().any(|e| matches!(e[f]["type"].as_str(), Some("string" | "array"))) {
                    return Err(format!("roles.{}.field: {f:?} is no text or list of a compartment's entry", r.name));
                }
            }
        }
        Ok(())
    }

    /// The label text that adds the form's roles `have` does not name; none when it has all.
    pub fn missing_roles(&self, have: &[&str]) -> Option<String> {
        let mut roles = Table::new();
        roles.set_implicit(true);
        for r in self.roles.iter().filter(|r| !have.contains(&r.name.as_str())) {
            let mut t = Table::new();
            t.insert("connections", value(Array::new()));
            t.insert("write", value(r.write.iter().map(String::as_str).collect::<Array>()));
            t.insert("shell", value(r.shell));
            roles.insert(&r.name, Item::Table(t));
        }
        if roles.is_empty() {
            return None;
        }
        let mut d = DocumentMut::new();
        d.insert("role", Item::Table(roles));
        Some(d.to_string())
    }
}

fn check_schema(s: &Value, at: &str, depth: usize, n: &mut usize) -> Result<(), String> {
    let o = s.as_object().ok_or(format!("{at}: an object"))?;
    if let Some(k) = o.keys().find(|k| !KEYWORDS.contains(&k.as_str())) {
        return Err(format!("{at}: {k:?} is not a keyword a form takes ({})", KEYWORDS.join(", ")));
    }
    *n += 1;
    if *n > MAX_FIELDS {
        return Err(format!("a form has at most {MAX_FIELDS} fields"));
    }
    if depth > MAX_DEPTH {
        return Err(format!("{at}: nested deeper than {MAX_DEPTH}"));
    }
    for k in ["title", "description"] {
        if o.get(k).is_some_and(|v| !(v.is_string() || v.is_object())) {
            return Err(format!("{at}.{k}: a text, or {{\"ja\": ..., \"en\": ...}}"));
        }
    }
    if let Some(c) = o.get("x-choices-from") {
        if !c.as_str().is_some_and(|c| CHOICES_FROM.contains(&c)) {
            return Err(format!("{at}.x-choices-from: one of {}", CHOICES_FROM.join(", ")));
        }
    }
    if o.get("x-order").is_some_and(|x| !x.as_f64().is_some_and(|n| n.is_finite() && (0.0..=1000.0).contains(&n))) {
        return Err(format!("{at}.x-order: a number from 0 to 1000"));
    }
    if o.get("x-collapsed").is_some_and(|x| !x.is_boolean()) {
        return Err(format!("{at}.x-collapsed: true or false"));
    }
    if let Some(c) = o.get("x-entry-choices-from") {
        if !o.get("additionalProperties").is_some_and(|a| a.is_object()) {
            return Err(format!("{at}.x-entry-choices-from: only on a table of named entries"));
        }
        if !c.as_str().is_some_and(|c| CHOICES_FROM.contains(&c)) {
            return Err(format!("{at}.x-entry-choices-from: one of {}", CHOICES_FROM.join(", ")));
        }
    }
    match o.get("type").and_then(Value::as_str) {
        Some("string") | Some("integer") | Some("number") | Some("boolean") => {
            if let Some(e) = o.get("enum") {
                let e = e.as_array().filter(|e| !e.is_empty() && e.len() <= 100).ok_or(format!("{at}.enum: 1 to 100 values"))?;
                if e.iter().any(|v| !(v.is_string() || v.is_number() || v.is_boolean())) {
                    return Err(format!("{at}.enum: plain values"));
                }
            }
            Ok(())
        }
        Some("array") => {
            if o.get("items").and_then(|i| i.get("type")).and_then(Value::as_str) != Some("string") {
                return Err(format!("{at}: an array is of strings (items: {{\"type\": \"string\"}})"));
            }
            Ok(())
        }
        Some("object") => {
            match (o.get("properties"), o.get("additionalProperties")) {
                (Some(p), None) => {
                    for (k, v) in p.as_object().ok_or(format!("{at}.properties: an object"))? {
                        key_ok(k).map_err(|e| format!("{at}.{k}: {e}"))?;
                        check_schema(v, &format!("{at}.{k}"), depth + 1, n)?;
                    }
                }
                (None, Some(a)) if a.is_object() => {
                    if a["type"] != "object" {
                        return Err(format!("{at}.additionalProperties: a table (type object) for each name"));
                    }
                    check_schema(a, &format!("{at}.*"), depth + 1, n)?;
                }
                _ => return Err(format!("{at}: an object has properties, or additionalProperties (a table per name), not both")),
            }
            if let Some(r) = o.get("required") {
                let fields = o.get("properties").and_then(Value::as_object);
                if !r.as_array().is_some_and(|r| r.iter().all(|x| x.as_str().is_some_and(|x| fields.is_some_and(|f| f.contains_key(x))))) {
                    return Err(format!("{at}.required: names of its properties"));
                }
            }
            Ok(())
        }
        other => Err(format!("{at}: type {other:?}: string, integer, number, boolean, array or object")),
    }
}

/// A key of a settings table: what TOML takes bare.
fn key_ok(k: &str) -> Result<(), String> {
    if !k.is_empty() && k.len() <= 64 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        Ok(())
    } else {
        Err("a key of letters, digits, _ and -".into())
    }
}

/// The values the form shows: the current file's, for the keys the form names.
pub fn values(form: &Form, text: &str) -> Result<Value, String> {
    let t: toml::Table = if text.trim().is_empty() { toml::Table::new() } else { toml::from_str(text).map_err(|e| format!("{}: {e}", form.file))? };
    Ok(pick(&form.schema, &toml::Value::Table(t)))
}

/// Whether the file's text has a top-level key the form does not name: written another way,
/// so what the form shows is not all there is.
pub fn has_others(form: &Form, text: &str) -> bool {
    let known = &form.schema["properties"];
    toml::from_str::<toml::Table>(text).is_ok_and(|t| t.keys().any(|k| known.get(k).is_none()))
}

fn pick(schema: &Value, v: &toml::Value) -> Value {
    match schema["type"].as_str() {
        Some("object") => {
            let t = match v.as_table() {
                Some(t) => t,
                None => return Value::Null,
            };
            let mut out = Map::new();
            if let Some(p) = schema["properties"].as_object() {
                for (k, s) in p {
                    if let Some(x) = t.get(k) {
                        out.insert(k.clone(), pick(s, x));
                    }
                }
            } else if schema["additionalProperties"].is_object() {
                for (k, x) in t {
                    out.insert(k.clone(), pick(&schema["additionalProperties"], x));
                }
            }
            Value::Object(out)
        }
        _ => serde_json::to_value(v).unwrap_or(Value::Null),
    }
}

/// The file's text with the form's `values` set: a value given sets its key, `null` or an
/// empty text takes it away, a key not given stays as it is. Every key the form does not name
/// stays, and the comments with it. A value against the form is refused, naming its field.
pub fn apply(form: &Form, text: &str, values: &Value) -> Result<String, String> {
    form.check()?;
    let mut d: DocumentMut = text.parse().map_err(|e| format!("{}: {e}", form.file))?;
    set_table(d.as_table_mut(), &form.schema, values, "")?;
    Ok(d.to_string())
}

fn set_table(t: &mut Table, schema: &Value, values: &Value, at: &str) -> Result<(), String> {
    let vals = match values {
        Value::Object(o) => o,
        Value::Null => return Ok(()),
        _ => return Err(format!("{}: a table", name(at))),
    };
    let path = |k: &str| if at.is_empty() { k.to_owned() } else { format!("{at}.{k}") };
    if let Some(props) = schema["properties"].as_object() {
        if let Some(k) = vals.keys().find(|k| !props.contains_key(*k)) {
            return Err(format!("{}: the form has no such field", path(k)));
        }
        for (k, s) in props {
            let Some(v) = vals.get(k) else { continue };
            set_key(t, k, s, v, &path(k))?;
        }
        for r in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !t.contains_key(r) {
                return Err(format!("{}: required", path(r)));
            }
        }
    } else if let Some(each) = schema.get("additionalProperties").filter(|a| a.is_object()) {
        for (k, v) in vals {
            key_ok(k).map_err(|e| format!("{}: {e}", path(k)))?;
            if v.is_null() {
                t.remove(k);
                continue;
            }
            let sub = t.entry(k).or_insert(Item::Table(Table::new())).as_table_mut().ok_or(format!("{} is not a table", path(k)))?;
            set_table(sub, each, v, &path(k))?;
            if sub.is_empty() {
                t.remove(k);
            }
        }
    }
    Ok(())
}

fn name(at: &str) -> &str {
    if at.is_empty() {
        "the form"
    } else {
        at
    }
}

fn set_key(t: &mut Table, k: &str, s: &Value, v: &Value, at: &str) -> Result<(), String> {
    let empty = v.is_null() || v.as_str().is_some_and(|x| x.trim().is_empty());
    if empty && s["type"] != "object" {
        t.remove(k);
        return Ok(());
    }
    let item = match s["type"].as_str() {
        Some("object") => {
            if v.is_null() {
                t.remove(k);
                return Ok(());
            }
            // The page draws every object field, touched or not. Do not create a table for
            // one the person left empty; do merge one that already exists, so clearing one
            // key does not drop the keys the form did not send.
            if !t.contains_key(k) && v.as_object().is_some_and(|o| o.is_empty()) {
                return Ok(());
            }
            if !t.contains_key(k) {
                let mut table = Table::new();
                if s["additionalProperties"].is_object() {
                    table.set_implicit(true);
                }
                t.insert(k, Item::Table(table));
            }
            let sub = t.get_mut(k).and_then(Item::as_table_mut).ok_or(format!("{at} is not a table"))?;
            set_table(sub, s, v, at)?;
            if sub.is_empty() {
                t.remove(k);
            }
            return Ok(());
        }
        Some("string") => {
            let x = v.as_str().ok_or(format!("{at}: a text"))?.trim();
            if x.chars().count() > 4096 || x.chars().any(|c| c.is_control()) {
                return Err(format!("{at}: up to 4096 characters on one line"));
            }
            if s["x-path"] == true && !std::path::Path::new(x).is_absolute() {
                return Err(format!("{at}: an absolute path"));
            }
            one_of(s, &Value::String(x.to_owned()), at)?;
            value(x)
        }
        Some("integer") => {
            let x = v.as_i64().or_else(|| v.as_str().and_then(|x| x.trim().replace([',', '_'], "").parse().ok())).ok_or(format!("{at}: a whole number"))?;
            in_range(s, x as f64, at)?;
            one_of(s, &Value::from(x), at)?;
            value(x)
        }
        Some("number") => {
            let x = v.as_f64().or_else(|| v.as_str().and_then(|x| x.trim().parse().ok())).filter(|x: &f64| x.is_finite()).ok_or(format!("{at}: a number"))?;
            in_range(s, x, at)?;
            value(x)
        }
        Some("boolean") => value(v.as_bool().ok_or(format!("{at}: on or off"))?),
        Some("array") => {
            let list: Vec<String> = match v {
                Value::Array(a) => a.iter().map(|x| x.as_str().map(|x| x.trim().to_owned()).ok_or(format!("{at}: texts"))).collect::<Result<_, _>>()?,
                Value::String(x) => x.split([',', '\n']).map(|x| x.trim().to_owned()).collect(),
                _ => return Err(format!("{at}: a list of texts")),
            };
            let mut a = Array::new();
            for x in list.iter().filter(|x| !x.is_empty()) {
                a.push(x.as_str());
            }
            value(a)
        }
        _ => return Err(format!("{at}: the form does not say its type")),
    };
    // A key that is there keeps its place and the comments around it: only its value changes.
    match (t.get_mut(k), item) {
        (Some(Item::Value(old)), Item::Value(mut new)) => {
            *new.decor_mut() = old.decor().clone();
            *old = new;
        }
        (_, item) => {
            t.insert(k, item);
        }
    }
    Ok(())
}

fn one_of(s: &Value, v: &Value, at: &str) -> Result<(), String> {
    match s["enum"].as_array() {
        Some(e) if !e.contains(v) => Err(format!("{at}: one of {}", e.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", "))),
        _ => Ok(()),
    }
}

fn in_range(s: &Value, x: f64, at: &str) -> Result<(), String> {
    if s["minimum"].as_f64().is_some_and(|m| x < m) || s["maximum"].as_f64().is_some_and(|m| x > m) {
        return Err(format!(
            "{at}: from {} to {}",
            s["minimum"].as_f64().map_or("…".into(), |m| m.to_string()),
            s["maximum"].as_f64().map_or("…".into(), |m| m.to_string())
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_file_with_keys_the_form_does_not_name_is_told_apart() {
        let f: Form = serde_json::from_value(json!({ "file": "ext/x.toml", "title": "X", "schema": { "type": "object", "properties": {
            "at": { "type": "object" }, "cpt": { "type": "object" } } } }))
        .unwrap();
        assert!(!has_others(&f, "[cpt]\nscopes = [\"a\"]\n"));
        assert!(has_others(&f, "folder = \"/t/a\"\n[cpt]\nscopes = [\"a\"]\n"));
        assert!(!has_others(&f, ""));
    }

    #[test]
    fn a_form_adds_only_the_roles_a_label_lacks_and_says_all_they_may_do() {
        let with = |roles: Value| -> Result<Form, String> {
            let f: Form = serde_json::from_value(json!({ "file": "ext/x.toml", "title": "X", "roles": roles, "schema": { "type": "object", "properties": {
                "at": { "type": "object", "x-entry-choices-from": "compartments", "additionalProperties": { "type": "object", "properties": {
                    "lead": { "type": "string" }, "limit": { "type": "integer" } } } } } } }))
            .map_err(|e| e.to_string())?;
            f.check().map(|()| f)
        };
        let f = with(json!([{ "name": "lead", "write": [], "field": "lead" }, { "name": "hand", "write": ["work"] }])).unwrap();
        let t: toml::Table = toml::from_str(&f.missing_roles(&["lead"]).unwrap()).unwrap();
        let roles = t["role"].as_table().unwrap();
        assert_eq!(roles.keys().collect::<Vec<_>>(), ["hand"]);
        assert_eq!(roles["hand"], toml::from_str::<toml::Value>("connections = []\nwrite = [\"work\"]\nshell = false").unwrap());
        assert_eq!(f.missing_roles(&["hand", "lead"]), None);
        for bad in [
            json!([{ "name": "lead" }]),
            json!([{ "name": "a b", "write": [] }]),
            json!([{ "name": "a", "write": [] }, { "name": "a", "write": [] }]),
            json!([{ "name": "a", "write": [], "field": "limit" }]),
            json!([{ "name": "a", "write": [], "llms": ["x"] }]),
        ] {
            assert!(with(bad.clone()).is_err(), "{bad}");
        }
        // Roles are of a compartment: a form without a table of them has nowhere to put them.
        let mut plain = voice();
        plain.roles = f.roles;
        assert!(plain.check().unwrap_err().contains("table of compartments"));
    }

    fn voice() -> Form {
        serde_json::from_value(json!({
            "file": "ext/voice.toml",
            "title": { "ja": "文字起こし", "en": "Transcription" },
            "schema": { "type": "object", "required": ["folder"], "properties": {
                "folder": { "type": "string", "x-path": true },
                "providers": { "type": "object", "additionalProperties": { "type": "object", "properties": {
                    "adapter": { "type": "string", "enum": ["whisper-cpp", "command"] },
                    "language": { "type": "string", "enum": ["ja", "en"] },
                    "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": 3600 },
                    "env": { "type": "array", "items": { "type": "string" } } } } } } }
        }))
        .unwrap()
    }

    #[test]
    fn a_form_sets_only_its_keys_and_keeps_the_rest_and_the_comments() {
        let f = voice();
        f.check().unwrap();
        let text = "# mine\nfolder = \"/rec\"\nkeep_days = 30 # kept\n\n[providers.local]\nadapter = \"whisper-cpp\"\nweights = \"/w.bin\"\n";
        let t = apply(
            &f,
            text,
            &json!({ "providers": { "local": { "language": "ja", "timeout_seconds": "600" }, "cloud": { "adapter": "command", "env": "API_KEY" } } }),
        )
        .unwrap();
        assert!(t.contains("# mine") && t.contains("# kept") && t.contains("weights = \"/w.bin\""), "{t}");
        assert!(!t.contains("[providers]\n"), "{t}");
        let v: toml::Table = toml::from_str(&t).unwrap();
        assert_eq!(v["providers"]["local"]["timeout_seconds"].as_integer(), Some(600));
        assert_eq!(v["providers"]["cloud"]["env"].as_array().unwrap().len(), 1);
        // What the form shows is the file's.
        let shown = values(&f, &t).unwrap();
        assert_eq!(shown["providers"]["local"]["language"], "ja");
        assert!(shown.get("keep_days").is_none(), "only the form's keys");
        // An empty value takes the key away; a table set to null goes.
        let t = apply(&f, &t, &json!({ "providers": { "local": { "language": "" }, "cloud": null } })).unwrap();
        let v: toml::Table = toml::from_str(&t).unwrap();
        assert!(v["providers"]["local"].get("language").is_none() && v["providers"].get("cloud").is_none(), "{t}");
    }

    #[test]
    fn a_value_against_the_form_is_refused_by_its_field() {
        let f = voice();
        let base = "folder = \"/rec\"\n";
        for (values, why) in [
            (json!({ "providers": { "local": { "language": "fr" } } }), "providers.local.language: one of"),
            (json!({ "providers": { "local": { "timeout_seconds": 0 } } }), "providers.local.timeout_seconds: from 1"),
            (json!({ "folder": "relative/rec" }), "folder: an absolute path"),
            (json!({ "folder": "" }), "folder: required"),
            (json!({ "elsewhere": 1 }), "elsewhere: the form has no such field"),
            (json!({ "providers": { "bad name": {} } }), "a key of letters"),
        ] {
            let e = apply(&f, base, &values).unwrap_err();
            assert!(e.contains(why), "{why}: {e}");
        }
    }

    #[test]
    fn a_form_says_only_what_the_console_draws() {
        let mut f = voice();
        f.file = "connections.toml".into();
        assert!(f.check().is_err(), "cpt's own files have their own pages");
        f.file = "ext/console.toml".into();
        assert!(f.check().is_err(), "nor the console's registration");
        let mut f = voice();
        f.schema["properties"]["folder"]["pattern"] = json!(".*");
        assert!(f.check().unwrap_err().contains("pattern"));
        let mut f = voice();
        f.schema["properties"]["folder"]["x-choices-from"] = json!("compartment-folders");
        f.check().unwrap();
        let mut f = voice();
        f.schema["properties"]["folder"]["x-choices-from"] = json!("channels");
        f.check().unwrap();
        let mut f = voice();
        f.schema["properties"]["folder"]["x-choices-from"] = json!("intakes");
        f.check().unwrap();
        let mut f = voice();
        f.schema["properties"]["folder"]["x-order"] = json!(10);
        f.schema["properties"]["providers"]["x-collapsed"] = json!(true);
        f.check().unwrap();
        f.schema["properties"]["providers"]["x-collapsed"] = json!("yes");
        assert!(f.check().is_err());
        let mut f = voice();
        f.schema["properties"]["providers"]["x-entry-choices-from"] = json!("compartments");
        f.check().unwrap();
        f.schema["properties"]["providers"]["x-entry-choices-from"] = json!("secrets");
        assert!(f.check().is_err());
        let mut f = voice();
        f.schema["properties"]["folder"]["x-entry-choices-from"] = json!("compartments");
        assert!(f.check().is_err(), "entry choices belong to a table of named entries");
        let mut f = voice();
        f.schema["properties"]["folder"]["x-order"] = json!(10);
        f.check().unwrap();
        let mut f = voice();
        f.schema["properties"]["folder"]["x-order"] = json!("first");
        assert!(f.check().is_err());
        let mut f = voice();
        f.schema["properties"]["folder"]["x-choices-from"] = json!("secrets");
        assert!(f.check().is_err());
    }

    #[test]
    fn an_untouched_object_field_does_not_become_an_empty_toml_table() {
        let f: Form = serde_json::from_value(json!({
            "file": "ext/desk.toml",
            "title": "Desk",
            "schema": { "type": "object", "properties": {
                "compartment": { "type": "string" },
                "improve": { "type": "object", "properties": {
                    "role": { "type": "string" },
                    "below": { "type": "number" } } } } }
        }))
        .unwrap();
        let out = apply(&f, "", &json!({ "compartment": "acme", "improve": {} })).unwrap();
        assert!(out.contains("compartment = \"acme\""), "{out}");
        assert!(!out.contains("[improve]"), "{out}");
        let out = apply(&f, "", &json!({ "compartment": "acme", "improve": { "role": "improver" } })).unwrap();
        assert!(out.contains("[improve]") && out.contains("role = \"improver\""), "{out}");
    }
}
