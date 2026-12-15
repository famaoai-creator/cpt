//! A project's static console panel contribution (`cpt.console-project-panel/1`) and its
//! installation into the operator's governed console registration.
//!
//! The project keeps the contribution beside its own source. Installing it copies the panel
//! itself under `<config>/ext/console/panels/`, where cpt's existing extension governance
//! fingerprints it, and registers it in `<config>/ext/console.toml`. The person still has to
//! look and run `cpt ext accept`; installing never accepts the change.

use crate::config;
use crate::form::Form;
use crate::model::Panel;
use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use toml_edit::{value, ArrayOfTables, DocumentMut, Item, Table};

pub const SCHEMA: &str = "cpt.console-project-panel/1";
const MAX_BYTES: u64 = 1 << 20;
const MAX_REGISTRATION_BYTES: u64 = 256 << 10;

#[derive(Debug, Clone)]
pub struct Contribution {
    pub project: String,
    pub body: Body,
    /// The form object exactly as the contribution file had it. Installing it byte for byte
    /// keeps the order and spacing the person reviews in the governed copy.
    raw_form: Vec<u8>,
}

/// What a project contributes: a static panel (`kind = "static"`), or a form for its own
/// settings file (`kind = "form"`, see [`crate::form`]). Both are installed the same way.
#[derive(Debug, Clone)]
pub enum Body {
    Panel(Panel),
    Form(Form),
}

impl Contribution {
    /// Its title, as a person reads it.
    pub fn title(&self) -> String {
        match &self.body {
            Body::Panel(p) => p.title.clone(),
            Body::Form(f) => {
                f.title.as_str().map(str::to_owned).or_else(|| f.title["ja"].as_str().or(f.title["en"].as_str()).map(str::to_owned)).unwrap_or_default()
            }
        }
    }

    /// Where it is registered in ext/console.toml, and the folder its copy goes in.
    pub fn place(&self) -> (&'static str, &'static str) {
        match self.body {
            Body::Panel(_) => ("panel", "console/panels"),
            Body::Form(_) => ("form", "console/forms"),
        }
    }

    /// The bytes installed (and pinned). A form keeps its source object's byte order so
    /// the governed copy reads as the project wrote it; the page's own order is `x-order`.
    fn normalized(&self) -> Result<Vec<u8>, String> {
        match &self.body {
            Body::Panel(p) => normalized_panel(p),
            Body::Form(_) => Ok(self.raw_form.clone()),
        }
    }

    pub(crate) fn sha256(&self) -> Result<String, String> {
        Ok(cpt_client::sha256_hex(self.normalized()?))
    }

    /// The installed copy, relative to `<config>/ext`.
    pub fn asset(&self) -> String {
        format!("{}/{}.json", self.place().1, self.project)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContributionFile {
    schema: String,
    project: String,
    kind: String,
    #[serde(default)]
    panel: Option<Panel>,
    #[serde(default)]
    form: Option<Form>,
}

#[derive(Debug, Clone)]
pub struct Installed {
    pub project: String,
    pub panel: String,
    pub asset: PathBuf,
    pub registration: PathBuf,
    pub settings: PathBuf,
    pub layout_added: bool,
    pub sha256: String,
}

/// How a contribution stands against the registration file on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallState {
    /// The registered file and its pin are exactly this contribution's normalized panel.
    Current,
    /// There is no `project-<project>` panel registration.
    NotRegistered,
    /// The registration names a different file. This is not ours to replace silently in
    /// a status answer, though `install` will replace the project's registration.
    RegistrationConflict,
    /// The registration points at the expected asset, but that asset is not there.
    AssetMissing,
    /// The asset or its pin differs from this contribution: install it again.
    UpdateAvailable,
}

impl InstallState {
    pub fn word(&self) -> &'static str {
        match self {
            InstallState::Current => "current",
            InstallState::NotRegistered => "not-installed",
            InstallState::RegistrationConflict => "registration-conflict",
            InstallState::AssetMissing => "asset-missing",
            InstallState::UpdateAvailable => "update-available",
        }
    }
}

/// A contribution's install state, for `project-panel check`.
#[derive(Debug, Clone)]
pub struct Installation {
    pub state: InstallState,
    pub panel: String,
    pub file: String,
    pub sha256: String,
}

/// The `console.form.json` files of projects beside this console's build, newest checkout
/// first. Installing one is still explicit; this only finds what may be installed. A release
/// layout without a `projects/` directory simply discovers none.
pub fn discovered_form_files() -> Vec<PathBuf> {
    let mut projects_dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            let p = ancestor.join("projects");
            if p.is_dir() && !projects_dirs.contains(&p) {
                projects_dirs.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for projects in projects_dirs {
        out.extend(form_files_under(&projects));
    }
    out.sort();
    out.dedup();
    out.truncate(100);
    out
}

fn form_files_under(projects: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let entries: Vec<_> = match std::fs::read_dir(projects) {
        Ok(e) => e.flatten().take(200).collect(),
        Err(_) => return out,
    };
    for entry in entries {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            let f = entry.path().join("console.form.json");
            if f.is_file() {
                out.push(f);
            }
        }
    }
    out.sort();
    out
}

/// Whether a discovered project offers a settings form for `file` (`ext/<name>.toml`).
/// The panel guidance uses this only to send the person to the form installer; installing
/// it remains explicit.
pub fn discovered_form_for(file: &str) -> bool {
    discovered_form_files().iter().any(|path| {
        read_contribution(path, &[]).ok().is_some_and(|c| match c.body {
            Body::Form(f) => f.file == file,
            Body::Panel(_) => false,
        })
    })
}

#[derive(Deserialize)]
struct RawForm<'a> {
    #[serde(borrow)]
    form: Option<&'a serde_json::value::RawValue>,
}

/// Read and check a contribution file. `views` are the custom view types the console's
/// current registration declares; built-in views are checked by the panel itself.
pub fn read_contribution(path: &Path, views: &[String]) -> Result<Contribution, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path).and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes)).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("{}: larger than 1 MiB", path.display()));
    }
    let raw: RawForm = serde_json::from_slice(&bytes).map_err(|e| format!("{}: not {SCHEMA}: {e}", path.display()))?;
    let raw_form = raw.form.map(|f| f.get().as_bytes().to_vec()).unwrap_or_default();
    let c: ContributionFile = serde_json::from_slice(&bytes).map_err(|e| format!("{}: not {SCHEMA}: {e}", path.display()))?;
    if c.schema != SCHEMA {
        return Err(format!("{}: schema {:?}: {SCHEMA}", path.display(), c.schema));
    }
    if !cpt_client::name::ok(&c.project) {
        return Err(format!("{}: project {:?}: lowercase letters, digits, '-' and '_', a letter or digit first, at most 63", path.display(), c.project));
    }
    match (c.kind.as_str(), c.panel, c.form) {
        ("static", Some(panel), None) => {
            if panel.title.trim().is_empty() {
                return Err(format!("{}: panel.title is empty", path.display()));
            }
            panel.check(views).map_err(|e| format!("{}: panel: {e}", path.display()))?;
            Ok(Contribution { project: c.project, body: Body::Panel(panel), raw_form: Vec::new() })
        }
        ("form", None, Some(form)) => {
            form.check().map_err(|e| format!("{}: form: {e}", path.display()))?;
            Ok(Contribution { project: c.project, body: Body::Form(form), raw_form })
        }
        ("static" | "form", _, _) => {
            Err(format!("{}: kind {:?} has its {} and nothing else", path.display(), c.kind, if c.kind == "form" { "form" } else { "panel" }))
        }
        (k, _, _) => Err(format!("{}: kind {k:?}: \"static\" (a panel) or \"form\" (a settings form)", path.display())),
    }
}

/// Read and check a batch before any of it is installed. One project may appear once:
/// otherwise two files in the same batch would silently replace each other.
pub fn read_contributions(paths: &[&Path], views: &[String]) -> Result<Vec<Contribution>, String> {
    let mut out = Vec::new();
    let mut projects = std::collections::BTreeSet::new();
    for path in paths {
        let c = read_contribution(path, views)?;
        if !projects.insert(c.project.clone()) {
            return Err(format!("{}: project {:?} is given twice in one install batch", path.display(), c.project));
        }
        out.push(c);
    }
    Ok(out)
}

/// Read `ext/console.toml` with the same 256 KiB bound cpt applies to extension
/// registrations. A missing file is an empty registration.
pub fn read_registration(path: &Path) -> Result<String, String> {
    let mut bytes = Vec::new();
    match std::fs::File::open(path) {
        Ok(file) => {
            file.take(MAX_REGISTRATION_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    }
    if bytes.len() as u64 > MAX_REGISTRATION_BYTES {
        return Err(format!("{}: larger than 256 KiB; split the extension registration before installing panels", path.display()));
    }
    String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8", path.display()))
}

/// The custom view names declared in an `ext/console.toml` text.
pub fn registered_views(text: &str) -> Result<Vec<String>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let v: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
    Ok(v.get("view").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.get("name").and_then(|n| n.as_str()).map(str::to_owned)).collect())
}

fn normalized_panel(panel: &Panel) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec_pretty(panel).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn registered(text: &str, section: &str, name: &str) -> Result<Option<toml::Value>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let v: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
    Ok(v.get(section).and_then(|v| v.as_array()).into_iter().flatten().find(|p| p.get("name").and_then(|n| n.as_str()) == Some(name)).cloned())
}

/// Compare a checked contribution with `ext/console.toml` and the installed asset. This
/// reads files only; it never changes them.
pub fn installation_status(c: &Contribution, registration_text: &str, config: &Path) -> Result<Installation, String> {
    let panel = format!("project-{}", c.project);
    let file = c.asset();
    let sha256 = c.sha256()?;
    let Some(registration) = registered(registration_text, c.place().0, &panel)? else {
        return Ok(Installation { state: InstallState::NotRegistered, panel, file, sha256 });
    };
    let registered_file = registration.get("file").and_then(|v| v.as_str()).unwrap_or_default();
    if registered_file != file {
        return Ok(Installation { state: InstallState::RegistrationConflict, panel, file, sha256 });
    }
    let asset = config.join("ext").join(&file);
    if !asset.is_file() {
        return Ok(Installation { state: InstallState::AssetMissing, panel, file, sha256 });
    }
    let asset_sha256 = cpt_client::sha256_file(&asset)?;
    let registered_sha256 = registration.get("sha256").and_then(|v| v.as_str()).unwrap_or_default();
    // The registration's pin as the console reads it (cpt_client::sha256_pin: either case).
    let registered = cpt_client::sha256_pin(registered_sha256);
    let state = if asset_sha256 == sha256 && registered.as_deref() == Some(sha256.as_str()) { InstallState::Current } else { InstallState::UpdateAvailable };
    Ok(Installation { state, panel, file, sha256 })
}

fn doc(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>().map_err(|e| e.to_string())
}

/// `ext/console.toml` with exactly one `[[panel]]` for this project panel.
pub fn registration_text(text: &str, panel: &str, title: &str, file: &str, sha256: &str) -> Result<String, String> {
    registration_text_in(text, "panel", panel, title, file, sha256)
}

/// `ext/console.toml` with exactly one `[[<section>]]` (panel or form) of this name.
pub fn registration_text_in(text: &str, section: &str, panel: &str, title: &str, file: &str, sha256: &str) -> Result<String, String> {
    let mut d = doc(text)?;
    let item = d.entry(section).or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
    let panels = item.as_array_of_tables_mut().ok_or(format!("{section} is not an array of tables"))?;
    // A form's check the person registered by hand stays across a reinstall.
    let kept: Vec<(String, Item)> = panels
        .iter()
        .filter(|t| section == "form" && t.get("name").and_then(|n| n.as_str()) == Some(panel))
        .flat_map(|t| ["check", "check_sha256"].into_iter().filter_map(|k| t.get(k).map(|v| (k.to_owned(), v.clone()))))
        .collect();
    panels.retain(|t| t.get("name").and_then(|n| n.as_str()) != Some(panel));
    let mut t = Table::new();
    for (k, v) in kept {
        t.insert(&k, v);
    }
    t.insert("name", value(panel));
    t.insert("title", value(title));
    t.insert("file", value(file));
    t.insert("sha256", value(sha256));
    panels.push(t);
    Ok(d.to_string())
}

fn table_entry<'a>(parent: &'a mut Table, key: &str) -> Result<&'a mut Table, String> {
    parent.entry(key).or_insert(Item::Table(Table::new())).as_table_mut().ok_or_else(|| format!("{key} is not a table"))
}

/// `console.toml` with the panel present in `[layout.projects]`; returns whether it was added.
pub fn layout_text(text: &str, panel: &str) -> Result<(String, bool), String> {
    let mut d = doc(text)?;
    let english = d.get("locale").and_then(|v| v.as_str()) == Some("en");
    let layout_existed = d.as_table().contains_key("layout");
    let layout = table_entry(d.as_table_mut(), "layout")?;
    if !layout_existed {
        layout.set_implicit(true);
    }
    let projects = table_entry(layout, "projects")?;
    if !projects.contains_key("title") {
        projects.insert("title", value(if english { "Projects" } else { "プロジェクト" }));
    }
    if !projects.contains_key("columns") {
        projects.insert("columns", value(12_i64));
    }
    let item = projects.entry("panel").or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
    let panels = item.as_array_of_tables_mut().ok_or("layout.projects.panel is not an array of tables")?;
    let use_name = format!("ext:{panel}");
    if panels.iter().any(|t| t.get("use").and_then(|n| n.as_str()) == Some(use_name.as_str())) {
        return Ok((d.to_string(), false));
    }
    let mut t = Table::new();
    t.insert("use", value(use_name));
    t.insert("span", value(6_i64));
    panels.push(t);
    Ok((d.to_string(), true))
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir().map_err(|e| e.to_string())?.join(path))
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("console-tmp");
    std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("{}: {e}", path.display()))
}

/// The operator's files, as an install reads and writes them: through cpt (`cpt config get`
/// and `cpt config put`), which says where they are, checks each text as it reads that file,
/// refuses links and anything outside its governed files, and writes each whole.
pub trait OperatorFiles {
    /// The text of `file` (relative to cpt's config folder) and its sha256, or `None` when
    /// there is none.
    fn get(&self, file: &str) -> Result<Option<(String, String)>, String>;
    /// Write `file` whole; where it is. `if_sha256`: the sha256 it must have now (`""`: no
    /// file yet), so a change made since it was read is not overwritten.
    fn put(&self, file: &str, text: &str, if_sha256: Option<&str>) -> Result<PathBuf, String>;
}

impl OperatorFiles for cpt_client::Cpt {
    fn get(&self, file: &str) -> Result<Option<(String, String)>, String> {
        let v = self.config_get(file).map_err(|e| e.message)?;
        match (v["text"].as_str(), v["sha256"].as_str()) {
            (Some(t), Some(h)) => Ok(Some((t.to_owned(), h.to_owned()))),
            (Some(_), None) => Err(format!("cpt config get {file} gave no sha256")),
            _ => Ok(None),
        }
    }
    fn put(&self, file: &str, text: &str, if_sha256: Option<&str>) -> Result<PathBuf, String> {
        let v = self.config_put(file, text, if_sha256).map_err(|e| e.message)?;
        v["path"].as_str().filter(|p| !p.is_empty()).map(PathBuf::from).ok_or(format!("cpt config put did not say where it wrote {file}"))
    }
}

/// The registration, relative to cpt's config folder.
const REGISTRATION: &str = "ext/console.toml";

/// `ext/console.toml` as cpt has it, within cpt's bound for a registration: its text and
/// sha256 (both `""` when there is none), the sha256 to write it back with.
pub fn registration_of(files: &dyn OperatorFiles) -> Result<(String, String), String> {
    let (text, sha256) = files.get(REGISTRATION)?.unwrap_or_default();
    if text.len() as u64 > MAX_REGISTRATION_BYTES {
        return Err(format!("{REGISTRATION}: larger than 256 KiB; split the extension registration before installing panels"));
    }
    Ok((text, sha256))
}

/// Install one contribution for a console settings file, registering it in cpt's configuration folder.
///
/// This writes operator files (through cpt) but never accepts them. The panel asset is inside
/// `<config>/ext/`, so cpt's governed-file fingerprint sees later changes as a change the
/// person must accept; the sha256 in the registration is a second, exact pin.
pub fn install(contribution: &Path, settings: &Path, files: &dyn OperatorFiles) -> Result<Installed, String> {
    install_with_layout(contribution, settings, files, true)
}

/// Install one contribution file, choosing whether `[layout.projects]` is also updated.
pub fn install_with_layout(contribution: &Path, settings: &Path, files: &dyn OperatorFiles, update_layout: bool) -> Result<Installed, String> {
    let (old_registration, _) = registration_of(files)?;
    let views = registered_views(&old_registration).map_err(|e| format!("{REGISTRATION}: {e}"))?;
    let c = read_contribution(contribution, &views)?;
    install_contribution_with_layout(&c, settings, files, update_layout)
}

/// Install a contribution that has already been checked. A batch install can check every
/// file before writing the first one, then call this for each.
pub fn install_contribution_with_layout(c: &Contribution, settings: &Path, files: &dyn OperatorFiles, update_layout: bool) -> Result<Installed, String> {
    let settings = absolute(settings)?;
    let (old_registration, registration_sha256) = registration_of(files)?;

    let panel = format!("project-{}", c.project);
    let relative = c.asset();
    let bytes = c.normalized()?;
    let sha256 = cpt_client::sha256_hex(&bytes);
    let registration_new =
        registration_text_in(&old_registration, c.place().0, &panel, &c.title(), &relative, &sha256).map_err(|e| format!("{REGISTRATION}: {e}"))?;
    let mut settings_new = None;
    let mut layout_added = false;
    // A form is shown in the settings, not in a layout.
    if update_layout && matches!(c.body, Body::Panel(_)) {
        let old_settings = if settings.is_file() {
            std::fs::read_to_string(&settings).map_err(|e| format!("{}: {e}", settings.display()))?
        } else {
            config::DEFAULT.to_owned()
        };
        let (text, added) = layout_text(&old_settings, &panel).map_err(|e| format!("{}: {e}", settings.display()))?;
        settings_new = Some(text);
        layout_added = added;
    }

    let asset_text = String::from_utf8(bytes).map_err(|_| "the panel is not UTF-8".to_owned())?;
    let asset = files.put(&format!("ext/{relative}"), &asset_text, None)?;
    // Written back only if it is still as read: a change made meanwhile stays.
    let registration = files.put(REGISTRATION, &registration_new, Some(&registration_sha256))?;
    // The console's own settings file is the console's, not one of cpt's.
    if let Some(text) = settings_new {
        write(&settings, text.as_bytes())?;
    }

    Ok(Installed { project: c.project.clone(), panel, asset, registration, settings, layout_added, sha256 })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_reinstalled_form_keeps_the_check_the_person_registered() {
        let first = registration_text_in("", "form", "project-voice", "Voice", "console/forms/voice.json", &"a".repeat(64)).unwrap();
        let mine = format!("{first}check = [\"/opt/cpt-voice\", \"check-settings\"]\ncheck_sha256 = \"{}\"\n", "b".repeat(64));
        let again = registration_text_in(&mine, "form", "project-voice", "Voice", "console/forms/voice.json", &"c".repeat(64)).unwrap();
        let t: toml::Table = toml::from_str(&again).unwrap();
        let f = &t["form"][0];
        assert_eq!(f["sha256"].as_str(), Some("c".repeat(64).as_str()));
        assert_eq!(f["check"][1].as_str(), Some("check-settings"), "{again}");
        assert_eq!(f["check_sha256"].as_str(), Some("b".repeat(64).as_str()));
        assert_eq!(t["form"].as_array().unwrap().len(), 1);
        // A panel's registration is made anew (nothing of a form's is kept there).
        let p = registration_text_in(&mine.replace("[[form]]", "[[panel]]"), "panel", "project-voice", "Voice", "console/panels/voice.json", &"c".repeat(64))
            .unwrap();
        assert!(!p.contains("check"), "{p}");
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn form_discovery_finds_only_project_form_contributions() {
        let d = tempfile::tempdir().unwrap();
        let projects = d.path().join("projects");
        std::fs::create_dir_all(projects.join("desk")).unwrap();
        std::fs::create_dir_all(projects.join("voice")).unwrap();
        std::fs::write(projects.join("desk/console.form.json"), "{}").unwrap();
        std::fs::write(projects.join("voice/console.panel.json"), "{}").unwrap();
        let found = form_files_under(&projects);
        assert_eq!(found, vec![projects.join("desk/console.form.json")]);
    }

    /// A config folder written directly, as cpt config put writes it, `if_sha256` too
    /// (cpt's own tests check what it refuses: links, files it does not govern, texts it
    /// would not read, a file changed since it was read).
    struct Folder(PathBuf);

    fn sha(text: &str) -> String {
        cpt_client::sha256_hex(text.as_bytes())
    }

    impl OperatorFiles for Folder {
        fn get(&self, file: &str) -> Result<Option<(String, String)>, String> {
            Ok(std::fs::read_to_string(self.0.join(file)).ok().map(|t| {
                let h = sha(&t);
                (t, h)
            }))
        }
        fn put(&self, file: &str, text: &str, if_sha256: Option<&str>) -> Result<PathBuf, String> {
            let p = self.0.join(file);
            if let Some(want) = if_sha256 {
                let now = std::fs::read_to_string(&p).map(|t| sha(&t)).unwrap_or_default();
                if now != want {
                    return Err(format!("{file} changed since it was read"));
                }
            }
            write(&p, text.as_bytes())?;
            Ok(p)
        }
    }

    /// A folder in which someone else changes the registration while an install writes the
    /// panel.
    struct Meanwhile(Folder);

    impl OperatorFiles for Meanwhile {
        fn get(&self, file: &str) -> Result<Option<(String, String)>, String> {
            self.0.get(file)
        }
        fn put(&self, file: &str, text: &str, if_sha256: Option<&str>) -> Result<PathBuf, String> {
            if file != REGISTRATION {
                write(&self.0 .0.join(REGISTRATION), b"# the operator's own change\n")?;
            }
            self.0.put(file, text, if_sha256)
        }
    }

    fn contribution(dir: &Path) -> PathBuf {
        let path = dir.join("console.panel.json");
        let v = json!({
            "schema": SCHEMA,
            "project": "documents",
            "kind": "static",
            "panel": {
                "schema": crate::model::SCHEMA,
                "title": "Documents",
                "view": { "type": "list", "items": [{ "title": "Extract", "actions": [{ "kind": "copy", "label": "copy", "text": "cpt-documents" }] }] }
            }
        });
        std::fs::write(&path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
        path
    }

    #[test]
    fn a_contribution_is_checked_before_it_is_installed() {
        let d = tempfile::tempdir().unwrap();
        let path = contribution(d.path());
        let c = read_contribution(&path, &[]).unwrap();
        assert_eq!(c.project, "documents");
        let Body::Panel(panel) = c.body else { panic!("a panel") };
        std::fs::write(&path, serde_json::to_vec(&json!({"schema": SCHEMA, "project": "../x", "kind": "static", "panel": panel})).unwrap()).unwrap();
        assert!(read_contribution(&path, &[]).unwrap_err().contains("project"));
    }

    #[test]
    fn a_form_is_installed_as_a_panel_is_and_registered_as_a_form() {
        let d = tempfile::tempdir().unwrap();
        let config = d.path().join("config");
        std::fs::create_dir_all(config.join("ext")).unwrap();
        let path = d.path().join("console.form.json");
        let form = json!({ "file": "ext/voice.toml", "title": { "ja": "文字起こし" },
            "schema": { "type": "object", "properties": { "folder": { "type": "string", "x-path": true } } } });
        std::fs::write(&path, serde_json::to_vec(&json!({ "schema": SCHEMA, "project": "voice", "kind": "form", "form": form })).unwrap()).unwrap();
        let c = read_contribution(&path, &[]).unwrap();
        assert_eq!((c.title(), c.asset()), ("文字起こし".to_owned(), "console/forms/voice.json".to_owned()));
        let settings = d.path().join("console.toml");
        let done = install_contribution_with_layout(&c, &settings, &Folder(config.clone()), true).unwrap();
        assert!(!done.layout_added && !settings.exists(), "a form goes in no layout");
        let reg: toml::Value = toml::from_str(&std::fs::read_to_string(config.join(REGISTRATION)).unwrap()).unwrap();
        assert_eq!(reg["form"][0]["name"].as_str(), Some("project-voice"));
        assert!(reg.get("panel").is_none());
        let s = read_registration(&config.join(REGISTRATION)).unwrap();
        assert_eq!(installation_status(&c, &s, &config).unwrap().state, InstallState::Current);
        // A form names its kind's part only, and only an extension's own file.
        for bad in [
            json!({ "schema": SCHEMA, "project": "voice", "kind": "form", "form": form, "panel": { "title": "x", "view": { "type": "text", "text": "" } } }),
            json!({ "schema": SCHEMA, "project": "voice", "kind": "form", "form": { "file": "autonomy.toml", "title": "x", "schema": form["schema"] } }),
            json!({ "schema": SCHEMA, "project": "voice", "kind": "wizard", "form": form }),
        ] {
            std::fs::write(&path, serde_json::to_vec(&bad).unwrap()).unwrap();
            assert!(read_contribution(&path, &[]).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_registration_over_cpts_own_size_limit_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("console.toml");
        std::fs::write(&path, vec![b'#'; (256 << 10) + 1]).unwrap();
        let e = read_registration(&path).unwrap_err();
        assert!(e.contains("256 KiB"), "{e}");
    }

    #[test]
    fn a_batch_rejects_the_same_project_twice_before_any_installation() {
        let d = tempfile::tempdir().unwrap();
        let one = contribution(d.path());
        let two = d.path().join("again.json");
        std::fs::copy(&one, &two).unwrap();
        let paths: Vec<&Path> = vec![one.as_path(), two.as_path()];
        let e = read_contributions(&paths, &[]).unwrap_err();
        assert!(e.contains("twice"), "{e}");
    }

    #[test]
    fn installation_registers_a_config_local_panel_once() {
        let d = tempfile::tempdir().unwrap();
        let source = contribution(d.path());
        let config = d.path().join("config");
        let settings = d.path().join("elsewhere").join("console.toml");
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        std::fs::write(&settings, "# mine\nstart = \"overview\"\n").unwrap();

        let one = install(&source, &settings, &Folder(config.clone())).unwrap();
        assert!(one.asset.ends_with("ext/console/panels/documents.json"));
        assert!(one.layout_added);
        let registration = std::fs::read_to_string(&one.registration).unwrap();
        assert!(registration.contains("file = \"console/panels/documents.json\""));
        let settings_text = std::fs::read_to_string(&settings).unwrap();
        assert!(settings_text.starts_with("# mine"));
        assert!(settings_text.contains("use = \"ext:project-documents\""));

        let two = install(&source, &settings, &Folder(config.clone())).unwrap();
        assert!(!two.layout_added);
        let registration = std::fs::read_to_string(&one.registration).unwrap();
        assert_eq!(registration.matches("project-documents").count(), 1);
        let settings_text = std::fs::read_to_string(&settings).unwrap();
        let v: toml::Value = toml::from_str(&settings_text).unwrap();
        assert_eq!(v["layout"]["projects"]["panel"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_registration_changed_while_installing_is_not_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let source = contribution(d.path());
        let config = d.path().join("config");
        let settings = d.path().join("console.toml");
        let e = install_with_layout(&source, &settings, &Meanwhile(Folder(config.clone())), false).unwrap_err();
        assert!(e.contains("changed since it was read"), "{e}");
        assert_eq!(std::fs::read_to_string(config.join(REGISTRATION)).unwrap(), "# the operator's own change\n");
        // Read again, it installs over the change it now has.
        install_with_layout(&source, &settings, &Folder(config.clone()), false).unwrap();
        let text = std::fs::read_to_string(config.join(REGISTRATION)).unwrap();
        assert!(text.contains("# the operator's own change") && text.contains("project-documents"), "{text}");
    }

    #[test]
    fn a_new_projects_layout_uses_the_settings_language() {
        let (ja, _) = layout_text("", "project-documents").unwrap();
        assert!(ja.contains("title = \"プロジェクト\""), "{ja}");
        let (en, _) = layout_text("locale = \"en\"\n", "project-documents").unwrap();
        assert!(en.contains("title = \"Projects\""), "{en}");
    }

    #[test]
    fn registration_replaces_only_the_same_named_panel() {
        let old = "# operator\n[[panel]]\nname = \"crm\"\ncommand = [\"/bin/crm\"]\nsha256 = \"00\"\n\n[[panel]]\nname = \"project-documents\"\nfile = \"old.json\"\nsha256 = \"11\"\n";
        let new = registration_text(old, "project-documents", "Documents", "console/panels/documents.json", "22").unwrap();
        assert!(new.starts_with("# operator"));
        assert!(new.contains("name = \"crm\""));
        assert_eq!(new.matches("project-documents").count(), 1);
        assert!(new.contains("sha256 = \"22\""));
    }

    #[test]
    fn an_installed_form_keeps_the_order_the_project_wrote() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("console.form.json");
        let text = r#"{
  "schema": "cpt.console-project-panel/1",
  "project": "desk",
  "kind": "form",
  "form": {
    "file": "ext/desk.toml",
    "title": "Desk",
    "schema": { "type": "object", "properties": {
      "zz": { "type": "string" },
      "aa": { "type": "string" }
    } }
  }
}
"#;
        std::fs::write(&path, text).unwrap();
        let config = d.path().join("config");
        let installed = install_with_layout(&path, &d.path().join("console.toml"), &Folder(config.clone()), false).unwrap();
        let asset = std::fs::read_to_string(config.join("ext/console/forms/desk.json")).unwrap();
        assert!(asset.find("\"zz\"").unwrap() < asset.find("\"aa\"").unwrap(), "{asset}");
        assert_eq!(installed.sha256, sha(&asset));
    }

    #[test]
    fn registration_can_be_installed_without_touching_the_layout() {
        let d = tempfile::tempdir().unwrap();
        let source = contribution(d.path());
        let settings = d.path().join("config").join("console.toml");
        let installed = install_with_layout(&source, &settings, &Folder(d.path().join("config")), false).unwrap();
        assert!(!installed.layout_added);
        assert!(installed.registration.is_file());
        assert!(!settings.exists(), "registration alone does not write console.toml");
    }

    #[test]
    fn check_reports_current_missing_update_and_conflicting_installations() {
        let d = tempfile::tempdir().unwrap();
        let source = contribution(d.path());
        let c = read_contribution(&source, &[]).unwrap();
        let config = d.path().join("config");
        let settings = d.path().join("settings.toml");
        let registration = config.join("ext").join("console.toml");

        assert_eq!(installation_status(&c, "", &config).unwrap().state, InstallState::NotRegistered);
        install_with_layout(&source, &settings, &Folder(config.clone()), false).unwrap();
        let text = std::fs::read_to_string(&registration).unwrap();
        let current = installation_status(&c, &text, &config).unwrap();
        assert_eq!(current.state, InstallState::Current);
        // A pin written in uppercase (as Windows' Get-FileHash prints it) is the same pin.
        let upper = text.replace(&current.sha256, &current.sha256.to_uppercase());
        assert_ne!(upper, text);
        assert_eq!(installation_status(&c, &upper, &config).unwrap().state, InstallState::Current);

        let asset = config.join("ext/console/panels/documents.json");
        std::fs::write(&asset, b"{}\n").unwrap();
        assert_eq!(installation_status(&c, &text, &config).unwrap().state, InstallState::UpdateAvailable);
        std::fs::remove_file(&asset).unwrap();
        assert_eq!(installation_status(&c, &text, &config).unwrap().state, InstallState::AssetMissing);

        let conflict = registration_text("", "project-documents", "Documents", "elsewhere/documents.json", "00").unwrap();
        assert_eq!(installation_status(&c, &conflict, &config).unwrap().state, InstallState::RegistrationConflict);
    }
}
