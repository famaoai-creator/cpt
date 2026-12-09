//! The tool-runtime records cpt ships (`cpt tools`): Kyberion's, plus whisper.cpp for the
//! listen engine. Each is data in Kyberion's format, which cpt's core reads
//! (`tool-runtimes/<id>.json`); which records ship is the distribution's to say, here. The
//! operator's `<config>/tool-runtimes/` adds to them (same `tool_id`: the operator's wins).

/// The bundled records, in the order they are read: (file name without `.json`, text).
pub const BUNDLED: &[(&str, &str)] = &[
    ("ffmpeg", include_str!("../../tool-runtimes/ffmpeg.json")),
    ("poppler", include_str!("../../tool-runtimes/poppler.json")),
    ("tesseract", include_str!("../../tool-runtimes/tesseract.json")),
    ("espeak_ng", include_str!("../../tool-runtimes/espeak_ng.json")),
    ("mlx_whisper", include_str!("../../tool-runtimes/mlx_whisper.json")),
    ("faster_whisper", include_str!("../../tool-runtimes/faster_whisper.json")),
    ("whisper_cpp", include_str!("../../tool-runtimes/whisper_cpp.json")),
    ("apple_container", include_str!("../../tool-runtimes/apple_container.json")),
];
