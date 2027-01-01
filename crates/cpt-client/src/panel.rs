//! What programs that draw a console panel (`cpt.panel/1`) share: the language asked for,
//! and the buttons.
use serde_json::{json, Value};

/// Whether the `cpt.panel-request/1` asks for Japanese (also when it names no language).
pub fn ja(req: &Value) -> bool {
    req["locale"].as_str() != Some("en")
}

/// The text in the language asked for.
pub fn t<'a>(req: &Value, ja_text: &'a str, en: &'a str) -> &'a str {
    if ja(req) {
        ja_text
    } else {
        en
    }
}

/// A button the panel's own program runs. `fields` (a list) and `confirm` only where given.
pub fn program_action(panel: &str, label: &str, name: String, fields: Value, confirm: Option<String>, tone: &str) -> Value {
    with(json!({ "kind": "program", "panel": panel, "label": label, "name": name, "tone": tone }), fields, confirm)
}

/// A button that runs cpt as the person, in `compartment`.
pub fn person_action(label: &str, argv: Vec<String>, compartment: &str, fields: Value, confirm: Option<String>, tone: &str) -> Value {
    with(json!({ "kind": "person", "label": label, "argv": argv, "compartment": compartment, "tone": tone }), fields, confirm)
}

fn with(mut action: Value, fields: Value, confirm: Option<String>) -> Value {
    if fields.as_array().is_some_and(|f| !f.is_empty()) {
        action["fields"] = fields;
    }
    if let Some(c) = confirm {
        action["confirm"] = json!(c);
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_carries_fields_and_a_question_only_where_given() {
        assert_eq!(
            program_action("desk", "x", "close:a".into(), json!([]), None, "warn"),
            json!({ "kind": "program", "panel": "desk", "label": "x", "name": "close:a", "tone": "warn" })
        );
        assert_eq!(
            person_action("x", vec!["ext".into()], "a", json!([{ "name": "f" }]), Some("sure?".into()), "ok"),
            json!({ "kind": "person", "label": "x", "argv": ["ext"], "compartment": "a", "tone": "ok", "fields": [{ "name": "f" }], "confirm": "sure?" })
        );
        assert_eq!((t(&json!({}), "あ", "a"), t(&json!({ "locale": "en" }), "あ", "a")), ("あ", "a"));
    }
}
