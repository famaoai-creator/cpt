//! The panels of the person's day (the `today` layout): what rules decided and the samples to
//! check (`rules`), the loops that run on their own and their watch (`loops`), spending
//! against the month's budget (`budget`), the desk (`desk`, a program panel when one is
//! registered), and the day at a glance (`today`). Like the others, each only reads; what
//! the person does goes through the console's checked actions.

use super::*;

fn held_scopes(src: &Source) -> Vec<String> {
    src.json(None, &["hold", "list"], "cpt.holds/1")
        .map(|v| items(&v).iter().map(|h| s(&h["scope"])).collect())
        .unwrap_or_default()
}

/// Hold (anyone, with a reason) or lift the hold (the person) on `scope`.
fn hold_or_lift(a: &Ask, scope: &str, held: bool) -> Option<Action> {
    if held {
        return a.person.then(|| {
            person(
                a.t("止めるのをやめる", "Lift the hold"),
                &["unhold", scope],
                None,
                vec![],
                Some(format!(
                    "{} {scope}",
                    a.t("保留を解きます：", "Lift the hold on")
                )),
                "warn",
            )
        });
    }
    Some(Action::Cpt {
        label: a.t("止める", "Hold").into(),
        argv: vec!["hold".into(), scope.into(), "--reason".into()],
        ask: Some(a.t("止める理由", "Why").into()),
        confirm: Some(format!(
            "{} {scope}",
            a.t("次の実行から止めます：", "Stops from the next run:")
        )),
    })
}

/// `cpt loop list`: each loop's last runs, whether it stalled, and whether the watch that
/// tells a stall runs. Badge: the stalled loops (and a late watch).
pub(super) fn loops(src: &Source, a: &Ask) -> Result<Panel, String> {
    let v = src.json(None, &["loop", "list"], "cpt.loops/1")?;
    let held = held_scopes(src);
    let mut rows = Vec::new();
    let mut bad = 0u64;
    for l in items(&v) {
        let name = s(&l["name"]);
        let r = &l["record"];
        let scope = format!("loop:{name}");
        let is_held = held.contains(&scope)
            || held
                .iter()
                .any(|h| h == "all" || *h == format!("compartment:{}", s(&l["compartment"])));
        let stalled = !l["stalled"].is_null();
        bad += u64::from(stalled);
        let (state, tone) = if stalled {
            (
                format!("{}: {}", a.t("止まった", "Stalled"), s(&l["stalled"])),
                "bad",
            )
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
        actions.push(copy(
            a.t("状態を見るコマンド", "Status command"),
            format!("cpt loop status {name}"),
        ));
        rows.push(Row {
            key: name.clone(),
            cells: cells(&[
                ("name", json!(name)),
                ("compartment", l["compartment"].clone()),
                (
                    "every",
                    json!(if every % 3600 == 0 {
                        format!("{}h", every / 3600)
                    } else {
                        format!("{}m", every / 60)
                    }),
                ),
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
            hint = Some(format!(
                "{}{}",
                a.t("ループの監視が動いていません：", "The watch is not running: "),
                s(&w["late"])
            ));
        }
        rows.insert(
            0,
            Row {
                key: "_watch".into(),
                cells: cells(&[
                    ("name", json!(a.t("（ループの監視）", "(watch)"))),
                    (
                        "every",
                        json!(format!(
                            "{}m",
                            w["every_seconds"].as_i64().unwrap_or(600) / 60
                        )),
                    ),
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
                actions: vec![copy(
                    a.t("ループの監視を登録するコマンド", "Install the watch"),
                    "cpt loop watch schedule install",
                )],
                detail: w.clone(),
            },
        );
    }
    let cols = vec![
        col("name", a.t("ループ", "Loop"), "code"),
        col(
            "compartment",
            a.t("コンパートメント", "Compartment"),
            "badge",
        ),
        col("every", a.t("間隔", "Every"), "text"),
        col("last", a.t("最後の実行", "Last run"), "time"),
        col("ok", a.t("最後の成功", "Last success"), "time"),
        col("failures", a.t("連続失敗", "Failures"), "number"),
        col("state", a.t("状態", "State"), "text"),
    ];
    let mut p = panel(
        table(
            cols,
            rows,
            a.t(
                "ループはありません（<config>/loops.toml）",
                "No loops (<config>/loops.toml)",
            ),
        ),
        Some(bad),
    );
    p.hint = hint;
    Ok(p)
}

/// `cpt autonomy digest` and the samples waiting: what rules decided in your name, newest
/// first, and the decisions to check (agree, or disagree: the breaker may hold the rule).
pub(super) fn rules(src: &Source, a: &Ask) -> Result<Panel, String> {
    let since = a
        .options
        .get("since")
        .and_then(Value::as_str)
        .unwrap_or("7d")
        .to_owned();
    let d = src.json(
        None,
        &["autonomy", "digest", "--since", &since],
        "cpt.autonomy-digest/1",
    )?;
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
                if a.person {
                    actions.push(person(a.t("同意する", "Agree"), &["autonomy", "check", &n, "agree"], None, note(), None, "ok"));
                    actions.push(person(
                        a.t("同意しない", "Disagree"),
                        &["autonomy", "check", &n, "disagree"],
                        None,
                        note(),
                        Some(a.t("同意しないと、ブレーカーがこの規則を止めることがあります（解くのは人です）", "A disagreement may trip the breaker and hold this rule (a person lifts it)").into()),
                        "bad",
                    ));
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
        col(
            "compartment",
            a.t("コンパートメント", "Compartment"),
            "badge",
        ),
        col("subject", a.t("対象", "Subject"), "code"),
        col("rule", a.t("規則", "Rule"), "code"),
        col("mode", a.t("モード", "Mode"), "badge"),
        col("check", a.t("確認", "Check"), "text"),
    ];
    let mut p = panel(
        table(
            cols,
            rows,
            a.t(
                "この期間に規則が決めたことはありません",
                "No rule decided anything in this period",
            ),
        ),
        Some(waiting),
    );
    let holds = d["holds"].as_array().map_or(0, Vec::len);
    p.hint = Some(format!(
        "{} {since} · {} {waiting} · {} {holds}",
        a.t("期間", "Since"),
        a.t("確認待ち", "to check"),
        a.t("保留", "holds"),
    ));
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
            tiles.push(Tile {
                label: c,
                value: json!("—"),
                tone: Some("muted".into()),
                hint: Some(s(&b["error"])),
                go: None,
                panel: None,
            });
            continue;
        }
        let (spent, monthly) = (
            b["spent"].as_f64().unwrap_or_default(),
            b["monthly"].as_f64().unwrap_or_default(),
        );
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
        tiles.push(Tile {
            label: c,
            value: json!(format!("{:.0}%", ratio * 100.0)),
            tone: Some(tone.into()),
            hint: Some(hint),
            go: None,
            panel: None,
        });
    }
    let total = &v["total"];
    tiles.push(Tile {
        label: a.t("全体（定価）", "All (list price)").into(),
        value: match total["cost"].as_f64() {
            Some(c) => json!(format!(
                "{c:.2} {}",
                v["currency"].as_str().unwrap_or_default()
            )),
            None => json!("—"),
        },
        tone: Some("info".into()),
        hint: Some(
            a.t(
                "記録されたトークンの定価。請求額ではありません",
                "List price of recorded tokens, not a bill",
            )
            .into(),
        ),
        go: None,
        panel: None,
    });
    let mut p = panel(View::Tiles { tiles }, Some(near));
    if v["budgets"].as_array().is_none_or(Vec::is_empty) {
        p.hint = Some(
            a.t(
                "予算はありません（<config>/budgets.toml に月の上限を書けます）",
                "No budgets (write monthly limits in <config>/budgets.toml)",
            )
            .into(),
        );
    }
    Ok(p)
}

/// The desk when no desk panel is registered: how to put it on this screen.
/// How to put the desk's conversation (`desk-chat`) on the screen: the same program, a
/// second registration whose name ends in chat.
pub(super) fn desk_chat_guide(a: &Ask) -> Result<Panel, String> {
    let text = a.t(
        "窓口との会話（あなたの発言、窓口の答え、スレッドの報告）をここに出し、ここから話しかけられます。\n\n\
         <config>/ext/console.toml に、窓口と同じプログラムをもう1つ、名前 desk-chat で書きます：\n\
            [[panel]]\n\
            name = \"desk-chat\"\n\
            title = \"窓口との会話\"\n\
            command = [\"/abs/path/cpt-desk\", \"--settings\", \"/abs/path/cpt\", \"panel\"]\n\
            sha256 = \"<shasum -a 256 cpt-desk>\"\n\
            timeout = 120\n\
         端末で cpt ext accept。Slack などのチャンネルで話すには、desk.toml の channels（projects/desk/README.md）。",
        "The conversation with the desk (what you said, its answers, the threads' reports), and talking to it from here.\n\n\
         In <config>/ext/console.toml, the desk's program once more, named desk-chat:\n\
            [[panel]]\n\
            name = \"desk-chat\"\n\
            title = \"Talking with the desk\"\n\
            command = [\"/abs/path/cpt-desk\", \"--settings\", \"/abs/path/cpt\", \"panel\"]\n\
            sha256 = \"<shasum -a 256 cpt-desk>\"\n\
            timeout = 120\n\
         Then cpt ext accept at a terminal. To talk on Slack or another channel: channels in desk.toml (projects/desk/README.md).",
    );
    Ok(panel(View::Text { text: text.into() }, None))
}

pub(super) fn desk_guide(a: &Ask) -> Result<Panel, String> {
    let text = a.t(
        "窓口（cpt-desk）をこの画面に出すと、話しかける・スレッドを続ける・閉じるがここでできます。\n\n\
         1. <config>/ext/console.toml に書く：\n\
            [[panel]]\n\
            name = \"desk\"\n\
            title = \"窓口\"\n\
            command = [\"/abs/path/cpt-desk\", \"--settings\", \"/abs/path/cpt\", \"panel\"]\n\
            sha256 = \"<shasum -a 256 cpt-desk>\"\n\
            timeout = 120\n\
         2. 端末で cpt ext accept\n\
         3. スレッドを進める tick は cpt loop に登録します（projects/desk/README.md）。",
        "Put the desk (cpt-desk) on this screen to talk to it, continue and close threads here.\n\n\
         1. In <config>/ext/console.toml:\n\
            [[panel]]\n\
            name = \"desk\"\n\
            title = \"Desk\"\n\
            command = [\"/abs/path/cpt-desk\", \"--settings\", \"/abs/path/cpt\", \"panel\"]\n\
            sha256 = \"<shasum -a 256 cpt-desk>\"\n\
            timeout = 120\n\
         2. At a terminal: cpt ext accept\n\
         3. The tick that runs threads is a cpt loop (projects/desk/README.md).",
    );
    Ok(panel(View::Text { text: text.into() }, None))
}

/// The day at a glance: each tile is another panel's badge, and where to go for it.
pub(super) fn today(src: &Source, a: &Ask) -> Result<Panel, String> {
    let tile = |label: &str,
                kind: &str,
                filter: &[(&str, &str)],
                tone: &'static str,
                go: Option<Action>| {
        let ask = Ask {
            kind: kind.into(),
            title: None,
            filter: filter
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
            ..a.clone()
        };
        let p = build(src, &ask);
        let (value, hint, tone) = match (&p.view, p.badge) {
            (View::Error { message, .. }, _) => (json!("—"), Some(message.clone()), "muted"),
            (_, Some(n)) => (json!(n), None, if n > 0 { tone } else { "ok" }),
            (_, None) => (json!("—"), None, "muted"),
        };
        Tile {
            label: label.into(),
            value,
            tone: Some(tone.into()),
            hint,
            panel: go.is_none().then(|| kind.to_owned()),
            go,
        }
    };
    let tiles = vec![
        tile(
            a.t("あなたを待つこと", "Waiting on you"),
            "queue",
            &[],
            "warn",
            None,
        ),
        tile(
            a.t("判定を待つ作業", "Works to review"),
            "works",
            &[("status", "delivered")],
            "warn",
            a.go("work", a.t("作業へ", "Works")),
        ),
        tile(
            a.t("規則の判断の確認", "Rule decisions to check"),
            "rules",
            &[],
            "warn",
            None,
        ),
        tile(
            a.t("止まったループ", "Loops stalled"),
            "loops",
            &[],
            "bad",
            None,
        ),
        tile(
            a.t("予定：期限と候補", "Agenda: due, proposed"),
            "agenda",
            &[],
            "warn",
            a.go("agenda", a.t("予定へ", "Agenda")),
        ),
        tile(a.t("保留", "Holds"), "holds", &[], "warn", None),
        tile(
            a.t("予算の8割超", "Budgets over 80%"),
            "budget",
            &[],
            "warn",
            None,
        ),
        tile(
            a.t("承認待ちの設定変更", "Settings to accept"),
            "extensions",
            &[],
            "bad",
            a.go("audit", a.t("統制へ", "Controls")),
        ),
    ];
    let mut p = panel(View::Tiles { tiles }, None);
    p.hint = Some(format!(
        "{} {}",
        crate::clock_today(),
        a.t(
            "（UTC）の状況。数字が 0 でない枠から片付けます",
            "(UTC). Clear the tiles that are not 0"
        )
    ));
    Ok(p)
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
        let a = Ask {
            locale: "en".into(),
            ..Ask::default()
        };
        assert!(matches!(
            hold_or_lift(&a, "loop:x", false),
            Some(Action::Cpt { .. })
        ));
        assert!(
            hold_or_lift(&a, "loop:x", true).is_none(),
            "a view-only console does not lift holds"
        );
        let p = Ask { person: true, ..a };
        assert!(matches!(
            hold_or_lift(&p, "loop:x", true),
            Some(Action::Person { .. })
        ));
    }
}
