use cpt_services::capture::{Evidence, ScreenHistory};
use serde_json::json;
use std::num::NonZeroU32;

#[test]
fn skipped_slots_are_decided_but_only_saved_images_set_the_reference() {
    let rows = [
        json!({"event":"capture-screen-recorded","slot":18,"fingerprint":"ff"}),
        json!({"event":"capture-screen-recorded","slot":10,"fingerprint":"03"}),
        json!({"event":"capture-screen-skipped","slot":12,"fingerprint":"00"}),
        json!({"event":"capture-screen-recorded","slot":20}),
    ];
    let history = ScreenHistory::replay(&rows, 10..20, 12).unwrap();
    assert!(history.already_taken);
    assert_eq!(history.duplicate(0, 2), Some((10, 2)));
    assert_eq!(history.duplicate(0, 1), None);
    assert!(!ScreenHistory::replay(&rows, 10..20, 15).unwrap().already_taken);
    // Even a settled target cannot hide a malformed later record.
    assert!(ScreenHistory::replay(&rows, 10..21, 12).is_err());
}

#[test]
fn only_verified_stereo_or_both_verified_tracks_cover_each_slot() {
    let step = NonZeroU32::new(5).unwrap();
    for mask in 0..8 {
        let mut evidence = Evidence::default();
        for (bit, track) in [(1, ""), (2, "mic"), (4, "loopback")] {
            evidence.add(10, "audio", track, json!({"status":"verified"}));
            if mask & bit == 0 {
                evidence.add(10, "audio", track, json!({"status":"changed"}));
            }
        }
        evidence.add(15, "screen", "", json!({"status":"verified"}));
        let expected = if matches!(mask, 0 | 2 | 4) { vec![10, 15] } else { vec![15] };
        assert_eq!(evidence.missing_audio_slots(10..20, step), expected, "mask {mask}");
    }
}

#[test]
fn done_limits_missing_slots_and_window_queries_exclude_skipped_screens() {
    for window_only in [false, true] {
        let mut evidence = Evidence::default();
        for at in [10, 16, 9, 25] {
            evidence.observe(&json!({"event":"capture-audio-done","finished_unix":at}), 10..25, window_only);
            evidence.observe(&json!({"event":"capture-screen-skipped","slot":at}), 10..25, window_only);
        }
        assert_eq!(evidence.finished(), Some(16));
        assert_eq!(evidence.missing_audio_slots(10..25, NonZeroU32::new(5).unwrap()), [10, 15]);
        assert_eq!(evidence.screens(), json!({"kept":0,"skipped":if window_only {0} else {2}}));
    }
}

#[test]
fn a_selector_is_a_uid_or_an_exact_label_and_selects_one_device() {
    use cpt_services::capture::Selector;
    let parsed = |t: &str| Selector::parse(t).map(|s| (s.uid, s.label));
    assert_eq!(parsed("uid:bus"), Ok((Some("bus".into()), None)));
    assert_eq!(parsed("label:BlackHole 2ch:x"), Ok((None, Some("BlackHole 2ch:x".into()))));
    assert_eq!(parsed("name:bus"), Err("use uid:… or label:… from the device list".into()));
    assert_eq!(parsed("uid:"), Err("invalid audio device selector".into()));
    assert_eq!(parsed("label:a\tb"), Err("invalid audio device selector".into()));
    assert_eq!(parsed(&format!("uid:{}", "x".repeat(1025))), Err("invalid audio device selector".into()));
    assert_eq!((Selector::text(Some("m"), "Mic"), Selector::text(None, "Loop")), ("uid:m".into(), "label:Loop".into()));
    let devices = [(Some("m"), "Mic"), (None, "Mic"), (None, "Loop")];
    let pick = |uid: Option<&str>, label: Option<&str>| Selector { uid: uid.map(Into::into), label: label.map(Into::into) }.select(devices);
    assert_eq!(pick(Some("m"), Some("Mic")), Ok(0));
    assert_eq!(pick(None, Some("Loop")), Ok(2));
    assert_eq!(pick(None, Some("Mic")), Err("configured audio input is ambiguous; specify its UID".into()));
    assert_eq!(pick(Some("x"), None), Err("configured audio input is absent".into()));
    assert_eq!(pick(None, None), Err("select each audio input by UID or exact label".into()));
}

#[test]
fn a_slot_is_cut_at_the_end_of_its_granted_window() {
    use cpt_services::capture::{event_window, slot_window};
    assert!(slot_window(100, 155, 30, 99).is_err());
    assert_eq!(slot_window(100, 155, 30, 100), Ok((100, 130)));
    assert_eq!(slot_window(100, 155, 30, 140), Ok((130, 155)));
    assert_eq!(slot_window(100, 155, 30, 155), Err("the recording grant is outside its approved time window".into()));
    assert_eq!(event_window(100, 155, 154), Ok((100, 155)));
    assert!(event_window(100, 155, 155).is_err());
}
