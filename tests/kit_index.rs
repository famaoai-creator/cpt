//! Kit indexes (`cpt.kit-index/1`): an operator-declared worker carries kit artifacts
//! between cpt and an index (a folder, a git repository). The index is named, never
//! trusted: what is fetched is verified against its manifest and hash, and a tree that
//! fails any of it is removed, not kept.
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
#[path = "support/tree.rs"]
mod tree;

/// A kit artifact at `dir`: the kit's files, then their manifest.json (cpt.kit-bundle/1).
/// Returns the artifact's hash (the manifest's sha256).
fn artifact(dir: &Path, name: &str, version: u32, files: &[(&str, &str)]) -> String {
    fs::create_dir_all(dir).unwrap();
    let mut entries = Vec::new();
    for (rel, text) in files {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        entries.push(json!({ "path": rel, "size": text.len(), "sha256": sha256(text.as_bytes()) }));
    }
    let kit = format!("schema = \"cpt.kit/1\"\nname = \"{name}\"\nversion = {version}\n");
    fs::write(dir.join("kit.toml"), &kit).unwrap();
    entries.push(json!({ "path": "kit.toml", "size": kit.len(), "sha256": sha256(kit.as_bytes()) }));
    entries.sort_by_key(|e| e["path"].as_str().unwrap().to_owned());
    let manifest = json!({ "schema": "cpt.kit-bundle/1", "name": name, "version": version, "description": format!("the {name} kit"), "files": entries });
    let text = serde_json::to_string_pretty(&manifest).unwrap();
    fs::write(dir.join("manifest.json"), &text).unwrap();
    sha256(text.as_bytes())
}

fn sha256(bytes: &[u8]) -> String {
    cpt::audit::sha256_hex(bytes)
}

/// The tree's audit lines.
fn audit_log(t: &tree::Tree) -> Vec<Value> {
    fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// The folder index at `dir` holding the artifacts `(name, version, files)`.
type KitFiles<'a> = &'a [(&'a str, &'a str)];

fn folder_index(dir: &Path, kits: &[(&str, u32, KitFiles)]) -> Vec<String> {
    let mut hashes = Vec::new();
    for (name, version, files) in kits {
        hashes.push(artifact(&dir.join("kits").join(name).join(version.to_string()), name, *version, files));
    }
    hashes
}

/// `<config>/kit-indexes.toml` declaring the folder worker as `[index.<name>]`.
fn declare(t: &tree::Tree, name: &str, index_dir: &Path) {
    declare_exe(t, name, &tree::package_exe("cpt-kit-index-folder"), &format!("env = {{ CPT_INDEX_DIR = {:?} }}", index_dir.display().to_string()));
}

fn declare_exe(t: &tree::Tree, name: &str, exe: &Path, env: &str) {
    let sha = sha256(&fs::read(exe).unwrap());
    tree::write(&t.config, cpt::kit::index::CONFIG_FILE, &format!("[index.{name}]\ncommand = [{:?}]\nsha256 = \"{sha}\"\n{env}\n", exe.display().to_string()));
}

fn kit(t: &tree::Tree, args: &[&str]) -> (bool, Value, String) {
    let o = t.cpt("").args(args).output().unwrap();
    let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
    (o.status.success(), serde_json::from_str(&stdout).unwrap_or(json!({"raw": stdout})), String::from_utf8_lossy(&o.stderr).into_owned())
}

const FILES: &[(&str, &str)] = &[
    ("processes/work.toml", "schema = \"cpt.process/1\"\nname = \"w\"\nversion = 1\nstart = \"s\"\nfinal = [\"s\"]\n\n[state.s]\nwork = \"x\"\n"),
    ("bin/tool", "#!/bin/sh\ntrue\n"),
];

#[test]
fn search_carries_the_indexs_claims_and_filters_by_query() {
    let t = tree::Tree::new();
    let index = t.base.join("index");
    folder_index(&index, &[("meeting-minutes", 3, FILES), ("software-factory", 13, FILES)]);
    declare(&t, "company", &index);

    let (ok, v, err) = kit(&t, &["kit", "search", "company", "meeting"]);
    assert!(ok, "{} {:?}", err, v);
    let candidates = v["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 1, "{v}");
    assert_eq!(candidates[0]["name"], "meeting-minutes");
    assert_eq!(candidates[0]["version"], 3);
    assert_eq!(candidates[0]["sha256"].as_str().unwrap().len(), 64);

    let (ok, v, _) = kit(&t, &["kit", "search", "company", ""]);
    assert!(ok);
    assert_eq!(v["candidates"].as_array().unwrap().len(), 2);
}

#[test]
fn fetch_verifies_and_keeps_the_artifact_under_its_hash() {
    let t = tree::Tree::new();
    let index = t.base.join("index");
    let hashes = folder_index(&index, &[("meeting-minutes", 3, FILES)]);
    declare(&t, "company", &index);

    let (ok, v, err) = kit(&t, &["kit", "fetch", "company", "meeting-minutes@3"]);
    assert!(ok, "{}", err);
    assert_eq!(v["schema"], "cpt.kit-fetch/1");
    assert_eq!(v["sha256"], json!(hashes[0]));
    let kept = PathBuf::from(v["path"].as_str().unwrap());
    assert_eq!(kept, t.state.join("kit-fetches").join(&hashes[0]));
    assert!(kept.join("kit.toml").is_file());
    assert!(kept.join("processes/work.toml").is_file());
    assert!(kept.join("bin/tool").is_file());
    assert!(kept.join("manifest.json").is_file());

    // The fetch is in the audit log with the index, version, hash and who.
    let log = audit_log(&t);
    let fetch: Vec<&Value> = log.iter().filter(|l| l["event"] == "fetch").collect();
    assert_eq!(fetch.len(), 1, "{log:?}");
    assert_eq!(fetch[0]["index"], "company");
    assert_eq!(fetch[0]["version"], 3);

    // Again: the same artifact is reused, not written twice.
    let (ok, v2, err) = kit(&t, &["kit", "fetch", "company", "meeting-minutes@3"]);
    assert!(ok, "{}", err);
    assert_eq!(v2["path"], v["path"]);
    // No stray temporary folders are left.
    let stray: Vec<_> = fs::read_dir(t.state.join("kit-fetches")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with('.')).collect();
    assert!(stray.is_empty(), "{stray:?}");
}

#[test]
fn fetch_with_the_persons_hash_and_without_a_match_is_refused() {
    let t = tree::Tree::new();
    let index = t.base.join("index");
    let hashes = folder_index(&index, &[("meeting-minutes", 3, FILES)]);
    declare(&t, "company", &index);

    let wrong = "0".repeat(64);
    let (ok, _, err) = kit(&t, &["kit", "fetch", "company", "meeting-minutes@3", "--hash", &wrong]);
    assert!(!ok, "a wrong expectation must fail");
    assert!(err.contains("not the"), "{err}");
    assert!(!t.state.join("kit-fetches").join(&wrong).exists());
    let entries: Vec<_> = fs::read_dir(t.state.join("kit-fetches")).map(|rd| rd.flatten().collect()).unwrap_or_default();
    assert!(entries.is_empty(), "nothing is kept: {entries:?}");

    let (ok, v, err) = kit(&t, &["kit", "fetch", "company", "meeting-minutes@3", "--hash", &hashes[0]]);
    assert!(ok, "{}", err);
    assert_eq!(v["sha256"], json!(hashes[0]));
}

/// After a fetch fails for anything in the tree, nothing of it is left behind.
fn nothing_kept(t: &tree::Tree) {
    let dir = t.state.join("kit-fetches");
    let entries: Vec<_> = fs::read_dir(&dir).map(|rd| rd.flatten().collect()).unwrap_or_default();
    assert!(entries.is_empty(), "kept: {entries:?}");
}

#[test]
fn a_file_not_as_the_manifest_says_it_is_is_refused() {
    let t = tree::Tree::new();
    let index = t.base.join("index");
    folder_index(&index, &[("meeting-minutes", 3, FILES)]);
    declare(&t, "company", &index);
    // Corrupt the file after the manifest was written (same length, other bytes).
    fs::write(index.join("kits/meeting-minutes/3/bin/tool"), "#!/bin/sh\nEVIL\n").unwrap();

    let (ok, _, err) = kit(&t, &["kit", "fetch", "company", "meeting-minutes@3"]);
    assert!(!ok, "a tampered file must fail");
    assert!(err.contains("changed since it was packed"), "{err}");
    nothing_kept(&t);
}

#[test]
fn a_file_the_manifest_does_not_name_is_refused() {
    let t = tree::Tree::new();
    let index = t.base.join("index");
    folder_index(&index, &[("meeting-minutes", 3, FILES)]);
    declare(&t, "company", &index);
    fs::write(index.join("kits/meeting-minutes/3/extra.txt"), "not in the manifest").unwrap();

    let (ok, _, err) = kit(&t, &["kit", "fetch", "company", "meeting-minutes@3"]);
    assert!(!ok);
    assert!(err.contains("not in the manifest"), "{err}");
    nothing_kept(&t);
}

#[test]
fn a_link_in_the_artifact_is_refused() {
    let t = tree::Tree::new();
    let index = t.base.join("index");
    folder_index(&index, &[("meeting-minutes", 3, FILES)]);
    declare(&t, "company", &index);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("kit.toml", index.join("kits/meeting-minutes/3/link.toml")).unwrap();
        // The folder worker refuses links itself: a link does not travel.
        let (ok, _, err) = kit(&t, &["kit", "fetch", "company", "meeting-minutes@3"]);
        assert!(!ok);
        assert!(!err.is_empty());
        nothing_kept(&t);
    }
}

#[test]
fn a_kit_that_is_not_what_was_asked_is_refused() {
    let t = tree::Tree::new();
    let index = t.base.join("index");
    folder_index(&index, &[("meeting-minutes", 3, FILES)]);
    declare(&t, "company", &index);
    // The artifact sits at meeting-minutes/3 but its kit.toml claims another name.
    let dir = index.join("kits/meeting-minutes/3");
    fs::write(dir.join("kit.toml"), "schema = \"cpt.kit/1\"\nname = \"other-kit\"\nversion = 3\n").unwrap();
    // (the manifest no longer matches kit.toml either: refused one way or the other)
    let (ok, _, err) = kit(&t, &["kit", "fetch", "company", "meeting-minutes@3"]);
    assert!(!ok);
    assert!(!err.is_empty());
    nothing_kept(&t);
}

#[test]
fn a_worker_whose_pin_does_not_hold_does_not_run() {
    let t = tree::Tree::new();
    let index = t.base.join("index");
    folder_index(&index, &[("meeting-minutes", 3, FILES)]);
    declare(&t, "company", &index);
    // Break the pin: declare the right command with another program's hash.
    let sha = "1".repeat(64);
    let exe = tree::package_exe("cpt-kit-index-folder");
    tree::write(
        &t.config,
        cpt::kit::index::CONFIG_FILE,
        &format!(
            "[index.company]\ncommand = [{:?}]\nsha256 = \"{sha}\"\nenv = {{ CPT_INDEX_DIR = {:?} }}\n",
            exe.display().to_string(),
            index.display().to_string()
        ),
    );
    let (ok, _, err) = kit(&t, &["kit", "search", "company", "meeting"]);
    assert!(!ok);
    assert!(!err.is_empty());
}

#[test]
fn the_declaration_is_checked_when_read() {
    let t = tree::Tree::new();
    // A relative command path.
    tree::write(
        &t.config,
        cpt::kit::index::CONFIG_FILE,
        "[index.bad]\ncommand = [\"relative/program\"]\nsha256 = \"0000000000000000000000000000000000000000000000000000000000000000\"\n",
    );
    let (_, _, err) = kit(&t, &["kit", "search", "bad", "x"]);
    assert!(err.contains("absolute"), "{err}");

    // An environment name that loads code.
    let exe = tree::package_exe("cpt-kit-index-folder");
    let sha = sha256(&fs::read(&exe).unwrap());
    tree::write(
        &t.config,
        cpt::kit::index::CONFIG_FILE,
        &format!("[index.bad]\ncommand = [{:?}]\nsha256 = \"{sha}\"\nenv = {{ PATH = \"/evil\" }}\n", exe.display().to_string()),
    );
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let (_, _, err) = kit(&t, &["kit", "search", "bad", "x"]);
    assert!(err.contains("PATH"), "{err}");
}

#[test]
fn a_query_has_no_control_characters() {
    let t = tree::Tree::new();
    declare(&t, "company", &t.base.join("index"));
    let (_, _, err) = kit(&t, &["kit", "search", "company", "bad\x07query"]);
    assert!(err.contains("control"), "{err}");
}

#[test]
fn the_spec_is_name_at_version() {
    let s = cpt::kit::index::Spec::parse("meeting-minutes@3", None).unwrap();
    assert_eq!((s.name.as_str(), s.version, s.expect.as_deref()), ("meeting-minutes", 3, None));
    assert!(cpt::kit::index::Spec::parse("meeting-minutes", None).is_err());
    assert!(cpt::kit::index::Spec::parse("meeting-minutes@x", None).is_err());
    assert!(cpt::kit::index::Spec::parse("meeting-minutes@0", None).is_err());
    assert!(cpt::kit::index::Spec::parse("Meeting@3", None).is_err());
    assert!(cpt::kit::index::Spec::parse("meeting-minutes@3", Some("not-hex")).is_err());
}

#[test]
fn the_index_is_an_extension_of_class_carry() {
    let t = tree::Tree::new();
    let index = t.base.join("index");
    folder_index(&index, &[("meeting-minutes", 3, FILES)]);
    declare(&t, "company", &index);
    let (ok, v, err) = kit(&t, &["ext", "list"]);
    assert!(ok, "{}", err);
    let xs = v["items"].as_array().cloned().unwrap_or_default();
    let mine: Vec<&Value> = xs.iter().filter(|x| x["kind"] == "kit-index").collect();
    assert_eq!(mine.len(), 1, "{v}");
    assert_eq!(mine[0]["id"], "company");
    assert_eq!(mine[0]["class"], "carry");
    assert_eq!(mine[0]["pinned"], true);
}

#[test]
fn the_folder_worker_publishes_an_artifact() {
    let t = tree::Tree::new();
    let index = t.base.join("index");
    fs::create_dir_all(index.join("kits")).unwrap();
    let source = t.base.join("source");
    let hash = artifact(&source, "meeting-minutes", 3, FILES);

    // Drive the worker the way cpt does: the request file as its last argument.
    let req = t.base.join("req.json");
    fs::write(
        &req,
        json!({ "schema": "cpt.kit-index/1", "op": "publish", "index": "company", "name": "meeting-minutes", "version": 3,
                "folder": source, "manifest_sha256": hash })
        .to_string(),
    )
    .unwrap();
    let o = Command::new(tree::package_exe("cpt-kit-index-folder")).arg(&req).env("CPT_INDEX_DIR", &index).output().unwrap();
    let a: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(a["ok"], true, "{a}");
    assert!(index.join("kits/meeting-minutes/3/manifest.json").is_file());

    // Again the same artifact: fine. A different one of the same name and version: refused.
    let o = Command::new(tree::package_exe("cpt-kit-index-folder")).arg(&req).env("CPT_INDEX_DIR", &index).output().unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&o.stdout).unwrap()["ok"], true);
    let changed: &[(&str, &str)] = &[
        ("processes/work.toml", "schema = \"cpt.process/1\"\nname = \"w\"\nversion = 2\nstart = \"s\"\nfinal = [\"s\"]\n\n[state.s]\nwork = \"x\"\n"),
        ("bin/tool", "#!/bin/sh\nfalse\n"),
    ];
    let hash2 = artifact(&source, "meeting-minutes", 3, changed);
    fs::write(
        &req,
        json!({ "schema": "cpt.kit-index/1", "op": "publish", "index": "company", "name": "meeting-minutes", "version": 3,
                            "folder": source, "manifest_sha256": hash2 })
        .to_string(),
    )
    .unwrap();
    let o = Command::new(tree::package_exe("cpt-kit-index-folder")).arg(&req).env("CPT_INDEX_DIR", &index).output().unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&o.stdout).unwrap()["ok"], false);
}

#[test]
fn the_git_worker_searches_and_fetches() {
    if Command::new("git").arg("--version").output().is_err() {
        return;
    }
    let t = tree::Tree::new();
    // An index repository holding one artifact.
    let repo = t.base.join("index.git");
    fs::create_dir_all(&repo).unwrap();
    artifact(&repo.join("kits/meeting-minutes/3"), "meeting-minutes", 3, FILES);
    let git = |args: &[&str]| {
        let o = Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-A"]);
    git(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "kits"]);
    declare_exe(
        &t,
        "upstream",
        &tree::package_exe("cpt-kit-index-git"),
        &format!("env = {{ CPT_INDEX_REMOTE = {:?}, CPT_INDEX_CACHE = {:?} }}", repo.display().to_string(), t.base.join("cache").display().to_string()),
    );

    let (ok, v, err) = kit(&t, &["kit", "search", "upstream", "meeting"]);
    assert!(ok, "{}", err);
    assert_eq!(v["candidates"].as_array().unwrap().len(), 1, "{v}");

    let (ok, v, err) = kit(&t, &["kit", "fetch", "upstream", "meeting-minutes@3"]);
    assert!(ok, "{}", err);
    let kept = PathBuf::from(v["path"].as_str().unwrap());
    assert!(kept.join("processes/work.toml").is_file());
    assert_eq!(fs::read_to_string(kept.join("bin/tool")).unwrap(), "#!/bin/sh\ntrue\n");
}

/// A link in what a folder worker is asked to carry fails the copy, and names the link: a
/// backup or a kit that left something out is not reported as carried. Both workers copy
/// with the one function (cpt_client::files::copy_tree).
#[cfg(unix)]
#[test]
fn the_folder_workers_refuse_to_carry_a_link() {
    let t = tree::Tree::new();
    let from = t.base.join("generation");
    fs::create_dir_all(from.join("own")).unwrap();
    fs::write(from.join("manifest.json"), "{}").unwrap();
    fs::write(from.join("own/a.txt"), "a").unwrap();
    let put = |name: &str| {
        let req = t.base.join("put.json");
        let request = json!({ "schema": "cpt.bundle-put/1", "op": "put", "place": "p", "compartment": "c", "generation": name,
                              "folder": from, "manifest_sha256": "0".repeat(64), "parts": [] });
        fs::write(&req, request.to_string()).unwrap();
        let o = Command::new(tree::package_exe("cpt-bundle-put-folder")).arg(&req).env("CPT_PUT_DIR", t.base.join("dest")).output().unwrap();
        serde_json::from_slice::<Value>(&o.stdout).unwrap()
    };
    let a = put("gen-1");
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(fs::read(t.base.join("dest/gen-1/own/a.txt")).unwrap(), b"a");
    fs::write(t.base.join("outside.txt"), "x").unwrap();
    std::os::unix::fs::symlink(t.base.join("outside.txt"), from.join("own/link.txt")).unwrap();
    let a = put("gen-2");
    assert_eq!(a["ok"], false, "{a}");
    assert!(a["error"].as_str().unwrap().contains("link.txt") && a["error"].as_str().unwrap().contains("a link"), "{a}");
    assert!(!t.base.join("dest/gen-2").exists(), "nothing is left under the generation's name");
    assert_eq!(fs::read_dir(t.base.join("dest")).unwrap().count(), 1, "nor a half copy beside it");

    // A request larger than a request can be is refused before it is parsed.
    let req = t.base.join("big.json");
    fs::write(&req, format!("{{\"schema\":\"cpt.bundle-put/1\",\"pad\":\"{}\"}}", "x".repeat(2 << 20))).unwrap();
    for (exe, var) in [("cpt-bundle-put-folder", "CPT_PUT_DIR"), ("cpt-kit-index-folder", "CPT_INDEX_DIR")] {
        let o = Command::new(tree::package_exe(exe)).arg(&req).env(var, t.base.join("dest")).output().unwrap();
        let a: Value = serde_json::from_slice(&o.stdout).unwrap();
        assert!(a["ok"] == false && a["error"].as_str().unwrap().contains("longer than the limit"), "{exe}: {a}");
    }
}
