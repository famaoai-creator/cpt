use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Class {
    /// Written by the person: what is allowed at all. Not an extension.
    Grant,
    /// Can only refuse, or take away (a gate, a control pack, a role).
    Narrow,
    /// Reads what cpt records; changes nothing (audit follow, a program's `--ref`).
    Observe,
    /// Moves bytes cpt hands it to or from outside (connectors, channels, devices).
    Carry,
    /// Files in, files out, in a box (engines, tool runtimes).
    Compute,
    /// Turns cpt's plan into an agent's or a tool's terms (adapters, drivers): the one class
    /// whose mistake could open more than meant, so it is pinned and compared with the
    /// built-in (`cpt-eval`, tests/wasm_adapter.rs).
    Translate,
}

/// One extension point.
#[derive(Debug, Clone, Serialize)]
pub struct Point {
    pub kind: &'static str,
    pub class: Class,
    /// What it extends.
    pub extends: &'static str,
    /// Where it is declared.
    pub declared_in: &'static str,
    /// What it speaks.
    pub contract: &'static str,
    /// How cpt trusts it.
    pub trust: &'static str,
}

/// Every extension point of cpt (and the person's files that grant, for the whole picture).
pub const POINTS: &[Point] = &[
    Point { kind: "label", class: Class::Grant, extends: "what a compartment's information may reach: allow, roles, intake, recipes, channels", declared_in: "<compartment>/.label.toml", contract: "TOML, checked when read", trust: "the person's file" },
    Point { kind: "agreement", class: Class::Grant, extends: "what flows between compartments, tagged with its origin", declared_in: "<root>/agreements/", contract: "TOML, ratified", trust: "the person ratifies" },
    Point { kind: "autonomy", class: Class::Grant, extends: "what is decided without the person: rules, [[via]]", declared_in: "<config>/autonomy.toml, autonomy.cedar", contract: "TOML / Cedar (schemas/cpt-decisions.cedarschema)", trust: "the person's file; policy_sha256 on every decision" },
    Point { kind: "ledger", class: Class::Grant, extends: "what a decision needs: evidence or not, which evidence confirms, kinds, vias", declared_in: "<config>/ledger.toml", contract: "TOML ([compartment.<id>] per compartment)", trust: "the person's file; policy_sha256 on every decision recorded" },
    Point { kind: "models", class: Class::Observe, extends: "how much context each model takes (for cpt context)", declared_in: "<config>/models.toml", contract: "TOML [model.\"<id>\"] context, output", trust: "only how full a context is read; changes nothing" },
    Point { kind: "gate", class: Class::Narrow, extends: "an operator's yes/no before launches and calls", declared_in: "<config>/gate.toml, gate.cedar", contract: "cpt.gate/1 (schemas/cpt.gate-1.*), Cedar forbid", trust: "can only refuse; recorded in the launch" },
    Point { kind: "pack", class: Class::Narrow, extends: "a guideline's limits on delegated decisions", declared_in: "<config>/controls/<name>.toml|.cedar", contract: "Cedar forbid (schemas/cpt-decisions.cedarschema)", trust: "can only take away (proved: cpt autonomy verify --prove)" },
    Point { kind: "process", class: Class::Narrow, extends: "the shape a matter may take: states, edges and the cause each edge waits for", declared_in: "<config>/processes/<file>; [process.<name>] in a label, sha256 pinned", contract: "cpt.process/1 (cpt process check)", trust: "only narrows: cpt passes an edge on a cause it recorded; a declaration grants nothing" },
    Point { kind: "kit", class: Class::Narrow, extends: "a way of working, packaged (a software factory): processes, sources, and the grants it asks for", declared_in: "<dir>/kit.toml (cpt kit install); installed under <config>/kits/<name>/", contract: "cpt.kit/1, cpt.kit/2 with [requires] (cpt kit check)", trust: "installs only what narrows or computes (pinned, governed); what would grant it only requests: the person adopts it (cpt kit status)" },
    Point { kind: "filter", class: Class::Narrow, extends: "a look at what comes in and goes out, by content (secrets, personal data, injected instructions)", declared_in: "<config>/filters.toml [filter.<id>] (builtin: cpt's own checks)", contract: "cpt.filter/1 (a request file in; pass|flag|hold|refuse and findings on stdout)", trust: "sha256 pin, cpt's box, no network; can only flag, hold for the person or refuse; never rewrites content" },
    Point { kind: "judge", class: Class::Narrow, extends: "a typed judgment (bool, score, choice) a rule asks before deciding, beside its key roles", declared_in: "<config>/judges.toml [judge.<id>]; keys = [\"judge:<id>\"] in a rule", contract: "cpt.judgment/1", trust: "sha256 pin, cpt's box, no network; can only say not yet; every judgment recorded and compared with the person's later decisions" },
    Point { kind: "role", class: Class::Narrow, extends: "a narrower set for one kind of work", declared_in: "[role.<name>] in a label", contract: "TOML", trust: "only narrows the label" },
    Point { kind: "loop", class: Class::Observe, extends: "a program the OS runs again and again for one compartment (an extension's tick), and noticing when it stops", declared_in: "<config>/loops.toml [loop.<name>]", contract: "the program's own; run by cpt loop run (holds, one at a time, timeout, recorded)", trust: "the person's governed file; optional sha256 pin; the program acts only through cpt's commands; stops on a hold" },
    Point { kind: "update", class: Class::Observe, extends: "where a new build of cpt, of a kit's programs or of a tool comes from: its commit, base, checks, merge time, whether a later commit marks it bad", declared_in: "<config>/updates.toml [update.<name>] provenance", contract: "cpt.update-candidate/1 (schemas/cpt.update-candidate-1.schema.json)", trust: "sha256 pin, cleared environment; it only tells: cpt installs on a live update rule naming it, checks, and puts back" },
    Point { kind: "observer", class: Class::Observe, extends: "a program that follows what cpt records", declared_in: "the program's own", contract: "cpt audit follow (schemas/cpt.audit-follow-1), cpt.*/1 answers", trust: "reads; acts only through cpt's commands" },
    Point { kind: "connector", class: Class::Carry, extends: "an MCP server a session calls", declared_in: "<config>/connections.toml (kind = \"connector\"), reads = [...], effects = {...}", contract: "MCP", trust: "a label allows it; its reads are called freely; a write declared in effects passes cpt's one decision (inline, deferred or refused: cpt act); any other tool is refused at the bridge" },
    Point { kind: "bundle-put", class: Class::Carry, extends: "where a backup generation goes besides a plain folder (encrypted storage, a cloud bucket, a backup tool), and its removal there", declared_in: "<config>/backup.toml [put.<name>]; put = \"<name>\" in a label's [backup.<place>]", contract: "cpt.bundle-put/1 (schemas/cpt.bundle-put-1.schema.json): put, remove", trust: "sha256 pin required, cleared environment; carries a generation cpt made, decides nothing; a disposal's removal is recorded only once the worker confirms it" },
    Point { kind: "kit-index", class: Class::Carry, extends: "where kits are found, fetched from and published to (a folder, a git repository, a market's service)", declared_in: "<config>/kit-indexes.toml [index.<name>]", contract: "cpt.kit-index/1 (schemas/cpt.kit-index-1.schema.json): search, fetch, publish", trust: "sha256 pin required, cleared environment; carries artifact folders, decides nothing; the index is never trusted: what is fetched is verified against its manifest and hash, and inspected before install" },
    Point { kind: "channel", class: Class::Carry, extends: "where words go out and come back (a webhook, a program; bundled: cpt-channel-<kind>, e.g. slack)", declared_in: "[channel.<name>] in a label; <config>/channels.toml [backend.<id>]", contract: "cpt.channel/1 (schemas/cpt.channel-1.schema.json)", trust: "carries envelopes cpt decided; program: cleared environment (token, env settings), sha256 pin" },
    Point { kind: "device", class: Class::Carry, extends: "input and lendable output devices", declared_in: "<config>/devices.toml [class.<name>] and [backend.<id>]", contract: "a command with {out} for capture or {file} for output", trust: "a label asks for the device; the person lends it" },
    Point { kind: "intake", class: Class::Carry, extends: "what comes into a compartment (pull, drop, routed, device)", declared_in: "[intake.<name>] in a label", contract: "TOML; pull: read-only connector tools", trust: "the receiving compartment's label" },
    Point { kind: "engine", class: Class::Compute, extends: "reading, listening, speaking, making images, video, music", declared_in: "<config>/connections.toml (kind = \"engine\")", contract: "a command with {in}/{out}/{tmp}", trust: "runs in a box; the data's label allows it; its program's sha256 logged" },
    Point { kind: "source", class: Class::Compute, extends: "a program that observes facts for matters (a CI's checks, a test run)", declared_in: "<config>/sources.toml [source.<id>]", contract: "cpt.fact/1 (a request file in, facts on stdout)", trust: "sha256 pin; runs in cpt's box, reaching only its hosts through the egress door; facts recorded as observed or computed" },
    Point { kind: "tool-runtime", class: Class::Compute, extends: "a program engines use (ffmpeg, whisper)", declared_in: "<config>/tool-runtimes/<id>.json", contract: "descriptor (version, per-OS artifacts)", trust: "artifact sha256, signer; installed by the person" },
    Point { kind: "proof-solver", class: Class::Compute, extends: "the process that answers Cedar proof queries", declared_in: "<config>/proof-solvers.toml [solvers.<name>]", contract: "interactive SMT-LIB 2 on stdin/stdout", trust: "the person accepts the exact configuration; the trusted process supplies proof verdicts outside sessions" },
    Point { kind: "adapter", class: Class::Translate, extends: "a new agent CLI", declared_in: "<config>/connections.toml adapter, adapter_sha256", contract: "crates/cpt-adapter: describe, launch, classify, render, ask, usage", trust: "sha256 pin, no imports, fuel; compared with the built-in" },
    Point { kind: "driver", class: Class::Translate, extends: "how an engine's tool is called and its output read", declared_in: "<config>/connections.toml driver, driver_sha256", contract: "crates/cpt-adapter driver: driver_describe, plan, read, next, read_result", trust: "sha256 pin; every planned step checked by cpt" },
    Point { kind: "mcp-client", class: Class::Translate, extends: "an agent program outside cpt that is given cpt's MCP server: where it keeps its MCP servers and skills, and the form of an entry", declared_in: "<config>/mcp-clients.toml [client.<id>]", contract: "TOML, the form of the bundled clients (crates/cpt-adapter/src/external_clients.toml)", trust: "used only as accepted; paths stay in the person's home, config and application folders; it names no program to run; a grant is issued by the person or a rule (cpt mcp grant)" },
    Point { kind: "client", class: Class::Grant, extends: "a program built on cpt (projects/*): the scopes it keeps state for, whether it is a surface, the contracts it provides to and uses of other extensions, its own settings", declared_in: "<config>/ext/<name>.toml ([cpt] scopes, surface, provides, uses)", contract: "cpt CLI + cpt.*/1 JSON (crates/cpt-client); cpt settings <name>", trust: "the person registers it; it acts only through cpt's commands" },
    Point { kind: "store", class: Class::Carry, extends: "where a client's state is kept (SQLite built in; PostgreSQL / Aurora in the contract)", declared_in: "<config>/store.toml (backend)", contract: "cpt.store/1 (schemas/cpt.store-1.schema.json)", trust: "a key-value table per client and scope, its SQL cpt's own; writes audited" },
    Point { kind: "surface", class: Class::Carry, extends: "where the person sees and answers questions (a TUI, a web page, a bot)", declared_in: "[cpt] surface = true in <config>/ext/<name>.toml", contract: "cpt.dialog/1 pending, answer (schemas/cpt.dialog-1.schema.json)", trust: "carries answers to extensions' questions of its scopes only; never decisions, person_only or another compartment's information" },
    Point { kind: "recipe", class: Class::Grant, extends: "what is done with what comes in", declared_in: "[recipe.<name>] in a label", contract: "TOML, versioned (version = n)", trust: "the person's label" },
];

/// Attach the ABI and resource limits used by the actual loader.
pub fn points() -> Vec<Value> {
    POINTS
        .iter()
        .map(|point| {
            let mut v = json!(point);
            let abi = match point.kind {
                "adapter" => {
                    v["capabilities"] = json!(cpt_adapter::wire::CAPABILITIES);
                    cpt_adapter::wire::ABI_VERSION
                }
                "driver" => {
                    v["payload_bytes_max"] = json!(cpt_adapter::driver::PAYLOAD_BYTES_MAX);
                    cpt_adapter::driver::DRIVER_ABI_VERSION
                }
                _ => return v,
            };
            v["contract"] = json!(format!("WebAssembly ABI {abi} ({})", point.contract));
            v["abi_version"] = json!(abi);
            v["memory_bytes"] = json!(crate::adapter::wasm::MEMORY_BYTES);
            v["fuel"] = json!(crate::adapter::wasm::FUEL);
            v
        })
        .collect()
}
