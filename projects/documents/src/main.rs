#![forbid(unsafe_code)]

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::error::Error;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = match args.as_slice() {
        [flag, cpt, rest @ ..] if flag == "--settings" => {
            let settings = cpt_client::Cpt::new(cpt).extension_settings("documents")?;
            let mut configured = vec![
                cpt.clone(),
                cpt_client::Cpt::path_setting(&settings, "folder")?.into(),
            ];
            configured.extend_from_slice(rest);
            configured
        }
        _ => args,
    };
    let [cpt, folder, input, rest @ ..] = args.as_slice() else {
        return Err("usage: cpt-documents <absolute-cpt> <compartment-dir> <input> [--into <work-artifact>]".into());
    };
    if !Path::new(cpt).is_absolute() {
        return Err("CPT executable must be an absolute path".into());
    }
    if input.starts_with('-') {
        return Err("prefix relative input names beginning with '-' with './'".into());
    }
    let start = Instant::now();
    let mut command = Command::new(cpt);
    command
        .current_dir(folder)
        .args(["read", "--json", "--local", input]);
    if let [flag, path] = rest {
        if flag != "--into" {
            return Err("expected --into <work-artifact>".into());
        }
        command.args([flag, path]);
    } else if !rest.is_empty() {
        return Err("expected --into <work-artifact>".into());
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    const MAX_OUTPUT: u64 = 16 * 1024 * 1024;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .ok_or("missing CPT output")?
        .take(MAX_OUTPUT + 1)
        .read_to_end(&mut bytes);
    let oversized = bytes.len() as u64 > MAX_OUTPUT;
    if read.is_err() || oversized {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    if oversized || !status.success() {
        return Err("CPT document extraction failed or exceeded the output limit".into());
    }
    let mut extracted: Value = serde_json::from_slice(&bytes)?;
    if !rest.is_empty() {
        if extracted["schema"] != "cpt.document-artifact/1" {
            return Err("invalid CPT document artifact response".into());
        }
        extracted["elapsed_ms"] = json!(start.elapsed().as_millis());
        println!("{extracted}");
        return Ok(());
    }
    let contents = &extracted["results"][0];
    if extracted["schema"] != "cpt.act/1"
        || extracted["verb"] != "read"
        || contents["builtin"] != true
        || !extracted["derived_from"].is_array()
        || !extracted["compartment"].is_string()
    {
        return Err("invalid CPT document extraction response".into());
    }
    let text = contents["text"].as_str().ok_or("missing extracted text")?;
    let out = json!({
        "schema": "cpt.document-text/1", "source": {
            "compartment": extracted["compartment"], "path": extracted["input"],
            "derived_from": extracted["derived_from"]
        },
        "engine": contents["engine"], "text_sha256": format!("{:x}", Sha256::digest(text.as_bytes())),
        "lines": text.lines().count(), "words": text.split_whitespace().count(),
        "elapsed_ms": start.elapsed().as_millis(), "text": text
    });
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &out)?;
    writeln!(stdout)?;
    Ok(())
}
