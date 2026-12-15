//! A command in cpt's box, end to end on this machine: the tree hidden, writes only in
//! work/, the network closed but for the compartment's egress proxy, every passage recorded.
//! These run only where the box is macOS's own (the proxy door is a loopback of this machine).
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree;

fn tree(hosts: &str) -> Tree {
    let t = Tree::named("work");
    let allow = if hosts.is_empty() { String::new() } else { format!(", \"{hosts}\"") };
    t.label("b", "company-b", &format!("allow = [\"claude\"{allow}]\n"));
    std::fs::create_dir_all(t.root.join("b/work")).unwrap();
    t
}

/// An upstream answering anything with a token.
fn upstream() -> u16 {
    let up = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = up.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for c in up.incoming().flatten() {
            std::thread::spawn(move || {
                let mut c = c;
                let mut buf = [0u8; 4096];
                let _ = c.read(&mut buf);
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nTHEDOOROK");
                let _ = c.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    port
}

fn set_exe() {
    // The boxed helpers spawn cpt itself; in tests the running binary is the harness.
    unsafe { std::env::set_var("CPT_EXE", env!("CARGO_BIN_EXE_cpt")) };
}

fn macos_only() -> bool {
    cpt::platform::Os::host() == cpt::platform::Os::Darwin && Path::new("/usr/bin/sandbox-exec").exists()
}

#[test]
fn a_boxed_command_reaches_allowed_hosts_through_the_proxy_and_nothing_else() {
    if !macos_only() {
        return;
    }
    set_exe();
    let t = tree("127.0.0.1");
    let port = upstream();
    // Allowed: curl the upstream through the door.
    let cmd = format!("curl -sS --max-time 10 http://127.0.0.1:{port}/");
    let prepared = cpt::boxed::prepare(&t.root, &t.root.join("b"), &cmd, &t.config, &t.state, "").unwrap();
    assert_eq!(prepared.hosts, vec!["127.0.0.1".to_owned()], "the door is on");
    let o = prepared.output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("THEDOOROK"), "stdout: {out} stderr: {}", String::from_utf8_lossy(&o.stderr));
    // The passage is in the audit log.
    let text = std::fs::read_to_string(cpt::audit::log_path(&t.root)).unwrap();
    assert!(text.lines().any(|l| l.contains("\"egress\"") && l.contains("127.0.0.1") && l.contains("true")), "passage recorded: {text}");

    // Refused: a host the label does not allow. curl must fail, and the refusal is recorded.
    let t2 = tree("127.0.0.1");
    let prepared = cpt::boxed::prepare(&t2.root, &t2.root.join("b"), "curl -sS --max-time 10 http://example.com/", &t2.config, &t2.state, "").unwrap();
    let o = prepared.output().unwrap();
    assert!(
        !o.status.success() || !String::from_utf8_lossy(&o.stdout).contains("Example"),
        "example.com must not answer: {}",
        String::from_utf8_lossy(&o.stdout)
    );
    let text = std::fs::read_to_string(cpt::audit::log_path(&t2.root)).unwrap();
    assert!(text.lines().any(|l| l.contains("\"egress\"") && l.contains("example.com") && l.contains("false")), "refusal recorded: {text}");
}

#[test]
fn without_hosts_the_box_has_no_door() {
    if !macos_only() {
        return;
    }
    set_exe();
    let t = tree("");
    let port = upstream();
    let cmd = format!("curl -sS --max-time 5 http://127.0.0.1:{port}/ 2>&1; echo EXIT-$?");
    let prepared = cpt::boxed::prepare(&t.root, &t.root.join("b"), &cmd, &t.config, &t.state, "").unwrap();
    assert!(prepared.hosts.is_empty(), "no hosts, no door");
    let o = prepared.output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(!out.contains("THEDOOROK"), "nothing passes: {out}");
}

#[test]
fn the_box_hides_the_tree_but_the_compartment_and_writes_land_in_work() {
    if !macos_only() {
        return;
    }
    set_exe();
    let t = tree("");
    std::fs::create_dir_all(t.root.join("a")).unwrap();
    std::fs::write(t.root.join("a/.label.toml"), "compartment = \"company-a\"\nallow = []\n").unwrap();
    std::fs::write(t.root.join("a/secret.txt"), "company-a secret").unwrap();
    std::fs::write(t.root.join("b/hello.txt"), "hello-in-b").unwrap();
    // The compartment reads itself, writes in work/, but company-a is not there.
    let cmd = "cat hello.txt 2>&1; echo ---; cat ../a/secret.txt 2>&1; echo ---; echo x > work/out.txt && echo wrote-work; echo x > outside.txt 2>&1; echo ---; ls /tmp >/dev/null 2>&1 && echo tmp-ok";
    let prepared = cpt::boxed::prepare(&t.root, &t.root.join("b"), cmd, &t.config, &t.state, "").unwrap();
    let o = prepared.output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("hello-in-b"), "reads itself: {out}");
    assert!(!out.contains("company-a secret"), "company-a is closed: {out}");
    assert!(out.contains("wrote-work"), "work/ is writable: {out}");
    assert!(!t.root.join("b/outside.txt").exists(), "the compartment outside work/ is not written");
    assert_eq!(std::fs::read_to_string(t.root.join("b/work/out.txt")).unwrap(), "x\n");
}

#[test]
fn what_a_command_leaves_running_ends_with_it_and_it_reads_no_stdin() {
    if !macos_only() {
        return;
    }
    set_exe();
    let t = tree("");
    let marker = t.root.join("b/work/late.txt");
    // A background child that would write after the deadline, and a read of stdin.
    let cmd = "(sleep 8; echo late > work/late.txt) & read x; echo read-$?; sleep 30";
    let started = std::time::Instant::now();
    let prepared = cpt::boxed::prepare(&t.root, &t.root.join("b"), cmd, &t.config, &t.state, "").unwrap();
    let o = prepared.output_within(Some(5)).unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(15), "the call ends at its deadline");
    assert!(String::from_utf8_lossy(&o.stdout).contains("read-1"), "stdin is empty, not the caller's");
    std::thread::sleep(std::time::Duration::from_secs(4));
    assert!(!marker.exists(), "the background child ended with the command");
}

#[test]
fn the_box_writes_nowhere_but_work_and_its_scratch_and_does_not_read_home() {
    if !macos_only() {
        return;
    }
    set_exe();
    let t = tree("");
    let shared = std::env::temp_dir().join(format!("cpt-box-shared-{}", std::process::id()));
    let cmd = format!("echo x > {} 2>/dev/null && echo wrote-tmp; echo y > \"$TMPDIR/own\" && echo wrote-scratch; ls \"{}\" >/dev/null 2>&1 && echo read-home; env | grep -c SECRET_FOR_TEST", shared.display(), std::env::var("HOME").unwrap());
    unsafe { std::env::set_var("SECRET_FOR_TEST", "s3cr3t") };
    let prepared = cpt::boxed::prepare(&t.root, &t.root.join("b"), &cmd, &t.config, &t.state, "").unwrap();
    let o = prepared.output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(!out.contains("wrote-tmp") && !shared.exists(), "no shared /tmp: {out}");
    assert!(out.contains("wrote-scratch"), "its own scratch: {out}");
    assert!(!out.contains("read-home"), "home is hidden: {out}");
    assert!(out.trim_end().ends_with('0'), "the caller's environment stays out: {out}");
    assert!(!t.root.join("b/work/.box").read_dir().unwrap().any(|_| true), "the scratch is removed");
}

#[test]
fn a_work_folder_that_is_a_link_is_refused() {
    let t = tree("");
    std::fs::remove_dir_all(t.root.join("b/work")).unwrap();
    std::fs::create_dir_all(t.root.join("a")).unwrap();
    std::os::unix::fs::symlink(t.root.join("a"), t.root.join("b/work")).unwrap();
    let e = cpt::boxed::ensure_work(&t.root.join("b")).unwrap_err();
    assert!(e.contains("is a link"), "{e}");
}

#[test]
fn a_label_that_cannot_be_read_stops_the_box_before_it_is_made() {
    set_exe();
    let t = tree("127.0.0.1");
    // The hosts and the compartment the door records are read from one label: one that
    // cannot be read is an error, never a door for compartment "".
    std::fs::remove_file(t.root.join("b/.label.toml")).unwrap();
    let e = cpt::boxed::prepare(&t.root, &t.root.join("b"), "true", &t.config, &t.state, "").err().expect("refused");
    assert!(e.contains("cannot read the compartment's label"), "{e}");
}
