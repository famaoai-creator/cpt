//! Device-specific capture lives here. Only bounded, interleaved PCM crosses
//! the CLI pipe. No file operations, locks or policy calls on audio threads.
use super::{CaptureDevices, Input};

impl CaptureDevices {
    pub(crate) fn native_inputs(&self) -> Result<Vec<Input>, String> {
        if !self.can_stream_mono() {
            return Err("the device driver does not declare mono capture".into());
        }
        #[cfg(feature = "cpal-input")]
        {
            native::inputs()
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
            return native::stream(first, second, seconds, probe, authorize).map(|(frames, stats)| (frames, Some(stats)));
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
#[cfg(feature = "cpal-input")]
mod native;
