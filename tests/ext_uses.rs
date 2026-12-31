//! `[cpt.provides]` and `[cpt.uses]` in `<config>/ext/<name>.toml`, and what `cpt ext resolve`
//! and `cpt ext check` answer of them: each state, by the real program.
use serde_json::{json, Value};
#[path = "support/tree.rs"]
mod tree;
use tree::Tree;

const CONTRACT: &str = "cpt.transcribe/1";

struct T {
    t: Tree,
    program: String,
    sha256: String,
}

impl T {
    fn new() -> T {
        let t = Tree::new();
        t.labels(&[("company-a", "allow = []\n"), ("company-b", "allow = []\n")]);
        let program = std::env::current_exe().unwrap().canonicalize().unwrap();
        let sha256 = cpt_client::sha256_file(&program).unwrap();
        T { t, program: program.to_str().unwrap().into(), sha256 }
    }

    fn ext(&self, name: &str, text: &str) {
        let file = self.t.config.join("ext").join(format!("{name}.toml"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn provider(&self, name: &str, scopes: &str, sha256: &str) {
        self.ext(
            name,
            &format!("[cpt]\nscopes = {scopes}\n[cpt.provides.\"{CONTRACT}\"]\ncommand = ['{}', 'provide', 'local']\nsha256 = '{sha256}'\n", self.program),
        );
    }

    fn consumer(&self, more: &str) {
        self.ext("meeting", &format!("[cpt]\nscopes = [\"company-a\", \"company-b\"]\n[cpt.uses.transcribe]\ncontract = \"{CONTRACT}\"\n{more}\n"));
    }

    fn accept(&self) {
        cpt::ext::accept(None, &self.t.config, &self.t.state, "test").unwrap();
    }

    fn cpt(&self, args: &[&str]) -> (i32, Value, String) {
        let out = self.t.cpt("").args(args).output().unwrap();
        (out.status.code().unwrap(), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    fn resolve(&self, name: &str, c: &str) -> Value {
        let (code, v, err) = self.cpt(&["ext", "resolve", "meeting", name, "--compartment", c]);
        assert_eq!(code, i32::from(v["state"] != "ready"), "{v}{err}");
        assert!(v["schema"] == "cpt.ext-resolve/1" && v["ext"] == "meeting" && v["use"] == name && v["compartment"] == c, "{v}{err}");
        assert_eq!(v.get("command").is_some(), v["state"] == "ready", "{v}");
        v
    }
}

#[test]
fn a_use_is_ready_or_says_which_one_reason_it_is_not() {
    let t = T::new();
    let state = |c: &str| t.resolve("transcribe", c)["state"].as_str().unwrap().to_owned();

    t.consumer("need = \"optional\"");
    t.accept();
    assert_eq!(state("company-a"), "absent");
    assert_eq!(t.resolve("other", "company-a")["state"], "not-declared");
    assert_eq!(t.cpt(&["settings", "meeting"]).1["uses"], json!(["transcribe"]));

    // Installed is not accepted; and what is not a provider yet is named while it waits.
    t.ext("voice", "[cpt]\nscopes = [\"company-a\"]\n");
    assert_eq!(t.resolve("transcribe", "company-a")["pending"], json!(["voice"]));
    t.provider("voice", "[\"company-a\"]", &t.sha256);
    let v = t.resolve("transcribe", "company-a");
    assert_eq!((&v["state"], &v["provider"], &v["pending"]), (&json!("not-accepted"), &json!("voice"), &json!(["voice"])));

    t.accept();
    let v = t.resolve("transcribe", "company-a");
    assert_eq!((&v["state"], &v["contract"], &v["need"], &v["provider"]), (&json!("ready"), &json!(CONTRACT), &json!("optional"), &json!("voice")));
    assert_eq!((&v["command"], &v["sha256"]), (&json!([t.program, "provide", "local"]), &json!(t.sha256)));
    assert_eq!(state("company-b"), "out-of-scope");

    // A second provider is not chosen between, and one of them waiting does not choose the other.
    t.provider("cloud", "[\"*\"]", &t.sha256);
    let v = t.resolve("transcribe", "company-a");
    assert_eq!((&v["state"], &v["candidates"]), (&json!("ambiguous"), &json!(["cloud", "voice"])));
    t.consumer("need = \"optional\"\nprovider = \"voice\"\nprovider_for = { company-b = \"cloud\" }");
    let v = t.resolve("transcribe", "company-a");
    assert_eq!((&v["state"], &v["pending"]), (&json!("not-accepted"), &json!(["meeting"])), "a use the person has not accepted is none");
    t.accept();
    assert_eq!(t.resolve("transcribe", "company-a")["provider"], "voice");
    assert_eq!(t.resolve("transcribe", "company-b")["provider"], "cloud");

    // Another program than the one pinned: said so, and the other provider is not taken.
    t.provider("voice", "[\"company-a\"]", &"0".repeat(64));
    t.accept();
    let v = t.resolve("transcribe", "company-a");
    assert_eq!((&v["state"], &v["provider"]), (&json!("changed"), &json!("voice")), "{v}");
    assert!(v["reason"].is_string(), "{v}");
}

/// A small provider, run by the client as `cpt-voice` would be: what it gets, and each way it
/// may answer that is not taken for an answer.
#[cfg(unix)]
#[test]
fn a_program_calls_the_pinned_provider_and_takes_only_an_answer_to_what_it_asked() {
    use cpt_client::uses::{Bounds, Called};
    let t = T::new();
    let program = t.t.base.join("voice.sh");
    let provider = |body: &str| {
        tree::program(&program, &format!("#!/bin/sh\nrequest=$(cat)\n{body}\n"));
        let sha256 = cpt_client::sha256_file(&program).unwrap();
        let text =
            format!("[cpt]\nscopes = [\"company-a\"]\n[cpt.provides.\"{CONTRACT}\"]\ncommand = ['{}', 'local']\nsha256 = '{sha256}'\n", program.display());
        t.ext("voice", &text);
        t.accept();
    };
    let cpt = cpt_client::Cpt::new(env!("CARGO_BIN_EXE_cpt"))
        .apart()
        .in_dir(&t.t.root)
        .env("CPT_CONFIG_DIR", &t.t.config)
        .env("CPT_STATE_DIR", &t.t.state)
        .env("CPT_CONSOLE_GRANT", "s3cret");
    let within = |ms: u64| Bounds { within: std::time::Duration::from_millis(ms), answer: 4096 };
    let call_in = |c: &str, ms: u64| cpt.uses("meeting", "transcribe", c).call(CONTRACT, &json!({ "event": "e-1", "compartment": "company-b" }), &within(ms));
    let call = || call_in("company-a", 20_000);
    let without = |r: Result<Called, cpt_client::Error>| match r.unwrap() {
        Called::Without(why) => (why.state.clone(), why.quiet),
        Called::Answer(v) => panic!("answered {v}"),
    };

    t.consumer("need = \"optional\"");
    t.accept();
    assert_eq!(without(call()), ("absent".into(), true));

    // What it is given: its arguments and the contract, the request, cpt's folders; no grant.
    let good = r#"printf '{"schema":"%s","compartment":"company-a","args":"%s","config":"%s","grant":"%s","request":%s}' "$2" "$*" "$CPT_CONFIG_DIR" "$CPT_CONSOLE_GRANT" "$request""#;
    provider(good);
    let Called::Answer(v) = call().unwrap() else { panic!("not called") };
    assert_eq!((&v["args"], &v["config"], &v["grant"]), (&json!(format!("local {CONTRACT}")), &json!(t.t.config), &json!("")));
    assert_eq!(v["request"], json!({ "schema": CONTRACT, "compartment": "company-a", "event": "e-1" }), "the compartment is the one asked for");
    assert!(cpt.uses("meeting", "transcribe", "company-a").missing().unwrap().is_none());
    assert_eq!(without(call_in("company-b", 20_000)), ("out-of-scope".into(), false));
    let e = cpt.uses("meeting", "transcribe", "company-a").call("cpt.back/1", &json!({}), &within(20_000)).unwrap_err();
    assert!(e.kind == "usage" && e.message.contains(CONTRACT), "{e}");

    // Another program at its path: not run, and said. A required use is then an error.
    let ran = t.t.base.join("ran");
    tree::program(&program, &format!("#!/bin/sh\ntouch '{}'\n", ran.display()));
    assert_eq!(without(call()), ("changed".into(), false));
    t.consumer("need = \"required\"");
    assert_eq!(call().unwrap_err().kind, "unavailable", "also while its own file waits");
    t.accept();
    assert_eq!(call().unwrap_err().kind, "unavailable");
    assert!(!ran.exists());

    for (body, kind, said) in [
        ("echo '{\"schema\":\"cpt.back/1\",\"compartment\":\"company-a\"}'", "protocol", CONTRACT),
        (r#"echo "{\"schema\":\"$2\",\"compartment\":\"company-b\"}""#, "protocol", "company-a"),
        ("echo hello", "protocol", "JSON"),
        ("head -c 5000 /dev/zero", "protocol", "4096"),
        ("printf 'no\\033[31m model' >&2; exit 3", "error", "no [31m model"),
        ("echo '{\"schema\":\"cpt.error/1\",\"kind\":\"refused\",\"error\":\"not granted\"}' >&2; exit 1", "refused", "not granted"),
    ] {
        provider(body);
        let e = call().unwrap_err();
        assert!(e.kind == kind && e.message.contains(said) && e.message.contains("'voice'"), "{body}: {e}");
    }
    provider("sleep 30");
    let start = std::time::Instant::now();
    assert_eq!(call_in("company-a", 300).unwrap_err().kind, "timeout");
    assert!(start.elapsed().as_secs() < 20);

    // What the person withdraws is not used by the next call.
    provider(good);
    t.consumer("need = \"optional\"");
    t.accept();
    assert!(matches!(call().unwrap(), Called::Answer(_)));
    std::fs::remove_file(t.t.config.join("ext/voice.toml")).unwrap();
    assert_eq!(without(call()).0, "absent");
}

/// `cpt ext call`, for a program that is not in Rust: the same call, by the Python client.
#[cfg(unix)]
#[test]
fn a_python_program_calls_the_pinned_provider_through_cpt() {
    let t = T::new();
    let program = t.t.base.join("voice.sh");
    let provider = |body: &str| {
        tree::program(&program, &format!("#!/bin/sh\nrequest=$(cat)\n{body}\n"));
        let sha256 = cpt_client::sha256_file(&program).unwrap();
        t.ext(
            "voice",
            &format!("[cpt]\nscopes = [\"company-a\"]\n[cpt.provides.\"{CONTRACT}\"]\ncommand = ['{}', 'local']\nsha256 = '{sha256}'\n", program.display()),
        );
        t.accept();
    };
    let script = r#"
import json, sys
from cpt_client import Cpt, CptError
exe, tree, c, contract, within = sys.argv[1:]
try:
    a = Cpt(exe, cwd=tree).use("meeting", "transcribe", c, contract, {"event": "e-1", "compartment": "company-b"}, int(within), 1 << 20)
    print(json.dumps({"held": a.held, "value": a.value}))
except CptError as e:
    print(json.dumps({"kind": e.kind, "message": e.message}))
"#;
    let ask = |c: &str, contract: &str, within: &str| -> Value {
        let mut python = t.t.cpt("");
        let vars: Vec<_> = python.get_envs().map(|(k, v)| (k.to_owned(), v.map(|v| v.to_owned()))).collect();
        python = std::process::Command::new("python3");
        for (k, v) in vars {
            match v {
                Some(v) => python.env(k, v),
                None => python.env_remove(k),
            };
        }
        let client = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-client/python");
        python.env("PYTHONPATH", client).env("PYTHONDONTWRITEBYTECODE", "1").env("CPT_CONSOLE_GRANT", "s3cret");
        let out = python.args(["-c", script, env!("CARGO_BIN_EXE_cpt")]).arg(&t.t.root).args([c, contract, within]).output().unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)))
    };
    let call = || ask("company-a", CONTRACT, "20");

    t.consumer("need = \"optional\"");
    t.accept();
    let v = call();
    assert_eq!((&v["held"], &v["value"]["state"], &v["value"]["quiet"]), (&json!(false), &json!("absent"), &json!(true)), "{v}");
    let good = r#"printf '{"schema":"%s","compartment":"company-a","args":"%s","grant":"%s","request":%s}' "$2" "$*" "$CPT_CONSOLE_GRANT" "$request""#;
    provider(good);
    let v = call();
    assert_eq!((&v["held"], &v["value"]["args"], &v["value"]["grant"]), (&json!(true), &json!(format!("local {CONTRACT}")), &json!("")), "{v}");
    assert_eq!(v["value"]["request"], json!({ "schema": CONTRACT, "compartment": "company-a", "event": "e-1" }));
    let v = ask("company-b", CONTRACT, "20");
    assert_eq!((&v["value"]["state"], &v["value"]["quiet"]), (&json!("out-of-scope"), &json!(false)), "{v}");
    assert_eq!(ask("company-a", "cpt.back/1", "20")["kind"], "usage");
    assert_eq!(ask("company-a", CONTRACT, "0")["kind"], "usage");

    // An answer near the limit comes through whole.
    provider(r#"printf '{"schema":"%s","compartment":"company-a","n":[0' "$2"; head -c 500000 /dev/zero | tr '\000' 1 | sed 's/1/,0/g'; echo ']}'"#);
    assert_eq!(call()["value"]["n"].as_array().map(Vec::len), Some(500_001));

    // Another program at its path is not run; a required use is then an error.
    let ran = t.t.base.join("ran");
    tree::program(&program, &format!("#!/bin/sh\ntouch '{}'\n", ran.display()));
    assert_eq!(call()["value"]["state"], "changed");
    t.consumer("need = \"required\"");
    t.accept();
    let v = call();
    assert!(v["message"].as_str().is_some_and(|m| m.contains("unavailable") && m.contains("changed")), "{v}");
    assert!(!ran.exists());

    for (body, within, kind, said) in [
        ("echo '{\"schema\":\"cpt.error/1\",\"kind\":\"refused\",\"error\":\"not granted\"}' >&2; exit 1", "20", "refused", "not granted"),
        ("head -c 1100000 /dev/zero", "20", "error", "1048576"),
        (r#"echo "{\"schema\":\"$2\",\"compartment\":\"company-b\"}""#, "20", "error", "company-a"),
        ("sleep 30", "1", "error", "timeout"),
    ] {
        provider(body);
        let v = ask("company-a", CONTRACT, within);
        assert!(v["kind"] == kind && v["message"].as_str().is_some_and(|m| m.contains(said)), "{body}: {v}");
    }

    // An operator's program asks, never a session.
    let out =
        t.t.cpt("")
            .args(["ext", "call", "meeting", "transcribe", "--compartment", "company-a", "--contract", CONTRACT, "--within", "5"])
            .env("CPT_SESSION", "company-a")
            .output()
            .unwrap();
    assert!(!out.status.success() && out.stdout.is_empty() && String::from_utf8_lossy(&out.stderr).contains("operator's"), "{out:?}");
}

#[test]
fn check_tells_what_is_wrong_from_what_is_only_not_there() {
    let t = T::new();
    let check = || {
        let (code, v, err) = t.cpt(&["ext", "check"]);
        assert_eq!(code, i32::from(v["ok"] != true), "{v}{err}");
        let has = |key: &str, word: &str| v[key].as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains(word));
        (v["ok"] == true, has("wrong", "uses.transcribe"), has("warnings", "uses.transcribe"), v)
    };
    t.consumer("need = \"optional\"");
    t.accept();
    let (ok, wrong, warned, v) = check();
    assert!(ok && !wrong && !warned, "{v}");
    assert_eq!(
        v["uses"].as_array().unwrap().iter().map(|u| (&u["compartment"], &u["state"])).collect::<Vec<_>>(),
        [(&json!("company-a"), &json!("absent")), (&json!("company-b"), &json!("absent"))]
    );

    t.consumer("need = \"required\"");
    t.accept();
    assert!(!check().0 && check().1, "a required one that is absent is wrong");

    // Before the person accepts: what accepting would leave.
    t.provider("voice", "[\"*\"]", &t.sha256);
    t.provider("cloud", "[\"*\"]", &t.sha256);
    t.accept();
    t.consumer("need = \"optional\"");
    let (_, _, warned, v) = check();
    assert!(warned && v["uses"][0]["state"] == "not-accepted" && v["uses"][0]["once_accepted"] == "ambiguous", "{v}");
    assert!(v["uses"].as_array().unwrap().iter().all(|u| u.get("command").is_none()), "{v}");

    // Two that use one another.
    std::fs::remove_file(t.t.config.join("ext/cloud.toml")).unwrap();
    let both = |mine: &str, other: &str| {
        format!(
            "[cpt]\nscopes = [\"*\"]\n[cpt.uses.other]\ncontract = \"{other}\"\nneed = \"optional\"\n[cpt.provides.\"{mine}\"]\ncommand = ['{}']\nsha256 = '{}'\n",
            t.program, t.sha256
        )
    };
    t.ext("voice", &both(CONTRACT, "cpt.back/1"));
    t.ext("notes", &both("cpt.back/1", CONTRACT));
    let (_, _, _, v) = check();
    assert!(v["warnings"].to_string().contains("notes, voice use one another in company-a"), "{v}");

    // A pin that does not hold is wrong, whether the program is used or not.
    t.provider("voice", "[\"*\"]", &"0".repeat(64));
    let (ok, _, _, v) = check();
    assert!(!ok && v["wrong"].to_string().contains("pin check failed"), "{v}");
}

#[test]
fn a_registration_that_does_not_say_it_right_is_not_read() {
    let t = T::new();
    let (p, h) = (&t.program, &t.sha256);
    let parse = |text: String| cpt::store::parse_registration("x", text.as_bytes(), "x.toml".into());
    let provides = |contract: &str, command: &str, sha: &str| parse(format!("[cpt.provides.\"{contract}\"]\ncommand = {command}\nsha256 = '{sha}'\n"));
    let upper = provides(CONTRACT, &format!("['{p}']"), &h.to_uppercase()).unwrap();
    assert_eq!(upper.provides[CONTRACT].sha256, *h);
    assert_eq!(upper.settings, json!({}), "the program's own settings do not show it");
    for bad in [
        provides("transcribe", &format!("['{p}']"), h),
        provides(CONTRACT, "['voice']", h),
        provides(CONTRACT, "[]", h),
        provides(CONTRACT, &format!("['{p}', \"a\\nb\"]"), h),
        provides(CONTRACT, &format!("['{p}']"), "abc"),
        parse(format!("[cpt.provides.\"{CONTRACT}\"]\ncommand = ['{p}']\n")),
    ] {
        assert!(bad.is_err(), "{bad:?}");
    }
    let uses = |name: &str, text: &str| parse(format!("[cpt.uses.{name}]\n{text}\n"));
    let good = format!("contract = \"{CONTRACT}\"\nneed = \"optional\"");
    assert!(uses("transcribe", &format!("{good}\nwhy = \"minutes\"")).is_ok());
    for bad in [
        uses("Transcribe", &good),
        uses("transcribe", "contract = \"voice\"\nneed = \"optional\""),
        uses("transcribe", &format!("contract = \"{CONTRACT}\"")),
        uses("transcribe", &format!("contract = \"{CONTRACT}\"\nneed = \"maybe\"")),
        uses("transcribe", &format!("{good}\nprovider = \"../voice\"")),
        uses("transcribe", &format!("{good}\nprovider_for = {{ \"*\" = \"voice\" }}")),
        uses("transcribe", &format!("{good}\nwhy = \"{}\"", "x".repeat(201))),
        uses("transcribe", &format!("{good}\nwhy = \"a\\u0007b\"")),
        uses("transcribe", &format!("{good}\nchoices = [\"voice\"]")),
    ] {
        assert!(bad.is_err(), "{bad:?}");
    }
}

#[test]
fn only_an_operators_program_asks_and_only_the_person_declares() {
    let t = T::new();
    t.provider("voice", "[\"company-a\"]", &t.sha256);
    t.accept();
    let (code, _, err) = t.cpt(&["ext", "resolve", "meeting", "transcribe", "--compartment", "company-a"]);
    assert!(code == 2 && err.contains("not registered"), "{code} {err}");
    t.consumer("need = \"optional\"");
    let (code, _, err) = t.cpt(&["ext", "resolve", "meeting", "transcribe", "--compartment", "company-z"]);
    assert!(code == 2 && err.contains("company-z"), "{code} {err}");
    assert_eq!(t.cpt(&["ext", "resolve", "meeting", "transcribe"]).0, 2);
    let out = t.t.cpt("").args(["ext", "resolve", "meeting", "transcribe", "--compartment", "company-a"]).env("CPT_SESSION", "company-a").output().unwrap();
    assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");

    // A session proposes neither side, nor replaces a file that has one.
    let a = cpt::CompartmentId::new("company-a").unwrap();
    let propose = |name: &str, text: &str| {
        cpt::proposal::propose_ext(&t.t.root, &t.t.config, &t.t.state, &a, name, text, "why", "agent:r1", 1).map(|p| p.id).map_err(|e| e.to_string())
    };
    let scoped = "[cpt]\nscopes = [\"company-a\"]\n";
    let used = format!("{scoped}[cpt.uses.x]\ncontract = \"{CONTRACT}\"\nneed = \"optional\"\n");
    let provided = format!("{scoped}[cpt.provides.\"{CONTRACT}\"]\ncommand = ['{}']\nsha256 = '{}'\n", t.program, t.sha256);
    for (name, text) in [("new", used.as_str()), ("new", provided.as_str()), ("voice", scoped)] {
        assert!(propose(name, text).unwrap_err().contains("[cpt.provides]"), "{name} {text}");
    }
    assert!(propose("new", scoped).is_ok());
}

#[test]
fn a_matching_entry_in_an_oversized_manifest_does_not_grant_access() {
    let state = tempfile::tempdir().unwrap();
    let manifest = state.path().join("ext/accepted.json");
    std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    let mut text = r#"{"files":{"ext/demo.toml":"expected"}}"#.to_owned();
    std::fs::write(&manifest, &text).unwrap();
    assert!(cpt::ext::require_accepted_file(state.path(), "ext/demo.toml", "expected").is_ok());
    text.push_str(&" ".repeat(cpt::ext::MAX_CONFIG_TEXT));
    std::fs::write(manifest, text).unwrap();
    assert!(cpt::ext::require_accepted_file(state.path(), "ext/demo.toml", "expected").is_err());
}

#[test]
fn an_oversized_approval_preserves_the_previous_manifest() {
    let t = T::new();
    t.consumer("need = \"optional\"");
    t.accept();
    let path = t.t.state.join("ext/accepted.json");
    let before = std::fs::read(&path).unwrap();
    let by = "x".repeat(cpt::ext::MAX_CONFIG_TEXT);
    let result = cpt::ext::accept(None, &t.t.config, &t.t.state, &by);
    assert!(result.unwrap_err().contains("exceeds"));
    let relative = "ext/meeting.toml";
    let hash = cpt_client::sha256_file(&t.t.config.join(relative)).unwrap();
    assert!(cpt::ext::accept_file(None, &t.t.config, &t.t.state, relative, &hash, &by, "test").unwrap_err().contains("exceeds"));
    assert!(cpt::ext::accept_under(None, &t.t.config, &t.t.state, "ext", &by, "test").unwrap_err().contains("exceeds"));
    assert!(before == std::fs::read(path).unwrap());
}
