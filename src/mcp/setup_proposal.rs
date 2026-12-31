//! Shared handling of the MCP tool `propose_mcp_setup` for session and external servers.

use crate::external_setup_plan::GrantSetupRequest;
use crate::label::CompartmentId;
use serde_json::Value;
use std::path::Path;

/// Required arguments of the tool.
pub const REQUIRED: &[&str] = &["destination", "client", "why"];

/// Input schema of `propose_mcp_setup` (shared by session and external MCP servers).
pub fn input_schema() -> serde_json::Value {
    serde_json::json!({
        "destination": { "type": "string", "description": "the model or service this grant is for (for example agy)" },
        "role": { "type": "string", "description": "a role of the compartment, if the grant is narrower" },
        "mode": { "type": "string", "enum": ["tools", "delegate", "both"], "default": "both" },
        "profile": { "type": "string", "enum": ["full", "read", "work", "minimal"], "default": "full" },
        "hours": { "type": "integer", "minimum": 1, "maximum": 168 },
        "client": { "type": "string", "description": "the supported client id whose config would receive the entry" },
        "server_name": { "type": "string", "default": "cpt" },
        "token_storage": { "type": "string", "enum": ["grant-file", "keychain", "inline"], "default": "grant-file" },
        "install_skill": { "type": "boolean", "default": false },
        "force": { "type": "boolean", "default": false, "description": "replace a cpt skill copy the person edited" },
        "why": { "type": "string", "maxLength": 500, "description": "one line the person sees" }
    })
}

/// Validate the requested setup without issuing anything, store it as a proposal, and put it
/// in the person's queue. The answer deliberately names no secret: none exists yet.
pub fn propose(root: &Path, state: &Path, config: Option<&Path>, compartment: &CompartmentId, actor: &str, args: &Value) -> Result<String, String> {
    let fields = input_schema();
    if args.as_object().ok_or("expected MCP setup arguments")?.keys().any(|k| fields.get(k).is_none()) {
        return Err("unknown MCP setup argument; check the tool schema".into());
    }
    let s = |k: &str| -> Result<&str, String> {
        match args.get(k) {
            Some(Value::String(v)) if !v.is_empty() => Ok(v.as_str()),
            Some(Value::Null) | None => Err(format!("missing {k}")),
            Some(Value::String(_)) => Err(format!("missing {k}")),
            Some(_) => Err(format!("{k} must be text")),
        }
    };
    let opt = |k: &str| -> Result<Option<&str>, String> {
        match args.get(k) {
            None => Ok(None),
            Some(Value::String(v)) if !v.is_empty() => Ok(Some(v.as_str())),
            Some(Value::String(_)) => Err(format!("{k} must not be empty")),
            Some(_) => Err(format!("{k} must be text")),
        }
    };
    let flag = |k: &str| -> Result<bool, String> {
        match args.get(k) {
            None => Ok(false),
            Some(Value::Bool(v)) => Ok(*v),
            Some(_) => Err(format!("{k} must be true or false")),
        }
    };
    let destination = s("destination")?;
    let client = s("client")?;
    let why = s("why")?;
    crate::name::text_check("why", why, 500)?;
    let mut mode = crate::external::Mode::Both;
    if let Some(v) = opt("mode")? {
        mode = v.parse().map_err(|e: String| format!("mode: {e}"))?;
    }
    let mut profile = crate::external::Profile::Full;
    if let Some(v) = opt("profile")? {
        profile = v.parse().map_err(|e: String| format!("profile: {e}"))?;
    }
    let mut token_storage = crate::external::TokenStorage::GrantFile;
    if let Some(v) = opt("token_storage")? {
        token_storage = v.parse().map_err(|e: String| format!("token_storage: {e}"))?;
    }
    let hours = match args.get("hours") {
        None => crate::external::DEFAULT_HOURS,
        Some(v) => v.as_u64().ok_or("hours takes a positive number")?,
    };
    let request = GrantSetupRequest {
        compartment: compartment.to_string(),
        destination: destination.to_owned(),
        role: opt("role")?.map(str::to_owned),
        mode,
        profile,
        hours,
        minutes: None,
        token_file: None,
        client: Some(client.to_owned()),
        server_name: opt("server_name")?.unwrap_or("cpt").to_owned(),
        token_storage,
        install_skill: flag("install_skill")?,
        force: flag("force")?,
    };
    let prepared = crate::external_setup_plan::prepare(request, root, state, config)?;
    let payload = prepared.proposal_payload()?;
    let p = crate::proposal::propose_mcp(prepared.root(), state, prepared.compartment(), &payload, why, actor, crate::clock::now_unix())?;
    crate::queue::sync(prepared.root(), state, crate::clock::now_unix())?;
    Ok(format!("proposed as {}: it waits in the person's queue for apply or reject; no grant exists and the client is unchanged until then", p.id))
}
