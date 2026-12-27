use super::{workers::Worker, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{ffi::OsStr, path::Path, time::Duration};

#[derive(Serialize)]
struct Excerpt<'a> {
    id: usize,
    text: &'a str,
    #[serde(skip)]
    source: &'a str,
    #[serde(skip)]
    track: &'a str,
    #[serde(skip)]
    start_ms: u64,
    #[serde(skip)]
    end_ms: u64,
}

#[derive(Clone, Copy, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Decision,
    Action,
    OpenQuestion,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    kind: Kind,
    id: usize,
    quote: String,
    assignee: Option<String>,
    due: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    schema: String,
    items: Vec<Item>,
}

fn validate(reply: &Reply, batch: &[Excerpt<'_>]) -> Result<()> {
    if reply.schema != "cpt.meeting-summary/1" || reply.items.len() > batch.len() * 3 {
        return Err("invalid meeting summary response".into());
    }
    for item in &reply.items {
        let source = batch.iter().find(|source| source.id == item.id).ok_or("meeting summary cited an unknown excerpt")?;
        if item.quote.trim().is_empty() || !source.text.contains(&item.quote) {
            return Err("meeting summary quote does not occur in its cited transcript".into());
        }
        for field in [&item.assignee, &item.due].into_iter().flatten() {
            if item.kind != Kind::Action || field.trim().is_empty() || !item.quote.contains(field) {
                return Err("meeting summary assignee or deadline is absent from its quote".into());
            }
        }
    }
    Ok(())
}

/// A legacy worker takes no extra arguments. Only the explicit local
/// selector receives additional operator-configured provider paths.
pub(super) fn settings(config: &Value) -> Result<(Worker<'_>, &str, Vec<&OsStr>)> {
    let worker = Worker::new(config)?;
    let language = super::required(config, "language")?;
    let mut providers = Vec::new();
    if let Some(list) = config.get("local_providers") {
        let invalid = "local_providers requires model auto, language ja or en and 1-4 absolute program paths";
        let list = list.as_array().ok_or(invalid)?;
        if worker.model != "auto" || !matches!(language, "ja" | "en") || !(1..=4).contains(&list.len()) {
            return Err(invalid.into());
        }
        for value in list {
            let path = value.as_str().filter(|s| Path::new(s).is_absolute() && cpt_client::name::line_ok(s, 4096)).ok_or(invalid)?;
            providers.push(OsStr::new(path));
        }
    }
    Ok((worker, language, providers))
}

pub(super) fn render(config: &Value, captures: &[Value], markdown: &mut String) -> Result<()> {
    use std::fmt::Write as _;
    let (worker, language, providers) = settings(config)?;
    let mut inputs = Vec::new();
    for capture in captures {
        let source = super::required(capture, "source_wav")?;
        for track in capture["tracks"].as_array().ok_or("missing tracks")? {
            for segment in track["segments"].as_array().ok_or("missing segments")? {
                let mut text = super::required(segment, "text")?;
                let channel = super::required(track, "track")?;
                let start_ms = segment["start_ms"].as_u64().ok_or("missing segment start")?;
                let end_ms = segment["end_ms"].as_u64().ok_or("missing segment end")?;
                while !text.is_empty() {
                    let (part, rest) = text.split_at(text.floor_char_boundary(512));
                    if !part.trim().is_empty() {
                        inputs.push(Excerpt { id: 0, text: part, source, track: channel, start_ms, end_ms });
                    }
                    text = rest;
                }
            }
        }
    }
    inputs.sort_by_key(|excerpt| (excerpt.start_ms, excerpt.end_ms));
    for (id, excerpt) in inputs.iter_mut().enumerate() {
        excerpt.id = id;
    }
    let mut items = if inputs.is_empty() {
        Vec::new()
    } else {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        runtime.block_on(async {
            let mut items = Vec::new();
            for batch in inputs.chunks(8) {
                let input = serde_json::to_string(&json!({"excerpts":batch}))?;
                let response = tokio::time::timeout(Duration::from_secs(60), worker.call("cpt.meeting-summary/1", language, &input, &providers))
                    .await
                    .map_err(|_| "meeting summary worker timed out")??;
                let reply: Reply = serde_json::from_slice(&response)?;
                validate(&reply, batch)?;
                items.extend(reply.items);
            }
            Ok::<_, Box<dyn std::error::Error>>(items)
        })?
    };
    items.sort_by(|a, b| (a.kind, a.id, &a.quote).cmp(&(b.kind, b.id, &b.quote)));
    items.dedup_by(|a, b| a.kind == b.kind && a.id == b.id && a.quote == b.quote);

    writeln!(markdown, "\n## 確認候補（自動抽出）\n")?;
    for (kind, title) in [(Kind::Decision, "決定事項"), (Kind::Action, "担当・期限"), (Kind::OpenQuestion, "未決事項")] {
        writeln!(markdown, "### {title}\n")?;
        let mut seen = false;
        for item in items.iter().filter(|item| item.kind == kind) {
            seen = true;
            let excerpt = &inputs[item.id];
            let escape = super::meeting::memo_text;
            write!(markdown, "- {}（{}–{} ms、{}、`{}`）", escape(&item.quote), excerpt.start_ms, excerpt.end_ms, excerpt.track, escape(excerpt.source))?;
            if kind == Kind::Action {
                write!(
                    markdown,
                    " 担当 {} ／ 期限 {}",
                    item.assignee.as_deref().map(escape).unwrap_or_else(|| "要確認".into()),
                    item.due.as_deref().map(escape).unwrap_or_else(|| "要確認".into()),
                )?;
            }
            writeln!(markdown)?;
        }
        if !seen {
            writeln!(markdown, "抽出候補なし")?;
        }
        writeln!(markdown)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invented_quotes_or_action_fields() {
        let source = [Excerpt {
            id: 5, text: "田中さんが金曜に見積書を送ります", source: "sample.wav", track: "microphone", start_ms: 1000, end_ms: 2000
        }];
        let mut reply: Reply = serde_json::from_value(json!({
            "schema": "cpt.meeting-summary/1",
            "items": [{
                "kind":"action", "id":5, "quote":source[0].text,
                "assignee":"田中さん", "due":"金曜"
            }]
        }))
        .unwrap();
        assert!(validate(&reply, &source).is_ok());
        reply.items[0].due = Some("土曜".into());
        assert!(validate(&reply, &source).is_err());
        reply.items[0].due = None;
        reply.items[0].quote = "見積書を送らない".into();
        assert!(validate(&reply, &source).is_err());
        reply.items[0].quote = source[0].text.into();
        reply.items[0].id = 4;
        assert!(validate(&reply, &source).is_err());
    }
}
