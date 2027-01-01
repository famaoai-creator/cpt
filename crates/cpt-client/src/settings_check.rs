//! A program's check of its settings before the console saves them: one
//! `cpt.settings-check-request/1` on standard input, one `cpt.settings-check/1` on standard
//! output. The program says only what is wrong with the values.
use crate::files::read_string_at_most;
use serde_json::{json, Value};

/// The most of a request that is read.
pub const MAX_REQUEST: u64 = 1 << 20;
/// The most problems an answer names (its schema's limit); the first ones are kept.
pub const MAX_PROBLEMS: usize = 50;

/// What is wrong: the dotted key (empty: the file as a whole), and why.
pub type Problem = (String, String);

/// The new values of an operator's file.
#[derive(Debug, Clone)]
pub struct Request {
    /// `ext/<name>.toml`, where the caller named it.
    pub file: Option<String>,
    pub settings: Value,
}

/// The `cpt.settings-check/1` answer to the request `raw`, by what `check` finds wrong.
/// An error when `raw` is no such request.
pub fn answer(raw: &str, check: impl FnOnce(&Request) -> Vec<Problem>) -> Result<Value, String> {
    let mut request: Value = serde_json::from_str(raw).map_err(|e| format!("not a cpt.settings-check-request/1: {e}"))?;
    if request["schema"] != "cpt.settings-check-request/1" {
        return Err("not a cpt.settings-check-request/1".into());
    }
    let request = Request { file: request["file"].as_str().map(str::to_owned), settings: request["settings"].take() };
    let problems = check(&request);
    let listed: Vec<Value> = problems.iter().take(MAX_PROBLEMS).map(|(key, message)| json!({ "key": key, "message": message })).collect();
    Ok(json!({ "schema": "cpt.settings-check/1", "ok": problems.is_empty(), "problems": listed }))
}

/// A program's `check-settings` command: [`answer`] from standard input to standard output.
pub fn run(check: impl FnOnce(&Request) -> Vec<Problem>) -> Result<(), String> {
    let raw = read_string_at_most(std::io::stdin().lock(), MAX_REQUEST).map_err(|e| format!("read stdin: {e}"))?;
    println!("{}", answer(&raw, check)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(check: impl FnOnce(&Request) -> Vec<Problem>) -> Value {
        answer(r#"{"schema":"cpt.settings-check-request/1","file":"ext/a.toml","settings":{"n":1},"text":"n = 1"}"#, check).unwrap()
    }

    #[test]
    fn the_answer_names_each_problem_by_its_key_and_at_most_fifty() {
        let ok = asked(|r| {
            assert_eq!((r.file.as_deref(), &r.settings), (Some("ext/a.toml"), &json!({ "n": 1 })));
            vec![]
        });
        assert_eq!(ok, json!({ "schema": "cpt.settings-check/1", "ok": true, "problems": [] }));
        let bad = asked(|_| (0..60).map(|i| (format!("k{i}"), "no".into())).collect());
        assert_eq!(bad["ok"], false);
        assert_eq!(bad["problems"].as_array().unwrap().len(), MAX_PROBLEMS);
        assert_eq!(bad["problems"][0], json!({ "key": "k0", "message": "no" }));
    }

    #[test]
    fn another_document_is_no_request() {
        for raw in ["", "[]", "{}", r#"{"schema":"cpt.settings-check/1"}"#] {
            assert!(answer(raw, |_| vec![]).unwrap_err().starts_with("not a cpt.settings-check-request/1"), "{raw}");
        }
    }
}
