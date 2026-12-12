//! Replay capture decisions for one event. The host selects the compartment and
//! event, authenticates the log, and checks each file before reporting its status.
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
        let mut history = Self::default();
        for row in rows {
            let kept = row["event"] == "capture-screen-recorded";
            if !kept && row["event"] != "capture-screen-skipped" {
                continue;
            }
            let Some(slot) = row["slot"].as_i64().filter(|s| span.contains(s)) else { continue };
            history.already_taken |= slot == target;
            if kept {
                let fingerprint = row["fingerprint"].as_str().and_then(|f| u64::from_str_radix(f, 16).ok()).ok_or("a kept screenshot has no fingerprint")?;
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
