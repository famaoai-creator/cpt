//! A built-in engine driver, compiled to WebAssembly unchanged.
#[cfg(feature = "whisper")]
cpt_adapter::export_driver!(cpt_adapter::driver::builtin::WhisperCpp);

#[cfg(feature = "meeting-audio")]
cpt_adapter::export_driver!(cpt_adapter::driver::media::AvFoundation);
