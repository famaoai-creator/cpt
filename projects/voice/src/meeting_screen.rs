use super::{meeting, required, stream::join_streams, Cpt, Result};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_REPLY_BYTES: u64 = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    schema: String,
    lines: Vec<String>,
}

async fn recognize(command: &str, env: &[String], language: &str, png: Vec<u8>) -> Result<Reply> {
    let mut child = super::worker(command, env)
        .args(["cpt.meeting-screen-ocr/1", language])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    tokio::time::timeout(Duration::from_secs(20), async {
        let mut stdin = child.stdin.take().ok_or("missing screen OCR stdin")?;
        let send = async move {
            stdin.write_all(&png).await?;
            stdin.shutdown().await?;
            Ok(())
        };
        let stdout = child.stdout.take().ok_or("missing screen OCR stdout")?;
        let mut bytes = Vec::new();
        let receive = async {
            stdout
                .take(MAX_REPLY_BYTES + 1)
                .read_to_end(&mut bytes)
                .await?;
            if bytes.len() as u64 > MAX_REPLY_BYTES {
                return Err("screen OCR response exceeded its size limit".into());
            }
            Ok(())
        };
        join_streams(send, receive).await?;
        if !child.wait().await?.success() {
            return Err("screen OCR worker failed".into());
        }
        let reply: Reply = serde_json::from_slice(&bytes)?;
        if reply.schema != "cpt.meeting-screen-ocr/1"
            || reply.lines.len() > 128
            || reply
                .lines
                .iter()
                .any(|line| line.trim().is_empty() || line.len() > 2048)
        {
            return Err("invalid screen OCR response".into());
        }
        Ok(reply)
    })
    .await
    .map_err(|_| "screen OCR worker timed out")?
}

fn verified_png(folder: &Path, artifact: &Value) -> Result<Vec<u8>> {
    let file = meeting::recording(folder, required(artifact, "file")?)?;
    let mut bytes = Vec::new();
    std::fs::File::open(file)?
        .take(MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || format!("{:x}", Sha256::digest(&bytes)) != required(artifact, "sha256")?
    {
        return Err("screen image is invalid or differs from its audited revision".into());
    }
    Ok(bytes)
}

pub(super) fn render(
    config: &Value,
    folder: &Path,
    evidence: &Value,
    artifacts: &[Value],
    markdown: &mut String,
) -> Result<()> {
    let command = Cpt::path_setting(config, "command")?;
    let env = super::worker_env(config)?;
    let language = required(config, "language")?;
    let start = evidence["start_unix"]
        .as_u64()
        .ok_or("meeting start missing")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    writeln!(markdown, "\n## 共有画面（自動読み取り）\n")?;
    let mut found = false;
    for artifact in artifacts
        .iter()
        .filter(|artifact| artifact["kind"] == "window")
    {
        found = true;
        let name = meeting::memo_text(required(artifact, "file")?);
        let elapsed = artifact["slot"]
            .as_u64()
            .and_then(|slot| slot.checked_sub(start))
            .ok_or("invalid screen recording slot")?;
        writeln!(markdown, "- 会議開始から {elapsed} 秒の枠、`{name}`")?;
        if artifact["status"] != "verified" {
            writeln!(markdown, "  - 照合できないため読み取り対象外")?;
            continue;
        }
        let png = verified_png(folder, artifact)?;
        let reply = runtime.block_on(recognize(command, &env, language, png))?;
        if reply.lines.is_empty() {
            writeln!(markdown, "  - 認識できた文字なし")?;
        }
        for line in reply.lines {
            writeln!(markdown, "  > {}", meeting::memo_text(&line))?;
        }
    }
    if !found {
        writeln!(markdown, "共有画面の記録なし")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn opens_only_the_hashed_screen_revision() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().canonicalize().unwrap();
        let png = b"\x89PNG\r\n\x1a\nfixture image";
        let original = folder.join("screen.png");
        std::fs::write(&original, png).unwrap();
        let artifact = json!({
            "file": "screen.png",
            "sha256": format!("{:x}", Sha256::digest(png)),
        });
        assert_eq!(verified_png(&folder, &artifact).unwrap(), png);
        std::fs::write(&original, b"\x89PNG\r\n\x1a\ntampered image").unwrap();
        assert!(verified_png(&folder, &artifact).is_err());
    }
}
