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
//! looks. The agents `cpt run` starts are offered under their built-in names (the
//! compartment's own sign-in); other agent CLIs are listed for information.

use cpt_adapter::detect::{self, Sign};
use serde::Serialize;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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
}

/// The program's first version line, for an adapter to accept or refuse before a launch.
pub fn program_line(bin: &Path, args: &[&str]) -> Option<String> {
    version(bin, args, Duration::from_secs(5))
}

/// Run `bin args` with a deadline; its first output line on success.
fn version(bin: &Path, args: &[&str], limit: Duration) -> Option<String> {
    let mut child = Command::new(bin).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                return status.success().then(|| out.lines().next().unwrap_or("").trim().to_owned());
            }
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn on_path(program: &str, path_var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path_var?).map(|d| d.join(program)).find(|p| p.is_file())
}

pub fn agents(home: &Path, path_var: Option<&std::ffi::OsStr>) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    let builtin = crate::adapter::all().into_iter().map(|a| a.describe()).filter(|d| !d.probe.is_empty()).map(|d| (d.name, d.program, d.probe));
    // Agent programs no adapter runs, as the adapters' catalog names them: for information.
    let others = signs().into_iter().filter_map(|s| match s {
        Sign::Program { name, program, probe } => Some((name, program, probe)),
        _ => None,
    });
    for (name, program, args) in builtin.chain(others) {
        let (name, program) = (name.as_str(), program.as_str());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        if out.iter().any(|f| f.name == name) {
            continue;
        }
        let mut candidates: Vec<PathBuf> = on_path(program, path_var).into_iter().collect();
        // Where the agent installs itself, as its adapter says (a daemon's PATH is short).
        if let Some(a) = crate::adapter::by_name(name) {
            candidates.extend(crate::adapter::install_paths(a, Some(home)).into_iter().filter(|p| p.is_file()));
        }
        let Some((bin, ver)) = candidates.iter().find_map(|b| version(b, &args, Duration::from_secs(5)).map(|v| (b.clone(), v))) else {
            continue;
        };
        let real = bin.canonicalize().unwrap_or_else(|_| bin.clone());
        if seen.contains(&real) {
            continue;
        }
        seen.push(real);
        // The agents `cpt run` can start, under their built-in names.
        let builtin = crate::adapter::by_name(name).is_some();
        out.push(Found {
            advertised_generation: Vec::new(),
            name: name.to_owned(),
            kind: Kind::AgentCli,
            detail: format!("{} ({})", if ver.is_empty() { "available" } else { &ver }, bin.display()),
            usable_by_cpt_run: builtin,
            connection: None,
            allow_name: builtin.then(|| name.to_owned()),
        });
    }
    out
}

/// Every sign the built-in adapters declare, in their order, then the agent programs no
/// adapter runs.
fn signs() -> Vec<Sign> {
    let mut out: Vec<Sign> = crate::adapter::all().iter().flat_map(|a| a.detect()).collect();
    out.extend(cpt_adapter::detect::others());
    out
}

/// The names of the sections `[<prefix><name>]` of an INI-style file, and `[default]`.
pub fn profiles(text: &str, prefix: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let inner = l.strip_prefix('[')?.strip_suffix(']')?.trim();
            match inner.strip_prefix(prefix) {
                Some(p) if !prefix.is_empty() => Some(p.trim().to_owned()),
                _ if inner == "default" => Some("default".to_owned()),
                _ => None,
            }
        })
        .collect()
}

/// Whether `v` may be filled into a connection's TOML for the person to paste: a model or
/// profile name from a local server or a file, which could otherwise close the string and
/// add keys of its own.
fn pasteable(v: &str) -> bool {
    // A space is a plain character inside a TOML string (AWS profiles have them); a quote,
    // a backslash or a control character (a new line) is what could end it.
    !v.is_empty() && v.len() <= 256 && v.chars().all(|c| c.is_ascii_alphanumeric() || "._:/@+- ".contains(c))
}

/// A found sign that `cpt run` can use through `connection` (or, without one, listed for
/// information).
fn found(name: String, kind: Kind, detail: String, connection: Option<String>) -> Found {
    let usable = connection.is_some();
    Found { advertised_generation: Vec::new(), allow_name: usable.then(|| name.clone()), name, kind, detail, usable_by_cpt_run: usable, connection }
}

/// Keys and cloud settings in the environment (`env`, by name only) and cloud profiles in
/// the person's home, as the adapters declare them.
pub fn cloud(env: &dyn Fn(&str) -> Option<String>, home: &Path) -> Vec<Found> {
    let set = |k: &str| env(k).is_some_and(|v| !v.trim().is_empty());
    let mut out = Vec::new();
    for s in signs() {
        match s {
            Sign::Env { name, any, detail, connection } if any.iter().any(|k| set(k)) => {
                let fill = |t: &str| detect::fill(t, &|k| env(k).filter(|v| pasteable(v)));
                out.push(found(name, Kind::Cloud, fill(&detail), connection.map(|c| fill(&c))));
            }
            Sign::Profiles { name, file, prefix, detail, connection } => {
                let Ok(text) = std::fs::read_to_string(home.join(&file)) else { continue };
                for p in profiles(&text, &prefix).into_iter().filter(|p| pasteable(p)) {
                    let n = format!("{name}-{}", detect::slug(&p));
                    let fill = |t: &str| {
                        detect::fill(t, &|k| match k {
                            "name" => Some(n.clone()),
                            "profile" => Some(p.clone()),
                            "slug" => Some(detect::slug(&p)),
                            _ => None,
                        })
                    };
                    out.push(found(n.clone(), Kind::Cloud, fill(&detail), Some(fill(&connection))));
                }
            }
            _ => {}
        }
    }
    out
}

/// `GET path` on localhost:`port`; the body, if the server answers 200 quickly.
fn local_get(port: u16, path: &str) -> Option<String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    write!(s, "GET {path} HTTP/1.0\r\nHost: localhost\r\n\r\n").ok()?;
    let mut buf = Vec::new();
    s.take(4 << 20).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let (head, body) = text.split_once("\r\n\r\n")?;
    head.lines().next()?.contains(" 200").then(|| body.to_owned())
}

/// Model names from a model list: `{"models": [{"name"}]}` or OpenAI-style `{"data": [{"id"}]}`.
pub fn model_names(body: &str) -> Vec<String> {
    model_outputs(body).into_iter().map(|(name, _)| name).collect()
}

fn model_outputs(body: &str) -> Vec<(String, Vec<String>)> {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let list = v["models"].as_array().or_else(|| v["data"].as_array());
    list.into_iter()
        .flatten()
        .filter_map(|m| {
            let name = m["name"].as_str().or_else(|| m["id"].as_str())?;
            let advertised = m["output_modalities"].as_array().or_else(|| m["architecture"]["output_modalities"].as_array());
            let outputs = ["image", "video"]
                .into_iter()
                .filter(|kind| advertised.is_some_and(|items| items.iter().any(|item| item.as_str().or_else(|| item["type"].as_str()) == Some(*kind))))
                .map(str::to_owned)
                .collect();
            Some((name.to_owned(), outputs))
        })
        .collect()
}

/// LLM servers on this machine, as the adapters declare them: one connection per model.
pub fn local_servers(get: &dyn Fn(u16, &str) -> Option<String>) -> Vec<Found> {
    let mut out = Vec::new();
    for s in signs() {
        let Sign::Server { name: server, port, path, detail, connection } = s else { continue };
        let Some(body) = get(port, &path) else { continue };
        // A name that is not plain is left out: the server is not trusted to write TOML.
        let models: Vec<_> = model_outputs(&body).into_iter().filter(|(m, _)| pasteable(m)).collect();
        if models.is_empty() {
            out.push(found(server.clone(), Kind::LocalServer, format!("answers on localhost:{port}, no models listed"), None));
        }
        for (m, advertised_generation) in models {
            let name = format!("{server}-{}", detect::slug(&m));
            let fill = |t: &str| {
                detect::fill(t, &|k| match k {
                    "name" => Some(name.clone()),
                    "server" => Some(server.clone()),
                    "port" => Some(port.to_string()),
                    "model" => Some(m.clone()),
                    "slug" => Some(detect::slug(&m)),
                    _ => None,
                })
            };
            let mut server_model = found(name.clone(), Kind::LocalServer, fill(&detail), Some(fill(&connection)));
            server_model.advertised_generation = advertised_generation;
            out.push(server_model);
        }
    }
    out
}

/// Everything this machine offers.
pub fn detect(home: &Path) -> Vec<Found> {
    let path_var = std::env::var_os("PATH");
    let mut all = agents(home, path_var.as_deref());
    all.extend(cloud(&|k| std::env::var(k).ok(), home));
    all.extend(local_servers(&local_get));
    all
}
