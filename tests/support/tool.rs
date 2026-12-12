use std::{env, fs, path::Path, process::Command};

/// Compile a native fixture with a version embedded in its bytes so that replacing
/// it exercises the same executable hash check as an actual tool upgrade.
pub fn install(path: &Path, version: &str) {
    let folder = path.parent().unwrap();
    fs::create_dir_all(folder).unwrap();
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tool.rs");
    let output = Command::new(rustc)
        // Keep the output relative so MinGW does not receive a verbatim Windows path.
        .current_dir(folder)
        .args(["--edition=2021", "--crate-name", "cpt_test_tool"])
        .arg(source)
        .arg("-o")
        .arg(path.file_name().unwrap())
        .env("CPT_TEST_TOOL_VERSION", version)
        .output()
        .expect("start rustc for the tool fixture");
    assert!(output.status.success(), "failed to compile {}: {}", path.display(), String::from_utf8_lossy(&output.stderr));
}
