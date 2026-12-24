//! Policy templates (`cpt autonomy templates`, `cpt autonomy init`): the person's starting
//! `autonomy.toml`, and the control packs a stricter template lays over it.
//!
//! `by-hand` has no rules: the person decides, and delegates one decision at a time. Every
//! other template has the same rules, those of `autonomous`: day-to-day decisions go on
//! without a person, sampled afterwards, under a breaker. A stricter template adds control
//! packs (`<config>/controls/<name>.toml`), which only tighten: shadow before live, hours,
//! keys, a larger sample, a longer log. The files are in `crates/cpt-services/templates/autonomy/`.

use serde::Serialize;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;

mod external;
pub use cpt_services::templates::DEFAULT;
use cpt_services::templates::{policy, BUNDLED};

#[derive(Debug, Clone, Serialize)]
pub struct Template {
    pub name: String,
    pub title: String,
    pub description: String,
    pub packs: Vec<String>,
}

pub fn all() -> Vec<Template> {
    BUNDLED
        .iter()
        .map(|(name, meta, packs)| {
            let v: toml::Value = toml::from_str(meta).unwrap_or(toml::Value::Table(Default::default()));
            let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_owned();
            Template { name: (*name).into(), title: s("title"), description: s("description"), packs: packs.iter().map(|(n, _)| (*n).into()).collect() }
        })
        .collect()
}

#[derive(Debug, Serialize)]
pub struct Catalog {
    pub default: &'static str,
    pub items: Vec<Template>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub invalid: std::collections::BTreeMap<String, String>,
}

pub fn catalog(config: &Path) -> Result<Catalog, String> {
    let mut catalog = Catalog { default: DEFAULT, items: all(), invalid: Default::default() };
    external::list(config, &mut catalog)?;
    Ok(catalog)
}

fn check_inputs(owner: &str, tz: &str) -> Result<(), String> {
    if !crate::name::line_ok(owner, 100) || owner.contains(['"', '\\']) {
        return Err("--owner names the person who answers for the rules (1 to 100 characters, no quotes)".into());
    }
    // An offset (+09:00) or a time zone name (Asia/Tokyo), as the policy reads it; nothing
    // else goes into the file.
    crate::autonomy::parse_tz(tz).map_err(|e| format!("--{e}"))?;
    Ok(())
}

/// The files of template `name` for `owner` in time zone `tz`: (path under the config
/// folder, text).
pub fn render(name: &str, owner: &str, tz: &str) -> Result<Vec<(String, String)>, String> {
    let (_, _, packs) = BUNDLED
        .iter()
        .find(|(n, _, _)| *n == name)
        .ok_or_else(|| format!("no template {name:?}: {}", BUNDLED.iter().map(|(n, _, _)| *n).collect::<Vec<_>>().join(", ")))?;
    check_inputs(owner, tz)?;
    let names: Vec<_> = packs.iter().map(|(n, _)| *n).collect();
    let mut files = vec![(crate::autonomy::POLICY_FILE.to_owned(), policy(name, owner, tz, &names))];
    files.extend(packs.iter().map(|(n, t)| (format!("controls/{n}.toml"), (*t).to_owned())));
    Ok(files)
}

/// Write template `name` into `config`. Only bundled templates may use `replace`
/// (then it is moved aside to `<file>.<time>.bak`). What is written is read back by cpt's
/// own loader first, so a template never leaves a policy cpt refuses.
pub fn install(config: &Path, name: &str, owner: &str, tz: &str, replace: bool, now: i64) -> Result<Value, String> {
    let bundled = BUNDLED.iter().any(|(n, _, _)| *n == name);
    let files = if bundled {
        render(name, owner, tz)?
    } else {
        check_inputs(owner, tz)?;
        external::files(config, name, owner, tz)?
    };
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    for (rel, text) in &files {
        let p = tmp.path().join(rel);
        std::fs::create_dir_all(p.parent().expect("has a folder")).map_err(cpt_client::files::failed("create the folder of", &p))?;
        std::fs::write(&p, text).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let loaded = crate::autonomy::load(tmp.path()).map_err(|e| {
        let detail = e.replace(&format!("{}{}", tmp.path().display(), std::path::MAIN_SEPARATOR), "");
        format!("template {name} does not load: {detail}")
    })?;
    if loaded.owner.as_deref() != Some(owner) || loaded.tz != tz {
        return Err(format!("template {name} did not preserve the owner and time zone"));
    }
    for (rel, _) in files.iter().skip(1) {
        let pack = Path::new(rel).file_stem().and_then(|s| s.to_str()).expect("control pack");
        if !loaded.packs.contains_key(pack) {
            return Err(format!("template {name} omits {pack} from the policy"));
        }
        crate::ext::governed_path(config, rel).map_err(|e| e.to_string())?;
    }
    let mut there = Vec::new();
    for (rel, _) in &files {
        let path = config.join(rel);
        if !bundled {
            let cedar = path.with_extension("cedar");
            match cedar.symlink_metadata() {
                Ok(_) => return Err(format!("{} already exists; review its controls before adding packs", cedar.display())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", cedar.display())),
            }
        }
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() => there.push(rel),
            Ok(_) => return Err(format!("{rel}: cannot replace a link or directory")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{rel}: {e}")),
        }
    }
    if !bundled && !there.is_empty() {
        return Err(format!(
            "external template {name} cannot replace {}. Add the packs to the existing policy after review.",
            there.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if !there.is_empty() && !replace {
        return Err(format!(
            "{} already there: give --replace to put the template in its place (the old one is kept as .bak)",
            there.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    // A failed write or backup must not reset a live pack before its policy is ready.
    let mut pending = Vec::with_capacity(files.len());
    for (rel, text) in files.iter().skip(1).chain(files.first()) {
        let p = config.join(rel);
        let parent = p.parent().expect("config folder");
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        let mut staged = tempfile::NamedTempFile::new_in(parent).map_err(|e| format!("{rel}: {e}"))?;
        staged.write_all(text.as_bytes()).map_err(|e| format!("{rel}: {e}"))?;
        pending.push((rel, staged));
    }
    let mut moved = Vec::new();
    for rel in &there {
        let bak = config.join(format!("{rel}.{now}.bak"));
        std::fs::hard_link(config.join(rel), &bak).map_err(|e| format!("cannot back up {rel} to {}: {e}", bak.display()))?;
        moved.push(bak);
    }
    // Publish controls before the policy that refers to them.
    for (rel, staged) in pending {
        let p = config.join(rel);
        if there.contains(&rel) { staged.persist(&p) } else { staged.persist_noclobber(&p) }
            .map_err(|e| format!("cannot write {}: {e}. Check controls/ before retrying.", p.display()))?;
    }
    Ok(
        json!({ "template": name, "written": files.iter().map(|(r, t)| json!({ "file": config.join(r), "sha256": crate::audit::sha256_hex(t.as_bytes()) })).collect::<Vec<_>>(), "kept_aside": moved }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_loads_and_a_stricter_one_only_adds_packs() {
        let base_rules = |config: &Path| crate::autonomy::load(config).unwrap();
        for t in all() {
            assert!(!t.title.is_empty() && !t.description.is_empty(), "{}", t.name);
            let d = tempfile::tempdir().unwrap();
            install(d.path(), &t.name, "Owner Name", "+09:00", false, 1).unwrap();
            let p = base_rules(d.path());
            let v = serde_json::to_value(&p).unwrap();
            assert_eq!(v["owner"], "Owner Name", "{}", t.name);
            if t.name == cpt_services::templates::BY_HAND {
                assert!(p.rules.iter().all(|r| r.written_in != crate::autonomy::POLICY_FILE), "by hand: no rule of the file decides");
                continue;
            }
            // Day-to-day decisions are delegated in every other template.
            let text = std::fs::read_to_string(d.path().join("autonomy.toml")).unwrap();
            for decision in ["accept", "rework", "dispatch", "send", "schedule", "agenda", "dispose", "prune"] {
                assert!(text.contains(&format!("decision = \"{decision}\"")), "{} {decision}", t.name);
            }
            for p in &t.packs {
                assert!(d.path().join(format!("controls/{p}.toml")).is_file());
                assert!(text.contains(&format!("packs = [\"{p}\"]")), "{text}");
            }
            // Nothing that widens or that only a person does.
            for never in ["label", "config", "secret-remove", "new", "close", "capture", "release"] {
                assert!(!text.lines().any(|l| l.trim() == format!("decision = \"{never}\"")), "{} {never}", t.name);
            }
        }
    }

    #[test]
    fn a_policy_backup_conflict_does_not_change_the_live_pack() {
        let d = tempfile::tempdir().unwrap();
        install(d.path(), "fsa", "P", "+09:00", false, 1).unwrap();
        let pack = d.path().join("controls/fsa.toml");
        std::fs::write(&pack, "live=false").unwrap();
        std::fs::write(d.path().join("autonomy.toml.2.bak"), "prior backup").unwrap();
        assert!(install(d.path(), "fsa", "P", "+09:00", true, 2).is_err());
        assert_eq!(std::fs::read_to_string(pack).unwrap(), "live=false");
        assert!(!d.path().join("controls/fsa.toml.2.bak").exists());
    }

    #[test]
    fn init_keeps_what_is_there_unless_told_and_refuses_bad_owners() {
        let d = tempfile::tempdir().unwrap();
        install(d.path(), "fsa", "P", "+09:00", false, 1).unwrap();
        assert!(install(d.path(), "fsa", "P", "+09:00", false, 2).unwrap_err().contains("--replace"));
        let v = install(d.path(), "nist", "P", "-05:00", true, 3).unwrap();
        assert_eq!(v["kept_aside"].as_array().unwrap().len(), 1, "{v}");
        let bak = d.path().join("autonomy.toml.3.bak");
        let prior = std::fs::read(&bak).unwrap();
        let current = std::fs::read(d.path().join("autonomy.toml")).unwrap();
        assert!(install(d.path(), "autonomous", "P", "+09:00", true, 3).is_err());
        assert_eq!(std::fs::read(bak).unwrap(), prior);
        assert_eq!(std::fs::read(d.path().join("autonomy.toml")).unwrap(), current);
        assert!(render("autonomous", "a\"b", "+09:00").is_err());
        assert!(render("autonomous", "P", "9").is_err());
        assert!(render("lenient", "P", "+09:00").is_err());
        assert!(render("autonomous", "P", "Asia/Tokyo").unwrap()[0].1.contains("tz = \"Asia/Tokyo\""));
        assert!(render("autonomous", "P", "Tokyo\"\n[x]").is_err() && render("autonomous", "P", "09:00").is_err());
    }
}
