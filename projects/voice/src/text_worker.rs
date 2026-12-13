use super::Result;
use serde_json::Value;
use std::{process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};

pub(super) struct PersistentTextWorker {
    process: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

pub(super) fn structured_worker_error(line: &[u8]) -> Option<String> {
    let value = serde_json::from_slice::<Value>(line).ok()?;
    if value["type"] != "error" {
        return None;
    }
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .filter(|message| !message.is_empty() && message.len() <= 1024 && !message.chars().any(char::is_control))
        .unwrap_or("unspecified error")
        .to_owned();
    Some(message)
}

fn worker_error(line: &[u8]) -> Option<String> {
    structured_worker_error(line).map(|message| format!("persistent text worker failed: {message}"))
}

impl PersistentTextWorker {
    pub(super) async fn start(command: &str, args: &[&str], env: &[String]) -> Result<Self> {
        let mut process =
            super::worker(command, env).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
        let stdin = process.stdin.take().ok_or("text worker stdin unavailable")?;
        let stdout = BufReader::new(process.stdout.take().ok_or("text worker stdout unavailable")?);
        let mut worker = Self { process, stdin, stdout };
        let ready = worker.line().await?;
        if let Some(error) = worker_error(&ready) {
            return Err(error.into());
        }
        if serde_json::from_slice::<Value>(&ready)?["type"] != "ready" {
            return Err("text worker did not confirm readiness".into());
        }
        Ok(worker)
    }

    async fn line(&mut self) -> Result<Vec<u8>> {
        let mut line = Vec::new();
        let length = (&mut self.stdout).take(32 * 1024 + 1).read_until(b'\n', &mut line).await?;
        if length == 0 || length > 32 * 1024 || line.last() != Some(&b'\n') {
            return Err("invalid persistent text worker response size or terminator".into());
        }
        Ok(line)
    }

    pub(super) async fn exchange(&mut self, input: &Value, max_request: usize) -> Result<Vec<u8>> {
        let mut request = serde_json::to_vec(input)?;
        if request.len() > max_request {
            return Err("persistent text worker request exceeded its size limit".into());
        }
        request.push(b'\n');
        if let Err(error) = self.stdin.write_all(&request).await {
            // A worker can report failure and close stdin immediately after ready.
            // Only a structured error can supersede the failed write.
            if error.kind() == std::io::ErrorKind::BrokenPipe {
                if let Some(message) = self.line().await.ok().as_deref().and_then(worker_error) {
                    return Err(message.into());
                }
            }
            return Err(error.into());
        }
        let response = self.line().await?;
        if let Some(error) = worker_error(&response) {
            return Err(error.into());
        }
        Ok(response)
    }

    pub(super) async fn finish(self) -> Result<()> {
        let Self { mut process, stdin, mut stdout } = self;
        drop(stdin);
        let mut extra = [0];
        let status = tokio::time::timeout(Duration::from_secs(3), async {
            if stdout.read(&mut extra).await? != 0 {
                return Err("persistent text worker sent an unexpected final result".into());
            }
            Ok::<_, Box<dyn std::error::Error>>(process.wait().await?)
        })
        .await
        .map_err(|_| "persistent text worker did not exit")??;
        if !status.success() {
            return Err("persistent text worker exited unsuccessfully".into());
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reuses_one_worker_and_requires_clean_eof() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let script = r#"
                printf '%s\n' '{"type":"ready"}'
                i=0
                while IFS= read -r line; do
                    i=$((i + 1))
                    printf '{"turn":%s}\n' "$i"
                done
            "#;
            let mut worker = PersistentTextWorker::start("/bin/sh", &["-c", script], &[]).await.unwrap();
            for turn in [1, 2] {
                let reply = worker.exchange(&json!({"text": "hi"}), 1024).await.unwrap();
                assert_eq!(serde_json::from_slice::<Value>(&reply).unwrap(), json!({"turn": turn}));
            }
            worker.finish().await.unwrap();

            let script = format!("{script}\nprintf 'unexpected\\n'");
            let worker = PersistentTextWorker::start("/bin/sh", &["-c", &script], &[]).await.unwrap();
            assert!(worker.finish().await.is_err());
        });
    }

    #[test]
    fn error_after_ready_survives_a_closed_input_pipe() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let script = r#"printf '%s\n' '{"type":"ready"}' '{"type":"error","message":"model lost"}'; exit 7"#;
            let mut worker = PersistentTextWorker::start("/bin/sh", &["-c", script], &[]).await.unwrap();
            worker.process.wait().await.unwrap();
            let error = worker.exchange(&json!({"text":"hi"}), 1024).await.unwrap_err();
            assert!(error.to_string().contains("model lost"), "{error}");
        });
    }

    #[test]
    fn structured_worker_errors_become_the_session_error() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let startup = r#"printf '%s\n' '{"type":"error","message":"bad model"}'"#;
            let error = match PersistentTextWorker::start("/bin/sh", &["-c", startup], &[]).await {
                Ok(_) => panic!("a startup error unexpectedly started"),
                Err(error) => error,
            };
            assert!(error.to_string().contains("bad model"), "{error}");

            let runtime_error = r#"
                printf '%s\n' '{"type":"ready"}'
                while IFS= read -r line; do
                    printf '%s\n' '{"type":"error","message":"synthesis failed"}'
                done
            "#;
            let mut worker = PersistentTextWorker::start("/bin/sh", &["-c", runtime_error], &[]).await.unwrap();
            let error = worker.exchange(&json!({"text": "hi"}), 1024).await.unwrap_err();
            assert!(error.to_string().contains("synthesis failed"), "{error}");
        });
    }
}
