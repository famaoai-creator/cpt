//! One action, several engines (Kyberion's generate_image / generate_video with seam
//! selection): the engine named, the first usable one, one after another until one
//! works, or all of them. Which engines may see the prompt is the data's label's say.
use cpt::perceive::{self, Pick, Strategy, Verb};
use cpt::*;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
#[path = "support/tree.rs"]
mod tree;

struct M {
    _tmp: tempfile::TempDir,
    config: PathBuf,
    state: PathBuf,
    root: PathBuf,
}

fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    platform::make_executable(path).unwrap();
}

/// Engines (in name order): img-a writes "A", img-b copies the prompt, img-bad fails,
/// img-cloud is not in company-b's allow.
fn machine() -> M {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let m = M { config: base.join("config"), state: base.join("state"), root: base.join("tree"), _tmp: tmp };
    let bin = base.join("bin");
    script(&bin.join("img-a"), "printf A > \"$2\"");
    script(&bin.join("img-b"), "cat \"$1\" > \"$2\"");
    script(&bin.join("img-bad"), "echo no quota >&2; exit 3");
    let engine = |name: &str, prog: &str| {
        format!("[{name}]\nkind = \"engine\"\nverb = \"image\"\nexts = [\"txt\"]\ncommand = [\"{}\", \"{{in}}\", \"{{out}}\"]\n", bin.join(prog).display())
    };
    fs::create_dir_all(&m.config).unwrap();
    fs::write(
        m.config.join("connections.toml"),
        [engine("img-a", "img-a"), engine("img-b", "img-b"), engine("img-bad", "img-bad"), engine("img-cloud", "img-a")].concat(),
    )
    .unwrap();
    fs::create_dir_all(m.root.join("b/work")).unwrap();
    fs::create_dir_all(m.root.join("a")).unwrap();
    fs::write(m.root.join(ROOT_FILE), "").unwrap();
    fs::write(m.root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"img-a\", \"img-b\", \"img-bad\"]\n").unwrap();
    fs::write(m.root.join("a/.label.toml"), "compartment = \"company-a\"\n").unwrap();
    fs::write(m.root.join("b/work/prompt.txt"), "a quiet harbour at dawn").unwrap();
    m
}

impl M {
    fn act(&self, pick: Pick, out: &str) -> Result<perceive::Acted, String> {
        let b = CompartmentId::new("company-b").unwrap();
        let who = hook::Who { claude_session: None, run: Some("r1"), session: Some(&b) };
        let env = perceive::Env { config_dir: Some(&self.config), state_dir: &self.state };
        perceive::act(Verb::Image, &self.root.join("b/work/prompt.txt"), Some(&self.root.join(out)), &self.root.join("b"), &who, &env, &pick)
            .map_err(String::from)
    }
    fn engine_rows(&self) -> Vec<Value> {
        audit::read(&self.root, None, None).unwrap().into_iter().filter(|l| l["event"] == "engine").collect()
    }
}

fn pick(engines: &[&str], strategy: Strategy) -> Pick {
    Pick { engines: engines.iter().map(|s| (*s).into()).collect(), strategy }
}

#[test]
fn the_first_usable_engine_or_the_one_named() {
    let m = machine();
    let a = m.act(Pick::default(), "b/work/x.png").unwrap();
    assert_eq!((a.results.len(), a.results[0].engine.as_str()), (1, "img-a"));
    assert_eq!(fs::read_to_string(m.root.join("b/work/x.png")).unwrap(), "A");
    // img-cloud is not in B's allow: left out, and said why.
    assert!(a.excluded.iter().any(|f| f.engine == "img-cloud" && f.why.contains("allow")));
    let a = m.act(pick(&["img-b"], Strategy::First), "b/work/y.png").unwrap();
    assert_eq!(a.results[0].engine, "img-b");
    assert_eq!(fs::read_to_string(m.root.join("b/work/y.png")).unwrap(), "a quiet harbour at dawn");
    // Named, failing: the failure is the answer.
    let e = m.act(pick(&["img-bad"], Strategy::First), "b/work/z.png").unwrap_err();
    assert!(e.contains("no quota"), "{e}");
    // Named, not allowed or not there: said, with those that can.
    assert!(m.act(pick(&["img-cloud"], Strategy::First), "b/work/z.png").unwrap_err().contains("allow list"));
    assert!(m.act(pick(&["dalle"], Strategy::First), "b/work/z.png").unwrap_err().contains("img-a, img-b"));
}

#[test]
fn a_chain_goes_on_to_the_next_when_one_fails() {
    let m = machine();
    let a = m.act(pick(&["img-bad", "img-b", "img-a"], Strategy::Chain), "b/work/x.png").unwrap();
    assert_eq!(a.results.len(), 1);
    assert_eq!(a.results[0].engine, "img-b", "it stops at the first that works");
    assert_eq!(a.failed[0].engine, "img-bad");
    let e = m.act(pick(&["img-bad"], Strategy::Chain), "b/work/x.png").unwrap_err();
    assert!(e.contains("every engine failed"), "{e}");
}

#[test]
fn all_keeps_every_result_beside_the_name_asked() {
    let m = machine();
    let a = m.act(pick(&[], Strategy::All), "b/work/cover.png").unwrap();
    let got: Vec<&str> = a.results.iter().map(|p| p.engine.as_str()).collect();
    assert_eq!(got, vec!["img-a", "img-b"]);
    assert_eq!(fs::read_to_string(m.root.join("b/work/cover.img-a.png")).unwrap(), "A");
    assert!(m.root.join("b/work/cover.img-b.png").is_file());
    assert!(!m.root.join("b/work/cover.img-bad.png").exists());
    assert_eq!(a.failed.len(), 1);
    // Every engine that saw the prompt is in the log, with the file it wrote; never the prompt.
    let rows = m.engine_rows();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r["builtin"] == false && r["out"].is_string()));
    assert!(!serde_json::to_string(&audit::read(&m.root, None, None).unwrap()).unwrap().contains("quiet harbour"));
}

#[test]
fn nothing_runs_when_a_file_may_not_be_written() {
    let m = machine();
    // Into compartment A's folder: refused before any engine sees the prompt.
    assert!(m.act(Pick::default(), "a/x.png").is_err());
    assert!(m.act(pick(&[], Strategy::All), "a/x.png").is_err());
    assert!(m.engine_rows().is_empty());
    // A verb no engine does: what the operator adds.
    let b = CompartmentId::new("company-b").unwrap();
    let who = hook::Who { claude_session: None, run: None, session: Some(&b) };
    let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
    let e = perceive::act(Verb::Video, &m.root.join("b/work/prompt.txt"), Some(&m.root.join("b/work/v.mp4")), &m.root.join("b"), &who, &env, &Pick::default())
        .unwrap_err();
    assert!(e.message.contains("connections.toml") && e.message.contains("verb = \"video\""), "{e}");
    assert_eq!("generate_movie".parse::<Verb>().unwrap(), Verb::Video);
    assert!(Pick::parse(Some("a, b"), Some("fallback")).is_ok_and(|p| p.engines == ["a", "b"] && p.strategy == Strategy::Chain));
    assert!(Pick::parse(None, Some("best")).is_err());
}

#[test]
fn the_command_and_a_session_ask_the_same_way() {
    let m = machine();
    let o = tree::cpt()
        .args(["generate", "image", "work/prompt.txt", "-o", "work/c.png", "--engine", "img-bad,img-a", "--try", "chain"])
        .current_dir(m.root.join("b"))
        .env("CPT_STATE_DIR", &m.state)
        .env("CPT_CONFIG_DIR", &m.config)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let body = if v.get("results").is_some() { v.clone() } else { v["data"].clone() };
    assert_eq!(body["results"][0]["engine"], "img-a", "{v}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("img-bad failed"));
    // The MCP tool of a session.
    let s = mcp::Server {
        session: Some(CompartmentId::new("company-b").unwrap()),
        run: Some("r2".into()),
        cwd: m.root.join("b"),
        config_dir: Some(m.config.clone()),
        state_dir: m.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let (_, text) = tree::mcp_call(&s, "generate", serde_json::json!({ "kind": "image", "path": "work/prompt.txt", "out": "work/d.png", "try": "all" }));
    assert!(text.contains("[engine: img-a") && text.contains("[engine: img-b") && text.contains("img-bad failed"), "{text}");
    assert!(m.root.join("b/work/d.img-b.png").is_file());
}

#[test]
fn a_registered_generation_command_may_not_use_the_internal_namespace() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    fs::create_dir(&config).unwrap();
    let manifest = dir.path().join("internal-image.json");
    let program = std::env::current_exe().unwrap().to_string_lossy().into_owned();
    let definition = serde_json::json!({
        "schema": "cpt.generation-extension/1", "id": "internal-image", "backend": "model-tool", "capability": "image",
        "network": false, "transport": {
            "kind":"command",
            "argv":[program, "{in}", "{out}", "internal:text"],
            "sha256":"0".repeat(64),
        }
    });
    fs::write(&manifest, definition.to_string()).unwrap();
    let error = generation_registry::check(&config, &manifest).unwrap_err();
    assert!(error.contains("reserved internal: namespace"), "{error}");
}

#[test]
fn a_registered_native_engine_runs_the_verified_copy_inside_the_job_box() {
    let m = machine();
    let bin = m.config.join("native-image");
    script(&bin, r#"printf '%s' "$0" > "$2""#);
    let manifest = m.config.join("register.json");
    let definition = serde_json::json!({
        "schema": "cpt.generation-extension/1", "id": "native-image", "backend": "model-tool", "capability": "image",
        "network": false, "transport": {
            "kind":"command",
            "argv":[bin, "{in}", "{out}"],
            "sha256":audit::sha256_hex(&fs::read(&bin).unwrap()),
        }
    });
    let bytes = definition.to_string();
    fs::write(&manifest, &bytes).unwrap();
    generation_registry::register(Some(&m.root), &m.config, &m.state, &manifest, &audit::sha256_hex(bytes.as_bytes())).unwrap();
    fs::write(m.root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"native-image\"]\n").unwrap();
    let run = || m.act(pick(&["native-image"], Strategy::First), "b/work/native.png");
    assert!(run().unwrap_err().contains("pending approval"));
    ext::accept(Some(&m.root), &m.config, &m.state, "person:test").unwrap();
    run().unwrap();
    let executed = PathBuf::from(fs::read_to_string(m.root.join("b/work/native.png")).unwrap());
    assert_ne!(executed, bin);
    assert_eq!(executed.file_name(), bin.file_name());
    assert!(!executed.exists(), "the verified file is released when the job returns");
    script(&bin, "exit 0");
    assert!(run().unwrap_err().contains("SHA-256"));
}
