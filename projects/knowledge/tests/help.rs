use std::process::Command;

#[test]
fn help_works_without_an_operator_configuration() {
    for flag in ["--help", "-h"] {
        let output = Command::new(env!("CARGO_BIN_EXE_cpt-knowledge"))
            .env(cpt_client::env::CONFIG_DIR, std::env::current_exe().unwrap().join("no-config"))
            .arg(flag)
            .output()
            .unwrap();
        assert!(output.status.success());
        let message = String::from_utf8(output.stdout).unwrap();
        assert!(message.contains("--settings") && message.contains("resolve <owner>"));
    }
}

#[test]
fn an_adoption_file_over_one_mib_is_refused_before_it_is_truncated() {
    let path = std::env::temp_dir().join(format!("cpt-knowledge-comparison-{}.json", std::process::id()));
    let mut bytes = br#"{"schema":"comparison"}"#.to_vec();
    bytes.resize(bytes.len() + 1024 * 1024, b' ');
    std::fs::write(&path, bytes).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_cpt-knowledge"))
        .arg(env!("CARGO_BIN_EXE_cpt-knowledge"))
        .arg(std::env::temp_dir())
        .arg("adopt")
        .arg(&path)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&path);
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("comparison file exceeds 1 MiB"), "{error}");
}
