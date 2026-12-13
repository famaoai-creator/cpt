//! One event clock and publication policy for both video sources.
use super::*;
use crate::seam::{
    media::CaptureDevices,
    video::{Encoder, Source},
};
use cpt_client::timeline::Stamp;
use std::{num::NonZeroU32, time::Instant};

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
        let (kind, fps) = if self.window.is_some() { ("window", 5) } else { ("camera", 15) };
        let rate = NonZeroU32::new(fps).unwrap();
        let segment_frames = u64::from(self.settings.segment_seconds) * u64::from(fps);
        let position = |index| Stamp::at(0, index, rate).pts_us;
        let inventory;
        let camera = if self.window.is_none() {
            let selector = self.camera.ok_or("select the camera for this event first")?;
            inventory = self.devices.devices(true)?;
            Some(select(&inventory, selector)?)
        } else {
            None
        };
        let _awake = self.settings.keep_awake.as_deref().map(|path| self.devices.keep_awake(path)).transpose()?;
        check()?;
        if stop()? {
            return Err("recording stopped".into());
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?;
        let budget = Duration::from_secs(self.grant.end_unix as u64).saturating_sub(now).saturating_sub(Duration::from_secs(1));
        let duration = seconds.map_or(budget, |s| budget.min(Duration::from_secs(s.into())));
        if duration < Duration::from_secs(1) {
            return Err("video grant is ending".into());
        }
        let deadline = Instant::now() + duration;
        let mut row = json!({"tool":self.tool,"access":"capture","event":format!("capture-{kind}-video-start"),"event_id":event,
            "compartment":self.place.compartment,"registration_sha256":self.registration,"expires":self.grant.end_unix,"fps":fps});
        audit::append(&self.place.root, &row)?;
        let mut encoder = Some(Encoder::start(self.devices, kind)?);
        check()?;
        if stop()? || Instant::now() >= deadline {
            return Err("video stopped before opening the source".into());
        }
        let source = match (&self.window, camera) {
            (Some((w, backend)), _) => Source::window(backend.clone(), w.app.clone(), w.title.clone(), deadline + Duration::from_millis(100)),
            (_, Some(input)) => Source::camera(self.devices, input, self.settings.camera_fps, duration.as_secs() as u32 + 1)?,
            _ => return Err("missing video input".into()),
        };
        eprintln!("cpt: recording {kind} video for {event} (no audio). Stop with cpt capture-audio stop {event}");
        let mut latest = None;
        let mut origin = None;
        let mut origin_us = 0;
        let mut last = None;
        let mut total = 0u64;
        let mut saved = 0;
        let mut repeated = 0;
        let mut count = 0;
        let mut path = None;
        let mut recheck = Instant::now();
        let mut source = Some(source);
        loop {
            let now = Instant::now();
            let mut done = now >= deadline;
            if done || now >= recheck {
                check()?;
                done |= stop()?;
                recheck = now + Duration::from_millis(100);
            }
            if done {
                source.take();
                if total == saved {
                    break;
                }
            } else {
                let due = origin.map_or(deadline, |start: Instant| start + Duration::from_micros(position(total)));
                let wait = deadline.min(due).min(recheck).saturating_duration_since(now);
                if let Some(frame) = source.as_ref().unwrap().poll(wait)? {
                    if origin.is_none() {
                        origin = Some(frame.received);
                        origin_us = now_unix_us()?.saturating_sub(frame.received.elapsed().as_micros() as u64);
                    }
                    latest = Some(frame);
                }
                if Instant::now() >= deadline {
                    continue;
                }
                let Some(start) = origin else {
                    if duration.saturating_sub(deadline.saturating_duration_since(Instant::now())) > Duration::from_secs(8) {
                        return Err("no video frame received within 8 seconds".into());
                    }
                    continue;
                };
                if start.elapsed() < Duration::from_micros(position(total)) {
                    continue;
                }
                let frame = latest.as_ref().unwrap();
                if frame.received.elapsed() > Duration::from_secs(2) {
                    return Err("video input stalled".into());
                }
                if last == Some(frame.received) {
                    repeated += 1;
                }
                last = Some(frame.received);
                if encoder.is_none() {
                    encoder = Some(Encoder::start(self.devices, kind)?);
                }
                encoder.as_ref().unwrap().push(&frame.bytes, check)?;
                total += 1;
                if total - saved < segment_frames {
                    continue;
                }
            }
            let pts = position(saved);
            let slot = (origin_us + pts) / 1_000_000;
            let target = folder.join(format!("{event}-{slot}-{kind}-video.mp4"));
            let bytes = encoder.take().unwrap().finish(check)?;
            let hash = audit::sha256_hex(&bytes);
            check()?;
            platform::publish_new_work_file(&self.place.root, &target, &bytes).map_err(|e| e.to_string())?;
            row["event"] = json!(format!("capture-{kind}-video-recorded"));
            row["access"] = json!("write");
            row["slot"] = json!(slot);
            row["origin_unix_us"] = json!(origin_us);
            row["pts_us"] = json!(pts);
            row["frames"] = json!(total - saved);
            row["repeated_frames"] = json!(repeated);
            row["path"] = json!(target);
            row["sha256"] = json!(hash);
            audit::append(&self.place.root, &row)?;
            path = Some(target);
            saved = total;
            count += 1;
            repeated = 0;
            if done {
                break;
            }
        }
        if saved == 0 {
            return Err("video ended before a frame could be recorded".into());
        }
        Ok(json!({"event":event,"status":"recorded","source":kind,"frames":saved,"fps":fps,"segments":count,"last_path":path,"origin_unix_us":origin_us}))
    }
}
fn now_unix_us() -> Result<u64, String> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_micros() as u64)
}
