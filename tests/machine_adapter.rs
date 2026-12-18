//! The machine adapter (adapters/machine/cpt-machine.py, contract cpt.machine/1): what the
//! machine has, a program run at lower priority with its exit code kept, and keeping awake
//! for a process that has already ended returns at once. The OS's ways are only there.
#![cfg(unix)]
use serde_json::Value;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn adapter() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters/machine/cpt-machine.py")
}

#[test]
fn the_machine_adapter_tells_what_the_machine_has_and_runs_gently() {
    let o = Command::new("python3").arg(adapter()).args(["probe", "--path", env!("CARGO_MANIFEST_DIR")]).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["schema"], "cpt.machine/1");
    assert!(v.get("battery").is_none());
    let power = Command::new("python3").arg(adapter()).args(["probe", "--battery"]).output().unwrap();
    let power: Value = serde_json::from_slice(&power.stdout).unwrap();
    let b = power.get("battery").unwrap();
    assert!(b.is_null() || (b["on_ac"].is_boolean() && b["percent"].as_u64().unwrap() <= 100));
    assert!(v["cores"].as_u64().unwrap() >= 1 && v["disk_free_bytes"].as_u64().unwrap() > 0, "{v}");
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    assert!(v["memory_available_bytes"].as_u64().unwrap() > 0, "{v}");

    let o = Command::new("python3").arg(adapter()).args(["run", "--low", "5", "--", "sh", "-c", "exit 7"]).status().unwrap();
    assert_eq!(o.code(), Some(7));
    let o = Command::new("python3").arg(adapter()).args(["run", "--", "/no/such/program"]).status().unwrap();
    assert_eq!(o.code(), Some(127));
    assert_eq!(Command::new("python3").arg(adapter()).arg("nonsense").output().unwrap().status.code(), Some(2));

    // Awake for a process that is gone: back at once (kept awake, or none offered: 3).
    let mut gone = Command::new("true").spawn().unwrap();
    let pid = gone.id();
    gone.wait().unwrap();
    let started = Instant::now();
    let code = Command::new("python3").arg(adapter()).args(["awake", "--pid", &pid.to_string()]).status().unwrap().code();
    assert!(matches!(code, Some(0) | Some(3)), "{code:?}");
    assert!(started.elapsed() < Duration::from_secs(20));
}
