//! What the settings and the kits' pages do, for the server's routes: each reads what it
//! needs from cpt again (never the page's copy) and writes only through cpt.
//!
//! * [`kits`]: every installed kit's page ([`crate::guide`]) for a compartment, with its Works.
//! * [`adopt`]: add what a kit requests to the label (`cpt label edit`, the person's) or to an
//!   operator's file (`cpt config put` of the edit form, then the person's `cpt ext accept`).
//! * [`drop_file`]: give a kit its input, in a drop intake's folder (as `cpt intake status`
//!   names it), for `cpt intake poll` to take in.
//! * [`label_check`]: what a label change would widen, as cpt says it (`cpt label check`).
//! * [`forms`] / [`put_form`]: the projects' settings forms ([`crate::form`]).

use crate::guide;
use crate::Console;
use serde_json::{json, Value};
use std::path::PathBuf;

fn ja(c: &Console) -> bool {
    c.config.locale != "en"
}

fn need_person(c: &Console) -> Result<(), String> {
    if !c.source.acts() {
        return Err("this console acts for no one: start it at a terminal (cpt-console gui) to do this from here".into());
    }
    Ok(())
}

fn items(v: &Value) -> Vec<Value> {
    v.get("items").and_then(Value::as_array).or(v.as_array()).cloned().unwrap_or_default()
}

/// Whether the operator's files are as the person accepted them (`cpt ext status`).
fn accepted(c: &Console) -> bool {
    c.source.json(None, &["ext", "status"], "cpt.ext-status/1").map(|v| v["accepted"] != false).unwrap_or(false)
}

/// The installed kits, each as its page for `compartment`, with the Works its recipes opened.
pub fn kits(c: &Console, compartment: Option<&str>) -> Result<Value, String> {
    // With one compartment to add to, there is nothing to choose.
    let own: Vec<&str> = c.source.compartments.iter().map(|(n, _)| n.as_str()).filter(|n| *n != "common").collect();
    let compartment = compartment.or(match own[..] {
        [only] => Some(only),
        _ => None,
    });
    let list = items(&c.source.json(None, &["kit", "list"], "cpt.kit-list/1")?);
    let accepted = accepted(c);
    let works = compartment
        .map(|comp| c.source.json(None, &["work", "list", "--compartment", comp], "cpt.work-list/2").map(|v| items(&v)).unwrap_or_default())
        .unwrap_or_default();
    let mut out = Vec::new();
    for k in &list {
        let name = k["kit"].as_str().unwrap_or_default();
        let mut args = vec!["kit", "status", name];
        if let Some(comp) = compartment {
            args.extend(["--compartment", comp]);
        }
        let st = c.source.json_status(None, &args, "cpt.kit-status/1");
        let mut page = guide::kit_page(k, st.as_ref().map_err(String::as_str), accepted, compartment, ja(c));
        let recipes: Vec<String> = page["recipes"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(str::to_owned)).collect();
        page["works"] = json!(guide::works_of(&works, &recipes).into_iter().take(50).collect::<Vec<_>>());
        out.push(page);
    }
    Ok(json!({ "items": out, "compartment": compartment, "accepted": accepted, "person": c.source.acts(),
               "compartments": c.source.compartments.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>() }))
}

/// What cpt says of a label text for `compartment` (`cpt label check`): `{ok, widens?, error?}`.
pub fn check_label(c: &Console, compartment: &str, text: &str) -> Result<Value, String> {
    c.source.send(&["label", "check", compartment], &json!({ "text": text }), "cpt.label-check/1")
}

/// What a change of the label editor (`{allow?, roles?}` or `{text}`) would widen, and the
/// text it would write: cpt answers it of the edit form (`cpt label check`), so what the
/// person is shown is what cpt would write, comments and all.
pub fn label_check(c: &Console, compartment: &str, b: &Value) -> Result<Value, String> {
    if let Some(t) = b["text"].as_str() {
        let mut v = check_label(c, compartment, t)?;
        v["text"] = json!(t);
        return Ok(v);
    }
    let input = crate::settings::label_edit(b, "")?;
    c.source.send(&["label", "check", compartment], &input, "cpt.label-check/1")
}

/// Adopt one request of a kit (`{kit, compartment, request, widen?}`), from the kit's own
/// text as cpt gives it now. A label change that widens the label is written only when the
/// person said so (`widen: true`, after seeing what it widens).
pub fn adopt(c: &Console, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    let kit = b["kit"].as_str().ok_or("kit")?;
    let request = b["request"].as_str().ok_or("request: label, connections or autonomy")?;
    let compartment = b["compartment"].as_str();
    let mut args = vec!["kit", "status", kit];
    if let Some(comp) = compartment {
        args.extend(["--compartment", comp]);
    }
    let st = c.source.json_status(None, &args, "cpt.kit-status/1")?;
    let r = st["requests"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["request"].as_str().unwrap_or("label") == request)
        .ok_or(format!("{kit} requests no {request}"))?;
    if r["adopted"] == true {
        return Ok(json!({ "saved": false, "already": true }));
    }
    let text = r["text"].as_str().unwrap_or_default();
    if compartment.is_none() && guide::needs_compartment(r) {
        return Err("this request is of one compartment: choose which first".into());
    }
    match request {
        "label" => {
            let comp = compartment.ok_or("a label request is adopted into one compartment: choose it")?;
            merge_label(c, comp, text, b["widen"] == true)
        }
        "connections" => {
            // Merged by cpt under the file's lock (cpt config put of the edit form): the
            // person's comments and the rest of the file stay exactly as they are.
            // What they set otherwise stays (the page showed it side by side).
            crate::server::merge_missing(c, "connections.toml", text)
        }
        "autonomy" => {
            // autonomy.toml is no file cpt config put writes: a rule of the policy is the
            // person's grant, so it is proposed, and their one word in cpt queue applies it
            // — as cpt kit adopt does. Proposing the same twice is one proposal.
            // Only the rules the policy does not have (cpt kit status says which): the whole
            // request would add again, bare, one the person narrowed.
            let missing = r["missing"].as_str().ok_or("cpt kit status did not say which rules are missing: update cpt")?;
            let v = c.source.send(&["autonomy", "propose"], &json!({ "rules": missing, "why": format!("the kit {kit} asks it") }), "cpt.proposal/1")?;
            Ok(json!({ "saved": false, "proposed": true, "proposal": v["id"], "queue": true }))
        }
        other => Err(format!("{other}: label, connections or autonomy")),
    }
}

/// Merge `text` into one compartment's label: conflicts and what it widens are answered
/// instead of written, until the person has seen the widening (`widen`).
fn merge_label(c: &Console, comp: &str, text: &str, widen: bool) -> Result<Value, String> {
    let check = check_merge(c, comp, text)?;
    if check["conflicts"].as_array().is_some_and(|x| !x.is_empty()) {
        return Ok(json!({ "saved": false, "conflicts": check["conflicts"] }));
    }
    if let Some(w) = check["widens"].as_str() {
        if !widen {
            return Ok(json!({ "saved": false, "widens": w, "text": check["text"] }));
        }
    }
    // Written only into the label that was checked: what it widens and what conflicts
    // was said of that one, and a change made meanwhile is looked at again.
    let was = check["before_sha256"].as_str().ok_or("cpt label check did not say which label it checked: update cpt")?;
    let v = c.source.person_send(None, &["label", "edit", comp], &json!({ "merge": text, "was": was }))?;
    crate::own::wrote_label(comp);
    Ok(json!({ "saved": true, "answer": v, "widens": check["widens"] }))
}

fn check_merge(c: &Console, comp: &str, text: &str) -> Result<Value, String> {
    // cpt computes the merged text (the edit form of cpt label check): what the
    // person is shown is what cpt would write, comments and all. Conflicts — what
    // the label already says differently — are the person's to reconcile first.
    let check = c.source.send(&["label", "check", comp], &json!({ "merge": text }), "cpt.label-check/1")?;
    if check["ok"] != true {
        return Err(check["error"].as_str().unwrap_or("cpt does not take it").to_owned());
    }
    Ok(check)
}

/// Add the roles an accepted form needs to one compartment's label (`{compartment, widen?}`).
/// A role the label already has is the person's and stays as it is.
pub fn form_roles(c: &Console, name: &str, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    let comp = b["compartment"].as_str().ok_or("compartment")?;
    let form = accepted_form(c, name)?;
    match lacking_roles(&labels(c)?, &form, comp)? {
        Some(text) => merge_label(c, comp, &text, b["widen"] == true),
        None => Ok(json!({ "saved": false, "already": true })),
    }
}

fn labels(c: &Console) -> Result<Vec<Value>, String> {
    Ok(items(&c.source.json(None, &["label", "show"], "cpt.labels/1")?))
}

/// The roles of the form this compartment's label does not have, as label text.
fn lacking_roles(labels: &[Value], form: &crate::form::Form, comp: &str) -> Result<Option<String>, String> {
    let label = labels.iter().find(|l| l["compartment"] == comp).ok_or(format!("no compartment {comp}"))?;
    if let Some(e) = label["error"].as_str() {
        return Err(e.to_owned());
    }
    let have: Vec<&str> = label["label"]["roles"].as_array().into_iter().flatten().filter_map(|r| r["name"].as_str()).collect();
    Ok(form.missing_roles(&have))
}

/// Set an extension up in one go, from the form its project gives now: `{project, sha256,
/// compartments, values, if_sha256, panels?, widen?}`. The roles, the settings and the panels
/// are checked before anything is written; then the roles each compartment lacks, the settings, the form and the panels
/// not registered yet are written, and one accept of the person puts them in effect. `check`:
/// only what each compartment's label would widen.
pub fn setup_form(c: &Console, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    if !accepted(c) {
        return Err("changes wait for cpt ext accept: accept them first".into());
    }
    let contribution = crate::server::available_contribution(c, b)?;
    let crate::project_panel::Body::Form(form) = &contribution.body else { return Err("not a settings form".into()) };
    let labels = labels(c)?;
    let mut roles = Vec::new();
    let mut said = Vec::new();
    for comp in b["compartments"].as_array().into_iter().flatten() {
        let comp = comp.as_str().ok_or("compartments: names")?;
        let Some(text) = lacking_roles(&labels, form, comp)? else { continue };
        let check = check_merge(c, comp, &text)?;
        if check["conflicts"].as_array().is_some_and(|x| !x.is_empty()) {
            return Err(format!("{comp}: its label already says something else: {}", check["conflicts"]));
        }
        said.push(json!({ "compartment": comp, "widens": check["widens"] }));
        roles.push((comp, text));
    }
    if b["check"] == true {
        return Ok(json!({ "saved": false, "roles": said }));
    }
    if b["widen"] != true && said.iter().any(|r| r["widens"].is_string()) {
        return Ok(json!({ "saved": false, "roles": said, "problems": ["roles would be added: look at what they may do first"] }));
    }
    let (text, was) = form_text(c, &format!("project-{}", contribution.project), form, b)?;
    let panels = json!({ "panels": b["panels"], "replace": false });
    let has_panels = b["panels"].as_array().is_some_and(|p| !p.is_empty());
    if has_panels {
        crate::ext_setup::check_panels(c, &panels)?;
    }
    for (comp, text) in roles {
        let v = merge_label(c, comp, &text, true)?;
        if v["saved"] != true {
            return Err(format!("{comp}: its label changed meanwhile: look at it again"));
        }
    }
    crate::server::write_operator(c, &form.file, &text, Some(&was))?;
    crate::project_panel::install_contribution_with_layout(&contribution, &c.path, &crate::server::OnPage(c), false)?;
    if has_panels {
        crate::ext_setup::put_panels(c, &panels)?;
    }
    Ok(json!({ "saved": true, "accept": true, "file": form.file }))
}

/// The most a dropped file may weigh: a transcript or a document, not a recording.
pub const MAX_DROP: usize = 512 << 10;

/// Give a kit its input: `{compartment, intake, name, text}` written as a new file in the
/// folder cpt names for that drop intake, inside the compartment's folder only.
pub fn drop_file(c: &Console, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    let comp = b["compartment"].as_str().ok_or("compartment")?;
    let intake = b["intake"].as_str().ok_or("intake")?;
    let name = b["name"].as_str().unwrap_or_default().trim();
    let text = b["text"].as_str().ok_or("text: the file's content")?;
    if text.len() > MAX_DROP {
        return Err(format!("a dropped file is at most {} KiB", MAX_DROP >> 10));
    }
    let plain = !name.is_empty() && name.len() <= 120 && !name.starts_with('.') && !name.chars().any(|ch| ch.is_control() || "/\\:".contains(ch));
    if !plain {
        return Err("name: a plain file name (no folders, not starting with a dot)".into());
    }
    let status = c.source.json(None, &["intake", "status"], "cpt.intake-status/1")?;
    let into = items(&status)
        .into_iter()
        .find(|r| r["compartment"] == comp && r["source"] == intake && r["kind"] == "drop")
        .and_then(|r| r["drop_into"].as_str().map(PathBuf::from))
        .ok_or(format!("{comp} has no drop intake {intake:?} (its label needs [intake.{intake}] kind = \"drop\")"))?;
    let folder = c.source.folder(comp).ok_or(format!("no compartment {comp}"))?.to_path_buf();
    let others: Vec<PathBuf> = c.source.compartments.iter().filter(|(n, _)| n != comp).filter_map(|(_, d)| d.canonicalize().ok()).collect();
    let not_ours = || format!("{}: the drop folder is not in {comp}'s folder", into.display());
    // Checked before a folder is made, and again after: nothing is made through a link.
    let mut there = into.as_path();
    while std::fs::symlink_metadata(there).is_err() {
        there = there.parent().ok_or_else(not_ours)?;
    }
    if crate::review::inside(&folder, &others, there).is_none() || into.components().any(|x| x == std::path::Component::ParentDir) {
        return Err(not_ours());
    }
    std::fs::create_dir_all(&into).map_err(|e| format!("{}: {e}", into.display()))?;
    let into = crate::review::inside(&folder, &others, &into).ok_or_else(not_ours)?;
    let path = into.join(name);
    crate::review::write_new(&path, text.as_bytes()).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("{name} is there already: give another name"),
        _ => format!("{}: {e}", path.display()),
    })?;
    Ok(json!({ "saved": true, "path": path, "next": format!("cpt intake poll takes it in (the {intake} intake of {comp})") }))
}

/// The projects' forms, with the values of their files and the lists their choices come from.
pub fn forms(c: &Console) -> Value {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    let accepted = accepted(c);
    let mut pending = None;
    // While any operator file waits for accept, cpt refuses to hand the extension
    // registration to programs. The page may still show that registration as data (it
    // runs nothing): parse the same file text through the same checks.
    if c.ext.forms.is_empty() && !accepted && c.source.acts() {
        match crate::server::read_operator(c, "ext/console.toml") {
            Ok(v) if v["exists"] == true => {
                let text = v["text"].as_str().unwrap_or_default();
                let path = std::path::PathBuf::from(v["path"].as_str().unwrap_or_default());
                match crate::extension::Extensions::from_operator_text(text, &path) {
                    Ok(x) => pending = Some(x),
                    Err(e) => problems.push(e),
                }
            }
            Ok(_) => {}
            Err(e) => problems.push(e),
        }
    }
    if let Some(x) = pending.as_ref() {
        problems.extend(x.problems.iter().cloned());
    }
    let registered = pending.as_ref().unwrap_or(&c.ext);
    for f in registered.forms() {
        match f {
            Ok((name, form)) => {
                let mut item = form_settings(c, &form);
                item["name"] = json!(name);
                item["form"] = json!(form);
                out.push(item);
            }
            Err(e) => problems.push(e),
        }
    }
    json!({ "items": out, "problems": problems, "person": c.source.acts(), "accepted": accepted })
}

/// What a form's file says now: the form's values, the file's sha256, whether it has keys the
/// form does not name, and why it could not be read.
pub(crate) fn form_settings(c: &Console, form: &crate::form::Form) -> Value {
    match crate::server::read_operator(c, &form.file) {
        Ok(v) => {
            let text = v["text"].as_str().unwrap_or_default();
            let (values, error) = match crate::form::values(form, text) {
                Ok(x) => (x, Value::Null),
                Err(e) => (Value::Null, json!(e)),
            };
            json!({ "values": values, "sha256": v["sha256"], "others": crate::form::has_others(form, text), "error": error })
        }
        Err(e) => json!({ "values": null, "sha256": null, "others": false, "error": e }),
    }
}

/// A registered form, only while nothing waits for accept.
fn accepted_form(c: &Console, name: &str) -> Result<crate::form::Form, String> {
    // Other consoles and the CLI can change the approval state without reloading us.
    if !accepted(c) {
        return Err(format!("form {name} waits for cpt ext accept: accept the pending registration before changing it again"));
    }
    c.ext.forms().into_iter().flatten().find(|(n, _)| n == name).map(|(_, f)| f).ok_or(format!("no form {name}"))
}

/// Save a form: `{values, if_sha256}` set in its file's current text, written through cpt.
pub fn put_form(c: &Console, name: &str, b: &Value) -> Result<Value, String> {
    need_person(c)?;
    let form = accepted_form(c, name)?;
    let (text, was) = form_text(c, name, &form, b)?;
    let (_, sha256) = crate::server::write_operator(c, &form.file, &text, Some(&was))?;
    Ok(json!({ "saved": true, "accept": true, "sha256": sha256 }))
}

/// The file's text with `{values, if_sha256}` set, checked and not written, and the sha256 of
/// the text it was made from.
fn form_text(c: &Console, name: &str, form: &crate::form::Form, b: &Value) -> Result<(String, String), String> {
    let now = crate::server::read_operator(c, &form.file)?;
    let was = now["sha256"].as_str().unwrap_or_default();
    if b["if_sha256"].as_str().is_some_and(|w| w != was) {
        return Err(format!("{} changed since it was read: read it again", form.file));
    }
    let text = crate::form::apply(form, now["text"].as_str().unwrap_or_default(), &b["values"])?;
    // The project that reads the file says whether it holds, when it registered a check.
    let settings: Value = toml::from_str::<toml::Table>(&text).map_err(|e| e.to_string()).and_then(|t| serde_json::to_value(t).map_err(|e| e.to_string()))?;
    // One being set up for the first time has no registration, so no check either.
    let problems = if c.ext.has_form(name) { c.ext.check_form(&c.source, name, &form.file, &settings, &text)? } else { Vec::new() };
    if !problems.is_empty() {
        return Err(problems.join(" / "));
    }
    Ok((text, was.to_owned()))
}
