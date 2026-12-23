//! Where the LLM programs on a machine keep the MCP servers a person set up, so that cpt can
//! offer them as its own connectors (`cpt connectors`). Data only: cpt reads the files, never
//! starts a server, and turns what it finds into suggestions.
//!
//! This is the one place that knows those files: adding a program is adding an entry.

use serde::{Deserialize, Serialize};

/// How a configuration file is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Json,
    Toml,
}

/// One place a program keeps MCP server definitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpConfig {
    /// Whose configuration (`claude-code`), as a person reads it.
    pub source: String,
    /// The file, relative to the person's home; or, with `in_project`, its name in a project
    /// folder and each folder above it.
    pub file: String,
    #[serde(default)]
    pub in_project: bool,
    pub format: Format,
    /// The table of servers (name → definition) in the file.
    pub key: String,
    /// The file also has `projects.<path>.<key>`: servers of one project.
    #[serde(default)]
    pub per_project: bool,
    /// The transport of a server given by `url` without a `type` (`http`, `sse`).
    pub url_type: String,
}

fn entry(source: &str, file: &str, format: Format, key: &str, url_type: &str) -> McpConfig {
    McpConfig { source: source.into(), file: file.into(), in_project: false, format, key: key.into(), per_project: false, url_type: url_type.into() }
}

/// Every place cpt looks, in order.
pub fn known() -> Vec<McpConfig> {
    vec![
        McpConfig { per_project: true, ..entry("claude-code", ".claude.json", Format::Json, "mcpServers", "http") },
        McpConfig { in_project: true, ..entry("claude-code", ".mcp.json", Format::Json, "mcpServers", "http") },
        entry("codex", ".codex/config.toml", Format::Toml, "mcp_servers", "http"),
        entry("cursor", ".cursor/mcp.json", Format::Json, "mcpServers", "http"),
        // Gemini CLI: `url` is the SSE transport (`httpUrl` is streamable HTTP).
        entry("gemini", ".gemini/settings.json", Format::Json, "mcpServers", "sse"),
        entry("antigravity", ".gemini/config/mcp_config.json", Format::Json, "mcpServers", "http"),
        entry("claude-desktop", "Library/Application Support/Claude/claude_desktop_config.json", Format::Json, "mcpServers", "http"),
        entry("claude-desktop", ".config/Claude/claude_desktop_config.json", Format::Json, "mcpServers", "http"),
    ]
}

/// Where a server's address can be, first found first, with the transport each means
/// when the server has no `type`: `httpUrl` is streamable HTTP (Gemini CLI), `url` is the
/// program's own default ([`McpConfig::url_type`]), `serverUrl` is HTTP (Windsurf).
const URL_KEYS: [(&str, Option<&str>); 3] = [("httpUrl", Some("http")), ("url", None), ("serverUrl", Some("http"))];

/// Where a server's headers can be: `headers`, or Codex's `http_headers`.
const HEADER_KEYS: [&str; 2] = ["headers", "http_headers"];

/// The table of a file that holds one table of servers per project (`projects.<path>`).
const PROJECTS_KEY: &str = "projects";

type Def = serde_json::Map<String, serde_json::Value>;

impl McpConfig {
    /// The tables of servers in `file` as read: the file's own (no project), then, with
    /// [`McpConfig::per_project`], each project's (`projects.<path>.<key>`).
    pub fn tables<'a>(&self, file: &'a serde_json::Value) -> Vec<(Option<&'a str>, &'a serde_json::Value)> {
        let mut out: Vec<(Option<&str>, &serde_json::Value)> = file.get(&self.key).map(|t| (None, t)).into_iter().collect();
        if self.per_project {
            if let Some(serde_json::Value::Object(projects)) = file.get(PROJECTS_KEY) {
                out.extend(projects.iter().filter_map(|(p, v)| v.get(&self.key).map(|t| (Some(p.as_str()), t))));
            }
        }
        out
    }

    /// A server's address and its transport: the server's own `type`, else the one its
    /// address's key means. `None`: no address (a program it starts, or nothing).
    pub fn url_of<'a>(&self, def: &'a Def) -> Option<(&'a str, String)> {
        let (url, transport) = URL_KEYS.iter().find_map(|(k, t)| def.get(*k).and_then(serde_json::Value::as_str).map(|u| (u, t.unwrap_or(&self.url_type))))?;
        let transport = def.get("type").and_then(serde_json::Value::as_str).unwrap_or(transport);
        Some((url, transport.to_owned()))
    }
}

/// A server's headers, under whichever key the program writes them.
pub fn headers_of(def: &Def) -> Option<&Def> {
    HEADER_KEYS.iter().find_map(|k| def.get(*k)).and_then(serde_json::Value::as_object)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn def(v: serde_json::Value) -> Def {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn an_address_says_its_transport_unless_the_server_says_one() {
        let gemini = known().into_iter().find(|c| c.source == "gemini").unwrap();
        let claude = known().into_iter().find(|c| c.source == "claude-code").unwrap();
        let url = def(json!({"url": "https://a/sse"}));
        assert_eq!(gemini.url_of(&url), Some(("https://a/sse", "sse".to_owned())));
        assert_eq!(claude.url_of(&url), Some(("https://a/sse", "http".to_owned())));
        assert_eq!(gemini.url_of(&def(json!({"httpUrl": "https://h", "url": "https://u"}))), Some(("https://h", "http".to_owned())));
        assert_eq!(gemini.url_of(&def(json!({"serverUrl": "https://w"}))), Some(("https://w", "http".to_owned())));
        assert_eq!(gemini.url_of(&def(json!({"url": "https://u", "type": "http"}))), Some(("https://u", "http".to_owned())));
        assert_eq!(claude.url_of(&def(json!({"command": "x"}))), None);
        // A key that is not text is passed over, and a `type` that is not text says nothing.
        assert_eq!(gemini.url_of(&def(json!({"httpUrl": 1, "url": "https://u", "type": 2}))), Some(("https://u", "sse".to_owned())));
    }

    #[test]
    fn headers_are_found_under_either_key() {
        assert_eq!(headers_of(&def(json!({"http_headers": {"A": "1"}}))).unwrap()["A"], "1");
        assert_eq!(headers_of(&def(json!({"headers": {"B": "2"}, "http_headers": {"A": "1"}}))).unwrap()["B"], "2");
        assert!(headers_of(&def(json!({"headers": "no"}))).is_none());
    }

    #[test]
    fn a_file_with_projects_gives_each_projects_servers_after_its_own() {
        let c = known().into_iter().find(|c| c.per_project).unwrap();
        let f = json!({"mcpServers": {"a": {}}, "projects": {"/p": {"mcpServers": {"b": {}}}, "/q": {}}});
        let t = c.tables(&f);
        assert_eq!(t.iter().map(|(p, _)| *p).collect::<Vec<_>>(), [None, Some("/p")]);
        let plain = known().into_iter().find(|c| !c.per_project).unwrap();
        assert_eq!(plain.tables(&json!({"projects": {"/p": {"mcp_servers": {}}}})).len(), 0);
    }
}
