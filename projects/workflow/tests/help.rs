use std::process::Command;

#[test]
fn help_works_without_an_operator_configuration() {
    for flag in ["--help", "-h"] {
        let output = Command::new(env!("CARGO_BIN_EXE_cpt-workflow"))
            .env(cpt_client::env::CONFIG_DIR, std::env::current_exe().unwrap().join("no-config"))
            .arg(flag)
            .output()
            .unwrap();
        assert!(output.status.success());
        let message = String::from_utf8(output.stdout).unwrap();
        assert!(message.contains("suggest-role <work-id> [--quality] [--semantic ja|en]"));
        assert!(message.contains("--role-from <accepted-work-id>"));
        assert!(message.contains("--settings") && message.contains("--rework-role <role>") && message.contains("--knowledge <owner>"));
    }
}
