use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use serde_json::{json, Value};
use std::{cell::Cell, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_tungstenite::tungstenite::{
    client::IntoClientRequest, http::header::AUTHORIZATION, protocol::WebSocketConfig, Message,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HOST: &str = "api.openai.com";
const INPUT_CHUNK: usize = 9600; // 200 ms at 24 kHz, PCM16 mono.
const OUTPUT_CHUNK: usize = 640; // 20 ms at 16 kHz, PCM16 mono.

#[derive(Clone, Copy)]
enum Session<'a> {
    Translation { target: &'a str },
    Duplex { model: &'a str, language: &'a str },
}

impl Session<'_> {
    fn start(self) -> (Value, &'static str) {
        match self {
            Self::Translation { target } => (
                json!({"type":"session.update","session":{"audio":{"output":{"language":target}}}}),
                "session.updated",
            ),
            Self::Duplex { model, language } => (
                json!({"type":"session.start","session":{
                    "model":model,
                    "instructions":format!("Have a concise spoken conversation. Reply in language {language}. Stay within the conversation without delegating tasks or taking external actions."),
                    "audio":{"format":{"type":"audio/pcm","rate":24000},"output":{"voice":"marin"}},
                    "delegation":{"type":"client"},
                }}),
                "session.started",
            ),
        }
    }

    fn audio(self, pcm: &[u8]) -> Message {
        let kind = match self {
            Self::Translation { .. } => "session.input_audio_buffer.append",
            Self::Duplex { .. } => "session.input_audio.append",
        };
        message(json!({"type":kind,"audio":STANDARD.encode(pcm)}))
    }
}

fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let [abi, _id, mode, model, source, target] = args.as_slice() else {
        return Err("expected CPT voice stream arguments".into());
    };
    if abi != "cpt.voice-stream/1"
        || std::env::var("CPT_VOICE_DESTINATION").as_deref() != Ok(HOST)
        || !model_identifier(model)
    {
        return Err("invalid OpenAI voice profile or unauthorized destination".into());
    }
    let (session, path) = match mode.as_str() {
        "translation" if identifier(target, 24) => (
            Session::Translation { target },
            format!("/v1/realtime/translations?model={model}"),
        ),
        "duplex" if target.is_empty() && identifier(source, 24) => (
            Session::Duplex {
                model,
                language: source,
            },
            "/v1/live/sessions".to_owned(),
        ),
        _ => return Err("unsupported OpenAI voice mode or language".into()),
    };
    let secret = match std::env::var("OPENAI_API_KEY") {
        Ok(value) if !value.trim().is_empty() => value,
        _ => {
            use std::io::Write;
            let body = br#"{"type":"startup_error","code":"missing_credentials"}"#;
            let mut stdout = std::io::stdout().lock();
            stdout.write_all(&[2])?;
            stdout.write_all(&(body.len() as u32).to_le_bytes())?;
            stdout.write_all(body)?;
            stdout.flush()?;
            return Err("OPENAI_API_KEY is required".into());
        }
    };
    let mut request = format!("wss://{HOST}{path}").into_client_request()?;
    request.headers_mut().insert(
        AUTHORIZATION,
        format!("Bearer {secret}")
            .parse()
            .map_err(|_| "invalid API authorization")?,
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        let config = WebSocketConfig::default()
            .max_message_size(Some(256 * 1024))
            .max_frame_size(Some(256 * 1024))
            .max_write_buffer_size(512 * 1024);
        let (socket, _) = tokio::time::timeout(
            Duration::from_secs(8),
            tokio_tungstenite::connect_async_with_config(request, Some(config), false),
        )
        .await
        .map_err(|_| "OpenAI voice WebSocket connection timed out")?
        .map_err(|_| "OpenAI voice WebSocket connection rejected")?;
        let (sink, stream) = socket.split();
        tokio::time::timeout(
            Duration::from_secs(70),
            bridge(
                sink,
                stream,
                tokio::io::stdin(),
                tokio::io::stdout(),
                session,
            ),
        )
        .await
        .map_err(|_| "OpenAI voice session timed out")?
    });
    runtime.shutdown_background();
    result
}

fn model_identifier(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn identifier(value: &str, max: usize) -> bool {
    (1..=max).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

// Preserve the fractional phase across wire frames. Linear interpolation suffices
// for the initial speech adapter; it does not provide a band-limited conversion.
struct Resample {
    input: u64,
    output: u64,
    previous: i16,
    next: u64,
    index: u64,
}

impl Resample {
    fn new(input: u64, output: u64) -> Self {
        Self {
            input,
            output,
            previous: 0,
            next: 0,
            index: 0,
        }
    }

    fn append(&mut self, pcm: &[u8], result: &mut Vec<u8>) -> Result<()> {
        if !pcm.len().is_multiple_of(2) {
            return Err("incomplete PCM16 sample".into());
        }
        for pair in pcm.as_chunks::<2>().0 {
            let current = i16::from_le_bytes(*pair);
            let at = self.index * self.output;
            while self.next <= at {
                let distance = (at - self.next) as i32;
                let sample = if distance == 0 {
                    current
                } else {
                    let output = self.output as i32;
                    ((i32::from(current) * (output - distance)
                        + i32::from(self.previous) * distance)
                        / output) as i16
                };
                result.extend_from_slice(&sample.to_le_bytes());
                self.next += self.input;
            }
            self.index += 1;
            self.previous = current;
        }
        Ok(())
    }
}

async fn bridge(
    mut sink: impl Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
    mut stream: impl Stream<Item = tokio_tungstenite::tungstenite::Result<Message>> + Unpin,
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
    session: Session<'_>,
) -> Result<()> {
    let (start, ready_event) = session.start();
    sink.send(message(start)).await?;
    // Wait for provider acceptance before feeding the input stream.
    loop {
        match event(stream.next().await)?
            .as_ref()
            .and_then(|v| v["type"].as_str())
        {
            Some(kind) if kind == ready_event => break,
            Some("session.created") | None => {}
            _ => return Err("unexpected OpenAI voice event during setup".into()),
        }
    }
    packet(&mut output, 2, br#"{"type":"ready"}"#).await?;
    let closing = Cell::new(false);
    let send = async {
        let mut samples = Vec::with_capacity(INPUT_CHUNK + OUTPUT_CHUNK * 2);
        let mut rate = Resample::new(16_000, 24_000);
        let mut expected = 0;
        loop {
            let kind = input.read_u8().await?;
            let size = input.read_u32_le().await? as usize;
            match (kind, size) {
                (1, 18..=656) => {
                    let seq = input.read_u64_le().await?;
                    let clock = input.read_u64_le().await?;
                    if seq != expected || clock != seq * 20 || !size.is_multiple_of(2) {
                        return Err("invalid CPT input sequence or format".into());
                    }
                    expected += 1;
                    let mut pcm = [0; OUTPUT_CHUNK];
                    input.read_exact(&mut pcm[..size - 16]).await?;
                    rate.append(&pcm[..size - 16], &mut samples)?;
                    let batch = match session {
                        Session::Duplex { .. } => samples.len(),
                        Session::Translation { .. } if samples.len() >= INPUT_CHUNK => INPUT_CHUNK,
                        _ => 0,
                    };
                    if batch != 0 {
                        sink.send(session.audio(&samples[..batch])).await?;
                        samples.drain(..batch);
                    }
                }
                (2, 14) => {
                    let mut raw = [0; 14];
                    input.read_exact(&mut raw).await?;
                    if &raw != br#"{"type":"end"}"# {
                        return Err("unexpected CPT control event".into());
                    }
                    if !samples.is_empty() {
                        sink.send(session.audio(&samples)).await?;
                    }
                    closing.set(true);
                    sink.send(message(json!({"type":"session.close"}))).await?;
                    return Ok::<(), Box<dyn std::error::Error>>(());
                }
                _ => return Err("invalid CPT stream packet".into()),
            }
        }
    };
    let receive = async {
        let mut rate = Resample::new(24_000, 16_000);
        let mut audio = Vec::with_capacity(INPUT_CHUNK);
        let mut sequence = 0_u64;
        let mut caption = 0_u64;
        let mut text_buffer = String::new();
        loop {
            let Some(event) = event(stream.next().await)? else {
                continue;
            };
            match event["type"].as_str() {
                Some("session.output_audio.delta") => {
                    if event
                        .get("sample_rate")
                        .is_some_and(|v| v.as_u64() != Some(24000))
                        || event.get("channels").is_some_and(|v| v.as_u64() != Some(1))
                    {
                        return Err("unsupported translation audio format".into());
                    }
                    let pcm =
                        STANDARD.decode(event["delta"].as_str().ok_or("missing audio delta")?)?;
                    rate.append(&pcm, &mut audio)?;
                    let split = audio.len() / OUTPUT_CHUNK * OUTPUT_CHUNK;
                    for chunk in audio[..split].as_chunks::<OUTPUT_CHUNK>().0 {
                        emit_audio(&mut output, sequence, chunk).await?;
                        sequence += 1;
                    }
                    audio.drain(..split);
                }
                Some("session.output_transcript.delta") => {
                    if let Some(text) = event["delta"].as_str() {
                        text_buffer.push_str(text);
                        if text_buffer.len() > 8192 {
                            return Err("translation subtitle exceeded limit".into());
                        }
                        if text_buffer.trim().is_empty() {
                            continue;
                        }
                        packet(
                            &mut output,
                            2,
                            &serde_json::to_vec(
                                &json!({"type":"caption","seq":caption,"text":text_buffer}),
                            )?,
                        )
                        .await?;
                        caption += 1;
                        text_buffer.clear();
                    }
                }
                Some("session.delegation.created") => {
                    return Err(
                        "OpenAI voice session requested unsupported client delegation".into(),
                    );
                }
                Some("session.closed") if closing.get() => {
                    if matches!(session, Session::Duplex { .. })
                        && event["reason"] != "close_requested"
                    {
                        return Err("OpenAI Live did not confirm application close".into());
                    }

                    if !audio.is_empty() {
                        emit_audio(&mut output, sequence, &audio).await?;
                    }
                    if let Some(seconds) = event["usage"]["seconds"].as_f64() {
                        packet(
                            &mut output,
                            2,
                            &serde_json::to_vec(&json!({"type":"usage","seconds":seconds}))?,
                        )
                        .await?;
                    }
                    packet(&mut output, 2, br#"{"type":"end"}"#).await?;
                    return Ok::<(), Box<dyn std::error::Error>>(());
                }
                Some("session.closed") => {
                    return Err("provider closed while input was active".into())
                }
                _ => {}
            }
        }
    };
    futures_util::try_join!(send, receive)?;
    Ok(())
}

fn event(frame: Option<tokio_tungstenite::tungstenite::Result<Message>>) -> Result<Option<Value>> {
    match frame.transpose()? {
        Some(Message::Text(text)) => {
            let value: Value = serde_json::from_str(&text)?;
            if value["type"] == "error" {
                return Err("OpenAI voice provider returned an API error".into());
            }
            Ok(Some(value))
        }
        None | Some(Message::Close(_)) => {
            Err("OpenAI voice disconnected without session.closed".into())
        }
        _ => Ok(None),
    }
}

fn message(body: Value) -> Message {
    Message::Text(body.to_string().into())
}

async fn emit_audio(output: &mut (impl AsyncWrite + Unpin), seq: u64, pcm: &[u8]) -> Result<()> {
    let mut frame = [0; 16 + OUTPUT_CHUNK];
    frame[..8].copy_from_slice(&seq.to_le_bytes());
    frame[8..16].copy_from_slice(&(seq * 20).to_le_bytes());
    frame[16..16 + pcm.len()].copy_from_slice(pcm);
    packet(output, 1, &frame[..16 + pcm.len()]).await
}

async fn packet(output: &mut (impl AsyncWrite + Unpin), kind: u8, body: &[u8]) -> Result<()> {
    if body.len() > 8192 {
        return Err("translation output packet too large".into());
    }
    output.write_u8(kind).await?;
    output.write_u32_le(body.len() as u32).await?;
    output.write_all(body).await?;
    output.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::{tungstenite::protocol::Role, WebSocketStream};

    #[test]
    fn sends_pcm_and_waits_for_final_translation() -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let (a, b) = tokio::io::duplex(32 * 1024);
                let (sink, stream) = WebSocketStream::from_raw_socket(a, Role::Client, None)
                    .await
                    .split();
                let mut provider = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
                let mut input = Vec::new();
                for seq in 0_u64..11 {
                    emit_audio(&mut input, seq, &10_i16.to_le_bytes().repeat(320)).await?;
                }
                packet(&mut input, 2, br#"{"type":"end"}"#).await?;
                let mut output = Vec::new();
                let model = async {
                    let setup = event(provider.next().await)?.unwrap();
                    assert_eq!(setup["session"]["audio"]["output"]["language"], "en");
                    provider
                        .send(message(json!({"type":"session.updated"})))
                        .await?;
                    let first = event(provider.next().await)?.unwrap();
                    assert_eq!(first["type"], "session.input_audio_buffer.append");
                    assert_eq!(
                        STANDARD.decode(first["audio"].as_str().unwrap())?,
                        10_i16.to_le_bytes().repeat(4800)
                    );
                    let last = event(provider.next().await)?.unwrap();
                    assert_eq!(STANDARD.decode(last["audio"].as_str().unwrap())?.len(), 958);
                    assert_eq!(
                        event(provider.next().await)?.unwrap()["type"],
                        "session.close"
                    );
                    provider
                        .send(message(
                            json!({"type":"session.output_transcript.delta","delta":" " }),
                        ))
                        .await?;
                    provider
                        .send(message(
                            json!({"type":"session.output_transcript.delta","delta":"three" }),
                        ))
                        .await?;
                    provider
                        .send(message(json!({
                            "type":"session.output_audio.delta",
                            "delta":STANDARD.encode(15_i16.to_le_bytes().repeat(480)),
                            "sample_rate":24000,"channels":1,
                        })))
                        .await?;
                    provider
                        .send(message(json!({"type":"session.closed"})))
                        .await?;
                    Ok::<(), Box<dyn std::error::Error>>(())
                };
                tokio::time::timeout(Duration::from_secs(2), async {
                    futures_util::try_join!(
                        bridge(
                            sink,
                            stream,
                            input.as_slice(),
                            &mut output,
                            Session::Translation { target: "en" }
                        ),
                        model
                    )
                })
                .await??;
                let mut bytes = output.as_slice();
                assert_eq!(bytes.read_u8().await?, 2);
                assert_eq!(bytes.read_u32_le().await?, 16);
                assert_eq!(&bytes[..16], br#"{"type":"ready"}"#);
                bytes = &bytes[16..];
                assert_eq!(bytes.read_u8().await?, 2);
                let caption_len = bytes.read_u32_le().await? as usize;
                assert_eq!(
                    serde_json::from_slice::<Value>(&bytes[..caption_len])?["text"],
                    " three"
                );
                bytes = &bytes[caption_len..];
                assert_eq!(bytes.read_u8().await?, 1);
                assert_eq!(bytes.read_u32_le().await?, 656);
                assert_eq!(bytes.read_u64_le().await?, 0);
                assert_eq!(bytes.read_u64_le().await?, 0);
                assert_eq!(&bytes[..640], 15_i16.to_le_bytes().repeat(320));
                assert_eq!(&bytes[645..], br#"{"type":"end"}"#);
                Ok(())
            })
    }

    #[test]
    fn duplex_delivers_output_while_capture_is_active() -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let (a, b) = tokio::io::duplex(8192);
                let (sink, stream) = WebSocketStream::from_raw_socket(a, Role::Client, None)
                    .await
                    .split();
                let mut provider = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
                let (input, mut capture) = tokio::io::duplex(8192);
                let (output, mut playback) = tokio::io::duplex(8192);
                let model = async {
                    let start = event(provider.next().await)?.unwrap();
                    assert_eq!(start["type"], "session.start");
                    assert_eq!(start["session"]["model"], "model-from-profile");
                    assert_eq!(start["session"]["delegation"]["type"], "client");
                    assert!(start["session"]["instructions"]
                        .as_str()
                        .unwrap()
                        .contains("ja"));
                    provider
                        .send(message(json!({"type":"session.started"})))
                        .await?;
                    let first = event(provider.next().await)?.unwrap();
                    assert_eq!(first["type"], "session.input_audio.append");
                    assert_eq!(
                        STANDARD.decode(first["audio"].as_str().unwrap())?,
                        11_i16.to_le_bytes().repeat(479)
                    );
                    provider
                        .send(message(json!({
                            "type":"session.output_audio.delta",
                            "delta":STANDARD.encode(22_i16.to_le_bytes().repeat(480)),
                        })))
                        .await?;
                    let second = event(provider.next().await)?.unwrap();
                    assert_eq!(second["type"], "session.input_audio.append");
                    assert_eq!(
                        STANDARD.decode(second["audio"].as_str().unwrap())?,
                        11_i16.to_le_bytes().repeat(480)
                    );
                    assert_eq!(
                        event(provider.next().await)?.unwrap()["type"],
                        "session.close"
                    );
                    provider
                        .send(message(
                            json!({"type":"session.closed","reason":"close_requested"}),
                        ))
                        .await?;
                    Ok::<(), Box<dyn std::error::Error>>(())
                };
                let device = async {
                    assert_eq!(playback.read_u8().await?, 2);
                    assert_eq!(playback.read_u32_le().await?, 16);
                    let mut ready = [0; 16];
                    playback.read_exact(&mut ready).await?;
                    assert_eq!(&ready, br#"{"type":"ready"}"#);
                    let pcm = 11_i16.to_le_bytes().repeat(320);
                    emit_audio(&mut capture, 0, &pcm).await?;
                    // The second input can only be sent after the first output is emitted.
                    assert_eq!(playback.read_u8().await?, 1);
                    assert_eq!(playback.read_u32_le().await?, 656);
                    assert_eq!(playback.read_u64_le().await?, 0);
                    assert_eq!(playback.read_u64_le().await?, 0);
                    let mut audio = [0; 640];
                    playback.read_exact(&mut audio).await?;
                    assert_eq!(audio.as_slice(), 22_i16.to_le_bytes().repeat(320));
                    emit_audio(&mut capture, 1, &pcm).await?;
                    packet(&mut capture, 2, br#"{"type":"end"}"#).await?;
                    assert_eq!(playback.read_u8().await?, 2);
                    assert_eq!(playback.read_u32_le().await?, 14);
                    let mut end = [0; 14];
                    playback.read_exact(&mut end).await?;
                    assert_eq!(&end, br#"{"type":"end"}"#);
                    Ok::<(), Box<dyn std::error::Error>>(())
                };
                tokio::time::timeout(Duration::from_secs(2), async {
                    futures_util::try_join!(
                        bridge(
                            sink,
                            stream,
                            input,
                            output,
                            Session::Duplex {
                                model: "model-from-profile",
                                language: "ja",
                            }
                        ),
                        model,
                        device
                    )
                })
                .await??;
                Ok(())
            })
    }

    #[test]
    fn accepts_versioned_model_ids_without_query_delimiters() {
        assert!(model_identifier("gpt-live-1.1"));
        assert!(model_identifier("gpt-realtime-translate"));
        assert!(!model_identifier("model&other=value"));
    }

    #[test]
    fn closed_socket_without_confirmation_is_a_failure() {
        assert!(event(Some(Ok(Message::Close(None)))).is_err());
        assert!(event(None).is_err());
        assert!(event(Some(Ok(message(
            json!({"type":"error","error":{"message":"private"}})
        ))))
        .is_err());
    }

    #[test]
    fn interrupted_provider_does_not_confirm_partial_audio() -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                for disconnect_while_capturing in [true, false] {
                    let (a, b) = tokio::io::duplex(8192);
                    let (sink, stream) = WebSocketStream::from_raw_socket(a, Role::Client, None)
                        .await
                        .split();
                    let mut provider =
                        WebSocketStream::from_raw_socket(b, Role::Server, None).await;
                    let (input, mut capture) = tokio::io::duplex(8192);
                    let mut output = Vec::new();
                    let model = async {
                        assert_eq!(
                            event(provider.next().await)?.unwrap()["type"],
                            "session.update"
                        );
                        provider
                            .send(message(json!({"type":"session.updated"})))
                            .await?;
                        if !disconnect_while_capturing {
                            packet(&mut capture, 2, br#"{"type":"end"}"#).await?;
                            assert_eq!(
                                event(provider.next().await)?.unwrap()["type"],
                                "session.close"
                            );
                        }
                        provider
                            .send(message(json!({
                                "type": "session.output_audio.delta",
                                "delta": STANDARD.encode(22_i16.to_le_bytes().repeat(480)),
                            })))
                            .await?;
                        provider.send(Message::Close(None)).await?;
                        Ok::<(), Box<dyn std::error::Error>>(())
                    };
                    let (result, provider_result) =
                        tokio::time::timeout(Duration::from_secs(2), async {
                            tokio::join!(
                                bridge(
                                    sink,
                                    stream,
                                    input,
                                    &mut output,
                                    Session::Translation { target: "en" }
                                ),
                                model,
                            )
                        })
                        .await?;
                    provider_result?;
                    assert!(result.is_err());
                    let mut expected = Vec::new();
                    packet(&mut expected, 2, br#"{"type":"ready"}"#).await?;
                    emit_audio(&mut expected, 0, &22_i16.to_le_bytes().repeat(320)).await?;
                    assert_eq!(
                        output, expected,
                        "partial output must contain neither usage nor end"
                    );
                }
                Ok(())
            })
    }
}
