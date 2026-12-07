//! Finding the MCP servers the LLMs on this machine are connected to, so that a person
//! can make them cpt connectors (`connections.toml`) and allow them per compartment.
//!
//! * **Local definitions**: Claude Code (`~/.claude.json`, user and project scope;
//!   `.mcp.json`), Codex (`~/.codex/config.toml`), Cursor (`~/.cursor/mcp.json`), Gemini
//!   CLI (`~/.gemini/settings.json`), Claude Desktop. Read, never started.
//! * **claude.ai connectors** of a compartment's Claude sign-in: `claude mcp list` with that
//!   compartment's `CLAUDE_CONFIG_DIR` (it checks each connector's health; no model is called).
//!
//! What is found is shown by name, program and the *names* of its variables and headers;
//! no value is ever printed. The suggested definition copies what is plainly not a secret
//! and turns the rest into `{secret:<name>}`, for `cpt secret set`.

use serde::Serialize;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// One server found in an LLM's configuration.
#[derive(Debug, Clone, Serialize)]
pub struct FoundServer {
    /// Whose configuration: claude-code, codex, cursor, gemini, claude-desktop.
    pub source: String,
    /// The file, and the project it belongs to (Claude Code's project scope).
    pub file: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub name: String,
    /// The name it is suggested under: its `connections.toml` table and a label's allow.
    pub allow_name: String,
    /// stdio, http, sse.
    pub transport: String,
    /// The program (stdio), or the URL without its query and credentials.
    pub target: String,
    pub env_names: Vec<String>,
    pub header_names: Vec<String>,
    /// The suggested `connections.toml` entry.
    pub connection: String,
    /// The secrets it needs: `cpt secret set <compartment> <name>` for each.
    pub secrets: Vec<String>,
    /// What the suggestion could not carry over (headers, a secret in an argument, a URL's query).
    pub review: Vec<String>,
}

/// Names cpt gives a meaning of its own: a found server is never suggested under one.
const BUILT_IN: &[&str] = &["claude", "codex", "devin", "grok", "agy", "claude-ai", "chatgpt", "web", "cpt"];

/// A name usable in `connections.toml` and a label's allow: lower case letters, digits and
/// `-`, at most 40. A name that comes out empty (`メール`) becomes `mcp-<hash>`; a built-in
/// name gets `-mcp`.
pub fn conn_name(s: &str) -> String {
    let mut out: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    let mut out: String = out.trim_matches('-').chars().take(40).collect();
    out = out.trim_end_matches('-').to_owned();
    if out.is_empty() {
        return format!("mcp-{}", &crate::audit::sha256_hex(s.as_bytes())[..8]);
    }
    if BUILT_IN.contains(&out.as_str()) {
        out.push_str("-mcp");
    }
    out
}

/// Whether a variable or header *name* says it holds a secret.
fn secret_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASS", "AUTH", "CREDENTIAL", "COOKIE", "SESSION", "PRIVATE", "BEARER", "DSN", "WEBHOOK", "SIGNATURE"]
        .iter()
        .any(|w| n.contains(w))
}

/// Whether a variable holds a secret: by its name, or unless its value is plainly not one.
pub fn secret_like(name: &str, value: &str) -> bool {
    secret_name(name) || !plainly_safe(value)
}

/// A value that is plainly not a secret: empty, a yes/no, a number, a short word or list
/// of words (`info`, `us-east-1`, `chrome,iab`), a path, or a URL with no user, password,
/// query or token-like part.
pub fn plainly_safe(v: &str) -> bool {
    let v = v.trim();
    if v.is_empty() || v.parse::<f64>().is_ok() || ["true", "false", "yes", "no", "on", "off"].contains(&v.to_ascii_lowercase().as_str()) {
        return true;
    }
    if (v.starts_with('/') || v.starts_with("~/")) && !v.contains(['@', '?', ' ']) && !v.split('/').any(random_looking) {
        return true;
    }
    if v.contains("://") {
        return url_safe(v);
    }
    v.len() <= 24 && v.split([',', ' ']).all(|w| !w.is_empty() && !random_looking(w) && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c)))
}

/// A URL with no user or password, no query, and no token-like path segment.
fn url_safe(u: &str) -> bool {
    let Some((_, rest)) = u.split_once("://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    !authority.contains('@') && !u.contains(['?', '#']) && !rest.split('/').skip(1).any(random_looking)
}

/// A run of letters and digits that looks like a token: long, of several kinds of character.
fn random_looking(v: &str) -> bool {
    let v = v.trim();
    if v.len() < 16 || v.contains(' ') {
        return false;
    }
    let (lower, upper, digit) = (v.chars().any(|c| c.is_ascii_lowercase()), v.chars().any(|c| c.is_ascii_uppercase()), v.chars().any(|c| c.is_ascii_digit()));
    [lower, upper, digit].iter().filter(|b| **b).count() >= 2 || (v.len() >= 24 && digit)
}

/// A URL as it may be shown: scheme, host and path, without user, password or query,
/// and with a token-like path segment as `…`.
pub fn show_url(u: &str) -> (String, bool) {
    let base = u.split(['?', '#']).next().unwrap_or(u);
    let mut hidden = base.len() != u.len();
    let shown = match base.split_once("://") {
        Some((scheme, rest)) => {
            let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            let host = match authority.rsplit_once('@') {
                Some((_, h)) => {
                    hidden = true;
                    h
                }
                None => authority,
            };
            let path: Vec<&str> = path
                .split('/')
                .map(|seg| {
                    if random_looking(seg) {
                        hidden = true;
                        "…"
                    } else {
                        seg
                    }
                })
                .collect();
            format!("{scheme}://{host}{}", path.join("/"))
        }
        None => base.to_owned(),
    };
    (shown, hidden)
}

/// A TOML key: bare where it can be.
fn toml_key(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        s.to_owned()
    } else {
        toml_str(s)
    }
}

fn toml_str(s: &str) -> String {
    toml::Value::String(s.to_owned()).to_string()
}

/// A secret's name for `conn`'s `part`: at most 64 characters, as `cpt secret` takes. A
/// part that does not fit is cut and given a short hash of the whole, so two long names
/// never become one secret.
fn secret_name_for(conn: &str, part: &str) -> String {
    let p = conn_name(part);
    let room = 63usize.saturating_sub(conn.len());
    if p.len() <= room {
        return format!("{conn}-{p}");
    }
    let hash = &crate::audit::sha256_hex(part.as_bytes())[..6];
    let cut: String = p.chars().take(room.saturating_sub(7)).collect();
    format!("{conn}-{}-{hash}", cut.trim_end_matches('-'))
}

/// One server definition (`command`/`args`/`env`, or `url`/`type`/`headers`) as found.
fn server(source: &str, file: &Path, project: Option<&str>, name: &str, def: &Map<String, Value>) -> FoundServer {
    let conn = conn_name(name);
    let mut review = Vec::new();
    let mut secrets = Vec::new();
    let env: Vec<(String, String)> = def
        .get("env")
        .and_then(Value::as_object)
        .map(|e| e.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string()))).collect())
        .unwrap_or_default();
    let headers: Vec<(String, String)> = def
        .get("headers")
        .or_else(|| def.get("http_headers"))
        .and_then(Value::as_object)
        .map(|h| h.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned())).collect())
        .unwrap_or_default();
    let header_names: Vec<String> = headers.iter().map(|(k, _)| k.clone()).collect();
    // Gemini CLI: `url` is the SSE transport, `httpUrl` streamable HTTP.
    let (url, url_key) = ["httpUrl", "url", "serverUrl"].iter().find_map(|k| def.get(*k).and_then(Value::as_str).map(|u| (Some(u), *k))).unwrap_or((None, ""));
    let mut lines = Vec::new();
    if name != conn {
        lines.push(format!("# from {source}'s \"{}\"", name.replace(['"', '\n'], "")));
    }
    lines.push(format!("[{conn}]"));
    lines.push("kind = \"connector\"".to_owned());
    let (transport, target) = match (def.get("command").and_then(Value::as_str), url) {
        (Some(cmd), _) => {
            lines.push(format!("command = {}", toml_str(cmd)));
            let args: Vec<String> = def.get("args").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
            let mut shown: Vec<String> = Vec::new();
            let mut i = 0;
            while i < args.len() {
                let a = &args[i];
                let flag_takes_secret = a.starts_with('-') && !a.contains('=') && (secret_name(a) || ["--header", "-H", "--headers"].contains(&a.as_str()));
                let secret_here = a.split_once('=').is_some_and(|(k, v)| !v.is_empty() && (secret_name(k) || !plainly_safe(v)))
                    || a.contains("Bearer ")
                    || a.contains("Basic ")
                    || (a.contains("://") && !url_safe(a))
                    || random_looking(a);
                if flag_takes_secret && i + 1 < args.len() {
                    review.push(format!("left out: {a} and the secret after it; give it to the server through env as {{secret:<name>}} if it reads one"));
                    i += 2;
                    continue;
                }
                if secret_here {
                    review.push(format!("left out: argument {} looks like a secret; give it to the server through env as {{secret:<name>}} if it reads one", i + 1));
                } else {
                    shown.push(a.clone());
                }
                i += 1;
            }
            if !shown.is_empty() {
                lines.push(format!("args = [{}]", shown.iter().map(|a| toml_str(a)).collect::<Vec<_>>().join(", ")));
            }
            ("stdio".to_owned(), cmd.to_owned())
        }
        (None, Some(u)) => {
            let (shown, _) = show_url(u);
            let base = u.split(['?', '#']).next().unwrap_or(u);
            let creds = base.split_once("://").is_some_and(|(_, r)| r.split('/').next().unwrap_or("").contains('@'));
            let full = if !url_safe(base) || creds {
                // A token in the URL itself: the whole URL is the secret.
                let sname = secret_name_for(&conn, "url");
                secrets.push(sname.clone());
                format!("{{secret:{sname}}}")
            } else {
                let query = u.split_once('?').map(|(_, q)| q.split('#').next().unwrap_or(q)).unwrap_or("");
                let mut params = Vec::new();
                for kv in query.split('&').filter(|p| !p.is_empty()) {
                    let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                    if secret_like(k, v) {
                        let sname = secret_name_for(&conn, k);
                        params.push(format!("{k}={{secret:{sname}}}"));
                        secrets.push(sname);
                    } else {
                        params.push(kv.to_owned());
                    }
                }
                if params.is_empty() { base.to_owned() } else { format!("{base}?{}", params.join("&")) }
            };
            lines.push(format!("url = {}", toml_str(&full)));
            let t = def.get("type").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| {
                if source == "gemini" && url_key == "url" { "sse".to_owned() } else { "http".to_owned() }
            });
            lines.push(format!("type = {}", toml_str(&t)));
            (t, shown)
        }
        (None, None) => {
            review.push("it has neither a command nor a url: cpt cannot start it".into());
            ("unknown".to_owned(), String::new())
        }
    };
    if !headers.is_empty() {
        let mut parts = Vec::new();
        for (k, v) in &headers {
            let lower = k.to_ascii_lowercase();
            let safe_name = ["accept", "content-type", "user-agent", "mcp-protocol-version"].contains(&lower.as_str());
            if !safe_name && (secret_like(k, v) || ["authorization", "cookie", "x-api-key", "api-key", "apikey"].contains(&lower.as_str())) {
                let sname = secret_name_for(&conn, k);
                let scheme = ["Bearer ", "Basic ", "Token ", "token ", "bearer "].iter().find(|p| v.starts_with(**p)).copied().unwrap_or("");
                parts.push(format!("{} = \"{scheme}{{secret:{sname}}}\"", toml_key(k)));
                secrets.push(sname);
            } else {
                parts.push(format!("{} = {}", toml_key(k), toml_str(v)));
            }
        }
        lines.push(format!("headers = {{ {} }}", parts.join(", ")));
    }
    if !env.is_empty() {
        let mut parts = Vec::new();
        let by_value: Vec<&str> = env.iter().filter(|(k, v)| !secret_name(k) && !plainly_safe(v)).map(|(k, _)| k.as_str()).collect();
        if !by_value.is_empty() {
            review.push(format!(
                "taken as secrets because their values are not plainly safe (not by their names): {}; put a value back in place of {{secret:...}} where it is no secret",
                by_value.join(", ")
            ));
        }
        for (k, v) in &env {
            if secret_like(k, v) {
                let s = secret_name_for(&conn, k);
                parts.push(format!("{} = \"{{secret:{s}}}\"", toml_key(k)));
                secrets.push(s);
            } else {
                parts.push(format!("{} = {}", toml_key(k), toml_str(v)));
            }
        }
        lines.push(format!("env = {{ {} }}", parts.join(", ")));
    }
    review.dedup();
    let mut connection = lines.join("\n") + "\n";
    for r in &review {
        connection.push_str(&format!("# review: {r}\n"));
    }
    FoundServer {
        source: source.to_owned(),
        file: file.to_path_buf(),
        project: project.map(str::to_owned),
        name: name.to_owned(),
        allow_name: conn,
        transport,
        target,
        env_names: env.into_iter().map(|(k, _)| k).collect(),
        header_names,
        connection,
        secrets,
        review,
    }
}

/// Two servers under one name with different definitions: the later ones get their
/// source's name added (`slack-codex`).
fn tell_apart(found: &mut [FoundServer]) {
    for i in 0..found.len() {
        let clash = found[..i].iter().any(|f| f.allow_name == found[i].allow_name && body(&f.connection) != body(&found[i].connection));
        if clash {
            let old = found[i].allow_name.clone();
            let new = format!("{old}-{}", found[i].source);
            found[i].connection = found[i].connection.replacen(&format!("[{old}]"), &format!("[{new}]"), 1).replace(&format!("{{secret:{old}-"), &format!("{{secret:{new}-"));
            for s in &mut found[i].secrets {
                *s = s.replacen(&old, &new, 1);
            }
            found[i].allow_name = new;
        }
    }
}

/// A definition without its table name (to compare two).
fn body(connection: &str) -> String {
    connection.lines().filter(|l| !l.starts_with('[') && !l.starts_with('#')).collect::<Vec<_>>().join("\n")
}

fn servers_of(source: &str, file: &Path, project: Option<&str>, m: Option<&Value>, out: &mut Vec<FoundServer>) {
    if let Some(Value::Object(servers)) = m {
        for (name, def) in servers {
            if let Value::Object(d) = def {
                out.push(server(source, file, project, name, d));
            }
        }
    }
}

fn json_file(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// Every server defined in the LLMs' configurations under `home`, and in the `.mcp.json`
/// of `project` (a folder) and its parents.
pub fn local(home: &Path, project: Option<&Path>) -> Vec<FoundServer> {
    let mut out = Vec::new();
    let claude = home.join(".claude.json");
    if let Some(c) = json_file(&claude) {
        servers_of("claude-code", &claude, None, c.get("mcpServers"), &mut out);
        if let Some(Value::Object(projects)) = c.get("projects") {
            for (p, v) in projects {
                servers_of("claude-code", &claude, Some(p), v.get("mcpServers"), &mut out);
            }
        }
    }
    if let Some(dir) = project {
        for d in dir.ancestors() {
            let f = d.join(".mcp.json");
            if let Some(c) = json_file(&f) {
                servers_of("claude-code", &f, Some(&d.to_string_lossy()), c.get("mcpServers"), &mut out);
            }
        }
    }
    let codex = home.join(".codex/config.toml");
    if let Some(t) = std::fs::read_to_string(&codex).ok().and_then(|s| toml::from_str::<toml::Table>(&s).ok()) {
        let v = serde_json::to_value(t.get("mcp_servers")).ok();
        servers_of("codex", &codex, None, v.as_ref(), &mut out);
    }
    for (source, f) in [
        ("cursor", home.join(".cursor/mcp.json")),
        ("gemini", home.join(".gemini/settings.json")),
        ("claude-desktop", home.join("Library/Application Support/Claude/claude_desktop_config.json")),
        ("claude-desktop", home.join(".config/Claude/claude_desktop_config.json")),
    ] {
        if let Some(c) = json_file(&f) {
            servers_of(source, &f, None, c.get("mcpServers"), &mut out);
        }
    }
    tell_apart(&mut out);
    out
}

/// A claude.ai connector of a compartment's sign-in.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClaudeAiConnector {
    pub name: String,
    /// What a label allows to use it: `claude-ai:<name>`.
    pub allow_name: String,
    pub connected: bool,
}

/// The claude.ai connectors in `claude mcp list`'s answer (`claude.ai <Name>: <url> - <status>`).
pub fn claude_ai_connectors(answer: &str) -> Vec<ClaudeAiConnector> {
    answer
        .lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("claude.ai ")?;
            let (name, after) = rest.split_once(": ")?;
            let status = after.rsplit_once(" - ").map_or("", |(_, s)| s);
            Some(ClaudeAiConnector {
                name: name.to_owned(),
                allow_name: crate::claude_ai::allow_name(&crate::claude_ai::server_name(name)),
                connected: status.contains("Connected") || status.contains('✔') || status.contains('✓'),
            })
        })
        .collect()
}
