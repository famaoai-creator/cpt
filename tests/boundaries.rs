//! The programs built on cpt (`projects/*`) reach cpt only as a program: through its CLI and
//! versioned JSON (crates/cpt-client), never its internals or its files. Kept so, they can
//! move to a repository of their own at any time.
use std::fs;
use std::path::{Path, PathBuf};

fn projects() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("projects")
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.file_name().is_some_and(|n| n == "target") {
            continue;
        }
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn projects_depend_on_the_client_not_on_cpt() {
    let mut seen = 0;
    for e in fs::read_dir(projects()).unwrap().flatten() {
        let manifest = e.path().join("Cargo.toml");
        let Ok(text) = fs::read_to_string(&manifest) else { continue };
        seen += 1;
        let t: toml::Table = toml::from_str(&text).unwrap();
        for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
            for name in t.get(section).and_then(|d| d.as_table()).map(|d| d.keys().cloned().collect::<Vec<_>>()).unwrap_or_default() {
                assert!(name != "cpt" && name != "cpt-adapter", "{}: [{section}] {name}: use crates/cpt-client and cpt's CLI", manifest.display());
                if let Some(path) = t[section][&name].get("path").and_then(|p| p.as_str()) {
                    assert!(path.ends_with("crates/cpt-client"), "{}: {name} by path {path}: only crates/cpt-client", manifest.display());
                }
            }
        }
    }
    assert!(seen > 0, "no projects found");
}

#[test]
fn projects_reach_cpt_only_through_its_commands() {
    let mut files = Vec::new();
    sources(&projects(), &mut files);
    assert!(!files.is_empty());
    // cpt's internals, and the files only cpt reads and writes (state, config, audit, index,
    // queue, stores). The marker files' names live in cpt_client::layout, not here.
    let banned = [
        "cpt::", "cpt_adapter", ".cpt/", "audit.jsonl", "index.db", "queue.json", "tree-stores", "CPT_STATE_DIR", "CPT_CONFIG_DIR",
        ".local/state/cpt", ".config/cpt", ".cpt-root.toml", ".label.toml",
    ];
    let mut found = Vec::new();
    for f in &files {
        let text = fs::read_to_string(f).unwrap();
        for (i, line) in text.lines().enumerate() {
            for b in banned {
                if line.contains(b) {
                    found.push(format!("{}:{}: {b}", f.strip_prefix(projects()).unwrap().display(), i + 1));
                }
            }
        }
    }
    assert!(found.is_empty(), "projects reach into cpt: go through what the core provides (its commands, cpt_client, MCP tools, adapter/WASM/seam ABIs, schemas):\n{}", found.join("\n"));
}
