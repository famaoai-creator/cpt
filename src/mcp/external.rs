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
//! Always exposed: `scope_status` and read-only `do_plan`. Person authority, shell,
//! terminals, talk tools, hosted connectors, label proposals and extension proposals are
//! never offered here.

mod briefing;
mod connectors;
use super::{inspect_bytes, pretty};
use crate::error::CptError;
use crate::external::{self, Grant};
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
use std::time::Duration;

const MAX_DELEGATE_TASK_BYTES: usize = 64 << 10;
const MAX_PERCEIVE_OUTPUT_BYTES: usize = 256 * 1024;

pub struct ExternalServer {
    pub token: String,
    pub config_dir: Option<PathBuf>,
    pub state_dir: PathBuf,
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
        let grant = external::verify(&self.state_dir, &self.token)?;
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
                let msg = if live.grant.mode.allows_delegate() {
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
                     Use briefing when listed for a work overview, scope_status to inspect permissions and do_plan to plan work without changing files. \
                     When direct egress is refused and mode allows delegation, use delegate to run tasks inside cpt's confined session; \
                     answers carrying disallowed origins or held by the send filter are withheld. \
                     This bridge never carries person authority (no shell, terminals, talk, label changes, or approvals). \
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

    fn tool_list(&self) -> Result<Value, String> {
        let live = self.live()?;
        let path = json!({ "type": "string", "description": "file path, relative to the compartment folder or absolute" });
        let id = json!({ "type": "string", "description": "work id, such as w1" });
        let note = json!({ "type": "string", "maxLength":work::MAX_GOAL_BYTES });
        let list = json!({ "type": "array", "maxItems":work::MAX_CRITERIA, "items": { "type": "string" } });
        let mut out = vec![
            tool(
                "scope_status",
                "Inspect this external client grant: compartment, destination, role, mode, expiry, whether direct egress is allowed, and available delegation LLMs.",
                json!({}),
                &[],
                read_only_ann(),
            ),
            tool(
                "do_plan",
                "Read-only cpt do planning locked to this grant's compartment. Returns cpt.do/1 JSON with stage and plan_sha256 without changing any files.",
                json!({
                    "what": { "type": "string", "description": "what you want done" },
                    "file": { "type": "string", "description": "optional file inside this compartment" },
                    "task": { "type": "string", "description": "optional task id from the shelf" },
                    "llm": { "type": "string", "description": "optional LLM connection name" },
                    "lang": { "type": "string", "enum": ["ja", "en"] }
                }),
                &[],
                read_only_ann(),
            ),
        ];
        if live.grant.mode.allows_delegate() {
            out.push(tool(
                "delegate",
                "Run a task inside cpt's confined agent session (cpt run) for this compartment and return its status and facts. The returned answer is withheld if it carries origins disallowed for this destination or is held by cpt's send filter.",
                json!({
                    "task": { "type": "string", "description": "task prompt for the compartment's agent (at most 64 KiB)" },
                    "llm": { "type": "string", "description": "optional LLM connection allowed by the compartment" },
                    "role": { "type": "string", "description": "optional role defined in the compartment label (cannot override a role pinned by the grant)" },
                    "model": { "type": "string" },
                    "effort": { "type": "string" },
                    "resume": { "type": "string", "description": "conversation id from a previous delegate call" },
                    "timeout_seconds": { "type": "integer", "description": "10 to 600, default 300" }
                }),
                &["task"],
                external_action_ann(),
            ));
        }
        if live.grant.mode.allows_tools() {
            out.extend([
                tool(
                    "read",
                    "Text of a document or image (PDF, Word, PowerPoint, Excel, HTML, text; images by OCR). Returning the text is gated as egress to this grant's destination. Optional start_line/end_line (1-based) or offset/limit (UTF-8 bytes) return a slice.",
                    json!({
                        "path": path,
                        "start_line": { "type": "integer", "minimum": 1 },
                        "end_line": { "type": "integer", "minimum": 1 },
                        "offset": { "type": "integer", "minimum": 0 },
                        "limit": { "type": "integer", "minimum": 1, "maximum": MAX_PERCEIVE_OUTPUT_BYTES }
                    }),
                    &["path"],
                    read_only_ann(),
                ),
                tool(
                    "listen",
                    "Transcript of an audio or video file. Returning the transcript is gated as egress to this grant's destination.",
                    json!({ "path": path }),
                    &["path"],
                    read_only_ann(),
                ),
                tool(
                    "list",
                    "List visible files and folders under a readable directory in this compartment (depth 1-8, default 3). Gated as egress to this grant's destination.",
                    json!({ "path": path, "depth": { "type": "integer" } }),
                    &[],
                    read_only_ann(),
                ),
                tool(
                    "search",
                    "Bounded literal search. Without path, searches everything this grant may read: this compartment, common, and the folders active agreements open to it; scope (own, common, agreements, all-readable) narrows that. With path, searches that one folder only (\".\", \"work\", \"../common\", \"../<owner>/<agreement-folder>\"). Optional ignore_case and glob (exact, prefix*, or *suffix). Returns up to 40 snippets; each match has path (relative to the folder searched), compartment and compartment_path (relative to that compartment's folder). A hit is returned only if egress to this grant's destination is allowed for its file's origins; hits that may not go there are left out without a name or snippet.",
                    json!({
                        "path": { "type": "string", "description": "one folder to search, relative to this compartment or absolute; omit to search everything readable" },
                        "scope": { "type": "string", "enum": ["own", "common", "agreements", "all-readable"], "description": "which readable folders to search when path is omitted (default all-readable)" },
                        "query": { "type": "string" },
                        "ignore_case": { "type": "boolean" },
                        "glob": { "type": "string", "maxLength": 128 }
                    }),
                    &["query"],
                    read_only_ann(),
                ),
                tool(
                    "inspect",
                    "Metadata of a file in this compartment (bytes, sha256, BOM, UTF-8 validity, line endings) without its text. Gated as egress to this grant's destination.",
                    json!({ "path": path }),
                    &["path"],
                    read_only_ann(),
                ),
                tool(
                    "definitions",
                    "Read typed definitions installed in this compartment or common. Gated as egress to this grant's destination.",
                    json!({
                        "type": { "type": "string", "description": "cpt.<type>/<version>" },
                        "name": { "type": "string" },
                        "compartment": { "type": "string", "description": "this compartment (default) or common" }
                    }),
                    &[],
                    read_only_ann(),
                ),
                tool(
                    "knowledge_health",
                    "Knowledge health and hygiene summary for this compartment. Gated as egress to this grant's destination.",
                    json!({}),
                    &[],
                    read_only_ann(),
                ),
                tool(
                    "decisions",
                    "Read this compartment's decisions ledger (folded or one issue's history). Gated as egress to this grant's destination including any carried origins.",
                    json!({
                        "case": { "type": "string" },
                        "issue": { "type": "string" },
                        "as_of": { "type": "string" },
                        "known_at": { "type": "string" }
                    }),
                    &[],
                    read_only_ann(),
                ),
                tool(
                    "raise_issue",
                    "Raise an issue in this compartment's decisions ledger (does not decide it).",
                    json!({ "case": { "type": "string" }, "title": { "type": "string" }, "subject": { "type": "string" }, "ref": { "type": "string" } }),
                    &["case", "title"],
                    local_write_ann(),
                ),
                tool(
                    "propose_decision",
                    "Propose a value for an issue in this compartment's decisions ledger (only a person or rule decides).",
                    json!({ "case": { "type": "string" }, "issue": { "type": "string" }, "value": { "description": "text or JSON" }, "reason": { "type": "string" } }),
                    &["case", "issue", "value", "reason"],
                    local_write_ann(),
                ),
                tool("kit_overview", "Check accepted kits with adopted recipes in this compartment. Configuration only. No execution or approval.", json!({}), &[], read_only_ann()),
                tool("briefing", "Scope, active work (review, stuck, then other work), agenda and pending decisions. Default 5 rows, ordered by attention; use next_offset and the same filters/order for more. Resume before acting.", briefing::briefing_filters(), &[], read_only_ann()),
                tool("resume", "Read a work checkpoint with evidence and next action. Does not start a run.", json!({"id":id,"compact":briefing::compact_option()}), &["id"], read_only_ann()),
                tool("work_list", "Search work by id or goal. Use limit and offset for pages. Resume before delivery.", briefing::filters(), &[], read_only_ann()),
                tool("work_show", "Show one work item with its criteria and evidence.", json!({ "id": id }), &["id"], read_only_ann()),
                tool(
                    "work_open",
                    "Open a work item in this compartment with goal and acceptance criteria.",
                    json!({ "goal": { "type": "string" }, "artifacts": list, "checks": list, "asks": list }),
                    &["goal"],
                    local_write_ann(),
                ),
                tool("work_checkpoint", "Save advisory progress on open work. Use Unix seconds. Does not submit or authorize work.",
                    super::tools::checkpoint_fields(&id),
                    &["id","checkpoint"],local_write_ann()),
                tool(
                    "work_evidence",
                    "Record evidence for an artifact criterion (cpt hashes the file itself).",
                    json!({ "id": id, "criterion": { "type": "integer", "minimum":0, "maximum":work::MAX_CRITERIA-1 }, "note": note }),
                    &["id", "criterion"],
                    local_write_ann(),
                ),
                tool(
                    "work_write",
                    "Create or overwrite a UTF-8 file inside this compartment's work/ folder (max 256 KiB). Respects role write paths, refuses symlinks and dotfiles, inherits grant provenance tags, and writes audit records before modifying files.",
                    json!({
                        "path": path,
                        "content": { "type": "string", "maxLength": MAX_PERCEIVE_OUTPUT_BYTES },
                        "overwrite": { "type": "boolean" },
                        "expected_sha256": { "type": "string", "pattern": "^[0-9a-f]{64}$" }
                    }),
                    &["path", "content"],
                    local_write_ann(),
                ),
                tool(
                    "work_handoff_preview",
                    "Read-only preview of an accepted artifact handoff under an active outgoing agreement from this compartment. Never copies files or exposes receiving-compartment state.",
                    json!({
                        "work": id,
                        "criterion": { "type": "integer", "minimum": 0, "maximum": work::MAX_CRITERIA - 1 },
                        "reader": { "type": "string" },
                        "agreement": { "type": "string" }
                    }),
                    &["work", "criterion", "reader", "agreement"],
                    read_only_ann(),
                ),
                tool(
                    "work_deliver",
                    "Deliver a work item for review (only a person or rule reviews it).",
                    json!({ "id": id, "note": note }),
                    &["id"],
                    local_write_ann(),
                ),
                tool("connector_read", "Start or reuse one scoped connector session. Supply the returned session on subsequent reads and act_request. See scope_status.",
                    json!({"connection":{"type":"string"},"tool":{"type":"string"},"args":{"type":"object"},"session":{"type":"string"}}),
                    &["connection","tool"],external_action_ann()),
                tool("connector_close","End the connector session and discard its references.",json!({"session":{"type":"string"}}), &["session"],local_write_ann()),
                tool(
                    "act_request",
                    "Request a declared connector write. Session writes need immediate approval. Check outcome and next_action before continuing. Never retry an unknown outcome.",
                    json!({
                        "connection": { "type": "string" },
                        "tool": { "type": "string" },
                        "args": { "type": "object" },
                        "session": {"type":"string"},
                        "matter": { "type": "string" }
                    }),
                    &["connection", "tool"],
                    external_action_ann(),
                ),
                tool(
                    "agenda",
                    "Read this compartment's agenda (due dates, events, reminders, and expiries). Gated as egress to this grant's destination.",
                    json!({ "all": { "type": "boolean", "description": "include done and cancelled items" } }),
                    &[],
                    read_only_ann(),
                ),
            ]);
            if !live.label.channel.is_empty() && !self.role_read_only(&live).unwrap_or(false) {
                let names: Vec<String> = live
                    .label
                    .channel
                    .iter()
                    .map(|(n, c)| {
                        let to: std::collections::BTreeSet<&String> = c.to.iter().chain(&c.listen).collect();
                        format!("{n} (to: {})", to.into_iter().cloned().collect::<Vec<_>>().join(", "))
                    })
                    .collect();
                out.push(tool(
                    "send",
                    &format!(
                        "Draft an envelope to be sent on one of this compartment's channels: {}. Give text or file (one of them). Nothing is sent immediately: cpt delivers it when the person or a send rule decides.",
                        names.join("; ")
                    ),
                    json!({
                        "channel": { "type": "string", "enum": live.label.channel.keys().collect::<Vec<_>>() },
                        "to": { "type": "string", "description": "where on the channel, as listed" },
                        "text": { "type": "string" },
                        "file": { "type": "string" },
                        "thread": { "type": "string", "description": "optional thread id to reply in" }
                    }),
                    &["channel", "to"],
                    external_draft_ann(),
                ));
            }
        }
        Ok(Value::Array(out))
    }

    fn call(&self, live: &Live, name: &str, a: &Value, lease: Option<&mut Option<Lease>>) -> Result<String, CptError> {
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
        }
        let s = |k: &str| a[k].as_str().ok_or_else(|| CptError::usage(format!("missing '{k}'")));
        let work_id = || briefing::work_id(a);
        let work_note = || -> Result<&str, String> {
            let note = a.get("note").map(|v| v.as_str().ok_or("note must be text")).transpose()?.unwrap_or("");
            if !note.is_empty() {
                crate::name::text_check("work note", note, work::MAX_GOAL_BYTES)?;
            }
            Ok(note)
        };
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
                self.delegate(live, a)
            }
            "read"
            | "listen"
            | "list"
            | "search"
            | "inspect"
            | "definitions"
            | "knowledge_health"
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
                    "list" => self.list(live, a["path"].as_str().unwrap_or("."), a["depth"].as_u64().unwrap_or(3)),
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
                    "knowledge_health" => {
                        self.require_egress(live, "knowledge_health", &Origin::new())?;
                        let v = crate::knowledge::health_with_proposals(
                            &live.grant.root,
                            Some(&self.state_dir),
                            std::slice::from_ref(&live.grant.compartment),
                            crate::clock::now_unix(),
                        )?;
                        self.audit(live, "knowledge_health", "read", true, None, json!({}))?;
                        Ok(pretty(&v))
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
                    "work_show" => {
                        self.require_egress(live, "work_show", &Origin::new())?;
                        let w = work::show(&Self::place(live), work_id()?)?;
                        let origins = self.work_origins(live, name, &w, None)?;
                        self.audit(live, "work_show", "read", true, None, json!({ "work": w.id, "derived_from":origins }))?;
                        Ok(pretty(&w))
                    }
                    "work_open" => {
                        self.require_action(live, "work_open", "write")?;
                        let strings = |key: &str| -> Result<Vec<String>, String> {
                            let Some(raw) = a.get(key) else { return Ok(Vec::new()) };
                            let values = raw.as_array().ok_or_else(|| format!("{key} must be an array of strings"))?;
                            if values.len() > work::MAX_CRITERIA {
                                return Err(format!("too many {key}"));
                            }
                            values.iter().map(|v| v.as_str().map(str::to_owned).ok_or_else(|| format!("{key} must contain only strings"))).collect()
                        };
                        let artifacts = strings("artifacts")?;
                        let checks = strings("checks")?;
                        let asks = strings("asks")?;
                        // A conflict can disclose the id of an existing Work.
                        if !artifacts.is_empty() {
                            self.require_egress(live, name, &Origin::new())?;
                        }
                        for art in &artifacts {
                            if art.len() > work::MAX_CRITERION_BYTES || !crate::name::line_ok(art, work::MAX_CRITERION_BYTES) {
                                return Err("invalid artifact path".into());
                            }
                            let target = crate::locate::locate(Path::new(art), &live.dir)?;
                            if !self.role_allows_write(live, &target.path)? {
                                let msg = format!("role does not allow writing {}", target.path.display());
                                let _ = self.audit(live, "work_open", "write", false, Some(&msg), json!({}));
                                return Err(CptError::refused(msg));
                            }
                        }
                        let mut c: Vec<Criterion> = artifacts.into_iter().map(|p| Criterion::Artifact(p.into())).collect();
                        c.extend(checks.into_iter().map(Criterion::Check));
                        c.extend(asks.into_iter().map(Criterion::Ask));
                        let by = Self::actor(&live.grant);
                        let id = work::open(&Self::place(live), s("goal")?, c, &by)?;
                        self.audit(live, "work_open", "write", true, None, json!({ "work": id }))?;
                        Ok(format!("opened {id}"))
                    }
                    "work_checkpoint" => {
                        self.require_action(live, name, "write")?;
                        self.require_egress(live, name, &Origin::new())?;
                        let id = work_id()?;
                        let mut origins = Origin::new();
                        work::checkpoint(&Self::place(live), id, a["checkpoint"].clone(), &Self::actor(&live.grant), |w| {
                            origins = self.work_origins(live, name, w, None)?;
                            live.recovery.set(Recovery::CheckWork);
                            Ok(())
                        })?;
                        self.audit(live, name, "write", true, None, json!({"work":id,"derived_from":origins}))?;
                        Ok(pretty(&json!({"id":id,"saved":true})))
                    }
                    "work_evidence" => {
                        self.require_action(live, "work_evidence", "write")?;
                        self.require_egress(live, name, &Origin::new())?;
                        let id = work_id()?;
                        let i = a["criterion"]
                            .as_u64()
                            .and_then(|i| usize::try_from(i).ok())
                            .filter(|i| *i < work::MAX_CRITERIA)
                            .ok_or("invalid criterion index")?;
                        let place = Self::place(live);
                        let shown = work::show(&place, id)?;
                        if let Some(Criterion::Artifact(path)) = shown.criteria.get(i) {
                            if !self.role_allows_write(live, &crate::locate::locate(path, &live.dir)?.path)? {
                                let msg = "role does not allow writing this artifact";
                                self.audit(live, name, "write", false, Some(msg), json!({"work":id,"criterion":i}))?;
                                return Err(CptError::refused(msg));
                            }
                        }
                        let mut origins = Origin::new();
                        let e = work::evidence_checked(&place, id, i, work_note()?, &Self::actor(&live.grant), |w, ev| {
                            origins = self.work_origins(live, name, w, ev.sha256.as_deref().map(|hash| (i, hash)))?;
                            Ok(())
                        })?;
                        self.audit(live, name, "write", true, None, json!({"work":id,"criterion":i,"derived_from":origins}))?;
                        Ok(pretty(&e))
                    }
                    "work_write" => return self.work_write(live, a),
                    "work_handoff_preview" => return self.work_handoff_preview(live, a),
                    "work_deliver" => {
                        self.require_action(live, "work_deliver", "write")?;
                        self.require_egress(live, name, &Origin::new())?;
                        let id = work_id()?;
                        let mut origins = Origin::new();
                        work::deliver_checked(&Self::place(live), id, work_note()?, &Self::actor(&live.grant), |w| {
                            origins = self.work_origins(live, name, w, None)?;
                            live.recovery.set(Recovery::CheckWork);
                            Ok(())
                        })?;
                        live.recovery.set(Recovery::Inspect);
                        self.audit(live, name, "write", true, None, json!({"work":id,"derived_from":origins}))?;
                        Ok(format!("{id} delivered for independent review by a person or rule"))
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
        let (delegate_llms, delegate_reason) = if g.mode.allows_delegate() {
            self.delegate_status(live, g.role.as_deref())
        } else {
            (Vec::new(), Some(format!("this grant's mode ({}) does not allow delegate", g.mode.as_str())))
        };
        let delegate_reason = delegate_reason.or_else(|| held.as_ref().map(|_| format!("compartment '{}' is held (see held)", g.compartment)));
        let mut scope = json!({
            "compartment":g.compartment,"destination":g.destination,"role":g.role,"mode":g.mode.as_str(),
            "phase":phase.as_str(),"held":held,"read_only_role":self.role_read_only(live)?,
            "expires_in_seconds":g.expires.saturating_sub(now),"direct_egress_allowed":egress.is_ok(),
            "delegate_allowed":delegate_reason.is_none(),"delegate_reason":delegate_reason
        });
        if let Some(renewal) = g.renewal(now) {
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

    fn delegate(&self, live: &Live, a: &Value) -> Result<String, String> {
        let config = self.config_dir.as_deref().ok_or("cpt mcp --external needs its config dir")?;
        let task = a["task"].as_str().ok_or("missing 'task'")?;
        if task.trim().is_empty() || task.len() > MAX_DELEGATE_TASK_BYTES {
            return Err(format!("task must be non-empty and at most {} KiB", MAX_DELEGATE_TASK_BYTES >> 10));
        }
        let me = &live.grant.compartment;
        self.require_action(live, "delegate", "delegate")?;
        let requested_role = a["role"].as_str().filter(|r| !r.is_empty());
        let effective_role = match (&live.grant.role, requested_role) {
            (Some(gr), Some(req)) if gr != req => {
                let msg = format!("grant '{}' pins role '{gr}'; cannot delegate as '{req}'", live.grant.id);
                let _ = self.audit(live, "delegate", "delegate", false, Some(&msg), json!({}));
                return Err(msg);
            }
            (Some(gr), _) => Some(gr.as_str()),
            (None, Some(req)) => {
                if req.contains(':') {
                    let msg = format!("invalid role {req:?}: use a role name defined in compartment '{me}'");
                    let _ = self.audit(live, "delegate", "delegate", false, Some(&msg), json!({}));
                    return Err(msg);
                }
                live.label.role(req)?;
                Some(req)
            }
            (None, None) => None,
        };
        let requested_llm = a["llm"].as_str().filter(|l| !l.is_empty());
        let (chosen_llm, adapter) = crate::ask::agent_for(&live.dir, config, requested_llm, effective_role).map_err(|e| e.to_string())?;
        let exe = crate::ask::exe()?;
        let timeout_secs = a["timeout_seconds"].as_u64().unwrap_or(300).clamp(10, 600);
        let ext_ref = format!("external:{}", live.grant.id);
        let tasks = vec![task.to_owned()];
        let req = crate::ask::Request {
            cpt_exe: &exe,
            cwd: &live.dir,
            llm: Some(&chosen_llm),
            model: a["model"].as_str().filter(|s| !s.is_empty()),
            effort: a["effort"].as_str().filter(|s| !s.is_empty()),
            role: effective_role,
            ext_ref: Some(&ext_ref),
            carries: &[],
            adapter: &*adapter,
            resume: a["resume"].as_str().filter(|s| !s.is_empty()),
            tasks: &tasks,
            turn_timeout: Duration::from_secs(timeout_secs),
            state_dir: Some(&self.state_dir),
            peer_of: None,
            delegated_by: None,
            cancel: None,
        };
        let asked = crate::ask::ask_streaming(&req, None, &mut |_| {})?;
        let turn = asked.turns.first();
        let raw_answer = turn.map(|t| t.answer.as_str()).unwrap_or("");
        let turn_error = turn.and_then(|t| t.error.clone());

        // Everything of the turn that the session chose the words of leaves through one gate: the
        // answer, the turn's error, and the paths and reasons in the facts (a file name or a
        // refused path is text the session wrote). An answer alone is checked as it is.
        let facts = &asked.facts;
        let mut disclosed = raw_answer.to_owned();
        if let Some(e) = &turn_error {
            disclosed.push('\n');
            disclosed.push_str(e);
        }
        if !(facts.written.is_empty() && facts.denied.is_empty() && facts.read_from_others.is_empty()) {
            disclosed.push('\n');
            disclosed.push_str(&json!({ "written": facts.written, "denied": facts.denied, "read_from_others": facts.read_from_others }).to_string());
        }
        // Outbound disclosure gate: origins first, then cpt's send filter.
        let blocked_origins = external::check_origins_for_destination(&live.grant.root, me, &live.grant.destination, &asked.facts.derived_from)?;
        let (answer_out, answer_withheld, withheld_reason, filter_verdict, findings) = if !blocked_origins.is_empty() {
            (
                Value::Null,
                true,
                Some(format!("answer carries data from {} which does not allow egress to '{}'", blocked_origins.join(", "), live.grant.destination)),
                Value::Null,
                json!([]),
            )
        } else {
            let outcome = crate::filter::check(
                &live.grant.root,
                config,
                &self.state_dir,
                me,
                "send",
                disclosed.as_bytes(),
                json!({ "tool": "external_delegate", "grant": live.grant.id, "destination": live.grant.destination, "run": asked.run }),
            )?;
            if outcome.verdict >= crate::filter::Verdict::Hold {
                (Value::Null, true, Some(format!("answer withheld by send filter ({:?})", outcome.verdict)), json!(outcome.verdict), json!(outcome.findings))
            } else {
                (json!(raw_answer), false, None, json!(outcome.verdict), json!(outcome.findings))
            }
        };

        // What is withheld is withheld whole: the error and the facts' paths go with the answer,
        // and only how many there were, and whose information the turn took in, are said.
        let (error_out, facts_out) = if answer_withheld {
            (
                Value::Null,
                json!({
                    "written": [], "denied": [], "read_from_others": [], "derived_from": facts.derived_from,
                    "withheld": { "error": turn_error.is_some(), "written": facts.written.len(), "denied": facts.denied.len(), "read_from_others": facts.read_from_others.len() },
                }),
            )
        } else {
            (json!(turn_error), json!(facts))
        };

        self.audit(
            live,
            "delegate",
            "delegate",
            true,
            withheld_reason.as_deref(),
            json!({
                "run": asked.run,
                "llm": asked.llm,
                "effective_role": effective_role,
                "answer_withheld": answer_withheld,
                "derived_from": asked.facts.derived_from,
            }),
        )?;

        Ok(pretty(&json!({
            "run": asked.run,
            "llm": asked.llm,
            "conversation": asked.conversation,
            "error": error_out,
            "answer": answer_out,
            "answer_withheld": answer_withheld,
            "withheld_reason": withheld_reason,
            "filter_verdict": filter_verdict,
            "findings": findings,
            "facts": facts_out,
        })))
    }

    fn perceive(&self, live: &Live, name: &str, path: &str, args: &Value) -> Result<String, CptError> {
        let me = &live.grant.compartment;
        let (target, d) = crate::access::judge(Some(me), cpt_adapter::Access::Read, Path::new(path), &live.dir)?;
        if !d.allowed || matches!(target.location, crate::locate::Location::Unmanaged) {
            let reason = if d.allowed { format!("{} is outside the managed tree", target.path.display()) } else { d.reason };
            let _ = self.audit(live, name, "read", false, Some(&reason), json!({ "path": target.path }));
            return Err(CptError::refused(reason));
        }
        let mut origins = d.origin;
        if let (Some(agreement), Some(owner)) = (d.agreement, target.location.compartment()) {
            origins.insert(Source { owner: owner.clone(), agreement });
        }
        self.require_egress(live, name, &origins)?;
        let verb: Verb = name.parse()?;
        let who = Who { agent_session: None, run: None, session: Some(me) };
        let env = perceive::Env { config_dir: self.config_dir.as_deref(), state_dir: &self.state_dir };
        let pick = perceive::Pick::default();
        let acted = perceive::act(verb, Path::new(path), None, &live.dir, &who, &env, &pick)?;
        self.audit(live, name, "read", true, None, json!({ "path": target.path, "derived_from": origins }))?;
        let mut text = String::new();
        for p in &acted.results {
            let runs = if p.builtin { "on this machine" } else { "a connection the label allows" };
            text.push_str(&format!("[engine: {} ({runs})]\n{}\n", p.engine, p.text));
        }
        for f in &acted.failed {
            text.push_str(&format!("[engine {} failed: {}]\n", f.engine, f.why));
        }
        let mut text = text.trim_end().to_owned();
        if name == "read" {
            return super::slice_output(&text, args, MAX_PERCEIVE_OUTPUT_BYTES);
        }
        if text.len() > MAX_PERCEIVE_OUTPUT_BYTES {
            let mut cut = MAX_PERCEIVE_OUTPUT_BYTES;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            text.push_str("\n[... truncated at 256 KiB]");
        }
        Ok(text)
    }

    fn list(&self, live: &Live, path: &str, depth: u64) -> Result<String, String> {
        const MAX_ENTRIES: usize = 500;
        let me = &live.grant.compartment;
        let depth = depth.clamp(1, 8) as usize;
        let mut cache = crate::access::JudgeCache::load(&live.grant.root)?;
        let (top, d) = cache.judge(Some(me), cpt_adapter::Access::Read, Path::new(path), &live.dir)?;
        if !d.allowed {
            self.audit(live, "list", "read", false, Some(&d.reason), json!({ "path": top.path }))?;
            return Err(d.reason);
        }
        let mut top_origins = d.origin;
        if let (Some(agreement), Some(owner)) = (d.agreement, top.location.compartment()) {
            top_origins.insert(Source { owner: owner.clone(), agreement });
        }
        self.require_egress(live, "list", &top_origins)?;
        if !top.path.is_dir() {
            return Err(format!("{} is not a folder: read it with read", top.path.display()));
        }
        let mut out: Vec<String> = Vec::new();
        let (mut skipped, mut hidden, mut truncated) = (0usize, 0usize, false);
        let mut stack = vec![(top.path.clone(), 0usize)];
        while let Some((dir, level)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
            for e in entries {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let p = e.path();
                let rel = p.strip_prefix(&top.path).unwrap_or(&p).display().to_string();
                let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
                let entry_allowed = |cache: &mut crate::access::JudgeCache, target: &Path| -> bool {
                    let Ok((resolved, d)) = cache.judge(Some(me), cpt_adapter::Access::Read, target, &live.dir) else {
                        return false;
                    };
                    if !d.allowed {
                        return false;
                    }
                    let mut origins = d.origin;
                    if let (Some(agreement), Some(owner)) = (d.agreement, resolved.location.compartment()) {
                        origins.insert(Source { owner: owner.clone(), agreement });
                    }
                    external::check_destination(&live.grant.root, &live.label, live.grant.role.as_deref(), &live.grant.destination, &origins).is_ok()
                };
                if meta.is_dir() {
                    if !entry_allowed(&mut cache, &p) {
                        skipped += 1;
                        continue;
                    }
                    out.push(format!("{rel}/"));
                    if level + 1 < depth {
                        stack.push((p, level + 1));
                    }
                } else if meta.is_file() {
                    if entry_allowed(&mut cache, &p) {
                        out.push(format!("{rel}  ({} bytes)", meta.len()));
                    } else {
                        hidden += 1;
                    }
                }
                if out.len() >= MAX_ENTRIES {
                    break;
                }
            }
            if out.len() >= MAX_ENTRIES {
                truncated = true;
                break;
            }
        }
        self.audit(live, "list", "read", true, None, json!({ "path": top.path, "derived_from": top_origins }))?;
        out.sort();
        let mut text = format!("{}:\n{}", top.path.display(), out.join("\n"));
        if out.is_empty() {
            text.push_str("(empty)");
        }
        if truncated {
            text.push_str(&format!("\n(stopped at {MAX_ENTRIES} entries: list a folder further down)"));
        }
        if skipped > 0 {
            text.push_str(&format!("\n({skipped} folder(s) you may not read are left out)"));
        }
        if hidden > 0 {
            text.push_str(&format!("\n({hidden} file(s) you may not read are left out)"));
        }
        Ok(text)
    }

    fn search(&self, live: &Live, args: &Value) -> Result<String, CptError> {
        let parsed = super::search::arguments(args).map_err(CptError::usage)?;
        let me = &live.grant.compartment;
        if let Some(path) = &parsed.path {
            // One named folder: refuse the whole search when its origins may
            // not go to this destination, before anything is read.
            let (target, d) = crate::access::judge(Some(me), cpt_adapter::Access::Read, Path::new(path), &live.dir)?;
            if d.allowed {
                let mut top_origins = d.origin;
                if let (Some(agreement), Some(owner)) = (d.agreement, target.location.compartment()) {
                    top_origins.insert(Source { owner: owner.clone(), agreement });
                }
                top_origins.retain(|s| &s.owner != me);
                self.require_egress(live, "search", &top_origins)?;
            } else {
                self.require_egress(live, "search", &Origin::new())?;
            }
        } else {
            // Every readable folder: the destination must be allowed at all,
            // then each hit is kept only when its file's origins may go there.
            self.require_egress(live, "search", &Origin::new())?;
        }
        // Each answer reads every label of the tree, so it is asked once per set
        // of origins; `require_egress` below checks what is returned afresh.
        let asked = std::cell::RefCell::new(std::collections::BTreeMap::<Origin, bool>::new());
        let keep = |origins: &Origin| {
            if let Some(ok) = asked.borrow().get(origins) {
                return *ok;
            }
            let ok = external::check_destination(&live.grant.root, &live.label, live.grant.role.as_deref(), &live.grant.destination, origins).is_ok();
            asked.borrow_mut().insert(origins.clone(), ok);
            ok
        };
        let (text, origins) = super::search::search(&live.grant.root, &live.dir, me, None, Some(&live.grant.id), &parsed, &keep)?;
        self.require_egress(live, "search", &origins)?;
        Ok(text)
    }

    fn work_write(&self, live: &Live, args: &Value) -> Result<String, CptError> {
        const MAX_WORK_DEPTH: usize = 16;
        self.require_action(live, "work_write", "write")?;
        self.require_egress(live, "work_write", &Origin::new())?;
        let raw_path = args["path"].as_str().ok_or_else(|| CptError::usage("missing 'path'"))?;
        if !crate::name::line_ok(raw_path, 4096) {
            return Err(CptError::usage("path must be a non-empty single line without control characters"));
        }
        let content = args["content"].as_str().ok_or_else(|| CptError::usage("missing 'content'"))?;
        if content.len() > MAX_PERCEIVE_OUTPUT_BYTES {
            return Err(CptError::usage(format!("content exceeds {} KiB", MAX_PERCEIVE_OUTPUT_BYTES >> 10)));
        }
        let overwrite = match args.get("overwrite") {
            None | Some(Value::Null) => false,
            Some(v) => v.as_bool().ok_or_else(|| CptError::usage("overwrite must be a boolean"))?,
        };
        let expected_sha256 = match args.get("expected_sha256") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let h =
                    v.as_str().filter(|s| cpt_client::is_sha256(s)).ok_or_else(|| CptError::usage("expected_sha256 must be 64 lowercase hex characters"))?;
                Some(h)
            }
        };
        if expected_sha256.is_some() && !overwrite {
            return Err(CptError::usage("expected_sha256 requires overwrite: true"));
        }
        let me = &live.grant.compartment;
        let (target, d) = crate::access::judge(Some(me), cpt_adapter::Access::Write, Path::new(raw_path), &live.dir)?;
        if !d.allowed || target.location.root() != Some(live.grant.root.as_path()) || target.location.compartment() != Some(me) {
            let reason = if d.allowed { format!("work_write writes only inside compartment '{me}'") } else { d.reason };
            let _ = self.audit(live, "work_write", "write", false, Some(&reason), json!({ "path": target.path }));
            return Err(CptError::refused(reason));
        }
        let work_dir = live.dir.join(crate::life::WORK);
        let rel_work = target.path.strip_prefix(&work_dir).ok().filter(|p| !p.as_os_str().is_empty()).ok_or_else(|| {
            let msg = "work_write writes only inside this compartment's work/ folder";
            let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
            CptError::refused(msg)
        })?;
        let mut depth = 0usize;
        for comp in rel_work.components() {
            depth += 1;
            if depth > MAX_WORK_DEPTH {
                let msg = format!("work_write path depth exceeds {MAX_WORK_DEPTH}");
                let _ = self.audit(live, "work_write", "write", false, Some(&msg), json!({ "path": target.path }));
                return Err(CptError::refused(msg));
            }
            match comp {
                std::path::Component::Normal(part) if !part.to_string_lossy().starts_with('.') => {}
                _ => {
                    let msg = "work_write refuses hidden files, dotfiles, and parent traversal inside work/";
                    let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                    return Err(CptError::refused(msg));
                }
            }
        }
        if !self.role_allows_write(live, &target.path)? {
            let msg = "role does not allow writing this path";
            let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
            return Err(CptError::refused(msg));
        }
        let lock_dir = live.grant.root.join(crate::audit::AUDIT_DIR).join("work-writes");
        crate::platform::create_private_dir(&lock_dir).map_err(|e| CptError::from(cpt_client::files::failed("create", &lock_dir)(e)))?;
        let lock_key = crate::audit::sha256_hex(json!([me.as_str(), rel_work.to_string_lossy().replace('\\', "/")]).to_string().as_bytes());
        let _lock = crate::platform::lock_file(&lock_dir.join(lock_key))?;
        let mut origins = crate::origin::of_session(&live.grant.root, &format!("grant:{}", live.grant.id))?;
        match std::fs::symlink_metadata(&target.path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    let msg = "work_write refuses to write over a symlink or directory";
                    let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                    return Err(CptError::refused(msg));
                }
                if !overwrite {
                    let msg = "file already exists; pass overwrite: true to replace it";
                    let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                    return Err(CptError::refused(msg));
                }
                let existing_origins = crate::origin::of_path(&live.grant.root, &target.path)?;
                self.require_egress(live, "work_write", &existing_origins)?;
                if let Some(expected) = expected_sha256 {
                    let mut file = crate::platform::open_in_place(&target.path).map_err(|e| CptError::refused(format!("cannot verify existing file: {e}")))?;
                    if !file.metadata().is_ok_and(|m| m.is_file()) {
                        let msg = "work_write refuses to write over a symlink or directory";
                        let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                        return Err(CptError::refused(msg));
                    }
                    let mut hasher = cpt_client::Sha256::new();
                    std::io::copy(&mut file, &mut hasher).map_err(|e| CptError::refused(format!("cannot verify existing file: {e}")))?;
                    if hasher.finish_hex() != expected {
                        let msg = "existing file sha256 does not match expected_sha256";
                        let _ = self.audit(live, "work_write", "write", false, Some(msg), json!({ "path": target.path }));
                        return Err(CptError::refused(msg));
                    }
                }
                origins.extend(existing_origins);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if expected_sha256.is_some() {
                    return Err(CptError::refused("expected_sha256 requires an existing file"));
                }
            }
            Err(e) => return Err(CptError::from(cpt_client::files::failed("inspect", &target.path)(e))),
        }
        origins.retain(|s| &s.owner != me);
        let sha256 = crate::audit::sha256_hex(content.as_bytes());
        self.audit(
            live,
            "work_write",
            "write",
            true,
            None,
            json!({
                "path": target.path,
                "content_sha256": sha256,
                "bytes": content.len(),
                "overwrite": overwrite,
                "derived_from": origins,
            }),
        )?;
        crate::platform::write_work_file(&live.grant.root, &work_dir, &target.path, content.as_bytes(), overwrite)
            .map_err(cpt_client::files::failed("write", &target.path))?;
        let rel = target.path.strip_prefix(&live.dir).unwrap_or(&target.path).to_string_lossy().replace('\\', "/");
        Ok(pretty(&json!({
            "path": rel,
            "bytes": content.len(),
            "sha256": sha256,
            "derived_from": origins,
        })))
    }

    fn work_handoff_preview(&self, live: &Live, args: &Value) -> Result<String, CptError> {
        self.require_egress(live, "work_handoff_preview", &Origin::new())?;
        let work_id = args["work"].as_str().filter(|id| crate::name::id_ok(id)).ok_or_else(|| CptError::usage("invalid 'work' id"))?;
        let criterion = args["criterion"]
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .filter(|i| *i < work::MAX_CRITERIA)
            .ok_or_else(|| CptError::usage("invalid 'criterion' index"))?;
        let reader_raw = args["reader"].as_str().ok_or_else(|| CptError::usage("missing 'reader'"))?;
        let reader = CompartmentId::new(reader_raw).map_err(CptError::usage)?;
        let agreement = args["agreement"].as_str().filter(|id| crate::name::reference_ok(id)).ok_or_else(|| CptError::usage("invalid 'agreement' id"))?;
        let me = &live.grant.compartment;
        // Avoid probing whether an arbitrary compartment exists when no active outgoing agreement matches.
        let agreements = crate::agreement::load(&live.grant.root)?;
        let today = crate::clock::today(&live.grant.root)?;
        let mut matched = agreements.iter().filter(|a| a.id == agreement && &a.owner == me && a.reader == reader && a.in_force(&today));
        if matched.next().is_none() || matched.next().is_some() {
            let msg = "no matching active agreement for this handoff";
            let _ = self.audit(live, "work_handoff_preview", "read", false, Some(msg), json!({ "work": work_id, "agreement": agreement }));
            return Err(CptError::refused(msg));
        }
        let place = Self::place(live);
        let w = work::show(&place, work_id)?;
        let origins = self.work_origins(live, "work_handoff_preview", &w, None)?;
        let req = work::transfer::Request { work: work_id, criterion, reader: &reader, agreement };
        let raw = work::transfer::preview(&place, &self.state_dir, &req)?;
        let mut out = json!({
            "owner": raw["owner"],
            "reader": raw["reader"],
            "agreement": raw["agreement"],
            "artifact": raw["artifact"],
            "shared": raw["shared"],
            "stage": raw["stage"],
            "copy_present": raw["copy_present"],
            "plan_sha256": raw["plan_sha256"],
        });
        if raw["stage"] == "planned" {
            out["operator_preview_args"] = json!(["work", "handoff", format!("{work_id}:{criterion}"), reader.as_str(), agreement]);
            out["executable"] = json!(false);
        }
        self.audit(
            live,
            "work_handoff_preview",
            "read",
            true,
            None,
            json!({
                "work": work_id,
                "criterion": criterion,
                "reader": reader,
                "agreement": agreement,
                "stage": raw["stage"],
                "derived_from": origins,
            }),
        )?;
        Ok(pretty(&out))
    }

    fn inspect(&self, live: &Live, path: &str) -> Result<String, String> {
        const MAX_BYTES: u64 = 64 << 20;
        let me = &live.grant.compartment;
        let (target, d) = crate::access::judge(Some(me), cpt_adapter::Access::Read, Path::new(path), &live.dir)?;
        let own = d.allowed && d.agreement.is_none();
        if !d.allowed {
            let _ = self.audit(live, "inspect", "read", false, Some(&d.reason), json!({ "path": target.path }));
            return Err(d.reason);
        }
        if !own {
            let msg = "inspect looks only at your compartment's own files: read this one with read".to_owned();
            let _ = self.audit(live, "inspect", "read", false, Some(&msg), json!({ "path": target.path }));
            return Err(msg);
        }
        self.require_egress(live, "inspect", &d.origin)?;
        let meta = std::fs::symlink_metadata(&target.path).map_err(|e| format!("{}: {e}", target.path.display()))?;
        if !meta.is_file() {
            return Err(format!("{} is not a file", target.path.display()));
        }
        let bytes = crate::access::read_judged(&target.path, MAX_BYTES).map_err(|e| match cpt_client::files::too_large(&e) {
            Some(_) => format!("{} is over {} MiB", target.path.display(), MAX_BYTES >> 20),
            None => format!("cannot read {e}"),
        })?;
        self.audit(live, "inspect", "read", true, None, json!({ "path": target.path, "derived_from": d.origin }))?;
        Ok(pretty(&inspect_bytes(&bytes)))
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
        self.dispatch(msg, None)
    }

    fn dispatch(&self, msg: &Value, lease: Option<&mut Option<Lease>>) -> Option<Value> {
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
                        "tools": {},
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
                                    "tools": {},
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
                let who = || {
                    let g = self.live().ok()?.grant;
                    Some((g.root, json!({ "grant": g.id, "destination": g.destination, "compartment": g.compartment, "role": g.role })))
                };
                let mut recovery = None;
                let r = super::guarded(name, who, || {
                    let live = self.live().inspect_err(|_| recovery = Some(Recovery::Unavailable.details(None)))?;
                    self.call(&live, name, args, lease).map_err(|error| {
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
        let mut input = crate::stdio_rpc::Reader::stdin();
        let mut out = std::io::stdout().lock();
        let mut lease: Option<Lease> = None;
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
            let reply = match cpt_adapter::mcp::message(line.as_bytes()) {
                Ok(msg) => {
                    if msg["method"] == "initialize" {
                        lease = None;
                    }
                    self.dispatch(&msg, Some(&mut lease))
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
