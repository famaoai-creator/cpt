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
//!
//! A WebAssembly adapter's signs are bounded before cpt acts on them (at most 32 signs; an
//! unprivileged localhost port; a relative profiles file in the person's home; bounded text;
//! a program probe of exactly `--version` or `--help`). Their environment placeholders are
//! never filled with the variable's value: use a key command in the connection instead of
//! asking cpt to print a secret. `${adapter}` and `${adapter_sha256}` are filled with the
//! pinned module of the connection the adapter was loaded through, so a suggested connection
//! uses the same adapter. An invalid sign closes the adapter's whole detection list.

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The longest model list read from a server on this machine (its body, bytes). A longer
/// one is refused, not cut: a cut list would be read as a shorter one.
pub const MODEL_LIST_MAX_BYTES: usize = 4 << 20;

/// How long a server on this machine has to send its whole model list, from the request
/// to the last byte.
pub const MODEL_LIST_DEADLINE: Duration = Duration::from_secs(5);

/// The most models taken from one list; the rest are counted and said to be left out.
pub const MODELS_MAX: usize = 256;

/// The longest profiles file read (bytes). A longer one is refused, not cut.
pub const PROFILE_FILE_MAX_BYTES: usize = 1 << 20;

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

impl Sign {
    /// What the sign is found as, or the start of it.
    pub fn name(&self) -> &str {
        match self {
            Sign::Program { name, .. } | Sign::Env { name, .. } | Sign::Profiles { name, .. } | Sign::Server { name, .. } => name,
        }
    }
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
pub fn pasteable(v: &str) -> bool {
    // A space is a plain character inside a TOML string (AWS profiles have them); a quote,
    // a backslash or a control character (a new line) is what could end it.
    !v.is_empty() && v.len() <= 256 && v.chars().all(|c| c.is_ascii_alphanumeric() || "._:/@+- ".contains(c))
}

/// Model names from a model list: `{"models": [{"name"}]}` or OpenAI-style `{"data": [{"id"}]}`.
pub fn model_names(body: &str) -> Vec<String> {
    models(body).into_iter().map(|(name, _)| name).collect()
}

/// The first [`MODELS_MAX`] models of a model list (see [`model_list`]).
pub fn models(body: &str) -> Vec<(String, Vec<String>)> {
    model_list(body).models
}

/// A model list as read: at most [`MODELS_MAX`] models, and how many more it had.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModelList {
    pub models: Vec<(String, Vec<String>)>,
    /// Entries after the first [`MODELS_MAX`], not read.
    pub left_out: usize,
}

/// The models of a model list, each with what it says it makes besides text (`image`,
/// `video`): `output_modalities`, or `architecture.output_modalities`. Only the first
/// [`MODELS_MAX`] entries are read.
pub fn model_list(body: &str) -> ModelList {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let list = v["models"].as_array().or_else(|| v["data"].as_array()).map(Vec::as_slice).unwrap_or_default();
    let models = list
        .iter()
        .take(MODELS_MAX)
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
        .collect();
    ModelList { models, left_out: list.len().saturating_sub(MODELS_MAX) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_pasteable_only_when_it_cannot_end_a_toml_string() {
        let longest = "a".repeat(256);
        for ok in ["llama3.2:3b", "Company A", "org/model@v1+x", "a-b_c", longest.as_str()] {
            assert!(pasteable(ok), "{ok}");
        }
        let long = "a".repeat(257);
        for bad in ["", "a\"b", "a\\b", "a\nb", "a\rb", "a\tb", "a'b", "a=b", "a]b", "é", long.as_str()] {
            assert!(!pasteable(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_model_list_says_its_names_and_what_they_make() {
        assert_eq!(models(r#"{"models":[{"name":"m1"}]}"#), [("m1".to_owned(), Vec::<String>::new())]);
        let openai = r#"{"data":[{"id":"i","output_modalities":["image","text"]},{"id":"v","architecture":{"output_modalities":[{"type":"video"}]}},{"x":1}]}"#;
        assert_eq!(models(openai), [("i".to_owned(), vec!["image".to_owned()]), ("v".to_owned(), vec!["video".to_owned()])]);
        assert!(models("not json").is_empty() && models(r#"{"models":"no"}"#).is_empty());
        assert_eq!(model_names(r#"{"data":[{"id":"m1"}]}"#), ["m1"]);
        // Only `image` and `video` are said, once each; a name that is not a string is no model.
        let odd = r#"{"models":[{"name":"t","output_modalities":["text","audio"]},{"name":"e","output_modalities":["image","image","junk"]},{"name":7}]}"#;
        assert_eq!(models(odd), [("t".to_owned(), Vec::<String>::new()), ("e".to_owned(), vec!["image".to_owned()])]);
        // A list under `models` is the list, even when `data` is there too.
        assert!(models(r#"{"models":[],"data":[{"id":"d"}]}"#).is_empty());
    }

    #[test]
    fn a_model_list_is_read_up_to_its_cap_and_says_how_many_it_left_out() {
        let list = |n: usize| format!(r#"{{"models":[{}]}}"#, (0..n).map(|i| format!(r#"{{"name":"m{i}"}}"#)).collect::<Vec<_>>().join(","));
        let at = model_list(&list(MODELS_MAX));
        assert_eq!((at.models.len(), at.left_out), (MODELS_MAX, 0));
        let over = model_list(&list(MODELS_MAX + 3));
        assert_eq!((over.models.len(), over.left_out), (MODELS_MAX, 3));
        assert_eq!(over.models.last().map(|m| m.0.as_str()), Some(format!("m{}", MODELS_MAX - 1).as_str()), "the first ones, in order");
        assert_eq!(models(&list(MODELS_MAX + 3)).len(), MODELS_MAX);
        assert_eq!(model_list("not json"), ModelList::default());
        // The limits, as documented.
        assert_eq!((MODEL_LIST_MAX_BYTES, PROFILE_FILE_MAX_BYTES, MODEL_LIST_DEADLINE.as_secs()), (4 << 20, 1 << 20, 5));
    }

    #[test]
    fn profiles_are_the_prefixed_sections_and_default() {
        let text = "[default]\nregion=x\n[profile Company A]\n[sso-session s]\n  [ profile b ]\n";
        assert_eq!(profiles(text, "profile "), ["default", "Company A", "b"]);
        assert_eq!(profiles(text, ""), ["default"]);
        // Neither a bare prefix, a near miss of `default`, nor an unclosed section is a profile.
        assert!(profiles("[profile]\n[profile ]\n[defaults]\n[profile x\nprofile y]\n", "profile ").is_empty());
    }
}
