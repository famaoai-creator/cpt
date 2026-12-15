//! cpt's own settings, changed from the console's forms: the LLM contracts and the context
//! windows (operator's files, which the person then accepts) and the compartments' labels
//! (written by cpt, `cpt label set`). The console edits the text (keeping the person's
//! comments), cpt checks it, and only what holds is written.

use crate::Console;
use serde_json::{json, Value};
use toml_edit::{value, Array, DocumentMut, Item, Table};

fn doc(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>().map_err(|e| e.to_string())
}

fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect(),
        Value::String(s) => s.split([',', '\n']).map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect(),
        _ => vec![],
    }
}

fn array(v: &[String]) -> Array {
    let mut a = Array::new();
    for x in v {
        a.push(x.as_str());
    }
    a
}

/// Set `key` to the text, or take it away when the text is empty.
fn set_or_remove(t: &mut Table, key: &str, v: &Value) {
    match v.as_str().map(str::trim) {
        Some(s) if !s.is_empty() => {
            t.insert(key, value(s));
        }
        _ => {
            t.remove(key);
        }
    }
}

fn need_person(c: &Console) -> Result<(), String> {
    if c.source.person.is_none() {
        return Err("this console acts for no one: start it at a terminal to change cpt's settings".into());
    }
    Ok(())
}

/// Change, add or remove an LLM contract of connections.toml:
/// `{name, agent?, model?, models?, effort?, remove?}` or `{add: "<a cpt llms entry>"}`.
pub fn put_llm(c: &Console, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    // Read and written through cpt, which checks the text as it reads connections.toml; the
    // sha256 read keeps a change made meanwhile from being lost.
    let current = crate::server::read_operator(c, "connections.toml")?;
    let text = current["text"].as_str().unwrap_or_default();
    let new = llm_text(text, b)?;
    let was = current["sha256"].as_str().unwrap_or_default();
    crate::server::write_operator(c, "connections.toml", &new, Some(was))?;
    Ok(json!({ "saved": true, "accept": true }))
}

/// Set or remove a model's window or adapter listing in models.toml:
/// `{model, agent?, tier?, context?, output?, remove?}`.
pub fn put_window(c: &Console, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    let current = crate::server::read_operator(c, "models.toml")?;
    let text = current["text"].as_str().unwrap_or_default();
    let new = window_text(text, b)?;
    let was = current["sha256"].as_str().unwrap_or_default();
    crate::server::write_operator(c, "models.toml", &new, Some(was))?;
    Ok(json!({ "saved": true, "accept": true }))
}

/// Write a compartment's label: `{was, text}` as given, or `{was, allow, roles?}` into its text.
pub fn put_label(c: &Console, id: &str, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    let labels = c.source.json(None, &["label", "show"], "cpt.labels/1")?;
    let l = labels["items"].as_array().into_iter().flatten().find(|l| l["compartment"] == id).ok_or(format!("no compartment {id}"))?;
    let was = b["was"].as_str().unwrap_or_default();
    let text = label_text(l["text"].as_str().unwrap_or_default(), b)?;
    let v = c.source.person_send(None, &["label", "set", id], &json!({ "text": text, "was": was }))?;
    Ok(json!({ "saved": true, "answer": v }))
}

/// Make a compartment through cpt (`cpt new`), as the person. Its label allows nothing at
/// first; the console only asks cpt to do its own checked creation, it does not write the
/// tree itself.
pub fn new_compartment(c: &Console, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    let name = b["name"].as_str().unwrap_or_default().trim();
    if name.is_empty() {
        return Err("name: the compartment's name".into());
    }
    let mut args = vec!["new".to_owned(), name.to_owned()];
    for (key, flag) in [("until", "--until"), ("grace", "--grace"), ("end", "--end")] {
        let v = b[key].as_str().unwrap_or_default().trim();
        if !v.is_empty() {
            args.push(flag.to_owned());
            args.push(v.to_owned());
        }
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let v = c.source.person_run(None, &refs)?;
    Ok(json!({ "saved": true, "answer": v }))
}

/// connections.toml's text with the change `b` made (see [`put_llm`]).
pub fn llm_text(text: &str, b: &Value) -> Result<String, String> {
    Ok(if let Some(add) = b["add"].as_str() {
        format!("{}\n{}\n", text.trim_end(), add.trim())
    } else {
        let name = b["name"].as_str().unwrap_or_default().trim();
        cpt_client::name::check("a contract", name)?;
        let mut d = doc(text)?;
        if b["remove"] == true {
            d.remove(name);
        } else {
            let exists = d.contains_key(name);
            let t = d.entry(name).or_insert(Item::Table(Table::new())).as_table_mut().ok_or(format!("{name} is not a table"))?;
            if !exists {
                let agent = b["agent"].as_str().unwrap_or_default().trim();
                if agent.is_empty() {
                    return Err("agent: choose the agent this contract uses".into());
                }
                t.insert("kind", value("llm"));
                t.insert("agent", value(agent));
            } else if t.get("kind").and_then(|k| k.as_str()) != Some("llm") {
                return Err(format!("{name} is not an LLM contract"));
            }
            set_or_remove(t, "model", &b["model"]);
            let models = strings(&b["models"]);
            if models.is_empty() {
                t.remove("models");
            } else {
                t.insert("models", value(array(&models)));
            }
            set_or_remove(t, "effort", &b["effort"]);
        }
        d.to_string()
    })
}

/// models.toml's text with the change `b` made (see [`put_window`]).
pub fn window_text(text: &str, b: &Value) -> Result<String, String> {
    let model = b["model"].as_str().unwrap_or_default().trim();
    if model.is_empty() || model.chars().any(|x| x.is_whitespace() || x.is_control()) {
        return Err("a model's id, without spaces (a trailing * covers its versions)".into());
    }
    let mut d = doc(text)?;
    let models = d.entry("model").or_insert(Item::Table(Table::new())).as_table_mut().ok_or("model is not a table")?;
    models.set_implicit(true);
    if b["remove"] == true {
        models.remove(model);
    } else {
        let num = |k: &str| b[k].as_u64().or_else(|| b[k].as_str().and_then(|s| s.replace([',', '_'], "").trim().parse().ok()));
        let given = |k: &str| b[k].as_u64().is_some() || b[k].as_str().is_some_and(|s| !s.trim().is_empty());
        let context = num("context").filter(|x| *x > 0);
        if context.is_none() && given("context") {
            return Err("context: a positive number of tokens".into());
        }
        let output = num("output").filter(|x| *x > 0);
        if output.is_none() && given("output") {
            return Err("output: a positive number of tokens".into());
        }
        let agent = b["agent"].as_str().unwrap_or_default().trim();
        if agent.chars().any(|x| x.is_whitespace() || x.is_control()) {
            return Err("agent: one word, as cpt agents names it".into());
        }
        if context.is_none() && agent.is_empty() {
            return Err("context or agent: a model the adapter does not list needs its agent; a context window alone may also be set".into());
        }
        let mut t = Table::new();
        if let Some(context) = context {
            t.insert("context", value(context as i64));
        }
        if let Some(o) = output {
            t.insert("output", value(o as i64));
        }
        if !agent.is_empty() {
            t.insert("agent", value(agent));
        }
        let tier = b["tier"].as_str().unwrap_or_default().trim();
        if !tier.is_empty() {
            if tier.chars().any(|x| x.is_whitespace() || x.is_control()) {
                return Err("tier: one word (fast, balanced or deep)".into());
            }
            t.insert("tier", value(tier));
        }
        models.insert(model, Item::Table(t));
    }
    Ok(d.to_string())
}

/// A label's text with the change `b` made: its own `text`, or `allow` and `roles` set in
/// the current text (see [`put_label`]).
pub fn label_text(current: &str, b: &Value) -> Result<String, String> {
    Ok(if let Some(t) = b["text"].as_str() {
        t.to_owned()
    } else {
        let mut d = doc(current)?;
        if !b["allow"].is_null() {
            d.insert("allow", value(array(&strings(&b["allow"]))));
        }
        if let Some(roles) = b["roles"].as_array() {
            let mut rt = Table::new();
            rt.set_implicit(true);
            for r in roles {
                let name = r["name"].as_str().unwrap_or_default().trim();
                if name.is_empty() {
                    continue;
                }
                let mut t = Table::new();
                for k in ["llms", "connections", "write", "devices"] {
                    // Absent: narrows nothing; given (even empty): only these.
                    if let Some(given) = r.get(k).filter(|v| !v.is_null()) {
                        t.insert(k, value(array(&strings(given))));
                    }
                }
                if let Some(s) = r["shell"].as_bool() {
                    t.insert("shell", value(s));
                }
                set_or_remove(&mut t, "instructions", &r["instructions"]);
                rt.insert(name, Item::Table(t));
            }
            d.remove("role");
            if !rt.is_empty() {
                d.insert("role", Item::Table(rt));
            }
        }
        d.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_keep_the_rest_and_the_comments() {
        let conn = "# mine\n[b-sonnet] # kept\nkind = \"llm\"\nagent = \"claude\"\nmodel = \"claude-sonnet-5-5\"\n\n[crm]\nkind = \"connector\"\n";
        let t = llm_text(conn, &json!({ "name": "b-sonnet", "model": "claude-haiku-5-5", "models": "claude-haiku-5-5, claude-sonnet-5-5", "effort": "low" }))
            .unwrap();
        assert!(t.contains("# mine") && t.contains("# kept") && t.contains("[crm]"), "{t}");
        let v: toml::Table = toml::from_str(&t).unwrap();
        assert_eq!(v["b-sonnet"]["model"].as_str(), Some("claude-haiku-5-5"));
        assert_eq!(v["b-sonnet"]["models"].as_array().unwrap().len(), 2);
        let t = llm_text(&t, &json!({ "name": "b-sonnet", "model": "", "models": [], "effort": "" })).unwrap();
        let v: toml::Table = toml::from_str(&t).unwrap();
        assert!(v["b-sonnet"].get("model").is_none() && v["b-sonnet"].get("models").is_none(), "{t}");
        let t = llm_text(&t, &json!({ "name": "b-gpt", "agent": "codex", "model": "gpt-5" })).unwrap();
        let v: toml::Table = toml::from_str(&t).unwrap();
        assert_eq!((v["b-gpt"]["kind"].as_str(), v["b-gpt"]["agent"].as_str()), (Some("llm"), Some("codex")));
        assert!(llm_text(&t, &json!({ "name": "crm", "model": "x" })).is_err(), "only LLM contracts");
        assert!(!toml::from_str::<toml::Table>(&llm_text(&t, &json!({ "name": "b-gpt", "remove": true })).unwrap()).unwrap().contains_key("b-gpt"));

        let w = window_text("# w\n", &json!({ "model": "my-model-*", "context": "200,000", "output": 8000 })).unwrap();
        let v: toml::Table = toml::from_str(&w).unwrap();
        assert_eq!(v["model"]["my-model-*"]["context"].as_integer(), Some(200_000));
        assert!(w.contains("# w"));
        assert!(window_text("", &json!({ "model": "m", "context": 0 })).is_err());
        assert!(window_text("", &json!({ "model": "m", "agent": "codex", "output": "many" })).is_err());
        assert!(window_text("", &json!({ "model": "m" })).is_err(), "context or agent is required");
        let w = window_text("", &json!({ "model": "gpt-6.2", "agent": "codex", "tier": "deep" })).unwrap();
        let v: toml::Table = toml::from_str(&w).unwrap();
        assert_eq!(v["model"]["gpt-6.2"]["agent"].as_str(), Some("codex"));
        assert_eq!(v["model"]["gpt-6.2"]["tier"].as_str(), Some("deep"));
        assert!(v["model"]["gpt-6.2"].get("context").is_none(), "a listing need not know the window");
        assert!(llm_text("", &json!({ "name": "mine", "model": "m" })).is_err(), "a new contract chooses its agent");
        assert!(llm_text("", &json!({ "name": "Mine", "agent": "codex" })).is_err(), "the shared name rules apply");

        let label = "# acme\ncompartment = \"company-a\"\nallow = [\"claude\"]\n\n[intake.mail]\nkind = \"folder\"\n";
        let t = label_text(label, &json!({ "allow": ["claude", "b-sonnet"], "roles": [{ "name": "reviewer", "llms": ["b-sonnet"], "write": ["review"], "shell": false, "connections": null }] })).unwrap();
        let v: toml::Table = toml::from_str(&t).unwrap();
        assert_eq!(v["allow"].as_array().unwrap().len(), 2);
        assert_eq!(v["role"]["reviewer"]["shell"].as_bool(), Some(false));
        assert!(v["role"]["reviewer"].get("connections").is_none(), "absent narrows nothing");
        assert!(t.contains("# acme") && t.contains("[intake.mail]"), "the rest stays: {t}");
    }
}
