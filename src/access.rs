//! Decide whether a session may read or write a path.

use crate::agreement::Agreement;
use crate::label::CompartmentId;
use crate::locate::{Location, Resolved};
use crate::origin::{Origin, Source};
use serde::Serialize;

pub use cpt_adapter::Access;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Decision {
    pub allowed: bool,
    pub reason: String,
    /// The agreement that allowed a read across compartments.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agreement: Option<String>,
    /// Other compartments' information the data carries (see [`crate::origin`]): for a read,
    /// what the target was derived from; for a write, what the writing session had seen.
    #[serde(rename = "derived_from", skip_serializing_if = "Origin::is_empty")]
    pub origin: Origin,
}

impl Decision {
    pub fn allow(reason: impl Into<String>) -> Self {
        Self { allowed: true, reason: reason.into(), agreement: None, origin: Origin::new() }
    }
    pub fn deny(reason: impl Into<String>) -> Self {
        Self { allowed: false, reason: reason.into(), agreement: None, origin: Origin::new() }
    }
}

/// What the rules need besides the session and the target: the agreements of the
/// target's managed tree, today's date (`YYYY-MM-DD`, UTC), what the target was
/// derived from, and whether the session's own compartment is open today (an agreement
/// lets a compartment past its `until` read nothing: see [`crate::expiry`]).
pub struct Context<'a> {
    pub agreements: &'a [Agreement],
    pub today: &'a str,
    pub origin: &'a Origin,
    pub reader_open: bool,
}

static NO_ORIGIN: Origin = Origin::new();

impl Context<'_> {
    pub const NONE: Context<'static> = Context { agreements: &[], today: "1970-01-01", origin: &NO_ORIGIN, reader_open: true };
}

/// The bytes of the file a judgment was made about (`path`: its [`Resolved::path`]), at most
/// `limit` of them: the one way a judged path is read by cpt itself for a session or an
/// external client. The path is opened where it is, no link followed on the way
/// ([`crate::platform::open_in_place`]): the session writes its own folders, so between
/// the judgment and the read it may turn one into a link to another compartment's file,
/// and a plain open would follow it from outside the session's box. What is opened is
/// checked to be a file. Every error names the path; one over the limit is a
/// [`cpt_client::files::TooLarge`].
pub fn read_judged(path: &std::path::Path, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind};
    let named = |e: Error| match cpt_client::files::too_large(&e) {
        Some(_) => Error::new(ErrorKind::FileTooLarge, cpt_client::files::TooLarge { limit, path: Some(path.to_path_buf()) }),
        None => Error::new(e.kind(), format!("{}: {e}", path.display())),
    };
    let file = crate::platform::open_in_place(path).map_err(named)?;
    if !file.metadata().map_err(named)?.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, format!("{}: not a file", path.display())));
    }
    cpt_client::files::read_at_most(file, limit).map_err(named)
}

/// [`read_judged`] as UTF-8 text.
pub fn read_judged_text(path: &std::path::Path, limit: u64) -> std::io::Result<String> {
    String::from_utf8(read_judged(path, limit)?)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{}: not UTF-8 text", path.display())))
}

/// Resolve `path`, load the agreements of its managed tree, and decide as of today.
pub fn judge(session: Option<&CompartmentId>, access: Access, path: &std::path::Path, cwd: &std::path::Path) -> Result<(Resolved, Decision), String> {
    let target = crate::locate::locate(path, cwd)?;
    let (agreements, origin, today) = match target.location.root() {
        Some(root) => (crate::agreement::load(root)?, crate::origin::of_path(root, &target.path)?, crate::clock::today(root)?),
        None => (Vec::new(), Origin::new(), crate::clock::date(crate::clock::now_unix())),
    };
    let reader_open = match (session, &target.location) {
        (Some(s), Location::Compartment { label, root, .. }) if &label.compartment != s => session_open(root, s, &today)?,
        _ => true,
    };
    let d = decide(session, access, &target, &Context { agreements: &agreements, today: &today, origin: &origin, reader_open });
    if d.allowed && d.agreement.is_some() {
        if let Location::Compartment { root, label, .. } = &target.location {
            let _capture = crate::origin::disclosure_lock(root, &label.compartment)?;
            // A run may have finished between the first lookup and the lock.
            let origin = crate::origin::of_path(root, &target.path)?;
            if let Err(why) = crate::origin::check_disclosure(root, &label.compartment) {
                return Ok((target, Decision::deny(why)));
            }
            let checked = decide(session, access, &target, &Context { agreements: &agreements, today: &today, origin: &origin, reader_open });
            return Ok((target, checked));
        }
    }
    Ok((target, d))
}

/// Reusable agreements/today/index state for evaluating many paths under one managed root.
pub(crate) struct JudgeCache {
    root: std::path::PathBuf,
    agreements: Vec<Agreement>,
    today: String,
    index: std::sync::Arc<crate::index::Index>,
    open_cache: std::collections::BTreeMap<CompartmentId, bool>,
}

impl JudgeCache {
    pub fn load(root: &std::path::Path) -> Result<Self, String> {
        Ok(Self {
            root: root.to_path_buf(),
            agreements: crate::agreement::load(root)?,
            today: crate::clock::today(root)?,
            index: crate::index::load(root)?,
            open_cache: std::collections::BTreeMap::new(),
        })
    }

    pub fn judge(
        &mut self,
        session: Option<&CompartmentId>,
        access: Access,
        path: &std::path::Path,
        cwd: &std::path::Path,
    ) -> Result<(Resolved, Decision), String> {
        self.judge_with(session, access, path, cwd, crate::origin::of_path_in)
    }

    /// Whether `session` may walk the folder `path`, for a caller that judges every file in
    /// it on its own with [`JudgeCache::judge`]. The origins of the files below do not
    /// refuse the folder, so one derived file does not hide its clean neighbours. Every
    /// other rule is that of [`JudgeCache::judge`], and so is the answer for a file.
    pub fn judge_walk(&mut self, session: Option<&CompartmentId>, path: &std::path::Path, cwd: &std::path::Path) -> Result<(Resolved, Decision), String> {
        self.judge_with(session, Access::Read, path, cwd, |index, path| {
            if path.is_dir() {
                // Only what was recorded of the folder itself; no release covers a folder.
                crate::origin::of_content_in(index, path, "")
            } else {
                crate::origin::of_path_in(index, path)
            }
        })
    }

    fn judge_with(
        &mut self,
        session: Option<&CompartmentId>,
        access: Access,
        path: &std::path::Path,
        cwd: &std::path::Path,
        origin_of: impl Fn(&crate::index::Index, &std::path::Path) -> Result<Origin, String>,
    ) -> Result<(Resolved, Decision), String> {
        let target = crate::locate::locate(path, cwd)?;
        if target.location.root() != Some(self.root.as_path()) {
            return judge(session, access, path, cwd);
        }
        let origin = origin_of(&self.index, &target.path)?;
        let reader_open = match (session, &target.location) {
            (Some(s), Location::Compartment { label, .. }) if &label.compartment != s => {
                if let Some(&open) = self.open_cache.get(s) {
                    open
                } else {
                    let open = session_open(&self.root, s, &self.today)?;
                    self.open_cache.insert(s.clone(), open);
                    open
                }
            }
            _ => true,
        };
        let d = decide(session, access, &target, &Context { agreements: &self.agreements, today: &self.today, origin: &origin, reader_open });
        if d.allowed && d.agreement.is_some() {
            if let Location::Compartment { root, label, .. } = &target.location {
                let _capture = crate::origin::disclosure_lock(root, &label.compartment)?;
                let origin = origin_of(&*crate::index::load(root)?, &target.path)?;
                if let Err(why) = crate::origin::check_disclosure(root, &label.compartment) {
                    return Ok((target, Decision::deny(why)));
                }
                let checked = decide(session, access, &target, &Context { agreements: &self.agreements, today: &self.today, origin: &origin, reader_open });
                return Ok((target, checked));
            }
        }
        Ok((target, d))
    }
}

/// Whether compartment `s` of the tree `root` is open on `today`. A compartment the tree
/// does not have, or whose label does not read, is not.
pub fn session_open(root: &std::path::Path, s: &CompartmentId, today: &str) -> Result<bool, String> {
    let Some((_, dir)) = crate::run::compartments(root)?.into_iter().find(|(c, _)| c == s) else { return Ok(false) };
    let text = crate::label::read_text(&dir).map_err(|e| format!("cannot read label: {e}"))?;
    Ok(crate::label::Label::parse(&text).is_ok_and(|l| l.phase(today).open()))
}

/// The rules, in full:
///
/// * Nobody writes a `.label.toml` or `.cpt-root.toml` through a session: a label that a
///   session could change would not bound that session.
/// * A session reads its own compartment, `common`, and unmanaged paths.
/// * A session also reads another compartment's folder that an agreement in force grants it,
///   except data derived from a third compartment's information: what B was shown by A under
///   an agreement is not passed on to C through an agreement between B and C.
/// * Nothing uses a compartment that is not active (closing or closed), or past its `until`
///   and grace. Within its grace, its own sessions read it and nothing more; an agreement
///   opens nothing to or from a compartment past its `until`.
/// * A session does not write its compartment's `inbox/` (originals), `out/` (accepted
///   results) or `share/` (what is shown to others): people move data there.
/// * A session writes only its own compartment. `common` is written only by a `common` session.
/// * Inside a managed tree, an unlabeled path is neither read nor written.
/// * A session with no compartment (`None`) reads `common` and unmanaged paths, writes
///   unmanaged paths, and writes nothing managed.
pub fn decide(session: Option<&CompartmentId>, access: Access, target: &Resolved, ctx: &Context) -> Decision {
    let mut d = rule(session, access, target, ctx);
    if d.allowed && access == Access::Read {
        if let Location::Compartment { label, label_dir, root } = &target.location {
            if matches!(crate::life::fixed_area(label_dir, &target.path), Some((crate::life::OUT | crate::life::SHARE, _))) {
                if let Err(why) = crate::work::publication::ready(root, &label.compartment) {
                    return Decision::deny(why);
                }
            }
        }
        d.origin = ctx.origin.clone();
    }
    d
}

fn rule(session: Option<&CompartmentId>, access: Access, target: &Resolved, ctx: &Context) -> Decision {
    let name = target.path.file_name().and_then(|n| n.to_str());
    if access == Access::Write && name.is_some_and(crate::label::is_marker) {
        return Decision::deny(format!("{} is a compartment marker; only a person edits it. Tell the person what change you need", target.path.display()));
    }
    let who = session.map_or_else(|| "a session with no compartment".to_owned(), |s| format!("compartment '{s}'"));

    match (&target.location, access) {
        (Location::Unmanaged, Access::Read) => Decision::allow("unmanaged path"),
        // A session outside every compartment has read nothing but common and unmanaged
        // files, so its writes outside the managed trees leak nothing: ordinary projects
        // keep working when the hook is installed for every Claude Code session.
        (Location::Unmanaged, Access::Write) if session.is_none() => Decision::allow("unmanaged path, no compartment"),
        (Location::Unmanaged, Access::Write) => Decision::deny(format!(
            "{} is outside every managed tree; {who} writes only inside its own compartment. Write it under your \
             compartment's work/ folder instead",
            target.path.display()
        )),
        (Location::Unlabeled { root }, _) => Decision::deny(format!(
            "{} is inside the managed tree {} but in no compartment, so no session uses it. Work in your own \
             compartment's folder; only a person adds compartments",
            target.path.display(),
            root.display()
        )),
        (Location::Compartment { label, label_dir, .. }, access) => {
            let owner = &label.compartment;
            let own = session == Some(owner);
            let u = if own && access == Access::Read { crate::expiry::Use::OwnRead } else { crate::expiry::Use::Any };
            if let Err(why) = crate::expiry::allows(label, label.phase(ctx.today), u) {
                return Decision::deny(why);
            }
            if access == Access::Write && own {
                if let Some(area) = crate::life::fixed_area(label_dir, &target.path) {
                    return Decision::deny(format!("{}/ holds {}; sessions do not write there. Work in work/; a person moves results on", area.0, area.1));
                }
            }
            let grant = (access == Access::Read && !own)
                .then(|| {
                    ctx.reader_open.then_some(())?;
                    ctx.agreements
                        .iter()
                        .find(|a| Some(&a.reader) == session && &a.owner == owner && a.in_force(ctx.today) && a.covers(label_dir, &target.path))
                })
                .flatten();
            match access {
                _ if own => Decision::allow(format!("own compartment '{owner}'")),
                Access::Read if owner.is_common() => {
                    // Common is shared knowledge: a file in it that carries a compartment's
                    // information (put there by hand) is not passed to the others.
                    if ctx.origin.iter().any(|s| Some(&s.owner) != session) {
                        return Decision::deny(format!(
                            "{} in common holds information from a compartment's compartment; it is not shared through common. \
                             Ask the person for a version without it",
                            target.path.display()
                        ));
                    }
                    Decision::allow("common is readable by every compartment")
                }
                Access::Read if grant.is_some() => {
                    let a = grant.expect("checked");
                    let foreign: Vec<&Source> = ctx.origin.iter().filter(|s| Some(&s.owner) != session).collect();
                    if !foreign.is_empty() {
                        // Who that other compartment is, and under which agreement, is theirs to
                        // keep: the log records it, the session is not told.
                        return Decision::deny(format!(
                            "{} holds information '{owner}' received from another compartment, and agreement '{}' \
                             does not pass that on to {who}. Do not try to read it another way; ask '{owner}' \
                             for a version without it",
                            target.path.display(),
                            a.id
                        ));
                    }
                    Decision {
                        allowed: true,
                        reason: format!("agreement '{}' lets '{}' read this part of '{owner}'", a.id, a.reader),
                        agreement: Some(a.id.clone()),
                        origin: Origin::new(),
                    }
                }
                Access::Write if owner.is_common() => Decision::deny(format!("{who} may not write to common; move knowledge there by hand after review")),
                _ => {
                    // Which compartment it is stays unsaid unless the session has a tie to it (an
                    // agreement naming both): the folder's name is all the session sees.
                    let tied = ctx.agreements.iter().any(|a| Some(&a.reader) == session && &a.owner == owner);
                    let whose = if tied { format!("compartment '{owner}'") } else { "another compartment".to_owned() };
                    let mut reason =
                        format!("{} belongs to {whose}; {who} may not {} it", target.path.display(), if access == Access::Read { "read" } else { "write" });
                    // Say why an agreement that would cover the read does not.
                    let lapsed = ctx
                        .agreements
                        .iter()
                        .find(|a| access == Access::Read && Some(&a.reader) == session && &a.owner == owner && a.covers(label_dir, &target.path));
                    if let Some(a) = lapsed.filter(|_| !ctx.reader_open) {
                        reason.push_str(&format!(" (agreement '{}' opens nothing to {who} now: its compartment is past its until)", a.id));
                    } else if let Some(a) = lapsed {
                        match &a.until {
                            Some(until) => reason.push_str(&format!(" (agreement '{}' ended on {until})", a.id)),
                            None => reason.push_str(&format!(" (agreement '{}' is not in force)", a.id)),
                        }
                    }
                    if access == Access::Write && ctx.agreements.iter().any(|a| Some(&a.reader) == session && &a.owner == owner) {
                        reason.push_str("; agreements allow reading only. To answer, write in your own folder and let the owner read it under an agreement in the other direction");
                    } else {
                        reason.push_str(". You may read your own folder, common, and folders an agreement opens to you");
                    }
                    Decision::deny(reason)
                }
            }
        }
    }
}

#[cfg(all(test, unix))]
mod read_judged_tests {
    use super::{read_judged, read_judged_text};

    #[test]
    fn a_judged_path_is_read_where_it_was_judged_not_through_a_link_put_there_since() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(base.join("a/notes")).unwrap();
        std::fs::create_dir_all(base.join("b/notes")).unwrap();
        std::fs::write(base.join("a/notes/n.md"), "A's").unwrap();
        std::fs::write(base.join("b/notes/n.md"), "B's").unwrap();
        let judged = base.join("a/notes/n.md");
        assert_eq!(read_judged_text(&judged, 16).unwrap(), "A's");
        // Over the limit: nothing of it, and the error names the file.
        let e = read_judged(&judged, 2).unwrap_err();
        assert_eq!(cpt_client::files::too_large(&e).and_then(|t| t.path.clone()), Some(judged.clone()));
        // A folder is no file to read.
        assert!(read_judged(&base.join("a/notes"), 16).unwrap_err().to_string().contains("not a file"));
        // After the judgment the session turns the folder into a link to B's: not read.
        std::fs::rename(base.join("a/notes"), base.join("a/kept")).unwrap();
        std::os::unix::fs::symlink(base.join("b/notes"), base.join("a/notes")).unwrap();
        assert_eq!(std::fs::read_to_string(&judged).unwrap(), "B's", "a plain open follows the link");
        let e = read_judged(&judged, 16).unwrap_err();
        assert!(e.to_string().contains(&judged.display().to_string()), "{e}");
    }
}
