//! cpt's own settings, changed from the console's forms: the LLM contracts and the context
//! windows (operator's files, which the person then accepts) and the compartments' labels
//! (written by cpt, `cpt label set`). The console edits the text (keeping the person's
//! comments), cpt checks it, and only what holds is written.

use crate::source::Source;
use crate::Console;
use serde_json::{json, Value};
use toml_edit::{value, Array, DocumentMut, Item, Table};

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

// The page can select names and return a preview hash, never supply TOML or CLI flags.
fn connector_args(b: &Value) -> Result<Vec<&str>, String> {
    let id = b["compartment"].as_str().filter(|n| cpt_client::name::ok(n)).ok_or("invalid compartment")?;
    let action = b["action"].as_str().ok_or("missing connector action")?;
    let mut args = vec!["connectors", action, id];
    match action {
        "doctor" => {
            if b["hosted"] == true {
                args.push("--hosted");
            }
        }
        "setup" | "remove" => {
            let names = b["names"].as_array().filter(|a| (1..=32).contains(&a.len())).ok_or("select 1 to 32 connectors")?;
            for name in names {
                args.push(name.as_str().filter(|n| !n.starts_with('-') && cpt_client::name::line_ok(n, 128)).ok_or("invalid connector")?);
            }
            if let Some(pin) = b.get("plan") {
                args.extend(["--apply", pin.as_str().filter(|v| cpt_client::is_sha256(v)).ok_or("invalid plan")?]);
            }
        }
        _ => return Err("invalid connector action".into()),
    }
    Ok(args)
}

pub fn connector_setup(c: &Console, b: &Value) -> Result<Value, String> {
    let token = c.source.person.as_deref().ok_or("start the console at a terminal to manage connectors")?;
    let args = connector_args(b)?;
    c.source
        .client(None)
        .env(cpt_client::env::CONSOLE_GRANT, token)
        .call_bounded(&args, "cpt.connector-setup/1", 4 << 20)
        .map(|a| a.value)
        .map_err(|e| e.message)
}

/// Ask the person for `{compartment}`'s missing secrets in the OS's own window. cpt starts the
/// window and keeps what is typed; this console is told only the names. It answers when the
/// person is done, minutes later: it takes what it needs instead of the console, so that no
/// one waits for the console meanwhile.
pub fn secret_setup(source: &Source, lang: &str, b: &Value) -> Result<Value, String> {
    let id = b["compartment"].as_str().filter(|n| cpt_client::name::ok(n)).ok_or("invalid compartment")?;
    source.person_run(None, &["secret", "setup", id, "--window", "--lang", lang])
}

/// Change, add or remove an LLM contract of connections.toml:
/// `{name, agent?, model?, models?, effort?, remove?}` or `{add: "<a cpt llms entry>"}`.
/// cpt merges the change into the file as it is under its lock (`cpt config put` of the
/// edit form): the person's comments and every other contract stay exactly as they are.
pub fn put_llm(c: &Console, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    // Read for the kind check and the sha256 a change made meanwhile is told by; the change
    // itself cpt merges under the file's lock.
    let current = crate::server::read_operator(c, "connections.toml")?;
    let (merge, remove) = llm_edit(current["text"].as_str().unwrap_or_default(), b)?;
    crate::server::merge_operator(c, "connections.toml", merge.as_deref(), &remove, Some(current["sha256"].as_str().unwrap_or_default()))
}

/// Set or remove a model's window or adapter listing in models.toml:
/// `{model, agent?, tier?, context?, output?, remove?}`. Merged by cpt as for [`put_llm`].
pub fn put_window(c: &Console, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    let current = crate::server::read_operator(c, "models.toml")?;
    let (merge, remove) = window_edit(b)?;
    crate::server::merge_operator(c, "models.toml", merge.as_deref(), &remove, Some(current["sha256"].as_str().unwrap_or_default()))
}

/// Write a compartment's label: `{was, text}` as given (`cpt label set`), or the editor's
/// parts `{was, allow, roles?}` as `cpt label edit` — cpt merges them into the label itself,
/// keeping the person's comments and everything the form does not touch.
pub fn put_label(c: &Console, id: &str, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    let was = b["was"].as_str().unwrap_or_default();
    if let Some(t) = b["text"].as_str() {
        let v = c.source.person_send(None, &["label", "set", id], &json!({ "text": t, "was": was }))?;
        return Ok(json!({ "saved": true, "answer": v }));
    }
    let v = c.source.person_send(None, &["label", "edit", id], &label_edit(b, was)?)?;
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
    if b["personal"] == true {
        args.push("--personal".to_owned());
    }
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

/// The change `b` of [`put_llm`] as the edit form cpt merges: the TOML fragment and the
/// removals. The form gives a contract's model, models and effort whole, so those keys are
/// taken away first and the form's own merged in — a replacement that leaves the contract's
/// other keys, the other contracts and the person's comments exactly as they are.
pub fn llm_edit(current: &str, b: &Value) -> Result<(Option<String>, Value), String> {
    let cur: toml::Table = toml::from_str(current).map_err(|e| e.to_string())?;
    if let Some(add) = b["add"].as_str() {
        // A new contract, never keys slipped into one the person already has.
        let new: toml::Table = toml::from_str(add).map_err(|e| e.to_string())?;
        if let Some(name) = new.keys().find(|k| cur.contains_key(*k)) {
            return Err(format!("{name} is already in connections.toml: change it there, or add this under another name"));
        }
        return Ok((Some(format!("{}\n", add.trim())), json!([])));
    }
    let name = b["name"].as_str().unwrap_or_default().trim();
    cpt_client::name::check("a contract", name)?;
    if b["remove"] == true {
        return Ok((None, json!([{ "path": [name] }])));
    }
    let exists = cur.contains_key(name);
    let mut t = Table::new();
    if !exists {
        let agent = b["agent"].as_str().unwrap_or_default().trim();
        if agent.is_empty() {
            return Err("agent: choose the agent this contract uses".into());
        }
        t.insert("kind", value("llm"));
        t.insert("agent", value(agent));
    } else if cur[name].get("kind").and_then(|k| k.as_str()) != Some("llm") {
        return Err(format!("{name} is not an LLM contract"));
    }
    let remove = vec![json!({ "path": [name, "model"] }), json!({ "path": [name, "models"] }), json!({ "path": [name, "effort"] })];
    if let Some(m) = b["model"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        t.insert("model", value(m));
    }
    let models = strings(&b["models"]);
    if !models.is_empty() {
        t.insert("models", value(array(&models)));
    }
    if let Some(e) = b["effort"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        t.insert("effort", value(e));
    }
    let mut d = DocumentMut::new();
    d.insert(name, Item::Table(t));
    Ok((Some(d.to_string()), json!(remove)))
}

/// The change `b` of [`put_window`] as the edit form cpt merges: the model's table whole
/// (taken away first, the form's own merged in), everything else of models.toml untouched.
pub fn window_edit(b: &Value) -> Result<(Option<String>, Value), String> {
    let model = b["model"].as_str().unwrap_or_default().trim();
    if model.is_empty() || model.chars().any(|x| x.is_whitespace() || x.is_control()) {
        return Err("a model's id, without spaces (a trailing * covers its versions)".into());
    }
    let remove = json!([{ "path": ["model", model] }]);
    if b["remove"] == true {
        return Ok((None, remove));
    }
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
    let mut mt = Table::new();
    mt.set_implicit(true);
    mt.insert(model, Item::Table(t));
    let mut d = DocumentMut::new();
    d.insert("model", Item::Table(mt));
    Ok((Some(d.to_string()), remove))
}

/// The label editor's change `{allow?, roles?}` as `cpt label edit` reads it
/// (`{merge, remove, was}`): the form gives allow and the roles whole, so what they replace
/// is taken away first and the form's own merged in — a replacement that leaves the rest of
/// the label, its comments included, exactly as it is. cpt does the merge.
pub fn label_edit(b: &Value, was: &str) -> Result<Value, String> {
    let mut remove = Vec::new();
    let mut d = DocumentMut::new();
    let mut touched = false;
    if !b["allow"].is_null() {
        remove.push(json!({ "path": ["allow"] }));
        d.insert("allow", value(array(&strings(&b["allow"]))));
        touched = true;
    }
    if let Some(roles) = b["roles"].as_array() {
        remove.push(json!({ "path": ["role"] }));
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
        if !rt.is_empty() {
            d.insert("role", Item::Table(rt));
        }
        touched = true;
    }
    if !touched {
        return Err("allow or roles: the label editor's change".into());
    }
    Ok(json!({ "merge": d.to_string(), "remove": remove, "was": was }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connector_selection_is_data_not_options() {
        let mut body = json!({"action":"setup","compartment":"team","names":["docs","chatgpt:calendar"]});
        assert_eq!(connector_args(&body).unwrap(), ["connectors", "setup", "team", "docs", "chatgpt:calendar"]);
        body["plan"] = json!("a".repeat(64));
        assert_eq!(connector_args(&body).unwrap()[5], "--apply");
        body["names"] = json!(["--apply"]);
        assert!(connector_args(&body).is_err());
        body["action"] = json!("doctor");
        body["hosted"] = json!(true);
        assert_eq!(connector_args(&body).unwrap(), ["connectors", "doctor", "team", "--hosted"]);
        body["action"] = json!("detect");
        assert!(connector_args(&body).is_err());
    }

    #[test]
    fn the_edit_form_of_the_settings_changes() {
        // The console only translates the form into the fragment and the removals; cpt does
        // the merge, the comments and the rest of the file kept (its own tests say so).
        let conn = "# mine\n[b-sonnet] # kept\nkind = \"llm\"\nagent = \"claude\"\n\n[crm]\nkind = \"connector\"\n";
        let (merge, remove) =
            llm_edit(conn, &json!({ "name": "b-sonnet", "model": "claude-haiku-5-5", "models": "claude-haiku-5-5, claude-sonnet-5-5", "effort": "low" }))
                .unwrap();
        let v: toml::Table = toml::from_str(merge.as_deref().unwrap()).unwrap();
        assert_eq!(v["b-sonnet"]["model"].as_str(), Some("claude-haiku-5-5"));
        assert_eq!(v["b-sonnet"]["models"].as_array().unwrap().len(), 2);
        let paths: Vec<String> = remove
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["path"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_owned()).collect::<Vec<_>>().join("."))
            .collect();
        assert_eq!(paths, ["b-sonnet.model", "b-sonnet.models", "b-sonnet.effort"], "the form's keys are replaced");
        // Empty values: only the removals, nothing merged for them.
        let (merge, _) = llm_edit(conn, &json!({ "name": "b-sonnet", "model": "", "models": [], "effort": "" })).unwrap();
        let v: toml::Table = toml::from_str(merge.as_deref().unwrap()).unwrap();
        assert!(v["b-sonnet"].get("model").is_none() && v["b-sonnet"].get("models").is_none() && v["b-sonnet"].get("effort").is_none());
        // A new contract is merged in with its kind and agent.
        let (merge, _) = llm_edit(conn, &json!({ "name": "b-gpt", "agent": "codex", "model": "gpt-5" })).unwrap();
        let v: toml::Table = toml::from_str(merge.as_deref().unwrap()).unwrap();
        assert_eq!((v["b-gpt"]["kind"].as_str(), v["b-gpt"]["agent"].as_str()), (Some("llm"), Some("codex")));
        assert!(llm_edit(conn, &json!({ "name": "crm", "model": "x" })).is_err(), "only LLM contracts");
        let (merge, remove) = llm_edit(conn, &json!({ "name": "b-gpt", "remove": true })).unwrap();
        assert!(merge.is_none() && remove[0]["path"] == json!(["b-gpt"]));
        assert!(llm_edit(conn, &json!({ "name": "mine", "model": "m" })).is_err(), "a new contract chooses its agent");
        assert!(llm_edit(conn, &json!({ "name": "Mine", "agent": "codex" })).is_err(), "the shared name rules apply");
        // The add form is the fragment as given.
        let (merge, remove) = llm_edit(conn, &json!({ "add": "[b-x]\nkind = \"llm\"\n" })).unwrap();
        assert!(merge.as_deref().unwrap().contains("[b-x]") && remove.as_array().unwrap().is_empty());

        let e = llm_edit(conn, &json!({ "add": "[b-sonnet]\nkind = \"llm\"\neffort = \"low\"\n" })).unwrap_err();
        assert!(e.contains("b-sonnet is already"), "an existing contract is not added to: {e}");

        let (merge, remove) = window_edit(&json!({ "model": "my-model-*", "context": "200,000", "output": 8000 })).unwrap();
        let v: toml::Table = toml::from_str(merge.as_deref().unwrap()).unwrap();
        assert_eq!(v["model"]["my-model-*"]["context"].as_integer(), Some(200_000));
        assert_eq!(remove[0]["path"], json!(["model", "my-model-*"]), "the model's table is replaced");
        assert!(window_edit(&json!({ "model": "m", "context": 0 })).is_err());
        assert!(window_edit(&json!({ "model": "m", "agent": "codex", "output": "many" })).is_err());
        assert!(window_edit(&json!({ "model": "m" })).is_err(), "context or agent is required");
        let (merge, _) = window_edit(&json!({ "model": "gpt-6.2", "agent": "codex", "tier": "deep" })).unwrap();
        let v: toml::Table = toml::from_str(merge.as_deref().unwrap()).unwrap();
        assert_eq!(v["model"]["gpt-6.2"]["agent"].as_str(), Some("codex"));
        assert_eq!(v["model"]["gpt-6.2"]["tier"].as_str(), Some("deep"));
        assert!(v["model"]["gpt-6.2"].get("context").is_none(), "a listing need not know the window");
        let (merge, remove) = window_edit(&json!({ "model": "m", "remove": true })).unwrap();
        assert!(merge.is_none() && remove[0]["path"] == json!(["model", "m"]));

        // The editor's parts become the edit form: what they replace is removed first, the
        // form's own are the merge; cpt keeps the rest of the label (its comments included).
        let e = label_edit(&json!({ "allow": ["claude", "b-sonnet"], "roles": [{ "name": "reviewer", "llms": ["b-sonnet"], "write": ["review"], "shell": false, "connections": null }] }), "was").unwrap();
        assert_eq!(e["was"], "was");
        let paths: Vec<&str> = e["remove"].as_array().unwrap().iter().map(|r| r["path"][0].as_str().unwrap()).collect();
        assert_eq!(paths, ["allow", "role"]);
        let v: toml::Table = toml::from_str(e["merge"].as_str().unwrap()).unwrap();
        assert_eq!(v["allow"].as_array().unwrap().len(), 2);
        assert_eq!(v["role"]["reviewer"]["shell"].as_bool(), Some(false));
        assert!(v["role"]["reviewer"].get("connections").is_none(), "absent narrows nothing");
        let e = label_edit(&json!({ "roles": [] }), "").unwrap();
        assert!(toml::from_str::<toml::Table>(e["merge"].as_str().unwrap()).unwrap().is_empty(), "no roles: nothing to merge, only role removed");
        assert!(label_edit(&json!({}), "").is_err());
    }
}
