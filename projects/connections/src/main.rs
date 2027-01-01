#![forbid(unsafe_code)]

use serde_json::{json, Value};
use std::error::Error;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The endpoint the channel's token may go to: cpt's one check of that. The refusal does not
/// repeat the URL, which may hold the credentials it is refused for.
fn endpoint(raw: &str) -> Result<ureq::http::Uri> {
    cpt_client::endpoint::api_base(raw).map_err(|why| format!("channel endpoint: {why} (credentials go in the CPT secret store)"))?;
    Ok(raw.parse()?)
}

fn backend(url: &str) -> Result<()> {
    let uri = endpoint(url)?;
    const MAX_REQUEST: u64 = 64 * 1024;
    const MAX_RESPONSE: u64 = 2 * 1024 * 1024;
    let mut request = Vec::new();
    io::stdin().lock().take(MAX_REQUEST + 1).read_to_end(&mut request)?;
    if request.len() as u64 > MAX_REQUEST {
        return Err("channel request exceeded size limit".into());
    }
    let input: Value = serde_json::from_slice(&request)?;
    let op = input["op"].as_str();
    if input["schema"] != "cpt.channel/1" {
        return Err("unsupported channel protocol version".into());
    }
    let required = match op {
        Some("send") => ["to", "text"].as_slice(),
        Some("read") => ["from"].as_slice(),
        _ => return Err("unsupported channel operation".into()),
    };
    if required.iter().any(|field| !input[field].as_str().is_some_and(|text| !text.is_empty())) {
        return Err("channel request is missing a required field".into());
    }
    let agent: ureq::Agent =
        ureq::Agent::config_builder().proxy(None).max_redirects(0).timeout_global(Some(Duration::from_secs(15))).http_status_as_error(false).build().into();
    let mut post = agent.post(uri);
    if let Ok(token) = std::env::var(cpt_client::env::CHANNEL_TOKEN) {
        post = post.header("Authorization", format!("Bearer {token}"));
    }
    let mut response = post.send_json(&input).map_err(|_| "channel transport failed")?;
    if !response.status().is_success() {
        return Err(format!("channel endpoint responded with HTTP {}", response.status()).into());
    }
    let answer: Value =
        response.body_mut().with_config().limit(MAX_RESPONSE).read_json().map_err(|_| "channel endpoint returned an invalid or oversized response")?;
    let reduced = if op == Some("send") {
        let receipt = answer["id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 200 && !id.chars().any(|ch| ch.is_control() || ch.is_whitespace()))
            .ok_or("channel endpoint did not return a valid receipt")?;
        json!({"id": receipt})
    } else {
        let messages = answer["messages"].as_array().ok_or("channel endpoint has no message list")?;
        if messages.len() > 1000 {
            return Err("channel endpoint returned too many messages".into());
        }
        json!({"messages": messages})
    };
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &reduced)?;
    writeln!(stdout)?;
    Ok(())
}

fn run() -> Result<ExitCode> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args = match args.as_slice() {
        [flag, cpt, rest @ ..] if flag == "--settings" => {
            let settings = cpt_client::Cpt::new(cpt).extension_settings("connections")?;
            let mut configured = vec![cpt.clone(), cpt_client::Cpt::path_setting(&settings, "folder")?.into()];
            configured.extend_from_slice(rest);
            configured
        }
        _ => args,
    };
    if let [verb, url] = args.as_slice() {
        if verb == "backend" {
            backend(url)?;
            return Ok(ExitCode::SUCCESS);
        }
    }
    let [cpt, folder, verb, rest @ ..] = args.as_slice() else {
        return Err("usage: cpt-connections <absolute-cpt> <compartment-dir> <draft|draft-work|inspect|status|confirm|reconcile> [...] | backend <url>".into());
    };
    if !Path::new(cpt).is_absolute() {
        return Err("CPT executable must be an absolute path".into());
    }
    cpt_client::Cpt::new(cpt).in_dir(folder).require_operator("connection coordination")?;
    let mut args = vec!["send"];
    match (verb.as_str(), rest) {
        ("draft", [reference, channel, destination, path]) => {
            args.extend(["--prepare", channel.as_str(), destination.as_str(), "--ref", reference.as_str(), "--file", path.as_str()]);
        }
        ("draft-work", [channel, destination, work, criterion]) => {
            args.extend([verb, channel, destination, work, criterion].map(String::as_str));
        }
        ("inspect" | "status", [id]) => {
            args.extend([verb, id].map(String::as_str));
        }
        ("reconcile", [id, receipt]) => {
            args.extend([verb, id, receipt].map(String::as_str));
        }
        ("confirm", [id, hash, expiry]) => {
            args.extend([verb, id, hash, expiry].map(String::as_str));
        }
        _ => return Err("invalid connection command or arguments".into()),
    }
    // CPT answers (and may ask the person) at this terminal, as the client runs it.
    let mut command = cpt_client::Cpt::new(cpt).in_dir(folder).command(&args);
    let status = command.status()?;
    Ok(if status.success() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

fn main() -> Result<ExitCode> {
    run()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_token_goes_only_where_cpt_sends_secrets() {
        for ok in ["https://gateway.example/cpt", "http://localhost:8080/cpt", "http://127.0.0.1:8080", "http://[::1]:8080/cpt"] {
            assert!(super::endpoint(ok).is_ok(), "{ok}");
        }
        for bad in [
            "http://gateway.example/cpt",
            "http://localhost.evil.example/cpt",
            "http://127.0.0.1@evil.example/cpt",
            "http://127.0.0.2:8080/cpt",
            "https://user:pass@gateway.example/cpt",
            "https://gateway.example/cpt?token=x",
            "https://gateway.example/cpt#x",
            "ftp://127.0.0.1/cpt",
        ] {
            let error = super::endpoint(bad).unwrap_err().to_string();
            assert!(error.contains("127.0.0.1") && !error.contains("user:pass"), "{bad}: {error}");
        }
    }
}
