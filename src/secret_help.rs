//! Where the person gets a secret: `[secret_help.<name>]` of connections.toml, a page of the
//! service's (`url`) and what to do there (`note`). It is the operator's to write, for cpt
//! knows no service. It sends a person to a page where credentials are made, so it takes
//! https only, shows the host, and is shown only once the change that wrote it is accepted
//! (the caller's to ask).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const KEY: &str = "secret_help";
const URL_MAX: usize = 2048;
const NOTE_MAX: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SecretHelp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Whether the top-level entry `name` of connections.toml is the help. A connection may have
/// the name: its `kind` is a string, where a secret named `kind` would have a table.
pub fn is_help(name: &str, v: &toml::Value) -> bool {
    name == KEY && v.is_table() && !v.get("kind").is_some_and(toml::Value::is_str)
}

/// The help in `table` (connections.toml), taken out of it.
pub fn take(table: &mut toml::Table) -> Result<BTreeMap<String, SecretHelp>, String> {
    if !table.get(KEY).is_some_and(|v| is_help(KEY, v)) {
        return Ok(BTreeMap::new());
    }
    let toml::Value::Table(all) = table.remove(KEY).unwrap_or(toml::Value::Boolean(false)) else { return Ok(BTreeMap::new()) };
    all.into_iter()
        .map(|(name, v)| {
            crate::secrets::valid_name(&name).map_err(|e| format!("{KEY}.{name:?}: {e}"))?;
            let help: SecretHelp = v.try_into().map_err(|e: toml::de::Error| format!("{KEY}.{name}: {} (it takes url and note)", e.message()))?;
            if help.url.is_none() && help.note.is_none() {
                return Err(format!("{KEY}.{name}: give a url, a note or both"));
            }
            if help.url.as_deref().is_some_and(|u| host(u).is_none()) {
                return Err(format!("{KEY}.{name}: url is an https:// address in ASCII, without a user name, at most {URL_MAX} characters"));
            }
            if help.note.as_deref().is_some_and(|n| !crate::name::line_ok(n, NOTE_MAX)) {
                return Err(format!("{KEY}.{name}: note is one line of at most {NOTE_MAX} characters"));
            }
            Ok((name, help))
        })
        .collect()
}

/// The host a page is on, or `None` for an address help does not take. One a browser could
/// read as another host's (a user name, a backslash, letters that look alike) is not taken.
fn host(url: &str) -> Option<String> {
    let plain = url.len() <= URL_MAX && url.starts_with("https://") && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\');
    let authority = url.strip_prefix("https://")?.split(['/', '?', '#']).next()?;
    let (name, port) = authority.split_once(':').map_or((authority, None), |(n, p)| (n, Some(p)));
    let named = !name.is_empty() && !name.starts_with(['.', '-']) && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    (plain && named && port.is_none_or(|p| p.parse::<u16>().is_ok_and(|p| p != 0))).then(|| authority.to_ascii_lowercase())
}

impl SecretHelp {
    /// The page's host, as the person is shown it.
    pub fn host(&self) -> Option<String> {
        self.url.as_deref().and_then(host)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<BTreeMap<String, SecretHelp>, String> {
        take(&mut toml::from_str(text).unwrap())
    }

    #[test]
    fn help_is_a_page_and_a_note_and_nothing_else() {
        let h = read("[secret_help.tok]\nurl = \"https://Example.org:8443/keys?a=1\"\nnote = \"read only\"\n[secret_help.other]\nnote = \"ask IT\"\n").unwrap();
        assert_eq!((h["tok"].host().as_deref(), h["other"].host()), (Some("example.org:8443"), None));
        for bad in ["", "url = 3", "note = \"\"", "note = \"a\\nb\"", "value = \"x\"", "url = \"https://example.org\"\ntoken = \"x\""] {
            assert!(read(&format!("[secret_help.tok]\n{bad}\n")).is_err(), "{bad}");
        }
        assert!(read("[secret_help.\"a b\"]\nnote = \"x\"\n").is_err());
        assert!(read(&format!("[secret_help.tok]\nnote = \"{}\"\n", "n".repeat(NOTE_MAX + 1))).is_err());
    }

    #[test]
    fn only_an_address_that_goes_where_it_reads_is_taken() {
        for bad in [
            "http://example.org",
            "javascript:alert(1)",
            "https://",
            "https:///x",
            "https://good.example@evil.example/",
            "https://evil.example\\@good.example/",
            "https://ex ample.org",
            "https://例え.jp",
            "https://example.org:0/",
            "https://example.org:99999/",
            "https://[::1]/",
            "HTTPS://example.org",
        ] {
            assert_eq!(host(bad), None, "{bad}");
        }
        assert_eq!(host(&format!("https://example.org/{}", "a".repeat(URL_MAX))), None);
        assert_eq!(host("https://linear.app/settings/api").as_deref(), Some("linear.app"));
    }

    #[test]
    fn a_connection_of_that_name_stays_one_and_a_secret_named_kind_has_help() {
        let mut t: toml::Table = toml::from_str("[secret_help]\nkind = \"external\"\n").unwrap();
        assert!(take(&mut t).unwrap().is_empty() && t.contains_key(KEY));
        assert!(read("[secret_help.kind]\nnote = \"x\"\n").unwrap().contains_key("kind"));
    }
}
