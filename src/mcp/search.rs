//! Bounded literal search for sessions and scoped external clients.
//! Permits own compartment, `common`, or an active one-way agreement while
//! tracking origin tags for every searched scope and matched file.
//!
//! With an explicit `path` the search stays in that one folder, as before.
//! Without `path` (or with a `scope`) it searches every folder the caller may
//! read: its own compartment, `common`, and the folders active agreements
//! open to it. Each hit carries the compartment it came from, and a hit is
//! returned only when `keep` accepts the origins of its file, so an external
//! caller never receives a name or a snippet its destination may not see.
use super::Server;
use crate::{access, audit, locate, origin, platform};
use cpt_core::pattern::Pattern;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const FILE_BYTES: u64 = 1 << 20;
const SCAN_BYTES: usize = 24 << 20;
const ENTRIES: usize = 4096;
const HITS: usize = 40;
const RESULT_BYTES: usize = 16 * 1024;
const MAX_GLOB_BYTES: usize = 128;
/// Folders one scope search opens at most (own, common, then agreements).
const MAX_SCOPES: usize = 64;

/// How to write a search, shown whenever the arguments do not name a readable
/// folder. It names no real compartment: which folders exist is not the
/// caller's to learn from an error.
pub(super) const EXAMPLE: &str = "omit path to search your own compartment, common, and the folders \
    active agreements open to you, or give one folder: path \".\" or \"work\" (your compartment), \
    \"../common\", or \"../<owner>/<agreement-folder>\"; scope is one of \"own\", \"common\", \
    \"agreements\", or \"all-readable\"";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Own,
    Common,
    Agreements,
    AllReadable,
}

/// Parse an optional `scope` argument shared by `search` and `list`.
pub(super) fn parse_scope(a: &Value) -> Result<Option<Scope>, String> {
    match a.get("scope") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_str() {
            Some("own") => Ok(Some(Scope::Own)),
            Some("common") => Ok(Some(Scope::Common)),
            Some("agreements") => Ok(Some(Scope::Agreements)),
            Some("all-readable") => Ok(Some(Scope::AllReadable)),
            Some(other) => Err(format!("unknown scope {other:?}; {EXAMPLE}")),
            None => Err(format!("scope must be a string; {EXAMPLE}")),
        },
    }
}

/// Compute a `/`-normalized relative path from `base` (the caller's own compartment folder)
/// to `target` without leaking host absolute paths.
pub(super) fn relative_from(base: &Path, target: &Path) -> String {
    use std::path::Component;
    let base_parts: Vec<Component<'_>> = base.components().collect();
    let target_parts: Vec<Component<'_>> = target.components().collect();
    let mut common = 0;
    while common < base_parts.len() && common < target_parts.len() && base_parts[common] == target_parts[common] {
        common += 1;
    }
    if common == 0 {
        return target.to_string_lossy().replace('\\', "/");
    }
    let mut out = Vec::new();
    for _ in common..base_parts.len() {
        out.push("..".to_owned());
    }
    for part in &target_parts[common..] {
        out.push(part.as_os_str().to_string_lossy().into_owned());
    }
    if out.is_empty() {
        ".".to_owned()
    } else {
        out.join("/")
    }
}

pub(super) struct Arguments {
    pub path: Option<String>,
    pub scope: Option<Scope>,
    pub query: String,
    pub ignore_case: bool,
    pub glob: Option<String>,
}

/// The `search` arguments both MCP servers accept, checked once here.
pub(super) fn arguments(a: &Value) -> Result<Arguments, String> {
    let text = |k: &str| match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(|s| Some(s.to_owned())).ok_or_else(|| format!("{k} must be a string; {EXAMPLE}")),
    };
    let path = text("path")?.filter(|p| !p.trim().is_empty());
    let scope = parse_scope(a)?;
    if path.is_some() && scope.is_some() {
        return Err(format!("give path or scope, not both; {EXAMPLE}"));
    }
    let query = text("query")?.ok_or_else(|| "missing 'query'".to_owned())?;
    let ignore_case = match a.get("ignore_case") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or("ignore_case must be a boolean")?,
    };
    Ok(Arguments { path, scope, query, ignore_case, glob: text("glob")? })
}

impl Server {
    pub(super) fn search(&self, args: &Arguments) -> Result<String, String> {
        let me = self.me()?;
        let run = self.run.as_deref().ok_or("search requires a recorded launch")?;
        let root = self.root()?;
        let (text, _) = search(&root, &self.cwd, me, Some(run), None, args, &|_| true)?;
        Ok(text)
    }
}

/// The query, checked once for every folder searched.
struct Prepared<'a> {
    needle: String,
    ignore_case: bool,
    glob: Option<Pattern<'a>>,
}

impl<'a> Prepared<'a> {
    fn new(args: &'a Arguments) -> Result<Prepared<'a>, String> {
        if args.query.trim().is_empty() || args.query.len() > 256 || args.query.contains(['\r', '\n']) {
            return Err("give one nonblank literal of at most 256 bytes".into());
        }
        let glob = match &args.glob {
            None => None,
            Some(g) => {
                if !crate::name::line_ok(g, MAX_GLOB_BYTES) {
                    return Err(format!("glob must be one nonblank line of at most {MAX_GLOB_BYTES} bytes without control characters"));
                }
                Some(Pattern::parse(g).map_err(|e| format!("invalid glob {g:?}: {e}"))?)
            }
        };
        let needle = if args.ignore_case { args.query.to_lowercase() } else { args.query.clone() };
        Ok(Prepared { needle, ignore_case: args.ignore_case, glob })
    }
}

/// What one search may still spend, shared across the folders of a scope
/// search so widening the scope does not widen the work.
struct Budget {
    entries: usize,
    bytes: usize,
    hits: usize,
    result_bytes: usize,
}

impl Budget {
    fn new() -> Budget {
        Budget { entries: ENTRIES, bytes: 0, hits: HITS, result_bytes: 0 }
    }

    /// No further hit can be returned.
    fn answer_full(&self) -> bool {
        self.hits == 0 || self.result_bytes > RESULT_BYTES
    }
}

struct Outcome {
    hits: Vec<Value>,
    truncated: bool,
    skipped: usize,
    /// Origins of the files whose hits are returned.
    hit_tags: origin::Origin,
    /// Origins of the searched folder itself (its agreement, what it holds).
    scope_tags: origin::Origin,
}

enum Refused {
    /// The folder cannot be opened, or is not one the caller may read.
    Folder,
    Other(String),
}

impl From<crate::CptError> for Refused {
    fn from(e: crate::CptError) -> Refused {
        Refused::Other(e.to_string())
    }
}

impl From<String> for Refused {
    fn from(e: String) -> Refused {
        Refused::Other(e)
    }
}

/// Bounded literal search within `me`'s visible files. Returns the JSON result
/// together with the origin tags the caller takes in, so an external caller
/// can enforce egress rules before returning any matches. `keep` decides
/// whether an agreement's folder is opened at all, and then, per matched file,
/// whether its hits may be returned; it is consulted only for a scope search,
/// where one folder's refusal must not hide the folders the caller may see. An
/// explicit `path` keeps its old behavior: the whole search is refused when
/// the destination may not see it.
#[allow(clippy::too_many_arguments)]
pub(super) fn search(
    root: &Path,
    cwd: &Path,
    me: &crate::label::CompartmentId,
    run: Option<&str>,
    grant: Option<&str>,
    args: &Arguments,
    keep: &dyn Fn(&origin::Origin) -> bool,
) -> Result<(String, origin::Origin), String> {
    let prepared = Prepared::new(args)?;
    let mut budget = Budget::new();
    let mut cache = access::JudgeCache::load(root)?;
    let own_dir = crate::run::compartments(root)?.into_iter().find(|(id, _)| id == me).map(|(_, d)| d).unwrap_or_else(|| cwd.to_path_buf());
    if let Some(path) = &args.path {
        let out =
            search_one(root, cwd, &own_dir, me, run, grant, Path::new(path), &prepared, &mut budget, &mut cache, &|_| true, true).map_err(|e| match e {
                Refused::Folder => format!("search requires a visible path in your own compartment, common, or an active agreement; {EXAMPLE}"),
                Refused::Other(e) => e,
            })?;
        let mut tags = out.scope_tags;
        tags.extend(out.hit_tags);
        return Ok((result(out.hits, out.truncated, out.skipped), tags));
    }
    let (folders, mut truncated) = readable_folders(root, me, args.scope.unwrap_or(Scope::AllReadable), keep)?;
    let mut hits = Vec::new();
    let mut skipped = 0;
    let mut tags = origin::Origin::new();
    let mut searched = 0;
    for (_, folder) in &folders {
        if budget.answer_full() || budget.entries == 0 {
            truncated = true;
            break;
        }
        match search_one(root, cwd, &own_dir, me, run, grant, folder, &prepared, &mut budget, &mut cache, keep, false) {
            Ok(out) => {
                searched += 1;
                hits.extend(out.hits);
                skipped += out.skipped;
                truncated |= out.truncated;
                tags.extend(out.hit_tags);
            }
            // A folder that does not open (missing, broken, its owner closed)
            // is counted, so the answer does not pass for a complete one, and
            // the rest still answer. Which folder it was is not said.
            Err(Refused::Folder) => skipped += 1,
            Err(Refused::Other(e)) => return Err(e),
        }
    }
    if searched == 0 {
        return Err(format!("no readable folder to search; {EXAMPLE}"));
    }
    Ok((result(hits, truncated, skipped), tags))
}

fn result(hits: Vec<Value>, truncated: bool, skipped: usize) -> String {
    json!({ "matches": hits, "truncated": truncated, "skipped": skipped }).to_string()
}

/// The folders a scope names: own compartment, `common`, and each folder an
/// agreement in force opens to `me`, in that order and without repeats. An
/// agreement whose owner `keep` refuses is left out before anything of it is
/// read, so neither its files nor their number show in the answer. The second
/// value says folders past the cap were left out.
pub(super) fn readable_folders(
    root: &Path,
    me: &crate::label::CompartmentId,
    scope: Scope,
    keep: &dyn Fn(&origin::Origin) -> bool,
) -> Result<(Vec<(crate::label::CompartmentId, PathBuf)>, bool), String> {
    let compartments = crate::run::compartments(root)?;
    let dir_of = |id: &crate::label::CompartmentId| compartments.iter().find(|(c, _)| c == id).map(|(_, d)| d.clone());
    let mut folders: Vec<(crate::label::CompartmentId, PathBuf)> = Vec::new();
    let mut push = |owner: &crate::label::CompartmentId, p: PathBuf| {
        // A folder inside one already searched (an agreement into common,
        // say) would only return the same hits twice. One of a compartment
        // nested in the other is not: a walk stays in its own compartment.
        if !folders.iter().any(|(o, f)| o == owner && p.starts_with(f)) {
            folders.push((owner.clone(), p));
        }
    };
    if matches!(scope, Scope::Own | Scope::AllReadable) {
        push(me, dir_of(me).ok_or_else(|| format!("no compartment '{me}' in this tree"))?);
    }
    if matches!(scope, Scope::Common | Scope::AllReadable) {
        if let Some((common, dir)) = compartments.iter().find(|(c, _)| c.is_common()) {
            push(common, dir.clone());
        }
    }
    if matches!(scope, Scope::Agreements | Scope::AllReadable) {
        let today = crate::clock::today(root)?;
        for agreement in crate::agreement::load(root)? {
            if &agreement.reader != me || !agreement.in_force(&today) {
                continue;
            }
            let source = origin::Source { owner: agreement.owner.clone(), agreement: agreement.id.clone() };
            if !keep(&origin::Origin::from([source])) {
                continue;
            }
            let Some(owner_dir) = dir_of(&agreement.owner) else { continue };
            let mut folder = owner_dir;
            for part in agreement.path.components() {
                if let std::path::Component::Normal(name) = part {
                    folder.push(name);
                }
            }
            push(&agreement.owner, folder);
        }
    }
    let truncated = folders.len() > MAX_SCOPES;
    folders.truncate(MAX_SCOPES);
    Ok((folders, truncated))
}

/// Search one folder. `explicit` says the caller named it: it is then refused
/// as a whole when anything in it may not be read, and the audit line records
/// its origins even for a negative result, as a shell read would. A scope
/// search judges each file on its own (one it may not read is counted as
/// skipped) and records only what its returned hits carry, so searching
/// everything readable does not tag the caller with every agreement it holds.
#[allow(clippy::too_many_arguments)]
fn search_one(
    root: &Path,
    cwd: &Path,
    own_dir: &Path,
    me: &crate::label::CompartmentId,
    run: Option<&str>,
    grant: Option<&str>,
    path: &Path,
    prepared: &Prepared<'_>,
    budget: &mut Budget,
    cache: &mut access::JudgeCache,
    keep: &dyn Fn(&origin::Origin) -> bool,
    explicit: bool,
) -> Result<Outcome, Refused> {
    let (top, decision) = if explicit {
        access::judge(Some(me), cpt_adapter::Access::Read, path, cwd)?
    } else {
        // The error may name a path of another compartment.
        cache.judge_walk(Some(me), path, cwd).map_err(|_| Refused::Folder)?
    };
    let same_root = |p: &locate::Resolved| p.location.root() == Some(root);
    let top_compartment = top.location.compartment().cloned();
    let label_dir = match &top.location {
        locate::Location::Compartment { label_dir, .. } => Some(label_dir.clone()),
        _ => None,
    };
    let is_own = same_root(&top) && top_compartment.as_ref() == Some(me);
    let is_common = same_root(&top) && top_compartment.as_ref().is_some_and(crate::label::CompartmentId::is_common);
    let is_agreed = same_root(&top) && decision.agreement.is_some();
    let visible = |p: &locate::Resolved| {
        matches!(&p.location, locate::Location::Compartment { label_dir, .. }
            if p.path.strip_prefix(label_dir).is_ok_and(|rel| rel.iter().all(|part| !part.to_string_lossy().starts_with('.'))))
    };
    let allowed = decision.allowed && top.path.exists() && visible(&top) && (is_own || is_common || is_agreed);
    // What the agreement that opens this folder gives every file in it.
    let mut agreed = origin::Origin::new();
    if let (Some(agreement), Some(owner)) = (&decision.agreement, &top_compartment) {
        agreed.insert(origin::Source { owner: owner.clone(), agreement: agreement.clone() });
    }
    // Like a shell read, an explicit path conservatively carries the scope's origins even for a negative result.
    let mut scope_tags = decision.origin;
    scope_tags.extend(agreed.iter().cloned());
    scope_tags.retain(|s| &s.owner != me);
    let record = |tags: &origin::Origin| {
        let mut event = json!({
            "tool":"cpt search", "access":"read", "path":top.path, "session":me, "compartment":me,
            "run":run, "allowed":allowed, "derived_from":tags,
            "reason": if allowed {"literal search within readable scope"} else {"search requires a readable path in own compartment, common, or an active agreement"}
        });
        if let Some(g) = grant {
            event["grant"] = json!(g);
        }
        audit::append(root, &event)
    };
    if !allowed {
        record(&origin::Origin::new())?;
        return Err(Refused::Folder);
    }
    let expected_agreement = decision.agreement.clone();
    let mut pending = vec![top.path.clone()];
    let mut hits = Vec::new();
    let mut hit_tags = origin::Origin::new();
    let mut skipped = 0;
    let mut truncated = false;
    let same_scope = |v: &locate::Resolved| same_root(v) && v.location.compartment() == top_compartment.as_ref();
    while let Some(p) = pending.pop() {
        // Reject changed paths, links and nested compartments, even for a directory.
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            skipped += 1;
            continue;
        };
        if meta.is_symlink() {
            skipped += 1;
            continue;
        }
        if meta.is_dir() {
            // Verify each folder (`top.path` and subdirs, which could be nested compartments).
            let ok = if is_own {
                locate::locate(&p, cwd).is_ok_and(|v| v.path == p && same_scope(&v) && visible(&v))
            } else {
                cache
                    .judge_walk(Some(me), &p, cwd)
                    .is_ok_and(|(v, d)| v.path == p && same_scope(&v) && visible(&v) && d.allowed && d.agreement == expected_agreement)
            };
            if !ok {
                skipped += 1;
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&p) else {
                skipped += 1;
                continue;
            };
            let start = pending.len();
            for item in entries {
                if budget.entries == 0 {
                    truncated = true;
                    break;
                }
                budget.entries -= 1;
                let Ok(entry) = item else {
                    skipped += 1;
                    continue;
                };
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !name.starts_with('.') && !matches!(&*name, "target" | "node_modules" | "__pycache__") {
                    pending.push(entry.path());
                }
            }
            pending[start..].sort_unstable_by(|a, b| b.cmp(a));
            continue;
        }
        if !meta.is_file() || meta.len() > FILE_BYTES {
            skipped += 1;
            continue;
        }
        let rel = if p == top.path {
            p.file_name().unwrap_or_default().to_string_lossy().into_owned()
        } else {
            p.strip_prefix(&top.path).unwrap_or(&p).to_string_lossy().into_owned()
        };
        if let Some(pat) = &prepared.glob {
            let fname = p.file_name().unwrap_or_default().to_string_lossy();
            if !pat.matches(&rel) && !pat.matches(&fname) {
                continue;
            }
        }
        if !is_own {
            let ok = cache
                .judge(Some(me), cpt_adapter::Access::Read, &p, cwd)
                .is_ok_and(|(v, d)| v.path == p && same_scope(&v) && visible(&v) && d.allowed && d.agreement == expected_agreement);
            if !ok {
                skipped += 1;
                continue;
            }
        }
        if budget.bytes >= SCAN_BYTES || meta.len() > (SCAN_BYTES - budget.bytes) as u64 {
            truncated = true;
            break;
        }
        let Ok(file) = platform::open_in_place(&p) else {
            skipped += 1;
            continue;
        };
        let read = if file.metadata().is_ok_and(|m| m.is_file()) { Some(cpt_client::files::read_at_most(file, FILE_BYTES)) } else { None };
        let buf = match read {
            Some(Ok(buf)) => buf,
            // What was read of it still counts against the search's budget.
            Some(Err(e)) if cpt_client::files::too_large(&e).is_some() => {
                budget.bytes += FILE_BYTES as usize + 1;
                skipped += 1;
                continue;
            }
            _ => {
                skipped += 1;
                continue;
            }
        };
        budget.bytes += buf.len();
        if buf.contains(&0) {
            skipped += 1;
            continue;
        }
        let Ok(text) = std::str::from_utf8(&buf) else {
            skipped += 1;
            continue;
        };
        // Collect at most what the budget could still return: a file of
        // nothing but matches must not build a hit per line before the
        // egress check decides whether any of them may be shown.
        let mut found: Vec<Value> = Vec::new();
        let mut more = false;
        for (i, line) in text.lines().enumerate() {
            if found.len() >= budget.hits.max(1) {
                // One more matching line than can be returned: truncated.
                let hit = if prepared.ignore_case { line.to_lowercase().contains(&prepared.needle) } else { line.contains(&prepared.needle) };
                if hit {
                    more = true;
                    break;
                }
                continue;
            }
            let snippet = if prepared.ignore_case {
                let lower = line.to_lowercase();
                let Some(pos) = lower.find(&prepared.needle) else { continue };
                if lower.len() == line.len() && line.is_char_boundary(pos) {
                    let start = line[..pos].char_indices().rev().nth(79).map_or(0, |(i, _)| i);
                    line[start..].chars().take(360).collect::<String>()
                } else {
                    line.chars().take(360).collect::<String>()
                }
            } else {
                let Some(pos) = line.find(&prepared.needle) else { continue };
                let start = line[..pos].char_indices().rev().nth(79).map_or(0, |(i, _)| i);
                line[start..].chars().take(360).collect::<String>()
            };
            let in_compartment =
                label_dir.as_ref().and_then(|d| p.strip_prefix(d).ok()).map_or_else(|| rel.replace('\\', "/"), |r| r.to_string_lossy().replace('\\', "/"));
            found.push(json!({
                "path": rel.replace('\\', "/"),
                "read_path": relative_from(own_dir, &p),
                "compartment": top_compartment,
                "compartment_path": in_compartment,
                "line": i + 1,
                "text": snippet,
            }));
        }
        if found.is_empty() {
            continue;
        }
        // The file's own origins, not those of its neighbours, decide whether
        // any of its hits may be returned; a withheld file leaves no name,
        // snippet, or tag behind.
        let mut file_tags = agreed.clone();
        file_tags.extend(origin::of_content(root, &p, &audit::sha256_hex(&buf))?);
        file_tags.retain(|s| &s.owner != me);
        if !keep(&file_tags) {
            continue;
        }
        truncated |= more;
        let returned = hits.len();
        for hit in found {
            budget.result_bytes += hit.to_string().len();
            if budget.result_bytes > RESULT_BYTES || budget.hits == 0 {
                truncated = true;
                break;
            }
            budget.hits -= 1;
            hits.push(hit);
            if budget.hits == 0 {
                truncated = true;
                break;
            }
        }
        // A file whose hits did not fit was not shown, so it tags nothing.
        if hits.len() > returned {
            hit_tags.extend(file_tags);
        }
        if budget.answer_full() {
            break;
        }
    }
    let recorded = if explicit {
        let mut tags = scope_tags.clone();
        tags.extend(hit_tags.iter().cloned());
        tags
    } else {
        hit_tags.clone()
    };
    record(&recorded)?;
    Ok(Outcome { hits, truncated, skipped, hit_tags, scope_tags })
}
