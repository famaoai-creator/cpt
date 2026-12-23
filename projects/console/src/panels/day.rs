//! The panels of the person's day (the `today` layout): what rules decided and the samples to
//! check (`rules`), the loops that run on their own and their watch (`loops`), spending
//! against the month's budget (`budget`), and the day at a glance (`today`). Like the others, each only reads; what
//! the person does goes through the console's checked actions.

use super::*;
use crate::config::{LayoutPanels, TODAY};
use crate::model::Lane;

/// What is held. An error is the panel's: "nothing is held" is never a guess.
pub(super) fn held_scopes(src: &Source) -> Result<Vec<String>, String> {
    Ok(items(&src.json(None, &["hold", "list"], "cpt.holds/1")?).iter().map(|h| s(&h["scope"])).collect())
}

pub(super) fn hold_or_lift(a: &Ask, scope: &str, held: bool) -> Option<Action> {
    if held {
        return a.person.then(|| {
            person(
                a.t("止めるのをやめる", "Lift the hold"),
                &["unhold", scope],
                None,
                vec![],
                Some(format!("{} {scope}", a.t("保留を解きます：", "Lift the hold on"))),
                "warn",
            )
            .with_brief(DecisionBrief {
                summary: format!("{} {scope}", a.t("保留の解除:", "Lift hold on:")),
                why: Some(a.t("このスコープへの自動実行が保留されています", "Automated runs for this scope are currently held").into()),
                target: Some(scope.to_owned()),
                compartment: None,
                from: None,
                since: None,
                impact: Some(a.t("次回の定期実行・自動判定から再開されます", "Resumes on the next scheduled run").into()),
            })
        });
    }
    Some(Action::Cpt {
        label: a.t("止める", "Hold").into(),
        argv: vec!["hold".into(), scope.into(), "--reason".into()],
        ask: Some(a.t("止める理由", "Why").into()),
        confirm: Some(format!("{} {scope}", a.t("次の実行から止めます：", "Stops from the next run:"))),
        brief: Some(DecisionBrief {
            summary: format!("{} {scope}", a.t("定期ループ・実行を一時停止:", "Hold:")),
            why: Some(a.t("安全確認や調査のため自動実行を止めます", "Pause automated execution for inspection").into()),
            target: Some(scope.to_owned()),
            compartment: None,
            from: None,
            since: None,
            impact: Some(a.t("人が保留を解くまで次の実行が行われません", "Next run will not start until a person lifts the hold").into()),
        }),
    })
}

/// `cpt loop list`: each loop's last runs, whether it stalled, and whether the watch that
/// tells a stall runs. Badge: the stalled loops (and a late watch).
pub(super) fn loops(src: &Source, a: &Ask) -> Result<Panel, String> {
    let v = src.json(None, &["loop", "list"], "cpt.loops/1")?;
    let held = held_scopes(src)?;
    let mut rows = Vec::new();
    let mut bad = 0u64;
    for l in items(&v) {
        let name = s(&l["name"]);
        let r = &l["record"];
        let scope = format!("loop:{name}");
        let is_held = held.contains(&scope) || held.iter().any(|h| h == "all" || *h == format!("compartment:{}", s(&l["compartment"])));
        let stalled = !l["stalled"].is_null();
        bad += u64::from(stalled);
        let (state, tone) = if stalled {
            (format!("{}: {}", a.t("止まった", "Stalled"), s(&l["stalled"])), "bad")
        } else if is_held {
            (a.t("保留中", "Held").to_owned(), "warn")
        } else if r["ok_at"].is_null() {
            (a.t("まだ成功していない", "Not run yet").to_owned(), "muted")
        } else {
            (a.t("動いている", "Running").to_owned(), "ok")
        };
        let every = l["every_seconds"].as_i64().unwrap_or_default();
        let mut actions = vec![];
        actions.extend(hold_or_lift(a, &scope, held.contains(&scope)));
        actions.push(copy(a.t("状態を見るコマンド", "Status command"), format!("cpt loop status {name}")));
        rows.push(Row {
            key: name.clone(),
            cells: cells(&[
                ("name", json!(name)),
                ("compartment", l["compartment"].clone()),
                ("every", json!(if every % 3600 == 0 { format!("{}h", every / 3600) } else { format!("{}m", every / 60) })),
                ("last", when(&r["finished_at"])),
                ("ok", when(&r["ok_at"])),
                ("failures", r["failures"].clone()),
                ("state", json!(state)),
            ]),
            tone: Some(tone.into()),
            compartment: l["compartment"].as_str().map(str::to_owned),
            actions,
            detail: l.clone(),
        });
    }
    // The watch (cpt loop watch): without it, a stall is told only when another cpt run
    // comes by. Older cpt has no watch: nothing is shown for it.
    let w = &v["watch"];
    let mut hint = None;
    if w.is_object() {
        let late = !w["late"].is_null();
        bad += u64::from(late);
        if late {
            hint = Some(format!("{}{}", a.t("ループの監視が動いていません：", "The watch is not running: "), s(&w["late"])));
        }
        rows.insert(
            0,
            Row {
                key: "_watch".into(),
                cells: cells(&[
                    ("name", json!(a.t("（ループの監視）", "(watch)"))),
                    ("every", json!(format!("{}m", w["every_seconds"].as_i64().unwrap_or(600) / 60))),
                    ("last", when(&w["last_at"])),
                    (
                        "state",
                        json!(if late {
                            s(&w["late"])
                        } else if w["installed_at"].is_null() {
                            a.t("未登録", "Not installed").to_owned()
                        } else {
                            a.t("監視中", "Watching").to_owned()
                        }),
                    ),
                ]),
                tone: Some(
                    if late {
                        "bad"
                    } else if w["installed_at"].is_null() {
                        "muted"
                    } else {
                        "ok"
                    }
                    .into(),
                ),
                compartment: None,
                actions: vec![copy(a.t("ループの監視を登録するコマンド", "Install the watch"), "cpt loop watch schedule install")],
                detail: w.clone(),
            },
        );
    }
    let cols = vec![
        col("name", a.t("ループ", "Loop"), "code"),
        col("compartment", a.t("コンパートメント", "Compartment"), "badge"),
        col("every", a.t("間隔", "Every"), "text"),
        col("last", a.t("最後の実行", "Last run"), "time"),
        col("ok", a.t("最後の成功", "Last success"), "time"),
        col("failures", a.t("連続失敗", "Failures"), "number"),
        col("state", a.t("状態", "State"), "text"),
    ];
    let mut p = panel(table(cols, rows, a.t("ループはありません（<config>/loops.toml）", "No loops (<config>/loops.toml)")), Some(bad));
    p.hint = hint;
    Ok(p)
}

/// `cpt autonomy digest` and the samples waiting: what rules decided in your name, newest
/// first, and the decisions to check (agree, or disagree: the breaker may hold the rule).
pub(super) fn rules(src: &Source, a: &Ask) -> Result<Panel, String> {
    let since = a.options.get("since").and_then(Value::as_str).unwrap_or("7d").to_owned();
    let d = src.json(None, &["autonomy", "digest", "--since", &since], "cpt.autonomy-digest/1")?;
    let waiting = d["samples_waiting"].as_u64().unwrap_or_default();
    let mut decided: Vec<Value> = d["decided"].as_array().cloned().unwrap_or_default();
    decided.sort_by(|x, y| s(&y["at"]).cmp(&s(&x["at"])));
    // Waiting samples first: they are what the person does here.
    decided.sort_by_key(|x| !(x["sampled"] == true && x["agreed"].is_null()));
    let rows: Vec<Row> = decided
        .iter()
        .take(300)
        .map(|x| {
            let n = x["n"].as_u64().unwrap_or_default().to_string();
            let sample = x["sampled"] == true;
            let (check, tone) = match (sample, x["agreed"].as_bool()) {
                (true, None) => (a.t("確認を待つ", "To check"), "warn"),
                (_, Some(true)) => (a.t("同意", "Agreed"), "ok"),
                (_, Some(false)) => (a.t("不同意", "Disagreed"), "bad"),
                (false, None) if x["mode"] == "shadow" => (a.t("影（実行せず）", "Shadow (not done)"), "muted"),
                (false, None) => ("—", "info"),
            };
            let mut actions = vec![];
            if sample && x["agreed"].is_null() {
                let note = || vec![Field::new("note", a.t("メモ（任意）", "Note (optional)"), "text").flag("--note")];
                let comp = x["compartment"].as_str().filter(|c| *c != "*").map(str::to_owned);
                let rule_brief = DecisionBrief {
                    summary: format!("{}: {}", s(&x["decision"]), short(&x["subject"], 100)),
                    why: Some(
                        a.t("規則（autonomy.toml）があなたの代理で行った判断の抜き取り確認です", "Sampled check of a decision made by a rule in your name")
                            .into(),
                    ),
                    target: Some(s(&x["rule"])),
                    compartment: comp,
                    from: Some(format!("rule:{}", s(&x["rule"]))),
                    since: when(&x["at"]).as_str().map(str::to_owned),
                    impact: Some(
                        a.t(
                            "同意すると記録に残り、不同意にするとブレーカーがこの規則を停止する場合があります",
                            "Agree confirms the rule; disagree may trip the breaker and hold the rule",
                        )
                        .into(),
                    ),
                };
                if a.person {
                    actions
                        .push(person(a.t("同意する", "Agree"), &["autonomy", "check", &n, "agree"], None, note(), None, "ok").with_brief(rule_brief.clone()));
                    actions.push(
                        person(
                            a.t("同意しない", "Disagree"),
                            &["autonomy", "check", &n, "disagree"],
                            None,
                            note(),
                            Some(
                                a.t(
                                    "同意しないと、ブレーカーがこの規則を止めることがあります（解くのは人です）",
                                    "A disagreement may trip the breaker and hold this rule (a person lifts it)",
                                )
                                .into(),
                            ),
                            "bad",
                        )
                        .with_brief(rule_brief),
                    );
                } else {
                    actions.push(copy(a.t("確認のコマンド", "Check command"), format!("cpt autonomy check {n} agree|disagree")));
                }
            }
            Row {
                key: n.clone(),
                cells: cells(&[
                    ("at", x["at"].clone()),
                    ("decision", x["decision"].clone()),
                    ("compartment", x["compartment"].clone()),
                    ("subject", json!(short(&x["subject"], 60))),
                    ("rule", x["rule"].clone()),
                    ("mode", x["mode"].clone()),
                    ("check", json!(check)),
                ]),
                tone: Some(tone.into()),
                compartment: x["compartment"].as_str().filter(|c| *c != "*").map(str::to_owned),
                actions,
                detail: x.clone(),
            }
        })
        .collect();
    let cols = vec![
        col("at", a.t("いつ", "When"), "time"),
        col("decision", a.t("判断", "Decision"), "badge"),
        col("compartment", a.t("コンパートメント", "Compartment"), "badge"),
        col("subject", a.t("対象", "Subject"), "code"),
        col("rule", a.t("規則", "Rule"), "code"),
        col("mode", a.t("モード", "Mode"), "badge"),
        col("check", a.t("確認", "Check"), "text"),
    ];
    let mut p = panel(table(cols, rows, a.t("この期間に規則が決めたことはありません", "No rule decided anything in this period")), Some(waiting));
    let holds = d["holds"].as_array().map_or(0, Vec::len);
    p.hint = Some(format!("{} {since} · {} {waiting} · {} {holds}", a.t("期間", "Since"), a.t("確認待ち", "to check"), a.t("保留", "holds"),));
    Ok(p)
}

/// `cpt cost`: each compartment's spending this month against its budget (`budgets.toml`).
/// Badge: the compartments at 80% or more.
pub(super) fn budget(src: &Source, a: &Ask) -> Result<Panel, String> {
    let v = src.json(None, &["cost"], "cpt.cost/1")?;
    let mut tiles = Vec::new();
    let mut near = 0u64;
    for b in v["budgets"].as_array().into_iter().flatten() {
        let c = s(&b["compartment"]);
        if !b["error"].is_null() {
            tiles.push(Tile { label: c, value: json!("—"), tone: Some("muted".into()), hint: Some(s(&b["error"])), go: None, panel: None });
            continue;
        }
        let (spent, monthly) = (b["spent"].as_f64().unwrap_or_default(), b["monthly"].as_f64().unwrap_or_default());
        let ratio = if monthly > 0.0 { spent / monthly } else { 0.0 };
        let tone = if ratio >= 1.0 {
            "bad"
        } else if ratio >= 0.8 {
            "warn"
        } else {
            "ok"
        };
        near += u64::from(ratio >= 0.8);
        let cur = b["currency"].as_str().unwrap_or_default();
        let mut hint = format!("{spent:.2} / {monthly:.2} {cur} ({})", s(&b["month"]));
        if b["unpriced"].as_array().is_some_and(|u| !u.is_empty()) {
            hint.push_str(a.t("・価格のないモデルあり", " · some models have no price"));
        }
        tiles.push(Tile { label: c, value: json!(format!("{:.0}%", ratio * 100.0)), tone: Some(tone.into()), hint: Some(hint), go: None, panel: None });
    }
    let total = &v["total"];
    tiles.push(Tile {
        label: a.t("全体（定価）", "All (list price)").into(),
        value: match total["cost"].as_f64() {
            Some(c) => json!(format!("{c:.2} {}", v["currency"].as_str().unwrap_or_default())),
            None => json!("—"),
        },
        tone: Some("info".into()),
        hint: Some(a.t("記録されたトークンの定価。請求額ではありません", "List price of recorded tokens, not a bill").into()),
        go: None,
        panel: None,
    });
    let mut p = panel(View::Tiles { tiles }, Some(near));
    if v["budgets"].as_array().is_none_or(Vec::is_empty) {
        p.hint =
            Some(a.t("予算はありません（<config>/budgets.toml に月の上限を書けます）", "No budgets (write monthly limits in <config>/budgets.toml)").into());
    }
    Ok(p)
}

/// The day at a glance: each tile is another panel's badge, and where to go for it.
pub(super) fn today(src: &Source, a: &Ask) -> Result<Panel, String> {
    let tile = |label: &str, kind: &str, filter: &[(&str, &str)], tone: &'static str, go: Option<Action>| {
        let ask = Ask { kind: kind.into(), title: None, filter: filter.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect(), ..a.clone() };
        let p = build(src, &ask);
        let (value, hint, tone) = match (&p.view, p.badge) {
            (View::Error { message, .. }, _) => (json!("—"), Some(message.clone()), "muted"),
            (_, Some(n)) => (json!(n), None, if n > 0 { tone } else { "ok" }),
            (_, None) => (json!("—"), None, "muted"),
        };
        Tile { label: label.into(), value, tone: Some(tone.into()), hint, panel: Some(kind.to_owned()), go }
    };
    let tiles = vec![
        tile(a.t("いま動いている", "Running now"), "sessions", &[("status", "running")], "info", a.go(&["sessions"], a.t("セッションへ", "Sessions"))),
        tile(a.t("あなたを待つこと", "Waiting on you"), "queue", &[], "warn", a.go(&["queue"], a.t("見る", "Open"))),
        tile(a.t("判定を待つ成果物", "Artifacts to review"), "works", &[("status", "delivered")], "warn", a.go(WORKS, a.t("作業・成果物へ", "Works"))),
        tile(a.t("規則の判断の確認", "Rule decisions to check"), "rules", &[], "warn", a.go(&["rules"], a.t("確かめる", "Check"))),
        tile(a.t("止まったループ", "Loops stalled"), "loops", &[], "bad", a.go(&["loops"], a.t("見る", "Open"))),
        tile(a.t("予定：期限と候補", "Agenda: due, proposed"), "agenda", &[], "warn", a.go(&["agenda"], a.t("予定へ", "Agenda"))),
        tile(a.t("保留", "Holds"), "holds", &[], "warn", a.go(&["holds"], a.t("見る", "Open"))),
        tile(a.t("予算の8割超", "Budgets over 80%"), "budget", &[], "warn", a.go(&["budget"], a.t("見る", "Open"))),
        tile(a.t("承認待ちの設定変更", "Settings to accept"), "extensions", &[], "bad", a.go(&["extensions"], a.t("統制へ", "Controls"))),
    ];
    let mut p = panel(View::Tiles { tiles }, None);
    p.hint = Some(format!(
        "{} {}",
        crate::clock_today(),
        a.t("（UTC）の稼働と待ち状況。青が稼働中、黄・赤が対応待ちです", "(UTC). Blue is active; yellow/red await your action")
    ));
    Ok(p)
}

/// What is running right now across sessions, active works, and scheduled loops.
pub(super) fn activity(src: &Source, a: &Ask) -> Result<Panel, String> {
    let sessions = items(&src.json(None, &["sessions"], "cpt.sessions/1").unwrap_or_else(|_| json!({})));
    let context_snaps = items(&src.json(None, &["context"], "cpt.context/1").unwrap_or_else(|_| json!({})));
    let works = items(&src.json(None, &["work", "list"], "cpt.work-list/2").unwrap_or_else(|_| json!({})));
    let loops_v = src.json(None, &["loop", "list"], "cpt.loops/1").unwrap_or_else(|_| json!({}));
    let held = held_scopes(src)?;

    let mut running_items = Vec::new();
    for r in sessions.iter().filter(|r| s(&r["status"]) == "running") {
        let run = s(&r["run"]);
        let c = s(&r["compartment"]);
        if a.compartment().is_some_and(|want| want != c) {
            continue;
        }
        let llm = s(&r["llm"]);
        let mut badges = vec![c.clone()];
        if !llm.is_empty() {
            badges.push(llm.clone());
        }
        if let Some(snap) = context_snaps.iter().find(|sn| sn["run"] == run.as_str()) {
            if let Some(cv) = snap["conversations"].as_array().and_then(|arr| arr.last()) {
                if let Some(model) = cv["model"].as_str().filter(|m| !m.is_empty()) {
                    badges.push(model.to_owned());
                }
                if let Some(ratio) = cv["ratio"].as_f64() {
                    badges.push(format!("{} {}%", a.t("窓", "ctx"), (ratio * 100.0).round() as u64));
                }
            }
        }
        let started_val = &r["started"];
        let started = when(started_val).as_str().map(str::to_owned);
        let subtitle = elapsed_label(started_val, cpt_client::now_unix(), a.ja())
            .map(|e| format!("{} {e}", a.t("稼働", "running")))
            .or_else(|| started.as_ref().map(|t| format!("{} {t}", a.t("開始", "started"))));
        let actions = vec![Action::Cpt {
            label: a.t("止める", "Stop").into(),
            argv: vec!["stop".into(), run.clone(), "--reason".into()],
            ask: Some(a.t("止める理由", "Why stop it").into()),
            confirm: Some(
                a.t("このセッションを止めます。以後のツール呼び出しはすべて拒否されます。", "This session stops: every further tool call is refused.").into(),
            ),
            brief: Some(DecisionBrief {
                summary: format!("{} {run}", a.t("実行中のセッションを停止:", "Stop running session:")),
                why: Some(a.t("稼働中のセッションを手動で止めます", "Operator intervention on an active session").into()),
                target: Some(run.clone()),
                compartment: Some(c.clone()),
                from: (!llm.is_empty()).then_some(llm),
                since: started,
                impact: Some(a.t("以後のツール呼び出しが拒否されます", "Refuses all further tool calls").into()),
            }),
        }];
        running_items.push(Item { title: run, subtitle, tone: Some("info".into()), badges, compartment: Some(c), actions, detail: r.clone() });
    }

    let mut work_items = Vec::new();
    for w in &works {
        let stands = s(&w["stands"]);
        let st = s(&w["status"]);
        if matches!(st.as_str(), "delivered" | "accepted" | "rejected") {
            continue;
        }
        let c = s(&w["compartment"]);
        if a.compartment().is_some_and(|want| want != c) {
            continue;
        }
        let id = s(&w["work"]);
        let mut badges = vec![c.clone(), if stands.is_empty() { st.clone() } else { stands.clone() }];
        if let Some(r) = w["round"].as_u64() {
            let max_r = w["rounds"].as_u64();
            badges.push(match max_r {
                Some(m) => format!("{} {r}/{m}", a.t("回", "r")),
                None => format!("{} {r}", a.t("回", "r")),
            });
        }
        let tone = if !w["last_error"].is_null() {
            badges.push(a.t("エラーあり", "error").into());
            "bad"
        } else if !w["waits"].is_null() {
            badges.push(a.t("待機中", "waiting").into());
            "warn"
        } else {
            "ok"
        };
        let next = s(&w["next"]);
        let subtitle = if !next.is_empty() { Some(next) } else { w["last_error"].as_str().map(|e| short(&json!(e), 120)) };
        work_items.push(Item {
            title: format!("{id} · {}", short(&w["goal"], 90)),
            subtitle,
            tone: Some(tone.into()),
            badges,
            compartment: Some(c.clone()),
            actions: vec![Action::Review { label: a.t("成果物を見る", "View artifact").into(), compartment: c, work: id }],
            detail: w.clone(),
        });
    }

    let mut loop_items = Vec::new();
    let mut stalled_count = 0usize;
    let w = &loops_v["watch"];
    if w.is_object() {
        let late = !w["late"].is_null();
        if late {
            stalled_count += 1;
        }
        let state = if late {
            s(&w["late"])
        } else if w["installed_at"].is_null() {
            a.t("未登録", "Not installed").to_owned()
        } else {
            a.t("監視中", "Watching").to_owned()
        };
        loop_items.push(Item {
            title: a.t("ループの監視 (watch)", "Loop watch").into(),
            subtitle: Some(state),
            tone: Some(
                if late {
                    "bad"
                } else if w["installed_at"].is_null() {
                    "muted"
                } else {
                    "ok"
                }
                .into(),
            ),
            badges: vec![],
            compartment: None,
            actions: if w["installed_at"].is_null() || late {
                vec![copy(a.t("監視登録コマンド", "Install watch"), "cpt loop watch schedule install")]
            } else {
                vec![]
            },
            detail: w.clone(),
        });
    }
    let mut loop_entries = items(&loops_v);
    loop_entries.sort_by_key(|l| {
        let name = s(&l["name"]);
        let scope = format!("loop:{name}");
        let stalled = !l["stalled"].is_null();
        let is_held = held.contains(&scope) || held.iter().any(|h| h == "all");
        (!stalled, !is_held, name)
    });
    for l in loop_entries {
        let name = s(&l["name"]);
        let c = s(&l["compartment"]);
        if a.compartment().is_some_and(|want| want != c) {
            continue;
        }
        let scope = format!("loop:{name}");
        let stalled = !l["stalled"].is_null();
        let is_held = held.contains(&scope) || held.iter().any(|h| h == "all" || *h == format!("compartment:{c}"));
        if stalled {
            stalled_count += 1;
        }
        let every = l["every_seconds"].as_i64().unwrap_or_default();
        let every_label = if every >= 3600 && every % 3600 == 0 { format!("{}h", every / 3600) } else { format!("{}m", (every / 60).max(1)) };
        let (state_text, tone) = if stalled {
            (format!("{}: {}", a.t("止まった", "Stalled"), s(&l["stalled"])), "bad")
        } else if is_held {
            (a.t("保留中", "Held").to_owned(), "warn")
        } else if l["record"]["ok_at"].is_null() {
            (a.t("未実行", "Not run yet").to_owned(), "muted")
        } else {
            (a.t("正常", "Healthy").to_owned(), "ok")
        };
        let mut actions = Vec::new();
        actions.extend(hold_or_lift(a, &scope, held.contains(&scope)));
        loop_items.push(Item {
            title: name,
            subtitle: Some(state_text),
            tone: Some(tone.into()),
            badges: [c.clone(), every_label].into_iter().filter(|x| !x.is_empty()).collect(),
            compartment: (!c.is_empty()).then_some(c),
            actions,
            detail: l,
        });
    }

    let badge = (running_items.len() + work_items.len()) as u64;
    let lanes = vec![
        Lane { key: "running".into(), title: a.t("実行中のセッション", "Running sessions").into(), tone: Some("info".into()), items: running_items },
        Lane { key: "works".into(), title: a.t("進行中の作業", "Works in progress").into(), tone: Some("ok".into()), items: work_items },
        Lane {
            key: "loops".into(),
            title: a.t("定期ループ・監視", "Loops & watch").into(),
            tone: Some(if stalled_count > 0 { "bad" } else { "ok" }.into()),
            items: loop_items,
        },
    ];
    let hold_note = if !held.is_empty() { format!(" · {} {}", a.t("保留", "holds"), held.len()) } else { String::new() };
    let mut p = panel(View::Board { lanes, empty: Some(a.t("いま動いているものはありません", "Nothing is active right now").into()) }, Some(badge));
    p.hint = Some(format!(
        "{} {} · {} {} · {} {}{hold_note}",
        a.t("セッション", "Sessions"),
        p.view_lane_len("running"),
        a.t("作業", "Works"),
        p.view_lane_len("works"),
        a.t("ループ異常", "Stalled"),
        stalled_count,
    ));
    Ok(p)
}

fn parse_utc_unix(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_i64() {
        return Some(n);
    }
    let s = v.as_str()?.trim();
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || b[19] != b'Z' {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    let hh: i64 = s[11..13].parse().ok()?;
    let mm: i64 = s[14..16].parse().ok()?;
    let ss: i64 = s[17..19].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

fn elapsed_label(v: &Value, now: i64, ja: bool) -> Option<String> {
    let ts = parse_utc_unix(v)?;
    let secs = (now - ts).max(0);
    if secs < 60 {
        return Some(if ja { format!("{secs}秒") } else { format!("{secs}s") });
    }
    let mins = secs / 60;
    if mins < 60 {
        return Some(if ja { format!("{mins}分") } else { format!("{mins}m") });
    }
    let hours = mins / 60;
    let rem = mins % 60;
    if hours < 24 {
        return Some(if ja {
            if rem > 0 {
                format!("{hours}時間{rem}分")
            } else {
                format!("{hours}時間")
            }
        } else if rem > 0 {
            format!("{hours}h {rem}m")
        } else {
            format!("{hours}h")
        });
    }
    let days = hours / 24;
    Some(if ja { format!("{days}日") } else { format!("{days}d") })
}

/// Deliverables / artifacts organized by lifecycle stage (`cpt work list`).
pub(super) fn artifacts(src: &Source, a: &Ask) -> Result<Panel, String> {
    let mut args = vec!["work", "list"];
    let compartment = a.compartment().map(str::to_owned);
    if let Some(c) = &compartment {
        args.extend(["--compartment", c.as_str()]);
    }
    let ws = items(&src.json(None, &args, "cpt.work-list/2")?);
    let mut delivered = Vec::new();
    let mut in_progress = Vec::new();
    let mut accepted = Vec::new();
    let mut closed = Vec::new();
    for w in ws {
        let c = s(&w["compartment"]);
        let id = s(&w["work"]);
        let st = s(&w["status"]);
        let stands = s(&w["stands"]);
        let goal_full = s(&w["goal"]);
        let mut badges = vec![c.clone()];
        if let Some(rec) = w["recipe"].as_str().filter(|r| !r.is_empty()) {
            badges.push(rec.to_owned());
        }
        if let Some(r) = w["round"].as_u64() {
            badges.push(match w["rounds"].as_u64() {
                Some(m) => format!("{} {r}/{m}", a.t("回", "r")),
                None => format!("{} {r}", a.t("回", "r")),
            });
        }
        if let Some(adv) = w["advice"].as_str().filter(|v| !v.is_empty()) {
            badges.push(format!("{}: {adv}", a.t("助言", "advice")));
        }
        let mut actions = Vec::new();
        if st == "delivered" {
            actions.push(Action::Review { label: a.t("レビューする", "Review artifact").into(), compartment: c.clone(), work: id.clone() });
            actions.push(if a.person {
                review_action_with_goal(a, &id, &c, None, Some(&goal_full))
            } else {
                terminal(a.t("端末で判定する", "Review at the terminal"), &["work", "review", &id], Some(&c))
            });
        } else {
            actions.push(Action::Review { label: a.t("成果物を見る", "View artifact").into(), compartment: c.clone(), work: id.clone() });
        }
        let subtitle = w["wants"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| short(&json!(s), 140))
            .or_else(|| w["next"].as_str().filter(|s| !s.is_empty()).map(str::to_owned))
            .or_else(|| w["why"].as_str().filter(|s| !s.is_empty()).map(str::to_owned));
        let tone = if !w["last_error"].is_null() {
            "bad"
        } else {
            match st.as_str() {
                "delivered" => "warn",
                "accepted" => "ok",
                "rejected" => "muted",
                _ => "info",
            }
        };
        let item = Item {
            title: if goal_full.is_empty() { id.clone() } else { format!("{id} · {}", short(&json!(goal_full), 80)) },
            subtitle,
            tone: Some(tone.into()),
            badges,
            compartment: Some(c),
            actions,
            detail: w,
        };
        match st.as_str() {
            "delivered" => delivered.push(item),
            "accepted" => accepted.push(item),
            "rejected" => closed.push(item),
            _ if stands == "stopped" => closed.push(item),
            _ => in_progress.push(item),
        }
    }
    let badge = delivered.len() as u64;
    let hint = format!(
        "{} {} · {} {} · {} {}",
        a.t("レビュー待ち", "To review"),
        delivered.len(),
        a.t("制作中", "In progress"),
        in_progress.len(),
        a.t("受け入れ済み", "Accepted"),
        accepted.len(),
    );
    let lanes = vec![
        Lane { key: "delivered".into(), title: a.t("レビュー待ち", "Ready for review").into(), tone: Some("warn".into()), items: delivered },
        Lane { key: "in_progress".into(), title: a.t("制作中", "In progress").into(), tone: Some("info".into()), items: in_progress },
        Lane { key: "accepted".into(), title: a.t("受け入れ済み", "Accepted").into(), tone: Some("ok".into()), items: accepted },
        Lane { key: "closed".into(), title: a.t("差し戻し・却下", "Rejected / Stopped").into(), tone: Some("muted".into()), items: closed },
    ];
    let mut p = panel(View::Board { lanes, empty: Some(a.t("成果物はまだありません", "No deliverables yet").into()) }, Some(badge));
    p.hint = Some(hint);
    Ok(p)
}

trait LaneLen {
    fn view_lane_len(&self, key: &str) -> usize;
}
impl LaneLen for Panel {
    fn view_lane_len(&self, key: &str) -> usize {
        match &self.view {
            View::Board { lanes, .. } => lanes.iter().find(|l| l.key == key).map_or(0, |l| l.items.len()),
            _ => 0,
        }
    }
}

/// Live header pulse: counts of waiting decisions, running sessions, stalled loops,
/// unaccepted operator files, and per-layout / per-compartment counts.
pub fn pulse(src: &Source, compartment: Option<&str>, layouts: &[LayoutPanels]) -> Value {
    let mut comp_counts: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
    let mut bump = |c: &str, w: u64, r: u64, d: u64| {
        if c.is_empty() {
            return;
        }
        let e = comp_counts.entry(c.to_owned()).or_insert((0, 0, 0));
        e.0 += w;
        e.1 += r;
        e.2 += d;
    };

    let qs = items(&src.json(None, &["queue", "list"], "cpt.queue/1").unwrap_or_else(|_| json!({})));
    let asked = subjects(&qs);
    let mut queue_n = 0u64;
    for q in &qs {
        let c = s(&q["compartment"]);
        bump(&c, 1, 0, 0);
        if compartment.is_none_or(|want| want == c) {
            queue_n += 1;
        }
    }

    let ws = items(&src.json(None, &["work", "list"], "cpt.work-list/2").unwrap_or_else(|_| json!({})));
    let mut delivered_n = 0u64;
    let mut reviews_n = 0u64;
    for w in &ws {
        if s(&w["status"]) == "delivered" {
            let c = s(&w["compartment"]);
            // One question is one thing that waits, also when the queue asks it too.
            let more = u64::from(!asked.contains(&format!("work:{c}:{}", s(&w["work"]))));
            bump(&c, more, 0, 1);
            if compartment.is_none_or(|want| want == c) {
                delivered_n += 1;
                reviews_n += more;
            }
        }
    }

    let rs = items(&src.json(None, &["sessions"], "cpt.sessions/1").unwrap_or_else(|_| json!({})));
    let mut running_n = 0u64;
    for r in &rs {
        if s(&r["status"]) == "running" {
            let c = s(&r["compartment"]);
            bump(&c, 0, 1, 0);
            if compartment.is_none_or(|want| want == c) {
                running_n += 1;
            }
        }
    }

    let digest = src.json(None, &["autonomy", "digest", "--since", "7d"], "cpt.autonomy-digest/1").unwrap_or_else(|_| json!({}));
    let mut rules_n = 0u64;
    for x in digest["decided"].as_array().into_iter().flatten() {
        if x["sampled"] == true && x["agreed"].is_null() {
            let c = x["compartment"].as_str().filter(|v| *v != "*").unwrap_or("");
            bump(c, 1, 0, 0);
            if compartment.is_none_or(|want| c.is_empty() || want == c) {
                rules_n += 1;
            }
        }
    }

    let loops_v = src.json(None, &["loop", "list"], "cpt.loops/1").unwrap_or_else(|_| json!({}));
    let mut stalled_n = u64::from(loops_v["watch"].is_object() && !loops_v["watch"]["late"].is_null());
    for l in items(&loops_v) {
        if !l["stalled"].is_null() && compartment.is_none_or(|want| want == s(&l["compartment"])) {
            stalled_n += 1;
        }
    }

    let holds_n = items(&src.json(None, &["hold", "list"], "cpt.holds/1").unwrap_or_else(|_| json!({}))).len() as u64;

    let agenda_v = src.json(None, &["agenda"], "cpt.agenda/1").unwrap_or_else(|_| json!({}));
    let (mut proposals_n, mut entries_n) = (0u64, 0u64);
    for x in agenda_v["proposals"].as_array().into_iter().flatten() {
        let c = s(&x["compartment"]);
        let more = u64::from(!asked.contains(&format!("agenda:{c}:{}", s(&x["id"]))));
        bump(&c, more, 0, 0);
        if compartment.is_none_or(|want| want == c) {
            proposals_n += 1;
            entries_n += more;
        }
    }

    let ext_st = src.json(None, &["ext", "status"], "cpt.ext-status/1").unwrap_or_else(|_| json!({ "accepted": true }));
    let changed_files: Vec<String> =
        ["added", "changed", "removed"].iter().flat_map(|k| ext_st[k].as_array().cloned().unwrap_or_default()).map(|v| s(&v)).collect();
    let unaccepted = ext_st["accepted"] == false;
    let unaccepted_n = u64::from(unaccepted);

    let waiting = queue_n + reviews_n + rules_n + entries_n + unaccepted_n;

    let mut by_layout = Map::new();
    // Each count on the tab where it is dealt with, whatever the person named that tab.
    let mut hot: Vec<String> = vec![];
    for (kinds, n) in
        [(WORKS, delivered_n), (&["rules"][..], rules_n), (&["loops"][..], stalled_n), (&["agenda"][..], proposals_n), (&["extensions"][..], unaccepted_n)]
    {
        if let Some(l) = home(layouts, kinds).filter(|l| n > 0 && *l != TODAY) {
            let so_far = by_layout.get(l).and_then(Value::as_u64).unwrap_or_default();
            by_layout.insert(l.into(), json!(so_far + n));
            hot.push(l.into());
        }
    }
    by_layout.insert(TODAY.into(), json!(waiting + stalled_n));
    hot.push(TODAY.into());
    // What runs is no call on the person: shown, not lit, where nothing else is.
    if let Some(l) = home(layouts, &["sessions"]).filter(|l| !by_layout.contains_key(*l)) {
        by_layout.insert(l.into(), json!(running_n));
    }

    let by_compartment: Map<String, Value> = comp_counts.into_iter().map(|(c, (w, r, d))| (c, json!({ "waiting": w, "running": r, "delivered": d }))).collect();

    json!({
        "schema": "cpt.console-pulse/1",
        "waiting": waiting,
        "queue": queue_n,
        "delivered": delivered_n,
        "rules": rules_n,
        "proposals": proposals_n,
        "running": running_n,
        "stalled": stalled_n,
        "holds": holds_n,
        "unaccepted": { "pending": unaccepted, "files": changed_files },
        "by_layout": by_layout,
        "hot_layouts": hot,
        "by_compartment": by_compartment,
    })
}

/// What the queue asks about: the same work or agenda proposal, listed where it lives, is not
/// a second thing to decide.
fn subjects(queue: &[Value]) -> std::collections::BTreeSet<String> {
    queue.iter().map(|q| s(&q["subject"])).collect()
}

/// Actionable items waiting for human judgment, prioritized for Fast-Triage Mode.
pub fn triage(src: &Source, a: &Ask) -> Value {
    let mut out: Vec<Value> = Vec::new();

    if let Ok(p) = extensions(src, a) {
        if p.badge.unwrap_or(0) > 0 {
            if let View::List { items, .. } = p.view {
                if let Some(first) = items.into_iter().next() {
                    let brief = first.actions.iter().find_map(|act| match act {
                        Action::Person { brief, .. } => brief.clone(),
                        _ => None,
                    });
                    out.push(json!({
                        "id": "ext:accept",
                        "category": "extensions",
                        "category_label": a.t("設定承認", "Accept settings"),
                        "tone": "bad",
                        "title": first.title,
                        "subtitle": first.subtitle,
                        "compartment": Value::Null,
                        "since": Value::Null,
                        "brief": brief,
                        "actions": first.actions,
                        "detail": first.detail,
                    }));
                }
            }
        }
    }

    let mut asked = std::collections::BTreeSet::new();
    if let Ok(v) = src.json(None, &["queue", "list"], "cpt.queue/1") {
        let qs = items(&v);
        asked = subjects(&qs);
        let p = queue_panel(&qs, a);
        let p = match a.compartment() {
            Some(c) => p.only(c),
            None => p,
        };
        if let View::Table { rows, .. } = p.view {
            for r in rows {
                let brief = r.actions.iter().find_map(|act| match act {
                    Action::Person { brief, .. } | Action::Answer { brief, .. } => brief.clone(),
                    _ => None,
                });
                out.push(json!({
                    "id": format!("queue:{}", r.key),
                    "category": "queue",
                    "category_label": a.t("判断待ち", "Queue"),
                    "tone": r.tone.unwrap_or_else(|| "warn".into()),
                    "title": r.cells.get("title").cloned().unwrap_or(Value::Null),
                    "subtitle": r.cells.get("automation").cloned().unwrap_or(Value::Null),
                    "compartment": r.compartment,
                    "since": r.cells.get("created").cloned().unwrap_or(Value::Null),
                    "brief": brief,
                    "actions": r.actions,
                    "detail": r.detail,
                }));
            }
        }
    }

    let mut work_ask = a.clone();
    work_ask.filter.insert("status".into(), "delivered".into());
    if let Ok(p) = works(src, &work_ask) {
        let p = match a.compartment() {
            Some(c) => p.only(c),
            None => p,
        };
        if let View::Table { rows, .. } = p.view {
            for r in rows {
                if asked.contains(&format!("work:{}:{}", r.compartment.as_deref().unwrap_or_default(), s(&r.detail["work"]))) {
                    continue;
                }
                let brief = r.actions.iter().find_map(|act| match act {
                    Action::Person { brief, .. } => brief.clone(),
                    _ => None,
                });
                out.push(json!({
                    "id": format!("work:{}", r.key),
                    "category": "work",
                    "category_label": a.t("成果物レビュー", "Artifact review"),
                    "tone": r.tone.unwrap_or_else(|| "warn".into()),
                    "title": r.cells.get("goal").cloned().unwrap_or(Value::Null),
                    "subtitle": r.cells.get("work").cloned().unwrap_or(Value::Null),
                    "compartment": r.compartment,
                    "since": Value::Null,
                    "brief": brief,
                    "actions": r.actions,
                    "detail": r.detail,
                }));
            }
        }
    }

    if let Ok(p) = rules(src, a) {
        let p = match a.compartment() {
            Some(c) => p.only(c),
            None => p,
        };
        if let View::Table { rows, .. } = p.view {
            for r in rows {
                if r.tone.as_deref() != Some("warn") {
                    continue;
                }
                let brief = r.actions.iter().find_map(|act| match act {
                    Action::Person { brief, .. } => brief.clone(),
                    _ => None,
                });
                out.push(json!({
                    "id": format!("rule:{}", r.key),
                    "category": "rule",
                    "category_label": a.t("規則の確認", "Rule check"),
                    "tone": "warn",
                    "title": format!("{}: {}", s(r.cells.get("decision").unwrap_or(&Value::Null)), s(r.cells.get("subject").unwrap_or(&Value::Null))),
                    "subtitle": r.cells.get("rule").cloned().unwrap_or(Value::Null),
                    "compartment": r.compartment,
                    "since": r.cells.get("at").cloned().unwrap_or(Value::Null),
                    "brief": brief,
                    "actions": r.actions,
                    "detail": r.detail,
                }));
            }
        }
    }

    if let Ok(p) = agenda(src, a) {
        let p = match a.compartment() {
            Some(c) => p.only(c),
            None => p,
        };
        if let View::Calendar { entries, .. } = p.view {
            for e in entries {
                if !e.pending || asked.contains(&format!("agenda:{}:{}", e.compartment.as_deref().unwrap_or_default(), s(&e.detail["id"]))) {
                    continue;
                }
                let brief = e.actions.iter().find_map(|act| match act {
                    Action::Person { brief, .. } => brief.clone(),
                    _ => None,
                });
                out.push(json!({
                    "id": format!("agenda:{}", e.key),
                    "category": "agenda",
                    "category_label": a.t("予定の候補", "Agenda proposal"),
                    "tone": e.tone.unwrap_or_else(|| "info".into()),
                    "title": e.title,
                    "subtitle": e.subtitle,
                    "compartment": e.compartment,
                    "since": e.start,
                    "brief": brief,
                    "actions": e.actions,
                    "detail": e.detail,
                }));
            }
        }
    }

    json!({
        "schema": "cpt.console-triage/1",
        "total": out.len(),
        "person": a.person,
        "items": out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_times_become_rfc3339() {
        assert_eq!(when(&json!(0)), json!("1970-01-01T00:00:00Z"));
        assert_eq!(when(&json!(1_765_400_000)), json!("2025-12-10T20:53:20Z"));
        assert_eq!(when(&Value::Null), Value::Null);
        // What is already RFC 3339 passes as it is (the queue's created is seconds, a
        // hold's at a string: both reach the face as RFC 3339).
        assert_eq!(when(&json!("2026-12-10T01:36:00Z")), json!("2026-12-10T01:36:00Z"));
        assert_eq!(when(&json!(1_796_866_551)), json!("2026-12-10T01:35:51Z"));
    }

    #[test]
    fn a_hold_is_anyones_and_lifting_it_the_persons() {
        let a = Ask { locale: "en".into(), ..Ask::default() };
        assert!(matches!(hold_or_lift(&a, "loop:x", false), Some(Action::Cpt { .. })));
        assert!(hold_or_lift(&a, "loop:x", true).is_none(), "a view-only console does not lift holds");
        let p = Ask { person: true, ..a };
        assert!(matches!(hold_or_lift(&p, "loop:x", true), Some(Action::Person { .. })));
    }
}
