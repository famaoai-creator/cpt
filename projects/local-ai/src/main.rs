#![forbid(unsafe_code)]
//! Select among explicitly trusted local programs before disclosing any input.
use cpt_client::{files, name, run_bounded, Limits};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::Path,
    process::Command,
    time::Duration,
};

use cpt_client::raster::{decode_image, ImageLimits, Raster};

mod stream;
mod wire;

const IMAGE_LIMITS: ImageLimits = ImageLimits { max_pixels: 4096 * 4096, max_side: 4096, max_alloc: 128 << 20, require_end: true };

const ABI: &str = "cpt.ai-worker/1";
const MEETING: &str = "cpt.meeting-summary/1";
const MAX: u64 = 32768;
type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "invalid local AI request";
const INVALID: &str = "invalid local AI reply";
const FAILED: &str = "local AI worker failed or exceeded limits";

fn command(path: &str, op: &str, lang: &str) -> Command {
    let mut cmd = Command::new(path);
    cmd.args([ABI, op, lang]).env_clear();
    for key in ["PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "LC_CTYPE", "TMPDIR", "TEMP", "TMP", "SystemRoot", "USERPROFILE"] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    cmd
}

fn call(cmd: &mut Command, data: Option<Vec<u8>>, seconds: u64, stdout: u64) -> Result<Vec<u8>> {
    let limits = Limits { within: Some(Duration::from_secs(seconds)), stdout, stderr: 0, own_group: false };
    let out = run_bounded(cmd, data, &limits).map_err(|_| FAILED)?;
    if !out.status.success() {
        return Err(FAILED);
    }
    Ok(out.stdout)
}

fn capabilities(data: &[u8], lang: &str) -> Result<Value> {
    let v: Value = wire::parse(data).map_err(|_| INVALID)?;
    if v["schema"] != "cpt.ai-capabilities/1"
        || v["execution"] != "local"
        || v["language"] != lang
        || !v["capabilities"].as_object().is_some_and(|caps| {
            caps.iter().all(|(k, s)| name::ok(k) && matches!(s.as_str(), Some("available" | "unsupported" | "missing" | "disabled" | "unknown")))
        })
    {
        return Err(INVALID);
    }
    Ok(v)
}

fn select(op: &str, lang: &str, paths: &[String]) -> Result<Option<String>> {
    if !(1..=4).contains(&paths.len()) || !paths.iter().all(|p| Path::new(p).is_absolute() && name::line_ok(p, 4096)) {
        return Err(BAD);
    }
    for path in paths {
        let probe = call(&mut command(path, "capabilities", lang), None, 5, MAX).and_then(|d| capabilities(&d, lang));
        if op == "capabilities" {
            let report = probe?;
            println!("{}", json!({"schema":"cpt.ai-capabilities/1","execution":"local","language":lang,"capabilities":report["capabilities"]}));
        } else if probe.is_ok_and(|c| c["capabilities"][op] == "available") {
            return Ok(Some(path.clone()));
        }
    }
    if op == "capabilities" {
        Ok(None)
    } else {
        Err("no available local provider for this operation and language")
    }
}

fn text(v: &Value, max: usize) -> bool {
    v.as_str().is_some_and(|s| name::text_check("text", s, max).is_ok())
}

fn only(value: &Value, fields: &[&str]) -> bool {
    value.as_object().is_some_and(|o| o.keys().all(|k| fields.contains(&k.as_str())))
}

fn input(op: &str, data: &[u8]) -> Result<Value> {
    if data.is_empty() {
        return Err(BAD);
    }
    match op {
        "search" | "rerank" | "ask" | "extract" => {
            let request: Value = wire::parse(data).map_err(|_| BAD)?;
            let extraction = op == "extract";
            let key = if extraction { "excerpts" } else { "documents" };
            let rows = request[key].as_array().ok_or(BAD)?;
            let mut ids = BTreeSet::new();
            if !(if extraction { only(&request, &["excerpts"]) } else { only(&request, &["documents", "query"]) && text(&request["query"], 512) })
                || !(1..=if extraction { 8 } else { 32 }).contains(&rows.len())
                || rows.iter().any(|row| {
                    !only(row, &["text", "id"])
                        || !text(&row["text"], 512)
                        || !ids.insert(row["id"].to_string())
                        || if extraction { row["id"].as_i64().is_none_or(|i| i < 0) } else { !row["id"].as_str().is_some_and(name::reference_ok) }
                })
            {
                return Err(BAD);
            }
            Ok(request)
        }
        "inspect" | "describe" => decode_image(data, None, &IMAGE_LIMITS).map(|_| Value::Null).map_err(|_| BAD),
        "sound" if data.len().is_multiple_of(2) => Ok(Value::Null),
        "sound" => Err(BAD),
        _ => {
            let s = std::str::from_utf8(data).map_err(|_| BAD)?;
            name::text_check("text", s, MAX as usize).map_err(|_| BAD)?;
            Ok(Value::from(s))
        }
    }
}

fn reply(op: &str, data: &[u8], request: &Value) -> Result<Value> {
    let v: Value = wire::parse(data).map_err(|_| INVALID)?;
    let r = &v["result"];
    if !only(&v, &["schema", "operation", "result"]) || v["schema"] != "cpt.ai-result/1" || v["operation"] != op || !r.is_object() {
        return Err(INVALID);
    }
    if op == "listen" && *r == json!({"end":true}) {
        return Ok(json!({"schema":"cpt.ai-result/1","operation":op,"result":r}));
    }
    let fields: &[&str] = match op {
        "ask" => &["text", "retrieved"],
        "search" | "rerank" => &["matches"],
        "entities" => &["people", "places", "organizations"],
        "extract" => &["items"],
        "embed" => &["vector"],
        "stream" => &["text", "final"],
        "listen" => &["text", "seq", "startMs", "endMs", "final", "utterance"],
        "inspect" => &["labels", "barcodes"],
        "sound" => &["windows"],
        _ => &["text"],
    };
    if !only(r, fields) {
        return Err(INVALID);
    }
    let valid = match op {
        "ask" | "search" | "rerank" => {
            let docs = request["documents"].as_array().ok_or(INVALID)?;
            let ask = op == "ask";
            let rows = r[if ask { "retrieved" } else { "matches" }].as_array().ok_or(INVALID)?;
            let mut seen = BTreeSet::new();
            (if ask { (1..=3).contains(&rows.len()) && text(&r["text"], MAX as usize) } else { rows.len() == docs.len() })
                && rows.iter().all(|row| {
                    let id = if ask { row } else { &row["id"] };
                    (ask || (only(row, &["id", "score"]) && row["score"].as_f64().is_some_and(f64::is_finite)))
                        && seen.insert(id.as_str())
                        && docs.iter().any(|d| d["id"] == *id)
                })
        }
        "entities" => ["people", "organizations", "places"].iter().all(|k| {
            r[k].as_array().is_some_and(|a| a.iter().all(|s| text(s, 4096) && request.as_str().is_some_and(|t| t.contains(s.as_str().unwrap_or_default()))))
        }),
        "embed" => r["vector"].as_array().is_some_and(|a| !a.is_empty() && a.len() <= 4096 && a.iter().all(|x| x.as_f64().is_some_and(f64::is_finite))),
        "extract" => {
            let rows = request["excerpts"].as_array().ok_or(INVALID)?;
            r["items"].as_array().is_some_and(|items| {
                items.len() <= 3 * rows.len()
                    && items.iter().all(|item| {
                        let Some(q) = item["quote"].as_str() else { return false };
                        only(item, &["id", "kind", "quote", "due", "assignee"])
                            && matches!(item["kind"].as_str(), Some("action" | "decision" | "open_question"))
                            && !q.trim().is_empty()
                            && rows.iter().any(|d| d["id"] == item["id"] && d["text"].as_str().is_some_and(|s| s.contains(q)))
                            && ["assignee", "due"].iter().all(|k| {
                                item[k].is_null() || (item["kind"] == "action" && item[k].as_str().is_some_and(|s| !s.trim().is_empty() && q.contains(s)))
                            })
                    })
            })
        }
        "sound" | "inspect" => {
            let inspect = op == "inspect";
            let values = r[if inspect { "labels" } else { "windows" }].as_array().ok_or(INVALID)?;
            (if inspect {
                values.len() <= 5 && r["barcodes"].as_array().is_some_and(|a| a.len() <= 128 && a.iter().all(|b| text(b, 256)))
            } else {
                (1..=128).contains(&values.len())
            }) && values.iter().all(|l| {
                only(l, if inspect { &["name", "confidence"] } else { &["name", "confidence", "startMs"] })
                    && text(&l["name"], 512)
                    && l["confidence"].as_f64().is_some_and(|n| (0.0..=1.0).contains(&n))
                    && (inspect || l["startMs"].as_u64().is_some_and(|n| n <= 31000))
            })
        }
        _ => text(&r["text"], MAX as usize),
    };
    if !valid {
        return Err(INVALID);
    }
    Ok(json!({"schema":"cpt.ai-result/1","operation":op,"result":r}))
}

fn read_request(limit: u64) -> Result<Vec<u8>> {
    // A caller can keep a pipe open after writing a valid prefix.
    let (send, recv) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("local-ai-request".into())
        .spawn(move || {
            let _ = send.send(files::read_at_most(io::stdin().lock(), limit));
        })
        .map_err(|_| FAILED)?;
    recv.recv_timeout(Duration::from_secs(30)).map_err(|_| "request timed out waiting for stdin EOF")?.map_err(|_| BAD)
}

fn run() -> Result<()> {
    let args = std::env::args_os().skip(1).take(8).map(|s| s.into_string().map_err(|_| BAD)).collect::<Result<Vec<_>>>()?;
    if args == ["--help"] {
        println!("cpt-local-ai <operation> <ja|en> <trusted-local-program>...\ncapabilities generate summarize extract embed search rerank ask entities stream listen sound inspect describe illustrate");
        return Ok(());
    }
    let meeting = args.first().is_some_and(|a| a == MEETING);
    let (op, lang, paths) = match args.as_slice() {
        [_, model, lang, paths @ ..] if meeting && model == "auto" => ("extract", lang, paths),
        [op, lang, paths @ ..] if !meeting => (op.as_str(), lang, paths),
        _ => return Err(BAD),
    };
    if !matches!(lang.as_str(), "ja" | "en") {
        return Err(BAD);
    }
    let limit = match op {
        "capabilities" | "generate" | "summarize" | "stream" | "listen" => MAX,
        "ask" | "rerank" | "search" | "extract" => 65536,
        "entities" => 4096,
        "embed" | "illustrate" => 512,
        "describe" | "inspect" => 8 << 20,
        "sound" => 960000,
        _ => return Err(BAD),
    };
    let Some(path) = select(op, lang, paths)? else { return Ok(()) };
    let mut cmd = command(&path, op, lang);
    if op == "listen" {
        return stream::run(cmd, op, None);
    }
    let mut data = read_request(limit)?;
    if meeting {
        let envelope: Value = wire::parse(&data).map_err(|_| BAD)?;
        data = envelope["text"].as_str().ok_or(BAD)?.as_bytes().to_vec();
    }
    let request = input(op, &data)?;
    if op == "stream" {
        return stream::run(cmd, op, Some(data));
    }
    let png = op == "illustrate";
    let bytes = call(&mut cmd, Some(data), if meeting { 35 } else { 60 }, if png { 8 << 20 } else { MAX })?;
    if png {
        decode_image(&bytes, Some(Raster::Png), &IMAGE_LIMITS).map_err(|_| INVALID)?;
        return io::stdout().write_all(&bytes).map_err(|_| FAILED);
    }
    let v = reply(op, &bytes, &request)?;
    if meeting {
        println!("{}", json!({"schema":MEETING,"items":v["result"]["items"]}));
    } else {
        println!("{v}");
    }
    Ok(())
}

fn main() {
    if let Err(message) = run() {
        if std::env::args_os().nth(1).is_some_and(|s| s == MEETING) {
            println!("{}", json!({"type":"error","message":message}));
        } else {
            eprintln!("{}", json!({"schema":"cpt.error/1","kind":if message==BAD{"usage"}else{"error"},"error":message}));
        }
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capability_must_be_local_and_language_bound() {
        for (execution, lang, available) in [("remote", "ja", false), ("local", "en", false), ("local", "ja", true)] {
            let c = json!({"schema":"cpt.ai-capabilities/1","language":lang,"execution":execution,"capabilities":{"ask":"available"}});
            assert_eq!(capabilities(c.to_string().as_bytes(), "ja").is_ok(), available);
        }
    }
    #[test]
    fn duplicate_fields_are_never_routed_or_accepted() {
        let ambiguous = br#"{"query":" ","query":"ok","documents":[{"id":"a","text":"ok"}]}"#;
        assert_eq!(input("search", ambiguous), Err(BAD));
        let nested = br#"{"query":"ok","documents":[{"id":"a","\u0069d":"b","text":"ok"}]}"#;
        assert_eq!(input("ask", nested), Err(BAD));
        let caps = br#"{"schema":"cpt.ai-capabilities/1","execution":"remote","execution":"local","language":"ja","capabilities":{"ask":"available"}}"#;
        assert_eq!(capabilities(caps, "ja"), Err(INVALID));
        let response = br#"{"schema":"cpt.ai-result/1","operation":"stream","result":{"text":"ok","final":false,"final":true}}"#;
        assert_eq!(reply("stream", response, &Value::Null), Err(INVALID));
    }
    #[test]
    fn ids_and_quotes_are_bound_to_request() {
        let req = json!({"query":"Q","documents":[{"id":"team/a:1","text":"line\nline"}]});
        let bytes = |v: Value| v.to_string().into_bytes();
        assert!(input("ask", &bytes(req.clone())).is_ok());
        for id in ["other", "team/a:1"] {
            let v = json!({"schema":"cpt.ai-result/1","operation":"ask","result":{"text":"answer","retrieved":[id]}});
            assert_eq!(reply("ask", &bytes(v), &req).is_ok(), id == "team/a:1");
        }
        let req = json!({"excerpts":[{"id":0,"text":"Friday"}]});
        let v = json!({"schema":"cpt.ai-result/1","operation":"extract","result":{"items":[{"kind":"action","quote":"Friday","id":0,"due":"Monday"}]}});
        assert!(reply("extract", &bytes(v), &req).is_err());
        for q in ["", "  ", "\u{1}"] {
            assert!(input("search", &bytes(json!({"query":q,"documents":[{"id":"a","text":"test"}]}))).is_err());
        }
    }
}
