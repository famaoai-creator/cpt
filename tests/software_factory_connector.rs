//! The software-factory kit's dev connector (kits/software-factory/bin/dev-mcp.py): the
//! operator's checks run in order and stop at the first that fails; publish turns the
//! checkout's changes into a branch, a commit and a pull request, and refuses when there is
//! nothing to publish or the place is outside the allowed root.
#![cfg(unix)]
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn connector() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/software-factory/bin/dev-mcp.py")
}

/// One tools/call; the structured answer.
fn call(env: &[(&str, String)], path: &str, tool: &str, args: Value) -> Value {
    let mut c = Command::new("python3");
    c.arg(connector()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
    c.env("PATH", path);
    for (k, v) in env {
        c.env(k, v);
    }
    let mut p = c.spawn().unwrap();
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}});
    writeln!(p.stdin.take().unwrap(), "{msg}").unwrap();
    let out = p.wait_with_output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    v["result"]["structuredContent"].clone()
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
}

#[test]
fn checks_run_in_order_and_publish_opens_a_pull_request_from_the_changes() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (repo, remote, bin, notes) = (base.join("c/repo"), base.join("remote.git"), base.join("bin"), base.join("c/work/changes"));
    for d in [&repo, &bin, &notes] {
        fs::create_dir_all(d).unwrap();
    }
    git(&base, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("README.md"), "v1\n").unwrap();
    git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-am", "init", "--allow-empty"]);
    git(&repo, &["add", "README.md"]);
    git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "readme"]);
    git(&repo, &["remote", "add", "origin", remote.to_str().unwrap()]);
    // A gh that records what it was asked and answers a URL.
    let log = base.join("gh.log");
    fs::write(bin.join("gh"), format!("#!/bin/sh\nprintf '%s\\n' \"$@\" >> {}\necho https://example.invalid/pull/7\n", log.display())).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(bin.join("gh"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let (root, notes_s) = (repo.to_str().unwrap().to_owned(), notes.to_str().unwrap().to_owned());

    // The operator's checks, in order, stopping at the first that fails.
    let env = |checks: &str| {
        vec![
            ("DEV_MCP_ALLOWED_ROOT", root.clone()),
            ("DEV_MCP_DEFAULT_DIR", root.clone()),
            ("DEV_MCP_NOTES", notes_s.clone()),
            ("DEV_MCP_CHECKS", checks.to_owned()),
            ("DEV_MCP_MIN_FREE_GB", "0".to_owned()),
            ("DEV_MCP_MIN_FREE_MEM_GB", "0".to_owned()),
        ]
    };
    let ok = env(r#"[{"name": "one", "argv": ["true"]}, {"name": "two", "argv": ["sh", "-c", "echo fine"]}]"#);
    let v = call(&ok, &path, "checks", json!({}));
    assert_eq!(v["status"], "success", "{v}");
    assert_eq!(v["checks"].as_array().unwrap().len(), 2);
    let bad = env(r#"[{"name": "lint", "argv": ["sh", "-c", "echo broken; exit 3"]}, {"name": "never", "argv": ["true"]}]"#);
    let v = call(&bad, &path, "checks", json!({}));
    assert_eq!((v["status"].as_str(), v["failed"].as_str()), (Some("failure"), Some("lint")), "{v}");
    assert_eq!(v["checks"].as_array().unwrap().len(), 1, "stops at the first failure");
    for wrong in ["not json", "[]", r#"[{"name": "x", "argv": "true"}]"#] {
        assert_eq!(call(&env(wrong), &path, "checks", json!({}))["status"], "error", "{wrong}");
    }
    // Never outside the allowed root.
    let v = call(&ok, &path, "checks", json!({"dir": base.to_str().unwrap()}));
    assert_eq!(v["status"], "error");

    // Nothing changed: nothing to publish.
    let v = call(&ok, &path, "publish", json!({}));
    assert_eq!(v["status"], "failure", "{v}");
    assert!(v["summary"].as_str().unwrap().contains("nothing to publish"));

    // A change and its note: a branch, a commit, pushed, a PR asked of gh; back on main.
    fs::write(repo.join("README.md"), "v2\n").unwrap();
    fs::write(notes.join("s1.md"), "# Faster desk panel\n\nCached the thread list.\n").unwrap();
    let v = call(&ok, &path, "publish", json!({}));
    assert_eq!(v["status"], "success", "{v}");
    assert_eq!(v["url"], "https://example.invalid/pull/7");
    let branch = v["branch"].as_str().unwrap();
    assert!(branch.starts_with("cpt-sf/"));
    let pushed = Command::new("git").args(["--git-dir", remote.to_str().unwrap(), "log", "-1", "--format=%s", branch]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&pushed.stdout).trim(), "Faster desk panel");
    let asked = fs::read_to_string(&log).unwrap();
    assert!(asked.contains("pr\ncreate\n--base\nmain\n--head\n") && asked.contains("Cached the thread list."), "{asked}");
    let head = Command::new("git").args(["branch", "--show-current"]).current_dir(&repo).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), "main");
}

/// Matters at once, each in its own worktree; idle build output pruned over the budget
/// (never the one building); not enough room is an error after the wait; publish removes
/// the tree; a cap on trees.
#[test]
fn each_matter_works_in_its_own_tree_and_idle_build_output_is_pruned() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (repo, remote, bin, notes, trees) = (base.join("c/repo"), base.join("remote.git"), base.join("bin"), base.join("c/work/changes"), base.join("c/trees"));
    for d in [&repo, &bin, &notes] {
        fs::create_dir_all(d).unwrap();
    }
    git(&base, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("README.md"), "v1\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "readme"]);
    git(&repo, &["remote", "add", "origin", remote.to_str().unwrap()]);
    fs::write(bin.join("gh"), "#!/bin/sh\necho https://example.invalid/pull/8\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(bin.join("gh"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // A "build": output in its target, and what it was given.
    let check = r#"[{"name": "build", "argv": ["sh", "-c", "mkdir -p \"$CARGO_TARGET_DIR\" && head -c 200000 /dev/zero > \"$CARGO_TARGET_DIR/blob\" && echo jobs=$CARGO_BUILD_JOBS debug=$CARGO_PROFILE_DEV_DEBUG"]}]"#;
    let env = |more: &[(&'static str, &str)]| {
        let mut e = vec![
            ("DEV_MCP_ALLOWED_ROOT", repo.to_str().unwrap().to_owned()),
            ("DEV_MCP_DEFAULT_DIR", repo.to_str().unwrap().to_owned()),
            ("DEV_MCP_TREES", trees.to_str().unwrap().to_owned()),
            ("DEV_MCP_NOTES", notes.to_str().unwrap().to_owned()),
            ("DEV_MCP_CHECKS", check.to_owned()),
            ("DEV_MCP_MIN_FREE_GB", "0".to_owned()),
            ("DEV_MCP_MIN_FREE_MEM_GB", "0".to_owned()),
            ("DEV_MCP_JOBS", "2".to_owned()),
            ("DEV_MCP_MAX_TREES", "2".to_owned()),
        ];
        e.extend(more.iter().map(|(k, v)| (*k, (*v).to_owned())));
        e
    };
    let e = env(&[]);
    // The remote's main is newer than the local one: a tree starts from it.
    git(&repo, &["push", "-q", "origin", "main"]);
    let other = base.join("other");
    git(&base, &["clone", "-q", "-b", "main", remote.to_str().unwrap(), other.to_str().unwrap()]);
    fs::write(other.join("MERGED.md"), "merged\n").unwrap();
    git(&other, &["add", "MERGED.md"]);
    git(&other, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "merged"]);
    git(&other, &["push", "-q", "origin", "HEAD:main"]);
    for m in ["m1", "m2"] {
        let v = call(&e, &path, "workspace", json!({"matter": m}));
        assert_eq!(v["status"], "success", "{v}");
        assert!(trees.join(m).join("README.md").is_file());
        assert!(trees.join(m).join("MERGED.md").is_file(), "from origin/main: {v}");
    }
    assert!(call(&e, &path, "workspace", json!({"matter": "m1"}))["summary"].as_str().unwrap().contains("kept"));
    let v = call(&e, &path, "workspace", json!({"matter": "m3"}));
    assert!(v["status"] == "error" && v["summary"].as_str().unwrap().contains("DEV_MCP_MAX_TREES"), "{v}");
    for bad in ["../x", "M1", ""] {
        assert_eq!(call(&e, &path, "workspace", json!({"matter": bad}))["status"], "error", "{bad}");
    }
    assert_eq!(call(&e, &path, "checks", json!({"matter": "m9"}))["status"], "error", "no tree");

    // Builds in m1 then m2: lean, capped jobs; over a zero budget m1's idle output goes,
    // m2's own stays.
    let v = call(&e, &path, "checks", json!({"matter": "m1"}));
    assert_eq!(v["status"], "success", "{v}");
    assert!(trees.join("m1/.sf-target/blob").is_file());
    let v = call(&env(&[("DEV_MCP_TARGET_BUDGET_GB", "0")]), &path, "checks", json!({"matter": "m2"}));
    assert_eq!(v["status"], "success", "{v}");
    assert!(!trees.join("m1/.sf-target").exists(), "idle output pruned");
    assert!(trees.join("m2/.sf-target/blob").is_file(), "its own kept");
    // One a build holds (a lock) is never pruned.
    let lock = fs::File::create(trees.join("m2/.sf-target.lock")).unwrap();
    let held = Command::new("python3")
        .args([
            "-c",
            "import fcntl,sys,time; f=open(sys.argv[1]); fcntl.flock(f, fcntl.LOCK_SH); print('ok', flush=True); time.sleep(30)",
            trees.join("m2/.sf-target.lock").to_str().unwrap(),
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut held = held;
    let mut first = [0u8; 2];
    std::io::Read::read_exact(held.stdout.as_mut().unwrap(), &mut first).unwrap();
    let v = call(&env(&[("DEV_MCP_TARGET_BUDGET_GB", "0")]), &path, "checks", json!({"matter": "m1"}));
    assert_eq!(v["status"], "success", "{v}");
    assert!(trees.join("m2/.sf-target/blob").is_file(), "held output kept");
    held.kill().unwrap();
    let _ = held.wait();
    drop(lock);
    // Not enough disk: an error after the wait (cpt holds the matter for the person).
    let v = call(&env(&[("DEV_MCP_MIN_FREE_GB", "1000000"), ("DEV_MCP_WAIT_MINUTES", "0")]), &path, "checks", json!({"matter": "m1"}));
    assert!(v["status"] == "error" && v["summary"].as_str().unwrap().contains("disk"), "{v}");

    // Publish from m1's tree: pushed, then the tree is gone; main's checkout untouched.
    fs::write(trees.join("m1/README.md"), "v2\n").unwrap();
    fs::write(notes.join("m1.md"), "# From m1\n").unwrap();
    let v = call(&e, &path, "publish", json!({"matter": "m1"}));
    assert_eq!((v["status"].as_str(), v["tree_removed"].as_bool()), (Some("success"), Some(true)), "{v}");
    let branch = v["branch"].as_str().unwrap();
    let files = Command::new("git").args(["--git-dir", remote.to_str().unwrap(), "ls-tree", "--name-only", branch]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&files.stdout).trim(), "MERGED.md\nREADME.md", "no build output or lock committed");
    assert!(!trees.join("m1").exists());
    assert_eq!(fs::read_to_string(repo.join("README.md")).unwrap(), "v1\n");
    // Release: a dropped matter's tree.
    assert_eq!(call(&e, &path, "release", json!({"matter": "m2"}))["removed"], true);
    assert!(!trees.join("m2").exists());
    assert_eq!(call(&e, &path, "workspace", json!({"matter": "m3"}))["status"], "success", "room again");
}
