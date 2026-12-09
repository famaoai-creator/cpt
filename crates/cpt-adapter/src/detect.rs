//! Signs that this machine can reach an LLM, as the adapters declare them ([`crate::Adapter::detect`]).
//!
//! cpt looks for each sign (`cpt llms`) and, when it finds one, shows what it found and the
//! `connections.toml` entry that would let a compartment use it. No sign reveals a secret:
//! variables are looked at by name only, files only for the names of their sections, and
//! servers only for their model lists on localhost.
//!
//! Text in a sign may hold placeholders, `${key}` or `${key:-default}`, that cpt fills in:
//! a variable's value for [`Sign::Env`], `profile` and `slug` for [`Sign::Profiles`],
//! `port`, `model` and `slug` for [`Sign::Server`]. A sign with a `connection` can be used
//! by `cpt run` as it is; one without is listed for information.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "sign", rename_all = "snake_case")]
pub enum Sign {
    /// An agent program on PATH that answers `probe` (one no built-in adapter runs).
    Program { name: String, program: String, probe: Vec<String> },
    /// Any of the variables `any` set in the environment (a key, a cloud's settings).
    Env { name: String, any: Vec<String>, detail: String, connection: Option<String> },
    /// Profiles in the file `file` of the person's home: the sections `[<prefix><profile>]`,
    /// and `[default]`. Each is found as `<name>-<slug of the profile>`.
    Profiles { name: String, file: String, prefix: String, detail: String, connection: String },
    /// An LLM server on this machine, answering its model list (Ollama's `/api/tags`, or an
    /// OpenAI-style `/v1/models`) at `path` on localhost:`port`. Each model is found as
    /// `<name>-<slug of the model>`.
    Server { name: String, port: u16, path: String, detail: String, connection: String },
}

/// Fill `${key}` and `${key:-default}` in `text` with `value(key)` (the default, or
/// nothing, when it has none).
pub fn fill(text: &str, value: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('}') else {
            out.push_str(&rest[i..]);
            return out;
        };
        let inner = &rest[i + 2..i + j];
        let (key, default) = match inner.split_once(":-") {
            Some((k, d)) => (k, d),
            None => (inner, ""),
        };
        out.push_str(&value(key).filter(|v| !v.trim().is_empty()).unwrap_or_else(|| default.to_owned()));
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out
}

/// A name of letters, digits and '-' only, lower case.
pub fn slug(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

/// Agent programs no built-in adapter runs, listed for information.
pub fn others() -> Vec<Sign> {
    [("gemini", "gemini"), ("opencode", "opencode")]
        .into_iter()
        .map(|(n, p)| Sign::Program { name: n.into(), program: p.into(), probe: vec!["--version".into()] })
        .collect()
}
