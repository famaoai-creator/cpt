//! Updates installed by rule: a new build of cpt itself, of a kit's programs, or of any
//! program cpt runs, put in place once its provenance holds, checked, and put back by itself
//! when a check fails. One way for every kind: the target is a file or a folder.
//!
//! The person declares each in `<config>/updates.toml`, a governed file only the person
//! accepts (it says what is installed and what the checks are):
//!
//! ```toml
//! [update.cpt]
//! target = "/opt/cpt/bin/cpt"                    # absolute: a file or a folder
//! provenance = ["/opt/cpt/libexec/candidate"]    # answers cpt.update-candidate/1 (its name last)
//! provenance_sha256 = "..."                      # the program's pin
//! base = "main"                                  # the base branch the build's commit is on
//! wait = "30m"                                   # at least this long after the merge (default 0s)
//! compartment = "ops"                            # whose queue hears of a put-back or a request
//! start = ["{target}", "--version"]              # the new one starts
//! settings = ["{target}", "autonomy", "verify"]  # it reads the operator's settings (optional)
//! self_test = ["{target}/bin/self-test"]         # a short self-test (optional)
//! rehearse = ["{target}", "matter", "preview"]   # what it would do next (optional)
//! watch = "30m"                                  # its loops are watched this long (optional)
//! ```
//!
//! `cpt update run <name>`, by the person or by a live `update` rule that names the update in
//! `what` (no other rule takes it), installs the build the provenance program names when:
//! its commit is on `base` and its required checks all passed, it was merged `wait` ago at
//! least, and no later commit marks it bad (a revert, or a hold the operator names; the
//! program says which). The build is copied beside the target (for a target among the
//! operator's files, a kit's, into the state folder), compared with the sha256 the provenance
//! gave, and swapped in place between the loops' runs, under every loop's lock; the one before
//! stays as `<target>.previous`. A loop that runs nothing but this update (`cpt update run
//! <name>`) is the one not waited for: its run is the update. Run from any other loop, the
//! update waits for that loop's lock, so it never goes in while that loop's run is going.
//! Then the checks run with the operator's settings; one that fails puts the previous one
//! back, holds `update:<name>` and tells the person once. Every install and put-back is a row
//! of the audit log: who, from, to, why.
//!
//! With `rehearse`, both versions are asked before the swap what they would do next
//! ([`rehearse`]): what only the new one would do is the person's to take in. With `watch`,
//! the run that installed it stays until the loops ran well on the new one, and puts the
//! previous one back when they do not, or when cpt puts a new hold ([`watch`]).
//!
//! What a rule never installs: a changed or new self-test inside the target (what the checks
//! are) stays as it was (a new one is not run yet), and the person is asked once, with the
//! difference; the person's own run installs it. A target among the files that declare
//! limits or grants, or the rules, is refused when the file is read.

use crate::label::CompartmentId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub mod rehearse;
pub mod watch;

pub const FILE: &str = "updates.toml";
/// What the provenance program answers.
pub const CANDIDATE_SCHEMA: &str = "cpt.update-candidate/1";
/// Where updates keep their locks (`<state>/updates/`).
const DIR: &str = "updates";
/// The longest a check or the provenance program may take.
const SECONDS: u64 = 120;
/// The largest answer of the provenance program.
const MAX_ANSWER: usize = 64 << 10;
const MAX_CONFIG: u64 = 1 << 20;
const MAX_SELF_TEST: u64 = 16 << 20;
/// The largest build copied.
const MAX_BYTES: u64 = 2 << 30;
/// The most files a folder build has.
const MAX_FILES: usize = 20_000;
/// The longest watch: the run that installed the build stays that long.
const MAX_WATCH: i64 = 24 * 3600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Update {
    pub name: String,
    pub target: PathBuf,
    pub provenance: Vec<String>,
    pub provenance_sha256: String,
    pub base: String,
    /// Seconds after the merge, at least.
    pub wait: i64,
    pub compartment: CompartmentId,
    pub start: Vec<String>,
    pub settings: Vec<String>,
    pub self_test: Vec<String>,
    /// Answers what the version would do next ([`rehearse`]); empty: not asked.
    pub rehearse: Vec<String>,
    /// Seconds its loops are watched after it is in ([`watch`]); 0: not watched.
    pub watch: i64,
    /// The target's path among the operator's governed files (in the config folder), if it
    /// is one of them (a kit's programs, `kits/<name>`).
    pub governed: Option<String>,
}

impl Update {
    /// The hold scopes that stop it (besides `all` and `decision:update`).
    pub fn scopes(&self) -> Vec<String> {
        vec![format!("update:{}", self.name), "decision:update".into()]
    }

    /// Where the build waits (`next`), the one before stays (`previous`), a failed one goes
    /// (`failed`): beside the target, or for a governed target in the state folder, so that
    /// no copy of it lies among the operator's files.
    fn aside(&self, state: &Path, word: &str) -> PathBuf {
        match &self.governed {
            Some(_) => state.join(DIR).join(format!("{}.{word}", self.name)),
            None => self.target.with_file_name(format!("{}.{word}", self.target.file_name().map(|n| n.to_string_lossy()).unwrap_or_default())),
        }
    }

    /// The loops that run nothing but this update (`cpt update run <name>`): such a run is the
    /// update itself, so its own lock is not waited for; every other loop's is.
    fn own_loops(&self, loops: &[crate::loops::Loop]) -> Vec<String> {
        loops.iter().filter(|l| l.args.len() == 3 && l.args[..2] == ["update", "run"] && l.args[2] == self.name).map(|l| l.name.clone()).collect()
    }

    /// The self-test's program inside the target (`{target}/<rel>`), if it is there.
    fn self_test_inside(&self) -> Option<&str> {
        self.self_test.first().and_then(|p| p.strip_prefix("{target}/"))
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    target: PathBuf,
    provenance: Vec<String>,
    provenance_sha256: String,
    base: String,
    #[serde(default)]
    wait: Option<String>,
    compartment: String,
    start: Vec<String>,
    #[serde(default)]
    settings: Vec<String>,
    #[serde(default)]
    self_test: Vec<String>,
    #[serde(default)]
    rehearse: Vec<String>,
    #[serde(default)]
    watch: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdatesFile {
    #[serde(default)]
    update: BTreeMap<String, Raw>,
}

/// The updates of `<config>/updates.toml` (none if there is no file).
pub fn read(config: &Path) -> Result<Vec<Update>, String> {
    let p = config.join(FILE);
    let text = match cpt_client::files::read_text_at_most(&p, MAX_CONFIG) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read update settings: {e}")),
    };
    parse(&text, config).map_err(|e| format!("{}: {e}", p.display()))
}

/// Whether `rel` (relative to the config folder) is one of the files a rule never installs:
/// what declares limits or grants, the rules, and the updates' own declaration.
fn persons(rel: &str) -> bool {
    let own = [crate::autonomy::POLICY_FILE, crate::autonomy::CEDAR_FILE, FILE];
    crate::ext::PERSONS_TO_ACCEPT.iter().chain(own.iter()).any(|p| match p.strip_suffix('/') {
        Some(dir) => rel == dir || rel.starts_with(&format!("{dir}/")) || dir.starts_with(&format!("{rel}/")),
        None => rel == *p || p.starts_with(&format!("{rel}/")),
    })
}

fn resolve_no_links(p: &Path) -> Result<PathBuf, String> {
    let mut cur = PathBuf::new();
    let mut tail = Vec::new();
    let mut hit_missing = false;
    for c in p.components() {
        if hit_missing {
            tail.push(c);
            continue;
        }
        cur.push(c);
        match fs::symlink_metadata(&cur) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                cur.pop();
                tail.push(c);
                hit_missing = true;
            }
            Err(e) => return Err(format!("{}: {e}", cur.display())),
        }
    }
    let mut base = cur.canonicalize().unwrap_or(cur);
    for t in tail {
        base.push(t);
    }
    Ok(base)
}

pub fn parse(text: &str, config: &Path) -> Result<Vec<Update>, String> {
    let f: UpdatesFile = toml::from_str(text).map_err(|e| e.to_string())?;
    let config_real = resolve_no_links(config)?;
    let case_insensitive = crate::platform::Facts::host().case_insensitive_paths;
    let fold = |p: &Path| -> String {
        let s = p.to_string_lossy().replace('\\', "/");
        if case_insensitive {
            s.to_ascii_lowercase()
        } else {
            s
        }
    };
    let config_key = fold(&config_real);
    let mut out = Vec::new();
    for (name, r) in f.update {
        let bad = |what: &str| format!("update {name}: {what}");
        if !crate::name::ok(&name) {
            return Err(bad("a name is lowercase letters, digits, '-' and '_', a letter or digit first, at most 63"));
        }
        let plain = r.target.components().all(|c| matches!(c, Component::RootDir | Component::Prefix(_) | Component::Normal(_)));
        if !r.target.is_absolute() || !plain || r.target.file_name().is_none() {
            return Err(bad("target is an absolute path to a file or a folder, without '..'"));
        }
        if fs::symlink_metadata(&r.target).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(bad("target is a link: cpt replaces a file or a folder itself"));
        }
        let target_real = resolve_no_links(&r.target).map_err(|e| bad(&e))?;
        let target_key = fold(&target_real);
        if config_real.starts_with(&target_real) || config_key.starts_with(&format!("{target_key}/")) {
            return Err(bad("target holds the operator's config folder: the person installs it"));
        }
        let governed = target_real
            .strip_prefix(&config_real)
            .ok()
            .or_else(|| target_key.strip_prefix(&format!("{config_key}/")).map(Path::new))
            .map(|rel| rel.to_string_lossy().replace('\\', "/"));
        if let Some(rel) = &governed {
            if rel.is_empty() || persons(rel) {
                return Err(bad(&format!("target {rel:?} is or holds what declares limits or grants, or the rules: the person installs it (cpt ext accept)")));
            }
        }
        if r.provenance.first().is_none_or(|p| !Path::new(p).is_absolute()) {
            return Err(bad("provenance starts with the program's absolute path"));
        }
        let provenance_sha256 = cpt_client::sha256_pin(&r.provenance_sha256).ok_or_else(|| bad("provenance_sha256 pins the program (64 hex digits)"))?;
        if !crate::name::word_ok(&r.base, 255) {
            return Err(bad("base names the base branch (one word)"));
        }
        let wait = match &r.wait {
            None => 0,
            Some(w) => crate::intake::duration(w).map_err(|e| bad(&format!("wait: {e}")))?,
        };
        let watch = match &r.watch {
            None => 0,
            Some(w) => {
                let s = crate::intake::duration(w).map_err(|e| bad(&format!("watch: {e}")))?;
                if !(1..=MAX_WATCH).contains(&s) {
                    return Err(bad(&format!("watch is from 1s to {}h", MAX_WATCH / 3600)));
                }
                s
            }
        };
        let compartment = CompartmentId::new(&r.compartment).map_err(|e| bad(&e.to_string()))?;
        for (what, argv, needed) in
            [("start", &r.start, true), ("settings", &r.settings, false), ("self_test", &r.self_test, false), ("rehearse", &r.rehearse, false)]
        {
            if needed && argv.is_empty() {
                return Err(bad(&format!("{what} = [\"{{target}}\", ...]: how the new one is seen to start")));
            }
            if let Some(p) = argv.first() {
                if !(p.starts_with("{target}") || Path::new(p).is_absolute()) {
                    return Err(bad(&format!("{what} starts with {{target}} or a program's absolute path")));
                }
                if p.strip_prefix("{target}/").is_some_and(|rel| !Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)))) {
                    return Err(bad(&format!("{what}: a path inside the target, without '..'")));
                }
            }
        }
        out.push(Update {
            name,
            target: r.target,
            provenance: r.provenance,
            provenance_sha256,
            base: r.base,
            wait,
            compartment,
            start: r.start,
            settings: r.settings,
            self_test: r.self_test,
            rehearse: r.rehearse,
            watch,
            governed,
        });
    }
    Ok(out)
}

/// A build the provenance program names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    /// Where the build is (a file or a folder, as the target).
    pub path: PathBuf,
    /// Its sha256 ([`digest`]): what is installed is this, or nothing.
    pub sha256: String,
    pub commit: String,
    pub base: String,
    /// Every required check of its commit passed.
    pub checks_passed: bool,
    /// When its commit was merged into the base (unix seconds).
    pub merged_at: i64,
    /// Why a later commit marks it bad (a revert, a hold the operator names), if one does.
    pub bad: Option<String>,
}

/// Read the provenance program's answer (`cpt.update-candidate/1`).
pub fn parse_candidate(bytes: &[u8]) -> Result<Candidate, String> {
    if bytes.len() > MAX_ANSWER {
        return Err(format!("the provenance's answer is larger than {} KiB", MAX_ANSWER >> 10));
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("the provenance did not answer {CANDIDATE_SCHEMA}: {e}"))?;
    if v["schema"] != CANDIDATE_SCHEMA {
        return Err(format!("the provenance answered schema {}, not {CANDIDATE_SCHEMA}", v["schema"]));
    }
    let text = |k: &str, max: usize| -> Result<String, String> {
        v[k].as_str()
            .filter(|s| crate::name::word_ok(s, max))
            .map(str::to_owned)
            .ok_or_else(|| format!("the provenance's {k} is one word of at most {max} bytes"))
    };
    let path = PathBuf::from(v["candidate"].as_str().unwrap_or_default());
    if !path.is_absolute() {
        return Err("the provenance's candidate is the build's absolute path".into());
    }
    let sha256 =
        v["sha256"].as_str().filter(|s| cpt_client::is_sha256(s)).ok_or("the provenance's sha256 is the build's (64 lowercase hex digits)")?.to_owned();
    let bad = match &v["bad"] {
        Value::Null => None,
        Value::String(s) if crate::name::line_ok(s, 500) => Some(s.clone()),
        _ => return Err("the provenance's bad is null or one line saying why".into()),
    };
    Ok(Candidate {
        path,
        sha256,
        commit: text("commit", 128)?,
        base: text("base", 255)?,
        checks_passed: v["checks_passed"].as_bool().ok_or("the provenance's checks_passed is true or false")?,
        merged_at: v["merged_at"].as_i64().ok_or("the provenance's merged_at is unix seconds")?,
        bad,
    })
}

/// Run the update's provenance program (pinned, a cleared environment, its name last) and
/// read the build it names.
pub fn candidate(u: &Update) -> Result<Candidate, String> {
    let (mut c, _pinned) = cpt_client::pinned::pinned_command(&u.provenance[0], &u.provenance_sha256)?;
    c.args(&u.provenance[1..]).arg(&u.name);
    crate::ext::program_env(&mut c);
    let o = crate::runtime::output_within(c, std::time::Duration::from_secs(SECONDS))?;
    if !o.status.success() {
        return Err(format!("the provenance of {} failed ({}): {}", u.name, o.status, cpt_client::clip(String::from_utf8_lossy(&o.stderr).trim(), 300)));
    }
    parse_candidate(&o.stdout)
}

/// Why the build may not be installed yet, if it may not: another base, a check that did not
/// pass, too soon after the merge, a later commit marking it bad.
pub fn eligible(u: &Update, c: &Candidate, now: i64) -> Result<(), String> {
    if c.base != u.base {
        return Err(format!("{} was built from {}, not the configured base {}", c.commit, c.base, u.base));
    }
    if !c.checks_passed {
        return Err(format!("not every required check of {} passed", c.commit));
    }
    if now.saturating_sub(c.merged_at) < u.wait {
        return Err(format!("{} was merged {}s ago; the update waits {}s", c.commit, now.saturating_sub(c.merged_at).max(0), u.wait));
    }
    if let Some(why) = &c.bad {
        return Err(format!("a later commit marks {} bad: {why}", c.commit));
    }
    Ok(())
}

/// The files of `path` and their sha256, by their path inside it (a file: `""`). Nothing
/// there: none. A link is refused.
fn contents(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let Ok(m) = fs::symlink_metadata(path) else { return Ok(out) };
    if m.file_type().is_symlink() {
        return Err(format!("{} is a link: cpt replaces a file or a folder itself", path.display()));
    }
    if m.is_file() {
        out.insert(String::new(), crate::runtime::sha256_file(path)?);
        return Ok(out);
    }
    let mut todo = vec![(path.to_path_buf(), String::new())];
    while let Some((d, rel)) = todo.pop() {
        for e in fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?.flatten() {
            let p = e.path();
            let t = e.file_type().map_err(|e| format!("{}: {e}", p.display()))?;
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if t.is_symlink() {
                return Err(format!("{} is a link inside the build: cpt copies files only", p.display()));
            } else if t.is_dir() {
                todo.push((p, r));
            } else if t.is_file() {
                out.insert(r, crate::runtime::sha256_file(&p)?);
            }
            if out.len() > MAX_FILES {
                return Err(format!("{}: more than {MAX_FILES} files", path.display()));
            }
        }
    }
    Ok(out)
}

/// The sha256 of what is at `path` (none: nothing is): a file's own; a folder's, of the
/// lines `<rel>\0<sha256>\n` of its files in order (`rel` inside the folder).
pub fn digest(path: &Path) -> Result<Option<String>, String> {
    let files = contents(path)?;
    if files.is_empty() && !path.exists() {
        return Ok(None);
    }
    if path.is_file() {
        return Ok(files.into_values().next());
    }
    let mut hashed = Vec::new();
    for (rel, sha) in &files {
        hashed.extend_from_slice(rel.as_bytes());
        hashed.push(0);
        hashed.extend_from_slice(sha.as_bytes());
        hashed.push(b'\n');
    }
    Ok(Some(crate::audit::sha256_hex(&hashed)))
}

/// What an update changes, as `cpt ext status` shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diff {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

impl Diff {
    fn of(was: &BTreeMap<String, String>, now: &BTreeMap<String, String>, shown: impl Fn(&str) -> String) -> Diff {
        Diff {
            added: now.keys().filter(|k| !was.contains_key(*k)).map(|k| shown(k)).collect(),
            changed: now.iter().filter(|(k, h)| was.get(*k).is_some_and(|w| w != *h)).map(|(k, _)| shown(k)).collect(),
            removed: was.keys().filter(|k| !now.contains_key(*k)).map(|k| shown(k)).collect(),
        }
    }

    fn is_empty(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }
}

fn remove_any(p: &Path) -> Result<(), String> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(p).map_err(|e| format!("{}: {e}", p.display())),
        Ok(_) => fs::remove_file(p).map_err(|e| format!("{}: {e}", p.display())),
        Err(_) => Ok(()),
    }
}

/// Copy the build `src` (a file or a folder of files, modes kept) to the new `dst`.
fn copy_any(src: &Path, dst: &Path) -> Result<(), String> {
    let mut total = 0u64;
    let mut files = 0usize;
    let mut todo = vec![(src.to_path_buf(), dst.to_path_buf())];
    while let Some((s, d)) = todo.pop() {
        let m = fs::symlink_metadata(&s).map_err(|e| format!("{}: {e}", s.display()))?;
        if m.file_type().is_symlink() {
            return Err(format!("{} is a link: cpt copies files only", s.display()));
        }
        if m.is_dir() {
            fs::create_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
            for e in fs::read_dir(&s).map_err(|e| format!("{}: {e}", s.display()))?.flatten() {
                todo.push((e.path(), d.join(e.file_name())));
            }
        } else if m.is_file() {
            files += 1;
            if files > MAX_FILES {
                return Err(format!("{}: a build has at most {MAX_FILES} files", src.display()));
            }
            total += m.len();
            if total > MAX_BYTES {
                return Err(format!("{}: a build is at most {} GiB", src.display(), MAX_BYTES >> 30));
            }
            fs::copy(&s, &d).map_err(|e| format!("{} to {}: {e}", s.display(), d.display()))?;
        } else {
            return Err(format!("{} is not a regular file", s.display()));
        }
    }
    Ok(())
}

/// Move `src` to `dst`: a rename, or where they lie on different disks (the state folder and
/// the config folder), a copy and a removal.
fn move_any(src: &Path, dst: &Path) -> Result<(), String> {
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    remove_any(dst)?;
    copy_any(src, dst).map_err(|e| format!("{} to {}: {e}", src.display(), dst.display()))?;
    remove_any(src)
}

/// Put `next` in place of `target`, keeping the one there as `previous`.
fn swap(target: &Path, next: &Path, previous: &Path) -> Result<(), String> {
    remove_any(previous)?;
    let had = fs::symlink_metadata(target).is_ok();
    if had {
        move_any(target, previous)?;
    }
    if let Err(e) = move_any(next, target) {
        if had {
            let _ = move_any(previous, target);
        }
        return Err(e);
    }
    Ok(())
}

/// Put `previous` back in place of `target`; the one that failed is kept as `failed`.
fn put_back(target: &Path, previous: &Path, failed: &Path) -> Result<(), String> {
    remove_any(failed)?;
    move_any(target, failed)?;
    if fs::symlink_metadata(previous).is_ok() {
        move_any(previous, target)?;
    }
    Ok(())
}

/// One check: `argv` with `{target}` the version at `at`, in a cleared environment with the
/// operator's config and state, in the tree. Its output when it exits 0.
fn run_check(argv: &[String], at: &Path, root: &Path, config: &Path, state: &Path) -> Result<Vec<u8>, String> {
    let argv: Vec<String> = argv.iter().map(|a| a.replace("{target}", &at.to_string_lossy())).collect();
    let mut c = std::process::Command::new(cpt_client::platform::program_on_path(&argv[0])?);
    c.args(&argv[1..]);
    crate::ext::program_env(&mut c);
    c.env("CPT_CONFIG_DIR", config).env("CPT_STATE_DIR", state).current_dir(root);
    let o = crate::runtime::output_within(c, std::time::Duration::from_secs(SECONDS)).map_err(|e| format!("{} did not run: {e}", argv[0]))?;
    if !o.status.success() {
        let said = String::from_utf8_lossy(if o.stderr.is_empty() { &o.stdout } else { &o.stderr }).trim().to_owned();
        return Err(format!("{} exited {}: {}", argv.join(" "), o.status.code().unwrap_or(-1), cpt_client::clip(&said, 300)));
    }
    Ok(o.stdout)
}

/// The rules the new one drops that the current policy keeps: what `settings` answered as
/// `dropped` (`cpt autonomy verify`), less what is dropped now.
fn newly_dropped(answer: &[u8], config: &Path) -> Result<Vec<String>, String> {
    #[derive(Deserialize)]
    struct Verification {
        ok: bool,
        dropped: Vec<Dropped>,
    }
    #[derive(Deserialize)]
    struct Dropped {
        id: String,
    }
    let v: Verification = serde_json::from_slice(answer).map_err(|e| format!("settings must report ok and dropped as JSON: {e}"))?;
    if !v.ok {
        return Err("settings reported ok=false".into());
    }
    let now = crate::autonomy::load(config)?.dropped;
    Ok(v.dropped.into_iter().map(|d| d.id).filter(|id| !now.iter().any(|n| n["id"] == *id)).collect())
}

/// The checks, in order: it starts, it reads the operator's settings (no rule dropped), its
/// self-test (`self_test`: there is one to run; a rule does not run a self-test the person
/// has not taken in yet). The first that fails, and why.
fn checks(u: &Update, root: &Path, config: &Path, state: &Path, self_test: bool) -> Result<(), (&'static str, String)> {
    run_check(&u.start, &u.target, root, config, state).map_err(|e| ("start", e))?;
    if !u.settings.is_empty() {
        let out = run_check(&u.settings, &u.target, root, config, state).map_err(|e| ("settings", e))?;
        let dropped = newly_dropped(&out, config).map_err(|e| ("settings", e))?;
        if !dropped.is_empty() {
            return Err(("settings", format!("the new one drops rule(s) {} of the operator's policy", dropped.join(", "))));
        }
    }
    if self_test && !u.self_test.is_empty() {
        run_check(&u.self_test, &u.target, root, config, state).map_err(|e| ("self-test", e))?;
    }
    Ok(())
}

/// What a rule kept back of a build.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HeldBack {
    /// The self-test's path inside the target.
    path: String,
    /// Its difference, for the person ([`difference`]).
    difference: String,
    /// The target has a self-test now (the one kept); none: there is none to run yet.
    had: bool,
}

/// What only the person installs, kept in `next` as it is now: a changed or new self-test
/// inside the target (what the checks are).
fn hold_back(u: &Update, next: &Path) -> Result<Option<HeldBack>, String> {
    let Some(rel) = u.self_test_inside() else { return Ok(None) };
    let (now, new) = (u.target.join(rel), next.join(rel));
    // Only absence means there is no self-test. Unreadable checks must
    // stop the swap before either version is installed.
    let read = |file: &Path| match cpt_client::files::read_file_at_most(file, MAX_SELF_TEST) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot compare self-tests: {e}")),
    };
    let (was, will) = (read(&now)?, read(&new)?);
    if was == will {
        return Ok(None);
    }
    remove_any(&new)?;
    if was.is_some() {
        fs::copy(&now, &new).map_err(|e| format!("{}: {e}", new.display()))?;
    }
    Ok(Some(HeldBack { path: rel.to_owned(), difference: difference(was.as_deref(), will.as_deref()), had: was.is_some() }))
}

/// The longest a difference shown to the person is (characters), and the most lines of a
/// version it is worked out on.
const DIFF_CHARS: usize = 1200;
const DIFF_LINES: usize = 400;

/// The difference of two versions of a file (none: no file), for a person to read: the lines
/// taken out (`- `) and put in (`+ `), cut to [`DIFF_CHARS`]; a file that is not text, or
/// longer than [`DIFF_LINES`], by its size and sha256.
pub fn difference(was: Option<&[u8]>, now: Option<&[u8]>) -> String {
    let said = |b: Option<&[u8]>| b.map(|b| format!("{} bytes, sha256 {}", b.len(), crate::audit::sha256_hex(b))).unwrap_or_else(|| "no file".into());
    fn lines(b: Option<&[u8]>) -> Option<Vec<&str>> {
        match b {
            None => Some(Vec::new()),
            Some(b) => std::str::from_utf8(b).ok().map(|t| t.lines().collect()),
        }
    }
    let (Some(a), Some(b)) = (lines(was), lines(now)) else { return format!("not text: {} -> {}", said(was), said(now)) };
    if a.len() > DIFF_LINES || b.len() > DIFF_LINES {
        return format!("{} -> {}", said(was), said(now));
    }
    // The longest common subsequence from each pair of positions to the ends.
    let mut common = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i][j] = if a[i] == b[j] { common[i + 1][j + 1] + 1 } else { common[i + 1][j].max(common[i][j + 1]) };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, String::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            (i, j) = (i + 1, j + 1);
        } else if i < a.len() && (j == b.len() || common[i + 1][j] >= common[i][j + 1]) {
            out.push_str(&format!("- {}\n", a[i]));
            i += 1;
        } else {
            out.push_str(&format!("+ {}\n", b[j]));
            j += 1;
        }
    }
    cpt_client::clip(out.trim_end(), DIFF_CHARS)
}

fn asked_path(state: &Path, name: &str) -> PathBuf {
    state.join(DIR).join(format!("{name}.asked"))
}

/// After the build's sha256 in the asked file: the build is not in at all.
const NOT_IN: &str = " not-installed";

/// Whether build `c` of `u` waits for the person, who was asked, and if so whether a rule
/// took it in but for that (`true`) or not at all: a rule's next run finds nothing more to do
/// (and takes no loop's lock for it).
pub fn waits_for_person(state: &Path, u: &Update, c: &Candidate) -> Option<bool> {
    let asked = cpt_client::files::read_text_at_most(&asked_path(state, &u.name), 128).ok()?;
    let rest = asked.strip_prefix(c.sha256.as_str())?;
    (rest.is_empty() || rest == NOT_IN).then_some(rest.is_empty())
}

/// The run's lock (`None`: another run of the same update is going).
fn lock(state: &Path, name: &str) -> Result<Option<crate::platform::Locked>, String> {
    let d = state.join(DIR);
    crate::platform::create_private_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    crate::platform::try_lock_file(&d.join(format!("{name}.lock")))
}

/// What `cpt update list` shows of one update.
pub fn status(state: &Path, u: &Update) -> Value {
    let held = crate::autonomy::held(state, &u.scopes()).ok().flatten();
    json!({ "name": u.name, "target": u.target, "base": u.base, "wait_seconds": u.wait, "sha256": digest(&u.target).ok().flatten(),
            "previous": u.aside(state, "previous").exists(), "watching": watch::pending(state, &u.name), "held": held.map(|h| json!({ "scope": h.scope, "reason": h.reason })) })
}

/// Install build `c` of `u`, decided by `by` (`rule`: a rule decided), between the loops' runs:
/// every loop's lock is taken, or nothing is done. Only a loop that runs nothing but this
/// update (`cpt update run <name>`) is not waited for: its run is this one. Checked after;
/// put back, held and told when a check fails. Recorded either way.
pub fn install(root: &Path, config: &Path, state: &Path, u: &Update, c: &Candidate, by: &str, rule: bool) -> Result<Value, String> {
    let Some(_one) = lock(state, &u.name)? else {
        return Ok(json!({ "name": u.name, "deferred": "another run of this update is going" }));
    };
    let loops = crate::loops::read(config)?;
    let Some(_loops) = crate::loops::lock_all(state, &loops, &u.own_loops(&loops))? else {
        return Ok(json!({ "name": u.name, "deferred": "a loop is running: no loop runs half old and half new; the next run tries again" }));
    };
    // Read again under the locks: a hold placed since stops it.
    if let Some(h) = crate::autonomy::held(state, &u.scopes())? {
        return Ok(json!({ "name": u.name, "skipped": format!("held: {} ({})", h.scope, h.reason) }));
    }
    let place = u.governed.clone();
    if let Some(rel) = &place {
        // A change of the person's to these files waits for the person; the rule does not
        // take it in with its own.
        let pending: Vec<String> = crate::ext::files(config, state)
            .into_iter()
            .filter(|f| f["state"] != "accepted" && f["state"] != "absent")
            .filter_map(|f| f["file"].as_str().map(str::to_owned))
            .filter(|f| f == rel || f.starts_with(&format!("{rel}/")))
            .collect();
        if !pending.is_empty() {
            return Err(format!("{} changed since the person accepted it ({}): cpt ext accept first", rel, pending.join(", ")));
        }
    }
    let (next, previous, failed) = (u.aside(state, "next"), u.aside(state, "previous"), u.aside(state, "failed"));
    remove_any(&next)?;
    copy_any(&c.path, &next)?;
    match digest(&next)? {
        Some(h) if h == c.sha256 => {}
        h => {
            remove_any(&next)?;
            return Err(format!("{} is not the build its provenance named (sha256 {}, named {})", c.path.display(), h.unwrap_or_default(), c.sha256));
        }
    }
    let kept = if rule { hold_back(u, &next)? } else { None };
    let held_back: Vec<String> = kept.iter().map(|k| k.path.clone()).collect();
    // Shown as the operator's files are (`kits/<name>/<file>`), else by the target's name.
    let top = place.clone().unwrap_or_else(|| u.target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let shown = |k: &str| if k.is_empty() { top.clone() } else { format!("{top}/{k}") };
    let diff = Diff::of(&contents(&u.target)?, &contents(&next)?, shown);
    let now = crate::clock::now_unix();
    // One request, with what it is about; noted so that the rule's next run finds it done.
    let ask = |subject: String, title: String, word: &str| -> Result<Option<String>, String> {
        let asked = crate::queue::inform_once(root, state, &u.compartment, &format!("update:{}:{subject}", u.name), &title, now)?;
        fs::write(asked_path(state, &u.name), format!("{}{word}", c.sha256)).map_err(|e| format!("{}: {e}", asked_path(state, &u.name).display()))?;
        Ok(asked)
    };
    let request = || -> Result<Option<String>, String> {
        let Some(k) = &kept else { return Ok(None) };
        let title = format!(
            "update {}: {} of {} changes what the checks are and waits for you; the rest went in by the rule. Install it at the terminal: cpt update run {}. The difference:\n{}",
            u.name, k.path, c.commit, u.name, k.difference
        );
        ask(format!("request:{}", c.sha256), title, "")
    };
    if diff.is_empty() {
        remove_any(&next)?;
        let asked = request()?;
        return Ok(json!({ "name": u.name, "current": true, "held_back": held_back, "asked": asked }));
    }
    let mut install = Install {
        sha256: c.sha256.clone(),
        commit: c.commit.clone(),
        base: c.base.clone(),
        merged_at: c.merged_at,
        by: by.into(),
        from: digest(&u.target)?,
        to: digest(&next)?,
        diff,
        held_back,
    };
    // Before anything is in place: what only the new one would do next.
    let foreseen = match rehearse::rehearse(u, &next, root, config, state) {
        Ok(f) => f,
        Err(error) => {
            remove_any(&next)?;
            install.to = install.from.clone();
            return install.failed(root, state, u, "rehearse", &error, false);
        }
    };
    if rule && !foreseen.items.is_empty() {
        remove_any(&next)?;
        let title = format!(
            "update {}: {} is not installed. In its next round it would do {} thing(s) the version in place would not:\n{}\nIf that is right, install it at the terminal: cpt update run {}",
            u.name,
            c.commit,
            foreseen.items.len(),
            foreseen.told(state, &u.name)?,
            u.name
        );
        let asked = ask(format!("foreseen:{}", foreseen.digest()), title, NOT_IN)?;
        return Ok(json!({ "name": u.name, "waits_for_person": true, "commit": c.commit, "foreseen": foreseen, "asked": asked }));
    }
    if u.watch > 0 {
        watch::Watched::begin(u, state, &loops, install.clone(), &foreseen.items, now)?;
    }
    swap(&u.target, &next, &previous)?;
    // A self-test the target had none of before waits for the person: there is none to run.
    let self_test = kept.as_ref().is_none_or(|k| k.had);
    if let Err((check, error)) = checks(u, root, config, state, self_test) {
        put_back(&u.target, &previous, &failed)?;
        watch::forget(state, &u.name)?;
        return install.failed(root, state, u, check, &error, true);
    }
    // The governed files it changed stand as the decider accepted them, nothing else.
    if let Some(rel) = &place {
        crate::ext::accept_under(Some(root), config, state, rel, by, &format!("update:{}", u.name))?;
    }
    let why = json!(format!("{} on {}, its required checks passed, merged at {}", c.commit, c.base, crate::clock::rfc3339(c.merged_at)));
    crate::audit::append(root, &install.row(u, "update-installed", why))?;
    let mut v = install.installed(u);
    v["asked"] = json!(request()?);
    if !foreseen.items.is_empty() {
        v["foreseen"] = json!(foreseen);
    }
    Ok(v)
}

/// A build as it went in, or was to: what its rows of the audit log and its answers say.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Install {
    /// The build's, as its provenance named it.
    sha256: String,
    commit: String,
    base: String,
    merged_at: i64,
    by: String,
    from: Option<String>,
    to: Option<String>,
    diff: Diff,
    held_back: Vec<String>,
}

impl Install {
    fn row(&self, u: &Update, event: &str, why: Value) -> Value {
        json!({ "tool": "cpt update", "access": "update", "event": event, "name": u.name, "target": u.target, "by": self.by,
                "from_sha256": self.from, "to_sha256": self.to, "commit": self.commit, "base": self.base, "merged_at": self.merged_at,
                "added": self.diff.added, "changed": self.diff.changed, "removed": self.diff.removed, "held_back": self.held_back, "why": why })
    }

    fn installed(&self, u: &Update) -> Value {
        json!({ "name": u.name, "installed": true, "by": self.by, "from_sha256": self.from, "to_sha256": self.to, "commit": self.commit,
                "added": self.diff.added, "changed": self.diff.changed, "removed": self.diff.removed, "held_back": self.held_back })
    }

    /// `check` failed: recorded, further updates held, the person told once. `was_in`: it was
    /// in place and was put back; else it never went in.
    fn failed(&self, root: &Path, state: &Path, u: &Update, check: &str, error: &str, was_in: bool) -> Result<Value, String> {
        let reason = format!("{check} check of {} failed: {}", self.commit, cpt_client::clip(error, 300));
        crate::audit::append(root, &self.row(u, "update-put-back", json!({ "check": check, "error": error })))?;
        crate::autonomy::hold(root, state, &format!("update:{}", u.name), &reason, "cpt")?;
        let done = if was_in { "was put back by itself" } else { "was not installed" };
        let title = format!("update {} {done}: {reason}. Further updates of it are held (cpt unhold update:{})", u.name, u.name);
        let subject = format!("update:{}:put-back:{}", u.name, self.sha256);
        let told = crate::queue::inform_once(root, state, &u.compartment, &subject, &title, crate::clock::now_unix())?;
        Ok(json!({ "name": u.name, "put_back": true, "check": check, "error": error, "by": self.by, "from_sha256": self.from, "to_sha256": self.to,
                   "commit": self.commit, "held": format!("update:{}", u.name), "told": told }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIN: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    // Rooted paths in the fixtures need a drive on Windows. Keep relative
    // paths relative so the rejection cases still exercise the parser.
    fn path(name: &str) -> String {
        if name.starts_with('/') && !Path::new(name).is_absolute() {
            format!("C:{name}")
        } else {
            name.to_owned()
        }
    }

    fn one(target: &str) -> String {
        let target = path(target);
        let provenance = path("/opt/p");
        format!(
            "[update.cpt]\ntarget = \"{target}\"\nprovenance = [\"{provenance}\"]\nprovenance_sha256 = \"{PIN}\"\nbase = \"main\"\ncompartment = \"ops\"\nstart = [\"{{target}}\", \"--version\"]\n"
        )
    }

    #[test]
    fn oversized_update_files_are_refused_before_installing() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path();
        fs::File::create(config.join(FILE)).unwrap().set_len(MAX_CONFIG + 1).unwrap();
        assert!(read(config).unwrap_err().contains(FILE));
        let mut u = parse(&one("/opt/cpt"), config).unwrap().remove(0);
        u.target = config.join("installed");
        u.self_test = vec!["{target}/check".into()];
        fs::File::create(config.join("check")).unwrap().set_len(MAX_SELF_TEST + 1).unwrap();
        assert!(hold_back(&u, config).unwrap_err().contains("cannot compare self-tests"));
    }

    #[test]
    fn an_update_is_read_with_its_defaults_and_refused_when_unclear_or_the_persons() {
        let config = PathBuf::from(path("/c"));
        let config = config.as_path();
        let u = &parse(&one("/opt/cpt"), config).unwrap()[0];
        assert_eq!((u.wait, u.scopes()), (0, vec!["update:cpt".to_owned(), "decision:update".to_owned()]));
        assert!(parse(&one("/c/kits/factory"), config).is_ok(), "a kit's programs go in by rule");
        for bad in [
            one("opt/cpt"),
            one("/opt/../cpt"),
            one("/c/gate.toml"),
            one("/c/controls"),
            one("/c/autonomy.toml"),
            one("/c/updates.toml"),
            one("/c/ext/x.toml"),
            one("/c"),
            one("/opt/cpt").replace("main", "two words"),
            one("/opt/cpt").replace("start = [\"{target}\", \"--version\"]\n", ""),
            one("/opt/cpt").replace("\"{target}\", \"--version\"", "\"cpt\""),
            format!("{}self_test = [\"{{target}}/../x\"]\n", one("/opt/cpt")),
            format!("{}shell = true\n", one("/opt/cpt")),
        ] {
            assert!(parse(&bad, config).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_build_goes_in_only_from_the_base_with_its_checks_passed_after_the_wait_and_not_marked_bad() {
        let u = Update { wait: 600, ..parse(&one("/opt/cpt"), Path::new(&path("/c"))).unwrap().remove(0) };
        let candidate = path("/b/cpt");
        let answer = |extra: &str| {
            format!(
                "{{\"schema\":\"{CANDIDATE_SCHEMA}\",\"candidate\":\"{candidate}\",\"sha256\":\"{}\",\"commit\":\"abc\",\"base\":\"main\",\"checks_passed\":true,\"merged_at\":1000,\"bad\":null{extra}}}",
                "a".repeat(64)
            )
        };
        let c = parse_candidate(answer("").as_bytes()).unwrap();
        assert_eq!(eligible(&u, &c, 1600), Ok(()));
        assert!(eligible(&u, &c, 1599).unwrap_err().contains("waits 600s"));
        assert!(eligible(&u, &Candidate { base: "dev".into(), ..c.clone() }, 1600).unwrap_err().contains("not the configured base"));
        assert!(eligible(&u, &Candidate { checks_passed: false, ..c.clone() }, 1600).unwrap_err().contains("check"));
        assert!(eligible(&u, &Candidate { bad: Some("reverted by def".into()), ..c.clone() }, 1600).unwrap_err().contains("reverted by def"));
        for bad in
            [answer("").replace(CANDIDATE_SCHEMA, "cpt.x/1"), answer("").replace(&candidate, "b/cpt"), answer("").replace(&"a".repeat(64), "abc"), "[]".into()]
        {
            assert!(parse_candidate(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_swapped_build_keeps_the_previous_one_and_puts_it_back() {
        let t = tempfile::tempdir().unwrap();
        let (target, next, previous) = (t.path().join("tool"), t.path().join("tool.next"), t.path().join("tool.previous"));
        fs::write(&target, "old").unwrap();
        fs::write(&next, "new").unwrap();
        swap(&target, &next, &previous).unwrap();
        assert_eq!((fs::read_to_string(&target).unwrap(), fs::read_to_string(&previous).unwrap()), ("new".into(), "old".into()));
        let failed = t.path().join("tool.failed");
        put_back(&target, &previous, &failed).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");
        assert_eq!(fs::read_to_string(&failed).unwrap(), "new");
        // A folder the same, and its digest is the same wherever it lies.
        let (a, b) = (t.path().join("kit"), t.path().join("copy"));
        fs::create_dir_all(a.join("bin")).unwrap();
        fs::write(a.join("bin/x"), "x").unwrap();
        copy_any(&a, &b).unwrap();
        assert_eq!(digest(&a).unwrap(), digest(&b).unwrap());
        assert_eq!(digest(&t.path().join("none")).unwrap(), None);
        // A governed target's copies lie in the state folder, never among the operator's files.
        let u = parse(&one("/c/kits/factory"), Path::new(&path("/c"))).unwrap().remove(0);
        assert_eq!(u.aside(Path::new("/s"), "previous"), Path::new("/s/updates/cpt.previous"));
        let u = parse(&one("/opt/cpt"), Path::new(&path("/c"))).unwrap().remove(0);
        assert_eq!(u.aside(Path::new("/s"), "previous"), Path::new(&path("/opt/cpt.previous")));
    }

    #[test]
    fn the_person_reads_what_changed_line_by_line() {
        assert_eq!(difference(Some(b"a\nb\nc\n"), Some(b"a\nx\nc\n")), "- b\n+ x");
        assert_eq!(difference(None, Some(b"exit 0\n")), "+ exit 0");
        assert!(difference(Some(&[0xff, 0x00]), Some(b"x")).starts_with("not text: 2 bytes"));
        let long = "x\n".repeat(DIFF_LINES + 1);
        assert!(difference(None, Some(long.as_bytes())).starts_with("no file -> "));
    }

    #[test]
    fn only_a_loop_that_runs_nothing_but_the_update_is_its_own() {
        let u = parse(&one("/opt/cpt"), Path::new(&path("/c"))).unwrap().remove(0);
        let cpt = path("/opt/cpt");
        let shell = path("/bin/sh");
        let loops = crate::loops::parse(&format!(
            "[loop.up]\ncompartment = \"ops\"\nprogram = \"{cpt}\"\nargs = [\"update\", \"run\", \"cpt\"]\nevery = \"5m\"\n\
             [loop.work]\ncompartment = \"ops\"\nprogram = \"{shell}\"\nargs = [\"-c\", \"/opt/cpt update run cpt; do-work\"]\nevery = \"5m\"\n\
             [loop.other]\ncompartment = \"ops\"\nprogram = \"{cpt}\"\nargs = [\"update\", \"run\", \"kit\"]\nevery = \"5m\"\n",
        ))
        .unwrap();
        assert_eq!(u.own_loops(&loops), ["up"]);
    }
}
