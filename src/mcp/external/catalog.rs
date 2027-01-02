use super::*;

impl ExternalServer {
    pub(super) fn tool_list(&self) -> Result<Value, String> {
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
                "Read-only cpt do planning locked to this grant's compartment. Returns cpt.do/1 JSON with stage and plan_sha256 without changing any files. Direct use requires egress to this grant's destination.",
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
                "Run a task inside cpt's confined agent session (cpt run) for this compartment and return its status and facts. The returned answer is withheld if it carries origins disallowed for this destination or is held by cpt's send filter. Supports MCP progress notifications, or async execution with submit: true followed by poll/cancel.",
                json!({
                    "task": { "type": "string", "description": "task prompt for the compartment's agent (at most 64 KiB)" },
                    "llm": { "type": "string", "description": "optional LLM connection allowed by the compartment" },
                    "role": { "type": "string", "description": "optional role defined in the compartment label (cannot override a role pinned by the grant)" },
                    "model": { "type": "string" },
                    "effort": { "type": "string" },
                    "resume": { "type": "string", "description": "conversation id from a previous delegate call" },
                    "timeout_seconds": { "type": "integer", "description": "10 to 600, default 300" },
                    "submit": { "type": "boolean", "description": "start the delegated run in the background and return a job id" },
                    "poll": { "type": "string", "description": "check status or retrieve the completed result of a submitted job id" },
                    "cancel": { "type": "string", "description": "cancel a submitted job id" },
                    "wait_seconds": { "type": "integer", "minimum": 0, "maximum": 30, "description": "optional long-poll wait in seconds (default 0)" }
                }),
                &[],
                external_action_ann(),
            ));
        }
        if live.grant.mode.allows_tools() {
            out.extend([
                tool(
                    "read",
                    "Text of a document or image (PDF, Word, PowerPoint, Excel, HTML, text; images by OCR). Returning the text is gated as egress to this grant's destination. Optional start_line/end_line (1-based, matching the file body and search line numbers) or offset/limit (UTF-8 bytes) return a slice.",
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
                    "List visible files and folders under a readable directory in this compartment (depth 1-8, default 3), or across readable folders with scope (own, common, agreements, all-readable). Gated as egress to this grant's destination.",
                    json!({
                        "path": path,
                        "scope": { "type": "string", "enum": ["own", "common", "agreements", "all-readable"], "description": "list readable folders across this scope instead of a single path" },
                        "depth": { "type": "integer" }
                    }),
                    &[],
                    read_only_ann(),
                ),
                tool(
                    "search",
                    "Bounded literal search. Without path, searches everything this grant may read: this compartment, common, and the folders active agreements open to it; scope (own, common, agreements, all-readable) narrows that. With path, searches that one folder only (\".\", \"work\", \"../common\", \"../<owner>/<agreement-folder>\"). Optional ignore_case and glob (exact, prefix*, or *suffix). Returns up to 40 snippets; each match has path (relative to the folder searched), read_path (pass directly to read), compartment and compartment_path (relative to that compartment's folder), and a 1-based line matching read's start_line. A hit is returned only if egress to this grant's destination is allowed for its file's origins; hits that may not go there are left out without a name or snippet.",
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
                    "flag_knowledge",
                    "Report a note or skill as wrong, stale, or missing to this compartment's curator (inbox/flags/). Requires [intake.flags] drop source on the compartment label; inherits grant provenance tags.",
                    json!({
                        "target": { "type": "string", "description": "note or skill path under knowledge/, or 'missing'" },
                        "kind": { "type": "string", "enum": ["wrong", "stale", "missing"] },
                        "what": { "type": "string", "maxLength": 8000 },
                        "suggestion": { "type": "string", "maxLength": 8000 },
                        "sha256": { "type": "string", "pattern": "^[0-9a-f]{64}$" }
                    }),
                    &["target", "kind", "what"],
                    local_write_ann(),
                ),
                tool(
                    "propose_knowledge",
                    "Propose a note or skill from this compartment's knowledge/ folder to be promoted to common (waits for the person's review). Checks the note's origin egress before proposing.",
                    json!({
                        "note": { "type": "string", "description": "path relative to knowledge/" },
                        "why": { "type": "string", "maxLength": 500 }
                    }),
                    &["note", "why"],
                    local_write_ann(),
                ),
                tool(
                    "propose_mcp_setup",
                    "Propose one external MCP client grant and host setup for this grant's compartment. It is validated like a dry run, but nothing is issued or written to the client: the exact compartment, destination, role (or whole compartment), mode, profile, hours, client/server name, token storage, config path and skill outcome (including force) wait in the person's queue, and only the person applies or rejects them at a terminal or console.",
                    crate::mcp::setup_proposal::input_schema(),
                    crate::mcp::setup_proposal::REQUIRED,
                    local_write_ann(),
                ),
                tool(
                    "propose_autonomy",
                    "Propose additions to the person's autonomy rules for this grant's compartment (TOML [[rule]] text, every rule scoped to it). Nothing is delegated now. Where the person let external clients save shadow rules (an external rule with what = [\"save-shadow\"]), rules in shadow mode are saved at once: they decide nothing, and only the person makes them live. Otherwise, and for a live rule, the exact rules wait in the person's queue and only the person applies or rejects them at a terminal or console. Prefer shadow mode, one decision, one compartment, explicit what/to/files, hours, daily and sample limits.",
                    json!({
                        "rules": { "type": "string", "description": "one or more [[rule]] tables" },
                        "why": { "type": "string", "maxLength": 500, "description": "one line" }
                    }),
                    &["rules", "why"],
                    local_write_ann(),
                ),
                tool(
                    "propose_label_change",
                    "Propose the whole new .label.toml text for this grant's compartment. It waits in the person's queue with the lines it changes; only the person applies or rejects it at a terminal or console. Direct use requires egress to this grant's destination; otherwise use delegate.",
                    json!({
                        "text": { "type": "string", "description": "the whole new label" },
                        "why": { "type": "string", "maxLength": 500 }
                    }),
                    &["text", "why"],
                    local_write_ann(),
                ),
                tool(
                    "propose_extension_grant",
                    "Propose an extension registration scoped to this grant's compartment (the whole <config>/ext/<name>.toml text). It is validated but inactive until the person applies it at a terminal or console.",
                    json!({
                        "name": { "type": "string", "description": "the extension name" },
                        "text": { "type": "string", "description": "the whole registration" },
                        "why": { "type": "string", "maxLength": 500 }
                    }),
                    &["name", "text", "why"],
                    local_write_ann(),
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
                    "Raise an issue in this compartment's decisions ledger (does not decide it). Direct use requires egress to this grant's destination.",
                    json!({ "case": { "type": "string" }, "title": { "type": "string" }, "subject": { "type": "string" }, "ref": { "type": "string" } }),
                    &["case", "title"],
                    local_write_ann(),
                ),
                tool(
                    "propose_decision",
                    "Propose a value for an issue in this compartment's decisions ledger (only a person or rule decides). Direct use requires egress to this grant's destination.",
                    json!({ "case": { "type": "string" }, "issue": { "type": "string" }, "value": { "description": "text or JSON" }, "reason": { "type": "string" } }),
                    &["case", "issue", "value", "reason"],
                    local_write_ann(),
                ),
                tool("kit_overview", "Check accepted kits with adopted recipes in this compartment. Configuration only. No execution or approval.", json!({}), &[], read_only_ann()),
                tool("briefing", "Scope, active work (review, stuck, then other work), agenda and pending decisions. Default 5 rows, ordered by attention; use next_offset and the same filters/order for more. With all_terms, search_actions gives read-only suggestions. Resume before acting.", briefing::briefing_filters(), &[], read_only_ann()),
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
                    super::super::tools::checkpoint_fields(&id),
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
                    "Create, overwrite, append, or perform a unique single-match replacement in a UTF-8 file inside this compartment's work/ folder (max 256 KiB). Respects role write paths, refuses symlinks and dotfiles, inherits grant provenance tags, and writes audit records before modifying files.",
                    json!({
                        "path": path,
                        "content": { "type": "string", "maxLength": MAX_PERCEIVE_OUTPUT_BYTES, "description": "full file content, or text to append when append is true" },
                        "overwrite": { "type": "boolean" },
                        "expected_sha256": { "type": "string", "pattern": "^[0-9a-f]{64}$" },
                        "old_text": { "type": "string", "maxLength": MAX_PERCEIVE_OUTPUT_BYTES, "description": "exact text to replace (must occur exactly once)" },
                        "new_text": { "type": "string", "maxLength": MAX_PERCEIVE_OUTPUT_BYTES, "description": "replacement text for old_text" },
                        "append": { "type": "boolean", "description": "append content to the file instead of replacing it" }
                    }),
                    &["path"],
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
                tool("connector_read", "Start or reuse one scoped connector session. Direct use requires egress to this grant's destination. Supply the returned session on subsequent reads and act_request. See scope_status.",
                    json!({"connection":{"type":"string"},"tool":{"type":"string"},"args":{"type":"object"},"session":{"type":"string"}}),
                    &["connection","tool"],external_action_ann()),
                tool("connector_close","End the connector session and discard its references. Direct use requires egress to this grant's destination.",json!({"session":{"type":"string"}}), &["session"],local_write_ann()),
                tool(
                    "act_request",
                    "Request a declared connector write. Session use requires egress to this grant's destination; a stateless answer that may not leave is withheld instead. Session writes need immediate approval. Check outcome and next_action before continuing. Never retry an unknown outcome.",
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
            out.push(tool(
                "waiting",
                "What waits on the person in this compartment, oldest first: open questions of cpt queue (kind, decision, since when, and the text where it may be shown), loops that stalled, and delivery_health (envelopes pending or sending, the oldest sending age, how many will not be posted again on their own, and the class of the last post failure; never an envelope's words). Check it when a cpt-notify bell arrives, and to notice a bell that never arrived. Nothing here can be answered through this bridge. Gated as egress to this grant's destination.",
                waiting::fields(),
                &[],
                read_only_ann(),
            ));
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
                        "Draft an envelope to be sent on one of this compartment's channels: {}. Give text or file (one of them). Direct use requires egress to this grant's destination. Nothing is sent immediately: cpt delivers it when the person or a send rule decides.",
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
        out.retain(|entry| entry["name"].as_str().is_some_and(|n| self.profile.allows(n)));
        Ok(Value::Array(out))
    }
}
