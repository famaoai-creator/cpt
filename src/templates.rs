//! Policy templates (`cpt autonomy templates`, `cpt autonomy init`): the person's starting
//! `autonomy.toml`, and the control packs a stricter template lays over it.
//!
//! Every template has the same rules, those of `autonomous`: day-to-day decisions go on
//! without a person, sampled afterwards, under a breaker. A stricter template adds control
//! packs (`<config>/controls/<name>.toml`), which only tighten: shadow before live, hours,
//! keys, a larger sample, a longer log. The files are in `templates/autonomy/`.

use serde::Serialize;
use serde_json::{json, Value};
use std::path::Path;

const BASE: &str = include_str!("../templates/autonomy/autonomous/autonomy.toml");

/// A pack as (name, text).
type Pack = (&'static str, &'static str);

/// (name, template.toml, packs).
const ALL: &[(&str, &str, &[Pack])] = &[
    ("autonomous", include_str!("../templates/autonomy/autonomous/template.toml"), &[]),
    ("fsa", include_str!("../templates/autonomy/fsa/template.toml"), &[("fsa", include_str!("../templates/autonomy/fsa/fsa.toml"))]),
    ("nist", include_str!("../templates/autonomy/nist/template.toml"), &[("nist", include_str!("../templates/autonomy/nist/nist.toml"))]),
];

/// The template `cpt autonomy init` applies when none is named.
pub const DEFAULT: &str = "autonomous";

#[derive(Debug, Clone, Serialize)]
pub struct Template {
    pub name: &'static str,
    pub title: String,
    pub description: String,
    pub packs: Vec<&'static str>,
}

pub fn all() -> Vec<Template> {
    ALL.iter()
        .map(|(name, meta, packs)| {
            let v: toml::Value = toml::from_str(meta).unwrap_or(toml::Value::Table(Default::default()));
            let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_owned();
            Template { name, title: s("title"), description: s("description"), packs: packs.iter().map(|(n, _)| *n).collect() }
        })
        .collect()
}

/// The files of template `name` for `owner` in time zone `tz`: (path under the config
/// folder, text).
pub fn render(name: &str, owner: &str, tz: &str) -> Result<Vec<(String, String)>, String> {
    let (_, _, packs) = ALL
        .iter()
        .find(|(n, _, _)| *n == name)
        .ok_or_else(|| format!("no template {name:?}: {}", ALL.iter().map(|(n, _, _)| *n).collect::<Vec<_>>().join(", ")))?;
    if !crate::name::line_ok(owner, 100) || owner.contains(['"', '\\']) {
        return Err("--owner names the person who answers for the rules (1 to 100 characters, no quotes)".into());
    }
    // An offset (+09:00) or a time zone name (Asia/Tokyo), as the policy reads it; nothing
    // else goes into the file.
    crate::autonomy::parse_tz(tz).map_err(|e| format!("--{e}"))?;
    // The templates are written with \n; a checkout may have given them \r\n (Windows).
    let mut policy = BASE.replace("\r\n", "\n").replace("{owner}", owner).replace("{tz}", tz);
    if !packs.is_empty() {
        let list = packs.iter().map(|(n, _)| format!("{n:?}")).collect::<Vec<_>>().join(", ");
        let at = format!("tz = \"{tz}\"\n");
        if !policy.contains(&at) {
            return Err(format!("template {name:?} has no tz line to put its packs after"));
        }
        policy = policy.replacen(&at, &format!("{at}packs = [{list}]\n"), 1);
    }
    let mut files = vec![(crate::autonomy::POLICY_FILE.to_owned(), policy)];
    files.extend(packs.iter().map(|(n, t)| (format!("controls/{n}.toml"), (*t).to_owned())));
    Ok(files)
}

/// Write template `name` into `config`. A file there already is kept unless `replace`
/// (then it is moved aside to `<file>.<time>.bak`). What is written is read back by cpt's
/// own loader first, so a template never leaves a policy cpt refuses.
pub fn install(config: &Path, name: &str, owner: &str, tz: &str, replace: bool, now: i64) -> Result<Value, String> {
    let files = render(name, owner, tz)?;
    // Loaded as it will be, in a folder of its own.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!("cpt-template-{}-{now}-{n}", std::process::id()));
    for (rel, text) in &files {
        let p = tmp.join(rel);
        std::fs::create_dir_all(p.parent().expect("has a folder")).map_err(|e| format!("{}: {e}", p.parent().expect("has a folder").display()))?;
        std::fs::write(&p, text).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let loaded = crate::autonomy::load(&tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    loaded.map_err(|e| format!("template {name} does not load: {e}"))?;
    let there: Vec<&String> = files.iter().map(|(r, _)| r).filter(|r| config.join(r).exists()).collect();
    if !there.is_empty() && !replace {
        return Err(format!(
            "{} already there: give --replace to put the template in its place (the old one is kept as .bak)",
            there.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    let mut moved = Vec::new();
    for (rel, text) in &files {
        let p = config.join(rel);
        if p.exists() {
            let bak = config.join(format!("{rel}.{now}.bak"));
            std::fs::rename(&p, &bak).map_err(|e| format!("cannot move {} aside: {e}", p.display()))?;
            moved.push(bak);
        }
        std::fs::create_dir_all(p.parent().expect("has a folder")).map_err(|e| format!("{e}"))?;
        std::fs::write(&p, text).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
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
            install(d.path(), t.name, "Owner Name", "+09:00", false, 1).unwrap();
            let p = base_rules(d.path());
            let v = serde_json::to_value(&p).unwrap();
            assert_eq!(v["owner"], "Owner Name", "{}", t.name);
            // Day-to-day decisions are delegated in every template.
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
    fn init_keeps_what_is_there_unless_told_and_refuses_bad_owners() {
        let d = tempfile::tempdir().unwrap();
        install(d.path(), "fsa", "P", "+09:00", false, 1).unwrap();
        assert!(install(d.path(), "fsa", "P", "+09:00", false, 2).unwrap_err().contains("--replace"));
        let v = install(d.path(), "nist", "P", "-05:00", true, 3).unwrap();
        assert_eq!(v["kept_aside"].as_array().unwrap().len(), 1, "{v}");
        assert!(d.path().join("autonomy.toml.3.bak").is_file());
        assert!(render("autonomous", "a\"b", "+09:00").is_err());
        assert!(render("autonomous", "P", "9").is_err());
        assert!(render("lenient", "P", "+09:00").is_err());
        assert!(render("autonomous", "P", "Asia/Tokyo").unwrap()[0].1.contains("tz = \"Asia/Tokyo\""));
        assert!(render("autonomous", "P", "Tokyo\"\n[x]").is_err() && render("autonomous", "P", "09:00").is_err());
    }
}
