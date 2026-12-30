//! Governed operator settings (`ext/companion.toml`) and `cpt.settings-check/1` validator.

use crate::state::Locale;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SETTINGS_FILE: &str = "ext/companion.toml";
pub const SETTINGS_CHECK_REQUEST_SCHEMA: &str = "cpt.settings-check-request/1";
pub const SETTINGS_CHECK_SCHEMA: &str = "cpt.settings-check/1";
/// The use the person declares for push-to-talk (`[cpt.uses.dictate]`), and its contract.
pub const DICTATE: (&str, &str) = ("dictate", cpt_client::contracts::DICTATE);
pub const MAX_SETTINGS_CHECK_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompanionSettings {
    pub default_pack: Option<String>,
    pub packs_dir: Option<PathBuf>,
    pub locale: Option<Locale>,
    pub port: Option<u16>,
    pub desk: Option<PathBuf>,
    pub voice_stt: Option<PathBuf>,
    pub voice_stt_args: Vec<String>,
    /// The person declared [`DICTATE`].
    pub dictate: bool,
    pub tts: Option<PathBuf>,
    pub tts_args: Vec<String>,
    pub renderer_plugin: Option<PathBuf>,
    pub compartment_packs: BTreeMap<String, String>,
}

const KNOWN_TOP_KEYS: &[&str] =
    &["default_pack", "packs_dir", "locale", "port", "desk", "voice_stt", "voice_stt_args", "tts", "tts_args", "renderer_plugin", "compartments", "cpt"];

fn check_abs_path(key: &str, v: &Value, problems: &mut Vec<(String, String)>) -> Option<PathBuf> {
    let Some(s) = v.as_str() else {
        problems.push((key.into(), "expected an absolute path string".into()));
        return None;
    };
    if s.is_empty() || !cpt_client::name::line_ok(s, 1024) || !Path::new(s).is_absolute() {
        problems.push((key.into(), "must be a non-empty absolute path without control characters".into()));
        return None;
    }
    Some(PathBuf::from(s))
}

fn check_args_array(key: &str, v: &Value, problems: &mut Vec<(String, String)>) -> Vec<String> {
    let Some(arr) = v.as_array() else {
        problems.push((key.into(), "expected an array of strings".into()));
        return Vec::new();
    };
    if arr.len() > 32 {
        problems.push((key.into(), "at most 32 arguments are allowed".into()));
        return Vec::new();
    }
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(s) = item.as_str() else {
            problems.push((format!("{key}.{idx}"), "argument must be a string".into()));
            continue;
        };
        if s.is_empty() || !cpt_client::name::line_ok(s, 256) {
            problems.push((format!("{key}.{idx}"), "argument must be 1..=256 chars without control characters".into()));
            continue;
        }
        out.push(s.to_owned());
    }
    out
}

/// Validate and parse `ext/companion.toml` JSON into [`CompanionSettings`].
/// Collects every key-scoped problem for `cpt-console` settings checks.
pub fn validate_and_parse(settings: &Value) -> Result<CompanionSettings, Vec<(String, String)>> {
    let mut problems = Vec::new();
    let Some(obj) = settings.as_object() else {
        return Err(vec![(String::new(), "settings must be a TOML table".into())]);
    };

    for k in obj.keys() {
        if !KNOWN_TOP_KEYS.contains(&k.as_str()) {
            problems.push((k.clone(), format!("unknown setting key {k:?}")));
        }
    }

    let mut parsed = CompanionSettings::default();

    if let Some(v) = obj.get("default_pack") {
        match v.as_str() {
            Some(s) => match cpt_client::name::check("default_pack", s) {
                Ok(()) => parsed.default_pack = Some(s.to_owned()),
                Err(e) => problems.push(("default_pack".into(), e)),
            },
            None => problems.push(("default_pack".into(), "expected a string pack id".into())),
        }
    }

    if let Some(v) = obj.get("packs_dir") {
        parsed.packs_dir = check_abs_path("packs_dir", v, &mut problems);
    }

    if let Some(v) = obj.get("locale") {
        match v.as_str().map(Locale::parse) {
            Some(Ok(l)) => parsed.locale = Some(l),
            Some(Err(e)) => problems.push(("locale".into(), e)),
            None => problems.push(("locale".into(), "expected \"ja\" or \"en\"".into())),
        }
    }

    if let Some(v) = obj.get("port") {
        match v.as_u64().and_then(|n| u16::try_from(n).ok()) {
            Some(p) => parsed.port = Some(p),
            None => problems.push(("port".into(), "port must be an integer between 0 and 65535".into())),
        }
    }

    if let Some(v) = obj.get("desk") {
        parsed.desk = check_abs_path("desk", v, &mut problems);
    }

    if let Some(v) = obj.get("voice_stt") {
        parsed.voice_stt = check_abs_path("voice_stt", v, &mut problems);
    }
    if let Some(v) = obj.get("voice_stt_args") {
        parsed.voice_stt_args = check_args_array("voice_stt_args", v, &mut problems);
    }

    if let Some(v) = obj.get("tts") {
        parsed.tts = check_abs_path("tts", v, &mut problems);
    }
    if let Some(v) = obj.get("tts_args") {
        parsed.tts_args = check_args_array("tts_args", v, &mut problems);
    }

    if let Some(v) = obj.get("renderer_plugin") {
        if let Some(p) = check_abs_path("renderer_plugin", v, &mut problems) {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if ext != "js" && ext != "mjs" {
                problems.push(("renderer_plugin".into(), "must end with .js or .mjs".into()));
            } else {
                parsed.renderer_plugin = Some(p);
            }
        }
    }

    if let Some(v) = obj.get("compartments") {
        match v.as_object() {
            Some(map) => {
                if map.len() > 128 {
                    problems.push(("compartments".into(), "at most 128 compartment entries are allowed".into()));
                }
                for (comp, entry) in map {
                    if let Err(e) = cpt_client::name::check("compartment", comp) {
                        problems.push((format!("compartments.{comp}"), e));
                        continue;
                    }
                    let Some(entry_obj) = entry.as_object() else {
                        problems.push((format!("compartments.{comp}"), "expected a table".into()));
                        continue;
                    };
                    for ek in entry_obj.keys() {
                        if ek != "pack" {
                            problems.push((format!("compartments.{comp}.{ek}"), format!("unknown compartment setting {ek:?}")));
                        }
                    }
                    if let Some(p_val) = entry_obj.get("pack") {
                        match p_val.as_str() {
                            Some(pid) => match cpt_client::name::check("pack", pid) {
                                Ok(()) => {
                                    parsed.compartment_packs.insert(comp.clone(), pid.to_owned());
                                }
                                Err(e) => problems.push((format!("compartments.{comp}.pack"), e)),
                            },
                            None => problems.push((format!("compartments.{comp}.pack"), "expected a string pack id".into())),
                        }
                    }
                }
            }
            None => problems.push(("compartments".into(), "expected a table keyed by compartment name".into())),
        }
    }

    if problems.is_empty() {
        Ok(parsed)
    } else {
        Err(problems)
    }
}

/// Handle `cpt-companion check-settings` reading one `cpt.settings-check-request/1`
/// from `cpt-console` and returning `cpt.settings-check/1`.
pub fn handle_check_settings(req_raw: &str) -> Result<Value, String> {
    let req: Value = serde_json::from_str(req_raw).map_err(|e| format!("invalid settings check JSON: {e}"))?;
    if req["schema"].as_str() != Some(SETTINGS_CHECK_REQUEST_SCHEMA) {
        return Err(format!("expected {SETTINGS_CHECK_REQUEST_SCHEMA}"));
    }
    let file = req["file"].as_str().unwrap_or("");
    if file != SETTINGS_FILE {
        return Ok(json!({
            "schema": SETTINGS_CHECK_SCHEMA,
            "ok": false,
            "problems": [{ "key": "", "message": format!("expected file {SETTINGS_FILE:?}, got {file:?}") }]
        }));
    }
    match validate_and_parse(&req["settings"]) {
        Ok(_) => Ok(json!({
            "schema": SETTINGS_CHECK_SCHEMA,
            "ok": true,
            "problems": []
        })),
        Err(problems) => {
            let list: Vec<Value> = problems.into_iter().map(|(key, message)| json!({ "key": key, "message": message })).collect();
            Ok(json!({
                "schema": SETTINGS_CHECK_SCHEMA,
                "ok": false,
                "problems": list
            }))
        }
    }
}

/// Load and validate `ext/companion.toml` via `cpt_client::Cpt::extension_settings`.
/// Returns `CompanionSettings::default()` if the extension config does not exist yet.
pub fn load_governed_settings(cpt_exe: &Path, root: &Path) -> Result<CompanionSettings, String> {
    let client = cpt_client::Cpt::new(cpt_exe).in_dir(root);
    match client.extension("companion") {
        Ok(val) => {
            let mut parsed = validate_and_parse(&val["settings"]).map_err(|probs| {
                let msgs: Vec<String> = probs.into_iter().map(|(k, m)| if k.is_empty() { m } else { format!("{k}: {m}") }).collect();
                format!("ext/companion.toml: {}", msgs.join("; "))
            })?;
            parsed.dictate = cpt_client::uses::declared(&val, DICTATE.0);
            if parsed.dictate && (parsed.voice_stt.is_some() || !parsed.voice_stt_args.is_empty()) {
                return Err("ext/companion.toml has both voice_stt and [cpt.uses.dictate]: remove voice_stt and voice_stt_args".into());
            }
            Ok(parsed)
        }
        Err(err) if err.kind == "not_found" => Ok(CompanionSettings::default()),
        Err(err) => Err(format!("ext/companion.toml: {err}")),
    }
}
