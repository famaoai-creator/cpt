//! Opening a meeting's link for the person, once (docs/formal/projects/meeting_join_once.py).

use crate::calendar::Meeting;
use crate::settings::Join;
use crate::Result;
use cpt_client::{endpoint, files};
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long the program may take before it is left running (it may be the browser).
const WAIT: Duration = Duration::from_secs(10);

/// Whether the link is plain https, on its usual port, to a host the operator names.
fn allowed(url: &str, hosts: &[String]) -> bool {
    let Some(host) = endpoint::https_host(url).filter(|_| url.len() <= 1000).map(str::to_ascii_lowercase) else { return false };
    hosts.iter().any(|h| host == *h || h.strip_prefix('*').is_some_and(|under| host.len() > under.len() && host.ends_with(under)))
}

/// Open the link: the mark is made before, in one step, so two ticks at a time open it once,
/// and a tick that dies does not open it again.
pub fn open(join: &Join, meeting: &Meeting) -> Result<Value> {
    if meeting.join_url.is_null() {
        return Ok(json!({ "status": "no-link" }));
    }
    let Some(url) = meeting.join_url.as_str().filter(|url| allowed(url, &join.hosts)) else {
        return Ok(json!({ "status": "refused", "reason": "the link is not https to one of join.hosts" }));
    };
    let mark = join.opened.join(cpt_client::sha256_hex(format!("{}\n{}", meeting.id, meeting.span.start)));
    match files::create_new_private(&mark, b"") {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(json!({ "status": "already-opened" })),
        Err(e) => return Err(files::failed("make", &mark)(e).into()),
    }
    let mut command = Command::new(&join.command[0]);
    command.args(&join.command[1..]).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Apart from this program's terminal signals, and never stopped: the meeting may run in it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut started = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            // Nothing was started: the next tick may try again.
            std::fs::remove_file(&mark).map_err(files::failed("remove", &mark))?;
            return Ok(json!({ "status": "failed", "reason": e.to_string() }));
        }
    };
    let until = Instant::now() + WAIT;
    while Instant::now() < until {
        match started.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => return Ok(json!({ "status": "failed", "reason": format!("the program ended with {status}; it is not tried again") })),
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => break,
        }
    }
    Ok(json!({ "status": "opened" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts() -> Vec<String> {
        vec!["meet.google.com".into(), "*.zoom.us".into()]
    }

    #[test]
    fn only_plain_https_links_to_named_hosts_are_opened() {
        for url in ["https://us02web.zoom.us/j/1?pwd=x", "https://meet.google.com/abc", "https://MEET.google.com:443/abc"] {
            assert!(allowed(url, &hosts()), "{url}");
        }
        for url in [
            "http://meet.google.com/a",
            "https://evil.example/",
            "https://meet.google.com.evil.example/",
            "https://meet.google.com@evil.example/",
            "https://evilzoom.us/j/1",
            "https://zoom.us/j/1",
            "https://meet.google.com:8443/a",
            "file:///etc/passwd",
            "-a",
            "https://meet.google.com/a b",
            "https://evil.example\\.zoom.us/",
        ] {
            assert!(!allowed(url, &hosts()), "{url}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_opened_once_and_again_only_when_nothing_started() {
        use cpt_client::recording::Span;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let marks = dir.path().join("marks");
        std::fs::create_dir(&marks).unwrap();
        let script = format!("echo \"$0\" >> '{}'", log.display());
        let join = |command: Vec<String>| Join { command, hosts: hosts(), opened: marks.clone() };
        let works = join(vec!["/bin/sh".into(), "-c".into(), script]);
        let meeting = |id: &str, start: i64, url: Value| Meeting {
            id: id.into(),
            span: Span { start, end: start + 100 },
            confirmed: true,
            granted: false,
            join_url: url,
        };
        let status = |j: &Join, m: &Meeting| open(j, m).unwrap()["status"].as_str().unwrap().to_owned();
        let link = json!("https://meet.google.com/abc");
        let m1 = meeting("m1", 100, link.clone());
        assert_eq!(status(&works, &m1), "opened");
        assert_eq!(status(&works, &m1), "already-opened");
        // The name of the mark is kept: a meeting opened before an update stays opened.
        assert!(marks.join(cpt_client::sha256_hex("m1\n100")).is_file());
        assert_eq!(status(&works, &meeting("m1", 200, link.clone())), "opened");
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "https://meet.google.com/abc\n".repeat(2));
        assert_eq!(status(&works, &meeting("m1", 300, Value::Null)), "no-link");
        assert_eq!(status(&works, &meeting("m1", 300, json!(3))), "refused");
        // A program that cannot start leaves no mark, so the next tick tries again; one that
        // started and failed is not run twice.
        let m2 = meeting("m2", 100, link);
        assert_eq!(status(&join(vec!["/none/such".into()]), &m2), "failed");
        assert_eq!(status(&join(vec!["/bin/sh".into(), "-c".into(), "exit 3".into()]), &m2), "failed");
        assert_eq!(status(&works, &m2), "already-opened");
    }
}
