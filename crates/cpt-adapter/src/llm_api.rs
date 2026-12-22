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

const TRUNCATED: &str = "API output was truncated: shorten the task or increase the model output limit";

impl Reply {
    // Reject the entire batch before any call can run. Keep usage for billing.
    fn checked(mut self, expected_calls: bool) -> Self {
        if self.refused.is_none() {
            let mut ids = std::collections::HashSet::new();
            if expected_calls && self.calls.is_empty() {
                self.refused = Some("API omitted tool calls: check the endpoint protocol".into());
            } else if let Some(index) =
                self.calls.iter().position(|c| c.id.trim().is_empty() || !ids.insert(&c.id) || c.name.trim().is_empty() || !c.input.is_object())
            {
                self.refused =
                    Some(format!("invalid tool call #{}: expected a unique ID, a name and JSON object arguments. No calls from this reply ran.", index + 1));
            }
        }
        if self.refused.is_some() {
            self.calls.clear();
        }
        self
    }
}

/// A wire protocol: how one call is written and its answer read.
pub trait Protocol: Send + Sync {
    /// The URL and body of the next call.
    fn request(&self, c: &Endpoint, system: &str, tools: &[ToolDef], messages: &[Value]) -> (String, Value);
    /// Encode once so the host can retry the same bytes.
    fn encode(&self, c: &Endpoint, system: &str, tools: &[ToolDef], messages: &[Value]) -> (String, String) {
        let (url, body) = self.request(c, system, tools, messages);
        (url, body.to_string())
    }
    /// Never echo response bodies. An upstream error can include a key or prompt.
    fn decode(&self, body: &str) -> Result<Value, String> {
        let value: Value =
            serde_json::from_str(body).map_err(|e| format!("invalid API JSON at line {}, column {}: check the endpoint", e.line(), e.column()))?;
        if value.get("error").is_some_and(|error| !error.is_null()) {
            return Err("API returned an error: check the model and connection settings".into());
        }
        Ok(value)
    }
    /// `body` is the answer (empty when it could not be read): looked at, never quoted.
    fn http_error(&self, status: u16, _body: &str) -> String {
        http_hint(status)
    }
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

/// What to check for an HTTP status.
fn http_hint(status: u16) -> String {
    let hint = match status {
        401 | 403 => "check credentials and model access",
        404 => "check the endpoint and model",
        413 => "reduce the request size",
        429 => "check quota and rate limits",
        500..=599 => "check service availability",
        _ => "check the model and connection settings",
    };
    format!("API HTTP {status}: {hint}")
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

    fn http_error(&self, status: u16, body: &str) -> String {
        // The one error Anthropic says to tell by its text (it has no code of its own).
        if status == 400 && body.contains("The block is bound to a different conversation") {
            return "API HTTP 400: the tools or instructions changed since this conversation's earlier answers, and the model does not take its thinking \
                    back then. Start a new conversation, or let the API drop that thinking (prefix_mismatch_behavior: docs/reference/agents.md#api)"
                .into();
        }
        http_hint(status)
    }

    fn results(&self, done: &[(Call, String, bool)]) -> Vec<Value> {
        vec![json!({ "role": "user", "content": done.iter().map(|(c, out, err)| json!({
            "type": "tool_result", "tool_use_id": c.id, "content": out, "is_error": err,
        })).collect::<Vec<_>>() })]
    }

    fn reply(&self, v: &Value, conversation: &str, now: i64, run: Option<String>) -> Result<Reply, String> {
        let mut usage = Usage { conversation: Some(conversation.to_owned()), time: Some(now), run, ..Usage::default() };
        let t = |x: &Value| x.as_u64().unwrap_or(0);
        let content = v["content"].as_array().ok_or("no content array in the API answer: check the protocol")?;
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
        let refused = match stop {
            "refusal" => Some("the model declined the request".into()),
            "max_tokens" | "model_context_window_exceeded" => Some(TRUNCATED.into()),
            // Claude 5.6 and later, with a schema in the connection's `body`: HTTP 200, but the
            // text or the tool calls may be cut off.
            "schema_enforcement_failed" => {
                Some("the model's output did not match the requested schema: try again or simplify the schema. No calls from this reply ran.".into())
            }
            _ => None,
        };
        // `compaction`: paused after a summary (pause_after_compaction); asked again.
        Ok(Reply {
            message: json!({ "role": "assistant", "content": content }),
            text,
            calls,
            refused,
            paused: stop == "pause_turn" || stop == "compaction",
            usage,
            compactions,
        }
        .checked(stop == "tool_use"))
    }
}

impl Protocol for OpenAi {
    fn request(&self, c: &Endpoint, system: &str, tools: &[ToolDef], messages: &[Value]) -> (String, Value) {
        let mut body = Value::Object(c.body.clone());
        body["model"] = json!(c.model);
        let mut all = vec![json!({ "role": "system", "content": system })];
        all.extend(messages.iter().cloned());
        body["messages"] = Value::Array(all);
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
        if !m.is_object() {
            return Err("no message object in the API answer: check the protocol".into());
        }
        let calls = m["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                let args = &c["function"]["arguments"];
                let input = match args {
                    Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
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
        let refused = match choice["finish_reason"].as_str() {
            Some("content_filter") => Some("the API filtered the answer".into()),
            Some("length") => Some(TRUNCATED.into()),
            _ if m["refusal"].as_str().is_some_and(|s| !s.trim().is_empty()) => Some("the model declined the request".into()),
            _ if !m["tool_calls"].is_null() && !m["tool_calls"].is_array() => Some("invalid tool calls: expected an array".into()),
            _ => None,
        };
        Ok(Reply { message, text: m["content"].as_str().unwrap_or_default().to_owned(), calls, refused, paused: false, usage, compactions: Vec::new() }
            .checked(choice["finish_reason"] == "tool_calls"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_and_duplicate_calls_are_not_dispatched() {
        let tool = json!({"type":"tool_use","id":"one","name":"Write","input":{}});
        for (stop, content) in [
            ("max_tokens", json!([tool])),
            ("schema_enforcement_failed", json!([tool])),
            ("tool_use", json!([tool, tool])),
            ("tool_use", json!([])),
            ("tool_use", json!([{"type":"tool_use","name":"Write","input":{}}])),
            ("tool_use", json!([{"type":"tool_use","name":"Write","id":"one","input":[]}])),
        ] {
            let v = json!({"stop_reason":stop,"content":content,"usage":{"input_tokens":7}});
            let r = Anthropic.reply(&v, "c", 0, None).unwrap();
            assert!(r.refused.is_some() && r.calls.is_empty());
            assert_eq!(r.usage.input, 7);
        }
        let call = json!({"id":"one","function":{"name":"Write","arguments":{}}});
        for (reason, calls) in [("length", json!([call])), ("tool_calls", json!([call, call])), ("tool_calls", json!([])), ("stop", json!({}))] {
            let v = json!({"choices":[{"message":{"tool_calls":calls},"finish_reason":reason}]});
            let r = OpenAi.reply(&v, "c", 0, None).unwrap();
            assert!(r.refused.is_some() && r.calls.is_empty());
        }
        let v = json!({"choices":[{"message":{"tool_calls":[call]},"finish_reason":"tool_calls"}]});
        let r = OpenAi.reply(&v, "c", 0, None).unwrap();
        assert!(r.refused.is_none() && r.calls.len() == 1);
    }

    #[test]
    fn invalid_responses_and_refusals_do_not_quote_remote_text() {
        for name in PROTOCOLS {
            let p = protocol(name).unwrap();
            for body in [r#"{"error":{"message":"PRIVATE"}}"#, r#"{"PRIVATE":broken}"#] {
                assert!(!p.decode(body).unwrap_err().contains("PRIVATE"));
            }
            let bad = json!({"content":"PRIVATE","choices":[{"message":"PRIVATE"}]});
            assert!(!p.reply(&bad, "c", 0, None).unwrap_err().contains("PRIVATE"));
            assert!(p.decode(r#"{"error":null}"#).is_ok());
        }
        let v = json!({"content":[],"stop_reason":"refusal","stop_details":{"explanation":"PRIVATE"}});
        let reply = Anthropic.reply(&v, "c", 0, None).unwrap();
        assert!(!reply.refused.unwrap().contains("PRIVATE"));
    }
}
