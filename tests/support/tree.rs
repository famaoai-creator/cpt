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

/// The `cpt` under test, outside any session and away from any real cpt: none of the
/// caller's `CPT_*` variables are passed on (a test that needs one sets it), and its config
/// and state folders are empty ones of this test program's own unless the test names others
/// (without them cpt would read the person's `~/.config/cpt` and state). It runs in that
/// own folder unless the test names another: the checkout may lie in a real managed tree,
/// whose running sessions cpt would find among the test's parents.
pub fn cpt() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_cpt"));
    apart(&mut c);
    c
}

/// What [`cpt`] does for the cpt it starts, for a command that starts cpt another way (a
/// shell around it): none of this process's `CPT_*` variables, the own empty config and
/// state folders, run in the own folder.
pub fn apart(c: &mut Command) {
    without_cpt_env(c);
    let own = own_folders();
    c.current_dir(own).env("CPT_CONFIG_DIR", own.join("config")).env("CPT_STATE_DIR", own.join("state"));
}

/// Keep every `CPT_*` variable of this process from `c` (what the test sets on `c`
/// afterwards is passed).
pub fn without_cpt_env(c: &mut Command) {
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("CPT_") {
            c.env_remove(k);
        }
    }
}

/// A folder of this test program's own with an empty `config` and `state` in it, made once
/// in the temporary folder, outside every managed tree (not removed at the end: statics are
/// not dropped).
fn own_folders() -> &'static Path {
    static OWN: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let own = OWN.get_or_init(|| {
        let t = tempfile::Builder::new().prefix("cpt-own-").tempdir().unwrap();
        for d in ["config", "state"] {
            fs::create_dir_all(t.path().join(d)).unwrap();
        }
        t
    });
    own.path()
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

/// The policy `text`, as the person wrote and accepted it (`cpt autonomy accept`): a change to
/// `autonomy.toml` made any other way gives nothing. One that does not load is only written.
pub fn policy(config: &Path, state: &Path, text: &str) {
    write(config, cpt::autonomy::POLICY_FILE, text);
    let _ = cpt::autonomy::accepted::accept(None, config, state, None, "person:test");
}

/// A program at `p` (a script: `#!/bin/sh` and the rest), runnable: a stand-in for a tool.
/// Written the way cpt writes a program it runs next (`cpt_client::pinned::write_program`),
/// so that a test started on another thread cannot leave it busy; one written before at `p`
/// is replaced.
pub fn program(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    let _ = fs::remove_file(p);
    cpt_client::pinned::write_program(p, &mut text.as_bytes()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// The person's console for a cpt this test process starts in `root` (no terminal in tests):
/// a grant kept in `state`, and the value of `CPT_CONSOLE_GRANT` that names it.
pub fn console_grant(state: &Path, root: &Path) -> String {
    let now = cpt::clock::now_unix();
    let g = serde_json::json!({ "id": "g-0a1b", "sha256": cpt::audit::sha256_hex(b"s3cret"), "pid": std::process::id(),
        "pid_started": cpt::life::process_started(std::process::id()), "root": root, "by": "person:t", "created": now, "expires": now + 600 });
    w(&state.join("console-grants/g-0a1b.json"), &g.to_string());
    "g-0a1b.s3cret".to_owned()
}

/// Call tool `name` of cpt's MCP server `s`, as an agent calls it: whether it worked, and
/// the text it answered.
pub fn mcp_call(s: &cpt::mcp::Server, name: &str, args: serde_json::Value) -> (bool, String) {
    let r = s.handle(&serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap();
    (r["result"]["isError"] == false, r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned())
}

/// The verdict line a reviewing agent is asked for in `task` (a review's task, or the ask
/// for the verdict alone), saying `word` (`OK` or `CONCERNS`): it carries the task's token.
pub fn verdict_line(task: &str, word: &str) -> String {
    let token = task.split("`VERDICT ").nth(1).and_then(|t| t.split(':').next()).expect("the task asks for a verdict line");
    format!("VERDICT {token}: {word}")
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
        assert_eq!(cpt::hook::check(&cpt::adapter::builtin::claude::Claude, &payload.to_string(), &env, &root.join(who)), None, "{tool} {rel}");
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
