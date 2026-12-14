//! Live capture: the host checks the device driver, owns the pipe and authorizes; the CPAL
//! device driver (`crates/cpt-cpal`) runs the devices. Only bounded, interleaved PCM crosses
//! the CLI pipe. No file operations, locks or policy calls on audio threads.
use super::{CaptureDevices, Input};

impl CaptureDevices {
    pub(crate) fn native_inputs(&self) -> Result<Vec<Input>, String> {
        if !self.can_stream_mono() {
            return Err("the device driver does not declare mono capture".into());
        }
        #[cfg(feature = "cpal-input")]
        {
            cpt_cpal::input::inputs()
        }
        #[cfg(not(feature = "cpal-input"))]
        {
            Err("CPAL input requires building cpt with --features cpal-input".into())
        }
    }

    pub(crate) fn stream_selected(
        &self,
        native: bool,
        first: &Input,
        second: Option<&Input>,
        seconds: u32,
        probe: bool,
        authorize: impl FnMut() -> Result<(), String>,
    ) -> Result<(usize, Option<serde_json::Value>), String> {
        #[cfg(not(feature = "cpal-input"))]
        let _ = probe;
        if native {
            if !self.can_stream_mono() {
                return Err("the device driver does not declare mono capture".into());
            }
            #[cfg(feature = "cpal-input")]
            return {
                let pipe = if probe { None } else { Some(writer()?) };
                cpt_cpal::input::stream(first, second, seconds, pipe, authorize).map(|(frames, stats)| (frames, Some(stats)))
            };
            #[cfg(not(feature = "cpal-input"))]
            return Err("CPAL input requires building cpt with --features cpal-input".into());
        }
        #[cfg(unix)]
        {
            match second {
                Some(other) => self.stream(first, other, seconds, authorize),
                None => self.stream_mono(first, seconds, authorize),
            }
            .map(|frames| (frames, None))
        }
        #[cfg(not(unix))]
        {
            let _ = (first, second, seconds, authorize);
            Err("External live input requires Unix. Configure stream_input = \"cpal\" and build with --features cpal-input".into())
        }
    }
}

// Keep a slow downstream reader from blocking revocation. The writer owns
// only a duplicate pipe handle and at most one packet. Never queue a second
// packet until the previous write is acknowledged.
#[cfg(feature = "cpal-input")]
fn writer() -> Result<cpt_cpal::input::Pipe, String> {
    use std::io::{IsTerminal, Write};
    use std::sync::mpsc;
    let out = std::io::stdout();
    if out.is_terminal() {
        return Err("PCM stream requires redirected stdout".into());
    }
    #[cfg(unix)]
    let handle = {
        use std::os::fd::AsFd;
        out.as_fd().try_clone_to_owned()
    };
    #[cfg(windows)]
    let handle = {
        use std::os::windows::io::AsHandle;
        out.as_handle().try_clone_to_owned()
    };
    let mut pipe = std::fs::File::from(handle.map_err(|e| e.to_string())?);
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
    let (ack, done) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .spawn(move || {
            for packet in rx {
                if ack.send(pipe.write_all(&packet)).is_err() {
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok((tx, done))
}
