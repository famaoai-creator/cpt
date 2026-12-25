//! One event clock and publication policy for both video sources.
use super::*;
use crate::seam::{
    media::{CaptureDevices, THREAD_WAIT},
    video::{Encoder, Source, FINISH_WAIT, PUSH_TIMEOUT},
};
use cpt_client::timeline::Stamp;
use std::{num::NonZeroU32, time::Instant};

const FINALIZE_MARGIN: Duration = Duration::from_secs(3);

/// Once a stop (or a signal, which is one) is seen, the camera is killed at once and the
/// encoder at work is let finish: a push under way (at most [`PUSH_TIMEOUT`]), then its end
/// ([`FINISH_WAIT`]) and its two threads ([`THREAD_WAIT`] each), then the file is published
/// and the end recorded. That fits, with a margin for the publishing and the rows, within
/// [`crate::runtime::STOP_GRACE`], the time a `cpt loop run` gives a program it asked to end,
/// so a recording stopped from outside keeps its file. Under `cpt ask` (2 s,
/// [`crate::interrupt::INTERRUPT_GRACE`]) it does not fit, and the last segment can be lost.
const _: () = assert!(
    PUSH_TIMEOUT.as_millis() + FINISH_WAIT.as_millis() + 2 * THREAD_WAIT.as_millis() + STOP_MARGIN.as_millis() <= crate::runtime::STOP_GRACE.as_millis()
);
/// What [`STOP_GRACE`](crate::runtime::STOP_GRACE) keeps, after the encoder's waits, for
/// publishing the file and recording the end.
const STOP_MARGIN: Duration = Duration::from_secs(2);

pub(super) struct Recording<'a> {
    pub place: &'a work::Place,
    pub grant: &'a Grant,
    pub settings: &'a Settings,
    pub registration: &'a str,
    pub devices: &'a CaptureDevices,
    pub window: Option<(&'a WindowTarget, crate::seam::Backend)>,
    pub camera: Option<&'a Selector>,
    pub tool: &'a str,
}
impl Recording<'_> {
    pub fn record(
        &self,
        seconds: Option<u32>,
        check: &dyn Fn() -> Result<(), String>,
        stop: &dyn Fn() -> Result<bool, String>,
    ) -> Result<Value, crate::CptError> {
        let event = &self.grant.event;
        let folder = output_directory(self.place, &self.settings.output)?;
        let (kind, fps) = if self.window.is_some() { ("window", 5) } else { ("camera", self.settings.effective_video_fps()) };
        let preset = self.settings.video_preset.as_str();
        let artifact = if self.window.is_some() { Artifact::WindowVideo } else { Artifact::CameraVideo };
        let rate = NonZeroU32::new(fps).ok_or("fps must be non-zero")?;
        let segment_frames = u64::from(self.settings.segment_seconds) * u64::from(fps);
        let position = |index| Stamp::at(0, index, rate).pts_us;
        let inventory;
        let camera = if self.window.is_none() {
            let selector = self.camera.ok_or("select the camera for this event first")?;
            inventory = self.devices.devices(true)?;
            Some(select_camera(&inventory, selector)?)
        } else {
            None
        };
        check()?;
        if stop()? {
            return Err("recording stopped".into());
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?;
        let budget = Duration::from_secs(self.grant.end_unix as u64).saturating_sub(now).saturating_sub(FINALIZE_MARGIN);
        let duration = seconds.map_or(budget, |s| budget.min(Duration::from_secs(s.into())));
        if duration < Duration::from_secs(1) {
            return Err("video grant is ending".into());
        }
        let began = Instant::now();
        let deadline = began + duration;
        let grant_limited = seconds.is_none_or(|s| Duration::from_secs(s.into()) > budget);
        let mut row = json!({"tool":self.tool,"access":"capture","event":format!("capture-{kind}-video-start"),"event_id":event,
            "compartment":self.place.compartment,"registration_sha256":self.registration,"expires":self.grant.end_unix,"fps":fps,"video_preset":preset});
        audit::append(&self.place.root, &row)?;
        let awake = match &self.settings.keep_awake {
            Some(program) => {
                let (on, status) = match self.devices.keep_awake(program) {
                    Ok(Some(guard)) => (Some(guard), "on"),
                    Ok(None) => (None, "unavailable"),
                    Err(_) => (None, "failed"),
                };
                audit::append(
                    &self.place.root,
                    &json!({"tool":self.tool,"access":"capture","event":format!("capture-{kind}-keep-awake"),"event_id":event,
                    "compartment":self.place.compartment,"on":on.is_some(),"status":status}),
                )?;
                on
            }
            None => None,
        };
        let mut saved = 0u64;
        let mut count = 0u64;
        let mut repeated_total = 0u64;
        let result = (|| -> Result<Value, crate::CptError> {
            let mut encoder = Some(Encoder::start(self.devices, kind, preset, fps)?);
            check()?;
            if stop()? || Instant::now() >= deadline {
                return Err("video stopped before opening the source".into());
            }
            let source = match (&self.window, camera) {
                (Some((w, backend)), _) => Source::window(backend.clone(), w.app.clone(), w.title.clone(), deadline),
                (_, Some(input)) => Source::camera(self.devices, input, self.settings.camera_fps, preset, fps, camera_duration_seconds(duration))?,
                _ => return Err("missing video input".into()),
            };
            crate::diag::note(
                "capture.video",
                format!("waiting for {kind} video ({fps} fps, no audio, up to {} s). Stop all tracks with cpt capture-audio stop {event}", duration.as_secs()),
            );
            let mut latest = None;
            let mut origin = None;
            let mut origin_us = 0;
            let mut last = None;
            let mut total = 0u64;
            let mut repeated = 0u64;
            let mut path = None;
            let mut stopped = false;
            let mut recheck = Instant::now();
            let mut source = Some(source);
            // Bound device lifetime while an encoder is busy. Only an ordinary
            // stop/deadline may finalize frames already accepted by the host.
            let during_encoding = |source: &mut Option<Source>, stopped: &mut bool| -> Result<(), String> {
                check()?;
                if source.is_some() {
                    *stopped |= stop()?;
                    if *stopped || Instant::now() >= deadline {
                        source.take();
                    }
                }
                Ok(())
            };
            let tolerance = Duration::from_micros(position(1) / 3);
            loop {
                let now = Instant::now();
                let mut done = source.is_none() || now >= deadline;
                if done || now >= recheck {
                    check()?;
                    stopped |= stop()?;
                    done |= stopped;
                    recheck = now + Duration::from_millis(100);
                }
                if done {
                    source.take();
                    if total == saved {
                        break;
                    }
                } else {
                    let due = origin.map_or(deadline, |start: Instant| start + Duration::from_micros(position(total)) + tolerance);
                    let wait = deadline.min(due).min(recheck).saturating_duration_since(now);
                    let Some(active) = source.as_ref() else { continue };
                    let frame = match active.poll(wait) {
                        Ok(frame) => frame,
                        Err(error) if Instant::now() >= deadline && error == "window recording ended" => continue,
                        // A source that fails once a stop came (a window's snapshot is a
                        // bounded run, which ends at a signal) ends the recording as the stop
                        // does: what was taken is kept.
                        Err(_) if stop()? => {
                            stopped = true;
                            source.take();
                            continue;
                        }
                        Err(error) => return Err(error.into()),
                    };
                    if Instant::now() >= deadline {
                        continue;
                    }
                    if let Some(frame) = frame {
                        if origin.is_none() {
                            origin_us = video_origin_us(now_unix_us()?, frame.received.elapsed().as_micros() as u64, self.grant.start_unix);
                            let first = folder.join(artifact.file_name(event, origin_us / 1_000_000, None));
                            if first.symlink_metadata().is_ok() {
                                return Err("a video segment already exists for this second; retry in a moment".into());
                            }
                            crate::diag::note("capture.video", format!("recording {kind} video for {event}"));
                            origin = Some(frame.received);
                        }
                        latest = Some(frame);
                    }
                    let Some(start) = origin else {
                        if began.elapsed() > Duration::from_secs(8) {
                            return Err("no video frame received within 8 seconds".into());
                        }
                        continue;
                    };
                    if total > 0 && start.elapsed() < Duration::from_micros(position(total)) + tolerance {
                        continue;
                    }
                    let Some(frame) = latest.as_ref() else { continue };
                    if frame.received.elapsed() > Duration::from_secs(2) {
                        return Err("video input stalled".into());
                    }
                    if last == Some(frame.received) {
                        repeated += 1;
                    }
                    last = Some(frame.received);
                    let enc = match encoder.as_ref() {
                        Some(e) => e,
                        None => encoder.insert(Encoder::start(self.devices, kind, preset, fps)?),
                    };
                    enc.push(&frame.bytes, &mut || during_encoding(&mut source, &mut stopped))?;
                    total += 1;
                    if total - saved < segment_frames {
                        continue;
                    }
                }
                let pts = position(saved);
                let slot = (origin_us + pts) / 1_000_000;
                let target = folder.join(artifact.file_name(event, slot, None));
                let bytes = encoder.take().ok_or("missing video encoder")?.finish(total - saved, &mut || during_encoding(&mut source, &mut stopped))?;
                let hash = audit::sha256_hex(&bytes);
                check()?;
                platform::publish_new_work_file(&self.place.root, &target, &bytes).map_err(cpt_client::files::failed("write", &target))?;
                row["event"] = json!(artifact.event());
                row["access"] = json!("write");
                row["slot"] = json!(slot);
                row["origin_unix_us"] = json!(origin_us);
                row["pts_us"] = json!(pts);
                row["frames"] = json!(total - saved);
                row["repeated_frames"] = json!(repeated);
                row["path"] = json!(target);
                row["sha256"] = json!(hash);
                audit::append(&self.place.root, &row)?;
                repeated_total += repeated;
                if std::io::IsTerminal::is_terminal(&std::io::stderr()) {
                    crate::diag::note("capture.video", format!("saved {} ({repeated} repeated frames)", target.display()));
                }
                path = Some(target);
                saved = total;
                count += 1;
                repeated = 0;
                if source.is_none() {
                    break;
                }
            }
            if saved == 0 {
                return Err("video ended before a frame could be recorded".into());
            }
            let reason = if stopped {
                "stopped"
            } else if grant_limited {
                "grant-limit"
            } else {
                "duration"
            };
            Ok(json!({"event":event,"status":"recorded","source":kind,"frames":saved,"fps":fps,"segments":count,
                "last_path":path,"origin_unix_us":origin_us,"duration_us":position(saved),"repeated_frames":repeated_total,"end_reason":reason}))
        })();
        if awake.is_some() {
            drop(awake);
            audit::append(
                &self.place.root,
                &json!({"tool":self.tool,"access":"capture","event":format!("capture-{kind}-keep-awake"),"event_id":event,
                "compartment":self.place.compartment,"on":false,"status":"off"}),
            )?;
        }
        let mut end_row = json!({
            "tool": self.tool,
            "access": "capture",
            "event": format!("capture-{kind}-video-end"),
            "event_id": event,
            "compartment": self.place.compartment,
            "registration_sha256": self.registration,
            "ok": result.is_ok(),
            "segments": count,
            "frames": saved,
            "repeated_frames": repeated_total,
        });
        match &result {
            Ok(report) => end_row["end_reason"] = report["end_reason"].clone(),
            Err(error) => end_row["failure"] = json!(error.to_string()),
        }
        audit::append(&self.place.root, &end_row)?;
        result
    }
}

fn camera_duration_seconds(duration: Duration) -> u32 {
    let whole = u32::try_from(duration.as_secs()).unwrap_or(u32::MAX);
    let ceil = whole.saturating_add(u32::from(duration.subsec_nanos() > 0));
    ceil.saturating_add(1).clamp(1, cpt_adapter::driver::media::LIVE_SECONDS_MAX)
}

fn video_origin_us(now_us: u64, elapsed_us: u64, grant_start_unix: i64) -> u64 {
    let floor = u64::try_from(grant_start_unix).unwrap_or(0).saturating_mul(1_000_000);
    now_us.saturating_sub(elapsed_us).max(floor)
}

fn now_unix_us() -> Result<u64, String> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_micros() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_duration_rounds_up_with_headroom_and_respects_grant_limit() {
        assert_eq!(camera_duration_seconds(Duration::from_secs(5)), 6);
        assert_eq!(camera_duration_seconds(Duration::from_millis(59_950)), 61);
        assert_eq!(
            camera_duration_seconds(Duration::from_secs(cpt_adapter::driver::media::LIVE_SECONDS_MAX.into())),
            cpt_adapter::driver::media::LIVE_SECONDS_MAX
        );
    }

    #[test]
    fn video_origin_never_precedes_the_grant_start() {
        assert_eq!(video_origin_us(100_000_000, 500_000, 100), 100_000_000);
        assert_eq!(video_origin_us(102_000_000, 500_000, 100), 101_500_000);
    }
}
