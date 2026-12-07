//! The browser and its DevTools protocol: find an installed Chrome, Edge or Chromium,
//! start it with its own profile, and speak to it over the DevTools WebSocket on this
//! machine.
//!
//! The debugging port is chosen by the browser (`--remote-debugging-port=0`) and read from
//! `DevToolsActivePort` in the profile. While the browser runs, any program of this
//! machine that finds the port can drive it: that is why cpt gives this browser to the
//! personal compartment only (see the README).
use serde_json::{json, Value};
use std::io::ErrorKind;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

/// How long one DevTools command may take.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

/// Where a browser is installed, by OS, most likely first.
pub fn candidates() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        for app in ["Google Chrome.app/Contents/MacOS/Google Chrome", "Microsoft Edge.app/Contents/MacOS/Microsoft Edge", "Chromium.app/Contents/MacOS/Chromium"] {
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
        for dir in std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default() {
            v.extend(names.iter().map(|n| dir.join(n)));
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

impl Launch {
    pub fn args(&self) -> Vec<String> {
        let mut a = vec![
            "--remote-debugging-port=0".to_owned(),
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

/// A running browser and the DevTools connection to it.
pub struct Browser {
    child: Child,
    ws: WebSocket<TcpStream>,
    next: u64,
    /// The page target spoken to, and its flattened session.
    pub target: String,
    session: String,
    /// JavaScript dialogs dismissed since last asked (a dialog would block the page).
    pub dialogs: Vec<String>,
}

impl Browser {
    pub fn start(l: &Launch) -> Result<Browser, String> {
        std::fs::create_dir_all(&l.profile).map_err(|e| format!("cannot create the profile {}: {e}", l.profile.display()))?;
        let active = l.profile.join("DevToolsActivePort");
        let _ = std::fs::remove_file(&active);
        let mut child = Command::new(&l.program)
            .args(l.args())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start the browser {}: {e}", l.program.display()))?;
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
        let stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("cannot reach the browser's DevTools port: {e}"))?;
        stream.set_read_timeout(Some(Duration::from_millis(250))).map_err(|e| e.to_string())?;
        let url = format!("ws://127.0.0.1:{port}{path}");
        let (ws, _) = tungstenite::client(url.as_str(), stream).map_err(|e| format!("DevTools handshake failed: {e}"))?;
        let mut b = Browser { child, ws, next: 0, target: String::new(), session: String::new(), dialogs: Vec::new() };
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
        self.ws.send(Message::text(msg.to_string())).map_err(|e| format!("DevTools: {e}"))?;
        let deadline = Instant::now() + COMMAND_TIMEOUT;
        loop {
            if Instant::now() > deadline {
                return Err(format!("{method}: the browser did not answer in {} s", COMMAND_TIMEOUT.as_secs()));
            }
            let m = match self.ws.read() {
                Ok(m) => m,
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => continue,
                Err(e) => return Err(format!("DevTools: {e}")),
            };
            let Message::Text(t) = m else { continue };
            let v: Value = serde_json::from_str(t.as_str()).unwrap_or_default();
            if v["id"] == id {
                if let Some(e) = v.get("error") {
                    return Err(format!("{method}: {}", e["message"].as_str().unwrap_or("failed")));
                }
                return Ok(v["result"].clone());
            }
            // A dialog stops the page until it is answered: dismiss it, and say so.
            if v["method"] == "Page.javascriptDialogOpening" {
                self.dialogs.push(format!("{}: {}", v["params"]["type"].as_str().unwrap_or("dialog"), v["params"]["message"].as_str().unwrap_or_default()));
                let mut answer = json!({ "id": 0, "method": "Page.handleJavaScriptDialog", "params": { "accept": false } });
                if let Some(s) = v["sessionId"].as_str() {
                    answer["sessionId"] = json!(s);
                }
                let _ = self.ws.send(Message::text(answer.to_string()));
            }
        }
    }

    /// Run `expr` in the current tab; its value (awaited if a promise).
    pub fn eval(&mut self, expr: &str) -> Result<Value, String> {
        let r = self.page("Runtime.evaluate", json!({ "expression": expr, "returnByValue": true, "awaitPromise": true }))?;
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

    #[test]
    fn a_door_carries_every_request_and_the_profile_is_its_own() {
        let l = Launch { program: "chrome".into(), profile: "/p".into(), downloads: None, proxy: Some("http://127.0.0.1:9".into()), headless: true };
        let a = l.args();
        assert!(a.contains(&"--user-data-dir=/p".to_owned()));
        assert!(a.contains(&"--proxy-server=http://127.0.0.1:9".to_owned()));
        assert!(a.contains(&"--proxy-bypass-list=<-loopback>".to_owned()));
        assert!(a.iter().any(|x| x.starts_with("--force-webrtc-ip-handling-policy")));
        assert!(a.contains(&"--remote-debugging-port=0".to_owned()));
        let plain = Launch { proxy: None, headless: false, ..l }.args();
        assert!(!plain.iter().any(|x| x.contains("proxy") || x.contains("headless")));
    }
}
