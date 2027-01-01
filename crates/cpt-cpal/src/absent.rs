//! The driver of a Linux build without ALSA: nothing opens, and each way in says why.

const WHY: &str =
    "this cpt was built without CPAL audio for Linux: install ALSA's headers (Ubuntu: libasound2-dev pkg-config) and build it with --features cpal-alsa";

pub mod input {
    use super::WHY;
    use cpt_adapter::driver::media::Input;
    use std::sync::mpsc;

    pub type Pipe = (mpsc::SyncSender<Vec<u8>>, mpsc::Receiver<std::io::Result<()>>);

    pub fn inputs() -> Result<Vec<Input>, String> {
        Err(WHY.into())
    }

    pub fn stream(
        _first: &Input,
        _second: Option<&Input>,
        _seconds: u32,
        _pipe: Option<Pipe>,
        _authorize: impl FnMut() -> Result<(), String>,
    ) -> Result<(usize, serde_json::Value), String> {
        Err(WHY.into())
    }
}

pub mod playback {
    use super::WHY;
    use std::convert::Infallible;
    use std::marker::PhantomData;

    pub type Check<'a> = dyn FnMut() -> Result<(), String> + 'a;

    pub fn outputs() -> Result<serde_json::Value, String> {
        Err(WHY.into())
    }

    /// Never made: [`Player::new`] always refuses.
    pub struct Player<'a>(Infallible, PhantomData<&'a str>);

    impl<'a> Player<'a> {
        pub fn new(_id: Option<&'a str>, _volume: u8, _metered: bool) -> Result<Self, String> {
            Err(WHY.into())
        }
    }

    impl Player<'_> {
        pub fn check(&mut self) -> Result<(), String> {
            match self.0 {}
        }
        pub fn report(&self) -> Option<serde_json::Value> {
            match self.0 {}
        }
        pub fn reset(&mut self) {
            match self.0 {}
        }
        pub fn write(&mut self, _pcm: &[u8], _check: &mut Check<'_>) -> Result<(), String> {
            match self.0 {}
        }
        pub fn finish(&mut self, _check: &mut Check<'_>) -> Result<(), String> {
            match self.0 {}
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_linux_build_without_alsa_opens_nothing_and_says_how_to_build_it() {
        let device = cpt_adapter::driver::media::Input { index: 0, label: "mic".into(), uid: None };
        for error in [
            super::input::inputs().unwrap_err(),
            super::input::stream(&device, None, 1, None, || Ok(())).unwrap_err(),
            super::playback::outputs().unwrap_err(),
            super::playback::Player::new(None, 100, false).err().unwrap(),
        ] {
            assert!(error.contains("--features cpal-alsa") && error.contains("libasound2-dev"), "{error}");
        }
        const { assert!(!crate::AVAILABLE) };
    }
}
