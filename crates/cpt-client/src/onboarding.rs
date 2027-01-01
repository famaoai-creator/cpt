//! Terminal setup shared by companion programs. CPT still decides each request.
use crate::{files, is_sha256, name, Cpt};
use serde_json::Value;
use std::io::{self, IsTerminal, Write};

pub fn terminal() -> Result<(), String> {
    if io::stdin().is_terminal() && io::stderr().is_terminal() {
        Ok(())
    } else {
        Err("Open a terminal to review setup. 端末で設定を確認してください。".into())
    }
}

/// Never take a decision from a pipe, an empty answer or a translated default.
pub fn confirm(question: &str) -> Result<bool, String> {
    terminal()?;
    eprint!("{question} [y/N] ");
    io::stderr().flush().map_err(|e| e.to_string())?;
    let answer = files::read_line_at_most(&mut io::stdin().lock(), 32).map_err(|e| e.to_string())?;
    Ok(matches!(answer.unwrap_or_default().trim().to_ascii_lowercase().as_str(), "y" | "yes" | "はい"))
}

fn review(changes: &Value) -> Result<Option<&str>, String> {
    let invalid = "Incomplete configuration review. 設定差分を確認できません。";
    let items = changes["items"].as_array().ok_or(invalid)?;
    if changes["accepted"].as_bool() != Some(items.is_empty()) {
        return Err(invalid.into());
    }
    if items.is_empty() {
        return Ok(None);
    }
    if items.iter().any(|i| i["more"] != 0 || !i["file"].is_string() || !i["change"].is_string()) {
        return Err("Review the full changes with cpt ext changes. 変更内容が省略されています。".into());
    }
    changes["fingerprint"].as_str().filter(|s| is_sha256(s)).map(Some).ok_or_else(|| invalid.into())
}

/// Show only CPT's redacted differences. Never rebuild the fingerprint between
/// showing and accepting, even if another program edits the same files.
pub fn review_changes(c: &Cpt) -> Result<(), String> {
    terminal()?;
    c.require_operator("setup").map_err(|e| e.to_string())?;
    let changes = c.call_bounded(&["ext", "changes"], "cpt.ext-changes/1", 1 << 20).map_err(|e| e.to_string())?.value;
    let Some(shown) = review(&changes)? else { return Ok(()) };
    eprintln!("承認待ちの全変更 / All pending changes");
    for row in changes["items"].as_array().into_iter().flatten() {
        let line = format!("{} {}", row["change"], row["file"]);
        eprintln!("{}", safe(&line));
        if row["guards"] == true {
            eprintln!("  権限に関わる変更 / Controls access");
        }
        if row["items"].is_null() {
            eprintln!("  内容は非表示 / Contents not shown. SHA256 {}", safe(&row["sha256"].to_string()));
        }
        if let Some(entries) = row["items"].as_array() {
            for item in entries {
                let line = format!("{}   {} → {}", item["path"], item["was"], item["now"]);
                eprintln!("  {}", safe(&line));
            }
        }
    }
    if !confirm("すべての変更を承認しますか？ 停止中の処理も再開できます。 / Accept all changes and allow paused work to resume?")?
    {
        return Err("承認保留。再実行で続けられます。 / Pending. Run again to resume.".into());
    }
    let accepted = c.call_terminal(&["ext", "accept", "--shown", shown], "cpt.ext-accept/1").map_err(|e| e.to_string())?;
    if accepted.value["accepted"] != true {
        return Err("承認を確認できません。 / Acceptance not confirmed.".into());
    }
    Ok(())
}

fn safe(line: &str) -> String {
    line.replace(name::control, "�")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_a_complete_snapshot_can_be_accepted() {
        let digest = "a".repeat(64);
        let mut snapshot = json!({"items":[{"file":"x","more":0,"change":"added"}],"accepted":false,"fingerprint":digest});
        assert_eq!(review(&snapshot).unwrap(), Some(digest.as_str()));
        snapshot["items"][0]["more"] = json!(1);
        assert!(review(&snapshot).is_err());
        snapshot["items"] = json!([]);
        assert!(review(&snapshot).is_err());
        snapshot["accepted"] = json!(true);
        assert_eq!(review(&snapshot).unwrap(), None);
        assert!(!safe("a\x1b[1m").contains('\x1b'));
    }
}
