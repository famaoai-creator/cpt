//! A scripted agent asks once and drafts from a memo. Real MCP, Queue, Console
//! grant and Work. No model, customer data or delivery service is involved.
#[path = "support/tree.rs"]
mod tree;
use serde_json::{json, Value};

#[test]
fn a_memo_can_feed_a_draft_without_accepting_it() {
    let t = tree::Tree::new();
    t.label("client", "client", "allow = [\"claude\"]\n");
    let server = |id: &str| cpt::mcp::Server {
        session: Some(cpt::CompartmentId::new("client").unwrap()),
        run: Some(id.into()),
        cwd: t.root.join("client"),
        config_dir: Some(t.config.clone()),
        state_dir: t.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let agent = server("r-draft");
    let call = |name, args| {
        let (ok, out) = tree::mcp_call(&agent, name, args);
        assert!(ok, "{name}: {out}");
        out
    };
    let answers = || serde_json::from_str::<Value>(&call("ask_answers", json!({}))).unwrap();
    let artifact = agent.cwd.join("work/reply.md");
    assert_eq!(call("work_open", json!({"goal":"更新の回答案","artifacts":[artifact]})), "opened w1");
    call("ask_person", json!({"question":"w1 の回答案に必要な更新日と条件を面談メモから教えてください"}));
    let pending = answers();
    assert!(pending[0]["answer"].is_null());
    let q = pending[0]["id"].as_str().unwrap();
    let grant = tree::console_grant(&t.state, &t.root);
    let answer = |memo: &str| t.cpt("client").env("CPT_CONSOLE_GRANT", &grant).args(["queue", "answer", q, memo]).output().unwrap();
    let memo = "更新日 4月1日\n条件 変更なし";
    let result = answer(memo);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(!answer("別の回答").status.success());
    let (ok, other) = tree::mcp_call(&server("r-other"), "ask_answers", json!({}));
    assert!(ok && !other.contains("4月1日"), "{other}");
    let reply = answers();
    let text = reply[0]["answer"].as_str().unwrap();
    assert_eq!(text, memo);
    t.write("client/work/reply.md", &format!("面談内容のご確認\n{text}"));
    call("work_evidence", json!({"id":"w1","criterion":0,"note":format!("Queue {q}")}));
    call("work_deliver", json!({"id":"w1"}));
    let work: Value = serde_json::from_str(&call("work_show", json!({"id":"w1"}))).unwrap();
    assert_eq!(work["status"], "delivered");
    assert_eq!(std::fs::read_to_string(artifact).unwrap(), format!("面談内容のご確認\n{memo}"));
}
