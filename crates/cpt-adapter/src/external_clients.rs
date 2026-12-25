//! Declarative registry of external AI coding clients (where each keeps its user-scope MCP
//! server configuration and skills folder) plus the bundled `cpt` operating skill.
//!
//! Pure data and path resolution only: this module performs no I/O and reads no environment
//! variables (`cpt` gathers `HostPaths` and passes them in). All vendor-specific paths, config
//! keys, and JSON shapes live here so the host (`src/external_setup.rs`) stays agent-neutral.

use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// URI under which the bundled `cpt` skill is served via MCP resources/skills.
pub const SKILL_URI: &str = "skill://cpt/SKILL.md";

/// Single source of truth for the bundled external-agent skill.
const BUNDLED_SKILL_MD: &str = include_str!("../../../.agents/skills/cpt/SKILL.md");

/// Host operating system, passed in by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostOs {
    MacOs,
    Linux,
    Windows,
}

/// Host directories and relevant environment variables gathered by the host.
#[derive(Clone, Debug)]
pub struct HostPaths {
    pub os: HostOs,
    pub home: PathBuf,
    pub xdg_config: Option<PathBuf>,
    pub app_data: Option<PathBuf>,
    pub vars: BTreeMap<String, String>,
}

impl HostPaths {
    fn var(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str).filter(|s| !s.is_empty())
    }
}

/// The root a relative path hangs off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    /// `$HOME`.
    Home,
    /// `$XDG_CONFIG_HOME`, else `~/.config`.
    Config,
    /// OS app-data dir: `~/Library/Application Support` (macOS), `%APPDATA%` (Windows),
    /// `$XDG_CONFIG_HOME` or `~/.config` (Linux).
    AppData,
}

/// A path location, optionally overridden by an environment variable pointing at a directory.
#[derive(Clone, Copy, Debug)]
pub struct Loc {
    /// `(VAR, path under $VAR)` when `VAR` is set and non-empty.
    pub env: Option<(&'static str, &'static str)>,
    pub base: Base,
    /// `/`-separated path relative to `base`.
    pub rel: &'static str,
}

impl Loc {
    const fn home(rel: &'static str) -> Self {
        Self { env: None, base: Base::Home, rel }
    }

    const fn config(rel: &'static str) -> Self {
        Self { env: None, base: Base::Config, rel }
    }

    const fn app_data(rel: &'static str) -> Self {
        Self { env: None, base: Base::AppData, rel }
    }

    const fn env(self, var: &'static str, under: &'static str) -> Self {
        Self { env: Some((var, under)), ..self }
    }

    /// Resolve this location against the host-provided paths and variables.
    pub fn resolve(&self, host: &HostPaths) -> PathBuf {
        if let Some((var, under)) = self.env {
            if let Some(v) = host.var(var) {
                return join_rel(PathBuf::from(v), under);
            }
        }
        let root = match self.base {
            Base::Home => host.home.clone(),
            Base::Config => host.xdg_config.clone().unwrap_or_else(|| host.home.join(".config")),
            Base::AppData => host.app_data.clone().unwrap_or_else(|| match host.os {
                HostOs::MacOs => join_rel(host.home.clone(), "Library/Application Support"),
                HostOs::Windows => join_rel(host.home.clone(), "AppData/Roaming"),
                HostOs::Linux => host.xdg_config.clone().unwrap_or_else(|| host.home.join(".config")),
            }),
        };
        join_rel(root, self.rel)
    }
}

/// The folders application bundles are installed in (macOS: for every user, and the
/// person's own); none on an OS that has no such folders.
pub fn app_dirs(host: &HostPaths) -> Vec<PathBuf> {
    match host.os {
        HostOs::MacOs => vec![PathBuf::from("/Applications"), host.home.join("Applications")],
        HostOs::Linux | HostOs::Windows => Vec::new(),
    }
}

fn join_rel(mut p: PathBuf, rel: &str) -> PathBuf {
    for seg in rel.split('/').filter(|s| !s.is_empty()) {
        p.push(seg);
    }
    p
}

/// File syntax of an external client's MCP configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFormat {
    Json,
    Toml,
}

/// How an MCP server entry is shaped in the client's configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpShape {
    /// `{command, args, env?}`.
    Plain,
    /// `{type, command, args, env?}` (Claude Code, Cursor, VS Code).
    Typed(&'static str),
    /// `{command, args, env?, disabled: false}` (Cline, Kiro).
    WithDisabled,
    /// Copilot CLI: `{type: "local", command, args, env?, tools: ["*"]}`.
    Copilot,
    /// OpenCode: `{type: "local", command: [cmd, ...args], environment?, enabled: true}`.
    OpenCode,
}

impl McpShape {
    /// Render the server entry as JSON matching the client's documented format.
    pub fn format_json(self, command: &str, args: &[String], env: &BTreeMap<String, String>) -> Value {
        let mut map = Map::new();
        let has_env = !env.is_empty();
        let env_value = || json!(env);
        match self {
            McpShape::Plain | McpShape::WithDisabled | McpShape::Typed(_) | McpShape::Copilot => {
                match self {
                    McpShape::Typed(t) => {
                        map.insert("type".into(), json!(t));
                    }
                    McpShape::Copilot => {
                        map.insert("type".into(), json!("local"));
                    }
                    _ => {}
                }
                map.insert("command".into(), json!(command));
                map.insert("args".into(), json!(args));
                if has_env {
                    map.insert("env".into(), env_value());
                }
                match self {
                    McpShape::WithDisabled => {
                        map.insert("disabled".into(), json!(false));
                    }
                    McpShape::Copilot => {
                        map.insert("tools".into(), json!(["*"]));
                    }
                    _ => {}
                }
            }
            McpShape::OpenCode => {
                map.insert("type".into(), json!("local"));
                let mut cmd = Vec::with_capacity(1 + args.len());
                cmd.push(command.to_owned());
                cmd.extend(args.iter().cloned());
                map.insert("command".into(), json!(cmd));
                if has_env {
                    map.insert("environment".into(), env_value());
                }
                map.insert("enabled".into(), json!(true));
            }
        }
        Value::Object(map)
    }
}

/// Client CLI that owns its config file (holding live state) and should write/remove MCP entries
/// on cpt's behalf when available on `PATH` and no plaintext secret is passed on argv.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerCli {
    /// `claude mcp add-json --scope user <name> <json>` / `claude mcp remove --scope user <name>`.
    Claude,
}

impl OwnerCli {
    /// Binary name looked up on `PATH`.
    pub fn bin(self) -> &'static str {
        match self {
            OwnerCli::Claude => "claude",
        }
    }

    /// Arguments to register `name` with JSON definition `entry_json`.
    pub fn add_args(self, name: &str, entry_json: &str) -> Vec<String> {
        match self {
            OwnerCli::Claude => ["mcp", "add-json", "--scope", "user", name, entry_json].into_iter().map(str::to_owned).collect(),
        }
    }

    /// Arguments to remove `name`.
    pub fn remove_args(self, name: &str) -> Vec<String> {
        match self {
            OwnerCli::Claude => ["mcp", "remove", "--scope", "user", name].into_iter().map(str::to_owned).collect(),
        }
    }
}

/// Where an external client stores its user-scope MCP server definitions.
#[derive(Clone, Copy, Debug)]
pub struct McpTarget {
    pub file: Loc,
    /// Alternate config files preferred over `file` when they already exist (first match).
    pub alt_files: &'static [Loc],
    pub format: ConfigFormat,
    /// Key path to the map/table of named MCP servers.
    pub key_path: &'static [&'static str],
    pub shape: McpShape,
    /// Preferred CLI writer when available on `PATH` (only used without inline secrets).
    pub owner_cli: Option<OwnerCli>,
}

impl McpTarget {
    /// Pick the first existing `alt_files` entry, else `file`.
    pub fn resolve_file(&self, host: &HostPaths, exists: impl Fn(&Path) -> bool) -> PathBuf {
        for alt in self.alt_files {
            let p = alt.resolve(host);
            if exists(&p) {
                return p;
            }
        }
        self.file.resolve(host)
    }
}

/// One supported external AI coding client.
#[derive(Clone, Copy, Debug)]
pub struct ExternalClientSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub bins: &'static [&'static str],
    pub markers: &'static [Loc],
    /// macOS `.app` bundles looked up in `/Applications` and `~/Applications`.
    pub apps: &'static [&'static str],
    /// User-scope skills directory, if the client loads Agent Skills.
    pub skills: Option<Loc>,
    /// Additional user-scope skills directories the client also reads (for deduplication).
    pub also_reads: &'static [Loc],
    pub mcp: Option<McpTarget>,
}

/// Cross-agent user skills directory (agentskills.io convention).
const AGENTS_SKILLS: Loc = Loc::home(".agents/skills");
const CLAUDE_SKILLS: Loc = Loc::home(".claude/skills");

const CLIENTS: &[ExternalClientSpec] = &[
    ExternalClientSpec {
        id: "antigravity",
        name: "Google Antigravity",
        aliases: &["google-antigravity", "agy"],
        bins: &["agy"],
        markers: &[Loc::home(".gemini/antigravity"), Loc::home(".gemini/config"), Loc::home(".gemini/antigravity-cli")],
        apps: &["Antigravity.app"],
        skills: Some(Loc::home(".gemini/config/skills")),
        also_reads: &[],
        mcp: Some(McpTarget {
            file: Loc::home(".gemini/config/mcp_config.json"),
            alt_files: &[],
            format: ConfigFormat::Json,
            key_path: &["mcpServers"],
            shape: McpShape::Plain,
            owner_cli: None,
        }),
    },
    ExternalClientSpec {
        id: "claude-code",
        name: "Claude Code",
        aliases: &["claude"],
        bins: &["claude"],
        markers: &[Loc::home(".claude").env("CLAUDE_CONFIG_DIR", ""), Loc::home(".claude.json")],
        apps: &[],
        skills: Some(Loc::home(".claude/skills").env("CLAUDE_CONFIG_DIR", "skills")),
        also_reads: &[],
        mcp: Some(McpTarget {
            file: Loc::home(".claude.json").env("CLAUDE_CONFIG_DIR", ".claude.json"),
            alt_files: &[],
            format: ConfigFormat::Json,
            key_path: &["mcpServers"],
            shape: McpShape::Typed("stdio"),
            owner_cli: Some(OwnerCli::Claude),
        }),
    },
    ExternalClientSpec {
        id: "codex",
        name: "OpenAI Codex",
        aliases: &["openai-codex"],
        bins: &["codex"],
        markers: &[Loc::home(".codex").env("CODEX_HOME", "")],
        apps: &["Codex.app"],
        skills: Some(AGENTS_SKILLS),
        also_reads: &[],
        mcp: Some(McpTarget {
            file: Loc::home(".codex/config.toml").env("CODEX_HOME", "config.toml"),
            alt_files: &[],
            format: ConfigFormat::Toml,
            key_path: &["mcp_servers"],
            shape: McpShape::Plain,
            owner_cli: None,
        }),
    },
    ExternalClientSpec {
        id: "cursor",
        name: "Cursor",
        aliases: &[],
        bins: &["cursor", "cursor-agent"],
        markers: &[Loc::home(".cursor")],
        apps: &["Cursor.app"],
        skills: Some(AGENTS_SKILLS),
        also_reads: &[CLAUDE_SKILLS, Loc::home(".codex/skills")],
        mcp: Some(McpTarget {
            file: Loc::home(".cursor/mcp.json"),
            alt_files: &[],
            format: ConfigFormat::Json,
            key_path: &["mcpServers"],
            shape: McpShape::Typed("stdio"),
            owner_cli: None,
        }),
    },
    ExternalClientSpec {
        id: "gemini-cli",
        name: "Gemini CLI",
        aliases: &["gemini"],
        bins: &["gemini"],
        markers: &[Loc::home(".gemini/settings.json").env("GEMINI_CLI_HOME", ".gemini/settings.json")],
        apps: &[],
        skills: Some(AGENTS_SKILLS),
        also_reads: &[],
        mcp: Some(McpTarget {
            file: Loc::home(".gemini/settings.json").env("GEMINI_CLI_HOME", ".gemini/settings.json"),
            alt_files: &[],
            format: ConfigFormat::Json,
            key_path: &["mcpServers"],
            shape: McpShape::Plain,
            owner_cli: None,
        }),
    },
    ExternalClientSpec {
        id: "opencode",
        name: "OpenCode",
        aliases: &[],
        bins: &["opencode"],
        markers: &[Loc::config("opencode").env("OPENCODE_CONFIG_DIR", "")],
        apps: &[],
        skills: Some(AGENTS_SKILLS),
        also_reads: &[CLAUDE_SKILLS],
        mcp: Some(McpTarget {
            file: Loc::config("opencode/opencode.json").env("OPENCODE_CONFIG_DIR", "opencode.json"),
            alt_files: &[Loc::config("opencode/opencode.jsonc").env("OPENCODE_CONFIG_DIR", "opencode.jsonc")],
            format: ConfigFormat::Json,
            key_path: &["mcp"],
            shape: McpShape::OpenCode,
            owner_cli: None,
        }),
    },
    ExternalClientSpec {
        id: "windsurf",
        name: "Windsurf (Devin Desktop)",
        aliases: &["devin", "devin-desktop"],
        bins: &["windsurf"],
        markers: &[Loc::home(".codeium/windsurf"), Loc::config("devin")],
        apps: &["Windsurf.app", "Devin.app"],
        skills: Some(AGENTS_SKILLS),
        also_reads: &[],
        mcp: Some(McpTarget {
            file: Loc::config("devin/mcp_config.json"),
            alt_files: &[],
            format: ConfigFormat::Json,
            key_path: &["mcpServers"],
            shape: McpShape::Plain,
            owner_cli: None,
        }),
    },
    ExternalClientSpec {
        id: "copilot-cli",
        name: "GitHub Copilot CLI",
        aliases: &["copilot"],
        bins: &["copilot"],
        markers: &[Loc::home(".copilot").env("COPILOT_HOME", "")],
        apps: &[],
        skills: Some(AGENTS_SKILLS),
        also_reads: &[],
        mcp: Some(McpTarget {
            file: Loc::home(".copilot/mcp-config.json").env("COPILOT_HOME", "mcp-config.json"),
            alt_files: &[],
            format: ConfigFormat::Json,
            key_path: &["mcpServers"],
            shape: McpShape::Copilot,
            owner_cli: None,
        }),
    },
    ExternalClientSpec {
        id: "cline",
        name: "Cline",
        aliases: &[],
        bins: &["cline"],
        markers: &[Loc::home(".cline")],
        apps: &[],
        skills: Some(Loc::home(".cline/skills")),
        also_reads: &[],
        mcp: Some(McpTarget {
            file: Loc::home(".cline/data/settings/cline_mcp_settings.json").env("CLINE_DATA_DIR", "settings/cline_mcp_settings.json"),
            alt_files: &[],
            format: ConfigFormat::Json,
            key_path: &["mcpServers"],
            shape: McpShape::WithDisabled,
            owner_cli: None,
        }),
    },
    ExternalClientSpec {
        id: "kiro",
        name: "Kiro",
        aliases: &[],
        bins: &["kiro-cli", "kiro"],
        markers: &[Loc::home(".kiro")],
        apps: &["Kiro.app"],
        skills: Some(Loc::home(".kiro/skills")),
        also_reads: &[],
        mcp: Some(McpTarget {
            file: Loc::home(".kiro/settings/mcp.json"),
            alt_files: &[],
            format: ConfigFormat::Json,
            key_path: &["mcpServers"],
            shape: McpShape::WithDisabled,
            owner_cli: None,
        }),
    },
    ExternalClientSpec {
        id: "amp",
        name: "Amp",
        aliases: &[],
        bins: &["amp"],
        markers: &[Loc::config("amp")],
        apps: &[],
        skills: Some(AGENTS_SKILLS),
        also_reads: &[],
        mcp: Some(McpTarget {
            file: Loc::config("amp/settings.json"),
            alt_files: &[],
            format: ConfigFormat::Json,
            key_path: &["amp.mcpServers"],
            shape: McpShape::Plain,
            owner_cli: None,
        }),
    },
    ExternalClientSpec {
        id: "zed",
        name: "Zed",
        aliases: &[],
        bins: &["zed"],
        markers: &[Loc::config("zed")],
        apps: &["Zed.app"],
        skills: Some(AGENTS_SKILLS),
        also_reads: &[],
        mcp: Some(McpTarget {
            file: Loc::config("zed/settings.json"),
            alt_files: &[],
            format: ConfigFormat::Json,
            key_path: &["context_servers"],
            shape: McpShape::Plain,
            owner_cli: None,
        }),
    },
    ExternalClientSpec {
        id: "vscode",
        name: "VS Code (Copilot agent mode)",
        aliases: &["code", "vs-code"],
        bins: &["code"],
        markers: &[Loc::app_data("Code/User")],
        apps: &["Visual Studio Code.app"],
        skills: Some(AGENTS_SKILLS),
        also_reads: &[CLAUDE_SKILLS],
        mcp: Some(McpTarget {
            file: Loc::app_data("Code/User/mcp.json"),
            alt_files: &[],
            format: ConfigFormat::Json,
            key_path: &["servers"],
            shape: McpShape::Typed("stdio"),
            owner_cli: None,
        }),
    },
];

/// Every supported external client, in deterministic order.
pub fn clients() -> &'static [ExternalClientSpec] {
    CLIENTS
}

/// Find a client by id or alias (case-insensitive).
pub fn find_client(id: &str) -> Option<&'static ExternalClientSpec> {
    let needle = id.trim().to_ascii_lowercase();
    CLIENTS.iter().find(|c| c.id == needle || c.aliases.iter().any(|a| *a == needle))
}

/// All environment variable names referenced by client locations, sorted and deduplicated.
pub fn env_var_names() -> Vec<&'static str> {
    let mut vars = BTreeSet::new();
    for c in CLIENTS {
        for loc in c.markers {
            if let Some((v, _)) = loc.env {
                vars.insert(v);
            }
        }
        if let Some(loc) = c.skills {
            if let Some((v, _)) = loc.env {
                vars.insert(v);
            }
        }
        for loc in c.also_reads {
            if let Some((v, _)) = loc.env {
                vars.insert(v);
            }
        }
        if let Some(mcp) = c.mcp {
            if let Some((v, _)) = mcp.file.env {
                vars.insert(v);
            }
            for alt in mcp.alt_files {
                if let Some((v, _)) = alt.env {
                    vars.insert(v);
                }
            }
        }
    }
    vars.into_iter().collect()
}

/// Parsed metadata and raw UTF-8 body for the bundled `cpt` skill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundledSkill {
    pub name: String,
    pub uri: &'static str,
    pub description: String,
    pub content: &'static str,
}

/// The bundled `cpt` skill embedded from `.agents/skills/cpt/SKILL.md`.
pub fn bundled_skill() -> BundledSkill {
    let (name, description) = parse_frontmatter(BUNDLED_SKILL_MD).unwrap_or_else(|| ("cpt".into(), String::new()));
    BundledSkill { name, uri: SKILL_URI, description, content: BUNDLED_SKILL_MD }
}

/// Parse `name` and `description` (including folded `>-` / `>` / `|` / `|-` blocks) from
/// YAML frontmatter without pulling in a YAML crate.
fn parse_frontmatter(md: &str) -> Option<(String, String)> {
    let rest = md.strip_prefix("---\n").or_else(|| md.strip_prefix("---\r\n"))?;
    let end = rest.find("\n---")?;
    let fm = &rest[..end];
    let mut name = None;
    let mut description = None;
    let mut lines = fm.lines().peekable();
    while let Some(line) = lines.next() {
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim();
        let value = if matches!(v, ">-" | ">" | "|" | "|-") {
            let mut parts = Vec::new();
            while let Some(next) = lines.peek() {
                if next.starts_with(' ') || next.starts_with('\t') || next.is_empty() {
                    let trimmed = next.trim();
                    if !trimmed.is_empty() {
                        parts.push(trimmed.to_owned());
                    }
                    lines.next();
                } else {
                    break;
                }
            }
            parts.join(" ")
        } else {
            v.trim_matches('"').trim_matches('\'').to_owned()
        };
        match k.trim() {
            "name" => name = Some(value),
            "description" => description = Some(value),
            _ => {}
        }
    }
    Some((name?, description?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_aliases_are_unique_and_lookup_works() {
        let mut seen = BTreeSet::new();
        for c in clients() {
            assert!(seen.insert(c.id), "duplicate id {}", c.id);
            for a in c.aliases {
                assert!(seen.insert(*a), "duplicate alias {a}");
            }
        }
        assert_eq!(find_client("agy").unwrap().id, "antigravity");
        assert_eq!(find_client("AGY").unwrap().id, "antigravity");
        assert_eq!(find_client("claude").unwrap().id, "claude-code");
        assert_eq!(find_client("openai-codex").unwrap().id, "codex");
        assert_eq!(find_client("devin").unwrap().id, "windsurf");
        assert!(find_client("no-such-client").is_none());
    }

    #[test]
    fn mcp_shapes_match_documented_json() {
        let args = vec!["mcp".into(), "--external".into()];
        let mut env = BTreeMap::new();
        env.insert("CPT_EXTERNAL_GRANT".into(), "tok".into());

        assert_eq!(
            McpShape::Plain.format_json("/bin/cpt", &args, &env),
            json!({ "command": "/bin/cpt", "args": ["mcp", "--external"], "env": { "CPT_EXTERNAL_GRANT": "tok" } })
        );
        assert_eq!(McpShape::Typed("stdio").format_json("/bin/cpt", &args, &env)["type"], "stdio");
        assert_eq!(McpShape::WithDisabled.format_json("/bin/cpt", &args, &env)["disabled"], false);
        assert_eq!(
            McpShape::Copilot.format_json("/bin/cpt", &args, &env),
            json!({ "type": "local", "command": "/bin/cpt", "args": ["mcp", "--external"], "env": { "CPT_EXTERNAL_GRANT": "tok" }, "tools": ["*"] })
        );
        assert_eq!(
            McpShape::OpenCode.format_json("/bin/cpt", &args, &env),
            json!({ "type": "local", "command": ["/bin/cpt", "mcp", "--external"], "environment": { "CPT_EXTERNAL_GRANT": "tok" }, "enabled": true })
        );
        let empty = BTreeMap::new();
        assert!(McpShape::Plain.format_json("/bin/cpt", &args, &empty).get("env").is_none());
        assert!(McpShape::OpenCode.format_json("/bin/cpt", &args, &empty).get("environment").is_none());
    }

    #[test]
    fn only_macos_has_folders_of_application_bundles() {
        let host = |os| HostPaths { os, home: PathBuf::from("/Users/alice"), xdg_config: None, app_data: None, vars: BTreeMap::new() };
        assert_eq!(app_dirs(&host(HostOs::MacOs)), [PathBuf::from("/Applications"), PathBuf::from("/Users/alice/Applications")]);
        assert!(app_dirs(&host(HostOs::Linux)).is_empty() && app_dirs(&host(HostOs::Windows)).is_empty());
    }

    #[test]
    fn loc_resolve_honors_env_xdg_and_os_app_data() {
        let mut vars = BTreeMap::new();
        vars.insert("CODEX_HOME".into(), "/custom/codex".into());
        let host = HostPaths { os: HostOs::MacOs, home: PathBuf::from("/Users/alice"), xdg_config: Some(PathBuf::from("/custom/xdg")), app_data: None, vars };
        let codex = find_client("codex").unwrap();
        assert_eq!(codex.mcp.unwrap().file.resolve(&host), PathBuf::from("/custom/codex/config.toml"));
        let opencode = find_client("opencode").unwrap();
        assert_eq!(opencode.mcp.unwrap().file.resolve(&host), PathBuf::from("/custom/xdg/opencode/opencode.json"));
        let vscode = find_client("vscode").unwrap();
        assert_eq!(vscode.mcp.unwrap().file.resolve(&host), PathBuf::from("/Users/alice/Library/Application Support/Code/User/mcp.json"));

        let win = HostPaths { os: HostOs::Windows, home: PathBuf::from("C:/Users/alice"), xdg_config: None, app_data: None, vars: BTreeMap::new() };
        assert_eq!(vscode.mcp.unwrap().file.resolve(&win), PathBuf::from("C:/Users/alice/AppData/Roaming/Code/User/mcp.json"));

        let vars = env_var_names();
        assert!(vars.contains(&"CODEX_HOME"));
        assert!(vars.contains(&"CLAUDE_CONFIG_DIR"));
    }

    #[test]
    fn bundled_skill_frontmatter_and_content_are_valid() {
        let s = bundled_skill();
        assert_eq!(s.name, "cpt");
        assert_eq!(s.uri, SKILL_URI);
        assert!(!s.description.is_empty() && s.description.len() <= 1024, "{}", s.description);
        assert!(s.content.contains("cpt mcp --external"));
    }

    #[test]
    fn owner_cli_formats_add_and_remove_args() {
        let cc = find_client("claude-code").unwrap();
        let cli = cc.mcp.unwrap().owner_cli.expect("claude-code uses OwnerCli");
        assert_eq!(cli.bin(), "claude");
        assert_eq!(cli.add_args("cpt", r#"{"command":"/bin/cpt"}"#), ["mcp", "add-json", "--scope", "user", "cpt", r#"{"command":"/bin/cpt"}"#]);
        assert_eq!(cli.remove_args("cpt"), ["mcp", "remove", "--scope", "user", "cpt"]);
        assert!(find_client("codex").unwrap().mcp.unwrap().owner_cli.is_none());
    }
}
