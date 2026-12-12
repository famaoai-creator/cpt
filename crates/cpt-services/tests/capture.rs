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
