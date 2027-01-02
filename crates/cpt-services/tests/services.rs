use cpt_services::{
    act::Fate,
    dialog, intake,
    queue::{Said, State, Store, Terminal},
};
use serde_json::json;
use std::collections::HashMap;

#[test]
fn sync_preserves_dialogs_first_match_and_retention_boundary() {
    let mut store: Store<String> = serde_json::from_value(json!({"next":2,"questions":[{
        "id":"q1","compartment":"b","kind":"answer","decision":"answer","subject":"dialog:t:ref",
        "title":"Where?","created":0,"from":"ext:notes","state":"open"
    }]}))
    .unwrap();
    let wait = |carries| ("b".to_string(), "accept".into(), "work:b:w1".into(), Said::new("Review", carries), vec![], carries, "v1".into());
    let keep = HashMap::from([("b".to_string(), 10)]);
    store.sync("t", vec![wait(true)], &keep, 1);
    store.sync("t", vec![wait(true), wait(false)], &keep, 2);
    assert_eq!(store.questions.len(), 2);
    assert_eq!(store.questions[1].id, "q2");
    assert!(store.questions[1].carries);
    store.sync("t", vec![], &keep, 3);
    store.sync("t", vec![], &keep, 12);
    assert_eq!(store.questions[1].state, State::Closed);
    store.sync("t", vec![], &keep, 13);
    assert_eq!(store.questions.len(), 1);
    assert!(dialog::in_tree("t", &store.questions[0]));
    assert!(!dialog::in_tree("other", &store.questions[0]));
    assert_eq!(dialog::view(&store.questions[0])["status"], "queued");
    assert_eq!(store.next_id(), "q3");
}

#[test]
fn dialog_distinguishes_free_text_from_a_choice() {
    assert!(dialog::options_of("choose", &["Yes".into(), " yes ".into()]).is_err());
    assert!(dialog::options_of("text", &["approved".into()]).is_err());
    assert_eq!(dialog::options_of("confirm", &[]).unwrap(), ["yes", "no"]);
}

#[test]
fn ambiguous_routes_stay_local_and_display_names_do_not_route() {
    let route = |to, domain: &str| intake::Route { to, field: "from".into(), domains: vec![domain.into()], any: vec![] };
    let routes = [route("a", "example.org"), route("b", "sub.example.org")];
    let (items, missing) = intake::items_of(&json!({"items":[{"id":7,"from":"x@example.org <x@other.org>"},{"from":"unknown"}]}), "items", "id").unwrap();
    assert_eq!(missing, 1);
    assert_eq!(intake::route_of(&routes, &items[0].1), Ok(None));
    assert_eq!(intake::route_of(&routes, &json!({"from":"x@sub.example.org"})), Err(vec!["a", "b"]));
}

#[test]
fn inline_execution_requires_timeout_and_ended_launch() {
    let mut fate: Fate = serde_json::from_value(json!({"status":"executing","at":0,"inline":true})).unwrap();
    assert!(!fate.left(1500, Some("r"), |_| panic!("too early to read launch")));
    assert!(!fate.left(1501, Some("r"), |_| false));
    assert!(fate.left(1501, Some("r"), |run| run == "r"));
    fate.settled = Some(cpt_services::act::Settled { made: true, by: "owner".into(), at: 1502 });
    assert!(!fate.left(1503, Some("r"), |_| true));
}

#[test]
fn a_call_is_left_behind_only_after_the_time_recorded_with_it() {
    let of = |within: u64| -> Fate { serde_json::from_value(json!({"status":"executing","at":0,"answer_within":within})).unwrap() };
    // 600 for initialize, its own time for the answer, 300 of room.
    for (within, over) in [(1, 901), (600, 1500), (1500, 2400), (7200, 8100)] {
        assert!(!of(within).left(over, None, |_| true), "{within}: may still be under way");
        assert!(of(within).left(over + 1, None, |_| true), "{within}");
    }
    // A number nobody could have declared does not keep a write from ever being told.
    assert!(of(u64::MAX).left(8101, None, |_| true));
}

#[test]
fn sync_reissues_changed_decisions_and_never_adopts_an_unbound_legacy_id() {
    let mut store: Store<String> = serde_json::from_value(json!({"next":2,"questions":[{
        "id":"q1","compartment":"b","kind":"decide","decision":"accept","subject":"work:b:w1",
        "title":"old","created":0,"from":"cpt","state":"open"
    }]}))
    .unwrap();
    let wait = |version: &str, carries| ("b".to_string(), "accept".into(), "work:b:w1".into(), Said::new("Review", carries), vec![], carries, version.into());
    let keep = HashMap::new();
    for (n, (tree, version, carries)) in [("A", "v1", false), ("B", "v1", false), ("A", "v2", false), ("A", "v2", true)].into_iter().enumerate() {
        store.sync(tree, vec![wait(version, carries)], &keep, n as i64);
    }
    let open = |tree: &str| store.questions.iter().filter(|q| q.in_tree(tree) && q.state == State::Open).map(|q| q.id.clone()).collect::<Vec<_>>();
    assert_eq!(open("A"), ["q5"]);
    assert_eq!(open("B"), ["q3"]);
}

#[test]
fn decision_questions_preserve_subjects_choices_and_visibility() {
    use cpt_services::queue::{AgendaAction, Decision::*, ReplyScope::*};
    let message = format!("{}\nlast line", "あ".repeat(640));
    let questions = [
        Work { id: "w1", goal: "Review".into(), ended: None },
        Send { id: "s1", channel: "mail", to: "c", thread: Some("thread"), text: &message, carries: true },
        Act {
            id: "a1",
            effect: "reversible".into(),
            action: "conn:post".into(),
            matter: Some("m1"),
            flags: vec!["pii".into()],
            waits: "",
            args: "{}".into(),
            carries: true,
        },
        Filter { sha256: "1234567890abcdef", stage: "intake", findings: vec![("card", "scan", "check")] },
        Promote { note: "note", why: "why", by: "by", version_known: false },
        Proposal { id: "p1", decision: "ext", title: "grant".into() },
        Agenda { id: "ev", action: AgendaAction::Change, source: "cal", title: "Meet", start: "10", end: Some("11") },
        Dispatch { item: "b/i", proposed: "c", triage: Some("reason"), destinations: vec!["c", "d"] },
    ];
    let mut store = Store::<String>::default();
    store.sync("tree", questions.into_iter().map(|q| q.waiting("b".to_owned(), "v1".into())).collect(), &HashMap::new(), 1);
    let expected = [
        ("accept", "work:b:w1", "accept rework reject", Ordinary),
        ("send", "send:b:s1", "send withdraw", Hidden),
        ("act", "act:b:a1", "deliver withdraw", Hidden),
        ("filter", "filter:b:1234567890abcdef", "pass keep", PersonOnly),
        ("promote", "promote:b:note", "keep", Ordinary),
        ("ext", "proposal:p1", "apply reject", PersonOnly),
        ("agenda", "agenda:b:ev", "accept decline", Ordinary),
        ("dispatch", "dispatch:b/i", "c d keep", Ordinary),
    ];
    let qs = &store.questions;
    assert_eq!(qs.len(), expected.len());
    for (q, (decision, subject, options, scope)) in qs.iter().zip(expected) {
        assert_eq!(q.decision, decision);
        assert_eq!(q.subject, subject);
        assert_eq!(q.options.join(" "), options);
        assert_eq!(q.reply_scope(), scope);
        assert_eq!(q.target_sha256.as_deref(), Some("v1"));
    }
    let shown = |q: &cpt_services::queue::Question<String>| q.title.at_terminal(Terminal::person()).to_owned();
    assert_eq!(shown(&qs[1]), format!("send s1 on mail to c (thread thread):\n{message}"));
    assert_eq!(qs[1].title.own(), None, "an envelope that carries is carried text");
    assert!(!qs[1].channel_text(true).contains("last line"));
    assert_eq!(shown(&qs[2]), "write a1 (reversible) as conn:post for matter m1 — a filter flagged: pii:\n{}");
    assert_eq!(qs[6].title.own(), Some("change on b's agenda (from cal): Meet — 10 – 11"));
}

#[test]
fn a_redelivery_replaces_the_question_even_when_its_preview_is_unchanged() {
    use cpt_services::queue::Decision;
    let mut store = Store::<String>::default();
    for version in ["v1", "v1", "v2"] {
        let pending = Decision::Work { id: "w", goal: "Review".into(), ended: None }.waiting("b".to_owned(), version.into());
        store.sync("tree", vec![pending], &HashMap::new(), 1);
    }
    assert_eq!(store.questions.len(), 2);
    assert_eq!(store.questions[0].state, State::Closed);
    assert_eq!(store.questions[1].state, State::Open);
    assert_eq!(store.questions[1].id, "q2");
    assert_eq!(store.questions[1].target_sha256.as_deref(), Some("v2"));
}

#[test]
fn the_question_about_a_delivered_work_says_that_its_matter_ended() {
    use cpt_services::queue::Decision;
    let ask = |ended| Decision::Work { id: "w", goal: "Review".into(), ended }.waiting("b".to_owned(), "v1".into());
    let mut store = Store::<String>::default();
    store.sync("tree", vec![ask(Some("its matter m1 was abandoned"))], &HashMap::new(), 1);
    assert_eq!(store.questions[0].title.own(), Some("work w: Review — its matter m1 was abandoned: nobody waits for it"));
    assert_eq!(store.questions[0].options.join(" "), "accept rework reject");
    let mut store = Store::<String>::default();
    store.sync("tree", vec![ask(None)], &HashMap::new(), 1);
    assert_eq!(store.questions[0].title.own(), Some("work w: Review"), "a work of a matter under way is asked about as before");
}

#[test]
fn an_answer_is_taken_only_while_open_from_where_the_question_allows_and_with_one_of_its_words() {
    use cpt_services::queue::{Kind, Question, Refused};
    let question = |kind: &str, from: &str, options: &[&str]| -> Question<String> {
        serde_json::from_value(json!({"id":"q-1","compartment":"b","kind":kind,"decision":"accept","subject":"work:b:w1",
            "title":"t","options":options,"created":0,"from":from,"state":"open"}))
        .unwrap()
    };
    let decide = question("decide", "cpt", &["accept", "rework"]);
    assert_eq!(decide.kind, Kind::Decide);
    assert_eq!(decide.answer_gate("  ACCEPT ", " looks good", "terminal"), Ok(("accept".into(), " looks good".into())));
    assert_eq!(decide.answer_gate("maybe", "", "terminal"), Err(Refused::NotAnOption));
    assert_eq!(Refused::NotAnOption.message(&decide), "q-1 is answered with one of: accept, rework");
    let asked = question("answer", "run:r1", &["yes", "no"]);
    assert_eq!(asked.answer_gate("Perhaps", "later ", "b/slack"), Ok((String::new(), "Perhaps later".into())));
    assert_eq!(asked.answer_gate("", " as is ", "terminal"), Ok((String::new(), " as is ".into())));
    let dialog = question("answer", "ext:x", &["a", "b"]);
    assert_eq!(dialog.answer_gate("B", "", "terminal"), Ok(("b".into(), String::new())));
    let mut closed = decide.clone();
    closed.state = State::Closed;
    assert_eq!(closed.answer_gate("accept", "", "terminal"), Err(Refused::Closed(State::Closed)));
    assert_eq!(Refused::Closed(State::Closed).message(&closed), "q-1 is closed, not open");
    let mut carries = decide.clone();
    carries.carries = true;
    carries.person_only = true;
    assert_eq!(carries.answer_gate("accept", "", "b/slack"), Err(Refused::Hidden), "another compartment's information comes first");
    assert!(carries.answer_gate("accept", "", "terminal").is_ok());
    carries.carries = false;
    assert_eq!(carries.answer_gate("accept", "", "b/slack"), Err(Refused::PersonOnly));
    assert_eq!(Refused::PersonOnly.message(&carries), "q-1 is the person's to answer: at the terminal (cpt queue answer q-1 <word>)");
    // Cpt's own decision is no rule's to answer here, nor a session's that decides an issue.
    assert_eq!(carries.answer_gate("accept", "", "rule:checker"), Err(Refused::PersonOnly));
    let mut reserved = dialog.clone();
    reserved.person_only = true;
    assert!(reserved.reserved() && reserved.answer_candidate() && !reserved.remote_reply());
    assert!(reserved.answer_gate("b", "", "rule:checker").is_ok());
    for via in ["b/slack", "ext:web", "rule/slack"] {
        assert_eq!(reserved.answer_gate("b", "", via), Err(Refused::PersonOnly), "{via}");
    }
    reserved.decides = Some(cpt_services::queue::Decides { case: "c".into(), issue: "i".into(), replaces: None, recorded: None, not_decided: None });
    for person_only in [true, false] {
        reserved.person_only = person_only;
        assert!(!reserved.answer_candidate() && !reserved.remote_reply() && reserved.answer_gate("b", "", "rule:checker").is_err());
        assert!(reserved.answer_gate("b", "", "terminal").is_ok());
    }
    assert!(Refused::Hidden.message(&carries).starts_with("q-1 is about another compartment's information: answer it at the terminal"));
}

#[test]
fn a_calls_outcome_is_ok_error_or_unknown() {
    use cpt_services::act::outcome_of;
    assert_eq!(outcome_of::<()>(&Ok(json!({ "result": { "isError": false } }))), "ok");
    assert_eq!(outcome_of::<()>(&Ok(json!({ "result": { "isError": true } }))), "error");
    assert_eq!(outcome_of::<()>(&Ok(json!({ "error": null }))), "error");
    assert_eq!(outcome_of(&Err::<serde_json::Value, _>(())), "unknown");
}

#[test]
fn a_duration_is_said_with_its_two_largest_units() {
    use cpt_services::intake::duration_words;
    for (secs, said) in
        [(-5, "0s"), (0, "0s"), (45, "45s"), (300, "5m"), (301, "5m1s"), (10_800, "3h"), (106_708, "29h38m"), (172_800, "2d"), (273_600, "3d4h")]
    {
        assert_eq!(duration_words(secs), said, "{secs}");
    }
}

#[test]
fn a_proposed_change_shows_each_setting_with_its_table() {
    use cpt_services::proposal::{changes, shown_in_full, MAX_SHOWN};
    let before = "[role.writer]\nshell = false\n[role.reader]\nshell = false\n";
    let after = "# note\n[role.writer]\nshell = true\n[role.reader]\nshell = false\n";
    assert_eq!(changes(before, after), ["- [role.writer] shell = false", "+ [role.writer] shell = true"]);
    assert!(shown_in_full(MAX_SHOWN).is_ok() && shown_in_full(MAX_SHOWN + 1).is_err());
}
