use cpt_services::{
    act::Fate,
    dialog, intake,
    queue::{State, Store},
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
    let wait = |carries| ("b".to_string(), "accept".into(), "work:b:w1".into(), "Review".into(), vec![], carries);
    let keep = HashMap::from([("b".to_string(), 10)]);
    store.sync(vec![wait(false)], &keep, 1);
    store.sync(vec![wait(true), wait(false)], &keep, 2);
    assert_eq!(store.questions.len(), 2);
    assert_eq!(store.questions[1].id, "q2");
    assert!(store.questions[1].carries);
    store.sync(vec![], &keep, 3);
    store.sync(vec![], &keep, 12);
    assert_eq!(store.questions[1].state, State::Closed);
    store.sync(vec![], &keep, 13);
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
