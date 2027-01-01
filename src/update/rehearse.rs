//! The rehearsal of an update: what the new build says it would do in its next round that
//! the one in place would not. Asked of both before anything is swapped (`rehearse`).

use super::{run_check, Update, DIFF_CHARS, DIR};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The most items an answer has.
const MAX_ITEMS: usize = 10_000;
/// How many of them the person's request names; the file has all.
const SHOWN: usize = 5;

/// One thing a version would do: `says` is what two versions are compared by; `hold` the
/// scope it would hold, if that is what it would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub says: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<String>,
}

/// What only the new build would do.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Foreseen {
    pub items: Vec<Item>,
    /// Why there was nothing to compare with, if the one in place gave no answer: everything
    /// the new one says is new then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn answer(u: &Update, at: &Path, root: &Path, config: &Path, state: &Path) -> Result<Vec<Item>, String> {
    #[derive(Deserialize)]
    struct Answer {
        items: Vec<Item>,
    }
    let out = run_check(&u.rehearse, at, root, config, state)?;
    let a: Answer = serde_json::from_slice(&out).map_err(|e| format!("rehearse must answer its items as JSON, each with what it says: {e}"))?;
    if a.items.len() > MAX_ITEMS {
        return Err(format!("rehearse answered {} items; at most {MAX_ITEMS} are compared", a.items.len()));
    }
    Ok(a.items)
}

/// Ask the build at `next` and the one in place what they would do. An error: the new one
/// cannot rehearse.
pub fn rehearse(u: &Update, next: &Path, root: &Path, config: &Path, state: &Path) -> Result<Foreseen, String> {
    if u.rehearse.is_empty() {
        return Ok(Foreseen::default());
    }
    let new = answer(u, next, root, config, state)?;
    let (now, note) = match answer(u, &u.target, root, config, state) {
        Ok(items) => (items.into_iter().map(|i| i.says).collect::<BTreeSet<_>>(), None),
        Err(e) => (BTreeSet::new(), Some(format!("the one in place could not rehearse: {}", cpt_client::clip(&e, 300)))),
    };
    Ok(Foreseen { items: new.into_iter().filter(|i| !now.contains(&i.says)).collect(), note })
}

impl Foreseen {
    /// The same whenever the same things are foreseen: they are told once, whatever build.
    pub fn digest(&self) -> String {
        let says: BTreeSet<&str> = self.items.iter().map(|i| i.says.as_str()).collect();
        cpt_client::sha256_hex(says.into_iter().collect::<Vec<_>>().join("\n"))
    }

    /// Keep all of it at `<state>/updates/<name>.foreseen.json`, and say the first ones.
    pub fn told(&self, state: &Path, name: &str) -> Result<String, String> {
        let file = path(state, name);
        crate::channel::write_json(&file, &serde_json::json!(self))?;
        let mut lines: Vec<String> = self.items.iter().take(SHOWN).map(|i| format!("- {}", crate::matter::one_line(&i.says))).collect();
        if self.items.len() > SHOWN {
            lines.push(format!("and {} more", self.items.len() - SHOWN));
        }
        lines.extend(self.note.iter().map(|n| format!("({})", crate::matter::one_line(n))));
        Ok(format!("{}\nAll of it: {}", cpt_client::clip(&lines.join("\n"), DIFF_CHARS), file.display()))
    }
}

fn path(state: &Path, name: &str) -> PathBuf {
    state.join(DIR).join(format!("{name}.foreseen.json"))
}
