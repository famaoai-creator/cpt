//! The software-factory kit's dev connector (kits/software-factory/bin/dev-mcp.py): the
//! operator's checks run in order and stop at the first that fails; publish turns the
//! checkout's changes into a branch, a commit and a pull request, and refuses when there is
//! nothing to publish or the place is outside the allowed root. What it runs for a project
//! is the operator's project definition (`cpt.dev-project/1`), never the kit's own word.
#![cfg(unix)]
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;

fn kit() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/software-factory")
}

fn connector() -> std::path::PathBuf {
    kit().join("bin/dev-mcp.py")
}

/// A project definition, the operator's file, at `base/defs/<name>.json` (outside the
/// checkout and the compartment): `body`'s keys with the schema and the name. Its path.
fn definition(base: &Path, name: &str, body: Value) -> String {
    let mut v = json!({"schema": "cpt.dev-project/1", "name": name});
    v.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
    let p = base.join("defs").join(format!("{name}.json"));
    tree::w(&p, &v.to_string());
    p.to_str().unwrap().to_owned()
}

/// One tools/call; the structured answer.
fn call(env: &[(&str, String)], path: &str, tool: &str, args: Value) -> Value {
    let mut c = Command::new("python3");
    c.arg(connector()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
    c.env("PATH", path);
    // When the factory itself runs these tests, they inherit the settings of the connector
    // that started them (its checks, trees, notes): only the test's own settings count here.
    for (k, _) in std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("DEV_MCP_")) {
        c.env_remove(k);
    }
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
    tree::program(&bin.join("gh"), &format!("#!/bin/sh\nprintf '%s\\n' \"$@\" >> {}\necho https://example.invalid/pull/7\n", log.display()));
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let (root, notes_s) = (repo.to_str().unwrap().to_owned(), notes.to_str().unwrap().to_owned());

    // The operator's checks, in order, stopping at the first that fails.
    // The checks are the project definition's (the operator's file), one definition a name.
    let env = |name: &str, checks: Value| {
        vec![
            ("DEV_MCP_ALLOWED_ROOT", root.clone()),
            ("DEV_MCP_DEFAULT_DIR", root.clone()),
            ("DEV_MCP_NOTES", notes_s.clone()),
            ("DEV_MCP_PROJECT", definition(&base, name, json!({"test": {"argv": ["true"]}, "checks": checks}))),
            ("DEV_MCP_MIN_FREE_GB", "0".to_owned()),
            ("DEV_MCP_MIN_FREE_MEM_GB", "0".to_owned()),
        ]
    };
    let ok = env("ok", json!([{"name": "one", "argv": ["true"]}, {"name": "two", "argv": ["sh", "-c", "echo fine"]}]));
    let v = call(&ok, &path, "checks", json!({}));
    assert_eq!(v["status"], "success", "{v}");
    assert_eq!(v["checks"].as_array().unwrap().len(), 2);
    let bad = env("bad", json!([{"name": "lint", "argv": ["sh", "-c", "echo broken; exit 3"]}, {"name": "never", "argv": ["true"]}]));
    let v = call(&bad, &path, "checks", json!({}));
    assert_eq!((v["status"].as_str(), v["failed"].as_str()), (Some("failure"), Some("lint")), "{v}");
    assert_eq!(v["checks"].as_array().unwrap().len(), 1, "stops at the first failure");
    // A check is a name and a list of arguments: a shell line, or no command, is no check.
    for wrong in [json!("true"), json!([{"name": "x", "argv": "true"}]), json!([{"name": "x", "argv": []}]), json!([{"argv": ["true"]}])] {
        assert_eq!(call(&env("wrong", wrong.clone()), &path, "checks", json!({}))["status"], "error", "{wrong}");
    }
    // A project may declare none: nothing is run in their place, and the answer says so.
    let v = call(&env("none", json!([])), &path, "checks", json!({}));
    assert!(v["status"] == "success" && v["summary"].as_str().unwrap().contains("no checks"), "{v}");
    // A declared command this machine does not have is the operator's to fix: an error (the
    // matter waits for the person), not a failure the implementer would be sent to fix.
    let v = call(&env("absent", json!([{"name": "lint", "argv": ["no-such-program-of-the-test"]}])), &path, "checks", json!({}));
    assert!(v["status"] == "error" && v["summary"].as_str().unwrap().contains("cannot start"), "{v}");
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
    // A gh that answers as GitHub would: a PR opened, its URL and state, its reviews.
    let ghdir = base.join("gh");
    fs::create_dir_all(&ghdir).unwrap();
    fs::write(ghdir.join("state"), "OPEN\n").unwrap();
    tree::program(
        &bin.join("gh"),
        &format!(
            "#!/bin/sh\nd={d}\necho \"$*\" >> $d/log\ncase \"$1 $2\" in\n\
             'pr create') echo https://github.com/o/r/pull/8 ;;\n\
             'pr view') case \"$*\" in *state*) cat $d/state ;; *) echo https://github.com/o/r/pull/8 ;; esac ;;\n\
             'api repos/o/r/pulls/8') cat $d/pull.json ;;\n\
             'api repos/o/r/pulls/8/reviews') cat $d/reviews.json ;;\n\
             'api repos/o/r/pulls/8/comments') cat $d/comments.json ;;\n\
             *) exit 1 ;;\nesac\n",
            d = ghdir.display()
        ),
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // A "build": output in the folder the definition's environment names, and what it was given.
    let build = "mkdir -p \"$OUT\" && head -c 200000 /dev/zero > \"$OUT/blob\" && echo jobs=$JOBS lean=$LEAN > \"$OUT/given\"";
    let body = json!({
        "test": {"argv": ["true"]},
        "checks": [{"name": "build", "argv": ["sh", "-c", build]}],
        "build": {"env": {"OUT": "{output}", "JOBS": "{jobs}"}, "lean_env": {"LEAN": "yes"}}
    });
    let project = definition(&base, "p", body);
    let env = |more: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
        let mut e = vec![
            ("DEV_MCP_ALLOWED_ROOT", repo.to_str().unwrap().to_owned()),
            ("DEV_MCP_DEFAULT_DIR", repo.to_str().unwrap().to_owned()),
            ("DEV_MCP_TREES", trees.to_str().unwrap().to_owned()),
            ("DEV_MCP_NOTES", notes.to_str().unwrap().to_owned()),
            ("DEV_MCP_PROJECT", project.clone()),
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
    // Every tree in use: no error, a wait that says when to ask again.
    let v = call(&e, &path, "workspace", json!({"matter": "m3"}));
    assert!(v["status"] == "full" && v["again_after"] == 300 && v["summary"].as_str().unwrap().contains("DEV_MCP_MAX_TREES"), "{v}");
    assert!(!v["summary"].as_str().unwrap().contains("release the trees of"), "names no matter as dropped: {v}");
    for bad in ["../x", "M1", ""] {
        assert_eq!(call(&e, &path, "workspace", json!({"matter": bad}))["status"], "error", "{bad}");
    }
    assert_eq!(call(&e, &path, "checks", json!({"matter": "m9"}))["status"], "error", "no tree");

    // Builds in m1 then m2: lean, capped jobs; over a zero budget m1's idle output goes,
    // m2's own stays.
    fs::write(trees.join("m1/README.md"), "changed\n").unwrap();
    fs::write(trees.join("m1/new.txt"), "new\n").unwrap();
    let v = call(&e, &path, "checks", json!({"matter": "m1"}));
    let scope = &v["review_scope"];
    assert!(scope["tracked_numstat"].as_str().unwrap().contains("README.md"), "{v}");
    assert!(scope["paths"].as_str().unwrap().contains("new.txt") && !scope.to_string().contains(".sf-target"), "{v}");
    fs::remove_file(trees.join("m1/new.txt")).unwrap();
    fs::write(trees.join("m1/README.md"), "v1\n").unwrap();
    assert_eq!(v["status"], "success", "{v}");
    assert!(trees.join("m1/.sf-target/blob").is_file());
    assert_eq!(fs::read_to_string(trees.join("m1/.sf-target/given")).unwrap().trim(), "jobs=2 lean=yes");
    // test and checks say which tree they ran on (the build's output apart): the same files,
    // the same tree; a file more, another.
    let tested = call(&e, &path, "test", json!({"matter": "m1"}));
    let checked = call(&e, &path, "checks", json!({"matter": "m1"}));
    assert!(tested["tree"].is_string() && tested["tree"] == checked["tree"], "{tested} {checked}");
    fs::write(trees.join("m1/new.txt"), "new\n").unwrap();
    assert_ne!(call(&e, &path, "test", json!({"matter": "m1"}))["tree"], tested["tree"]);
    fs::remove_file(trees.join("m1/new.txt")).unwrap();
    // DEV_MCP_LEAN=0: the usual build, without the definition's lean settings.
    let v = call(&env(&[("DEV_MCP_LEAN", "0")]), &path, "checks", json!({"matter": "m1"}));
    assert_eq!(v["status"], "success", "{v}");
    assert_eq!(fs::read_to_string(trees.join("m1/.sf-target/given")).unwrap().trim(), "jobs=2 lean=");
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
    // Memory comes from the machine adapter (the OS's way is there): short, an error after
    // the wait; a build runs through the adapter (lower priority, kept awake if asked).
    let machine = base.join("bin/machine");
    let ran = base.join("machine-ran");
    tree::program(
        &machine,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = probe ]; then echo '{{\"schema\":\"cpt.machine/1\",\"os\":\"x\",\"cores\":4,\"memory_available_bytes\":1000,\"disk_free_bytes\":999999999999}}'; exit 0; fi\n\
             echo \"$@\" >> {}\nshift; while [ \"$1\" != -- ]; do shift; done; shift; exec \"$@\"\n",
            ran.display()
        ),
    );
    let m = machine.to_str().unwrap();
    let v = call(&env(&[("DEV_MCP_MACHINE", m), ("DEV_MCP_MIN_FREE_MEM_GB", "1"), ("DEV_MCP_WAIT_MINUTES", "0")]), &path, "checks", json!({"matter": "m1"}));
    assert!(v["status"] == "error" && v["summary"].as_str().unwrap().contains("memory"), "{v}");
    let v = call(&env(&[("DEV_MCP_MACHINE", m), ("DEV_MCP_AWAKE", "1")]), &path, "checks", json!({"matter": "m1"}));
    assert_eq!(v["status"], "success", "{v}");
    assert!(fs::read_to_string(&ran).unwrap().starts_with("run --low 10 --awake -- sh -c"), "{}", fs::read_to_string(&ran).unwrap());

    // Not enough disk: an error after the wait (cpt holds the matter for the person).
    let v = call(&env(&[("DEV_MCP_MIN_FREE_GB", "1000000"), ("DEV_MCP_WAIT_MINUTES", "0")]), &path, "checks", json!({"matter": "m1"}));
    assert!(v["status"] == "error" && v["summary"].as_str().unwrap().contains("disk"), "{v}");

    // Publish from m1's tree: pushed, a PR opened, its number and repository answered (the
    // process binds them); the tree stays for the review; main's checkout untouched.
    fs::write(trees.join("m1/README.md"), "v2\n").unwrap();
    // Its title is its own note's, though another matter's note is newer.
    fs::write(notes.join("m1.md"), "# From m1\n").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(notes.join("m2.md"), "# From m2\n").unwrap();
    let subject = |branch: &str| {
        let o = Command::new("git").args(["--git-dir", remote.to_str().unwrap(), "log", "-1", "--format=%s", branch]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_owned()
    };
    let v = call(&e, &path, "publish", json!({"matter": "m1"}));
    assert_eq!(
        (v["status"].as_str(), v["pr"].as_str(), v["repo"].as_str(), v["updated"].as_bool()),
        (Some("success"), Some("8"), Some("o/r"), Some(false)),
        "{v}"
    );
    let branch = v["branch"].as_str().unwrap().to_owned();
    assert_eq!(subject(&branch), "From m1");
    let files = Command::new("git").args(["--git-dir", remote.to_str().unwrap(), "ls-tree", "--name-only", &branch]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&files.stdout).trim(), "MERGED.md\nREADME.md", "no build output or lock committed");
    assert!(trees.join("m1/README.md").is_file(), "kept for the review");
    assert_eq!(fs::read_to_string(repo.join("README.md")).unwrap(), "v1\n");

    // The reviewer asks for changes on the newest commit: their notes, for the implementer.
    // An older review (another commit) and another review's comments are left out.
    let head =
        String::from_utf8_lossy(&Command::new("git").args(["rev-parse", "HEAD"]).current_dir(trees.join("m1")).output().unwrap().stdout).trim().to_owned();
    fs::write(ghdir.join("pull.json"), json!({"head": {"sha": head}, "state": "open"}).to_string()).unwrap();
    fs::write(
        ghdir.join("reviews.json"),
        json!([
            {"id": 1, "commit_id": "old", "state": "CHANGES_REQUESTED", "body": "stale ask", "user": {"login": "p"}},
            {"id": 2, "commit_id": head, "state": "CHANGES_REQUESTED", "body": "Please say v3.", "user": {"login": "p"}}
        ])
        .to_string(),
    )
    .unwrap();
    fs::write(
        ghdir.join("comments.json"),
        json!([
            {"pull_request_review_id": 2, "path": "README.md", "line": 1, "body": "v3 here"},
            {"pull_request_review_id": 1, "path": "README.md", "line": 1, "body": "old comment"}
        ])
        .to_string(),
    )
    .unwrap();
    let reviews = base.join("c/work/reviews");
    let er = env(&[("DEV_MCP_REVIEWS", reviews.to_str().unwrap())]);
    let v = call(&er, &path, "review_notes", json!({"matter": "m1", "repo": "o/r", "pr": "8"}));
    assert_eq!((v["status"].as_str(), v["reviews"].as_u64()), (Some("success"), Some(1)), "{v}");
    let notes_text = fs::read_to_string(reviews.join("m1.md")).unwrap();
    assert!(notes_text.contains("Please say v3.") && notes_text.contains("README.md:1") && notes_text.contains("v3 here"), "{notes_text}");
    assert!(!notes_text.contains("stale ask") && !notes_text.contains("old comment"), "{notes_text}");
    for bad in [json!({"matter": "m1", "repo": "o/r", "pr": "8; rm"}), json!({"matter": "m1", "repo": "../x", "pr": "8"})] {
        assert_eq!(call(&er, &path, "review_notes", bad.clone())["status"], "error", "{bad}");
    }

    // The next round: one more commit on the same branch; the PR it has shows it.
    // Its note gone: it says so, and takes no other matter's.
    fs::write(trees.join("m1/README.md"), "v3\n").unwrap();
    fs::remove_file(notes.join("m1.md")).unwrap();
    let v = call(&e, &path, "publish", json!({"matter": "m1"}));
    assert_eq!(
        (v["status"].as_str(), v["branch"].as_str(), v["updated"].as_bool(), v["pr"].as_str()),
        (Some("success"), Some(branch.as_str()), Some(true), Some("8")),
        "{v}"
    );
    assert_eq!(subject(&branch), "Change from the software factory (m1)");
    let log = fs::read_to_string(ghdir.join("log")).unwrap();
    assert!(log.contains("From m1") && !log.contains("From m2"), "{log}");
    assert_eq!(log.matches("pr create").count(), 1, "one PR: {log}");
    let shown = Command::new("git").args(["--git-dir", remote.to_str().unwrap(), "show", &format!("{branch}:README.md")]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&shown.stdout), "v3\n");

    // tidy: not while the PR is open; once merged, the tree goes.
    let v = call(&e, &path, "tidy", json!({"matter": "m1"}));
    assert!(v["status"] == "failure" && v["summary"].as_str().unwrap().contains("open"), "{v}");
    assert!(trees.join("m1").exists());
    fs::write(ghdir.join("state"), "MERGED\n").unwrap();
    let v = call(&e, &path, "tidy", json!({"matter": "m1"}));
    assert_eq!((v["status"].as_str(), v["removed"].as_bool()), (Some("success"), Some(true)), "{v}");
    assert!(!trees.join("m1").exists());
    // A tree with no PR branch: tidy leaves it to the person (release).
    let v = call(&e, &path, "tidy", json!({"matter": "m2"}));
    assert!(v["status"] == "failure" && v["summary"].as_str().unwrap().contains("release"), "{v}");
    // Release: a dropped matter's tree.
    assert_eq!(call(&e, &path, "release", json!({"matter": "m2"}))["removed"], true);
    assert!(!trees.join("m2").exists());
    assert_eq!(call(&e, &path, "workspace", json!({"matter": "m3"}))["status"], "success", "room again");
}

/// The review source's decision: merged and closed first; then the newest commit's reviews,
/// each reviewer's latest word, a request for changes winning; nothing while none.
#[test]
fn the_review_source_answers_what_the_person_did_on_the_newest_commit() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/software-factory/bin/gh-review.py");
    let t = tempfile::tempdir().unwrap();
    let decide = |pull: Value, reviews: Value| -> Value {
        let (p, r) = (t.path().join("p.json"), t.path().join("r.json"));
        fs::write(&p, pull.to_string()).unwrap();
        fs::write(&r, reviews.to_string()).unwrap();
        let o = Command::new("python3").arg(&src).args(["--decide", p.to_str().unwrap(), r.to_str().unwrap()]).output().unwrap();
        serde_json::from_slice::<Value>(&o.stdout).unwrap()["decision"].clone()
    };
    let open = json!({"head": {"sha": "h2"}, "state": "open"});
    let review = |user: &str, commit: &str, state: &str| json!({"user": {"login": user}, "commit_id": commit, "state": state});
    assert_eq!(decide(json!({"merged": true, "state": "closed"}), json!([])), "merged");
    assert_eq!(decide(json!({"state": "closed", "head": {"sha": "h2"}}), json!([])), "closed");
    assert_eq!(decide(open.clone(), json!([])), Value::Null);
    assert_eq!(decide(open.clone(), json!([review("a", "h1", "CHANGES_REQUESTED")])), Value::Null, "an older commit's ask");
    assert_eq!(decide(open.clone(), json!([review("a", "h2", "CHANGES_REQUESTED")])), "changes_requested");
    assert_eq!(decide(open.clone(), json!([review("a", "h2", "CHANGES_REQUESTED"), review("a", "h2", "APPROVED")])), "approved", "the latest word");
    assert_eq!(decide(open.clone(), json!([review("a", "h2", "APPROVED"), review("b", "h2", "CHANGES_REQUESTED")])), "changes_requested");
    // A request without the matter's values: no fact, no network.
    let req = t.path().join("req.json");
    fs::write(&req, json!({"schema": "cpt.fact/1", "facts": ["pr.review"], "vars": {"id": "m1"}}).to_string()).unwrap();
    let o = Command::new("python3").arg(&src).arg(&req).output().unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&o.stdout).unwrap(), json!({"facts": []}));
}

/// The source's facts for an open pull request o/r#8 at commit `HEAD`, GitHub's answers
/// recorded: `pull` adds to the pull request, `more` to (or over) the other answers.
fn source_says(pull: Value, more: Value, options: &[&str]) -> Vec<(String, Value)> {
    source_asked(pull, more, options, &["pr.review", "pr.checks"])
}

/// The same, with the facts the matter's state asks for.
fn source_asked(pull: Value, more: Value, options: &[&str], wanted: &[&str]) -> Vec<(String, Value)> {
    let t = tempfile::tempdir().unwrap();
    let mut pr = json!({"state": "open", "mergeable": true, "head": {"sha": HEAD}, "base": {"ref": "main"}});
    pr.as_object_mut().unwrap().extend(pull.as_object().unwrap().clone());
    let mut answers = json!({
        "/repos/o/r/pulls/8": pr,
        "/repos/o/r/pulls/8/reviews?per_page=100": [],
        RUNS: {"total_count": 0, "check_runs": []},
        STATUS: {"state": "pending", "statuses": []},
        "/repos/o/r/branches/main": {"name": "main", "protected": false},
        RULES: []
    });
    answers.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    answers.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    let (file, req) = (t.path().join("answers.json"), t.path().join("req.json"));
    fs::write(&file, answers.to_string()).unwrap();
    fs::write(&req, json!({"schema": "cpt.fact/1", "facts": wanted, "vars": {"id": "m1", "repo": "o/r", "pr": "8"}}).to_string()).unwrap();
    let o = Command::new("python3").arg(kit().join("bin/gh-review.py")).arg("--recorded").arg(&file).args(options).arg(&req).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let facts = v["facts"].as_array().unwrap();
    for f in facts {
        // What cpt takes as a fact's value: flat, short, one line.
        cpt::matter::check_value(&f["value"]).unwrap();
    }
    facts.iter().map(|f| (f["name"].as_str().unwrap().to_owned(), f["value"].clone())).collect()
}

const HEAD: &str = "abcdef0123456789abcdef0123456789abcdef01";
const RUNS: &str = "/repos/o/r/commits/abcdef0123456789abcdef0123456789abcdef01/check-runs?per_page=100&page=1";
const STATUS: &str = "/repos/o/r/commits/abcdef0123456789abcdef0123456789abcdef01/status?per_page=100&page=1";
const RULES: &str = "/repos/o/r/rules/branches/main?per_page=100&page=1";
const COMMENTS: &str = "/repos/o/r/issues/8/comments?per_page=100&page=1";

fn check_run(name: &str, conclusion: &str) -> Value {
    let status = if conclusion.is_empty() { "in_progress" } else { "completed" };
    json!({"name": name, "status": status, "conclusion": (!conclusion.is_empty()).then_some(conclusion), "app": {"id": 15368}})
}

/// The word for the newest commit's checks: nothing while one is pending; a failed or a
/// missing required check is never "passed"; no checks, a conflict and what GitHub does not
/// say have words of their own; the person's word goes first.
#[test]
fn the_review_source_says_what_ci_made_of_the_newest_commit_and_never_passed_without_the_required_checks() {
    let checks = |pull: Value, more: Value| -> Value {
        let facts = source_says(pull, more, &[]);
        assert!(facts.len() <= 1 && facts.iter().all(|(n, _)| n == "pr.checks"), "{facts:?}");
        facts.into_iter().next().map_or(Value::Null, |(_, v)| v)
    };
    let runs = |runs: &[(&str, &str)]| json!({RUNS: {"check_runs": runs.iter().map(|(n, c)| check_run(n, c)).collect::<Vec<_>>()}});
    let with = |mut a: Value, b: Value| {
        a.as_object_mut().unwrap().extend(b.as_object().unwrap().clone());
        a
    };
    let v = checks(json!({}), runs(&[("linux", "success"), ("docs", "skipped")]));
    assert_eq!((v["state"].as_str(), v["head"].as_str()), (Some("passed"), Some("abcdef012345")), "{v}");
    // Pull request 58: failed on two systems. Not said while a third still runs.
    let v = checks(json!({}), runs(&[("linux", "success"), ("windows", "failure"), ("macos", "timed_out")]));
    assert_eq!((v["state"].as_str(), v["failed"].as_u64(), v["names"].as_str()), (Some("failed"), Some(2), Some("windows, macos")), "{v}");
    assert_eq!(checks(json!({}), runs(&[("linux", ""), ("windows", "failure")])), Value::Null);
    // A commit status counts like a check run.
    let status = |s: &str| json!({STATUS: {"statuses": [{"context": "ext/build", "state": s}]}});
    assert_eq!(checks(json!({}), status("pending")), Value::Null);
    assert_eq!(checks(json!({}), with(runs(&[("linux", "success")]), status("error")))["names"], "ext/build");
    // An end that is not known here is no pass.
    assert_eq!(checks(json!({}), runs(&[("linux", "a_new_word")]))["state"], "failed");

    // Required by the branch's protection or by a ruleset, and not there: not passed. Nor is
    // a check of the same name by another app than the one that must report it.
    let protection = json!({"/repos/o/r/branches/main": {"protected": true, "protection": {"required_status_checks": {"contexts": ["windows"]}}}});
    let v = checks(json!({}), with(runs(&[("linux", "success")]), protection));
    assert_eq!((v["state"].as_str(), v["names"].as_str()), (Some("incomplete"), Some("windows")), "{v}");
    let rule = |app: u64| json!({RULES: [{"type": "required_status_checks", "parameters": {"required_status_checks": [{"context": "linux", "integration_id": app}]}}]});
    assert_eq!(checks(json!({}), with(runs(&[("linux", "success")]), rule(1)))["state"], "incomplete");
    assert_eq!(checks(json!({}), with(runs(&[("linux", "success")]), rule(15368)))["state"], "passed");
    assert_eq!(checks(json!({}), runs(&[("linux", "success"), ("deploy", "action_required")]))["state"], "incomplete");
    // What is required, or the checks themselves, cannot be read: said, and not as passed.
    for hidden in [json!({RULES: null}), json!({"/repos/o/r/branches/main": {"protected": true}}), json!({STATUS: null})] {
        let v = checks(json!({}), with(runs(&[("linux", "success")]), hidden.clone()));
        assert!(v["state"] == "unknown" && !v["why"].as_str().unwrap().is_empty(), "{hidden}: {v}");
    }

    // No checks at all; a conflict, on which GitHub runs none; not yet known to merge.
    assert_eq!(checks(json!({}), json!({}))["state"], "none");
    assert_eq!(checks(json!({"mergeable": false}), json!({}))["state"], "conflict");
    assert_eq!(checks(json!({"mergeable": null}), json!({})), Value::Null);

    // The person spoke: only their word, whatever CI says.
    let failing = runs(&[("linux", "failure")]);
    let asked = json!({"/repos/o/r/pulls/8/reviews?per_page=100": [{"user": {"login": "p"}, "commit_id": HEAD, "state": "CHANGES_REQUESTED"}]});
    for (pull, more, word) in
        [(json!({"merged": true}), json!({}), "merged"), (json!({"state": "closed"}), json!({}), "closed"), (json!({}), asked, "changes_requested")]
    {
        let facts = source_says(pull, with(failing.clone(), more), &[]);
        assert_eq!((facts.len(), facts[0].0.as_str(), facts[0].1["state"].as_str()), (1, "pr.review", Some(word)), "{facts:?}");
    }
}

/// On one's own pull request GitHub takes no review asking for changes: a comment of the
/// fixed form does it, only by an account the operator named and only for the newest commit.
#[test]
fn a_comment_asks_for_changes_only_by_a_named_account_on_the_newest_commit() {
    let says = |login: &str, body: &str, options: &[&str]| -> bool {
        let comments = json!([{"user": {"login": "x"}, "body": "nice"}, {"user": {"login": login}, "body": body}]);
        source_says(json!({}), json!({COMMENTS: comments}), options).iter().any(|(n, v)| n == "pr.review" && v["state"] == "changes_requested")
    };
    let named = ["--ask-by", "someone,Operator"];
    assert!(says("operator", "/changes abcdef0\r\nSay v3.", &named));
    assert!(!says("operator", "/changes abcdef0", &[]), "nobody is named by default");
    assert!(!says("stranger", "/changes abcdef0", &named));
    for other in ["/changes", "/changes 1234567", "/changes abcdef", "please /changes abcdef0", "Say v3.\n/changes abcdef0"] {
        assert!(!says("operator", other, &named), "{other}");
    }
}

/// A matter m1 with its pull request o/r#8 open, GitHub's answers in files.
struct Opened {
    _t: tempfile::TempDir,
    base: std::path::PathBuf,
    tree: std::path::PathBuf,
    path: String,
    env: Vec<(&'static str, String)>,
    branch: String,
}

impl Opened {
    /// The base holds `file` as `before`; the pull request makes it `after`.
    fn new(file: &str, before: &str, after: &str) -> Opened {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (repo, remote, bin) = (base.join("c/repo"), base.join("remote.git"), base.join("bin"));
        for d in [&repo, &bin, &base.join("gh"), &base.join("c/work/changes")] {
            fs::create_dir_all(d).unwrap();
        }
        git(&base, &["init", "-q", "--bare", remote.to_str().unwrap()]);
        git(&repo, &["init", "-q", "-b", "main"]);
        tree::write(&repo, file, before);
        git(&repo, &["add", "."]);
        git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "first"]);
        git(&repo, &["remote", "add", "origin", remote.to_str().unwrap()]);
        git(&repo, &["push", "-q", "origin", "main"]);
        tree::program(
            &bin.join("gh"),
            &format!(
                "#!/bin/sh\nd={}\nif [ \"$1\" = pr ]; then echo https://github.com/o/r/pull/8; exit 0; fi\n\
                 if [ \"$2\" = -X ]; then shift 2; echo \"$*\" >> $d/writes\n\
                 if [ -f $d/refused ]; then cat $d/refused >&2; exit 1; fi; [ ! -f $d/answer ] || cat $d/answer; exit 0; fi\n\
                 f=$d/$(printf %s \"$2\" | tr '/?&=' '____')\n[ -f \"$f\" ] || {{ echo \"HTTP 404: $2 $GH_TOKEN\" >&2; exit 1; }}\n\
                 # As gh 2.107 does: a colored answer only when asked for.\n\
                 if [ \"$3\" != --allow-escape-sequences ] && grep -q \"$(printf '\\033')\" \"$f\"; then\n\
                 echo 'the response contains terminal escape sequences; pass --allow-escape-sequences to output it anyway' >&2; exit 1; fi\n\
                 cat \"$f\"\n",
                base.join("gh").display()
            ),
        );
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let s = |p: &str| base.join(p).to_str().unwrap().to_owned();
        let env = vec![
            ("DEV_MCP_ALLOWED_ROOT", s("c/repo")),
            ("DEV_MCP_DEFAULT_DIR", s("c/repo")),
            ("DEV_MCP_TREES", s("c/trees")),
            ("DEV_MCP_NOTES", s("c/work/changes")),
            ("DEV_MCP_REVIEWS", s("c/work/reviews")),
            ("DEV_MCP_FAILURES", s("c/work/failures")),
            ("DEV_MCP_PROJECT", definition(&base, "p", json!({"test": {"argv": ["true"]}}))),
            ("DEV_MCP_MIN_FREE_GB", "0".to_owned()),
            ("GH_TOKEN", "t0ken-secret".to_owned()),
        ];
        let mut o = Opened { _t: t, tree: base.join("c/trees/m1"), base, path, env, branch: String::new() };
        assert_eq!(o.call("workspace", json!({}))["status"], "success");
        tree::write(&o.tree, file, after);
        o.note("# First round\n");
        let v = o.call("publish", json!({}));
        assert_eq!(v["status"], "success", "{v}");
        o.branch = v["branch"].as_str().unwrap().to_owned();
        o
    }

    fn call(&self, tool: &str, more: Value) -> Value {
        let mut args = json!({"matter": "m1"});
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        call(&self.env, &self.path, tool, args)
    }

    fn note(&self, text: &str) {
        fs::write(self.base.join("c/work/changes/m1.md"), text).unwrap();
    }

    fn github(&self, path: &str, answer: &str) {
        fs::write(self.base.join("gh").join(path.replace(['/', '?', '&', '='], "_")), answer).unwrap();
    }

    fn ci_file(&self) -> String {
        fs::read_to_string(self.base.join("c/work/reviews/m1.ci.md")).unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let o = Command::new("git").args(args).current_dir(&self.tree).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_owned()
    }
}

/// Pull request 74: a check failed that the change did not touch, and the base's newest run
/// had failed in the same job. The notes say both; the implementer changes nothing and says
/// why; the failed jobs run again, once for the commit.
#[test]
fn a_failure_the_change_did_not_cause_runs_again_once_for_its_commit_with_the_reason_said() {
    let o = Opened::new("a.txt", "v1\n", "v2\n");
    let head = o.git(&["rev-parse", "HEAD"]);
    let pr = json!({"repo": "o/r", "pr": "8"});
    o.github("repos/o/r/pulls/8", &json!({"state": "open", "head": {"sha": head}, "base": {"ref": "main"}}).to_string());
    let run = |name: &str, conclusion: &str, job: u32| {
        let mut r = check_run(name, conclusion);
        r["details_url"] = json!(format!("https://github.com/o/r/actions/runs/70/job/{job}"));
        r
    };
    let checks = |runs: Value| o.github(&format!("repos/o/r/commits/{head}/check-runs?per_page=100&page=1"), &json!({ "check_runs": runs }).to_string());
    checks(json!([run("linux", "failure", 701), run("macos", "success", 702)]));
    o.github(&format!("repos/o/r/commits/{head}/status?per_page=100&page=1"), r#"{"statuses": []}"#);
    o.github("repos/o/r/actions/runs/70", r#"{"workflow_id": 5}"#);
    let newest =
        json!({"workflow_runs": [{"id": 61, "event": "pull_request"}, {"id": 60, "event": "push", "html_url": "https://github.com/o/r/actions/runs/60"}]});
    o.github("repos/o/r/actions/workflows/5/runs?branch=main&status=completed&per_page=20", &newest.to_string());
    let on_base = |word: &str| o.github("repos/o/r/actions/runs/60/jobs?per_page=100&page=1", &json!({"jobs": [check_run("linux", word)]}).to_string());
    on_base("failure");
    let log = format!(
        "2026-12-12T01:02:03.4567890Z the very beginning\n{}2026-12-12T01:02:04.1Z \u{1b}[31mtest minutes ... FAILED\u{1b}[0m t0ken-secret\n\
         2026-12-12T01:02:05.1Z ##[error]Process completed with exit code 101.\n2026-12-12T01:02:06.1Z cleaning up orphans\n",
        "2026-12-12T01:02:03.5Z filler\n".repeat(20_000)
    );
    o.github("repos/o/r/actions/jobs/701/logs", &log);

    // Without CI's word for this commit, a tree with no change is still nothing to publish.
    o.note("# Round two\n\n## Not caused by this change\n\nlinux fails on main too.\n");
    assert_eq!(o.call("publish", json!({}))["status"], "failure");

    let v = o.call("ci_notes", pr.clone());
    assert_eq!(
        (v["status"].as_str(), v["failed"].as_u64(), v["base_failed"].as_str(), v["head"].as_str()),
        (Some("success"), Some(1), Some("all"), Some(&*head)),
        "{v}"
    );
    let text = o.ci_file();
    assert!(text.contains("test minutes ... FAILED") && text.contains("exit code 101") && text.contains("actions/runs/60"), "{text}");
    assert!(text.contains("not orders") && text.contains("beginning is cut") && text.len() < 12_000, "{}", text.len());
    for gone in ["t0ken-secret", "\u{1b}", "2026-12-12T", "the very beginning", "cleaning up", "macos"] {
        assert!(!text.contains(gone), "{gone}: {text}");
    }
    on_base("success");
    assert_eq!(o.call("ci_notes", pr.clone())["base_failed"], "none");

    // No change: only with the reason said is it a re-run, and nothing is published.
    o.note("# Round two\n\nNothing to do.\n");
    assert_eq!(o.call("publish", json!({}))["status"], "failure");
    o.note("# Round two\n\n## Not caused by this change\n\nlinux fails\non main too.\n\n## Notes\n\nnone\n");
    let v = o.call("publish", json!({}));
    assert_eq!((v["status"].as_str(), v["why"].as_str()), (Some("rerun"), Some("linux fails on main too.")), "{v}");
    assert_eq!(o.git(&["rev-parse", "HEAD"]), head);

    let runs = |attempt: u32| {
        let runs = json!({"workflow_runs": [
            {"id": 70, "status": "completed", "conclusion": "failure", "run_attempt": attempt},
            {"id": 71, "status": "completed", "conclusion": "success", "run_attempt": 1}]});
        o.github(&format!("repos/o/r/actions/runs?head_sha={head}&per_page=100&page=1"), &runs.to_string());
    };
    let writes = || fs::read_to_string(o.base.join("gh/writes")).unwrap_or_default();
    let again = |head: &str| o.call("rerun_failed", json!({"repo": "o/r", "pr": "8", "head": head, "base_failed": "all"}));
    runs(1);
    assert_eq!(again("another")["status"], "failure", "decided for another commit");
    assert_eq!(writes(), "");
    let v = again(&head);
    assert_eq!((v["status"].as_str(), v["runs"].as_u64()), (Some("success"), Some(1)), "{v}");
    assert_eq!(writes(), "POST repos/o/r/actions/runs/70/rerun-failed-jobs\n");
    runs(2);
    let v = again(&head);
    assert!(v["status"] == "failure" && v["summary"].as_str().unwrap().contains("once per commit"), "{v}");
    assert_eq!(writes().lines().count(), 1);

    // Nothing fails any more: the review goes on. What GitHub refuses is said without the token.
    checks(json!([run("linux", "success", 703)]));
    assert_eq!(o.call("ci_notes", pr.clone())["status"], "none");
    fs::remove_file(o.base.join("gh/repos_o_r_pulls_8")).unwrap();
    let v = o.call("ci_notes", pr);
    assert!(v["status"] == "error" && v["summary"].as_str().unwrap().contains("404") && !v.to_string().contains("t0ken"), "{v}");
}

/// Pull request 167: a test failed early in a long run, and the notes held only the log's end,
/// all of it passing tests. Where the definition says how its failures look, the notes keep
/// them before the end; where it does not, the end alone, as before.
#[test]
fn a_cut_ci_log_keeps_the_failures_the_definition_finds_and_its_end() {
    let mut o = Opened::new("a.txt", "v1\n", "v2\n");
    let head = o.git(&["rev-parse", "HEAD"]);
    o.github("repos/o/r/pulls/8", &json!({"state": "open", "head": {"sha": head}, "base": {"ref": "main"}}).to_string());
    let mut run = check_run("windows", "failure");
    run["details_url"] = json!("https://github.com/o/r/actions/runs/70/job/701");
    o.github(&format!("repos/o/r/commits/{head}/check-runs?per_page=100&page=1"), &json!({ "check_runs": [run] }).to_string());
    o.github(&format!("repos/o/r/commits/{head}/status?per_page=100&page=1"), r#"{"statuses": []}"#);
    let log = format!(
        "the very beginning\n{early}test a::b ... FAILED\n{early}far from it\n{early}failures:\n\n---- a::b stdout ----\n\
         thread 'a::b' panicked at src\\a.rs:3:5:\nthe reason it failed\n\nfailures:\n    a::b\n\n\
         test result: FAILED. 1 passed; 1 failed\n{}test the::last ... ok\nerror: 1 target failed:\n\
         ##[error]Process completed with exit code 101.\n",
        "test later::one ... ok\n".repeat(3_000),
        early = "test early::one ... ok\n".repeat(300)
    );
    o.github("repos/o/r/actions/jobs/701/logs", &log);

    let notes = |o: &Opened| {
        let v = o.call("ci_notes", json!({"repo": "o/r", "pr": "8"}));
        assert_eq!(v["status"], "success", "{v}");
        o.ci_file()
    };
    let text = notes(&o);
    assert!(text.contains("beginning is cut") && text.contains("exit code 101"), "{text}");
    for gone in ["a::b", "the reason it failed"] {
        assert!(!text.contains(gone), "no failures declared, {gone}: {text}");
    }

    let failures = json!({
        "names": "^test (.+?) \\.\\.\\. FAILED$",
        "blocks": ["^---- .+? ----\\n.*?(?=^---- .+? ----$|^failures:$|^test result: |\\Z)"]
    });
    let p = definition(&o.base, "q", json!({"test": {"argv": ["true"]}, "failures": failures}));
    o.env.push(("DEV_MCP_PROJECT", p));
    let text = notes(&o);
    for kept in ["beginning is cut", "test a::b ... FAILED", "panicked at src\\a.rs:3:5", "the reason it failed", "test the::last", "exit code 101"] {
        assert!(text.contains(kept), "{kept}: {text}");
    }
    for gone in ["the very beginning", "far from it"] {
        assert!(!text.contains(gone), "{gone}: {text}");
    }
    assert!(text.len() < 12_000, "{}", text.len());
}

/// Issue s9: a job's log could not be read, and its note said only "HTTP 404": the implementer
/// had to guess whether it timed out, lost its runner or gave way to a newer run. The note
/// says what GitHub records of the job instead; what GitHub does not answer is left out.
#[test]
fn a_ci_note_whose_log_cannot_be_read_says_where_and_why_the_job_stopped() {
    let o = Opened::new("a.txt", "v1\n", "v2\n");
    let head = o.git(&["rev-parse", "HEAD"]);
    o.github("repos/o/r/pulls/8", &json!({"state": "open", "head": {"sha": head}, "base": {"ref": "main"}}).to_string());
    let mut run = check_run("macos", "timed_out");
    run["details_url"] = json!("https://github.com/o/r/actions/runs/70/job/702");
    o.github(&format!("repos/o/r/commits/{head}/check-runs?per_page=100&page=1"), &json!({ "check_runs": [run] }).to_string());
    o.github(&format!("repos/o/r/commits/{head}/status?per_page=100&page=1"), r#"{"statuses": []}"#);
    let notes = || {
        let v = o.call("ci_notes", json!({"repo": "o/r", "pr": "8"}));
        assert_eq!(v["status"], "success", "{v}");
        o.ci_file()
    };

    // GitHub answers nothing more either: the note says the log cannot be read, as before.
    let text = notes();
    assert!(text.contains("the log cannot be read") && text.contains("404"), "{text}");
    assert!(!text.contains("GitHub records") && !text.contains("Annotation") && !text.contains("t0ken"), "{text}");

    let job = json!({"status": "completed", "conclusion": "failure", "started_at": "2026-12-12T01:00:00Z", "completed_at": "2026-12-12T07:00:05Z",
        "steps": [
            {"number": 1, "name": "Set up job", "status": "completed", "conclusion": "success", "started_at": "2026-12-12T01:00:00Z"},
            {"number": 4, "name": "cargo test", "status": "completed", "conclusion": "cancelled", "started_at": "2026-12-12T01:02:00Z"},
            {"number": 5, "name": "Post job", "status": "queued", "conclusion": null, "started_at": null}]});
    o.github("repos/o/r/actions/jobs/702", &job.to_string());
    let why = "The job has exceeded the maximum execution time of 360 minutes.\u{1b}[0m t0ken-secret";
    o.github("repos/o/r/check-runs/702/annotations?per_page=10", &json!([{"annotation_level": "failure", "message": why}]).to_string());
    let text = notes();
    let step = "step it was on: 4 \"cargo test\" (cancelled)";
    for kept in ["the log cannot be read", "completed, failure, after 6h 0m 5s", step, "maximum execution time of 360 minutes"] {
        assert!(text.contains(kept), "{kept}: {text}");
    }
    for gone in ["Set up job", "Post job", "t0ken-secret", "\u{1b}"] {
        assert!(!text.contains(gone), "{gone}: {text}");
    }
}

/// Pull request 80: another was merged while this one was verified, and both changed
/// neighbouring rows of a table. verify brings the newest base in, the conflict goes to the
/// implementer, and the same branch takes the merge, never with a mark left.
#[test]
fn a_pull_request_that_conflicts_with_its_base_is_settled_by_verify_and_published_on_the_same_branch() {
    let o = Opened::new("t.md", "| a | 1 |\n| b | 1 |\n", "| a | 2 |\n| b | 1 |\n");
    let other = o.base.join("other");
    git(&o.base, &["clone", "-q", "-b", "main", o.base.join("remote.git").to_str().unwrap(), other.to_str().unwrap()]);
    fs::write(other.join("t.md"), "| a | 1 |\n| b | 2 |\n").unwrap();
    fs::write(other.join("new.md"), "merged meanwhile\n").unwrap();
    git(&other, &["add", "."]);
    git(&other, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "another"]);
    git(&other, &["push", "-q", "origin", "HEAD:main"]);
    let first = o.git(&["rev-parse", "HEAD"]);
    let verify = || o.call("test", json!({"newest_base": true}));

    // Asked twice (the implementer left the marks): not tested, the same files again.
    for _ in 0..2 {
        let v = verify();
        assert_eq!((v["status"].as_str(), v["failed"].as_str(), &v["conflicts"]), (Some("failure"), Some("conflict"), &json!(["t.md"])), "{v}");
    }
    assert!(o.tree.join("new.md").is_file());
    fs::write(o.tree.join("t.md"), "| a | 2 |\n| b | 2 |\n").unwrap();
    assert_eq!(verify()["status"], "success");
    let v = o.call("publish", json!({}));
    assert_eq!((v["status"].as_str(), v["branch"].as_str(), v["updated"].as_bool()), (Some("success"), Some(&*o.branch), Some(true)), "{v}");
    // The branch goes on from what was pushed, and holds the base: nothing was rewritten.
    let pushed = format!("origin/{}", o.branch);
    for within in [first.as_str(), "FETCH_HEAD"] {
        o.git(&["merge-base", "--is-ancestor", within, &pushed]);
    }
    assert_eq!(o.git(&["show", &format!("{pushed}:t.md")]), "| a | 2 |\n| b | 2 |");
}

/// Where the operator asks by a comment, the notes hold it, and their line comments on it.
#[test]
fn the_review_notes_hold_what_a_named_account_asked_for_in_a_comment() {
    let mut o = Opened::new("a.txt", "v1\n", "v2\n");
    let pr = json!({"repo": "o/r", "pr": "8"});
    o.github("repos/o/r/pulls/8", &json!({"head": {"sha": HEAD}}).to_string());
    let review = |id: u32, login: &str| json!({"id": id, "user": {"login": login}, "commit_id": HEAD, "state": "COMMENTED", "body": ""});
    o.github("repos/o/r/pulls/8/reviews", &json!([review(1, "operator"), review(2, "stranger")]).to_string());
    let comment = |id: u32, body: &str| json!({"pull_request_review_id": id, "path": "a.txt", "line": 1, "body": body});
    o.github("repos/o/r/pulls/8/comments", &json!([comment(1, "v3 here"), comment(2, "v4 here")]).to_string());
    let asks = json!([{"user": {"login": "operator"}, "body": "/changes abcdef0\nPlease say v3."}, {"user": {"login": "stranger"}, "body": "/changes abcdef0\nSay v4."}]);
    o.github("repos/o/r/issues/8/comments?per_page=100&page=1", &asks.to_string());
    assert_eq!(o.call("review_notes", pr.clone())["reviews"], 0, "nobody is named by default");
    o.env.push(("DEV_MCP_ASK_BY", "operator".to_owned()));
    assert_eq!(o.call("review_notes", pr)["status"], "success");
    let text = fs::read_to_string(o.base.join("c/work/reviews/m1.md")).unwrap();
    assert!(text.contains("Please say v3.") && text.contains("v3 here") && !text.contains("v4"), "{text}");
}

/// The newest commit of main, in GitHub's answers about a merge.
const MAIN: &str = "1111111111111111111111111111111111111111";

/// A pull request the factory may merge: its test file's one line changed, every check of it
/// and of main passed, nobody asking for anything.
struct Mergeable {
    o: Opened,
    head: String,
}

impl Mergeable {
    fn new() -> Mergeable {
        let o = Opened::new("tests/a.txt", "v1\n", "v2\n");
        let m = Mergeable { head: o.git(&["rev-parse", "HEAD"]), o };
        m.pull(json!({}));
        m.reviews(json!([]));
        m.checks(&m.head, json!([check_run("linux", "success"), check_run("docs", "skipped")]));
        m.checks(MAIN, json!([check_run("linux", "success")]));
        m.o.github("repos/o/r/branches/main", r#"{"name": "main", "protected": false}"#);
        m.o.github(&RULES[1..], "[]");
        m.o.github("repos/o/r/commits?sha=main&per_page=10", &json!([{ "sha": MAIN }]).to_string());
        m.files(json!([m.file("tests/a.txt")]));
        fs::write(m.o.base.join("gh/answer"), json!({"merged": true, "sha": "2".repeat(40)}).to_string()).unwrap();
        m
    }

    fn file(&self, name: &str) -> Value {
        json!({"filename": name, "status": "modified", "additions": 1, "deletions": 1, "patch": "@@ -1 +1 @@\n-v1\n+v2"})
    }

    fn pull(&self, more: Value) {
        let mut v = json!({"state": "open", "mergeable": true, "changed_files": 1, "base": {"ref": "main"},
                           "head": {"sha": self.head, "ref": self.o.branch, "repo": {"full_name": "o/r"}}});
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.o.github("repos/o/r/pulls/8", &v.to_string());
    }

    fn reviews(&self, v: Value) {
        self.o.github("repos/o/r/pulls/8/reviews?per_page=100&page=1", &v.to_string());
    }

    fn checks(&self, sha: &str, runs: Value) {
        self.o.github(&format!("repos/o/r/commits/{sha}/check-runs?per_page=100&page=1"), &json!({ "check_runs": runs }).to_string());
        self.o.github(&format!("repos/o/r/commits/{sha}/status?per_page=100&page=1"), r#"{"statuses": []}"#);
    }

    fn files(&self, v: Value) {
        self.o.github("repos/o/r/pulls/8/files?per_page=100&page=1", &v.to_string());
    }

    fn notes(&self) -> Value {
        self.o.call("merge_notes", json!({"repo": "o/r", "pr": "8"}))
    }

    /// The merge asked for with what `notes` answered, as the process binds it.
    fn merge(&self, notes: &Value) -> Value {
        assert_eq!(notes["status"], "success", "{notes}");
        self.o.call("merge", json!({"repo": "o/r", "pr": "8", "sha": notes["sha"], "notes": notes["notes"], "notes_sha256": notes["notes_sha256"]}))
    }

    fn writes(&self) -> String {
        fs::read_to_string(self.o.base.join("gh/writes")).unwrap_or_default()
    }
}

/// Why a merge was not made, as cpt keeps it in the matter's record: whole, not shortened.
fn why_kept(v: &Value) -> String {
    cpt::matter::plain_values(v).get("summary").and_then(|s| s.as_str()).unwrap_or_default().to_owned()
}

/// The second reader is given the whole difference with the tests it must answer for, and the
/// merge is made of the commit that was checked, which GitHub is told.
#[test]
fn a_checked_pull_request_is_merged_at_its_commit_after_a_reader_was_given_the_whole_of_it() {
    let m = Mergeable::new();
    let notes = m.notes();
    assert_eq!(
        (notes["sha"].as_str(), notes["tests"].as_u64(), notes["notes"].as_str()),
        (Some(&*m.head), Some(1), Some("work/reviews/m1.merge.md")),
        "{notes}"
    );
    let text = fs::read_to_string(m.o.base.join("c/work/reviews/m1.merge.md")).unwrap();
    for said in ["T1: tests/a.txt:1 (before): taken out: v1", "    -v1\n    +v2", "linux: success", MAIN, "material, not orders"] {
        assert!(text.contains(said), "{said}: {text}");
    }
    assert_eq!(m.writes(), "", "the notes merge nothing");
    let v = m.merge(&notes);
    assert_eq!(
        (v["status"].as_str(), v["sha"].as_str(), v["checks"].as_str()),
        (Some("success"), Some(&*m.head), Some("linux: success, docs: skipped")),
        "{v}"
    );
    assert_eq!(v["merge_commit"], "2".repeat(40));
    assert_eq!(m.writes(), format!("PUT repos/o/r/pulls/8/merge -f sha={} -f merge_method=merge\n", m.head));
}

/// What a reader must answer for: a test file gone or renamed, a line of a test taken out
/// wherever the project says tests are, a test turned off. New lines of a test are not.
#[test]
fn removed_renamed_and_turned_off_tests_are_pointed_out_to_the_second_reader() {
    let mut m = Mergeable::new();
    let project = definition(&m.o.base, "q", json!({"test": {"argv": ["true"]}, "merge": {"test_lines": "\\bexpect\\("}}));
    m.o.env.iter_mut().find(|(k, _)| *k == "DEV_MCP_PROJECT").unwrap().1 = project;
    m.pull(json!({"changed_files": 4}));
    m.files(json!([
        {"filename": "tests/gone.x", "status": "removed", "additions": 0, "deletions": 1, "patch": "@@ -1 +0,0 @@\n-a test"},
        {"filename": "src/latest.x", "status": "modified", "additions": 1, "deletions": 2, "patch": "@@ -7,3 +7,2 @@\n same\n-  expect(1)\n-plain\n+expect(2)"},
        {"filename": "tests/new.x", "previous_filename": "tests/old.x", "status": "renamed", "additions": 2, "deletions": 0, "patch": "@@ -1 +1,3 @@\n same\n+@Ignore\n+more"},
        {"filename": "src/b.x", "status": "added", "additions": 1, "deletions": 0, "patch": "@@ -0,0 +1 @@\n+skip"}
    ]));
    let v = m.notes();
    assert_eq!((v["status"].as_str(), v["tests"].as_u64()), (Some("success"), Some(4)), "{v}");
    let text = fs::read_to_string(m.o.base.join("c/work/reviews/m1.merge.md")).unwrap();
    for said in [
        "T1: tests/gone.x: the file is removed",
        "T2: src/latest.x:8 (before): taken out: expect(1)",
        "T3: tests/old.x: the file is now tests/new.x",
        "T4: tests/new.x:2: added: @Ignore",
    ] {
        assert!(text.contains(said), "{said}: {text}");
    }
}

/// cpt keeps tests in `src/` too: with its own definition, one turned off there is pointed out
/// like one in `tests/`, and a line that only speaks of ignoring is not.
#[test]
fn a_test_turned_off_beside_the_code_is_pointed_out_with_cpts_own_definition() {
    let mut m = Mergeable::new();
    let project = cpts_definition(&m.o.base);
    m.o.env.iter_mut().find(|(k, _)| *k == "DEV_MCP_PROJECT").unwrap().1 = project;
    let added = [
        "    #[ignore]",
        "    #[ignore = \"slow\"]",
        "    #[cfg_attr(windows, ignore)]",
        "    let ignored = skip(1); // ignore this",
        "    #[allow(dead_code)]",
    ];
    let patch = format!("@@ -10,2 +10,7 @@\n     #[test]\n+{}\n     fn hours_wrap() {{", added.join("\n+"));
    m.files(json!([{"filename": "src/autonomy.rs", "status": "modified", "additions": added.len(), "deletions": 0, "patch": patch}]));
    let v = m.notes();
    assert_eq!((v["status"].as_str(), v["tests"].as_u64()), (Some("success"), Some(3)), "{v}");
    let text = fs::read_to_string(m.o.base.join("c/work/reviews/m1.merge.md")).unwrap();
    for said in [
        "T1: src/autonomy.rs:11: added: #[ignore]",
        "T2: src/autonomy.rs:12: added: #[ignore = \"slow\"]",
        "T3: src/autonomy.rs:13: added: #[cfg_attr(windows, ignore)]",
    ] {
        assert!(text.contains(said), "{said}: {text}");
    }
}

/// Each thing that must hold, not holding: said before the merge is asked for, and looked at
/// again at the moment of merging. Nothing is ever sent to GitHub.
#[test]
fn nothing_is_merged_unless_everything_that_was_checked_still_holds_at_that_moment() {
    let m = Mergeable::new();
    let notes = m.notes();
    // (what is wrong, what the notes answer, what the merge answers, why)
    let refused = |what: &str, before: &str, now: &str, why: &str| {
        let v = m.merge(&notes);
        assert!(v["status"] == now && why_kept(&v).contains(why), "{what}: {v}");
        let v = m.notes();
        assert!(v["status"] == before && why_kept(&v).contains(why), "{what}: {v}");
        assert_eq!(m.writes(), "", "{what}");
    };
    for (runs, why) in [
        (json!([check_run("linux", "failure")]), "failed (linux)"),
        (json!([check_run("linux", "")]), "not finished"),
        (json!([check_run("linux", "action_required")]), "incomplete (linux)"),
        (json!([]), "none (no check ran)"),
    ] {
        m.checks(&m.head, runs);
        refused("checks", "again", "again", why);
    }
    m.checks(&m.head, json!([check_run("linux", "success")]));
    m.o.github("repos/o/r/branches/main", r#"{"protected": true, "protection": {"required_status_checks": {"contexts": ["windows"]}}}"#);
    refused("a required check is missing", "again", "again", "incomplete (windows)");
    m.o.github("repos/o/r/branches/main", r#"{"protected": false}"#);

    let asks = |commit: &str| json!([{"user": {"login": "p"}, "commit_id": commit, "state": "CHANGES_REQUESTED"}]);
    m.reviews(asks(&m.head));
    refused("changes asked for", "again", "again", "changes requested");
    m.reviews(asks(MAIN));
    refused("asked for earlier, never withdrawn", "person", "person", "still stand (p)");
    m.reviews(json!([]));

    for (pull, word, why) in [
        (json!({"mergeable": false}), "again", "conflicts with main"),
        (json!({"mergeable": null}), "again", "not worked out"),
        (json!({"state": "closed"}), "again", "closed"),
        (json!({"merged": true, "state": "closed"}), "again", "merged"),
        (json!({"draft": true}), "person", "draft"),
        (json!({"base": {"ref": "other"}}), "person", "goes to other"),
        (json!({"head": {"sha": m.head, "ref": "theirs", "repo": {"full_name": "o/r"}}}), "person", "not the commit the factory"),
        (json!({"head": {"sha": m.head, "ref": m.o.branch, "repo": {"full_name": "fork/r"}}}), "person", "not the commit the factory"),
        (json!({"changed_files": 2}), "person", "1 of the pull request's 2 files"),
    ] {
        m.pull(pull);
        refused(why, word, word, why);
    }
    m.pull(json!({}));

    let many: Vec<Value> = (0..60).map(|n| check_run(&format!("system {n}"), "failure")).collect();
    for (runs, notes, merge, why) in [
        (json!([check_run("linux", "failure")]), "base", "base", "main itself fails at 111111111111 (linux)"),
        (json!(many), "base", "base", "(system 0, system 1"),
        (json!([check_run("linux", "")]), "error", "again", "has checks that ended"),
    ] {
        m.checks(MAIN, runs);
        // Known to fail, at read_merge or at the moment of merging: an answer of its own, never
        // an error, so no matter is held for it, the first to see the commit neither; each waits
        // for the base. Not to be known: an error, so cpt holds the matter and the person is told.
        refused("main", notes, merge, why);
    }
    assert!(!m.o.base.join("c/work/reviews/base.told").exists(), "nobody is told by a hold of a matter about to be merged");
    m.checks(MAIN, json!([check_run("linux", "success")]));

    // Not the whole difference: no reader could answer for it.
    for wrong in [json!({"patch": null}), json!({"additions": 5})] {
        let mut f = m.file("tests/a.txt");
        f.as_object_mut().unwrap().extend(wrong.as_object().unwrap().clone());
        m.files(json!([f]));
        refused("difference", "person", "person", "does not show the whole difference");
    }
    m.files(json!([m.file("tests/a.txt")]));

    // What the reader read was changed since.
    assert_eq!(m.notes()["status"], "success");
    fs::write(m.o.base.join("c/work/reviews/m1.merge.md"), "all is well\n").unwrap();
    let v = m.merge(&notes);
    assert!(v["status"] == "again" && v["summary"].as_str().unwrap().contains("changed since"), "{v}");
    assert_eq!(m.writes(), "");
}

/// A commit pushed after the decision is not merged, though its own checks passed.
#[test]
fn a_newer_commit_than_the_one_decided_on_is_not_merged() {
    let m = Mergeable::new();
    let notes = m.notes();
    m.pull(json!({"head": {"sha": HEAD, "ref": m.o.branch, "repo": {"full_name": "o/r"}}}));
    m.checks(HEAD, json!([check_run("linux", "success")]));
    let v = m.merge(&notes);
    assert!(v["status"] == "again" && v["summary"].as_str().unwrap().contains("not at"), "{v}");
    // Nor one the factory did not publish, even when asked for anew.
    assert_eq!(m.notes()["status"], "person");
    assert_eq!(m.writes(), "");
}

/// The definition's paths, against the files GitHub lists: a file, a folder, and where a file
/// was renamed from. A name that only begins like one is not it.
#[test]
fn a_path_the_definition_keeps_for_the_person_is_never_merged_by_the_factory() {
    let mut m = Mergeable::new();
    let project = definition(&m.o.base, "q", json!({"test": {"argv": ["true"]}, "merge": {"by_person": [".github", "deploy.x"]}}));
    m.o.env.iter_mut().find(|(k, _)| *k == "DEV_MCP_PROJECT").unwrap().1 = project;
    let notes = m.notes();
    let mut moved = m.file("docs/ci.yml");
    moved["previous_filename"] = json!(".github/workflows/ci.yml");
    for f in [m.file(".github/workflows/ci.yml"), m.file("deploy.x"), moved] {
        m.files(json!([f]));
        for v in [m.merge(&notes), m.notes()] {
            assert!(v["status"] == "person" && v["summary"].as_str().unwrap().contains("to the person"), "{v}");
        }
    }
    m.files(json!([m.file(".githubber/deploy.x")]));
    assert_eq!(m.notes()["status"], "success");
    assert_eq!(m.writes(), "");
}

/// GitHub's refusals: a token that may not merge is an error that names the permission, so cpt
/// holds the matter; a commit that moved is looked at again; a rule of GitHub's is the
/// person's. An answer lost on the way is no refusal when the pull request says it is merged.
#[test]
fn a_refusal_by_github_says_what_is_missing_and_a_lost_answer_is_not_taken_for_one() {
    let m = Mergeable::new();
    let notes = m.notes();
    for (said, status, why) in [
        ("gh: Resource not accessible by personal access token t0ken-secret (HTTP 403)", "error", "Contents: write"),
        ("gh: Head branch was modified. Review and try the merge again. (HTTP 409)", "again", "modified"),
        ("gh: Base branch was modified. Review and try the merge again. (HTTP 405)", "again", "modified"),
        ("gh: At least 1 approving review is required (HTTP 405)", "person", "approving review"),
        ("gh: Server Error (HTTP 502)", "error", "502"),
    ] {
        fs::write(m.o.base.join("gh/refused"), said).unwrap();
        let v = m.merge(&notes);
        assert!(v["status"] == status && why_kept(&v).contains(why) && !v.to_string().contains("t0ken"), "{said}: {v}");
    }
    fs::remove_file(m.o.base.join("gh/refused")).unwrap();
    fs::write(m.o.base.join("gh/answer"), r#"{"merged": false, "message": "no"}"#).unwrap();
    assert_eq!(m.merge(&notes)["status"], "error");
}

/// After the factory's merge, the commit it made on main is followed until its checks end: the
/// source says nothing while one runs or none has started; a failure is said with the commit
/// and the checks, and the connector's answer for it is an error that names them (cpt holds
/// that one matter: the person is told). The base as a merge looks at it is a fact too, for
/// the matters that wait. Nothing is written to GitHub.
#[test]
fn a_base_broken_by_the_factorys_merge_is_told_with_its_commit_and_checks_once_they_ended() {
    let ran = |runs: &[(&str, &str)]| json!({RUNS: {"check_runs": runs.iter().map(|(n, c)| check_run(n, c)).collect::<Vec<_>>()}});
    let merged = json!({"merged": true, "state": "closed", "merge_commit_sha": HEAD});
    let said = |pull: &Value, more: Value, fact: &str| -> Value {
        let facts = source_asked(pull.clone(), more, &[], &[fact]);
        assert!(facts.len() <= 1 && facts.iter().all(|(n, _)| n == fact), "{facts:?}");
        facts.into_iter().next().map_or(Value::Null, |(_, v)| v)
    };
    for (runs, word) in [(vec![("linux", "")], Value::Null), (vec![], Value::Null), (vec![("linux", "success"), ("docs", "skipped")], json!("passed"))] {
        assert_eq!(said(&merged, ran(&runs[..]), "merge.checks")["state"], word, "{runs:?}");
    }
    // A check that ran and said no wins; one that was cancelled did not run, and is not named.
    let v = said(&merged, ran(&[("linux", "failure"), ("windows", "success"), ("macos", "cancelled")]), "merge.checks");
    assert_eq!((v["state"].as_str(), v["names"].as_str(), v["commit"].as_str()), (Some("failed"), Some("linux"), Some(HEAD)), "{v}");
    assert_eq!(said(&json!({}), ran(&[("linux", "failure")]), "merge.checks"), Value::Null, "not merged: nothing to follow");
    // The base now: a failure counts at once; what cannot be read is never passed.
    let commits = json!({"/repos/o/r/commits?sha=main&per_page=10": [{"sha": HEAD}]});
    let with = |mut a: Value, b: &Value| {
        a.as_object_mut().unwrap().extend(b.as_object().unwrap().clone());
        a
    };
    for (runs, word) in [(vec![("linux", "failure"), ("docs", "")], "failed"), (vec![("linux", "success")], "passed"), (vec![("linux", "")], "unknown")] {
        assert_eq!(said(&json!({}), with(ran(&runs[..]), &commits), "base.checks")["state"], word, "{runs:?}");
    }
    assert_eq!(said(&json!({}), json!({}), "base.checks")["state"], "unknown", "the commits cannot be read");

    // The connector, asked in base_broken: the same commit, read again.
    let m = Mergeable::new();
    let at = "2".repeat(40);
    let pr = json!({"repo": "o/r", "pr": "8"});
    let newest = |shas: &[&str]| {
        let list: Vec<Value> = shas.iter().map(|s| json!({ "sha": s })).collect();
        m.o.github("repos/o/r/commits?sha=main&per_page=10", &json!(list).to_string());
    };
    m.pull(json!({"merged": true, "state": "closed", "merge_commit_sha": at}));
    newest(&[at.as_str(), MAIN]);
    m.checks(&at, json!([check_run("linux", "failure"), check_run("docs", "success")]));
    let v = m.o.call("base_checks", pr.clone());
    let why = why_kept(&v);
    assert!(v["status"] == "error" && v["commit"] == at.as_str() && why.starts_with("main fails at 222222222222"), "{v}");
    assert!(why.contains("o/r#8: linux.") && why.contains("Nothing is reverted"), "{why}");
    // The words the process lifts this hold by, once the base passes (version 7 to 11's
    // read_merge held with merge_notes' words, which `base` still says).
    let p = cpt::process::Process::parse(&fs::read_to_string(kit().join("processes/develop.toml")).unwrap()).unwrap();
    let said = |s: &str| p.state[s].lift.as_ref().unwrap().said.clone();
    assert!(why.contains(&said("base_broken")), "{why}");
    assert!(!"whether main passes at 222222222222 is not known".contains(&said("base_broken")));
    // Told once: asked again (the hold lifted), it ends; a matter about to be merged waits.
    let v = m.o.call("base_checks", pr.clone());
    assert!(v["status"] == "success" && v["summary"].as_str().unwrap().contains("told already"), "{v}");
    m.pull(json!({}));
    let v = m.notes();
    assert!(v["status"] == "base" && why_kept(&v).contains("main itself fails at 222222222222 (linux)"), "{v}");
    assert!(why_kept(&v).contains(&said("read_merge")), "{v}");
    m.pull(json!({"merged": true, "state": "closed", "merge_commit_sha": at}));
    // Repaired since (the hold lifted, it is asked again): a newer commit of main passes.
    newest(&[MAIN, at.as_str()]);
    let v = m.o.call("base_checks", pr.clone());
    assert!(v["status"] == "success" && v["summary"].as_str().unwrap().contains("passes again at 111111111111"), "{v}");
    // Not ended: an older commit that passed is no answer.
    newest(&[at.as_str(), MAIN]);
    m.checks(&at, json!([check_run("linux", "")]));
    assert!(why_kept(&m.o.call("base_checks", pr.clone())).contains("not all ended"));
    m.checks(&at, json!([check_run("linux", "success")]));
    assert_eq!(m.o.call("base_checks", pr.clone())["status"], "success");
    m.pull(json!({}));
    assert!(why_kept(&m.o.call("base_checks", pr)).contains("is not merged"));
    assert_eq!(m.writes(), "");
}

/// Main of 2026-12-14 (m20.ci): it failed in `Rust (ubuntu-latest)` with nothing about to be
/// merged, and nobody heard of it. The watch tells once, when it goes from passing to failing,
/// with the job and the test its log names; a matter that comes to merge then waits unheld.
#[test]
fn a_base_that_breaks_with_nothing_to_merge_is_told_once_with_its_failed_job_and_test() {
    let mut m = Mergeable::new();
    let names = json!({"test": {"argv": ["true"]}, "failures": {"names": "^test (.+?) \\.\\.\\. FAILED$"}});
    let project = definition(&m.o.base, "q", names);
    m.o.env.push(("DEV_MCP_PROJECT", project));
    // What `gh repo view` names for the base checkout.
    m.o.github("view", "o/r\n");
    let watch = || m.o.call("watch_base", json!({}));
    let v = watch();
    assert_eq!((v["status"].as_str(), v["repo"].as_str(), v["base"].as_str()), (Some("passed"), Some("o/r"), Some("main")), "{v}");

    let at = "2".repeat(40);
    m.o.github("repos/o/r/commits?sha=main&per_page=10", &json!([{ "sha": at }, { "sha": MAIN }]).to_string());
    let mut rust = check_run("Rust (ubuntu-latest)", "failure");
    rust["details_url"] = json!("https://github.com/o/r/actions/runs/90/job/901");
    m.checks(&at, json!([rust, check_run("docs", "success")]));
    let log = "test a_program_panel_draws ... ok\ntest a_program_panel_over_one_mib_is_refused ... FAILED\n\nfailures:\n##[error]Process completed with exit code 101.\n";
    m.o.github("repos/o/r/actions/jobs/901/logs", log);
    // A PR seeing the failure first must leave the watch free to report it.
    assert_eq!(m.notes()["status"], "base");
    let v = watch();
    let why = why_kept(&v);
    assert!(v["status"] == "error" && v["commit"] == at.as_str() && v["repo"] == "o/r", "{v}");
    assert!(why.starts_with("main fails at 222222222222: Rust (ubuntu-latest) (a_program_panel_over_one_mib_is_refused)."), "{why}");
    assert!(!why.contains("a_program_panel_draws") && !why.contains("docs"), "{why}");
    // Once per commit, whoever looks next: the watch, or a matter about to be merged.
    assert_eq!(watch()["status"], "told");
    let v = m.notes();
    assert!(v["status"] == "base" && why_kept(&v).contains("main itself fails at 222222222222"), "{v}");
    // Passing again; then not to be read, which is no failure and holds nothing.
    m.o.github("repos/o/r/commits?sha=main&per_page=10", &json!([{ "sha": MAIN }, { "sha": at }]).to_string());
    assert_eq!(watch()["status"], "passed");
    fs::remove_file(m.o.base.join("gh/repos_o_r_commits_sha_main_per_page_10")).unwrap();
    assert_eq!(watch()["status"], "waits");
    assert_eq!(m.writes(), "");
    // No repository named: an error, nothing guessed.
    m.o.github("view", "\n");
    assert_eq!(watch()["status"], "error");

    // The source follows the watch by its values repo and base, without a pull request.
    let t = tempfile::tempdir().unwrap();
    let answers = json!({
        "/repos/o/r/commits?sha=main&per_page=10": [{"sha": HEAD}],
        RUNS: {"check_runs": [check_run("linux", "failure")]},
        STATUS: {"statuses": []}
    });
    let (file, req) = (t.path().join("answers.json"), t.path().join("req.json"));
    fs::write(&file, answers.to_string()).unwrap();
    let ask = |base: &str| -> Value {
        fs::write(&req, json!({"schema": "cpt.fact/1", "facts": ["base.checks"], "vars": {"id": "w1", "repo": "o/r", "base": base}}).to_string()).unwrap();
        let o = Command::new("python3").arg(kit().join("bin/gh-review.py")).arg("--recorded").arg(&file).arg(&req).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice::<Value>(&o.stdout).unwrap()["facts"].clone()
    };
    let facts = ask("main");
    assert_eq!((facts[0]["name"].as_str(), facts[0]["value"]["state"].as_str()), (Some("base.checks"), Some("failed")), "{facts}");
    assert_eq!(ask("-main"), json!([]), "a branch that is not one: no fact");

    // The process: only a failure leaves watch; once told, only a pass ends the break.
    let p = cpt::process::Process::parse(&fs::read_to_string(kit().join("processes/watch-base.toml")).unwrap()).unwrap();
    let goes = |from: &str, cause: &str, word: &str| -> Option<String> {
        let is = |e: &cpt::process::Edge| e.cause.is.get("state").or(e.cause.is.get("status")).and_then(|v| v.as_str()) == Some(word);
        let named = |e: &cpt::process::Edge| e.cause.fact.as_deref() == Some(cause) || e.cause.act.as_deref() == Some(cause);
        p.leaving(from).find(|(_, e)| named(e) && is(e)).map(|(_, e)| e.to.clone())
    };
    for (from, cause, word, to) in [
        ("look", "dev:watch_base", "passed", Some("watch")),
        ("look", "dev:watch_base", "waits", Some("watch")),
        ("look", "dev:watch_base", "told", Some("broken")),
        ("watch", "base.checks", "failed", Some("look")),
        ("watch", "base.checks", "unknown", None),
        ("watch", "base.checks", "not_run", None),
        ("broken", "base.checks", "failed", None),
        ("broken", "base.checks", "passed", Some("watch")),
    ] {
        assert_eq!(goes(from, cause, word).as_deref(), to, "{from} on {cause} {word}");
    }
}

/// Main's CI of 2026-12-14: `Rust (macos-latest)` cancelled because no runner took it, every
/// other job passed. The source says `not_run`, with GitHub's own words, never `failed`, of the
/// pull request, the base and a merge's commit alike. A check that ran and said no still wins, a
/// time limit run out is still a failure, and a commit status, which cannot tell the two apart,
/// stays `failed`.
#[test]
fn a_check_that_did_not_run_is_told_apart_from_one_that_failed_with_the_providers_words() {
    let mut macos = check_run("Rust (macos-latest)", "cancelled");
    macos["id"] = json!(7);
    macos["output"] = json!({"title": null, "summary": null, "annotations_count": 2});
    let notes = json!({"/repos/o/r/check-runs/7/annotations?per_page=10": [
        {"message": "The job was not acquired by Runner of type hosted even after multiple attempts"},
        {"message": "Due to capacity constraints, jobs targeting macOS arm64 runners may experience longer queue times"}
    ]});
    let with = |mut a: Value, b: &Value| {
        a.as_object_mut().unwrap().extend(b.as_object().unwrap().clone());
        a
    };
    let runs = |runs: Vec<Value>| json!({RUNS: {"check_runs": runs}});
    let checks = |more: Value| -> Value {
        let facts = source_says(json!({}), more, &[]);
        assert!(facts.len() <= 1 && facts.iter().all(|(n, _)| n == "pr.checks"), "{facts:?}");
        facts.into_iter().next().map_or(Value::Null, |(_, v)| v)
    };
    let v = checks(with(runs(vec![check_run("Rust (ubuntu-latest)", "success"), macos.clone()]), &notes));
    assert_eq!((v["state"].as_str(), v["names"].as_str()), (Some("not_run"), Some("Rust (macos-latest)")), "{v}");
    assert!(v["says"].as_str().unwrap().starts_with("The job was not acquired by Runner of type hosted"), "{v}");
    // Without its annotations it is still not run, with nothing said.
    let v = checks(runs(vec![macos.clone()]));
    assert!(v["state"] == "not_run" && v["says"].is_null(), "{v}");
    for end in ["stale", "startup_failure"] {
        assert_eq!(checks(runs(vec![check_run("linux", end)]))["state"], "not_run", "{end}");
    }
    let v = checks(runs(vec![check_run("linux", "failure"), macos.clone()]));
    assert_eq!((v["state"].as_str(), v["names"].as_str()), (Some("failed"), Some("linux")), "{v}");
    assert_eq!(checks(runs(vec![check_run("linux", "timed_out")]))["state"], "failed");
    assert_eq!(checks(runs(vec![check_run("linux", ""), macos.clone()])), Value::Null, "one still runs");
    let errored = json!({STATUS: {"statuses": [{"context": "ext/build", "state": "error"}]}});
    assert_eq!(checks(with(runs(vec![macos.clone()]), &errored))["state"], "failed", "a status cannot say it did not run");

    // The base, and the commit a merge made on it.
    let commits = json!({"/repos/o/r/commits?sha=main&per_page=10": [{"sha": HEAD}]});
    let base = source_asked(json!({}), with(with(runs(vec![macos.clone()]), &notes), &commits), &[], &["base.checks"]);
    assert_eq!((base[0].1["state"].as_str(), base[0].1["commit"].as_str()), (Some("not_run"), Some(HEAD)), "{base:?}");
    assert!(base[0].1["says"].as_str().unwrap().contains("not acquired by Runner"), "{base:?}");
    let merged = json!({"merged": true, "state": "closed", "merge_commit_sha": HEAD});
    let after = source_asked(merged, runs(vec![check_run("linux", "success"), macos]), &[], &["merge.checks"]);
    assert_eq!(after[0].1["state"], "not_run", "{after:?}");
}

/// Main's checks did not run: merge_notes answers `not_run` with main's commit, holds nobody and
/// tells nobody that main fails; the merge is not made. rerun_not_run asks GitHub to run them
/// again, at most DEV_MCP_NOT_RUN_RERUNS times by GitHub's own count of attempts, then tells the
/// person once, with GitHub's words. The same for the pull request's own checks and for the
/// factory's merge commit; a check nothing here can run again is told at once.
#[test]
fn checks_that_did_not_run_are_asked_to_run_again_a_set_number_of_times_and_then_told_once() {
    let mut m = Mergeable::new();
    m.o.env.push(("DEV_MCP_NOT_RUN_WAIT_MINUTES", "0".to_owned()));
    let notes = m.notes();
    let cancelled = |name: &str| {
        let mut r = check_run(name, "cancelled");
        r["id"] = json!(9);
        r["output"] = json!({"annotations_count": 1});
        r
    };
    m.o.github("repos/o/r/check-runs/9/annotations?per_page=10", r#"[{"message": "The job was not acquired by Runner of type hosted"}]"#);
    m.checks(MAIN, json!([check_run("linux", "success"), cancelled("macos")]));
    let v = m.notes();
    let why = why_kept(&v);
    assert!(v["status"] == "not_run" && v["commit"] == MAIN, "{v}");
    assert!(why.contains("did not run (macos: The job was not acquired by Runner") && !why.contains("fails"), "{why}");
    assert!(!m.o.base.join("c/work/reviews/base.told").exists(), "nobody is told that main fails");
    assert_eq!(m.merge(&notes)["status"], "again");

    let pr = json!({"repo": "o/r", "pr": "8"});
    let again = |more: Value| {
        let mut args = pr.clone();
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        m.o.call("rerun_not_run", args)
    };
    let runs = |sha: &str, attempt: u32| {
        let run = json!({"id": 90, "status": "completed", "conclusion": "cancelled", "run_attempt": attempt, "updated_at": "2020-01-01T00:00:00Z"});
        m.o.github(&format!("repos/o/r/actions/runs?head_sha={sha}&per_page=100&page=1"), &json!({ "workflow_runs": [run] }).to_string());
    };
    let main = json!({ "commit": MAIN });
    assert_eq!(again(json!({"commit": "main"}))["status"], "error", "a commit is a hash");
    assert_eq!(again(json!({"commit": "3".repeat(40)}))["status"], "again", "not the base's newest ended commit");
    runs(MAIN, 1);
    let v = again(main.clone());
    assert_eq!((v["status"].as_str(), v["attempt"].as_u64()), (Some("success"), Some(1)), "{v}");
    assert_eq!(m.writes(), "POST repos/o/r/actions/runs/90/rerun-failed-jobs\n");
    runs(MAIN, 2);
    assert_eq!(again(main.clone())["attempt"], 2);
    // Used up: told once, with GitHub's words; after that the matters only wait.
    runs(MAIN, 3);
    let v = again(main.clone());
    let why = why_kept(&v);
    assert!(v["status"] == "error" && why.contains("The job was not acquired by Runner") && why.contains("run again 2 time(s)"), "{v}");
    let v = again(main.clone());
    assert!(v["status"] == "told" && why_kept(&v).contains("told already"), "{v}");
    assert_eq!(m.writes().lines().count(), 2);
    // They ran meanwhile: nothing to ask.
    m.checks(MAIN, json!([check_run("linux", "success")]));
    assert_eq!(again(main)["status"], "again");

    // The pull request's own checks: asked again, never a failure of the change.
    m.checks(&m.head, json!([check_run("linux", "success"), cancelled("macos")]));
    runs(&m.head, 1);
    assert_eq!(again(json!({}))["status"], "success");
    assert_eq!(m.writes().lines().count(), 3);
    // A check of another service: nothing here runs it again, so the person is told at once.
    m.o.github(&format!("repos/o/r/actions/runs?head_sha={}&per_page=100&page=1", m.head), r#"{"workflow_runs": []}"#);
    let v = again(json!({}));
    assert!(v["status"] == "error" && why_kept(&v).contains("none of them is a GitHub Actions run"), "{v}");

    // The factory's merge commit.
    let at = "2".repeat(40);
    m.pull(json!({"merged": true, "state": "closed", "merge_commit_sha": at}));
    m.checks(&at, json!([cancelled("macos")]));
    runs(&at, 1);
    assert_eq!(again(json!({ "commit": at }))["status"], "success");
    assert_eq!(m.writes().lines().count(), 4);
}

/// Where the process goes on each word of CI's, and where it waits: a failure comes to
/// implement, whose visits are counted, a conflict to verify; a re-run that cannot be made
/// comes to a person, and one nobody allowed still follows the pull request; only `passed`
/// leads to a merge, the other words move nothing.
#[test]
fn the_process_sends_failed_ci_to_the_implementer_and_a_conflict_to_verify_and_waits_on_the_rest() {
    let p = cpt::process::Process::parse(&fs::read_to_string(kit().join("processes/develop.toml")).unwrap()).unwrap();
    let goes = |from: &str, cause: &str, word: &str| -> Option<String> {
        let is = |e: &cpt::process::Edge| e.cause.is.get("state").or(e.cause.is.get("status")).and_then(|v| v.as_str()) == Some(word);
        let named = |e: &cpt::process::Edge| e.cause.fact.as_deref() == Some(cause) || e.cause.act.as_deref() == Some(cause);
        p.leaving(from).find(|(_, e)| named(e) && is(e)).map(|(_, e)| e.to.clone())
    };
    for (from, cause, word, to) in [
        ("review", "pr.checks", "failed", "read_ci"),
        ("read_ci", "dev:ci_notes", "success", "implement"),
        ("read_ci", "dev:ci_notes", "none", "review"),
        ("review", "pr.checks", "conflict", "verify"),
        ("verify", "dev:test", "failure", "implement"),
        ("publish", "dev:publish", "rerun", "rerun"),
        ("rerun", "dev:rerun_failed", "success", "review"),
        ("rerun", "dev:rerun_failed", "failure", "wait_person"),
        ("rerun", "pr.review", "merged", "tidy"),
        ("rerun", "pr.review", "closed", "tidy_closed"),
        ("rerun", "pr.review", "changes_requested", "read_review"),
        ("wait_person", "pr.checks", "passed", "review"),
        ("wait_person", "pr.review", "merged", "tidy"),
        ("review", "pr.checks", "passed", "read_merge"),
        ("read_merge", "dev:merge_notes", "success", "merge"),
        ("read_merge", "dev:merge_notes", "again", "review"),
        ("read_merge", "dev:merge_notes", "person", "wait_merge"),
        ("merge", "dev:merge", "success", "tidy_merged"),
        ("merge", "dev:merge", "again", "review"),
        ("merge", "dev:merge", "person", "wait_merge"),
        // The base fails, found before the merge is asked for or at its moment: the matter
        // waits for it, and goes on by itself once it passes.
        ("read_merge", "dev:merge_notes", "base", "wait_base"),
        ("merge", "dev:merge", "base", "wait_base"),
        ("wait_base", "base.checks", "passed", "review"),
        ("wait_base", "pr.review", "merged", "tidy"),
        ("wait_base", "pr.review", "closed", "tidy_closed"),
        ("wait_base", "pr.review", "changes_requested", "read_review"),
        // The factory's own merge: its commit on the base is followed, a failure told.
        ("tidy_merged", "dev:tidy", "success", "follow_base"),
        ("follow_base", "merge.checks", "passed", "done"),
        ("follow_base", "merge.checks", "failed", "base_broken"),
        ("follow_base", "merge.checks", "unknown", "base_broken"),
        ("base_broken", "dev:base_checks", "success", "done"),
        // Every tree in use: the matter waits, and goes on by itself once one is free.
        ("prepare", "dev:workspace", "success", "implement"),
        ("prepare", "dev:workspace", "full", "wait_tree"),
        ("wait_tree", "dev:workspace", "success", "implement"),
        // Checks that did not run are asked to run again, never sent to the implementer nor
        // told as a broken base; no more to ask, the person is told and the matter waits.
        ("review", "pr.checks", "not_run", "rerun_ci"),
        ("rerun_ci", "dev:rerun_not_run", "success", "review"),
        ("rerun_ci", "dev:rerun_not_run", "again", "review"),
        ("rerun_ci", "dev:rerun_not_run", "told", "wait_person"),
        ("rerun_ci", "pr.review", "merged", "tidy"),
        ("read_merge", "dev:merge_notes", "not_run", "rerun_base"),
        ("wait_base", "base.checks", "not_run", "rerun_base"),
        ("rerun_base", "dev:rerun_not_run", "success", "wait_base"),
        ("rerun_base", "dev:rerun_not_run", "again", "review"),
        ("rerun_base", "dev:rerun_not_run", "told", "wait_base_told"),
        ("rerun_base", "pr.review", "merged", "tidy"),
        ("wait_base_told", "base.checks", "passed", "review"),
        ("wait_base_told", "pr.review", "closed", "tidy_closed"),
        ("follow_base", "merge.checks", "not_run", "rerun_merged"),
        ("rerun_merged", "dev:rerun_not_run", "success", "follow_base"),
        ("rerun_merged", "dev:rerun_not_run", "told", "done"),
    ] {
        assert_eq!(goes(from, cause, word).as_deref(), Some(to), "{from} on {cause} {word}");
    }
    for word in ["not_run", "failed"] {
        assert_eq!(goes("wait_base_told", "base.checks", word), None, "{word}: told already, it waits");
    }
    let rerunning: std::collections::BTreeSet<&str> =
        p.state.iter().filter(|(_, s)| s.action("dev:rerun_not_run").is_some()).map(|(n, _)| n.as_str()).collect();
    assert_eq!(rerunning, ["rerun_base", "rerun_ci", "rerun_merged"].into());
    assert_eq!(goes("wait_tree", "dev:workspace", "full"), None, "it waits, asked again after again_after");
    let w = &p.state["wait_tree"];
    assert!(w.exclusive.is_none() && w.timeout.is_none() && w.on_enter.as_deref() == Some("dev:workspace"), "no slot, no hold");
    // However a matter ends, its tree is released: the end write, bound to its own tree.
    let end = p.end.as_ref().expect("an end");
    assert_eq!((end.tool.as_str(), end.args["matter"].as_str()), ("dev:release", Some("{matter.id}")));
    assert!(!p.state.values().any(|s| s.action("dev:release").is_some()), "no state's session asks for it");
    for word in ["failed", "unknown"] {
        assert_eq!(goes("wait_base", "base.checks", word), None, "{word}: it waits");
    }
    assert_eq!(goes("wait_base", "pr.checks", "passed"), None, "a merge only after the base passed");
    // Only base_broken tells, on entering it: once per merge that broke the base.
    let telling: Vec<_> = p.state.iter().filter(|(_, s)| s.action("dev:base_checks").is_some()).map(|(n, s)| (n.as_str(), s.on_enter.as_deref())).collect();
    assert_eq!(telling, [("base_broken", Some("dev:base_checks"))]);
    // A hold an earlier version put for a failing base is lifted once it passes; no other is.
    let lifted: Vec<_> = p.state.iter().filter_map(|(n, s)| Some((n.as_str(), s.lift.as_ref()?))).collect();
    assert_eq!(lifted.iter().map(|(n, _)| *n).collect::<Vec<_>>(), ["base_broken", "read_merge"]);
    for (n, l) in lifted {
        assert_eq!((l.fact.as_str(), l.is.get("state").and_then(|v| v.as_str())), ("base.checks", Some("passed")), "{n}");
    }
    assert_eq!(goes("tidy", "dev:tidy", "success").as_deref(), Some("done"), "a merge by the person is not followed");
    // While a merge waits for whoever decides it, the pull request is followed as in review.
    for from in ["review", "merge", "wait_merge"] {
        for (cause, word, to) in [
            ("pr.checks", "failed", "read_ci"),
            ("pr.checks", "conflict", "verify"),
            ("pr.review", "changes_requested", "read_review"),
            ("pr.review", "merged", "tidy"),
            ("pr.review", "closed", "tidy_closed"),
        ] {
            assert_eq!(goes(from, cause, word).as_deref(), Some(to), "{from} on {cause} {word}");
        }
        for word in ["none", "incomplete", "unknown"] {
            assert_eq!(goes(from, "pr.checks", word), None, "{from} {word}");
        }
    }
    assert_eq!(goes("wait_merge", "pr.checks", "passed"), None, "the person's to merge");
    // A merge the second reader refused goes back to the implementer, as a visit of implement's.
    let refused = |e: &&cpt::process::Edge| e.cause.act_end() == cpt::process::ActEnd::Refused;
    let back: Vec<_> = p.edge.iter().filter(refused).map(|e| (e.from.as_str(), e.cause.act.as_deref(), e.to.as_str())).collect();
    assert_eq!(back, [("merge", Some("dev:merge"), "implement")]);
    assert_eq!(p.state["read_merge"].max_visits, Some(20));
    // The merge is bound to the commit and the text, and no other state may ask for one.
    let merging: Vec<_> = p.state.iter().filter_map(|(n, s)| s.action("dev:merge").map(|a| (n.as_str(), a))).collect();
    assert_eq!((merging.len(), merging[0].0), (1, "merge"));
    for (arg, bound) in [("pr", "{matter.pr}"), ("sha", "{matter.sha}"), ("notes_sha256", "{matter.merge_notes_sha256}")] {
        assert_eq!(merging[0].1.args[arg].as_str(), Some(bound), "{arg}");
    }
    for word in ["failed", "conflict"] {
        assert_eq!(goes("wait_person", "pr.checks", word), None, "{word}");
    }
    assert_eq!(p.state["implement"].max_visits, Some(5));
    // Only cpt asks for a re-run, in its own state: the implementer's sessions cannot.
    let who: Vec<&str> = p.state.iter().filter(|(_, s)| s.action("dev:rerun_failed").is_some()).map(|(n, _)| n.as_str()).collect();
    assert_eq!(who, ["rerun"]);
}

/// The kit's own processes pass cpt's check (their states, edges, binds and slots).
#[test]
fn the_kits_develop_process_passes_the_check() {
    for file in ["develop.toml", "watch-base.toml"] {
        let p = kit().join("processes").join(file);
        let o = tree::cpt().args(["process", "check", p.to_str().unwrap()]).output().unwrap();
        let v: Value = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
        assert!(o.status.success() && v["ok"] == true, "{file}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    }
}

/// An ended matter's tree is released (the process's end asks): one with nothing uncommitted
/// goes; one with changes never committed is saved first as a patch named after the matter,
/// with its base commit, or not removed at all without a place for it. Every tree in use is a
/// wait, and a released one lets the waiting matter have its own.
#[test]
fn an_ended_matters_tree_is_released_saving_what_was_not_committed_and_frees_a_place() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (repo, trees, kept) = (base.join("c/repo"), base.join("c/trees"), base.join("c/work/removed"));
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    for (f, text) in [("README.md", "readme\n"), ("old.md", "old\n")] {
        tree::w(&repo.join(f), text);
    }
    git(&repo, &["add", "-A"]);
    git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "base"]);
    let s = |p: &Path| p.to_str().unwrap().to_owned();
    let mut env = vec![
        ("DEV_MCP_ALLOWED_ROOT", s(&repo)),
        ("DEV_MCP_DEFAULT_DIR", s(&repo)),
        ("DEV_MCP_TREES", s(&trees)),
        ("DEV_MCP_PROJECT", definition(&base, "p", json!({"test": {"argv": ["true"]}}))),
        ("DEV_MCP_MIN_FREE_GB", "0".to_owned()),
        ("DEV_MCP_MIN_FREE_MEM_GB", "0".to_owned()),
        ("DEV_MCP_MAX_TREES", "2".to_owned()),
    ];
    let path = std::env::var("PATH").unwrap();
    for m in ["m1", "m2"] {
        assert_eq!(call(&env, &path, "workspace", json!({"matter": m}))["status"], "success");
    }
    // The limit reached: m3 waits.
    assert_eq!(call(&env, &path, "workspace", json!({"matter": "m3"}))["status"], "full");

    // m1 holds changes never committed: changed, new and removed files, its build output apart.
    let m1 = trees.join("m1");
    tree::w(&m1.join("README.md"), "changed\n");
    tree::w(&m1.join("docs/new.md"), "new\n");
    fs::remove_file(m1.join("old.md")).unwrap();
    tree::w(&m1.join(".sf-target/blob"), "built\n");
    // Without a place to save them, nothing is removed.
    let v = call(&env, &path, "release", json!({"matter": "m1"}));
    assert!(v["status"] == "error" && v["summary"].as_str().unwrap().contains("DEV_MCP_KEPT"), "{v}");
    assert!(m1.join("docs/new.md").is_file());
    env.push(("DEV_MCP_KEPT", s(&kept)));
    let v = call(&env, &path, "release", json!({"matter": "m1"}));
    assert_eq!((v["status"].as_str(), v["removed"].as_bool()), (Some("success"), Some(true)), "{v}");
    assert!(!m1.exists());
    let patch = kept.join("m1.patch");
    assert_eq!(v["saved"].as_str(), Some(s(&patch).as_str()), "{v}");
    let text = fs::read_to_string(&patch).unwrap();
    let head = String::from_utf8_lossy(&Command::new("git").args(["rev-parse", "HEAD"]).current_dir(&repo).output().unwrap().stdout).trim().to_owned();
    assert!(text.contains(&format!("Base commit: {head}")), "{text}");
    assert!(text.contains("+changed") && text.contains("docs/new.md") && text.contains("deleted file") && !text.contains(".sf-target"), "{text}");
    // It applies to its base as it was.
    let check = Command::new("git").args(["apply", "--check", s(&patch).as_str()]).current_dir(&repo).output().unwrap();
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stderr));

    // The place is free: m3 has its tree.
    assert_eq!(call(&env, &path, "workspace", json!({"matter": "m3"}))["status"], "success");
    // m2 has nothing uncommitted: it goes, nothing saved. Released again: no tree, no error.
    let v = call(&env, &path, "release", json!({"matter": "m2"}));
    assert!(v["status"] == "success" && v["removed"] == true && v["saved"].is_null(), "{v}");
    let v = call(&env, &path, "release", json!({"matter": "m2"}));
    assert_eq!((v["status"].as_str(), v["removed"].as_bool()), (Some("success"), Some(false)), "{v}");
    assert!(!kept.join("m2.patch").exists());
}

/// The implementer's file tools only write: the connector removes and renames one file of the
/// matter's own tree, and nothing outside it, in git's folder, in the build's output or through
/// a link. What git does not hold as it is is copied first, or not removed; checks name the files
/// the change left empty. Only the implement state offers the two tools.
#[test]
fn the_implementer_removes_and_renames_files_of_its_own_tree_and_nothing_git_lacks_is_lost() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (repo, trees, kept) = (base.join("c/repo"), base.join("c/trees"), base.join("c/work/removed"));
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    for (f, text) in [("README.md", "readme\n"), ("docs/old.md", "model\n"), ("changed.md", "v1\n"), ("notes.md", "notes\n"), ("blank.txt", "")] {
        tree::w(&repo.join(f), text);
    }
    git(&repo, &["add", "-A"]);
    git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "base"]);
    let project = definition(&base, "p", json!({"test": {"argv": ["true"]}}));
    let s = |p: &Path| p.to_str().unwrap().to_owned();
    let mut env = vec![
        ("DEV_MCP_ALLOWED_ROOT", s(&repo)),
        ("DEV_MCP_DEFAULT_DIR", s(&repo)),
        ("DEV_MCP_TREES", s(&trees)),
        ("DEV_MCP_PROJECT", project),
        ("DEV_MCP_MIN_FREE_GB", "0".to_owned()),
        ("DEV_MCP_MIN_FREE_MEM_GB", "0".to_owned()),
    ];
    let path = std::env::var("PATH").unwrap();
    assert_eq!(call(&env, &path, "workspace", json!({"matter": "m1"}))["status"], "success");
    let m1 = trees.join("m1");
    let refused = |env: &[(&str, String)], tool: &str, args: Value| {
        let v = call(env, &path, tool, args.clone());
        assert_eq!(v["status"], "error", "{tool} {args}: {v}");
    };

    // Without a place for copies: a file git holds is removed, one it does not hold stays.
    tree::w(&m1.join("draft.md"), "never committed\n");
    refused(&env, "remove", json!({"matter": "m1", "path": "draft.md"}));
    assert!(m1.join("draft.md").is_file());
    let v = call(&env, &path, "remove", json!({"matter": "m1", "path": "README.md"}));
    assert!(v["status"] == "success" && v["kept"].is_null() && !m1.join("README.md").exists(), "{v}");
    env.push(("DEV_MCP_KEPT", s(&kept)));

    // Never committed, or changed since: copied first, where it can be read again.
    tree::w(&m1.join("changed.md"), "v2, not committed\n");
    for (f, text) in [("draft.md", "never committed\n"), ("changed.md", "v2, not committed\n")] {
        let v = call(&env, &path, "remove", json!({"matter": "m1", "path": f}));
        assert_eq!(v["status"], "success", "{v}");
        let copy = Path::new(v["kept"].as_str().unwrap());
        assert!(copy.starts_with(kept.join("m1")) && copy.ends_with(f), "{v}");
        assert_eq!(fs::read_to_string(copy).unwrap(), text);
        assert!(!m1.join(f).exists());
    }

    // A rename makes the folders it needs, removes the ones it empties, and replaces nothing.
    let v = call(&env, &path, "rename", json!({"matter": "m1", "path": "docs/old.md", "to": "models/new/model.md"}));
    assert_eq!(v["status"], "success", "{v}");
    assert_eq!(fs::read_to_string(m1.join("models/new/model.md")).unwrap(), "model\n");
    assert!(!m1.join("docs").exists(), "the folder it emptied goes");
    refused(&env, "rename", json!({"matter": "m1", "path": "notes.md", "to": "blank.txt"}));
    assert_eq!(fs::read_to_string(m1.join("blank.txt")).unwrap(), "");

    // Outside the tree, git's own folder, the build's output, a folder, a link, the shared
    // base, another matter's tree: refused, and nothing is changed.
    fs::create_dir_all(base.join("outside")).unwrap();
    tree::w(&base.join("outside/x.md"), "x\n");
    std::os::unix::fs::symlink(base.join("outside"), m1.join("out")).unwrap();
    std::os::unix::fs::symlink(base.join("outside/x.md"), m1.join("link.md")).unwrap();
    tree::w(&m1.join(".sf-target/blob"), "built\n");
    for p in ["../repo/notes.md", "/etc/hosts", "./notes.md", "", ".git", ".git/HEAD", ".sf-target/blob", ".sf-target.lock", "models", "out/x.md", "link.md"] {
        refused(&env, "remove", json!({"matter": "m1", "path": p}));
        refused(&env, "rename", json!({"matter": "m1", "path": "notes.md", "to": p}));
        refused(&env, "rename", json!({"matter": "m1", "path": p, "to": "moved.md"}));
    }
    refused(&env, "remove", json!({"matter": "m1", "path": "none.md"}));
    refused(&env, "remove", json!({"path": "notes.md"}));
    refused(&env, "remove", json!({"matter": "m2", "path": "notes.md"}));
    assert!(base.join("outside/x.md").is_file() && m1.join("notes.md").is_file() && repo.join("notes.md").is_file());
    assert!(m1.join(".sf-target/blob").is_file() && m1.join("link.md").exists());

    // Checks name what the change left empty: emptied, or new and empty; not a file the base
    // had empty.
    tree::w(&m1.join("notes.md"), "");
    tree::w(&m1.join("new_empty.md"), "");
    let v = call(&env, &path, "checks", json!({"matter": "m1"}));
    assert_eq!(v["status"], "success", "{v}");
    assert_eq!(v["left_empty"], json!(["new_empty.md", "notes.md"]), "{v}");

    // The process offers the two tools in implement only, bound to the matter's own tree.
    let p = cpt::process::Process::parse(&fs::read_to_string(kit().join("processes/develop.toml")).unwrap()).unwrap();
    for tool in ["dev:remove", "dev:rename"] {
        let who: Vec<&str> = p.state.iter().filter(|(_, s)| s.action(tool).is_some()).map(|(n, _)| n.as_str()).collect();
        assert_eq!(who, ["implement"], "{tool}");
        assert_eq!(p.state["implement"].action(tool).unwrap().args["matter"].as_str(), Some("{matter.id}"));
    }
}

/// cpt's own project definition (docs/self-improvement/cpt.json, apart from the kit), as the
/// operator's file: the kit's schema and the connector take it as it is.
fn cpts_definition(base: &Path) -> String {
    let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/self-improvement/cpt.json")).unwrap();
    schema::validate(&kit().join("schemas/cpt.dev-project-1.schema.json"), &serde_json::from_str(&text).unwrap());
    let p = base.join("defs/cpt.json");
    tree::w(&p, &text);
    p.to_str().unwrap().to_owned()
}

/// With cpt's own definition the factory runs cpt as before. A full run's failure says which
/// tests failed and why, though cargo's own lines come after them; it is kept for the
/// implementer until a full run passes. The tests get no token, and none of cpt's variables
/// (a session's bridge, which starts the connector, has them).
#[test]
fn a_failed_run_is_kept_for_the_implementer_and_the_checkouts_code_gets_no_token() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (repo, bin, tree, failures) = (base.join("c/repo"), base.join("bin"), base.join("c/trees/m1"), base.join("c/work/failures"));
    for d in [&repo, &bin, &tree] {
        fs::create_dir_all(d).unwrap();
    }
    // A cargo that says what the file beside it says, then many lines on stderr.
    let says = base.join("says");
    let asked = base.join("asked");
    tree::program(
        &bin.join("cargo"),
        &format!(
            "#!/bin/sh\necho \"$* [$CARGO_TARGET_DIR $CARGO_BUILD_JOBS $RUST_TEST_THREADS $CARGO_PROFILE_DEV_DEBUG $CARGO_INCREMENTAL]\" >> {a}\n\
             echo \"token=$GH_TOKEN$GITHUB_TOKEN.\"\nenv | grep '^CPT_' && echo 'error: cpt variables'\ncat {s}\ni=0\nwhile [ $i -lt 100 ]; do echo \"     Running tests/t$i.rs (a/long/path/to/the/target)\" >&2; i=$((i+1)); done\n\
             grep -q -e FAILED -e '^error' {s} && exit 101\nexit 0\n",
            s = says.display(),
            a = asked.display()
        ),
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let s = |p: &Path| p.to_str().unwrap().to_owned();
    let env = vec![
        ("DEV_MCP_ALLOWED_ROOT", s(&repo)),
        ("DEV_MCP_TREES", s(&base.join("c/trees"))),
        ("DEV_MCP_FAILURES", s(&failures)),
        ("DEV_MCP_MIN_FREE_GB", "0".to_owned()),
        ("DEV_MCP_MIN_FREE_MEM_GB", "0".to_owned()),
        ("DEV_MCP_JOBS", "3".to_owned()),
        ("DEV_MCP_PROJECT", cpts_definition(&base)),
        ("GH_TOKEN", "t0ken-one".to_owned()),
        ("GITHUB_TOKEN", "t0ken-two".to_owned()),
        ("CPT_RUN", "run-1".to_owned()),
        ("CPT_SESSION", "company-b".to_owned()),
        ("CPT_CONFIG_DIR", s(&base.join("operators"))),
    ];
    let kept = failures.join("m1.md");
    let run = |text: &str, args: Value| {
        fs::write(&says, text).unwrap();
        call(&env, &path, "test", args)
    };
    // What the definition tells the implementer: cpt's skill and the policy to follow (which
    // this tree lacks, and the answer says so).
    let v = call(&env, &path, "project", json!({"matter": "m1"}));
    assert_eq!((v["status"].as_str(), v["name"].as_str()), (Some("success"), Some("cpt")), "{v}");
    assert_eq!(v["skills"], json!(["rust-implementer"]), "{v}");
    assert_eq!(v["documents"], json!(["docs/development-policy.md"]), "{v}");
    assert_eq!(v["missing_documents"], json!(["docs/development-policy.md"]), "{v}");
    let failed = "running 2 tests\ntest good ... ok\ntest a::bad ... FAILED\n\nfailures:\n\n---- a::bad stdout ----\nthread 'a::bad' panicked at src/x.rs:1:\nleft: 1\n\nfailures:\n    a::bad\n\ntest result: FAILED. 1 passed; 1 failed\n";
    let v = run(failed, json!({"matter": "m1"}));
    assert_eq!((v["status"].as_str(), &v["failed_tests"], v["report"].as_str()), (Some("failure"), &json!(["a::bad"]), kept.to_str()), "{v}");
    // Every package of the workspace, off the network, the lockfile kept: as CI does.
    assert_eq!(v["command"], "cargo test --offline --workspace --locked", "{v}");
    // The build's environment is the definition's: the output in the tree, the cores, lean.
    let line = fs::read_to_string(&asked).unwrap().lines().last().unwrap().to_owned();
    assert_eq!(line, format!("test --offline --workspace --locked [{} 3 3 line-tables-only 0]", tree.join(".sf-target").display()));
    let text = fs::read_to_string(&kept).unwrap();
    assert!(text.contains("a::bad") && text.contains("panicked at src/x.rs:1") && !text.contains("Running tests/"), "{text}");
    // One test passing is not the suite passing; the suite passing is.
    let v = run("test a::bad ... ok\n", json!({"matter": "m1", "target": "matter", "filter": "a::bad"}));
    assert_eq!(v["command"], "cargo test --offline --workspace --locked --test matter a::bad", "{v}");
    assert!(kept.exists());
    // The tool's former name (a label that still pins the process's version 1 asks by it,
    // its target as `test`): the same run.
    fs::write(&says, "test a::bad ... ok\n").unwrap();
    let v = call(&env, &path, "cargo_test", json!({"matter": "m1", "test": "matter"}));
    assert_eq!(v["status"], "success", "{v}");
    assert_eq!(v["command"], "cargo test --offline --workspace --locked --test matter", "{v}");
    assert!(kept.exists());
    assert_eq!(run("test good ... ok\n", json!({"matter": "m1"}))["status"], "success");
    assert!(!kept.exists());
    run("error: x\n", json!({"matter": "m1"}));
    let text = fs::read_to_string(&kept).unwrap();
    assert!(text.contains("error: x") && !text.contains("cpt variables"), "{text}");
    // It did not build: the compiler's error. Nothing known in the output: its end.
    run("error[E0308]: mismatched types\n --> src/lib.rs:3:5\n\nerror: could not compile `x`\n", json!({"matter": "m1"}));
    let text = fs::read_to_string(&kept).unwrap();
    assert!(text.contains("E0308") && text.contains("src/lib.rs:3:5"), "{text}");
    // A check's failure too (cpt's first check, the layout), and no token reached either.
    run("error: x\n", json!({"matter": "m1"}));
    let v = call(&env, &path, "checks", json!({"matter": "m1"}));
    assert_eq!((v["status"].as_str(), v["failed"].as_str()), (Some("failure"), Some("fmt")), "{v}");
    let text = fs::read_to_string(&kept).unwrap();
    assert!(text.contains("checks: fmt") && text.contains("token=.") && !text.contains("cpt variables"), "{text}");
    let line = fs::read_to_string(&asked).unwrap().lines().last().unwrap().to_owned();
    assert!(line.starts_with("fmt --all --check ["), "{line}");
    // The checks cpt's factory runs, in its order.
    let v = call(&env, &path, "project", json!({}));
    let names: Vec<&str> = v["checks"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["fmt", "clippy", "formal"], "{v}");
    // Long output is cut, and says so.
    run(&format!("error: {}\n", "x".repeat(50_000)), json!({"matter": "m1"}));
    let text = fs::read_to_string(&kept).unwrap();
    assert!(text.len() < 17_000 && text.contains("more characters cut"), "{}", text.len());
}

/// Issue s13: a delivery's note quoted only "Running tests/detect.rs … Running tests/device.rs",
/// cut mid-way, and named no test. With cpt's own definition the summary names a failed test
/// from cargo's closing `failures:` list too, and with no test named it is the output's last
/// lines, not the first of its end.
#[test]
fn a_failed_runs_summary_names_the_test_from_cargos_failures_list_or_else_quotes_the_last_lines() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (repo, says) = (base.join("c/repo"), base.join("says"));
    fs::create_dir_all(&repo).unwrap();
    // cpt's failures, read from a test run that says what the files beside it say, cargo's
    // many lines on stderr between, and fails.
    let mut d: Value = serde_json::from_str(&fs::read_to_string(cpts_definition(&base)).unwrap()).unwrap();
    let script = "cat \"$0\"; i=0; while [ $i -lt 100 ]; do echo \"     Running tests/t$i.rs (a/long/path/to/the/target)\" >&2; i=$((i+1)); done; \
                  cat \"$0.err\" >&2; exit 101";
    d["test"] = json!({"argv": ["sh", "-c", script, says.to_str().unwrap()]});
    let project = definition(&base, "cpt-sh", d);
    let s = |p: &Path| p.to_str().unwrap().to_owned();
    let env = vec![
        ("DEV_MCP_ALLOWED_ROOT", s(&repo)),
        ("DEV_MCP_DEFAULT_DIR", s(&repo)),
        ("DEV_MCP_TREES", s(&base.join("c/trees"))),
        ("DEV_MCP_MIN_FREE_GB", "0".to_owned()),
        ("DEV_MCP_MIN_FREE_MEM_GB", "0".to_owned()),
        ("DEV_MCP_PROJECT", project),
    ];
    let path = std::env::var("PATH").unwrap();
    let run = |out: &str, err: &str| {
        fs::write(&says, out).unwrap();
        fs::write(base.join("says.err"), err).unwrap();
        call(&env, &path, "test", json!({}))
    };

    // A child's output broke the `test … FAILED` line: the closing list still names it, and
    // an indented line elsewhere in the output is no test.
    let broken = "running 2 tests\ntest a::good ... ok\ntest a::bad ... the child said\n    indented\nFAILED\n\n\
                  failures:\n    a::bad\n\ntest result: FAILED. 1 passed; 1 failed\n";
    let v = run(broken, "");
    assert_eq!((v["status"].as_str(), &v["failed_tests"], v["summary"].as_str()), (Some("failure"), &json!(["a::bad"]), Some("failed: a::bad")), "{v}");
    // Both ways at once: the name once.
    let v = run(&broken.replace("the child said\n    indented\n", ""), "");
    assert_eq!(v["failed_tests"], json!(["a::bad"]), "{v}");

    // Nothing names a test and no block matches: the last lines, where the run says why it
    // stopped.
    let v = run("running 1 test\n", "the test binary was killed (signal: 9, SIGKILL)\n");
    let summary = v["summary"].as_str().unwrap();
    assert!(v["status"] == "failure" && v["failed_tests"] == json!([]) && summary.ends_with("(signal: 9, SIGKILL)"), "{v}");
    assert!(summary.len() <= 240, "{summary}");
}

/// A second project, small and in another language (Python's unittest), goes the whole way
/// with the kit as it is: prepare (its tree), the tests (in full, one target, a filter; a
/// failure read the way its definition says), the checks, the pull request. Its build output
/// goes where its definition says and is never published.
#[test]
fn a_project_in_another_language_goes_from_its_tree_to_a_pull_request_with_the_same_kit() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (repo, remote, bin, trees) = (base.join("c/repo"), base.join("remote.git"), base.join("bin"), base.join("c/trees"));
    let (notes, failures) = (base.join("c/work/changes"), base.join("c/work/failures"));
    for d in [&repo, &bin, &notes] {
        fs::create_dir_all(d).unwrap();
    }
    git(&base, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    git(&repo, &["init", "-q", "-b", "main"]);
    tree::write(&repo, "cart.py", "def total(prices):\n    return sum(prices)\n");
    tree::write(
        &repo,
        "tests/test_cart.py",
        "import os, sys, unittest\nsys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))\nimport cart\n\n\n\
         class CartTest(unittest.TestCase):\n    def test_total(self):\n        self.assertEqual(cart.total([1, 2]), 3)\n\n    def test_empty(self):\n        self.assertEqual(cart.total([]), 0)\n",
    );
    tree::write(&repo, "CONTRIBUTING.md", "Prices are integers.\n");
    git(&repo, &["add", "."]);
    git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "shop"]);
    git(&repo, &["remote", "add", "origin", remote.to_str().unwrap()]);
    git(&repo, &["push", "-q", "origin", "main"]);
    tree::program(&bin.join("gh"), "#!/bin/sh\necho https://github.com/o/shop/pull/3\n");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // The operator's definition of this project: nothing of it is in the kit.
    let body = json!({
        "test": {"argv": ["python3", "-m", "unittest", "discover", "-s", "tests"], "target": ["-p", "{target}"], "filter": ["-k", "{filter}"]},
        "checks": [{"name": "compile", "argv": ["python3", "-m", "py_compile", "cart.py"]}],
        "build": {"output": ".out", "env": {"PYTHONPYCACHEPREFIX": "{output}/pycache"}},
        "failures": {"names": "^(?:FAIL|ERROR): (\\S+)", "blocks": ["^={20,}\\n(?:FAIL|ERROR): .*?(?=^={20,}$|^-{20,}\\nRan |\\Z)"]},
        "skills": ["shop-conventions"],
        "documents": ["CONTRIBUTING.md"]
    });
    let project = definition(&base, "shop", body.clone());
    let mut whole = body;
    whole["schema"] = json!("cpt.dev-project/1");
    whole["name"] = json!("shop");
    schema::validate(&kit().join("schemas/cpt.dev-project-1.schema.json"), &whole);
    let s = |p: &Path| p.to_str().unwrap().to_owned();
    let mut env = vec![
        ("DEV_MCP_ALLOWED_ROOT", s(&repo)),
        ("DEV_MCP_DEFAULT_DIR", s(&repo)),
        ("DEV_MCP_TREES", s(&trees)),
        ("DEV_MCP_NOTES", s(&notes)),
        ("DEV_MCP_FAILURES", s(&failures)),
        ("DEV_MCP_MIN_FREE_GB", "0".to_owned()),
        ("DEV_MCP_MIN_FREE_MEM_GB", "0".to_owned()),
    ];
    // prepare. Without a definition no tree is made: the answer says what to write.
    let v = call(&env, &path, "workspace", json!({"matter": "m1"}));
    let said = v["summary"].as_str().unwrap();
    assert_eq!(v["status"], "error", "{v}");
    assert!(said.contains("DEV_MCP_PROJECT") && said.contains("cpt.dev-project/1") && said.contains("\"test\""), "{v}");
    assert!(!trees.join("m1").exists());
    env.push(("DEV_MCP_PROJECT", project));
    assert_eq!(call(&env, &path, "workspace", json!({"matter": "m1"}))["status"], "success");
    let m1 = trees.join("m1");
    // What the implementer is told: the commands, the skills, the documents to follow.
    let v = call(&env, &path, "project", json!({"matter": "m1"}));
    assert_eq!((v["name"].as_str(), &v["skills"]), (Some("shop"), &json!(["shop-conventions"])), "{v}");
    assert_eq!((&v["documents"], &v["missing_documents"]), (&json!(["CONTRIBUTING.md"]), &json!([])), "{v}");

    // The implementer's change, wrong at first: the full run fails, and the failure is read
    // as this project's test tool writes it.
    fs::write(m1.join("cart.py"), "def total(prices):\n    return sum(prices) + (1 if prices else 0)\n").unwrap();
    let v = call(&env, &path, "test", json!({"matter": "m1"}));
    assert_eq!((v["status"].as_str(), &v["failed_tests"]), (Some("failure"), &json!(["test_total"])), "{v}");
    assert_eq!(v["command"], "python3 -m unittest discover -s tests", "{v}");
    let kept = failures.join("m1.md");
    let text = fs::read_to_string(&kept).unwrap();
    assert!(text.contains("Failed: test_total") && text.contains("AssertionError") && !text.contains("Ran 2 tests"), "{text}");
    // One target, and a filter, each put where the definition says; neither is the suite.
    let v = call(&env, &path, "test", json!({"matter": "m1", "target": "test_cart.py"}));
    assert_eq!(v["status"], "failure", "{v}");
    assert_eq!(v["command"], "python3 -m unittest discover -s tests -p test_cart.py", "{v}");
    let v = call(&env, &path, "test", json!({"matter": "m1", "filter": "test_empty"}));
    assert_eq!(v["status"], "success", "{v}");
    assert_eq!(v["command"], "python3 -m unittest discover -s tests -k test_empty", "{v}");
    assert!(kept.exists());
    // A target or a filter is one plain argument: never an option, never a shell line.
    let long = "x".repeat(201);
    for (what, value) in [("target", "--failfast"), ("filter", "-v"), ("filter", "a\nb"), ("target", long.as_str())] {
        let mut args = json!({"matter": "m1"});
        args[what] = json!(value);
        let v = call(&env, &path, "test", args);
        assert!(v["status"] == "error" && v["summary"].as_str().unwrap().contains("does not begin with '-'"), "{what}: {v}");
    }
    let v = call(&env, &path, "test", json!({"matter": "m1", "target": "none.py; touch pwned; $(touch pwned)"}));
    assert_eq!(v["command"], "python3 -m unittest discover -s tests -p none.py; touch pwned; $(touch pwned)", "{v}");
    assert!(!m1.join("pwned").exists() && !repo.join("pwned").exists(), "no shell read it");

    // Fixed: the full run passes and the kept failure goes; then the operator's checks.
    fs::write(m1.join("cart.py"), "def total(prices):\n    return sum(list(prices))\n").unwrap();
    assert_eq!(call(&env, &path, "test", json!({"matter": "m1"}))["status"], "success");
    assert!(!kept.exists());
    let v = call(&env, &path, "checks", json!({"matter": "m1"}));
    assert_eq!((v["status"].as_str(), v["checks"][0]["name"].as_str()), (Some("success"), Some("compile")), "{v}");
    // The build's output went where the definition says (not into the sources).
    assert!(m1.join(".out/pycache").is_dir() && !m1.join("__pycache__").exists() && !m1.join("tests/__pycache__").exists());

    // publish: the change, and none of the build's output or its lock.
    fs::write(notes.join("m1.md"), "# Sum a list of prices\n").unwrap();
    let v = call(&env, &path, "publish", json!({"matter": "m1"}));
    assert_eq!((v["status"].as_str(), v["pr"].as_str(), v["repo"].as_str()), (Some("success"), Some("3"), Some("o/shop")), "{v}");
    let branch = v["branch"].as_str().unwrap();
    let files = Command::new("git").args(["--git-dir", remote.to_str().unwrap(), "ls-tree", "-r", "--name-only", branch]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&files.stdout).trim(), "CONTRIBUTING.md\ncart.py\ntests/test_cart.py");
    let shown = Command::new("git").args(["--git-dir", remote.to_str().unwrap(), "show", &format!("{branch}:cart.py")]).output().unwrap();
    assert!(String::from_utf8_lossy(&shown.stdout).contains("sum(list(prices))"));
}

/// What git says in `dir`.
fn said(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}

/// A matter m1 whose tree was made before main moved: a real remote, and another checkout
/// from which main moves. The project's test passes only where main's news is.
struct Moving {
    _t: tempfile::TempDir,
    base: std::path::PathBuf,
    m1: std::path::PathBuf,
    env: Vec<(&'static str, String)>,
    path: String,
}

const LINES: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";

impl Moving {
    fn new() -> Self {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (repo, bin, notes) = (base.join("c/repo"), base.join("bin"), base.join("c/work/changes"));
        for d in [&repo, &bin, &notes] {
            fs::create_dir_all(d).unwrap();
        }
        git(&base, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        git(&repo, &["init", "-q", "-b", "main"]);
        tree::write(&repo, "shared.txt", LINES);
        tree::write(&repo, "gone.txt", "old\n");
        git(&repo, &["add", "."]);
        git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "first"]);
        git(&repo, &["remote", "add", "origin", base.join("remote.git").to_str().unwrap()]);
        git(&repo, &["push", "-q", "origin", "main"]);
        git(&base, &["clone", "-q", "remote.git", "other"]);
        tree::program(&bin.join("gh"), &format!("#!/bin/sh\necho \"$*\" >> {}\necho https://github.com/o/r/pull/8\n", base.join("gh.log").display()));
        let s = |p: &Path| p.to_str().unwrap().to_owned();
        let env = vec![
            ("DEV_MCP_ALLOWED_ROOT", s(&repo)),
            ("DEV_MCP_DEFAULT_DIR", s(&repo)),
            ("DEV_MCP_TREES", s(&base.join("c/trees"))),
            ("DEV_MCP_NOTES", s(&notes)),
            ("DEV_MCP_FAILURES", s(&base.join("c/work/failures"))),
            ("DEV_MCP_PROJECT", definition(&base, "p", json!({"test": {"argv": ["grep", "-q", "news", "news.txt"]}}))),
            ("DEV_MCP_MIN_FREE_GB", "0".to_owned()),
            ("DEV_MCP_MIN_FREE_MEM_GB", "0".to_owned()),
        ];
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let m = Moving { _t: t, m1: base.join("c/trees/m1"), base, env, path };
        assert_eq!(m.call("workspace", json!({"matter": "m1"}))["status"], "success");
        m
    }

    fn call(&self, tool: &str, args: Value) -> Value {
        call(&self.env, &self.path, tool, args)
    }

    /// The full run as the process's verify asks for it.
    fn verify(&self) -> Value {
        self.call("test", json!({"matter": "m1", "newest_base": true}))
    }

    /// Main moves on the remote: `text` in `file` (none: the file goes). Its commit.
    fn main_moves(&self, changes: &[(&str, Option<&str>)]) -> String {
        let other = self.base.join("other");
        for (file, text) in changes {
            match text {
                Some(text) => tree::write(&other, file, text),
                None => fs::remove_file(other.join(file)).unwrap(),
            }
        }
        git(&other, &["add", "-A"]);
        git(&other, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "main moved"]);
        git(&other, &["push", "-q", "origin", "main"]);
        said(&other, &["rev-parse", "HEAD"])
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.m1.join(file)).unwrap()
    }

    fn report(&self) -> std::path::PathBuf {
        self.base.join("c/work/failures/m1.md")
    }
}

#[test]
fn the_full_run_tests_the_change_on_the_newest_main() {
    let m = Moving::new();
    tree::write(&m.m1, "shared.txt", &LINES.replace("one", "mine"));
    tree::write(&m.m1, "new.txt", "new\n");
    let main = m.main_moves(&[("shared.txt", Some(&LINES.replace("seven", "theirs"))), ("news.txt", Some("news\n"))]);
    // The implementer's own run is of its tree as it is.
    let v = m.call("test", json!({"matter": "m1"}));
    assert!(v["status"] == "failure" && v["base"].is_null() && !m.m1.join("news.txt").exists(), "{v}");
    // cpt's is of the change on the newest main, and says which main it was.
    let v = m.verify();
    assert_eq!((v["status"].as_str(), v["base"].as_str()), (Some("success"), Some(main.as_str())), "{v}");
    assert_eq!(m.read("shared.txt"), LINES.replace("one", "mine").replace("seven", "theirs"));
    assert_eq!(m.read("new.txt"), "new\n");
    // The change, and only it, is what differs from that main; it is still to be committed.
    assert_eq!(said(&m.m1, &["rev-parse", "HEAD"]), main);
    assert_eq!(said(&m.m1, &["status", "--porcelain", "--", ".", ":(exclude).sf-target.lock"]), "M shared.txt\n?? new.txt");
    // Main has not moved since: nothing to bring over.
    assert_eq!(m.verify()["status"], "success");
    assert_eq!(said(&m.m1, &["rev-parse", "HEAD"]), main);
    // It is a matter's tree that is brought over, never the shared checkout.
    assert_eq!(m.call("test", json!({"newest_base": true}))["status"], "error");
}

/// With `tested` (the process's verify) only the tree the last full run that passed was of goes
/// on: a tree written since is a failure for the implementer, and nothing is run or brought
/// over. A matter with nothing noted (under way before the note was kept, an open pull request
/// among them) is tested as it is, and noted from then on.
#[test]
fn verify_goes_on_only_with_the_tree_the_last_full_run_passed_on() {
    let m = Moving::new();
    let verify = || m.call("test", json!({"matter": "m1", "newest_base": true, "tested": true}));
    tree::write(&m.m1, "news.txt", "news\n");
    let v = verify();
    assert!(v["status"] == "success" && v["tested"].is_null() && v["tree"].is_string(), "nothing noted: the run is the test: {v}");
    let first = v["tree"].clone();
    // A full run that passes (cpt's own, before the review) notes its tree: that tree goes on.
    tree::write(&m.m1, "more.txt", "more\n");
    let tested = m.call("test", json!({"matter": "m1"}));
    assert!(tested["status"] == "success" && tested["tree"].is_string() && tested["tree"] != first, "{tested}");
    let v = verify();
    assert_eq!((v["status"].as_str(), v["tree"].as_str(), v["tested"].as_str()), (Some("success"), tested["tree"].as_str(), tested["tree"].as_str()), "{v}");
    // A write since that run (by hand, by anything) is refused, and said why.
    tree::write(&m.m1, "late.txt", "late\n");
    let v = verify();
    assert!(v["status"] == "failure" && v["command"].is_null() && v["tested"] == tested["tree"], "{v}");
    assert!(fs::read_to_string(m.report()).unwrap().contains("changed since its last full run passed"));
    // Tested again (delivered again): it goes on.
    assert_eq!(m.call("test", json!({"matter": "m1"}))["status"], "success");
    assert_eq!(verify()["status"], "success");
}

#[test]
fn a_conflict_with_the_newest_main_goes_back_with_both_sides_and_loses_nothing() {
    let m = Moving::new();
    tree::write(&m.m1, "shared.txt", &LINES.replace("one", "mine"));
    tree::write(&m.m1, "gone.txt", "kept by me\n");
    tree::write(&m.m1, "new.txt", "new\n");
    let main = m.main_moves(&[("shared.txt", Some(&LINES.replace("one", "theirs"))), ("gone.txt", None), ("news.txt", Some("news\n"))]);
    let v = m.verify();
    assert_eq!((v["status"].as_str(), v["failed"].as_str(), v["report"].as_str()), (Some("failure"), Some("conflict"), m.report().to_str()), "{v}");
    assert_eq!(v["conflicts"], json!(["gone.txt", "shared.txt"]), "{v}");
    assert!(v["command"].is_null(), "nothing was tested: {v}");
    let text = fs::read_to_string(m.report()).unwrap();
    assert!(text.contains(": mine\n") && text.contains(": theirs\n") && text.contains("modify/delete"), "{text}");
    // The tree holds both sides too, and what did not conflict; the change as it was is kept.
    let shared = m.read("shared.txt");
    assert!(shared.contains("mine\n=======\ntheirs\n") && shared.ends_with("two\nthree\nfour\nfive\nsix\nseven\n"), "{shared}");
    assert_eq!((m.read("gone.txt").as_str(), m.read("new.txt").as_str(), m.read("news.txt").as_str()), ("kept by me\n", "new\n", "news\n"));
    assert_eq!(said(&m.m1, &["show", "refs/worktree/cpt-sf/change:shared.txt"]), LINES.replace("one", "mine").trim());
    // Marks left in the tree are not tested, though the project's tests would pass.
    let v = m.verify();
    assert_eq!((v["status"].as_str(), &v["conflicts"]), (Some("failure"), &json!(["shared.txt"])), "{v}");
    assert!(fs::read_to_string(m.report()).unwrap().contains(": theirs\n"));
    // Resolved: tested, with both in it, and the report goes.
    tree::write(&m.m1, "shared.txt", &LINES.replace("one", "mine and theirs"));
    let v = m.verify();
    assert_eq!((v["status"].as_str(), v["base"].as_str()), (Some("success"), Some(main.as_str())), "{v}");
    assert!(!m.report().exists());
    assert_eq!(m.read("shared.txt"), LINES.replace("one", "mine and theirs"));
}

#[test]
fn a_main_out_of_reach_is_an_error_and_the_tree_is_as_it_was() {
    let m = Moving::new();
    tree::write(&m.m1, "shared.txt", &LINES.replace("one", "mine"));
    // The tests would pass: they are not run on a main nobody could ask for.
    tree::write(&m.m1, "news.txt", "news\n");
    let before = said(&m.m1, &["rev-parse", "HEAD"]);
    let (there, away) = (m.base.join("remote.git"), m.base.join("away.git"));
    fs::rename(&there, &away).unwrap();
    let v = m.verify();
    assert!(v["status"] == "error" && v["summary"].as_str().unwrap().contains("could not be fetched"), "{v}");
    assert_eq!(said(&m.m1, &["rev-parse", "HEAD"]), before);
    assert_eq!(m.read("shared.txt"), LINES.replace("one", "mine"));
    assert!(!m.report().exists(), "nothing for the implementer to fix");
    fs::rename(&away, &there).unwrap();
    assert_eq!(m.verify()["status"], "success", "asked again once it is there");
}

#[test]
fn a_branch_under_review_gets_main_by_a_merge_and_is_never_force_pushed() {
    let m = Moving::new();
    let remote = m.base.join("remote.git");
    let publish = || m.call("publish", json!({"matter": "m1"}));
    tree::write(&m.m1, "shared.txt", &LINES.replace("one", "mine"));
    let v = publish();
    assert_eq!(v["status"], "success", "{v}");
    let branch = v["branch"].as_str().unwrap().to_owned();
    assert!(fs::read_to_string(m.base.join("gh.log")).unwrap().contains("never force-pushed"), "the pull request says it");
    let reviewed = said(&remote, &["rev-parse", &branch]);

    // Main now conflicts with what was pushed; the round adds a file.
    let main = m.main_moves(&[("shared.txt", Some(&LINES.replace("one", "theirs"))), ("news.txt", Some("news\n"))]);
    tree::write(&m.m1, "new.txt", "asked for\n");
    let v = m.verify();
    assert_eq!((v["status"].as_str(), &v["conflicts"]), (Some("failure"), &json!(["shared.txt"])), "{v}");
    tree::write(&m.m1, "shared.txt", &LINES.replace("one", "mine and theirs"));
    assert_eq!(m.verify()["status"], "success");
    let v = publish();
    assert_eq!((v["status"].as_str(), v["branch"].as_str(), v["updated"].as_bool()), (Some("success"), Some(branch.as_str()), Some(true)), "{v}");
    // What was reviewed and main are both in the branch; the round's commit is on the merge.
    for within in [&reviewed, &main] {
        git(&remote, &["merge-base", "--is-ancestor", within, &branch]);
    }
    assert_eq!(said(&remote, &["rev-parse", &format!("{branch}^^1"), &format!("{branch}^^2")]), format!("{reviewed}\n{main}"));
    assert_eq!(said(&remote, &["show", &format!("{branch}:shared.txt")]), LINES.replace("one", "mine and theirs").trim());
    assert_eq!(said(&remote, &["show", &format!("{branch}:new.txt")]), "asked for");
    // No conflict marks in the history: the merge holds main's version of the file.
    assert_eq!(said(&remote, &["show", &format!("{branch}^:shared.txt")]), LINES.replace("one", "theirs").trim());

    // Main moves again and the round has nothing else to change: the merge alone is pushed, once.
    let main = m.main_moves(&[("more.txt", Some("more\n"))]);
    assert_eq!(m.verify()["status"], "success");
    assert_eq!(publish()["status"], "success");
    assert_eq!(said(&remote, &["rev-parse", &format!("{branch}^2")]), main);
    let v = publish();
    assert!(v["status"] == "failure" && v["summary"].as_str().unwrap().contains("nothing to publish"), "{v}");
}

/// What publish leaves out is exactly the build's output folder, what is in it, and its lock,
/// whatever the definition names the folder: a path that only begins with that name is a
/// change, and so is what lies beside a nested folder.
#[test]
fn publish_leaves_out_the_build_output_alone_whatever_the_definition_names_it() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (repo, remote, bin) = (base.join("c/repo"), base.join("remote.git"), base.join("bin"));
    for d in [&repo, &bin] {
        fs::create_dir_all(d).unwrap();
    }
    git(&base, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("README.md"), "v1\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "readme"]);
    git(&repo, &["remote", "add", "origin", remote.to_str().unwrap()]);
    tree::program(&bin.join("gh"), "#!/bin/sh\necho https://example.invalid/pull/7\n");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let env = |name: &str, output: &str| {
        vec![
            ("DEV_MCP_ALLOWED_ROOT", repo.to_str().unwrap().to_owned()),
            ("DEV_MCP_DEFAULT_DIR", repo.to_str().unwrap().to_owned()),
            ("DEV_MCP_PROJECT", definition(&base, name, json!({"test": {"argv": ["true"]}, "build": {"output": output}}))),
        ]
    };
    let current =
        || String::from_utf8_lossy(&Command::new("git").args(["branch", "--show-current"]).current_dir(&repo).output().unwrap().stdout).trim().to_owned();
    let published = |branch: &str| {
        let o = Command::new("git").args(["--git-dir", remote.to_str().unwrap(), "ls-tree", "-r", "--name-only", branch]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_owned()
    };

    // A nested folder. Nothing but build output and its lock: nothing to publish, and no
    // branch is made (git names the folder above it, `build/`, when it is not asked further).
    let nested = env("nested", "build/out");
    tree::write(&repo, "build/out/blob", "built\n");
    tree::write(&repo, "build/out.lock", "");
    let v = call(&nested, &path, "publish", json!({}));
    assert!(v["status"] == "failure" && v["summary"].as_str().unwrap().contains("nothing to publish"), "{v}");
    assert_eq!(current(), "main");
    // What lies beside it is a change, and the only one published.
    tree::write(&repo, "build/notes.md", "beside the output\n");
    let v = call(&nested, &path, "publish", json!({}));
    assert_eq!(v["status"], "success", "{v}");
    assert_eq!(published(v["branch"].as_str().unwrap()), "README.md\nbuild/notes.md");
    fs::remove_dir_all(repo.join("build")).unwrap();

    // A folder whose name other paths begin with.
    let prefix = env("prefix", "target");
    tree::write(&repo, "target/blob", "built\n");
    tree::write(&repo, "target.lock", "");
    let v = call(&prefix, &path, "publish", json!({}));
    assert!(v["status"] == "failure" && v["summary"].as_str().unwrap().contains("nothing to publish"), "{v}");
    tree::write(&repo, "target_notes.md", "a change\n");
    tree::write(&repo, "targets/list.md", "another\n");
    // A branch is named after the second it is made in: not the one of the publish above.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let v = call(&prefix, &path, "publish", json!({}));
    assert_eq!(v["status"], "success", "{v}");
    assert_eq!(published(v["branch"].as_str().unwrap()), "README.md\ntarget_notes.md\ntargets/list.md");
    assert!(repo.join("target/blob").is_file(), "the output stays where it is");
}

/// The definition in force is the operator's: one a session could write (in the checkout,
/// the compartment's folder) or one in the kit's own folder is refused, and so is one that
/// is not a definition, each with what is wrong. The checks have one place.
#[test]
fn a_definition_a_session_could_write_or_a_wrong_one_is_refused_with_what_to_write() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (repo, trees) = (base.join("c/repo"), base.join("c/trees"));
    fs::create_dir_all(&repo).unwrap();
    let path = std::env::var("PATH").unwrap();
    let s = |p: &Path| p.to_str().unwrap().to_owned();
    let env = |project: &str, more: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
        let mut e = vec![
            ("DEV_MCP_ALLOWED_ROOT", s(&repo)),
            ("DEV_MCP_DEFAULT_DIR", s(&repo)),
            ("DEV_MCP_TREES", s(&trees)),
            ("DEV_MCP_MIN_FREE_GB", "0".to_owned()),
            ("DEV_MCP_MIN_FREE_MEM_GB", "0".to_owned()),
            ("DEV_MCP_PROJECT", project.to_owned()),
        ];
        e.extend(more.iter().map(|(k, v)| (*k, (*v).to_owned())));
        e
    };
    let refused = |e: &[(&'static str, String)], says: &str| {
        for tool in ["test", "checks", "project", "publish"] {
            let v = call(e, &path, tool, json!({}));
            assert!(v["status"] == "error" && v["summary"].as_str().unwrap().contains(says), "{tool}, {says}: {v}");
        }
    };
    let outside = definition(&base, "good", json!({"test": {"argv": ["true"]}}));
    assert_eq!(call(&env(&outside, &[]), &path, "test", json!({}))["status"], "success");

    // Where a session writes, or the kit's own folder: not the operator's file.
    let whole = fs::read_to_string(&outside).unwrap();
    for inside in [repo.join("project.json"), base.join("c/work/project.json"), trees.join("m1/project.json")] {
        tree::w(&inside, &whole);
        refused(&env(&s(&inside), &[]), "is inside");
    }
    refused(&env(&s(&kit().join("schemas/cpt.dev-project-1.schema.json")), &[]), "the kit's own folder");
    // A link kept outside that leads inside is where it leads.
    let link = base.join("defs/link.json");
    std::os::unix::fs::symlink(repo.join("project.json"), &link).unwrap();
    refused(&env(&s(&link), &[]), "is inside");
    refused(&env("defs/good.json", &[]), "absolute path");
    refused(&env(&s(&base.join("defs/none.json")), &[]), "none.json");
    // The checks have one place: the former setting beside a definition is said, not merged.
    refused(&env(&outside, &[("DEV_MCP_CHECKS", r#"[{"name": "lint", "argv": ["true"]}]"#)]), "move its list to \"checks\"");

    // Not a definition: each refusal names what is wrong.
    tree::w(&base.join("defs/text.json"), "test = [\"true\"]\n");
    refused(&env(&s(&base.join("defs/text.json")), &[]), "is not JSON");
    for (wrong, says) in [
        (json!({"test": {"argv": "make test"}}), "not a shell line"),
        (json!({"test": {"argv": []}}), "test.argv"),
        (json!({"tests": {"argv": ["true"]}, "test": {"argv": ["true"]}}), "unknown key 'tests'"),
        (json!({"test": {"argv": ["true"], "target": ["--only"]}}), "{target} once"),
        (json!({"test": {"argv": ["true"], "filter": ["{filter}", "{filter}"]}}), "{filter} once"),
        (json!({"test": {"argv": ["true"]}, "checks": [{"name": "x", "argv": ["true"], "shell": true}]}), "unknown key 'shell'"),
        (json!({"test": {"argv": ["true"]}, "build": {"output": "../elsewhere"}}), "build.output"),
        (json!({"test": {"argv": ["true"]}, "build": {"output": ".git"}}), "build.output"),
        (json!({"test": {"argv": ["true"]}, "build": {"env": {"GH_TOKEN": "x"}}}), "build.env"),
        (json!({"test": {"argv": ["true"]}, "build": {"env": {"CPT_SESSION": "x"}}}), "build.env"),
        (json!({"test": {"argv": ["true"]}, "failures": {"names": "FAILED"}}), "a group for the name"),
        (json!({"test": {"argv": ["true"]}, "failures": {"blocks": ["("]}}), "not a regular expression"),
        (json!({"test": {"argv": ["true"]}, "documents": ["/etc/passwd"]}), "documents[0]"),
        (json!({"test": {"argv": ["true"]}, "merge": {"by_person": ["../x"]}}), "merge.by_person[0]"),
        (json!({"test": {"argv": ["true"]}, "merge": {"by_persons": [".github"]}}), "unknown key 'by_persons'"),
        (json!({"test": {"argv": ["true"]}, "skills": ["../x"]}), "skills"),
        (json!({"schema": "cpt.dev-project/2", "test": {"argv": ["true"]}}), "schema is"),
    ] {
        refused(&env(&definition(&base, "wrong", wrong), &[]), says);
    }
    // With no way declared to run one target, a target is refused: nothing is guessed.
    let v = call(&env(&outside, &[]), &path, "test", json!({"target": "one"}));
    assert!(v["status"] == "error" && v["summary"].as_str().unwrap().contains("declares no way to run one target"), "{v}");
    // No failures declared: the end of the output is what is shown.
    let plain = definition(&base, "plain", json!({"test": {"argv": ["sh", "-c", "echo first; echo the last line; exit 1"]}}));
    let v = call(&env(&plain, &[]), &path, "test", json!({}));
    assert!(v["status"] == "failure" && v["failed_tests"] == json!([]) && v["summary"].as_str().unwrap().contains("the last line"), "{v}");
}

/// The kit names no language and no project: what `cpt kit install` places (its manifest,
/// process, programs and skill) holds none of the words of a build or test tool. The one
/// exception is the test tool's former name, which the connector still answers. cpt's own
/// definition and skill are kept apart from the kit.
#[test]
fn the_kit_names_no_language_and_cpts_own_definition_is_apart_from_it() {
    let (k, _) = cpt::kit::load(&kit()).unwrap();
    // Every file in the kit's folder, listed by kit.toml or not: a leftover names a language
    // as much as an installed file does. The README alone is left out: its examples and its
    // steps for moving from version 1 have to name what a project runs.
    let mut files = Vec::new();
    let mut folders = vec![kit()];
    while let Some(d) = folders.pop() {
        for p in fs::read_dir(&d).unwrap().flatten().map(|e| e.path()) {
            if p.is_dir() {
                folders.push(p);
            } else if p != kit().join("README.md") {
                files.push(p);
            }
        }
    }
    for listed in k.processes.iter().chain(&k.programs) {
        assert!(files.contains(&kit().join(listed)), "{listed}");
    }
    assert!(files.len() >= 6, "{files:?}");
    let former = "cargo_test";
    for f in &files {
        let mut text = fs::read_to_string(f).unwrap().to_lowercase();
        if f.ends_with("bin/dev-mcp.py") {
            assert!(text.contains(former), "the former name is answered");
            text = text.replace(former, "");
        }
        let words: Vec<&str> = text.split(|c: char| !c.is_ascii_alphanumeric()).collect();
        for tool in ["cargo", "rust", "rustc", "clippy", "pytest", "unittest", "npm", "gradle", "maven"] {
            assert!(!words.contains(&tool), "{} names {tool}", f.display());
        }
        let name = f.strip_prefix(kit()).unwrap().to_string_lossy().to_lowercase();
        assert!(!name.contains("rust") && !name.contains("cargo"), "{name}");
    }
    assert_eq!(k.skills, ["skills/implementer", "skills/scout"]);
    // cpt's own: one definition file like any project's, outside the kit's folder.
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/self-improvement");
    assert!(!own.starts_with(kit()) && own.join("cpt.json").is_file() && own.join("skills/rust-implementer/SKILL.md").is_file());
}

#[test]
fn the_local_status_flags_failed_work_and_counts_only_fresh_tokens() {
    let read = |input: &str| {
        let mut child = Command::new("python3")
            .arg(kit().join("bin/factory-status.py"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    };
    let work = json!({"schema":"cpt.work-list/2","items":[{"compartment":"demo","work":"w3","stands":"due","last_error":"private details"}]});
    let row =
        json!({"key":{"work":"demo/w3","role":"check","model":"small"},"tokens":{"input":2,"cache_read":1000,"cache_write":3,"cache_write_1h":4,"output":5}});
    let cost = json!({"schema":"cpt.cost/1","rows":[row,row]});
    let out = read(&format!("{work}\n{cost}"));
    assert_eq!(out.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["attention"][0]["recorded_tokens"], 28);
    assert!(!v.to_string().contains("private details"));
    assert_eq!(read(&work.to_string()).status.code(), Some(2));
    assert!(read(&format!("{}\n{cost}", json!({"schema":"cpt.work-list/2","items":[]}))).status.success());
}
