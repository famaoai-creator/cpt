//! Replay capture decisions for one event. The host selects the compartment and
//! event, authenticates the log, and checks each file before reporting its status.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, ops::Range};

#[derive(Default)]
pub struct ScreenHistory {
    pub already_taken: bool,
    last_kept: Option<(i64, u64)>,
}

impl ScreenHistory {
    /// Log order matters even if the clock moved backwards. A skipped shot
    /// settles its slot but never becomes the reference for the next shot.
    pub fn replay(rows: &[Value], span: Range<i64>, target: i64) -> Result<Self, String> {
        Self::replay_events(rows, span, target, "capture-screen-recorded", "capture-screen-skipped")
    }

    /// Replay recorded/skipped image events for either screen or camera snapshots.
    pub fn replay_events(rows: &[Value], span: Range<i64>, target: i64, recorded_event: &str, skipped_event: &str) -> Result<Self, String> {
        let mut history = Self::default();
        for row in rows {
            let kept = row["event"] == recorded_event;
            if !kept && row["event"] != skipped_event {
                continue;
            }
            let Some(slot) = row["slot"].as_i64().filter(|s| span.contains(s)) else { continue };
            history.already_taken |= slot == target;
            if kept {
                let Some(fp_str) = row["fingerprint"].as_str() else {
                    if recorded_event == "capture-screen-recorded" {
                        return Err("a kept screenshot has no fingerprint".into());
                    }
                    // Camera frames written by `capture` (not `snapshot`) have no fingerprint; skip them as dedupe anchors.
                    continue;
                };
                let fingerprint = u64::from_str_radix(fp_str, 16).map_err(|_| "a kept image has an invalid fingerprint")?;
                history.last_kept = Some((slot, fingerprint));
            }
        }
        Ok(history)
    }

    pub fn duplicate(&self, fingerprint: u64, threshold: u32) -> Option<(i64, u32)> {
        let (slot, previous) = self.last_kept?;
        let distance = (previous ^ fingerprint).count_ones();
        (distance <= threshold).then_some((slot, distance))
    }
}

#[derive(Default)]
pub struct Evidence {
    artifacts: BTreeMap<(i64, &'static str, &'static str), Value>,
    screens_skipped: u64,
    cameras_skipped: u64,
    finished: Option<i64>,
}

impl Evidence {
    /// Only the last in-span done matters. A window-only query still observes
    /// the end of the event but does not count skipped screenshots.
    pub fn observe(&mut self, row: &Value, span: Range<i64>, window_only: bool) {
        match row["event"].as_str() {
            Some("capture-audio-done") => {
                if let Some(at) = row["finished_unix"].as_i64().filter(|at| span.contains(at)) {
                    self.finished = Some(at);
                }
            }
            Some("capture-screen-skipped") if !window_only && row["slot"].as_i64().is_some_and(|s| span.contains(&s)) => self.screens_skipped += 1,
            Some("capture-camera-skipped") if !window_only && row["slot"].as_i64().is_some_and(|s| span.contains(&s)) => self.cameras_skipped += 1,
            _ => {}
        }
    }

    pub fn finished(&self) -> Option<i64> {
        self.finished
    }

    /// The last status for each track wins, including missing or changed.
    pub fn add(&mut self, slot: i64, kind: &'static str, track: &'static str, artifact: Value) {
        self.artifacts.insert((slot, kind, track), artifact);
    }

    pub fn screens(&self) -> Value {
        let kept = self.artifacts.keys().filter(|(_, kind, _)| *kind == "screen").count();
        serde_json::json!({"kept":kept, "skipped":self.screens_skipped})
    }

    pub fn cameras(&self) -> Value {
        let kept = self.artifacts.keys().filter(|(_, kind, _)| *kind == "camera").count();
        serde_json::json!({"kept":kept, "skipped":self.cameras_skipped})
    }

    /// A verified stereo file or two verified separate tracks cover a slot.
    /// A stop alone does not shorten the event. Only an in-span done does.
    pub fn missing_audio_slots(&self, span: Range<i64>, segment: std::num::NonZeroU32) -> Vec<i64> {
        let verified = |slot, track| self.artifacts.get(&(slot, "audio", track)).is_some_and(|item| item["status"] == "verified");
        let end = self.finished.filter(|at| span.contains(at)).unwrap_or(span.end);
        (span.start..end)
            .step_by(segment.get() as usize)
            .filter(|slot| !verified(*slot, "") && !(verified(*slot, "mic") && verified(*slot, "loopback")))
            .collect()
    }

    pub fn into_artifacts(self) -> Vec<Value> {
        self.artifacts.into_values().collect()
    }
}

/// A device chosen by its UID or its exact label, as kept for an event.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Selector {
    pub uid: Option<String>,
    pub label: Option<String>,
}

impl Selector {
    /// `uid:…` or `label:…`, as the device list shows them.
    pub fn parse(value: &str) -> Result<Selector, String> {
        Self::parse_for("audio device", value)
    }

    /// `uid:…` or `label:…`, naming the device kind in validation errors.
    pub fn parse_for(kind: &str, value: &str) -> Result<Selector, String> {
        let (prefix, text) = value.split_once(':').ok_or("use uid:… or label:… from the device list")?;
        if text.is_empty() || text.len() > 1024 || text.chars().any(char::is_control) {
            return Err(format!("invalid {kind} selector"));
        }
        match prefix {
            "uid" => Ok(Selector { uid: Some(text.into()), label: None }),
            "label" => Ok(Selector { uid: None, label: Some(text.into()) }),
            _ => Err("use uid:… or label:… from the device list".into()),
        }
    }

    /// The words that select a device of this UID (or, without one, this label).
    pub fn text(uid: Option<&str>, label: &str) -> String {
        uid.map_or_else(|| format!("label:{label}"), |uid| format!("uid:{uid}"))
    }

    /// The position in `devices` (each its UID and label) of the one device this selects.
    pub fn select<'a>(&self, devices: impl IntoIterator<Item = (Option<&'a str>, &'a str)>) -> Result<usize, String> {
        self.select_for("audio input", devices)
    }

    /// Same as [`Selector::select`], naming `kind` (e.g. `"camera"` or `"audio input"`) in errors.
    pub fn select_for<'a>(&self, kind: &str, devices: impl IntoIterator<Item = (Option<&'a str>, &'a str)>) -> Result<usize, String> {
        if self.uid.is_none() && self.label.is_none() {
            return Err(format!("select each {kind} by UID or exact label"));
        }
        let mut matches = devices
            .into_iter()
            .enumerate()
            .filter(|(_, (uid, label))| self.uid.as_deref().is_none_or(|want| *uid == Some(want)) && self.label.as_deref().is_none_or(|want| *label == want));
        let (position, _) = matches.next().ok_or_else(|| format!("configured {kind} is absent"))?;
        if matches.next().is_some() {
            return Err(format!("configured {kind} is ambiguous; specify its UID"));
        }
        Ok(position)
    }
}

/// The granted window `[start, end)` when `now` is in it.
pub fn event_window(start: i64, end: i64, now: i64) -> Result<(i64, i64), String> {
    if !(start..end).contains(&now) {
        return Err("the recording grant is outside its approved time window".into());
    }
    Ok((start, end))
}

/// The slot of `seconds` of the granted window `[start, end)` that `now` is in, cut at the
/// window's end.
pub fn slot_window(start: i64, end: i64, seconds: u32, now: i64) -> Result<(i64, i64), String> {
    event_window(start, end, now)?;
    let slot = start + (now - start) / i64::from(seconds) * i64::from(seconds);
    Ok((slot, end.min(slot.saturating_add(i64::from(seconds)))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn camera_selector_names_camera_in_errors() {
        assert_eq!(Selector::parse_for("camera", "uid:").unwrap_err(), "invalid camera selector");
        let sel = Selector::parse_for("camera", "label:FaceTime").unwrap();
        assert_eq!(sel.select_for("camera", [(None, "Other")]).unwrap_err(), "configured camera is absent");
        assert_eq!(
            sel.select_for("camera", [(Some("1"), "FaceTime"), (Some("2"), "FaceTime")]).unwrap_err(),
            "configured camera is ambiguous; specify its UID"
        );
        assert_eq!(sel.select_for("camera", [(Some("1"), "FaceTime")]).unwrap(), 0);
        assert_eq!(
            Selector { uid: None, label: None }.select_for("camera", [(Some("1"), "FaceTime")]).unwrap_err(),
            "select each camera by UID or exact label"
        );
    }

    #[test]
    fn image_history_tracks_camera_snapshots_and_skips() {
        let rows = vec![
            json!({"event": "capture-camera-recorded", "slot": 100, "path": "a.jpg"}),
            json!({"event": "capture-camera-recorded", "slot": 110, "fingerprint": "000000000000000f"}),
            json!({"event": "capture-camera-skipped", "slot": 120}),
        ];
        let h = ScreenHistory::replay_events(&rows, 100..200, 120, "capture-camera-recorded", "capture-camera-skipped").unwrap();
        assert!(h.already_taken);
        assert_eq!(h.duplicate(0x0000_0000_0000_000e, 2), Some((110, 1)));
        assert_eq!(h.duplicate(0xffff_0000_0000_0000, 2), None);
        let mut ev = Evidence::default();
        ev.observe(&rows[2], 100..200, false);
        ev.add(110, "camera", "", json!({"status": "verified"}));
        assert_eq!(ev.cameras(), json!({"kept": 1, "skipped": 1}));
    }
}
