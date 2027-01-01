//! Resume from the actual host, inbox and extension. Never migrate a registration implicitly.
use super::*;
use cpt_client::{env, onboarding};

fn state_path(c: &Cpt) -> Option<PathBuf> {
    let command = c.command(&[]);
    command.get_envs().find(|(k, _)| *k == env::STATE_DIR).and_then(|(_, v)| v).filter(|p| !p.is_empty()).map(PathBuf::from).or_else(env::state_dir)
}

pub(super) fn paths(c: &Cpt, config: &Path) {
    let command = c.command(&[]);
    let state = state_path(c);
    eprintln!("CPT {:?}\nConfig {config:?}\nState {:?}", command.get_program(), state.unwrap_or_default());
}

pub(super) fn home_registered(c: &Cpt, config: &Path) -> bool {
    env::home_folders().is_some_and(|(home, state)| {
        (home != config || Some(state) != state_path(c)) && registrations(&home.join("secrets/self/browser-bridge/host"), "doctor").is_ok()
    })
}

fn select(c: Cpt, home: bool) -> Result<(Cpt, PathBuf), String> {
    if home {
        let (config, state) = env::home_folders().ok_or("HOME is not absolute")?;
        Ok((c.env(env::CONFIG_DIR, &config).env(env::STATE_DIR, state), config))
    } else {
        Ok((c, env::config_dir().ok_or("CPT config folder")?))
    }
}

pub fn start(cmd: &str, home: bool) -> Result<(), String> {
    let installed = Cpt::installed().map_err(io)?;
    let (c, config) = select(installed, home)?;
    c.require_operator("Browser Bridge").map_err(io)?;
    let exe = std::env::current_exe().map_err(io)?;
    if cmd == "doctor" {
        return run_read(cmd, &c, &config, &exe);
    }
    onboarding::terminal()?;
    paths(&c, &config);
    if !home && home_registered(&c, &config) {
        let (default, state) = env::home_folders().ok_or("HOME")?;
        eprintln!("登録先 / Registered home config {default:?}\nState {state:?}");
        if !onboarding::confirm("今回だけホーム側で続行しますか？ / Use home folders for this run only?")? {
            return Err("設定先を変更していません。 / No switch made.".into());
        }
        return start(cmd, true);
    }
    // Check ownership before offering to create anything, even self.
    registrations(&config.join("secrets/self/browser-bridge/host"), "setup")?;
    let d = diagnose_read("doctor", &c, &config, &exe)?;
    let resume = if home { "cpt-browser onboard --home" } else { "cpt-browser onboard" };
    if !d.ready {
        eprintln!("{}", render_report("doctor", &d.checks, false));
        if d.checks.iter().all(|row| row.name == "extension-connection" || row.state != CheckState::Problem) {
            eprintln!("拡張を読み込むか再読み込みしてください。 / Load or reload the extension. {:?}", d.extension);
            open(&d.extension);
            let retry = diagnose_with_timeout("doctor", &c, &config, &exe, Duration::from_secs(120))?;
            if !retry.ready {
                return Err(format!("{}\n再開 / Resume: {resume}", render_report("doctor", &retry.checks, false)));
            }
        } else {
            let labels = c.call_bounded(&["label", "show"], "cpt.labels/1", LIMIT).map_err(io)?.value;
            let rows = labels["items"].as_array().ok_or("cpt label show")?;
            let existing = rows.iter().find(|v| v["compartment"] == "self");
            if existing.is_some_and(|v| v["label"]["personal"] != true) {
                return Err("既存の self は本人用ではありません。 / Existing self is not personal.".into());
            }
            eprintln!("管理ツリーでの現在地 / Current directory {:?}", std::env::current_dir().map_err(io)?);
            if existing.is_none() {
                eprintln!("本人用 self を新規作成します。 / Create personal self.");
            }
            if !onboarding::confirm("self にブラウザ連携と受信先を追加し、ホストと拡張を配置しますか？ / Configure browser access and inbox for self and install the browser host and extension?")? {
                return Err(format!("中断 / Stopped. {resume}"));
            }
            if existing.is_none() && !c.command(&["new", "self", "--personal"]).status().map_err(io)?.success() {
                return Err("self を作成できません。 / Cannot create self.".into());
            }
            install("setup", &c, &config, true).map_err(|e| format!("{e}  {resume}"))?;
        }
    }
    onboarding::review_changes(&c).map_err(|e| format!("{e}  {resume}"))?;
    let final_check = diagnose_read("doctor", &c, &config, &exe)?;
    if !final_check.ready || !final_check.checks.iter().any(|row| row.name == "cpt-acceptance" && row.state == CheckState::Ok) {
        return Err(format!("{}\n再開 / Resume: {resume}", render_report("doctor", &final_check.checks, false)));
    }
    println!("接続と承認を確認しました。元の依頼に戻れます。 / Bridge connected and settings accepted. Return to your task.");
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn open(dir: &Path) {
    // Only fixed system commands. The operator can still follow the printed steps.
    if !dir.is_absolute() {
        return;
    }
    let _ = std::process::Command::new("/usr/bin/open").arg(dir).status();
    if Path::new("/Applications/Google Chrome.app").is_dir() {
        let _ = std::process::Command::new("/usr/bin/open").args(["-a", "/Applications/Google Chrome.app", "chrome://extensions/"]).status();
    }
}
#[cfg(not(target_os = "macos"))]
pub(super) fn open(_: &Path) {}
