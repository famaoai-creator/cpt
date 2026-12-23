//! Replay capture decisions for one event. The host selects the compartment and
//! event, authenticates the log, and checks each file before reporting its status.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, ops::Range};

/// Default maximum per-region RGB mean difference (`0.0..=1.0`) allowed before two frames
/// with similar grayscale dHash are treated as visually changed.
pub const DEFAULT_REGION_DELTA: f64 = 0.12;

/// Decode a 96-character lowercase hex string into a 4×4 RGB color grid (48 bytes).
pub fn parse_color_grid(hex: &str) -> Option<[u8; 48]> {
    if hex.len() != 96 {
        return None;
    }
    let bytes = hex.as_bytes();
    let nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let mut out = [0u8; 48];
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = nibble(bytes[i * 2])?;
        let lo = nibble(bytes[i * 2 + 1])?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

/// Largest mean RGB channel difference (`0.0..=1.0`) across all 16 cells of two 4×4 grids.
pub fn max_region_delta(a: &[u8; 48], b: &[u8; 48]) -> f64 {
    let mut max = 0.0f64;
    for cell in 0..16 {
        let i = cell * 3;
        let diff = (f64::from(a[i].abs_diff(b[i])) + f64::from(a[i + 1].abs_diff(b[i + 1])) + f64::from(a[i + 2].abs_diff(b[i + 2]))) / (3.0 * 255.0);
        if diff > max {
            max = diff;
        }
    }
    max
}

#[derive(Default)]
pub struct ScreenHistory {
    pub already_taken: bool,
    last_kept: Option<(i64, u64, Option<[u8; 48]>)>,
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
                let grid = row["color_grid"].as_str().and_then(parse_color_grid);
                history.last_kept = Some((slot, fingerprint, grid));
            }
        }
        Ok(history)
    }

    pub fn duplicate(&self, fingerprint: u64, threshold: u32) -> Option<(i64, u32)> {
        let (slot, previous, _) = self.last_kept?;
        let distance = (previous ^ fingerprint).count_ones();
        (distance <= threshold).then_some((slot, distance))
    }

    /// Compare both grayscale dHash distance and (when the previous row carried a `color_grid`
    /// and `region_threshold` is set) the worst 4×4 RGB cell difference.
    pub fn duplicate_visual(&self, fingerprint: u64, grid: &[u8; 48], dhash_threshold: u32, region_threshold: Option<f64>) -> Option<(i64, u32, Option<f64>)> {
        let (slot, previous, prev_grid) = self.last_kept?;
        let distance = (previous ^ fingerprint).count_ones();
        if distance > dhash_threshold {
            return None;
        }
        let delta = prev_grid.as_ref().map(|prev| max_region_delta(prev, grid));
        if let (Some(d), Some(limit)) = (delta, region_threshold) {
            if d >= limit {
                return None;
            }
        }
        Some((slot, distance, delta))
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

    #[test]
    fn duplicate_visual_catches_color_shifts_and_keeps_legacy_compat() {
        let mut red = [0u8; 48];
        let mut green = [0u8; 48];
        let mut slight = [0u8; 48];
        for cell in 0..16 {
            red[cell * 3] = 200;
            green[cell * 3 + 1] = 200;
            slight[cell * 3] = 205;
        }
        let hex = |g: &[u8; 48]| g.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let rows = vec![json!({"event": "capture-camera-recorded", "slot": 100, "fingerprint": "0000000000000000", "color_grid": hex(&red)})];
        let h = ScreenHistory::replay_events(&rows, 100..200, 110, "capture-camera-recorded", "capture-camera-skipped").unwrap();
        // Same dHash, huge RGB shift -> not duplicate.
        assert!(h.duplicate_visual(0, &green, 4, Some(DEFAULT_REGION_DELTA)).is_none());
        // Same dHash, tiny RGB shift -> duplicate with measured delta.
        let (slot, dist, delta) = h.duplicate_visual(0, &slight, 4, Some(DEFAULT_REGION_DELTA)).unwrap();
        assert_eq!((slot, dist), (100, 0));
        assert!(delta.unwrap() < 0.02);

        // Legacy audit row without color_grid falls back to dHash only.
        let legacy = vec![json!({"event": "capture-camera-recorded", "slot": 100, "fingerprint": "0000000000000000"})];
        let hl = ScreenHistory::replay_events(&legacy, 100..200, 110, "capture-camera-recorded", "capture-camera-skipped").unwrap();
        let (slot, dist, delta) = hl.duplicate_visual(0, &green, 4, Some(DEFAULT_REGION_DELTA)).unwrap();
        assert_eq!((slot, dist, delta), (100, 0, None));
    }
}
