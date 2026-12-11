//! The media harness: a tree whose company-a records meetings under an accepted media.toml,
//! with a stand-in FFmpeg (no microphone opens). Shared by the recording tests.
#![allow(dead_code)]
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[path = "tree.rs"]
mod tree;

/// The stand-in FFmpeg: lists two inputs, and gives silence of the planned length (or fails
/// while a `fail` file is next to it, or records on without giving anything while a `slow`
/// file is).
pub const FFMPEG: &str = r#"#!/bin/sh
case "$*" in *list_devices*)
  printf '[av] AVFoundation audio devices:\n[av] [0] Mic [uid:mic]\n[av] [1] Loop [uid:loop]\n' >&2; exit 1;;
esac
[ -e "$(dirname "$0")/fail" ] && exit 1
[ -e "$(dirname "$0")/slow" ] && exec sleep 60
n=0; prev=""; per=4
for a in "$@"; do [ "$prev" = "-t" ] && n=$a; [ "$a" = "-ac" ] && per=2; prev=$a; done
head -c $((n * 16000 * per)) /dev/zero
"#;

pub struct T {
    _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub state: PathBuf,
    pub config: PathBuf,
    pub ffmpeg: PathBuf,
}

pub const RULE: &str = "[[rule]]\ndecision = \"record\"\ncompartment = \"company-a\"\nsource = \"company-a/cal\"\ndaily = 2\nlead_minutes = 5\ngrace_minutes = 5\nmode = \"live\"\n";

impl T {
    pub fn new(rule_record: bool) -> T {
        T::with(if rule_record { "rule_record = true\n" } else { "" })
    }
    /// With `grants` (the person's media.toml lines before `grants = []`).
    pub fn with(standing: &str) -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = T { root: base.join("work"), state: base.join("state"), config: base.join("config"), ffmpeg: base.join("bin/ffmpeg"), _tmp: tmp };
        t.w(&t.root.join(cpt::ROOT_FILE), "");
        for c in ["company-a", "company-b"] {
            t.w(
                &t.root.join(c).join(".label.toml"),
                &format!("compartment = \"{c}\"\nallow = []\n[intake.cal]\nkind = \"drop\"\n[intake.cal.agenda]\nzone = \"+00:00\"\n"),
            );
        }
        fs::create_dir_all(t.root.join("company-a/work/meetings")).unwrap();
        t.w(&t.ffmpeg, FFMPEG);
        Command::new("chmod").arg("+x").arg(&t.ffmpeg).status().unwrap();
        t.w(
            &t.config.join("ext/media.toml"),
            &format!(
                "folder = \"{}\"\nffmpeg = \"{}\"\noutput = \"work/meetings\"\nsegment_seconds = 60\n{}grants = []\nmicrophone = {{ uid = \"mic\" }}\nloopback = {{ uid = \"loop\" }}\n\n[cpt]\nscopes = [\"company-a\"]\n",
                t.root.join("company-a").display(),
                t.ffmpeg.display(),
                standing
            ),
        );
        fs::create_dir_all(&t.state).unwrap();
        t
    }
    pub fn w(&self, p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    pub fn policy(&self, text: &str) {
        self.w(&self.config.join("autonomy.toml"), &format!("owner = \"P\"\n{text}\n[breaker]\nfailures = 2\n"));
    }
    /// A meeting the calendar of `c` scheduled `start`..`end` seconds from now, accepted by the
    /// person onto the agenda. Its event id.
    pub fn meeting(&self, c: &str, uid: &str, start: i64, end: i64) -> String {
        self.meeting_by(c, uid, start, end, "person:t")
    }
    /// The same, accepted onto the agenda by `by`.
    pub fn meeting_by(&self, c: &str, uid: &str, start: i64, end: i64, by: &str) -> String {
        let now = cpt::clock::now_unix();
        let ics_time = |t: i64| cpt::clock::rfc3339(now + t).replace(['-', ':'], "");
        let ics = format!(
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:{uid}\nSUMMARY:Weekly\nDTSTART:{}\nDTEND:{}\nEND:VEVENT\nEND:VCALENDAR\n",
            ics_time(start),
            ics_time(end)
        );
        let id = cpt::CompartmentId::new(c).unwrap();
        let map = cpt::agenda_in::Map { zone: Some("+00:00".into()), ..Default::default() };
        let dir = self.root.join(c);
        cpt::agenda_in::propose(&self.root, &self.state, &id, &dir, "cal", uid, Some(ics.as_bytes()), "x.ics", &map, now).unwrap();
        for p in cpt::agenda_in::waiting(&self.state, std::slice::from_ref(&id)).unwrap() {
            cpt::agenda_in::accept(&self.root, &self.state, &p.id, &cpt::agenda::Spec::default(), by).unwrap();
        }
        cpt::intake::sid(uid)
    }
    pub fn cpt(&self, args: &[&str], person: bool) -> (bool, Value, String) {
        let out = self.command(args, person).output().unwrap();
        (out.status.success(), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).into_owned())
    }
    pub fn command(&self, args: &[&str], person: bool) -> Command {
        let mut cmd = tree::cpt();
        cmd.args(args)
            .current_dir(self.root.join("company-a"))
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if person {
            // The person's console: a grant for this test process (no terminal in tests).
            let now = cpt::clock::now_unix();
            let g = serde_json::json!({ "id": "g-0a1b", "sha256": cpt::audit::sha256_hex(b"s3cret"), "pid": std::process::id(),
                "pid_started": cpt::life::process_started(std::process::id()), "root": self.root, "by": "person:t", "created": now, "expires": now + 600 });
            self.w(&self.state.join("console-grants/g-0a1b.json"), &g.to_string());
            cmd.env("CPT_CONSOLE_GRANT", "g-0a1b.s3cret");
        }
        cmd
    }
    pub fn capture(&self, event: &str) -> (bool, Value, String) {
        self.cpt(&["capture-audio", "capture", event], false)
    }
    pub fn log(&self) -> Vec<Value> {
        cpt::audit::read(&self.root, None, None).unwrap()
    }
    pub fn rows(&self, event: &str) -> usize {
        self.log().iter().filter(|l| l["event"] == event).count()
    }
    pub fn wavs(&self) -> usize {
        fs::read_dir(self.root.join("company-a/work/meetings")).unwrap().count()
    }
    pub fn rule(&self) -> String {
        cpt::autonomy::load(&self.config).unwrap().rules[0].id.clone()
    }
}
