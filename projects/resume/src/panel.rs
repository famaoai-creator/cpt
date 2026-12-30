//! Console panel renderer (`cpt.panel/1`) for `cpt-resume`.
//!
//! Emits `cpt-console`'s strict `View::Table` format (`Row { key, cells, tone,
//! compartment, actions, detail }`), sorted by operator urgency, with localized
//! reason messages and interactive `Action::Program` controls.

use crate::model::{WaitRecord, WaitStatus};
use serde_json::{json, Value};

const MAX_PANEL_ROWS: usize = 50;

fn is_ja(req: &Value) -> bool {
    req["locale"].as_str() != Some("en")
}

fn status_rank(status: WaitStatus) -> u8 {
    match status {
        WaitStatus::Blocked => 0,
        WaitStatus::Failed => 1,
        WaitStatus::Dispatching => 2,
        WaitStatus::Waiting => 3,
        WaitStatus::Done => 4,
        WaitStatus::Cancelled => 5,
    }
}

fn status_label(ja: bool, status: WaitStatus) -> (&'static str, &'static str) {
    match status {
        WaitStatus::Waiting => (if ja { "待ち" } else { "Waiting" }, "info"),
        WaitStatus::Dispatching => (if ja { "起動中" } else { "Dispatching" }, "warn"),
        WaitStatus::Done => (if ja { "完了" } else { "Done" }, "ok"),
        WaitStatus::Failed => (if ja { "失敗" } else { "Failed" }, "bad"),
        WaitStatus::Cancelled => (if ja { "取消" } else { "Cancelled" }, "muted"),
        WaitStatus::Blocked => (if ja { "保留" } else { "Blocked" }, "warn"),
    }
}

pub fn localize_reason(ja: bool, reason: &str) -> String {
    match reason {
        "carried_question_requires_person" => {
            if ja {
                "他区画の由来を含む質問のため自動転送できません（本人が確認）".to_owned()
            } else {
                "Carried cross-compartment question requires a person".to_owned()
            }
        }
        "wait_expired" => {
            if ja {
                "期限を過ぎたため自動取り消し".to_owned()
            } else {
                "Cancelled because the wait expired".to_owned()
            }
        }
        "question_closed_without_answer" => {
            if ja {
                "質問が未回答のまま閉じられました".to_owned()
            } else {
                "Question closed without an answer".to_owned()
            }
        }
        "predecessor_work_rejected" => {
            if ja {
                "前段の作業が却下されました".to_owned()
            } else {
                "Predecessor work was rejected".to_owned()
            }
        }
        "predecessor_work_matter_ended" => {
            if ja {
                "前段の案件が終了したため取り消しました".to_owned()
            } else {
                "Cancelled because predecessor work's matter ended".to_owned()
            }
        }
        "target_work_no_longer_open_or_changed" => {
            if ja {
                "再開先の作業が開いていないか変更されています".to_owned()
            } else {
                "Target work is no longer open or changed".to_owned()
            }
        }
        "context_work_identity_changed" => {
            if ja {
                "参照先の作業の識別子が変わりました".to_owned()
            } else {
                "Context work identity changed".to_owned()
            }
        }
        "work_identity_changed" => {
            if ja {
                "前段の作業の識別子が変わりました".to_owned()
            } else {
                "Predecessor work identity changed".to_owned()
            }
        }
        "managed_root_mismatch" => {
            if ja {
                "管理ツリーが一致しません".to_owned()
            } else {
                "Managed root mismatch".to_owned()
            }
        }
        other if other.starts_with("answer_source_mismatch:") => {
            let rest = other.trim_start_matches("answer_source_mismatch:").trim();
            if ja {
                format!("回答経路が条件と一致しません（{rest}）")
            } else {
                format!("Answer route mismatch ({rest})")
            }
        }
        other => other.to_owned(),
    }
}

fn program_action(panel_name: &str, label: &str, name: String, confirm: &str, tone: &str) -> Value {
    json!({
        "kind": "program",
        "label": label,
        "panel": panel_name,
        "name": name,
        "confirm": confirm,
        "tone": tone,
    })
}

pub fn render_panel(req: &Value, waits_by_compartment: &[(String, Vec<WaitRecord>)], notice: Option<&str>, setup_warnings: &[String]) -> Value {
    let ja = is_ja(req);
    let panel_name = req["panel"].as_str().unwrap_or("resume");
    let filter_compartment = req["filter"]["compartment"].as_str();

    let mut flat: Vec<(&str, &WaitRecord)> = Vec::new();
    let mut badge = 0usize;
    for (compartment, waits) in waits_by_compartment {
        if filter_compartment.is_some_and(|f| f != compartment) {
            continue;
        }
        for w in waits {
            if w.status.is_active() {
                badge += 1;
            }
            flat.push((compartment.as_str(), w));
        }
    }

    flat.sort_by(|a, b| {
        status_rank(a.1.status).cmp(&status_rank(b.1.status)).then_with(|| b.1.updated_unix.cmp(&a.1.updated_unix)).then_with(|| a.1.id.cmp(&b.1.id))
    });

    let total = flat.len();
    let truncated = total > MAX_PANEL_ROWS;
    let mut rows = Vec::new();
    for (compartment, w) in flat.into_iter().take(MAX_PANEL_ROWS) {
        let (status_text, tone) = status_label(ja, w.status);
        let raw_detail = w
            .blocked_reason
            .as_deref()
            .or(w.cancel_reason.as_deref())
            .or_else(|| w.result.as_ref().and_then(|r| r.error.as_deref()))
            .or_else(|| w.result.as_ref().and_then(|r| r.opened_work.as_deref()))
            .or(w.note.as_deref())
            .unwrap_or("");
        let detail_text = if raw_detail.is_empty() { String::new() } else { localize_reason(ja, raw_detail) };

        let mut actions = Vec::new();
        if matches!(w.status, WaitStatus::Failed | WaitStatus::Blocked | WaitStatus::Dispatching) {
            actions.push(program_action(
                panel_name,
                if ja { "再試行" } else { "Retry" },
                format!("retry:{compartment}:{}", w.id),
                if ja {
                    "リース切れと実行中セッションなしを確認して待ちに戻します"
                } else {
                    "Reset to waiting after verifying lease expiry and no active session?"
                },
                "info",
            ));
        }
        if matches!(w.status, WaitStatus::Waiting | WaitStatus::Blocked | WaitStatus::Failed) {
            actions.push(program_action(
                panel_name,
                if ja { "取消" } else { "Cancel" },
                format!("cancel:{compartment}:{}", w.id),
                if ja { "この待ちを取り消しますか？" } else { "Cancel this wait?" },
                "warn",
            ));
        }

        let mut cells = serde_json::Map::new();
        cells.insert("compartment".to_owned(), json!(compartment));
        cells.insert("trigger".to_owned(), json!(w.trigger.label()));
        cells.insert("action".to_owned(), json!(w.action.label()));
        cells.insert("status".to_owned(), json!(status_text));
        cells.insert("detail".to_owned(), json!(cpt_client::clip(&detail_text, 120)));
        cells.insert("updated".to_owned(), json!(cpt_client::rfc3339_unix(w.updated_unix)));

        rows.push(json!({
            "key": format!("{compartment}:{}", w.id),
            "cells": cells,
            "tone": tone,
            "compartment": compartment,
            "actions": actions,
            "detail": {
                "id": w.id,
                "compartment": compartment,
                "status": w.status.as_str(),
                "trigger": w.trigger,
                "action": w.action,
                "expires_unix": w.expires_unix,
                "dispatch_ref": w.dispatch_ref,
                "trigger_summary": w.trigger_summary,
                "result": w.result,
                "blocked_reason": w.blocked_reason,
                "cancel_reason": w.cancel_reason,
                "retired_refs": w.retired_refs,
                "note": w.note,
            },
        }));
    }

    let columns = if ja {
        json!([
            { "key": "compartment", "label": "区画", "kind": "badge" },
            { "key": "trigger", "label": "待ち対象" },
            { "key": "action", "label": "再開操作" },
            { "key": "status", "label": "状態", "kind": "badge" },
            { "key": "detail", "label": "メモ・結果" },
            { "key": "updated", "label": "更新", "kind": "time" }
        ])
    } else {
        json!([
            { "key": "compartment", "label": "Compartment", "kind": "badge" },
            { "key": "trigger", "label": "Waiting on" },
            { "key": "action", "label": "Action" },
            { "key": "status", "label": "Status", "kind": "badge" },
            { "key": "detail", "label": "Note / result" },
            { "key": "updated", "label": "Updated", "kind": "time" }
        ])
    };

    let mut hints: Vec<String> = Vec::new();
    if let Some(n) = notice {
        hints.push(n.to_owned());
    }
    hints.extend(setup_warnings.iter().cloned());
    if truncated {
        hints.push(if ja {
            format!("全 {total} 件のうち上位 {MAX_PANEL_ROWS} 件を表示しています")
        } else {
            format!("Showing {MAX_PANEL_ROWS} of {total} waits")
        });
    }
    if hints.is_empty() {
        hints.push(if ja {
            "回答・資料投入・前段受理のあとに自動で続きを起動する待ち一覧".to_owned()
        } else {
            "Continuations waiting for a Queue answer, drop file, or accepted Work".to_owned()
        });
    }

    let top_actions = json!([program_action(
        panel_name,
        if ja { "今すぐ実行" } else { "Run tick" },
        "tick:*".to_owned(),
        if ja {
            "登録された区画の待ちを評価して再開処理を実行しますか？"
        } else {
            "Evaluate registered waits and dispatch ready continuations now?"
        },
        "ok",
    )]);

    json!({
        "schema": "cpt.panel/1",
        "title": if ja { "非同期の待ち・再開" } else { "Async waits & resume" },
        "badge": badge,
        "hint": hints.join("\n"),
        "actions": top_actions,
        "view": {
            "type": "table",
            "columns": columns,
            "rows": rows,
            "empty": if ja { "登録されている待ちはありません" } else { "No registered waits" }
        }
    })
}
