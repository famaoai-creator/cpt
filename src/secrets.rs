//! Each compartment's secrets (API keys, connector tokens), kept in the OS's credential store,
//! not in files the agents could read. Kyberion's secret-actuator, kept to what cpt needs:
//!
//! * **Where**: macOS, the login keychain; Windows, the Credential Manager (both called
//!   directly: a value is never a program's argument). Linux: a file of cpt's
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
        match crate::platform::Os::host() {
            crate::platform::Os::Darwin | crate::platform::Os::Win32 => Ok(Backend::OsStore),
            _ if std::env::var("CPT_FILE_SECRETS").as_deref() == Ok("1") => Ok(Backend::File),
            os => Err(format!(
                "cpt keeps secrets in the OS's store, which it does not use on {}: set CPT_FILE_SECRETS=1 to keep them in a file only you can read (<config>/secrets/<compartment>, 0600)",
                os.name()
            )),
        }
    }

    pub fn describe(self) -> &'static str {
        match (self, crate::platform::Os::host()) {
            (Backend::OsStore, crate::platform::Os::Darwin) => "the login keychain",
            (Backend::OsStore, _) => "the Windows Credential Manager",
            (Backend::File, _) => "cpt's file (0600)",
        }
    }
}

/// One stored secret, as listed: no value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub backend: Backend,
    pub added: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Names {
    items: Vec<Item>,
}

/// The secrets of this machine's compartments.
pub struct Store {
    config_dir: PathBuf,
    backend: Backend,
}

/// A secret's name: letters, digits, `-` and `_`, at most 64.
pub fn valid_name(name: &str) -> Result<(), String> {
    if !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        Ok(())
    } else {
        Err(format!("secret name {name:?}: letters, digits, - and _ (at most 64)"))
    }
}

/// The service a compartment's secrets are kept under in the OS store: `cpt:<id>` for the
/// usual config folder (`~/.config/cpt`), `cpt:<id>:<hash of the folder>` for any other, so
/// two cpt setups on one account (a test, another tree) never read each other's secrets.
pub fn service(config_dir: &Path, id: &CompartmentId) -> String {
    let usual = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/cpt"));
    let same = |a: &Path, b: &Path| a == b || a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(x, y)| x == y);
    match usual {
        Some(u) if same(config_dir, &u) => format!("cpt:{id}"),
        _ => format!("cpt:{id}:{}", &crate::audit::sha256_hex(config_dir.to_string_lossy().as_bytes())[..12]),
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

    fn names(&self, id: &CompartmentId) -> Result<Names, String> {
        let p = self.dir(id).join(NAMES_FILE);
        match std::fs::read_to_string(&p) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Names::default()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }

    fn private_dir(&self, id: &CompartmentId) -> Result<PathBuf, String> {
        let d = self.dir(id);
        crate::platform::create_private_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        Ok(d)
    }

    fn write_private(path: &Path, text: &str) -> Result<(), String> {
        // A temp file of this writer's own: two writers at once do not share one.
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let tmp = path.with_extension(format!("tmp-{}-{n}", std::process::id()));
        {
            use std::io::Write;
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            let mut f = o.open(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
            f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn save_names(&self, id: &CompartmentId, n: &Names) -> Result<(), String> {
        let d = self.private_dir(id)?;
        Self::write_private(&d.join(NAMES_FILE), &serde_json::to_string_pretty(n).map_err(|e| e.to_string())?)
    }

    fn values(&self, id: &CompartmentId) -> Result<serde_json::Map<String, serde_json::Value>, String> {
        let p = self.dir(id).join(VALUES_FILE);
        match std::fs::read_to_string(&p) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }

    fn save_values(&self, id: &CompartmentId, v: &serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
        let d = self.private_dir(id)?;
        Self::write_private(&d.join(VALUES_FILE), &serde_json::to_string(v).map_err(|e| e.to_string())?)
    }

    fn entry(&self, id: &CompartmentId, name: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(&service(&self.config_dir, id), name).map_err(|e| format!("the OS store: {e}"))
    }

    /// Store `value` as `name` of compartment `id` (replacing one there is).
    pub fn set(&self, id: &CompartmentId, name: &str, value: &str) -> Result<(), String> {
        valid_name(name)?;
        if value.is_empty() {
            return Err("an empty secret is not stored".into());
        }
        match self.backend {
            Backend::OsStore => self.entry(id, name)?.set_password(value).map_err(|e| format!("cannot store {name} in {}: {e}", self.backend.describe()))?,
            Backend::File => {
                let mut v = self.values(id)?;
                v.insert(name.to_owned(), serde_json::Value::String(value.to_owned()));
                self.save_values(id, &v)?;
            }
        }
        let mut n = self.names(id)?;
        n.items.retain(|i| i.name != name);
        n.items.push(Item { name: name.to_owned(), backend: self.backend, added: crate::clock::now_unix() as u64 });
        n.items.sort_by(|a, b| a.name.cmp(&b.name));
        self.save_names(id, &n)
    }

    /// The value of `name` of compartment `id`.
    pub fn get(&self, id: &CompartmentId, name: &str) -> Result<String, String> {
        self.read(id, name)?.ok_or_else(|| format!("compartment '{id}' has no secret '{name}': a person stores it with: cpt secret set {id} {name}"))
    }

    /// The value of `name` of compartment `id`: `None` when none is stored, an error when
    /// the store cannot say (locked, unreadable).
    pub fn read(&self, id: &CompartmentId, name: &str) -> Result<Option<String>, String> {
        valid_name(name)?;
        match self.backend {
            Backend::OsStore => match self.entry(id, name)?.get_password() {
                Ok(v) => Ok(Some(v)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(format!("cannot read {name} of '{id}' from {}: {e}", self.backend.describe())),
            },
            Backend::File => Ok(self.values(id)?.get(name).and_then(|v| v.as_str()).map(str::to_owned)),
        }
    }

    /// The names stored for compartment `id`.
    pub fn list(&self, id: &CompartmentId) -> Result<Vec<Item>, String> {
        Ok(self.names(id)?.items)
    }

    /// Remove `name` of compartment `id`. `Ok(false)`: there was none.
    pub fn remove(&self, id: &CompartmentId, name: &str) -> Result<bool, String> {
        valid_name(name)?;
        let mut n = self.names(id)?;
        let listed = n.items.iter().find(|i| i.name == name).map(|i| i.backend);
        let mut gone = false;
        // Where it was stored, and this machine's store too (a listing can be older).
        for b in [listed, Some(self.backend)].into_iter().flatten() {
            match b {
                Backend::OsStore => match self.entry(id, name)?.delete_credential() {
                    Ok(()) => gone = true,
                    Err(keyring::Error::NoEntry) => {}
                    Err(e) => return Err(format!("cannot remove {name} of '{id}' from {}: {e}", b.describe())),
                },
                Backend::File => {
                    let mut v = self.values(id)?;
                    if v.remove(name).is_some() {
                        self.save_values(id, &v)?;
                        gone = true;
                    }
                }
            }
        }
        if listed.is_some() {
            n.items.retain(|i| i.name != name);
            self.save_names(id, &n)?;
        }
        Ok(gone || listed.is_some())
    }

    /// Remove every secret of compartment `id` (closing it). The names removed.
    pub fn remove_all(&self, id: &CompartmentId) -> Result<Vec<String>, String> {
        let names: Vec<String> = self.list(id)?.into_iter().map(|i| i.name).collect();
        for n in &names {
            self.remove(id, n)?;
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

/// cpt's config folder as the agent process finds it: `CPT_CONFIG_DIR`, else
/// `~/.config/cpt`.
pub fn config_dir_from_env() -> Option<PathBuf> {
    std::env::var_os("CPT_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/cpt")))
}
