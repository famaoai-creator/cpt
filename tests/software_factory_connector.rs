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
    let env = |checks: &str| vec![("DEV_MCP_ALLOWED_ROOT", root.clone()), ("DEV_MCP_DEFAULT_DIR", root.clone()), ("DEV_MCP_NOTES", notes_s.clone()), ("DEV_MCP_CHECKS", checks.to_owned())];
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
