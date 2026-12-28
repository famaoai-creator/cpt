//! One child per stream. A retry always starts a new session, never replays input.
use super::{reply, Result, BAD, FAILED, INVALID, MAX};
use serde_json::Value;
use std::{
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    time::timeout,
};

#[derive(Default)]
struct Progress {
    frames: u64,
    utterance: u64,
    last_seq: Option<u64>,
    pending_caption: bool,
    terminal: Option<Value>,
}

impl Progress {
    fn check(&mut self, op: &str, frame: Value) -> Result<Option<Value>> {
        self.frames += 1;
        let body = &frame["result"];
        if self.terminal.is_some() {
            return Err(INVALID);
        }
        if op == "listen" && body["end"] == true {
            if self.pending_caption {
                return Err(INVALID);
            }
            self.terminal = Some(frame);
            return Ok(None);
        }
        let done = body["final"].as_bool().ok_or(INVALID)?;
        if op == "stream" {
            if self.frames > 1025 {
                return Err(INVALID);
            }
            if done {
                self.terminal = Some(frame);
                return Ok(None);
            }
        } else {
            let seq = body["seq"].as_u64().ok_or(INVALID)?;
            let start = body["startMs"].as_u64().ok_or(INVALID)?;
            let end = body["endMs"].as_u64().ok_or(INVALID)?;
            if self.frames > 500000
                || self.last_seq.is_some_and(|s| s >= seq)
                || start > end
                || end > 14401000
                || body["utterance"].as_u64() != Some(self.utterance)
            {
                return Err(INVALID);
            }
            self.last_seq = Some(seq);
            self.pending_caption = !done;
            if done {
                self.utterance += 1;
            }
        }
        Ok(Some(frame))
    }
}

async fn send_audio(input: &mut tokio::process::ChildStdin) -> Result<()> {
    const LIMIT: u64 = 16000 * 2 * 60 * 60 * 4;
    let mut stdin = tokio::io::stdin().take(LIMIT + 1);
    let mut buf = [0u8; 3200];
    let mut total = 0;
    loop {
        let n = stdin.read(&mut buf).await.map_err(|_| FAILED)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > LIMIT {
            return Err(BAD);
        }
        timeout(Duration::from_secs(15), input.write_all(&buf[..n])).await.map_err(|_| FAILED)?.map_err(|_| FAILED)?;
    }
    if total == 0 || !total.is_multiple_of(2) {
        return Err(BAD);
    }
    Ok(())
}

async fn exchange(command: Command, op: &str, prompt: Option<Vec<u8>>) -> Result<()> {
    let mut child = tokio::process::Command::from(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| FAILED)?;
    let mut input = child.stdin.take().ok_or(FAILED)?;
    let mut output = BufReader::new(child.stdout.take().ok_or(FAILED)?);
    let sent = tokio::sync::Notify::new();
    let closed = std::cell::Cell::new(false);
    let send = async {
        if let Some(bytes) = prompt {
            timeout(Duration::from_secs(15), input.write_all(&bytes)).await.map_err(|_| FAILED)?.map_err(|_| FAILED)?;
        } else {
            send_audio(&mut input).await?;
        }
        closed.set(true);
        sent.notify_one();
        drop(input);
        Ok(())
    };
    let read = async {
        let mut progress = Progress::default();
        let mut stdout = tokio::io::stdout();
        loop {
            let mut bytes = Vec::new();
            let n = (&mut output).take(MAX + 1).read_until(b'\n', &mut bytes).await.map_err(|_| FAILED)?;
            if n == 0 {
                break;
            }
            if n as u64 > MAX || bytes.last() != Some(&b'\n') {
                return Err(INVALID);
            }
            let frame = reply(op, &bytes, &Value::Null)?;
            if let Some(value) = progress.check(op, frame)? {
                stdout.write_all(format!("{value}\n").as_bytes()).await.map_err(|_| FAILED)?;
                stdout.flush().await.map_err(|_| FAILED)?;
            }
        }
        if !closed.get() {
            return Err(INVALID);
        }
        if !child.wait().await.map_err(|_| FAILED)?.success() {
            return Err(FAILED);
        }
        if progress.terminal.is_none() {
            return Err(INVALID);
        }
        Ok(progress.terminal)
    };
    // Even a long-running recognizer has a short drain budget after EOF.
    let drain = async {
        sent.notified().await;
        tokio::time::sleep(Duration::from_secs(60)).await;
    };
    let (_, last) = tokio::select! {
        result=async {tokio::try_join!(send,read)}=>result?,
        _=drain=>return Err(FAILED),
    };
    if let Some(frame) = last {
        println!("{frame}");
    }
    Ok(())
}

pub(super) fn run(command: Command, op: &str, prompt: Option<Vec<u8>>) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|_| FAILED)?;
    let result = rt.block_on(async {
        tokio::select! {
            _=tokio::signal::ctrl_c()=>Err("local AI stream cancelled"),
            outcome=timeout(Duration::from_secs(if op=="listen"{14465}else{60}),exchange(command,op,prompt))=>outcome.unwrap_or(Err(FAILED))
        }
    });
    rt.shutdown_background();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn a_clean_end_requires_no_unfinished_caption() {
        let end = json!({"result":{"end":true}});
        let mut silence = Progress::default();
        assert!(silence.check("listen", end.clone()).unwrap().is_none());
        let mut state = Progress::default();
        let caption = |seq, done| json!({"result":{"seq":seq,"utterance":0,"final":done,"startMs":0,"endMs":100}});
        assert!(state.check("listen", caption(0, false)).is_ok());
        assert_eq!(state.check("listen", end.clone()), Err(INVALID));
        assert!(state.check("listen", caption(1, true)).is_ok());
        assert!(state.check("listen", end).unwrap().is_none());
    }
    #[test]
    fn no_reordered_partial_or_duplicate_final() {
        let mut state = Progress::default();
        let frame = |seq: u64, done: bool| json!({"result":{"seq":seq,"utterance":0,"final":done,"startMs":0,"endMs":100}});
        assert!(state.check("listen", frame(0, false)).is_ok());
        assert!(state.check("listen", frame(0, false)).is_err());
        assert!(state.check("listen", frame(1, true)).is_ok());
        assert!(state.check("listen", frame(2, true)).is_err());
        assert!(state.check("listen", json!({"result":{"end":true}})).unwrap().is_none());
        assert!(state.check("listen", json!({"result":{"end":true}})).is_err());
        let mut state = Progress::default();
        assert!(state.check("stream", frame(1, true)).unwrap().is_none());
        assert!(state.check("stream", frame(2, true)).is_err());
    }
}
