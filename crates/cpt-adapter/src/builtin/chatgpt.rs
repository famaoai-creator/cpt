//! A compartment's ChatGPT connectors (Codex's apps) used from cpt: listed, read and called
//! through Codex's app-server with the compartment's own Codex sign-in, with no model in
//! between.
//!
//! * `app/installed`, then `app/read`: the apps of the sign-in, by name (`app/list` would
//!   page through the whole app directory). OpenAI's own (`connector_openai_*`: plugin
//!   management, safety settings, ...) are marked, so a person sees what is the compartment's.
//! * `app/read` with `includeTools`: an app's tools, each marked `isReadOnly` by OpenAI.
//! * `mcpServer/tool/call` (server `codex_apps`, tool `<app>.<tool>`): one call, the tool's
//!   own answer. It needs a thread; an ephemeral one is started, and no turn is run.
//!
//! The app-server is started in an empty folder with the compartment's `CODEX_HOME`, apps on,
//! no MCP servers and no hooks of its config; a config that defines MCP servers stops the use
//! ([`guard`]). Only tools OpenAI marks read-only are called
//! this way: a call through cpt has no person to approve it.

use crate::hosted::{key, Answer, Called, Connector, Hosted, Message, Op, Session, Step, Tool};
use crate::CHATGPT;
use serde_json::{json, Value};

/// What cpt needs to reach them.
pub fn hosted() -> Hosted {
    Hosted {
        kind: CHATGPT.into(),
        noun: "ChatGPT app".into(),
        provider: "OpenAI".into(),
        home_var: "CODEX_HOME".into(),
        env: Vec::new(),
        signed_in: "auth.json".into(),
        guard: crate::strings(&["config.toml"]),
        leftovers: Vec::new(),
        session: Some(Session {
            argv: crate::strings(&["app-server", "-c", "features.apps=true", "-c", "features.hooks=false", "-c", "mcp_servers={}"]),
            open: vec![
                Message {
                    method: "initialize".into(),
                    params: json!({ "clientInfo": { "name": "cpt", "version": env!("CARGO_PKG_VERSION") } }),
                    notify: false,
                },
                Message { method: "initialized".into(), params: Value::Null, notify: true },
            ],
        }),
        limit_secs: 150,
        model_per_call: false,
        read_only_by: "OpenAI marks it read-only".into(),
    }
}

/// Refuse while the compartment's Codex config defines MCP servers other than cpt's own (or
/// cannot be read): `-c mcp_servers={}` is merged into the file's servers and does not clear
/// them, so the app-server would start them outside cpt's rules. cpt's own server (`cpt`,
/// which cpt writes at each launch of Codex) and a server turned off (`enabled = false`)
/// start nothing of anyone else's.
pub fn guard(name: &str, path: &str, home: &str, text: &str) -> Option<String> {
    if name != "config.toml" {
        return None;
    }
    let v: toml::Table = match toml::from_str(text) {
        Ok(v) => v,
        Err(e) => return Some(format!("{path}: {e}")),
    };
    let servers = |t: &toml::Table| -> Vec<String> {
        match t.get("mcp_servers").map(toml::Value::as_table) {
            None => Vec::new(),
            Some(None) => vec!["mcp_servers".into()],
            Some(Some(m)) => m
                .iter()
                .filter(|(n, d)| *n != "cpt" && d.get("enabled").and_then(toml::Value::as_bool) != Some(false))
                .map(|(n, _)| n.clone())
                .collect(),
        }
    };
    let mut found = servers(&v);
    if let Some(p) = v.get("profiles").and_then(toml::Value::as_table) {
        found.extend(p.values().filter_map(toml::Value::as_table).flat_map(servers));
    }
    (!found.is_empty()).then(|| {
        format!(
            "{path} defines MCP servers ({}) that Codex's app-server would start outside cpt's rules: ChatGPT apps are used \
             from a compartment whose Codex config has none but cpt's; a person removes them (CODEX_HOME={home} codex mcp remove \
             <name>), or takes the connectors that bring them out of the label",
            found.join(", ")
        )
    })
}

/// The name Codex gives an app's tools: its name in lower case, other characters `_`.
pub fn slug(name: &str) -> String {
    let mut s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    while s.contains("__") {
        s = s.replace("__", "_");
    }
    s.trim_matches('_').to_owned()
}

fn app(id: String, name: String, accessible: bool) -> Connector {
    Connector { allow: format!("{CHATGPT}:{}", slug(&name)), vendor_own: id.starts_with("connector_openai_"), id, name, connected: accessible }
}

/// The apps in an `app/list` result.
pub fn parse_apps(result: &Value) -> Vec<Connector> {
    result["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| Some(app(a["id"].as_str()?.to_owned(), a["name"].as_str()?.to_owned(), a["isAccessible"] == true)))
        .collect()
}

fn installed_ids(installed: &Value) -> Vec<String> {
    installed["apps"].as_array().into_iter().flatten().filter_map(|a| a["id"].as_str().map(str::to_owned)).collect()
}

/// The apps of an `app/installed` result, named from `app/read`'s. Those that can be called
/// count as connected.
pub fn parse_installed(installed: &Value, read: &Value) -> Vec<Connector> {
    installed["apps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let id = a["id"].as_str()?.to_owned();
            let named = read["apps"].as_array().into_iter().flatten().find(|r| r["id"] == id.as_str());
            let name = named.and_then(|r| r["name"].as_str()).or(a["runtimeName"].as_str())?.to_owned();
            Some(app(id, name, a["callable"] == true))
        })
        .collect()
}

/// The tools in an `app/read` result.
pub fn parse_tools(result: &Value) -> Vec<Tool> {
    let app = &result["apps"][0];
    let list = app["toolSummaries"].as_array().or_else(|| app["metadata"]["toolSummaries"].as_array());
    list.into_iter()
        .flatten()
        .filter_map(|t| {
            let name = t["name"].as_str()?.to_owned();
            Some(Tool {
                shown: name.clone(),
                name,
                read_only: t["isReadOnly"] == true,
                description: t["description"].as_str().unwrap_or_default().chars().take(300).collect(),
            })
        })
        .collect()
}

/// The accessible app named `wanted` (its name, slug or id).
pub fn find(apps: &[Connector], wanted: &str) -> Result<Connector, String> {
    let w = key(wanted.strip_prefix("chatgpt:").unwrap_or(wanted));
    let usable: Vec<&Connector> = apps.iter().filter(|a| a.connected).collect();
    usable
        .iter()
        .find(|a| key(&a.name) == w || key(&slug(&a.name)) == w || a.id == wanted)
        .map(|a| (*a).clone())
        .ok_or_else(|| {
            let names: Vec<&str> = usable.iter().map(|a| a.name.as_str()).collect();
            format!("'{wanted}' is not a connected app of this compartment's ChatGPT sign-in (it has: {})", names.join(", "))
        })
}

/// The tool `given` names: as listed, or as a session sees it
/// (`mcp__codex_apps__gmail__search_emails`, `gmail.search_emails`, `gmail_search_emails`).
pub fn tool_named(tools: &[Tool], app_slug: &str, given: &str) -> Option<Tool> {
    let bare = given.strip_prefix("mcp__codex_apps__").unwrap_or(given);
    let prefixes = [format!("{app_slug}__"), format!("{app_slug}."), format!("{app_slug}_")];
    let mut candidates = vec![bare.to_owned()];
    candidates.extend(prefixes.iter().filter_map(|p| bare.strip_prefix(p.as_str()).map(str::to_owned)));
    candidates.into_iter().find_map(|c| tools.iter().find(|t| t.name == c).cloned())
}

fn read_step(installed: &Value) -> Step {
    Step::Request { method: "app/read".into(), params: json!({ "appIds": installed_ids(installed) }) }
}

fn tools_step(app: &Connector) -> Step {
    Step::Request { method: "app/read".into(), params: json!({ "appIds": [app.id], "includeTools": true }) }
}

/// The next step of `op` (see [`crate::hosted`]).
pub fn step(op: &Op, so_far: &[Value], run_dir: &str) -> Result<Step, String> {
    let done = |answer| Ok(Step::Done { answer });
    let installed = || Ok(Step::Request { method: "app/installed".into(), params: json!({}) });
    match (op, so_far) {
        (Op::List | Op::Tools { .. } | Op::Find { .. }, []) => installed(),
        (Op::List | Op::Tools { .. } | Op::Find { .. }, [i]) => Ok(read_step(i)),
        (Op::List, [i, r]) => done(Answer::Connectors { connectors: parse_installed(i, r) }),
        (Op::Tools { connector } | Op::Find { connector, .. }, [i, r]) => Ok(tools_step(&find(&parse_installed(i, r), connector)?)),
        (Op::Tools { connector }, [i, r, t]) => {
            let c = find(&parse_installed(i, r), connector)?;
            done(Answer::Tools { connector: c, tools: parse_tools(t), status: None })
        }
        (Op::Find { connector, tool }, [i, r, t]) => {
            let c = find(&parse_installed(i, r), connector)?;
            let s = slug(&c.name);
            let found = tool_named(&parse_tools(t), &s, tool).ok_or_else(|| format!("'{tool}' is not a tool of {}: chatgpt_tools lists them", c.name))?;
            let shown = format!("{s}.{}", found.name);
            done(Answer::Found { connector: c, tool: Tool { shown, ..found } })
        }
        (Op::Call { .. }, []) => Ok(Step::Request {
            method: "thread/start".into(),
            params: json!({ "cwd": run_dir, "approvalPolicy": "never", "ephemeral": true }),
        }),
        (Op::Call { connector, tool, args }, [thread]) => {
            let id = thread["thread"]["id"].as_str().ok_or("codex started no thread")?;
            Ok(Step::Request {
                method: "mcpServer/tool/call".into(),
                params: json!({ "threadId": id, "server": "codex_apps", "tool": format!("{}.{tool}", slug(&connector.name)), "arguments": args }),
            })
        }
        (Op::Call { .. }, [_, r]) => done(Answer::Called {
            called: Called { content: r["content"].clone(), structured: r["structuredContent"].clone(), is_error: r["isError"] == true, cost_usd: None },
        }),
        _ => Err("the exchange took more steps than it has".into()),
    }
}
