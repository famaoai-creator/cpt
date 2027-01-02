//! Reading `autonomy.toml`, its Cedar rules and its control packs into a [`Policy`].

use super::zone::parse_hours;
use super::*;
use crate::audit;
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The longest `proposed_by` or `why` of a rule (characters).
pub const MAX_SAID: usize = 500;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFile {
    owner: Option<String>,
    tz: Option<String>,
    #[serde(default)]
    packs: Vec<String>,
    #[serde(default)]
    rule: Vec<Rule>,
    #[serde(default)]
    breaker: Breaker,
    #[serde(default)]
    via: Vec<Via>,
    #[serde(default)]
    remind: Option<RemindFile>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemindFile {
    after: Option<String>,
    every: Option<String>,
}

fn read_toml<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Option<T>, String> {
    match fs::read_to_string(path) {
        Ok(t) => toml::from_str(&t).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// `autonomy.toml` (empty: there is none) and `autonomy.cedar` as they are now.
pub(super) fn texts(config_dir: &Path) -> Result<(String, Option<String>), String> {
    let read = |name: &str| {
        let path = config_dir.join(name);
        match fs::read_to_string(&path) {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        }
    };
    let cedar = read(CEDAR_FILE)?;
    Ok((read(POLICY_FILE)?.unwrap_or_default(), cedar))
}

/// The sha256 that names a policy ([`Policy::sha256`]): of both files.
pub(super) fn fingerprint(text: &str, cedar_text: Option<&str>) -> String {
    audit::sha256_hex(format!("{text}\n--\n{}", cedar_text.unwrap_or_default()).as_bytes())
}

/// Read the policy and its packs. No file: nothing is delegated. A policy that cannot be
/// read is an error, never "nothing delegated" silently.
pub fn load(config_dir: &Path) -> Result<Policy, String> {
    // Parse and fingerprint the same snapshot, even during an atomic replacement.
    let (text, cedar_text) = texts(config_dir)?;
    parse(config_dir, &text, cedar_text.as_deref())
}

/// The policy `text` and `cedar_text` say, with the packs of `config_dir`.
pub(super) fn parse(config_dir: &Path, text: &str, cedar_text: Option<&str>) -> Result<Policy, String> {
    let path = config_dir.join(POLICY_FILE);
    let cedar_path = config_dir.join(CEDAR_FILE);
    // No policy: only cpt's built-in rules (below).
    let f: PolicyFile = toml::from_str(text).map_err(|e| format!("{}: {e}", path.display()))?;
    let sha256 = Some(fingerprint(text, cedar_text));
    let tz = f.tz.clone().unwrap_or_else(|| super::DEFAULT_TZ.into());
    let zone = parse_tz(&tz).map_err(|e| format!("{}: {e}", path.display()))?;
    let cedar_rules = match &cedar_text {
        Some(t) => Some(crate::cedar::parse_rules(t, &cedar_path.display().to_string(), DELEGABLE)?),
        None => None,
    };
    let any_rule = !f.rule.is_empty() || cedar_rules.as_ref().is_some_and(|(r, _)| !r.is_empty());
    if any_rule && f.owner.as_deref().is_none_or(|o| o.trim().is_empty()) {
        return Err(format!("{}: name the accountable person: owner = \"...\" (rules decide in their name)", path.display()));
    }
    let mut packs = BTreeMap::new();
    let mut cedar = Vec::new();
    let mut cedar_policies = BTreeMap::new();
    for name in &f.packs {
        if !crate::name::ok(name) {
            return Err(format!("{}: pack name {name:?}: lowercase letters, digits, '-' and '_', a letter or digit first, at most 63", path.display()));
        }
        let p = config_dir.join(CONTROLS_DIR).join(format!("{name}.toml"));
        let cp = config_dir.join(CONTROLS_DIR).join(format!("{name}.cedar"));
        // A pack is a .toml, a .cedar, or both.
        match fs::read_to_string(&cp) {
            Ok(text) => {
                let f = crate::cedar::Forbids::parse(crate::cedar::Kind::Pack, &text, &cp.display().to_string())?;
                cedar_policies.insert(name.clone(), f.names.clone());
                cedar.push((name.clone(), std::sync::Arc::new(f)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot read {}: {e}", cp.display())),
        }
        let pack: Pack = match read_toml(&p)? {
            Some(x) => x,
            None if cedar.iter().any(|(n, _)| n == name) => Pack { live: true, ..Default::default() },
            None => return Err(format!("{}: pack '{name}' is not there ({} or {})", path.display(), p.display(), cp.display())),
        };
        pack.validate().map_err(|e| format!("{}: {e}", p.display()))?;
        packs.insert(name.clone(), pack);
    }
    let mut breaker = f.breaker.clone();
    // Against the limits as they apply (the defaults when the policy names none): a pack's
    // looser limit never replaces a default (docs/formal/autonomy A2).
    for p in packs.values() {
        if let Some(n) = p.breaker.failures {
            breaker.failures = Some(breaker.failures().min(n));
        }
        if let Some(n) = p.breaker.disagreements {
            breaker.disagreements = Some(breaker.disagreements().min(n));
        }
    }
    let mut rules = Vec::new();
    let mut dropped = Vec::new();
    for r in f.rule {
        let id = rule_id(&r);
        let say = |why: String| json!({ "id": id, "decision": r.decision, "why": why });
        if NEVER.contains(&r.decision.as_str()) {
            return Err(format!("{}: '{}' is never delegated: the person answers for it", path.display(), r.decision));
        }
        if PLANNED.contains(&r.decision.as_str()) {
            dropped.push(say("not delegable yet in this cpt".into()));
            continue;
        }
        if !DELEGABLE.contains(&r.decision.as_str()) {
            return Err(format!("{}: no decision {:?} (delegable: {})", path.display(), r.decision, DELEGABLE.join(", ")));
        }
        if r.compartment != "*" {
            crate::label::CompartmentId::new(&r.compartment).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        if !(0.0..=1.0).contains(&r.sample) {
            return Err(format!("{}: sample is between 0 and 1", path.display()));
        }
        if let Some(h) = &r.hours {
            parse_hours(h).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        match (r.decision.as_str(), r.advice.as_deref()) {
            ("accept", None | Some("ok") | Some("any")) | ("rework", None | Some("concerns")) => {}
            (d, Some(a)) => return Err(format!("{}: advice = {a:?} does not apply to {d}", path.display())),
            (_, None) => {}
        }
        let d = r.decision.as_str();
        let misplaced = [
            ("review_delivered", r.review_delivered, &["accept", "rework"][..]),
            ("review_waiting", r.review_waiting, &["accept", "rework"][..]),
            ("recipe", r.recipe.is_some(), &["accept", "rework"][..]),
            ("source", r.source.is_some(), &["dispatch", "capture", "record", "answer"][..]),
            ("keys", !r.keys.is_empty() && d != "label", KEYED),
            ("keys_in", r.keys_in.is_some(), &["label"][..]),
            ("to", !r.to.is_empty(), &["share", "handover", "backup", "send", "act", "external"][..]),
            ("from", !r.from.is_empty(), &["release"][..]),
            ("keep_days", r.keep_days.is_some(), &["prune"][..]),
            ("delete_data", r.delete_data, &["close"][..]),
            ("until_max_days", r.until_max_days.is_some(), &["new", "label"][..]),
            ("grace_max_days", r.grace_max_days.is_some(), &["new"][..]),
            ("tools", !r.tools.is_empty(), &["tools", "act"][..]),
            ("irreversible", r.irreversible, &["act"][..]),
            ("spend", r.spend.is_some(), &["act"][..]),
            ("key_record", r.key_record.is_some(), KEYED),
            ("lead_minutes", r.lead_minutes.is_some(), &["record"][..]),
            ("grace_minutes", r.grace_minutes.is_some(), &["record"][..]),
            ("overrun_minutes", r.overrun_minutes.is_some(), &["record"][..]),
            ("rule_accepted", r.rule_accepted, &["record"][..]),
            ("adhoc_minutes", r.adhoc_minutes.is_some(), &["record"][..]),
            ("files", !r.files.is_empty(), &["config"][..]),
            ("what", !r.what.is_empty(), WITH_WHAT),
        ];
        if let Some((f, _, for_)) = misplaced.iter().find(|(_, set, for_)| *set && !for_.contains(&d)) {
            return Err(format!("{}: {f} is for {}, not {d}", path.display(), for_.join("/")));
        }
        // One wildcard for every pattern (cpt_core::pattern); a filter rule's `what` holds
        // kinds of findings, checked below.
        if d != "filter" {
            if let Some((w, e)) = r.what.iter().find_map(|w| cpt_core::pattern::Pattern::operation(w).err().map(|e| (w, e))) {
                return Err(format!("{}: what has {w:?}: {e}", path.display()));
            }
        }
        if d == "act" {
            if let Some((t, e)) = r.tools.iter().find_map(|t| cpt_core::pattern::Pattern::parse(t).err().map(|e| (t, e))) {
                return Err(format!("{}: tools has {t:?}: {e}", path.display()));
            }
        }
        if let Some(Err(e)) = r.spend.as_ref().map(crate::spend::Limit::check) {
            return Err(format!("{}: a rule's spend: {e}", path.display()));
        }
        if r.review_waiting && !r.review_delivered {
            return Err(format!("{}: review_waiting needs review_delivered = true (it re-judges a delivery as --auto does)", path.display()));
        }
        if d == "release" && r.keys.is_empty() {
            return Err(format!("{}: a release rule names keys: roles whose agents read the file first (nobody reading it is no release)", path.display()));
        }
        if d == "answer" {
            if let Some(source) = &r.source {
                if !source
                    .split_once("/ext:")
                    .is_some_and(|(c, ext)| c == r.compartment && c != crate::store::OPERATOR && crate::name::ok(c) && crate::name::ok(ext))
                {
                    return Err(format!("{}: a dialog answer rule must name one compartment and source = \"<compartment>/ext:<extension>\"", path.display()));
                }
            }
        }
        if d == "answer" && !r.what.is_empty() && (r.source.is_none() || !r.what.iter().all(|w| OPT_IN.contains(&(d, w.as_str())))) {
            return Err(format!(
                "{}: an answer rule's what is of \"{CHOICE}\" (an extension's confirm and choose questions) and \"{RESERVED}\" (those it kept for the operator, person_only), and needs source = \"<compartment>/ext:<extension>\"; free text is another rule's, without what",
                path.display()
            ));
        }
        // Such a rule takes these and nothing else: an ordinary proposal has no keys to ask. A
        // dispatch rule names no other operation (where an item goes is not one).
        let scout = crate::scout::RESERVED;
        if d == "dispatch"
            && !r.what.is_empty()
            && (r.what != [scout] || r.keys.is_empty() || r.compartment == "*" || r.source != Some(crate::scout::source(&r.compartment)))
        {
            return Err(format!(
                "{}: a dispatch rule's what is for the proposals a scout's reserved words keep for the operator: it names only them (what = [\"{scout}\"]), one compartment, source = \"<compartment>/scout\", and keys: the read-only roles that read each proposal first",
                path.display()
            ));
        }
        if let Some(w) = r.what.iter().find(|w| matching::names_fact(d, w) && (r.compartment == "*" || !crate::matter::facts::named(w))) {
            return Err(format!(
                "{}: what has {w:?}: a move rule lets a program record a person's fact by its whole name, \"fact:<process>/<fact>\" without a wildcard, and names one compartment",
                path.display()
            ));
        }
        if d == "answer" && r.keys.is_empty() {
            return Err(format!("{}: an answer rule names keys: the read-only roles that answer from the compartment's files", path.display()));
        }
        if d == "prune" && (r.keep_days.is_none() || r.compartment != "*") {
            return Err(format!("{}: a prune rule names keep_days, and is for the whole tree (compartment = \"*\")", path.display()));
        }
        if d == "record" {
            check_record(&r).map_err(|e| format!("{}: a record rule {e}", path.display()))?;
        }
        if d == "config" {
            if r.files.is_empty() || r.compartment != "*" {
                return Err(format!(
                    "{}: a config rule names the files it may accept (files = [...]), and is for the whole tree (compartment = \"*\")",
                    path.display()
                ));
            }
            for f in &r.files {
                crate::ext::rule_may_accept(f).map_err(|e| format!("{}: a config rule: {e}", path.display()))?;
            }
        }
        if d == "update" && (r.what.is_empty() || r.compartment != "*" || !r.what.iter().all(|w| crate::name::ok(w))) {
            return Err(format!(
                "{}: an update rule names the updates of updates.toml it installs (what = [\"<name>\"]), and is for the whole tree (compartment = \"*\")",
                path.display()
            ));
        }
        for (key, said) in [("proposed_by", &r.proposed_by), ("why", &r.why)] {
            if said.as_ref().is_some_and(|x| !crate::name::line_ok(x, MAX_SAID)) {
                return Err(format!("{}: a rule's {key} is one line of at most {MAX_SAID} characters", path.display()));
            }
        }
        if d == "label" {
            widen_rule(&r).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        if d == RULE && (r.mode == Mode::Live || r.what != [FRAME_ADD]) {
            return Err(format!(
                "{}: a rule about rules is for what = [\"{FRAME_ADD}\"] (proposed rules inside the frame you set) and stays in the shadow (mode = \"shadow\"): its answer is compared with yours and applies nothing",
                path.display()
            ));
        }
        if d == "external" {
            let known = |w: &String| OPT_IN.contains(&(d, w.as_str()));
            let once = r.what.iter().enumerate().all(|(i, w)| !r.what[..i].contains(w));
            if r.what.is_empty() || !once || !r.what.iter().all(known) {
                let ops: Vec<&str> = OPT_IN.iter().filter(|(x, _)| *x == d).map(|(_, w)| *w).collect();
                return Err(format!(
                    "{}: an external rule names each operation it takes once, e.g. what = [\"revoke\"] (of {}; external grants are revoked, never issued, by a rule)",
                    path.display(),
                    ops.join(", ")
                ));
            }
            // A client's skills are read in every compartment it is used in.
            if r.compartment != "*" && r.what.iter().any(|w| w.ends_with("-skill")) {
                return Err(format!(
                    "{}: an external rule for a skill (install-skill, replace-skill, remove-skill) is for the whole machine (compartment = \"*\")",
                    path.display()
                ));
            }
            for destination in &r.to {
                if !crate::external::valid_destination(destination) {
                    return Err(format!("{}: an external rule's to entry {destination:?} is not a destination", path.display()));
                }
            }
        }
        if d == "filter" {
            if r.what.is_empty() {
                return Err(format!(
                    "{}: a filter rule names the kinds of findings it may let through (what = [\"pii\", ...]; \"flag:<kind>\" for what is only flagged)",
                    path.display()
                ));
            }
            for k in &r.what {
                crate::filter::rule_may_pass(k).map_err(|e| format!("{}: a filter rule: {e}", path.display()))?;
            }
        }
        if let Some((name, _)) = packs.iter().find(|(_, p)| p.forbid.contains(&r.decision)) {
            dropped.push(say(format!("pack '{name}' forbids delegating {}", r.decision)));
            continue;
        }
        // A rule short of keys is not dropped: it never decides, but it keeps any
        // rule behind it from deciding in its place.
        if let Some((name, n)) = packs.iter().find_map(|(name, p)| p.keys_min.get(&r.decision).filter(|n| (r.keys.len() as u32) < **n).map(|n| (name, n))) {
            dropped.push(say(format!("pack '{name}' needs {n} key(s) for {}; the rule names {}", r.decision, r.keys.len())));
        }
        let decisions = vec![r.decision.clone()];
        rules.push(fold(&packs, id, r, decisions, POLICY_FILE.into(), None));
    }
    // The Cedar rules, after the TOML ones (the first rule that takes a request decides).
    if let Some((specs, forbids)) = cedar_rules {
        let origin = cedar_path.display().to_string();
        if !forbids.trim().is_empty() {
            let fb = crate::cedar::Forbids::parse(crate::cedar::Kind::Pack, &forbids, &origin)?;
            cedar_policies.insert(CEDAR_FILE.into(), fb.names.clone());
            cedar.insert(0, (CEDAR_FILE.into(), std::sync::Arc::new(fb)));
        }
        for spec in specs {
            // External grants are revoked only through the TOML shape that must name
            // what = ["revoke"]. A Cedar permit never becomes an external rule, even an
            // unconstrained one whose action expansion includes the decision.
            if spec.actions.iter().any(|a| a == "external") {
                return Err(format!(
                    "{origin}: rule {}: an external rule is written in {POLICY_FILE} (it names what = [\"revoke\"]); Cedar may forbid external",
                    spec.name
                ));
            }
            let id = format!("r-{}", &audit::sha256_hex(spec.text.as_bytes())[..12]);
            let num_u32 = |k: &str| -> Result<Option<u32>, String> {
                spec.annotations
                    .get(k)
                    .map(|v| v.parse::<u32>().map_err(|_| format!("{origin}: rule {}: @{k} is a non-negative integer, not {v:?}", spec.name)))
                    .transpose()
            };
            let sample = spec
                .annotations
                .get("sample")
                .map(|v| v.parse::<f64>().map_err(|_| format!("{origin}: rule {}: @sample is a number, not {v:?}", spec.name)))
                .transpose()?
                .unwrap_or(0.0);
            let mode = match spec.annotations.get("mode").map(String::as_str) {
                None | Some("shadow") => Mode::Shadow,
                Some("live") => Mode::Live,
                Some(m) => return Err(format!("{origin}: rule {}: @mode is shadow or live, not {m:?}", spec.name)),
            };
            let keys: Vec<String> =
                spec.annotations.get("keys").map(|k| k.split(',').map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
            let rule = Rule {
                decision: spec.actions.join(","),
                compartment: spec.compartment.clone(),
                recipe: None,
                review_delivered: false,
                proposed_by: None,
                why: None,
                review_waiting: false,
                source: None,
                mode,
                advice: None,
                hours: None,
                daily: num_u32("daily")?,
                sample,
                keys,
                keys_in: None,
                to: Vec::new(),
                from: Vec::new(),
                keep_days: num_u32("keep_days")?,
                delete_data: false,
                until_max_days: num_u32("until_max_days")?,
                grace_max_days: num_u32("grace_max_days")?,
                tools: Vec::new(),
                key_record: None,
                lead_minutes: None,
                grace_minutes: None,
                overrun_minutes: None,
                rule_accepted: false,
                adhoc_minutes: None,
                only: None,
                files: Vec::new(),
                what: Vec::new(),
                // Writes that spend are for rules written in TOML, which name their limits.
                spend: None,
                // act: `@irreversible("true")` lets the rule decide irreversible writes too.
                irreversible: match spec.annotations.get("irreversible").map(String::as_str) {
                    None | Some("false") => false,
                    Some("true") => true,
                    Some(x) => return Err(format!("{origin}: rule {}: @irreversible is \"true\" or \"false\", not {x:?}", spec.name)),
                },
            };
            if !(0.0..=1.0).contains(&rule.sample) {
                return Err(format!("{origin}: rule {}: @sample is between 0 and 1", spec.name));
            }
            let say = |why: String| json!({ "id": id, "decision": rule.decision, "why": why });
            if !rule.keys.is_empty() && spec.actions.iter().any(|a| !KEYED.contains(&a.as_str())) {
                return Err(format!("{origin}: rule {}: @keys is for {} only", spec.name, KEYED.join(", ")));
            }
            if spec.actions.iter().any(|a| a == "answer") && rule.keys.is_empty() {
                return Err(format!("{origin}: rule {}: an answer rule names @keys (the read-only roles that answer)", spec.name));
            }
            if spec.actions.iter().any(|a| a == "release") && rule.keys.is_empty() {
                return Err(format!("{origin}: rule {}: a release rule names @keys (roles whose agents read the file first)", spec.name));
            }
            if spec.actions.iter().any(|a| a == "config") {
                return Err(format!("{origin}: rule {}: a config rule is written in {POLICY_FILE} (it names the files it may accept, and cpt keeps the gate, controls and ext the person's); Cedar may forbid config", spec.name));
            }
            if spec.actions.iter().any(|a| a == "update") {
                return Err(format!(
                    "{origin}: rule {}: an update rule is written in {POLICY_FILE} (it names the updates it installs); Cedar may forbid update",
                    spec.name
                ));
            }
            if spec.actions.iter().any(|a| a == "record") {
                return Err(format!("{origin}: rule {}: a record rule is written in {POLICY_FILE} (cpt checks its calendar source, start window and daily cap); Cedar may forbid record", spec.name));
            }
            if spec.actions.iter().any(|a| a == "prune") && rule.keep_days.is_none() {
                return Err(format!("{origin}: rule {}: a prune rule names @keep_days", spec.name));
            }
            // What the TOML packs take away, per decision.
            let mut decisions = spec.actions.clone();
            decisions.retain(|d| !packs.values().any(|p| p.forbid.contains(d)));
            if decisions.is_empty() {
                dropped.push(say("the packs forbid every decision it names".into()));
                continue;
            }
            let written_in = format!("{CEDAR_FILE} ({})", spec.name);
            let mut e = fold(&packs, id, rule, decisions, written_in, None);
            let bound_text = crate::cedar::bind(&spec.text, &binding(&e, false));
            e.bound = Some(std::sync::Arc::new(crate::cedar::Bound::new(&bound_text, &origin)?));
            rules.push(e);
        }
    }
    // cpt's built-in rules, after the person's: each only where no rule of the person's takes
    // its decision (the person's rule, even in the shadow, decides instead), and narrowed or
    // forbidden by the packs as any rule.
    for (id, r) in builtin_rules() {
        if rules.iter().any(|e: &Effective| e.decisions.contains(&r.decision)) {
            continue;
        }
        let say = |why: String| json!({ "id": id, "decision": r.decision, "why": why });
        if let Some((name, _)) = packs.iter().find(|(_, p)| p.forbid.contains(&r.decision)) {
            dropped.push(say(format!("pack '{name}' forbids delegating {}", r.decision)));
            continue;
        }
        if let Some((name, n)) = packs.iter().find_map(|(name, p)| p.keys_min.get(&r.decision).filter(|n| **n > 0).map(|n| (name, n))) {
            dropped.push(say(format!("pack '{name}' needs {n} key(s) for {}; the built-in rule names none", r.decision)));
            continue;
        }
        let decisions = vec![r.decision.clone()];
        rules.push(fold(&packs, id.into(), r, decisions, BUILTIN.into(), None));
    }
    for v in &f.via {
        let bad = |why: String| Err(format!("{}: via {:?}: {why}", path.display(), v.channel));
        if v.channel.split('/').count() != 2 || v.channel.split('/').any(|x| x.is_empty()) {
            return bad("name the channel as <compartment>/<channel>".into());
        }
        if !v.dialog_choices.is_empty() && (!v.decisions.iter().any(|d| d == "answer") || v.dialog_choices.iter().any(|name| !crate::name::ok(name))) {
            return bad("dialog_choices needs the answer decision and exact extension names".into());
        }
        if let Some(d) = v.decisions.iter().find(|d| NEVER.contains(&d.as_str())) {
            return bad(format!("'{d}' is the person's alone and is answered only at a terminal"));
        }
        if let Some(d) = v.decisions.iter().find(|d| !ASKED.contains(&d.as_str())) {
            return bad(format!("'{d}' is not asked on a channel (these are: {})", ASKED.join(", ")));
        }
    }
    let remind = match &f.remind {
        None => Remind::default(),
        Some(r) => {
            let d = Remind::default();
            let after = r
                .after
                .as_deref()
                .map(|x| if x.trim() == "0" { Ok(0) } else { crate::intake::duration(x) })
                .transpose()
                .map_err(|e| format!("{}: remind.after: {e}", path.display()))?
                .unwrap_or(d.after_secs);
            let every = r
                .every
                .as_deref()
                .map(crate::intake::duration)
                .transpose()
                .map_err(|e| format!("{}: remind.every: {e}", path.display()))?
                .unwrap_or(d.every_secs);
            if every < 3600 {
                return Err(format!("{}: remind.every: at least 1h", path.display()));
            }
            Remind { after_secs: after, every_secs: every }
        }
    };
    Ok(Policy {
        config_dir: Some(config_dir.to_owned()),
        owner: f.owner,
        tz,
        zone,
        packs,
        rules,
        dropped,
        breaker,
        sha256,
        cedar,
        cedar_policies,
        via: f.via,
        remind,
    })
}

/// What a record rule must say: one compartment, a calendar source of it, a daily cap, and
/// a start window and overrun within cpt's caps.
fn check_record(r: &Rule) -> Result<(), String> {
    if r.compartment == "*" {
        return Err("names one compartment (compartment = \"<c>\"), not every one".into());
    }
    if let Some(m) = r.adhoc_minutes {
        // Ad hoc: no calendar, so no source and no window around a scheduled start.
        if !(1..=RECORD_ADHOC_MAX).contains(&m) {
            return Err(format!("names adhoc_minutes, 1 to {RECORD_ADHOC_MAX}"));
        }
        let calendar = [
            ("source", r.source.is_some()),
            ("lead_minutes", r.lead_minutes.is_some()),
            ("grace_minutes", r.grace_minutes.is_some()),
            ("overrun_minutes", r.overrun_minutes.is_some()),
            ("rule_accepted", r.rule_accepted),
        ];
        if let Some((k, _)) = calendar.iter().find(|(_, set)| *set) {
            return Err(format!("with adhoc_minutes starts what no calendar scheduled: it has no {k}"));
        }
        if !r.daily.is_some_and(|d| (1..=RECORD_DAILY_MAX).contains(&d)) {
            return Err(format!("names daily, 1 to {RECORD_DAILY_MAX} recordings a day"));
        }
        return Ok(());
    }
    match r.source.as_deref().and_then(|s| s.split_once('/')) {
        Some((c, name)) if c == r.compartment && !name.is_empty() && !name.contains('/') => {}
        _ => return Err(format!("names the calendar it starts from: source = \"{}/<calendar source>\"", r.compartment)),
    }
    if !r.daily.is_some_and(|d| (1..=RECORD_DAILY_MAX).contains(&d)) {
        return Err(format!("names daily, 1 to {RECORD_DAILY_MAX} events a day"));
    }
    for (k, v, max) in [
        ("lead_minutes", r.lead_minutes, RECORD_LEAD_MAX),
        ("grace_minutes", r.grace_minutes, RECORD_GRACE_MAX),
        ("overrun_minutes", r.overrun_minutes, RECORD_OVERRUN_MAX),
    ] {
        if v.is_some_and(|v| v > max) {
            return Err(format!("{k} is at most {max}"));
        }
    }
    Ok(())
}

/// A rule with the TOML packs folded in.
fn fold(
    packs: &BTreeMap<String, Pack>,
    id: String,
    r: Rule,
    decisions: Vec<String>,
    written_in: String,
    bound: Option<std::sync::Arc<crate::cedar::Bound>>,
) -> Effective {
    let mut rule = r.clone();
    let mut windows: Vec<String> = r.hours.iter().cloned().collect();
    let mut shadowed_by = None;
    let mut agreed_min: Option<u32> = None;
    let mut requires_handover = None;
    let mut requires_backup = None;
    let mut requires_owner_consent = None;
    for (name, p) in packs {
        if p.close_requires_handover && decisions.iter().any(|d| d == "close") {
            requires_handover.get_or_insert_with(|| name.clone());
        }
        if p.close_requires_backup && decisions.iter().any(|d| d == "close") {
            requires_backup.get_or_insert_with(|| name.clone());
        }
        if p.backup_requires_owner_consent && decisions.iter().any(|d| d == "backup") {
            requires_owner_consent.get_or_insert_with(|| name.clone());
        }
        if let (Some(min), Some(k)) = (p.keep_days_min, rule.keep_days) {
            rule.keep_days = Some(k.max(min));
        }
        if decisions.iter().any(|d| d == "new") {
            let tighter = |a: Option<u32>, b: Option<u32>| match (a, b) {
                (Some(x), Some(y)) => Some(x.min(y)),
                (x, y) => x.or(y),
            };
            rule.until_max_days = tighter(rule.until_max_days, p.until_max_days);
            rule.grace_max_days = tighter(rule.grace_max_days, p.grace_max_days);
        }
        rule.sample = rule.sample.max(p.sample_min);
        if let Some(m) = p.daily_max {
            rule.daily = Some(rule.daily.map_or(m, |d| d.min(m)));
        }
        if let Some(s) = &mut rule.spend {
            s.at_most(&p.spend_max);
        }
        windows.extend(p.hours.iter().cloned());
        if !p.live && rule.mode == Mode::Live {
            shadowed_by = Some(format!("pack '{name}' keeps delegated decisions in the shadow"));
        }
        if let Some(n) = p.shadow_agreed_min {
            agreed_min = Some(agreed_min.map_or(n, |m| m.max(n)));
        }
    }
    let mut keys_short = BTreeMap::new();
    for (name, p) in packs {
        for d in &decisions {
            if let Some(n) = p.keys_min.get(d).filter(|n| (rule.keys.len() as u32) < **n) {
                keys_short.entry(d.clone()).or_insert_with(|| format!("pack '{name}' needs {n} key(s) for {d}; the rule names {}", rule.keys.len()));
            }
        }
    }
    Effective {
        id,
        rule,
        decisions,
        written_in,
        bound,
        windows,
        shadowed_by,
        keys_short,
        shadow_agreed_min: agreed_min,
        requires_handover,
        requires_backup,
        requires_owner_consent,
    }
}

/// What a label rule needs to widen a label inside its frame, and what no other label rule has:
/// one compartment, keys that are roles of another one, and how long what it adds stays. In the
/// shadow they may still be missing; what is written is checked all the same.
fn widen_rule(r: &Rule) -> Result<(), String> {
    let only = r.what == [FRAME_WIDEN];
    if !only && (!r.keys.is_empty() || r.keys_in.is_some() || r.until_max_days.is_some()) {
        return Err(format!("keys, keys_in and until_max_days of a label rule are for what = [\"{FRAME_WIDEN}\"] alone"));
    }
    // A judge is no role of a label: which LLM it asks is not held to what the compartment allows.
    if r.keys.iter().any(|k| k.starts_with("judge:")) {
        return Err("the keys of a label rule are roles, not judges".into());
    }
    if let Some(c) = &r.keys_in {
        crate::label::CompartmentId::new(c).map_err(|e| format!("keys_in: {e}"))?;
        if *c == r.compartment {
            return Err("keys_in names another compartment than the one whose label changes: who looks at the change does not work there".into());
        }
    }
    if r.until_max_days.is_some_and(|d| !(1..=WIDEN_DAYS_MAX).contains(&d)) {
        return Err(format!("until_max_days of a label rule is 1 to {WIDEN_DAYS_MAX}"));
    }
    if r.mode == Mode::Live && r.what.iter().any(|w| w == FRAME_WIDEN) {
        let whole = only && r.compartment != "*" && !r.keys.is_empty() && r.keys_in.is_some() && r.until_max_days.is_some();
        if !whole {
            return Err(format!(
                "a live label rule for {FRAME_WIDEN} has that alone in what, one compartment, keys with keys_in (roles of another compartment that look at the \
                 change first) and until_max_days (how long what it adds stays)"
            ));
        }
    }
    Ok(())
}
