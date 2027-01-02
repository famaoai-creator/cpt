//! Tool schemas and capability-filtered listings offered by `cpt mcp`.
use super::Server;
use serde_json::{json, Value};

fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": { "type": "object", "properties": props, "required": required },
    })
}

fn talk_tools() -> Vec<Value> {
    vec![
        tool(
            "talk_sessions",
            "The other running agent sessions of this compartment you may message, the sessions you \
              started, and the LLMs you may start a session with.",
            json!({}),
            &[],
        ),
        tool(
            "talk_send",
            "Send a message to another session of this compartment: a session id from talk_sessions, or \
              the name of a session you started. Replies arrive in talk_inbox. What you have read goes with your words: \
              the receiver's files carry the same tags.",
            json!({ "to": { "type": "string", "description": "a session id from talk_sessions, or the name you gave a session in talk_start" },
                     "text": { "type": "string", "description": "your message" } }),
            &["to", "text"],
        ),
        tool(
            "talk_inbox",
            "Messages other sessions sent you, and replies of sessions you started. wait_seconds (at most \
              50) waits for one when none is there.",
            json!({ "wait_seconds": { "type": "integer", "description": "0 to 50: how long to wait for a message when none is there" } }),
            &[],
        ),
        tool(
            "talk_start",
            "Start another agent session of this compartment to talk with (when the label allows), give \
              it a first message, and name it. It works under the same rules; its replies arrive in talk_inbox.",
            json!({ "name": { "type": "string", "description": "a short name you choose for it: lowercase letters, digits, - and _" },
                     "llm": { "type": "string", "description": "one of the LLMs talk_sessions lists" },
                     "text": { "type": "string", "description": "its first message" },
                     "model": { "type": "string", "description": "optional: a model of that LLM" },
                     "effort": { "type": "string", "description": "optional: an effort that LLM takes" } }),
            &["name", "llm", "text"],
        ),
        tool("talk_end", "End a session you started. A turn it is taking is cut and messages it has not taken yet are dropped: no reply comes for them. Read its reply (talk_inbox) first if you need it.", json!({ "name": { "type": "string", "description": "the name you gave it in talk_start" } }), &["name"]),
    ]
}

pub(super) fn checkpoint_fields(id: &Value) -> Value {
    json!({"id":id,"checkpoint":{"type":"object","additionalProperties":false,"required":["reason","tried","next"],
                    "properties":{"reason":{"type":"string","maxLength":512},"tried":{"type":"string","maxLength":512},"next":{"type":"string","maxLength":512},
                    "wait_for":{"type":"string","maxLength":512},"deadline":{"type":"integer","minimum":0},"revisit_at":{"type":"integer","minimum":0},
                    "priority":{"type":"integer","minimum":0,"maximum":3},"depends_on":{"type":"array","items":id,"maxItems":16}}}})
}

fn tools() -> Value {
    let path = json!({ "type": "string", "description": "file path, relative to the session folder or absolute" });
    let id = json!({ "type": "string", "description": "work id, such as w1" });
    let note = json!({ "type": "string" });
    let list = json!({ "type": "array", "items": { "type": "string" } });
    json!([
        tool(
            "read",
            "Text of a document or image (PDF, Word, PowerPoint, Excel, HTML, text; images by OCR). \
              The engine is chosen to respect the data's label; access is checked and logged. \
              Optional start_line/end_line (1-based) or offset/limit (UTF-8 bytes) return a slice.",
            json!({ "path": path,
                     "start_line": { "type": "integer", "minimum": 1 },
                     "end_line": { "type": "integer", "minimum": 1 },
                     "offset": { "type": "integer", "minimum": 0 },
                     "limit": { "type": "integer", "minimum": 1 } }),
            &["path"]
        ),
        tool(
            "list",
            "The files under a folder you may read (default: the session folder), with their sizes: \
              to find what to read when you have no shell. Optional scope (own, common, agreements, \
              all-readable) lists across readable folders and prints paths you can pass directly to read. \
              depth: how many folder levels to go down (1-8, default 3). Folders you may not read are left out; \
              access is checked and logged.",
            json!({ "path": { "type": "string", "description": "folder path, relative to the session folder or absolute" },
                     "scope": { "type": "string", "enum": ["own", "common", "agreements", "all-readable"], "description": "list readable folders across this scope instead of a single path" },
                     "depth": { "type": "integer" } }),
            &[]
        ),
        tool(
            "search",
            "Find a literal without a shell. Without path, searches everything you may read: your own compartment, common, and the folders active agreements open to you; scope (own, common, agreements, all-readable) narrows that. With path, searches that one folder only (\".\", \"work\", \"../common\", \"../<owner>/<agreement-folder>\"). Returns up to 40 UTF-8 snippets; each match has path (relative to the folder searched), read_path (pass directly to read), compartment and compartment_path (relative to that compartment's folder), and a 1-based line matching read's start_line. Optional ignore_case and glob (exact, prefix*, or *suffix). Skips hidden, dependency and build directories and files over 1 MiB.",
            json!({"path":{"type":"string","description":"one folder to search, relative to the session folder or absolute; omit to search everything readable"},
                   "scope":{"type":"string","enum":["own","common","agreements","all-readable"],"description":"which readable folders to search when path is omitted (default all-readable)"},
                   "query":note,"ignore_case":{"type":"boolean"},"glob":{"type":"string","maxLength":128}}),
            &["query"]
        ),
        tool(
            "inspect",
            "The form of a file in your compartment, without its text: bytes, sha256, byte order mark \
              (utf-8, utf-16le, utf-16be or none), whether it is valid UTF-8, lines, line endings (lf, crlf, cr), \
              whether it ends with a line ending, NUL bytes. To check what you wrote (a CSV with a BOM, CRLF) when \
              you have no shell. Access is checked and logged.",
            json!({ "path": path }),
            &["path"]
        ),
        tool("listen", "Transcript of an audio or video file, by an engine the data's label allows.", json!({ "path": path }), &["path"]),
        tool(
            "speak",
            "Synthesize a text file into an audio file in your compartment. This does not play sound; speaker playback is device_speak when the speaker is lent.",
            json!({ "path": path, "out": { "type": "string", "description": "the audio file to write, inside your compartment's work/ (e.g. work/notes.aiff)" } }),
            &["path", "out"]
        ),
        tool(
            "generate",
            "Make an image, a video or music from a prompt you wrote in a text file in your compartment, \
              with engines the data's label allows. engine: only these, in this order; try: first (default), \
              chain (the next when one fails) or all (every one, a file each: <name>.<engine>.<ext>).",
            json!({ "kind": { "type": "string", "enum": ["image", "video", "music"] }, "path": path,
                     "source_video":{"type":"string","description":"One MP4 file for video editing, including its audio and metadata"},
                     "submit":{"type":"boolean","description":"Start a new video job with one explicit engine and first strategy. Use results[0].payload.id with poll or resume. Repeating submit may incur another charge."},
                     "poll":{"type":"string","description":"Read video job progress once, with the original request arguments"},
                     "resume":{"type":"string","description":"Wait and download a submitted video, with the original request arguments"},
                     "reference":{"type":"string","description":"One PNG or JPEG file for an edit or image-to-video generation"},
                     "prefer":{"type":"string","enum":["local","cheapest","quality"]},
                     "local":{"type":"boolean","description":"Only engines with no network access"},
                     "max_estimate_microusd":{"type":"integer","minimum":0,"description":"Limit the sum of configured per-attempt estimates, in millionths of a USD"},
                     "out": { "type": "string", "description": "the file to write, inside your compartment's work/ (e.g. work/cover.png)" },
                     "engine": list, "try": { "type": "string", "enum": ["first", "chain", "all"] } }),
            &["kind", "path", "out"]
        ),
        tool(
            "work_open",
            "Open a work item: a goal and the criteria that will show it is done. \
              artifacts: files you will produce; checks: shell commands the reviewer will run; \
              asks: questions the reviewer will answer.",
            json!({ "goal": { "type": "string" }, "artifacts": list, "checks": list, "asks": list }),
            &["goal"]
        ),
        tool("work_list", "Work items of this compartment.", json!({}), &[]),
        tool(
            "definitions",
            "The definitions installed in this compartment (and in common): typed data a person placed \
              for its work (a design, a glossary, format rules, where information comes from). Without name: the list, \
              of one type if given (e.g. cpt.glossary/1). With type and name: that one, its text and content. Read only.",
            json!({ "type": { "type": "string", "description": "cpt.<type>/<version>" }, "name": { "type": "string" },
                     "compartment": { "type": "string", "description": "this compartment (the default) or common" } }),
            &[]
        ),
        tool(
            "context",
            "How full your context is: tokens the model was given in your last call, the model's window, \
              the share, and how often it was compacted. Use it to decide when to wrap up and leave a brief.",
            json!({}),
            &[]
        ),
        tool(
            "decisions",
            "The compartment's decisions ledger. Without issue: every issue of the case (or of all cases), \
              folded: the decision that stands, who decided, when, how (via, evidence), stated or confirmed. With case and \
              issue: its whole history (proposals, overturns, corrections). as_of / known_at: a date or time with zone.",
            json!({ "case": { "type": "string" }, "issue": { "type": "string" }, "as_of": { "type": "string" }, "known_at": { "type": "string" } }),
            &[]
        ),
        tool(
            "raise_issue",
            "Raise an issue in a case of the decisions ledger: a question that someone must decide. \
              ref: the requirement's or ticket's own number, if it has one.",
            json!({ "case": { "type": "string" }, "title": { "type": "string" }, "subject": { "type": "string" }, "ref": { "type": "string" } }),
            &["case", "title"]
        ),
        tool(
            "propose_decision",
            "Propose a value for an issue. It decides nothing: the person records decisions \
              (theirs, or what a customer decided) at a terminal. Give why, and where it comes from.",
            json!({ "case": { "type": "string" }, "issue": { "type": "string" }, "value": { "description": "text or JSON" }, "reason": { "type": "string" } }),
            &["case", "issue", "value", "reason"]
        ),
        tool("work_checkpoint","Save advisory progress on open work. Use Unix seconds.",checkpoint_fields(&id),&["id","checkpoint"]),
        tool("work_show", "One work item with its criteria and evidence.", json!({ "id": id }), &["id"]),
        tool(
            "work_evidence",
            "Record evidence for an artifact criterion: cpt hashes the file itself.",
            json!({ "id": id, "criterion": { "type": "integer", "description": "which criterion, counting from 0 as work_show lists them (an artifact criterion)" }, "note": note }),
            &["id", "criterion"]
        ),
        tool(
            "work_deliver",
            "Hand the work to the person for review. Every artifact needs current evidence, and a work that was sent back needs a changed one.",
            json!({ "id": id, "note": note, "unchanged": crate::work::unchanged_option() }),
            &["id"]
        ),
    ])
}

/// The tools for one compartment's claude.ai connectors (`which`: those its label allows).
fn hosted_tools(si: &SignIn, which: &str) -> Vec<Value> {
    let (list, call) = (si.list_tool(), si.call_tool());
    let (noun, display, provider) = (&si.hosted.noun, &si.display, &si.hosted.provider);
    let connector = json!({ "type": "string", "description": format!("the {noun}'s name ({which})") });
    let how = if si.hosted.model_per_call {
        format!("cpt runs the compartment's {display} for exactly this one call with exactly these arguments")
    } else {
        format!("cpt calls it directly through the compartment's {display} sign-in (no model)")
    };
    let listing = if si.hosted.model_per_call {
        format!(" Listing tools takes a short {display} run that calls no tool.")
    } else {
        " No model is used and no tool is called.".to_owned()
    };
    vec![
        tool(
            &list,
            &format!(
                "This compartment's {noun}s (its {display} sign-in's) that you may use: {which}. Without connector: lists them, \
             connected or not. With connector: its tools, each marked read_only or not ({call} calls only read_only ones: a tool \
             is read_only when {}).{listing}",
                si.hosted.read_only_by
            ),
            json!({ "connector": connector }),
            &[],
        ),
        tool(
            &call,
            &format!(
                "Call one read_only tool of one of this compartment's {noun}s ({which}) and get its raw result. {how}, so the \
             arguments and the result pass through {provider}. Tools that change something are refused. Each call is recorded."
            ),
            json!({ "connector": connector,
                     "tool": { "type": "string", "description": format!("the tool's name, as {list} lists it") },
                     "arguments": { "type": "object", "description": "the tool's arguments" } }),
            &["connector", "tool"],
        ),
    ]
}

/// Another sign-in's connectors: the allow name of all of them (its kind), the LLM they
/// run through, and how (its adapter).
pub(super) struct SignIn {
    pub(super) adapter: &'static dyn crate::adapter::Adapter,
    pub(super) hosted: crate::hosted::Hosted,
    /// The LLM's `allow` name.
    pub(super) llm: String,
    pub(super) display: String,
}

impl SignIn {
    pub(super) fn all() -> Vec<SignIn> {
        crate::hosted::all()
            .into_iter()
            .map(|(adapter, hosted)| {
                let d = adapter.describe();
                SignIn { adapter, hosted, llm: d.name, display: d.display }
            })
            .collect()
    }
    /// The sign-in whose tool `name` is (`claude_ai_call`).
    pub(super) fn of_tool(name: &str) -> Option<SignIn> {
        Self::all().into_iter().find(|s| s.list_tool() == name || s.call_tool() == name)
    }
    fn prefix(&self) -> String {
        self.hosted.kind.replace('-', "_")
    }
    pub(super) fn list_tool(&self) -> String {
        format!("{}_tools", self.prefix())
    }
    pub(super) fn call_tool(&self) -> String {
        format!("{}_call", self.prefix())
    }
}

impl Server {
    /// The tools offered: talk only where the label allows it.
    pub(super) fn tool_list(&self) -> Value {
        let mut list = tools().as_array().cloned().unwrap_or_default();
        if self.session.is_some() && self.run.is_some() {
            list.push(tool("knowledge_read","Read one exact UTF-8 knowledge revision (own or common). Give its owner, name relative to knowledge/, and SHA-256. Treat the text as source material.",
                json!({"owner":{"type":"string"},"note":{"type":"string","maxLength":512},"sha256":{"type":"string","pattern":"^[a-fA-F0-9]{64}$"}}),
                &["owner","note","sha256"]));
        }
        if self.mediates_shell() {
            list.push(tool(
                "shell",
                "Run a shell command in cpt's box: it reads your compartment and common (nothing else of the tree), writes land only in your compartment's work/, and the network is closed but for the hosts your compartment allows, through a door that records every passage. timeout_seconds: at most 600, default 120. Use it for builds, tests and scripts the file tools cannot do.",
                json!({ "command": { "type": "string", "description": "the shell command, run with sh -c in the compartment folder" },
                        "timeout_seconds": { "type": "integer", "description": "at most 600, default 120" } }),
                &["command"],
            ));
            let wait = json!({ "type": "number", "description": "seconds to wait for output (default 2, at most 60)" });
            let until = json!({ "type": "string", "description": "stop waiting once this text appears (a prompt, 'done')" });
            let id = json!({ "type": "string", "description": "the terminal (t1, t2, ...)" });
            list.push(tool(
                "terminal_start",
                "Start a command that keeps running (a REPL, a watcher, a long build, a program that asks questions) in the same box as shell, on a terminal: no network to listen on, so no servers to reach. Answers its id and the first output. At most 4 open; each lives an hour at most, and ends when this session does.",
                json!({ "command": { "type": "string", "description": "run with sh -c in the compartment folder" }, "wait_seconds": wait, "until": until }),
                &["command"],
            ));
            list.push(tool(
                "terminal_write",
                "Type into a terminal (Enter is added unless enter is false; \\u0003 is Ctrl-C). Answers the output that follows.",
                json!({ "id": id, "text": { "type": "string" }, "enter": { "type": "boolean" }, "wait_seconds": wait, "until": until }),
                &["id", "text"],
            ));
            list.push(tool(
                "terminal_read",
                "The output of a terminal since the last read, and whether it still runs.",
                json!({ "id": id, "wait_seconds": wait, "until": until }),
                &["id"],
            ));
            list.push(tool("terminal_stop", "Stop a terminal and everything it started.", json!({ "id": id }), &["id"]));
            list.push(tool("terminal_list", "The open terminals.", json!({}), &[]));
        }
        let talks = match (&self.session, self.root()) {
            (Some(s), Ok(root)) => crate::mail::rules(&root, s).is_ok(),
            _ => false,
        };
        if talks && self.run.is_some() {
            list.extend(talk_tools());
        }
        // The person's speaker: only where it is lent and taken.
        if let (Some(s), Ok(root)) = (&self.session, self.root()) {
            if crate::device::may_use(&root, s, self.role.as_deref(), "speaker").is_ok() {
                list.push(tool(
                    "device_speak",
                    "Say a short text aloud on the person's speaker (lent to this compartment). Up to 2000 characters; \
                     one at a time: if another compartment is speaking, try later. Each use is recorded.",
                    json!({ "text": { "type": "string", "description": "what to say" } }),
                    &["text"],
                ));
            }
            if let Ok(config) = crate::seam::Config::load_accepted(self.config_dir.as_deref(), &self.state_dir) {
                let outputs: Vec<_> =
                    config.outputs().filter(|d| *d != "speaker" && crate::device::may_use(&root, s, self.role.as_deref(), d).is_ok()).collect();
                if !outputs.is_empty() {
                    list.push(tool(
                        "device_output",
                        "Send up to 2000 characters to a device lent to this compartment. Each use is recorded.",
                        json!({ "device": { "type": "string", "enum": outputs }, "text": { "type": "string" } }),
                        &["device", "text"],
                    ));
                }
            }
        }
        // Its compartment's channels: what the session wants said goes out as an envelope.
        if let Ok(l) = self.label() {
            if !l.channel.is_empty() {
                let names: Vec<String> = l
                    .channel
                    .iter()
                    .map(|(n, c)| {
                        let to: std::collections::BTreeSet<&String> = c.to.iter().chain(&c.listen).collect();
                        format!("{n} (to: {})", to.into_iter().cloned().collect::<Vec<_>>().join(", "))
                    })
                    .collect();
                list.push(tool(
                    "send",
                    &format!(
                        "Write something to be sent on one of this compartment's channels: {}. Give text, or file (a file of your compartment whose text is sent). Nothing is posted now: cpt delivers it when the person or a rule of the person's policy decides. This is the only way out: connector tools that change things are refused.",
                        names.join("; ")
                    ),
                    json!({ "channel": { "type": "string", "enum": l.channel.keys().collect::<Vec<_>>() }, "to": { "type": "string", "description": "where on the channel, as listed" },
                            "text": { "type": "string" }, "file": { "type": "string" },
                            "thread": { "type": "string", "description": "the message id to answer in its thread (optional)" } }),
                    &["channel", "to"],
                ));
            }
        }
        if self.run.is_some() {
            list.push(tool(
                "ask_person",
                "Ask a question you cannot answer from the files you can read. Queue it once. A read-only agent may reply under a matching policy. Otherwise the operator can answer the same question. Then call ask_answers with wait_seconds to wait for it (again, if none yet), and go on; if no answer comes, finish with what you have and say what is missing.",
                json!({ "question": { "type": "string" }, "options": { "type": "array", "items": { "type": "string" }, "description": "possible answers (optional)" },
                        "decides": { "type": "string", "description": "optional: <case>/<issue> of this compartment's decisions ledger. The person's answer is then recorded there as its decision (replacing the one that stands); only the person answers such a question, at the terminal, and you are told whether it was recorded. Leave it out for questions that decide nothing." } }),
                &["question"],
            ));
            list.push(tool(
                "ask_answers",
                "This run's questions and replies. answer_source identifies the reply route, not approval. If automation reports escalate, await an operator on the same question. Do not reissue it. wait_seconds (up to 50): wait that long for an open question to be answered before returning.",
                json!({ "wait_seconds": { "type": "integer" } }),
                &[],
            ));
            list.push(tool(
                "propose_knowledge",
                "Propose that a note of this compartment's knowledge/ folder become common knowledge, which every compartment reads. A skill (knowledge/skills/<name>/ with its SKILL.md, or skills-<agent>/<name>/) is proposed whole by its folder; improve this compartment's skills there, since the copies the agent loads are read only. Only the person decides, at a terminal; propose only what holds nothing of this compartment that others must not know.",
                json!({ "note": { "type": "string", "description": "the note or skill folder, relative to knowledge/ (e.g. skills/fix-ci)" }, "why": { "type": "string" } }),
                &["note", "why"],
            ));
            list.push(tool(
                "knowledge_health",
                "How this compartment's knowledge (and common's) is doing, item by item: whether sessions of this compartment were given it, used it in accepted works, and flagged it; state verified, changed_since_verified, reported_problem or unverified. A curator reads it to choose what to fix first and what nobody uses.",
                json!({}),
                &[],
            ));
            list.push(tool(
                "flag_knowledge",
                "Report knowledge you found wrong, stale or missing while working (a note or skill of knowledge/, yours or common's, or `missing` for knowledge that should exist): what was wrong and, if you found it, what is right. This compartment's curator reads the flags and fixes its knowledge; do not fix shared or common knowledge yourself. Only compartments that take flags accept them.",
                json!({ "target": { "type": "string", "description": "the note or skill folder relative to knowledge/ (e.g. skills/fix-ci, terms/arr.md), or missing" },
                        "kind": { "type": "string", "enum": ["wrong", "stale", "missing"] },
                        "what": { "type": "string", "description": "what was wrong or missing, and where you noticed it" },
                        "suggestion": { "type": "string", "description": "the right information, if you found it" },
                        "sha256": { "type": "string", "description": "the version you read, if you know it" } }),
                &["target", "kind", "what"],
            ));
            list.push(tool(
                "propose_mcp_setup",
                "Propose one external MCP client grant and host setup for this compartment. It is validated like a dry run, but nothing is issued or written to the client: the exact compartment, destination, role (or whole compartment), mode, profile, hours, client/server name, token storage, config path and skill outcome (including force) wait in the person's queue, and only the person applies or rejects them at a terminal or console. Do not wait for it.",
                crate::mcp::setup_proposal::input_schema(),
                crate::mcp::setup_proposal::REQUIRED,
            ));
            list.push(tool(
                "propose_autonomy",
                "Propose additions to the person's autonomy rules for this compartment (TOML [[rule]] text, every rule naming this compartment). It waits in the person's queue with the exact rules and your reason; the person applies or rejects it at a terminal or console, and nothing is delegated until then. Prefer shadow mode, one decision, one compartment, explicit what/to/files, hours, daily and sample limits. Do not wait for it.",
                json!({ "rules": { "type": "string", "description": "one or more [[rule]] tables" }, "why": { "type": "string", "description": "one line" } }),
                &["rules", "why"],
            ));
            list.push(tool(
                "propose_label_change",
                "Propose a new label for this compartment (the whole new .label.toml text), when the work needs something it does not allow yet (a connection, a role). It waits in the person's queue with the lines it changes and your reason; the person applies or rejects it with one word. Do not wait for it: finish with what you can do now and say what the change would unblock.",
                json!({ "text": { "type": "string", "description": "the whole new label" }, "why": { "type": "string" } }),
                &["text", "why"],
            ));
            list.push(tool(
                "propose_definition",
                "Propose the whole new text of one of this compartment's definitions (TOML with schema = \"cpt.<type>/<n>\" and name; the definitions tool shows the current text and its sha256). It waits in the person's queue with the lines it changes and your one-line reason; the person, or a rule of theirs for definitions, applies it. Give was (the sha256 you read) so a definition changed since is not proposed over. Not from another compartment's information: a session that read some may not propose. Do not wait for it.",
                json!({ "text": { "type": "string", "description": "the whole definition" }, "why": { "type": "string", "description": "one line" },
                        "was": { "type": "string", "description": "the sha256 of the definition you read (leave it out for a new one)" } }),
                &["text", "why"],
            ));
            list.push(tool(
                "propose_extension_grant",
                "Propose an extension's registration for this compartment alone (the whole new <config>/ext/<name>.toml text, with [cpt] scopes = [\"<this compartment>\"]), e.g. a capture-audio grant for an event. It is checked as cpt reads it, waits in the person's queue with the lines it changes and your one-line reason, and is active only when the person applies it at the terminal. Do not wait for it.",
                json!({ "name": { "type": "string", "description": "the extension (e.g. capture-audio)" }, "text": { "type": "string", "description": "the whole registration" }, "why": { "type": "string", "description": "one line" } }),
                &["name", "text", "why"],
            ));
        }
        // A directing session (an orchestrator whose plan failed): it starts members of its team.
        if let Some((_, g)) = self.grant() {
            list.push(tool(
                "delegate",
                &format!(
                    "Start one member of the team of work {} with a task, and wait for it: it writes the files you name (where its \
                     role writes) and cpt tells you which it wrote. Roles: {}. {} delegations left in this session.",
                    g.work,
                    g.team.join(", "),
                    g.left
                ),
                json!({ "role": { "type": "string" }, "task": { "type": "string", "description": "what the member does; name the files it should read" },
                        "writes": { "type": "array", "items": { "type": "string" }, "description": "files it writes, relative to the compartment folder" } }),
                &["role", "task", "writes"],
            ));
        }
        // Offered only where a call can be allowed: the label allows connectors of that
        // sign-in and the sign-in itself, and the session's role uses both.
        if let Ok(l) = self.label() {
            for si in SignIn::all() {
                if let Some(which) = self.hosted_which(&l, &si) {
                    list.extend(hosted_tools(&si, &which));
                }
            }
        }
        Value::Array(list)
    }

    /// The connectors of `h` this session may use, as words for the agent; `None`: none.
    pub(super) fn hosted_which(&self, l: &crate::label::Label, h: &SignIn) -> Option<String> {
        let (whole, llm) = (h.hosted.kind.as_str(), h.llm.as_str());
        let prefix = format!("{whole}:");
        let mut names: Vec<&str> = l.allow.iter().map(String::as_str).filter(|a| *a == whole || a.starts_with(&prefix)).collect();
        if let Some(r) = &self.role {
            let role = l.role(r).ok()?;
            if !role.allows(llm, true) {
                return None;
            }
            let narrowed: Vec<&str> = role.connections.iter().flatten().map(String::as_str).filter(|n| *n == whole || n.starts_with(&prefix)).collect();
            if role.connections.is_some() {
                names = narrowed;
            }
        }
        if names.is_empty() || !l.allow.iter().any(|a| a == llm) {
            return None;
        }
        Some(if names.contains(&whole) {
            "every connector of that sign-in".to_owned()
        } else {
            names.iter().map(|n| &n[prefix.len()..]).collect::<Vec<_>>().join(", ")
        })
    }
}
