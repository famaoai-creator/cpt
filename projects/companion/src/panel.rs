//! `cpt-companion panel`: `cpt.panel/1` program panel adapter for `cpt-console`.

use crate::pack::{resolve_compartment_pack, CharacterSummary};
use crate::settings::load_governed_settings;
use crate::source::{fetch_compartment_snapshot, find_cpt, find_root};
use crate::state::{CompanionState, Expression, Locale, Phase};
use serde_json::{json, Value};
use std::path::Path;

pub const PANEL_SCHEMA: &str = "cpt.panel/1";
pub const PANEL_REQUEST_SCHEMA: &str = "cpt.panel-request/1";
pub const MAX_PANEL_REQUEST_BYTES: u64 = 256 * 1024;

fn avatar_state_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Idle | Phase::NeedsPerson | Phase::Ended => "idle",
        Phase::Listening | Phase::Interrupted => "listening",
        Phase::Thinking | Phase::Responding | Phase::Checking => "thinking",
        Phase::Speaking => "speaking",
        Phase::Held => "muted",
        Phase::Alert => "error",
    }
}

fn avatar_expression_name(expr: Expression) -> &'static str {
    match expr {
        Expression::Neutral => "neutral",
        Expression::Joy => "joy",
        Expression::Thinking => "thinking",
        Expression::Listening => "listening",
        Expression::Alert => "neutral",
    }
}

fn status_tone(phase: Phase) -> &'static str {
    match phase {
        Phase::Held | Phase::Alert => "danger",
        Phase::NeedsPerson => "warning",
        Phase::Speaking | Phase::Thinking | Phase::Responding => "info",
        _ => "neutral",
    }
}

/// Build a `cpt.panel/1` JSON response from a `cpt.panel-request/1` and optional state.
pub fn build_panel(req: &Value, state: Option<&CompanionState>, err_msg: Option<&str>, pack: &CharacterSummary) -> Result<Value, String> {
    if req["schema"].as_str() != Some(PANEL_REQUEST_SCHEMA) {
        return Err(format!("expected {PANEL_REQUEST_SCHEMA} request"));
    }
    let en = req["locale"].as_str() == Some("en");
    let title = if en { "Companion" } else { "コンパニオン" };

    if let Some(msg) = err_msg {
        return Ok(json!({
            "schema": PANEL_SCHEMA,
            "title": title,
            "hint": if en { "Select a compartment to show its companion." } else { "コンパートメントを選ぶとコンパニオンを表示します。" },
            "view": {
                "type": "a2ui",
                "components": [
                    {
                        "id": "companion-root",
                        "type": "ui:stack",
                        "props": { "gap": "md" },
                        "children": ["companion-avatar", "companion-note"]
                    },
                    {
                        "id": "companion-avatar",
                        "type": "ui:talking-avatar",
                        "props": {
                            "name": pack.id,
                            "label": if en { &pack.display_name_en } else { &pack.display_name_ja },
                            "state": "idle",
                            "expression": "neutral",
                            "show_state": true,
                            "mouth_mode": "overlay",
                            "size": "lg",
                            "shape": "circle",
                            "fallback_initials": "AI"
                        }
                    },
                    {
                        "id": "companion-note",
                        "type": "ui:callout",
                        "props": {
                            "tone": "info",
                            "title": if en { &pack.badge_en } else { &pack.badge_ja },
                            "body": msg
                        }
                    }
                ],
                "text": format!("{} ({}) — {msg}", if en { &pack.display_name_en } else { &pack.display_name_ja }, if en { &pack.badge_en } else { &pack.badge_ja })
            }
        }));
    }

    let st = state.ok_or("missing state without error")?;
    let badge_count = st.counts.queue + st.counts.delivered_works + st.counts.holds;
    let caption = st.caption.as_deref().unwrap_or("");
    let summary_line = if en {
        format!(
            "Compartment: {} | Queue: {} | Reviews: {} | Holds: {} | Sessions: {}",
            st.compartment, st.counts.queue, st.counts.delivered_works, st.counts.holds, st.counts.running_sessions
        )
    } else {
        format!(
            "区画: {} | 判断待ち: {} | レビュー待ち: {} | 保留: {} | セッション: {}",
            st.compartment, st.counts.queue, st.counts.delivered_works, st.counts.holds, st.counts.running_sessions
        )
    };

    let mut root_children = vec![json!("companion-header"), json!("companion-callout"), json!("companion-counts")];
    let mut components = vec![
        json!({
            "id": "companion-header",
            "type": "ui:stack",
            "props": { "direction": "horizontal", "align": "center", "gap": "md", "wrap": true },
            "children": ["companion-avatar", "companion-disclosure"]
        }),
        json!({
            "id": "companion-avatar",
            "type": "ui:talking-avatar",
            "props": {
                "name": st.character.id,
                "label": st.character.display_name,
                "state": avatar_state_name(st.phase),
                "expression": avatar_expression_name(st.expression),
                "show_state": true,
                "mouth_mode": "overlay",
                "size": "lg",
                "shape": "circle",
                "fallback_initials": "AI"
            }
        }),
        json!({
            "id": "companion-disclosure",
            "type": "ui:badge",
            "props": {
                "label": st.character.badge_text,
                "tone": status_tone(st.phase)
            }
        }),
        json!({
            "id": "companion-callout",
            "type": "ui:callout",
            "props": {
                "tone": status_tone(st.phase),
                "title": st.character.display_name,
                "body": caption
            }
        }),
        json!({
            "id": "companion-counts",
            "type": "ui:text",
            "props": {
                "variant": "muted",
                "text": summary_line
            }
        }),
    ];

    let mut action_lines = Vec::new();
    for (idx, act) in st.actions.iter().enumerate() {
        let cid = format!("companion-action-{idx}");
        let line = match &act.hint {
            Some(cmd) => format!("{} — `{cmd}`", act.label),
            None => act.label.clone(),
        };
        action_lines.push(line.clone());
        root_children.push(json!(cid));
        components.push(json!({
            "id": cid,
            "type": "ui:text",
            "props": {
                "variant": "caption",
                "text": line
            }
        }));
    }

    let mut all_components = vec![json!({
        "id": "companion-root",
        "type": "ui:stack",
        "props": { "gap": "md" },
        "children": root_children
    })];
    all_components.extend(components);

    let text_fallback = if action_lines.is_empty() {
        format!("{} [{}] — {}\n{}", st.character.display_name, st.character.badge_text, caption, summary_line)
    } else {
        format!("{} [{}] — {}\n{}\n{}", st.character.display_name, st.character.badge_text, caption, summary_line, action_lines.join("\n"))
    };

    Ok(json!({
        "schema": PANEL_SCHEMA,
        "title": title,
        "badge": badge_count,
        "hint": format!("[{}] {}", st.character.badge_text, caption),
        "view": {
            "type": "a2ui",
            "components": all_components,
            "text": text_fallback
        }
    }))
}

/// Execute `cpt-companion panel` from a `cpt.panel-request/1` JSON payload.
pub fn handle_panel_request(
    req_raw: &str,
    explicit_pack: Option<&CharacterSummary>,
    cpt_flag: Option<&Path>,
    root_flag: Option<&Path>,
) -> Result<Value, String> {
    let req: Value = serde_json::from_str(req_raw).map_err(|e| format!("invalid panel request JSON: {e}"))?;
    let locale = if req["locale"].as_str() == Some("en") { Locale::En } else { Locale::Ja };
    let compartment = req["compartment"].as_str().or_else(|| req["filter"]["compartment"].as_str());
    let fallback_pack = CharacterSummary::default_builtin();

    let Some(comp) = compartment else {
        let msg = if locale.is_en() {
            "No compartment selected. Choose a compartment in the sidebar."
        } else {
            "コンパートメントが選択されていません。サイドバーから選んでください。"
        };
        return build_panel(&req, None, Some(msg), explicit_pack.unwrap_or(&fallback_pack));
    };

    let cwd = std::env::current_dir().map_err(|e| format!("cwd: {e}"))?;
    let state_res = (|| -> Result<(CharacterSummary, CompanionState), String> {
        let cpt_exe = find_cpt(cpt_flag)?;
        let root = find_root(root_flag, &cwd)?;
        let pack = match explicit_pack {
            Some(p) => p.clone(),
            None => match load_governed_settings(&cpt_exe, &root) {
                Ok(gov) => resolve_compartment_pack(comp, gov.default_pack.as_deref(), &gov.compartment_packs, gov.packs_dir.as_deref()),
                Err(_) => fallback_pack.clone(),
            },
        };
        let st = fetch_compartment_snapshot(&cpt_exe, &root, comp, locale, &pack)?;
        Ok((pack, st))
    })();

    match state_res {
        Ok((pack, st)) => build_panel(&req, Some(&st), None, &pack),
        Err(err) => build_panel(&req, None, Some(&err), explicit_pack.unwrap_or(&fallback_pack)),
    }
}
