//! Kits: a packaged way of working. Installing puts its declarations and pinned sources in
//! place (governed: nothing runs on its own until the person accepts); what would grant it
//! only requests, and `cpt kit status` says whether the person's files say it yet.
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
#[path = "support/tree.rs"]
mod tree;

const PROCESS: &str = r#"schema = "cpt.process/1"
name = "fix-issue"
version = 1
start = "implement"
final = ["done"]
open_on = { inbox = "issues" }

[state.implement]
work = "fix"

[fact."gh.checks"]
from = "source:gh"

[[edge]]
from = "implement"
to = "wait_ci"
cause = { work = "accepted" }

[[edge]]
from = "wait_ci"
to = "done"
cause = { fact = "gh.checks", is = { status = "success" } }
"#;

const KIT: &str = r#"schema = "cpt.kit/1"
name = "software-factory"
version = 1
description = "issue -> PR -> CI -> merge"
processes = ["processes/fix-issue.toml"]
programs = ["bin/dev-tool"]

[source.gh]
command = ["bin/gh-checks"]
hosts = ["api.github.com"]
every = "5m"

[request]
label = """
[intake.issues]
kind = "drop"

[recipe.fix]
goal = "fix {path} ({matter}) {why}"
artifact = ["work/fix/{sid}.md"]
"""
connections = """
[github]
kind = "connector"
url = "https://api.githubcopilot.com/mcp/"
effects = { "create_pull_request" = "reversible", "merge_pull_request" = "irreversible" }
"""
autonomy = """
[[rule]]
decision = "act"
tools = ["create_*"]
mode = "live"
"""
"#;

struct T {
    _t: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    config: PathBuf,
    state: PathBuf,
    kit: PathBuf,
}

impl T {
    fn new() -> T {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (root, config, state, kit) = (base.join("tree"), base.join("config"), base.join("state"), base.join("kit"));
        for d in [root.join("b"), config.clone(), state.clone(), kit.join("processes"), kit.join("bin")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\n").unwrap();
        fs::write(kit.join("kit.toml"), KIT).unwrap();
        fs::write(kit.join("processes/fix-issue.toml"), PROCESS).unwrap();
        tree::program(&kit.join("bin/gh-checks"), "#!/bin/sh\necho '{\"facts\":[]}'\n");
        fs::write(kit.join("bin/dev-tool"), "# connector helper\n").unwrap();
        T { _t: t, base, root, config, state, kit }
    }

    fn cpt(&self, args: &[&str], session: Option<&str>) -> (bool, Value, String) {
        let mut c = tree::cpt();
        c.args(args).current_dir(&self.root).stdin(Stdio::null()).env("HOME", &self.base).env("CPT_CONFIG_DIR", &self.config).env("CPT_STATE_DIR", &self.state);
        if let Some(s) = session {
            c.env("CPT_SESSION", s);
        } else {
            // No session is the person at a terminal, and what only a person or a rule
            // decides (an upgrade) asks for the console's grant.
            c.env("CPT_CONSOLE_GRANT", tree::console_grant(&self.state, &self.root));
        }
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }
}

#[test]
fn a_kit_installs_what_narrows_and_only_requests_what_would_grant() {
    let t = T::new();
    let kit = t.kit.to_str().unwrap();
    let (ok, v, all) = t.cpt(&["kit", "check", kit], None);
    assert!(ok && v["processes"][0]["process"] == "fix-issue", "{all}");
    let sha = v["processes"][0]["sha256"].as_str().unwrap().to_owned();
    // A session may not install one.
    let (ok, _, _) = t.cpt(&["kit", "install", kit], Some("company-b"));
    assert!(!ok);
    let (ok, _, all) = t.cpt(&["kit", "install", kit], None);
    assert!(ok, "{all}");
    assert_eq!(fs::read_to_string(t.config.join("processes/fix-issue.toml")).unwrap(), PROCESS);
    let sources = fs::read_to_string(t.config.join("sources.toml")).unwrap();
    let installed = t.config.join("kits/software-factory/bin/gh-checks");
    assert!(installed.is_file() && sources.contains(&installed.display().to_string()) && sources.contains("api.github.com"), "{sources}");
    assert_eq!(fs::read_to_string(t.config.join("kits/software-factory/bin/dev-tool")).unwrap(), "# connector helper\n");
    assert_eq!(cpt::matter::sources(&t.config).unwrap()["gh"].sha256, cpt::runtime::sha256_file(&installed).unwrap());
    // Nothing that grants was written.
    assert!(!t.config.join("autonomy.toml").exists() && !t.config.join("connections.toml").exists());
    assert_eq!(fs::read_to_string(t.root.join("b/.label.toml")).unwrap(), "compartment = \"company-b\"\n");
    // Governed: unattended runs wait for the person to accept the change.
    assert!(cpt::ext::fingerprint(&t.config).keys().any(|k| k.starts_with("kits/")));
    // The requests, none adopted yet.
    let (ok, v, all) = t.cpt(&["kit", "status", "software-factory", "--compartment", "company-b"], None);
    assert!(!ok && v["all_adopted"] == false, "{all}");
    let reqs = v["requests"].as_array().unwrap();
    assert_eq!(reqs.len(), 3);
    let label_text = reqs[0]["text"].as_str().unwrap();
    assert!(label_text.contains(&sha) && label_text.contains("[recipe.fix]"), "{label_text}");
    // The person adopts them (here: writes the texts as given).
    fs::write(t.root.join("b/.label.toml"), format!("compartment = \"company-b\"\n{label_text}")).unwrap();
    fs::write(t.config.join("connections.toml"), "[github]\nkind = \"connector\"\nurl = \"https://api.githubcopilot.com/mcp/\"\neffects = { \"create_pull_request\" = \"reversible\", \"merge_pull_request\" = \"irreversible\" }\n").unwrap();
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n[[rule]]\ndecision = \"act\"\ntools = [\"create_*\"]\nmode = \"live\"\n").unwrap();
    let (ok, v, all) = t.cpt(&["kit", "status", "software-factory", "--compartment", "company-b"], None);
    assert!(ok && v["all_adopted"] == true, "{all}");
    // Without a compartment the label request cannot be compared: status says how to.
    let (ok, v, all) = t.cpt(&["kit", "status", "software-factory"], None);
    assert!(!ok && v["all_adopted"] == false && v["hint"].as_str().is_some_and(|h| h.contains("--compartment")), "{all}");
    // The label now uses the process, and it holds.
    let (ok, v, all) = t.cpt(&["process", "list"], None);
    assert!(ok && v["items"][0]["ok"] == true, "{all}");
    // Installing again is the same; another declaration under the same file name is refused.
    let (ok, _, all) = t.cpt(&["kit", "install", kit], None);
    assert!(ok, "{all}");
    fs::write(t.kit.join("processes/fix-issue.toml"), PROCESS.replace("version = 1", "version = 2")).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "install", kit], None);
    assert!(!ok && all.contains("does not overwrite"), "{all}");
    let (ok, v, _) = t.cpt(&["kit", "list"], None);
    assert!(ok && v["items"][0]["kit"] == "software-factory");
}

#[test]
fn a_kit_is_adopted_without_editing_toml_by_hand() {
    let t = T::new();
    let kit = t.kit.to_str().unwrap();
    let (ok, _, all) = t.cpt(&["kit", "install", kit], None);
    assert!(ok, "{all}");
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n").unwrap();
    // The person adopts: connections merged in, the label merged in (they may write it),
    // the policy's rules proposed. Nothing of TOML written by hand.
    let (ok, v, all) = t.cpt(&["kit", "adopt", "software-factory", "--compartment", "company-b"], None);
    assert!(ok, "{all}");
    let reqs = v["requests"].as_array().unwrap();
    let by_req = |w: &str| reqs.iter().find(|r| r["request"] == w).cloned().unwrap_or(Value::Null);
    assert_eq!(by_req("connections")["status"], "applied", "{all}");
    assert_eq!(by_req("label")["status"], "applied", "{all}");
    assert_eq!(by_req("autonomy")["status"], "proposed", "{all}");
    // connections.toml gained the kit's table.
    let conn = fs::read_to_string(t.config.join("connections.toml")).unwrap();
    assert!(conn.contains("[github]") && conn.contains("create_pull_request"), "{conn}");
    // The label gained the intake and the recipe with its pin, and holds.
    let label = fs::read_to_string(t.root.join("b/.label.toml")).unwrap();
    assert!(label.contains("[intake.issues]") && label.contains("[recipe.fix]") && label.contains("[process.fix-issue]"), "{label}");
    assert!(label.contains("compartment = \"company-b\""), "{label}");
    let (ok, v, all) = t.cpt(&["process", "list"], None);
    assert!(ok && v["items"][0]["ok"] == true, "{all}");
    // The policy's rules wait in the queue; applying them is the person's one word.
    let pid = by_req("autonomy")["proposal"].as_str().unwrap().to_owned();
    cpt::queue::sync(&t.root, &t.state, 2).unwrap();
    cpt::proposal::decide(&t.root, &t.state, &t.config, &pid, "apply", "person:me", &|_| true).unwrap();
    // The change of the operator's files waits for acceptance, as every one does.
    let (ok, _, all) = t.cpt(&["ext", "accept"], None);
    assert!(ok, "{all}");
    // Now status exits 0: all adopted, nothing required missing (the test kit asks none).
    let (ok, v, all) = t.cpt(&["kit", "status", "software-factory", "--compartment", "company-b"], None);
    assert!(ok && v["all_adopted"] == true, "{all}");
    // Adopting again converges: everything already, nothing written or proposed twice.
    let (ok, v, all) = t.cpt(&["kit", "adopt", "software-factory", "--compartment", "company-b"], None);
    assert!(ok, "{all}");
    let reqs = v["requests"].as_array().unwrap();
    assert!(reqs.iter().all(|r| r["status"] == "already"), "{all}");
    let rules = fs::read_to_string(t.config.join("autonomy.toml")).unwrap();
    assert_eq!(rules.matches("decision = \"act\"").count(), 1, "not proposed twice: {rules}");
}

#[test]
fn a_program_adopting_proposes_the_label_and_writes_only_what_is_the_operators() {
    let t = T::new();
    let kit = t.kit.to_str().unwrap();
    let (ok, _, all) = t.cpt(&["kit", "install", kit], None);
    assert!(ok, "{all}");
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n").unwrap();
    // A program outside every session (no console grant, no terminal): the label — the
    // person's — is proposed into their queue, never written; what is the operator's is written.
    let mut c = tree::cpt();
    c.args(["kit", "adopt", "software-factory", "--compartment", "company-b"])
        .current_dir(&t.root)
        .stdin(Stdio::null())
        .env("HOME", &t.base)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state);
    let o = c.output().unwrap();
    let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(o.status.success(), "{all}");
    let v: Value = serde_json::from_str(&String::from_utf8_lossy(&o.stdout)).unwrap_or(Value::Null);
    let reqs = v["requests"].as_array().unwrap();
    let by_req = |w: &str| reqs.iter().find(|r| r["request"] == w).cloned().unwrap_or(Value::Null);
    assert_eq!(by_req("label")["status"], "proposed", "{all}");
    assert_eq!(by_req("connections")["status"], "applied", "{all}");
    let label = fs::read_to_string(t.root.join("b/.label.toml")).unwrap();
    assert!(!label.contains("[intake.issues]"), "not written: {label}");
    // The proposal holds the merged whole, not the fragment.
    let pid = by_req("label")["proposal"].as_str().unwrap().to_owned();
    let waiting = cpt::proposal::waiting(&t.state).unwrap();
    let p = waiting.iter().find(|p| p.id == pid).expect("in the queue");
    assert!(p.text.contains("compartment = \"company-b\"") && p.text.contains("[intake.issues]"), "{}", p.text);
    // And a session is told cpt kit is not its at all.
    let (ok, _, all) = t.cpt(&["kit", "adopt", "software-factory", "--compartment", "company-b"], Some("company-b"));
    assert!(!ok && all.contains("not for a session"), "{all}");
}

#[test]
fn status_says_which_rules_are_missing_and_not_the_ones_the_person_narrowed() {
    let t = T::new();
    let (ok, _, all) = t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None);
    assert!(ok, "{all}");
    let of = |v: &Value| v["requests"].as_array().unwrap().iter().find(|r| r["request"] == "autonomy").cloned().unwrap();
    let (_, v, _) = t.cpt(&["kit", "status", "software-factory", "--compartment", "company-b"], None);
    let mut all: toml::Table = toml::from_str(of(&v)["missing"].as_str().unwrap()).unwrap();
    let rules = all["rule"].as_array_mut().unwrap();
    assert!(!rules.is_empty());
    // The person has the first one, narrowed: only what is left is missing.
    let first = rules.remove(0);
    let left = rules.len();
    let mut mine = first.as_table().unwrap().clone();
    mine.insert("note".into(), "mine".into());
    let policy = toml::Table::from_iter([("owner".to_owned(), "P".into()), ("rule".to_owned(), toml::Value::Array(vec![mine.into()]))]);
    fs::write(t.config.join("autonomy.toml"), toml::to_string(&policy).unwrap()).unwrap();
    let (_, v, _) = t.cpt(&["kit", "status", "software-factory", "--compartment", "company-b"], None);
    let missing: toml::Table = of(&v)["missing"].as_str().map(|m| toml::from_str(m).unwrap()).unwrap_or_default();
    let missing = missing.get("rule").and_then(|r| r.as_array()).cloned().unwrap_or_default();
    assert_eq!(missing.len(), left);
    assert!(!missing.contains(&first), "{missing:?}");
}

#[test]
fn a_conflict_is_reported_and_nothing_overwritten_when_adopting() {
    let t = T::new();
    let kit = t.kit.to_str().unwrap();
    let (ok, _, all) = t.cpt(&["kit", "install", kit], None);
    assert!(ok, "{all}");
    // The person's recipe.fix is their own (its goal already says something else).
    fs::write(
        t.root.join("b/.label.toml"),
        "compartment = \"company-b\"\n\n[recipe.fix]\ngoal = \"the person's own goal\"\nartifact = [\"work/fix/{sid}.md\"]\n",
    )
    .unwrap();
    // Nor is connections.toml: the person's github is another server.
    let conn = "[github]\nkind = \"connector\"\nurl = \"https://example.com/mcp/\"\n";
    fs::write(t.config.join("connections.toml"), conn).unwrap();
    let (ok, v, all) = t.cpt(&["kit", "adopt", "software-factory", "--compartment", "company-b"], None);
    assert!(!ok, "a conflict is no success: {all}");
    let reqs = v["requests"].as_array().unwrap();
    let connections = reqs.iter().find(|r| r["request"] == "connections").unwrap();
    assert_eq!((connections["status"].as_str(), connections["conflicts"][0]["path"].as_str()), (Some("conflict"), Some("github.url")), "{all}");
    assert_eq!(fs::read_to_string(t.config.join("connections.toml")).unwrap(), conn, "nothing of it written");
    let next = v["next"].to_string();
    assert!(next.contains("github.url") && next.contains("recipe.fix.goal"), "{next}");
    let label = reqs.iter().find(|r| r["request"] == "label").unwrap();
    assert_eq!(label["status"], "conflict", "{all}");
    assert!(label["conflicts"].as_array().unwrap().iter().any(|c| c["path"].as_str().unwrap().contains("recipe.fix.goal")), "{all}");
    // Their goal stands, and nothing of the label was written for it.
    let label_text = fs::read_to_string(t.root.join("b/.label.toml")).unwrap();
    assert!(label_text.contains("the person's own goal") && !label_text.contains("[intake.issues]"), "{label_text}");
}

#[test]
fn a_kit_that_pins_its_own_programs_or_reaches_outside_its_folder_is_refused() {
    let t = T::new();
    fs::write(t.kit.join("kit.toml"), KIT.replace("command = [\"bin/gh-checks\"]", "command = [\"bin/gh-checks\"]\nsha256 = \"00\"")).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(!ok && all.contains("give no sha256"), "{all}");
    fs::write(t.kit.join("kit.toml"), KIT.replace("processes = [\"processes/fix-issue.toml\"]", "processes = [\"../x.toml\"]")).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(!ok && all.contains("without '..'"), "{all}");
}

#[test]
fn kit_check_catches_a_label_or_connector_request_that_would_not_run() {
    let t = T::new();
    // A role may narrow the label, never widen it: dev must be in allow.
    let with_role = KIT.replace("[intake.issues]", "[role.implementer]\nconnections = [\"dev\"]\n\n[intake.issues]");
    fs::write(t.kit.join("kit.toml"), with_role).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(!ok && all.contains("not in allow"), "{all}");
    // A process action on a connector the kit declares needs a covering effect.
    fs::write(t.kit.join("kit.toml"), KIT).unwrap();
    fs::write(t.kit.join("processes/fix-issue.toml"), PROCESS.replace("work = \"fix\"", "work = \"fix\"\nactions = [\"github:delete_repo\"]")).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(!ok && all.contains("declares no effect"), "{all}");
    // An effect covers the action as it does when the call is made (cpt_core::pattern):
    // `*_repo` covers it; `delete**` names nothing (it once covered "delete...").
    for (effect, covers) in [("*_repo", true), ("delete**", false)] {
        let k = KIT.replace("\"create_pull_request\" = \"reversible\"", &format!("\"{effect}\" = \"irreversible\", \"create_pull_request\" = \"reversible\""));
        fs::write(t.kit.join("kit.toml"), k).unwrap();
        let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
        assert_eq!(ok, covers, "{effect}: {all}");
    }
    fs::write(t.kit.join("kit.toml"), KIT).unwrap();
    // A connector helper under <config>/kits/<name>/ must be listed in programs.
    fs::write(t.kit.join("processes/fix-issue.toml"), PROCESS).unwrap();
    let bad = KIT.replace("connections = \"\"\"\n[github]", "connections = \"\"\"\n[helper]\nkind = \"connector\"\ncommand = \"python3\"\nargs = [\"<config>/kits/software-factory/bin/not-installed.py\"]\n\n[github]");
    fs::write(t.kit.join("kit.toml"), bad).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(!ok && all.contains("not in programs"), "{all}");
}

const KIT2: &str = r#"schema = "cpt.kit/2"
name = "minutes"
version = 1

[requires]
"cpt.design/1" = { need = "required", why = "minutes HTML styling" }
"cpt.glossary/1" = { need = "optional" }
"#;

impl T {
    /// A cpt.kit/2 kit folder with `text` as its kit.toml.
    fn kit2(&self, text: &str) -> String {
        let d = self.base.join("kit2");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("kit.toml"), text).unwrap();
        d.display().to_string()
    }
    /// Every file under the compartment's folder, with its content.
    fn snapshot(&self, dir: &str) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(p: &std::path::Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            for e in fs::read_dir(p).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    out.push((p.clone(), Vec::new()));
                    walk(&p, out);
                } else {
                    out.push((p.clone(), fs::read(&p).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root.join(dir), &mut out);
        out.sort();
        out
    }
}

#[test]
fn a_kit_2_declares_the_definition_types_it_needs_and_check_shows_them() {
    let t = T::new();
    let (ok, v, all) = t.cpt(&["kit", "check", &t.kit2(KIT2)], None);
    assert!(ok, "{all}");
    let r = v["requires"].as_array().unwrap();
    assert_eq!(r.len(), 2);
    assert!(r[0]["type"] == "cpt.design/1" && r[0]["need"] == "required" && r[0]["why"] == "minutes HTML styling", "{v}");
    assert!(r[1]["type"] == "cpt.glossary/1" && r[1]["need"] == "optional" && r[1]["why"].is_null(), "{v}");
}

#[test]
fn a_requirement_with_an_unknown_key_a_bad_type_or_too_many_entries_is_refused() {
    let t = T::new();
    for (bad, says) in [
        (KIT2.replace("need = \"optional\"", "need = \"optional\", min = 1"), "unknown field"),
        (KIT2.replace("need = \"optional\"", "need = \"maybe\""), "unknown variant"),
        (KIT2.replace("\"cpt.glossary/1\"", "\"glossary\""), "a definition type"),
        (KIT2.replace("\"cpt.glossary/1\"", "\"cpt.Glossary/01\""), "a definition type"),
        (KIT2.replace("why = \"minutes HTML styling\"", "why = \"two\\nlines\""), "one line"),
        (KIT2.replace("schema = \"cpt.kit/2\"", "schema = \"cpt.kit/9\""), "schema is"),
        (format!("{KIT2}{}", (0..40).map(|i| format!("\"cpt.t{i}/1\" = {{ need = \"optional\" }}\n")).collect::<String>()), "at most 32"),
    ] {
        let (ok, _, all) = t.cpt(&["kit", "check", &t.kit2(&bad)], None);
        assert!(!ok && all.contains(says), "{says}: {all}");
    }
}

#[test]
fn a_kit_1_is_unchanged_and_may_not_carry_requires() {
    let t = T::new();
    // The software factory (cpt.kit/1) still checks, with no requirements.
    let (ok, v, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(ok && v["requires"].as_array().unwrap().is_empty(), "{all}");
    // [requires] is cpt.kit/2's.
    let (ok, _, all) = t.cpt(&["kit", "check", &t.kit2(&KIT2.replace("cpt.kit/2", "cpt.kit/1"))], None);
    assert!(!ok && all.contains("[requires] is cpt.kit/2"), "{all}");
}

#[test]
fn install_records_the_requirements_and_status_says_which_definitions_the_compartment_has() {
    let t = T::new();
    let dir = t.kit2(KIT2);
    let (ok, v, all) = t.cpt(&["kit", "install", &dir], None);
    assert!(ok && v["next"].as_str().unwrap().contains("cpt def add"), "{all}");
    // Installing brings no definitions.
    assert!(!t.root.join("b/defs").exists());
    // Without a compartment: unknown, so not satisfied.
    let (ok, v, all) = t.cpt(&["kit", "status", "minutes"], None);
    assert!(!ok && v["requires_satisfied"] == false && v["requires"][0]["present"].is_null(), "{all}");
    // The required design is missing in company-b: status says so, and exits 1.
    let (ok, v, all) = t.cpt(&["kit", "status", "minutes", "--compartment", "company-b"], None);
    assert!(!ok && v["requires"][0]["present"] == false && v["missing_required"][0] == "cpt.design/1", "{all}");
    assert!(v["requires_hint"].as_str().unwrap().contains("cpt def add company-b"), "{v}");
    // The compartment adds the design (the optional glossary may stay missing): satisfied.
    let b = cpt::CompartmentId::new("company-b").unwrap();
    cpt::defs::put(&t.root, &b, "schema = \"cpt.design/1\"\nname = \"house\"\n", cpt::defs::Put::Add, "person:me").unwrap();
    let (ok, v, all) = t.cpt(&["kit", "status", "minutes", "--compartment", "company-b"], None);
    assert!(ok && v["requires_satisfied"] == true && v["requires"][0]["names"][0] == "house" && v["requires"][1]["present"] == false, "{all}");
    let (_, v, _) = t.cpt(&["kit", "list"], None);
    assert_eq!(v["items"][0]["requires"][0]["type"], "cpt.design/1");
}

#[test]
fn kit_status_never_writes_to_the_compartment() {
    let t = T::new();
    t.cpt(&["kit", "install", &t.kit2(KIT2)], None);
    let before = t.snapshot("b");
    for _ in 0..2 {
        t.cpt(&["kit", "status", "minutes", "--compartment", "company-b"], None);
    }
    assert_eq!(before, t.snapshot("b"));
    assert!(!t.root.join("b/defs").exists());
}

#[test]
fn a_session_cannot_read_another_compartments_definitions_through_kit_status() {
    let t = T::new();
    fs::create_dir_all(t.root.join("c")).unwrap();
    fs::write(t.root.join("c/.label.toml"), "compartment = \"company-c\"\n").unwrap();
    t.cpt(&["kit", "install", &t.kit2(KIT2)], None);
    let b = cpt::CompartmentId::new("company-b").unwrap();
    cpt::defs::put(&t.root, &b, "schema = \"cpt.design/1\"\nname = \"secret-house\"\n", cpt::defs::Put::Add, "person:me").unwrap();
    // A session (of company-c) asking about company-b is refused, and learns nothing.
    let (ok, v, all) = t.cpt(&["kit", "status", "minutes", "--compartment", "company-b"], Some("company-c"));
    assert!(!ok && v.is_null() && !all.contains("secret-house") && all.contains("operator's"), "{all}");
}

#[test]
fn kit_status_takes_a_kit_name_not_a_path() {
    let tmp = tempfile::tempdir().unwrap();
    let err = cpt::kit::status(tmp.path(), &tmp.path().join("config"), None, "../outside", None).unwrap_err();
    assert!(err.contains("not a kit name"), "{err}");
}

#[test]
fn detach_and_reattach_preserve_shared_declarations_and_operator_changes() {
    let t = T::new();
    let install = ["kit", "install", t.kit.to_str().unwrap()];
    assert!(t.cpt(&install, None).0);
    let private = t.config.join("kits/software-factory");
    let shared = t.config.join("sources.toml");
    let before = fs::read(&shared).unwrap();
    let pin = t.config.join("processes/fix-issue.toml");
    let detach = ["kit", "detach", "software-factory"];
    let restore = ["kit", "reattach", "software-factory"];
    assert!(!t.cpt(&detach, Some("company-b")).0);
    assert!(!t.cpt(&["kit", "detach", "../other"], None).0);
    let (ok, v, log) = t.cpt(&detach, None);
    assert!(ok, "{log}");
    assert_eq!(v["schema"], "cpt.kit-placement/1");
    assert_eq!(v["detached"], true);
    assert_eq!(v["shared"]["sources"][0], "gh");
    assert!(!private.exists());
    assert!(t.cpt(&["kit", "list"], None).1["items"].as_array().unwrap().is_empty());
    assert_eq!(t.cpt(&["kit", "list", "detached"], None).1["items"][0]["kit"], "software-factory");
    assert!(!t.cpt(&install, None).0);
    assert!(!t.cpt(&detach, None).0);
    assert_eq!(fs::read(&shared).unwrap(), before);
    assert_eq!(fs::read_to_string(pin).unwrap(), PROCESS);
    for file in ["kits/software-factory", "kits/software-factory/bin/dev-tool"] {
        let error = cpt::ext::config_put(Some(&t.root), &t.config, &t.state, file, "x", None, "program").unwrap_err();
        assert!(error.to_string().contains("detached"), "{error}");
    }
    assert!(!private.exists());
    let copy = t.config.join("detached-kits/software-factory/bin/dev-tool");
    fs::write(&copy, "changed by operator").unwrap();
    fs::create_dir(&private).unwrap();
    assert!(!t.cpt(&restore, None).0);
    assert!(copy.exists());
    fs::remove_dir(&private).unwrap();
    let (ok, v, log) = t.cpt(&restore, None);
    assert!(ok, "{log}");
    assert_eq!(v["detached"], false);
    assert_eq!(fs::read_to_string(private.join("bin/dev-tool")).unwrap(), "changed by operator");
    assert!(!t.cpt(&restore, None).0);
    let log = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap();
    assert_eq!(log.matches("placement-completed").count(), 2);
}

#[test]
#[cfg(unix)]
fn reattach_rejects_a_link_added_while_detached() {
    let t = T::new();
    assert!(t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None).0);
    assert!(t.cpt(&["kit", "detach", "software-factory"], None).0);
    let folder = t.config.join("detached-kits/software-factory");
    std::os::unix::fs::symlink(t.config.join("sources.toml"), folder.join("unexpected")).unwrap();
    assert!(!t.cpt(&["kit", "reattach", "software-factory"], None).0);
    assert!(folder.join("kit.toml").exists());
    assert!(!t.config.join("kits/software-factory").exists());
}

#[test]
fn placement_obeys_the_config_gate_before_moving_any_files() {
    let t = T::new();
    assert!(t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None).0);
    fs::write(
        t.config.join("gate.cedar"),
        r#"forbid (principal, action == Cpt::Action::"config", resource) when { context.file == "kits/software-factory/bin/dev-tool" };"#,
    )
    .unwrap();
    let (ok, _, log) = t.cpt(&["kit", "detach", "software-factory"], None);
    assert!(!ok && log.contains("dev-tool"), "{log}");
    assert!(t.config.join("kits/software-factory/kit.toml").exists());
    assert!(!t.config.join("detached-kits/software-factory").exists());
}

#[test]
fn install_preserves_unreadable_or_malformed_shared_sources() {
    let t = T::new();
    for content in [b"\xff".as_slice(), b"source = 1\n"] {
        fs::write(t.config.join("sources.toml"), content).unwrap();
        assert!(!t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None).0);
        assert_eq!(fs::read(t.config.join("sources.toml")).unwrap(), content);
        assert!(!t.config.join("processes/fix-issue.toml").exists());
    }
}

const PROCESS_V2: &str = r#"schema = "cpt.process/1"
name = "fix-issue"
version = 2
start = "implement"
final = ["done"]
open_on = { inbox = "issues" }

[state.implement]
work = "fix the issue, carefully"

[fact."gh.checks"]
from = "source:gh"

[[edge]]
from = "implement"
to = "wait_ci"
cause = { work = "accepted" }

[[edge]]
from = "wait_ci"
to = "done"
cause = { fact = "gh.checks", is = { status = "success" } }
"#;

impl T {
    /// Install the fixture kit; its process pinned in company-b's label.
    fn install_with_pin(&self) -> String {
        let (ok, _, all) = self.cpt(&["kit", "install", self.kit.to_str().unwrap()], None);
        assert!(ok, "{all}");
        let sha = cpt::runtime::sha256_file(&self.config.join("processes/fix-issue.toml")).unwrap();
        fs::write(
            self.root.join("b/.label.toml"),
            format!("compartment = \"company-b\"\n[process.fix-issue]\nfile = \"fix-issue.toml\"\nsha256 = \"{sha}\"\n"),
        )
        .unwrap();
        sha
    }

    /// The fixture kit moved to version 2: another process text, both programs changed.
    fn kit_v2(&self) -> PathBuf {
        let d = self.base.join("kit-v2");
        fs::create_dir_all(d.join("processes")).unwrap();
        fs::create_dir_all(d.join("bin")).unwrap();
        fs::write(d.join("kit.toml"), KIT.replace("version = 1", "version = 2")).unwrap();
        fs::write(d.join("processes/fix-issue.toml"), PROCESS_V2).unwrap();
        tree::program(&d.join("bin/gh-checks"), "#!/bin/sh\necho '{\"facts\":[\"v2\"]}'\n");
        fs::write(d.join("bin/dev-tool"), "# connector helper v2\n").unwrap();
        d
    }
}

#[test]
fn install_keeps_a_pristine_copy_and_a_different_version_is_the_upgrades() {
    let t = T::new();
    assert!(t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None).0);
    let up = t.config.join("kits/software-factory/upstream");
    assert_eq!(fs::read_to_string(up.join("processes/fix-issue.toml")).unwrap(), PROCESS);
    assert_eq!(fs::read_to_string(up.join("bin/dev-tool")).unwrap(), "# connector helper\n");
    assert_eq!(fs::read_to_string(up.join("kit.toml")).unwrap(), KIT);
    // Reinstalling the same version is fine; another version is not a reinstall.
    assert!(t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None).0);
    let v2 = t.kit_v2();
    let (ok, _, all) = t.cpt(&["kit", "install", v2.to_str().unwrap()], None);
    assert!(!ok && all.contains("cpt kit upgrade"), "{all}");
    // A downgrade is the upgrade's too (it refuses), never a silent reinstall.
    fs::write(t.kit.join("kit.toml"), KIT.replace("version = 1", "version = 2")).unwrap();
    assert!(!t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None).0);
}

#[test]
fn fork_copies_a_process_or_program_for_the_operator_and_records_it() {
    let t = T::new();
    t.install_with_pin();
    // A process: copied beside the pinned one, under a name of its own.
    let (ok, v, all) = t.cpt(&["kit", "fork", "software-factory", "processes/fix-issue.toml"], None);
    assert!(ok && v["schema"] == "cpt.kit-fork/1" && v["kind"] == "process", "{all}");
    let copy = t.config.join("processes/fix-issue-custom.toml");
    assert_eq!(fs::read_to_string(&copy).unwrap(), PROCESS);
    assert_eq!(v["copy"], "processes/fix-issue-custom.toml");
    assert_eq!(v["copy_sha256"], cpt::runtime::sha256_file(&copy).unwrap());
    // The pinned one is untouched.
    assert_eq!(fs::read_to_string(t.config.join("processes/fix-issue.toml")).unwrap(), PROCESS);
    // Once only: a second fork of the same file is refused, and so is a path as a name.
    let (ok, _, all) = t.cpt(&["kit", "fork", "software-factory", "processes/fix-issue.toml"], None);
    assert!(!ok && all.contains("forked already"), "{all}");
    let (ok, _, all) = t.cpt(&["kit", "fork", "software-factory", "processes/fix-issue.toml", "--as", "../x.toml"], None);
    assert!(!ok && all.contains("plain file name"), "{all}");
    // What the kit does not bring cannot be forked.
    let (ok, _, all) = t.cpt(&["kit", "fork", "software-factory", "processes/other.toml"], None);
    assert!(!ok && all.contains("not a file of kit"), "{all}");
    // A program: copied under kits-local/, the original untouched.
    let (ok, v, all) = t.cpt(&["kit", "fork", "software-factory", "bin/dev-tool"], None);
    assert!(ok && v["kind"] == "program" && v["copy"] == "kits-local/software-factory/bin/dev-tool", "{all}");
    assert_eq!(fs::read_to_string(t.config.join("kits-local/software-factory/bin/dev-tool")).unwrap(), "# connector helper\n");
    // The ledger records both, with who and when; the audit log has the events.
    let ledger = fs::read_to_string(t.config.join("kits-local/software-factory/forks.toml")).unwrap();
    assert!(ledger.contains("processes/fix-issue.toml") && ledger.contains("bin/dev-tool") && ledger.contains("kit_version = 1"), "{ledger}");
    let log = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap();
    assert_eq!(log.matches("\"fork\"").count(), 2, "{log}");
    // kits-local is governed: a change waits for the person to accept it.
    assert!(cpt::ext::fingerprint(&t.config).keys().any(|k| k.starts_with("kits-local/")));
}

#[test]
fn diff_tells_unmodified_modified_and_missing_files_and_the_forks_drift() {
    let t = T::new();
    t.install_with_pin();
    let (ok, v, all) = t.cpt(&["kit", "diff", "software-factory"], None);
    assert!(ok && v["schema"] == "cpt.kit-diff/1" && v["upstream"] == true, "{all}");
    let files = v["files"].as_array().unwrap();
    assert!(files.iter().all(|f| f["status"] == "unmodified"), "{files:?}");
    // A working copy edited in place is modified; one gone is missing.
    fs::write(t.config.join("processes/fix-issue.toml"), format!("{PROCESS}\n# mine\n")).unwrap();
    fs::remove_file(t.config.join("kits/software-factory/bin/dev-tool")).unwrap();
    let (_, v, _) = t.cpt(&["kit", "diff", "software-factory"], None);
    let files = v["files"].as_array().unwrap();
    let process = files.iter().find(|f| f["kit_file"] == "processes/fix-issue.toml").unwrap();
    let program = files.iter().find(|f| f["kit_file"] == "bin/dev-tool").unwrap();
    assert_eq!(process["status"], "modified", "{files:?}");
    assert_eq!(program["status"], "missing", "{files:?}");
    // A fork is reported with its hashes then and now; upstream has not moved yet.
    fs::write(t.config.join("kits/software-factory/bin/dev-tool"), "# connector helper\n").unwrap();
    assert!(t.cpt(&["kit", "fork", "software-factory", "bin/dev-tool"], None).0);
    let (_, v, _) = t.cpt(&["kit", "diff", "software-factory"], None);
    let fork = &v["forks"][0];
    assert_eq!(fork["kind"], "program");
    assert_eq!(fork["copy_exists"], true);
    assert_eq!(fork["upstream_changed"], false);
    assert_eq!(fork["copy_sha256_then"], fork["copy_sha256_now"]);
}

#[test]
fn upgrade_replaces_the_pristine_reports_drift_and_never_breaks_a_pin_in_use() {
    let t = T::new();
    let pin_sha = t.install_with_pin();
    // The operator forks dev-tool (pristine working copy) and edits gh-checks in place.
    assert!(t.cpt(&["kit", "fork", "software-factory", "bin/dev-tool"], None).0);
    fs::write(t.config.join("kits/software-factory/bin/gh-checks"), "#!/bin/sh\necho '{\"facts\":[\"mine\"]}'\n").unwrap();
    let v2 = t.kit_v2();
    let (ok, v, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(ok && v["schema"] == "cpt.kit-upgrade/1" && v["from"] == 1 && v["to"] == 2, "{all}");
    // The new process is a file of its own; the pinned one is byte for byte what it was.
    let process = &v["processes"][0];
    assert_eq!(process["action"], "place");
    let placed = process["file"].as_str().unwrap();
    assert!(placed.starts_with("fix-issue.") && placed.ends_with(".toml"), "{placed}");
    assert_eq!(fs::read_to_string(t.config.join("processes").join(placed)).unwrap(), PROCESS_V2);
    assert_eq!(fs::read_to_string(t.config.join("processes/fix-issue.toml")).unwrap(), PROCESS);
    assert_eq!(cpt::runtime::sha256_file(&t.config.join("processes/fix-issue.toml")).unwrap(), pin_sha);
    // The compartment pinning it gets a shadow proposal naming the new file.
    let proposals = process["shadow_proposals"].as_array().unwrap();
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0]["compartment"], "company-b");
    assert_eq!(proposals[0]["shadow"]["file"].as_str().unwrap(), placed);
    // dev-tool's working copy was pristine: replaced. gh-checks was edited: drift, untouched.
    let programs = v["programs"].as_array().unwrap();
    let dev_tool = programs.iter().find(|p| p["kit_file"] == "bin/dev-tool").unwrap();
    let gh_checks = programs.iter().find(|p| p["kit_file"] == "bin/gh-checks").unwrap();
    assert_eq!(dev_tool["action"], "replace", "{programs:?}");
    assert_eq!(gh_checks["action"], "drift", "{programs:?}");
    assert_eq!(fs::read_to_string(t.config.join("kits/software-factory/bin/dev-tool")).unwrap(), "# connector helper v2\n");
    assert!(fs::read_to_string(t.config.join("kits/software-factory/bin/gh-checks")).unwrap().contains("mine"));
    // The fork copy is the operator's: still version 1's content.
    assert_eq!(fs::read_to_string(t.config.join("kits-local/software-factory/bin/dev-tool")).unwrap(), "# connector helper\n");
    // The source pin of the drifted gh-checks is not moved.
    let sources = cpt::matter::sources(&t.config).unwrap();
    let up1 = t.config.join("kits/software-factory/upstream.previous/bin/gh-checks");
    assert_eq!(sources["gh"].sha256, cpt::runtime::sha256_file(&up1).unwrap());
    // The pristine copies rotated: upstream is v2, one generation back is v1.
    assert_eq!(fs::read_to_string(t.config.join("kits/software-factory/upstream/bin/dev-tool")).unwrap(), "# connector helper v2\n");
    assert_eq!(fs::read_to_string(up1).unwrap(), "#!/bin/sh\necho '{\"facts\":[]}'\n");
    // Now diff sees the fork's upstream moved.
    let (_, v, _) = t.cpt(&["kit", "diff", "software-factory"], None);
    let fork = &v["forks"][0];
    assert_eq!(fork["upstream_changed"], true, "{fork}");
    assert_eq!(fork["kit_version_then"], 1);
    assert_eq!(fork["kit_version_now"], 2);
    // The audit log has the upgrade, with who did it.
    let log = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap();
    assert!(log.contains("\"upgrade\"") && log.contains("\"from\":1") && log.contains("\"to\":2"), "{log}");
    // Upgrading again to the same version, or another kit's folder, is refused.
    let (ok, _, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(!ok && all.contains("later version"), "{all}");
    let (ok, _, all) = t.cpt(&["kit", "upgrade", "software-factory", &t.kit2(KIT2)], None);
    assert!(!ok && all.contains("not \"software-factory\""), "{all}");
}

#[test]
fn a_customized_skill_is_not_overwritten_by_an_upgrade() {
    let t = T::new();
    // The tree needs a common compartment for skills.
    fs::create_dir_all(t.root.join("common")).unwrap();
    fs::write(t.root.join("common/.label.toml"), "compartment = \"common\"\n").unwrap();
    fs::create_dir_all(t.kit.join("skills/fix-ci")).unwrap();
    fs::write(t.kit.join("skills/fix-ci/SKILL.md"), "# fix ci\n").unwrap();
    fs::write(t.kit.join("kit.toml"), KIT.replace("programs = [\"bin/dev-tool\"]", "programs = [\"bin/dev-tool\"]\nskills = [\"skills/fix-ci\"]")).unwrap();
    assert!(t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None).0);
    let skill = t.root.join("common/knowledge/skills/fix-ci/SKILL.md");
    assert_eq!(fs::read_to_string(&skill).unwrap(), "# fix ci\n");
    assert_eq!(fs::read_to_string(t.config.join("kits/software-factory/upstream/skills/fix-ci/SKILL.md")).unwrap(), "# fix ci\n");
    // Forking a skill records it; it is edited in place.
    let (ok, v, all) = t.cpt(&["kit", "fork", "software-factory", "skills/fix-ci"], None);
    assert!(ok && v["kind"] == "skill", "{all}");
    fs::write(&skill, "# fix ci, my way\n").unwrap();
    let (_, v, _) = t.cpt(&["kit", "diff", "software-factory"], None);
    let files = v["files"].as_array().unwrap();
    assert_eq!(files.iter().find(|f| f["kind"] == "skill").unwrap()["status"], "modified", "{files:?}");
    // Upgrade with a changed skill: drift, the edit stays.
    let v2 = t.kit_v2();
    fs::create_dir_all(v2.join("skills/fix-ci")).unwrap();
    fs::write(v2.join("skills/fix-ci/SKILL.md"), "# fix ci v2\n").unwrap();
    fs::write(
        v2.join("kit.toml"),
        KIT.replace("version = 1", "version = 2").replace("programs = [\"bin/dev-tool\"]", "programs = [\"bin/dev-tool\"]\nskills = [\"skills/fix-ci\"]"),
    )
    .unwrap();
    let (ok, v, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(ok, "{all}");
    assert_eq!(v["skills"][0]["action"], "drift", "{v}");
    assert_eq!(fs::read_to_string(&skill).unwrap(), "# fix ci, my way\n");
    // An untouched skill would have been replaced: undo the edit, upgrade once more.
    fs::write(&skill, "# fix ci\n").unwrap();
    let v3 = t.base.join("kit-v3");
    fs::create_dir_all(v3.join("processes")).unwrap();
    fs::create_dir_all(v3.join("bin")).unwrap();
    fs::create_dir_all(v3.join("skills/fix-ci")).unwrap();
    fs::write(
        v3.join("kit.toml"),
        KIT.replace("version = 1", "version = 3").replace("programs = [\"bin/dev-tool\"]", "programs = [\"bin/dev-tool\"]\nskills = [\"skills/fix-ci\"]"),
    )
    .unwrap();
    fs::write(v3.join("processes/fix-issue.toml"), PROCESS_V2).unwrap();
    tree::program(&v3.join("bin/gh-checks"), "#!/bin/sh\necho '{\"facts\":[\"v3\"]}'\n");
    fs::write(v3.join("bin/dev-tool"), "# connector helper v3\n").unwrap();
    fs::write(v3.join("skills/fix-ci/SKILL.md"), "# fix ci v3\n").unwrap();
    let (ok, v, all) = t.cpt(&["kit", "upgrade", "software-factory", v3.to_str().unwrap()], None);
    assert!(ok, "{all}");
    // The working copy is v1's text but upstream rotated to v2: not pristine, so drift.
    assert_eq!(v["skills"][0]["action"], "drift", "{v}");
    // Align it with the pristine copy as it is now (v3's, after the rotation): a skill
    // identical to its pristine copy is replaced.
    fs::write(&skill, "# fix ci v3\n").unwrap();
    let v4 = t.base.join("kit-v4");
    fs::create_dir_all(v4.join("processes")).unwrap();
    fs::create_dir_all(v4.join("bin")).unwrap();
    fs::create_dir_all(v4.join("skills/fix-ci")).unwrap();
    fs::write(
        v4.join("kit.toml"),
        KIT.replace("version = 1", "version = 4").replace("programs = [\"bin/dev-tool\"]", "programs = [\"bin/dev-tool\"]\nskills = [\"skills/fix-ci\"]"),
    )
    .unwrap();
    fs::write(v4.join("processes/fix-issue.toml"), PROCESS_V2).unwrap();
    tree::program(&v4.join("bin/gh-checks"), "#!/bin/sh\necho '{\"facts\":[\"v4\"]}'\n");
    fs::write(v4.join("bin/dev-tool"), "# connector helper v4\n").unwrap();
    fs::write(v4.join("skills/fix-ci/SKILL.md"), "# fix ci v4\n").unwrap();
    let (ok, v, all) = t.cpt(&["kit", "upgrade", "software-factory", v4.to_str().unwrap()], None);
    assert!(ok, "{all}");
    assert_eq!(v["skills"][0]["action"], "replace", "{v}");
    assert_eq!(fs::read_to_string(&skill).unwrap(), "# fix ci v4\n");
}

#[test]
fn fork_diff_and_upgrade_refuse_a_detached_or_unknown_kit() {
    let t = T::new();
    assert!(t.cpt(&["kit", "install", t.kit.to_str().unwrap()], None).0);
    assert!(t.cpt(&["kit", "detach", "software-factory"], None).0);
    for args in [
        &["kit", "fork", "software-factory", "bin/dev-tool"][..],
        &["kit", "diff", "software-factory"][..],
        &["kit", "upgrade", "software-factory", t.kit.to_str().unwrap()][..],
    ] {
        let (ok, _, all) = t.cpt(args, None);
        assert!(!ok && all.contains("detached"), "{args:?}: {all}");
    }
    for args in [&["kit", "diff", "nosuch"][..], &["kit", "fork", "nosuch", "x"][..]] {
        let (ok, _, all) = t.cpt(args, None);
        assert!(!ok && all.contains("no kit installed"), "{args:?}: {all}");
    }
    // A session may not run any of them (the kit command is the operator's).
    assert!(!t.cpt(&["kit", "diff", "software-factory"], Some("company-b")).0);
}

#[test]
fn a_source_pin_follows_a_program_the_upgrade_replaced_but_not_one_the_operator_changed() {
    let t = T::new();
    t.install_with_pin();
    // gh-checks is pristine: the upgrade replaces it, and the source's pin follows.
    let v2 = t.kit_v2();
    let (ok, v, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(ok, "{all}");
    let gh = v["programs"].as_array().unwrap().iter().find(|p| p["kit_file"] == "bin/gh-checks").unwrap().clone();
    assert_eq!(gh["action"], "replace", "{v}");
    let source = &v["sources"][0];
    assert_eq!(source["source"], "gh");
    assert_eq!(source["updated"], true, "{v}");
    let new_sha = cpt::runtime::sha256_file(&t.config.join("kits/software-factory/bin/gh-checks")).unwrap();
    assert_eq!(cpt::matter::sources(&t.config).unwrap()["gh"].sha256, new_sha);
    assert_eq!(source["sha256"], json_string(&new_sha));
    // An entry the operator repinned is theirs: it is not moved.
    let t2 = T::new();
    t2.install_with_pin();
    let sources_path = t2.config.join("sources.toml");
    let text = fs::read_to_string(&sources_path)
        .unwrap()
        .replace(&cpt::runtime::sha256_file(&t2.config.join("kits/software-factory/bin/gh-checks")).unwrap(), &"0".repeat(64));
    fs::write(&sources_path, text).unwrap();
    let v2b = t2.kit_v2();
    let (ok, v, all) = t2.cpt(&["kit", "upgrade", "software-factory", v2b.to_str().unwrap()], None);
    assert!(ok, "{all}");
    let source = &v["sources"][0];
    assert_eq!(source["updated"], false, "{v}");
    assert_eq!(cpt::matter::sources(&t2.config).unwrap()["gh"].sha256, "0".repeat(64));
}

#[test]
fn fork_rejects_as_for_a_program_or_skill() {
    let t = T::new();
    t.install_with_pin();
    let (ok, _, all) = t.cpt(&["kit", "fork", "software-factory", "bin/dev-tool", "--as", "mine.py"], None);
    assert!(!ok && all.contains("--as names a process copy"), "{all}");
}

#[test]
fn a_corrupt_fork_ledger_is_not_an_empty_one() {
    let t = T::new();
    t.install_with_pin();
    assert!(t.cpt(&["kit", "fork", "software-factory", "bin/dev-tool"], None).0);
    fs::write(t.config.join("kits-local/software-factory/forks.toml"), "not [ valid").unwrap();
    let (ok, _, all) = t.cpt(&["kit", "diff", "software-factory"], None);
    assert!(!ok && all.contains("does not parse"), "{all}");
    let (ok, _, all) = t.cpt(&["kit", "fork", "software-factory", "processes/fix-issue.toml"], None);
    assert!(!ok && all.contains("does not parse"), "{all}");
}

#[test]
fn a_shadow_is_proposed_only_where_the_distributed_version_is_pinned() {
    let t = T::new();
    t.install_with_pin();
    // A second compartment forks the process and pins the copy: upstream's new version is
    // not its upgrade path, so it gets no shadow proposal.
    fs::create_dir_all(t.root.join("c")).unwrap();
    fs::write(t.root.join("c/.label.toml"), "compartment = \"company-c\"\n").unwrap();
    assert!(t.cpt(&["kit", "fork", "software-factory", "processes/fix-issue.toml"], None).0);
    let copy_sha = cpt::runtime::sha256_file(&t.config.join("processes/fix-issue-custom.toml")).unwrap();
    fs::write(
        t.root.join("c/.label.toml"),
        format!("compartment = \"company-c\"\n[process.fix-issue]\nfile = \"fix-issue-custom.toml\"\nsha256 = \"{copy_sha}\"\n"),
    )
    .unwrap();
    let v2 = t.kit_v2();
    let (ok, v, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(ok, "{all}");
    let proposals = v["processes"][0]["shadow_proposals"].as_array().unwrap();
    assert_eq!(proposals.len(), 1, "{proposals:?}");
    assert_eq!(proposals[0]["compartment"], "company-b", "{proposals:?}");
}

#[test]
fn a_program_or_skill_new_in_the_version_is_placed() {
    let t = T::new();
    t.install_with_pin();
    let v2 = t.kit_v2();
    // version 2 of the kit brings a program and a skill it did not have.
    fs::write(
        v2.join("kit.toml"),
        KIT.replace("version = 1", "version = 2").replace(
            "programs = [\"bin/dev-tool\"]",
            "programs = [\"bin/dev-tool\", \"bin/new-tool\"]
skills = [\"skills/fix-ci\"]",
        ),
    )
    .unwrap();
    fs::write(v2.join("bin/new-tool"), "# new in v2\n").unwrap();
    fs::create_dir_all(v2.join("skills/fix-ci")).unwrap();
    fs::write(v2.join("skills/fix-ci/SKILL.md"), "# fix ci v2\n").unwrap();
    fs::create_dir_all(t.root.join("common")).unwrap();
    fs::write(t.root.join("common/.label.toml"), "compartment = \"common\"\n").unwrap();
    let (ok, v, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(ok, "{all}");
    let new_tool = v["programs"].as_array().unwrap().iter().find(|p| p["kit_file"] == "bin/new-tool").unwrap().clone();
    assert_eq!(new_tool["action"], "place", "{new_tool}");
    assert_eq!(fs::read_to_string(t.config.join("kits/software-factory/bin/new-tool")).unwrap(), "# new in v2\n");
    let skill = &v["skills"][0];
    assert_eq!(skill["action"], "place", "{skill}");
    assert_eq!(fs::read_to_string(t.root.join("common/knowledge/skills/fix-ci/SKILL.md")).unwrap(), "# fix ci v2\n");
    // And the pristine copy has both, so a later diff can tell them.
    assert_eq!(fs::read_to_string(t.config.join("kits/software-factory/upstream/bin/new-tool")).unwrap(), "# new in v2\n");
    assert!(t.config.join("kits/software-factory/upstream/skills/fix-ci/SKILL.md").is_file());
    // A replaced program keeps its executable bit: gh-checks is replaced by the upgrade and
    // is what the pinned source runs.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(t.config.join("kits/software-factory/bin/gh-checks")).unwrap().permissions().mode();
        assert!(mode & 0o111 != 0, "mode {mode:o}");
    }
}

#[test]
fn upgrade_reports_what_the_new_version_drops() {
    let t = T::new();
    t.install_with_pin();
    // version 2 drops the source and the dev-tool program.
    let v2 = t.kit_v2();
    fs::write(
        v2.join("kit.toml"),
        KIT.replace("version = 1", "version = 2")
            .replace("programs = [\"bin/dev-tool\"]", "programs = []")
            .replace("[source.gh]\ncommand = [\"bin/gh-checks\"]\nhosts = [\"api.github.com\"]\nevery = \"5m\"\n", ""),
    )
    .unwrap();
    fs::remove_file(v2.join("bin/dev-tool")).unwrap();
    let (ok, v, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(ok, "{all}");
    let removed = v["removed"].as_array().unwrap();
    assert!(removed.iter().any(|r| r["kit_file"] == "bin/dev-tool" && r["kind"] == "program" && r["present"] == true), "{removed:?}");
    // Nothing of the operator's is removed: the file stays.
    assert!(t.config.join("kits/software-factory/bin/dev-tool").exists());
    let sources = v["sources"].as_array().unwrap();
    assert!(sources.iter().any(|s| s["source"] == "gh" && s["removed"] == true), "{sources:?}");
    // The pin in sources.toml is untouched: dropping it is the operator's.
    assert!(cpt::matter::sources(&t.config).unwrap().contains_key("gh"));
}

#[test]
fn an_interrupted_upgrade_is_named_at_the_next_one() {
    let t = T::new();
    t.install_with_pin();
    let v2 = t.kit_v2();
    assert!(t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None).0);
    // Pretend the rotation finished but the manifest did not: the kit is at 1 again while
    // the pristine copy is version 2's.
    fs::write(t.config.join("kits/software-factory/kit.toml"), KIT).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(!ok && all.contains("stopped halfway") && all.contains("copying"), "{all}");
}

#[test]
fn a_kit_file_that_links_out_of_the_kits_folder_is_refused() {
    let t = T::new();
    // A program that is a link staying inside the kit resolves and is taken.
    fs::write(t.kit.join("bin/real-tool"), "# real\n").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("real-tool", t.kit.join("bin/linked-tool")).unwrap();
        fs::write(t.kit.join("kit.toml"), KIT.replace("bin/dev-tool", "bin/linked-tool")).unwrap();
        fs::remove_file(t.kit.join("bin/dev-tool")).unwrap();
        let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
        assert!(ok, "{all}");
        // A link escaping the kit's folder is refused.
        fs::write(t.base.join("secret-outside"), "secret\n").unwrap();
        fs::remove_file(t.kit.join("bin/linked-tool")).unwrap();
        std::os::unix::fs::symlink(t.base.join("secret-outside"), t.kit.join("bin/linked-tool")).unwrap();
        let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
        assert!(!ok && all.contains("link out of the kit"), "{all}");
    }
    // Two processes under one file name are refused at check, before anything is placed.
    fs::write(t.kit.join("kit.toml"), KIT).unwrap();
    tree::program(&t.kit.join("bin/gh-checks"), "#!/bin/sh\necho x\n");
    fs::create_dir_all(t.kit.join("sub")).unwrap();
    fs::write(t.kit.join("sub/fix-issue.toml"), PROCESS).unwrap();
    fs::write(
        t.kit.join("kit.toml"),
        KIT.replace("processes = [\"processes/fix-issue.toml\"]", "processes = [\"processes/fix-issue.toml\", \"sub/fix-issue.toml\"]"),
    )
    .unwrap();
    let (ok, _, all) = t.cpt(&["kit", "check", t.kit.to_str().unwrap()], None);
    assert!(!ok && all.contains("two processes"), "{all}");
}

#[test]
fn a_rotation_interrupted_in_the_middle_is_named() {
    let t = T::new();
    t.install_with_pin();
    let v2 = t.kit_v2();
    assert!(t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None).0);
    // Pretend the rotation stopped inside itself: upstream/ is gone, upstream.previous/
    // remains. Going on would compare against no baseline, so it is named instead — and
    // diff says the same before it shows anything.
    let home = t.config.join("kits/software-factory");
    fs::remove_dir_all(home.join("upstream")).unwrap();
    fs::write(t.config.join("kits/software-factory/kit.toml"), KIT).unwrap();
    let (ok, _, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(!ok && all.contains("stopped inside the rotation"), "{all}");
    let (ok, _, all) = t.cpt(&["kit", "diff", "software-factory"], None);
    assert!(!ok && all.contains("stopped inside the rotation"), "{all}");
}

#[cfg(unix)]
#[test]
fn an_upgrade_replaces_a_link_it_does_not_write_through() {
    let t = T::new();
    t.install_with_pin();
    // A link where the program's working copy should be: the upgrade replaces the link,
    // and what it pointed at is never written.
    let outside = t.base.join("outside.txt");
    fs::write(&outside, "keep me\n").unwrap();
    let target = t.config.join("kits/software-factory/bin/dev-tool");
    fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(&outside, &target).unwrap();
    // The link still reads as the pristine copy, so the upgrade's plan is a replacement.
    fs::write(&outside, fs::read_to_string(t.config.join("kits/software-factory/upstream/bin/dev-tool")).unwrap()).unwrap();
    let v2 = t.kit_v2();
    let (ok, _, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(ok, "{all}");
    let after = fs::read_to_string(&outside).unwrap();
    assert_eq!(after, "# connector helper\n", "the file the link named: {after}");
    assert_eq!(fs::read_to_string(&target).unwrap(), "# connector helper v2\n");
    assert!(!fs::symlink_metadata(&target).unwrap().file_type().is_symlink());
}

fn json_string(s: &str) -> Value {
    Value::String(s.to_owned())
}

#[test]
fn a_drift_where_upstream_did_not_move_needs_no_merge() {
    let t = T::new();
    t.install_with_pin();
    // The operator customized gh-checks; the new version changes only dev-tool.
    fs::write(t.config.join("kits/software-factory/bin/gh-checks"), "#!/bin/sh\necho mine\n").unwrap();
    let v2 = t.kit_v2();
    tree::program(&v2.join("bin/gh-checks"), "#!/bin/sh\necho '{\"facts\":[]}'\n");
    let (ok, v, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(ok, "{all}");
    let programs = v["programs"].as_array().unwrap();
    let gh = programs.iter().find(|p| p["kit_file"] == "bin/gh-checks").unwrap();
    let dev = programs.iter().find(|p| p["kit_file"] == "bin/dev-tool").unwrap();
    assert_eq!(gh["action"], "drift");
    assert_eq!(gh["merge"], false, "{gh:?}");
    assert!(gh["why"].as_str().unwrap().contains("nothing to merge"), "{gh:?}");
    // dev-tool was pristine: replaced. Upstream moved under the customization? No merge work.
    assert_eq!(dev["action"], "replace");
    assert!(!v["next"].as_str().unwrap().contains("merge what upstream moved"), "{v}");
}

#[test]
fn a_drift_where_upstream_moved_too_is_a_real_three_way_merge() {
    let t = T::new();
    t.install_with_pin();
    fs::write(t.config.join("kits/software-factory/bin/gh-checks"), "#!/bin/sh\necho mine\n").unwrap();
    let v2 = t.kit_v2();
    let (ok, v, all) = t.cpt(&["kit", "upgrade", "software-factory", v2.to_str().unwrap()], None);
    assert!(ok, "{all}");
    let gh = v["programs"].as_array().unwrap().iter().find(|p| p["kit_file"] == "bin/gh-checks").unwrap().clone();
    assert_eq!(gh["action"], "drift");
    assert_eq!(gh["merge"], true, "{gh:?}");
    assert!(v["next"].as_str().unwrap().contains("merge what upstream moved"), "{v}");
}

const KIT3: &str = r#"schema = "cpt.kit/3"
name = "flags"
version = 1

[uses.coverage]
contract = "cpt.read-work/1"
need = "required"
why = "corrections as flags"

[uses.extra]
contract = "cpt.extra/1"
need = "optional"
"#;

#[test]
fn a_kit_3_says_what_its_programs_use_and_a_bad_or_older_one_is_refused() {
    let t = T::new();
    let (ok, v, all) = t.cpt(&["kit", "check", &t.kit2(KIT3)], None);
    assert!(ok && v["uses"][0]["contract"] == "cpt.read-work/1" && v["uses"][0]["need"] == "required" && v["uses"][1]["use"] == "extra", "{all}");
    for (bad, says) in [
        (KIT3.replace("cpt.kit/3", "cpt.kit/2"), "[uses] is cpt.kit/3"),
        (KIT3.replace("cpt.read-work/1", "voice"), "is not a contract"),
        (KIT3.replace("need = \"optional\"", "need = \"optional\"\nprovider = \"voice\""), "unknown field"),
        (KIT3.replace("uses.extra", "uses.Extra"), "use"),
        (KIT3.replace("corrections as flags", "two\\nlines"), "one line"),
        (KIT3.replace("\"flags\"", "\"flags.v2\""), "kit with [uses]"),
        (format!("{KIT3}{}", (0..40).map(|i| format!("[uses.u{i}]\ncontract = \"cpt.t/1\"\nneed = \"optional\"\n")).collect::<String>()), "at most 32"),
    ] {
        let (ok, _, all) = t.cpt(&["kit", "check", &t.kit2(&bad)], None);
        assert!(!ok && all.contains(says), "{says}: {all}");
    }
}

#[test]
fn a_kits_uses_are_shown_and_only_the_persons_file_lets_them() {
    let t = T::new();
    let (ok, v, all) = t.cpt(&["kit", "install", &t.kit2(KIT3)], None);
    assert!(ok && v["next"].as_str().unwrap().contains("ext/flags.toml"), "{all}");
    let file = t.config.join("ext/flags.toml");
    let accept = || cpt::ext::accept(None, &t.config, &t.state, "test").unwrap();
    let status = || t.cpt(&["kit", "status", "flags", "--compartment", "company-b"], None);
    accept();

    // Without a compartment it is not known; with one, it is not let yet, and nobody provides it.
    let (ok, v, all) = t.cpt(&["kit", "status", "flags"], None);
    assert!(!ok && v["uses_satisfied"] == false && v["uses"][0]["state"].is_null() && v["uses_hint"].is_string(), "{all}");
    let (ok, v, all) = status();
    assert!(!ok && v["ready"] == false && v["missing_uses"] == serde_json::json!(["coverage"]), "{all}");
    assert!(v["uses"][0]["state"] == "not-declared" && v["uses"][0]["once_declared"] == "absent", "{v}");
    assert!(v["uses"][0]["fix"].as_str().unwrap().contains("provides cpt.read-work/1"), "{v}");
    // The definitions are apart: none is missing.
    assert!(v["requires_satisfied"] == true && v["missing_required"] == serde_json::json!([]), "{v}");

    // Adopting says what to write, and writes nothing.
    let (ok, v, all) = t.cpt(&["kit", "adopt", "flags", "--compartment", "company-b"], None);
    assert!(ok && v["uses_satisfied"] == false && !file.exists(), "{all}");
    assert!(v["next"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("the person adds")), "{v}");

    // What it says, written as it is, is a registration; with a provider and accepted, it is ready.
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, v["uses_request"]["text"].as_str().unwrap()).unwrap();
    let program = t.base.join("coverage");
    tree::program(&program, "#!/bin/sh\nexit 0\n");
    let sha256 = cpt_client::sha256_file(&program).unwrap();
    let provides = format!("[cpt]\nscopes = [\"company-b\"]\n[cpt.provides.\"cpt.read-work/1\"]\ncommand = ['{}']\nsha256 = '{sha256}'\n", program.display());
    fs::write(t.config.join("ext/coverage.toml"), provides).unwrap();
    let (ok, v, all) = status();
    assert!(!ok && v["uses"][0]["state"] == "not-accepted" && v["uses_request"].is_null(), "{all}");
    accept();
    let (ok, v, all) = status();
    assert!(ok && v["ready"] == true && v["uses"][0]["state"] == "ready" && v["uses"][0]["provider"] == "coverage", "{all}");
    assert!(v["uses"][0]["command"].is_null() && v["uses"][1]["state"] == "absent", "an optional one may be absent: {v}");
    // It is what cpt ext resolve answers.
    let (ok, r, all) = t.cpt(&["ext", "resolve", "flags", "coverage", "--compartment", "company-b"], None);
    assert!(ok && r["state"] == "ready" && r["provider"] == "coverage", "{all}");

    // A subsequent overview checks the pin again, even when nothing in ext/ changed.
    let c = &cpt::intake::compartments(&t.root).unwrap()[0];
    let overview = || cpt::kit::overview(&t.root, &t.config, &t.state, c, true).unwrap();
    assert_eq!(overview()["kits"][0]["next"], "configured");
    tree::program(&program, "#!/bin/sh\nexit 1\n");
    assert_eq!(overview()["kits"][0]["next"], "uses");
    tree::program(&program, "#!/bin/sh\nexit 0\n");

    // Adding a use to a registration never expands its scopes.
    let text = fs::read_to_string(&file).unwrap();
    let limited = "[cpt]\nscopes = ['company-a']\n";
    fs::write(&file, limited).unwrap();
    accept();
    let (ok, preview, all) = status();
    assert!(!ok && preview["uses"][0]["once_declared"] == "out-of-scope", "{all}");
    let addition = preview["uses_request"]["text"].as_str().unwrap();
    assert!(!addition.contains("scopes"));
    fs::write(&file, format!("{limited}{addition}")).unwrap();
    accept();
    let (ok, actual, all) = status();
    assert!(!ok && actual["uses"][0]["state"] == preview["uses"][0]["once_declared"], "{all}");

    // Changing the contract in place preserves a provider chosen for this compartment.
    fs::write(
        &file,
        text.replace("cpt.read-work/1", "cpt.other/1").replace("[cpt.uses.coverage]", "[cpt.uses.coverage]\nprovider_for = {company-b='missing'}"),
    )
    .unwrap();
    accept();
    let (ok, v, all) = status();
    assert!(!ok && v["uses"][0]["state"] == "not-declared" && v["uses"][0]["fix"].as_str().unwrap().contains("uses cpt.other/1"), "{all}");
    assert_eq!(v["uses"][0]["once_declared"], "absent");
    assert!(v["uses_request"].is_null(), "a second table of that name would not be TOML: {v}");
}

#[test]
#[ignore = "synthetic kit overview benchmark, run with --ignored --nocapture"]
fn measure_kit_uses() {
    for (kits, providers) in [(10, 10), (100, 50), (128, 100), (500, 100)] {
        let t = T::new();
        let ext = t.config.join("ext");
        fs::create_dir_all(&ext).unwrap();
        let program = t.base.join("provider");
        tree::program(&program, &"x".repeat(1024 * 1024));
        let hash = cpt_client::sha256_file(&program).unwrap();
        for i in 0..providers {
            let contract = if i == 0 { "cpt.read-work/1".into() } else { format!("cpt.other{i}/1") };
            fs::write(
                ext.join(format!("p{i}.toml")),
                format!("[cpt]\nscopes=['*']\n[cpt.provides.'{contract}']\ncommand=['{}']\nsha256='{hash}'\n", program.display()),
            )
            .unwrap();
        }
        for i in 0..kits {
            let name = format!("flags{i}");
            let dir = t.kit2(&KIT3.replace("\"flags\"", &format!("\"{name}\"")));
            cpt::kit::install(None, &t.config, std::path::Path::new(&dir), "test").unwrap();
            fs::write(ext.join(format!("{name}.toml")), "[cpt]\nscopes=['*']\n[cpt.uses.coverage]\ncontract='cpt.read-work/1'\nneed='required'\n").unwrap();
        }
        cpt::ext::accept(None, &t.config, &t.state, "test").unwrap();
        let c = &cpt::intake::compartments(&t.root).unwrap()[0];
        let mut times = Vec::new();
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let one = cpt::kit::status(&t.root, &t.config, Some(&t.state), "flags0", Some(c)).unwrap();
            let single = start.elapsed();
            assert_eq!(one["uses"][0]["state"], "ready", "{one}");
            let start = std::time::Instant::now();
            let result = cpt::kit::overview(&t.root, &t.config, &t.state, c, true);
            times.push((single, start.elapsed()));
            if kits > 128 {
                assert!(result.unwrap_err().contains("too many"));
            } else {
                assert_eq!(result.unwrap()["kits"].as_array().unwrap().len(), kits);
            }
        }
        eprintln!("{kits} kits, {providers} providers (status, overview) {times:?}");
    }
}
