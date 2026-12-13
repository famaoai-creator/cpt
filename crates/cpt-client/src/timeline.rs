//! Common clock for sampled tracks. Always convert absolute positions, never
//! sum rounded packet lengths. A reset fences delayed output after interruption.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub generation: u64,
    pub pts_us: u64,
}

impl Stamp {
    pub fn at(generation: u64, index: u64, rate: std::num::NonZeroU32) -> Self {
        let pts = u128::from(index) * 1_000_000 / u128::from(rate.get());
        Self { generation, pts_us: pts.min(u128::from(u64::MAX)) as u64 }
    }

    /// Last cue due at the playhead. Drop earlier generations and superseded
    /// cues. Keep only future cues in the caller's bounded, ordered queue.
    pub fn take_due<T>(self, cues: &mut std::collections::VecDeque<(Stamp, T)>) -> Option<T> {
        let mut due = None;
        while let Some((stamp, _)) = cues.front() {
            if stamp.generation > self.generation || (stamp.generation == self.generation && stamp.pts_us > self.pts_us) {
                break;
            }
            let (stamp, cue) = cues.pop_front()?;
            if stamp.generation == self.generation {
                due = Some(cue);
            }
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audio_playhead_drives_video_and_interrupts_old_cues() {
        let at = |generation, index, rate| Stamp::at(generation, index, std::num::NonZeroU32::new(rate).unwrap());
        for second in [1, 301, 43200] {
            assert_eq!(at(0, second * 15, 15), at(0, second * 16000, crate::pcm::SAMPLE_RATE));
        }
        let mut cues = [(at(0, 0, 15), "idle"), (at(0, 1, 15), "open"), (at(0, 2, 15), "old"), (at(1, 0, 15), "reset")].into();
        assert_eq!(at(0, 1600, 16000).take_due(&mut cues), Some("open"));
        assert_eq!(at(1, 0, 16000).take_due(&mut cues), Some("reset"));
        assert!(cues.is_empty());
    }
}
