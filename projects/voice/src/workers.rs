//! Shared process protocol for one-shot and persistent JSON stages.
use super::persistent_worker::{structured_worker_error, PersistentWorker};
use super::{required, stream::join_streams, Result};
use cpt_client::Cpt;
use serde_json::{json, Value};
use std::{ffi::OsStr, path::Path, process::Stdio, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;

pub(super) const MAX_TEXT: usize = 32 * 1024;
pub(super) fn timeout_seconds(config: &Value, key: &str, default: u64, maximum: u64) -> Result<Duration> {
    let seconds = match config.get(key) {
        None => default,
        Some(value) => value.as_u64().filter(|seconds| (1..=maximum).contains(seconds)).ok_or(format!("{key} must be between 1 and {maximum} seconds"))?,
    };
    Ok(Duration::from_secs(seconds))
}

pub(super) fn timeout_message(action: &str, timeout: Duration) -> String {
    let seconds = timeout.as_secs();
    format!("{action} timed out after {seconds} second{}", if seconds == 1 { "" } else { "s" })
}

pub(super) struct Worker<'a> {
    command: &'a str,
    pub(super) model: &'a str,
    history_turns: usize,
    persistent: bool,
    startup_timeout: Duration,
    env: Vec<String>,
}

impl<'a> Worker<'a> {
    pub(super) fn new(config: &'a Value) -> Result<Self> {
        Ok(Self {
            command: Cpt::path_setting(config, "command")?,
            model: required(config, "model")?,
            history_turns: config
                .get("history_turns")
                .map(|value| value.as_u64().filter(|count| *count <= 16).ok_or("history_turns must be an integer from 0 to 16"))
                .transpose()?
                .unwrap_or(0) as usize,
            persistent: config.get("persistent").map_or(Some(false), Value::as_bool).ok_or("persistent must be boolean")?,
            startup_timeout: timeout_seconds(config, "startup_timeout_seconds", 30, 300)?,
            env: super::worker_env(config)?,
        })
    }

    pub(super) fn startup_budget(&self) -> Duration {
        if self.persistent {
            self.startup_timeout
        } else {
            Duration::ZERO
        }
    }

    pub(super) async fn start_persistent(&self, abi: &str, extra_args: &[&str], kind: &str) -> Result<Option<PersistentWorker>> {
        if !self.persistent {
            return Ok(None);
        }
        let mut args = Vec::with_capacity(extra_args.len() + 2);
        args.push(abi);
        args.push(self.model);
        args.extend_from_slice(extra_args);
        let worker = tokio::time::timeout(self.startup_timeout, PersistentWorker::start(self.command, &args, &self.env))
            .await
            .map_err(|_| timeout_message(&format!("persistent {kind} startup"), self.startup_timeout))??;
        Ok(Some(worker))
    }

    async fn session(&self, abi: &'static str, args: &[&str], kind: &str) -> Result<Session<'_, 'a>> {
        let persistent = self.start_persistent(abi, args, kind).await?;
        Ok(Session { worker: self, persistent: Mutex::new(persistent) })
    }
    pub(super) async fn reasoner(&self, language: &str) -> Result<Reasoner<'_, 'a>> {
        Ok(Reasoner(self.session("cpt.voice-reason-stream/1", &[language], "reasoner").await?))
    }
    pub(super) async fn speech(&self, language: &str) -> Result<Speech<'_, 'a>> {
        Ok(Speech(self.session("cpt.voice-tts-stream/1", &[language], "TTS").await?))
    }
    pub(super) async fn translator(&self, source: &str, target: &str) -> Result<Translator<'_, 'a>> {
        Ok(Translator(self.session("cpt.voice-text-translate-stream/1", &[source, target], "translator").await?))
    }
    pub(super) async fn call(&self, abi: &str, language: &str, text: &str, args: &[&OsStr]) -> Result<Vec<u8>> {
        self.call_json(abi, language, json!({"text": text}), args).await
    }

    async fn call_json(&self, abi: &str, language: &str, input: Value, args: &[&OsStr]) -> Result<Vec<u8>> {
        if input["text"].as_str().is_none_or(|text| text.len() > MAX_TEXT) {
            return Err("turn text exceeded 32 KiB".into());
        }
        let mut command = super::worker(self.command, &self.env);
        command.args([abi, self.model, language]).args(args);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
        let mut stdin = child.stdin.take().ok_or("missing worker stdin")?;
        let request = serde_json::to_vec(&input)?;
        let send = async move {
            let result = async {
                stdin.write_all(&request).await?;
                stdin.shutdown().await
            }
            .await;
            match result {
                Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                result => result,
            }?;
            Ok(())
        };
        let mut response = Vec::new();
        let stdout = child.stdout.take().ok_or("missing worker stdout")?;
        let read = async {
            stdout.take(MAX_TEXT as u64 + 1).read_to_end(&mut response).await?;
            if response.len() > MAX_TEXT {
                return Err(format!("{abi} worker output exceeded 32 KiB").into());
            }
            Ok(())
        };
        join_streams(send, read).await?;
        let failed = !child.wait().await?.success();
        if let Some(message) = structured_worker_error(&response) {
            return Err(format!("{abi} worker failed: {message}").into());
        }
        if failed {
            return Err(format!("{abi} worker failed").into());
        }
        Ok(response)
    }
}

struct Session<'w, 'c> {
    worker: &'w Worker<'c>,
    persistent: Mutex<Option<PersistentWorker>>,
}
impl Session<'_, '_> {
    async fn request(&self, abi: &str, language: &str, request: Value, args: &[&OsStr], limit: usize) -> Result<Vec<u8>> {
        if !self.worker.persistent {
            return self.worker.call_json(abi, language, request, args).await;
        }
        if request["text"].as_str().is_none_or(|text| text.len() > MAX_TEXT) {
            return Err("turn text exceeded 32 KiB".into());
        }
        self.persistent.lock().await.as_mut().ok_or("persistent worker is closed")?.exchange(&request, limit).await
    }
    async fn finish(&self) -> Result<()> {
        if let Some(worker) = self.persistent.lock().await.take() {
            worker.finish().await?;
        }
        Ok(())
    }
}

pub(super) struct Reasoner<'w, 'c>(Session<'w, 'c>);
impl Reasoner<'_, '_> {
    pub(super) fn history_turns(&self) -> usize {
        self.0.worker.history_turns
    }
    pub(super) async fn reason(&self, language: &str, request: Value) -> Result<Vec<u8>> {
        self.0.request("cpt.voice-reason/1", language, request, &[], 12 * MAX_TEXT + 1024).await
    }
    pub(super) async fn finish(&self) -> Result<()> {
        self.0.finish().await
    }
}

pub(super) struct Translator<'w, 'c>(Session<'w, 'c>);
impl Translator<'_, '_> {
    pub(super) async fn translate(&self, source: &str, target: &str, text: &str) -> Result<Vec<u8>> {
        self.0.request("cpt.voice-text-translate/1", source, json!({"text":text}), &[OsStr::new(target)], MAX_TEXT).await
    }
    pub(super) async fn finish(&self) -> Result<()> {
        self.0.finish().await
    }
}

pub(super) struct Speech<'w, 'c>(Session<'w, 'c>);
impl Speech<'_, '_> {
    pub(super) async fn synthesize(&self, language: &str, text: &str, output: &Path) -> Result<()> {
        let mut request = json!({"text":text});
        if self.0.worker.persistent {
            let path = output.to_str().filter(|p| p.len() <= 1024).ok_or("persistent TTS output path is not UTF-8 within 1024 bytes")?;
            request["output"] = json!(path);
        }
        let reply = self.0.request("cpt.voice-tts/1", language, request, &[output.as_os_str()], 8 * MAX_TEXT + 8192).await?;
        if self.0.worker.persistent && serde_json::from_slice::<Value>(&reply)?["schema"] != "cpt.voice-tts-done/1" {
            return Err("invalid persistent TTS response".into());
        }
        Ok(())
    }
    pub(super) async fn finish(&self) -> Result<()> {
        self.0.finish().await
    }
}
