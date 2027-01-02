//! A new, finite internal read route. Existing trees, grants and copies are never adopted.
use super::*;
use crate::CptError;
use cpt_client::{files, sha256_hex};
use serde_json::{json, Value};

const MAX: u64 = 512 << 10;

pub struct Link {
    owner: CompartmentId,
    reader: CompartmentId,
    id: String,
    until: String,
}

impl Link {
    pub fn new(owner: &str, reader: &str, id: &str, until: &str) -> Result<Self, String> {
        let (owner, reader) = (CompartmentId::new(owner)?, CompartmentId::new(reader)?);
        if owner == reader || owner.is_common() || reader.is_common() || !crate::name::ok(id) || clock::days_of(until).is_none() {
            return Err("expected distinct work compartments, a short agreement name and an inclusive UTC date".into());
        }
        Ok(Self { owner, reader, id: id.into(), until: until.into() })
    }

    fn preview(&self, root: &Path) -> Result<(Value, String), String> {
        let today = clock::today(root)?;
        if self.until < today {
            return Err("agreement would already be expired".into());
        }
        let scopes = crate::intake::compartments(root)?;
        let mut labels = Vec::new();
        for id in [&self.owner, &self.reader] {
            let c = scopes.iter().find(|c| &c.id == id).ok_or("missing active endpoint")?;
            if c.label.personal || !c.label.phase(&today).open() || c.label.until.as_ref().is_some_and(|u| u < &self.until) {
                return Err("check endpoint type and expiry".into());
            }
            labels.push((&c.dir, sha256_hex(crate::label::read_text(&c.dir).map_err(|_| "cannot read endpoint label")?)));
        }
        let share = labels[0].0.join(crate::life::SHARE);
        let dest = share.join(self.reader.as_str());
        if !fs::symlink_metadata(&share).is_ok_and(|m| m.is_dir()) || !matches!(fs::symlink_metadata(&dest), Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
            return Err("need a real share directory and a previously unused reader folder".into());
        }
        let path = root.join(AGREEMENTS_FILE);
        let before = match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() => Some(files::read_text_at_most(&path, MAX).map_err(|_| "cannot read agreements within 512 KiB")?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            _ => return Err("expected a regular agreements file".into()),
        };
        let mut text = before.as_deref().unwrap_or_default().to_owned();
        let current = super::parse(&text).map_err(|_| "invalid agreements file")?;
        if current.iter().any(|a| a.id == self.id || (a.owner == self.owner && (a.covers(labels[0].0, &dest) || labels[0].0.join(&a.path).starts_with(&dest))))
        {
            return Err("agreement id or path already reserved".into());
        }
        let relative = format!("share/{}", self.reader);
        text.push_str(&format!(
            "\n[[agreement]]\nid = \"{}\"\nowner = \"{}\"\nreader = \"{}\"\npath = \"{}\"\nuntil = \"{}\"\nbackup = false\n",
            self.id, self.owner, self.reader, relative, self.until
        ));
        if text.len() as u64 > MAX || super::parse(&text).map_err(|_| "cannot append to this agreement layout")?.len() != current.len() + 1 {
            return Err("cannot append agreement within 512 KiB".into());
        }
        let mut answer = json!({"stage":"planned","managed_root":root,"id":self.id,"owner":self.owner,"reader":self.reader,"path":relative,"until":self.until,"backup":false});
        answer["plan_sha256"] = json!(sha256_hex(json!([answer, labels, before.as_ref().map(sha256_hex)]).to_string()));
        Ok((answer, text))
    }

    pub fn run(&self, root: &Path, shown: Option<&str>, decide: impl FnOnce(&str) -> Result<String, CptError>) -> Result<Value, CptError> {
        let Some(pin) = shown else { return Ok(self.preview(root)?.0) };
        let _guard = crate::platform::lock_file(&root.join(".cpt-agreements.lock"))?;
        let (mut answer, text) = self.preview(root)?;
        if answer["plan_sha256"] != pin {
            return Err(CptError::refused("agreement plan changed; preview again"));
        }
        let by = decide(pin)?;
        let mut event = json!({"event":"agreement-link-authorized","tool":"cpt agreement link","compartment":self.owner,"by":by,"agreement":self.id,"reader":self.reader,"until":self.until,"plan_sha256":pin});
        crate::audit::append(root, &event)?;
        if self.preview(root)?.0 != answer {
            return Err(CptError::refused("agreement changed during authorization"));
        }
        files::replace_private(&root.join(AGREEMENTS_FILE), text.as_bytes()).map_err(|_| "cannot publish agreement")?;
        event["event"] = json!("agreement-linked");
        crate::audit::append(root, &event).map_err(|_| "agreement was written but result audit failed; inspect cpt agreement list")?;
        answer["stage"] = json!("linked");
        Ok(answer)
    }
}
