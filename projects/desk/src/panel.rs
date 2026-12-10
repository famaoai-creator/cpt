//! `cpt-desk --settings <cpt> panel`: the desk as a console panel (`cpt.panel/1`, a program
//! panel of `<config>/ext/console.toml`). It reads one `cpt.panel-request/1` on standard
//! input and writes the threads of every desk as a board.
//!
//! The request may carry one of the panel's own actions (`"action": {"name", "input"}`):
//!
//! * `say:<c>`: the person's message to desk `<c>`. Only the coordinator's turn runs here
//!   (a console waits at most two minutes); the thread turns it queued run at the next
//!   `tick` (the desk's loop), which is how a long piece of work goes on without the screen.
//! * `continue:<c>:<thread>`: the person's word to a thread that is idle, failed or
//!   interrupted; it runs at the next tick. The coordinator hears of it (as of a close by hand).
//! * `close:<c>:<thread>`: as `cpt-desk close`.
//!
//! The console runs only actions this program offered (it asks for the panel first and finds
//! the action there), and passes only the fields the action declared.

use super::*;

/// A desk as the panel sees it: compartment, folder, settings.
type Desk = (String, String, Value);

fn ja(req: &Value) -> bool {
    req["locale"].as_str() != Some("en")
}

fn t<'a>(req: &Value, ja_text: &'a str, en: &'a str) -> &'a str {
    if ja(req) {
        ja_text
    } else {
        en
    }
}

/// The lane a thread's status goes in, and its tone.
fn lane_of(status: &str) -> (&'static str, &'static str) {
    match status {
        "queued" => ("queued", "info"),
        "running" => ("running", "info"),
        "failed" | "interrupted" => ("stopped", "bad"),
        _ => ("idle", "ok"),
    }
}

fn program(
    panel: &str,
    label: &str,
    name: String,
    fields: Value,
    confirm: Option<String>,
    tone: &str,
) -> Value {
    let mut a =
        json!({ "kind": "program", "label": label, "panel": panel, "name": name, "tone": tone });
    if fields.as_array().is_some_and(|f| !f.is_empty()) {
        a["fields"] = fields;
    }
    if let Some(c) = confirm {
        a["confirm"] = json!(c);
    }
    a
}

/// One desk's threads as cards, and its last reply.
/// A desk's cards by lane, and the last thing the desk said.
type Cards = (Vec<(String, Value)>, Option<String>);

fn cards(base: &cpt_client::Cpt, desk: &Desk, req: &Value, panel: &str) -> Result<Cards> {
    let (c, folder, settings) = desk;
    let s = Settings::from(settings)?;
    let store = base.clone().in_dir(folder).store(EXT, &s.compartment);
    let db: &dyn Db = &store;
    db.migrate(&steps())?;
    let rows = db.query(sql("SELECT id, title, role, status, turns, report, updated FROM threads WHERE status <> 'closed' ORDER BY updated DESC, id"), &[])?;
    let watches = db.query(
        sql("SELECT thread, source FROM watches ORDER BY thread, source"),
        &[],
    )?;
    let mut out = Vec::new();
    for r in rows {
        let id = r["id"].as_str().unwrap_or_default().to_owned();
        let status = r["status"].as_str().unwrap_or_default();
        let (lane, tone) = lane_of(status);
        let mut badges = vec![
            r["role"].as_str().unwrap_or_default().to_owned(),
            format!(
                "{} {}",
                r["turns"].as_i64().unwrap_or_default(),
                t(req, "ターン", "turns")
            ),
            status_word(req, status).to_owned(),
        ];
        for w in watches.iter().filter(|w| w["thread"] == r["id"]) {
            badges.push(format!(
                "{} {}",
                t(req, "見張り", "watches"),
                w["source"].as_str().unwrap_or_default()
            ));
        }
        let mut actions = Vec::new();
        if matches!(status, "idle" | "failed" | "interrupted") {
            actions.push(program(
                panel,
                t(req, "続きを頼む", "Continue"),
                format!("continue:{c}:{id}"),
                json!([{ "name": "say", "label": t(req, "スレッドに伝えること", "What to tell the thread"), "kind": "textarea", "required": true }]),
                None,
                "ok",
            ));
        }
        if status != "running" {
            actions.push(program(
                panel,
                t(req, "閉じる", "Close"),
                format!("close:{c}:{id}"),
                json!([]),
                Some(format!(
                    "{} {id}",
                    t(req, "このスレッドを閉じます：", "Close thread")
                )),
                "warn",
            ));
        }
        let report = r["report"].as_str().unwrap_or_default();
        out.push((
            lane.to_owned(),
            json!({
                "title": format!("{id} · {}", r["title"].as_str().unwrap_or_default()),
                "subtitle": clip(report.trim(), 240).replace('\n', " "),
                "tone": tone,
                "badges": badges,
                "compartment": c,
                "actions": actions,
                "detail": { "thread": id, "status": status, "report": report, "updated": r["updated"] },
            }),
        ));
    }
    let last = db.query(
        sql("SELECT text FROM log WHERE who = 'desk' ORDER BY seq DESC LIMIT 1"),
        &[],
    )?;
    Ok((
        out,
        last.first()
            .and_then(|r| r["text"].as_str())
            .map(|t| format!("{c}: {}", clip(t, 600))),
    ))
}

fn status_word<'a>(req: &Value, status: &'a str) -> &'a str {
    if !ja(req) {
        return status;
    }
    match status {
        "queued" => "待ち",
        "running" => "動いている",
        "idle" => "報告済み",
        "failed" => "失敗",
        "interrupted" => "途中で止まった",
        other => other,
    }
}

/// Carry out the panel's action `name` with `input`: what came of it (for the hint).
fn act(base: &cpt_client::Cpt, desks: &[Desk], name: &str, input: &Value) -> Result<String> {
    let mut parts = name.splitn(3, ':');
    let (verb, c, id) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
        parts.next(),
    );
    let (_, folder, settings) = desks
        .iter()
        .find(|(d, _, _)| d == c)
        .ok_or_else(|| format!("no desk for {c:?}"))?;
    let mut s = Settings::from(settings)?;
    let client = base.clone().in_dir(folder);
    let store = client.store(EXT, &s.compartment);
    let db: &dyn Db = &store;
    db.migrate(&steps())?;
    let text = |key: &str| -> Result<String> {
        let v = input[key].as_str().map(str::trim).unwrap_or_default();
        if v.is_empty() || v.chars().count() > MAX_TEXT {
            return Err(format!("{key}: 1 to {MAX_TEXT} characters").into());
        }
        Ok(v.to_owned())
    };
    match (verb, id) {
        ("say", None) => {
            check_coordinator(&client, &mut s)?;
            // The thread turns wait for the next tick: a screen does not wait for them.
            s.max_turns = 0;
            let host = Cpt(client.clone(), s.compartment.clone());
            let a = say(db, &host, &s, &text("text")?)?;
            Ok(a["reply"].as_str().unwrap_or_default().to_owned())
        }
        ("continue", Some(id)) => {
            let say_text = text("say")?;
            let done = apply(
                db,
                &s,
                &Action::Continue {
                    thread: id.to_owned(),
                    say: say_text.clone(),
                },
            )?;
            match done {
                Ok(d) => {
                    log(
                        db,
                        BY_HAND,
                        &format!("continued {id} from the console: {}", clip(&say_text, 200)),
                    )?;
                    Ok(d)
                }
                Err(e) => Err(e.into()),
            }
        }
        ("close", Some(id)) => match apply(
            db,
            &s,
            &Action::Close {
                thread: id.to_owned(),
            },
        )? {
            Ok(d) => {
                log(db, BY_HAND, &format!("closed {id} from the console"))?;
                Ok(d)
            }
            Err(e) => Err(e.into()),
        },
        _ => Err(format!("no panel action {name:?}").into()),
    }
}

/// The panel for `req` (after its action, if it has one).
pub(crate) fn panel(base: &cpt_client::Cpt, desks: &[Desk], req: &Value) -> Value {
    let name = req["panel"].as_str().unwrap_or("desk").to_owned();
    let mut notice = None;
    if let Some(a) = req.get("action").filter(|a| !a.is_null()) {
        let n = a["name"].as_str().unwrap_or_default();
        notice = Some(match act(base, desks, n, &a["input"]) {
            Ok(m) => m,
            Err(e) => format!("{}{e}", t(req, "できませんでした：", "Not done: ")),
        });
    }
    let lanes = [
        ("queued", t(req, "待ち", "Queued"), "info"),
        ("running", t(req, "動いている", "Running"), "info"),
        ("idle", t(req, "報告済み", "Reported"), "ok"),
        ("stopped", t(req, "止まった", "Stopped"), "bad"),
    ];
    let mut by_lane: Vec<Vec<Value>> = vec![Vec::new(); lanes.len()];
    let mut replies = Vec::new();
    let mut errors = Vec::new();
    for d in desks {
        match cards(base, d, req, &name) {
            Ok((cs, last)) => {
                for (lane, card) in cs {
                    if let Some(i) = lanes.iter().position(|(k, _, _)| *k == lane) {
                        by_lane[i].push(card);
                    }
                }
                replies.extend(last);
            }
            Err(e) => errors.push(format!("{}: {e}", d.0)),
        }
    }
    let stopped = by_lane[3].len() as u64;
    let actions: Vec<Value> = desks
        .iter()
        .map(|(c, _, _)| {
            let label = if desks.len() > 1 { format!("{} {c}", t(req, "窓口に話す：", "Talk to")) } else { t(req, "窓口に話す", "Talk to the desk").to_owned() };
            program(
                &name,
                &label,
                format!("say:{c}"),
                json!([{ "name": "text", "label": t(req, "頼むこと・伝えること", "Your message"), "kind": "textarea", "required": true,
                         "hint": t(req, "まとめ役が答え、仕事はスレッドに分けて次の tick で進めます", "The coordinator answers; threads run at the next tick") }]),
                None,
                "ok",
            )
        })
        .collect();
    // A desk under a hold does nothing on its own: say so first, so a quiet board is not
    // read as nothing to do.
    let holds: Vec<String> = base
        .call(&["hold", "list"], "cpt.holds/1")
        .map(|o| o.value["items"].as_array().into_iter().flatten().filter_map(|h| h["scope"].as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    let mut hint = Vec::new();
    for (c, _, _) in desks {
        if let Some(h) = [format!("ext:desk/{c}"), format!("compartment:{c}"), "all".to_owned()].into_iter().find(|s| holds.contains(s)) {
            hint.push(format!(
                "{} {h}{}",
                t(req, "保留中：", "Held:"),
                t(req, "（tick も話しかけも進みません。保留の枠で解けます）", " (no tick or message goes on; lift it in Holds)")
            ));
        }
    }
    hint.extend(notice);
    hint.extend(errors);
    if hint.iter().all(|h| h.starts_with(t(req, "保留中：", "Held:"))) {
        hint.extend(replies);
    }
    json!({
        "schema": "cpt.panel/1",
        "title": t(req, "窓口とスレッド", "Desk and threads"),
        "badge": stopped,
        "hint": if hint.is_empty() { Value::Null } else { json!(hint.join("\n")) },
        "view": {
            "type": "board",
            "lanes": lanes.iter().zip(by_lane).map(|((k, title, tone), items)| json!({ "key": k, "title": title, "tone": tone, "items": items })).collect::<Vec<_>>(),
            "empty": t(req, "開いているスレッドはありません。窓口に話しかけると始まります", "No open threads: talk to the desk to start one"),
        },
        "actions": actions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_and_words_follow_the_status() {
        assert_eq!(lane_of("interrupted"), ("stopped", "bad"));
        assert_eq!(lane_of("idle"), ("idle", "ok"));
        let ja_req = json!({});
        assert_eq!(status_word(&ja_req, "interrupted"), "途中で止まった");
        assert_eq!(
            status_word(&json!({"locale": "en"}), "interrupted"),
            "interrupted"
        );
        let a = program(
            "desk",
            "x",
            "close:acme:t1".into(),
            json!([]),
            Some("sure?".into()),
            "warn",
        );
        assert_eq!(a["kind"], "program");
        assert!(a.get("fields").is_none() && a["confirm"] == "sure?");
    }
}
