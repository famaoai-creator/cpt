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

/// Make a directory below `<config>/ext`, refusing links and non-directories. cpt's
/// governed-file fingerprint is path based; a linked folder could put the panel outside
/// the tree the person reviewed.
fn governed_dir(config: &Path, parts: &[&str]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let mut at = config.to_path_buf();
    for part in parts {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!(
                    "{}: a link is not a governed folder; move it away so cpt ext can fingerprint a real folder",
                    at.display()
                ));
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(format!(
                    "{}: not a folder; move it away before installing the panel",
                    at.display()
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&at).map_err(|e| format!("{}: {e}", at.display()))?;
            }
            Err(e) => return Err(format!("{}: {e}", at.display())),
        }
    }
    Ok(at)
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

/// Install one contribution for a console settings file, registering it in cpt's configuration folder.
///
/// This writes operator files but never accepts them. The panel asset is inside
/// `<config>/ext/`, so cpt's governed-file fingerprint sees later changes as a change the
/// person must accept; the sha256 in the registration is a second, exact pin.
pub fn install(contribution: &Path, settings: &Path, config: &Path) -> Result<Installed, String> {
    install_with_layout(contribution, settings, config, true)
}

/// Install one contribution file, choosing whether `[layout.projects]` is also updated.
pub fn install_with_layout(
    contribution: &Path,
    settings: &Path,
    config: &Path,
    update_layout: bool,
) -> Result<Installed, String> {
    let config_dir = absolute(config)?;
    let registration = config_dir.join("ext").join("console.toml");
    let old_registration = read_registration(&registration)?;
    let views = registered_views(&old_registration)
        .map_err(|e| format!("{}: {e}", registration.display()))?;
    let c = read_contribution(contribution, &views)?;
    install_contribution_with_layout(&c, settings, config, update_layout)
}

/// Install a contribution that has already been checked. A batch install can check every
/// file before writing the first one, then call this for each.
pub fn install_contribution_with_layout(
    c: &Contribution,
    settings: &Path,
    config: &Path,
    update_layout: bool,
) -> Result<Installed, String> {
    let settings = absolute(settings)?;
    let config_dir = absolute(config)?;
    let registration = config_dir.join("ext").join("console.toml");
    let old_registration = read_registration(&registration)?;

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
    .map_err(|e| format!("{}: {e}", registration.display()))?;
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

    let asset_dir = governed_dir(&config_dir, &["ext", "console", "panels"])?;
    let asset = asset_dir.join(format!("{}.json", c.project));
    write(&asset, &bytes)?;
    write(&registration, registration_new.as_bytes())?;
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

        let one = install(&source, &settings, &config).unwrap();
        assert!(one.asset.ends_with("ext/console/panels/documents.json"));
        assert!(one.layout_added);
        let registration = std::fs::read_to_string(&one.registration).unwrap();
        assert!(registration.contains("file = \"console/panels/documents.json\""));
        let settings_text = std::fs::read_to_string(&settings).unwrap();
        assert!(settings_text.starts_with("# mine"));
        assert!(settings_text.contains("use = \"ext:project-documents\""));

        let two = install(&source, &settings, &config).unwrap();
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
            install_with_layout(&source, &settings, d.path().join("config").as_path(), false)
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
        install_with_layout(&source, &settings, &config, false).unwrap();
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

    #[test]
    fn installation_refuses_a_governed_folder_that_is_not_a_real_folder() {
        let d = tempfile::tempdir().unwrap();
        let source = contribution(d.path());
        let config = d.path().join("config");
        let settings = d.path().join("settings.toml");
        std::fs::create_dir_all(config.join("ext")).unwrap();
        std::fs::write(config.join("ext").join("console"), "not a folder").unwrap();
        let e = install_with_layout(&source, &settings, &config, false).unwrap_err();
        assert!(e.contains("not a folder"), "{e}");
        assert!(!config.join("ext").join("console.toml").exists());
    }

    #[cfg(unix)]
    #[test]
    fn installation_refuses_a_linked_governed_folder() {
        let d = tempfile::tempdir().unwrap();
        let source = contribution(d.path());
        let config = d.path().join("config");
        let settings = d.path().join("settings.toml");
        let outside = d.path().join("outside");
        std::fs::create_dir_all(config.join("ext")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, config.join("ext").join("console")).unwrap();
        let e = install_with_layout(&source, &settings, &config, false).unwrap_err();
        assert!(e.contains("link is not a governed folder"), "{e}");
        assert!(!outside.join("panels").exists());
    }
}
