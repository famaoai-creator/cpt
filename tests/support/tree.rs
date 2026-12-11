//! What tests share: a managed tree in a temporary folder, files and stand-in programs
//! written by path, the `cpt` command, days counted from today.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A managed tree for one test, in a temporary folder of its own (gone when this is
/// dropped): `base/<root>` with cpt's root file, and `base/config` and `base/state` made
/// beside it. `base` has its links resolved, so paths compare as cpt writes them.
pub struct Tree {
    _t: tempfile::TempDir,
    pub base: PathBuf,
    pub root: PathBuf,
    pub config: PathBuf,
    pub state: PathBuf,
}

impl Tree {
    /// A tree at `base/tree`.
    pub fn new() -> Tree {
        Tree::named("tree")
    }

    /// A tree at `base/<name>` (a test whose paths name the tree's folder).
    pub fn named(name: &str) -> Tree {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (root, config, state) = (base.join(name), base.join("config"), base.join("state"));
        for d in [&root, &config, &state] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        Tree { _t: t, base, root, config, state }
    }

    /// Write `text` at `rel` in the tree, making its folders.
    pub fn write(&self, rel: &str, text: &str) -> &Self {
        write(&self.root, rel, text);
        self
    }

    /// Folder `dir` of compartment `compartment`: its `.label.toml` says so, then `rest`.
    pub fn label(&self, dir: &str, compartment: &str, rest: &str) -> &Self {
        self.write(&format!("{dir}/.label.toml"), &format!("compartment = \"{compartment}\"\n{rest}"))
    }

    /// One compartment a folder, each named after its folder: `(name, rest of its label)`.
    pub fn labels(&self, labels: &[(&str, &str)]) -> &Self {
        for (c, rest) in labels {
            self.label(c, c, rest);
        }
        self
    }

    /// `cpt` run in folder `dir` of the tree (`""`: the tree itself), with this tree's
    /// config and state folders.
    pub fn cpt(&self, dir: &str) -> Command {
        let mut c = cpt();
        c.current_dir(self.root.join(dir)).env("CPT_CONFIG_DIR", &self.config).env("CPT_STATE_DIR", &self.state);
        c
    }
}

/// The `cpt` under test, outside any session (the test's own `CPT_SESSION` and `CPT_RUN`,
/// when it runs in one, are not passed on).
pub fn cpt() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_cpt"));
    c.env_remove("CPT_SESSION").env_remove("CPT_RUN");
    c
}

/// Keep the person's own config folder (`~/.config/cpt`) out of every test of this file:
/// `CPT_CONFIG_DIR` names one empty place for all of them.
pub fn no_own_config(tag: &str) {
    std::env::set_var("CPT_CONFIG_DIR", std::env::temp_dir().join(format!("cpt-test-no-config-{tag}")));
}

/// Write `text` at `root/rel`, making its folders.
pub fn write(root: &Path, rel: &str, text: &str) {
    w(&root.join(rel), text);
}

/// Write `text` at `p`, making the folders above it.
pub fn w(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// A program at `p` (a script: `#!/bin/sh` and the rest), runnable: a stand-in for a tool.
pub fn program(p: &Path, text: &str) {
    w(p, text);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// Call tool `name` of cpt's MCP server `s`, as an agent calls it: whether it worked, and
/// the text it answered.
pub fn mcp_call(s: &cpt::mcp::Server, name: &str, args: serde_json::Value) -> (bool, String) {
    let r = s.handle(&serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap();
    (r["result"]["isError"] == false, r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned())
}

/// A day relative to today (UTC, `YYYY-MM-DD`): `day(-1)` is yesterday.
pub fn day(n: i64) -> String {
    cpt::clock::date(cpt::clock::now_unix() + n * 86_400)
}

/// A session in compartment `compartment` (run `run`, working in folder `who`) reads `from`
/// and then writes `to` through the hook: `to` carries what it read. Both are relative to
/// `root`; the file itself is not written (the hook only decides).
pub fn carry(root: &Path, compartment: &str, run: &str, who: &str, from: &str, to: &str) {
    for (tool, rel) in [("Read", from), ("Write", to)] {
        let input = if tool == "Read" {
            serde_json::json!({ "file_path": root.join(rel) })
        } else {
            serde_json::json!({ "file_path": root.join(rel), "content": "x" })
        };
        let payload = serde_json::json!({ "hook_event_name": "PreToolUse", "session_id": "s", "cwd": root.join(who), "tool_name": tool, "tool_input": input });
        let env = cpt::hook::HookEnv { session: Some(compartment), run: Some(run), ..Default::default() };
        assert_eq!(cpt::hook::pre_tool_use(&payload.to_string(), &env), None, "{tool} {rel}");
    }
}

/// The program of package `package` of this workspace (its own crate, as `cpt-channel-slack`
/// is), beside cpt as installed: built here, once, when the package's tests run alone.
pub fn package_exe(package: &str) -> PathBuf {
    static BUILDING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = BUILDING.lock().unwrap_or_else(|e| e.into_inner());
    let exe = Path::new(env!("CARGO_BIN_EXE_cpt")).with_file_name(format!("{package}{}", std::env::consts::EXE_SUFFIX));
    if !exe.is_file() {
        let release = exe.parent().is_some_and(|d| d.ends_with("release"));
        let mut c = Command::new(env!("CARGO"));
        c.args(["build", "-q", "-p", package]).current_dir(env!("CARGO_MANIFEST_DIR"));
        if release {
            c.arg("--release");
        }
        assert!(c.status().unwrap().success(), "cannot build {package}");
    }
    exe
}
