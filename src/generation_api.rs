//! Media transports for explicitly enabled API connections. No provider-controlled
//! URL is fetched. A video job can only select a single path segment on this API.
use crate::generation_jobs::{Action, Handle};
use crate::{
    connect::{Agent, Kind},
    perceive::{Env, Verb},
    CompartmentId,
};
use cpt_perception::media::{self, Authentication, Post};
use cpt_perception::GenerationModel;
use serde_json::{json, Value};
use std::{
    io::Read,
    path::Path,
    time::{Duration, Instant},
};

pub(crate) fn resolve(connection: Option<&Kind>, verb: Verb) -> Result<GenerationModel, String> {
    let Some(Kind::Llm { agent: Agent::Builtin("api"), settings, choice, contract, .. }) = connection else {
        return Err("expected an API LLM connection".into());
    };
    if !media::supported(settings) || contract.routing {
        return Err("requires a supported generation protocol and a fixed model".into());
    }
    let model =
        choice.pick(None, None)?.0.filter(|m| !m.trim().is_empty() && m.len() <= 256 && !m.contains(['*', '\r', '\n'])).ok_or("missing concrete model")?;
    let (api, url) = media::resolve(settings, &model, verb)?;
    let uri: ureq::http::Uri = url.parse().map_err(|_| "invalid API URL")?;
    let local = matches!(uri.host(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if uri.authority().is_none_or(|a| a.as_str().contains('@'))
        || uri.query().is_some()
        || url.contains(['#', '\\'])
        || !(uri.scheme_str() == Some("https") || (local && uri.scheme_str() == Some("http")))
    {
        return Err("use HTTPS or loopback HTTP without credentials, query or fragment".into());
    }
    if settings.contains_key("key_command") || settings.contains_key("headers") || settings.get("auth").is_some_and(|a| a != "bearer") {
        return Err("generation supports bearer key_secret without custom headers".into());
    }
    let key_secret = settings
        .get("key_secret")
        .map(|v| {
            let name = v.as_str().ok_or("invalid key_secret")?;
            crate::secrets::valid_name(name)?;
            Ok::<_, String>(name.to_owned())
        })
        .transpose()?;
    Ok(GenerationModel { model, url, api, key_secret })
}

struct Client<'a> {
    model: &'a GenerationModel,
    key: Option<String>,
    deadline: Instant,
}

impl Client<'_> {
    fn request(&self, path: &str, body: Option<(&str, &[u8])>) -> Result<ureq::Body, String> {
        let remaining = self.deadline.checked_duration_since(Instant::now()).ok_or("generation timed out")?;
        let agent: ureq::Agent = ureq::Agent::config_builder().max_redirects(0).timeout_global(Some(remaining)).http_status_as_error(false).build().into();
        let url = format!("{}/{path}", self.model.url);
        let (header, auth) = match self.model.api.authentication() {
            Authentication::Bearer => ("Authorization", self.key.as_ref().map(|k| format!("Bearer {k}"))),
            Authentication::ApiKey(name) => (name, self.key.clone()),
        };
        let response = if let Some((mime, data)) = body {
            let mut req = agent.post(&url).header("Content-Type", mime);
            if let Some(key) = auth {
                req = req.header(header, key);
            }
            req.send(data)
        } else {
            let mut req = agent.get(&url);
            if let Some(key) = auth {
                req = req.header(header, key);
            }
            req.call()
        }
        .map_err(|_| "generation request failed or timed out")?;
        if !response.status().is_success() {
            return Err(format!("generation API returned HTTP {}", response.status().as_u16()));
        }
        Ok(response.into_body())
    }

    fn json(&self, path: &str, body: Option<(&str, &[u8])>, limit: u64) -> Result<Value, String> {
        self.request(path, body)?.with_config().limit(limit).read_json().map_err(|_| "invalid or oversized generation response".into())
    }

    fn post(&self, post: Post, limit: u64) -> Result<Value, String> {
        self.json(&post.path, Some((&post.mime, &post.body)), limit)
    }

    fn video(&self, prompt: &str, request: &Request, mut handle: Option<&mut Handle>) -> Result<Option<(Vec<u8>, Value)>, String> {
        let action = request.action;
        let model = &self.model.model;
        let api = self.model.api;
        let (id, mut job) = if action.new_request() {
            let reply = self.post(self.model.video_request(prompt, request.reference.map(|(_, b)| b), request.edit)?, 1 << 20)?;
            (api.operation_id(&reply)?.to_owned(), reply)
        } else {
            let id = handle.as_ref().ok_or("missing generation receipt")?.remote().to_owned();
            let reply = self.json(&api.operation_path(model, &id)?, None, 1 << 20)?;
            (id, reply)
        };
        let path = api.operation_path(model, &id)?;
        // Preserve a valid operation ID even when the provider introduces a new status.
        if *action == Action::Submit {
            handle.as_deref_mut().ok_or("missing generation receipt")?.record_submitted(&id)?;
        }
        let mut delay = 1;
        loop {
            if api.operation_id(&job)? != id {
                return Err("video job id changed".into());
            }
            let (status, progress) = api.progress(&job)?;
            if let Some(h) = handle.as_deref_mut() {
                h.update(&id, status, progress)?;
            }
            if !action.writes() {
                return Ok(None);
            }
            match status {
                "failed" => return Err("video generation failed".into()),
                "completed" => break,
                _ => {
                    let pause = Duration::from_secs(delay).min(self.deadline.saturating_duration_since(Instant::now()));
                    let wake = Instant::now() + pause;
                    while let Some(remaining) = wake.checked_duration_since(Instant::now()) {
                        std::thread::sleep(remaining.min(Duration::from_secs(1)));
                        if let Some(h) = handle.as_ref() {
                            h.active()?;
                        }
                    }
                    delay = (delay * 2).min(10);
                    job = self.json(&path, None, 1 << 20)?;
                }
            }
        }
        let (path, usage) = api.content(&self.model.url, &path, &job)?;
        self.download(&path, usage).map(Some)
    }

    fn download(&self, path: &str, usage: Value) -> Result<(Vec<u8>, Value), String> {
        let bytes = self.request(path, None)?.with_config().limit(256 << 20).read_to_vec().map_err(|_| "invalid or oversized video")?;
        if !mp4(&bytes) {
            return Err("invalid MP4 container".into());
        }
        Ok((bytes, usage))
    }
}

// Walk only the fixed ISO BMFF path to the track handler. No codec decoding.
pub(crate) fn mp4(data: &[u8]) -> bool {
    data.get(4..8) == Some(b"ftyp") && has_box(data, &[b"moov", b"trak", b"mdia", b"hdlr"]) && has_box(data, &[b"mdat"])
}

fn has_box(mut data: &[u8], path: &[&[u8; 4]]) -> bool {
    let mut found = false;
    while data.len() >= 8 {
        let (len, header) = match u32::from_be_bytes(data[..4].try_into().unwrap()) {
            0 => (data.len() as u64, 8),
            1 if data.len() >= 16 => (u64::from_be_bytes(data[8..16].try_into().unwrap()), 16),
            n => (n as u64, 8),
        };
        if len < header || len > data.len() as u64 {
            return false;
        }
        let body = &data[header as usize..len as usize];
        let kind = &data[4..8];
        if kind == b"ftyp" && body.len() < 8 {
            return false;
        }
        if kind == path[0] {
            found |= match kind {
                b"hdlr" => body.get(8..12) == Some(b"vide"),
                b"mdat" => !body.is_empty(),
                _ => has_box(body, &path[1..]),
            };
        }
        data = &data[len as usize..];
    }
    data.is_empty() && found
}

pub(crate) fn as_png(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    normalize_image(bytes, false)
}

/// Re-encode reference pixels to avoid forwarding EXIF or other embedded metadata.
pub(crate) fn reference_png(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    normalize_image(bytes, true)
}

fn normalize_image(bytes: Vec<u8>, strip_metadata: bool) -> Result<Vec<u8>, String> {
    let format = if bytes.starts_with(&[0xff, 0xd8]) { image::ImageFormat::Jpeg } else { image::ImageFormat::Png };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(&bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|_| "invalid or oversized PNG/JPEG")?;
    if !strip_metadata && format == image::ImageFormat::Png {
        return Ok(bytes);
    }
    let mut png = std::io::Cursor::new(Vec::new());
    decoded.write_to(&mut png, image::ImageFormat::Png).map_err(|_| "PNG encoding failed")?;
    Ok(png.into_inner())
}

pub(crate) fn read_prompt(input: &Path) -> Result<String, String> {
    let mut prompt = String::new();
    std::fs::File::open(input).map_err(|e| e.to_string())?.take(262145).read_to_string(&mut prompt).map_err(|_| "expected UTF-8 prompt")?;
    if prompt.len() > 262144 || prompt.trim().is_empty() {
        return Err("expected a nonempty prompt up to 256 KiB".into());
    }
    Ok(prompt)
}

pub(crate) struct Request<'a> {
    pub action: &'a Action,
    pub edit: bool,
    pub root: Option<&'a Path>,
    pub engine: &'a crate::perceive::Engine,
    pub reference: Option<(&'a Path, &'a [u8])>,
    pub origin: &'a crate::origin::Origin,
}

pub(crate) fn generate(
    model: &GenerationModel,
    input: &Path,
    out: &Path,
    deliver: impl FnOnce(&[u8]) -> Result<(), String>,
    env: &Env,
    compartment: Option<&CompartmentId>,
    request: Request<'_>,
) -> Result<Value, String> {
    let reference = request.reference.map(|(_, bytes)| bytes);
    let extension = if model.api.video() { "mp4" } else { "png" };
    if !out.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension)) {
        return Err(format!("expected .{extension} output"));
    }
    let prompt = read_prompt(input)?;
    let key = match &model.key_secret {
        Some(name) => Some(
            crate::secrets::Store::host(env.config_dir.ok_or("missing configuration")?)?.get(compartment.ok_or("missing compartment for key_secret")?, name)?,
        ),
        None => None,
    };
    let client = Client { model, key, deadline: Instant::now() + Duration::from_secs(1800) };
    let action = request.action;
    let mut handle = if *action != Action::Wait {
        let root = request.root.ok_or("video receipts require a managed tree")?;
        let id = compartment.ok_or("video receipts require a compartment")?;
        let binding = crate::audit::sha256_hex(
            &serde_json::to_vec(&json!([
                id,
                request.engine.model_ref,
                model.model,
                model.url,
                format!("{:?}", model.api),
                model.key_secret,
                input,
                out,
                request.edit,
                crate::audit::sha256_hex(prompt.as_bytes()),
                request.reference.map(|(p, b)| (p, crate::audit::sha256_hex(b))),
                request.origin
            ]))
            .map_err(|e| e.to_string())?,
        );
        Some(Handle::open(env.state_dir, root, action, &request.engine.name, binding)?)
    } else {
        None
    };
    let (bytes, usage) = if model.api.video() {
        match client.video(&prompt, &request, handle.as_mut()).map_err(|e| match &handle {
            Some(h) => h.failure(e),
            None => e,
        })? {
            Some(media) => media,
            None => return Ok(handle.as_ref().ok_or("missing generation receipt")?.receipt()),
        }
    } else {
        let reply = client.post(model.image_request(&prompt, reference)?, 48 << 20)?;
        let (bytes, usage) = model.api.image_response(&reply)?;
        (as_png(bytes)?, usage)
    };
    if let Some(h) = handle.as_mut() {
        h.finish(|| deliver(&bytes))?;
    } else {
        deliver(&bytes)?;
    }
    let mut payload = json!({"schema":"cpt.generated-media/1","model":model.model,"bytes":bytes.len(),"format":extension,"usage":usage});
    if let Some(h) = &handle {
        payload["job_id"] = h.receipt()["id"].clone();
    }
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_truncated_boxes_and_audio_only_files() {
        let audio = b"\0\0\0\x10ftypisom0000\0\0\0\x2cmoov\0\0\0\x24trak\0\0\0\x1cmdia\0\0\0\x14hdlr00000000soun\0\0\0\x09mdatY";
        assert!(!mp4(audio));
        let mut video = audio.to_vec();
        video[56..60].copy_from_slice(b"vide");
        assert!(mp4(&video));
        for i in 0..video.len() {
            assert!(!mp4(&video[..i]));
        }
    }
}
