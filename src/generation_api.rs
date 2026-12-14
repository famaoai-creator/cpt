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
        if !cpt_adapter::driver::media::mp4::is_video(&bytes) {
            return Err("invalid MP4 container".into());
        }
        Ok((bytes, usage))
    }
}

pub(crate) fn as_png(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    normalize_image(bytes, false)
}

/// Re-encode reference pixels to avoid forwarding EXIF or other embedded metadata.
pub(crate) fn reference_png(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    normalize_image(bytes, true)
}

/// A generated or reference picture: at most 8192 pixels a side and 128 MiB of decoder
/// memory. A PNG kept as it came must end with its IEND chunk; everything else is
/// re-encoded from its pixels, so bytes after the end are dropped.
fn normalize_image(bytes: Vec<u8>, strip_metadata: bool) -> Result<Vec<u8>, String> {
    use cpt_document::{ImageLimits, Raster};
    let keep = !strip_metadata && Raster::sniff(&bytes) == Some(Raster::Png);
    let limits = ImageLimits { max_pixels: 8192 * 8192, max_side: 8192, max_alloc: 128 << 20, require_end: keep };
    let (_, decoded) = cpt_document::decode_image(&bytes, None, &limits).map_err(|_| "invalid or oversized PNG/JPEG")?;
    if keep {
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
mod image_tests {
    use super::{as_png, reference_png};

    fn encoded(format: image::ImageFormat, w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(w, h).write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn generated_pictures_are_whole_png_or_jpeg_within_8192_a_side() {
        let png = encoded(image::ImageFormat::Png, 3, 2);
        assert_eq!(as_png(png.clone()).unwrap(), png, "a PNG passes through unchanged");
        let jpeg = as_png(encoded(image::ImageFormat::Jpeg, 3, 2)).unwrap();
        assert!(jpeg.starts_with(b"\x89PNG"));
        assert!(reference_png(png.clone()).unwrap().starts_with(b"\x89PNG"));
        assert!(as_png([png.as_slice(), b"appended"].concat()).is_err(), "a PNG kept as it came is whole");
        assert!(as_png(png[..png.len() - 1].to_vec()).is_err());
        let reencoded = reference_png([png.as_slice(), b"appended"].concat()).unwrap();
        assert!(!reencoded.ends_with(b"appended"), "re-encoding drops bytes after the end");
        assert!(as_png(b"\xff\xd8\x00\x00".to_vec()).is_err());
        assert!(as_png(b"GIF89a".to_vec()).is_err());
        let wide = encoded(image::ImageFormat::Png, 8193, 1);
        assert_eq!(as_png(wide).unwrap_err(), "invalid or oversized PNG/JPEG");
        as_png(encoded(image::ImageFormat::Png, 8192, 1)).unwrap();
    }
}

#[cfg(test)]
mod resolve_tests {
    use super::*;

    fn resolved(provider: &str, verb: Verb) -> Result<GenerationModel, String> {
        let text = format!("[provider]\nkind=\"llm\"\nagent=\"api\"\n{provider}\n");
        let connections = crate::connect::Connections::parse(&text).map_err(|e| e.to_string())?;
        resolve(connections.kind("provider").as_ref(), verb)
    }

    #[test]
    fn an_api_connection_resolves_to_a_model_without_credentials() {
        let m = resolved("settings.protocol=\"openai\"\nmodel=\"m.1\"\nsettings.generation.\"m.1\".image=\"responses\"", Verb::Image).unwrap();
        assert_eq!(
            m,
            GenerationModel { model: "m.1".into(), url: "https://api.openai.com/v1".into(), key_secret: None, api: cpt_perception::MediaApi::Responses }
        );
        let m = resolved(
            "settings.protocol=\"openai\"\nmodel=\"veo-3\"\nsettings.url=\"https://g.example/v1beta/openai/\"\nsettings.key_secret=\"gkey\"\nsettings.auth=\"bearer\"\nsettings.generation.veo-3.video=\"veo\"",
            Verb::Video,
        )
        .unwrap();
        assert_eq!((m.url.as_str(), m.key_secret.as_deref(), m.api), ("https://g.example/v1beta", Some("gkey"), cpt_perception::MediaApi::Veo));
        let m = resolved(
            "settings.protocol=\"openai\"\nmodel=\"m\"\nsettings.url=\"http://localhost:8080/v1\"\nsettings.generation.m.video=\"videos\"",
            Verb::Video,
        )
        .unwrap();
        assert_eq!(m.url, "http://localhost:8080/v1");
        for host in ["127.0.0.1", "[::1]"] {
            let m = resolved(
                &format!("settings.protocol=\"openai\"\nmodel=\"m\"\nsettings.url=\"http://{host}/v1\"\nsettings.generation.m.image=\"images\""),
                Verb::Image,
            )
            .unwrap();
            assert_eq!(m.url, format!("http://{host}/v1"));
        }
    }

    #[test]
    fn every_unsafe_or_unsupported_connection_is_refused() {
        assert_eq!(resolve(None, Verb::Image).unwrap_err(), "expected an API LLM connection");
        let gen = "settings.generation.m.image=\"images\"";
        let openai = "settings.protocol=\"openai\"";
        let url = "use HTTPS or loopback HTTP without credentials, query or fragment";
        let cases = [
            (format!("model=\"m\"\n{gen}\nsettings.protocol=\"anthropic\""), "requires a supported generation protocol and a fixed model"),
            (gen.to_string(), "missing concrete model"),
            (format!("model=\" \"\nsettings.generation.\" \".image=\"images\""), "missing concrete model"),
            (format!("model=\"m*\"\nsettings.generation.\"m*\".image=\"images\""), "missing concrete model"),
            ("model=\"m\"".to_string(), "declare settings.generation for m output image"),
            ("model=\"m\"\nsettings.generation.m.image=\"videos\"".to_string(), "use gemini, chat, responses or images for image, veo or videos for video"),
            ("model=\"m\"\nsettings.generation.m.image=\"gemini\"".to_string(), "Gemini and Veo require an explicit API base URL and a simple model ID"),
            (format!("model=\"m\"\n{gen}\nsettings.url=\"http://example.com/v1\""), url),
            (format!("model=\"m\"\n{gen}\nsettings.url=\"http://localhost.example.com/v1\""), url),
            (format!("model=\"m\"\n{gen}\nsettings.url=\"https://u:p@example.com/v1\""), url),
            (format!("model=\"m\"\n{gen}\nsettings.url=\"https://example.com/v1?x=1\""), url),
            (format!("model=\"m\"\n{gen}\nsettings.url=\"https://example.com/v1#f\""), url),
            (format!("model=\"m\"\n{gen}\nsettings.url=\"https://example.com/a\\\\b\""), url),
            (format!("model=\"m\"\n{gen}\nsettings.url=\"/v1\""), url),
            (format!("model=\"m\"\n{gen}\nsettings.key_command=[\"k\"]"), "generation supports bearer key_secret without custom headers"),
            (format!("model=\"m\"\n{gen}\nsettings.headers.x=\"y\""), "generation supports bearer key_secret without custom headers"),
            (format!("model=\"m\"\n{gen}\nsettings.auth=\"x-api-key\""), "generation supports bearer key_secret without custom headers"),
            (format!("model=\"m\"\n{gen}\nsettings.key_secret=\"Bad Name\""), "secret name \"Bad Name\": use "),
        ];
        for (provider, message) in cases {
            let provider = if provider.contains("protocol") { provider } else { format!("{openai}\n{provider}") };
            let error = resolved(&provider, Verb::Image).unwrap_err();
            assert!(error.starts_with(message), "{provider}: {error}");
        }
    }
}
