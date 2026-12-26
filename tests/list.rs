//! The cpt tool `list`: a session with no shell finds what to read. It lists only folders it
//! may read, leaves out cpt's own files, and every listing is in the log.
use serde_json::{json, Value};
use std::fs;
#[path = "support/tree.rs"]
mod tree;
use tree::w;

#[test]
fn a_session_lists_what_it_may_read_and_nothing_else() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("work");
    w(&root.join(cpt::ROOT_FILE), "");
    w(&root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = []\n");
    w(&root.join("company-a/.label.toml"), "compartment = \"company-a\"\nallow = []\n");
    w(&root.join("company-b/inbox/pack/1-ledger/baseline.md"), "counts");
    w(&root.join("company-b/inbox/pack/2-decisions/decisions.json"), "[]");
    w(&root.join("company-b/inbox/pack/deep/a/b/c/far.md"), "far");
    w(&root.join("company-a/inbox/price.md"), "secret");
    fs::create_dir_all(base.join("state")).unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let server = cpt::mcp::Server {
        session: Some(b),
        run: Some("r-list".into()),
        cwd: root.join("company-b"),
        config_dir: None,
        state_dir: base.join("state"),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let call = |args: Value| -> Value {
        server.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "list", "arguments": args } })).unwrap()
    };
    let text = |v: &Value| v["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned();

    let v = call(json!({ "path": "inbox/pack" }));
    let t = text(&v);
    assert!(t.contains("1-ledger/baseline.md  (6 bytes)") && t.contains("2-decisions/decisions.json"), "{t}");
    // Three levels by default: what lies deeper is found by listing further down.
    assert!(t.contains("deep/a/b/") && !t.contains("far.md"), "{t}");
    assert!(text(&call(json!({ "path": "inbox/pack/deep", "depth": 8 }))).contains("a/b/c/far.md"));
    // The label is cpt's, not a file to read.
    assert!(!text(&call(json!({}))).contains(".label.toml"));
    // Another compartment's folder is refused, and the refusal is in the log.
    let v = call(json!({ "path": "../company-a/inbox" }));
    assert_eq!(v["result"]["isError"], true, "{v}");
    assert!(!text(&v).contains("price.md"));
    let log = cpt::audit::read(&root, None, None).unwrap();
    let listed: Vec<&Value> = log.iter().filter(|l| l["tool"] == "cpt list").collect();
    assert_eq!(listed.len(), 4);
    assert!(listed.iter().any(|l| l["allowed"] == false && l["path"].as_str().unwrap().ends_with("company-a/inbox")));
}

#[test]
fn an_agent_does_not_open_a_second_work_for_an_artifact_under_way() {
    use cpt::work::{self, Criterion};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("work");
    w(&root.join(cpt::ROOT_FILE), "");
    w(&root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = []\n");
    let dir = root.join("company-b");
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let p = work::place(Some(&b), &dir).unwrap();
    let art = || vec![Criterion::Artifact(dir.join("work/report.html"))];
    let first = work::open(&p, "the report", art(), "person:P").unwrap();
    let err = work::open(&p, "the report, again", art(), "agent:run-1").unwrap_err();
    assert!(err.contains(&first), "{err}");
    // The person (or a recipe) may still open what they mean to.
    assert!(work::open(&p, "a second report", art(), "person:P").is_ok());
}

/// The cpt tool `inspect`: a session with no shell checks the form of what it wrote (a CSV
/// with a byte order mark, its line endings), without the text, in its own compartment only.
#[test]
fn a_session_inspects_the_form_of_its_own_files() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("work");
    w(&root.join(cpt::ROOT_FILE), "");
    w(&root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = []\n");
    w(&root.join("company-a/.label.toml"), "compartment = \"company-a\"\nallow = []\n");
    fs::create_dir_all(root.join("company-b/work")).unwrap();
    fs::write(root.join("company-b/work/list.csv"), b"\xEF\xBB\xBFname,mail\r\nA,a@x\r\nB,b@x").unwrap();
    w(&root.join("company-a/inbox/price.md"), "secret\n");
    fs::create_dir_all(base.join("state")).unwrap();
    let server = cpt::mcp::Server {
        session: Some(cpt::CompartmentId::new("company-b").unwrap()),
        run: Some("r-inspect".into()),
        cwd: root.join("company-b"),
        config_dir: None,
        state_dir: base.join("state"),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let call = |args: Value| -> Value {
        server.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "inspect", "arguments": args } })).unwrap()
    };
    let text = |v: &Value| v["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned();
    let v = call(json!({ "path": "work/list.csv" }));
    let facts: Value = serde_json::from_str(&text(&v)).unwrap_or(Value::Null);
    assert_eq!(facts["bom"], "utf-8", "{v}");
    assert_eq!(facts["utf8"], true);
    assert_eq!(facts["lines"], 3);
    assert_eq!(facts["line_endings"], json!({ "lf": 0, "crlf": 2, "cr": 0 }));
    assert_eq!(facts["ends_with_line_ending"], false);
    assert!(!text(&v).contains("a@x"), "no text of the file");
    // Another compartment's file: refused, and in the log.
    let v = call(json!({ "path": "../company-a/inbox/price.md" }));
    assert_eq!(v["result"]["isError"], true, "{v}");
    let log = cpt::audit::read(&root, None, None).unwrap();
    let seen: Vec<&Value> = log.iter().filter(|l| l["tool"] == "cpt inspect").collect();
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().any(|l| l["allowed"] == false));
    assert_eq!(cpt::mcp::inspect_bytes(b"")["lines"], 0);
    assert_eq!(cpt::mcp::inspect_bytes(b"a\nb\n")["lines"], 2);
}

#[test]
fn search_is_literal_bounded_and_stays_in_the_launch_compartment() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("tree");
    let cwd = root.join("own");
    w(&root.join(cpt::ROOT_FILE), "");
    for name in ["own", "other", "own/nested"] {
        w(&root.join(name).join(".label.toml"), &format!("compartment = \"{}\"\n", name.replace('/', "-")));
        w(&root.join(name).join("file.rs"), "first\nfn foo() {}\n");
    }
    w(&cwd.join(".hidden"), "fn foo()");
    w(&cwd.join("target/build.rs"), "fn foo()");
    w(&cwd.join("binary"), "fn foo()\0");
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("other/file.rs"), cwd.join("alias")).unwrap();
    let server = cpt::mcp::Server {
        session: Some(cpt::CompartmentId::new("own").unwrap()),
        run: Some("run-1".into()),
        cwd: cwd.clone(),
        config_dir: None,
        state_dir: tmp.path().join("state"),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let call = |path: &str, query: &str| {
        server
            .handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"search","arguments":{"path":path,"query":query}}}))
            .unwrap()
    };
    let result = |v: Value| serde_json::from_str::<Value>(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        result(call(".", "foo()"))["matches"],
        json!([{"path":"file.rs","read_path":"file.rs","compartment":"own","compartment_path":"file.rs","line":2,"text":"fn foo() {}"}])
    );
    for path in ["../other", "..", ".hidden", "nested", "alias"] {
        assert_eq!(call(path, "foo")["result"]["isError"], true, "{path}");
    }
    assert_eq!(call(".", " ")["result"]["isError"], true);
    w(&cwd.join("many"), &"a.b\n".repeat(80));
    let r = result(call("many", "a.b"));
    assert_eq!(r["matches"].as_array().unwrap().len(), 40);
    assert_eq!(r["truncated"], true);
    w(&root.join("common/.label.toml"), "compartment = \"common\"\n");
    w(&root.join("common/ref.md"), "Shared Term\n");
    assert_eq!(
        result(
            server
                .handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                    "params":{"name":"search","arguments":{"path":"../common","query":"shared term","ignore_case":true,"glob":"*.md"}}}))
                .unwrap()
        )["matches"],
        json!([{"path":"ref.md","read_path":"../common/ref.md","compartment":"common","compartment_path":"ref.md","line":1,"text":"Shared Term"}])
    );
    // Without path: own, common, and the folder an agreement opens, each hit
    // naming its compartment; the rest of the owner's compartment stays out.
    w(&root.join(cpt::AGREEMENTS_FILE), "[[agreement]]\nid = \"nda-other\"\nowner = \"other\"\nreader = \"own\"\npath = \"share\"\n");
    w(&root.join("other/share/note.md"), "Shared Term from other\n");
    w(&root.join("other/secret.md"), "Shared Term secret\n");
    let call_args = |args: Value| server.handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search","arguments":args}})).unwrap();
    let r = result(call_args(json!({ "query": "shared term", "ignore_case": true })));
    let found: Vec<(&str, &str)> =
        r["matches"].as_array().unwrap().iter().map(|m| (m["compartment"].as_str().unwrap(), m["compartment_path"].as_str().unwrap())).collect();
    assert_eq!(found, [("common", "ref.md"), ("other", "share/note.md")], "{r}");
    assert!(!r.to_string().contains("secret"), "{r}");
    let r = result(call_args(json!({ "query": "shared term", "ignore_case": true, "scope": "agreements" })));
    assert_eq!(r["matches"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["matches"][0]["compartment"], "other", "{r}");
    let r = result(call_args(json!({ "query": "shared term", "ignore_case": true, "scope": "own" })));
    assert_eq!(r["matches"], json!([]), "{r}");
    // An agreement into a compartment nested in this one: the walk of this one leaves it out,
    // so its folder is searched on its own.
    w(&cwd.join(".label.toml"), "compartment = \"own\"\ninner = [\"nested\"]\n");
    w(&root.join(cpt::AGREEMENTS_FILE), "[[agreement]]\nid = \"nda-nested\"\nowner = \"own-nested\"\nreader = \"own\"\npath = \"share\"\n");
    w(&cwd.join("nested/share/note.md"), "Nested Term\n");
    let r = result(call_args(json!({ "query": "Nested Term" })));
    assert_eq!(
        r["matches"],
        json!([{"path":"note.md","read_path":"nested/share/note.md","compartment":"own-nested","compartment_path":"share/note.md","line":1,"text":"Nested Term"}]),
        "{r}"
    );
    // list with scope lists own, common, and active agreement folders with read-ready relative paths.
    let list_res = server.handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list","arguments":{"scope":"all-readable"}}})).unwrap();
    assert_eq!(list_res["result"]["isError"], false, "{list_res}");
    let list_text = list_res["result"]["content"][0]["text"].as_str().unwrap();
    assert!(list_text.contains("[own]") && list_text.contains("[common] ../common:") && list_text.contains("../common/ref.md"), "{list_text}");
    assert!(list_text.contains("[own-nested] nested/share:") && list_text.contains("nested/share/note.md"), "{list_text}");
    assert!(!list_text.contains("other/secret.md"), "{list_text}");
    // path and scope together are refused.
    let bad_list =
        server.handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list","arguments":{"path":".","scope":"own"}}})).unwrap();
    assert_eq!(bad_list["result"]["isError"], true, "{bad_list}");
    // A path that is not readable, and path with scope, say how to write one.
    for args in [
        json!({ "path": "../other", "query": "foo" }),
        json!({ "path": ".", "scope": "own", "query": "foo" }),
        json!({ "scope": "everything", "query": "foo" }),
    ] {
        let v = call_args(args);
        assert_eq!(v["result"]["isError"], true, "{v}");
        assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains("../common"), "{v}");
    }
    let log = cpt::audit::read(&root, None, None).unwrap();
    assert!(log.iter().any(|v| v["tool"] == "cpt search" && v["allowed"] == false));
    assert!(log.iter().any(|v| v["tool"] == "cpt search" && v["allowed"] == true && v["run"] == "run-1"));
}
