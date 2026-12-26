//! `cpt mcp --external`: an MCP server (stdio, JSON-RPC 2.0) for an external agent using a
//! person-issued [`crate::external::Grant`].
//!
//! Two bridges share one server and one grant:
//! * **Bridge 2 (scoped tools)**: `read`, `listen`, `list`, `search`, `inspect`,
//!   `definitions`, `kit_overview`, `knowledge_health`, `decisions`, `raise_issue`, `propose_decision`,
//!   `work_*` (including `work_write` and `work_handoff_preview`), `connector_read`, `connector_close` and `act_request`. Every returned payload is treated as egress to
//!   `grant.destination` and checked against the compartment label, optional role, and all
//!   carried origin owners before it leaves cpt.
//! * **Bridge 1 (confined delegation)**: `delegate` starts a task inside `cpt run` (where
//!   CPT's hooks and provenance tracking apply) and gates the returned answer with origin
//!   checks and cpt's `send` filter before anything returns to the external client.
//!
//! `scope_status` is always exposed; read-only `do_plan` is exposed where the profile
//! allows it. Person authority, shell, terminals, talk tools and hosted connectors are
//! never offered here. Policy, label, extension and MCP setup proposals may be offered
//! as inert queue writes; applying them remains the person's own act outside this bridge.

mod briefing;
mod catalog;
mod connectors;
mod delegate;
mod files;
mod handoff;
mod knowledge_actions;
mod work_actions;
mod write;
use super::{inspect_bytes, pretty};
use crate::error::CptError;
use crate::external::{self, Grant, Profile, TokenSource};
use crate::hook::Who;
use crate::label::{CompartmentId, Label};
use crate::origin::{Origin, Source};
use crate::perceive::{self, Verb};
use crate::work::{self, Criterion};
use briefing::Recovery;
use connectors::Lease;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const MAX_DELEGATE_TASK_BYTES: usize = 64 << 10;
const MAX_PERCEIVE_OUTPUT_BYTES: usize = 256 * 1024;

#[derive(Clone, PartialEq, Eq)]
struct PinnedScope {
    root: PathBuf,
    compartment: CompartmentId,
    destination: String,
}

pub struct ExternalServer {
    token_source: TokenSource,
    pub config_dir: Option<PathBuf>,
    pub state_dir: PathBuf,
    pub profile: Profile,
    pinned_scope: Mutex<Option<PinnedScope>>,
    jobs: delegate::DelegateJobs,
}

fn required_text<'a>(args: &'a Value, key: &str) -> Result<&'a str, CptError> {
    args[key].as_str().ok_or_else(|| CptError::usage(format!("missing '{key}'")))
}

impl ExternalServer {
    pub fn new(token_source: TokenSource, config_dir: Option<PathBuf>, state_dir: PathBuf, profile: Profile) -> Self {
        Self { token_source, config_dir, state_dir, profile, pinned_scope: Mutex::new(None), jobs: delegate::DelegateJobs::default() }
    }

    pub fn from_token(token: String, config_dir: Option<PathBuf>, state_dir: PathBuf) -> Self {
        Self::new(TokenSource::Inline(token), config_dir, state_dir, Profile::Full)
    }
}

struct Live {
    grant: Grant,
    dir: PathBuf,
    label: Label,
    recovery: std::cell::Cell<Recovery>,
}

fn read_only_ann() -> Value {
    json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false,
    })
}

fn local_write_ann() -> Value {
    json!({
        "readOnlyHint": false,
        "destructiveHint": false,
        "idempotentHint": false,
        "openWorldHint": false,
    })
}

/// Drafts something that leaves cpt once it is decided: adds only.
fn external_draft_ann() -> Value {
    json!({
        "readOnlyHint": false,
        "destructiveHint": false,
        "idempotentHint": false,
        "openWorldHint": true,
    })
}

/// May change or remove what exists: an agent's run in the compartment, or a connector's write.
fn external_action_ann() -> Value {
    json!({
        "readOnlyHint": false,
        "destructiveHint": true,
        "idempotentHint": false,
        "openWorldHint": true,
    })
}

fn tool(name: &str, description: &str, props: Value, required: &[&str], annotations: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": { "type": "object", "properties": props, "required": required },
        "annotations": annotations,
    })
}

fn bundled_skill_entry() -> (cpt_adapter::external_clients::BundledSkill, String, Value) {
    let skill = cpt_adapter::external_clients::bundled_skill();
    let sha256 = format!("sha256:{}", crate::audit::sha256_hex(skill.content.as_bytes()));
    let entry = json!({
        "uri": skill.uri,
        "frontmatter": { "name": skill.name, "description": skill.description },
        "resources": [{ "uri": skill.uri, "digest": sha256, "size": skill.content.len() }],
    });
    (skill, sha256, entry)
}

fn server_info() -> Value {
    json!({ "name": "cpt-external", "version": env!("CARGO_PKG_VERSION") })
}

fn with_modern_meta(mut result: Value, is_modern: bool, cacheable: bool) -> Value {
    if is_modern {
        if let Some(obj) = result.as_object_mut() {
            obj.insert("resultType".into(), json!("complete"));
            // Beside what the result already says there (a failed call's kind).
            let meta = obj.entry("_meta").or_insert_with(|| json!({}));
            meta[cpt_adapter::mcp::MCP_META_SERVER_INFO] = server_info();
            if cacheable {
                obj.insert("ttlMs".into(), json!(0));
                obj.insert("cacheScope".into(), json!("private"));
            }
        }
    }
    result
}

impl ExternalServer {
    fn live(&self) -> Result<Live, String> {
        let token = self.token_source.read(&self.state_dir).map_err(|_| "external grant is invalid, expired, revoked, or unreadable".to_owned())?;
        let grant = external::verify(&self.state_dir, &token)?;
        {
            let mut pinned = self.pinned_scope.lock().unwrap_or_else(|e| e.into_inner());
            let current = PinnedScope { root: grant.root.clone(), compartment: grant.compartment.clone(), destination: grant.destination.clone() };
            match &*pinned {
                None => *pinned = Some(current),
                Some(prev) if prev != &current => {
                    return Err("reloaded external grant changed scope (root, compartment, or destination); reconnect instead".to_owned());
                }
                Some(_) => {}
            }
        }
        let dir = crate::run::compartments(&grant.root)?
            .into_iter()
            .find(|(id, _)| id == &grant.compartment)
            .map(|(_, d)| d)
            .ok_or_else(|| format!("compartment '{}' is not in {}", grant.compartment, grant.root.display()))?;
        let label = crate::label::read(&dir)?;
        Ok(Live { grant, dir, label, recovery: std::cell::Cell::new(Recovery::Inspect) })
    }

    fn actor(g: &Grant) -> String {
        format!("external:{}:{}", g.id, g.destination)
    }

    fn place(live: &Live) -> work::Place {
        work::Place { compartment: live.grant.compartment.clone(), dir: live.dir.clone(), root: live.grant.root.clone() }
    }

    fn audit(&self, live: &Live, tool_name: &str, access: &str, allowed: bool, reason: Option<&str>, extra: Value) -> Result<(), String> {
        let mut event = json!({
            "tool": tool_name,
            "access": access,
            "grant": live.grant.id,
            "destination": live.grant.destination,
            "compartment": live.grant.compartment,
            "role": live.grant.role,
            "allowed": allowed,
            "reason": reason,
        });
        if let (Some(dst), Value::Object(src)) = (event.as_object_mut(), extra) {
            for (k, v) in src {
                dst.entry(k).or_insert(v);
            }
        }
        crate::audit::append(&live.grant.root, &event).map_err(|e| format!("audit log unavailable, so the call is refused: {e}"))?;
        Ok(())
    }

    fn require_egress(&self, live: &Live, tool_name: &str, origins: &Origin) -> Result<(), String> {
        match external::check_destination(&live.grant.root, &live.label, live.grant.role.as_deref(), &live.grant.destination, origins) {
            Ok(()) => Ok(()),
            Err(why) => {
                live.recovery.set(Recovery::Egress);
                let msg = if live.grant.mode.allows_delegate() && self.profile.allows("delegate") {
                    format!(
                        "{why}. Direct tool output cannot be sent to '{}'; check scope_status and use delegate only if available and not held",
                        live.grant.destination
                    )
                } else {
                    format!("{why}. Direct tool output cannot be sent to '{}'", live.grant.destination)
                };
                let _ = self.audit(live, tool_name, "egress", false, Some(&msg), json!({ "derived_from": origins }));
                Err(msg)
            }
        }
    }

    fn hold_reason(&self, live: &Live) -> Result<Option<String>, String> {
        Ok(crate::autonomy::held(&self.state_dir, &[format!("compartment:{}", live.grant.compartment)])?.map(|h| h.reason))
    }

    // Recheck on every action, even if a previous resume recommended it.
    fn require_action(&self, live: &Live, name: &str, access: &str) -> Result<(), String> {
        let (kind, reason) = if let Some(reason) = self.hold_reason(live)? {
            (Recovery::Held, format!("compartment '{}' is held ({reason})", live.grant.compartment))
        } else if name != "delegate" && self.role_read_only(live)? {
            (Recovery::ReadOnly, format!("this grant's role is read-only and cannot use {name}"))
        } else {
            return Ok(());
        };
        live.recovery.set(kind);
        self.audit(live, name, access, false, Some(&reason), json!({}))?;
        Err(reason)
    }

    fn role_read_only(&self, live: &Live) -> Result<bool, String> {
        let Some(r) = &live.grant.role else { return Ok(false) };
        let role = live.label.role(r)?;
        Ok(role.write.as_ref().is_some_and(Vec::is_empty))
    }

    fn role_allows_write(&self, live: &Live, target: &Path) -> Result<bool, String> {
        let Some(r) = &live.grant.role else { return Ok(true) };
        Ok(live.label.role(r)?.writes(&live.dir, target))
    }

    /// The LLMs delegate could use now: none while a name the label allows does not resolve,
    /// because the confined session would fail on that name.
    fn delegate_llms(&self, live: &Live, requested_role: Option<&str>) -> Result<Vec<String>, String> {
        let (llms, reason) = self.delegate_status(live, requested_role);
        Ok(if reason.is_none() { llms } else { Vec::new() })
    }

    /// The LLMs the label allows delegate to ask, and why delegate cannot run now
    /// (`None` when it can). A destination-only name (`kind = "external"`) is not an
    /// LLM candidate and does not block delegate; a name that does not resolve does, and is
    /// named with its fix ([`crate::connect::Connections::blocked`]).
    fn delegate_status(&self, live: &Live, requested_role: Option<&str>) -> (Vec<String>, Option<String>) {
        let me = &live.grant.compartment;
        let Some(config) = self.config_dir.as_deref() else {
            return (Vec::new(), Some("delegate needs cpt's config folder, which this bridge does not have".to_owned()));
        };
        let connections = match crate::connect::Connections::load(config) {
            Ok(c) => c,
            // The load error can quote config lines; this answer leaves cpt, so it
            // names the file to check instead of repeating the error.
            Err(_) => {
                return (
                    Vec::new(),
                    Some("delegate cannot resolve connections: connections.toml cannot be loaded; check it locally with cpt connections list".to_owned()),
                )
            }
        };
        let role = match requested_role {
            Some(r) => match live.label.role(r) {
                Ok(role) => Some(role),
                Err(e) => return (Vec::new(), Some(e)),
            },
            None => None,
        };
        let mut llms = Vec::new();
        let mut allowed_llms = Vec::new();
        for name in &live.label.allow {
            let Some(kind @ crate::connect::Kind::Llm { .. }) = connections.kind(name) else { continue };
            if role.is_some_and(|r| !r.allows(name, true)) {
                continue;
            }
            if !allowed_llms.contains(name) {
                allowed_llms.push(name.clone());
            }
            if crate::adapter::resolve(&kind, config).is_ok_and(|a| a.ask(None).is_some()) && !llms.contains(name) {
                llms.push(name.clone());
            }
        }
        let blocked = connections.blocked(&live.label);
        let reason = if blocked.is_some() {
            blocked
        } else if allowed_llms.is_empty() {
            Some(match requested_role {
                Some(r) => format!("role '{r}' of compartment '{me}' allows no LLM for delegate"),
                None => format!("compartment '{me}' allows no LLM for delegate; add an llm connection or a built-in name to its allow"),
            })
        } else if llms.is_empty() {
            Some(format!("none of the LLMs compartment '{me}' allows ({}) can be asked by delegate", allowed_llms.join(", ")))
        } else {
            None
        };
        (llms, reason)
    }

    fn instructions(&self) -> String {
        match self.live() {
            Ok(live) => {
                let g = &live.grant;
                let egress = match external::check_destination(&g.root, &live.label, g.role.as_deref(), &g.destination, &Origin::new()) {
                    Ok(()) => format!(
                        "Direct tool egress to '{}' is currently allowed by compartment '{}' (origin tags are still checked per file).",
                        g.destination, g.compartment
                    ),
                    Err(why) => format!("Direct tool egress to '{}' is currently refused ({why}).", g.destination),
                };
                format!(
                    "External client bridge for compartment '{}' (grant '{}', destination '{}', mode '{}'). \
                     {egress} \
                     Use briefing when listed for a work overview, scope_status to inspect permissions and do_plan when listed to plan work without changing files. \
                     When direct egress is refused and mode allows delegation, use delegate to run tasks inside cpt's confined session; \
                     answers carrying disallowed origins or held by the send filter are withheld. \
                     This bridge never carries person authority (no shell, terminals, talk, direct configuration changes, or approvals). \
                     The operating guide is also served via MCP resources/read and skills/get at {}.",
                    g.compartment,
                    g.id,
                    g.destination,
                    g.mode.as_str(),
                    cpt_adapter::external_clients::SKILL_URI,
                )
            }
            Err(e) => format!("cpt external MCP bridge is unavailable: {e}"),
        }
    }

    fn call(
        &self,
        live: &Live,
        name: &str,
        a: &Value,
        lease: Option<&mut Option<Lease>>,
        progress_token: Option<&Value>,
        notify: &mut dyn FnMut(Value),
    ) -> Result<String, CptError> {
        let (label, phase) = crate::expiry::of(&live.grant.root, &live.grant.compartment)?;
        if name == "scope_status" {
            if !matches!(phase, cpt_core::expiry::Phase::Open | cpt_core::expiry::Phase::Grace) {
                live.recovery.set(Recovery::Phase);
                return Err(CptError::refused(format!("compartment '{}' is {} (closed to external tools)", live.grant.compartment, phase.as_str())));
            }
        } else {
            crate::expiry::allows(&label, phase, crate::expiry::Use::Tool(name))
                .inspect_err(|_| live.recovery.set(Recovery::Phase))
                .map_err(CptError::refused)?;
            if !self.profile.allows(name) {
                live.recovery.set(Recovery::Mode);
                let msg = format!("profile '{}' does not expose tool '{name}'", self.profile.as_str());
                let _ = self.audit(live, name, "external-tool", false, Some(&msg), json!({}));
                return Err(CptError::refused(msg));
            }
        }
        let s = |k: &str| required_text(a, k);
        let answered: Result<String, String> = match name {
            "scope_status" => self.scope_status(live, phase),
            "do_plan" => self.do_plan(live, a),
            "delegate" => {
                if !live.grant.mode.allows_delegate() {
                    live.recovery.set(Recovery::Mode);
                    let msg = format!("grant '{}' (mode '{}') does not allow delegate", live.grant.id, live.grant.mode.as_str());
                    let _ = self.audit(live, "delegate", "delegate", false, Some(&msg), json!({}));
                    return Err(CptError::refused(msg));
                }
                self.delegate(live, a, progress_token, notify)
            }
            "read"
            | "listen"
            | "list"
            | "search"
            | "inspect"
            | "definitions"
            | "knowledge_health"
            | "flag_knowledge"
            | "propose_knowledge"
            | "propose_autonomy"
            | "propose_mcp_setup"
            | "propose_label_change"
            | "propose_extension_grant"
            | "decisions"
            | "raise_issue"
            | "propose_decision"
            | "kit_overview"
            | "briefing"
            | "resume"
            | "work_list"
            | "work_show"
            | "work_open"
            | "work_checkpoint"
            | "work_write"
            | "work_handoff_preview"
            | "work_evidence"
            | "work_deliver"
            | "connector_read"
            | "connector_close"
            | "act_request"
            | "agenda"
            | "send" => {
                if !live.grant.mode.allows_tools() {
                    live.recovery.set(Recovery::Mode);
                    let msg = format!("grant '{}' (mode '{}') does not allow tool '{name}'", live.grant.id, live.grant.mode.as_str());
                    let _ = self.audit(live, name, "external-tool", false, Some(&msg), json!({}));
                    return Err(CptError::refused(msg));
                }
                match name {
                    "read" | "listen" => return self.perceive(live, name, s("path")?, a),
                    "list" => self.list(live, a),
                    "search" => return self.search(live, a),
                    "inspect" => self.inspect(live, s("path")?),
                    "kit_overview" => {
                        self.require_egress(live, name, &Origin::new())?;
                        if a.as_object().is_some_and(|args| !args.is_empty()) {
                            return Err(CptError::usage("kit_overview takes no arguments"));
                        }
                        let config = self.config_dir.as_deref().ok_or("missing config")?;
                        let c = crate::intake::Compartment { id: live.grant.compartment.clone(), dir: live.dir.clone(), label: live.label.clone() };
                        let preview = || crate::ext::preview(config, &self.state_dir).map_err(|_| "cannot check extensions");
                        let before = preview()?;
                        let v = crate::kit::scoped(&live.grant.root, config, &c, before.accepted)?;
                        let after = preview()?;
                        if after.fingerprint != before.fingerprint
                            || after.accepted != before.accepted
                            || crate::label::read(&live.dir).ok().as_ref() != Some(&live.label)
                        {
                            return Err(CptError::refused("configuration changed during kit inspection, retry"));
                        }
                        self.audit(live, name, "read", true, None, json!({}))?;
                        Ok(pretty(&v))
                    }
                    "definitions" => self.definitions(live, a),
                    "knowledge_health" | "flag_knowledge" | "propose_knowledge" => return self.knowledge_actions(live, name, a),
                    "propose_mcp_setup" => {
                        self.require_action(live, "propose_mcp_setup", "write")?;
                        self.require_egress(live, "propose_mcp_setup", &Origin::new())?;
                        crate::mcp::setup_proposal::propose(
                            &live.grant.root,
                            &self.state_dir,
                            self.config_dir.as_deref(),
                            &live.grant.compartment,
                            &Self::actor(&live.grant),
                            a,
                        )
                    }
                    "propose_autonomy" => {
                        self.require_action(live, "propose_autonomy", "write")?;
                        self.require_egress(live, "propose_autonomy", &Origin::new())?;
                        let rules = s("rules")?;
                        let why = s("why")?;
                        crate::name::text_check("why", why, 500)?;
                        crate::proposal::rules_scoped_to(rules, &live.grant.compartment)?;
                        let config = self.config_dir.as_deref().ok_or("missing config")?;
                        self.audit(
                            live,
                            "propose_autonomy",
                            "write",
                            true,
                            None,
                            json!({ "rules_sha256": crate::audit::sha256_hex(rules.as_bytes()), "rules_bytes": rules.len() }),
                        )?;
                        let p = crate::proposal::propose_policy(
                            &live.grant.root,
                            config,
                            &self.state_dir,
                            &live.grant.compartment,
                            rules,
                            why,
                            &Self::actor(&live.grant),
                            crate::clock::now_unix(),
                        )?;
                        crate::queue::sync(&live.grant.root, &self.state_dir, crate::clock::now_unix())?;
                        Ok(format!("proposed as {}: it waits in the person's queue for apply or reject; no rule is active until then", p.id))
                    }
                    "propose_label_change" => {
                        self.require_action(live, "propose_label_change", "write")?;
                        self.require_egress(live, "propose_label_change", &Origin::new())?;
                        let text = s("text")?;
                        let why = s("why")?;
                        crate::name::text_check("why", why, 500)?;
                        self.audit(
                            live,
                            "propose_label_change",
                            "write",
                            true,
                            None,
                            json!({ "text_sha256": crate::audit::sha256_hex(text.as_bytes()), "text_bytes": text.len() }),
                        )?;
                        let p = crate::proposal::propose_label(
                            &live.grant.root,
                            &self.state_dir,
                            live.grant.compartment.as_str(),
                            text,
                            why,
                            &Self::actor(&live.grant),
                            crate::clock::now_unix(),
                        )?;
                        crate::queue::sync(&live.grant.root, &self.state_dir, crate::clock::now_unix())?;
                        Ok(format!("proposed as {}: it waits in the person's queue for apply or reject; the label is unchanged until then", p.id))
                    }
                    "propose_extension_grant" => {
                        self.require_action(live, "propose_extension_grant", "write")?;
                        self.require_egress(live, "propose_extension_grant", &Origin::new())?;
                        let name = s("name")?;
                        let text = s("text")?;
                        let why = s("why")?;
                        crate::name::text_check("why", why, 500)?;
                        let config = self.config_dir.as_deref().ok_or("missing config")?;
                        self.audit(
                            live,
                            "propose_extension_grant",
                            "write",
                            true,
                            None,
                            json!({ "extension": name, "text_sha256": crate::audit::sha256_hex(text.as_bytes()), "text_bytes": text.len() }),
                        )?;
                        let p = crate::proposal::propose_ext(
                            &live.grant.root,
                            config,
                            &self.state_dir,
                            &live.grant.compartment,
                            name,
                            text,
                            why,
                            &Self::actor(&live.grant),
                            crate::clock::now_unix(),
                        )?;
                        crate::queue::sync(&live.grant.root, &self.state_dir, crate::clock::now_unix())?;
                        Ok(format!("proposed as {}: it waits in the person's queue for apply or reject; nothing is active until then", p.id))
                    }
                    "decisions" => self.decisions(live, a),
                    "raise_issue" => {
                        self.require_action(live, "raise_issue", "write")?;
                        let by = Self::actor(&live.grant);
                        let i =
                            crate::ledger::raise(&Self::place(live), s("case")?, s("title")?, a["subject"].as_str(), a["ref"].as_str(), &by, Origin::new())?;
                        self.audit(live, "raise_issue", "write", true, None, json!({ "case": s("case")?, "issue": i }))?;
                        Ok(format!("raised {i}"))
                    }
                    "propose_decision" => {
                        self.require_action(live, "propose_decision", "write")?;
                        let v = match &a["value"] {
                            Value::String(t) => crate::ledger::value(t)?,
                            Value::Null => return Err("missing 'value'".into()),
                            other => crate::ledger::value(&other.to_string())?,
                        };
                        let by = Self::actor(&live.grant);
                        let id = crate::ledger::propose(&Self::place(live), s("case")?, s("issue")?, v, Some(s("reason")?), &by, Origin::new())?;
                        self.audit(live, "propose_decision", "write", true, None, json!({ "case": s("case")?, "issue": s("issue")?, "proposal": id }))?;
                        Ok(format!("proposed as {id}: it waits for a person or rule"))
                    }
                    "briefing" | "resume" | "work_list" => self.work_view(live, phase, name, a),
                    "work_show" | "work_open" | "work_checkpoint" | "work_evidence" | "work_write" | "work_handoff_preview" | "work_deliver" => {
                        return self.work_actions(live, name, a)
                    }
                    "connector_close" => {
                        self.require_action(live, name, "act")?;
                        let closed = connectors::close(lease, a)?;
                        self.audit(live, name, "act", true, None, json!({}))?;
                        Ok(closed)
                    }
                    "connector_read" | "act_request" => self.connector(live, name, a, lease),
                    "agenda" => self.agenda(live, a),
                    "send" => self.send(live, a),
                    _ => unreachable!(),
                }
            }
            other => return Err(CptError::not_found(format!("unknown tool {other}"))),
        };
        Ok(answered?)
    }

    fn scope_status(&self, live: &Live, phase: cpt_core::expiry::Phase) -> Result<String, String> {
        let scope = self.scope(live, phase, false)?;
        self.audit(live, "scope_status", "read", true, None, json!({}))?;
        Ok(pretty(&scope))
    }

    fn scope(&self, live: &Live, phase: cpt_core::expiry::Phase, compact: bool) -> Result<Value, String> {
        let g = &live.grant;
        let egress = external::check_destination(&g.root, &live.label, g.role.as_deref(), &g.destination, &Origin::new());
        let now = u64::try_from(crate::clock::now_unix()).unwrap_or(0);
        let held = self.hold_reason(live)?;
        // `delegate_allowed` says delegate can run now, not only that the mode permits
        // it; when it cannot, `delegate_reason` says why and what to change. A hold comes
        // last: what must be changed anyway is said while the hold stands.
        let (delegate_llms, delegate_reason) = if !g.mode.allows_delegate() {
            (Vec::new(), Some(format!("this grant's mode ({}) does not allow delegate", g.mode.as_str())))
        } else if !self.profile.allows("delegate") {
            (Vec::new(), Some(format!("this server's profile ({}) does not expose delegate", self.profile.as_str())))
        } else {
            self.delegate_status(live, g.role.as_deref())
        };
        let delegate_reason = delegate_reason.or_else(|| held.as_ref().map(|_| format!("compartment '{}' is held (see held)", g.compartment)));
        let mut scope = json!({
            "compartment":g.compartment,"destination":g.destination,"role":g.role,"mode":g.mode.as_str(),"profile":self.profile.as_str(),
            "phase":phase.as_str(),"held":held,"read_only_role":self.role_read_only(live)?,
            "expires_in_seconds":g.expires.saturating_sub(now),"direct_egress_allowed":egress.is_ok(),
            "delegate_allowed":delegate_reason.is_none(),"delegate_reason":delegate_reason
        });
        if let Some(mut renewal) = g.renewal(now) {
            if self.profile != Profile::Full {
                if let Some(arr) = renewal.get_mut("preview_args").and_then(Value::as_array_mut) {
                    let pos = arr.iter().position(|v| v == "--dry-run").unwrap_or(arr.len());
                    arr.insert(pos, json!(self.profile.as_str()));
                    arr.insert(pos, json!("--profile"));
                }
            }
            scope["renewal"] = renewal;
        }
        if !compact {
            let (skill, skill_sha256, _) = bundled_skill_entry();
            scope["grant"] = json!(g.id);
            scope["expires"] = json!(g.expires);
            scope["channels"] = json!(live.label.channel.keys().collect::<Vec<_>>());
            if g.mode.allows_tools() && egress.is_ok() {
                scope["capabilities"] = self.capabilities(live, phase, scope["held"].is_null() && scope["read_only_role"] == false)?;
            }
            scope["direct_egress_reason"] = json!(egress.err());
            scope["delegate_llms"] = json!(delegate_llms);
            scope["expiry_notice"] = json!(crate::clock::today(&g.root).ok().and_then(|today| crate::expiry::notice(&live.label, &today)));
            scope["skill_uri"] = json!(skill.uri);
            scope["skill_sha256"] = json!(skill_sha256);
        }
        Ok(scope)
    }

    fn do_plan(&self, live: &Live, a: &Value) -> Result<String, String> {
        let config = self.config_dir.as_deref().ok_or("cpt mcp --external needs its config dir")?;
        let home = cpt_client::env::home().ok_or("HOME is not set")?;
        let exe = std::env::current_exe().ok();
        let file = match a["file"].as_str().filter(|f| !f.is_empty()) {
            None => None,
            Some(f) => {
                let (target, d) = crate::access::judge(Some(&live.grant.compartment), cpt_adapter::Access::Read, Path::new(f), &live.dir)?;
                if !d.allowed || target.location.compartment() != Some(&live.grant.compartment) || target.location.root() != Some(live.grant.root.as_path()) {
                    let msg = format!("do_plan accepts files inside compartment '{}' only", live.grant.compartment);
                    let _ = self.audit(live, "do_plan", "read", false, Some(&msg), json!({ "path": target.path }));
                    return Err(msg);
                }
                self.require_egress(live, "do_plan", &d.origin)?;
                Some(target.path)
            }
        };
        let what = a["what"].as_str().unwrap_or_default().to_owned();
        let ja = match a["lang"].as_str() {
            Some("ja") => true,
            Some("en") => false,
            Some(other) => return Err(format!("invalid lang {other:?}: expected ja or en")),
            None => what.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c)),
        };
        let env = crate::start::Env {
            root: Some(live.grant.root.clone()),
            cwd: live.dir.clone(),
            shelves: crate::start::shelves(&home, exe.as_deref()),
            config: config.to_path_buf(),
            state: self.state_dir.clone(),
            home,
            exe,
            ja,
        };
        let ask = crate::start::Ask {
            what,
            file,
            task: a["task"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
            compartment: Some(live.grant.compartment.to_string()),
            llm: a["llm"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        };
        let plan = crate::start::plan(&env, &ask).map_err(|e| e.to_string())?;
        self.audit(live, "do_plan", "read", true, None, json!({ "stage": plan.stage() }))?;
        Ok(pretty(&plan.answer))
    }

    fn definitions(&self, live: &Live, a: &Value) -> Result<String, String> {
        let me = &live.grant.compartment;
        let target = match a["compartment"].as_str().filter(|c| !c.is_empty()) {
            None => me.clone(),
            Some(c) => CompartmentId::new(c)?,
        };
        if &target != me && !target.is_common() {
            let msg = format!("grant for '{me}' may not read '{target}' definitions: only '{me}' and common");
            let _ = self.audit(live, "definitions", "read", false, Some(&msg), json!({}));
            return Err(msg);
        }
        if !crate::run::compartments(&live.grant.root)?.iter().any(|(id, _)| id == &target) {
            return Err(format!("compartment '{target}' is not in {}", live.grant.root.display()));
        }
        self.require_egress(live, "definitions", &Origin::new())?;
        let text = match (a["type"].as_str(), a["name"].as_str()) {
            (Some(t), Some(n)) => pretty(&crate::defs::show(&live.grant.root, &target, t, n)?),
            (t, None) => pretty(&crate::defs::list(&live.grant.root, Some(std::slice::from_ref(&target)), t)?),
            (None, Some(_)) => return Err("name needs its type".into()),
        };
        self.audit(live, "definitions", "read", true, None, json!({ "target": target }))?;
        Ok(text)
    }

    fn decisions(&self, live: &Live, a: &Value) -> Result<String, String> {
        use crate::ledger::{self, View};
        let me = &live.grant.compartment;
        let t = |k: &str| -> Result<Option<i64>, String> { a[k].as_str().map(|x| ledger::when(x).map(|(_, s)| s)).transpose() };
        let view = View { as_of: t("as_of")?, known_at: t("known_at")? };
        let issues = ledger::issues(&live.grant.root, me, a["case"].as_str(), view)?;
        match a["issue"].as_str() {
            Some(i) => {
                let one = issues.into_iter().find(|x| x.issue == i).ok_or_else(|| format!("no issue {i} (at that time)"))?;
                self.require_egress(live, "decisions", &one.carries)?;
                self.audit(live, "decisions", "read", true, None, json!({ "issue": i, "derived_from": one.carries }))?;
                Ok(pretty(&one))
            }
            None => {
                let carries: Origin = issues.iter().flat_map(|x| x.carries.iter().cloned()).collect();
                self.require_egress(live, "decisions", &carries)?;
                self.audit(live, "decisions", "read", true, None, json!({ "derived_from": carries }))?;
                Ok(pretty(&issues.iter().map(ledger::summary).collect::<Vec<_>>()))
            }
        }
    }

    fn agenda(&self, live: &Live, a: &Value) -> Result<String, String> {
        self.require_egress(live, "agenda", &Origin::new())?;
        let closed = a["all"].as_bool().unwrap_or(false);
        let items = crate::agenda::list(
            &live.grant.root,
            Some(std::slice::from_ref(&live.grant.compartment)),
            &crate::agenda::Window { compartments: None, from: None, to: None, closed },
        )?;
        self.audit(live, "agenda", "read", true, None, json!({ "count": items.len(), "all": closed }))?;
        Ok(pretty(&items))
    }

    fn send(&self, live: &Live, a: &Value) -> Result<String, String> {
        self.require_action(live, "send", "send")?;
        let channel = a["channel"].as_str().ok_or("missing 'channel'")?;
        let to = a["to"].as_str().ok_or("missing 'to'")?;
        let me = &live.grant.compartment;
        let mut origin = Origin::new();
        let text = match (a["text"].as_str(), a["file"].as_str()) {
            (Some(t), None) => t.to_owned(),
            (None, Some(f)) => {
                let (target, d) = crate::access::judge(Some(me), cpt_adapter::Access::Read, Path::new(f), &live.dir)?;
                if !d.allowed {
                    let _ = self.audit(live, "send", "send", false, Some(&d.reason), json!({ "path": target.path }));
                    return Err(d.reason);
                }
                origin.extend(d.origin);
                if let (Some(agreement), Some(owner)) = (d.agreement, target.location.compartment()) {
                    origin.insert(Source { owner: owner.clone(), agreement });
                }
                origin.extend(crate::origin::of_path(&live.grant.root, &target.path)?);
                crate::access::read_judged_text(&target.path, (crate::channel::MAX_TEXT * 4) as u64).map_err(|e| format!("cannot read {e}"))?
            }
            _ => return Err("give text or file, one of them".into()),
        };
        let by = Self::actor(&live.grant);
        let e = crate::channel::compose_for(
            &live.grant.root,
            &self.state_dir,
            me,
            channel,
            to,
            a["thread"].as_str(),
            &text,
            origin,
            &by,
            crate::clock::now_unix(),
            None,
        )
        .map_err(|err| err.to_string())?;
        self.audit(live, "send", "send", true, None, json!({ "channel": channel, "to": to, "envelope": e.id }))?;
        Ok(format!(
            "envelope {} written: not sent yet. cpt sends it when the person or a rule decides{}",
            e.id,
            if e.derived_from.iter().any(|x| &x.owner != me) { " (it carries another compartment's information: a person must release it first)" } else { "" }
        ))
    }

    /// Answer one JSON-RPC message; `None` for notifications.
    pub fn handle(&self, msg: &Value) -> Option<Value> {
        self.dispatch(msg, None, &mut |_| {})
    }

    fn dispatch(&self, msg: &Value, lease: Option<&mut Option<Lease>>, notify: &mut dyn FnMut(Value)) -> Option<Value> {
        let id = msg.get("id")?.clone();
        let is_modern = match cpt_adapter::mcp::validate_modern_meta(msg) {
            Ok(m) => m,
            Err(e) => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": e.error() })),
        };
        let result = match msg["method"].as_str().unwrap_or("") {
            "initialize" => match self.live() {
                Ok(_) => Ok(json!({
                    "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or(cpt_adapter::mcp::MCP_PROTOCOL_VERSION),
                    "capabilities": {
                        "tools": { "listChanged": true },
                        "resources": {},
                        "experimental": { cpt_adapter::mcp::MCP_SKILLS_EXTENSION: {} },
                    },
                    "serverInfo": server_info(),
                    "instructions": self.instructions(),
                })),
                Err(e) => Err(json!({ "code": -32001, "message": e })),
            },
            "server/discover" => {
                if !is_modern {
                    Err(json!({
                        "code": -32602,
                        "message": format!("server/discover requires _meta {} {}", cpt_adapter::mcp::MCP_META_PROTOCOL_VERSION, cpt_adapter::mcp::MCP_MODERN_PROTOCOL_VERSION),
                    }))
                } else {
                    match self.live() {
                        Ok(_) => Ok(with_modern_meta(
                            json!({
                                "supportedVersions": [cpt_adapter::mcp::MCP_MODERN_PROTOCOL_VERSION],
                                "instructions": self.instructions(),
                                "capabilities": {
                                    "tools": { "listChanged": true },
                                    "resources": {},
                                    "extensions": { cpt_adapter::mcp::MCP_SKILLS_EXTENSION: {} },
                                },
                            }),
                            true,
                            true,
                        )),
                        Err(e) => Err(json!({ "code": -32001, "message": e })),
                    }
                }
            }
            "ping" => Ok(with_modern_meta(json!({}), is_modern, false)),
            "tools/list" => match self.tool_list() {
                Ok(tools) => Ok(with_modern_meta(json!({ "tools": tools }), is_modern, true)),
                Err(e) => Err(json!({ "code": -32001, "message": e })),
            },
            "resources/list" => match self.live() {
                Ok(_) => {
                    let (skill, sha256, _) = bundled_skill_entry();
                    Ok(with_modern_meta(
                        json!({
                            "resources": [{
                                "uri": skill.uri,
                                "name": skill.name,
                                "description": skill.description,
                                "mimeType": "text/markdown",
                                "size": skill.content.len(),
                                "_meta": { "sha256": sha256 },
                            }],
                        }),
                        is_modern,
                        true,
                    ))
                }
                Err(e) => Err(json!({ "code": -32001, "message": e })),
            },
            "resources/read" => match self.live() {
                Ok(_) => {
                    let uri = msg["params"]["uri"].as_str();
                    if uri == Some(cpt_adapter::external_clients::SKILL_URI) {
                        let (skill, sha256, _) = bundled_skill_entry();
                        Ok(with_modern_meta(
                            json!({
                                "contents": [{
                                    "uri": skill.uri,
                                    "mimeType": "text/markdown",
                                    "text": skill.content,
                                    "_meta": { "sha256": sha256, "size": skill.content.len() },
                                }],
                            }),
                            is_modern,
                            true,
                        ))
                    } else {
                        Err(json!({
                            "code": -32602,
                            "message": format!("unknown resource URI; only {} is served", cpt_adapter::external_clients::SKILL_URI),
                        }))
                    }
                }
                Err(e) => Err(json!({ "code": -32001, "message": e })),
            },
            "skills/list" => match self.live() {
                Ok(_) => {
                    let (_, _, entry) = bundled_skill_entry();
                    Ok(with_modern_meta(json!({ "skills": [entry] }), is_modern, true))
                }
                Err(e) => Err(json!({ "code": -32001, "message": e })),
            },
            "skills/get" => match self.live() {
                Ok(_) => {
                    let (skill, _, entry) = bundled_skill_entry();
                    let uri = msg["params"]["uri"].as_str();
                    let name = msg["params"]["name"].as_str();
                    let matched = match (uri, name) {
                        (Some(u), Some(n)) => u == skill.uri && n == skill.name,
                        (Some(u), None) => u == skill.uri,
                        (None, Some(n)) => n == skill.name,
                        (None, None) => false,
                    };
                    if matched {
                        Ok(with_modern_meta(json!({ "skill": entry }), is_modern, true))
                    } else {
                        Err(json!({
                            "code": -32602,
                            "message": format!("unknown skill; expected uri {} or name '{}'", skill.uri, skill.name),
                        }))
                    }
                }
                Err(e) => Err(json!({ "code": -32001, "message": e })),
            },
            "tools/call" => {
                let name = msg["params"]["name"].as_str().unwrap_or("");
                let args = &msg["params"]["arguments"];
                let progress_tok = delegate::progress_token(msg);
                let who = || {
                    let g = self.live().ok()?.grant;
                    Some((g.root, json!({ "grant": g.id, "destination": g.destination, "compartment": g.compartment, "role": g.role })))
                };
                let mut recovery = None;
                let r = super::guarded(name, who, || {
                    let live = self.live().inspect_err(|_| recovery = Some(Recovery::Unavailable.details(None)))?;
                    self.call(&live, name, args, lease, progress_tok.as_ref(), notify).map_err(|error| {
                        recovery = Some(self.recovery(&live, name, args));
                        match live.recovery.get() {
                            Recovery::Held | Recovery::ReadOnly | Recovery::Egress => CptError::refused(error.message),
                            _ => error,
                        }
                    })
                });
                let result = r.map(|text| cpt_adapter::mcp::tool_text(&text)).unwrap_or_else(|mut failed| {
                    if let Some(details) = recovery {
                        failed["structuredContent"] = details;
                    }
                    failed
                });
                Ok(with_modern_meta(result, is_modern, false))
            }
            m => Err(json!({ "code": -32601, "message": format!("method not found: {m}") })),
        };
        Some(match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
        })
    }

    /// Serve an external MCP client on stdio, one JSON-RPC message per line.
    pub fn serve(&self) -> Result<(), String> {
        struct Shutdown<'a>(&'a delegate::DelegateJobs);
        impl Drop for Shutdown<'_> {
            fn drop(&mut self) {
                self.0.shutdown();
            }
        }
        let _shutdown = Shutdown(&self.jobs);
        let mut input = crate::stdio_rpc::Reader::stdin();
        let mut out = std::io::stdout().lock();
        let mut lease: Option<Lease> = None;
        let mut last_shape: Option<(external::Mode, Option<String>)> = self.live().ok().map(|l| (l.grant.mode, l.grant.role));
        loop {
            let incoming = match &lease {
                Some(active) => input.next(active.until.min(std::time::Instant::now() + Duration::from_secs(5))),
                None => input.wait(),
            };
            let line = match incoming {
                Err(crate::stdio_rpc::Failure::Late) => {
                    if lease.as_ref().is_some_and(|s| !s.valid(self)) {
                        lease = None;
                    }
                    continue;
                }
                Ok(l) => l,
                Err(crate::stdio_rpc::Failure::Ended) => break,
                Err(f) => return Err(f.input_text()),
            };
            if lease.as_ref().is_some_and(|s| !s.valid(self)) {
                lease = None;
            }
            let line = String::from_utf8(line).map_err(|_| "standard input is not UTF-8 text".to_owned())?;
            if line.trim().is_empty() {
                continue;
            }
            let mut emit = |note: Value| {
                let _ = writeln!(out, "{note}").and_then(|_| out.flush());
            };
            let reply = match cpt_adapter::mcp::message(line.as_bytes()) {
                Ok(msg) => {
                    if msg["method"] == "initialize" {
                        lease = None;
                    }
                    let reply = self.dispatch(&msg, Some(&mut lease), &mut emit);
                    if let Ok(fresh) = self.live() {
                        let shape = (fresh.grant.mode, fresh.grant.role);
                        if last_shape.as_ref().is_some_and(|prev| prev != &shape) {
                            emit(json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }));
                        }
                        last_shape = Some(shape);
                    }
                    reply
                }
                Err(unclassified) => {
                    Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": unclassified.code(), "message": unclassified.to_string() } }))
                }
            };
            if let Some(r) = reply {
                writeln!(out, "{r}").and_then(|_| out.flush()).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
}
