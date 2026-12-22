//! What cpt reads whole from standard input (or a small file) has a limit, and input over it
//! is refused, never cut and read in part. The texts of the refusals are pinned here.

use std::io::Write;
use std::process::{Command, Output, Stdio};

#[path = "support/tree.rs"]
mod support;
use support::Tree;

const MIB: usize = 1 << 20;

/// `c` run with `input` on its standard input.
fn with_input(mut c: Command, input: &[u8]) -> Output {
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    // Written on a thread: a refusal may come before all of it is read.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    out
}

fn all(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// A JSON request of exactly `len` bytes: `{"text": ...}` padded with spaces.
fn request_of_len(text: &str, len: usize) -> Vec<u8> {
    let json = serde_json::json!({ "text": text, "why": "w", "rules": "" }).to_string();
    let mut b = json.into_bytes();
    b.resize(len, b' ');
    b
}

#[test]
fn a_request_on_stdin_over_1_mib_is_refused_not_cut() {
    let t = Tree::new();
    t.label("a", "a", "allow = []\n");
    let label = "compartment = \"a\"\nallow = []\n";
    // At the limit it is read whole.
    let mut c = t.cpt("");
    c.args(["label", "check", "a"]);
    let o = with_input(c, &request_of_len(label, MIB));
    assert!(o.status.success(), "{}", all(&o));
    let commands: [(&[&str], &str); 6] = [
        (&["label", "check", "a"], "cpt label check"),
        (&["label", "edit", "a"], "cpt label edit"),
        (&["label", "set", "a"], "cpt label set"),
        (&["label", "propose", "a"], "cpt label propose"),
        (&["connections", "check"], "cpt connections check"),
        (&["autonomy", "propose"], "cpt autonomy propose"),
    ];
    for (args, name) in commands {
        let mut c = t.cpt("");
        c.args(args);
        let o = with_input(c, &request_of_len(label, MIB + 1));
        assert!(!o.status.success(), "{args:?}: {}", all(&o));
        assert!(all(&o).contains(&format!("{name}: the request on standard input is larger than 1 MiB: send a smaller one")), "{args:?}: {}", all(&o));
    }
}

#[test]
fn a_secret_over_64_kib_on_stdin_is_refused() {
    let t = Tree::new();
    t.label("a", "a", "allow = []\n");
    let mut c = t.cpt("");
    c.args(["secret", "set", "a", "token"]).env("CPT_FILE_SECRETS", "1");
    let o = with_input(c, &vec![b'x'; 64 * 1024 + 1]);
    assert!(!o.status.success() && all(&o).contains("a secret is at most 64 KiB"), "{}", all(&o));
}

#[test]
fn a_hook_input_over_its_limit_is_refused() {
    let t = Tree::new();
    let mut c = t.cpt("");
    c.args(["hook", "claude"]);
    let o = with_input(c, &vec![b' '; MIB + 1]);
    assert!(all(&o).contains("hook input exceeds the 1 MiB limit"), "{}", all(&o));
    assert!(all(&o).contains("reduce the command or content embedded"), "{}", all(&o));
    let mut c = t.cpt("");
    c.args(["__media-hook", "claude"]);
    let o = with_input(c, &vec![b' '; 64 * 1024 + 1]);
    assert!(all(&o).contains("media hook input exceeds 64 KiB"), "{}", all(&o));
}

#[test]
fn an_operators_template_file_over_its_limit_is_refused() {
    let t = Tree::new();
    let dir = t.config.join("templates/autonomy/big");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("template.toml"), format!("title = \"t\"\ndescription = \"d\"\npacks = [\"p\"]\n#{}\n", "x".repeat(16 * 1024))).unwrap();
    std::fs::write(dir.join("p.toml"), "").unwrap();
    let o = t.cpt("").args(["autonomy", "templates"]).output().unwrap();
    assert!(all(&o).contains("template.toml exceeds 16384 bytes"), "{}", all(&o));
}

#[test]
fn a_store_request_over_16_mib_is_refused() {
    let t = Tree::new();
    let f = t.base.join("req.json");
    std::fs::write(&f, vec![b' '; 16 * MIB + 1]).unwrap();
    let o = t.cpt("").args(["store", "--in", f.to_str().unwrap()]).output().unwrap();
    assert!(!o.status.success() && all(&o).contains("the request is larger than 16 MiB"), "{}", all(&o));
    let mut c = t.cpt("");
    c.arg("dialog");
    let o = with_input(c, &vec![b' '; 16 * MIB + 1]);
    assert!(!o.status.success() && all(&o).contains("the request is larger than 16 MiB"), "{}", all(&o));
}
