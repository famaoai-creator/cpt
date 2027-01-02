//! A tree whose compartment company-a has its settings looked at by a key in another one (`checks`)
//! before a rule changes them: for the tests of what rules give for a time.
use super::tree;
use serde_json::Value;
use std::fs;
use std::process::Stdio;

/// A key: keeps what it was asked, and says CONCERNS of a reason with BAD in it.
const AGENT: &str = r#"#!/usr/bin/env python3
import json, os, re, sys
here = os.path.dirname(os.path.abspath(__file__))
print(json.dumps({"type": "system", "subtype": "init", "session_id": "fake"}), flush=True)
for line in sys.stdin:
    task = json.loads(line)["message"]["content"]
    with open(os.path.join(here, "asked"), "a") as f:
        f.write(json.dumps({"task": task, "cwd": os.getcwd()}) + "\n")
    word = "CONCERNS" if "BAD" in task else "OK"
    answer = "I looked, and \x1b[31mit may reach the live service.\nVERDICT %s: %s" % (re.search(r"`VERDICT (\w+):", task).group(1), word)
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": answer, "session_id": "fake"}), flush=True)
"#;

pub const CHECKER: &str =
    "compartment = \"checks\"\nallow = [\"claude\"]\n[role.checker]\nllms = [\"claude\"]\nconnections = []\nwrite = []\nshell = false\ndevices = []\n";

pub struct Keyed {
    pub t: tree::Tree,
    grant: String,
}

impl Keyed {
    /// company-a with `label`, and the checker's compartment; no policy yet.
    pub fn new(label: &str) -> Keyed {
        let t = tree::Tree::new();
        t.write("a/.label.toml", label).write("a/work/plan.md", "BUSINESS").write("checks/.label.toml", CHECKER);
        cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:t").unwrap();
        tree::program(&t.base.join("bin/claude"), AGENT);
        let grant = tree::console_grant(&t.state, &t.root);
        Keyed { t, grant }
    }

    /// cpt as the person, or as a program of theirs: whether it went well, its JSON, all it said.
    pub fn cpt(&self, person: bool, args: &[&str], input: Option<Value>) -> (bool, Value, String) {
        let mut c = self.t.cpt("");
        let path = std::env::join_paths(std::iter::once(self.t.base.join("bin")).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap();
        c.args(args).env("PATH", path).env("HOME", &self.t.base).stdin(Stdio::null());
        if person {
            c.env("CPT_CONSOLE_GRANT", &self.grant);
        }
        if let Some(v) = input {
            let file = self.t.base.join("in.json");
            fs::write(&file, v.to_string()).unwrap();
            c.stdin(fs::File::open(file).unwrap());
        }
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    pub fn queue(&self) -> Vec<Value> {
        self.cpt(true, &["queue", "list"], None).1["items"].as_array().unwrap().clone()
    }

    /// What a tick did of `decision`.
    pub fn ticked(&self, decision: &str) -> Vec<Value> {
        let (ok, v, all) = self.cpt(false, &["autonomy", "tick"], None);
        assert!(ok, "{all}");
        v["done"].as_array().unwrap().iter().filter(|d| d["decision"] == decision).cloned().collect()
    }

    /// What the key was asked, in order.
    pub fn asked(&self) -> Vec<Value> {
        let text = fs::read_to_string(self.t.base.join("bin/asked")).unwrap_or_default();
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
}
