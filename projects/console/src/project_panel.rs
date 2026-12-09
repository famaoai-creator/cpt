//! A project's static console panel contribution (`cpt.console-project-panel/1`) and its
//! installation into the operator's governed console registration.
//!
//! The project keeps the contribution beside its own source. Installing it copies the panel
//! itself under `<config>/ext/console/panels/`, where cpt's existing extension governance
//! fingerprints it, and registers it in `<config>/ext/console.toml`. The person still has to
//! look and run `cpt ext accept`; installing never accepts the change.

use crate::config;
use crate::model::Panel;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use toml_edit::{value, ArrayOfTables, DocumentMut, Item, Table};

pub const SCHEMA: &str = "cpt.console-project-panel/1";
const MAX_BYTES: u64 = 1 << 20;
const MAX_REGISTRATION_BYTES: u64 = 256 << 10;

#[derive(Debug, Clone)]
pub struct Contribution {
    pub project: String,
    pub panel: Panel,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContributionFile {
    schema: String,
    project: String,
    kind: String,
    panel: Panel,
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

/// Read and check a contribution file. `views` are the custom view types the console's
/// current registration declares; built-in views are checked by the panel itself.
pub fn read_contribution(path: &Path, views: &[String]) -> Result<Contribution, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("{}: larger than 1 MiB", path.display()));
    }
    let c: ContributionFile = serde_json::from_slice(&bytes)
        .map_err(|e| format!("{}: not {SCHEMA}: {e}", path.display()))?;
    if c.schema != SCHEMA {
        return Err(format!(
            "{}: schema {:?}: {SCHEMA}",
            path.display(),
            c.schema
        ));
    }
    if !config::valid_name(&c.project) {
        return Err(format!(
            "{}: project {:?}: lowercase letters, digits and '-'",
            path.display(),
            c.project
        ));
    }
    if c.kind != "static" {
        return Err(format!(
            "{}: kind {:?}: only \"static\" is a project panel contribution",
            path.display(),
            c.kind
        ));
    }
    if c.panel.title.trim().is_empty() {
        return Err(format!("{}: panel.title is empty", path.display()));
    }
    c.panel
        .check(views)
        .map_err(|e| format!("{}: panel: {e}", path.display()))?;
    Ok(Contribution {
        project: c.project,
        panel: c.panel,
    })
}

/// Read and check a batch before any of it is installed. One project may appear once:
/// otherwise two files in the same batch would silently replace each other.
pub fn read_contributions(paths: &[&Path], views: &[String]) -> Result<Vec<Contribution>, String> {
    let mut out = Vec::new();
    let mut projects = std::collections::BTreeSet::new();
    for path in paths {
        let c = read_contribution(path, views)?;
        if !projects.insert(c.project.clone()) {
            return Err(format!(
                "{}: project {:?} is given twice in one install batch",
                path.display(),
                c.project
            ));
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
            file.take(MAX_REGISTRATION_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    }
    if bytes.len() as u64 > MAX_REGISTRATION_BYTES {
        return Err(format!(
            "{}: larger than 256 KiB; split the extension registration before installing panels",
            path.display()
        ));
    }
    String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8", path.display()))
}

/// The custom view names declared in an `ext/console.toml` text.
pub fn registered_views(text: &str) -> Result<Vec<String>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let v: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
    Ok(v.get("view")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.get("name").and_then(|n| n.as_str()).map(str::to_owned))
        .collect())
}

fn normalized_panel(panel: &Panel) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec_pretty(panel).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn registered_panel(text: &str, panel: &str) -> Result<Option<toml::Value>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let v: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
    Ok(v.get("panel")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .find(|p| p.get("name").and_then(|n| n.as_str()) == Some(panel))
        .cloned())
}

/// Compare a checked contribution with `ext/console.toml` and the installed asset. This
/// reads files only; it never changes them.
pub fn installation_status(
    c: &Contribution,
    registration_text: &str,
    config: &Path,
) -> Result<Installation, String> {
    let panel = format!("project-{}", c.project);
    let file = format!("console/panels/{}.json", c.project);
    let bytes = normalized_panel(&c.panel)?;
    let sha256 = format!("{:x}", Sha256::digest(&bytes));
    let Some(registration) = registered_panel(registration_text, &panel)? else {
        return Ok(Installation {
            state: InstallState::NotRegistered,
            panel,
            file,
            sha256,
        });
    };
    let registered_file = registration
        .get("file")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if registered_file != file {
        return Ok(Installation {
            state: InstallState::RegistrationConflict,
            panel,
            file,
            sha256,
        });
    }
    let asset = config.join("ext").join(&file);
    if !asset.is_file() {
        return Ok(Installation {
            state: InstallState::AssetMissing,
            panel,
            file,
            sha256,
        });
    }
    let asset_sha256 = crate::extension::sha256_file(&asset)?;
    let registered_sha256 = registration
        .get("sha256")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let state = if asset_sha256 == sha256 && registered_sha256.eq_ignore_ascii_case(&sha256) {
        InstallState::Current
    } else {
        InstallState::UpdateAvailable
    };
    Ok(Installation {
        state,
        panel,
        file,
        sha256,
    })
}

fn doc(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>().map_err(|e| e.to_string())
}

/// `ext/console.toml` with exactly one `[[panel]]` for this project panel.
pub fn registration_text(
    text: &str,
    panel: &str,
    title: &str,
    file: &str,
    sha256: &str,
) -> Result<String, String> {
    let mut d = doc(text)?;
    let item = d
        .entry("panel")
        .or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
    let panels = item
        .as_array_of_tables_mut()
        .ok_or("panel is not an array of tables")?;
    panels.retain(|t| t.get("name").and_then(|n| n.as_str()) != Some(panel));
    let mut t = Table::new();
    t.insert("name", value(panel));
    t.insert("title", value(title));
    t.insert("file", value(file));
    t.insert("sha256", value(sha256));
    panels.push(t);
    Ok(d.to_string())
}

fn table_entry<'a>(parent: &'a mut Table, key: &str) -> Result<&'a mut Table, String> {
    parent
        .entry(key)
        .or_insert(Item::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(|| format!("{key} is not a table"))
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
        projects.insert(
            "title",
            value(if english {
                "Projects"
            } else {
                "プロジェクト"
            }),
        );
    }
    if !projects.contains_key("columns") {
        projects.insert("columns", value(12_i64));
    }
    let item = projects
        .entry("panel")
        .or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
    let panels = item
        .as_array_of_tables_mut()
        .ok_or("layout.projects.panel is not an array of tables")?;
    let use_name = format!("ext:{panel}");
    if panels
        .iter()
        .any(|t| t.get("use").and_then(|n| n.as_str()) == Some(use_name.as_str()))
    {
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
        Ok(std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(path))
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("console-tmp");
    std::fs::write(&tmp, bytes)
        .and_then(|_| std::fs::rename(&tmp, path))
        .map_err(|e| format!("{}: {e}", path.display()))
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
        v["path"]
            .as_str()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .ok_or(format!("cpt config put did not say where it wrote {file}"))
    }
}

/// The registration, relative to cpt's config folder.
const REGISTRATION: &str = "ext/console.toml";

/// `ext/console.toml` as cpt has it, within cpt's bound for a registration: its text and
/// sha256 (both `""` when there is none), the sha256 to write it back with.
pub fn registration_of(files: &dyn OperatorFiles) -> Result<(String, String), String> {
    let (text, sha256) = files.get(REGISTRATION)?.unwrap_or_default();
    if text.len() as u64 > MAX_REGISTRATION_BYTES {
        return Err(format!(
            "{REGISTRATION}: larger than 256 KiB; split the extension registration before installing panels"
        ));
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
pub fn install_with_layout(
    contribution: &Path,
    settings: &Path,
    files: &dyn OperatorFiles,
    update_layout: bool,
) -> Result<Installed, String> {
    let (old_registration, _) = registration_of(files)?;
    let views = registered_views(&old_registration).map_err(|e| format!("{REGISTRATION}: {e}"))?;
    let c = read_contribution(contribution, &views)?;
    install_contribution_with_layout(&c, settings, files, update_layout)
}

/// Install a contribution that has already been checked. A batch install can check every
/// file before writing the first one, then call this for each.
pub fn install_contribution_with_layout(
    c: &Contribution,
    settings: &Path,
    files: &dyn OperatorFiles,
    update_layout: bool,
) -> Result<Installed, String> {
    let settings = absolute(settings)?;
    let (old_registration, registration_sha256) = registration_of(files)?;

    let panel = format!("project-{}", c.project);
    let relative = format!("console/panels/{}.json", c.project);
    let bytes = normalized_panel(&c.panel)?;
    let sha256 = format!("{:x}", Sha256::digest(&bytes));
    let registration_new = registration_text(
        &old_registration,
        &panel,
        &c.panel.title,
        &relative,
        &sha256,
    )
    .map_err(|e| format!("{REGISTRATION}: {e}"))?;
    let mut settings_new = None;
    let mut layout_added = false;
    if update_layout {
        let old_settings = if settings.is_file() {
            std::fs::read_to_string(&settings)
                .map_err(|e| format!("{}: {e}", settings.display()))?
        } else {
            config::DEFAULT.to_owned()
        };
        let (text, added) = layout_text(&old_settings, &panel)
            .map_err(|e| format!("{}: {e}", settings.display()))?;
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

    Ok(Installed {
        project: c.project.clone(),
        panel,
        asset,
        registration,
        settings,
        layout_added,
        sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A config folder written directly, as cpt config put writes it, `if_sha256` too
    /// (cpt's own tests check what it refuses: links, files it does not govern, texts it
    /// would not read, a file changed since it was read).
    struct Folder(PathBuf);

    fn sha(text: &str) -> String {
        format!("{:x}", Sha256::digest(text.as_bytes()))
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
        std::fs::write(
            &path,
            serde_json::to_vec(
                &json!({"schema": SCHEMA, "project": "../x", "kind": "static", "panel": c.panel}),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(read_contribution(&path, &[])
            .unwrap_err()
            .contains("project"));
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
        assert_eq!(
            v["layout"]["projects"]["panel"].as_array().unwrap().len(),
            1
        );
    }

    #[test]
    fn a_registration_changed_while_installing_is_not_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let source = contribution(d.path());
        let config = d.path().join("config");
        let settings = d.path().join("console.toml");
        let e = install_with_layout(&source, &settings, &Meanwhile(Folder(config.clone())), false)
            .unwrap_err();
        assert!(e.contains("changed since it was read"), "{e}");
        assert_eq!(
            std::fs::read_to_string(config.join(REGISTRATION)).unwrap(),
            "# the operator's own change\n"
        );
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
        let new = registration_text(
            old,
            "project-documents",
            "Documents",
            "console/panels/documents.json",
            "22",
        )
        .unwrap();
        assert!(new.starts_with("# operator"));
        assert!(new.contains("name = \"crm\""));
        assert_eq!(new.matches("project-documents").count(), 1);
        assert!(new.contains("sha256 = \"22\""));
    }

    #[test]
    fn registration_can_be_installed_without_touching_the_layout() {
        let d = tempfile::tempdir().unwrap();
        let source = contribution(d.path());
        let settings = d.path().join("config").join("console.toml");
        let installed =
            install_with_layout(&source, &settings, &Folder(d.path().join("config")), false)
                .unwrap();
        assert!(!installed.layout_added);
        assert!(installed.registration.is_file());
        assert!(
            !settings.exists(),
            "registration alone does not write console.toml"
        );
    }

    #[test]
    fn check_reports_current_missing_update_and_conflicting_installations() {
        let d = tempfile::tempdir().unwrap();
        let source = contribution(d.path());
        let c = read_contribution(&source, &[]).unwrap();
        let config = d.path().join("config");
        let settings = d.path().join("settings.toml");
        let registration = config.join("ext").join("console.toml");

        assert_eq!(
            installation_status(&c, "", &config).unwrap().state,
            InstallState::NotRegistered
        );
        install_with_layout(&source, &settings, &Folder(config.clone()), false).unwrap();
        let text = std::fs::read_to_string(&registration).unwrap();
        assert_eq!(
            installation_status(&c, &text, &config).unwrap().state,
            InstallState::Current
        );

        let asset = config.join("ext/console/panels/documents.json");
        std::fs::write(&asset, b"{}\n").unwrap();
        assert_eq!(
            installation_status(&c, &text, &config).unwrap().state,
            InstallState::UpdateAvailable
        );
        std::fs::remove_file(&asset).unwrap();
        assert_eq!(
            installation_status(&c, &text, &config).unwrap().state,
            InstallState::AssetMissing
        );

        let conflict = registration_text(
            "",
            "project-documents",
            "Documents",
            "elsewhere/documents.json",
            "00",
        )
        .unwrap();
        assert_eq!(
            installation_status(&c, &conflict, &config).unwrap().state,
            InstallState::RegistrationConflict
        );
    }

}
