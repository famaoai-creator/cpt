//! Declarative registry of external AI coding clients (where each keeps its user-scope MCP
//! server configuration and skills folder) plus the bundled `cpt` operating skill.
//!
//! Pure data and path resolution only: this module performs no I/O and reads no environment
//! variables (`cpt` gathers `HostPaths` and passes them in). All vendor-specific paths, config
//! keys, and entry shapes are data in `external_clients.toml`, so the host
//! (`src/external_setup.rs`) stays agent-neutral. An operator's own clients
//! (`<config>/mcp-clients.toml`, read and checked by `src/mcp_clients.rs`) have the same form.

use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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
/// Written with one of `home`, `config` and `app_data`, as `{ home = ".tool/mcp.json" }`.
#[derive(Clone, Debug, Deserialize)]
#[serde(try_from = "WrittenLoc")]
pub struct Loc {
    /// `(VAR, path under $VAR)` when `VAR` is set and non-empty.
    pub env: Option<(String, String)>,
    pub base: Base,
    /// `/`-separated path relative to `base`.
    pub rel: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenLoc {
    home: Option<String>,
    config: Option<String>,
    app_data: Option<String>,
    env: Option<String>,
    under: Option<String>,
}

impl TryFrom<WrittenLoc> for Loc {
    type Error = String;

    fn try_from(w: WrittenLoc) -> Result<Loc, String> {
        let (base, rel) = match (w.home, w.config, w.app_data) {
            (Some(rel), None, None) => (Base::Home, rel),
            (None, Some(rel), None) => (Base::Config, rel),
            (None, None, Some(rel)) => (Base::AppData, rel),
            _ => return Err("a path has one of home, config and app_data".into()),
        };
        let env = match (w.env, w.under) {
            (Some(var), under) => Some((var, under.unwrap_or_default())),
            (None, None) => None,
            (None, Some(_)) => return Err("under is the path in the folder that env names: give env too".into()),
        };
        Ok(Loc { env, base, rel })
    }
}

impl Loc {
    /// Resolve this location against the host-provided paths and variables.
    pub fn resolve(&self, host: &HostPaths) -> PathBuf {
        if let Some((var, under)) = &self.env {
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
        join_rel(root, &self.rel)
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigFormat {
    Json,
    Toml,
}

/// How the program and its arguments are written in an entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandForm {
    /// `command: "<program>", args: [...]`.
    #[default]
    String,
    /// `command: ["<program>", ...args]`.
    List,
}

/// The key an entry's variables are under.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EnvKey {
    #[default]
    Env,
    Environment,
}

/// A setting a client wants in every entry.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Setting {
    Flag(bool),
    Text(String),
    List(Vec<String>),
}

/// How an MCP server entry is shaped in the client's configuration:
/// `{type?, command, args?, env?, <set>...}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EntryShape {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub command: CommandForm,
    pub env: EnvKey,
    /// Settings of a new entry; what the person set in one that is there is kept.
    pub set: BTreeMap<String, Setting>,
}

impl EntryShape {
    /// Render the server entry as JSON matching the client's documented format.
    pub fn format_json(&self, command: &str, args: &[String], env: &BTreeMap<String, String>) -> Value {
        let mut map = Map::new();
        if let Some(kind) = &self.kind {
            map.insert("type".into(), json!(kind));
        }
        match self.command {
            CommandForm::String => {
                map.insert("command".into(), json!(command));
                map.insert("args".into(), json!(args));
            }
            CommandForm::List => {
                let all: Vec<&str> = std::iter::once(command).chain(args.iter().map(String::as_str)).collect();
                map.insert("command".into(), json!(all));
            }
        }
        if !env.is_empty() {
            let key = match self.env {
                EnvKey::Env => "env",
                EnvKey::Environment => "environment",
            };
            map.insert(key.into(), json!(env));
        }
        for (k, v) in &self.set {
            let v = match v {
                Setting::Flag(b) => json!(b),
                Setting::Text(t) => json!(t),
                Setting::List(l) => json!(l),
            };
            map.insert(k.clone(), v);
        }
        Value::Object(map)
    }
}

/// Client CLI that owns its config file (holding live state) and should write/remove MCP entries
/// on cpt's behalf when available on `PATH` and no plaintext secret is passed on argv.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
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
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpTarget {
    pub file: Loc,
    /// Alternate config files preferred over `file` when they already exist (first match).
    #[serde(default)]
    pub alt_files: Vec<Loc>,
    pub format: ConfigFormat,
    /// Key path to the map/table of named MCP servers.
    pub key_path: Vec<String>,
    #[serde(default)]
    pub entry: EntryShape,
    /// Preferred CLI writer when available on `PATH` (only used without inline secrets).
    /// Only for a client cpt bundles: it is a program cpt would run.
    pub owner_cli: Option<OwnerCli>,
}

impl McpTarget {
    /// Pick the first existing `alt_files` entry, else `file`.
    pub fn resolve_file(&self, host: &HostPaths, exists: impl Fn(&Path) -> bool) -> PathBuf {
        for alt in &self.alt_files {
            let p = alt.resolve(host);
            if exists(&p) {
                return p;
            }
        }
        self.file.resolve(host)
    }
}

/// One external AI coding client, as written under `[client.<id>]`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalClientSpec {
    #[serde(skip)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub bins: Vec<String>,
    #[serde(default)]
    pub markers: Vec<Loc>,
    /// macOS `.app` bundles looked up in `/Applications` and `~/Applications`.
    #[serde(default)]
    pub apps: Vec<String>,
    /// User-scope skills directory, if the client loads Agent Skills.
    pub skills: Option<Loc>,
    /// Additional user-scope skills directories the client also reads (for deduplication).
    #[serde(default)]
    pub also_reads: Vec<Loc>,
    pub mcp: Option<McpTarget>,
    /// Whether the operator wrote it (`<config>/mcp-clients.toml`), not cpt.
    #[serde(skip)]
    pub declared: bool,
}

impl ExternalClientSpec {
    /// Every location of this client.
    pub fn locations(&self) -> impl Iterator<Item = &Loc> {
        let mcp = self.mcp.iter().flat_map(|m| std::iter::once(&m.file).chain(&m.alt_files));
        self.markers.iter().chain(&self.skills).chain(&self.also_reads).chain(mcp)
    }
}

/// The clients cpt bundles.
const BUNDLED: &str = include_str!("external_clients.toml");

/// Read `[client.<id>]` tables, in the order of their ids. Only their form is checked.
pub fn parse(text: &str) -> Result<Vec<ExternalClientSpec>, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        #[serde(default)]
        client: BTreeMap<String, ExternalClientSpec>,
    }
    let file: File = toml::from_str(text).map_err(|e| e.to_string())?;
    Ok(file.client.into_iter().map(|(id, spec)| ExternalClientSpec { id, ..spec }).collect())
}

/// The external clients of one host: those cpt bundles, and the operator's.
#[derive(Clone, Debug)]
pub struct Clients(Vec<ExternalClientSpec>);

impl Clients {
    /// The clients cpt bundles.
    pub fn bundled() -> Clients {
        static CLIENTS: OnceLock<Vec<ExternalClientSpec>> = OnceLock::new();
        Clients(CLIENTS.get_or_init(|| parse(BUNDLED).expect("external_clients.toml is part of cpt and tested")).clone())
    }

    /// These with the operator's, one with the id of a bundled client in its place. Refuses a
    /// word that would name two clients.
    pub fn with(mut self, declared: Vec<ExternalClientSpec>) -> Result<Clients, String> {
        self.0.retain(|c| declared.iter().all(|d| d.id != c.id));
        self.0.extend(declared.into_iter().map(|c| ExternalClientSpec { declared: true, ..c }));
        self.0.sort_by(|a, b| a.id.cmp(&b.id));
        let mut seen = BTreeSet::new();
        for word in self.0.iter().flat_map(|c| std::iter::once(&c.id).chain(&c.aliases)) {
            if !seen.insert(word) {
                return Err(format!("{word:?} names two clients; choose another id or alias"));
            }
        }
        Ok(self)
    }

    /// Every client, in the order of their ids.
    pub fn iter(&self) -> std::slice::Iter<'_, ExternalClientSpec> {
        self.0.iter()
    }

    /// The client of an id or alias (case-insensitive), or an error that lists them.
    pub fn find(&self, id: &str) -> Result<&ExternalClientSpec, String> {
        let needle = id.trim().to_ascii_lowercase();
        self.0.iter().find(|c| c.id == needle || c.aliases.contains(&needle)).ok_or_else(|| {
            let ids: Vec<&str> = self.0.iter().map(|c| c.id.as_str()).collect();
            format!("unknown client {id:?}; expected one of: {} (another one is declared in <config>/mcp-clients.toml)", ids.join(", "))
        })
    }

    /// All environment variable names referenced by client locations, sorted and deduplicated.
    pub fn env_var_names(&self) -> BTreeSet<&str> {
        self.0.iter().flat_map(ExternalClientSpec::locations).filter_map(|l| l.env.as_ref()).map(|(var, _)| var.as_str()).collect()
    }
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
    fn bundled_clients_are_read_and_found_by_id_and_alias() {
        let c = Clients::bundled().with(Vec::new()).unwrap();
        assert_eq!(c.iter().count(), 13);
        for (word, id) in [("agy", "antigravity"), ("AGY", "antigravity"), ("claude", "claude-code"), ("openai-codex", "codex"), ("devin", "windsurf")] {
            assert_eq!(c.find(word).unwrap().id, id);
        }
        assert!(c.iter().all(|c| !c.declared && c.mcp.is_some()));
        let e = c.find("no-such-client").unwrap_err();
        assert!(e.contains("zed") && e.contains("mcp-clients.toml"), "{e}");
    }

    #[test]
    fn a_declared_client_is_added_or_stands_in_and_a_word_names_one() {
        let with = |text: &str| Clients::bundled().with(parse(text).unwrap());
        let c = with("[client.newtool]\nname = \"New\"\nskills = { home = \".new/skills\", env = \"NEW_HOME\" }\n").unwrap();
        assert!(c.iter().count() == 14 && c.find("newtool").unwrap().declared && c.env_var_names().contains("NEW_HOME"));
        let c = with("[client.cursor]\nname = \"Moved\"\n").unwrap();
        assert!(c.iter().count() == 13 && c.find("cursor").unwrap().name == "Moved");
        for text in ["[client.claude]\nname = \"x\"\n", "[client.x]\nname = \"x\"\naliases = [\"zed\"]\n", "[client.x]\nname = \"x\"\naliases = [\"x\"]\n"] {
            assert!(with(text).unwrap_err().contains("names two clients"), "{text}");
        }
        for (loc, why) in [
            ("{ home = \"a\", config = \"b\" }", "one of"),
            ("{}", "one of"),
            ("{ home = \"a\", under = \"b\" }", "give env too"),
            ("{ root = \"/\" }", "unknown field"),
        ] {
            let e = parse(&format!("[client.x]\nname = \"x\"\nskills = {loc}\n")).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
    }

    #[test]
    fn entries_match_documented_json() {
        let clients = Clients::bundled();
        let args = vec!["mcp".into(), "--external".into()];
        let env = BTreeMap::from([("CPT_EXTERNAL_GRANT".to_owned(), "tok".to_owned())]);
        let entry = |id: &str, env| clients.find(id).unwrap().mcp.as_ref().unwrap().entry.format_json("/bin/cpt", &args, env);
        let vars = json!({ "CPT_EXTERNAL_GRANT": "tok" });
        assert_eq!(entry("agy", &env), json!({ "command": "/bin/cpt", "args": ["mcp", "--external"], "env": vars }));
        assert_eq!(entry("cursor", &env)["type"], "stdio");
        assert_eq!(entry("cline", &env)["disabled"], false);
        assert_eq!(entry("copilot", &env), json!({ "type": "local", "command": "/bin/cpt", "args": ["mcp", "--external"], "env": vars, "tools": ["*"] }));
        assert_eq!(entry("opencode", &env), json!({ "type": "local", "command": ["/bin/cpt", "mcp", "--external"], "environment": vars, "enabled": true }));
        let empty = BTreeMap::new();
        assert!(entry("agy", &empty).get("env").is_none() && entry("opencode", &empty).get("environment").is_none());
    }

    #[test]
    fn only_macos_has_folders_of_application_bundles() {
        let host = |os| HostPaths { os, home: PathBuf::from("/Users/alice"), xdg_config: None, app_data: None, vars: BTreeMap::new() };
        assert_eq!(app_dirs(&host(HostOs::MacOs)), [PathBuf::from("/Applications"), PathBuf::from("/Users/alice/Applications")]);
        assert!(app_dirs(&host(HostOs::Linux)).is_empty() && app_dirs(&host(HostOs::Windows)).is_empty());
    }

    #[test]
    fn loc_resolve_honors_env_xdg_and_os_app_data() {
        let clients = Clients::bundled();
        let mut vars = BTreeMap::new();
        vars.insert("CODEX_HOME".into(), "/custom/codex".into());
        let host = HostPaths { os: HostOs::MacOs, home: PathBuf::from("/Users/alice"), xdg_config: Some(PathBuf::from("/custom/xdg")), app_data: None, vars };
        let codex = clients.find("codex").unwrap();
        assert_eq!(codex.mcp.as_ref().unwrap().file.resolve(&host), PathBuf::from("/custom/codex/config.toml"));
        let opencode = clients.find("opencode").unwrap();
        assert_eq!(opencode.mcp.as_ref().unwrap().file.resolve(&host), PathBuf::from("/custom/xdg/opencode/opencode.json"));
        let vscode = clients.find("vscode").unwrap();
        assert_eq!(vscode.mcp.as_ref().unwrap().file.resolve(&host), PathBuf::from("/Users/alice/Library/Application Support/Code/User/mcp.json"));

        let win = HostPaths { os: HostOs::Windows, home: PathBuf::from("C:/Users/alice"), xdg_config: None, app_data: None, vars: BTreeMap::new() };
        assert_eq!(vscode.mcp.as_ref().unwrap().file.resolve(&win), PathBuf::from("C:/Users/alice/AppData/Roaming/Code/User/mcp.json"));

        let vars = clients.env_var_names();
        assert!(vars.contains("CODEX_HOME"));
        assert!(vars.contains("CLAUDE_CONFIG_DIR"));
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
        let clients = Clients::bundled();
        let cc = clients.find("claude-code").unwrap();
        let cli = cc.mcp.as_ref().unwrap().owner_cli.expect("claude-code uses OwnerCli");
        assert_eq!(cli.bin(), "claude");
        assert_eq!(cli.add_args("cpt", r#"{"command":"/bin/cpt"}"#), ["mcp", "add-json", "--scope", "user", "cpt", r#"{"command":"/bin/cpt"}"#]);
        assert_eq!(cli.remove_args("cpt"), ["mcp", "remove", "--scope", "user", "cpt"]);
        assert!(clients.find("codex").unwrap().mcp.as_ref().unwrap().owner_cli.is_none());
    }
}
