//! Goal compiler (deterministic JA/EN planner + optional read-only LLM planner) and `loops.toml` merger.

use crate::model::{
    validate_goal_text, DesiredIntakeDrop, DesiredIntakeSchedule, DesiredLoop, DesiredState, DesiredWork, GoalKind, PersonNeed, Plan, PlanAction, Settings,
    MAX_PLAN_ACTIONS,
};
use crate::observe::Observation;
use cpt_client::Cpt;
use serde_json::json;
use std::path::{Component, Path};

/// Parse a periodic cadence in seconds from Japanese or English natural language (clamped 60..=86400).
pub fn parse_cadence_seconds(text: &str) -> Option<u64> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("毎時") || lower.contains("hourly") {
        return Some(3600);
    }
    if lower.contains("毎日") || lower.contains("daily") {
        return Some(86_400);
    }
    if let Some(hours) = extract_number_before(&lower, &["時間おき", "時間ごと", "時間", "hours", "hour", "h"]) {
        return Some(hours.saturating_mul(3600).clamp(60, 86_400));
    }
    if let Some(mins) = extract_number_before(&lower, &["分おき", "分ごと", "分", "minutes", "minute", "mins", "min", "m"]) {
        return Some(mins.saturating_mul(60).clamp(60, 86_400));
    }
    None
}

fn extract_number_before(text: &str, units: &[&str]) -> Option<u64> {
    for unit in units {
        let mut search_from = 0;
        while let Some(pos) = text[search_from..].find(unit) {
            let abs_pos = search_from + pos;
            let prefix = text[..abs_pos].trim_end();
            let digits: String = prefix.chars().rev().take_while(|c| c.is_ascii_digit()).collect::<String>().chars().rev().collect();
            if !digits.is_empty() {
                if let Ok(n) = digits.parse::<u64>() {
                    if n > 0 {
                        return Some(n);
                    }
                }
            }
            search_from = abs_pos + unit.len();
        }
    }
    None
}

/// Compile a natural-language goal deterministically against current metadata observation.
pub fn compile_goal_deterministic(goal_id: &str, text: &str, obs: &Observation, settings: &Settings) -> (GoalKind, DesiredState, Plan) {
    let lower = text.to_ascii_lowercase();
    let cadence = parse_cadence_seconds(text);
    let mentioned_compartment = find_mentioned_compartment(text, obs);

    let is_mail_dispatch = contains_any(&lower, &["メール", "mail", "振り分け", "dispatch", "intake", "取り込み"]);
    let is_browser_approval = contains_any(&lower, &["ブラウザ", "browser", "稟議", "承認", "approval"]);
    let is_loop_goal = contains_any(&lower, &["ループ", "loop", "定期実行", "巡回", "schedule"]);

    let mut desired = DesiredState::default();
    let mut actions = Vec::new();
    let mut person_needs = Vec::new();

    if is_mail_dispatch {
        let every = cadence.unwrap_or(3600);
        desired.intake_schedule = Some(DesiredIntakeSchedule { every_seconds: every });
        actions.push(PlanAction::EnsureIntakeSchedule { every_seconds: every });

        if obs.intakes.is_empty() && obs.compartments.iter().all(|c| c.intake_sources.is_empty()) {
            let need = PersonNeed {
                key: format!("{goal_id}:intake-source"),
                title: "メール取り込み源の設定が必要です".to_owned(),
                hint: "メールを受信・分類するコンパートメントの [intake.<name>] と接続設定（例: mail/classifier）を追加してください。".to_owned(),
            };
            actions.push(PlanAction::AskPerson { key: need.key.clone(), title: need.title.clone(), hint: need.hint.clone() });
            person_needs.push(need);
        } else {
            for intake in &obs.intakes {
                if !intake.armed || !intake.missing.is_empty() || intake.label_error.is_some() {
                    let reason = if let Some(err) = &intake.label_error {
                        err.clone()
                    } else if !intake.missing.is_empty() {
                        format!("未設定項目: {}", intake.missing.join(", "))
                    } else {
                        "intake が armed ではありません".to_owned()
                    };
                    let need = PersonNeed {
                        key: format!("{goal_id}:intake:{}", intake.compartment),
                        title: format!("{} のメール取り込み準備が未完了です", intake.compartment),
                        hint: reason,
                    };
                    actions.push(PlanAction::AskPerson { key: need.key.clone(), title: need.title.clone(), hint: need.hint.clone() });
                    person_needs.push(need);
                }
            }
        }

        let summary = format!("{}秒間隔の定期 intake スケジュールでメールを取り込み、各コンパートメントへ振り分けます。", every);
        let plan =
            Plan { schema: "cpt.ops-plan/1".to_owned(), goal_id: goal_id.to_owned(), summary, planner: "deterministic".to_owned(), actions, person_needs };
        return (GoalKind::MailDispatch, desired, plan);
    }

    if is_browser_approval {
        if let Some(every) = cadence {
            desired.intake_schedule = Some(DesiredIntakeSchedule { every_seconds: every });
            actions.push(PlanAction::EnsureIntakeSchedule { every_seconds: every });
        }

        let target = pick_browser_compartment(mentioned_compartment.as_deref(), obs, settings);
        match target {
            Some(comp) => {
                let reference = format!("ops:goal:{goal_id}:browser-approval");
                let artifact = "work/approval-report.md".to_owned();
                let work_goal = format!(
                    "ゴール: {text}\n\ncpt-browser / Browser Bridge を用いて稟議の内容・添付・決裁条件を確認し、{artifact} に確認結果と承認可否の根拠をまとめること。不可逆な承認操作は CPT の act / 承認境界を通じてのみ実行する。"
                );
                desired.works.push(DesiredWork {
                    compartment: comp.compartment.clone(),
                    goal: work_goal.clone(),
                    artifact: artifact.clone(),
                    reference: reference.clone(),
                });
                actions.push(PlanAction::OpenWork { compartment: comp.compartment.clone(), goal: work_goal, artifact, reference });

                let has_browser_allow = comp.allow.iter().any(|a| {
                    let al = a.to_ascii_lowercase();
                    al.contains("browser") || al.contains("bridge")
                });
                if !has_browser_allow {
                    let need = PersonNeed {
                        key: format!("{goal_id}:browser-allow:{}", comp.compartment),
                        title: format!("{} にブラウザ接続の許可が必要です", comp.compartment),
                        hint: format!("コンパートメント '{}' の allow に browser / bridge 接続先を追加してください。", comp.compartment),
                    };
                    actions.push(PlanAction::AskPerson { key: need.key.clone(), title: need.title.clone(), hint: need.hint.clone() });
                    person_needs.push(need);
                }

                let plan = Plan {
                    schema: "cpt.ops-plan/1".to_owned(),
                    goal_id: goal_id.to_owned(),
                    summary: format!("コンパートメント '{}' でブラウザ稟議の確認・承認ワークを開設して進めます。", comp.compartment),
                    planner: "deterministic".to_owned(),
                    actions,
                    person_needs,
                };
                return (GoalKind::BrowserApproval, desired, plan);
            }
            None => {
                let target_name = settings.browser_compartment.clone().unwrap_or_else(|| "self".to_owned());
                desired.compartments.push(target_name.clone());
                actions.push(PlanAction::EnsureCompartment { name: target_name.clone() });
                let need = PersonNeed {
                    key: format!("{goal_id}:browser-setup:{target_name}"),
                    title: format!("ブラウザ操作用コンパートメント '{}' の設定が必要です", target_name),
                    hint: "コンパートメント作成後に allow へ LLM と browser 接続を追加してください。".to_owned(),
                };
                actions.push(PlanAction::AskPerson { key: need.key.clone(), title: need.title.clone(), hint: need.hint.clone() });
                person_needs.push(need);
                let plan = Plan {
                    schema: "cpt.ops-plan/1".to_owned(),
                    goal_id: goal_id.to_owned(),
                    summary: format!("ブラウザ承認用のコンパートメント '{}' を用意し、設定完了後に承認ワークを開設します。", target_name),
                    planner: "deterministic".to_owned(),
                    actions,
                    person_needs,
                };
                return (GoalKind::BrowserApproval, desired, plan);
            }
        }
    }

    if is_loop_goal {
        let matched_loops: Vec<String> = obs.loops.iter().filter(|l| lower.contains(&l.name.to_ascii_lowercase())).map(|l| l.name.clone()).collect();
        if !matched_loops.is_empty() {
            for name in &matched_loops {
                actions.push(PlanAction::EnsureLoopSchedule { name: name.clone() });
            }
            let plan = Plan {
                schema: "cpt.ops-plan/1".to_owned(),
                goal_id: goal_id.to_owned(),
                summary: format!("ループ {} のスケジュール登録・監視を維持します。", matched_loops.join(", ")),
                planner: "deterministic".to_owned(),
                actions,
                person_needs,
            };
            return (GoalKind::LoopSchedule, desired, plan);
        }
        if let Some(every) = cadence {
            desired.intake_schedule = Some(DesiredIntakeSchedule { every_seconds: every });
            actions.push(PlanAction::EnsureIntakeSchedule { every_seconds: every });
            let plan = Plan {
                schema: "cpt.ops-plan/1".to_owned(),
                goal_id: goal_id.to_owned(),
                summary: format!("{}秒間隔の定期 intake スケジュールを維持します。", every),
                planner: "deterministic".to_owned(),
                actions,
                person_needs,
            };
            return (GoalKind::LoopSchedule, desired, plan);
        }
    }

    if let Some(comp) = mentioned_compartment {
        let reference = format!("ops:goal:{goal_id}:work");
        let artifact = "work/result.md".to_owned();
        desired.works.push(DesiredWork { compartment: comp.clone(), goal: text.to_owned(), artifact: artifact.clone(), reference: reference.clone() });
        actions.push(PlanAction::OpenWork { compartment: comp.clone(), goal: text.to_owned(), artifact, reference });
        let plan = Plan {
            schema: "cpt.ops-plan/1".to_owned(),
            goal_id: goal_id.to_owned(),
            summary: format!("コンパートメント '{}' に作業を開設してゴールを実行します。", comp),
            planner: "deterministic".to_owned(),
            actions,
            person_needs,
        };
        return (GoalKind::CompartmentWork, desired, plan);
    }

    let need = PersonNeed {
        key: format!("{goal_id}:clarify-compartment"),
        title: "対象コンパートメントまたはループ名の指定が必要です".to_owned(),
        hint: "ゴール文に対象のコンパートメント名や定期実行内容（例: メール振り分け、ブラウザ稟議）を含めてください。".to_owned(),
    };
    actions.push(PlanAction::AskPerson { key: need.key.clone(), title: need.title.clone(), hint: need.hint.clone() });
    person_needs.push(need);
    let plan = Plan {
        schema: "cpt.ops-plan/1".to_owned(),
        goal_id: goal_id.to_owned(),
        summary: "対象コンパートメントを特定するため人の確認を待ちます。".to_owned(),
        planner: "deterministic".to_owned(),
        actions,
        person_needs,
    };
    (GoalKind::Custom, desired, plan)
}

/// Optionally consult a read-only planner session using ONLY sanitized metadata, falling back safely.
pub fn plan_goal(cpt: &Cpt, goal_id: &str, text: &str, obs: &Observation, settings: &Settings) -> (GoalKind, DesiredState, Plan, Vec<String>) {
    let (kind, desired, det_plan) = compile_goal_deterministic(goal_id, text, obs, settings);
    let mut warnings = Vec::new();

    let (Some(pc), Some(pr)) = (&settings.planner_compartment, &settings.planner_role) else {
        return (kind, desired, det_plan, warnings);
    };

    let role_arg = format!("read-only:{pc}:{pr}");
    let metadata_snapshot = json!({
        "goal_id": goal_id,
        "goal": text,
        "compartments": obs.compartments.iter().map(|c| json!({
            "compartment": c.compartment,
            "allow": c.allow,
            "roles": c.roles,
            "intake_sources": c.intake_sources,
        })).collect::<Vec<_>>(),
        "intakes": obs.intakes,
        "intake_schedule": obs.intake_schedule,
        "loops": obs.loops.iter().map(|l| json!({
            "name": l.name,
            "compartment": l.compartment,
            "every_seconds": l.every_seconds,
            "stalled": l.stalled,
        })).collect::<Vec<_>>(),
        "holds": obs.holds,
        "baseline_plan": det_plan,
    });
    let prompt = format!(
        "You are an outer-loop planner reading ONLY structured metadata JSON (never compartment document contents).\n\
         Return ONLY a single valid JSON object matching schema \"cpt.ops-plan/1\" for goal_id \"{goal_id}\".\n\
         Allowed action kinds: ensure_compartment, ensure_intake_schedule, ensure_loop, ensure_loop_schedule, dispatch_intake_drop, open_work, ask_person.\n\
         At most {MAX_PLAN_ACTIONS} actions.\n\nMetadata:\n{}",
        serde_json::to_string_pretty(&metadata_snapshot).unwrap_or_default()
    );

    match cpt.call_text(&["ask", "--role", &role_arg, &prompt], 128 * 1024) {
        Ok(raw) => match parse_llm_plan(&raw, goal_id) {
            Ok(llm_plan) => {
                let mut llm_desired = DesiredState::default();
                sync_desired_from_plan(&llm_plan, &mut llm_desired);
                return (kind, llm_desired, llm_plan, warnings);
            }
            Err(reason) => {
                warnings.push(format!("read-only LLM planner output rejected ({reason}); fell back to deterministic planner"));
            }
        },
        Err(e) => {
            warnings.push(format!("read-only LLM planner failed ({e}); fell back to deterministic planner"));
        }
    }

    (kind, desired, det_plan, warnings)
}

/// Validate and normalize a read-only LLM planner response (`cpt.ops-plan/1`) at the boundary.
pub fn parse_llm_plan(raw: &str, goal_id: &str) -> Result<Plan, String> {
    let trimmed = strip_code_fences(raw.trim());
    let mut plan: Plan = serde_json::from_str(trimmed).map_err(|e| format!("invalid JSON plan: {e}"))?;
    if plan.schema != "cpt.ops-plan/1" {
        return Err(format!("unexpected plan schema {:?}", plan.schema));
    }
    if plan.actions.len() > MAX_PLAN_ACTIONS {
        return Err(format!("too many actions ({} > {MAX_PLAN_ACTIONS})", plan.actions.len()));
    }
    for action in &plan.actions {
        validate_llm_action(action)?;
    }
    for action in &plan.actions {
        if let PlanAction::AskPerson { key, title, hint } = action {
            if !plan.person_needs.iter().any(|n| n.key == *key) {
                plan.person_needs.push(PersonNeed { key: key.clone(), title: title.clone(), hint: hint.clone() });
            }
        }
    }
    plan.goal_id = goal_id.to_owned();
    if plan.planner.trim().is_empty() {
        plan.planner = "llm-readonly".to_owned();
    }
    Ok(plan)
}

fn validate_llm_action(action: &PlanAction) -> Result<(), String> {
    match action {
        PlanAction::EnsureCompartment { name } => {
            if !cpt_client::name::ok(name) {
                return Err(format!("invalid compartment name {name:?}"));
            }
        }
        PlanAction::EnsureIntakeSchedule { every_seconds } => {
            if !(60..=86_400).contains(every_seconds) {
                return Err(format!("intake schedule every_seconds {every_seconds} out of range 60..=86400"));
            }
        }
        PlanAction::EnsureLoop { desired } => {
            if !cpt_client::name::ok(&desired.name) {
                return Err(format!("invalid loop name {:?}", desired.name));
            }
            if !cpt_client::name::ok(&desired.compartment) {
                return Err(format!("invalid loop compartment {:?}", desired.compartment));
            }
            if !Path::new(&desired.program).is_absolute() || !cpt_client::name::line_ok(&desired.program, 1024) {
                return Err(format!("loop program must be an absolute path without control characters: {:?}", desired.program));
            }
            if desired.every.trim().is_empty() || !cpt_client::name::line_ok(&desired.every, 32) {
                return Err(format!("invalid loop cadence {:?}", desired.every));
            }
        }
        PlanAction::EnsureLoopSchedule { name } => {
            if !cpt_client::name::ok(name) {
                return Err(format!("invalid loop name {name:?}"));
            }
        }
        PlanAction::DispatchIntakeDrop { compartment, source, name, text } => {
            if !cpt_client::name::ok(compartment) {
                return Err(format!("invalid compartment name {compartment:?}"));
            }
            if !cpt_client::name::ok(source) {
                return Err(format!("invalid intake source name {source:?}"));
            }
            if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\\') || !cpt_client::name::line_ok(name, 128) {
                return Err(format!("invalid intake drop file name {name:?}"));
            }
            if text.len() > 64 * 1024 {
                return Err("intake drop text exceeds 64 KiB".into());
            }
        }
        PlanAction::OpenWork { compartment, goal, artifact, reference } => {
            if !cpt_client::name::ok(compartment) {
                return Err(format!("invalid compartment name {compartment:?}"));
            }
            validate_goal_text(goal)?;
            if !is_safe_relative_path(artifact) {
                return Err(format!("invalid artifact path {artifact:?}"));
            }
            if !cpt_client::name::reference_ok(reference) {
                return Err(format!("invalid work reference {reference:?}"));
            }
        }
        PlanAction::AskPerson { key, title, hint } => {
            if !cpt_client::name::reference_ok(key) {
                return Err(format!("invalid person_need key {key:?}"));
            }
            if !cpt_client::name::line_ok(title, 256) || !cpt_client::name::line_ok(hint, 1024) {
                return Err("ask_person title/hint contains invalid characters or exceeds limit".into());
            }
        }
        PlanAction::RepairAndRetry { .. } | PlanAction::FileImprovementIssue { .. } => {
            return Err("planner cannot emit repair_and_retry or file_improvement_issue actions".into());
        }
    }
    Ok(())
}

fn is_safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') || !cpt_client::name::line_ok(path, 256) {
        return false;
    }
    let p = Path::new(path);
    let mut has_normal = false;
    for comp in p.components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            _ => return false,
        }
    }
    has_normal
}

fn strip_code_fences(s: &str) -> &str {
    if let Some(rest) = s.strip_prefix("```json").or_else(|| s.strip_prefix("```")) {
        if let Some(inner) = rest.strip_suffix("```") {
            return inner.trim();
        }
    }
    s
}

fn sync_desired_from_plan(plan: &Plan, desired: &mut DesiredState) {
    for a in &plan.actions {
        match a {
            PlanAction::EnsureIntakeSchedule { every_seconds } => {
                desired.intake_schedule = Some(DesiredIntakeSchedule { every_seconds: *every_seconds });
            }
            PlanAction::EnsureLoop { desired: l } if !desired.loops.iter().any(|x| x.name == l.name) => {
                desired.loops.push(l.clone());
            }
            PlanAction::EnsureCompartment { name } if !desired.compartments.contains(name) => {
                desired.compartments.push(name.clone());
            }
            PlanAction::DispatchIntakeDrop { compartment, source, name, text }
                if !desired.intake_drops.iter().any(|d| d.compartment == *compartment && d.source == *source && d.name == *name) =>
            {
                desired.intake_drops.push(DesiredIntakeDrop {
                    compartment: compartment.clone(),
                    source: source.clone(),
                    name: name.clone(),
                    text: text.clone(),
                });
            }
            PlanAction::OpenWork { compartment, goal, artifact, reference } if !desired.works.iter().any(|w| w.reference == *reference) => {
                desired.works.push(DesiredWork {
                    compartment: compartment.clone(),
                    goal: goal.clone(),
                    artifact: artifact.clone(),
                    reference: reference.clone(),
                });
            }
            _ => {}
        }
    }
}

/// Merge a desired `[loop.<name>]` entry into existing `loops.toml` idempotently while preserving other loops.
pub fn merge_loops_toml(current: &str, desired: &DesiredLoop) -> Result<(String, bool), String> {
    if !cpt_client::name::ok(&desired.name) {
        return Err(format!("invalid loop name {:?}", desired.name));
    }
    if !cpt_client::name::ok(&desired.compartment) {
        return Err(format!("invalid compartment name {:?}", desired.compartment));
    }
    let mut doc: toml::map::Map<String, toml::Value> =
        if current.trim().is_empty() { toml::map::Map::new() } else { toml::from_str(current).map_err(|e| format!("parse loops.toml: {e}"))? };

    let loops_val = doc.entry("loop".to_owned()).or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
    let loops_tbl = loops_val.as_table_mut().ok_or("loops.toml: 'loop' must be a table")?;

    let mut entry = toml::map::Map::new();
    entry.insert("compartment".to_owned(), toml::Value::String(desired.compartment.clone()));
    entry.insert("program".to_owned(), toml::Value::String(desired.program.clone()));
    entry.insert("args".to_owned(), toml::Value::Array(desired.args.iter().cloned().map(toml::Value::String).collect()));
    entry.insert("every".to_owned(), toml::Value::String(desired.every.clone()));
    if let Some(stall_after) = &desired.stall_after {
        entry.insert("stall_after".to_owned(), toml::Value::String(stall_after.clone()));
    }
    if let Some(timeout) = &desired.timeout {
        entry.insert("timeout".to_owned(), toml::Value::String(timeout.clone()));
    }
    if let Some(sha256) = &desired.sha256 {
        entry.insert("sha256".to_owned(), toml::Value::String(sha256.clone()));
    }

    let new_entry = toml::Value::Table(entry);
    let changed = loops_tbl.get(&desired.name) != Some(&new_entry);
    loops_tbl.insert(desired.name.clone(), new_entry);

    let rendered = toml::to_string_pretty(&toml::Value::Table(doc)).map_err(|e| format!("serialize loops.toml: {e}"))?;
    Ok((rendered, changed))
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| text.contains(n))
}

fn find_mentioned_compartment(text: &str, obs: &Observation) -> Option<String> {
    let mut candidates: Vec<&str> = obs.compartments.iter().map(|c| c.compartment.as_str()).collect();
    candidates.sort_by_key(|c| std::cmp::Reverse(c.len()));
    candidates.into_iter().find(|c| text.contains(c)).map(str::to_owned)
}

fn pick_browser_compartment<'a>(mentioned: Option<&str>, obs: &'a Observation, settings: &Settings) -> Option<&'a crate::observe::CompartmentView> {
    if let Some(name) = mentioned {
        if let Some(c) = obs.compartments.iter().find(|c| c.compartment == name) {
            return Some(c);
        }
    }
    if let Some(name) = &settings.browser_compartment {
        if let Some(c) = obs.compartments.iter().find(|c| c.compartment == *name) {
            return Some(c);
        }
    }
    if let Some(c) = obs.compartments.iter().find(|c| {
        c.allow.iter().any(|a| {
            let al = a.to_ascii_lowercase();
            al.contains("browser") || al.contains("bridge")
        })
    }) {
        return Some(c);
    }
    obs.compartments.iter().find(|c| c.compartment == "self").or_else(|| obs.compartments.first())
}
