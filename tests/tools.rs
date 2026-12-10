//! Managed tool runtimes: Kyberion's records, read per platform, pinned, and recorded when used.
#[path = "support/tool.rs"]
mod tool_fixture;

#[cfg(unix)]
use cpt::perceive::{self, Verb};
use cpt::platform::{Facts, Os};
use cpt::runtime::Registry;
#[cfg(unix)]
use cpt::*;
use std::fs;
use std::path::{Path, PathBuf};

/// A record in Kyberion's format whose probe is `program`.
fn record(id: &str, ecosystem: &str, program: &str, args: &[&str], platforms: &[&str]) -> String {
    serde_json::json!({
        "version": "1.0.0",
        "default_tool_id": id,
        "tools": [{
            "tool_id": id, "display_name": format!("{id} tool"), "ecosystem": ecosystem, "status": "active",
            "platforms": platforms, "supported_modes": ["trial", "approved_install", "installed", "pinned"],
            "trial_backend": { "kind": "system", "command": program, "args": args },
            "install_backend": if ecosystem == "python" {
                serde_json::json!({ "kind": "uv", "command": "uv", "args": ["pip", "install", id] })
            } else {
                serde_json::json!({ "kind": "brew", "command": "brew", "args": ["install", id] })
            },
            "install_backend_platform_overrides": if ecosystem == "python" { serde_json::json!({}) } else {
                serde_json::json!({ "win32": { "kind": "winget", "command": "winget", "args": ["install", id] } })
            },
            "managed_env_subpath": format!("tool-runtimes/{id}")
        }]
    })
    .to_string()
}

struct Machine {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    config: PathBuf,
    state: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let m = Machine { config: base.join("config"), state: base.join("state"), base, _tmp: tmp };
        fs::create_dir_all(m.config.join("tool-runtimes")).unwrap();
        m
    }
    fn add(&self, id: &str, text: &str) {
        fs::write(self.config.join("tool-runtimes").join(format!("{id}.json")), text).unwrap();
    }
    fn registry(&self) -> Registry {
        Registry::load(Some(&self.config), &self.state).unwrap()
    }
}

#[test]
fn a_tool_on_the_machine_is_a_trial_and_a_pinned_one_that_changes_is_not_used() {
    let m = Machine::new();
    let prog = m.base.join("bin").join(Facts::host().exe("faketool"));
    tool_fixture::install(&prog, "faketool 1.0");
    m.add("faketool", &record("faketool", "system", prog.to_str().unwrap(), &["--version"], &["any"]));
    let reg = m.registry();
    let r = reg.get("faketool").unwrap();
    assert_eq!(reg.status(r).stage, "trial");
    assert_eq!(reg.check(r).unwrap(), "faketool 1.0");
    // A person pins it: its hash is recorded.
    let st = reg.pin(r).unwrap();
    assert_eq!((st.status.as_str(), st.sha256.is_some()), ("pinned", true));
    assert_eq!(reg.status(r).stage, "pinned");
    assert_eq!(reg.ready(&["faketool".into()]).unwrap()[0].sha256, st.sha256);
    // Someone replaces the program: it is not used until a person pins it again.
    tool_fixture::install(&prog, "faketool 2.0");
    assert_eq!(reg.status(r).stage, "changed");
    let e = reg.ready(&["faketool".into()]).unwrap_err();
    assert!(e.contains("has changed since it was pinned"), "{e}");
    assert!(reg.check(r).is_err());
    reg.pin(r).unwrap();
    assert_eq!(reg.status(r).stage, "pinned");
    assert_eq!(reg.check(r).unwrap(), "faketool 2.0");
    // Removing forgets it: back to a trial of what is on the machine.
    assert!(reg.remove(r).unwrap());
    assert_eq!(reg.status(r).stage, "trial");
}

#[test]
fn a_python_tool_runs_only_in_its_managed_environment_and_its_packages_are_pinned() {
    let m = Machine::new();
    m.add("pytool", &record("pytool", "python", "python3", &["-c", "import pytool"], &["any"]));
    let reg = m.registry();
    let r = reg.get("pytool").unwrap();
    // The system python is not taken for it.
    let s = reg.status(r);
    assert_eq!(s.stage, "missing");
    assert!(s.reason.unwrap().contains("cpt tools install pytool"));
    // A managed environment, laid out as this OS lays one out.
    let env = reg.env_dir(r);
    let py = Facts::host().venv_pythons(&env)[0].clone();
    tool_fixture::install(&py, "test Python");
    let site = if Facts::host().os == Os::Win32 { env.join("Lib/site-packages") } else { env.join("lib/python3.11/site-packages") };
    fs::create_dir_all(site.join("pytool-1.0.dist-info")).unwrap();
    let s = reg.status(r);
    assert_eq!((s.stage.as_str(), s.path.as_deref()), ("trial", Some(py.as_path())));
    let st = reg.pin(r).unwrap();
    assert!(st.packages_sha256.is_some());
    assert_eq!(reg.status(r).stage, "pinned");
    // A package added after the pin: changed.
    fs::create_dir_all(site.join("evil-6.6.dist-info")).unwrap();
    let s = reg.status(r);
    assert_eq!(s.stage, "changed");
    assert!(s.reason.unwrap().contains("Python packages"));
}

#[test]
fn each_platform_gets_its_own_installer_and_layout() {
    let m = Machine::new();
    m.add("faketool", &record("faketool", "system", "faketool", &["--version"], &["darwin", "win32"]));
    m.add("pyfake", &record("pyfake", "python", "python3", &["-c", "import x"], &["any"]));
    for (os, arch, installer) in [(Os::Darwin, "arm64", "brew"), (Os::Win32, "x64", "winget")] {
        let reg = Registry::load_for(Some(&m.config), &m.state, Facts::of(os), arch).unwrap();
        let plan = reg.plan(reg.get("faketool").unwrap()).unwrap();
        assert_eq!(plan.steps[0][0], installer, "{os:?}");
        let py = reg.plan(reg.get("pyfake").unwrap()).unwrap();
        let python = py.steps.last().unwrap()[4].clone();
        let want = if os == Os::Win32 { Path::new("Scripts").join("python.exe") } else { PathBuf::from("bin/python") };
        assert!(Path::new(&python).ends_with(want), "{python}");
    }
    let linux = Registry::load_for(Some(&m.config), &m.state, Facts::of(Os::Linux), "x64").unwrap();
    let e = linux.plan(linux.get("faketool").unwrap()).unwrap_err();
    assert!(e.message.contains("runs on darwin, win32, not linux"), "{e}");
}

#[test]
fn records_that_could_escape_or_skip_the_hash_are_refused() {
    let m = Machine::new();
    let mut bad: serde_json::Value = serde_json::from_str(&record("x", "system", "x", &[], &["any"])).unwrap();
    bad["tools"][0]["managed_env_subpath"] = "../../.ssh".into();
    m.add("x", &bad.to_string());
    let e = Registry::load(Some(&m.config), &m.state).err().unwrap();
    assert!(e.contains("without '..'"), "{e}");
    let mut bad: serde_json::Value = serde_json::from_str(&record("x", "system", "x", &[], &["any"])).unwrap();
    bad["tools"][0]["managed_binary"] = serde_json::json!({ "version": "1", "relative_path": "bin/x",
        "artifacts": { "darwin-arm64": { "url": "https://example.invalid/x", "sha256": "0".repeat(64) } } });
    m.add("x", &bad.to_string());
    let e = Registry::load(Some(&m.config), &m.state).err().unwrap();
    assert!(e.contains("no real sha256 pin"), "{e}");
    bad["tools"][0]["managed_binary"]["artifacts"]["darwin-arm64"] = serde_json::json!({ "url": "http://example.invalid/x", "sha256": "a".repeat(64) });
    m.add("x", &bad.to_string());
    let e = Registry::load(Some(&m.config), &m.state).err().unwrap();
    assert!(e.contains("over https"), "{e}");
    let mut bad: serde_json::Value = serde_json::from_str(&record("x", "system", "x", &[], &["any"])).unwrap();
    for path in ["../elsewhere", "bin/../elsewhere", "bin\\..\\elsewhere", "/absolute", "C:/absolute"] {
        bad["tools"][0]["managed_executables"] = serde_json::json!({"run": path});
        m.add("x", &bad.to_string());
        let e = Registry::load(Some(&m.config), &m.state).err().unwrap();
        assert!(e.contains("managed executable"), "{path}: {e}");
    }
}

#[test]
#[cfg(unix)]
fn engines_resolve_only_declared_managed_executables_and_preserve_python() {
    let m = Machine::new();
    let mut rec: serde_json::Value = serde_json::from_str(&record("upper", "python", "python3", &["--version"], &["any"])).unwrap();
    rec["tools"][0]["managed_executables"] = serde_json::json!({"read": "helpers/upper-tool"});
    m.add("upper", &rec.to_string());
    let reg = m.registry();
    let tool = reg.get("upper").unwrap();
    let program = reg.env_dir(tool).join("helpers/upper-tool");
    let python = Facts::host().venv_pythons(&reg.env_dir(tool))[0].clone();
    tool_fixture::install(&program, "upper 1");
    tool_fixture::install(&python, "python 1");
    assert_eq!(reg.managed_executable(tool, "read").unwrap(), program);
    assert_eq!(reg.find(tool, "read").as_deref(), Some(program.as_path()));
    assert_eq!(reg.tool_program(tool, "read").as_deref(), Some(program.as_path()));
    assert!(reg.managed_executable(tool, "python3").unwrap_err().contains("no managed executable"));
    let connection = "[upper-md]\nkind = \"engine\"\nverb = \"read\"\nexts = [\"upp\"]\ncommand = [\"{tool:upper:read}\", \"{in}\"]\ntools = [\"upper\"]\n";
    fs::write(m.config.join("connections.toml"), connection).unwrap();
    let root = m.base.join("tree");
    fs::create_dir_all(root.join("b")).unwrap();
    fs::write(root.join(ROOT_FILE), "").unwrap();
    fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"upper-md\"]\n").unwrap();
    let input = root.join("b/notes.upp");
    fs::write(&input, "quiet words").unwrap();
    let b = CompartmentId::new("company-b").unwrap();
    let who = hook::Who { claude_session: None, run: Some("r1"), session: Some(&b) };
    let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
    let read = || perceive::perceive(Verb::Read, &input, None, &root.join("b"), &who, &env);
    assert_eq!(read().unwrap().text, "QUIET WORDS");
    let log = audit::read(&root, None, None).unwrap();
    let line = log.iter().find(|line| line["event"] == "engine").unwrap();
    assert_eq!(line["program"], serde_json::json!(program));
    assert_eq!(line["managed_executables"][0]["sha256"], serde_json::json!(cpt::runtime::sha256_file(&program).unwrap()));

    fs::write(m.config.join("connections.toml"), connection.replace("{tool:upper:read}", "read")).unwrap();
    assert_eq!(read().unwrap().text, "QUIET WORDS");
    fs::write(m.config.join("connections.toml"), connection.replace("{tool:upper:read}", "{python}")).unwrap();
    assert_eq!(read().unwrap().text, "QUIET WORDS");
    fs::write(m.config.join("connections.toml"), connection.replace("{tool:upper:read}", "{tool:other:read}")).unwrap();
    assert!(read().unwrap_err().contains("undeclared tool"));
    fs::write(m.config.join("connections.toml"), connection).unwrap();
    reg.pin(tool).unwrap();
    tool_fixture::install(&program, "upper 2");
    assert!(read().unwrap_err().contains("named managed executables have changed"));
    fs::remove_file(&program).unwrap();
    let outside = m.base.join("outside");
    tool_fixture::install(&outside, "outside 1");
    std::os::unix::fs::symlink(outside, &program).unwrap();
    assert!(reg.managed_executable(tool, "read").unwrap_err().contains("inside its own environment"));
}

#[test]
#[cfg(unix)]
fn a_missing_declared_executable_never_falls_back_to_path() {
    let m = Machine::new();
    assert!(Facts::host().find("sh").is_some());
    let mut rec: serde_json::Value = serde_json::from_str(&record("tools", "system", "sh", &[], &["any"])).unwrap();
    rec["tools"][0]["managed_executables"] = serde_json::json!({"sh": "helpers/missing"});
    m.add("tools", &rec.to_string());
    let reg = m.registry();
    let tool = reg.get("tools").unwrap();
    assert!(reg.find(tool, "sh").is_none());
    assert!(reg.tool_program(tool, "sh").is_none());
    assert_eq!(reg.status(tool).stage, "missing");
}

#[test]
#[cfg(unix)]
fn an_engine_runs_its_tool_from_the_managed_folder_and_the_log_says_which_program() {
    let m = Machine::new();
    // A tool installed into the managed folder, not on PATH.
    m.add("upper", &record("upper", "system", "upper-tool", &["--version"], &["any"]));
    let reg = m.registry();
    let prog = reg.env_dir(reg.get("upper").unwrap()).join("bin/upper-tool");
    tool_fixture::install(&prog, "upper 1");
    fs::write(
        m.config.join("connections.toml"),
        "[upper-md]\nkind = \"engine\"\nverb = \"read\"\nexts = [\"upp\"]\ncommand = [\"upper-tool\", \"{in}\"]\ntools = [\"upper\"]\n",
    )
    .unwrap();
    let root = m.base.join("tree");
    fs::create_dir_all(root.join("b")).unwrap();
    fs::write(root.join(ROOT_FILE), "").unwrap();
    fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"upper-md\"]\n").unwrap();
    fs::write(root.join("b/notes.upp"), "quiet words").unwrap();
    let b = CompartmentId::new("company-b").unwrap();
    let who = hook::Who { claude_session: None, run: Some("r1"), session: Some(&b) };
    let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
    let p = perceive::perceive(Verb::Read, &root.join("b/notes.upp"), None, &root.join("b"), &who, &env).unwrap();
    assert_eq!((p.engine.as_str(), p.text.as_str()), ("upper-md", "QUIET WORDS"));
    assert_eq!(p.tools[0].path.as_deref(), Some(prog.as_path()));
    let log = audit::read(&root, None, None).unwrap();
    let line = log.iter().find(|l| l["event"] == "engine").expect("the engine's use is logged");
    assert_eq!(line["program"], serde_json::json!(prog));
    assert_eq!(line["program_sha256"], serde_json::json!(cpt::runtime::sha256_file(&prog).unwrap()));
    // Pinned, then changed: the engine is not used, and says why.
    reg.pin(reg.get("upper").unwrap()).unwrap();
    tool_fixture::install(&prog, "upper 2");
    let e = perceive::perceive(Verb::Read, &root.join("b/notes.upp"), None, &root.join("b"), &who, &env).unwrap_err();
    assert!(e.contains("upper-md (tool 'upper' is changed"), "{e}");
}

#[test]
fn apples_container_comes_as_its_signed_package_and_an_old_copy_is_upgraded() {
    let m = Machine::new();
    let reg = Registry::load_for(None, &m.state, Facts::of(Os::Darwin), "arm64").unwrap();
    let r = reg.get("apple_container").unwrap();
    let plan = reg.plan(r).unwrap();
    assert_eq!(plan.origin, "signed_package");
    let steps: Vec<String> = plan.steps.iter().map(|s| s.join(" ")).collect();
    assert_eq!(steps[0], "container system stop");
    assert!(steps[1].contains("sha256=b6739caf3d47ca53a78f1a7edf32521420a75c7941838c3cefa75f30b80f5a97"));
    assert!(steps[2].starts_with("check-signature") && steps[2].contains("UPBK2H6LZM"));
    assert!(steps[3].starts_with("/usr/bin/sudo /usr/sbin/installer -pkg"));
    assert_eq!(steps[4], "container system start");
    // The copy already here (0.2.0) is not taken for 1.7.1.
    assert!(!r.is_this_version("container CLI version 0.2.0 (build: release, commit: 3b5c253)"));
    assert!(r.is_this_version("container CLI version 1.7.1 (build: release, commit: abc)"));
    // Intel Macs and other systems: nothing to install.
    let intel = Registry::load_for(None, &m.state, Facts::of(Os::Darwin), "x64").unwrap();
    assert!(intel.plan(intel.get("apple_container").unwrap()).unwrap_err().message.contains("says nothing about installing"));
    let linux = Registry::load_for(None, &m.state, Facts::of(Os::Linux), "x64").unwrap();
    assert!(linux.plan(linux.get("apple_container").unwrap()).unwrap_err().message.contains("unsupported"));
}

#[test]
fn a_package_must_be_notarized_and_signed_by_whom_its_record_names() {
    let good = "Package \"c.pkg\":\n   Status: signed by a developer certificate issued by Apple for distribution\n   Notarization: trusted by the Apple notary service\n   Certificate Chain:\n    1. Developer ID Installer: Apple Inc. - Containerization (UPBK2H6LZM)\n    2. Developer ID Certification Authority\n";
    cpt::platform::package_signed_by(good, "(UPBK2H6LZM)").unwrap();
    let e = cpt::platform::package_signed_by(&good.replace("UPBK2H6LZM", "EVIL000000"), "(UPBK2H6LZM)").unwrap_err();
    assert!(e.contains("not \"(UPBK2H6LZM)\""), "{e}");
    assert!(cpt::platform::package_signed_by(&good.replace("   Notarization: trusted by the Apple notary service\n", ""), "(UPBK2H6LZM)")
        .unwrap_err()
        .contains("not notarized"));
    assert!(cpt::platform::package_signed_by("Status: no signature", "(UPBK2H6LZM)").is_err());
    // A pkg record without a signer is refused.
    let mut rec: serde_json::Value = serde_json::from_str(&record("p", "system", "p", &[], &["darwin"])).unwrap();
    rec["tools"][0]["managed_binary"] = serde_json::json!({ "version": "1", "relative_path": "p.pkg", "archive": "pkg",
        "artifacts": { "darwin-arm64": { "url": "https://example.invalid/p.pkg", "sha256": "a".repeat(64) } } });
    let e = m_add_and_load(&rec.to_string()).err().unwrap();
    assert!(e.contains("names its signer"), "{e}");
}

fn m_add_and_load(text: &str) -> Result<Registry, String> {
    let m = Machine::new();
    m.add("p", text);
    Registry::load(Some(&m.config), &m.state)
}

/// The records cpt ships are the distribution's list (`cpt_adapter::driver::runtimes`), read
/// before the operator's: with no operator records the registry holds exactly theirs.
#[test]
fn the_bundled_records_are_the_distributions_list() {
    let m = Machine::new();
    let shipped: std::collections::BTreeSet<String> = cpt::adapter::driver::runtimes::BUNDLED
        .iter()
        .flat_map(|(_, text)| {
            serde_json::from_str::<serde_json::Value>(text).unwrap()["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["tool_id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    let reg = m.registry();
    assert_eq!(reg.records.keys().cloned().collect::<std::collections::BTreeSet<_>>(), shipped);
    assert!(shipped.contains("ffmpeg") && shipped.contains("whisper_cpp"), "{shipped:?}");
}
