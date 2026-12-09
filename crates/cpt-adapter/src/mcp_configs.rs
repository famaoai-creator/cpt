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
        entry("claude-desktop", "Library/Application Support/Claude/claude_desktop_config.json", Format::Json, "mcpServers", "http"),
        entry("claude-desktop", ".config/Claude/claude_desktop_config.json", Format::Json, "mcpServers", "http"),
    ]
}
