use super::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::Duration;

const MAX_ARTIFACT: u64 = 4 * 1024 * 1024;
const MAX_PROGRAM_FILE: u64 = 64 * 1024 * 1024;
const MAX_DEFINITION: u64 = 4 * 1024 * 1024;
const MAX_STDOUT: u64 = 1024 * 1024;
const MAX_FINDINGS: usize = 128;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Spec {
    pub(super) program: PathBuf,
    pub(super) definition: PathBuf,
    pub(super) schema: String,
    pub(super) human: String,
    pub(super) criterion: usize,
    #[serde(default)]
    pub(super) dependencies: Vec<PathBuf>,
}

fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    if !path.is_absolute() || !fs::metadata(path).is_ok_and(|metadata| metadata.is_file()) {
        return Err("checker inputs must be absolute paths to regular files".into());
    }
    #[cfg(unix)]
    let file = {
        use rustix::fs::{open, Mode, OFlags};
        File::from(open(path, OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty())?)
    };
    #[cfg(not(unix))]
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err("checker input is no longer a regular file".into());
    }
    match cpt_client::files::read_at_most(file, limit) {
        Ok(bytes) => Ok(bytes),
        Err(e) if cpt_client::files::too_large(&e).is_some() => Err("checker input exceeds the size limit".into()),
        Err(e) => Err(e.into()),
    }
}

fn sha256(bytes: &[u8]) -> String {
    cpt_client::sha256_hex(bytes)
}

fn with_definition(spec: &Spec, definition: &[u8]) -> Result<String> {
    let program = sha256(&read_file(&spec.program, MAX_PROGRAM_FILE)?);
    let dependencies = spec.dependencies.iter().map(|path| read_file(path, MAX_PROGRAM_FILE).map(|bytes| sha256(&bytes))).collect::<Result<Vec<_>>>()?;
    Ok(sha256(&serde_json::to_vec(&("workflow-checker-v1", spec, program, sha256(definition), dependencies))?))
}

pub(super) fn identity(spec: &Spec) -> Result<String> {
    with_definition(spec, &read_file(&spec.definition, MAX_DEFINITION)?)
}

fn execute(spec: &Spec, directory: &Path, artifact: &Path, definition: &Path, timeout: Duration) -> Result<(ExitStatus, Vec<u8>)> {
    let mut command = Command::new(&spec.program);
    command
        .arg(artifact)
        .arg("--format")
        .arg(definition)
        .current_dir(directory)
        .env_clear()
        .envs(cpt_client::platform::restricted_env(directory))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONPYCACHEPREFIX", directory.join("python-cache"))
        .env("PYTHONSAFEPATH", "1")
        .env("PYTHONUTF8", "1");
    // A group of its own: a descendant can keep stdout open after its parent exits, and
    // is stopped with it. Its diagnostics are read and dropped.
    let limits = cpt_client::Limits { within: Some(timeout), stdout: MAX_STDOUT, stderr: 0, own_group: true };
    match cpt_client::run_bounded(&mut command, None, &limits) {
        Ok(ran) => Ok((ran.status, ran.stdout)),
        Err(cpt_client::Stopped::TimedOut(_)) => Err("checker timed out".into()),
        Err(cpt_client::Stopped::TooLarge(_)) => Err("checker output exceeds the size limit".into()),
        Err(cpt_client::Stopped::Spawn(e) | cpt_client::Stopped::Io(e)) => Err(e.into()),
    }
}

fn report(spec: &Spec, status: Option<i32>, output: &[u8]) -> Result<Value> {
    if !matches!(status, Some(0 | 1)) {
        return Err("checker execution failed".into());
    }
    let invalid = || "checker returned an invalid report";
    let report: Value = serde_json::from_slice(output).map_err(|_| invalid())?;
    let findings = report["findings"].as_array().ok_or_else(invalid)?;
    let passed = status == Some(0);
    if report["schema"].as_str() != Some(&spec.schema) || report["ok"].as_bool() != Some(passed) || findings.is_empty() != passed {
        return Err(invalid().into());
    }

    if findings.len() > MAX_FINDINGS {
        return Err("checker returned too many findings".into());
    }
    let mut sanitized = Vec::with_capacity(findings.len());
    for finding in findings {
        let rule = finding["rule"]
            .as_str()
            .filter(|rule| {
                !rule.is_empty()
                    && rule.len() <= 64
                    && rule.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_'))
            })
            .ok_or_else(invalid)?;
        let line = finding.get("line").filter(|line| line.is_null() || line.as_u64().is_some_and(|number| number > 0)).ok_or_else(invalid)?;
        sanitized.push(json!({ "rule": rule, "line": line }));
    }
    Ok(Value::Array(sanitized))
}

pub(super) fn run(spec: &Spec, artifact: &Path, expected_sha: &str) -> Result<(String, Value)> {
    let artifact_bytes = read_file(artifact, MAX_ARTIFACT)?;
    if sha256(&artifact_bytes) != expected_sha {
        return Err("checker artifact no longer matches the recorded hash".into());
    }
    let definition_bytes = read_file(&spec.definition, MAX_DEFINITION)?;
    let pinned = with_definition(spec, &definition_bytes)?;
    let mut directory = tempfile::Builder::new();
    directory.prefix("cpt-workflow-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        directory.permissions(fs::Permissions::from_mode(0o700));
    }
    let snapshot = directory.tempdir()?;
    let artifact = snapshot.path().join("artifact.md");
    let definition = snapshot.path().join("definition.json");
    fs::write(&artifact, &artifact_bytes)?;
    fs::write(&definition, &definition_bytes)?;
    if identity(spec)? != pinned {
        return Err("checker configuration changed before execution".into());
    }
    let (status, output) = execute(spec, snapshot.path(), &artifact, &definition, TIMEOUT)?;
    if identity(spec)? != pinned || read_file(&artifact, MAX_ARTIFACT)? != artifact_bytes || read_file(&definition, MAX_DEFINITION)? != definition_bytes {
        return Err("checker configuration or input changed during execution".into());
    }
    Ok((pinned, report(spec, status.code(), &output)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn fixture(directory: &Path, script: &str) -> Spec {
        use std::os::unix::fs::PermissionsExt;

        let program = directory.join("checker");
        let definition = directory.join("format.json");
        let _ = fs::remove_file(&program);
        cpt_client::pinned::write_program(&program, &mut script.as_bytes()).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(&definition, "{}").unwrap();
        Spec { program, definition, schema: "checker-test/1".into(), human: "Inspect the source".into(), criterion: 0, dependencies: Vec::new() }
    }

    #[cfg(unix)]
    #[test]
    fn binds_input_and_configuration_and_sanitizes_reports() {
        let directory = tempfile::tempdir().unwrap();
        let mut spec = fixture(
            directory.path(),
            r#"#!/bin/sh
[ "$1" -ef artifact.md ] && [ "$2" = '--format' ] && [ "$3" -ef definition.json ] || exit 2
[ "$(cat "$1")" = 'private text' ] && [ "$(cat "$3")" = '{}' ] || exit 2
printf '%s' '{"schema":"checker-test/1","ok":false,"findings":[{"rule":"missing-section","line":null,"message":"private text"}],"visibility":"private text"}'
exit 1
"#,
        );
        let dependency = directory.path().join("helper");
        fs::write(&dependency, "one").unwrap();
        spec.dependencies.push(dependency.clone());
        let artifact = directory.path().join("source.md");
        fs::write(&artifact, "private text").unwrap();
        let hash = sha256(b"private text");
        let (pinned, findings) = run(&spec, &artifact, &hash).unwrap();
        assert_eq!(pinned, identity(&spec).unwrap());
        assert_eq!(findings, json!([{"rule": "missing-section", "line": null}]));
        fs::write(dependency, "two").unwrap();
        assert_ne!(identity(&spec).unwrap(), pinned);
        fs::write(artifact.clone(), "updated text").unwrap();
        assert!(run(&spec, &artifact, &hash).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn checks_minutes_with_the_native_kit_program() {
        let kit = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kits/meeting-minutes");
        let bin = kit.join("bin");
        let directory = tempfile::tempdir().unwrap();
        let definition = directory.path().join("definition.json");
        fs::write(
            &definition,
            json!({
                "schema": "cpt.def-show/1",
                "content": {
                    "schema": "cpt.minutes-format/1",
                    "name": "test",
                    "sections": ["Required section"]
                }
            })
            .to_string(),
        )
        .unwrap();
        let spec = Spec {
            program: bin.join("minutes-lint.py"),
            definition,
            schema: "cpt.minutes-lint/1".into(),
            human: "Inspect the source".into(),
            criterion: 0,
            dependencies: vec![bin.join("cpt_client.py"), bin.join("kitlib.py")],
        };
        let artifact = directory.path().join("minutes.md");
        let incomplete = "# Meeting\n";
        fs::write(&artifact, incomplete).unwrap();
        assert_eq!(run(&spec, &artifact, &sha256(incomplete.as_bytes())).unwrap().1, json!([{"rule": "section-missing", "line": null}]));
        let complete = "# Meeting\n## Required section\nなし\n";
        fs::write(&artifact, complete).unwrap();
        assert_eq!(run(&spec, &artifact, &sha256(complete.as_bytes())).unwrap().1, json!([]));
    }

    #[test]
    fn rejects_inconsistent_or_malformed_report() {
        let spec = Spec {
            program: PathBuf::new(),
            definition: PathBuf::new(),
            schema: "checker-test/1".into(),
            human: "Inspect the source".into(),
            criterion: 0,
            dependencies: Vec::new(),
        };
        let passed = br#"{"schema":"checker-test/1","ok":true,"findings":[]}"#;
        assert_eq!(report(&spec, Some(0), passed).unwrap(), json!([]));
        assert!(report(&spec, Some(1), passed).is_err());
        assert!(report(&spec, Some(2), passed).is_err());
        let failed = br#"{"schema":"checker-test/1","ok":false,"findings":[{"rule":"private text","line":1}]}"#;
        assert!(report(&spec, Some(1), failed).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn stops_slow_and_oversized_checker_output() {
        let directory = tempfile::tempdir().unwrap();
        let spec = fixture(directory.path(), "#!/bin/sh\nsleep 5 & wait\n");
        let error = execute(&spec, directory.path(), &spec.definition, &spec.definition, Duration::from_millis(100)).unwrap_err();
        assert_eq!(error.to_string(), "checker timed out");

        let spec = fixture(directory.path(), "#!/bin/sh\nexec head -c 1048577 /dev/zero\n");
        let error = execute(&spec, directory.path(), &spec.definition, &spec.definition, TIMEOUT).unwrap_err();
        assert_eq!(error.to_string(), "checker output exceeds the size limit");
    }
}
