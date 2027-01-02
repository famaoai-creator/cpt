#![forbid(unsafe_code)]
//! For programs built on cpt (`projects/*`): one way to call cpt.
//!
//! cpt is reached as a program, never linked: the trust boundary is the process. This crate
//! runs the cpt binary the operator names (an absolute path), with a small environment,
//! sends versioned JSON, checks the answer's `schema`, and turns `cpt.error/1` into an
//! [`Error`] with its kind. Every way of calling cpt goes through here, whatever its answer:
//!
//! * one JSON document: [`Cpt::call`], [`Cpt::call_bounded`], [`Cpt::send`],
//!   [`Cpt::send_bounded`], with a time limit [`Cpt::call_within`] and [`Cpt::send_within`]
//!   (and [`Cpt::call_async`] with the `tokio` feature);
//! * one JSON document per line: [`Cpt::lines`], each line checked as it comes;
//! * text (a command that answers no JSON): [`Cpt::call_text`];
//! * bytes or the person's terminal: [`Cpt::command`] (and [`Cpt::async_command`]), the
//!   command as this client runs it; [`failure`] reads its `cpt.error/1` afterwards.
//!
//! On top of that:
//!
//! * [`Store`] — the program's state (`cpt.store/1`), a database per program and scope:
//!   migrations, queries, transactions with expectations, and a key-value table with
//!   compare-and-swap. The SQL is the program's, per dialect ([`Sql`]); the backend
//!   (SQLite, PostgreSQL) is the person's choice.
//! * [`Dialog`] — questions to the person (`cpt.dialog/1`): asked at the terminal when the
//!   person is there, else queued.
//! * [`uses`] — another extension's program, where the person let this one use it.
//! * [`Cpt::extension_settings`] — the program's settings as the person wrote them (read only).
//!
//! ```no_run
//! use cpt_client::{Cpt, Sql, Statement, OPERATOR};
//! use serde_json::json;
//! let cpt = Cpt::new("/usr/local/bin/cpt").in_dir("/work/company-a");
//! let store = cpt.store("workflow", "company-a");
//! store.migrate(&[(1, Sql::same("CREATE TABLE attempts (ref TEXT PRIMARY KEY, phase TEXT NOT NULL)"))])?;
//! // A one-time launch: kept only if it was still planned.
//! let done = store.tx(&[Statement::new(Sql::per("UPDATE attempts SET phase = 'launching' WHERE ref = ?1 AND phase = 'planned'",
//!                                               "UPDATE attempts SET phase = 'launching' WHERE ref = $1 AND phase = 'planned'"))
//!     .param("w1:1").changed(1)])?;
//! if !done.committed { /* someone else launched it */ }
//! // Or, without tables: take a lease once (`None` when someone else took it first).
//! if cpt.store("my-program", OPERATOR).cas("lease/w1", &json!({ "by": "me" }), 0)?.is_none() { /* taken */ }
//! for row in cpt.lines(&["knowledge", "snapshot"], "cpt.knowledge-snapshot/1", 1 << 20)? {
//!     let row = row?; // a line that is not the schema, or cpt's error at the end, is an Error
//! }
//! # Ok::<(), cpt_client::Error>(())
//! ```

use serde_json::{json, Value};
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// What [`Cpt::call`] and [`Cpt::send`] take at most from cpt's answer.
pub const MAX_ANSWER: usize = 64 << 20;
/// What is kept of cpt's diagnostics (standard error) to find its `cpt.error/1`.
const MAX_DIAGNOSTICS: u64 = 64 * 1024;

/// What went wrong: `kind` is cpt's (`usage`, `refused`, `people_only`, `not_found`, ...),
/// or `spawn` / `protocol` / `timeout` for this side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub kind: String,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.kind)
    }
}

impl std::error::Error for Error {}

fn err(kind: &str, message: impl Into<String>) -> Error {
    Error { kind: kind.into(), message: message.into() }
}

/// A plain message is an `error`, as it is in cpt (`CptError`): the kind is decided where the
/// error is raised, never read back from the words.
impl From<String> for Error {
    fn from(message: String) -> Error {
        err("error", message)
    }
}

impl From<&str> for Error {
    fn from(message: &str) -> Error {
        err("error", message)
    }
}

impl Error {
    /// The exit code cpt gives this kind: a refusal is an answer (1), the rest did not run
    /// (2). This side's kinds (`spawn`, `protocol`) and any kind this version does not know
    /// did not run.
    pub fn exit_code(&self) -> u8 {
        match self.kind.as_str() {
            "refused" | "gate" | "budget" | "people_only" => 1,
            _ => 2,
        }
    }

    /// The `cpt.error/1` line.
    pub fn to_json(&self) -> Value {
        json!({ "schema": "cpt.error/1", "error": self.message, "kind": self.kind })
    }
}

/// The error as cpt says its own: one of this crate's keeps its kind.
fn known(e: Box<dyn std::error::Error>) -> Error {
    e.downcast::<Error>().map_or_else(|other| err("error", other.to_string()), |e| *e)
}

/// How a program built on cpt ends: its `main` returns `finish("cpt-ops", run())`. A failure
/// is said as cpt says its own: the message on standard error, the `cpt.error/1` line after
/// it when standard error is not a terminal (or `CPT_OUTPUT=json`), and cpt's exit code for
/// the kind ([`Error::exit_code`]). An error that is an [`Error`] (also boxed) keeps the kind
/// cpt gave it; any other is an `error`.
pub fn finish<E: Into<Box<dyn std::error::Error>>>(program: &str, result: Result<std::process::ExitCode, E>) -> std::process::ExitCode {
    let e = match result {
        Ok(code) => return code,
        Err(e) => e.into(),
    };
    let e = known(e);
    eprintln!("{program}: {}", e.message);
    if diag::json_wanted() {
        eprintln!("{}", e.to_json());
    }
    std::process::ExitCode::from(e.exit_code())
}

pub use cpt_core::actor;
pub use cpt_core::endpoint;

pub mod connector;
#[cfg(feature = "extension-contracts")]
pub mod contracts;
/// The variables cpt reads that programs built on it name. A program (or its tests) names
/// them by these, never by cpt's internals or a copy of the string.
pub mod diag;
pub mod dialog;
pub mod files;
pub mod hold;
pub mod http;
pub mod layout;
pub mod name;
pub mod onboarding;
#[cfg(feature = "extension-contracts")]
pub mod panel;
pub mod pcm;
pub mod pinned;
pub mod platform;
#[cfg(feature = "raster")]
pub mod raster;
pub mod recording;
pub mod run;
#[cfg(feature = "extension-contracts")]
pub mod settings_check;
#[cfg(feature = "sqlite")]
pub mod sqlite;
mod store;
pub mod timeline;
pub mod uses;

pub use self::dialog::{Asked, Dialog, Question};
pub use self::run::{run_bounded, Limits, Ran, Stopped};
#[cfg(feature = "local-store")]
pub use self::store::local;
pub use self::store::{Db, Kv, KvEntry, Sql, Statement, Store, StoreOutcome, Tx};

/// A value as one word of a POSIX shell command, in single quotes.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// `30s`, `15m`, `2h`, `1d` in seconds.
pub fn duration(s: &str) -> Result<i64, String> {
    let s = s.trim();
    let (n, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: i64 = n.parse().map_err(|_| format!("{s:?}: a number and s, m, h or d (15m)"))?;
    if n > 10_000_000 {
        return Err(format!("{s:?}: too long"));
    }
    let mult = match unit {
        "s" => 1,
        "m" | "" => 60,
        "h" => 3600,
        "d" => 86400,
        _ => return Err(format!("{s:?}: a number and s, m, h or d (15m)")),
    };
    let secs = n * mult;
    if secs > 366 * 86400 {
        return Err(format!("{s:?}: at most a year"));
    }
    Ok(secs)
}

/// `text` cut to its first `max` characters, with `…` when something was cut.
pub fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_owned(),
    }
}

/// Now, in seconds since 1970 (UTC); 0 on a clock set before then.
pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Days since 1970-01-01 (UTC) of a `YYYY-MM-DD` that exists.
pub fn days_of(date: &str) -> Option<i64> {
    cpt_core::clock::days_of(date)
}

/// `YYYY-MM-DDThh:mm:ssZ` (UTC) for a unix time. The conversion is cpt-core's one
/// implementation; programs outside the core use it through this client.
pub fn rfc3339_unix(unix: i64) -> String {
    cpt_core::clock::rfc3339(unix)
}

/// Unix seconds of an RFC 3339 time, in UTC or with an offset, or of a date (its start in
/// UTC); `None` for a day that does not exist or a time without a zone. cpt's own reading.
pub fn unix_of_rfc3339(time: &str) -> Option<i64> {
    cpt_core::clock::parse(time)
}

/// Bytes as lowercase hexadecimal, without separators.
pub fn hex(bytes: impl AsRef<[u8]>) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes = bytes.as_ref();
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// `len` random bytes from the operating system.
pub fn random_bytes(len: usize) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0u8; len];
    getrandom::fill(&mut bytes).map_err(|e| format!("no randomness: {e}"))?;
    Ok(bytes)
}

/// `len` random bytes from the operating system, as lowercase hexadecimal.
pub fn random_hex(len: usize) -> Result<String, String> {
    random_bytes(len).map(hex)
}

/// `prefix` and a random version-4 UUID (`prefix8f3c2a1e-…`).
pub fn uuid4(prefix: &str) -> Result<String, String> {
    let mut bytes = random_bytes(16)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let h = hex(bytes);
    Ok(format!("{prefix}{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

/// Whether two secrets (a key, a ticket, a hash of one) are the same bytes, in a time that
/// depends on their lengths only: where the first difference is cannot be measured. The one
/// comparison for every secret that cpt or a program built on it checks.
pub fn same_bytes(a: impl AsRef<[u8]>, b: impl AsRef<[u8]>) -> bool {
    let (a, b) = (a.as_ref(), b.as_ref());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// The SHA-256 of `bytes` as cpt writes hashes everywhere: 64 lowercase hex digits.
pub fn sha256_hex(bytes: impl AsRef<[u8]>) -> String {
    use sha2::Digest;
    format!("{:x}", sha2::Sha256::digest(bytes.as_ref()))
}

/// JSON with keys sorted at every level: the text to hash. `Value::to_string` keeps the order
/// keys came in when any crate of the build turns on serde_json's `preserve_order`, and sorts
/// them when none does: a digest of it that is kept would change with how a program was built.
pub fn canonical_json(v: &serde_json::Value) -> String {
    use serde_json::Value;
    match v {
        Value::Object(m) => {
            let mut fields: Vec<(&String, &Value)> = m.iter().collect();
            fields.sort_by_key(|(k, _)| *k);
            let parts: Vec<String> = fields.into_iter().map(|(k, v)| format!("{}:{}", Value::String(k.clone()), canonical_json(v))).collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canonical_json).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

/// HMAC-SHA256 (RFC 2104) of `message` under `key` as lowercase hex: a signature the other side
/// makes again with the same secret. Compare one in constant time, not with `==`.
pub fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    use hmac::Mac;
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(message);
    format!("{:x}", mac.finalize().into_bytes())
}

/// SHA-256 over bytes that arrive in pieces, finishing as [`sha256_hex`] writes it.
/// Large streams use this instead of reimplementing the hash or its hex form locally.
#[derive(Default)]
pub struct Sha256(sha2::Sha256);

impl Sha256 {
    pub fn new() -> Sha256 {
        Sha256(<sha2::Sha256 as sha2::Digest>::new())
    }

    pub fn update(&mut self, bytes: impl AsRef<[u8]>) {
        sha2::Digest::update(&mut self.0, bytes);
    }

    pub fn finish_hex(self) -> String {
        format!("{:x}", sha2::Digest::finalize(self.0))
    }
}

impl std::io::Write for Sha256 {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// [`sha256_hex`] of the file at `path`, read in pieces: any size, in constant memory.
pub fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(hash.finish_hex())
}

/// Whether `text` is a SHA-256 as [`sha256_hex`] writes it: 64 lowercase hex digits. Every
/// hash cpt and the programs on it write and read back (records, ids, internal arguments)
/// is checked with this. Uppercase is refused: a hash is also an id and a file name, and ids
/// cpt makes are lowercase only (two spellings of one hash on a file system that ignores
/// case would be one file, compared as text they would be two). A pin a person writes is
/// read with [`sha256_pin`] instead.
pub fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A SHA-256 pin as a person (or another tool) wrote it, in the form cpt keeps it: 64 hex
/// digits, either case, made lowercase; `None` if it is not one. Hex digits carry no meaning
/// in their case and tools print both (`shasum` lowercase, Windows `Get-FileHash`
/// uppercase), so a pin is an outside format, read as such once where it comes in; from
/// there on it is lowercase like every hash cpt writes ([`is_sha256`]). Every pin read from
/// a setting, a record of the person's or an argument goes through this.
pub fn sha256_pin(text: &str) -> Option<String> {
    let pin = text.to_ascii_lowercase();
    is_sha256(&pin).then_some(pin)
}

pub mod env {
    /// cpt's configuration folder (else `~/.config/cpt`).
    pub const CONFIG_DIR: &str = "CPT_CONFIG_DIR";
    /// cpt's state folder (else `~/.local/state/cpt`).
    pub const STATE_DIR: &str = "CPT_STATE_DIR";
    /// Where cpt keeps secrets (`file`: cpt's own file, as tests use it).
    pub const SECRET_BACKEND: &str = "CPT_SECRET_BACKEND";
    /// cpt's own secrets file on Linux (`1`: opted in).
    pub const FILE_SECRETS: &str = "CPT_FILE_SECRETS";
    /// The session a call is made in (`cpt run` sets it for the agent).
    pub const SESSION: &str = "CPT_SESSION";
    /// The run a session belongs to (`cpt run`).
    pub const RUN: &str = "CPT_RUN";
    /// A session's managed tree (`cpt run`).
    pub const ROOT: &str = "CPT_ROOT";
    /// The role a session runs as (`cpt run`).
    pub const ROLE: &str = "CPT_ROLE";
    /// A session agent's own home folder (`cpt run`).
    pub const AGENT_HOME: &str = "CPT_AGENT_HOME";
    /// The grant the person gave a console (`cpt console grant`): a command run with it is
    /// the person's.
    pub const CONSOLE_GRANT: &str = "CPT_CONSOLE_GRANT";
    /// A channel backend's token, as cpt gives it (never an argument).
    pub const CHANNEL_TOKEN: &str = "CPT_CHANNEL_TOKEN";
    /// A file where cpt also writes its `cpt.error/1` line, for a caller whose standard error
    /// is the person's terminal ([`super::Cpt::call_terminal`] sets it).
    pub const ERROR_FILE: &str = "CPT_ERROR_FILE";
    /// How much cpt and the programs built on it say on standard error ([`super::diag`]):
    /// `debug` adds lines for finding a fault. A session does not inherit it.
    pub const LOG: &str = "CPT_LOG";

    use std::path::PathBuf;

    /// Display name for local audit records, never an authorization credential.
    pub fn operator_name() -> String {
        operator_from(|key| std::env::var(key).ok())
    }

    fn operator_from(get: impl Fn(&str) -> Option<String>) -> String {
        ["USER", "USERNAME"].into_iter().filter_map(get).find(|s| !s.trim().is_empty()).unwrap_or_else(|| "unknown".into())
    }

    #[test]
    fn operator_names_include_windows_and_ignore_empty_values() {
        assert_eq!(operator_from(|k| Some(if k == "USER" { " " } else { "operator" }.into())), "operator");
        assert_eq!(operator_from(|_| None), "unknown");
    }

    /// The user's home folder: `HOME`, else (Windows) `USERPROFILE`; an empty value is none.
    pub fn home() -> Option<PathBuf> {
        ["HOME", "USERPROFILE"].iter().filter_map(std::env::var_os).find(|h| !h.is_empty()).map(PathBuf::from)
    }

    const CONFIG_HOME: &str = ".config/cpt";
    const STATE_HOME: &str = ".local/state/cpt";

    /// A matched pair for an explicitly selected home installation.
    pub fn home_folders() -> Option<(PathBuf, PathBuf)> {
        let h = home().filter(|p| p.is_absolute())?;
        Some((h.join(CONFIG_HOME), h.join(STATE_HOME)))
    }

    /// cpt's configuration folder as this process's environment names it: `CPT_CONFIG_DIR`,
    /// else `~/.config/cpt`. As written: not made absolute, links not resolved.
    pub fn config_dir() -> Option<PathBuf> {
        folder(CONFIG_DIR, CONFIG_HOME)
    }

    /// cpt's state folder as this process's environment names it: `CPT_STATE_DIR`, else
    /// `~/.local/state/cpt`. As written, like [`config_dir`].
    pub fn state_dir() -> Option<PathBuf> {
        folder(STATE_DIR, STATE_HOME)
    }

    fn folder(var: &str, under_home: &str) -> Option<PathBuf> {
        std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| home().map(|h| h.join(under_home)))
    }
}

/// What `cpt run` sets for a session: cpt tells a call from a session by them.
const SESSION_VARS: &[&str] = &[env::SESSION, env::RUN, env::ROOT, env::ROLE, env::AGENT_HOME];

/// cpt's own folders and secrets backend.
const FOLDERS: &[&str] = &[env::CONFIG_DIR, env::STATE_DIR, env::SECRET_BACKEND, env::FILE_SECRETS];

/// The user's basics, and where the desktop's display and sound are (cpt's drivers record,
/// play and capture through them: on Linux without these there is no screen or audio).
const BASICS: &[&str] = &[
    "PATH",
    "HOME",
    "USERPROFILE",
    "USER",
    "USERNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "TZ",
    "TERM",
    "TMPDIR",
    "TEMP",
    "SystemRoot",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "PULSE_SERVER",
    "DBUS_SESSION_BUS_ADDRESS",
];

/// The variables a cpt call keeps (the rest is cleared): the basics, cpt's folders, and a
/// session's own (so that cpt knows a call from a session for one).
fn kept() -> impl Iterator<Item = &'static str> {
    BASICS.iter().chain(FOLDERS).chain(SESSION_VARS).copied()
}

/// The variables a program started for cpt's sake keeps (cpt's own folders, the user's
/// basics), as they are in this process.
pub fn kept_env() -> Vec<(String, std::ffi::OsString)> {
    BASICS.iter().chain(FOLDERS).filter_map(|k| std::env::var_os(k).map(|v| (k.to_string(), v))).collect()
}

/// The error of a cpt that failed: its `cpt.error/1` (the last one on standard error), with
/// cpt's kind, else what it wrote (`error`).
pub fn failure(code: Option<i32>, stderr: &[u8]) -> Error {
    let text = String::from_utf8_lossy(stderr);
    match error_line(&text) {
        Some(v) => err(v["kind"].as_str().unwrap_or("error"), v["error"].as_str().unwrap_or_default().trim()),
        None => err("error", format!("cpt exited {code:?}: {}", text.trim())),
    }
}

/// The last `cpt.error/1` line of `text`.
fn error_line(text: &str) -> Option<Value> {
    text.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| v["schema"] == "cpt.error/1")
}

fn has_error_line(stderr: &[u8]) -> bool {
    error_line(&String::from_utf8_lossy(stderr)).is_some()
}

/// The cpt binary, and where it is run (a folder of the managed tree).
#[derive(Debug, Clone)]
pub struct Cpt {
    exe: PathBuf,
    dir: Option<PathBuf>,
    vars: Vec<(String, std::ffi::OsString)>,
    apart: bool,
}

/// An answer, and whether cpt said it held (exit 0) or not (exit 1, e.g. an expectation).
#[derive(Debug, Clone)]
pub struct Answer {
    pub value: Value,
    pub held: bool,
}

impl Cpt {
    pub fn new(exe: impl Into<PathBuf>) -> Cpt {
        Cpt { exe: exe.into(), dir: None, vars: Vec::new(), apart: false }
    }

    /// Pass none of this process's `CPT_*` variables on (its session, its cpt's folders):
    /// cpt gets only those given with [`Cpt::env`]. For a program that starts a cpt of its
    /// own, apart from the one it runs under (tests). Without it, the session and folders
    /// are passed on, as the programs under `projects/` mean them to be: they act for the
    /// session or the person that started them.
    pub fn apart(mut self) -> Cpt {
        self.apart = true;
        self
    }

    /// Give cpt this variable too (e.g. `CPT_CONFIG_DIR`), over this process's.
    pub fn env(mut self, key: &str, value: impl Into<std::ffi::OsString>) -> Cpt {
        self.vars.push((key.into(), value.into()));
        self
    }

    pub fn in_dir(mut self, dir: impl Into<PathBuf>) -> Cpt {
        self.dir = Some(dir.into());
        self
    }

    /// The command that runs `cpt <args>` as this client does (cleared environment but for
    /// what cpt reads, in its folder): for bytes in and out, or the person's terminal. What
    /// it says when it fails: [`failure`].
    pub fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(&self.exe);
        c.args(args).env_clear();
        for k in kept().filter(|k| !(self.apart && k.starts_with("CPT_"))) {
            if let Some(v) = std::env::var_os(k) {
                c.env(k, v);
            }
        }
        for (k, v) in &self.vars {
            c.env(k, v);
        }
        if let Some(d) = &self.dir {
            c.current_dir(d);
        }
        c
    }

    /// [`Cpt::command`] for tokio: the same program, environment and folder.
    #[cfg(feature = "tokio")]
    pub fn async_command(&self, args: &[&str]) -> tokio::process::Command {
        tokio::process::Command::from(self.command(args))
    }

    /// The answer of a finished `cpt` (one run with [`Cpt::command`]): its JSON, which must
    /// be `schema`, or its error with cpt's kind.
    pub fn answer(out: Output, schema: &str) -> Result<Answer, Error> {
        Self::finish(out, schema)
    }

    fn finish(out: std::process::Output, schema: &str) -> Result<Answer, Error> {
        let code = out.status.code();
        if code != Some(0) {
            // A refusal exits 1, an error 2; both say so in cpt.error/1. An exit 1 without it
            // is an answer that did not hold (a transaction's expectation).
            if code != Some(1) || out.stdout.is_empty() || has_error_line(&out.stderr) {
                return Err(failure(code, &out.stderr));
            }
        }
        let value: Value = serde_json::from_slice(&out.stdout).map_err(|e| err("protocol", format!("cpt's answer is not JSON: {e}")))?;
        if value["schema"] != schema {
            return Err(err("protocol", format!("expected {schema}, cpt answered {}", value["schema"])));
        }
        Ok(Answer { value, held: code == Some(0) })
    }

    /// Run `cpt <args>` with no input; its answer must be `schema` (at most [`MAX_ANSWER`]).
    pub fn call(&self, args: &[&str], schema: &str) -> Result<Answer, Error> {
        self.call_bounded(args, schema, MAX_ANSWER)
    }

    /// Run a single JSON command with a hard stdout limit and bounded diagnostics.
    pub fn call_bounded(&self, args: &[&str], schema: &str, max_bytes: usize) -> Result<Answer, Error> {
        Self::finish(self.exchange(args, None, max_bytes, None)?, schema)
    }

    /// [`Cpt::call_bounded`] with a time limit: a cpt that has not answered and ended
    /// within `within` is stopped, and the error's kind is `timeout`. For a command that
    /// only reads or records; a command that starts a session has cpt's own limits.
    pub fn call_within(&self, args: &[&str], schema: &str, max_bytes: usize, within: std::time::Duration) -> Result<Answer, Error> {
        Self::finish(self.exchange(args, None, max_bytes, Some(within))?, schema)
    }

    /// [`Cpt::send_bounded`] with a time limit (see [`Cpt::call_within`]).
    pub fn send_within(&self, args: &[&str], request: &Value, schema: &str, max_bytes: usize, within: std::time::Duration) -> Result<Answer, Error> {
        let body = serde_json::to_vec(request).map_err(|e| err("protocol", e.to_string()))?;
        Self::finish(self.exchange(args, Some(body), max_bytes, Some(within))?, schema)
    }

    /// Run `cpt <args>` with `request` on its standard input, its answer at most `max_bytes`.
    pub fn send_bounded(&self, args: &[&str], request: &Value, schema: &str, max_bytes: usize) -> Result<Answer, Error> {
        let body = serde_json::to_vec(request).map_err(|e| err("protocol", e.to_string()))?;
        Self::finish(self.exchange(args, Some(body), max_bytes, None)?, schema)
    }

    /// Run a command that answers text, not JSON (at most `max_bytes`): its text when it
    /// succeeded, else its error with cpt's kind.
    pub fn call_text(&self, args: &[&str], max_bytes: usize) -> Result<String, Error> {
        let out = self.exchange(args, None, max_bytes, None)?;
        if !out.status.success() {
            return Err(failure(out.status.code(), &out.stderr));
        }
        String::from_utf8(out.stdout).map_err(|e| err("protocol", format!("cpt's answer is not text: {e}")))
    }

    /// Run a command that answers one JSON document per line, each `schema`. The lines come
    /// as cpt writes them (none longer than `max_line` bytes); a line that is not `schema`
    /// stops cpt and is the last item, and so is cpt's error when it failed.
    pub fn lines(&self, args: &[&str], schema: &str, max_line: usize) -> Result<Lines, Error> {
        let mut child = self
            .command(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| err("spawn", format!("{}: {e}", self.exe.display())))?;
        let stderr = child.stderr.take().map(drain);
        let out = io::BufReader::new(child.stdout.take().ok_or_else(|| err("spawn", "missing CPT stdout"))?);
        Ok(Lines { child, out, stderr, schema: schema.to_owned(), max_line, done: false })
    }

    /// Run `cpt <args>`, `input` on its standard input (else none), reading at most
    /// `max_bytes` of its answer and [`MAX_DIAGNOSTICS`] of its diagnostics, within `within`
    /// when one is given.
    fn exchange(&self, args: &[&str], input: Option<Vec<u8>>, max_bytes: usize, within: Option<std::time::Duration>) -> Result<Output, Error> {
        let limits = Limits { within, stdout: max_bytes as u64, stderr: MAX_DIAGNOSTICS, own_group: false };
        match run_bounded(&mut self.command(args), input, &limits) {
            Ok(ran) => Ok(Output { status: ran.status, stdout: ran.stdout, stderr: ran.stderr }),
            Err(Stopped::Spawn(e)) => Err(err("spawn", format!("{}: {e}", self.exe.display()))),
            Err(Stopped::TooLarge(_)) => Err(err("protocol", "CPT response exceeds the output size limit")),
            Err(Stopped::TimedOut(d)) => {
                let what = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
                Err(err("timeout", format!("cpt {what} took longer than {} s and was stopped", d.as_secs_f64())))
            }
            Err(Stopped::Io(e)) => Err(err("spawn", e.to_string())),
        }
    }

    /// [`Cpt::call_bounded`] for tokio. cpt is killed when the future is dropped (a timeout).
    #[cfg(feature = "tokio")]
    pub async fn call_async(&self, args: &[&str], schema: &str, max_bytes: usize) -> Result<Answer, Error> {
        use tokio::io::AsyncReadExt;
        let mut child = self
            .async_command(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| err("spawn", format!("{}: {e}", self.exe.display())))?;
        let mut out = child.stdout.take().ok_or_else(|| err("spawn", "missing CPT stdout"))?;
        let mut diagnostics = child.stderr.take().ok_or_else(|| err("spawn", "missing CPT stderr"))?;
        let answer = async {
            let mut stdout = Vec::new();
            let read = (&mut out).take((max_bytes as u64).saturating_add(1)).read_to_end(&mut stdout).await;
            if read.is_err() || stdout.len() > max_bytes {
                let _ = child.start_kill();
            }
            read.map(|_| stdout)
        };
        let errors = async {
            let mut kept = Vec::new();
            (&mut diagnostics).take(MAX_DIAGNOSTICS).read_to_end(&mut kept).await?;
            tokio::io::copy(&mut diagnostics, &mut tokio::io::sink()).await?;
            Ok::<_, io::Error>(kept)
        };
        let (stdout, stderr) = tokio::join!(answer, errors);
        let status = child.wait().await.map_err(|e| err("spawn", e.to_string()))?;
        let (stdout, stderr) = (stdout.map_err(|e| err("spawn", e.to_string()))?, stderr.map_err(|e| err("spawn", e.to_string()))?);
        if stdout.len() > max_bytes {
            return Err(err("protocol", "CPT response exceeds the output size limit"));
        }
        Self::finish(Output { status, stdout, stderr }, schema)
    }

    /// Run a versioned JSON command while preserving the person's terminal.
    pub fn call_terminal(&self, args: &[&str], schema: &str) -> Result<Answer, Error> {
        if !std::io::stdin().is_terminal() {
            return Err(err("people_only", "this command requires a terminal"));
        }
        Self::finish(self.with_terminal(args)?, schema)
    }

    /// Run `cpt <args>` with this process's terminal for its standard input and error, its
    /// answer piped. Its message goes to the person; its `cpt.error/1` comes back through a
    /// file of this call's own ([`env::ERROR_FILE`]), as if cpt had written it on a pipe.
    fn with_terminal(&self, args: &[&str]) -> Result<Output, Error> {
        let path = std::env::temp_dir().join(format!("cpt-error-{}-{}.json", std::process::id(), nonce()));
        write_private(&path, b"").map_err(|e| err("spawn", format!("{}: {e}", path.display())))?;
        let out = self.command(args).env(env::ERROR_FILE, &path).stdin(Stdio::inherit()).stdout(Stdio::piped()).stderr(Stdio::inherit()).output();
        let mut said = Vec::new();
        if let Ok(f) = std::fs::File::open(&path) {
            let _ = f.take(MAX_DIAGNOSTICS).read_to_end(&mut said);
        }
        let _ = std::fs::remove_file(&path);
        let mut out = out.map_err(|e| err("spawn", format!("{}: {e}", self.exe.display())))?;
        out.stderr = said;
        Ok(out)
    }

    /// Run `cpt <args>` with `request` on its standard input (an answer of at most
    /// [`MAX_ANSWER`]).
    pub fn send(&self, args: &[&str], request: &Value, schema: &str) -> Result<Answer, Error> {
        self.send_bounded(args, request, schema, MAX_ANSWER)
    }

    /// Submit an edit without replacing the operator's terminal with a pipe.
    /// A non-interactive caller still needs the usual delegation.
    pub fn label_edit(&self, compartment: &str, request: &Value) -> Result<Value, Error> {
        use std::io::IsTerminal;
        let args = ["label", "edit", compartment];
        let answer =
            if std::io::stdin().is_terminal() { self.at_terminal(&args, request, "cpt.label-edit/1")? } else { self.send(&args, request, "cpt.label-edit/1")? };
        Ok(answer.value)
    }

    /// Run `cpt <args> --in <file>` with this process's terminal: the person may be asked.
    fn at_terminal(&self, args: &[&str], request: &Value, schema: &str) -> Result<Answer, Error> {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("cpt-request-{}-{}.json", std::process::id(), nonce()));
        write_private(&path, &serde_json::to_vec(request).map_err(|e| err("protocol", e.to_string()))?)
            .map_err(|e| err("spawn", format!("{}: {e}", path.display())))?;
        let p = path.to_string_lossy().into_owned();
        let mut a: Vec<&str> = args.to_vec();
        a.extend(["--in", p.as_str()]);
        let out = self.with_terminal(&a);
        let _ = std::fs::remove_file(&path);
        let out = out?;
        let code = out.status.code();
        if code != Some(0) {
            if has_error_line(&out.stderr) {
                return Err(failure(code, &out.stderr));
            }
            // Its message went to the person's terminal, and no cpt.error/1 came back (a cpt
            // older than CPT_ERROR_FILE): the kind follows cpt's exit code.
            let kind = if code == Some(1) { "refused" } else { "error" };
            return Err(err(kind, format!("cpt exited {code:?}; its message is above")));
        }
        Self::finish(out, schema)
    }

    /// `cpt settings <ext>`, as cpt answers it ([`Cpt::extension_settings`] checks it).
    fn settings(&self, ext: &str) -> Result<Value, Error> {
        Ok(self.call(&["settings", ext], "cpt.settings/1")?.value)
    }

    /// The program `ext`'s settings, as the person wrote them in `<config>/ext/<ext>.toml`,
    /// for an operator process with an absolute cpt: checked to be `ext`'s and a table.
    pub fn extension_settings(&self, ext: &str) -> Result<Value, Error> {
        Ok(self.extension(ext)?["settings"].take())
    }

    /// The whole `cpt.settings/1` answer of [`Cpt::extension_settings`], with the `uses` the
    /// person declared ([`uses::declared`]).
    pub fn extension(&self, ext: &str) -> Result<Value, Error> {
        if !self.exe.is_absolute() {
            return Err(err("usage", "CPT executable must be an absolute path"));
        }
        if self.session_vars_set() {
            return Err(err("people_only", "extension settings require an operator process"));
        }
        let answer = self.settings(ext)?;
        if answer["ext"] != ext || !answer["settings"].is_object() {
            return Err(err("protocol", "settings response does not match the extension"));
        }
        Ok(answer)
    }

    /// Read an absolute path setting required by a command.
    pub fn path_setting<'a>(settings: &'a Value, field: &str) -> Result<&'a str, Error> {
        settings[field]
            .as_str()
            .filter(|value| Path::new(value).is_absolute())
            .ok_or_else(|| err("usage", format!("extension settings require an absolute path in {field}")))
    }

    /// One of the operator's files (`file` relative to cpt's config folder, as `cpt ext
    /// files` names it): `cpt.config-get/1` (`exists`, `text`, `sha256`, `path`).
    pub fn config_get(&self, file: &str) -> Result<Value, Error> {
        Ok(self.call(&["config", "get", file], "cpt.config-get/1")?.value)
    }

    /// Write one of the operator's files whole through cpt (`cpt config put`): cpt checks
    /// the text as it reads that file, and it then waits for the person's `cpt ext accept`.
    /// `if_sha256`: the sha256 it must have now (`""`: no file yet).
    pub fn config_put(&self, file: &str, text: &str, if_sha256: Option<&str>) -> Result<Value, Error> {
        let mut request = json!({ "schema": "cpt.config-put/1", "file": file, "text": text });
        if let Some(h) = if_sha256 {
            request["if_sha256"] = json!(h);
        }
        Ok(self.send(&["config", "put"], &request, "cpt.config-put/1")?.value)
    }

    /// `cpt config put` of the edit form: `merge` (a TOML fragment) merged into the file as
    /// it is under its lock — add-only, idempotent, what it already says differently answered
    /// as `conflicts` and never overwritten — after the keys or array entries `remove` names
    /// (`[{"path": [key, ...], "entry": ...}]`, remove-then-merge is a replacement) are taken
    /// away. `if_no_conflict`: nothing at all is written while there is a conflict (`written`
    /// false). Same check, gate and acceptance as the whole-text write.
    pub fn config_merge(&self, file: &str, merge: Option<&str>, remove: &Value, if_sha256: Option<&str>, if_no_conflict: bool) -> Result<Value, Error> {
        let mut request = json!({ "schema": "cpt.config-put/1", "file": file, "remove": remove, "if_no_conflict": if_no_conflict });
        if let Some(m) = merge {
            request["merge"] = json!(m);
        }
        if let Some(h) = if_sha256 {
            request["if_sha256"] = json!(h);
        }
        Ok(self.send(&["config", "put"], &request, "cpt.config-put/1")?.value)
    }

    /// cpt as installed with this program (`cargo install` puts them in one folder), else
    /// the first `cpt` on `PATH`: for a program that is not given cpt's path.
    pub fn installed() -> Result<Cpt, Error> {
        let name = if cfg!(windows) { "cpt.exe" } else { "cpt" };
        let beside = std::env::current_exe().ok().and_then(|me| me.parent().map(|d| d.join(name)));
        let on_path = std::env::var_os("PATH").and_then(|p| platform::find_on(name, &p));
        beside
            .into_iter()
            .chain(on_path)
            .find(|p| p.is_absolute() && p.is_file())
            .map(Cpt::new)
            .ok_or_else(|| err("not_found", format!("cpt is neither beside this program nor on PATH ({})", platform::SEARCHED)))
    }

    /// `cpt caller` (cpt.caller/1): whether this process runs inside an agent session, as
    /// cpt decides it for its own commands: a launch's variables, or a running launch's
    /// agent among this process's parents (in the managed tree of [`Cpt::in_dir`]'s folder,
    /// else of this process's). When neither can be told — the tree's launches cannot be
    /// read, the parents cannot all be read — `session` stays true and `unclear` says why:
    /// what cannot be told apart from a session is treated as one.
    pub fn caller(&self) -> Result<Value, Error> {
        Ok(self.call(&["caller"], "cpt.caller/1")?.value)
    }

    /// Go on only in an operator's process, never inside an agent session: refused (kind
    /// `people_only`) at once when a session's variables are set, else as `cpt caller`
    /// says, so removing the variables does not get a session past it.
    pub fn require_operator(&self, what: &str) -> Result<(), Error> {
        if self.session_vars_set() {
            return Err(err("people_only", format!("{what} is the operator's: it does not run inside an agent session")));
        }
        let c = self.caller()?;
        if c["session"] != false {
            if let Some(why) = c["unclear"].as_str() {
                return Err(err(
                    "people_only",
                    format!("{what} is the operator's: cpt cannot tell whether this process runs inside an agent session ({why}), so it is treated as one"),
                ));
            }
            let by = c["by"].as_str().unwrap_or("cpt");
            return Err(err("people_only", format!("{what} is the operator's: cpt finds this process inside an agent session ({by})")));
        }
        Ok(())
    }

    /// Whether one of a session's variables is set for the cpt this client starts: this
    /// process's, or, [`Cpt::apart`], those given to the client. Either way `cpt caller`
    /// decides after it (a session that drops its variables is found among the parents).
    fn session_vars_set(&self) -> bool {
        if self.apart {
            return self.vars.iter().any(|(k, _)| SESSION_VARS.contains(&k.as_str()));
        }
        SESSION_VARS.iter().any(|key| std::env::var_os(key).is_some())
    }
}

/// Read a pipe apart (keeping the first [`MAX_DIAGNOSTICS`] bytes) so that it never fills.
fn drain(mut pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<io::Result<Vec<u8>>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        pipe.by_ref().take(MAX_DIAGNOSTICS).read_to_end(&mut kept)?;
        io::copy(&mut pipe, &mut io::sink())?;
        Ok(kept)
    })
}

/// The lines of a command that answers JSON lines ([`Cpt::lines`]). Dropping it before the
/// end stops cpt.
pub struct Lines {
    child: std::process::Child,
    out: io::BufReader<std::process::ChildStdout>,
    stderr: Option<std::thread::JoinHandle<io::Result<Vec<u8>>>>,
    schema: String,
    max_line: usize,
    done: bool,
}

impl Lines {
    fn step(&mut self) -> Option<Result<Value, Error>> {
        loop {
            let line = match files::read_line_at_most(&mut self.out, self.max_line as u64) {
                Ok(Some(line)) => line,
                Ok(None) => return self.end().err().map(Err),
                Err(e) if files::too_large(&e).is_some() => {
                    return Some(Err(self.stop(err("protocol", format!("a line of cpt's answer is longer than {} bytes", self.max_line)))))
                }
                Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                    return Some(Err(self.stop(err("protocol", format!("cpt's answer is not JSON lines: {e}")))))
                }
                Err(e) => return Some(Err(self.stop(err("spawn", e.to_string())))),
            };
            if line.trim().is_empty() {
                continue;
            }
            let value = match serde_json::from_str::<Value>(&line) {
                Ok(v) if v["schema"] == self.schema.as_str() => v,
                Ok(v) => return Some(Err(self.stop(err("protocol", format!("expected {}, cpt answered {}", self.schema, v["schema"]))))),
                Err(e) => return Some(Err(self.stop(err("protocol", format!("cpt's answer is not JSON lines: {e}"))))),
            };
            return Some(Ok(value));
        }
    }

    /// Stop cpt: `e` is the last item.
    fn stop(&mut self, e: Error) -> Error {
        let _ = self.child.kill();
        let _ = self.child.wait();
        e
    }

    /// The end of the answer: cpt's error, if it failed.
    fn end(&mut self) -> Result<(), Error> {
        let status = self.child.wait().map_err(|e| err("spawn", e.to_string()))?;
        let stderr = match self.stderr.take() {
            Some(h) => h.join().map_err(|_| err("spawn", "CPT diagnostics reader stopped"))?.map_err(|e| err("spawn", e.to_string()))?,
            None => Vec::new(),
        };
        if status.success() {
            Ok(())
        } else {
            Err(failure(status.code(), &stderr))
        }
    }
}

impl Iterator for Lines {
    type Item = Result<Value, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let item = self.step();
        if !matches!(item, Some(Ok(_))) {
            self.done = true;
        }
        item
    }
}

impl Drop for Lines {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// A number for a temp file's name, never the same twice in this process: the clock alone
/// repeats (two threads in the same microsecond), and a repeated name would make a call
/// fail (`create_new`) or read another call's file.
fn nonce() -> u128 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    (t << 20) ^ u128::from(N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)?.write_all(bytes)
}

/// The scope of what holds no compartment's information.
pub const OPERATOR: &str = "operator";

#[cfg(test)]
mod error_line_tests {
    use super::*;

    #[test]
    fn two_names_asked_for_at_once_are_never_the_same() {
        let names: std::collections::HashSet<u128> = (0..10_000).map(|_| nonce()).collect();
        assert_eq!(names.len(), 10_000);
    }

    #[test]
    fn a_refusal_exits_1_and_what_did_not_run_exits_2() {
        let code = |kind: &str| err(kind, "x").exit_code();
        assert_eq!(["refused", "gate", "budget", "people_only"].map(code), [1; 4]);
        assert_eq!(["usage", "not_found", "audit_log", "error", "spawn", "protocol", "a-later-kind"].map(code), [2; 7]);
        assert_eq!(Error::from("plain").kind, "error");
        assert_eq!(err("gate", "no").to_json(), json!({ "schema": "cpt.error/1", "error": "no", "kind": "gate" }));
    }

    #[test]
    fn the_error_line_is_found_even_with_other_json_after_it() {
        let text = "cpt: no\n{\"schema\":\"cpt.error/1\",\"error\":\"no\",\"kind\":\"refused\"}\n42\n{\"other\":1}\n";
        assert_eq!(error_line(text).unwrap()["kind"], "refused");
    }

    #[test]
    fn the_desktops_display_and_sound_are_kept_for_cpts_drivers() {
        for k in ["DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "PULSE_SERVER"] {
            assert!(kept().any(|x| x == k), "{k}");
        }
    }
}

#[cfg(test)]
mod sha256_tests {
    use super::*;

    #[test]
    fn a_sha256_is_64_lowercase_hex_digits_only() {
        let h = sha256_hex(b"abc");
        assert_eq!(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(is_sha256(&h));
        assert!(!is_sha256(&h.to_uppercase()), "uppercase is another spelling of the id");
        assert!(!is_sha256(&h[..63]));
        assert!(!is_sha256(&format!("{h}0")));
        assert!(!is_sha256(&h.replace('a', "g")));
        assert!(!is_sha256(""));
        // 64 bytes, not 64 hex digits.
        assert!(!is_sha256(&"é".repeat(32)));
    }

    #[test]
    fn a_pin_is_64_hex_digits_of_either_case_kept_lowercase() {
        let h = sha256_hex(b"abc");
        assert_eq!(sha256_pin(&h).as_deref(), Some(h.as_str()));
        // As Windows' Get-FileHash prints it, or mixed: the same pin.
        assert_eq!(sha256_pin(&h.to_uppercase()).as_deref(), Some(h.as_str()));
        let mixed: String = h.chars().enumerate().map(|(i, c)| if i % 2 == 0 { c.to_ascii_uppercase() } else { c }).collect();
        assert_eq!(sha256_pin(&mixed).as_deref(), Some(h.as_str()));
        for bad in [String::new(), h[..63].to_owned(), format!("{h}0"), h.replace('a', "g"), format!(" {}", &h[1..]), "É".repeat(32)] {
            assert_eq!(sha256_pin(&bad), None, "{bad:?}");
        }
        // Whatever it gives is what is_sha256 takes.
        assert!(sha256_pin(&h.to_uppercase()).is_some_and(|p| is_sha256(&p)));
    }

    #[test]
    fn a_files_hash_is_the_hash_of_its_bytes_read_in_pieces() {
        let p = std::env::temp_dir().join(format!("cpt-client-sha-{}-{}", std::process::id(), nonce()));
        // Larger than one read, so the pieces are put together in order.
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&p, &bytes).unwrap();
        assert_eq!(sha256_file(&p).unwrap(), sha256_hex(&bytes));
        let mut stream = crate::Sha256::new();
        stream.update(&bytes[..100]);
        std::io::Write::write_all(&mut stream, &bytes[100..]).unwrap();
        assert_eq!(stream.finish_hex(), sha256_hex(&bytes));
        std::fs::remove_file(&p).unwrap();
        let e = sha256_file(&p).unwrap_err();
        assert!(e.starts_with(&p.display().to_string()), "{e}");
    }
}

#[cfg(test)]
mod bounded_read_tests {
    use super::files::{read_at_most, read_file_at_most, read_line_at_most, read_string_at_most, read_text_at_most, too_large};
    use std::io::{BufReader, ErrorKind};

    #[test]
    fn a_read_at_its_limit_passes_and_one_byte_more_is_refused_not_cut() {
        assert_eq!(read_at_most(&b"abcd"[..], 4).unwrap(), b"abcd");
        assert_eq!(read_at_most(&b""[..], 0).unwrap(), b"");
        let e = read_at_most(&b"abcde"[..], 4).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::FileTooLarge);
        assert_eq!(too_large(&e).map(|t| t.limit), Some(4));
        assert!(e.to_string().contains("limit of 4 bytes"), "{e}");
        // Reads no more than one byte past the limit, whatever is left.
        let mut endless = std::io::repeat(b'x');
        assert!(too_large(&read_at_most(&mut endless, 1 << 10).unwrap_err()).is_some());
    }

    #[test]
    fn a_file_is_read_whole_or_refused_with_its_path_and_limit() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        std::fs::write(&p, "hello").unwrap();
        assert_eq!(read_file_at_most(&p, 5).unwrap(), b"hello");
        assert_eq!(read_text_at_most(&p, 5).unwrap(), "hello");
        let e = read_text_at_most(&p, 4).unwrap_err();
        let t = too_large(&e).expect("too large");
        assert_eq!((t.limit, t.path.as_deref()), (4, Some(p.as_path())));
        assert!(e.to_string().contains("a.txt") && e.to_string().contains("limit of 4 bytes"), "{e}");
        let missing = read_file_at_most(&dir.path().join("none"), 5).unwrap_err();
        assert_eq!(missing.kind(), ErrorKind::NotFound);
        assert!(missing.to_string().contains("none") && too_large(&missing).is_none(), "{missing}");
        std::fs::write(&p, b"\xff\xfe").unwrap();
        assert_eq!(read_text_at_most(&p, 5).unwrap_err().kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn a_text_reader_is_utf8_whole_and_bounded() {
        assert_eq!(read_string_at_most(&b"hello"[..], 5).unwrap(), "hello");
        assert_eq!(read_string_at_most("あ".as_bytes(), 3).unwrap(), "あ");
        assert!(too_large(&read_string_at_most(&b"abcdef"[..], 5).unwrap_err()).is_some());
        assert_eq!(read_string_at_most(&b"\xff"[..], 5).unwrap_err().kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn lines_are_read_one_by_one_up_to_their_limit() {
        let mut r = BufReader::new(&b"ab\r\ncd\n\nlast"[..]);
        let mut seen = Vec::new();
        while let Some(l) = read_line_at_most(&mut r, 4).unwrap() {
            seen.push(l);
        }
        assert_eq!(seen, ["ab", "cd", "", "last"]);
        // Four bytes and the newline pass; five do not, with or without the newline.
        assert_eq!(read_line_at_most(&mut BufReader::new(&b"abcd\n"[..]), 4).unwrap().as_deref(), Some("abcd"));
        for long in [&b"abcde\nx\n"[..], b"abcde"] {
            let e = read_line_at_most(&mut BufReader::new(long), 4).unwrap_err();
            assert_eq!(too_large(&e).map(|t| t.limit), Some(4), "{e}");
        }
        let e = read_line_at_most(&mut BufReader::new(&b"\xff\n"[..]), 4).unwrap_err();
        assert!(e.kind() == ErrorKind::InvalidData && too_large(&e).is_none());
    }
}

#[cfg(test)]
mod atomic_write_tests {
    #[cfg(unix)]
    use super::files::replace_private;
    use super::files::{create_new, replace};
    use std::path::Path;

    #[test]
    fn a_file_is_replaced_whole_and_no_temporary_file_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(&path, b"old").unwrap();
        replace(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        replace(&path, b"").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"");
        let names: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["state.json"], "only the target remains");
    }

    #[test]
    fn create_writes_once_and_refuses_to_clobber() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("once.json");
        create_new(&path, b"first").unwrap();
        let e = create_new(&path, b"second").unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        let names: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["once.json"], "only the target remains");
    }

    #[cfg(unix)]
    #[test]
    fn a_private_replacement_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret.json");
        replace_private(&path, b"secret").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn replacing_a_file_keeps_its_unix_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("document.txt");
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        replace(&path, b"new").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);
    }

    #[test]
    fn a_path_without_a_file_name_is_refused() {
        assert_eq!(replace(Path::new(""), b"x").unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn an_hmac_is_rfc_4231s() {
        // Test cases 2 (a short key) and 6 (one longer than the hash's block).
        assert_eq!(hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        let long = hmac_sha256_hex(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First");
        assert_eq!(long, "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54");
    }

    /// A stand-in for cpt that fails with `kind`, its `cpt.error/1` only in `CPT_ERROR_FILE`
    /// (as a cpt whose standard error is the person's terminal writes it).
    fn failing(kind: &str, code: i32) -> PathBuf {
        let p = std::env::temp_dir().join(format!("cpt-client-fake-{}-{}", std::process::id(), nonce()));
        let script = format!(
            "#!/bin/sh\necho 'cpt: nothing here' >&2\n[ -n \"$CPT_ERROR_FILE\" ] && printf '%s\\n' '{{\"schema\":\"cpt.error/1\",\"error\":\"nothing here\",\"kind\":\"{kind}\"}}' > \"$CPT_ERROR_FILE\"\nexit {code}\n"
        );
        crate::pinned::write_program(&p, &mut script.as_bytes()).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
        p
    }

    #[test]
    fn a_call_at_the_terminal_keeps_the_kind_cpt_wrote_to_its_error_file() {
        let exe = failing("not_found", 2);
        let c = Cpt::new(&exe).in_dir(std::env::temp_dir());
        let e = Cpt::finish(c.with_terminal(&["work", "show", "w9"]).unwrap(), "cpt.work/1").unwrap_err();
        assert_eq!((e.kind.as_str(), e.message.as_str()), ("not_found", "nothing here"));
        let e = c.at_terminal(&["dialog"], &json!({}), "cpt.dialog/1").unwrap_err();
        assert_eq!(e.kind, "not_found");
        let _ = std::fs::remove_file(exe);
    }

    #[test]
    fn a_refusal_at_the_terminal_is_a_refusal_not_an_answer() {
        let exe = failing("people_only", 1);
        let c = Cpt::new(&exe).in_dir(std::env::temp_dir());
        let e = c.at_terminal(&["queue", "answer"], &json!({}), "cpt.queue/1").unwrap_err();
        assert_eq!(e.kind, "people_only");
        let _ = std::fs::remove_file(exe);
    }
}

#[cfg(test)]
mod common_format_tests {
    #[test]
    fn a_quoted_word_stays_one_word_of_the_shell() {
        assert_eq!(super::sh_quote("a b; $(x) `y` \"z\""), "'a b; $(x) `y` \"z\"'");
        assert_eq!(super::sh_quote("it's"), "'it'\\''s'");
        assert_eq!(super::sh_quote(""), "''");
    }

    #[test]
    fn hex_random_and_uuid_have_the_shared_forms() {
        assert_eq!(super::hex([0, 15, 16, 255]), "000f10ff");
        assert_eq!(super::rfc3339_unix(0), "1970-01-01T00:00:00Z");
        let h = super::random_hex(16).unwrap();
        assert_eq!(h.len(), 32);
        assert!(h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        let u = super::uuid4("x-").unwrap();
        assert_eq!(u.len(), 38);
        assert_eq!(u.as_bytes()[2 + 14], b'4');
        assert!(matches!(u.as_bytes()[2 + 19], b'8' | b'9' | b'a' | b'b'));
    }
}
