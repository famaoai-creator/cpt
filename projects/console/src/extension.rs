//! Extension entry points of the console, declared in `<config>/ext/console.toml` — a file
//! of the operator's that cpt governs (`cpt ext status | accept`): nothing here runs until
//! the person accepted it, and every program and script is pinned by its SHA-256.
//!
//! ```toml
//! [[panel]]                     # a panel a program writes (cpt.panel/1): use = "ext:crm"
//! name = "crm"
//! title = "CRM"
//! command = ["/opt/crm/bin/crm-panel", "--json"]
//! sha256 = "…"                  # of the program (command[0])
//! timeout = 10                  # seconds
//!
//! [[panel]]                     # or a static panel file (it gets no request):
//! name = "project-documents"
//! file = "console/panels/documents.json"  # relative to ext/console.toml, or absolute
//! sha256 = "…"                            # of the panel file
//!
//! [[view]]                      # a view type the GUI draws with a script: view.type = "gantt"
//! name = "gantt"
//! script = "/opt/crm/gantt.js"
//! sha256 = "…"
//!
//! [[form]]                      # a project's form for its own settings (project-panel install)
//! name = "project-voice"
//! file = "console/forms/voice.json"       # relative to ext/console.toml, or absolute
//! sha256 = "…"
//! check = ["/opt/cpt/cpt-voice", "check-settings"]   # optional: the project says if a value holds
//! check_sha256 = "…"            # of check[0]; it answers cpt.settings-check/1
//!
//! [voice]                       # push-to-talk: the program that turns a spoken WAV into text
//! command = ["/opt/cpt/cpt-voice", "--settings", "/opt/cpt/cpt", "transcribe-utterance", "local"]
//! sha256 = "…"                  # of command[0]; it answers cpt.voice-utterance/1
//! timeout = 60
//!                               # or, in place of [voice], whoever provides it:
//! [cpt.uses.dictate]
//! contract = "cpt.voice-dictate/1"
//! need = "optional"
//!
//! [terminal]                    # how a terminal is opened (else the OS's own)
//! command = ["/usr/bin/open", "-a", "iTerm", "{script}"]
//!
//! [cpt]
//! surface = true                # answer extensions' questions (cpt dialog) of these scopes
//! scopes = ["*"]
//! ```
//!
//! A panel program gets one JSON request on its standard input
//! (`{"schema":"cpt.panel-request/1","panel":"crm","filter":{...},"options":{...},"locale":"ja"}`),
//! runs in the tree's folder with a cleared environment, and writes one `cpt.panel/1`.

use crate::model::{Action, Panel, View};
use crate::source::Source;
use base64::Engine;
use cpt_client::uses::{Bounds, Called};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelExt {
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub file: Option<PathBuf>,
    pub sha256: String,
    #[serde(default = "timeout_default")]
    pub timeout: u64,
}
fn timeout_default() -> u64 {
    10
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewExt {
    pub name: String,
    pub script: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormExt {
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    pub file: PathBuf,
    pub sha256: String,
    /// The project's own check of a value before it is saved: a pinned program that reads
    /// `cpt.settings-check-request/1` and answers `cpt.settings-check/1`.
    #[serde(default)]
    pub check: Option<Vec<String>>,
    #[serde(default)]
    pub check_sha256: Option<String>,
}

/// The program push-to-talk hands a spoken WAV to (standard input), answering
/// `cpt.voice-utterance/1`: cpt-voice's `transcribe-utterance <provider>`, whose provider is
/// voice.toml's, so the console has no transcription settings of its own.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceExt {
    pub command: Vec<String>,
    pub sha256: String,
    #[serde(default = "voice_timeout_default")]
    pub timeout: u64,
}
/// The use the person declares for push-to-talk (`[cpt.uses.dictate]`), and its contract.
pub const DICTATE: (&str, &str) = ("dictate", "cpt.voice-dictate/1");
fn voice_timeout_default() -> u64 {
    60
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalExt {
    pub command: Vec<String>,
}

/// What ext/console.toml declares, as cpt gave it.
#[derive(Debug, Clone, Default)]
pub struct Extensions {
    pub registered: bool,
    pub surface: bool,
    pub panels: Vec<PanelExt>,
    pub views: Vec<ViewExt>,
    pub forms: Vec<FormExt>,
    pub voice: Option<VoiceExt>,
    /// Push-to-talk by whoever the person lets ([`DICTATE`]), in place of `voice`.
    pub dictate: bool,
    pub terminal: Option<TerminalExt>,
    /// Why some of it is not used.
    pub problems: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default)]
    panel: Vec<PanelExt>,
    #[serde(default)]
    view: Vec<ViewExt>,
    #[serde(default)]
    form: Vec<FormExt>,
    #[serde(default)]
    voice: Option<VoiceExt>,
    #[serde(default)]
    terminal: Option<TerminalExt>,
}

/// Resolve a static panel's file. An absolute path is used as it is; a relative one is
/// beside `<config>/ext/console.toml` and may not contain `.`/`..` or a root/prefix.
fn resolve_panel_file(file: &Path, base: Option<&Path>) -> Result<PathBuf, String> {
    if file.is_absolute() {
        return Ok(file.to_path_buf());
    }
    if !file.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("panel file {}: a relative path inside the extension's folder", file.display()));
    }
    let base = base.ok_or_else(|| format!("panel file {}: relative paths need the registration file's location", file.display()))?;
    Ok(base.join(file))
}

fn settings_file_base(v: &Value) -> Option<PathBuf> {
    v["file"].as_str().and_then(|file| Path::new(file).parent()).map(Path::to_path_buf)
}

pub use cpt_client::sha256_file;

/// Read a static panel once, hashing exactly the bytes that will be parsed. Reading and
/// hashing separately would let a changed file pass the pin but supply different bytes.
fn read_static_panel(p: &Path) -> Result<(Vec<u8>, String), String> {
    const MAX: u64 = 1 << 20;
    let bytes = cpt_client::files::read_file_at_most(p, MAX).map_err(|e| {
        if cpt_client::files::too_large(&e).is_some() {
            format!("{} exceeds 1 MiB", p.display())
        } else {
            e.to_string()
        }
    })?;
    let digest = cpt_client::sha256_hex(&bytes);
    Ok((bytes, digest))
}

/// Whether a settings-load problem is only cpt's expected stop before `cpt ext accept`.
/// That stop is already said in the guidance; repeating cpt's long refusal there makes the
/// first setup look like a failure.
pub(crate) fn pending_accept_problem(problem: &str) -> bool {
    problem.contains("operator's files changed since the person accepted them") && problem.contains("cpt ext accept")
}

pub enum FormState {
    Unavailable,
    Installable,
    Installed,
}

/// An extension panel that could not be built, as a short headline plus what to do next.
/// The detailed error (including the program's own diagnostics) stays under the guidance:
/// a long one-line error as the title makes the panel itself hard to read.
pub fn failure_panel(title: &str, name: &str, error: &str, locale: &str, ext_problems: &[String], missing: bool, form: FormState) -> Panel {
    let has_form = matches!(form, FormState::Installed);
    let installable_form = matches!(form, FormState::Installable);
    let ja = locale != "en";
    let missing_settings = !missing && extension_settings_file(error).is_some() && error.contains(" is not registered: the person writes ");
    let pin_changed = !missing && (error.contains("changed since it was pinned") || error.contains("is not the program that was pinned"));
    let message = if pin_changed {
        if ja {
            format!("{name} のプログラムが登録時から変わっています")
        } else {
            format!("{name}'s program changed since registration")
        }
    } else {
        match (ja, missing, missing_settings) {
            (true, true, _) => format!("{name} はまだ登録されていません"),
            (true, false, true) => format!("{name} の設定がまだありません"),
            (true, false, false) => format!("{name} が答えませんでした"),
            (false, true, _) => format!("{name} is not registered yet"),
            (false, false, true) => format!("{name} is not set up yet"),
            (false, false, false) => format!("{name} did not answer"),
        }
    };
    let template = format!(
        "[[panel]]\nname = \"{name}\"\ncommand = [\"/absolute/path/to/panel-program\", \"...\"]\nsha256 = \"<64 hex digits of the program>\"\ntimeout = 120"
    );
    let lead = if pin_changed {
        if ja {
            "プログラムは sha256 で固定されているため、変わったものは実行していません。アップデートしたものなら、設定 › 拡張で登録を書き直してピン留めを更新してください。保存と同時に有効になります。アップデートの覚えがなければ、登録を更新する前にプログラムの変更元を確かめてください。"
        } else {
            "The program is pinned by sha256, so the changed program did not run. If this was your update, write the registration again in Settings › Extensions to update the pin, which puts it in effect. If you did not update it, find out why the program changed before re-registering it."
        }
        .to_owned()
    } else {
        match (ja, missing) {
        (true, true) => format!(
            "右上の「登録する」を押すと、設定 › 拡張で登録できます。sha256 を計算して固定し、この時点ではプログラムを実行しません。書くと同時に有効になります。設定の上に承認待ちが出たときだけ「承認する」を押してください（端末では cpt ext accept）。\n\n手で書く場合は <config>/ext/console.toml に次の形です。コマンドの実際の引数は、その拡張の README と console.toml の use = \"ext:{name}\" のそばのコメントにあります。\n{template}"
        ),
        (true, false) if missing_settings && has_form => "「フォームで設定する」を開き、コンパートメントの項目を足して「保存して有効にする」を押してください。フォームには選べるコンパートメント・フォルダー・役割が出ます。".to_owned(),
        (true, false) if missing_settings && installable_form => "この拡張には設定フォームがあります。「フォームを見る」で音声・機器を開き、フォームを入れてからコンパートメントの項目を足して「保存して有効にする」を押してください。".to_owned(),
        (true, false) if has_form => "プログラムの診断を下に示します。設定 › 音声・機器のフォームで拡張自身の設定を確かめてください。raw の TOML も開けます。".to_owned(),
        (true, false) => "プログラムの診断を下に示します。まず診断が示す拡張自身の設定ファイルと、ext/console.toml の登録を確かめてください。".to_owned(),
        (false, true) => format!(
            "Use Register at the top right to register it in Settings › Extensions. It computes and pins the sha256 and does not execute the program yet. Writing it puts it in effect; press Accept only if Settings says something waits (at a terminal: cpt ext accept).\n\nTo write it by hand, use this shape in <config>/ext/console.toml. The command's real arguments are in the extension's README and in the comment beside use = \"ext:{name}\" in console.toml.\n{template}"
        ),
        (false, false) if missing_settings && has_form => "Open Set it in the form, add the compartment's entry, then Save and apply. The form offers the compartments, folders and roles it can choose.".to_owned(),
        (false, false) if missing_settings && installable_form => "This extension has a settings form. Open Find the form, install it in Voice & devices, then add the compartment's entry and Save and apply.".to_owned(),
        (false, false) if has_form => "The program's diagnostics are below. Check the extension's own settings in the form in Settings › Voice & devices; the raw TOML can be opened too.".to_owned(),
        (false, false) => "The program's diagnostics are below. Check the extension settings file they name, and its registration in ext/console.toml, first.".to_owned(),
        }
    };
    // Not registered is a setup state, not a failure of what is running: show it as the
    // panel's guidance. A program that was registered and failed stays an error.
    if missing {
        let mut file_filter = serde_json::Map::new();
        file_filter.insert("file".into(), json!("ext/console.toml"));
        let mut register_filter = serde_json::Map::new();
        register_filter.insert("panel".into(), json!(name));
        let open = Action::Go {
            label: if ja { "登録ファイルを開く".into() } else { "Open the registration file".into() },
            layout: "settings:operator".into(),
            filter: file_filter,
        };
        let register =
            Action::Go { label: if ja { "登録する".into() } else { "Register it".into() }, layout: "settings:ext".into(), filter: register_filter };
        if !ext_problems.is_empty() {
            // When cpt cannot read the extension settings (often because they wait for
            // accept), absence from the loaded list does not mean the panel is unregistered.
            let shown: Vec<&str> = ext_problems.iter().map(String::as_str).filter(|p| !pending_accept_problem(p)).collect();
            let guidance = if ja {
                "拡張の設定をいまは読めません\n\nまず ext/console.toml と承認待ちの変更を確かめてください。登録を書いたばかりなら、設定の承認待ちから承認するか、端末で cpt ext accept を実行します。"
            } else {
                "The extension settings cannot be read now\n\nCheck ext/console.toml and the changes waiting for accept. If you have just registered it, accept them in Settings or run cpt ext accept at a terminal."
            };
            let text = if shown.is_empty() { guidance.to_owned() } else { format!("{guidance}\n\n---\n{}", shown.join("\n")) };
            return Panel { schema: crate::model::SCHEMA.into(), title: title.into(), badge: None, hint: None, view: View::Text { text }, actions: vec![open] };
        }
        Panel {
            schema: crate::model::SCHEMA.into(),
            title: title.into(),
            badge: None,
            hint: None,
            view: View::Text { text: format!("{message}\n\n{lead}") },
            actions: vec![register],
        }
    } else {
        let mut actions = Vec::new();
        if pin_changed {
            let mut filter = serde_json::Map::new();
            filter.insert("panel".into(), json!(name));
            actions.push(Action::Go {
                label: if ja { "登録を更新する".into() } else { "Update the registration".into() },
                layout: "settings:ext".into(),
                filter,
            });
        }
        if let Some(file) = extension_settings_file(error) {
            if has_form {
                let mut form_filter = serde_json::Map::new();
                form_filter.insert("file".into(), json!(file.clone()));
                actions.push(Action::Go {
                    label: if ja { "フォームで設定する".into() } else { "Set it in the form".into() },
                    layout: "settings:devices".into(),
                    filter: form_filter,
                });
            } else if installable_form {
                let mut form_filter = serde_json::Map::new();
                form_filter.insert("file".into(), json!(file.clone()));
                actions.push(Action::Go {
                    label: if ja { "フォームを見る".into() } else { "Find the form".into() },
                    layout: "settings:devices".into(),
                    filter: form_filter,
                });
            }
            let mut filter = serde_json::Map::new();
            filter.insert("file".into(), json!(file));
            actions.push(Action::Go {
                label: if ja { "診断の設定ファイルを開く".into() } else { "Open the settings file from the diagnostic".into() },
                layout: "settings:operator".into(),
                filter,
            });
        }
        if missing_settings {
            // A settings file that is not there yet is the next setup step, not a broken
            // program. Keep cpt's exact reason under the guidance.
            return Panel {
                schema: crate::model::SCHEMA.into(),
                title: title.into(),
                badge: None,
                hint: None,
                view: View::Text { text: format!("{message}\n\n{lead}\n\n---\n{error}") },
                actions,
            };
        }
        let mut p = Panel::error(title, message, Some(format!("{lead}\n\n---\n{error}")));
        p.actions = actions;
        p
    }
}

/// The extension settings file a program's diagnostic names, if it names one exactly. A
/// panel's own name is not enough (`desk-chat` is served by the `desk` extension, for
/// instance); the diagnostic is the extension's own words.
pub(crate) fn extension_settings_file(error: &str) -> Option<String> {
    for (i, _) in error.match_indices("ext/") {
        let rest = &error[i + 4..];
        let end = rest.find(".toml").map(|e| e + 5)?;
        let name = &rest[..end - 5];
        if name != "console" && cpt_client::name::ok(name) {
            return Some(format!("ext/{name}.toml"));
        }
    }
    None
}

impl Extensions {
    /// Read the registration through cpt (`cpt settings console`); none is no extensions.
    pub fn load(src: &Source, name: &str) -> Extensions {
        let v = match src.json(None, &["settings", name], "cpt.settings/1") {
            Ok(v) => v,
            Err(e) if e.contains("not registered") => return Extensions::default(),
            Err(e) => return Extensions { problems: vec![format!("ext/{name}.toml: {e}")], ..Extensions::default() },
        };
        let base = settings_file_base(&v);
        Extensions::from_settings_at(&v, base.as_deref())
    }

    pub fn from_settings(v: &Value) -> Extensions {
        Self::from_settings_at(v, None)
    }

    /// Parse the operator file's text through the same checks as the settings cpt gives.
    /// This is for showing a registration that still waits for the person's accept; it
    /// runs nothing. `[cpt]` is cpt's part of the file, not one of the extension entries.
    pub fn from_operator_text(text: &str, file: &Path) -> Result<Extensions, String> {
        let mut table: toml::Table = toml::from_str(text).map_err(|e| format!("{}: {e}", file.display()))?;
        let cpt = table.remove("cpt");
        let surface = cpt.as_ref().and_then(|c| c.get("surface")).and_then(|v| v.as_bool()).unwrap_or(false);
        let settings = serde_json::to_value(table).map_err(|e| format!("{}: {e}", file.display()))?;
        let uses: Vec<&String> = cpt.as_ref().and_then(|c| c.get("uses")?.as_table()).into_iter().flat_map(|t| t.keys()).collect();
        let v = json!({ "settings": settings, "surface": surface, "uses": uses });
        Ok(Self::from_settings_at(&v, file.parent()))
    }

    /// Read the settings cpt gave, resolving a static panel's relative `file` beside the
    /// registration file (`<config>/ext`). Relative paths may not climb out of it.
    pub fn from_settings_at(v: &Value, base: Option<&Path>) -> Extensions {
        let mut x = Extensions { registered: true, surface: v["surface"] == true, ..Extensions::default() };
        let s: Settings = match serde_json::from_value(v["settings"].clone()) {
            Ok(s) => s,
            Err(e) => {
                x.problems.push(format!("ext/console.toml: {e}"));
                return x;
            }
        };
        for mut p in s.panel {
            let source: Result<Option<PathBuf>, String> = match (&p.file, p.command.first()) {
                (Some(file), None) => resolve_panel_file(file, base).map(Some),
                (None, Some(command)) if Path::new(command).is_absolute() => Ok(None),
                (None, Some(_)) => Err(format!("panel {}: command[0] is an absolute path", p.name)),
                (None, None) => Err(format!("panel {}: file or command is needed", p.name)),
                (Some(_), Some(_)) => Err(format!("panel {}: file and command are alternatives, not both", p.name)),
            };
            if !cpt_client::name::ok(&p.name) {
                x.problems.push(format!("panel {:?}: a name of a-z, 0-9, -", p.name));
                continue;
            }
            match cpt_client::sha256_pin(&p.sha256) {
                Some(pin) => p.sha256 = pin,
                None => {
                    x.problems.push(format!("panel {}: sha256 is 64 hexadecimal digits", p.name));
                    continue;
                }
            }
            match source {
                Ok(file) => {
                    if let Some(file) = file {
                        p.file = Some(file);
                    }
                    x.panels.push(p);
                }
                Err(e) => x.problems.push(e),
            }
        }
        for mut w in s.view {
            match cpt_client::sha256_pin(&w.sha256) {
                None => x.problems.push(format!("view {}: sha256 is 64 hexadecimal digits", w.name)),
                Some(_) if !cpt_client::name::ok(&w.name) || crate::model::VIEWS.contains(&w.name.as_str()) => {
                    x.problems.push(format!("view {:?}: a new type's name (a-z, 0-9, -), not one the console draws", w.name))
                }
                Some(_) if !w.script.is_absolute() => x.problems.push(format!("view {}: script is an absolute path", w.name)),
                Some(pin) => {
                    w.sha256 = pin;
                    x.views.push(w);
                }
            }
        }
        for mut f in s.form {
            let Some(pin) = cpt_client::sha256_pin(&f.sha256).filter(|_| cpt_client::name::ok(&f.name)) else {
                x.problems.push(format!("form {:?}: a name of a-z, 0-9, - and a sha256 of 64 hexadecimal digits", f.name));
                continue;
            };
            f.sha256 = pin;
            let check_ok = match (&f.check, f.check_sha256.as_deref().map(cpt_client::sha256_pin)) {
                (None, None) => true,
                (Some(c), Some(Some(pin))) if c.first().is_some_and(|c| Path::new(c).is_absolute()) => {
                    f.check_sha256 = Some(pin);
                    true
                }
                _ => false,
            };
            if !check_ok {
                x.problems.push(format!("form {}: check[0] is an absolute path and check_sha256 its 64 hexadecimal digits (both, or neither)", f.name));
                continue;
            }
            match resolve_panel_file(&f.file, base) {
                Ok(p) => {
                    f.file = p;
                    x.forms.push(f);
                }
                Err(e) => x.problems.push(format!("form {}: {e}", f.name)),
            }
        }
        x.voice = match s.voice {
            Some(mut v) => match cpt_client::sha256_pin(&v.sha256).filter(|_| v.command.first().is_some_and(|c| Path::new(c).is_absolute())) {
                Some(pin) => {
                    v.sha256 = pin;
                    Some(v)
                }
                None => {
                    x.problems.push("voice: command[0] is an absolute path and sha256 its 64 hexadecimal digits".into());
                    None
                }
            },
            None => None,
        };
        x.dictate = cpt_client::uses::declared(v, DICTATE.0);
        if x.dictate && x.voice.take().is_some() {
            x.dictate = false;
            x.problems.push("ext/console.toml has both [voice] and [cpt.uses.dictate]: remove [voice]".into());
        }
        x.terminal = s.terminal.filter(|t| t.command.first().is_some_and(|c| Path::new(c).is_absolute()));
        x
    }

    /// Whether a form is registered under this name, readable or not.
    pub fn has_form(&self, name: &str) -> bool {
        self.forms.iter().any(|f| f.name == name)
    }

    /// Whether one of the registered forms sets this extension file.
    pub fn has_form_for(&self, file: &str) -> bool {
        self.forms().into_iter().flatten().any(|(_, f)| f.file == file)
    }

    /// The forms, each as pinned: `(name, form)`, or why one is not used.
    pub fn forms(&self) -> Vec<Result<(String, crate::form::Form), String>> {
        self.forms
            .iter()
            .map(|f| {
                let (bytes, digest) = read_static_panel(&f.file)?;
                if !digest.eq_ignore_ascii_case(&f.sha256) {
                    return Err(format!("form {}: {} changed since it was pinned (sha256 {digest})", f.name, f.file.display()));
                }
                let form: crate::form::Form = serde_json::from_slice(&bytes).map_err(|e| format!("form {}: {e}", f.name))?;
                form.check().map_err(|e| format!("form {}: {e}", f.name))?;
                Ok((f.name.clone(), form))
            })
            .collect()
    }

    /// What the project says of a form's new values (its `check`, when registered): the
    /// problems, none when it holds. A check that does not answer is an error: nothing is saved.
    pub fn check_form(&self, src: &Source, name: &str, file: &str, settings: &Value, text: &str) -> Result<Vec<String>, String> {
        let Some(f) = self.forms.iter().find(|f| f.name == name) else { return Err(format!("no form {name}")) };
        let (Some(command), Some(pin)) = (&f.check, &f.check_sha256) else { return Ok(vec![]) };
        let request = json!({ "schema": "cpt.settings-check-request/1", "file": file, "settings": settings, "text": text });
        let out = run_pinned(src, &format!("form {name}: check"), command, pin, 30, request.to_string().as_bytes(), 64 << 10)?;
        let answer: Value = serde_json::from_slice(&out).map_err(|e| format!("form {name}: its check did not answer JSON: {e}"))?;
        if answer["schema"] != "cpt.settings-check/1" || !answer["ok"].is_boolean() {
            return Err(format!("form {name}: its check did not answer cpt.settings-check/1"));
        }
        let problems: Vec<String> = answer["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .take(50)
            .map(|p| match p["key"].as_str() {
                Some(k) if !k.is_empty() => format!("{k}: {}", p["message"].as_str().unwrap_or_default()),
                _ => p["message"].as_str().unwrap_or_default().to_owned(),
            })
            .collect();
        if answer["ok"] == false && problems.is_empty() {
            return Ok(vec![format!("{name}: its check refused it")]);
        }
        Ok(if answer["ok"] == true { vec![] } else { problems })
    }

    /// Push-to-talk: the text of a spoken WAV, by the registered program (`[voice]`), or by
    /// whoever the person lets hear what is said for `compartment` (`[cpt.uses.dictate]`).
    pub fn transcribe(&self, src: &Source, wav: &[u8], compartment: Option<&str>) -> Result<Value, String> {
        if self.dictate {
            let c = compartment.ok_or("choose a compartment first: who may hear it is decided for each")?;
            if !src.compartments.iter().any(|(name, _)| name == c) {
                return Err(format!("no compartment {c}"));
            }
            let request = json!({ "wav_base64": base64::engine::general_purpose::STANDARD.encode(wav) });
            let bounds = Bounds { within: Duration::from_secs(voice_timeout_default()), answer: 64 << 10 };
            return match src.client(None).uses(crate::config::EXT_NAME, DICTATE.0, c).call(DICTATE.1, &request, &bounds) {
                Ok(Called::Answer(answer)) if answer["text"].is_string() => Ok(answer),
                Ok(Called::Answer(_)) => Err(format!("voice: the answer has no text ({})", DICTATE.1)),
                Ok(Called::Without(why)) => Err(why.to_string()),
                Err(e) => Err(e.to_string()),
            };
        }
        let v = self.voice.as_ref().ok_or(
            "no voice program: in <config>/ext/console.toml, let the console use one ([cpt.uses.dictate], contract cpt.voice-dictate/1) or register it ([voice] command = [\"/abs/cpt-voice\", \"--settings\", \"/abs/cpt\", \"transcribe-utterance\", \"<provider>\"], sha256 of cpt-voice), then cpt ext accept",
        )?;
        let out = run_pinned(src, "voice", &v.command, &v.sha256, v.timeout.clamp(5, 180), wav, 64 << 10)?;
        let answer: Value = serde_json::from_slice(&out).map_err(|e| format!("voice: not JSON: {e}"))?;
        if answer["schema"] != "cpt.voice-utterance/1" || !answer["text"].is_string() {
            return Err("voice: the program did not answer cpt.voice-utterance/1".into());
        }
        Ok(answer)
    }

    pub fn view_names(&self) -> Vec<String> {
        self.views.iter().map(|v| v.name.clone()).collect()
    }

    /// A view script's bytes, if it still is what was pinned.
    pub fn view_script(&self, name: &str) -> Result<Vec<u8>, String> {
        let v = self.views.iter().find(|v| v.name == name).ok_or(format!("no view {name}"))?;
        let bytes = std::fs::read(&v.script).map_err(|e| format!("{}: {e}", v.script.display()))?;
        let h = cpt_client::sha256_hex(&bytes);
        if !h.eq_ignore_ascii_case(&v.sha256) {
            return Err(format!("view {name}: {} changed since it was pinned (sha256 {h})", v.script.display()));
        }
        Ok(bytes)
    }

    /// Whether a panel of this name is registered in the settings cpt read.
    pub fn has_panel(&self, name: &str) -> bool {
        self.panels.iter().any(|p| p.name == name)
    }

    /// Run panel `name`'s program for this request.
    pub fn run_panel(&self, src: &Source, name: &str, request: &Value) -> Result<Panel, String> {
        let p = self.panels.iter().find(|p| p.name == name).ok_or(format!("no extension panel {name}"))?;
        let bytes = match &p.file {
            Some(path) => {
                let (bytes, digest) = read_static_panel(path)?;
                if !digest.eq_ignore_ascii_case(&p.sha256) {
                    return Err(format!("panel {name}: {} changed since it was pinned (sha256 {digest})", path.display()));
                }
                bytes
            }
            None => Self::run_program(src, p, request)?,
        };
        if bytes.len() > 1 << 20 {
            return Err(format!("panel {name} exceeds 1 MiB"));
        }
        let mut panel: Panel = serde_json::from_slice(&bytes).map_err(|e| format!("panel {name}: not cpt.panel/1: {e}"))?;
        panel.check(&self.view_names()).map_err(|e| format!("panel {name}: {e}"))?;
        if panel.title.trim().is_empty() {
            panel.title = p.title.clone().unwrap_or_else(|| name.to_owned());
        }
        Ok(panel)
    }

    fn run_program(src: &Source, p: &PanelExt, request: &Value) -> Result<Vec<u8>, String> {
        let mut req = request.clone();
        req["schema"] = json!("cpt.panel-request/1");
        req["panel"] = json!(p.name);
        run_pinned(src, &format!("panel {}", p.name), &p.command, &p.sha256, p.timeout.clamp(1, 120), req.to_string().as_bytes(), 1 << 20)
    }
}

/// Run a pinned program (`command[0]` must still hash to `sha256`) in the tree's folder with a
/// cleared environment, `input` on its standard input: what it wrote (at most `max` bytes),
/// within `timeout` seconds.
fn run_pinned(src: &Source, what: &str, command: &[String], sha256: &str, timeout: u64, input: &[u8], max: u64) -> Result<Vec<u8>, String> {
    let exe = Path::new(&command[0]);
    // The panel that runs is the copy the pin was checked on: replacing its program
    // after the check, or while it is being read, changes nothing.
    let (mut cmd, _pinned) = cpt_client::pinned::pinned_command(&command[0], sha256).map_err(|e| format!("{}: it does not run", e))?;
    cmd.args(&command[1..]).current_dir(&src.root).env_clear();
    // What a program for cpt keeps (so it may call cpt in the same configuration).
    cmd.envs(cpt_client::kept_env());
    let limits = cpt_client::Limits { within: Some(Duration::from_secs(timeout)), stdout: max, stderr: 8 * 1024, own_group: false };
    let ran = cpt_client::run_bounded(&mut cmd, Some(input.to_vec()), &limits).map_err(|e| match e {
        cpt_client::Stopped::Spawn(e) => format!("{}: {e}", exe.display()),
        cpt_client::Stopped::TimedOut(_) => format!("{what} took longer than {timeout} s"),
        cpt_client::Stopped::TooLarge(_) => {
            let size = if max >= 1 << 20 { format!("{} MiB", max >> 20) } else { format!("{} KiB", max >> 10) };
            format!("{what} exceeds {size}")
        }
        cpt_client::Stopped::Io(e) => format!("{what}: {e}"),
    })?;
    if !ran.status.success() {
        let detail = String::from_utf8_lossy(&ran.stderr);
        let detail = detail.trim();
        let mut msg = format!("{what} exited {}", ran.status);
        if !detail.is_empty() {
            msg.push_str(": ");
            msg.push_str(&cpt_client::clip(detail, 2_000));
            if ran.stderr_cut {
                msg.push('…');
            }
        }
        return Err(msg);
    }
    Ok(ran.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_panel_file_is_based_on_the_registration_files_folder() {
        assert_eq!(settings_file_base(&json!({ "file": "/config/ext/console.toml" })), Some(PathBuf::from("/config/ext")));
        assert_eq!(settings_file_base(&json!({})), None);
    }

    #[test]
    fn an_unregistered_panel_is_guidance_with_the_registration_steps() {
        let detail = "no extension panel desk-chat";
        let p = failure_panel("窓口との会話", "desk-chat", detail, "ja", &[], true, FormState::Unavailable);
        let crate::model::View::Text { text } = p.view else { panic!("guidance is not an error") };
        assert!(text.starts_with("desk-chat はまだ登録されていません"), "{text}");
        assert!(text.contains("<config>/ext/console.toml"), "{text}");
        assert!(text.contains("cpt ext accept"), "{text}");
        assert!(!text.contains(detail), "the setup guidance is not followed by a redundant raw error");
        assert_eq!(p.actions.len(), 1, "one clear next action, with the advanced file left to Settings: {:?}", p.actions);
        assert!(
            matches!(&p.actions[0], Action::Go { layout, filter, .. } if layout == "settings:ext" && filter["panel"] == "desk-chat"),
            "registration is one open away: {:?}",
            p.actions
        );
    }

    #[test]
    fn unreadable_extension_settings_are_not_called_unregistered() {
        let p = failure_panel(
            "窓口との会話",
            "desk-chat",
            "no extension panel desk-chat",
            "ja",
            &["ext/console.toml: waiting for accept".into()],
            true,
            FormState::Unavailable,
        );
        let crate::model::View::Text { text } = p.view else { panic!("guidance is not an error") };
        assert!(text.starts_with("拡張の設定をいまは読めません"), "{text}");
        assert!(!text.contains("まだ登録されていません"), "{text}");
        assert!(text.contains("waiting for accept"), "{text}");
        assert_eq!(p.actions.len(), 1, "only the file opens while the registration cannot be read");
    }

    #[test]
    fn the_expected_wait_for_accept_is_not_repeated_as_a_raw_error() {
        let problem = "ext/console.toml: the operator's files changed since the person accepted them (ext/console.toml (new)): nothing runs on its own until the person looks and runs cpt ext accept (refused)";
        assert!(pending_accept_problem(problem));
        let p = failure_panel("窓口との会話", "desk-chat", "no extension panel desk-chat", "ja", &[problem.into()], true, FormState::Unavailable);
        let crate::model::View::Text { text } = p.view else { panic!("guidance is not an error") };
        assert!(text.contains("承認待ち"), "{text}");
        assert!(!text.contains("operator's files changed"), "{text}");
        let with_real_problem = failure_panel(
            "窓口との会話",
            "desk-chat",
            "no extension panel desk-chat",
            "ja",
            &[problem.into(), "ext/console.toml: malformed panel".into()],
            true,
            FormState::Unavailable,
        );
        let crate::model::View::Text { text } = with_real_problem.view else { panic!("guidance is not an error") };
        assert!(text.contains("malformed panel"), "{text}");
        assert!(!text.contains("operator's files changed"), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_panel_programs_diagnostics_are_in_the_error() {
        let dir = tempfile::tempdir().unwrap();
        let prog = dir.path().join("panel.sh");
        std::fs::write(&prog, "#!/bin/sh\ncat >/dev/null\necho 'extension desk is not registered' >&2\nexit 7\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        let pin = cpt_client::sha256_hex(std::fs::read(&prog).unwrap());
        let src = Source {
            exe: PathBuf::from("/nonexistent/cpt"),
            root: dir.path().to_path_buf(),
            compartments: vec![],
            person: None,
            person_until: None,
            refresh: None,
        };
        let command = vec![prog.to_string_lossy().into_owned()];
        let e = run_pinned(&src, "panel desk-chat", &command, &pin, 5, b"{}", 1024).unwrap_err();
        assert!(e.contains("exited"), "{e}");
        assert!(e.contains("extension desk is not registered"), "{e}");
    }

    #[test]
    fn a_failed_panels_diagnostic_opens_the_settings_file_it_names() {
        let error = "panel desk-chat exited exit status: 1: extension 'desk' is not registered: the person writes /private/tmp/config/ext/desk.toml";
        let p = failure_panel("窓口との会話", "desk-chat", error, "ja", &[], false, FormState::Unavailable);
        assert!(
            matches!(&p.actions.first(), Some(Action::Go { layout, filter, .. }) if layout == "settings:operator" && filter["file"] == "ext/desk.toml"),
            "the file the diagnostic names is one open away: {:?}",
            p.actions
        );
        assert_eq!(extension_settings_file("ext/console.toml"), None);
        assert_eq!(extension_settings_file("write /x/ext/desk.toml now"), Some("ext/desk.toml".to_owned()));
        let with_form = failure_panel("窓口との会話", "desk-chat", error, "ja", &[], false, FormState::Installed);
        assert!(
            matches!(&with_form.actions.first(), Some(Action::Go { layout, .. }) if layout == "settings:devices"),
            "a form is the first way to fix it: {:?}",
            with_form.actions
        );
    }

    #[test]
    fn a_changed_pinned_program_is_explained_as_a_registration_update() {
        let error = "panel desk: /opt/cpt/cpt-desk is not the program that was pinned (sha256 abc, pinned def): not run";
        let p = failure_panel("窓口", "desk", error, "ja", &[], false, FormState::Unavailable);
        let crate::model::View::Error { message, hint } = p.view else { panic!("a pin mismatch is shown as the protected failure") };
        assert!(message.contains("登録時から変わっています"), "{message}");
        let detail = hint.unwrap_or_default();
        assert!(detail.contains("ピン留めを更新"), "{detail}");
        assert!(detail.contains("変更元を確かめ"), "{detail}");
        assert!(
            matches!(&p.actions.first(), Some(Action::Go { layout, filter, .. }) if layout == "settings:ext" && filter["panel"] == "desk"),
            "updating the registration is one open away: {:?}",
            p.actions
        );
    }

    #[test]
    fn a_missing_extension_settings_file_is_setup_guidance() {
        let error = "Error: extension 'desk' is not registered: the person writes /cfg/ext/desk.toml";
        let p = failure_panel("窓口との会話", "desk", error, "ja", &[], false, FormState::Installed);
        let crate::model::View::Text { text } = p.view else { panic!("a missing settings file is setup guidance, not a red failure") };
        assert!(text.contains("desk の設定がまだありません"), "{text}");
        assert!(text.contains("フォームで設定する"), "{text}");
        assert!(text.contains(error), "cpt's exact reason stays below: {text}");
        assert!(p.actions.iter().any(|a| matches!(a, Action::Go { layout, .. } if layout == "settings:devices")));
    }
}
