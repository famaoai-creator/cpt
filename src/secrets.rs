//! Each compartment's secrets (API keys, connector tokens), kept in the OS's credential store,
//! not in files the agents could read. Kyberion's secret-actuator, kept to what cpt needs:
//!
//! * **Where**: the OS's credential store where cpt uses one
//!   ([`cpt_adapter::driver::secrets::os_store`]: macOS, the login keychain; Windows, the
//!   Credential Manager; both called directly: a value is never a program's argument). Linux: a file of cpt's
//!   (`<config>/secrets/<compartment>/.values.json`, 0600, in a 0700 folder), only when
//!   `CPT_FILE_SECRETS=1` says the operator accepts it. Every session's sandbox closes the
//!   keychain files and cpt's config folder ([`crate::platform::credential_stores`]).
//! * **Named per compartment**: service `cpt:<compartment>`, account `<name>`. The names (never the
//!   values) are listed in `<config>/secrets/<compartment>/secrets.json`, since a keychain cannot
//!   be listed reliably; `cpt close` removes every one.
//! * **Who**: a person stores and removes (`cpt secret set|remove`, at a terminal). cpt
//!   reads a value only to hand it to what the compartment's launch needs: the API agent's key
//!   (`key_secret`), a connector's environment (`{secret:<name>}`). Agents never get one.

use crate::CompartmentId;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const NAMES_FILE: &str = "secrets.json";
const VALUES_FILE: &str = ".values.json";

/// Where values are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    /// The macOS keychain or the Windows Credential Manager.
    OsStore,
    /// cpt's own file (Linux, opted in; tests).
    File,
}

impl Backend {
    /// This machine's: the OS store where there is one; on Linux the file, if
    /// `CPT_FILE_SECRETS=1`. `CPT_SECRET_BACKEND=file` chooses the file anywhere (tests).
    pub fn host() -> Result<Self, String> {
        if std::env::var("CPT_SECRET_BACKEND").as_deref() == Ok("file") {
            return Ok(Backend::File);
        }
        let os = crate::platform::Os::host();
        match os_store(os) {
            Some(_) => Ok(Backend::OsStore),
            None if std::env::var("CPT_FILE_SECRETS").as_deref() == Ok("1") => Ok(Backend::File),
            None => Err(format!(
                "cpt keeps secrets in the OS's store, which it does not use on {}: set CPT_FILE_SECRETS=1 to keep them in a file only you can read (<config>/secrets/<compartment>, 0600)",
                os.name()
            )),
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Backend::OsStore => os_store(crate::platform::Os::host()).unwrap_or("the OS's credential store"),
            Backend::File => "cpt's file (0600)",
        }
    }
}

/// The OS's credential store cpt keeps secrets in on `os`, by its name (the secrets
/// driver's table): `None` where it uses none.
fn os_store(os: crate::platform::Os) -> Option<&'static str> {
    cpt_adapter::driver::secrets::os_store(os.name())
}

/// One stored secret, as listed: no value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub backend: Backend,
    pub added: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Names {
    items: Vec<Item>,
}

/// The secrets of this machine's compartments.
/// The longest secret value stored (bytes).
pub const VALUE_MAX: usize = 64 * 1024;

/// Whether `value` may be stored as a secret: not empty, at most [`VALUE_MAX`].
pub fn valid_value(value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err("an empty secret is not stored".into());
    }
    if value.len() > VALUE_MAX {
        return Err(format!("a secret is at most {} KiB", VALUE_MAX >> 10));
    }
    Ok(())
}

pub struct Store {
    config_dir: PathBuf,
    backend: Backend,
}

/// A secret's name: a name as [`crate::name::ok`] takes it.
pub fn valid_name(name: &str) -> Result<(), String> {
    crate::name::check("secret name", name)
}

/// The service a compartment's secrets are kept under in the OS store: `cpt:<id>` for the
/// usual config folder (`~/.config/cpt`), `cpt:<id>:<hash of the folder>` for any other, so
/// two cpt setups on one account (a test, another tree) never read each other's secrets.
pub fn service(config_dir: &Path, id: &CompartmentId) -> String {
    // `HOME` only, not `cpt_client::env::home()`: on Windows (no `HOME`) every name has had
    // the hash, and the secrets already kept in the Credential Manager are found by it.
    let usual = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/cpt"));
    let same = |a: &Path, b: &Path| a == b || a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(x, y)| x == y);
    match usual {
        Some(u) if same(config_dir, &u) => format!("cpt:{id}"),
        _ => format!("cpt:{id}:{}", &crate::audit::sha256_hex(config_dir.to_string_lossy().as_bytes())[..12]),
    }
}

// Each backend receives a single namespace selected by Store. It cannot
// enumerate compartments, authorize a destination, or manage the name index.
trait SecretBackend {
    fn store(&self, name: &str, value: &str) -> Result<(), String>;
    fn read(&self, name: &str) -> Result<Option<String>, String>;
    fn remove(&self, name: &str) -> Result<bool, String>;
}

struct OsSecrets(String);
impl OsSecrets {
    fn entry(&self, name: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(&self.0, name).map_err(|_| format!("cannot open {name} in {}", Backend::OsStore.describe()))
    }
}
impl SecretBackend for OsSecrets {
    fn store(&self, name: &str, value: &str) -> Result<(), String> {
        self.entry(name)?.set_password(value).map_err(|_| format!("cannot store {name} in {}", Backend::OsStore.describe()))
    }
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        match self.entry(name)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(format!("cannot read {name} from {}", Backend::OsStore.describe())),
        }
    }
    fn remove(&self, name: &str) -> Result<bool, String> {
        match self.entry(name)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(_) => Err(format!("cannot remove {name} from {}", Backend::OsStore.describe())),
        }
    }
}

struct FileSecrets(PathBuf);
type Values = std::collections::BTreeMap<String, String>;
impl FileSecrets {
    fn values(&self) -> Result<Values, String> {
        let p = self.0.join(VALUES_FILE);
        match std::fs::read_to_string(&p) {
            Ok(t) => serde_json::from_str(&t).map_err(|_| format!("{}: invalid secret store", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Values::new()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }
    fn save(&self, v: &Values) -> Result<(), String> {
        crate::platform::create_private_dir(&self.0).map_err(cpt_client::files::failed("create", &self.0))?;
        Store::write_private(&self.0.join(VALUES_FILE), &serde_json::to_string(v).map_err(|_| "cannot encode secrets")?)
    }
}
impl SecretBackend for FileSecrets {
    fn store(&self, name: &str, value: &str) -> Result<(), String> {
        let mut v = self.values()?;
        v.insert(name.into(), value.into());
        self.save(&v)
    }
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.values()?.remove(name))
    }
    fn remove(&self, name: &str) -> Result<bool, String> {
        let mut v = self.values()?;
        if v.remove(name).is_none() {
            return Ok(false);
        }
        self.save(&v)?;
        Ok(true)
    }
}

impl Store {
    pub fn new(config_dir: &Path, backend: Backend) -> Self {
        Store { config_dir: config_dir.to_path_buf(), backend }
    }

    /// This machine's store under `config_dir`.
    pub fn host(config_dir: &Path) -> Result<Self, String> {
        Ok(Self::new(config_dir, Backend::host()?))
    }

    pub fn backend(&self) -> Backend {
        self.backend
    }

    fn dir(&self, id: &CompartmentId) -> PathBuf {
        crate::connect::secrets_dir(&self.config_dir, id)
    }

    fn names(config_dir: &Path, id: &CompartmentId) -> Result<Names, String> {
        let p = crate::connect::secrets_dir(config_dir, id).join(NAMES_FILE);
        match std::fs::read_to_string(&p) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Names::default()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }

    // Stable across removal of the compartment's folder by close. Serialize
    // read-modify-write of both the name index and the backend values.
    fn writer(&self, id: &CompartmentId) -> Result<crate::platform::Locked, String> {
        let parent = self.config_dir.join(crate::connect::SECRETS_DIR);
        crate::platform::create_private_dir(&parent).map_err(cpt_client::files::failed("create", &parent))?;
        crate::platform::queued_lock_file(&parent.join(format!(".{id}.lock")))
    }

    fn private_dir(&self, id: &CompartmentId) -> Result<PathBuf, String> {
        let d = self.dir(id);
        crate::platform::create_private_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        Ok(d)
    }

    fn write_private(path: &Path, text: &str) -> Result<(), String> {
        // A temp file of this writer's own: two writers at once do not share one.
        cpt_client::files::replace_private(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn save_names(&self, id: &CompartmentId, n: &Names) -> Result<(), String> {
        let d = self.private_dir(id)?;
        Self::write_private(&d.join(NAMES_FILE), &serde_json::to_string_pretty(n).map_err(|e| e.to_string())?)
    }

    fn storage(&self, id: &CompartmentId, backend: Backend) -> Box<dyn SecretBackend> {
        match backend {
            Backend::OsStore => Box::new(OsSecrets(service(&self.config_dir, id))),
            Backend::File => Box::new(FileSecrets(self.dir(id))),
        }
    }

    /// Store `value` as `name` of compartment `id` (replacing one there is).
    pub fn set(&self, id: &CompartmentId, name: &str, value: &str) -> Result<(), String> {
        valid_name(name)?;
        valid_value(value)?;
        let _lock = self.writer(id)?;
        let previous = Self::names(&self.config_dir, id)?;
        if let Some(old) = previous.items.iter().find(|item| item.name == name && item.backend != self.backend) {
            return Err(format!(
                "secret '{name}' of '{id}' is in {}; remove it with cpt secret remove {id} {name} before changing stores",
                old.backend.describe()
            ));
        }
        // Persist the cleanup reference first. A crash may leave a name with
        // no value, but close can always find a value already written.
        let mut n = previous.clone();
        n.items.retain(|i| i.name != name);
        n.items.push(Item { name: name.to_owned(), backend: self.backend, added: crate::clock::now_unix() as u64 });
        n.items.sort_by(|a, b| a.name.cmp(&b.name));
        self.save_names(id, &n)?;
        if let Err(error) = self.storage(id, self.backend).store(name, value) {
            self.save_names(id, &previous).map_err(|rollback| format!("{error}; cannot restore the secret index: {rollback}"))?;
            return Err(error);
        }
        Ok(())
    }

    /// The value of `name` of compartment `id`.
    pub fn get(&self, id: &CompartmentId, name: &str) -> Result<String, String> {
        self.read(id, name)?.ok_or_else(|| format!("compartment '{id}' has no secret '{name}': a person stores it with: cpt secret set {id} {name}"))
    }

    /// The value of `name` of compartment `id`: `None` when none is stored, an error when
    /// the store cannot say (locked, unreadable).
    pub fn read(&self, id: &CompartmentId, name: &str) -> Result<Option<String>, String> {
        valid_name(name)?;
        let value = self.storage(id, self.backend).read(name)?;
        if let Some(v) = &value {
            valid_value(v)?;
        }
        Ok(value)
    }

    /// The names stored for compartment `id`.
    pub fn list(&self, id: &CompartmentId) -> Result<Vec<Item>, String> {
        Self::indexed_items(&self.config_dir, id)
    }

    /// Setup can inspect the shared name index before a storage backend is
    /// configured. This reads no values and grants no access to a backend.
    pub fn indexed_items(config_dir: &Path, id: &CompartmentId) -> Result<Vec<Item>, String> {
        Ok(Self::names(config_dir, id)?.items)
    }

    /// Remove `name` of compartment `id`. `Ok(false)`: there was none.
    pub fn remove(&self, id: &CompartmentId, name: &str) -> Result<bool, String> {
        valid_name(name)?;
        let _lock = self.writer(id)?;
        self.remove_locked(id, name)
    }

    fn remove_locked(&self, id: &CompartmentId, name: &str) -> Result<bool, String> {
        let mut n = Self::names(&self.config_dir, id)?;
        let listed = n.items.iter().find(|i| i.name == name).map(|i| i.backend);
        let mut gone = false;
        for b in listed.filter(|b| *b != self.backend).into_iter().chain([self.backend]) {
            gone |= self.storage(id, b).remove(name)?;
        }
        if listed.is_some() {
            n.items.retain(|i| i.name != name);
            self.save_names(id, &n)?;
        }
        Ok(gone || listed.is_some())
    }

    /// Remove every secret of compartment `id` (closing it). The names removed.
    pub fn remove_all(&self, id: &CompartmentId) -> Result<Vec<String>, String> {
        let _lock = self.writer(id)?;
        let names: Vec<String> = Self::names(&self.config_dir, id)?.items.into_iter().map(|i| i.name).collect();
        for n in &names {
            valid_name(n)?;
        }
        for n in &names {
            self.remove_locked(id, n)?;
        }
        Ok(names)
    }
}

/// The `{secret:<name>}` references in `text`, in order.
pub fn references(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("{secret:") {
        let after = &rest[at + 8..];
        match after.find('}') {
            Some(end) => {
                out.push(after[..end].to_owned());
                rest = &after[end + 1..];
            }
            None => break,
        }
    }
    out
}

/// `text` with each `{secret:<name>}` replaced by the value of compartment `id`.
pub fn fill(store: &Store, id: &CompartmentId, text: &str) -> Result<String, String> {
    // One pass over `text`: a value that itself reads `{secret:...}` is put in as it is.
    let mut values = std::collections::BTreeMap::new();
    for name in references(text) {
        let v = store.get(id, &name)?;
        values.insert(format!("{{secret:{name}}}"), v);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("{secret:") {
        out.push_str(&rest[..i]);
        match values.iter().find(|(k, _)| rest[i..].starts_with(k.as_str())) {
            Some((k, v)) => {
                out.push_str(v);
                rest = &rest[i + k.len()..];
            }
            None => {
                out.push_str("{secret:");
                rest = &rest[i + "{secret:".len()..];
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// What stands in an output where a secret was.
pub const REDACTED: &str = "***";

/// `text` with every place any of `secrets` occurs replaced by [`REDACTED`]: the one way cpt
/// takes secret values out of what it shows (errors, answers, logs). Every occurrence of
/// every secret is found in the text as given, overlapping ones and one inside another too,
/// before anything is replaced: replacing one secret first would leave the rest of a longer
/// or overlapping one. A run of secret bytes becomes one [`REDACTED`]. An empty secret is
/// nothing to look for; any other is looked for, however short.
pub fn redact<S: AsRef<str>>(text: &str, secrets: &[S]) -> String {
    let mut covered = vec![false; text.len()];
    for v in secrets.iter().map(AsRef::as_ref).filter(|v| !v.is_empty()) {
        let mut from = 0;
        while let Some(at) = text[from..].find(v) {
            let start = from + at;
            covered[start..start + v.len()].fill(true);
            // The next search starts one character on, so an occurrence that overlaps this
            // one is found too.
            from = start + text[start..].chars().next().map_or(1, char::len_utf8);
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut in_secret = false;
    for (i, c) in text.char_indices() {
        if !covered[i] {
            out.push(c);
        } else if !in_secret {
            out.push_str(REDACTED);
        }
        in_secret = covered[i];
    }
    out
}

/// A JSON message with every secret taken out of its texts and its keys ([`redact`] on each
/// string as it is, before it is written as JSON). Redacting the written text instead would
/// miss a secret holding a quote, a backslash or a control character: JSON writes those
/// escaped, so the value no longer stands in the text.
pub fn redact_json<S: AsRef<str>>(v: &mut serde_json::Value, secrets: &[S]) {
    use serde_json::Value;
    match v {
        Value::String(s) => *s = redact(s, secrets),
        Value::Array(a) => a.iter_mut().for_each(|x| redact_json(x, secrets)),
        Value::Object(m) => {
            // Two keys that become the same text keep one value: each is redacted already.
            for (k, mut x) in std::mem::take(m) {
                redact_json(&mut x, secrets);
                m.insert(redact(&k, secrets), x);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

#[cfg(test)]
mod redact_tests {
    use super::{redact, redact_json};

    #[test]
    fn a_secret_json_would_escape_is_taken_out_of_a_message() {
        // Written as JSON these read a\"b\\c and line\nbreak: not the values themselves.
        let secrets = ["a\"b\\c", "line\nbreak", "plain"];
        let mut v = serde_json::json!({
            "result": { "content": [{ "type": "text", "text": "got a\"b\\c and line\nbreak" }], "n": 3, "ok": true },
            "plain": ["x plain y", null],
        });
        redact_json(&mut v, &secrets);
        assert_eq!(
            v,
            serde_json::json!({ "result": { "content": [{ "type": "text", "text": "got *** and ***" }], "n": 3, "ok": true }, "***": ["x *** y", null] })
        );
        // What redacting the written text left: escaped, the value is not in it.
        let written = serde_json::json!({ "text": "a\"b\\c" }).to_string();
        assert_eq!(redact(&written, &secrets), written);
    }

    #[test]
    fn every_secret_is_taken_out_whatever_its_length_or_overlap() {
        // Several secrets; one inside another, whichever comes first in the list.
        assert_eq!(redact("got abcd1234efgh5678 back", &["abcd1234", "abcd1234efgh5678"]), "got *** back");
        assert_eq!(redact("got abcd1234efgh5678 back", &["abcd1234efgh5678", "efgh"]), "got *** back");
        // Two that overlap, one that overlaps itself, two side by side (one run, one mark).
        assert_eq!(redact("x wxyzabcdef y", &["wxyzab", "abcdef"]), "x *** y");
        assert_eq!(redact("aaaaa", &["aaaa"]), "***");
        assert_eq!(redact("[ab][cd]", &["ab", "cd"]), "[***][***]");
        assert_eq!(redact("abcd", &["ab", "cd"]), "***");
        // A short secret is looked for too; an empty one is nothing to look for.
        assert_eq!(redact("key abc is here", &["abc", ""]), "key *** is here");
        assert_eq!(redact("nothing", &[""]), "nothing");
        assert_eq!(redact("nothing", &[] as &[&str]), "nothing");
        // Characters of more than one byte, in and around a secret.
        assert_eq!(redact("鍵=秘密の値です", &["秘密の値"]), "鍵=***です");
        assert_eq!(redact("ééé", &["éé"]), "***");
        // Owned strings, as the callers hold them.
        assert_eq!(redact("Bearer t0k", &[String::from("t0k")]), "Bearer ***");
    }
}
