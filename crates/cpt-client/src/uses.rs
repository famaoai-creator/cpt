//! Use another extension's program where the person let this one (`[cpt.uses.<use>]` in
//! `<config>/ext/<ext>.toml`), by the contract it keeps.
//!
//! ```no_run
//! use cpt_client::{uses::{Bounds, Called}, Cpt};
//! use serde_json::json;
//! let cpt = Cpt::new("/usr/local/bin/cpt").in_dir("/work/company-a");
//! // A contract is cpt.<name>/<version>; this one is made up.
//! let transcribe = cpt.uses("meeting", "transcribe", "company-a");
//! let bounds = Bounds { within: std::time::Duration::from_secs(900), answer: 1 << 20 };
//! match transcribe.call("another.transcribe/1", &json!({ "event": "standup-1203" }), &bounds)? {
//!     Called::Answer(answer) => println!("{}", answer["status"]),
//!     // Go on without it; what is the matter is said, what is only not there is not.
//!     Called::Without(why) if why.quiet => {}
//!     Called::Without(why) => eprintln!("{why}"),
//! }
//! # Ok::<(), cpt_client::Error>(())
//! ```
//!
//! The provider is run as `<its command> <contract>`, with the request as JSON on standard
//! input, and answers one JSON document. Both carry the contract as `schema`, and the
//! `compartment`. cpt is asked anew by every call (`cpt ext resolve`), so what the person
//! withdrew is not used again; nobody is handed the provider's command to keep.

use crate::{clip, err, error_line, files, kept_env, known, name, pinned, run_bounded, Cpt, Error, Limits, Stopped, BASICS, FOLDERS};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::io::Read;
use std::process::Command;
use std::time::Duration;

const SCHEMA: &str = "cpt.ext-resolve/1";
/// The most of cpt's answer that is read, and how long it may take (it reads the program).
const MAX_RESOLVED: usize = 1 << 20;
const RESOLVE_WITHIN: Duration = Duration::from_secs(60);
/// What is kept of a provider's diagnostics, and shown of them.
const MAX_DIAGNOSTICS: u64 = 16 << 10;
const MAX_SHOWN: usize = 500;

/// How long a provider may take from its start to its end, and the most bytes of its answer.
/// It has no form without a time limit: two extensions may use one another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub within: Duration,
    pub answer: u64,
}

/// The other side of [`Uses::call`]: a provider's program answers the one request on `input`
/// (at most `max` bytes). `keep` gets the compartment it is for, checked to be a name only
/// (whether it is the one meant is the provider's to ask cpt), and the contract's own fields,
/// and gives the fields of the answer; `schema` and `compartment` are read and set here.
pub fn provide<T: DeserializeOwned, E: Into<Box<dyn std::error::Error>>>(
    contract: &str,
    input: impl Read,
    max: u64,
    keep: impl FnOnce(&str, T) -> Result<Value, E>,
) -> Result<Value, Error> {
    let not_one = |why: String| err("usage", format!("not a {contract} request: {why}"));
    let bytes = files::read_at_most(input, max).map_err(|e| not_one(e.to_string()))?;
    let mut request: Value = serde_json::from_slice(&bytes).map_err(|e| not_one(e.to_string()))?;
    let fields = request.as_object_mut().ok_or_else(|| not_one("it is not an object".into()))?;
    if fields.remove("schema").as_ref().and_then(Value::as_str) != Some(contract) {
        return Err(not_one("its schema is not the contract".into()));
    }
    let compartment = fields.remove("compartment");
    let compartment = compartment.as_ref().and_then(Value::as_str).ok_or_else(|| not_one("it names no compartment".into()))?;
    name::check("compartment", compartment).map_err(not_one)?;
    let asked = serde_json::from_value(request).map_err(|e| not_one(e.to_string()))?;
    let mut answer = keep(compartment, asked).map_err(|e| known(e.into()))?;
    let fields = answer.as_object_mut().ok_or_else(|| err("protocol", format!("the answer to {contract} is not an object")))?;
    fields.insert("schema".into(), json!(contract));
    fields.insert("compartment".into(), json!(compartment));
    Ok(answer)
}

/// End a provider's program with its answer on standard output, or the `cpt.error/1` alone on
/// standard error, whose kind the caller is told.
pub fn end(answered: Result<Value, Error>) -> ! {
    match answered {
        Ok(answer) => {
            println!("{answer}");
            std::process::exit(0)
        }
        Err(e) => {
            eprintln!("{}", e.to_json());
            std::process::exit(e.exit_code().into())
        }
    }
}

/// Whether the person declared use `name` in the registration `settings` answers for (a
/// `cpt.settings/1`; a cpt that knows no uses names none): for a program that still takes an
/// older setting for the same thing, and refuses both at once.
pub fn declared(settings: &Value, name: &str) -> bool {
    settings["uses"].as_array().is_some_and(|uses| uses.iter().any(|u| u == name))
}

/// One use, in one compartment ([`Cpt::uses`]).
#[derive(Debug, Clone, Copy)]
pub struct Uses<'a> {
    cpt: &'a Cpt,
    ext: &'a str,
    name: &'a str,
    compartment: &'a str,
}

/// What came of a call that did not fail.
#[derive(Debug, Clone, PartialEq)]
pub enum Called {
    /// The provider's answer, of the contract and the compartment asked for.
    Answer(Value),
    /// Nothing was run and nothing was given to anyone. Only for an optional use, or one the
    /// person has not declared: without a required one, a call is an error (`unavailable`).
    Without(Without),
}

/// Why a use cannot be had now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Without {
    /// The state `cpt ext resolve` gave.
    pub state: String,
    /// Whether it is only not there. Everything else is something the matter: say it.
    pub quiet: bool,
    message: String,
}

impl std::fmt::Display for Without {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// The provider cpt settled on: its command and pin.
struct Provider {
    name: String,
    contract: String,
    command: Vec<String>,
    sha256: String,
}

enum Resolved {
    Ready(Provider),
    Not(Without),
}

impl Cpt {
    /// Use `name` that extension `ext` declares, in `compartment`. Nothing is asked yet.
    pub fn uses<'a>(&'a self, ext: &'a str, name: &'a str, compartment: &'a str) -> Uses<'a> {
        Uses { cpt: self, ext, name, compartment }
    }

    /// What a provider's program keeps of the environment: the user's basics and this cpt's
    /// folders (a cpt it calls is then the same one). Not the session, a console's grant or
    /// anything else given to cpt alone.
    fn provider_env(&self) -> Vec<(String, std::ffi::OsString)> {
        let mut vars = kept_env();
        vars.retain(|(k, _)| !(self.apart && k.starts_with("CPT_")));
        vars.extend(self.vars.iter().filter(|(k, _)| BASICS.iter().chain(FOLDERS).any(|kept| kept == k)).cloned());
        vars
    }
}

impl Uses<'_> {
    /// Why a call would do without it now (`None`: it is ready): for a program that says so
    /// before it starts its work. A call asks again. Without a required use, an error.
    pub fn missing(&self) -> Result<Option<Without>, Error> {
        Ok(match self.resolve()? {
            Resolved::Ready(_) => None,
            Resolved::Not(why) => Some(why),
        })
    }

    /// Ask the provider for `request` (an object; its `schema` and `compartment` are set
    /// here) by `contract`, the one this program speaks. A provider that started and did not
    /// answer as it should is an error, and no other is tried: it has what it was given.
    pub fn call(&self, contract: &str, request: &Value, bounds: &Bounds) -> Result<Called, Error> {
        self.run(contract, request, bounds, || self.resolve())
    }

    /// [`Uses::call`] with the `cpt.ext-resolve/1` just made (`held`: it is ready): for cpt
    /// itself, which answers `cpt ext call` with what it resolved in the same process.
    pub fn call_resolved(&self, (resolved, held): (&Value, bool), contract: &str, request: &Value, bounds: &Bounds) -> Result<Called, Error> {
        self.run(contract, request, bounds, || self.read(held, resolved))
    }

    fn run(&self, contract: &str, request: &Value, bounds: &Bounds, resolve: impl FnOnce() -> Result<Resolved, Error>) -> Result<Called, Error> {
        let mut request = request.as_object().cloned().ok_or_else(|| err("usage", "a request to a provider is a JSON object"))?;
        request.insert("schema".into(), json!(contract));
        request.insert("compartment".into(), json!(self.compartment));
        let provider = match resolve()? {
            Resolved::Ready(provider) => provider,
            Resolved::Not(why) => return Ok(Called::Without(why)),
        };
        if provider.contract != contract {
            return Err(err(
                "usage",
                format!(
                    "{} is declared with contract {}, and this program speaks {contract}: correct [cpt.uses.{}]",
                    self.said(),
                    provider.contract,
                    self.name
                ),
            ));
        }
        let failed = |kind: &str, what: String| err(kind, format!("{} by extension '{}': {what}", self.said(), provider.name));
        // The bytes that were hashed are the bytes that run, whatever its path holds since.
        let (mut command, _copy) = pinned::pinned_command(&provider.command[0], &provider.sha256).map_err(|e| failed("unavailable", e))?;
        self.prepare(&mut command, &provider, contract);
        let limits = Limits { within: Some(bounds.within), stdout: bounds.answer, stderr: MAX_DIAGNOSTICS, own_group: true };
        let ran = run_bounded(&mut command, Some(Value::Object(request).to_string().into_bytes()), &limits).map_err(|e| {
            let kind = match e {
                Stopped::TimedOut(_) => "timeout",
                Stopped::TooLarge(_) => "protocol",
                Stopped::Spawn(_) | Stopped::Io(_) => "spawn",
            };
            failed(kind, e.to_string())
        })?;
        if !ran.status.success() {
            let text = String::from_utf8_lossy(&ran.stderr);
            let (kind, said) = match error_line(&text) {
                Some(v) => (v["kind"].as_str().unwrap_or("error").to_owned(), v["error"].as_str().unwrap_or_default().to_owned()),
                None => ("error".to_owned(), text.into_owned()),
            };
            return Err(failed(&kind, format!("it failed ({}): {}", ran.status, clip(said.replace(name::control, " ").trim(), MAX_SHOWN))));
        }
        let answer: Value = serde_json::from_slice(&ran.stdout).map_err(|_| failed("protocol", "its answer is not one JSON document".into()))?;
        if answer["schema"] != contract {
            return Err(failed("protocol", format!("its answer is not {contract}")));
        }
        if answer["compartment"] != self.compartment {
            return Err(failed("protocol", format!("its answer is not of compartment {}", self.compartment)));
        }
        Ok(Called::Answer(answer))
    }

    fn prepare(&self, command: &mut Command, provider: &Provider, contract: &str) {
        command.args(&provider.command[1..]).arg(contract).env_clear().envs(self.cpt.provider_env());
        if let Some(dir) = &self.cpt.dir {
            command.current_dir(dir);
        }
    }

    fn said(&self) -> String {
        format!("use '{}' of extension '{}' in {}", self.name, self.ext, self.compartment)
    }

    fn resolve(&self) -> Result<Resolved, Error> {
        let args = ["ext", "resolve", self.ext, self.name, "--compartment", self.compartment];
        let answer = self.cpt.call_within(&args, SCHEMA, MAX_RESOLVED, RESOLVE_WITHIN)?;
        self.read(answer.held, &answer.value)
    }

    fn read(&self, held: bool, v: &Value) -> Result<Resolved, Error> {
        let bad = |what: &str| err("protocol", format!("cpt's answer for {} {what}", self.said()));
        if v["ext"] != self.ext || v["use"] != self.name || v["compartment"] != self.compartment {
            return Err(bad("is of another use"));
        }
        let state = v["state"].as_str().ok_or_else(|| bad("has no state"))?;
        if held != (state == "ready") {
            return Err(bad("does not agree with its exit code"));
        }
        let names = |key: &str| v[key].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
        if state == "ready" {
            let text = |key: &str| v[key].as_str().map(str::to_owned).ok_or_else(|| bad(&format!("has no {key}")));
            let command: Option<Vec<String>> = v["command"].as_array().and_then(|c| c.iter().map(|w| w.as_str().map(str::to_owned)).collect());
            let command = command.filter(|c| !c.is_empty()).ok_or_else(|| bad("has no command"))?;
            return Ok(Resolved::Ready(Provider { name: text("provider")?, contract: text("contract")?, command, sha256: text("sha256")? }));
        }
        let mut message = format!("{}: {state}", self.said());
        for (key, words) in [("provider", "provider"), ("candidates", "name one of"), ("pending", "cpt ext accept waits for"), ("reason", "because")] {
            let said = v[key].as_str().map_or_else(|| names(key), str::to_owned);
            if !said.is_empty() {
                message += &format!("; {words} {said}");
            }
        }
        // Only an optional use is done without, and one there is no word of: any other need is
        // taken for a required one.
        if !v["need"].is_null() && v["need"] != "optional" {
            return Err(err("unavailable", format!("required {message}")));
        }
        let quiet = state == "not-declared" || (state == "absent" && names("pending").is_empty());
        Ok(Resolved::Not(Without { state: state.to_owned(), quiet, message }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(held: bool, more: Value) -> Result<Resolved, Error> {
        let cpt = Cpt::new("/cpt");
        let mut v = json!({ "ext": "meeting", "use": "transcribe", "compartment": "a" });
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        cpt.uses("meeting", "transcribe", "a").read(held, &v)
    }

    fn without(more: Value) -> Without {
        match read(false, more) {
            Ok(Resolved::Not(why)) => why,
            Ok(Resolved::Ready(_)) => panic!("ready"),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn only_what_is_not_there_is_quiet() {
        assert!(without(json!({ "state": "not-declared" })).quiet);
        assert!(without(json!({ "state": "absent", "need": "optional" })).quiet);
        let waiting = without(json!({ "state": "absent", "need": "optional", "pending": ["voice"] }));
        assert!(!waiting.quiet && waiting.to_string().contains("waits for voice"), "{waiting}");
        for state in ["not-accepted", "out-of-scope", "ambiguous", "changed", "one-this-version-does-not-know"] {
            assert!(!without(json!({ "state": state, "need": "optional" })).quiet, "{state}");
        }
    }

    #[test]
    fn a_required_use_that_cannot_be_had_is_an_error_whatever_the_state() {
        for (state, need) in [("absent", "required"), ("not-accepted", "required"), ("changed", "required"), ("absent", "another-need")] {
            assert_eq!(read(false, json!({ "state": state, "need": need })).err().unwrap().kind, "unavailable", "{state} {need}");
        }
    }

    #[test]
    fn an_answer_that_does_not_hold_together_is_refused() {
        let ready =
            json!({ "state": "ready", "need": "optional", "provider": "voice", "contract": "another.transcribe/1", "command": ["/voice"], "sha256": "0" });
        assert!(matches!(read(true, ready.clone()), Ok(Resolved::Ready(_))));
        assert_eq!(read(false, ready.clone()).err().unwrap().kind, "protocol");
        assert_eq!(read(true, json!({ "state": "absent" })).err().unwrap().kind, "protocol");
        for (key, value) in
            [("command", json!([])), ("command", json!(["/voice", 1])), ("sha256", json!(null)), ("compartment", json!("b")), ("use", json!("x"))]
        {
            let mut bad = ready.clone();
            bad[key] = value;
            assert_eq!(read(true, bad).err().unwrap().kind, "protocol", "{key}");
        }
    }

    #[test]
    fn a_provider_gets_cpts_folders_and_nothing_given_to_cpt_alone() {
        let cpt = Cpt::new("/cpt")
            .apart()
            .env(crate::env::CONFIG_DIR, "/config")
            .env(crate::env::CONSOLE_GRANT, "s3cret")
            .env(crate::env::SESSION, "a")
            .env("TOKEN", "t");
        let vars = cpt.provider_env();
        let given: Vec<&str> = vars.iter().map(|(k, _)| k.as_str()).filter(|k| !BASICS.contains(k)).collect();
        assert_eq!(given, [crate::env::CONFIG_DIR]);
    }

    #[test]
    fn a_provider_reads_one_request_of_its_contract_and_says_whose_the_answer_is() {
        const CONTRACT: &str = "another.echo/1";
        let ask = |request: &str| provide(CONTRACT, request.as_bytes(), 100, |c, said: Value| if c == "b" { Err(err("refused", "no")) } else { Ok(said) });
        let v = ask(r#"{"schema":"another.echo/1","compartment":"a","x":1}"#).unwrap();
        assert_eq!(v, json!({ "schema": CONTRACT, "compartment": "a", "x": 1 }));
        assert_eq!(ask(r#"{"schema":"another.echo/1","compartment":"b"}"#).unwrap_err().kind, "refused", "its own error keeps its kind");
        for bad in [
            "",
            "[]",
            "{}",
            r#"{"schema":"another.echo/2","compartment":"a"}"#,
            r#"{"schema":"another.echo/1"}"#,
            r#"{"schema":"another.echo/1","compartment":"../a"}"#,
        ] {
            assert_eq!(ask(bad).unwrap_err().kind, "usage", "{bad}");
        }
        let long = json!({ "schema": CONTRACT, "compartment": "a", "x": "x".repeat(100) }).to_string();
        assert_eq!(ask(&long).unwrap_err().kind, "usage", "too large");
    }
}
