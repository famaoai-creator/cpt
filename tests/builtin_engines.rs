//! A built-in engine with a driver is what its driver says it is; the options it takes from
//! cpt's environment are the driver's to name (cpt knows no tool's variable). One test in
//! its own binary: it sets a variable of the process.
use cpt::perceive::{self, Verb};
use cpt_adapter::driver::Driver;
use cpt_perception::builtin_driver::{self, WhisperCpp};

#[test]
fn a_built_in_driver_is_an_engine_and_its_options_come_from_the_variables_it_names() {
    assert_eq!(WhisperCpp.env_options().get("model").map(String::as_str), Some("CPT_WHISPER_MODEL"));
    assert!(builtin_driver::env_vars().contains(&"CPT_WHISPER_MODEL".to_owned()), "cpt run passes it on to sessions");

    std::env::remove_var("CPT_WHISPER_MODEL");
    let all = perceive::builtin();
    let listen = all.iter().find(|e| e.driver.as_deref() == Some("builtin:whisper.cpp")).expect("the driver is an engine");
    let about = WhisperCpp.describe();
    assert_eq!((listen.name.as_str(), listen.verb), (about.name.as_str(), Verb::Listen));
    assert_eq!((&listen.exts, &listen.tools, &listen.platforms), (&about.exts, &about.tools, &about.platforms));
    assert!(listen.command.is_empty() && listen.options.is_empty() && listen.builtin);
    perceive::check_engine(listen).unwrap();

    std::env::set_var("CPT_WHISPER_MODEL", "/models/ggml-base.bin");
    let all = perceive::builtin();
    let listen = all.iter().find(|e| e.driver.as_deref() == Some("builtin:whisper.cpp")).unwrap();
    assert_eq!(listen.options.get("model").map(String::as_str), Some("/models/ggml-base.bin"));
    // An empty variable is no setting: the driver says what is missing.
    std::env::set_var("CPT_WHISPER_MODEL", "");
    assert!(perceive::builtin().iter().any(|e| e.driver.as_deref() == Some("builtin:whisper.cpp") && e.options.is_empty()));
    std::env::remove_var("CPT_WHISPER_MODEL");
}

#[test]
fn every_bundled_engine_passes_host_admission() {
    for engine in perceive::builtin() {
        perceive::check_engine(&engine).unwrap_or_else(|error| panic!("engine '{}': {error}", engine.name));
    }
}
