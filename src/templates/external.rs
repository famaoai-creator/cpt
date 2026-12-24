//! Operator-supplied templates are inert until explicitly selected by name.
use super::{Catalog, Template, BUNDLED};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    title: String,
    description: String,
    packs: Vec<String>,
}

fn directory(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Ok(_) => Err(format!("{}: expected a directory, not a link or file", path.display())),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn root(config: &Path) -> Result<Option<PathBuf>, String> {
    let parent = config.join("templates");
    let dir = parent.join("autonomy");
    if !directory(&parent)? || !directory(&dir)? {
        return Ok(None);
    }
    config.canonicalize().map(|base| Some(base.join("templates/autonomy"))).map_err(|e| format!("{}: {e}", config.display()))
}

fn read(path: &Path, limit: u64) -> Result<String, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    if !fs::symlink_metadata(path).map_err(fail)?.is_file() {
        return Err(format!("{}: expected a regular file", path.display()));
    }
    let f = crate::platform::open_in_place(path).map_err(fail)?;
    if !f.metadata().map_err(fail)?.is_file() {
        return Err(format!("{}: expected a regular file", path.display()));
    }
    let mut text = String::new();
    f.take(limit + 1).read_to_string(&mut text).map_err(fail)?;
    if text.len() as u64 > limit {
        return Err(format!("{} exceeds {limit} bytes", path.display()));
    }
    Ok(text)
}

// TOML diagnostics may contain literal values from operator files.
fn parse<T: serde::de::DeserializeOwned>(text: &str, file: &str) -> Result<T, String> {
    toml::from_str(text).map_err(|e| {
        let at = e.span().map_or(0, |span| span.start);
        let line = 1 + text.bytes().take(at).filter(|&b| b == b'\n').count();
        format!("{file} line {line}: check TOML syntax, field names and types")
    })
}

fn pack(dir: &Path, file: &str) -> Result<String, String> {
    use crate::autonomy::{Pack, DELEGABLE, NEVER};
    let text = read(&dir.join(file), 128 * 1024)?;
    let pack: Pack = parse(&text, file)?;
    pack.validate().map_err(|e| format!("{file}: {e}"))?;
    for (i, entry) in pack.forbid.iter().enumerate() {
        let (decision, what) = entry.split_once(':').map_or((entry.as_str(), None), |(d, w)| (d, Some(w)));
        if !(DELEGABLE.contains(&decision) || NEVER.contains(&decision)) || what.is_some_and(|w| w.trim().is_empty() || w.chars().any(crate::name::control)) {
            return Err(format!("{file}: forbid entry #{} needs a known decision or decision:operation (see cpt autonomy show)", i + 1));
        }
    }
    if pack.keys_min.keys().any(|d| !DELEGABLE.contains(&d.as_str())) {
        return Err(format!("{file}: keys_min needs delegable decision names (see cpt autonomy show)"));
    }
    Ok(text)
}

fn metadata(dir: &Path, name: &str) -> Result<Template, String> {
    if BUNDLED.iter().any(|(n, _, _)| *n == name) {
        return Err(format!("{name} is a bundled template; choose a different directory name"));
    }
    if !directory(dir)? {
        return Err(format!("no template {name:?}: run cpt autonomy templates"));
    }
    let path = dir.join("template.toml");
    let m: Manifest = parse(&read(&path, 16 * 1024)?, "template.toml")?;
    if !crate::name::line_ok(&m.title, 160) || !crate::name::line_ok(&m.description, 1024) || !(1..=8).contains(&m.packs.len()) {
        return Err(format!("{}: provide a single-line title (1-160), description (1-1024) and 1-8 packs", path.display()));
    }
    for (i, n) in m.packs.iter().enumerate() {
        if !crate::name::ok(n) {
            return Err(format!("template.toml: packs entry #{}: use {}", i + 1, crate::name::RULE));
        }
        if matches!(n.as_str(), "template" | "autonomy") || m.packs[..i].contains(n) || BUNDLED.iter().any(|(_, _, packs)| packs.iter().any(|(p, _)| p == n)) {
            return Err(format!("{}: reserved or duplicate pack {n}", path.display()));
        }
    }
    let mut expected = m.packs.iter().map(|n| format!("{n}.toml")).collect::<std::collections::BTreeSet<_>>();
    expected.insert("template.toml".into());
    for entry in fs::read_dir(dir).map_err(cpt_client::files::failed("read", dir))? {
        let entry = entry.map_err(cpt_client::files::failed("read", dir))?;
        if !entry.file_type().map_err(cpt_client::files::failed("read", entry.path()))?.is_file()
            || !expected.remove(entry.file_name().to_string_lossy().as_ref())
        {
            return Err(format!("{name}: keep only template.toml and the listed TOML packs in the template folder; links are not allowed"));
        }
    }
    if let Some(missing) = expected.first() {
        return Err(format!("{name}: missing {missing}"));
    }
    Ok(Template { name: name.into(), title: m.title, description: m.description, packs: m.packs })
}

pub(super) fn list(config: &Path, catalog: &mut Catalog) -> Result<(), String> {
    let Some(root) = root(config)? else { return Ok(()) };
    let mut names = Vec::new();
    for (i, entry) in fs::read_dir(&root).map_err(cpt_client::files::failed("read", &root))?.enumerate() {
        if i >= 128 {
            return Err(format!("{}: at most 128 entries", root.display()));
        }
        let entry = entry.map_err(cpt_client::files::failed("read", &root))?;
        if !entry.file_type().map_err(cpt_client::files::failed("read", entry.path()))?.is_file() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    for name in names {
        let dir = root.join(&name);
        let result = crate::name::check("template", &name).and_then(|_| {
            let item = metadata(&dir, &name)?;
            for n in &item.packs {
                pack(&dir, &format!("{n}.toml"))?;
            }
            Ok(item)
        });
        match result {
            Ok(item) => catalog.items.push(item),
            Err(error) => {
                catalog.invalid.insert(name, error);
            }
        }
    }
    Ok(())
}

pub(super) fn files(config: &Path, name: &str, owner: &str, tz: &str) -> Result<Vec<(String, String)>, String> {
    crate::name::check("template", name)?;
    let dir = root(config)?.ok_or_else(|| format!("no template {name:?}: run cpt autonomy templates"))?.join(name);
    let m = metadata(&dir, name)?;
    let names: Vec<_> = m.packs.iter().map(String::as_str).collect();
    let mut files = vec![(crate::autonomy::POLICY_FILE.into(), cpt_services::templates::policy(name, owner, tz, &names))];
    for n in names {
        let file = format!("{n}.toml");
        files.push((format!("controls/{file}"), pack(&dir, &file).map_err(|e| format!("template {name}: {e}"))?));
    }
    Ok(files)
}
