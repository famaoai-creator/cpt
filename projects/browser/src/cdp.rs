//! The browser and its DevTools protocol: find an installed Chrome, Edge or Chromium,
//! start it with its own profile, and speak to it over the DevTools WebSocket on this
//! machine.
//!
//! On macOS and Linux the protocol goes over two pipes the browser inherits
//! (`--remote-debugging-pipe`: it reads descriptor 3 and writes 4, each message ended by
//! a NUL). No port is opened, so no other program of this machine can drive the browser:
//! a compartment may have one of its own.
//!
//! On Windows (for now) the browser chooses a port (`--remote-debugging-port=0`, read from
//! `DevToolsActivePort` in the profile) and is spoken to over its WebSocket. While it runs,
//! any program of this machine that finds the port can drive it: there, keep the browser in
//! the personal compartment (see the README).
use serde_json::{json, Value};
use std::io::{ErrorKind, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

/// How long one DevTools command may take.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

/// Where a browser is installed, by OS, most likely first.
pub fn candidates() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        for app in
            ["Google Chrome.app/Contents/MacOS/Google Chrome", "Microsoft Edge.app/Contents/MacOS/Microsoft Edge", "Chromium.app/Contents/MacOS/Chromium"]
        {
            v.push(Path::new("/Applications").join(app));
            if let Some(h) = std::env::var_os("HOME") {
                v.push(PathBuf::from(h).join("Applications").join(app));
            }
        }
    } else if cfg!(windows) {
        let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
        for exe in ["Google\\Chrome\\Application\\chrome.exe", "Microsoft\\Edge\\Application\\msedge.exe", "Chromium\\Application\\chrome.exe"] {
            v.extend(roots.iter().map(|r| r.join(exe)));
        }
    } else {
        let names = ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge", "microsoft-edge-stable"];
        // Folder by folder, each name as cpt finds a program on PATH.
        for dir in std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default() {
            v.extend(names.iter().filter_map(|n| cpt_client::platform::find_on(n, dir.as_os_str())));
        }
    }
    v
}

/// The installed browser to run.
pub fn find() -> Option<PathBuf> {
    candidates().into_iter().find(|p| p.is_file())
}

/// How the browser is started.
#[derive(Debug, Clone, Default)]
pub struct Launch {
    pub program: PathBuf,
    /// Its own profile: sign-ins and cookies stay here. Never the person's default profile.
    pub profile: PathBuf,
    /// Where downloads go.
    pub downloads: Option<PathBuf>,
    /// cpt's door (`http://127.0.0.1:<port>`): every request of the browser goes through it,
    /// this machine's addresses too.
    pub proxy: Option<String>,
    pub headless: bool,
}

/// Whether this OS speaks to the browser over pipes (else over a port).
pub const PIPE: bool = cfg!(unix);

impl Launch {
    pub fn args(&self) -> Vec<String> {
        let mut a = vec![
            if PIPE { "--remote-debugging-pipe" } else { "--remote-debugging-port=0" }.to_owned(),
            format!("--user-data-dir={}", self.profile.display()),
            "--no-first-run".into(),
            "--no-default-browser-check".into(),
            "--disable-background-networking".into(),
            "--disable-sync".into(),
            "--disable-features=Translate,MediaRouter".into(),
        ];
        if let Some(p) = &self.proxy {
            a.push(format!("--proxy-server={p}"));
            // This machine's addresses go through the door too (which refuses them), and
            // WebRTC may not send UDP around it.
            a.push("--proxy-bypass-list=<-loopback>".into());
            a.push("--force-webrtc-ip-handling-policy=disable_non_proxied_udp".into());
        }
        if self.headless {
            a.push("--headless=new".into());
        }
        a.push("about:blank".into());
        a
    }
}

/// How messages go to and come from the browser.
enum Wire {
    /// Our end of the pipes; a thread reads the browser's messages into the channel.
    #[cfg_attr(not(unix), allow(dead_code))]
    Pipe {
        to: std::io::PipeWriter,
        from: mpsc::Receiver<Value>,
    },
    Port(Box<WebSocket<TcpStream>>),
}

impl Wire {
    fn send(&mut self, v: &Value) -> Result<(), String> {
        match self {
            Wire::Pipe { to, .. } => {
                let mut b = v.to_string().into_bytes();
                b.push(0);
                to.write_all(&b).and_then(|_| to.flush()).map_err(|e| format!("DevTools: the browser has gone ({e})"))
            }
            Wire::Port(ws) => ws.send(Message::text(v.to_string())).map_err(|e| format!("DevTools: {e}")),
        }
    }

    /// The next message, or `None` when none came for a moment.
    fn recv(&mut self) -> Result<Option<Value>, String> {
        match self {
            Wire::Pipe { from, .. } => match from.recv_timeout(Duration::from_millis(250)) {
                Ok(v) => Ok(Some(v)),
                Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
                Err(mpsc::RecvTimeoutError::Disconnected) => Err("DevTools: the browser has gone".into()),
            },
            Wire::Port(ws) => match ws.read() {
                Ok(Message::Text(t)) => Ok(Some(serde_json::from_str(t.as_str()).unwrap_or_default())),
                Ok(_) => Ok(None),
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(None),
                Err(e) => Err(format!("DevTools: {e}")),
            },
        }
    }
}

/// `cmd`'s program and arguments, started so that it reads `read` as descriptor 3 and writes
/// `write` as 4 (what `--remote-debugging-pipe` expects), whatever numbers they have here.
/// The two are given to a shell as its input and output, which it copies to 3 and 4 before
/// it becomes the program (`exec`: the process started is the browser). Rust's standard
/// library places only descriptors 0 to 2 without `unsafe`; the program and its arguments
/// are passed as the shell's own arguments, never read as shell text. The program's input
/// and output are the null device, as before. Dropping the command closes this process's
/// copies of the two ends.
#[cfg(unix)]
fn with_pipes(cmd: &Command, read: std::io::PipeReader, write: std::io::PipeWriter) -> Command {
    let mut sh = Command::new("/bin/sh");
    sh.args(["-c", r#"exec "$@" 3<&0 4>&1 </dev/null >/dev/null"#, "sh"]).arg(cmd.get_program()).args(cmd.get_args());
    sh.stdin(read).stdout(write).stderr(Stdio::null());
    sh
}

/// A running browser and the DevTools connection to it.
pub struct Browser {
    child: Child,
    wire: Wire,
    next: u64,
    /// The page target spoken to, and its flattened session.
    pub target: String,
    session: String,
    /// JavaScript dialogs dismissed since last asked (a dialog would block the page).
    pub dialogs: Vec<String>,
    /// cpt's own world of the current page (an isolated execution context): what cpt runs
    /// there sees the page's DOM but none of its scripts' changes to the language.
    world: Option<i64>,
}

impl Browser {
    pub fn start(l: &Launch) -> Result<Browser, String> {
        std::fs::create_dir_all(&l.profile).map_err(|e| format!("cannot create the profile {}: {e}", l.profile.display()))?;
        let mut cmd = Command::new(&l.program);
        cmd.args(l.args()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let (child, wire) = if PIPE { Self::spawn_piped(cmd, l)? } else { Self::spawn_port(cmd, l)? };
        let mut b = Browser { child, wire, next: 0, target: String::new(), session: String::new(), dialogs: Vec::new(), world: None };
        if let Some(d) = &l.downloads {
            std::fs::create_dir_all(d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
            b.call("Browser.setDownloadBehavior", json!({ "behavior": "allow", "downloadPath": d }))?;
        }
        let first = b.pages()?.into_iter().next().map(|p| p["targetId"].as_str().unwrap_or_default().to_owned());
        let target = match first {
            Some(t) if !t.is_empty() => t,
            _ => b.call("Target.createTarget", json!({ "url": "about:blank" }))?["targetId"].as_str().unwrap_or_default().to_owned(),
        };
        b.attach(&target)?;
        Ok(b)
    }

    #[cfg(unix)]
    fn spawn_piped(cmd: Command, l: &Launch) -> Result<(Child, Wire), String> {
        let (their_read, to) = std::io::pipe().map_err(|e| format!("no pipe: {e}"))?;
        let (from_them, their_write) = std::io::pipe().map_err(|e| format!("no pipe: {e}"))?;
        let mut piped = with_pipes(&cmd, their_read, their_write);
        let child = piped.spawn().map_err(|e| format!("cannot start the browser {}: {e}", l.program.display()))?;
        // Only the browser holds its ends now: when it goes, our reads end.
        drop(piped);
        // Bounded: a page that floods events slows the browser rather than filling memory.
        let (tx, rx) = mpsc::sync_channel(4096);
        std::thread::spawn(move || {
            use std::io::BufRead;
            let mut r = std::io::BufReader::new(from_them);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match r.read_until(0, &mut buf) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {
                        if buf.last() == Some(&0) {
                            buf.pop();
                        }
                        if let Ok(v) = serde_json::from_slice::<Value>(&buf) {
                            if tx.send(v).is_err() {
                                return;
                            }
                        }
                    }
                }
            }
        });
        Ok((child, Wire::Pipe { to, from: rx }))
    }

    #[cfg(not(unix))]
    fn spawn_piped(_: Command, _: &Launch) -> Result<(Child, Wire), String> {
        Err("pipes to the browser are for macOS and Linux".into())
    }

    fn spawn_port(mut cmd: Command, l: &Launch) -> Result<(Child, Wire), String> {
        let active = l.profile.join("DevToolsActivePort");
        let _ = std::fs::remove_file(&active);
        let mut child = cmd.spawn().map_err(|e| format!("cannot start the browser {}: {e}", l.program.display()))?;
        let deadline = Instant::now() + Duration::from_secs(20);
        let (port, path) = loop {
            if let Ok(t) = std::fs::read_to_string(&active) {
                let mut lines = t.lines();
                if let (Some(p), Some(path)) = (lines.next().and_then(|p| p.trim().parse::<u16>().ok()), lines.next()) {
                    break (p, path.trim().to_owned());
                }
            }
            if let Ok(Some(s)) = child.try_wait() {
                return Err(format!("the browser ended at start ({s}); is the profile in use by another browser?"));
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("the browser did not open its DevTools port in 20 s".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let connect = || -> Result<WebSocket<TcpStream>, String> {
            let stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("cannot reach the browser's DevTools port: {e}"))?;
            stream.set_read_timeout(Some(Duration::from_millis(250))).map_err(|e| e.to_string())?;
            let url = format!("ws://127.0.0.1:{port}{path}");
            Ok(tungstenite::client(url.as_str(), stream).map_err(|e| format!("DevTools handshake failed: {e}"))?.0)
        };
        match connect() {
            Ok(ws) => Ok((child, Wire::Port(Box::new(ws)))),
            Err(e) => {
                // Not left running with its port open.
                let _ = child.kill();
                let _ = child.wait();
                Err(e)
            }
        }
    }

    /// The page targets (tabs), in the browser's order.
    pub fn pages(&mut self) -> Result<Vec<Value>, String> {
        let t = self.call("Target.getTargets", json!({}))?;
        Ok(t["targetInfos"].as_array().cloned().unwrap_or_default().into_iter().filter(|x| x["type"] == "page").collect())
    }

    /// Speak to the page `target` from now on.
    pub fn attach(&mut self, target: &str) -> Result<(), String> {
        let r = self.call("Target.attachToTarget", json!({ "targetId": target, "flatten": true }))?;
        self.session = r["sessionId"].as_str().ok_or("no DevTools session for the tab")?.to_owned();
        self.target = target.to_owned();
        self.world = None;
        self.page("Page.enable", json!({}))?;
        let _ = self.call("Target.activateTarget", json!({ "targetId": target }));
        Ok(())
    }

    /// A command to the browser.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.send(method, params, None)
    }

    /// A command to the current tab.
    pub fn page(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let s = self.session.clone();
        self.send(method, params, Some(&s))
    }

    fn send(&mut self, method: &str, params: Value, session: Option<&str>) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        self.wire.send(&msg)?;
        let deadline = Instant::now() + COMMAND_TIMEOUT;
        loop {
            if Instant::now() > deadline {
                return Err(format!("{method}: the browser did not answer in {} s", COMMAND_TIMEOUT.as_secs()));
            }
            let Some(v) = self.wire.recv()? else { continue };
            if v["id"] == id {
                if let Some(e) = v.get("error") {
                    return Err(format!("{method}: {}", e["message"].as_str().unwrap_or("failed")));
                }
                return Ok(v["result"].clone());
            }
            // A dialog stops the page until it is answered: dismiss it, and say so.
            if v["method"] == "Page.javascriptDialogOpening" {
                if self.dialogs.len() < 20 {
                    let m: String = v["params"]["message"].as_str().unwrap_or_default().chars().take(300).collect();
                    self.dialogs.push(format!("{}: {m}", v["params"]["type"].as_str().unwrap_or("dialog")));
                }
                let mut answer = json!({ "id": 0, "method": "Page.handleJavaScriptDialog", "params": { "accept": false } });
                if let Some(s) = v["sessionId"].as_str() {
                    answer["sessionId"] = json!(s);
                }
                let _ = self.wire.send(&answer);
            }
        }
    }

    /// cpt's world in the current tab's main frame.
    fn world(&mut self) -> Result<i64, String> {
        if let Some(w) = self.world {
            return Ok(w);
        }
        let tree = self.page("Page.getFrameTree", json!({}))?;
        let frame = tree["frameTree"]["frame"]["id"].as_str().ok_or("the tab has no frame")?.to_owned();
        let r = self.page("Page.createIsolatedWorld", json!({ "frameId": frame, "worldName": "cpt", "grantUniveralAccess": false }))?;
        let w = r["executionContextId"].as_i64().ok_or("no world for cpt in the tab")?;
        self.world = Some(w);
        Ok(w)
    }

    /// Run `expr` in cpt's world of the current tab; its value (awaited if a promise). After
    /// the page has changed (its world with it), a new world is made once.
    pub fn eval(&mut self, expr: &str) -> Result<Value, String> {
        let mut r = Err(String::new());
        for _ in 0..2 {
            let w = self.world()?;
            r = self.page("Runtime.evaluate", json!({ "expression": expr, "returnByValue": true, "awaitPromise": true, "contextId": w }));
            match &r {
                Err(e) if e.contains("context") => self.world = None,
                _ => break,
            }
        }
        let r = r?;
        if let Some(x) = r.get("exceptionDetails") {
            return Err(format!("the page refused: {}", x["exception"]["description"].as_str().or(x["text"].as_str()).unwrap_or("an error")));
        }
        Ok(r["result"]["value"].clone())
    }

    /// Wait until the tab has loaded (at most `limit`).
    pub fn settle(&mut self, limit: Duration) {
        let until = Instant::now() + limit;
        std::thread::sleep(Duration::from_millis(150));
        while Instant::now() < until {
            if self.eval("document.readyState").ok().as_ref().and_then(Value::as_str) == Some("complete") {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Close the browser: politely, then for sure.
    pub fn close(mut self) {
        let _ = self.call("Browser.close", json!({}));
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Decode standard base64 (a screenshot).
pub fn base64(s: &str) -> Result<Vec<u8>, String> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= val(*c).ok_or("not base64")? << (18 - 6 * i);
        }
        let take = match chunk.len() {
            4 => 3,
            3 => 2,
            2 => 1,
            _ => return Err("not base64".into()),
        };
        out.extend_from_slice(&n.to_be_bytes()[1..1 + take]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes() {
        assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64("aGk=").unwrap(), b"hi");
        assert_eq!(base64("YWJj").unwrap(), b"abc");
        assert!(base64("a$==").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn the_program_gets_the_pipes_as_descriptors_3_and_4_and_its_arguments_as_they_are() {
        use std::io::{Read, Write};
        let (their_read, mut to) = std::io::pipe().unwrap();
        let (mut from_them, their_write) = std::io::pipe().unwrap();
        // The "browser": says its last argument and what it reads on 3, on 4.
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", r#"printf '%s|' "$1" >&4; cat <&3 >&4"#, "sh", "a b; $(echo x) 'q'"]);
        let mut piped = with_pipes(&cmd, their_read, their_write);
        let mut child = piped.spawn().unwrap();
        drop(piped);
        to.write_all(b"hello").unwrap();
        drop(to);
        let mut got = String::new();
        from_them.read_to_string(&mut got).unwrap();
        assert_eq!(got, "a b; $(echo x) 'q'|hello");
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn a_door_carries_every_request_and_the_profile_is_its_own() {
        let l = Launch { program: "chrome".into(), profile: "/p".into(), downloads: None, proxy: Some("http://127.0.0.1:9".into()), headless: true };
        let a = l.args();
        assert!(a.contains(&"--user-data-dir=/p".to_owned()));
        assert!(a.contains(&"--proxy-server=http://127.0.0.1:9".to_owned()));
        assert!(a.contains(&"--proxy-bypass-list=<-loopback>".to_owned()));
        assert!(a.iter().any(|x| x.starts_with("--force-webrtc-ip-handling-policy")));
        assert!(a.contains(&if PIPE { "--remote-debugging-pipe" } else { "--remote-debugging-port=0" }.to_owned()));
        let plain = Launch { proxy: None, headless: false, ..l }.args();
        assert!(!plain.iter().any(|x| x.contains("proxy") || x.contains("headless")));
    }
}
