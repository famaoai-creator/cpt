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
