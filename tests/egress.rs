//! The egress proxy end to end: CONNECT passed or refused by the allowlist, plain HTTP
//! forwarded, every passage in the audit log, the proxy gone when its stdin closes.
#![cfg_attr(not(target_os = "macos"), allow(dead_code, unused_imports))]
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;

struct Proxy {
    child: std::process::Child,
    port: u16,
    _t: tempfile::TempDir,
    root: std::path::PathBuf,
}

/// An upstream server on loopback answering anything with a fixed byte string, and the
/// proxy in front of it with `hosts` on the allowlist.
fn spawn(hosts: &str) -> (Proxy, u16) {
    // The upstream: one accept loop, answers "UPSTREAM-OK" and closes.
    let up = TcpListener::bind("127.0.0.1:0").unwrap();
    let up_port = up.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for c in up.incoming().flatten() {
            std::thread::spawn(move || {
                let mut c = c;
                let mut buf = [0u8; 4096];
                let _ = c.read(&mut buf);
                let _ = c.write_all(b"UPSTREAM-OK");
                let _ = c.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    let t = tempfile::tempdir().unwrap();
    let root = t.path().canonicalize().unwrap().join("work");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_cpt"))
        .args(["__egress-proxy"])
        .env("CPT_EGRESS_ALLOW", hosts)
        .env("CPT_RUN", "r1")
        .env("CPT_ROOT", &root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // The first stdout line is the port.
    let mut line = String::new();
    use std::io::BufRead;
    let mut r = std::io::BufReader::new(child.stdout.take().unwrap());
    r.read_line(&mut line).unwrap();
    let port: u16 = line.trim().parse().unwrap();
    (Proxy { child, port, root, _t: t }, up_port)
}

fn connect_via(port: u16, target: &str) -> String {
    let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
    c.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes()).unwrap();
    let mut head = String::new();
    let mut buf = [0u8; 1024];
    let n = c.read(&mut buf).unwrap();
    head.push_str(&String::from_utf8_lossy(&buf[..n]));
    head
}

#[test]
fn allowed_hosts_tunnel_and_refused_hosts_get_403_and_everything_is_recorded() {
    // The upstream is on loopback; 127.0.0.1 must be on the allowlist to pass.
    let (mut p, up_port) = spawn("127.0.0.1");
    // Passed: the CONNECT answers 200 and the tunnel carries the upstream's bytes.
    let head = connect_via(p.port, &format!("127.0.0.1:{up_port}"));
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    // The tunnel is already open: write through it.
    let mut c = TcpStream::connect(("127.0.0.1", p.port)).unwrap();
    c.write_all(format!("CONNECT 127.0.0.1:{up_port} HTTP/1.1\r\n\r\n").as_bytes()).unwrap();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    // Read the 200 head, then send a byte and read the upstream's answer.
    let n = c.read(&mut chunk).unwrap();
    buf.extend_from_slice(&chunk[..n]);
    c.write_all(b"x").unwrap();
    let n = c.read(&mut chunk).unwrap();
    buf.extend_from_slice(&chunk[..n]);
    let text = String::from_utf8_lossy(&buf);
    assert!(text.contains("200"), "{text}");
    assert!(text.contains("UPSTREAM-OK"), "{text}");
    // Refused: anything not on the list.
    let head = connect_via(p.port, "example.com:443");
    assert!(head.starts_with("HTTP/1.1 403"), "{head}");
    // And the log says what passed and what did not.
    let text = std::fs::read_to_string(cpt::audit::log_path(&p.root)).unwrap();
    let rows: Vec<serde_json::Value> =
        text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).filter(|l| l["access"] == "egress").collect();
    assert!(rows.len() >= 3, "{text}");
    assert!(rows.iter().any(|r| r["host"] == "127.0.0.1" && r["allowed"] == true));
    assert!(rows.iter().any(|r| r["host"] == "example.com" && r["allowed"] == false));
    // stdin closing ends the proxy.
    drop(p.child.stdin.take());
    for _ in 0..40 {
        if let Ok(Some(_)) = p.child.try_wait() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the proxy did not exit when its stdin closed");
}

#[test]
fn plain_http_is_forwarded_in_origin_form() {
    let (p, up_port) = spawn("127.0.0.1");
    let mut c = TcpStream::connect(("127.0.0.1", p.port)).unwrap();
    c.write_all(format!("GET http://127.0.0.1:{up_port}/some/path HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes()).unwrap();
    let mut buf = [0u8; 4096];
    let n = c.read(&mut buf).unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).contains("UPSTREAM-OK"), "{}", String::from_utf8_lossy(&buf[..n]));
}

/// An engine with `hosts` runs in a box whose network is closed but for cpt's door: the
/// allowed host is reached through it, another host is refused at the door, and both
/// passages are in the tree's audit log under the job's run.
#[cfg(target_os = "macos")]
#[test]
fn an_engine_with_hosts_reaches_them_through_the_door_only() {
    let up = TcpListener::bind("127.0.0.1:0").unwrap();
    let up_port = up.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for c in up.incoming().flatten() {
            std::thread::spawn(move || {
                let mut c = c;
                let mut buf = [0u8; 4096];
                let _ = c.read(&mut buf);
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nUPSTREAM-OK");
            });
        }
    });
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (config, state, root) = (base.join("config"), base.join("state"), base.join("tree"));
    for d in [&config, &state, &root.join("b")] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    std::fs::write(
        config.join("connections.toml"),
        format!(
            "[near]\nkind = \"engine\"\nverb = \"read\"\nexts = [\"near\"]\ncommand = [\"/usr/bin/curl\", \"-sS\", \"--max-time\", \"10\", \"http://127.0.0.1:{up_port}/\"]\nhosts = [\"127.0.0.1\"]\n\
             [far]\nkind = \"engine\"\nverb = \"read\"\nexts = [\"far\"]\ncommand = [\"/usr/bin/curl\", \"-fsS\", \"--max-time\", \"10\", \"http://far.invalid/\"]\nhosts = [\"127.0.0.1\"]\n"
        ),
    )
    .unwrap();
    std::fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"near\", \"far\"]\n").unwrap();
    std::fs::write(root.join("b/x.near"), "x").unwrap();
    std::fs::write(root.join("b/x.far"), "x").unwrap();
    let read = |f: &str| {
        Command::new(env!("CARGO_BIN_EXE_cpt"))
            .args(["read", f])
            .current_dir(root.join("b"))
            .env_remove("CPT_SESSION")
            .env("HOME", &base)
            .env("CPT_CONFIG_DIR", &config)
            .env("CPT_STATE_DIR", &state)
            .output()
            .unwrap()
    };
    let near = read("x.near");
    let out = String::from_utf8_lossy(&near.stdout);
    assert!(near.status.success() && out.contains("UPSTREAM-OK"), "{out} {}", String::from_utf8_lossy(&near.stderr));
    let far = read("x.far");
    assert!(!far.status.success(), "the door refuses a host not listed: {}", String::from_utf8_lossy(&far.stdout));
    let log = cpt::audit::read(&root, None, None).unwrap();
    let passages: Vec<_> = log.iter().filter(|l| l["access"] == "egress").collect();
    assert!(
        passages.iter().any(|l| l["host"] == "127.0.0.1" && l["allowed"] == true && l["run"].as_str().unwrap().starts_with("engine:near:")),
        "{passages:?}"
    );
    assert!(
        passages.iter().any(|l| l["host"] == "far.invalid" && l["allowed"] == false && l["run"].as_str().unwrap().starts_with("engine:far:")),
        "{passages:?}"
    );
    let engine = log.iter().find(|l| l["event"] == "engine" && l["engine"] == "near").unwrap();
    assert_eq!(engine["hosts"], serde_json::json!(["127.0.0.1"]));
}

#[test]
fn an_engine_may_not_have_both_hosts_and_an_open_network() {
    let bad = cpt::connect::Connections::parse(
        "[x]\nkind = \"engine\"\nverb = \"read\"\nexts = [\"x\"]\ncommand = [\"x\"]\nnetwork = true\nhosts = [\"github.com\"]\n",
    )
    .unwrap_err();
    assert!(bad.message.contains("drop network"), "{bad}");
    let bad =
        cpt::connect::Connections::parse("[x]\nkind = \"engine\"\nverb = \"read\"\nexts = [\"x\"]\ncommand = [\"x\"]\nhosts = [\"https://github.com\"]\n")
            .unwrap_err();
    assert!(bad.message.contains("no host name"), "{bad}");
}
