use cpt_services::loops::{Record, Stall, Watch, WATCH_LATE_AFTER};
use serde_json::json;

#[test]
fn old_records_keep_installation_and_success_across_failed_runs() {
    let mut record: Record = serde_json::from_value(json!({"installed_at":1,"ok_at":2,"skipped":"held"})).unwrap();
    record.start(3);
    assert_eq!(record.skipped, None);
    record.finish(4, Err("cannot start".into()));
    assert_eq!((record.exit, record.error.as_deref()), (None, Some("cannot start")));
    record.start(5);
    record.finish(6, Ok(3));
    assert_eq!((record.installed_at, record.ok_at, record.runs, record.failures), (Some(1), Some(2), 2, 2));
    assert_eq!(record.stall(60, 180, 0, 600), Some(Stall::Failures));
    let subject = |r: &Record| r.notice("x", "acme", |_| unreachable!()).0;
    assert_eq!(subject(&record), "loop:x:2:2");
    record.finish(7, Ok(4));
    assert_eq!(subject(&record), "loop:x:2:2");
    record.finish(8, Ok(0));
    assert_eq!((record.ok_at, record.failures, record.error.as_deref()), (Some(8), 0, None));
    assert_eq!(record.stall(60, 180, 0, 8), None);
    assert!(serde_json::to_value(record).unwrap().get("log").is_none());
}

#[test]
fn stalled_reasons_respect_strict_deadlines_and_clock_rollback() {
    let mut r = Record { installed_at: Some(1), ..Record::default() };
    assert_eq!(r.stall(300, 900, 0, 661), None);
    assert_eq!(r.stall(300, 900, 0, 662), Some(Stall::NeverStarted(661)));
    r.start(200);
    assert_eq!(r.stall(300, 900, 0, 1100), Some(Stall::SinceInstall(1099)));
    assert_eq!(r.stall(300, 900, 0, 1101), Some(Stall::Running(901)));
    r.finish(1102, Ok(0));
    assert_eq!(r.stall(300, 900, 0, 2003), Some(Stall::SinceSuccess(901)));
    assert_eq!(r.stall(300, 900, 0, i64::MIN), None);
}

#[test]
fn watch_deadline_uses_last_run_then_installation() {
    let mut w = Watch::default();
    assert!(w.warning(1).unwrap().contains("watch is not"));
    w.installed_at = Some(1);
    assert_eq!(w.warning(1 + WATCH_LATE_AFTER), None);
    assert!(w.warning(2 + WATCH_LATE_AFTER).is_some());
    w.last_at = Some(2);
    assert_eq!(w.warning(2 + WATCH_LATE_AFTER), None);
}

#[test]
fn an_interrupted_run_is_neither_a_failure_nor_a_success() {
    let mut r = Record { installed_at: Some(1), ..Record::default() };
    r.start(9);
    r.finish(10, Err("exit 1".into()));
    r.start(19);
    r.interrupted(20);
    // The streak stands at one: a Ctrl-C does not make a second failure in a row.
    assert_eq!(r.failures, 1);
    assert_eq!(r.runs, 2);
    assert_eq!(r.ok_at, None);
    assert_eq!(r.error.as_deref(), Some(cpt_services::loops::INTERRUPTED));
    assert_ne!(r.stall(100, 1000, 0, 30), Some(Stall::Failures));
    // Never succeeding, it still stalls once stall_after has passed.
    assert_eq!(r.stall(100, 1000, 0, 2000), Some(Stall::SinceInstall(1999)));
    // A success after it ends the streak as usual.
    r.finish(30, Ok(0));
    assert_eq!((r.failures, r.ok_at), (0, Some(30)));
}
