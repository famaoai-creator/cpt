//! Operator setup through the public CPT client. Never edit core files directly.
pub mod guided;
use crate::bridge;
use cpt_client::{files, Cpt};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const ID: &str = "apbglkolopfgkbnffdgjopgcnkpkecaa";
const CONFIG: &str = "connections.toml";
const LABEL: &str = "allow = [\"browser-bridge\"]\n[intake.browser]\nkind = \"drop\"\n";
const LIMIT: usize = 16 << 20;
const LEGACY_HOST_NAME: &str = "com.kyberion.browser_bridge";

/// A bundled file of the extension, as it is installed.
pub fn asset(name: &str) -> Option<&'static [u8]> {
    static ALL: std::sync::LazyLock<Vec<(&'static str, Vec<u8>)>> = std::sync::LazyLock::new(assets);
    ALL.iter().find(|(n, _)| *n == name).map(|(_, bytes)| bytes.as_slice())
}

fn assets() -> Vec<(&'static str, Vec<u8>)> {
    let mut manifest: Value = serde_json::from_str(include_str!("../extension/manifest.json")).expect("bundled manifest");
    manifest["key"] = json!(include_str!("extension-key.txt").trim());
    macro_rules! bundle {
        ($($name:literal),*) => {
            vec![$(($name,include_bytes!(concat!("../extension/", $name)).to_vec()),)* ("manifest.json",manifest.to_string().into_bytes())]
        }
    }
    bundle!(
        "background.js",
        "bridge-inbox.js",
        "built-in-ai.js",
        "content.js",
        "procedures/fregi-card.js",
        "procedures/index.js",
        "procedures/manifest.json",
        "operation-policy.js",
        "pii-rules.generated.js",
        "sidepanel.css",
        "sidepanel.html",
        "sidepanel.js"
    )
}

fn io(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn safe(p: &Path) -> Result<(), String> {
    if !p.is_absolute() || !p.to_str().is_some_and(|s| !s.chars().any(char::is_control)) || p.is_symlink() {
        return Err("通常の絶対パスを指定してください（リンク・制御文字は使用不可）".into());
    }
    Ok(())
}

fn deploy(dir: &Path, write: bool) -> Result<(), String> {
    safe(dir)?;
    if write {
        bridge::private_dir(dir)?;
        safe(&dir.join("procedures"))?;
        bridge::private_dir(&dir.join("procedures"))?;
    }
    for (name, bytes) in assets() {
        let file = dir.join(name);
        safe(&file)?;
        if files::read_file_at_most(&file, bytes.len() as u64).ok().as_ref() != Some(&bytes) {
            if !write {
                return Err(format!("{name} が未配置または更新待ちです。cpt-browser setup または repair を実行してください"));
            }
            files::replace_private(&file, &bytes).map_err(io)?;
        }
    }
    Ok(())
}

pub fn challenge(dir: &Path) -> Option<String> {
    files::read_text_at_most(&dir.join("setup.challenge"), 32).ok().filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn ack(dir: &Path, token: &Value) {
    if let Some(active) = challenge(dir) {
        if token.as_str() == Some(&active) {
            let _ = files::replace_private(&dir.join("setup.reply"), active.as_bytes());
        }
    }
}

// One operator at a time owns the challenge. A previous reply cannot prove liveness.
fn probe(dir: &Path, timeout: Duration) -> Result<(), String> {
    let token = cpt_client::random_hex(16)?;
    let request = dir.join("setup.challenge");
    let reply = dir.join("setup.reply");
    files::replace_private(&request, token.as_bytes()).map_err(io)?;
    let start = Instant::now();
    let result = loop {
        if files::read_text_at_most(&reply, 32).ok().as_ref() == Some(&token) {
            break Ok(());
        }
        if start.elapsed() >= timeout {
            break Err("拡張から応答がありません。拡張を有効化・再読み込みし、ブラウザを再起動して cpt-browser doctor を実行してください".into());
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    let _ = fs::remove_file(request);
    let _ = fs::remove_file(reply);
    result
}

fn connector(exe: &Path) -> String {
    format!(
        r#"[browser-bridge]
kind = "connector"
command = {}
args = ["bridge", "--mailbox", "{{secrets}}/browser-bridge", "--out", "{{work}}"]
personal = true
reads = ["bridge_observe", "bridge_infer", "bridge_notify", "bridge_inspect", "bridge_result", "bridge_history", "bridge_open", "bridge_look", "bridge_close"]
effects = {{ bridge_step = "reversible", bridge_commit = "irreversible" }}
"#,
        json!(exe)
    )
}

fn settings(c: &Cpt, exe: &Path, write: bool) -> Result<PathBuf, String> {
    let labels = c.call_bounded(&["label", "show"], "cpt.labels/1", LIMIT).map_err(|_| "CPT の管理ツリーで実行してください")?.value;
    let item =
        labels["items"].as_array().and_then(|a| a.iter().find(|v| v["compartment"] == "self")).ok_or("self がありません。本人用の self を作成してください")?;
    let folder = PathBuf::from(item["folder"].as_str().ok_or("self folder")?);
    safe(&folder)?;
    safe(&folder.join("inbox"))?;
    safe(&folder.join("inbox/browser"))?;
    let hash = item["sha256"].as_str().ok_or("self sha256")?;
    let label = item["text"].as_str().ok_or("self label")?.parse::<toml::Table>().map_err(|_| "self のラベルを確認してください")?;
    if item["label"]["personal"] != true
        || label.get("intake").and_then(|i| i.get("browser")).is_some_and(|b| b.get("kind").and_then(|k| k.as_str()) != Some("drop"))
    {
        return Err("本人用の self（personal = true）が必要です。既存の intake.browser は kind = \"drop\" のみ対応します".into());
    }
    let cfg = c.call_bounded(&["config", "get", CONFIG], "cpt.config-get/1", LIMIT).map_err(|_| "cpt config get connections.toml に失敗しました")?.value;
    let fragment = connector(exe);
    let current = cfg["text"].as_str().unwrap_or_default().parse::<toml::Table>().map_err(|_| "connections.toml の形式を確認してください")?;
    match current.get("browser-bridge") {
        Some(v) if Some(v) != fragment.parse::<toml::Table>().map_err(|_| "connector")?.get("browser-bridge") => {
            return Err("browser-bridge の既存定義が異なります。実行ファイルと権限を確認してください".into())
        }
        None if !write => return Err("browser-bridge 未登録。cpt-browser setup を実行してください".into()),
        None => {
            let edit = json!({"schema":"cpt.config-put/1","file":CONFIG,"merge":fragment,"if_sha256":cfg["sha256"].as_str().unwrap_or_default(),"if_no_conflict":true});
            let answer = c
                .send_bounded(&["config", "put"], &edit, "cpt.config-put/1", LIMIT)
                .map_err(|_| "接続設定を保存できません。権限と同時編集を確認してください")?;
            check_edit(&answer.value)?;
        }
        _ => {}
    }
    let summary = &item["label"];
    if !contains(&summary["allow"], "browser-bridge") || !contains(&summary["intake"], "browser") {
        if !write {
            return Err("self の設定が不足しています。cpt-browser setup または repair を実行してください".into());
        }
        let answer = c
            .label_edit("self", &json!({"merge":LABEL,"was":hash}))
            .map_err(|_| "self のラベルを更新できません。権限と同時編集を確認して再実行してください")?;
        check_edit(&answer)?;
    }
    Ok(folder.join("inbox/browser"))
}

fn contains(value: &Value, key: &str) -> bool {
    value.as_array().is_some_and(|a| a.iter().any(|v| v == key))
}
fn check_edit(v: &Value) -> Result<(), String> {
    if !v["conflicts"].as_array().is_some_and(Vec::is_empty) {
        return Err("CPT 設定が競合しました。設定を確認して再実行してください".into());
    }
    Ok(())
}

fn legacy_manifest_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = bridge::manifest_dirs(home);
    let (root, channels) = if cfg!(target_os = "macos") {
        (home.join("Library/Application Support"), ["Google/Chrome Beta", "Google/Chrome Canary"])
    } else {
        (home.join(".config"), ["google-chrome-beta", "google-chrome-unstable"])
    };
    dirs.extend(channels.map(|browser| root.join(browser).join("NativeMessagingHosts")));
    dirs
}

fn legacy_manifests(home: &Path) -> Result<Vec<PathBuf>, String> {
    safe(home)?;
    let mut found = Vec::new();
    for dir in legacy_manifest_dirs(home) {
        let file = dir.join(format!("{LEGACY_HOST_NAME}.json"));
        match fs::metadata(&file) {
            Ok(meta) if meta.is_file() => found.push(file),
            Ok(_) => return Err("旧ホストの登録先が通常ファイルではありません".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(e)),
        }
    }
    Ok(found)
}

fn legacy_registry_keys() -> [String; 3] {
    [r"Google\Chrome", r"Microsoft\Edge", "Chromium"].map(|browser| format!(r"HKCU\Software\{browser}\NativeMessagingHosts\{LEGACY_HOST_NAME}"))
}

fn legacy_registrations() -> Result<Vec<String>, String> {
    if cfg!(windows) {
        let mut found = Vec::new();
        for key in legacy_registry_keys() {
            let status = std::process::Command::new("reg")
                .args(["query", &key])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map_err(|e| format!("reg: {e}"))?;
            if status.success() {
                found.push(key);
            }
        }
        Ok(found)
    } else {
        let home = cpt_client::env::home().ok_or("HOME is not set")?;
        Ok(legacy_manifests(&home)?.iter().map(|file| file.display().to_string()).collect())
    }
}

fn launcher_status(host: &Path, exe: &Path, mailbox: &Path, inbox: &Path) -> Result<(), String> {
    let (name, content) = bridge::launcher(exe, mailbox, inbox);
    let script = host.join(name);
    safe(&script)?;
    if files::read_text_at_most(&script, 65536).ok().as_ref() == Some(&content) {
        Ok(())
    } else {
        Err("ホストの起動設定が異なります。対象の管理ツリーを確認し、cpt-browser repair を実行してください".into())
    }
}

// Refuse to replace a manual installation or a different configuration's launcher.
fn registrations(host: &Path, cmd: &str) -> Result<(), String> {
    let name = if cfg!(windows) { "cpt-browser-host.bat" } else { "cpt-browser-host" };
    let launcher = host.join(name);
    safe(&launcher)?;
    let expected = bridge::manifest(&launcher, ID)?;
    if cfg!(windows) {
        let target = host.join(format!("{}.json", bridge::HOST_NAME));
        let mut registered = false;
        for key in bridge::registry_keys() {
            let mut child = std::process::Command::new("reg")
                .args(["query", &key, "/ve"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(io)?;
            let output = files::read_string_at_most(child.stdout.take().ok_or("reg stdout")?, 65536);
            if child.wait().map_err(io)?.success() {
                if !output.map_err(io)?.lines().any(|line| line.split_once("REG_SZ").is_some_and(|(_, v)| Path::new(v.trim()) == target)) {
                    return Err("別のホスト登録があります。Windows の NativeMessagingHosts を確認してください".into());
                }
                registered = true;
            }
        }
        if !registered && matches!(cmd, "status" | "doctor") {
            return Err("ホスト未登録。cpt-browser setup または repair を実行してください".into());
        }
    }
    let dirs = if cfg!(windows) {
        vec![host.to_owned()]
    } else {
        bridge::manifest_dirs(&cpt_client::env::home().ok_or("HOME")?).into_iter().filter(|d| d.parent().is_some_and(Path::is_dir)).collect()
    };
    if dirs.is_empty() && cmd != "uninstall" {
        return Err("Chrome、Edge または Chromium を一度起動してから再実行してください".into());
    }
    let mut found = false;
    for dir in dirs {
        safe(&dir)?;
        let path = dir.join(format!("{}.json", bridge::HOST_NAME));
        safe(&path)?;
        if !path.try_exists().map_err(io)? {
            continue;
        }
        let manifest = files::read_file_at_most(&path, 65536).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        if manifest.as_ref() != Some(&expected) {
            return Err("別の Browser Bridge ホストが登録されています。解除せず、設定先と登録先を確認してください。".into());
        }
        found = true;
    }
    if !found && matches!(cmd, "doctor" | "status") {
        return Err("ホスト未登録。cpt-browser setup または repair を実行してください".into());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CheckState {
    Ok,
    Problem,
    Warning,
    Skipped,
}

#[derive(Debug)]
struct Check {
    name: &'static str,
    state: CheckState,
    detail: String,
}

impl Check {
    fn ok(name: &'static str, detail: impl Into<String>) -> Check {
        Check { name, state: CheckState::Ok, detail: detail.into() }
    }

    fn problem(name: &'static str, detail: impl Into<String>) -> Check {
        Check { name, state: CheckState::Problem, detail: detail.into() }
    }

    fn warning(name: &'static str, detail: impl Into<String>) -> Check {
        Check { name, state: CheckState::Warning, detail: detail.into() }
    }

    fn skipped(name: &'static str, detail: impl Into<String>) -> Check {
        Check { name, state: CheckState::Skipped, detail: detail.into() }
    }
}

#[derive(Debug)]
struct Diagnosis {
    checks: Vec<Check>,
    extension: PathBuf,
    mailbox: PathBuf,
    inbox: Option<PathBuf>,
    ready: bool,
}

fn render_report(cmd: &str, checks: &[Check], ready: bool) -> String {
    let mut lines = vec![format!("Browser Bridge {cmd}")];
    for check in checks {
        let state = match check.state {
            CheckState::Ok => "ok",
            CheckState::Problem => "problem",
            CheckState::Warning => "warn",
            CheckState::Skipped => "skip",
        };
        lines.push(format!("[{state}] {}: {}", check.name, check.detail));
    }
    if !ready {
        lines.push(
            "次: 初回は、本人用の self（personal = true）がある管理ツリーで cpt-browser setup を実行し、表示された拡張フォルダをブラウザに読み込んでください。"
                .into(),
        );
        lines.push("    設定済みなら cpt-browser repair で不足を直し、CPT の承認は cpt ext status と cpt ext accept で確認してください。".into());
    }
    lines.join("\n")
}

fn checked(result: Result<(), String>, name: &'static str, ok: &str) -> (Check, bool) {
    match result {
        Ok(()) => (Check::ok(name, ok), true),
        Err(e) => (Check::problem(name, e), false),
    }
}

fn setup_lock(base: &Path) -> Result<files::Locked, String> {
    let path = base.join("setup.lock");
    safe(&path)?;
    let file = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).map_err(|e| format!("setup.lock を開けません: {e}"))?;
    files::Locked::take(file).map_err(io)?.ok_or_else(|| "別の Browser Bridge 設定・確認が進行中です。終了後に再実行してください".into())
}

fn diagnose_read(cmd: &str, c: &Cpt, config: &Path, exe: &Path) -> Result<Diagnosis, String> {
    diagnose_with_timeout(cmd, c, config, exe, Duration::from_secs(5))
}

fn diagnose_with_timeout(cmd: &str, c: &Cpt, config: &Path, exe: &Path, timeout: Duration) -> Result<Diagnosis, String> {
    let base = config.join("browser-bridge");
    let extension = base.join("extension");
    let mailbox = config.join("secrets/self/browser-bridge");
    let host = mailbox.join("host");
    for p in [config, &base, exe, &config.join("secrets"), &config.join("secrets/self"), &mailbox, &host] {
        safe(p)?;
    }
    // Keep the snapshot stable through the reply. A missing base may appear
    // during diagnosis, but this unlocked pass must never send a challenge.
    let guard = base.try_exists().map_err(io)?.then(|| setup_lock(&base)).transpose()?;

    let mut checks = Vec::new();
    let (inbox, settings_ok) = match settings(c, exe, false) {
        Ok(inbox) => {
            checks.push(Check::ok("cpt/self", "browser-bridge の接続と self の受信設定があります"));
            (Some(inbox), true)
        }
        Err(e) => {
            checks.push(Check::problem("cpt/self", e));
            (None, false)
        }
    };

    let (check, registrations_ok) = checked(registrations(&host, cmd), "native-host", "Native Messaging host の登録があります");
    checks.push(check);

    match legacy_registrations() {
        Ok(found) if found.is_empty() => checks.push(Check::ok("legacy-bridge", "旧 Kyberion Browser Bridge のホスト登録はありません")),
        Ok(found) => checks.push(Check::warning(
            "legacy-bridge",
            format!(
                "旧 Kyberion Browser Bridge のホスト登録があります（{}）。旧拡張は無効化し、移行する場合は表示した登録を削除してください。cpt-browser uninstall は旧登録を解除しません",
                found.join(", ")
            ),
        )),
        Err(e) => checks.push(Check::warning("legacy-bridge", format!("旧 Kyberion Browser Bridge の登録を確認できません: {e}"))),
    }

    let launcher_ok = if let Some(inbox) = &inbox {
        let (check, ok) =
            checked(launcher_status(&host, exe, &mailbox, inbox), "host-launcher", "ホストの起動設定は現在の cpt-browser と受信先に一致しています");
        checks.push(check);
        ok
    } else {
        checks.push(Check::skipped("host-launcher", "cpt/self が未確認のため起動設定を照合できません"));
        false
    };

    let (check, deploy_ok) = checked(deploy(&extension, false), "extension-files", "同梱した拡張ファイルが配置されています");
    checks.push(check);

    let inbox_ok = if let Some(inbox) = &inbox {
        if inbox.is_dir() {
            checks.push(Check::ok("inbox", "受信フォルダがあります"));
            true
        } else {
            checks.push(Check::problem("inbox", "受信先がありません。cpt-browser repair を実行してください"));
            false
        }
    } else {
        checks.push(Check::skipped("inbox", "cpt/self が未確認のため受信先を特定できません"));
        false
    };

    match c.call_bounded(&["ext", "status"], "cpt.ext-status/1", LIMIT) {
        Ok(answer) if answer.value["accepted"] == true => checks.push(Check::ok("cpt-acceptance", "CPT に未承認の拡張変更はありません")),
        Ok(_) => checks.push(Check::warning("cpt-acceptance", "CPT の承認が保留です。cpt-browser onboard で全変更を確認できます。")),
        Err(e) => checks.push(Check::warning("cpt-acceptance", format!("cpt ext status を確認できません: {e}"))),
    }

    let setup_ready = settings_ok && registrations_ok && launcher_ok && deploy_ok && inbox_ok;
    if !setup_ready {
        checks.push(Check::skipped("extension-connection", "前提の確認が済んでいないため拡張への問い合わせはしません"));
    } else if guard.is_none() {
        checks.push(Check::problem("extension-connection", "診断中に設定が作成されました。再実行してください"));
    } else {
        checks.push(checked(probe(&mailbox, timeout), "extension-connection", "拡張との双方向通信を確認しました").0);
    }

    let ready = checks.iter().all(|check| check.state != CheckState::Problem);
    Ok(Diagnosis { checks, extension, mailbox, inbox, ready })
}

fn print_doctor_paths(diagnosis: &Diagnosis) {
    println!(
        "拡張 {}
ID {ID}
メールボックス {}",
        diagnosis.extension.display(),
        diagnosis.mailbox.display()
    );
    match &diagnosis.inbox {
        Some(inbox) => println!("受信先 {}", inbox.display()),
        None => println!("受信先 未確認"),
    }
}

fn run_read(cmd: &str, c: &Cpt, config: &Path, exe: &Path) -> Result<(), String> {
    if cmd == "doctor" {
        guided::paths(c, config);
        if guided::home_registered(c, config) {
            println!("ホーム側に登録があります。解除せず cpt-browser doctor --home で確認できます。 / Home registration found. Try cpt-browser doctor --home.");
        }
    }
    let diagnosis = diagnose_read(cmd, c, config, exe)?;
    println!("{}", render_report(cmd, &diagnosis.checks, diagnosis.ready));
    if cmd == "doctor" {
        print_doctor_paths(&diagnosis);
    }
    if diagnosis.ready {
        println!("Browser Bridge 接続済み（拡張との双方向通信を確認）");
        Ok(())
    } else {
        Err("Browser Bridge は未完了です。problem の項目を直して cpt-browser doctor で再確認してください".into())
    }
}

pub fn run(cmd: &str) -> Result<(), String> {
    let c = Cpt::installed().map_err(|e| e.to_string())?;
    c.require_operator("Browser Bridge").map_err(|e| e.to_string())?;
    let config = cpt_client::env::config_dir().ok_or("CPT config folder")?;
    if matches!(cmd, "status" | "doctor") {
        let exe = std::env::current_exe().map_err(io)?;
        return run_read(cmd, &c, &config, &exe);
    }
    install(cmd, &c, &config, false)
}

fn install(cmd: &str, c: &Cpt, config: &Path, guided: bool) -> Result<(), String> {
    let base = config.join("browser-bridge");
    let extension = base.join("extension");
    let mailbox = config.join("secrets/self/browser-bridge");
    let exe = std::env::current_exe().map_err(io)?;
    let write = matches!(cmd, "setup" | "repair");
    if !write && cmd != "uninstall" {
        return Err("cpt-browser setup | repair | status | doctor | uninstall".into());
    }
    for p in [config, &base, &exe, &config.join("secrets"), &config.join("secrets/self"), &mailbox, &mailbox.join("host")] {
        safe(p)?;
    }
    if write {
        bridge::private_dir(&base)?;
    }
    let _guard = setup_lock(&base)?;
    let host = mailbox.join("host");
    registrations(&host, cmd)?;
    if cmd == "uninstall" {
        for registration in bridge::uninstall()? {
            println!("解除 {registration}");
        }
        println!("拡張はブラウザで削除し、ブラウザを終了してください。CPT の設定・受信データは保持しています。");
        return Ok(());
    }
    let inbox = settings(c, &exe, true)?;
    let (name, content) = bridge::launcher(&exe, &mailbox, &inbox);
    let script = host.join(name);
    let existing = files::read_text_at_most(&script, 65536);
    if existing.as_ref().is_ok_and(|current| current != &content) && cmd == "setup" {
        return Err("既存の起動先が異なります。管理ツリーと実行ファイルを確認し、移行する場合は cpt-browser repair を実行してください".into());
    }
    deploy(&extension, true)?;
    for registration in bridge::install(&host, &exe, &mailbox, &inbox, ID)? {
        println!("登録 {registration}");
    }
    println!("chrome://extensions または edge://extensions でデベロッパーモードを有効にし、「パッケージ化されていない拡張機能を読み込む」で次のフォルダを選択してください。導入済みの場合は拡張を再読み込みしてください。\n{}\n接続確認中（120秒）。",extension.display());
    if guided {
        guided::open(&extension);
        return probe(&mailbox, Duration::from_secs(120));
    }
    let standing = c.call_bounded(&["ext", "status"], "cpt.ext-status/1", LIMIT);
    if !standing.is_ok_and(|a| a.value["accepted"] == true) {
        println!("CPT の承認を確認できません。cpt ext status で変更全体を確認し、承認する場合のみ cpt ext accept を実行してください。");
    }
    probe(&mailbox, Duration::from_secs(120))?;
    println!("Browser Bridge 接続済み（拡張との双方向通信を確認）");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployment_keeps_a_stable_manifest_and_repairs_missing_assets() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("extension");
        deploy(&dir, true).unwrap();
        let manifest = fs::read(dir.join("manifest.json")).unwrap();
        // A standalone rebuild must retain the workspace installation's key order.
        assert!(manifest.starts_with(br#"{"manifest_version":"#));
        let value: Value = serde_json::from_slice(&manifest).unwrap();
        assert_eq!(value["key"], include_str!("extension-key.txt").trim());
        for folder in ["", "procedures"] {
            for file in fs::read_dir(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/extension")).join(folder)).unwrap() {
                let file = file.unwrap();
                assert!(file.path().is_dir() || dir.join(folder).join(file.file_name()).is_file());
            }
        }
        fs::remove_file(dir.join("background.js")).unwrap();
        assert!(deploy(&dir, false).is_err());
        deploy(&dir, true).unwrap();
        deploy(&dir, false).unwrap();
        assert_eq!(fs::read(dir.join("manifest.json")).unwrap(), manifest);
    }

    #[test]
    fn a_stale_or_malformed_reply_cannot_complete_a_new_probe() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        fs::write(dir.join("setup.challenge"), "a".repeat(33)).unwrap();
        assert!(challenge(dir).is_none());
        fs::write(dir.join("setup.challenge"), "a".repeat(32)).unwrap();
        ack(dir, &json!("b".repeat(32)));
        assert!(!dir.join("setup.reply").exists());
        ack(dir, &json!("a".repeat(32)));
        assert!(probe(dir, Duration::ZERO).is_err());
        assert!(!dir.join("setup.challenge").exists() && !dir.join("setup.reply").exists());
    }

    #[test]
    fn the_host_launcher_must_match_the_current_target() {
        let t = tempfile::tempdir().unwrap();
        let host = t.path().join("host");
        let mailbox = t.path().join("mailbox");
        let inbox = t.path().join("inbox");
        let exe = t.path().join("cpt-browser");
        fs::create_dir_all(&host).unwrap();
        assert!(launcher_status(&host, &exe, &mailbox, &inbox).is_err());
        let (name, content) = bridge::launcher(&exe, &mailbox, &inbox);
        fs::write(host.join(name), content).unwrap();
        launcher_status(&host, &exe, &mailbox, &inbox).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn preflight_reports_independent_problems_before_setup() {
        use std::os::unix::fs::PermissionsExt;

        let t = tempfile::tempdir().unwrap();
        let config = t.path().join("config");
        fs::create_dir_all(&config).unwrap();
        let cpt = t.path().join("cpt");
        fs::write(
            &cpt,
            r#"#!/bin/sh
if [ "$1" = "ext" ]; then
  printf '%s\n' '{"schema":"cpt.ext-status/1","accepted":false}'
  exit 0
fi
printf '%s\n' '{"schema":"cpt.error/1","error":"no tree","kind":"not_found"}' >&2
exit 2
"#,
        )
        .unwrap();
        fs::set_permissions(&cpt, fs::Permissions::from_mode(0o755)).unwrap();
        let c = Cpt::new(&cpt).in_dir(t.path());

        let diagnosis = diagnose_read("status", &c, &config, &cpt).unwrap();
        assert!(!diagnosis.ready);
        let row = |name: &str| diagnosis.checks.iter().find(|check| check.name == name).unwrap_or_else(|| panic!("no {name} row"));
        assert_eq!(row("cpt/self").state, CheckState::Problem);
        assert!(row("cpt/self").detail.contains("CPT の管理ツリー"));
        assert_eq!(row("host-launcher").state, CheckState::Skipped);
        assert_eq!(row("extension-files").state, CheckState::Problem);
        assert_eq!(row("inbox").state, CheckState::Skipped);
        assert_eq!(row("cpt-acceptance").state, CheckState::Warning);
        assert_eq!(row("extension-connection").state, CheckState::Skipped);
        assert!(!config.join("secrets/self/browser-bridge/setup.challenge").exists(), "an incomplete setup is not probed");

        let base = config.join("browser-bridge");
        assert!(!base.exists());
        fs::create_dir(&base).unwrap();
        let _guard = setup_lock(&base).unwrap();
        for cmd in ["status", "doctor"] {
            assert!(diagnose_read(cmd, &c, &config, &cpt).unwrap_err().contains("進行中"));
        }

        let report = render_report("status", &diagnosis.checks, diagnosis.ready);
        for text in ["cpt/self", "native-host", "extension-files", "cpt-acceptance", "cpt-browser setup", "cpt ext status"] {
            assert!(report.contains(text), "{text} not in {report}");
        }
    }

    #[test]
    fn legacy_host_registration_is_detected_without_touching_it() {
        if cfg!(windows) {
            let keys = legacy_registry_keys();
            assert_eq!(keys.len(), 3);
            assert!(keys.iter().all(|key| key.starts_with(r"HKCU\Software\") && key.ends_with(LEGACY_HOST_NAME)));
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dirs = legacy_manifest_dirs(t.path());
        let legacy = dirs[0].join(format!("{LEGACY_HOST_NAME}.json"));
        fs::create_dir_all(dirs[0].as_path()).unwrap();
        fs::write(&legacy, "{}").unwrap();
        let edge = dirs.iter().find(|dir| dir.parent().is_some_and(|p| p.ends_with("Microsoft Edge") || p.ends_with("microsoft-edge"))).unwrap();
        fs::create_dir_all(edge).unwrap();
        let edge_file = edge.join(format!("{LEGACY_HOST_NAME}.json"));
        fs::write(&edge_file, "{}").unwrap();
        assert_eq!(legacy_manifests(t.path()).unwrap(), vec![legacy.clone(), edge_file]);
        assert!(legacy.is_file(), "detection never removes the legacy registration");
        fs::create_dir_all(dirs[2].join(format!("{LEGACY_HOST_NAME}.json"))).unwrap();
        assert!(legacy_manifests(t.path()).is_err());
    }

    #[test]
    fn a_ready_report_does_not_keep_setup_instructions() {
        let checks = vec![Check::ok("extension-connection", "拡張との双方向通信を確認しました"), Check::warning("cpt-acceptance", "CPT の承認が保留です")];
        let ready = render_report("status", &checks, true);
        assert!(ready.contains("[ok] extension-connection") && ready.contains("[warn] cpt-acceptance") && !ready.contains("次:"), "{ready}");
        let incomplete = render_report("status", &checks, false);
        assert!(incomplete.contains("cpt-browser setup"), "{incomplete}");
    }

    #[test]
    fn one_probe_owns_the_slot_until_it_finishes() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("setup.lock");
        let open = || fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&path).unwrap();
        let guard = files::Locked::take(open()).unwrap().unwrap();
        assert!(files::Locked::take(open()).unwrap().is_none());
        drop(guard);
        assert!(files::Locked::take(open()).unwrap().is_some());
    }
}
