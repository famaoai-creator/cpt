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
pub mod config;
pub mod ext_setup;
pub mod extension;
pub mod flows;
pub mod form;
pub mod guide;
pub mod live;
pub mod model;
pub mod panels;
pub mod project_panel;
pub mod review;
pub mod server;
pub mod settings;
pub mod source;
pub mod text;
pub mod ui_assets;

use config::{Config, PanelSpec};
use extension::Extensions;
use model::Panel;
use serde_json::{json, Map, Value};
use source::Source;
use std::path::{Path, PathBuf};

/// Now (UTC): days since 1970 and seconds into the day.
fn clock_parts() -> (i64, i64) {
    let secs = cpt_client::now_unix();
    (secs.div_euclid(86_400), secs.rem_euclid(86_400))
}

/// The civil date of a day since 1970 (Howard Hinnant).
fn civil(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Today, as `YYYY-MM-DD` (UTC), for commands the person copies.
pub fn clock_today() -> String {
    civil(clock_parts().0)
}

/// Now, as RFC 3339 in UTC (`YYYY-MM-DDThh:mm:ssZ`), for records the console writes.
pub fn clock_now() -> String {
    let (days, s) = clock_parts();
    format!("{}T{:02}:{:02}:{:02}Z", civil(days), s / 3600, s / 60 % 60, s % 60)
}

/// The console, as every face sees it.
pub struct Console {
    pub path: PathBuf,
    pub config: Config,
    pub source: Source,
    pub ext: Extensions,
}

impl Console {
    /// Read the settings at `path`, find the tree (from `from`), read the extensions.
    pub fn open(path: &Path, exe: PathBuf, from: &Path) -> Result<Console, String> {
        let config = Config::load(path)?;
        let root = source::find_root(config.root.as_deref(), from)?;
        let source = Source::new(exe, root);
        let ext = Extensions::load(&source, config::EXT_NAME);
        Ok(Console { path: path.to_path_buf(), config, source, ext })
    }

    /// Read the settings file again (after the person changed it).
    pub fn reload(&mut self) -> Result<(), String> {
        self.config = Config::load(&self.path)?;
        self.source.compartments = source::compartments(&self.source.exe, &self.source.root);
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
            "person": self.source.person.is_some(),
            "problems": self.problems(),
            "builtin_views": model::VIEWS,
            "colors": config::COLORS,
            "commands": config::COMMANDS,
            // Push-to-talk is there when its program is registered (ext/console.toml [voice]).
            "voice": self.ext.voice.is_some(),
            "forms": self.ext.forms.len(),
        })
    }

    /// Build the panel a layout's spec names. `compartment`: the console's compartment filter.
    pub fn panel(&self, spec: &PanelSpec, compartment: Option<&str>) -> Panel {
        let layouts: Vec<String> = self.config.layout.keys().cloned().collect();
        if let Some(name) = spec.kind.strip_prefix("ext:") {
            let req = json!({ "filter": spec.filter, "options": spec.options, "locale": self.config.locale, "compartment": compartment });
            let missing = !self.ext.has_panel(name);
            let p = self.ext.run_panel(&self.source, name, &req).unwrap_or_else(|e| {
                let settings_file = extension::extension_settings_file(&e);
                let has_form = settings_file.as_ref().is_some_and(|file| self.ext.has_form_for(file));
                let installable_form = !has_form && settings_file.as_ref().is_some_and(|file| project_panel::discovered_form_for(file));
                extension::failure_panel_with_form_state(
                    spec.title.as_deref().unwrap_or(name),
                    name,
                    &e,
                    &self.config.locale,
                    &self.ext.problems,
                    missing,
                    has_form,
                    installable_form,
                )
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
            &self.source,
            &panels::Ask {
                kind: spec.kind.clone(),
                title: spec.title.clone(),
                filter: spec.filter.clone(),
                options,
                locale: self.config.locale.clone(),
                compartment: compartment.map(str::to_owned),
                surface: self.surface(),
                layouts,
                person: self.source.person.is_some(),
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
