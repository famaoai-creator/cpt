//! The bundled media protocols translate data only. The host controls HTTP,
//! secret access, time and size bounds, receipt persistence and delivery.
use crate::{GenerationModel, MediaApi, Verb};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

pub struct Post {
    pub path: String,
    pub mime: String,
    pub body: Vec<u8>,
}

impl Post {
    fn json(path: &str, body: Value) -> Self {
        Self { path: path.into(), mime: "application/json".into(), body: body.to_string().into_bytes() }
    }
}

pub enum Authentication {
    Bearer,
    ApiKey(&'static str),
}

pub fn supported(settings: &serde_json::Map<String, Value>) -> bool {
    settings.get("protocol").and_then(Value::as_str) == Some("openai")
}

/// The generation model an API connection declares: `model` is the connection's concrete
/// model, `settings` its settings. The host has checked the protocol ([`supported`]) and
/// that the service does not route; `check_base` is its parse of the API base URL (an
/// error says why the URL is not one).
pub fn resolve(
    settings: &serde_json::Map<String, Value>,
    model: Option<String>,
    verb: Verb,
    check_base: impl FnOnce(&str) -> Result<(), String>,
) -> Result<GenerationModel, String> {
    let model = model.filter(|m| !m.trim().is_empty() && m.len() <= 256 && !m.contains(['*', '\r', '\n'])).ok_or("missing concrete model")?;
    let api: MediaApi =
        serde_json::from_value(settings.get("generation").and_then(|g| g.get(&model)).and_then(|v| v.get(verb.name())).cloned().unwrap_or_default())
            .map_err(|_| format!("declare settings.generation for {model} output {}", verb.name()))?;
    if api.video() != (verb == Verb::Video) {
        return Err("use gemini, chat, responses or images for image, veo or videos for video".into());
    }
    let url = settings.get("url").map_or(Some("https://api.openai.com/v1"), Value::as_str).ok_or("invalid API URL")?.trim_end_matches('/');
    let url = if api.google() {
        if !settings.contains_key("url") || !segment(&model) {
            return Err("Gemini and Veo require an explicit API base URL and a simple model ID".into());
        }
        url.strip_suffix("/openai").unwrap_or(url)
    } else {
        url
    };
    check_base(url)?;
    if settings.contains_key("key_command") || settings.contains_key("headers") || settings.get("auth").is_some_and(|a| a != "bearer") {
        return Err("generation supports bearer key_secret without custom headers".into());
    }
    let key_secret = settings
        .get("key_secret")
        .map(|v| {
            let name = v.as_str().ok_or("invalid key_secret")?;
            cpt_client::name::check("secret name", name)?;
            Ok::<_, String>(name.to_owned())
        })
        .transpose()?;
    Ok(GenerationModel { model, url: url.into(), api, key_secret })
}

fn segment(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && s != "." && s != ".." && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn multipart(model: &str, prompt: &str, reference: Option<&[u8]>, field: &str) -> Result<(String, Vec<u8>), String> {
    let mut random = [0u8; 16];
    getrandom::getrandom(&mut random).map_err(|e| e.to_string())?;
    let boundary = format!("cpt-{}", random.iter().map(|b| format!("{b:02x}")).collect::<String>());
    let mut body = Vec::new();
    for (name, value) in [("model", model), ("prompt", prompt)] {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    }
    if let Some(bytes) = reference {
        let (filename, mime) = if field == "video" { ("source.mp4", "video/mp4") } else { ("reference.png", "image/png") };
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    Ok((format!("multipart/form-data; boundary={boundary}"), body))
}

impl MediaApi {
    fn google(self) -> bool {
        matches!(self, Self::Gemini | Self::Veo)
    }
    pub fn authentication(self) -> Authentication {
        if self.google() {
            Authentication::ApiKey("x-goog-api-key")
        } else {
            Authentication::Bearer
        }
    }
    pub fn video(self) -> bool {
        matches!(self, Self::Videos | Self::Veo)
    }
    pub fn supports_video_edit(self) -> bool {
        self == Self::Videos
    }
    pub fn image_response(self, result: &Value) -> Result<(Vec<u8>, Value), String> {
        let encoded = match self {
            MediaApi::Gemini => result["candidates"][0]["content"]["parts"].as_array().and_then(|parts| {
                parts.iter().find_map(|part| {
                    let blob = &part["inlineData"];
                    matches!(blob["mimeType"].as_str(), Some("image/png" | "image/jpeg")).then(|| blob["data"].as_str()).flatten()
                })
            }),
            MediaApi::Chat => result["choices"][0]["message"]["images"][0]["image_url"]["url"]
                .as_str()
                .and_then(|data| data.strip_prefix("data:image/png;base64,").or_else(|| data.strip_prefix("data:image/jpeg;base64,"))),
            MediaApi::Responses => result["output"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["type"] == "image_generation_call" && item["status"] == "completed"))
                .and_then(|item| item["result"].as_str()),
            _ => result["data"][0]["b64_json"].as_str(),
        }
        .ok_or("no completed inline image")?;
        let bytes = STANDARD.decode(encoded).map_err(|_| "invalid image base64")?;
        let usage = &result["usage"];
        let input = usage["input_tokens"].as_u64().or_else(|| usage["prompt_tokens"].as_u64()).or_else(|| result["usageMetadata"]["promptTokenCount"].as_u64());
        let output = usage["output_tokens"]
            .as_u64()
            .or_else(|| usage["completion_tokens"].as_u64())
            .or_else(|| result["usageMetadata"]["candidatesTokenCount"].as_u64());
        Ok((bytes, json!({"input_tokens":input,"output_tokens":output})))
    }

    pub fn operation_path(self, model: &str, id: &str) -> Result<String, String> {
        if self.google() {
            if !id.strip_prefix(&format!("models/{model}/operations/")).or_else(|| id.strip_prefix("operations/")).is_some_and(segment) {
                return Err("invalid Veo operation".into());
            }
            Ok(id.into())
        } else if !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
            Ok(format!("videos/{id}"))
        } else {
            Err("invalid video job id".into())
        }
    }

    pub fn operation_id(self, job: &Value) -> Result<&str, String> {
        job[if self.google() { "name" } else { "id" }].as_str().ok_or_else(|| "missing video operation ID".into())
    }
    pub fn progress(self, job: &Value) -> Result<(&str, Option<u64>), String> {
        let status = if self.google() {
            if !job["error"].is_null() {
                "failed"
            } else {
                match job["done"] {
                    Value::Bool(true) => "completed",
                    Value::Bool(false) | Value::Null => "in_progress",
                    _ => return Err("invalid Veo operation status".into()),
                }
            }
        } else {
            match job["status"].as_str() {
                Some(s @ ("queued" | "in_progress" | "completed" | "failed")) => s,
                Some("cancelled" | "canceled") => "failed",
                _ => return Err("unknown video job status".into()),
            }
        };
        let progress = job["progress"].as_u64().or_else(|| job["metadata"]["progressPercent"].as_u64()).filter(|p| *p <= 100);
        Ok((status, progress))
    }
    pub fn content(self, base: &str, path: &str, job: &Value) -> Result<(String, Value), String> {
        if !self.google() {
            let seconds = job["seconds"].as_u64().or_else(|| job["seconds"].as_str()?.parse().ok());
            return Ok((format!("{path}/content"), json!({"seconds":seconds})));
        }
        let uri = job["response"]["generateVideoResponse"]["generatedSamples"][0]["video"]["uri"].as_str().ok_or("missing generated Veo video")?;
        // Rebuild the file path from a validated ID. Never send credentials to a returned host.
        let file = uri
            .strip_prefix(&format!("{}/files/", base))
            .and_then(|s| s.split('?').next()?.strip_suffix(":download"))
            .filter(|id| segment(id))
            .ok_or("unexpected Veo file URL")?;
        Ok((format!("files/{file}:download?alt=media"), json!({})))
    }
}

impl GenerationModel {
    pub fn image_request(&self, prompt: &str, reference: Option<&[u8]>) -> Result<Post, String> {
        let gemini_path;
        let (path, mut body) = match self.api {
            MediaApi::Gemini => {
                gemini_path = format!("models/{}:generateContent", self.model);
                (gemini_path.as_str(), json!({"contents":[{"parts":[{"text":prompt}]}],"generationConfig":{"responseModalities":["TEXT","IMAGE"]}}))
            }
            MediaApi::Chat => (
                "chat/completions",
                json!({"model":self.model,"modalities":["image","text"],
                "messages":[{"role":"user","content":prompt}],"stream":false}),
            ),
            MediaApi::Responses => (
                "responses",
                json!({"model":self.model,"input":prompt,"store":false,
                "tools":[{"type":"image_generation","output_format":"png"}],"tool_choice":{"type":"image_generation"}}),
            ),
            MediaApi::Images => ("images/generations", json!({"model":self.model,"prompt":prompt,"n":1})),
            MediaApi::Videos | MediaApi::Veo => return Err("expected image model".into()),
        };
        if self.api == MediaApi::Images && reference.is_some() {
            let (mime, data) = multipart(&self.model, prompt, reference, "image")?;
            Ok(Post { path: "images/edits".into(), mime, body: data })
        } else {
            if let Some(bytes) = reference {
                let data = STANDARD.encode(bytes);
                match self.api {
                    MediaApi::Gemini => body["contents"][0]["parts"] = json!([{"text":prompt},{"inlineData":{"mimeType":"image/png","data":data}}]),
                    MediaApi::Chat => {
                        body["messages"][0]["content"] =
                            json!([{"type":"text","text":prompt},{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{data}")}}])
                    }
                    MediaApi::Responses => {
                        body["input"] = json!([{"role":"user","content":[{"type":"input_text","text":prompt},{"type":"input_image","image_url":format!("data:image/png;base64,{data}")}]}])
                    }
                    _ => return Err("unsupported reference image".into()),
                }
            }
            Ok(Post::json(path, body))
        }
    }
    pub fn video_request(&self, prompt: &str, reference: Option<&[u8]>, edit: bool) -> Result<Post, String> {
        let model = &self.model;
        if self.api.google() {
            let mut instance = json!({"prompt":prompt});
            if let Some(bytes) = reference {
                instance["image"] = json!({"bytesBase64Encoded":STANDARD.encode(bytes),"mimeType":"image/png"});
            }
            let body = json!({"instances":[instance],"parameters":{"sampleCount":1}});
            Ok(Post::json(&format!("models/{model}:predictLongRunning"), body))
        } else {
            let (field, path) = if edit { ("video", "videos/edits") } else { ("input_reference", "videos") };
            let (mime, body) = multipart(model, prompt, reference, field)?;
            Ok(Post { path: path.into(), mime, body })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_requests_and_responses_need_no_host_or_credentials() {
        let m = GenerationModel { model: "example".into(), url: "https://example.invalid".into(), key_secret: None, api: MediaApi::Gemini };
        let post = m.image_request("draw", Some(b"a")).unwrap();
        assert_eq!(post.path, "models/example:generateContent");
        let v: Value = serde_json::from_slice(&post.body).unwrap();
        let blob = &v["contents"][0]["parts"][1];
        assert_eq!(blob["inlineData"]["data"], "YQ==");
        let response = json!({"candidates":[{"content":{"parts":[blob]}}],"usageMetadata":{"promptTokenCount":7}});
        let (bytes, usage) = m.api.image_response(&response).unwrap();
        assert_eq!(bytes, b"a");
        assert_eq!(usage["input_tokens"], 7);
        assert!(m.api.image_response(&Value::Null).is_err());
    }

    #[test]
    fn a_connection_resolves_once_with_the_hosts_base_check() {
        let settings = |v: Value| v.as_object().unwrap().clone();
        let ok = |_: &str| Ok(());
        let s = settings(json!({"protocol":"openai","url":"https://g.example/v1/openai/","key_secret":"k","generation":{"veo":{"video":"veo"}}}));
        let m = resolve(&s, Some("veo".into()), Verb::Video, |url| if url == "https://g.example/v1" { Ok(()) } else { Err(url.into()) }).unwrap();
        assert_eq!((m.model.as_str(), m.url.as_str(), m.key_secret.as_deref(), m.api), ("veo", "https://g.example/v1", Some("k"), MediaApi::Veo));
        let s = settings(json!({"generation":{"m":{"image":"images"}}}));
        assert_eq!(resolve(&s, Some("m".into()), Verb::Image, ok).unwrap().url, "https://api.openai.com/v1");
        assert_eq!(resolve(&s, None, Verb::Image, ok).unwrap_err(), "missing concrete model");
        assert_eq!(resolve(&s, Some("m\n".into()), Verb::Image, ok).unwrap_err(), "missing concrete model");
        assert_eq!(resolve(&s, Some("m".into()), Verb::Image, |_| Err("bad base".into())).unwrap_err(), "bad base");
        for (k, v) in [("key_command", json!(["k"])), ("headers", json!({})), ("auth", json!("x-api-key"))] {
            let mut bad = s.clone();
            bad.insert(k.into(), v);
            assert_eq!(resolve(&bad, Some("m".into()), Verb::Image, ok).unwrap_err(), "generation supports bearer key_secret without custom headers");
        }
        let mut bad = s.clone();
        bad.insert("key_secret".into(), json!("Not A Name"));
        assert!(resolve(&bad, Some("m".into()), Verb::Image, ok).unwrap_err().starts_with("secret name"));
        bad.insert("key_secret".into(), json!(1));
        assert_eq!(resolve(&bad, Some("m".into()), Verb::Image, ok).unwrap_err(), "invalid key_secret");
    }

    #[test]
    fn remote_jobs_use_only_the_configured_base_and_validated_segments() {
        let api = MediaApi::Veo;
        assert!(api.operation_path("x", "models/y/operations/id").is_err());
        assert!(api.operation_path("x", "operations/..").is_err());
        assert_eq!(api.operation_path("x", "operations/id").unwrap(), "operations/id");
        let job = |uri: &str| json!({"response":{"generateVideoResponse":{"generatedSamples":[{"video":{"uri":uri}}]}}});
        let base = "https://example.invalid";
        assert!(api.content(base, "", &job("https://other.invalid/files/a:download")).is_err());
        assert_eq!(api.content(base, "", &job("https://example.invalid/files/a:download?ignore")).unwrap().0, "files/a:download?alt=media");
        assert!(MediaApi::Videos.progress(&json!({"status":"unknown"})).is_err());
    }
}
