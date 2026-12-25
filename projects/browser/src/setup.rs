//! Operator setup through the public CPT client. Never edit core files directly.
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
        "operation-policy.js",
        "pii-rules.generated.js",
        "sidepanel.css",
        "sidepanel.html",
        "sidepanel.js"
    )
}

fn io(e: std::io::Error) -> String {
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
    }
    for (name, bytes) in assets() {
        let file = dir.join(name);
        safe(&file)?;
        if files::read_file_at_most(&file, bytes.len() as u64).ok().as_ref() != Some(&bytes) {
            if !write {
                return Err(format!("{name} が未配置または更新待ちです。cpt-browser repair を実行してください"));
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
            return Err("self の設定が不足しています。cpt-browser repair を実行してください".into());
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
            return Err("ホスト未登録。cpt-browser repair を実行してください".into());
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
            return Err("別の Browser Bridge ホストが登録されています。移行する場合は登録を確認し、cpt-browser uninstall-host で解除してください".into());
        }
        found = true;
    }
    if !found && matches!(cmd, "doctor" | "status") {
        return Err("ホスト未登録。cpt-browser repair を実行してください".into());
    }
    Ok(())
}

pub fn run(cmd: &str) -> Result<(), String> {
    let c = Cpt::installed().map_err(|e| e.to_string())?;
    c.require_operator("Browser Bridge").map_err(|e| e.to_string())?;
    let config = cpt_client::env::config_dir().ok_or("CPT config folder")?;
    let base = config.join("browser-bridge");
    let extension = base.join("extension");
    let mailbox = config.join("secrets/self/browser-bridge");
    let exe = std::env::current_exe().map_err(io)?;
    let write = matches!(cmd, "setup" | "repair");
    for p in [&config, &base, &exe, &config.join("secrets"), &config.join("secrets/self"), &mailbox, &mailbox.join("host")] {
        safe(p)?;
    }
    if write {
        bridge::private_dir(&base)?;
    }
    safe(&base.join("setup.lock"))?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(base.join("setup.lock"))
        .map_err(|_| "cpt-browser setup を先に実行してください")?;
    let _guard = files::Locked::take(lock).map_err(io)?.ok_or("別の Browser Bridge 設定・確認が進行中です")?;
    let host = mailbox.join("host");
    registrations(&host, cmd)?;
    if cmd == "uninstall" {
        for registration in bridge::uninstall()? {
            println!("解除 {registration}");
        }
        println!("拡張はブラウザで削除し、ブラウザを終了してください。CPT の設定・受信データは保持しています。");
        return Ok(());
    }
    let inbox = settings(&c, &exe, write)?;
    let (name, content) = bridge::launcher(&exe, &mailbox, &inbox);
    let script = host.join(name);
    let existing = files::read_text_at_most(&script, 65536);
    if existing.as_ref().is_ok_and(|current| current != &content) && cmd == "setup" {
        return Err("既存の起動先が異なります。管理ツリーと実行ファイルを確認し、移行する場合は cpt-browser repair を実行してください".into());
    }
    if !write && existing.ok().as_ref() != Some(&content) {
        return Err("ホストの起動設定が異なります。対象の管理ツリーを確認し、cpt-browser repair を実行してください".into());
    }
    deploy(&extension, write)?;
    if write {
        for registration in bridge::install(&host, &exe, &mailbox, &inbox, ID)? {
            println!("登録 {registration}");
        }
        println!("chrome://extensions または edge://extensions でデベロッパーモードを有効にし、「パッケージ化されていない拡張機能を読み込む」で次のフォルダを選択してください。導入済みの場合は拡張を再読み込みしてください。\n{}\n接続確認中（120秒）。",extension.display());
    } else if cmd == "doctor" {
        println!("拡張 {}\nID {ID}\n受信先 {}", extension.display(), inbox.display());
        if !inbox.is_dir() {
            return Err("受信先がありません。cpt-browser repair を実行してください".into());
        }
    }
    let standing = c.call_bounded(&["ext", "status"], "cpt.ext-status/1", LIMIT);
    if !standing.is_ok_and(|a| a.value["accepted"] == true) {
        println!("CPT の承認を確認できません。cpt ext status で変更全体を確認し、承認する場合のみ cpt ext accept を実行してください。");
    }
    probe(&mailbox, Duration::from_secs(if write { 120 } else { 5 }))?;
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
        let value: Value = serde_json::from_slice(&manifest).unwrap();
        assert_eq!(value["key"], include_str!("extension-key.txt").trim());
        for file in fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/extension")).unwrap() {
            assert!(dir.join(file.unwrap().file_name()).is_file());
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
