//! The egress proxy (`cpt __egress-proxy`): the one door out of a confined network.
//!
//! A session's box denies the network outright; what may leave goes through here — the
//! pattern AWS built as the Strands Box gateway — so the compartment's hosts are checked
//! on the data path itself, and every passage, allowed or refused, is in the audit log.
//!
//! The proxy is a small forward proxy: `CONNECT host:port` for TLS (it never terminates
//! TLS: it checks the host and copies bytes), and plain HTTP requests in absolute form.
//! The hosts it passes are the ones its environment names (`CPT_EGRESS_ALLOW`, comma
//! separated; a name matches itself and what ends in it). It writes its port as the first
//! line of stdout for the parent that spawned it, and exits when its stdin closes (the
//! parent is gone), or when told on stdin.

use std::io::{BufRead, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

/// The allowlist: `github.com` matches github.com and api.github.com, not notgithub.com.
pub fn allowed(list: &[String], host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    list.iter().any(|h| {
        let h = h.trim().trim_end_matches('.').to_ascii_lowercase();
        !h.is_empty() && (host == h || host.ends_with(&format!(".{h}")))
    })
}

/// The compartment whose box this proxy serves (`CPT_EGRESS_COMPARTMENT`), for the records.
static COMPARTMENT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The ports a door passes to a host name: HTTPS and HTTP. Mail, SSH and the rest are not
/// a web request.
pub const PORTS: [u16; 2] = [443, 80];

/// Record one passage; `false` when the record could not be written (the passage is then
/// refused: nothing leaves unrecorded).
fn audit(root: &Path, run: &str, v: serde_json::Value) -> bool {
    let mut v = v;
    v["access"] = serde_json::Value::String("egress".into());
    v["run"] = serde_json::Value::String(run.into());
    if let Some(c) = COMPARTMENT.get().filter(|c| !c.is_empty()) {
        v["compartment"] = serde_json::Value::String(c.clone());
    }
    crate::audit::append(root, &v).is_ok()
}

/// A resolver that gives only the addresses the caller has checked with [`internal`], so
/// the request cannot be led elsewhere by a second lookup.
#[derive(Debug)]
pub(crate) struct Pinned(pub Vec<std::net::SocketAddr>);

impl ureq::unversioned::resolver::Resolver for Pinned {
    fn resolve(
        &self,
        _uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut out = self.empty();
        for a in self.0.iter().take(16) {
            out.push(*a);
        }
        if self.0.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(out)
    }
}

/// Whether an address is one of this machine's or of a private network (loopback,
/// private, link-local, carrier-grade NAT, unique-local, unspecified, multicast).
pub fn internal(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_multicast()
                || a.is_broadcast()
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (18..=19).contains(&o[1]))
                || o[0] >= 240
                || o[0] == 0
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            a.is_loopback()
                || a.is_unspecified()
                || a.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x0064 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0])
                || (s[0] == 0x0064 && s[1] == 0xff9b && s[2] == 1)
                || s[0..6] == [0, 0, 0, 0, 0, 0]
                || s[0] == 0x2002
                || (s[0] == 0x2001 && s[1] == 0x0000)
                || (s[0] == 0x2001 && s[1] == 0x0db8)
                || (s[0] == 0x0100 && s[1..4] == [0, 0, 0])
                || a.to_ipv4_mapped().is_some_and(|v4| internal(IpAddr::V4(v4)))
        }
    }
}

/// Where a passage to `host:port` goes: its addresses, without this machine's and private
/// networks' unless the allowlist names that very address. A name that resolves there
/// (rebinding, a stale record) is refused.
fn addresses(list: &[String], host: &str, port: u16) -> Result<Vec<std::net::SocketAddr>, String> {
    use std::net::ToSocketAddrs;
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return Ok(vec![std::net::SocketAddr::new(ip, port)]);
    }
    let all: Vec<_> = (host, port).to_socket_addrs().map_err(|e| format!("cannot resolve {host}: {e}"))?.collect();
    let _ = list;
    let ok: Vec<_> = all.iter().copied().filter(|a| !internal(a.ip())).collect();
    if ok.is_empty() {
        return Err(format!("{host} resolves to an address of this machine or a private network"));
    }
    Ok(ok)
}

/// One line of the request head; `None` when the head is not complete yet.
fn head_done(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

/// Copy both ways until both close: one thread client→upstream, this one upstream→client.
fn tunnel_plain(a: TcpStream, b: TcpStream) {
    let Ok(mut ar) = a.try_clone() else { return };
    let Ok(mut bw) = b.try_clone() else { return };
    let Ok(t) = std::thread::Builder::new().spawn(move || {
        let _ = std::io::copy(&mut ar, &mut bw);
        let _ = bw.shutdown(std::net::Shutdown::Both);
    }) else {
        return;
    };
    let mut br = b;
    let mut aw = a;
    let _ = std::io::copy(&mut br, &mut aw);
    let _ = aw.shutdown(std::net::Shutdown::Both);
    let _ = t.join();
}

/// Serve one connection of the proxy.
fn conn(mut client: TcpStream, list: &[String], root: &Path, run: &str) {
    let head_timeout = Some(Duration::from_secs(30));
    if client.set_read_timeout(head_timeout).is_err() || client.set_write_timeout(head_timeout).is_err() {
        return;
    }
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    // Read the head of the request.
    let head_len = loop {
        match client.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > 64 * 1024 {
                    audit(root, run, serde_json::json!({"allowed": false, "tool": "shell-egress", "why": "a request head larger than 64 KiB"}));
                    let _ = client.write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\n\r\n");
                    return;
                }
                if let Some(p) = head_done(&buf) {
                    break p;
                }
            }
            Err(_) => return,
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_len]).into_owned();
    let mut lines = head.lines();
    let Some(first) = lines.next() else { return };
    let mut parts = first.split_whitespace();
    let (method, target) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let (host, port, connect) = if method.eq_ignore_ascii_case("CONNECT") {
        let mut hp = target.rsplitn(2, ':');
        let (p, h) = (hp.next().unwrap_or("443"), hp.next().unwrap_or_default());
        (h.to_owned(), p.parse::<u16>().unwrap_or(443), true)
    } else {
        // Plain HTTP in absolute form: "GET http://host/path HTTP/1.1", host else in Host:.
        let h = target
            .strip_prefix("http://")
            .and_then(|r| r.split('/').next())
            .map(str::to_owned)
            .or_else(|| lines.clone().find_map(|l| l.strip_prefix("Host: ").or_else(|| l.strip_prefix("host: ")).map(str::to_owned)))
            .unwrap_or_default();
        let (h, p) = match h.rsplit_once(':') {
            Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_owned(), p.parse().unwrap()),
            _ => (h, 80),
        };
        (h, p, false)
    };
    let host = host.trim_matches(|c| c == '[' || c == ']').to_owned();
    if host.is_empty() {
        audit(root, run, serde_json::json!({"allowed": false, "tool": "shell-egress", "why": "no host in the request"}));
        let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
        return;
    }
    // The host, the port, and where the name leads: all three on the data path.
    let why = if !allowed(list, &host) {
        Some("not a host of the compartment".to_owned())
    } else if !PORTS.contains(&port) && host.parse::<std::net::IpAddr>().is_err() {
        // A name passes HTTPS and HTTP only; an address the label names as such is that
        // machine, chosen whole by the operator.
        Some(format!("port {port}: a door passes 443 and 80 to a host name"))
    } else {
        None
    };
    let addrs = match &why {
        None => addresses(list, &host, port),
        Some(w) => Err(w.clone()),
    };
    let pass = addrs.is_ok();
    let recorded = audit(
        root,
        run,
        serde_json::json!({"connection": format!("{host}:{port}"), "host": host, "port": port, "allowed": pass, "why": addrs.as_ref().err(), "tool": "shell-egress"}),
    );
    let addrs = match addrs {
        Ok(a) if recorded => a,
        _ => {
            let _ = client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nX-Cpt-Egress: refused\r\n\r\n");
            return;
        }
    };
    let Some(upstream) = addrs.iter().find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(10)).ok()) else {
        let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n");
        return;
    };
    // A tunnel quiet for this long is closed: no thread waits for ever.
    let idle = Some(Duration::from_secs(300));
    for socket in [&client, &upstream] {
        if socket.set_read_timeout(idle).is_err() || socket.set_write_timeout(idle).is_err() {
            return;
        }
    }
    if connect {
        let _ = client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n");
        // Whatever was already read past the head belongs to the tunnel (rare, but legal).
        if buf.len() > head_len {
            let _ = upstream.try_clone().and_then(|mut u| u.write_all(&buf[head_len..]).map_err(|e| std::io::Error::new(e.kind(), e)));
        }
        tunnel_plain(client, upstream);
    } else {
        // Rewrite the request line into origin form and send the head on, then the rest.
        let path = target.strip_prefix("http://").and_then(|r| r.split_once('/')).map(|(_, p)| format!("/{p}")).unwrap_or_else(|| "/".into());
        let rest_of_line = first.splitn(3, ' ').nth(2).unwrap_or("HTTP/1.1");
        let mut out = format!("{method} {path} {rest_of_line}\r\n").into_bytes();
        // One request per connection: a second one on a kept-alive connection would go to
        // the same upstream unchecked (another Host:), so the upstream is told to close.
        let fields = head.split_once("\r\n").map(|(_, r)| r).unwrap_or_default();
        for l in fields.split("\r\n").filter(|l| !l.is_empty()) {
            let name = l.split(':').next().unwrap_or_default().trim().to_ascii_lowercase();
            if !["connection", "proxy-connection", "keep-alive"].contains(&name.as_str()) {
                out.extend_from_slice(l.as_bytes());
                out.extend_from_slice(b"\r\n");
            }
        }
        out.extend_from_slice(b"Connection: close\r\n\r\n");
        out.extend_from_slice(&buf[head_len..]);
        let mut up = match upstream.try_clone() {
            Ok(u) => u,
            Err(_) => return,
        };
        if up.write_all(&out).is_err() {
            return;
        }
        tunnel_plain(client, upstream);
    }
}

/// Only the accept loop can issue permits. Workers drop their permit after both
/// directions finish, including on error or a failed thread launch.
struct Connections {
    active: std::sync::Arc<()>,
    limit: usize,
}

impl Connections {
    fn acquire(&mut self) -> Option<std::sync::Arc<()>> {
        (std::sync::Arc::strong_count(&self.active) <= self.limit).then(|| self.active.clone())
    }
}

/// Run the proxy: listen on loopback, print the port, serve until stdin closes.
/// `list` is the allowlist, `root`/`run` where passages are recorded.
pub fn run(list: &[String], root: &Path, run: &str) -> Result<(), String> {
    run_with_limit(list, root, run, 64)
}

pub fn run_with_limit(list: &[String], root: &Path, run: &str, limit: usize) -> Result<(), String> {
    let mut connections = Connections { active: Default::default(), limit };
    let _ = COMPARTMENT.set(std::env::var("CPT_EGRESS_COMPARTMENT").unwrap_or_default());
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("cannot listen on loopback: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    println!("{port}");
    let _ = std::io::stdout().flush();
    // stdin closing means the parent is done (or gone): the proxy's work ends with it.
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let stop_tx2 = stop_tx.clone();
    std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = std::io::stdin().lock().read_line(&mut buf);
        let _ = stop_tx.send(());
    });
    // The launcher execs into the agent, so its stdin cannot be held: watching the pid
    // it was at launch covers that path too.
    if let Some(pid) = std::env::var("CPT_EGRESS_PARENT").ok().and_then(|v| v.parse::<u32>().ok()) {
        std::thread::spawn(move || loop {
            if !crate::life::alive(pid) {
                let _ = stop_tx2.send(());
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        });
    }
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    loop {
        if stop_rx.try_recv().is_ok() {
            return Ok(());
        }
        match listener.accept() {
            Ok((client, _)) => {
                let Some(permit) = connections.acquire() else {
                    // No waiting queue: reply best-effort without blocking the accept loop.
                    let mut client = client;
                    if client.set_nonblocking(true).is_ok() {
                        let _ = client.write_all(b"HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
                    }
                    continue;
                };
                // Accepted sockets inherit the listener's non-blocking flag: back to
                // blocking, or every copy ends in WouldBlock and the tunnels die at once.
                let _ = client.set_nonblocking(false);
                let (list, root, run) = (list.to_vec(), root.to_path_buf(), run.to_owned());
                let _ = std::thread::Builder::new().spawn(move || {
                    let _permit = permit;
                    conn(client, &list, &root, &run);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => std::thread::sleep(Duration::from_millis(25)),
        }
    }
}

/// A proxy cpt opened for one box it starts: the child `cpt __egress-proxy`, its port, and
/// the pipe whose closing ends it. Dropped, the proxy is told to stop and reaped.
pub struct Door {
    child: std::process::Child,
    pub port: u16,
}

impl Door {
    /// Open a proxy passing `hosts`, recording every passage in `root`'s audit log under
    /// `run`. Only this cpt can be the proxy (`cpt __egress-proxy`): another program
    /// (a test binary, a library user) gets `Err`, never an unrecorded door.
    pub fn open(hosts: &[String], root: &Path, run: &str) -> Result<Door, String> {
        let exe = std::env::current_exe().map_err(|e| format!("cannot find cpt itself: {e}"))?;
        if exe.file_stem().and_then(|s| s.to_str()) != Some("cpt") {
            return Err("the egress proxy is cpt's own (`cpt __egress-proxy`); this program is not cpt".into());
        }
        Door::open_with(&exe, hosts, root, run, "")
    }

    /// [`Door::open`] with the cpt binary given (`exe`), and the compartment the passages
    /// are recorded under.
    pub fn open_with(exe: &Path, hosts: &[String], root: &Path, run: &str, compartment: &str) -> Result<Door, String> {
        if hosts.is_empty() {
            return Err("an egress door with no hosts would pass nothing".into());
        }
        for h in hosts {
            check_host(h)?;
        }
        let mut child = std::process::Command::new(exe)
            .arg("__egress-proxy")
            .env_clear()
            .env("CPT_EGRESS_ALLOW", hosts.join(","))
            .env("CPT_RUN", run)
            .env("CPT_ROOT", root)
            .env("CPT_EGRESS_PARENT", std::process::id().to_string())
            .env("CPT_EGRESS_COMPARTMENT", compartment)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start the egress proxy: {e}"))?;
        // The port comes as the first line; a proxy that says nothing in 10 s is not waited on.
        let (tx, rx) = std::sync::mpsc::channel();
        if let Some(o) = child.stdout.take() {
            std::thread::spawn(move || {
                let mut line = String::new();
                let r = std::io::BufReader::new(o).read_line(&mut line);
                let _ = tx.send((r, line));
            });
        }
        let (read, line) = match rx.recv_timeout(Duration::from_secs(10)) {
            Ok((r, l)) => (Some(r), l),
            Err(_) => (None, String::new()),
        };
        match (read, line.trim().parse::<u16>()) {
            (Some(Ok(_)), Ok(port)) if port != 0 => Ok(Door { child, port }),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                Err("the egress proxy did not say its port".into())
            }
        }
    }

    /// The variables that send a boxed program's HTTP(S) through the door. Programs that
    /// ignore them reach nothing: the box closes the network but for this port.
    pub fn env(&self) -> Vec<(String, std::ffi::OsString)> {
        let url = format!("http://127.0.0.1:{}", self.port);
        ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]
            .iter()
            .map(|k| ((*k).to_owned(), url.clone().into()))
            .chain([("NO_PROXY".to_owned(), "".into()), ("no_proxy".to_owned(), "".into())])
            .collect()
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        if let Some(mut stdin) = self.child.stdin.take() {
            let _ = stdin.write_all(b"stop\n");
        }
        // The proxy polls for the stop every 25 ms; a slow one is not waited on for long.
        for _ in 0..40 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A host a door may pass: a name (`github.com`, a subdomain matches) or an address; no
/// scheme, port, path or wildcard (the match already covers subdomains).
pub fn check_host(h: &str) -> Result<(), String> {
    let ok =
        !h.is_empty() && h.len() <= 253 && !h.starts_with('.') && !h.starts_with('-') && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if ok {
        Ok(())
    } else {
        Err(format!("{h:?} is no host name (write github.com, not a URL, port or pattern)"))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn saturated_proxy_recovers_when_a_connection_finishes() {
        let mut connections = super::Connections { active: Default::default(), limit: 2 };
        let first = connections.acquire().unwrap();
        let _second = connections.acquire().unwrap();
        assert!(connections.acquire().is_none());
        drop(first);
        assert!(connections.acquire().is_some());
    }

    #[test]
    fn the_allowlist_matches_hosts_and_subdomains() {
        let list = vec!["github.com".to_owned(), "anthropic.com".to_owned()];
        assert!(super::allowed(&list, "github.com"));
        assert!(super::allowed(&list, "api.github.com"));
        assert!(super::allowed(&list, "GITHUB.COM"));
        assert!(!super::allowed(&list, "notgithub.com"));
        assert!(!super::allowed(&list, "github.com.evil.example"));
        assert!(!super::allowed(&list, "example.com"));
        assert!(!super::allowed(&list, ""));
    }

    #[test]
    fn hosts_are_names_not_urls() {
        assert!(super::check_host("github.com").is_ok());
        assert!(super::check_host("127.0.0.1").is_ok());
        for bad in ["", "https://github.com", "github.com:443", "*.github.com", ".github.com", "a/b", "a b"] {
            assert!(super::check_host(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_name_that_leads_to_this_machine_or_a_private_network_is_refused() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.1",
            "172.16.5.5",
            "169.254.169.254",
            "100.64.0.1",
            "192.0.0.1",
            "198.18.0.1",
            "240.0.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "64:ff9b::169.254.169.254",
            "::127.0.0.1",
            "2002:7f00:1::",
        ] {
            assert!(super::internal(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["93.184.216.34", "2606:2800:220:1::1"] {
            assert!(!super::internal(ip.parse().unwrap()), "{ip}");
        }
        assert!(super::addresses(&[], "localhost", 443).is_err());
    }
}
