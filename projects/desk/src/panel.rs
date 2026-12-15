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
//! As `cpt-desk --settings <cpt> panel chat` (registered, e.g., as `desk-chat`), it shows the conversation
//! instead: what the person said (at the console, the terminal or on a channel the desk
//! answers), the desk's replies and the threads' reports, newest first, with the same
//! `say` action, so the person talks to the desk where they read it.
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

/// A store or settings error as the next setup step when the panel can know it. cpt's exact
/// reason stays at the end; the person should not have to know what `[cpt] scopes` means
/// before being told where to set it.
fn explain_error(req: &Value, compartment: &str, error: &str) -> String {
    if error.contains("may not keep state") && error.contains("[cpt] scopes") {
        return if ja(req) {
            format!("{compartment}: desk が状態を持てません。設定 › 音声・機器 の窓口フォームで「状態を持つ範囲」に {compartment} を選び、保存して承認してください。\n（cpt の理由: {error}）")
        } else {
            format!("{compartment}: the desk may keep no state. In Settings › Voice & devices, pick {compartment} in Where it keeps state in the desk form, save it and accept the change.\n(cpt's reason: {error})")
        };
    }
    format!("{compartment}: {error}")
}

/// A unix time as RFC 3339 (UTC), for the console's timeline.
fn rfc3339(t: i64) -> String {
    // Days to a civil date (H. Hinnant's algorithm).
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

/// Who said a line of the conversation, in the person's words, and its tone.
fn speaker(req: &Value, who: &str) -> (String, &'static str) {
    if who == "person" {
        return (t(req, "あなた", "You").to_owned(), "info");
    }
    // The person's words on a channel the desk answers.
    if let Some(c) = who.strip_prefix("person:") {
        return (format!("{}{c}{}", t(req, "あなた（", "You ("), t(req, "）", ")")), "info");
    }
    if who == "desk" {
        return (t(req, "窓口", "Desk").to_owned(), "ok");
    }
    if let Some(id) = who.strip_prefix("thread:") {
        return (format!("{} {id}", t(req, "スレッド", "Thread")), "muted");
    }
    if who == "desk:found" {
        return (t(req, "窓口のメモ", "Desk note").to_owned(), "warn");
    }
    if who == "desk:coordinator-failed" {
        return (t(req, "窓口（答えられなかった）", "Desk (could not answer)").to_owned(), "bad");
    }
    (who.to_owned(), "muted")
}

/// The conversation of every desk, newest first (at most 60 lines each).
fn conversation(base: &cpt_client::Cpt, desks: &[Desk], req: &Value) -> (Vec<Value>, Vec<String>) {
    let mut events = Vec::new();
    let mut errors = Vec::new();
    for (c, folder, settings) in desks {
        let lines = Settings::from(settings).and_then(|s| {
            let store = base.clone().in_dir(folder).store(EXT, &s.compartment);
            let db: &Dbs = &store;
            db.migrate(&steps())?;
            let waiting = db.query(sql("SELECT status, at FROM asks WHERE status IN ('new', 'answering') ORDER BY id"), &[])?;
            // What a thread was told (`to:<id>`) is its own history, shown on its card: the
            // conversation with the desk stays the person's and the desk's.
            Ok((db.query(sql("SELECT at, who, text FROM log WHERE who NOT LIKE 'to:%' AND who NOT LIKE 'live:%' ORDER BY seq DESC LIMIT 60"), &[])?, waiting))
        });
        match lines {
            Ok((rows, waiting)) => {
                // What the desk is still to answer: on top, until its answer comes.
                if let Some(w) = waiting.last() {
                    let thinking = waiting.iter().any(|w| w["status"] == "answering");
                    let body = match (thinking, waiting.len()) {
                        (true, 1) => t(req, "考えています…", "Thinking…").to_owned(),
                        (true, n) => format!("{}{}", t(req, "考えています…　ほかに待っているもの：", "Thinking… also waiting: "), n - 1),
                        (false, n) => format!("{}{n}", t(req, "順番を待っています：", "Waiting its turn: ")),
                    };
                    let title = if desks.len() > 1 { format!("{} · {c}", t(req, "窓口", "Desk")) } else { t(req, "窓口", "Desk").to_owned() };
                    let at = w["at"].as_i64().unwrap_or_default();
                    events.push((i64::MAX, json!({ "time": rfc3339(at), "title": title, "body": body, "tone": "info", "compartment": c })));
                }
                for r in rows {
                    let (who, text) = (r["who"].as_str().unwrap_or_default(), r["text"].as_str().unwrap_or_default());
                    let (title, tone) = speaker(req, who);
                    let at = r["at"].as_i64().unwrap_or_default();
                    let title = if desks.len() > 1 { format!("{title} · {c}") } else { title };
                    events.push((at, json!({ "time": rfc3339(at), "title": title, "body": text, "tone": tone, "compartment": c })));
                }
            }
            Err(e) => errors.push(explain_error(req, c, &e.to_string())),
        }
    }
    events.sort_by_key(|e| std::cmp::Reverse(e.0));
    (events.into_iter().map(|(_, e)| e).collect(), errors)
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

fn program(panel: &str, label: &str, name: String, fields: Value, confirm: Option<String>, tone: &str) -> Value {
    let mut a = json!({ "kind": "program", "label": label, "panel": panel, "name": name, "tone": tone });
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
    let db: &Dbs = &store;
    db.migrate(&steps())?;
    let rows = db.query(sql("SELECT id, title, role, status, turns, report, updated FROM threads WHERE status <> 'closed' ORDER BY updated DESC, id"), &[])?;
    let watches = db.query(sql("SELECT thread, source FROM watches ORDER BY thread, source"), &[])?;
    let mut out = Vec::new();
    for r in rows {
        let id = r["id"].as_str().unwrap_or_default().to_owned();
        let status = r["status"].as_str().unwrap_or_default();
        let (lane, tone) = lane_of(status);
        let mut badges = vec![
            r["role"].as_str().unwrap_or_default().to_owned(),
            format!("{} {}", r["turns"].as_i64().unwrap_or_default(), t(req, "ターン", "turns")),
            status_word(req, status).to_owned(),
        ];
        for w in watches.iter().filter(|w| w["thread"] == r["id"]) {
            badges.push(format!("{} {}", t(req, "見張り", "watches"), w["source"].as_str().unwrap_or_default()));
        }
        let mut actions = Vec::new();
        if matches!(status, "idle" | "failed" | "interrupted") {
            actions.push(program(
                panel,
                t(req, "このスレッドと話す", "Talk to this thread"),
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
                Some(format!("{} {id}", t(req, "このスレッドを閉じます：", "Close thread"))),
                "warn",
            ));
        }
        let report = r["report"].as_str().unwrap_or_default();
        // The thread's own exchange (what it was told, what woke it, what it said), so a
        // person can talk to it directly and read back what it heard.
        let history: Vec<String> = crate::thread_history(db, &id, 12)?
            .iter()
            .map(|h| {
                let who = h["who"].as_str().unwrap_or_default();
                let mark = if who.starts_with("to:") {
                    t(req, "→ 依頼", "→ asked")
                } else if who.starts_with("event:") {
                    t(req, "⚡ 出来事", "⚡ event")
                } else if who.starts_with("live:") {
                    t(req, "… 作業", "… working")
                } else {
                    t(req, "← 報告", "← report")
                };
                format!("{mark}: {}", cpt_client::clip(h["text"].as_str().unwrap_or_default().trim(), 400))
            })
            .collect();
        out.push((
            lane.to_owned(),
            json!({
                "title": format!("{id} · {}", r["title"].as_str().unwrap_or_default()),
                "subtitle": cpt_client::clip(report.trim(), 240).replace('\n', " "),
                "tone": tone,
                "badges": badges,
                "compartment": c,
                "actions": actions,
                "detail": { "thread": id, "status": status, "report": report, "updated": r["updated"], "history": history.join("\n") },
            }),
        ));
    }
    let last = db.query(sql("SELECT text FROM log WHERE who = 'desk' ORDER BY seq DESC LIMIT 1"), &[])?;
    Ok((out, last.first().and_then(|r| r["text"].as_str()).map(|t| format!("{c}: {}", cpt_client::clip(t, 600)))))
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
fn act(base: &cpt_client::Cpt, desks: &[Desk], req: &Value, name: &str, input: &Value) -> Result<String> {
    let mut parts = name.splitn(3, ':');
    let (verb, c, id) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next());
    let (_, folder, settings) = desks.iter().find(|(d, _, _)| d == c).ok_or_else(|| format!("no desk for {c:?}"))?;
    let s = Settings::from(settings)?;
    let client = base.clone().in_dir(folder);
    let store = client.store(EXT, &s.compartment);
    let db: &Dbs = &store;
    db.migrate(&steps())?;
    let host = Cpt(client.clone(), s.compartment.clone());
    let text = |key: &str| -> Result<String> {
        let v = input[key].as_str().map(str::trim).unwrap_or_default();
        if v.is_empty() || v.chars().count() > MAX_TEXT {
            return Err(format!("{key}: 1 to {MAX_TEXT} characters").into());
        }
        Ok(v.to_owned())
    };
    match (verb, id) {
        ("say", None) => {
            // A screen does not wait for a model: the words are queued (and shown at once),
            // the coordinator answers in a tick started now, and the answer shows in the
            // conversation (the console reads it again when cpt's record changes).
            if let Some(h) = held(&host, &desk_scopes(&s))? {
                return Err(format!("the desk is held ({h})").into());
            }
            ask(db, &s, &text("text")?)?;
            start_tick(c);
            Ok(t(req, "受け付けました。窓口が考えています。答えは会話に出ます", "Taken: the desk is thinking; its answer shows in the conversation").to_owned())
        }
        ("continue", Some(id)) => {
            let say_text = text("say")?;
            let done = apply(db, &host, &s, &Action::Continue { thread: id.to_owned(), say: say_text.clone() })?;
            match done {
                Ok(d) => {
                    log(db, BY_HAND, &format!("continued {id} from the console: {}", cpt_client::clip(&say_text, 200)))?;
                    Ok(d)
                }
                Err(e) => Err(e.into()),
            }
        }
        ("close", Some(id)) => match apply(db, &host, &s, &Action::Close { thread: id.to_owned() })? {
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
/// Start one tick of desk `c` in the background, to answer what was just queued. It lives
/// on after the panel ends (the console waits for the panel only); a tick already running
/// takes the words instead (it looks again before it ends), else the desk's loop does.
fn start_tick(c: &str) {
    let Ok(exe) = std::env::current_exe() else { return };
    // The same cpt this panel was given (`--settings <cpt>`).
    let args: Vec<String> = std::env::args().collect();
    let Some(cpt) = args.iter().position(|a| a == "--settings").and_then(|i| args.get(i + 1)) else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["--settings", cpt.as_str(), "--to", c, "tick"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let _ = cmd.spawn();
}

/// The talk actions: one per desk.
fn say_actions(desks: &[Desk], req: &Value, name: &str) -> Vec<Value> {
    desks
        .iter()
        .map(|(c, _, _)| {
            let label = if desks.len() > 1 { format!("{} {c}", t(req, "窓口に話す：", "Talk to")) } else { t(req, "窓口に話す", "Talk to the desk").to_owned() };
            program(
                name,
                &label,
                format!("say:{c}"),
                json!([{ "name": "text", "label": t(req, "頼むこと・伝えること", "Your message"), "kind": "textarea", "required": true,
                         "hint": t(req, "まとめ役が答え、仕事はスレッドに分けて次の tick で進めます", "The coordinator answers; threads run at the next tick") }]),
                None,
                "ok",
            )
        })
        .collect()
}

/// The conversation as a timeline, newest first, and the talk actions.
fn chat(base: &cpt_client::Cpt, desks: &[Desk], req: &Value, name: &str, notice: Option<String>) -> Value {
    let (events, errors) = conversation(base, desks, req);
    let hint: Vec<String> = notice.into_iter().chain(errors).collect();
    json!({
        "schema": "cpt.panel/1",
        "title": t(req, "窓口との会話", "Talking with the desk"),
        "hint": if hint.is_empty() { Value::Null } else { json!(hint.join("\n")) },
        "view": {
            "type": "timeline",
            "events": events,
            "empty": t(req, "まだ会話はありません。「窓口に話す」から始めます", "Nothing said yet: talk to the desk to start"),
        },
        "actions": say_actions(desks, req, name),
    })
}

/// What the panel shows: the threads by state, or the conversation (`panel chat`).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum View {
    Threads,
    Chat,
}

pub(crate) fn panel(base: &cpt_client::Cpt, desks: &[Desk], req: &Value, view: View) -> Value {
    let name = req["panel"].as_str().unwrap_or("desk").to_owned();
    let mut notice = None;
    if let Some(a) = req.get("action").filter(|a| !a.is_null()) {
        let n = a["name"].as_str().unwrap_or_default();
        notice = Some(match act(base, desks, req, n, &a["input"]) {
            Ok(m) => m,
            Err(e) => format!("{}{e}", t(req, "できませんでした：", "Not done: ")),
        });
    }
    if view == View::Chat {
        return chat(base, desks, req, &name, notice);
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
            Err(e) => errors.push(explain_error(req, &d.0, &e.to_string())),
        }
    }
    let stopped = by_lane[3].len() as u64;
    let actions = say_actions(desks, req, &name);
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
    fn the_conversation_names_who_spoke_and_when() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_796_866_551), "2026-12-10T01:35:51Z");
        let ja = json!({"locale": "ja"});
        assert_eq!(speaker(&ja, "person:ops"), ("あなた（ops）".to_owned(), "info"));
        // What the person typed is never read as where it was said.
        assert_eq!(speaker(&ja, "person"), ("あなた".to_owned(), "info"));
        assert_eq!(speaker(&ja, "thread:t3").0, "スレッド t3");
        assert_eq!(speaker(&json!({"locale": "en"}), "desk"), ("Desk".to_owned(), "ok"));
    }

    #[test]
    fn a_missing_state_scope_is_explained_as_the_next_form_step() {
        let error = "extension 'desk' may not keep state for 'first-co': the person lists it in [cpt] scopes in /cfg/ext/desk.toml";
        let text = explain_error(&json!({"locale": "ja"}), "first-co", error);
        assert!(text.contains("状態を持つ範囲"), "{text}");
        assert!(text.contains("保存して承認"), "{text}");
        assert!(text.contains(error), "cpt's exact reason stays: {text}");
        let english = explain_error(&json!({"locale": "en"}), "first-co", error);
        assert!(english.contains("Where it keeps state"), "{english}");
    }

    #[test]
    fn lanes_and_words_follow_the_status() {
        assert_eq!(lane_of("interrupted"), ("stopped", "bad"));
        assert_eq!(lane_of("idle"), ("idle", "ok"));
        let ja_req = json!({});
        assert_eq!(status_word(&ja_req, "interrupted"), "途中で止まった");
        assert_eq!(status_word(&json!({"locale": "en"}), "interrupted"), "interrupted");
        let a = program("desk", "x", "close:acme:t1".into(), json!([]), Some("sure?".into()), "warn");
        assert_eq!(a["kind"], "program");
        assert!(a.get("fields").is_none() && a["confirm"] == "sure?");
    }
}
