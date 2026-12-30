//! Writing the console's own extension registration (`ext/console.toml`) from the GUI.
//!
//! This is only a safer editor for a governed operator file: the program is never run to
//! register it, its bytes are pinned by sha256, the whole file is written through cpt
//! (`cpt config put`), and the change then waits for the person's `cpt ext accept` exactly
//! as a hand-written registration does.

use crate::server::{read_operator, write_operator};
use crate::Console;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use toml_edit::{value, Array, ArrayOfTables, DocumentMut, Item, Table};

pub const REGISTRATION_FILE: &str = "ext/console.toml";
const MAX_ARGS: usize = 32;
const MAX_ARG_CHARS: usize = 1024;
const MAX_PATH_CHARS: usize = 4096;

fn doc(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>().map_err(|e| e.to_string())
}

fn control_free(what: &str, s: &str, max: usize) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err(format!("{what} is needed"));
    }
    if s.chars().count() > max || s.chars().any(cpt_client::name::control) {
        return Err(format!("{what}: up to {max} characters, with no control character"));
    }
    Ok(s.to_owned())
}

struct CommandSpec {
    program: String,
    args: Vec<String>,
    timeout: u64,
    sha256: String,
}

/// A command the person asks to pin. It is inspected, never executed: registration itself
/// must not become a way to run a program before the person accepts it.
fn command_spec(b: &Value, default_timeout: u64, max_timeout: u64) -> Result<CommandSpec, String> {
    let program = control_free("program", b["program"].as_str().unwrap_or_default(), MAX_PATH_CHARS)?;
    let path = Path::new(&program);
    if !path.is_absolute() {
        return Err("program: an absolute path".into());
    }
    if !path.is_file() {
        return Err(format!("program {program}: no such file"));
    }
    if !executable(path) {
        return Err(format!("program {program}: not executable"));
    }
    let mut args = Vec::new();
    match &b["args"] {
        Value::Array(items) => {
            if items.len() > MAX_ARGS {
                return Err(format!("args: at most {MAX_ARGS}"));
            }
            for x in items {
                let Some(x) = x.as_str() else { return Err("args: texts".into()) };
                if x.chars().count() > MAX_ARG_CHARS || x.chars().any(cpt_client::name::control) {
                    return Err(format!("an argument: up to {MAX_ARG_CHARS} characters, with no control character"));
                }
                args.push(x.to_owned());
            }
        }
        Value::Null => {}
        _ => return Err("args: a list of texts".into()),
    }
    let timeout = match &b["timeout"] {
        Value::Null => default_timeout,
        Value::Number(n) => n.as_u64().ok_or("timeout: a whole number of seconds")?,
        _ => return Err("timeout: a whole number of seconds".into()),
    };
    if !(1..=max_timeout).contains(&timeout) {
        return Err(format!("timeout: 1 to {max_timeout} seconds"));
    }
    let sha256 = cpt_client::sha256_file(path)?;
    Ok(CommandSpec { program, args, timeout, sha256 })
}

/// Whether the file can be executed here. Registration catches this before the person
/// accepts it; after that the pinned program itself is what must still answer.
#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(_path: &Path) -> bool {
    true
}

fn command_array(program: &str, args: &[String]) -> Array {
    let mut a = Array::new();
    a.push(program);
    for x in args {
        a.push(x.as_str());
    }
    a
}

struct PanelSpec {
    name: String,
    title: String,
    command: CommandSpec,
}

fn panel_spec(b: &Value) -> Result<PanelSpec, String> {
    let name = control_free("panel name", b["name"].as_str().unwrap_or_default(), cpt_client::name::NAME_MAX)?;
    cpt_client::name::check("panel", &name)?;
    let title = b["title"].as_str().unwrap_or_default().trim().to_owned();
    if !title.is_empty() && !cpt_client::name::line_ok(&title, 120) {
        return Err("title: up to 120 characters on one line".into());
    }
    Ok(PanelSpec { name, title, command: command_spec(b, 120, 120)? })
}

fn fill_panel(t: &mut Table, p: &PanelSpec) {
    // A registration written here is always a program registration. Replacing a static
    // panel is explicit (`replace`), and its file key must not survive into the new entry.
    t.remove("file");
    t.insert("name", value(&p.name));
    if p.title.is_empty() {
        t.remove("title");
    } else {
        t.insert("title", value(&p.title));
    }
    t.insert("command", value(command_array(&p.command.program, &p.command.args)));
    t.insert("sha256", value(&p.command.sha256));
    t.insert("timeout", value(p.command.timeout as i64));
}

/// `ext/console.toml` with exactly one program registration of this panel's name. Other
/// panels, views, forms, `[voice]`, `[terminal]` and `[cpt]` — and the person's comments
/// outside the replaced entry — stay as they were.
fn panel_registration_text(text: &str, p: &PanelSpec, replace: bool) -> Result<String, String> {
    let mut d = doc(text)?;
    let item = d.entry("panel").or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
    let panels = item.as_array_of_tables_mut().ok_or("panel is not an array of tables")?;
    let exists = panels.iter().any(|t| t.get("name").and_then(|n| n.as_str()) == Some(p.name.as_str()));
    if exists && !replace {
        return Err(format!("panel {} is already registered: choose replace to write over it", p.name));
    }
    panels.retain(|t| t.get("name").and_then(|n| n.as_str()) != Some(p.name.as_str()));
    let mut t = Table::new();
    fill_panel(&mut t, p);
    panels.push(t);
    Ok(d.to_string())
}

/// `ext/console.toml` with this `[voice]` command. Other registrations stay as they were.
fn voice_registration_text(text: &str, command: &CommandSpec, replace: bool) -> Result<String, String> {
    let mut d = doc(text)?;
    if d.get("voice").is_some() && !replace {
        return Err("voice is already registered: choose replace to write over it".into());
    }
    let item = d.entry("voice").or_insert(Item::Table(Table::new()));
    let voice = item.as_table_mut().ok_or("voice is not a table")?;
    voice.insert("command", value(command_array(&command.program, &command.args)));
    voice.insert("sha256", value(&command.sha256));
    voice.insert("timeout", value(command.timeout as i64));
    Ok(d.to_string())
}

fn registration(c: &Console) -> Result<(String, String), String> {
    let v = read_operator(c, REGISTRATION_FILE)?;
    let text = v["text"].as_str().unwrap_or_default().to_owned();
    let sha256 = if v["exists"] == true { v["sha256"].as_str().unwrap_or_default().to_owned() } else { String::new() };
    Ok((text, sha256))
}

fn write_registration(c: &Console, text: &str, was: &str) -> Result<(PathBuf, String), String> {
    write_operator(c, REGISTRATION_FILE, text, Some(was))
}

/// Register or replace one panel program. The answer is the settings mutation shape the
/// page already understands; accepting remains a separate, explicit act.
pub fn put_panel(c: &Console, b: &Value) -> Result<Value, String> {
    let p = panel_spec(b)?;
    let (old, sha) = registration(c)?;
    let new = panel_registration_text(&old, &p, b["replace"] == true).map_err(|e| format!("{REGISTRATION_FILE}: {e}"))?;
    let (path, sha256) = write_registration(c, &new, &sha)?;
    Ok(json!({ "saved": true, "accept": true, "file": REGISTRATION_FILE, "path": path, "sha256": sha256, "panel": p.name, "program_sha256": p.command.sha256 }))
}

/// Register several panels in one governed write. The pair a layout needs (for example
/// desk and desk-chat) then waits for one accept, rather than teaching the person to write
/// one registration before accepting and then the other.
pub fn put_panels(c: &Console, b: &Value) -> Result<Value, String> {
    let specs = panel_specs(b)?;
    let (old, sha) = registration(c)?;
    let new = with_panels(&old, &specs, b["replace"] == true)?;
    let (path, sha256) = write_registration(c, &new, &sha)?;
    Ok(json!({ "saved": true, "accept": true, "file": REGISTRATION_FILE, "path": path, "sha256": sha256,
        "panels": specs.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        "program_sha256": specs.iter().map(|p| p.command.sha256.clone()).collect::<Vec<_>>() }))
}

/// Whether [`put_panels`] would take these now, with nothing written: for a caller that
/// writes other files first.
pub fn check_panels(c: &Console, b: &Value) -> Result<(), String> {
    with_panels(&registration(c)?.0, &panel_specs(b)?, b["replace"] == true).map(|_| ())
}

fn with_panels(old: &str, specs: &[PanelSpec], replace: bool) -> Result<String, String> {
    specs.iter().try_fold(old.to_owned(), |text, p| panel_registration_text(&text, p, replace)).map_err(|e| format!("{REGISTRATION_FILE}: {e}"))
}

fn panel_specs(b: &Value) -> Result<Vec<PanelSpec>, String> {
    let items = b["panels"].as_array().ok_or("panels: a list")?;
    if items.is_empty() || items.len() > 8 {
        return Err("panels: 1 to 8".into());
    }
    let mut seen = BTreeSet::new();
    let mut specs = Vec::new();
    for item in items {
        let p = panel_spec(item)?;
        if !seen.insert(p.name.clone()) {
            return Err(format!("panel {} is given twice", p.name));
        }
        specs.push(p);
    }
    Ok(specs)
}

/// Register or replace the push-to-talk transcription program.
pub fn put_voice(c: &Console, b: &Value) -> Result<Value, String> {
    let command = command_spec(b, 60, 180)?;
    let (old, sha) = registration(c)?;
    let declared = toml::from_str::<toml::Value>(&old).ok().and_then(|t| Some(t.get("cpt")?.get("uses")?.get(crate::extension::DICTATE.0).is_some()));
    if declared == Some(true) {
        return Err(format!(
            "{REGISTRATION_FILE} lets the console use a provider ([cpt.uses.{}]): remove that before registering a program",
            crate::extension::DICTATE.0
        ));
    }
    let new = voice_registration_text(&old, &command, b["replace"] == true).map_err(|e| format!("{REGISTRATION_FILE}: {e}"))?;
    let (path, sha256) = write_registration(c, &new, &sha)?;
    Ok(json!({ "saved": true, "accept": true, "file": REGISTRATION_FILE, "path": path, "sha256": sha256, "voice": true, "program_sha256": command.sha256 }))
}

#[derive(Default)]
struct RawRegistration {
    panels: BTreeMap<String, Value>,
    voice: Option<Value>,
    parse_error: Option<String>,
}

fn strings(v: Option<&toml::Value>) -> Vec<String> {
    v.and_then(|v| v.as_array()).into_iter().flatten().filter_map(|x| x.as_str().map(str::to_owned)).collect()
}

fn raw_command(t: &toml::value::Table) -> Vec<String> {
    strings(t.get("command"))
}

/// The registration file as written, even while cpt refuses to use it because it waits for
/// accept. This is display only: loading for execution stays cpt's accepted-settings path.
fn raw_registration(text: &str) -> RawRegistration {
    let mut out = RawRegistration::default();
    if text.trim().is_empty() {
        return out;
    }
    let v: toml::Value = match toml::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            out.parse_error = Some(e.to_string());
            return out;
        }
    };
    if let Some(panel) = v.get("panel").and_then(|p| p.as_array()) {
        for t in panel.iter().filter_map(|p| p.as_table()) {
            let Some(name) = t.get("name").and_then(|n| n.as_str()) else { continue };
            let command = raw_command(t);
            out.panels.insert(
                name.to_owned(),
                json!({
                    "name": name,
                    "title": t.get("title").and_then(|x| x.as_str()).unwrap_or_default(),
                    "kind": if t.get("file").is_some() { "static" } else { "program" },
                    "file": t.get("file").and_then(|x| x.as_str()).unwrap_or_default(),
                    "command": command,
                    "program": command.first().cloned().unwrap_or_default(),
                    "args": command.iter().skip(1).cloned().collect::<Vec<_>>(),
                    "timeout": t.get("timeout").and_then(|x| x.as_integer()).unwrap_or(120),
                    "sha256": t.get("sha256").and_then(|x| x.as_str()).unwrap_or_default(),
                }),
            );
        }
    }
    if let Some(t) = v.get("voice").and_then(|v| v.as_table()) {
        let command = raw_command(t);
        out.voice = Some(json!({
            "command": command,
            "program": command.first().cloned().unwrap_or_default(),
            "args": command.iter().skip(1).cloned().collect::<Vec<_>>(),
            "timeout": t.get("timeout").and_then(|x| x.as_integer()).unwrap_or(60),
            "sha256": t.get("sha256").and_then(|x| x.as_str()).unwrap_or_default(),
        }));
    }
    out
}

fn executable_name(base: &str) -> String {
    format!("{base}{}", std::env::consts::EXE_SUFFIX)
}

/// A first-party program beside the console, beside cpt, or on PATH. This is discovery for a setup
/// preset only: nothing is run, and a program of another name can still be typed manually.
fn sibling_program(c: &Console, base: &str) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(me) = std::env::current_exe() {
        if let Some(d) = me.parent() {
            dirs.push(d.to_path_buf());
            if d.file_name().is_some_and(|n| n == "deps") {
                if let Some(up) = d.parent() {
                    dirs.push(up.to_path_buf());
                }
            }
        }
    }
    if let Some(d) = c.source.exe.parent() {
        dirs.push(d.to_path_buf());
    }
    dirs.sort();
    dirs.dedup();
    let name = executable_name(base);
    dirs.into_iter()
        .map(|d| d.join(&name))
        .find(|p| p.is_file())
        .or_else(|| std::env::var_os("PATH").and_then(|path| cpt_client::platform::find_on(&name, &path)))
}

fn path_text(p: &Path) -> Option<String> {
    p.to_str().map(str::to_owned)
}

/// Registration presets for the programs this workspace ships. They are data for the form,
/// not authority: the person can edit every argument before anything is written.
pub fn presets(c: &Console) -> Vec<Value> {
    let Some(cpt) = path_text(&c.source.exe) else { return vec![] };
    let mut out = Vec::new();
    if let Some(desk) = sibling_program(c, "cpt-desk").and_then(|p| path_text(&p)) {
        for (id, name, extra) in [("desk", "desk", vec!["panel"]), ("desk-chat", "desk-chat", vec!["panel", "chat"])] {
            let args: Vec<String> = ["--settings", cpt.as_str()].into_iter().map(str::to_owned).chain(extra.into_iter().map(str::to_owned)).collect();
            out.push(json!({ "kind": "panel", "id": id, "name": name, "program": desk, "args": args, "timeout": 120 }));
        }
    }
    if let Some(voice) = sibling_program(c, "cpt-voice").and_then(|p| path_text(&p)) {
        out.push(json!({ "kind": "voice", "id": "voice", "program": voice,
            "args": ["--settings", cpt, "transcribe-utterance", "local"], "timeout": 60 }));
    }
    out
}

fn waiting_for_accept(status: Option<&Value>, file: &str) -> bool {
    status.is_some_and(|s| {
        s["accepted"] == false && ["added", "changed", "removed"].iter().any(|k| s[k].as_array().into_iter().flatten().any(|f| f.as_str() == Some(file)))
    })
}

/// Whether the pinned program still is the file on disk. Registration state alone cannot
/// say this: an accepted registration stays "active" after the program is upgraded, while
/// the pin correctly stops it from running. Reading and hashing the file runs nothing.
fn pin_state(program: &str, pinned: &str) -> (Option<&'static str>, Option<String>) {
    if program.is_empty() {
        return (None, None);
    }
    let path = Path::new(program);
    if !path.is_file() {
        return (Some("missing"), None);
    }
    match cpt_client::sha256_file(path) {
        Err(_) => (Some("unreadable"), None),
        Ok(now) if pinned.is_empty() => (Some("unpinned"), Some(now)),
        Ok(now) => (Some(if now.eq_ignore_ascii_case(pinned) { "matches" } else { "changed" }), Some(now)),
    }
}

fn attach_pin_state(v: &mut Value) {
    if v["kind"] == "static" {
        return;
    }
    let (state, now) = pin_state(v["program"].as_str().unwrap_or_default(), v["sha256"].as_str().unwrap_or_default());
    if let Some(state) = state {
        v["program_state"] = json!(state);
    }
    if let Some(now) = now {
        v["program_sha256_now"] = json!(now);
    }
}

/// What the registration page needs: how panels used by layouts stand in the written file
/// and in the accepted settings, the voice registration, pending accept state, and safe
/// first-party presets. Read-only; writing is `put_panel` / `put_voice`.
pub fn inventory(c: &Console) -> Result<Value, String> {
    let person = c.source.acts();
    let (text, read_error) = if person {
        match read_operator(c, REGISTRATION_FILE) {
            Ok(v) => (v["text"].as_str().unwrap_or_default().to_owned(), Value::Null),
            Err(e) => (String::new(), json!(e)),
        }
    } else {
        (String::new(), Value::Null)
    };
    let raw = raw_registration(&text);
    let status = c.source.json(None, &["ext", "status"], "cpt.ext-status/1").ok();
    let waiting = waiting_for_accept(status.as_ref(), REGISTRATION_FILE);
    let active: BTreeSet<&str> = c.ext.panels.iter().map(|p| p.name.as_str()).collect();
    let mut used: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (layout, l) in &c.config.layout {
        for p in &l.panel {
            if let Some(name) = p.kind.strip_prefix("ext:") {
                used.entry(name.to_owned()).or_default().push(layout.clone());
            }
        }
    }
    let names: BTreeSet<String> = raw.panels.keys().cloned().chain(active.iter().map(|x| x.to_string())).chain(used.keys().cloned()).collect();
    let panels: Vec<Value> = names
        .into_iter()
        .map(|name| {
            let written = raw.panels.get(&name);
            let is_active = active.contains(name.as_str());
            let state = if is_active {
                "active"
            } else if written.is_some() {
                if waiting {
                    "waiting"
                } else {
                    "written"
                }
            } else {
                "missing"
            };
            let mut v = written.cloned().unwrap_or_else(|| json!({ "name": name, "kind": "program", "command": [], "args": [] }));
            v["state"] = json!(state);
            v["active"] = json!(is_active);
            v["used_in"] = json!(used.get(&name).cloned().unwrap_or_default());
            attach_pin_state(&mut v);
            v
        })
        .collect();
    let voice_active = c.ext.voice.is_some() || c.ext.dictate;
    let voice_state = if voice_active {
        "active"
    } else if raw.voice.is_some() {
        if waiting {
            "waiting"
        } else {
            "written"
        }
    } else {
        "missing"
    };
    let mut voice = raw.voice.clone().unwrap_or_else(|| json!({ "command": [], "args": [] }));
    voice["state"] = json!(voice_state);
    voice["active"] = json!(voice_active);
    attach_pin_state(&mut voice);
    let load_problems: Vec<&str> = c.ext.problems.iter().map(String::as_str).filter(|p| !(waiting && crate::extension::pending_accept_problem(p))).collect();
    let presets = presets(c);
    let not_found: Vec<&str> = [("desk", "cpt-desk"), ("voice", "cpt-voice")]
        .into_iter()
        .filter(|(id, _)| !presets.iter().any(|p| p["id"] == *id))
        .map(|(_, program)| program)
        .collect();
    Ok(json!({
        "schema": "cpt.console-extension-inventory/1",
        "person": person,
        "file": REGISTRATION_FILE,
        "waiting": waiting,
        "status": status,
        "read_error": read_error,
        "parse_error": raw.parse_error,
        "load_problems": load_problems,
        "panels": panels,
        "voice": voice,
        "presets": presets,
        // Programs a preset is for, not found: the page says how to put them in.
        "not_found": not_found,
        "beside": c.source.exe.parent(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> PanelSpec {
        PanelSpec {
            name: "desk".into(),
            title: "窓口".into(),
            command: CommandSpec {
                program: "/bin/desk".into(),
                args: vec!["--settings".into(), "/bin/cpt".into(), "panel".into()],
                timeout: 120,
                sha256: "a".repeat(64),
            },
        }
    }

    #[test]
    fn a_pinned_programs_change_is_visible_without_running_it() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("panel-program");
        std::fs::write(&p, b"one").unwrap();
        let pin = cpt_client::sha256_file(&p).unwrap();
        assert_eq!(pin_state(p.to_str().unwrap(), &pin).0, Some("matches"));
        std::fs::write(&p, b"two").unwrap();
        assert_eq!(pin_state(p.to_str().unwrap(), &pin).0, Some("changed"));
        std::fs::remove_file(&p).unwrap();
        assert_eq!(pin_state(p.to_str().unwrap(), &pin).0, Some("missing"));
    }

    #[test]
    fn a_panel_registration_is_added_without_touching_the_rest() {
        let old = "# the person's note\n[cpt]\nsurface = true\nscopes = [\"*\"]\n";
        let text = panel_registration_text(old, &spec(), false).unwrap();
        assert!(text.contains("# the person's note"), "{text}");
        assert!(text.contains("[[panel]]"), "{text}");
        assert!(text.contains("name = \"desk\""), "{text}");
        assert!(text.contains("command = [\"/bin/desk\", \"--settings\", \"/bin/cpt\", \"panel\"]"), "{text}");
        assert!(text.contains("[cpt]"), "{text}");
    }

    #[test]
    fn replacing_a_panel_is_explicit_and_drops_a_static_file_key() {
        let first = panel_registration_text("", &spec(), false).unwrap();
        assert!(panel_registration_text(&first, &spec(), false).unwrap_err().contains("already registered"));
        let static_old = first.replace("command = [\"/bin/desk\", \"--settings\", \"/bin/cpt\", \"panel\"]", "file = \"console/panels/desk.json\"");
        let again = panel_registration_text(&static_old, &spec(), true).unwrap();
        assert!(again.contains("command = [\"/bin/desk\""), "{again}");
        assert!(!again.contains("console/panels/desk.json"), "{again}");
        assert_eq!(toml::from_str::<toml::Value>(&again).unwrap()["panel"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_voice_registration_is_replaced_only_explicitly() {
        let command =
            CommandSpec { program: "/bin/voice".into(), args: vec!["transcribe-utterance".into(), "local".into()], timeout: 60, sha256: "b".repeat(64) };
        let first = voice_registration_text("", &command, false).unwrap();
        assert!(first.contains("[voice]"), "{first}");
        assert!(voice_registration_text(&first, &command, false).unwrap_err().contains("already registered"));
        let again = voice_registration_text(&first, &command, true).unwrap();
        assert_eq!(toml::from_str::<toml::Value>(&again).unwrap()["voice"]["timeout"].as_integer(), Some(60));
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_cannot_execute_is_refused_before_it_is_written() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("panel-program");
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        let e = match command_spec(&json!({ "program": p, "args": [], "timeout": 120 }), 120, 120) {
            Ok(_) => panic!("non-executable program accepted"),
            Err(e) => e,
        };
        assert!(e.contains("not executable"), "{e}");
    }
}
