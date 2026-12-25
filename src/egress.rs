//! The egress proxy (`cpt __egress-proxy`): the one door out of a confined network.
//!
//! A session's box denies the network outright; what may leave goes through here — the
//! pattern AWS built as the Strands Box gateway — so the compartment's hosts are checked
//! on the data path itself, and every passage, allowed or refused, is in the audit log.
//!
//! The proxy is a small forward proxy: `CONNECT host:port` for TLS (it never terminates
//! TLS: it checks the host, that the tunnel's TLS hello names that host, and copies
//! bytes), and plain HTTP requests in absolute form.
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

/// What a tunnel opens with.
#[derive(Debug, PartialEq, Eq)]
enum Opening {
    /// Not a TLS record: carried as it is (plain HTTP through CONNECT, say).
    NotTls,
    /// A TLS ClientHello, and the server name it asks for (lower case), if it names one.
    Hello(Option<String>),
}

/// The most of a ClientHello read to find its server name. Hellos are a few KiB (with a
/// post-quantum key share too); one that says it is longer is refused, not read.
const HELLO_LIMIT: usize = 64 * 1024;

/// Read the opening of a tunnel from `r` into `first` (which may hold bytes read already;
/// every byte read is kept there, to be passed on untouched): as far as its ClientHello
/// reaches if it is TLS, its first byte or two otherwise. `Err`: it says it is TLS and is
/// not a ClientHello cpt can read (another record first, a hello over [`HELLO_LIMIT`], a
/// malformed one, the client gone in the middle of it): nothing of it is passed on.
fn opening(r: &mut impl Read, first: &mut Vec<u8>) -> Result<Opening, String> {
    const HANDSHAKE: u8 = 0x16;
    const CLIENT_HELLO: u8 = 1;
    // `first` filled to `to` bytes; `false` when the client ended before that.
    fn fill(r: &mut impl Read, first: &mut Vec<u8>, to: usize) -> Result<bool, String> {
        let mut chunk = [0u8; 4096];
        while first.len() < to {
            match r.read(&mut chunk) {
                Ok(0) => return Ok(false),
                Ok(n) => first.extend_from_slice(&chunk[..n]),
                Err(e) => return Err(format!("the tunnel's first bytes could not be read: {e}")),
            }
        }
        Ok(true)
    }
    // A TLS record: a content type (20 to 24) and a version 3.x. Anything else is not TLS,
    // told from its first two bytes: no more is waited for.
    if !fill(r, first, 1)? || !(0x14..=0x18).contains(&first[0]) || !fill(r, first, 2)? || first[1] != 3 {
        return Ok(Opening::NotTls);
    }
    let cut = "the client ended in the middle of its TLS hello";
    // The hello may be spread over several handshake records: their payloads, joined.
    let mut hello: Vec<u8> = Vec::new();
    let mut at = 0;
    loop {
        if !fill(r, first, at + 5)? {
            return Err(cut.into());
        }
        let len = u16::from_be_bytes([first[at + 3], first[at + 4]]) as usize;
        if first[at] != HANDSHAKE || first[at + 1] != 3 || len == 0 || len > (16 << 10) + 256 {
            return Err("the tunnel is TLS but does not open with a ClientHello".into());
        }
        if !fill(r, first, at + 5 + len)? {
            return Err(cut.into());
        }
        hello.extend_from_slice(&first[at + 5..at + 5 + len]);
        at += 5 + len;
        if hello.len() < 4 {
            continue;
        }
        let whole = 4 + u32::from_be_bytes([0, hello[1], hello[2], hello[3]]) as usize;
        if hello[0] != CLIENT_HELLO {
            return Err("the tunnel is TLS but does not open with a ClientHello".into());
        }
        if whole > HELLO_LIMIT {
            return Err(format!("a TLS hello over {} KiB", HELLO_LIMIT >> 10));
        }
        if hello.len() >= whole {
            return server_name(&hello[4..whole]).map(Opening::Hello).ok_or_else(|| "a TLS hello that cannot be read".to_owned());
        }
    }
}

/// The server name (SNI) of a ClientHello's body, lower case; `Some(None)` when it names
/// none; `None` when the body is malformed, or names more than one (which a server may read
/// either way).
fn server_name(body: &[u8]) -> Option<Option<String>> {
    // Take `n` bytes off the front.
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (head, rest) = b.split_at_checked(n)?;
        *b = rest;
        Some(head)
    }
    fn u8_of(b: &mut &[u8]) -> Option<usize> {
        take(b, 1).map(|x| x[0] as usize)
    }
    fn u16_of(b: &mut &[u8]) -> Option<usize> {
        take(b, 2).map(|x| u16::from_be_bytes([x[0], x[1]]) as usize)
    }
    let mut b = body;
    take(&mut b, 2 + 32)?; // version, random
    let n = u8_of(&mut b)?;
    take(&mut b, n)?; // session id
    let n = u16_of(&mut b)?;
    take(&mut b, n)?; // cipher suites
    let n = u8_of(&mut b)?;
    take(&mut b, n)?; // compression methods
    if b.is_empty() {
        return Some(None); // no extensions
    }
    let n = u16_of(&mut b)?;
    let mut exts = take(&mut b, n)?;
    if !b.is_empty() {
        return None;
    }
    let mut name = None;
    while !exts.is_empty() {
        let kind = u16_of(&mut exts)?;
        let n = u16_of(&mut exts)?;
        let mut ext = take(&mut exts, n)?;
        if kind != 0 {
            continue;
        }
        // server_name: a list of one entry, a host name (type 0).
        let n = u16_of(&mut ext)?;
        let mut list = take(&mut ext, n)?;
        let entry = u8_of(&mut list)?;
        let n = u16_of(&mut list)?;
        let host = take(&mut list, n)?;
        if name.is_some() || entry != 0 || !list.is_empty() || !ext.is_empty() || host.is_empty() {
            return None;
        }
        name = Some(std::str::from_utf8(host).ok()?.to_ascii_lowercase());
    }
    Some(name)
}

/// Whether a tunnel asked for `host` (a name) may open with `opening`: `Err` says why not.
/// A TLS hello must name that very host: on shared hosting (a CDN) the name in the hello,
/// not the address, chooses the service, so another name there would reach a host the
/// compartment does not have. What is not TLS is not judged here.
fn opens_to(host: &str, opening: &Opening) -> Result<(), String> {
    let same = |a: &str, b: &str| a.trim_end_matches('.').eq_ignore_ascii_case(b.trim_end_matches('.'));
    match opening {
        Opening::NotTls => Ok(()),
        Opening::Hello(Some(name)) if same(name, host) => Ok(()),
        // The name is the client's text: said only when it is a host name's characters.
        Opening::Hello(Some(name)) if check_host(name).is_ok() => Err(format!("its TLS hello names {name}, not the host asked for")),
        Opening::Hello(Some(_)) => Err("its TLS hello names something else than the host asked for".into()),
        Opening::Hello(None) => Err("its TLS hello names no host".into()),
    }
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
        let mut first = buf[head_len..].to_vec();
        // A name was asked for: a TLS tunnel to it names it too, checked before a byte
        // goes on. An address the label names is that machine, whatever it is called.
        if host.parse::<std::net::IpAddr>().is_err() {
            if let Err(why) = opening(&mut client, &mut first).and_then(|o| opens_to(&host, &o)) {
                audit(
                    root,
                    run,
                    serde_json::json!({"connection": format!("{host}:{port}"), "host": host, "port": port, "allowed": false, "why": why, "tool": "shell-egress"}),
                );
                return;
            }
        }
        if (&upstream).write_all(&first).is_err() {
            return;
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
    /// A ClientHello naming `names` (one server_name extension each), in TLS records of at
    /// most `record` bytes of payload.
    fn hello(names: &[&str], record: usize) -> Vec<u8> {
        let mut exts = vec![0x00, 0x2b, 0x00, 0x03, 0x02, 0x03, 0x04]; // supported_versions, first
        for n in names {
            let n = n.as_bytes();
            let entry = [&[0u8][..], &(n.len() as u16).to_be_bytes(), n].concat();
            let list = [&(entry.len() as u16).to_be_bytes()[..], &entry].concat();
            exts.extend([&[0u8, 0][..], &(list.len() as u16).to_be_bytes(), &list].concat());
        }
        let mut body = vec![3, 3];
        body.extend([7u8; 32]); // random
        body.extend([1, 9]); // session id
        body.extend([0, 2, 0x13, 0x01]); // cipher suites
        body.extend([1, 0]); // compression
        body.extend((exts.len() as u16).to_be_bytes());
        body.extend(exts);
        let mut msg = vec![1];
        msg.extend(&(body.len() as u32).to_be_bytes()[1..]);
        msg.extend(body);
        msg.chunks(record).flat_map(|c| [&[0x16u8, 3, 1][..], &(c.len() as u16).to_be_bytes(), c].concat()).collect()
    }

    fn opened(bytes: &[u8]) -> (Result<super::Opening, String>, Vec<u8>) {
        // A byte at a time: nothing depends on how the bytes arrive.
        struct Slow<'a>(&'a [u8]);
        impl std::io::Read for Slow<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.0.len().min(1).min(buf.len());
                buf[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        let mut first = Vec::new();
        let o = super::opening(&mut Slow(bytes), &mut first);
        (o, first)
    }

    #[test]
    fn a_tls_tunnel_names_the_host_it_was_opened_for() {
        use super::{opens_to, Opening};
        // The hello's name is read, in one record or spread over several, and every byte
        // read is kept to pass on.
        for record in [16384, 64, 5] {
            let bytes = hello(&["API.github.com"], record);
            let (o, first) = opened(&[&bytes[..], b"after"].concat());
            assert_eq!(o, Ok(Opening::Hello(Some("api.github.com".into()))), "{record}");
            assert_eq!(first, bytes, "read to the end of the hello, no further");
        }
        let named = |n: &str| Opening::Hello(Some(n.into()));
        assert_eq!(opens_to("api.github.com", &named("api.github.com")), Ok(()));
        assert_eq!(opens_to("API.github.com.", &named("api.github.com")), Ok(()));
        // Another name on the same address (fronting), a subdomain, a parent: refused.
        assert!(opens_to("api.github.com", &named("other.example")).unwrap_err().contains("names other.example"));
        assert!(opens_to("github.com", &named("api.github.com")).is_err());
        assert!(opens_to("api.github.com", &named("github.com")).is_err());
        // The client's text is not repeated when it is no host name.
        assert!(!opens_to("github.com", &named("x\u{1b}[2J")).unwrap_err().contains('\u{1b}'));
        // No name at all: the server would choose. Refused.
        assert_eq!(opened(&hello(&[], 16384)).0, Ok(Opening::Hello(None)));
        assert!(opens_to("github.com", &Opening::Hello(None)).is_err());
        // What is not TLS is carried as before, told from its first bytes.
        for plain in [&b"GET / HTTP/1.1\r\n\r\n"[..], b"", b"\x16", b"\x16\x02\x00", b"\x80\x2e\x01\x03\x01"] {
            let (o, first) = opened(plain);
            assert_eq!(o, Ok(Opening::NotTls), "{plain:?}");
            assert!(first.len() <= 2 && plain.starts_with(&first), "{plain:?}");
            assert_eq!(opens_to("github.com", &Opening::NotTls), Ok(()));
        }
    }

    #[test]
    fn a_tls_opening_that_is_no_readable_hello_is_refused() {
        let good = hello(&["github.com"], 16384);
        // Cut short, at every length past the two bytes that say it is TLS.
        for n in 2..good.len() {
            assert!(opened(&good[..n]).0.is_err(), "{n}");
        }
        // Two names: a server may take either.
        assert!(opened(&hello(&["github.com", "other.example"], 16384)).0.is_err());
        // Another record before the hello (a change-cipher-spec, an alert).
        assert!(opened(&[&[0x14, 3, 3, 0, 1, 1][..], &good].concat()).0.is_err());
        assert!(opened(&[&[0x15, 3, 3, 0, 2, 1, 0][..], &good].concat()).0.is_err());
        // A handshake message that is not a ClientHello; an empty record; a hello that
        // says it is longer than cpt reads.
        assert!(opened(&[0x16, 3, 3, 0, 4, 2, 0, 0, 0]).0.is_err());
        assert!(opened(&[&[0x16, 3, 1, 0, 0][..], &good].concat()).0.is_err());
        let (o, first) = opened(&[&[0x16, 3, 1, 0, 4, 1, 0x02, 0, 0][..], &vec![0u8; 200_000]].concat());
        assert!(o.unwrap_err().contains("over 64 KiB"));
        assert!(first.len() < 16, "refused from its length, not read");
        // Lengths inside the hello that reach past it.
        let mut bad = good.clone();
        let at = bad.len() - "github.com".len() - 2;
        bad[at..at + 2].copy_from_slice(&500u16.to_be_bytes());
        assert!(opened(&bad).0.is_err());
    }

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
