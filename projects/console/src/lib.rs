#![forbid(unsafe_code)]
//! cpt-console: the person's console for cpt. One model for every face:
//!
//! * [`config`]: the settings (`<config>/console.toml`), shared by the GUI and the text views;
//! * [`model`]: what a panel shows (`cpt.panel/1`) and what a person may do (actions);
//! * [`panels`]: the built-in panels, made from cpt's answers;
//! * [`project_panel`]: projects' static panel contributions, installed as governed files;
//! * [`ext_setup`]: writing panel/voice entries of that governed registration from the GUI;
//! * [`extension`]: entry points (`<config>/ext/console.toml`, governed): panel programs,
//!   view scripts, the terminal;
//! * [`actions`]: what is done for the person, checked again here;
//! * [`review`]: reviewing a Work's artifact, one new round per save, and its history;
//! * [`text`]: panels as text (the text views; a TUI's starting point);
//! * [`server`]: the GUI, a page on 127.0.0.1.

pub mod actions;
pub mod ask;
pub mod config;
pub mod explain;
pub mod ext_setup;
pub mod extension;
pub mod flows;
pub mod form;
pub mod guide;
pub mod live;
pub mod model;
mod own;
pub mod panels;
pub mod project_panel;
pub mod review;
pub mod server;
pub mod settings;
pub mod source;
mod terminal;
pub mod text;
pub mod ui_assets;

use config::{Config, PanelSpec};
use extension::Extensions;
use model::Panel;
use serde_json::{json, Map, Value};
use source::Source;
use std::path::{Path, PathBuf};

/// Today, as `YYYY-MM-DD` (UTC), for commands the person copies.
pub fn clock_today() -> String {
    cpt_client::rfc3339_unix(cpt_client::now_unix())[..10].to_owned()
}

/// Now, as RFC 3339 in UTC (`YYYY-MM-DDThh:mm:ssZ`), for records the console writes.
pub fn clock_now() -> String {
    cpt_client::rfc3339_unix(cpt_client::now_unix())
}

/// The console, as every face sees it.
pub struct Console {
    pub path: PathBuf,
    pub config: Config,
    pub source: Source,
    pub ext: Extensions,
    /// Why labels of the tree do not work with this configuration, in cpt's words.
    pub blocked: Vec<String>,
    /// The last page refreshes, by the page's name for them (see [`source::Refresh`]).
    pub refreshes: std::sync::Mutex<std::collections::VecDeque<(String, std::sync::Arc<source::Refresh>)>>,
}

/// The refreshes kept: a page's last, and those of a few other pages.
const REFRESHES: usize = 4;

impl Console {
    /// Read the settings at `path`, find the tree (from `from`), read the extensions.
    pub fn open(path: &Path, exe: PathBuf, from: &Path) -> Result<Console, String> {
        let config = Config::load(path)?;
        let root = source::find_root(config.root.as_deref(), from)?;
        let (compartments, blocked) = source::labels(&exe, &root);
        let source = Source { exe, root, compartments, person: None, person_until: None, refresh: None };
        let ext = Extensions::load(&source, config::EXT_NAME);
        Ok(Console { path: path.to_path_buf(), config, source, ext, blocked, refreshes: Default::default() })
    }

    /// Read the settings file again (after the person changed it).
    pub fn reload(&mut self) -> Result<(), String> {
        self.config = Config::load(&self.path)?;
        (self.source.compartments, self.blocked) = source::labels(&self.source.exe, &self.source.root);
        self.ext = Extensions::load(&self.source, config::EXT_NAME);
        Ok(())
    }

    /// Every panel a layout may use: the built-in ones, then `ext:<name>`.
    pub fn panel_names(&self) -> Vec<String> {
        panels::BUILTIN.iter().map(|b| b.name.to_string()).chain(self.ext.panels.iter().map(|p| format!("ext:{}", p.name))).collect()
    }

    pub fn problems(&self) -> Vec<String> {
        let mut p = self.config.problems(&self.panel_names());
        p.extend(self.ext.problems.iter().cloned());
        if !self.blocked.is_empty() {
            // Most often the console was started without the tree's own configuration.
            let (config, state, at) = (cpt_client::env::CONFIG_DIR, cpt_client::env::STATE_DIR, self.path.display());
            p.push(if self.config.locale == "en" {
                format!("The tree and the configuration in use do not match. If this tree has a configuration of its own, start the console with its {config} and {state}. In use: {at}")
            } else {
                format!("ツリーと、使っている設定が合っていません。このツリーに専用の設定があるなら、{config} と {state} をそれに合わせて Console を起動し直してください。いまの設定: {at}")
            });
            p.extend(self.blocked.iter().cloned());
        }
        if self.config.surface.is_some() && !self.ext.surface {
            p.push("surface is set, but ext/console.toml is not a registered surface ([cpt] surface = true, then cpt ext accept)".into());
        }
        p
    }

    fn surface(&self) -> Option<String> {
        self.config.surface.clone().filter(|_| self.ext.surface)
    }

    /// What the faces need to draw: layouts, panels there are, the look, the keys.
    pub fn describe(&self) -> Value {
        let panels: Vec<Value> = panels::BUILTIN
            .iter()
            .map(|b| json!({ "name": b.name, "title": if self.config.locale == "en" { b.en } else { b.ja }, "filters": b.filters, "builtin": true }))
            .chain(self.ext.panels.iter().map(
                |p| json!({ "name": format!("ext:{}", p.name), "title": p.title.clone().unwrap_or_else(|| p.name.clone()), "filters": [], "builtin": false }),
            ))
            .collect();
        json!({
            "schema": "cpt.console/1",
            "config": self.config,
            "panels": panels,
            "views": self.ext.view_names(),
            "compartments": self.source.compartments.iter().map(|(c, _)| c).collect::<Vec<_>>(),
            "root": self.source.root,
            "cpt": self.source.exe,
            "settings_file": self.path,
            "surface": self.surface(),
            "person": self.source.acts(),
            "person_until": self.source.person_until,
            "person_ended": self.source.person.is_some() && self.source.ended(),
            "problems": self.problems(),
            // Standard layouts this file does not have (the settings page offers them).
            "layouts_behind": self.config.layouts_behind(),
            "builtin_views": model::VIEWS,
            "colors": config::COLORS,
            "commands": config::COMMANDS,
            // Push-to-talk is there when its program is registered (ext/console.toml [voice]),
            // or let ([cpt.uses.dictate]): then who hears it is decided for each compartment.
            "voice": self.ext.voice.is_some() || self.ext.dictate,
            "voice_by_compartment": self.ext.dictate,
            "forms": self.ext.forms.len(),
        })
    }

    /// The source a page's refresh `id` reads from: what its panels ask alike is asked once.
    pub fn reading(&self, id: Option<&str>) -> Source {
        let id = id.filter(|i| !i.is_empty() && i.len() <= 64);
        let refresh = id.map(|id| {
            let mut kept = self.refreshes.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, r)) = kept.iter().find(|(k, _)| k == id) {
                return r.clone();
            }
            if kept.len() >= REFRESHES {
                kept.pop_front();
            }
            let r = std::sync::Arc::<source::Refresh>::default();
            kept.push_back((id.to_owned(), r.clone()));
            r
        });
        Source { refresh, ..self.source.clone() }
    }

    /// Build the panel a layout's spec names. `compartment`: the console's compartment filter.
    pub fn panel(&self, spec: &PanelSpec, compartment: Option<&str>) -> Panel {
        self.panel_from(&self.source, spec, compartment)
    }

    /// [`Console::panel`], read from `source` (a refresh's: [`Console::reading`]).
    pub fn panel_from(&self, source: &Source, spec: &PanelSpec, compartment: Option<&str>) -> Panel {
        let layouts = self.config.layout_panels();
        if let Some(name) = spec.kind.strip_prefix("ext:") {
            let req = json!({ "filter": spec.filter, "options": spec.options, "locale": self.config.locale, "compartment": compartment });
            let missing = !self.ext.has_panel(name);
            let p = self.ext.run_panel(source, name, &req).unwrap_or_else(|e| {
                let form = match extension::extension_settings_file(&e) {
                    Some(file) if self.ext.has_form_for(&file) => extension::FormState::Installed,
                    Some(file) if project_panel::discovered_form_for(&file) => extension::FormState::Installable,
                    _ => extension::FormState::Unavailable,
                };
                extension::failure_panel(spec.title.as_deref().unwrap_or(name), name, &e, &self.config.locale, &self.ext.problems, missing, form)
            });
            let p = match &spec.title {
                Some(t) => Panel { title: t.clone(), ..p },
                None => p,
            };
            return match compartment {
                Some(c) => p.only(c),
                None => p,
            };
        }
        let options: Map<String, Value> = spec.options.iter().filter_map(|(k, v)| serde_json::to_value(v).ok().map(|v| (k.clone(), v))).collect();
        panels::build(
            source,
            &panels::Ask {
                kind: spec.kind.clone(),
                title: spec.title.clone(),
                filter: spec.filter.clone(),
                options,
                locale: self.config.locale.clone(),
                compartment: compartment.map(str::to_owned),
                surface: self.surface(),
                layouts,
                person: self.source.acts(),
            },
        )
    }

    /// The panels of layout `name`, built.
    pub fn layout(&self, name: &str, compartment: Option<&str>) -> Result<Vec<(PanelSpec, Panel)>, String> {
        let l = self
            .config
            .layout
            .get(name)
            .ok_or(format!("no layout {name:?} (there are {})", self.config.layout.keys().cloned().collect::<Vec<_>>().join(", ")))?;
        Ok(l.panel.iter().map(|s| (s.clone(), self.panel(s, compartment))).collect())
    }
}
