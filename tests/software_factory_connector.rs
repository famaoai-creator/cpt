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
#[path = "support/tree.rs"]
mod tree;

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
    tree::program(&bin.join("gh"), &format!("#!/bin/sh\nprintf '%s\\n' \"$@\" >> {}\necho https://example.invalid/pull/7\n", log.display()));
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
    // A "build": output in its target, and what it was given.
    let check = r#"[{"name": "build", "argv": ["sh", "-c", "mkdir -p \"$CARGO_TARGET_DIR\" && head -c 200000 /dev/zero > \"$CARGO_TARGET_DIR/blob\" && echo jobs=$CARGO_BUILD_JOBS debug=$CARGO_PROFILE_DEV_DEBUG"]}]"#;
    let env = |more: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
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

/// The kit's own process passes cpt's check (its states, edges, binds and slots).
#[test]
fn the_kits_develop_process_passes_the_check() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/software-factory/processes/develop.toml");
    let o = tree::cpt().args(["process", "check", p.to_str().unwrap()]).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
    assert!(o.status.success() && v["ok"] == true, "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
}

/// A full run's failure says which tests failed and why, though cargo's own lines come after
/// them; it is kept for the implementer until a full run passes. The tests get no token, and
/// none of cpt's variables (a session's bridge, which starts the connector, has them).
#[test]
fn a_failed_run_is_kept_for_the_implementer_and_the_checkouts_code_gets_no_token() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (repo, bin, tree, failures) = (base.join("c/repo"), base.join("bin"), base.join("c/trees/m1"), base.join("c/work/failures"));
    for d in [&repo, &bin, &tree] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(tree.join("Cargo.toml"), "").unwrap();
    // A cargo that says what the file beside it says, then many lines on stderr.
    let says = base.join("says");
    tree::program(
        &bin.join("cargo"),
        &format!(
            "#!/bin/sh\necho \"token=$GH_TOKEN$GITHUB_TOKEN.\"\nenv | grep '^CPT_' && echo 'error: cpt variables'\ncat {s}\ni=0\nwhile [ $i -lt 100 ]; do echo \"     Running tests/t$i.rs (a/long/path/to/the/target)\" >&2; i=$((i+1)); done\n\
             grep -q -e FAILED -e '^error' {s} && exit 101\nexit 0\n",
            s = says.display()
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
        ("DEV_MCP_CHECKS", r#"[{"name": "lint", "argv": ["sh", "-c", "echo token=$GH_TOKEN. cpt=$(env | grep -c ^CPT_). broken; exit 1"]}]"#.to_owned()),
        ("GH_TOKEN", "t0ken-one".to_owned()),
        ("GITHUB_TOKEN", "t0ken-two".to_owned()),
        ("CPT_RUN", "run-1".to_owned()),
        ("CPT_SESSION", "company-b".to_owned()),
        ("CPT_CONFIG_DIR", s(&base.join("operators"))),
    ];
    let kept = failures.join("m1.md");
    let run = |text: &str, args: Value| {
        fs::write(&says, text).unwrap();
        call(&env, &path, "cargo_test", args)
    };
    let failed = "running 2 tests\ntest good ... ok\ntest a::bad ... FAILED\n\nfailures:\n\n---- a::bad stdout ----\nthread 'a::bad' panicked at src/x.rs:1:\nleft: 1\n\nfailures:\n    a::bad\n\ntest result: FAILED. 1 passed; 1 failed\n";
    let v = run(failed, json!({"matter": "m1"}));
    assert_eq!((v["status"].as_str(), &v["failed_tests"], v["report"].as_str()), (Some("failure"), &json!(["a::bad"]), kept.to_str()), "{v}");
    // Every package of the workspace, as the operator's checks and CI do.
    assert_eq!(v["command"], "cargo test --offline --workspace", "{v}");
    let text = fs::read_to_string(&kept).unwrap();
    assert!(text.contains("a::bad") && text.contains("panicked at src/x.rs:1") && !text.contains("Running tests/"), "{text}");
    // One test passing is not the suite passing; the suite passing is.
    run("test a::bad ... ok\n", json!({"matter": "m1", "filter": "a::bad"}));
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
    // A check's failure too, and no token reached either.
    run("error: x\n", json!({"matter": "m1"}));
    let v = call(&env, &path, "checks", json!({"matter": "m1"}));
    assert_eq!(v["status"], "failure", "{v}");
    let text = fs::read_to_string(&kept).unwrap();
    assert!(text.contains("checks: lint") && text.contains("token=. cpt=0. broken"), "{text}");
    // Long output is cut, and says so.
    run(&format!("error: {}\n", "x".repeat(50_000)), json!({"matter": "m1"}));
    let text = fs::read_to_string(&kept).unwrap();
    assert!(text.len() < 17_000 && text.contains("more characters cut"), "{}", text.len());
}
