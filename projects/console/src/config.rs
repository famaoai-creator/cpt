//! The console's settings: one file, `<config>/console.toml`, read by every face of the
//! console (the GUI and the text views; a TUI reads the same). It holds how things look and
//! where they go, never what may run: programs (extension panels, view scripts, the terminal)
//! are declared in `<config>/ext/console.toml`, a governed file the person accepts
//! (`cpt ext accept`). So this file may be changed from the GUI's settings page.
//!
//! ```toml
//! start = "overview"            # the layout shown first
//! locale = "ja"                 # ja | en
//! root = "/work/tree"           # optional: else found from the folder it starts in
//! surface = "console"           # optional: the registered extension that answers questions
//!
//! [look]
//! theme = "auto"                # auto | light | dark | a [theme.<name>]
//! density = "comfortable"       # comfortable | compact
//! accent = "#2f6fed"
//! font_scale = 1.0
//!
//! [refresh]
//! seconds = 15
//!
//! [keys]                        # the same keys in every face
//! "g o" = "layout overview"
//! "r" = "refresh"
//!
//! [layout.overview]
//! title = "概要"
//! columns = 12
//! [[layout.overview.panel]]
//! use = "queue"                 # a built-in panel, or ext:<panel> from ext/console.toml
//! span = 8                      # columns it takes
//! rows = 2                      # height, in rows
//! filter = { compartment = "company-a" }
//! ```

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FILE: &str = "console.toml";
pub const EXT_NAME: &str = "console";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "start_default")]
    pub start: String,
    #[serde(default = "locale_default")]
    pub locale: String,
    /// The order of the layouts' tabs (those not named follow, by name).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(default)]
    pub look: Look,
    #[serde(default)]
    pub refresh: Refresh,
    #[serde(default)]
    pub keys: BTreeMap<String, String>,
    #[serde(default)]
    pub gui: Gui,
    #[serde(default)]
    pub tui: Tui,
    #[serde(default)]
    pub theme: BTreeMap<String, Theme>,
    #[serde(default)]
    pub layout: BTreeMap<String, Layout>,
}

fn start_default() -> String {
    TODAY.into()
}
fn locale_default() -> String {
    "ja".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    #[serde(default = "theme_default")]
    pub theme: String,
    #[serde(default = "density_default")]
    pub density: String,
    /// The design style (Kyberion's KDS): standard, editorial, midnight-signal,
    /// graphite-executive, aurora, paper-minimal. A TUI keeps to its own colors.
    #[serde(default = "style_default")]
    pub style: String,
    #[serde(default = "accent_default")]
    pub accent: String,
    #[serde(default = "scale_default")]
    pub font_scale: f64,
}
fn theme_default() -> String {
    "auto".into()
}
fn density_default() -> String {
    "comfortable".into()
}
fn style_default() -> String {
    "standard".into()
}
/// The styles the GUI knows.
pub const STYLES: &[&str] = &[
    "standard",
    "editorial",
    "midnight-signal",
    "graphite-executive",
    "aurora",
    "paper-minimal",
];
fn accent_default() -> String {
    "#2f6fed".into()
}
fn scale_default() -> f64 {
    1.0
}
impl Default for Look {
    fn default() -> Self {
        Look {
            theme: theme_default(),
            style: style_default(),
            density: density_default(),
            accent: accent_default(),
            font_scale: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refresh {
    #[serde(default = "seconds_default")]
    pub seconds: u32,
    #[serde(default)]
    pub paused: bool,
}
fn seconds_default() -> u32 {
    15
}
impl Default for Refresh {
    fn default() -> Self {
        Refresh {
            seconds: 15,
            paused: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gui {
    /// 0: any free port. The GUI listens on 127.0.0.1 only.
    #[serde(default)]
    pub port: u16,
    #[serde(default = "yes")]
    pub open_browser: bool,
    /// Hours the console acts for the person after the grant at the terminal (1 to 24).
    #[serde(default = "grant_default")]
    pub grant_hours: u64,
}
fn grant_default() -> u64 {
    12
}
fn yes() -> bool {
    true
}
impl Default for Gui {
    fn default() -> Self {
        Gui {
            port: 0,
            open_browser: true,
            grant_hours: 12,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tui {
    #[serde(default = "yes")]
    pub mouse: bool,
    #[serde(default = "yes")]
    pub unicode: bool,
    /// Width of the text views; 0: the terminal's.
    #[serde(default)]
    pub width: u16,
}
impl Default for Tui {
    fn default() -> Self {
        Tui {
            mouse: true,
            unicode: true,
            width: 0,
        }
    }
}

/// A theme: colors as `#rrggbb`. The GUI uses them as they are; a TUI takes the nearest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    /// light | dark: what the rest starts from.
    #[serde(default = "base_default")]
    pub base: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub colors: BTreeMap<String, String>,
}
fn base_default() -> String {
    "light".into()
}

/// The color names a theme may set.
pub const COLORS: &[&str] = &[
    "bg", "surface", "raised", "fg", "muted", "line", "accent", "ok", "warn", "bad", "info",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default = "columns_default")]
    pub columns: u8,
    #[serde(default)]
    pub panel: Vec<PanelSpec>,
}
fn columns_default() -> u8 {
    12
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSpec {
    #[serde(rename = "use")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default = "span_default")]
    pub span: u8,
    #[serde(default = "rows_default")]
    pub rows: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<u32>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub filter: BTreeMap<String, String>,
    /// The panel's own options (columns to show, how many lines, ...).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, toml::Value>,
}
fn span_default() -> u8 {
    6
}
fn rows_default() -> u8 {
    1
}

/// The day's layout: every console has it.
pub const TODAY: &str = "today";
/// The keys that come with it when a file has none of its own for them.
const DAY_KEYS: &[&str] = &["g t", "a"];

/// Commands a key may run, in every face.
pub const COMMANDS: &[&str] = &[
    "act",
    "layout",
    "refresh",
    "pause",
    "search",
    "palette",
    "help",
    "settings",
    "theme",
    "compartment",
    "focus-next",
    "focus-prev",
    "drawer-close",
];

impl Config {
    /// The file, or the defaults when there is none.
    pub fn load(path: &Path) -> Result<Config, String> {
        match std::fs::read_to_string(path) {
            Ok(t) => Config::parse(&t).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::defaults()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        let mut c: Config = toml::from_str(text).map_err(|e| e.to_string())?;
        if c.layout.is_empty() {
            c.layout = Config::defaults().layout;
        }
        if c.keys.is_empty() {
            c.keys = Config::defaults().keys;
        }
        // The day's layout and its keys come with every console, also one whose file was
        // written before it existed. A [layout.today] the person wrote is kept as written.
        if !c.layout.contains_key(TODAY) {
            let d = Config::defaults();
            if let Some(l) = d.layout.get(TODAY) {
                c.layout.insert(TODAY.into(), l.clone());
            }
            if !c.tabs.is_empty() && !c.tabs.iter().any(|t| t == TODAY) {
                c.tabs.insert(0, TODAY.into());
            }
            for (k, v) in d.keys.iter().filter(|(k, v)| DAY_KEYS.contains(&k.as_str()) && !v.is_empty()) {
                if !c.keys.contains_key(k) && !c.keys.values().any(|x| x == v) {
                    c.keys.insert(k.clone(), v.clone());
                }
            }
        }
        Ok(c)
    }

    /// What the console shows when the person wrote nothing.
    pub fn defaults() -> Config {
        Config::parse_raw(DEFAULT).expect("the default settings parse")
    }

    fn parse_raw(text: &str) -> Result<Config, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// The layouts in their tabs' order.
    pub fn tab_order(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .tabs
            .iter()
            .filter(|t| self.layout.contains_key(*t))
            .cloned()
            .collect();
        out.extend(
            self.layout
                .keys()
                .filter(|k| !out.contains(k))
                .cloned()
                .collect::<Vec<_>>(),
        );
        out
    }

    /// Everything wrong with these settings, given the panels there are (built-in and
    /// extensions'); empty when they hold.
    pub fn problems(&self, panels: &[String]) -> Vec<String> {
        let mut p = Vec::new();
        if !["ja", "en"].contains(&self.locale.as_str()) {
            p.push(format!("locale {:?}: ja or en", self.locale));
        }
        for t in &self.tabs {
            if !self.layout.contains_key(t) {
                p.push(format!("tabs: no layout {t:?}"));
            }
        }
        if !self.layout.contains_key(&self.start) {
            p.push(format!(
                "start {:?}: no [layout.{}]",
                self.start, self.start
            ));
        }
        if let Some(s) = &self.surface {
            if !valid_name(s) {
                p.push(format!("surface {s:?}: an extension's name (a-z, 0-9, -)"));
            }
        }
        let themes: Vec<&str> = ["auto", "light", "dark"]
            .into_iter()
            .chain(self.theme.keys().map(String::as_str))
            .collect();
        if !themes.contains(&self.look.theme.as_str()) {
            p.push(format!(
                "look.theme {:?}: one of {}",
                self.look.theme,
                themes.join(", ")
            ));
        }
        if !STYLES.contains(&self.look.style.as_str()) {
            p.push(format!(
                "look.style {:?}: one of {}",
                self.look.style,
                STYLES.join(", ")
            ));
        }
        if !["comfortable", "compact"].contains(&self.look.density.as_str()) {
            p.push(format!(
                "look.density {:?}: comfortable or compact",
                self.look.density
            ));
        }
        if !is_color(&self.look.accent) {
            p.push(format!(
                "look.accent {:?}: a color #rrggbb",
                self.look.accent
            ));
        }
        if !(0.75..=1.5).contains(&self.look.font_scale) {
            p.push("look.font_scale: 0.75 to 1.5".into());
        }
        if !(1..=24).contains(&self.gui.grant_hours) {
            p.push("gui.grant_hours: 1 to 24".into());
        }
        if self.refresh.seconds < 2 || self.refresh.seconds > 3600 {
            p.push("refresh.seconds: 2 to 3600".into());
        }
        for (name, t) in &self.theme {
            if !valid_name(name) || ["auto", "light", "dark"].contains(&name.as_str()) {
                p.push(format!(
                    "[theme.{name}]: a name of a-z, 0-9, - (not auto, light, dark)"
                ));
            }
            if !["light", "dark"].contains(&t.base.as_str()) {
                p.push(format!("[theme.{name}] base: light or dark"));
            }
            for (k, v) in &t.colors {
                if !COLORS.contains(&k.as_str()) {
                    p.push(format!(
                        "[theme.{name}.colors] {k}: one of {}",
                        COLORS.join(", ")
                    ));
                } else if !is_color(v) {
                    p.push(format!(
                        "[theme.{name}.colors] {k} = {v:?}: a color #rrggbb"
                    ));
                }
            }
        }
        for (key, cmd) in &self.keys {
            if key.trim().is_empty() || key.split(' ').count() > 3 {
                p.push(format!(
                    "keys {key:?}: one key, or up to three in a row (\"g o\")"
                ));
            }
            let mut w = cmd.split_whitespace();
            match (w.next(), w.next()) {
                (Some("layout"), Some(l)) if !self.layout.contains_key(l) => {
                    p.push(format!("keys {key:?}: no layout {l:?}"))
                }
                (Some("layout"), None) => p.push(format!("keys {key:?}: layout needs its name")),
                (Some(c), _) if !COMMANDS.contains(&c) => p.push(format!(
                    "keys {key:?}: {c:?} is not a command ({})",
                    COMMANDS.join(", ")
                )),
                (None, _) => p.push(format!("keys {key:?}: no command")),
                _ => {}
            }
        }
        for (name, l) in &self.layout {
            if !valid_name(name) {
                p.push(format!("[layout.{name}]: a name of a-z, 0-9, -"));
            }
            if !(1..=24).contains(&l.columns) {
                p.push(format!("[layout.{name}] columns: 1 to 24"));
            }
            for (i, s) in l.panel.iter().enumerate() {
                let at = format!("[layout.{name}] panel {}", i + 1);
                // An extension panel need not be registered yet: until it is, the panel
                // says how (a shared layout works before every extension is put in).
                let ext_ok = s.kind.strip_prefix("ext:").is_some_and(valid_name);
                if !panels.contains(&s.kind) && !ext_ok {
                    p.push(format!(
                        "{at}: no panel {:?} (built in: {}; extensions: ext:<name>)",
                        s.kind,
                        panels
                            .iter()
                            .filter(|x| !x.starts_with("ext:"))
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                if s.span == 0 || s.span > l.columns {
                    p.push(format!("{at}: span 1 to {}", l.columns));
                }
                if !(1..=6).contains(&s.rows) {
                    p.push(format!("{at}: rows 1 to 6"));
                }
                if s.refresh.is_some_and(|r| !(2..=3600).contains(&r)) {
                    p.push(format!("{at}: refresh 2 to 3600"));
                }
            }
        }
        p
    }
}

pub fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 63
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn is_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// The settings the console starts with (and `cpt-console init` writes, with comments).
pub const DEFAULT: &str = include_str!("../console.example.toml");

// ---- writing it back, keeping the person's comments ----

/// Change one value (`look.theme`, `refresh.seconds`, `start`, ...) in the file's text.
pub fn set_value(text: &str, dotted: &str, value: &serde_json::Value) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let parts: Vec<&str> = dotted.split('.').collect();
    let (last, path) = parts.split_last().ok_or("no key")?;
    let mut table = doc.as_table_mut();
    for p in path {
        let entry = table
            .entry(p)
            .or_insert(toml_edit::Item::Table(toml_edit::Table::new()));
        table = entry.as_table_mut().ok_or(format!("{p} is not a table"))?;
    }
    let v: toml_edit::Value = match value {
        serde_json::Value::String(s) => s.as_str().into(),
        serde_json::Value::Bool(b) => (*b).into(),
        serde_json::Value::Number(n) if n.is_i64() => n.as_i64().unwrap_or(0).into(),
        serde_json::Value::Number(n) => n.as_f64().unwrap_or(0.0).into(),
        _ => return Err("a value is text, a number or true/false".into()),
    };
    table.insert(last, toml_edit::value(v));
    Ok(doc.to_string())
}

/// Put layout `name` as given (replacing the one there), keeping the rest of the file.
pub fn set_layout(text: &str, name: &str, layout: &Layout) -> Result<String, String> {
    if !valid_name(name) {
        return Err(format!("{name:?}: a layout's name is a-z, 0-9, -"));
    }
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let new: toml_edit::DocumentMut = toml::to_string(layout)
        .map_err(|e| e.to_string())?
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let layouts = doc
        .as_table_mut()
        .entry("layout")
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()));
    let layouts = layouts.as_table_mut().ok_or("layout is not a table")?;
    layouts.set_implicit(true);
    let mut t = new.as_table().clone();
    t.set_implicit(false);
    layouts.insert(name, toml_edit::Item::Table(t));
    Ok(doc.to_string())
}

/// Remove layout `name`.
pub fn remove_layout(text: &str, name: &str) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    if let Some(l) = doc.get_mut("layout").and_then(|l| l.as_table_mut()) {
        l.remove(name);
    }
    if let Some(t) = doc.get_mut("tabs").and_then(|t| t.as_array_mut()) {
        t.retain(|v| v.as_str() != Some(name));
    }
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builtin() -> Vec<String> {
        crate::panels::BUILTIN
            .iter()
            .map(|p| p.name.to_string())
            .collect()
    }

    #[test]
    fn the_defaults_hold() {
        let c = Config::defaults();
        assert!(
            c.problems(&builtin()).is_empty(),
            "{:?}",
            c.problems(&builtin())
        );
        assert!(c.layout.contains_key(&c.start));
    }

    #[test]
    fn the_days_layout_comes_with_an_older_file_and_a_written_one_is_kept() {
        let c = Config::parse("tabs = [\"work\"]\n[keys]\n\"r\" = \"refresh\"\n[layout.work]\ncolumns = 12\n").unwrap();
        assert!(c.layout.contains_key(TODAY) && c.layout.contains_key("work"));
        assert_eq!(c.tabs, ["today", "work"]);
        assert_eq!(c.keys.get("g t").map(String::as_str), Some("layout today"));
        assert_eq!(c.keys.get("a").map(String::as_str), Some("act"));
        assert!(c.problems(&builtin()).is_empty(), "{:?}", c.problems(&builtin()));
        let mine = Config::parse("[keys]\n\"a\" = \"refresh\"\n[layout.today]\ntitle = \"mine\"\ncolumns = 6\n").unwrap();
        assert_eq!(mine.layout[TODAY].title.as_deref(), Some("mine"));
        assert_eq!(mine.keys["a"], "refresh", "a key the person bound stays theirs");
        // The defaults open on it.
        assert_eq!(Config::defaults().start, TODAY);
    }

    #[test]
    fn problems_are_named() {
        let c = Config::parse("start = \"x\"\n[look]\ntheme = \"neon\"\naccent = \"red\"\n[keys]\n\"q\" = \"explode\"\n[layout.x]\ncolumns = 4\n[[layout.x.panel]]\nuse = \"nope\"\nspan = 9\n").unwrap();
        let p = c.problems(&builtin()).join("\n");
        for want in [
            "look.theme",
            "look.accent",
            "explode",
            "no panel \"nope\"",
            "span 1 to 4",
        ] {
            assert!(p.contains(want), "{want} in {p}");
        }
        assert!(
            Config::parse("bogus = 1").is_err(),
            "unknown keys are refused"
        );
    }

    #[test]
    fn writing_keeps_comments() {
        let text = "# mine\nstart = \"overview\"\n[look]\ntheme = \"auto\" # keep\n";
        let t = set_value(text, "look.theme", &serde_json::json!("dark")).unwrap();
        assert!(
            t.contains("# mine") && t.contains("theme = \"dark\""),
            "{t}"
        );
        let t = set_value(&t, "refresh.seconds", &serde_json::json!(30)).unwrap();
        assert_eq!(Config::parse(&t).unwrap().refresh.seconds, 30);
        let l = Layout {
            title: Some("T".into()),
            icon: None,
            columns: 12,
            panel: vec![PanelSpec {
                kind: "works".into(),
                title: None,
                span: 12,
                rows: 2,
                refresh: None,
                filter: Default::default(),
                options: Default::default(),
            }],
        };
        let t = set_layout(&t, "mine", &l).unwrap();
        let c = Config::parse(&t).unwrap();
        assert_eq!(c.layout["mine"], l);
        assert!(t.contains("# mine"));
        let t = format!("tabs = [\"mine\", \"work\"]\n{t}");
        assert_eq!(
            Config::parse(&t).unwrap().tab_order(),
            ["today", "mine"],
            "a tab with no layout is not shown (the day's layout is always there)"
        );
        let t = remove_layout(&t, "mine").unwrap();
        let c = Config::parse(&t).unwrap();
        assert!(!c.layout.contains_key("mine") && c.tabs == ["work"], "{t}");
    }
}
