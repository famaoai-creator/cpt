//! cpt-box as cpt starts it: an MCP server that only reads, only under the granted folders.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

const EXE: &str = env!("CARGO_BIN_EXE_cpt-box");

/// A Box with folder 100 (granted) holding a deck, folder 200 (not granted) holding a secret.
fn fixture(dir: &Path) {
    std::fs::create_dir_all(dir.join("content")).unwrap();
    std::fs::write(
        dir.join("items.json"),
        json!([
            { "id": "100", "type": "folder", "name": "会議資料" },
            { "id": "110", "type": "folder", "name": "週次", "parent": "100" },
            { "id": "1001", "type": "file", "name": "週次定例 資料.pdf", "parent": "110", "modified_at": "2026-12-07T09:00:00+09:00", "size": 5 },
            { "id": "200", "type": "folder", "name": "人事" },
            { "id": "2001", "type": "file", "name": "週次定例 人事.pdf", "parent": "200", "modified_at": "2026-12-07T09:00:00+09:00", "size": 6 }
        ])
        .to_string(),
    )
    .unwrap();
    std::fs::write(dir.join("content/1001"), b"%PDF1").unwrap();
    std::fs::write(dir.join("content/2001"), b"%PDF22").unwrap();
}

/// Call the tools in order, each answer's structured value or its error text.
fn calls(dir: &Path, folders: &str, steps: &[(&str, Value)]) -> Vec<Result<Value, String>> {
    let mut child = Command::new(EXE)
        .env_clear()
        .env("CPT_BOX_TRANSPORT", format!("dir:{}", dir.display()))
        .env("CPT_BOX_FOLDERS", folders)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {} })).unwrap();
    lines.next().unwrap().unwrap();
    let mut out = Vec::new();
    for (i, (tool, args)) in steps.iter().enumerate() {
        writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "id": i + 1, "method": "tools/call", "params": { "name": tool, "arguments": args } })).unwrap();
        let v: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        let r = &v["result"];
        out.push(if r["isError"] == true { Err(r["content"][0]["text"].as_str().unwrap().to_owned()) } else { Ok(r["structuredContent"].clone()) });
    }
    drop(stdin);
    child.wait().unwrap();
    out
}

#[test]
fn a_search_and_a_download_stay_inside_the_granted_folder() {
    let t = tempfile::tempdir().unwrap();
    fixture(t.path());
    let r = calls(
        t.path(),
        "100",
        &[
            ("box_search", json!({ "query": "週次定例" })),
            ("box_download", json!({ "id": "1001" })),
            ("box_download", json!({ "id": "2001" })),
            ("box_search", json!({ "query": "x", "folder": "200" })),
        ],
    );
    let found = r[0].as_ref().unwrap();
    assert_eq!(found["items"].as_array().unwrap().len(), 1, "only the granted folder's file: {found}");
    assert_eq!(found["items"][0]["id"], "1001");
    let got = r[1].as_ref().unwrap();
    assert_eq!(got["content_base64"], "JVBERjE=");
    use sha2::Digest;
    assert_eq!(got["sha256"], format!("{:x}", sha2::Sha256::digest(b"%PDF1")));
    assert_eq!(got["bytes"], 5);
    assert!(r[2].as_ref().unwrap_err().contains("outside the folders granted"), "{:?}", r[2]);
    assert!(r[3].as_ref().unwrap_err().contains("not among the folders granted"), "{:?}", r[3]);
}

#[test]
fn without_a_grant_nothing_is_read_and_there_is_no_tool_that_writes() {
    let t = tempfile::tempdir().unwrap();
    fixture(t.path());
    let r = calls(t.path(), "", &[("box_search", json!({ "query": "週次" })), ("box_download", json!({ "id": "1001" }))]);
    assert!(r.iter().all(|x| x.as_ref().is_err_and(|e| e.contains("no folders are granted"))), "{r:?}");
    let r = calls(t.path(), "100", &[("box_upload", json!({ "id": "1001" })), ("box_delete", json!({ "id": "1001" }))]);
    assert!(r.iter().all(|x| x.as_ref().is_err_and(|e| e.contains("only reads"))), "{r:?}");
    for t in cpt_box::tools() {
        assert_eq!(t["annotations"]["readOnlyHint"], true, "{t}");
    }
}

/// The source of cpt-box has GET and nothing else: no other HTTP method, no write call.
#[test]
fn the_source_has_no_call_that_writes_to_box() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for f in std::fs::read_dir(src).unwrap() {
        let p = f.unwrap().path();
        let text = std::fs::read_to_string(&p).unwrap();
        for bad in [".post(", ".put(", ".patch(", ".delete(", ".request(", "\"POST\"", "\"PUT\"", "\"PATCH\"", "\"DELETE\"", "Method::", "http::Request"] {
            assert!(!text.contains(bad), "{} contains {bad}", p.display());
        }
    }
}
