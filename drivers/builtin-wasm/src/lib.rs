//! A built-in engine driver, compiled to WebAssembly unchanged.
#[cfg(feature = "whisper")]
cpt_adapter::export_driver!(cpt_perception::builtin_driver::WhisperCpp);

// The meeting media profiles: one module per system (the host loads only its own system's).
#[cfg(feature = "meeting-audio")]
cpt_adapter::export_driver!(cpt_adapter::driver::media::AvFoundation);

#[cfg(feature = "meeting-audio-linux")]
cpt_adapter::export_driver!(cpt_adapter::driver::media::Pulse);

#[cfg(feature = "meeting-audio-windows")]
cpt_adapter::export_driver!(cpt_adapter::driver::media::DirectShow);
