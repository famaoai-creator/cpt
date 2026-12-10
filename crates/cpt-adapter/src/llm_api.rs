//! The wire protocols of the LLM APIs cpt's own agent speaks (the `api` adapter's
//! `settings.protocol`): how one call is written and its answer read. No I/O: the agent
//! (`cpt agent`) sends the request and keeps what the answer used.

use crate::Usage;
use serde_json::{json, Map, Value};

/// Where and how to call: the parts of the agent's settings a protocol reads.
#[derive(Debug, Clone, Default)]
pub struct Endpoint {
    pub url: String,
    pub model: String,
    pub effort: Option<String>,
    pub max_tokens: u64,
    /// `x-api-key`, or a bearer token.
    pub auth: String,
    pub headers: Map<String, Value>,
    /// Fields of every call's body, before the protocol's own.
    pub body: Map<String, Value>,
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    s.chars().take(300).collect()
}

/// A tool the model may call.
#[derive(Debug, Clone)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub input: Value,
}

/// One answer of the API, read.
#[derive(Debug, Clone)]
pub struct Reply {
    /// The message to keep in the conversation, as the API gave it.
    pub message: Value,
    pub text: String,
    pub calls: Vec<Call>,
    /// The API stopped for a reason that ends the turn with an error.
    pub refused: Option<String>,
    /// The API paused the turn and wants the same request again.
    pub paused: bool,
    pub usage: Usage,
    /// Server-side compaction steps of the call (Anthropic's `compact_20260112`): their
    /// tokens are not in the call's top-level usage, and they are billed. Kept as records
    /// of their own (`<id>#compaction<n>`), so the call's record still shows the context
    /// as it was after the summary.
    pub compactions: Vec<Usage>,
}

/// A wire protocol: how one call is written and its answer read.
pub trait Protocol: Send + Sync {
    /// The URL and body of the next call.
    fn request(&self, c: &Endpoint, system: &str, tools: &[ToolDef], messages: &[Value]) -> (String, Value);
    /// The call's headers, the key (if any) among them as `c.auth` says.
    fn headers(&self, c: &Endpoint, key: Option<&str>) -> Vec<(String, String)>;
    /// The person's (or cpt's) words, as a message.
    fn user(&self, text: &str) -> Value {
        json!({ "role": "user", "content": text })
    }
    /// The messages that answer the calls, in order: (call, output, is_error).
    fn results(&self, done: &[(Call, String, bool)]) -> Vec<Value>;
    /// One answer, read: `conversation` and `run` (the `cpt run` launch) go into its usage.
    fn reply(&self, v: &Value, conversation: &str, now: i64, run: Option<String>) -> Result<Reply, String>;
}

/// The protocols, by the names an `api` connection gives (`settings.protocol`).
pub const PROTOCOLS: &[&str] = &["anthropic", "openai"];

/// The protocol named `name`.
pub fn protocol(name: &str) -> Result<&'static dyn Protocol, String> {
    match name {
        "anthropic" => Ok(&Anthropic),
        "openai" => Ok(&OpenAi),
        p => Err(format!("unknown protocol '{p}'")),
    }
}

/// Anthropic's Messages API.
pub struct Anthropic;
/// OpenAI's Chat Completions, which most other APIs and local servers also speak.
pub struct OpenAi;

/// The headers every protocol sends: the connection's own, the protocol's (`own`, unless
/// the connection sets the same header), and the key.
fn base_headers(c: &Endpoint, own: &[(&str, &str)], key: Option<&str>) -> Vec<(String, String)> {
    let mut h: Vec<(String, String)> = c.headers.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned()))).collect();
    for (name, value) in own {
        if !h.iter().any(|(k, _)| k.eq_ignore_ascii_case(name)) {
            h.push(((*name).to_owned(), (*value).to_owned()));
        }
    }
    if let Some(k) = key {
        h.push(match c.auth.as_str() {
            "x-api-key" => ("x-api-key".into(), k.to_owned()),
            _ => ("authorization".into(), format!("Bearer {k}")),
        });
    }
    h
}

impl Protocol for Anthropic {
    fn request(&self, c: &Endpoint, system: &str, tools: &[ToolDef], messages: &[Value]) -> (String, Value) {
        let mut body = Value::Object(c.body.clone());
        body["model"] = json!(c.model);
        body["max_tokens"] = json!(c.max_tokens);
        body["system"] = json!(system);
        body["messages"] = json!(messages);
        body["tools"] = tools.iter().map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema })).collect();
        // The conversation's prefix is the same call after call: cache it.
        if body.get("cache_control").is_none() {
            body["cache_control"] = json!({ "type": "ephemeral" });
        }
        if let Some(e) = &c.effort {
            body["output_config"]["effort"] = json!(e);
        }
        (format!("{}/v1/messages", c.url), body)
    }

    fn headers(&self, c: &Endpoint, key: Option<&str>) -> Vec<(String, String)> {
        base_headers(c, &[("anthropic-version", "2026-10-21")], key)
    }

    fn results(&self, done: &[(Call, String, bool)]) -> Vec<Value> {
        vec![json!({ "role": "user", "content": done.iter().map(|(c, out, err)| json!({
            "type": "tool_result", "tool_use_id": c.id, "content": out, "is_error": err,
        })).collect::<Vec<_>>() })]
    }

    fn reply(&self, v: &Value, conversation: &str, now: i64, run: Option<String>) -> Result<Reply, String> {
        let mut usage = Usage { conversation: Some(conversation.to_owned()), time: Some(now), run, ..Usage::default() };
        let t = |x: &Value| x.as_u64().unwrap_or(0);
        let content = v["content"].as_array().ok_or_else(|| format!("no content in the answer: {}", short(v)))?;
        let text = content.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("");
        let calls = content
            .iter()
            .filter(|b| b["type"] == "tool_use")
            .map(|b| Call {
                id: b["id"].as_str().unwrap_or_default().to_owned(),
                name: b["name"].as_str().unwrap_or_default().to_owned(),
                input: b["input"].clone(),
            })
            .collect();
        let u = &v["usage"];
        let h1 = t(&u["cache_creation"]["ephemeral_1h_input_tokens"]);
        usage.id = v["id"].as_str().map(str::to_owned);
        usage.model = v["model"].as_str().map(str::to_owned);
        usage.input = t(&u["input_tokens"]);
        usage.output = t(&u["output_tokens"]);
        usage.cache_read = t(&u["cache_read_input_tokens"]);
        usage.cache_write_1h = h1;
        usage.cache_write = t(&u["cache_creation_input_tokens"]).saturating_sub(h1);
        usage.web_searches = t(&u["server_tool_use"]["web_search_requests"]);
        // As Claude Code records them (see the claude adapter).
        usage.speed = u["speed"].as_str().map(str::to_owned);
        usage.geo = u["inference_geo"].as_str().map(str::to_owned);
        let compactions = u["iterations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|i| i["type"] == "compaction")
            .enumerate()
            .map(|(n, i)| Usage {
                id: usage.id.as_ref().map(|id| format!("{id}#compaction{n}")),
                input: t(&i["input_tokens"]),
                output: t(&i["output_tokens"]),
                cache_read: t(&i["cache_read_input_tokens"]),
                cache_write: t(&i["cache_creation_input_tokens"]),
                cache_write_1h: 0,
                web_searches: 0,
                ..usage.clone()
            })
            .collect();
        let stop = v["stop_reason"].as_str().unwrap_or_default();
        let refused = (stop == "refusal").then(|| {
            let d = &v["stop_details"];
            format!("the model declined ({})", d["category"].as_str().or(d["explanation"].as_str()).unwrap_or("refusal"))
        });
        // `compaction`: paused after a summary (pause_after_compaction); asked again.
        Ok(Reply {
            message: json!({ "role": "assistant", "content": content }),
            text,
            calls,
            refused,
            paused: stop == "pause_turn" || stop == "compaction",
            usage,
            compactions,
        })
    }
}

impl Protocol for OpenAi {
    fn request(&self, c: &Endpoint, system: &str, tools: &[ToolDef], messages: &[Value]) -> (String, Value) {
        let mut body = Value::Object(c.body.clone());
        body["model"] = json!(c.model);
        let mut all = vec![json!({ "role": "system", "content": system })];
        all.extend(messages.iter().cloned());
        body["messages"] = json!(all);
        if !tools.is_empty() {
            body["tools"] = tools
                .iter()
                .map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.schema } }))
                .collect();
        }
        if let Some(e) = &c.effort {
            body["reasoning_effort"] = json!(e);
        }
        (format!("{}/chat/completions", c.url), body)
    }

    fn headers(&self, c: &Endpoint, key: Option<&str>) -> Vec<(String, String)> {
        base_headers(c, &[], key)
    }

    fn results(&self, done: &[(Call, String, bool)]) -> Vec<Value> {
        done.iter().map(|(c, out, _)| json!({ "role": "tool", "tool_call_id": c.id, "content": out })).collect()
    }

    fn reply(&self, v: &Value, conversation: &str, now: i64, run: Option<String>) -> Result<Reply, String> {
        let mut usage = Usage { conversation: Some(conversation.to_owned()), time: Some(now), run, ..Usage::default() };
        let t = |x: &Value| x.as_u64().unwrap_or(0);
        let choice = &v["choices"][0];
        let m = &choice["message"];
        if m.is_null() {
            return Err(format!("no message in the answer: {}", short(v)));
        }
        let calls = m["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                let args = &c["function"]["arguments"];
                let input = match args {
                    Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({ "_unparsed": s })),
                    other => other.clone(),
                };
                Call { id: c["id"].as_str().unwrap_or_default().to_owned(), name: c["function"]["name"].as_str().unwrap_or_default().to_owned(), input }
            })
            .collect();
        let u = &v["usage"];
        let cached = t(&u["prompt_tokens_details"]["cached_tokens"]);
        usage.id = v["id"].as_str().map(str::to_owned);
        usage.model = v["model"].as_str().map(str::to_owned);
        usage.input = t(&u["prompt_tokens"]).saturating_sub(cached);
        usage.cache_read = cached;
        usage.output = t(&u["completion_tokens"]);
        let mut message = m.clone();
        if let Value::Object(o) = &mut message {
            o.retain(|_, v| !v.is_null());
            o.entry("content").or_insert(json!(""));
        }
        let refused = (choice["finish_reason"] == "content_filter").then(|| "the API filtered the answer".to_owned());
        Ok(Reply { message, text: m["content"].as_str().unwrap_or_default().to_owned(), calls, refused, paused: false, usage, compactions: Vec::new() })
    }
}
