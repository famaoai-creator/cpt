//! Read-only projections of live state. Suggestions confer no authority.
use super::{pretty, ExternalServer, Live, MAX_PERCEIVE_OUTPUT_BYTES};
use crate::{agenda, handoff, ledger, origin::Origin, work};
use cpt_core::expiry::Phase;
use serde_json::{json, Value};
use std::cmp::Reverse;

const PREVIEW: usize = 5;
const PAGE_MAX: usize = 100;
const QUERY_BYTES: usize = 256;

pub(super) fn work_id(args: &Value) -> Result<&str, String> {
    args["id"].as_str().filter(|id| crate::name::id_ok(id)).ok_or_else(|| "use a local work id such as w1".into())
}

fn preview_goal(row: &mut Value, w: &work::Work) {
    let goal = cpt_client::clip(&w.goal, 320);
    if goal != w.goal {
        row["goal_truncated"] = json!(true);
    }
    row["goal"] = json!(goal);
}

pub(super) fn compact_option() -> Value {
    json!({"type":"boolean","description":"Omit repeated metadata. Keep work evidence and next action on resume."})
}

pub(super) fn filters() -> Value {
    json!({
        "query":{"type":"string","description":"Case-insensitive substring of goal or local id, up to 256 UTF-8 bytes.","maxLength":QUERY_BYTES},
        "all_terms":{"type":"boolean","default":false,"description":"Require all 1–8 whitespace-separated query terms in the goal or local id, in any order."},
        "status":{"type":"string","enum":work::Standing::ALL.map(work::Standing::word)},
        "limit":{"type":"integer","minimum":1,"maximum":PAGE_MAX},
        "offset":{"type":"integer","minimum":0,"maximum":u32::MAX},
        "compact":compact_option()
    })
}

pub(super) fn briefing_filters() -> Value {
    let mut options = filters();
    options["order"] = json!({"type":"string","enum":["attention","newest"],"default":"attention",
        "description":"Attention: delivered for review, stuck, then other active work; newest within each group. Newest: previous chronological order."});
    options["since"] = json!({"type":"integer","minimum":0,
        "description":"Optional Unix timestamp (seconds) to include a changes digest since that moment."});
    options
}

fn inbox_counts(inbox_dir: &std::path::Path, since: Option<i64>) -> (usize, usize) {
    const MAX_SCAN: usize = 4096;
    if !inbox_dir.is_dir() {
        return (0, 0);
    }
    let since_time = since.and_then(|s| u64::try_from(s).ok()).map(|s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s));
    let mut total = 0usize;
    let mut new_count = 0usize;
    let mut scanned = 0usize;
    let mut stack = vec![inbox_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            if scanned >= MAX_SCAN {
                return (total, new_count);
            }
            scanned += 1;
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let p = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(p);
            } else if meta.is_file() {
                total += 1;
                if let Some(cutoff) = since_time {
                    if meta.modified().is_ok_and(|m| m >= cutoff) {
                        new_count += 1;
                    }
                }
            }
        }
    }
    (total, new_count)
}

#[derive(Clone, Copy)]
enum BriefingOrder {
    Attention,
    Newest,
}

impl BriefingOrder {
    fn parse(args: &Value) -> Result<Self, String> {
        match args.get("order") {
            None => Ok(Self::Attention),
            Some(v) if v == "attention" => Ok(Self::Attention),
            Some(v) if v == "newest" => Ok(Self::Newest),
            _ => Err("order must be attention or newest".into()),
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Attention => "attention",
            Self::Newest => "newest",
        }
    }

    fn key(self, w: &work::Work) -> (u8, Reverse<u64>) {
        // Rank existing ledger states, not agent-written checkpoints or inferred permission.
        // Review may be delegated to a rule; nothing in this view grants execution.
        let rank = match (self, w.standing()) {
            (Self::Attention, work::Standing::Delivered) => 0,
            (Self::Attention, work::Standing::Stuck) => 1,
            (Self::Attention, _) => 2,
            (Self::Newest, _) => 0,
        };
        (rank, Reverse(w.opened_seq()))
    }
}

struct Filter {
    terms: Vec<String>,
    all_terms: bool,
    status: Option<work::Standing>,
    limit: usize,
    offset: usize,
}

impl Filter {
    fn parse(args: &Value, default_limit: usize) -> Result<Self, String> {
        let query = args
            .get("query")
            .map(|v| {
                let q = v.as_str().ok_or("query must be text")?;
                if q.len() > QUERY_BYTES || !crate::name::line_ok(q, QUERY_BYTES) {
                    return Err(format!("query must be one nonempty line of at most {QUERY_BYTES} bytes"));
                }
                Ok(q.trim().to_lowercase())
            })
            .transpose()?;
        let all_terms = args.get("all_terms").map(|v| v.as_bool().ok_or("all_terms must be boolean")).transpose()?.unwrap_or(false);
        let terms = if all_terms {
            let terms: Vec<_> = query.as_deref().unwrap_or_default().split_whitespace().map(str::to_owned).collect();
            if !(1..=8).contains(&terms.len()) {
                return Err("all_terms requires 1 through 8 query terms".into());
            }
            terms
        } else {
            query.into_iter().collect()
        };
        let status = args.get("status").map(|v| work::Standing::ALL.into_iter().find(|s| v == s.word()).ok_or("invalid work status")).transpose()?;
        let number = |key: &str| {
            args.get(key).map(|v| v.as_u64().and_then(|n| u32::try_from(n).ok()).map(|n| n as usize).ok_or_else(|| format!("invalid {key}"))).transpose()
        };
        let limit = number("limit")?;
        if limit.is_some_and(|n| !(1..=PAGE_MAX).contains(&n)) {
            return Err(format!("limit must be 1 through {PAGE_MAX}"));
        }
        Ok(Self { terms, all_terms, status, limit: limit.unwrap_or(default_limit), offset: number("offset")?.unwrap_or(0) })
    }

    fn matches(&self, w: &work::Work) -> bool {
        self.status.is_none_or(|s| w.standing().matches(s.word())) && self.matches_text(&w.id, &w.goal)
    }

    fn matches_text(&self, id: &str, goal: &str) -> bool {
        if self.terms.is_empty() {
            return true;
        }
        let id = id.to_lowercase();
        let goal = goal.to_lowercase();
        self.terms.iter().all(|term| id.contains(term) || goal.contains(term))
    }
}

fn needs_verification(w: &work::Work) -> bool {
    w.status == work::Status::Open && w.criteria.iter().any(|c| matches!(c, work::Criterion::Artifact(_)))
}

// Recorded only on the current request, at the check that refused it.
// Never derive recovery actions from user-controlled error strings.
#[derive(Clone, Copy)]
pub(super) enum Recovery {
    Inspect,
    Egress,
    ReadOnly,
    Held,
    Mode,
    Phase,
    CheckWork,
    TooLarge,
    Unavailable,
}

impl Recovery {
    pub(super) fn details(self, tool: Option<&str>) -> Value {
        let kind = match self {
            Self::Inspect => "tool_error",
            Self::Egress => "egress_denied",
            Self::ReadOnly => "read_only_role",
            Self::Held => "held",
            Self::Mode => "mode_denied",
            Self::Phase => "phase_denied",
            Self::TooLarge => "response_too_large",
            Self::CheckWork => "check_work",
            Self::Unavailable => "scope_unavailable",
        };
        json!({"kind":kind,"retryable":false,"recovery":tool.map(|t| json!({"tool":t}))})
    }
}

impl ExternalServer {
    pub(super) fn recovery(&self, live: &Live, name: &str, args: &Value) -> Value {
        let recovery = live.recovery.get();
        if matches!(recovery, Recovery::TooLarge) {
            let mut error = recovery.details(None);
            if matches!(name, "work_list" | "briefing") {
                let mut options = json!({"compact":true,"limit":args["limit"].as_u64().unwrap_or(5).min(5)});
                for key in ["query", "all_terms", "status", "offset", "order", "since"] {
                    if matches!(key, "order" | "since") && name != "briefing" {
                        continue;
                    }
                    if let Some(v) = args.get(key) {
                        options[key] = v.clone();
                    }
                }
                error["recovery"] = json!({"tool":name,"arguments":options});
            } else if name == "resume" && self.profile.allows("work_show") {
                error["recovery"] = json!({"tool":"work_show","arguments":{"id":args["id"]}});
            }
            return error;
        }
        let tool = match recovery {
            Recovery::Egress
                if live.grant.mode.allows_delegate()
                    && self.profile.allows("delegate")
                    && self.hold_reason(live).is_ok_and(|h| h.is_none())
                    && self.delegate_llms(live, live.grant.role.as_deref()).is_ok_and(|l| !l.is_empty()) =>
            {
                Some("delegate")
            }
            Recovery::CheckWork
                if crate::external::check_destination(&live.grant.root, &live.label, live.grant.role.as_deref(), &live.grant.destination, &Origin::new())
                    .is_ok() =>
            {
                Some("resume")
            }
            Recovery::Inspect | Recovery::Unavailable | Recovery::Phase | Recovery::TooLarge => None,
            _ => Some("scope_status"),
        };
        let mut error = recovery.details(tool);
        if tool == Some("resume") {
            error["recovery"]["arguments"] = json!({"id":args["id"],"compact":true});
        }
        error
    }

    // Work detail, delivery diagnostics and hashes all reveal artifact information.
    // Use one index snapshot per check, including previously recorded fingerprints.
    pub(super) fn work_origins(&self, live: &Live, name: &str, w: &work::Work, new_hash: Option<(usize, &str)>) -> Result<Origin, String> {
        let mut origins = Origin::new();
        if w.criteria.iter().any(|c| matches!(c, work::Criterion::Artifact(_))) {
            let index = crate::index::load(&live.grant.root)?;
            for (i, criterion) in w.criteria.iter().enumerate() {
                let work::Criterion::Artifact(path) = criterion else { continue };
                origins.extend(crate::origin::of_path_in(&index, path)?);
                let stored = w.evidence.get(&i).and_then(|ev| ev.sha256.as_deref());
                let current = new_hash.filter(|(n, _)| *n == i).map(|(_, hash)| hash);
                for hash in stored.into_iter().chain(current.filter(|h| Some(*h) != stored)) {
                    origins.extend(crate::origin::of_content_in(&index, path, hash)?);
                }
            }
            self.require_egress(live, name, &origins)?;
        }
        Ok(origins)
    }

    pub(super) fn work_view(&self, live: &Live, phase: Phase, name: &str, args: &Value) -> Result<String, String> {
        let root = &live.grant.root;
        let c = &live.grant.compartment;
        if !args.is_null() && !args.is_object() {
            return Err("expected an arguments object".into());
        }
        let selected = if name == "resume" { Some(work_id(args)?) } else { None };
        let compact = args.get("compact").map(|v| v.as_bool().ok_or("compact must be boolean")).transpose()?.unwrap_or(false);
        let filter = Filter::parse(args, if name == "briefing" { PREVIEW } else { usize::MAX })?;
        let order = if name == "briefing" { BriefingOrder::parse(args)? } else { BriefingOrder::Newest };
        let since = if name == "briefing" {
            match args.get("since") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_i64().filter(|n| *n >= 0).ok_or("since must be a non-negative Unix timestamp")?),
            }
        } else {
            None
        };
        let index = crate::index::load(root)?;
        let selection = if let Some(id) = selected {
            Some((vec![id.to_owned()], 0))
        } else if filter.terms.is_empty() {
            None
        } else {
            // A common term alone can exceed the replay threshold even for a unique match.
            index.work_candidates(c.as_str(), |id, goal| filter.matches_text(id, goal))?
        };
        let skipped = selection.as_ref().map_or(0, |(_, n)| *n);
        let works = work::load_selected(&index, c, selection.as_ref().map(|(ids, _)| ids.as_slice()))?;
        let now = crate::clock::now_unix();
        // A single history can omit another Work's compartment-wide limit.
        // Search skips only untouched opens, which cannot carry a limit.
        let limited = if !compact && selected.is_some() && works.values().any(|w| w.due || w.advice.is_some()) {
            handoff::limited_until(&work::load_selected(&index, c, None)?, now)
        } else {
            handoff::limited_until(&works, now)
        };
        drop(index);
        let waiting = if !compact && works.values().any(|w| w.due) {
            self.config_dir
                .as_deref()
                .map(crate::autonomy::load)
                .transpose()
                .and_then(|policy| handoff::waiting_with(root, &self.state_dir, Some(c), &policy.unwrap_or_default(), now))
                .ok()
        } else {
            Some(Vec::new())
        };
        let scope = self.scope(live, phase, compact || name == "work_list")?;
        let blocked = !scope["held"].is_null() || scope["read_only_role"] == true;
        let summary = |w: &work::Work| {
            let mut row = handoff::work_summary(w, waiting.as_deref().unwrap_or_default(), limited.as_deref());
            let check = needs_verification(w);
            row["evidence_status"] = json!(if check { "unchecked" } else { "not_applicable" });
            // A recorded fingerprint alone cannot establish that a file is still current.
            if check && w.from.is_none() && w.matter_ended.is_none() && w.pending_artifact().is_none() {
                row["next"] = json!(format!("cpt work show {} (verify evidence before delivery)", w.id));
            }
            if blocked {
                row["next"] = Value::String(String::new());
            }
            row["daily_wait_known"] = json!(waiting.is_some());
            row
        };
        let list_row = |w: &work::Work| {
            if compact {
                let mut row = json!({"id":w.id,"stands":w.standing().word(),"status":w.status,
                    "evidence_status":if needs_verification(w) {"unchecked"} else {"not_applicable"}});
                preview_goal(&mut row, w);
                row
            } else {
                summary(w)
            }
        };
        if name == "work_list" {
            // Stop at the first row that cannot fit, even for a legacy unpaged request.
            let mut text = String::from("[");
            for w in works.values().filter(|w| filter.matches(w)).skip(filter.offset).take(filter.limit) {
                let row = list_row(w);
                let encoded = if compact { row.to_string() } else { pretty(&row) };
                if text.len() > 1 {
                    text.push(',');
                }
                if text.len() + encoded.len() + 1 > MAX_PERCEIVE_OUTPUT_BYTES {
                    live.recovery.set(Recovery::TooLarge);
                    return Err("work list exceeds 256 KiB; request a compact page with limit and offset".into());
                }
                text.push_str(&encoded);
            }
            text.push(']');
            self.audit(live, name, "read", true, None, json!({}))?;
            return Ok(text);
        }
        let mut origins;
        let result = if let Some(id) = selected {
            let w = works.get(id).ok_or("no such work in this compartment")?;
            origins = self.work_origins(live, name, w, None)?;
            let gaps = if w.status == work::Status::Open { work::indexed_artifact_gaps(w) } else { vec![] };
            let action = self.next_step(live, w, &scope, &gaps)?;
            let evidence_status = if !needs_verification(w) {
                "not_applicable"
            } else if gaps.is_empty() {
                "verified"
            } else {
                "gaps"
            };
            let mut result = json!({"scope":scope,"work":w,
                "artifact_gaps":gaps.iter().map(|(_,s)|s).collect::<Vec<_>>(),
                "evidence_status":evidence_status,"next_action":action});
            if !compact {
                let mut row = summary(w);
                row["evidence_status"] = json!(evidence_status);
                let rework = result["next_action"]["kind"] == "rework";
                if evidence_status == "verified" && (rework || result["next_action"]["executable"] == true) {
                    row["next"] = json!(w.next_action());
                } else if result["next_action"]["executable"] == false {
                    row["next"] = Value::String(String::new());
                }
                result["summary"] = row;
            }
            result
        } else {
            let issues = ledger::issues(root, c, None, ledger::View::default())?;
            origins = issues.iter().flat_map(|i| i.carries.iter().cloned()).collect();
            self.require_egress(live, name, &origins)?;
            let acts = crate::act::list_for_briefing(root, &self.state_dir, c)?;
            let mut act_rows = Vec::new();
            for (row, ts, row_origin) in acts.rows {
                if crate::external::check_destination(root, &live.label, live.grant.role.as_deref(), &live.grant.destination, &row_origin).is_ok() {
                    origins.extend(row_origin);
                    act_rows.push((row, ts));
                }
            }
            self.require_egress(live, name, &origins)?;
            let pending: Vec<_> = issues.iter().filter(|i| matches!(i.state.as_str(), "open" | "proposed" | "reopened")).collect();
            let items = agenda::list(root, Some(std::slice::from_ref(c)), &agenda::Window { compartments: None, from: None, to: None, closed: false })?;
            let mut active: Vec<_> =
                works.values().filter(|w| matches!(w.status, work::Status::Open | work::Status::Delivered) && w.matter_ended.is_none()).collect();
            let active_count = active.len() + skipped;
            let rework_count = active.iter().filter(|w| w.rework_note.is_some()).count();
            let act_attention_count = act_rows.iter().filter(|(row, _)| row["status"] == "pending" || row["requires_settlement"] == true).count();
            let (inbox_count, inbox_new_count) = inbox_counts(&live.dir.join(crate::life::INBOX), since);
            active.retain(|w| filter.matches(w));
            active.sort_by_key(|w| order.key(w));
            let preview: Vec<_> = active
                .iter()
                .skip(filter.offset)
                .take(filter.limit)
                .map(|w| {
                    let mut row = list_row(w);
                    if !compact {
                        preview_goal(&mut row, w);
                    }
                    if !compact || w.last_error.is_some() {
                        row["last_error"] = json!(w.last_error.as_deref().map(|e| cpt_client::clip(e, 320)));
                    }
                    row["resume"] = json!({"tool":"resume","arguments":{"id":w.id}});
                    if compact {
                        row["resume"]["arguments"]["compact"] = json!(true);
                    }
                    row
                })
                .collect();
            let end = filter.offset.saturating_add(preview.len());
            let mut out = json!({"scope":scope, "order":order.word(), "active_count":active_count,"active":preview,
                "matched_count":active.len(),"next_offset":(end<active.len()).then_some(end),
                "inbox_count":inbox_count,"rework_count":rework_count,"act_attention_count":act_attention_count,
                "pending_count":pending.len(),"pending_decisions":pending.iter().take(PREVIEW).map(|i|json!({"case":i.case,"issue":i.issue,"state":i.state,"title":cpt_client::clip(&i.title,200)})).collect::<Vec<_>>(),
                "agenda_count":items.len(),"agenda":items.iter().take(PREVIEW).map(|i|json!({"id":i.id,"start":i.start,"title":i.title})).collect::<Vec<_>>()});
            if filter.all_terms {
                // One visible row is not necessarily the only candidate.
                let (hint, mut actions) = match active.len() {
                    0 if self.profile.allows("work_list") => ("check_work_list", vec![json!({"action":"work_list"})]),
                    0 => ("rephrase_or_ask", vec![json!({"action":"rephrase"})]),
                    _ if preview.is_empty() => ("reset_offset", vec![json!({"action":"reset_offset","offset":0})]),
                    1 => ("inspect_resume", vec![json!({"action":"resume","id":preview[0]["id"]})]),
                    _ if preview.len() == active.len() && !preview.iter().any(|row| row["goal_truncated"] == true) => {
                        ("narrow_or_ask", vec![json!({"action":"select","ids":preview.iter().map(|row| &row["id"]).collect::<Vec<_>>()})])
                    }
                    _ => ("narrow_or_ask", vec![json!({"action":"narrow"})]),
                };
                if end < active.len() {
                    actions.push(json!({"action":"next_page","offset":end}));
                }
                actions.push(json!({"action":"clarify"}));
                out["search_hint"] = json!(hint);
                out["search_actions"] = json!(actions);
            }
            if let Some(cutoff) = since {
                let mut reworked_entries: Vec<(i64, Value)> = Vec::new();
                let index_for_rework = crate::index::load(root)?;
                for w in works.values() {
                    let Some(decided_at) = w.decided_at.filter(|t| *t >= cutoff) else { continue };
                    if w.rework_note.is_none() {
                        continue;
                    }
                    let mut w_origins = Origin::new();
                    if w.criteria.iter().any(|cr| matches!(cr, work::Criterion::Artifact(_))) {
                        for (i, criterion) in w.criteria.iter().enumerate() {
                            let work::Criterion::Artifact(path) = criterion else { continue };
                            w_origins.extend(crate::origin::of_path_in(&index_for_rework, path)?);
                            if let Some(hash) = w.evidence.get(&i).and_then(|ev| ev.sha256.as_deref()) {
                                w_origins.extend(crate::origin::of_content_in(&index_for_rework, path, hash)?);
                            }
                        }
                    }
                    if crate::external::check_destination(root, &live.label, live.grant.role.as_deref(), &live.grant.destination, &w_origins).is_err() {
                        continue;
                    }
                    origins.extend(w_origins);
                    reworked_entries.push((
                        decided_at,
                        json!({
                            "id": w.id,
                            "goal": cpt_client::clip(&w.goal, 200),
                            "rework_note": w.rework_note.as_deref().map(|n| cpt_client::clip(n, 320)),
                            "decided_at": decided_at,
                        }),
                    ));
                }
                drop(index_for_rework);
                reworked_entries.sort_by_key(|(ts, _)| Reverse(*ts));
                let reworked_works: Vec<Value> = reworked_entries.into_iter().take(10).map(|(_, v)| v).collect();
                let mut decided_entries: Vec<(i64, Value)> = issues
                    .iter()
                    .filter_map(|i| {
                        let d = i.current.as_ref()?;
                        let ts = cpt_core::clock::parse(&d.recorded_at)?;
                        (ts >= cutoff).then(|| {
                            (
                                ts,
                                json!({
                                    "case": i.case,
                                    "issue": i.issue,
                                    "title": cpt_client::clip(&i.title, 200),
                                    "state": i.state,
                                    "decided_by": d.decided_by.to_string(),
                                    "recorded_at": d.recorded_at,
                                }),
                            )
                        })
                    })
                    .collect();
                decided_entries.sort_by_key(|(ts, _)| Reverse(*ts));
                let decided_issues: Vec<Value> = decided_entries.into_iter().take(10).map(|(_, v)| v).collect();
                let act_updates: Vec<Value> = act_rows
                    .iter()
                    .filter_map(|(row, ts)| {
                        ts.filter(|t| *t >= cutoff).map(|_| {
                            json!({
                                "act": row["act"],
                                "tool": row["tool"],
                                "status": row["status"],
                                "outcome": row["outcome"],
                                "requires_settlement": row["requires_settlement"],
                            })
                        })
                    })
                    .take(10)
                    .collect();
                out["changes"] = json!({
                    "since": cutoff,
                    "inbox_new_count": inbox_new_count,
                    "reworked_works": reworked_works,
                    "decided_issues": decided_issues,
                    "act_updates": act_updates,
                });
            }
            out
        };
        let text = if compact { result.to_string() } else { pretty(&result) };
        if text.len() > MAX_PERCEIVE_OUTPUT_BYTES {
            live.recovery.set(Recovery::TooLarge);
            return Err("work view exceeds 256 KiB; use a smaller page or work_show".into());
        }
        self.audit(live, name, "read", true, None, json!({"work":selected,"derived_from":origins}))?;
        Ok(text)
    }

    fn next_step(&self, live: &Live, w: &work::Work, scope: &Value, gaps: &[(usize, String)]) -> Result<Value, String> {
        use work::Status;
        Ok(match w.status {
            Status::Accepted | Status::Rejected => json!({"kind":"finished","executable":false}),
            _ if w.matter_ended.is_some() => json!({"kind":"matter_ended","executable":false}),
            _ if !scope["held"].is_null() => json!({"kind":"held","executable":false}),
            Status::Delivered => json!({"kind":"review","actor":"person_or_rule","executable":false}),
            Status::Open if scope["read_only_role"] == true => json!({"kind":"read_only_role","executable":false}),
            Status::Open if w.from.is_some() => json!({"kind":"handoff","executable":false}),
            Status::Open => {
                if let Some((i, _)) = gaps.first() {
                    let work::Criterion::Artifact(path) = &w.criteria[*i] else { return Err("invalid artifact criterion".into()) };
                    if !self.role_allows_write(live, path)? {
                        json!({"kind":"path_denied","executable":false})
                    } else if matches!(path.try_exists(), Ok(false)) {
                        let mut step = json!({"kind":"create_artifact","criterion":i,"executable":false});
                        let work_dir = live.dir.join(crate::life::WORK);
                        if self.profile.allows("work_write") && live.grant.mode.allows_tools() && scope["direct_egress_allowed"] == true {
                            if let Ok(rel_work) = path.strip_prefix(&work_dir) {
                                let parts: Vec<_> = rel_work.components().collect();
                                let clean_work = !parts.is_empty()
                                    && parts.len() <= 16
                                    && parts.iter().all(|c| matches!(c, std::path::Component::Normal(p) if !p.to_string_lossy().starts_with('.')));
                                if clean_work {
                                    let rel = path.strip_prefix(&live.dir).unwrap_or(path).to_string_lossy().replace('\\', "/");
                                    step["tool"] = json!("work_write");
                                    step["arguments"] = json!({ "path": rel });
                                }
                            }
                        }
                        step
                    } else if work::open_artifact(path).is_err() {
                        json!({"kind":"artifact_unavailable","criterion":i,"executable":false})
                    } else {
                        let mut step = json!({"kind":"evidence","executable":false});
                        if self.profile.allows("work_evidence") {
                            step["tool"] = json!("work_evidence");
                            step["arguments"] = json!({"id":w.id,"criterion":i});
                            step["executable"] = json!(true);
                        }
                        step
                    }
                } else if w.as_sent_back() {
                    // The evidence holds, and it is of what the reviewer sent back: the next
                    // step is the change, which cpt cannot make or judge.
                    json!({"kind":"rework","executable":false,
                        "rework_note":w.rework_note.as_deref().map(|n| cpt_client::clip(n, 320)),
                        "then":"change what the review asks for and record its evidence; if nothing has to change, deliver with unchanged = why"})
                } else {
                    let mut step = json!({"kind":"deliver","executable":false});
                    if self.profile.allows("work_deliver") {
                        step["tool"] = json!("work_deliver");
                        step["arguments"] = json!({"id":w.id});
                        step["executable"] = json!(true);
                    }
                    step
                }
            }
        })
    }
}
