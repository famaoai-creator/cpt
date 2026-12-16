//! Compartment-scoped state reducer producing `cpt.companion-state/1`.

use crate::pack::{CharacterKind, CharacterSummary, RendererKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const STATE_SCHEMA: &str = "cpt.companion-state/1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    Ja,
    En,
}

impl Locale {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "ja" => Ok(Self::Ja),
            "en" => Ok(Self::En),
            _ => Err(format!("unknown locale {s:?}: expected ja or en")),
        }
    }

    pub fn is_en(self) -> bool {
        matches!(self, Self::En)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Listening,
    Thinking,
    Responding,
    Speaking,
    Checking,
    NeedsPerson,
    Alert,
    Held,
    Interrupted,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Expression {
    Neutral,
    Joy,
    Thinking,
    Listening,
    Alert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StateSource {
    Snapshot,
    Desk,
    TtsWav,
    VoiceLive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharacterRef {
    pub id: String,
    pub kind: CharacterKind,
    pub renderer: RendererKind,
    pub display_name: String,
    pub ai_proxy: bool,
    pub badge_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub queue: usize,
    pub delivered_works: usize,
    pub holds: usize,
    #[serde(default)]
    pub running_sessions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionHint {
    pub kind: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionState {
    pub schema: String,
    pub at: String,
    pub compartment: String,
    pub locale: Locale,
    pub character: CharacterRef,
    pub phase: Phase,
    pub expression: Expression,
    pub mouth: u16,
    pub generation: u64,
    pub source: StateSource,
    pub counts: Counts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ActionHint>,
}

pub struct SnapshotInput<'a> {
    pub compartment: &'a str,
    pub locale: Locale,
    pub pack: &'a CharacterSummary,
    pub queue_items: &'a [Value],
    pub hold_items: &'a [Value],
    pub work_items: &'a [Value],
    pub session_items: &'a [Value],
    pub desk_thinking: bool,
    pub at_unix: i64,
}

fn hold_applies_to(scope: &str, compartment: &str) -> bool {
    let desk_exact = format!("ext:desk/{compartment}");
    let desk_sub = format!("ext:desk/{compartment}/");
    scope == "all"
        || scope == format!("compartment:{compartment}")
        || scope == desk_exact
        || scope.starts_with(&desk_sub)
        || scope.starts_with(&format!("{compartment}:"))
}

pub fn reduce_snapshot(input: &SnapshotInput<'_>) -> Result<CompanionState, String> {
    cpt_client::name::check("compartment", input.compartment)?;
    if !input.pack.ai_proxy {
        return Err("character pack must disclose ai_proxy = true".into());
    }
    let c = input.compartment;

    let holds = input.hold_items.iter().filter(|h| h["scope"].as_str().is_some_and(|s| hold_applies_to(s, c))).count();

    let queue = input.queue_items.iter().filter(|q| q["compartment"].as_str() == Some(c) && q["state"].as_str().unwrap_or("open") == "open").count();

    let running_sessions = input.session_items.iter().filter(|s| s["compartment"].as_str() == Some(c) && s["status"].as_str() == Some("running")).count();

    let mut delivered_works = 0usize;
    let mut active_works = 0usize;
    let mut stuck_works = 0usize;
    for w in input.work_items.iter().filter(|w| w["compartment"].as_str() == Some(c)) {
        if w["status"].as_str() == Some("delivered") {
            delivered_works += 1;
        }
        match w["stands"].as_str() {
            Some("stuck") => stuck_works += 1,
            Some("open") | Some("due") => active_works += 1,
            _ => {}
        }
    }

    let en = input.locale.is_en();
    let (phase, expression, raw_caption) = if holds > 0 {
        let msg = if en {
            format!("[{c}] Held ({holds} active hold). Speech and actions paused.")
        } else {
            format!("[{c}] 保留中（{holds} 件）。操作と発話を止めています。")
        };
        (Phase::Held, Expression::Alert, msg)
    } else if stuck_works > 0 {
        let msg = if en {
            format!("[{c}] {stuck_works} work item(s) need attention.")
        } else {
            format!("[{c}] 止まっている作業が {stuck_works} 件あります。")
        };
        (Phase::Alert, Expression::Alert, msg)
    } else if queue > 0 || delivered_works > 0 {
        let msg = if en {
            format!("[{c}] Waiting on you: {queue} decision(s), {delivered_works} delivery review(s).")
        } else {
            format!("[{c}] あなたの確認待ち: 判断 {queue} 件・レビュー {delivered_works} 件。")
        };
        (Phase::NeedsPerson, Expression::Listening, msg)
    } else if input.desk_thinking || running_sessions > 0 || active_works > 0 {
        let msg = if en {
            format!("[{c}] Working: {active_works} active task(s), {running_sessions} running session(s)...")
        } else {
            format!("[{c}] 進行中: 作業 {active_works} 件・実行中セッション {running_sessions} 件…")
        };
        (Phase::Thinking, Expression::Thinking, msg)
    } else {
        let msg = if en {
            format!("[{c}] Ready. Waiting for your request.")
        } else {
            format!("[{c}] 待機中です。指示があれば話しかけてください。")
        };
        (Phase::Idle, Expression::Neutral, msg)
    };

    let mut actions = Vec::new();
    if holds > 0 {
        actions.push(ActionHint {
            kind: "terminal-hint".into(),
            label: if en { "Inspect holds in terminal".into() } else { "端末で保留を確認する".into() },
            hint: Some("cpt hold list".into()),
        });
    }
    if queue > 0 {
        actions.push(ActionHint {
            kind: "terminal-hint".into(),
            label: if en { "Answer queue in terminal".into() } else { "端末で判断に答える".into() },
            hint: Some("cpt queue list".into()),
        });
    }
    if delivered_works > 0 {
        actions.push(ActionHint {
            kind: "terminal-hint".into(),
            label: if en { "Review delivered work".into() } else { "成果物をレビューする".into() },
            hint: Some("cpt work list".into()),
        });
    }
    if running_sessions > 0 {
        actions.push(ActionHint {
            kind: "terminal-hint".into(),
            label: if en { "Inspect running sessions".into() } else { "実行中セッションを見る".into() },
            hint: Some("cpt sessions".into()),
        });
    }

    Ok(CompanionState {
        schema: STATE_SCHEMA.into(),
        at: cpt_client::rfc3339_unix(input.at_unix),
        compartment: c.to_owned(),
        locale: input.locale,
        character: CharacterRef {
            id: input.pack.id.clone(),
            kind: input.pack.kind,
            renderer: input.pack.renderer,
            display_name: if en { input.pack.display_name_en.clone() } else { input.pack.display_name_ja.clone() },
            ai_proxy: true,
            badge_text: if en { input.pack.badge_en.clone() } else { input.pack.badge_ja.clone() },
        },
        phase,
        expression,
        mouth: 0,
        generation: 0,
        source: StateSource::Snapshot,
        counts: Counts { queue, delivered_works, holds, running_sessions },
        caption: Some(cpt_client::clip(&raw_caption, 200)),
        actions,
    })
}
