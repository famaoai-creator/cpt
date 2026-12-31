//! The external MCP clients of this host: those cpt bundles, and the operator's own in
//! `<config>/mcp-clients.toml` (`[client.<id>]`, the form of
//! `crates/cpt-adapter/src/external_clients.toml`). One declared under the id of a bundled
//! client stands in its place, so a client that moved its files needs no new cpt.
//!
//! A declaration says where cpt writes an entry that may hold a token. So it is used only as
//! accepted (`cpt ext accept`), by the person too; its paths stay in the folders they start
//! from; and it names no program cpt would run.

use cpt_adapter::external_clients::{self, Clients, ExternalClientSpec, Loc, Setting};
use std::path::Path;

pub const FILE: &str = "mcp-clients.toml";

const MAX_CLIENTS: usize = 64;
/// The most of each list of a client (aliases, programs, folders, settings, keys).
const MAX_LIST: usize = 16;
/// The longest path, and the longest word of an entry (bytes).
const MAX_PATH: usize = 512;
const MAX_WORD: usize = 100;
/// What cpt itself writes in an entry.
const ENTRY_KEYS: [&str; 5] = ["type", "command", "args", "env", "environment"];

/// Whether `rel` stays under the folder it starts from on every OS: no `..`, no root, no
/// drive, and no name Windows would shorten to one of those (docs/formal/boundaries/mcp_client_paths.py).
fn path_ok(rel: &str) -> bool {
    rel.len() <= MAX_PATH
        && !rel.chars().any(|c| c == '\\' || c == ':' || crate::name::control(c))
        && rel.split('/').all(|s| !s.is_empty() && !s.ends_with(['.', ' ']))
}

fn check_loc(what: &str, loc: &Loc, whole_folder: bool) -> Result<(), String> {
    let path = |rel: &str| {
        path_ok(rel)
            .then_some(())
            .ok_or_else(|| format!("{what}: {rel:?} is not a path inside the folder: names joined by '/', without '..', '\\' or ':' or a dot or space at a name's end, at most {MAX_PATH} bytes"))
    };
    path(&loc.rel)?;
    let Some((var, under)) = &loc.env else { return Ok(()) };
    let named = var.starts_with(|c: char| c.is_ascii_uppercase()) && var.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if !named || var.len() > MAX_WORD || var.starts_with("CPT_") {
        return Err(format!("{what}: env {var:?} is not a client's variable: capital letters, digits and '_', and not CPT_*"));
    }
    if whole_folder && under.is_empty() {
        return Ok(());
    }
    path(under)
}

fn check(c: &ExternalClientSpec) -> Result<(), String> {
    crate::name::check("client", &c.id)?;
    let at = |what: &str| format!("client '{}': {what}", c.id);
    let few = |what: &str, n: usize| if n > MAX_LIST { Err(at(&format!("{what}: at most {MAX_LIST}"))) } else { Ok(()) };
    let word =
        |what: &str, w: &str| if crate::name::line_ok(w, MAX_WORD) { Ok(()) } else { Err(at(&format!("{what}: one line of 1 to {MAX_WORD} characters"))) };
    word("name", &c.name)?;
    for (what, n) in
        [("aliases", c.aliases.len()), ("bins", c.bins.len()), ("markers", c.markers.len()), ("apps", c.apps.len()), ("also_reads", c.also_reads.len())]
    {
        few(what, n)?;
    }
    for a in &c.aliases {
        crate::name::check(&at("alias"), a)?;
    }
    for (what, name) in c.bins.iter().map(|b| ("bins", b)).chain(c.apps.iter().map(|a| ("apps", a))) {
        if name.contains('/') || !path_ok(name) {
            return Err(at(&format!("{what}: {name:?} is not a plain file name")));
        }
    }
    if c.bins.is_empty() && c.markers.is_empty() && c.apps.is_empty() {
        return Err(at("give bins, markers or apps, so that cpt can tell whether it is installed"));
    }
    if c.mcp.is_none() && c.skills.is_none() {
        return Err(at("give mcp, skills or both: there is nothing to set up otherwise"));
    }
    for l in &c.markers {
        check_loc(&at("markers"), l, true)?;
    }
    for l in c.skills.iter().chain(&c.also_reads) {
        check_loc(&at("skills"), l, false)?;
    }
    let Some(m) = &c.mcp else { return Ok(()) };
    few("mcp.alt_files", m.alt_files.len())?;
    for l in std::iter::once(&m.file).chain(&m.alt_files) {
        check_loc(&at("mcp file"), l, false)?;
    }
    if m.key_path.is_empty() {
        return Err(at("mcp.key_path: name the keys that lead to the servers"));
    }
    few("mcp.key_path", m.key_path.len())?;
    few("mcp.entry.set", m.entry.set.len())?;
    for k in m.key_path.iter().chain(&m.entry.kind) {
        word("mcp.key_path and entry.type", k)?;
    }
    for (k, v) in &m.entry.set {
        word("mcp.entry.set", k)?;
        if ENTRY_KEYS.contains(&k.as_str()) {
            return Err(at(&format!("mcp.entry.set: {k:?} is written by cpt itself")));
        }
        match v {
            Setting::Flag(_) => {}
            Setting::Text(t) => word("mcp.entry.set", t)?,
            Setting::List(l) => {
                few("mcp.entry.set", l.len())?;
                l.iter().try_for_each(|t| word("mcp.entry.set", t))?;
            }
        }
    }
    Ok(())
}

/// The clients an operator's `text` declares, checked, together with the bundled ones too
/// (a word names one client).
pub fn parse(text: &str) -> Result<Vec<ExternalClientSpec>, String> {
    let declared = external_clients::parse(text)?;
    if declared.len() > MAX_CLIENTS {
        return Err(format!("at most {MAX_CLIENTS} clients"));
    }
    for c in &declared {
        check(c)?;
        if c.mcp.as_ref().is_some_and(|m| m.owner_cli.is_some()) {
            return Err(format!("client '{}': owner_cli is only for the clients cpt bundles: it names a program cpt runs", c.id));
        }
    }
    Clients::bundled().with(declared.clone())?;
    Ok(declared)
}

/// What the operator declares, and the sha256 of the file as it was read (`None`: no file).
pub fn read(config: &Path) -> Result<Option<(Vec<ExternalClientSpec>, String)>, String> {
    let p = config.join(FILE);
    match cpt_client::files::read_text_at_most(&p, crate::ext::MAX_CONFIG_TEXT as u64) {
        Ok(t) => Ok(Some((parse(&t).map_err(|e| format!("{}: {e}", p.display()))?, crate::audit::sha256_hex(t.as_bytes())))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

/// The external clients of this host. Refuses while the operator's file is not as accepted: a
/// bundled client could have another place there, so none is taken as if the file were not.
pub fn load(config: Option<&Path>, state: &Path) -> Result<Clients, crate::CptError> {
    let Some((declared, sha256)) = config.map(read).transpose()?.flatten() else { return Ok(Clients::bundled()) };
    crate::ext::require_accepted_file(state, FILE, &sha256)?;
    Ok(Clients::bundled().with(declared)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_clients_pass_the_check_of_declared_ones() {
        for c in Clients::bundled().iter() {
            check(c).unwrap();
        }
    }

    #[test]
    fn a_declaration_stays_in_its_folders_and_names_no_program_to_run() {
        let ok = |name: &str, rest: &str| parse(&format!("[client.{name}]\nname = \"T\"\n{rest}\n"));
        let mcp =
            |file: &str, more: &str| ok("t", &format!("bins = [\"t\"]\n[client.t.mcp]\nfile = {file}\nformat = \"json\"\nkey_path = [\"servers\"]\n{more}"));
        assert!(mcp(r#"{ home = ".t/mcp.json", env = "T_HOME", under = "mcp.json" }"#, "entry = { type = \"stdio\", set = { on = true, tools = [\"*\"] } }")
            .is_ok());
        for bad in ["../x", "/etc/x", "a//b", "a/../b", "./a", "", "C:/x", "a\\\\b", "a\\u0007b", "a/", ".. /x", "a./b", "a/... "] {
            assert!(mcp(&format!("{{ home = \"{bad}\" }}"), "").unwrap_err().contains("inside the folder"), "{bad}");
            assert!(mcp(&format!("{{ home = \"a\", env = \"T_HOME\", under = \"{bad}\" }}"), "").unwrap_err().contains("inside the folder"), "{bad}");
        }
        for (more, why) in [
            ("owner_cli = \"claude\"", "owner_cli"),
            ("entry = { set = { command = \"sh\" } }", "written by cpt"),
            ("entry = { set = { n = 1 } }", "did not match"),
            ("shell = true", "unknown field"),
        ] {
            let e = mcp("{ home = \".t/mcp.json\" }", more).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        for env in ["CPT_STATE_DIR", "lower", "A=B", "1A"] {
            assert!(mcp(&format!("{{ home = \"a\", env = \"{env}\", under = \"b\" }}"), "").unwrap_err().contains("variable"), "{env}");
        }
        for (name, rest, why) in [
            ("t", "bins = [\"t\"]", "nothing to set up"),
            ("t", "skills = { home = \".t\" }", "installed"),
            ("t", "bins = [\"../t\"]\nskills = { home = \".t\" }", "plain file name"),
            ("Bad", "bins = [\"t\"]\nskills = { home = \".t\" }", "lowercase"),
            ("claude", "bins = [\"t\"]\nskills = { home = \".t\" }", "names two clients"),
        ] {
            let e = ok(name, rest).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        let many: String = (0..=MAX_CLIENTS).map(|i| format!("[client.c{i}]\nname = \"T\"\nbins = [\"t\"]\nskills = {{ home = \".t\" }}\n")).collect();
        assert!(parse(&many).unwrap_err().contains("at most"));
    }
}
