//! `cpt llms`: which LLMs this machine can reach, and the `connections.toml` entries that
//! would let a compartment use them. Kyberion's provider discovery, cut down to what a
//! label needs.
//!
//! Three kinds of evidence, none of which reveals a secret:
//! * agent CLIs on PATH (or where their adapter says they install themselves), by their
//!   adapter's probe ([`crate::adapter::Describe::probe`]);
//! * API keys and cloud settings in the environment, by name only, and cloud profiles by
//!   their names in a file of the person's home;
//! * LLM servers on this machine, by their model lists on localhost.
//!
//! What to look for, and the connection to suggest for each, is the adapters' to say
//! ([`crate::adapter::Adapter::detect`], [`cpt_adapter::detect::Sign`]): this module only
//! looks. A sign of a WebAssembly adapter never receives a value from the environment: its
//! placeholders keep their defaults, so the pinned module cannot have cpt print a key it
//! names. `${adapter}` and `${adapter_sha256}` are filled with its connection's pinned
//! module instead, so its suggested connection uses the same adapter.

use crate::adapter::Inventory;
use crate::connect::WasmRef;
use cpt_adapter::detect::{self, Sign};
use serde::Serialize;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An agent program.
    AgentCli,
    /// A key or cloud setting in the environment, or a cloud profile.
    Cloud,
    /// An LLM server on this machine.
    LocalServer,
}

#[derive(Debug, Clone, Serialize)]
pub struct Found {
    /// Advertised output modalities only. A model list never authorizes a connection.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub advertised_generation: Vec<String>,
    pub name: String,
    pub kind: Kind,
    pub detail: String,
    /// `cpt run` can use it as it is (no more settings needed).
    pub usable_by_cpt_run: bool,
    /// A `connections.toml` entry for it, when one is needed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The name to put in a label's `allow`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_name: Option<String>,
    /// The pinned adapter connection this program was found through. Internal evidence for
    /// exact adoption; never part of the JSON report.
    #[serde(skip)]
    pub defined_wasm: Option<WasmRef>,
}

/// The program's first version line, for an adapter to accept or refuse before a launch.
pub fn program_line(bin: &Path, args: &[&str]) -> Option<String> {
    version(bin, args, Duration::from_secs(5))
}

/// The most of a version probe's output that is read (each stream).
const VERSION_OUTPUT_MAX: usize = 64 << 10;

/// Run `bin args` with a deadline; its first output line on success. At the deadline it is
/// killed with what it started. It is not boxed: the program is the person's own (found on
/// PATH, where its adapter installs it, or named in their settings) and runs as they would
/// run it.
fn version(bin: &Path, args: &[&str], limit: Duration) -> Option<String> {
    let mut c = Command::new(bin);
    c.args(args);
    let ran = crate::runtime::run_bounded(c, crate::runtime::Bounds::new(Some(limit), VERSION_OUTPUT_MAX)).ok()?;
    if ran.timed_out || !ran.output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&ran.output.stdout).lines().next().unwrap_or("").trim().to_owned())
}

/// A sign an adapter declared, with the pinned module it came from (`None` for a built-in
/// adapter or for cpt's own informational list).
struct Declared {
    sign: Sign,
    wasm: Option<WasmRef>,
}

/// The signs one adapter may declare. A module is pinned, but its declarations still reach
/// the person's shell, home and localhost; they are bounded before cpt acts on them.
const SIGNS_MAX: usize = 32;
const DETAIL_MAX: usize = 500;
const CONNECTION_MAX: usize = 4096;

fn detail_ok(s: &str) -> bool {
    crate::name::line_ok(s, DETAIL_MAX)
}

fn connection_ok(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= CONNECTION_MAX && !s.chars().any(|c| crate::name::control(c) && c != '\n' && c != '\t')
}

fn env_name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') && !s.as_bytes()[0].is_ascii_digit()
}

fn program_name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

fn probe_ok(probe: &[String]) -> bool {
    probe.len() == 1 && matches!(probe[0].as_str(), "--version" | "--help")
}

fn relative_file_ok(file: &str) -> bool {
    !file.is_empty()
        && file.len() <= 256
        && Path::new(file).components().all(|c| matches!(c, Component::Normal(_)))
        && file.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
}

fn server_path_ok(path: &str) -> bool {
    path.starts_with('/') && path.len() <= 256 && path.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

fn name_ok(name: &str) -> bool {
    crate::name::ok(name)
}

/// Why `signs` may not be acted on, if any. This is validation of the wire contract, not a
/// judgment of the adapter's semantics.
pub(crate) fn check_signs(adapter: &str, signs: &[Sign]) -> Result<(), String> {
    if signs.len() > SIGNS_MAX {
        return Err(format!("adapter '{adapter}' declares {} detection signs; at most {SIGNS_MAX}", signs.len()));
    }
    for sign in signs {
        match sign {
            Sign::Program { name, program, probe } => {
                if !name_ok(name) || !program_name_ok(program) || !probe_ok(probe) {
                    return Err(format!(
                        "adapter '{adapter}' declares program sign '{name}': its name uses cpt's name rules, the program is a plain executable name, and the probe is exactly --version or --help"
                    ));
                }
            }
            Sign::Env { name, any, detail, connection } => {
                if !name_ok(name) || any.is_empty() || any.len() > 8 || !any.iter().all(|k| env_name_ok(k)) || !detail_ok(detail) {
                    return Err(format!("adapter '{adapter}' declares environment sign '{name}': check its name, variables and bounded detail"));
                }
                if connection.as_deref().is_some_and(|c| !connection_ok(c)) {
                    return Err(format!("adapter '{adapter}' declares environment sign '{name}': its connection is bounded text without control characters"));
                }
            }
            Sign::Profiles { name, file, prefix, detail, connection } => {
                if !name_ok(name)
                    || !relative_file_ok(file)
                    || prefix.is_empty()
                    || prefix.len() > 64
                    || prefix.chars().any(crate::name::control)
                    || !detail_ok(detail)
                    || !connection_ok(connection)
                {
                    return Err(format!("adapter '{adapter}' declares profiles sign '{name}': its file is a bounded relative path in the person's home, and its text is bounded"));
                }
            }
            Sign::Server { name, port, path, detail, connection } => {
                if !name_ok(name) || *port < 1024 || !server_path_ok(path) || !detail_ok(detail) || !connection_ok(connection) {
                    return Err(format!(
                        "adapter '{adapter}' declares server sign '{name}': use an unprivileged localhost port, a bounded absolute URL path, and bounded text"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The adapters' detection catalogue. `detect` is asked once of each adapter; the answers
/// are then shared by the three kinds of evidence.
pub struct Detection<'a> {
    inventory: &'a Inventory,
    signs: Vec<Declared>,
}

impl<'a> Detection<'a> {
    pub fn new(inventory: &'a Inventory) -> Self {
        let mut signs = Vec::new();
        for (i, a) in inventory.adapters.iter().enumerate() {
            let wasm = inventory.wasm.get(i).cloned().flatten();
            let declared = a.detect();
            if let Err(why) = check_signs(&a.describe().name, &declared) {
                crate::diag::warn("llms.adapter", format!("{why}; its detection signs are not used"));
                continue;
            }
            // A module built from a built-in adapter declares the same signs. Each thing is
            // found once, as the built-in adapter declares it.
            let builtin: Vec<&Sign> = signs.iter().filter(|d: &&Declared| wasm.is_some() && d.wasm.is_none()).map(|d| &d.sign).collect();
            let (known, own): (Vec<Sign>, Vec<Sign>) = declared.into_iter().partition(|s| builtin.iter().any(|b| b.name() == s.name()));
            for sign in known.iter().filter(|s| !builtin.contains(s)) {
                crate::diag::warn(
                    "llms.adapter",
                    format!(
                        "adapter '{}' declares the sign '{}', a built-in adapter's name with another meaning: the built-in one is used; rename the module's",
                        a.describe().name,
                        sign.name()
                    ),
                );
            }
            signs.extend(own.into_iter().map(|sign| Declared { sign, wasm: wasm.clone() }));
        }
        signs.extend(detect::others().into_iter().map(|sign| Declared { sign, wasm: None }));
        Self { inventory, signs }
    }

    /// Whether `connection` is one that a sign of the module `wasm` suggests: what that sign
    /// finds is the evidence for it, not that the module's program is here.
    fn suggested(&self, wasm: &WasmRef, connection: &str) -> bool {
        self.signs.iter().filter(|d| d.wasm.as_ref() == Some(wasm)).any(|d| match &d.sign {
            Sign::Program { .. } => false,
            Sign::Env { name, .. } => connection == name,
            Sign::Profiles { name, .. } | Sign::Server { name, .. } => connection.strip_prefix(name.as_str()).is_some_and(|rest| rest.starts_with('-')),
        })
    }

    /// Agent programs the adapters and their signs name.
    pub fn agents(&self, home: &Path, path_var: Option<&std::ffi::OsStr>) -> Vec<Found> {
        struct Row {
            name: String,
            program: String,
            probe: Vec<String>,
            usable: bool,
            allow_name: Option<String>,
            defined_wasm: Option<WasmRef>,
            adapter: Option<crate::adapter::Handle>,
            note: String,
        }
        let mut rows = Vec::new();
        for (i, a) in self.inventory.adapters.iter().enumerate() {
            let d = a.describe();
            if d.probe.is_empty() {
                continue;
            }
            let wasm = self.inventory.wasm.get(i).cloned().flatten();
            if wasm.is_some() && (!program_name_ok(&d.program) || !probe_ok(&d.probe)) {
                crate::diag::warn(
                    "llms.adapter",
                    format!(
                        "adapter '{}': its program probe is not a plain executable run with exactly --version or --help, so cpt llms does not run it",
                        d.name
                    ),
                );
                continue;
            }
            let (name, usable, allow_name, note) = if let Some(w) = &wasm {
                let names = self.inventory.connection_names.get(i).map(Vec::as_slice).unwrap_or_default();
                let own: Vec<&String> = names.iter().filter(|n| !self.suggested(w, n)).collect();
                match own[..] {
                    [one] => (one.clone(), true, Some(one.clone()), String::new()),
                    _ => (d.name.clone(), false, None, format!("; used by the connections {}: allow the one you mean by its name", names.join(", "))),
                }
            } else {
                (d.name.clone(), true, Some(d.name.clone()), String::new())
            };
            rows.push(Row { name, program: d.program, probe: d.probe, usable, allow_name, defined_wasm: wasm, adapter: Some(a.clone()), note });
        }
        for declared in &self.signs {
            let Sign::Program { name, program, probe } = &declared.sign else { continue };
            rows.push(Row {
                name: name.clone(),
                program: program.clone(),
                probe: probe.clone(),
                usable: false,
                allow_name: None,
                defined_wasm: None,
                adapter: None,
                note: String::new(),
            });
        }

        let mut out: Vec<Found> = Vec::new();
        let mut seen: Vec<PathBuf> = Vec::new();
        // Adapters may share a program: each is asked its version once.
        let mut versions: std::collections::HashMap<(PathBuf, Vec<String>), Option<String>> = Default::default();
        for row in rows {
            if out.iter().any(|f| f.name == row.name) {
                continue;
            }
            let args: Vec<&str> = row.probe.iter().map(String::as_str).collect();
            let mut candidates: Vec<PathBuf> = crate::platform::Facts::host().find_on(&row.program, path_var).into_iter().collect();
            // Where the agent installs itself, as its adapter says (a daemon's PATH is short).
            if let Some(a) = &row.adapter {
                candidates.extend(crate::adapter::installed_at(&**a, Some(home)));
            }
            let Some((bin, ver)) = candidates.into_iter().find_map(|b| {
                let asked = versions.entry((b.clone(), row.probe.clone())).or_insert_with(|| version(&b, &args, Duration::from_secs(5)));
                asked.clone().map(|v| (b, v))
            }) else {
                continue;
            };
            let real = bin.canonicalize().unwrap_or_else(|_| bin.clone());
            // The same program under another name is not told twice; a loaded adapter is, as
            // its connection is another thing to allow.
            if row.defined_wasm.is_none() && seen.contains(&real) {
                continue;
            }
            seen.push(real);
            out.push(Found {
                advertised_generation: Vec::new(),
                name: row.name,
                kind: Kind::AgentCli,
                detail: format!("{} ({}){}", if ver.is_empty() { "available" } else { &ver }, bin.display(), row.note),
                usable_by_cpt_run: row.usable,
                connection: None,
                allow_name: row.allow_name,
                defined_wasm: row.defined_wasm,
            });
        }
        out
    }

    /// Keys and cloud settings in the environment (`env`, by name only) and cloud profiles in
    /// the person's home, as the adapters declare them.
    pub fn cloud(&self, env: &dyn Fn(&str) -> Option<String>, home: &Path) -> Vec<Found> {
        let set = |k: &str| env(k).is_some_and(|v| !v.trim().is_empty());
        let mut out = Vec::new();
        for declared in &self.signs {
            match &declared.sign {
                Sign::Env { name, any, detail, connection } if any.iter().any(|k| set(k)) => {
                    let fill = |t: &str| {
                        detect::fill(t, &|k| match &declared.wasm {
                            Some(w) => adapter_value(w, k),
                            None => env(k).filter(|v| detect::pasteable(v)),
                        })
                    };
                    out.push(found(name.clone(), Kind::Cloud, fill(detail), connection.as_deref().and_then(|c| offered(c, &fill))));
                }
                Sign::Profiles { name, file, prefix, detail, connection } => {
                    let text = match read_profiles(&home.join(file)) {
                        None => continue,
                        Some(Ok(text)) => text,
                        Some(Err(why)) => {
                            out.push(found(name.clone(), Kind::Cloud, format!("~/{file}: {why}"), None));
                            continue;
                        }
                    };
                    for p in detect::profiles(&text, prefix).into_iter().filter(|p| detect::pasteable(p)) {
                        let n = format!("{name}-{}", detect::slug(&p));
                        let fill = |t: &str| {
                            detect::fill(t, &|k| {
                                adapter_value_opt(declared.wasm.as_ref(), k).or_else(|| match k {
                                    "name" => Some(n.clone()),
                                    "profile" => Some(p.clone()),
                                    "slug" => Some(detect::slug(&p)),
                                    _ => None,
                                })
                            })
                        };
                        out.push(found(n.clone(), Kind::Cloud, fill(detail), offered(connection, &fill)));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// LLM servers on this machine, as the adapters declare them: one connection per model, at
    /// most [`detect::MODELS_MAX`] per server. `get(port, path)` is the server's answer (see
    /// [`local_get`]); a list that was refused, or had more models than are shown, is said so.
    pub fn local_servers(&self, get: &ModelListGet<'_>) -> Vec<Found> {
        let mut out = Vec::new();
        for declared in &self.signs {
            let Sign::Server { name: server, port, path, detail, connection } = &declared.sign else { continue };
            let Some(answer) = get(*port, path) else { continue };
            let body = match answer.and_then(|b| if b.len() > detect::MODEL_LIST_MAX_BYTES { Err(list_too_long()) } else { Ok(b) }) {
                Ok(body) => body,
                Err(why) => {
                    out.push(found(server.clone(), Kind::LocalServer, format!("answers on localhost:{port}, but {why}"), None));
                    continue;
                }
            };
            let list = detect::model_list(&body);
            // A name that is not plain is left out: the server is not trusted to write TOML.
            let models: Vec<_> = list.models.into_iter().filter(|(m, _)| detect::pasteable(m)).collect();
            if models.is_empty() && list.left_out == 0 {
                out.push(found(server.clone(), Kind::LocalServer, format!("answers on localhost:{port}, no models listed"), None));
            }
            if list.left_out > 0 {
                out.push(found(
                    server.clone(),
                    Kind::LocalServer,
                    format!("answers on localhost:{port}; it lists {} more models than the {} read, which are not shown", list.left_out, detect::MODELS_MAX),
                    None,
                ));
            }
            for (m, advertised_generation) in models {
                let name = format!("{server}-{}", detect::slug(&m));
                let fill = |t: &str| {
                    detect::fill(t, &|k| {
                        adapter_value_opt(declared.wasm.as_ref(), k).or_else(|| match k {
                            "name" => Some(name.clone()),
                            "server" => Some(server.clone()),
                            "port" => Some(port.to_string()),
                            "model" => Some(m.clone()),
                            "slug" => Some(detect::slug(&m)),
                            _ => None,
                        })
                    })
                };
                let mut server_model = found(name.clone(), Kind::LocalServer, fill(detail), offered(connection, &fill));
                server_model.advertised_generation = advertised_generation;
                out.push(server_model);
            }
        }
        out
    }

    /// Everything this machine offers.
    pub fn detect(&self, home: &Path) -> Vec<Found> {
        let path_var = std::env::var_os("PATH");
        let mut all = self.agents(home, path_var.as_deref());
        all.extend(self.cloud(&|k| std::env::var(k).ok(), home));
        all.extend(self.local_servers(&local_get));
        all
    }
}

/// A value `${adapter}` or `${adapter_sha256}` in a loaded adapter's sign is filled with.
/// Escape it for the TOML string the template puts it in.
fn adapter_value(w: &WasmRef, key: &str) -> Option<String> {
    match key {
        "adapter" if !w.path.chars().any(crate::name::control) => Some(w.path.replace('\\', "\\\\").replace('"', "\\\"")),
        "adapter_sha256" => Some(w.sha256.clone()),
        _ => None,
    }
}

fn adapter_value_opt(w: Option<&WasmRef>, key: &str) -> Option<String> {
    w.and_then(|w| adapter_value(w, key))
}

/// A filled connection is offered only when it parses as exactly one connection. A template
/// whose placeholders stayed empty, or whose generated name collides with a built-in or
/// reserved name, is still evidence but nothing to paste.
fn offered(template: &str, fill: &dyn Fn(&str) -> String) -> Option<String> {
    let text = fill(template);
    crate::connect::Connections::parse(&text).ok().filter(|c| c.defs.len() == 1).map(|_| text)
}

/// A found sign that `cpt run` can use through `connection` (or, without one, listed for
/// information).
fn found(name: String, kind: Kind, detail: String, connection: Option<String>) -> Found {
    let usable = connection.is_some();
    Found {
        advertised_generation: Vec::new(),
        allow_name: usable.then(|| name.clone()),
        name,
        kind,
        detail,
        usable_by_cpt_run: usable,
        connection,
        defined_wasm: None,
    }
}

/// A profiles file's text: `None` if it cannot be read (or is not text), an error if it is
/// longer than [`detect::PROFILE_FILE_MAX_BYTES`].
fn read_profiles(path: &Path) -> Option<Result<String, String>> {
    let f = std::fs::File::open(path).ok()?;
    let bytes = match cpt_client::files::read_at_most(f, detect::PROFILE_FILE_MAX_BYTES as u64) {
        Ok(b) => b,
        Err(e) if cpt_client::files::too_large(&e).is_some() => {
            return Some(Err(format!("the file is over {} MiB, so its profiles were not read", detect::PROFILE_FILE_MAX_BYTES >> 20)));
        }
        Err(_) => return None,
    };
    String::from_utf8(bytes).ok().map(Ok)
}

/// Why a model list longer than [`detect::MODEL_LIST_MAX_BYTES`] is not read.
fn list_too_long() -> String {
    format!("its model list is over {} MiB, so it was not read", detect::MODEL_LIST_MAX_BYTES >> 20)
}

/// The most of a response's status line and headers read before its body.
const HEAD_MAX_BYTES: usize = 64 << 10;

/// `GET path` on localhost:`port`: `None` if nothing answers there or the answer is not 200;
/// the body if it all came within [`detect::MODEL_LIST_DEADLINE`] and is at most
/// [`detect::MODEL_LIST_MAX_BYTES`]; otherwise why it was not read.
fn local_get(port: u16, path: &str) -> Option<Result<String, String>> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    let deadline = Instant::now() + detect::MODEL_LIST_DEADLINE;
    s.set_write_timeout(Some(detect::MODEL_LIST_DEADLINE)).ok()?;
    // One write: a request in pieces can leave a server that reads once with bytes unread,
    // and its close then resets the connection before the answer is read.
    s.write_all(format!("GET {path} HTTP/1.0\r\nHost: localhost\r\n\r\n").as_bytes()).ok()?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 64 << 10];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Some(Err(format!("it did not send its model list within {} s", detect::MODEL_LIST_DEADLINE.as_secs())));
        }
        s.set_read_timeout(Some(left)).ok()?;
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > HEAD_MAX_BYTES + detect::MODEL_LIST_MAX_BYTES {
                    return Some(Err(list_too_long()));
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => {}
            Err(_) => return None,
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let (head, body) = text.split_once("\r\n\r\n")?;
    head.lines().next()?.contains(" 200").then(|| Ok(body.to_owned()))
}

/// A server's answer to `GET path` on localhost:`port`: `None` if it gave no model list,
/// `Err` with why its list was not read.
pub type ModelListGet<'a> = dyn Fn(u16, &str) -> Option<Result<String, String>> + 'a;

/// The active inventory's agent programs. This compatibility wrapper looks at built-in
/// adapters only; callers that have cpt's config use [`Detection`] so pinned WebAssembly
/// adapters take part too.
pub fn agents(home: &Path, path_var: Option<&std::ffi::OsStr>) -> Vec<Found> {
    let inventory = crate::adapter::inventory(None);
    Detection::new(&inventory).agents(home, path_var)
}

/// [`Detection::cloud`] for the built-in adapters.
pub fn cloud(env: &dyn Fn(&str) -> Option<String>, home: &Path) -> Vec<Found> {
    let inventory = crate::adapter::inventory(None);
    Detection::new(&inventory).cloud(env, home)
}

/// [`Detection::local_servers`] for the built-in adapters.
pub fn local_servers(get: &ModelListGet<'_>) -> Vec<Found> {
    let inventory = crate::adapter::inventory(None);
    Detection::new(&inventory).local_servers(get)
}

/// Everything this machine offers through the adapters of `config` (`None`: built-ins only).
pub fn detect_with_config(home: &Path, config: Option<&Path>) -> Vec<Found> {
    let inventory = crate::adapter::inventory(config);
    Detection::new(&inventory).detect(home)
}

/// Everything this machine offers through the built-in adapters.
pub fn detect(home: &Path) -> Vec<Found> {
    detect_with_config(home, None)
}

/// Local-only discovery need not execute any program or inspect a cloud profile.
pub fn discover_for(home: &Path, label: &crate::label::Label, connections: &crate::connect::Connections, config: Option<&Path>) -> AdoptionPlan {
    let inventory = crate::adapter::inventory(config);
    discover_in(home, label, connections, &inventory)
}

/// [`discover_for`] with an inventory the caller already loaded.
pub fn discover_in(home: &Path, label: &crate::label::Label, connections: &crate::connect::Connections, inventory: &Inventory) -> AdoptionPlan {
    let detection = Detection::new(inventory);
    let found = if label.llms.adoption == crate::label::Adoption::LocalOnly { detection.local_servers(&local_get) } else { detection.detect(home) };
    adoption(label, connections, &found)
}

/// An inventory is evidence, never a grant. Only adopt a defined connection
/// matching the adapter's entire suggestion, never an unrelated namesake.
#[derive(Debug, serde::Serialize)]
pub struct AdoptionPlan {
    pub add: Vec<String>,
    pub skipped: Vec<(String, &'static str)>,
}

/// Whether every address `connection` writes in its settings and environment is this machine,
/// and it writes one. That a server answers here says nothing of where a connection sends.
fn stays_here(connection: &crate::connect::Kind) -> bool {
    fn urls(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) if s.contains("://") => out.push(s.clone()),
            serde_json::Value::Array(a) => a.iter().for_each(|v| urls(v, out)),
            serde_json::Value::Object(o) => o.values().for_each(|v| urls(v, out)),
            _ => (),
        }
    }
    let crate::connect::Kind::Llm { env, settings, .. } = connection else { return false };
    let mut found: Vec<String> = env.values().filter(|v| v.contains("://")).cloned().collect();
    settings.values().for_each(|v| urls(v, &mut found));
    !found.is_empty() && found.iter().all(|u| cpt_adapter::endpoint::on_this_machine(u))
}

pub fn adoption(label: &crate::label::Label, connections: &crate::connect::Connections, found: &[Found]) -> AdoptionPlan {
    use crate::connect::{Connections, Kind as Connection};
    use crate::label::Adoption;
    let mut plan = AdoptionPlan { add: Vec::new(), skipped: Vec::new() };
    let mut counts = std::collections::BTreeMap::new();
    for name in found.iter().filter_map(|f| f.allow_name.as_deref()) {
        *counts.entry(name).or_insert(0usize) += 1;
    }
    let builtins = crate::connect::built_in_llms();
    let allowed: std::collections::BTreeSet<_> = label.allow.iter().collect();
    let names = label.llms.names.as_ref().map(|ns| ns.iter().collect::<std::collections::BTreeSet<_>>());
    for f in found {
        let Some(n) = &f.allow_name else {
            plan.skipped.push((f.name.clone(), "information_only"));
            continue;
        };
        let reason = if allowed.contains(n) {
            "already_allowed"
        } else if label.llms.adoption == Adoption::Manual {
            "manual"
        } else if label.llms.adoption == Adoption::LocalOnly
            && (f.kind != Kind::LocalServer || connections.defs.get(n).is_some_and(|actual| !stays_here(actual)))
        {
            "not_local"
        } else if names.as_ref().is_some_and(|ns| !ns.contains(n)) {
            "outside_names"
        } else if counts[n.as_str()] != 1 {
            "ambiguous"
        } else if !label.personal && connections.personal.contains(n) {
            "personal"
        } else if f.kind == Kind::AgentCli && f.connection.is_none() && builtins.contains(&n.as_str()) {
            plan.add.push(n.clone());
            continue;
        } else if f.kind == Kind::AgentCli
            && f.connection.is_none()
            && f.defined_wasm
                .as_ref()
                .is_some_and(|wanted| matches!(connections.defs.get(n), Some(Connection::Llm { wasm: Some(actual), .. }) if actual == wanted))
        {
            // A loaded adapter is evidence of its own pinned connection. Compare the pin
            // again here: an inventory and connections.toml read at different times must not
            // adopt a same-named but different definition.
            plan.add.push(n.clone());
            continue;
        } else if let Some(actual @ Connection::Llm { .. }) = connections.defs.get(n) {
            if f.connection.as_deref().is_some_and(|t| Connections::parse(t).is_ok_and(|c| c.defs.len() == 1 && c.defs.get(n) == Some(actual))) {
                plan.add.push(n.clone());
                continue;
            }
            "definition_mismatch"
        } else {
            "needs_llm_definition"
        };
        plan.skipped.push((n.clone(), reason));
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn a_profiles_file_over_its_limit_is_named_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.toml");
        std::fs::write(&path, "#".repeat(detect::PROFILE_FILE_MAX_BYTES + 1)).unwrap();
        assert_eq!(read_profiles(&path), Some(Err("the file is over 1 MiB, so its profiles were not read".into())));
        std::fs::write(&path, "#".repeat(detect::PROFILE_FILE_MAX_BYTES)).unwrap();
        assert_eq!(read_profiles(&path), Some(Ok("#".repeat(detect::PROFILE_FILE_MAX_BYTES))));
        assert_eq!(read_profiles(&dir.path().join("none")), None);
    }

    /// A server on this machine that answers one request with `answer` (written by `send`).
    fn serve(send: impl FnOnce(TcpStream) + Send + 'static) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                // Read the whole request, so closing leaves nothing unread (which would reset
                // the connection and lose what was sent).
                let mut req = Vec::new();
                let mut b = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req.extend_from_slice(&b[..n]),
                    }
                }
                send(s);
            }
        });
        port
    }

    #[test]
    fn a_model_list_that_does_not_end_in_time_or_is_too_long_is_refused_with_why() {
        let port = serve(|mut s| {
            let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\n{\"models\":[{\"name\":\"m\"}]}");
        });
        assert_eq!(local_get(port, "/api/tags"), Some(Ok("{\"models\":[{\"name\":\"m\"}]}".to_owned())));
        // A body that never ends: the deadline is for the whole list, however it trickles.
        let port = serve(|mut s| {
            let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\n{");
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(100));
                if s.write_all(b" ").is_err() {
                    return;
                }
            }
        });
        let started = Instant::now();
        let why = local_get(port, "/api/tags").unwrap().unwrap_err();
        assert!(why.contains("within 5 s"), "{why}");
        assert!(started.elapsed() < detect::MODEL_LIST_DEADLINE + Duration::from_secs(2));
        // A body over the limit is refused, not cut.
        let port = serve(|mut s| {
            let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\n");
            let _ = s.write_all(&vec![b' '; detect::MODEL_LIST_MAX_BYTES + HEAD_MAX_BYTES + 1]);
        });
        assert_eq!(local_get(port, "/api/tags"), Some(Err(list_too_long())));
        // Not 200: nothing to say.
        let port = serve(|mut s| {
            let _ = s.write_all(b"HTTP/1.0 404 Not Found\r\n\r\n");
        });
        assert_eq!(local_get(port, "/api/tags"), None);
    }

    #[test]
    fn a_profiles_file_over_its_limit_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config");
        std::fs::write(&p, vec![b'#'; detect::PROFILE_FILE_MAX_BYTES]).unwrap();
        assert!(matches!(read_profiles(&p), Some(Ok(t)) if t.len() == detect::PROFILE_FILE_MAX_BYTES), "at the limit: read");
        std::fs::write(&p, vec![b'#'; detect::PROFILE_FILE_MAX_BYTES + 1]).unwrap();
        assert_eq!(read_profiles(&p), Some(Err("the file is over 1 MiB, so its profiles were not read".to_owned())));
        assert_eq!(read_profiles(&dir.path().join("none")), None);
    }
}
