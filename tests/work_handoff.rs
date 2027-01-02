#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;
use cpt::{
    work::{
        self,
        transfer::{handoff, Request},
        Criterion, Verdict,
    },
    CompartmentId,
};
use serde_json::Value;
use std::{fs, path::Path};
use tree::Tree;

fn place(t: &Tree, name: &str) -> work::Place {
    work::place(Some(&CompartmentId::new(name).unwrap()), &t.root.join(name)).unwrap()
}
const ROUTE: &str = "[[agreement]]\nid='billing'\nowner='customer'\nreader='office'\npath='share/office'\n";
const CMD: &[&str] = &["work", "handoff", "w1:0", "office", "billing"];
fn setup() -> Tree {
    let t = Tree::new();
    t.labels(&[("customer", ""), ("office", ""), ("other", "")]).write(cpt::AGREEMENTS_FILE, ROUTE).write("customer/work/note.md", "private source text");
    let p = place(&t, "customer");
    let id = work::open(&p, "send summary", vec![Criterion::Artifact("work/note.md".into())], "person:test").unwrap();
    work::evidence(&p, &id, 0, "", "agent").unwrap();
    work::deliver(&p, &id, "", "agent").unwrap();
    work::verdict(&p, &id, Verdict::Accept, "", "person:test").unwrap();
    t
}
fn inspect(t: &Tree) -> Value {
    let out = t.cpt("customer").args(CMD).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    schema::validate(&Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas/cpt.work-handoff-1.schema.json"), &v);
    assert!(!v.to_string().contains("private source text"));
    v
}
#[test]
fn cli_previews_applies_once_tracks_completion_and_withdraws_the_copy() {
    let t = setup();
    let v = inspect(&t);
    let shared = t.root.join(v["shared"].as_str().unwrap());
    assert_eq!(shared.extension().unwrap(), "md");
    assert_eq!(v["stage"], "planned");
    assert_eq!(v["copy_present"], false);
    assert!(!shared.exists());
    let apply = || {
        let mut cmd = t.cpt("customer");
        cmd.args(CMD).args(["--apply", v["plan_sha256"].as_str().unwrap()]);
        cmd
    };
    assert!(!apply().output().unwrap().status.success());
    assert!(!apply().env("CPT_SESSION", "customer").output().unwrap().status.success());
    assert!(!shared.exists());
    let out = apply().env("CPT_CONSOLE_GRANT", tree::console_grant(&t.state, &t.root)).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let linked = inspect(&t);
    assert_eq!(linked["follow_up"]["status"], "open");
    assert_eq!(linked["copy_present"], true);
    assert_eq!(fs::read_to_string(&shared).unwrap(), "private source text");
    assert!(apply().output().unwrap().status.success());
    let p = place(&t, "office");
    assert_eq!(work::load(&t.root, &p.compartment).unwrap().len(), 1);
    assert!(!p.dir.join("inbox").exists());
    let id = linked["follow_up"]["work"].as_str().unwrap();
    let result = Path::new(linked["result"].as_str().unwrap());
    tree::w(result, "reviewed");
    work::evidence(&p, id, 0, "", "agent").unwrap();
    work::deliver(&p, id, "", "agent").unwrap();
    assert_eq!(inspect(&t)["follow_up"]["status"], "delivered");
    work::verdict(&p, id, Verdict::Accept, "", "person:test").unwrap();
    assert_eq!(inspect(&t)["follow_up"]["status"], "accepted");
    assert_eq!(inspect(&t)["completed"], true);
    let accepted = work::show(&p, id).unwrap();
    fs::write(&accepted.out[0], "modified").unwrap();
    assert_eq!(inspect(&t)["completed"], false);
    work::retract(&place(&t, "customer"), "w1", "withdraw", "person:test").unwrap();
    assert!(!shared.exists());
    assert!(!apply().output().unwrap().status.success());
}

#[test]
fn checks_route_hold_and_exact_acceptance_again_after_decision() {
    let t = setup();
    let owner = place(&t, "customer");
    let reader = place(&t, "office").compartment;
    let req = || Request { work: "w1", criterion: 0, reader: &reader, agreement: "billing" };
    let v = inspect(&t);
    let hash = v["plan_sha256"].as_str();
    for bad in [
        ROUTE.replace("share/office", "elsewhere"),
        ROUTE.replace("reader='office'", "reader='other'"),
        format!("{ROUTE}until='2000-01-01'"),
        ROUTE.repeat(2),
        format!("{ROUTE}{}", ROUTE.replace("billing", "broad").replace("reader='office'", "reader='other'")),
    ] {
        t.write(cpt::AGREEMENTS_FILE, &bad);
        assert!(handoff(&owner, &t.state, req(), hash, |_, _| panic!()).is_err());
    }
    t.write(cpt::AGREEMENTS_FILE, ROUTE);
    assert!(handoff(&owner, &t.state, req(), hash, |_, _| {
        cpt::autonomy::hold(&t.root, &t.state, "compartment:office", "wait", "person:test").unwrap();
        Ok("person:test".into())
    })
    .is_err());
    cpt::autonomy::unhold(&t.root, &t.state, "compartment:office", "person:test").unwrap();
    assert!(handoff(&owner, &t.state, req(), hash, |_, _| {
        work::retract(&owner, "w1", "changed", "person:test").unwrap();
        work::verdict(&owner, "w1", Verdict::Accept, "", "person:test").unwrap();
        Ok("person:test".into())
    })
    .is_err());
    assert_ne!(inspect(&t)["plan_sha256"], v["plan_sha256"]);
    assert!(!t.root.join(v["shared"].as_str().unwrap()).exists());
    assert!(work::load(&t.root, &reader).unwrap().is_empty());
}

#[test]
fn simultaneous_retries_open_one_work_and_never_repair_a_tampered_copy() {
    let t = setup();
    let p = place(&t, "customer");
    let reader = place(&t, "office").compartment;
    let req = || Request { work: "w1", criterion: 0, reader: &reader, agreement: "billing" };
    let v = inspect(&t);
    use std::sync::atomic::{AtomicUsize, Ordering};
    let decisions = AtomicUsize::new(0);
    let apply = || {
        handoff(&p, &t.state, req(), v["plan_sha256"].as_str(), |_, _| {
            decisions.fetch_add(1, Ordering::SeqCst);
            Ok("person:test".into())
        })
    };
    std::thread::scope(|s| {
        let a = s.spawn(apply);
        let b = s.spawn(apply);
        assert_eq!(a.join().unwrap().unwrap(), b.join().unwrap().unwrap());
    });
    assert_eq!(decisions.load(Ordering::SeqCst), 1);
    assert_eq!(work::load(&t.root, &reader).unwrap().len(), 1);
    let path = t.root.join(v["shared"].as_str().unwrap());
    fs::write(&path, "modified").unwrap();
    assert!(apply().is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "modified");
}

#[test]
fn existing_partial_publication_is_recovered_only_with_approval() {
    let t = setup();
    let p = place(&t, "customer");
    let office = place(&t, "office");
    let req = || Request { work: "w1", criterion: 0, reader: &office.compartment, agreement: "billing" };
    let v = inspect(&t);
    let shared = t.root.join(v["shared"].as_str().unwrap());
    tree::w(&shared, "private source text");
    let retry = inspect(&t);
    assert_eq!(retry["copy_present"], true);
    assert_eq!(retry["stage"], "planned");
    assert_eq!(retry["plan_sha256"], v["plan_sha256"]);
    let hash = v["plan_sha256"].as_str();
    assert!(handoff(&p, &t.state, req(), hash, |_, _| Err(cpt::CptError::refused("no"))).is_err());
    assert!(work::load(&t.root, &office.compartment).unwrap().is_empty());
    let linked = handoff(&p, &t.state, req(), hash, |_, _| Ok("person:test".into())).unwrap();
    assert_eq!(linked["stage"], "linked");
    fs::remove_file(p.dir.join("out/note.md")).unwrap();
    work::retract(&p, "w1", "withdraw", "person:test").unwrap();
    assert!(!shared.exists());
}

#[cfg(unix)]
#[test]
fn an_output_redirect_after_preview_stops_before_approval() {
    let t = setup();
    let v = inspect(&t);
    let p = place(&t, "customer");
    let office = place(&t, "office");
    let req = Request { work: "w1", criterion: 0, reader: &office.compartment, agreement: "billing" };
    fs::create_dir_all(p.dir.join("share")).unwrap();
    std::os::unix::fs::symlink(t.root.join("other"), p.dir.join("share/office")).unwrap();
    assert!(handoff(&p, &t.state, req, v["plan_sha256"].as_str(), |_, _| panic!()).is_err());
    assert!(!t.root.join(v["shared"].as_str().unwrap()).exists());
}

fn planner() -> std::path::PathBuf {
    use std::process::Command;
    let bin = Path::new(env!("CARGO_BIN_EXE_cpt")).with_file_name(format!("cpt-compartment-plan{}", std::env::consts::EXE_SUFFIX));
    if !bin.is_file() {
        let mut build = Command::new(env!("CARGO"));
        build.current_dir(env!("CARGO_MANIFEST_DIR")).args(["build", "--locked", "-p", "cpt-workflow", "--bin", "cpt-compartment-plan"]);
        if bin.parent().is_some_and(|p| p.ends_with("release")) {
            build.arg("--release");
        }
        assert!(build.status().unwrap().success());
    }
    bin
}

#[test]
fn operator_template_tracks_only_the_pinned_opening() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let bin = planner();
    let t = setup();
    let v = inspect(&t);
    for i in 0..129 {
        fs::create_dir_all(t.config.join(format!("kits/kit-{i}"))).unwrap();
    }
    let plan = |hash: &Value| {
        let request = serde_json::json!({"schema":"cpt.compartment-template/1","compartments":[{"name":"customer","kits":["meeting-minutes"],"boundaries":[
                {"owner":"sales","access":"team","retention":"year"},{"owner":"sales","access":"team","retention":"month"}
            ]},{"name":"office","kits":[]}],
            "handoffs":[{"owner":"customer","reader":"office","agreement":"billing","artifact":{"work":"w1","criterion":0,"opened_sha256":hash}},
            {"owner":"customer","reader":"office","agreement":"billing","artifact":{"work":"w1","criterion":1,"opened_sha256":hash},"target":{"kit":"report-writing","format":"followup-brief-md.v1"}}]});
        let mut cmd = Command::new(&bin);
        tree::without_cpt_env(&mut cmd);
        let mut child = cmd
            .current_dir(&t.root)
            .env("CPT_CONFIG_DIR", &t.config)
            .env("CPT_STATE_DIR", &t.state)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(request.to_string().as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("projects/workflow/schemas");
        schema::validate(&dir.join("cpt.compartment-template-1.schema.json"), &request);
        schema::validate(&dir.join("cpt.compartment-plan-1.schema.json"), &answer);
        assert_eq!(answer["compartments"][0]["kits"][0]["next"], "overview_unavailable");
        assert_eq!(answer["boundary_review"][0]["differences"], serde_json::json!(["retention"]));
        let missing = &answer["handoffs"][1];
        assert_eq!(missing["target"]["kit"], "report-writing");
        assert_eq!(missing["artifact"]["criterion"], 1);
        assert_eq!(missing["reason"], "preview_unavailable");
        assert!(missing.get("apply_args").is_none());
        answer["handoffs"][0].clone()
    };
    let stale = plan(&Value::String("0".repeat(64)));
    assert_eq!(stale["next"], "check_source");
    assert_eq!(stale["reason"], "opening_mismatch");
    assert!(stale.get("apply_args").is_none());
    let row = plan(&v["opened_sha256"]);
    assert_eq!(row["next"], "review_handoff", "{row}");
    assert_eq!(row["copy_present"], false);
    assert!(!t.root.join(v["shared"].as_str().unwrap()).exists());
    let out = t
        .cpt("customer")
        .env("CPT_CONSOLE_GRANT", tree::console_grant(&t.state, &t.root))
        .args(row["apply_args"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let tracked = plan(&v["opened_sha256"]);
    assert_eq!(tracked["next"], "track_follow_up");
    assert!(tracked.get("apply_args").is_none());
    let office = place(&t, "office");
    let id = tracked["follow_up"]["work"].as_str().unwrap();
    tree::w(Path::new(v["result"].as_str().unwrap()), "review complete");
    work::evidence(&office, id, 0, "", "agent").unwrap();
    work::deliver(&office, id, "", "agent").unwrap();
    assert_eq!(plan(&v["opened_sha256"])["next"], "review_follow_up");
    work::verdict(&office, id, Verdict::Accept, "", "person:test").unwrap();
    assert_eq!(plan(&v["opened_sha256"])["next"], "completed");
}

#[test]
fn oversized_source_or_copy_stops_before_decision() {
    for copy in [false, true] {
        let t = setup();
        let v = inspect(&t);
        let p = place(&t, "customer");
        let reader = place(&t, "office").compartment;
        let file = if copy { t.root.join(v["shared"].as_str().unwrap()) } else { p.dir.join("out/note.md") };
        tree::w(&file, "");
        fs::File::options().write(true).open(file).unwrap().set_len((8 << 20) + 1).unwrap();
        let req = Request { work: "w1", criterion: 0, reader: &reader, agreement: "billing" };
        let err = handoff(&p, &t.state, req, v["plan_sha256"].as_str(), |_, _| panic!()).unwrap_err();
        assert_eq!(err.kind, cpt::error::Kind::Refused);
        assert!(err.to_string().contains("size limit"), "{err}");
    }
}

#[test]
fn reference_lookup_preserves_scope_and_retries() {
    let t = setup();
    let v = inspect(&t);
    let source = work::SourceReference { reference: v["reference"].as_str().unwrap().into(), sha256: "a".repeat(64) };
    let open = |scope| work::open_referenced(&place(&t, scope), "other", vec![Criterion::Artifact("work/other.md".into())], "person:test", source.clone());
    assert_eq!(open("other").unwrap(), open("other").unwrap());
    assert!(open("office").is_err());
    assert!(!t.cpt("customer").args(CMD).output().unwrap().status.success());
    assert!(!t.root.join(v["shared"].as_str().unwrap()).exists());
}

#[test]
fn kit_draft_requires_configured_receiver_and_exact_plan() {
    let t = setup();
    let plain = inspect(&t);
    let shelf = t.base.join("shelf");
    let dir = shelf.join("kits/brief");
    tree::w(&dir.join("kit.toml"), "schema='cpt.kit/1'\nname='brief'\nversion=1\n[request]\nlabel='''[intake.notes]\nkind = \"drop\"\n'''\n");
    tree::w(
        &dir.join("start.toml"),
        "schema='cpt.start/1'\ntitle={ja='メモ',en='note'}\ngives={ja='案',en='draft'}\nsetup={ja='準備',en='setup'}\nwords=['draft']\naccepts=['note.v1','note.v2']\n",
    );
    cpt::kit::install(Some(&t.root), &t.config, &dir, "person:test").unwrap();
    let run = |format: &str, hash: Option<&str>| {
        let mut cmd = t.cpt("customer");
        cmd.env("CPT_SHELF", &shelf).args(CMD).args(["--kit", "brief", "--format", format]);
        if let Some(hash) = hash {
            cmd.env("CPT_CONSOLE_GRANT", tree::console_grant(&t.state, &t.root)).args(["--apply", hash]);
        }
        cmd.output().unwrap()
    };
    assert!(!run("note.v1", None).status.success());
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    assert!(!run("note.v1", None).status.success());
    t.label("office", "office", "[intake.notes]\nkind = \"drop\"\n");
    assert!(!run("note.v3", None).status.success());
    let out = run("note.v1", None);
    assert!(out.status.success(), "{out:?}");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    schema::validate(&Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas/cpt.work-handoff-1.schema.json"), &v);
    assert_ne!(plain["plan_sha256"], v["plan_sha256"]);
    assert!(v["goal"].as_str().unwrap().contains("Use kit brief v1"));
    let hash = v["plan_sha256"].as_str();
    assert!(!run("note.v2", hash).status.success());
    assert!(!t.root.join(v["shared"].as_str().unwrap()).exists());
    t.label("office", "office", "");
    assert!(!run("note.v1", hash).status.success());
    assert!(!t.root.join(v["shared"].as_str().unwrap()).exists());
    t.label("office", "office", "[intake.notes]\nkind = \"drop\"\n");
    for _ in 0..2 {
        let out = run("note.v1", hash);
        assert!(out.status.success(), "{out:?}");
    }
    let office = place(&t, "office");
    assert_eq!(work::load(&t.root, &office.compartment).unwrap().len(), 1);
    assert_eq!(work::show(&office, "w1").unwrap().goal, v["goal"]);
}

#[test]
fn legacy_copy_can_be_resumed_and_retracted_without_duplicate_publication() {
    let t = setup();
    let v = inspect(&t);
    let typed = t.root.join(v["shared"].as_str().unwrap());
    let legacy = typed.with_extension("");
    tree::w(&legacy, "private source text");
    let retry = inspect(&t);
    assert_eq!(t.root.join(retry["shared"].as_str().unwrap()), legacy);
    assert_ne!(retry["plan_sha256"], v["plan_sha256"]);
    let p = place(&t, "customer");
    let reader = place(&t, "office").compartment;
    let req = Request { work: "w1", criterion: 0, reader: &reader, agreement: "billing" };
    handoff(&p, &t.state, req, retry["plan_sha256"].as_str(), |_, _| Ok("person:test".into())).unwrap();
    assert!(!typed.exists());
    assert_eq!(inspect(&t)["stage"], "linked");
    tree::w(&typed, "private source text");
    assert!(!t.cpt("customer").args(CMD).output().unwrap().status.success());
    work::retract(&p, "w1", "withdraw", "person:test").unwrap();
    assert!(!legacy.exists() && !typed.exists());
}

#[cfg(unix)]
#[test]
fn compartment_request_rechecks_before_mutation_and_recovers_under_delegation() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let bin = planner();
    let t = Tree::new();
    t.labels(&[("common", ""), ("accounting", "")]);
    tree::program(&t.base.join("bin/claude"), "#!/bin/sh\necho '2.1.0 (Claude Code)'\n");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("projects/workflow/schemas");
    let request: Value = serde_json::from_str(include_str!("../projects/workflow/examples/request.json")).unwrap();
    schema::validate(&dir.join("cpt.compartment-request-1.schema.json"), &request);
    let invoke = |req: &Value, pin: Option<&str>, ok: bool| {
        let mut cmd = Command::new(&bin);
        tree::without_cpt_env(&mut cmd);
        cmd.arg("--request")
            .current_dir(&t.root)
            .env("HOME", &t.base)
            .env("PATH", t.base.join("bin"))
            .env("CPT_CONFIG_DIR", &t.config)
            .env("CPT_STATE_DIR", &t.state);
        if let Some(hash) = pin {
            cmd.args(["--apply", hash]);
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(req.to_string().as_bytes()).unwrap();
        let o = child.wait_with_output().unwrap();
        assert_eq!(o.status.success(), ok, "{o:?}");
        if !ok {
            assert!(o.stdout.is_empty());
            return Value::Null;
        }
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        schema::validate(&dir.join("cpt.compartment-decision-1.schema.json"), &v);
        assert!(!v.to_string().contains(request["what"].as_str().unwrap()));
        v
    };
    let q = invoke(&request, None, true);
    assert_eq!(q["action"], "create", "{q}");
    assert_eq!(q["diagnosis"]["handoffs"][0]["next"], "check_compartments");
    let pin = Some(q["plan_sha256"].as_str().unwrap());
    let client = t.root.join("customer-c");
    assert!(!client.exists());
    invoke(&request, pin, false);
    assert!(!client.exists());
    let rules = "owner='person:t'\n[[rule]]\ndecision='new'\ncompartment='customer-c'\nmode='live'\n";
    fs::write(t.config.join("autonomy.toml"), rules).unwrap();
    let mut changed = request.clone();
    changed["run"] = true.into();
    invoke(&changed, pin, false);
    assert!(!client.exists());
    // Only creation is delegated. Acceptance of the installed kit must still stop.
    invoke(&request, pin, false);
    assert!(client.exists());
    assert!(!fs::read_to_string(client.join(cpt::LABEL_FILE)).unwrap().contains("recipe"));
    let files: Value = serde_json::from_slice(&t.cpt("").args(["ext", "files"]).output().unwrap().stdout).unwrap();
    let kit: Vec<_> = files["items"].as_array().unwrap().iter().filter_map(|i| i["file"].as_str()).filter(|n| n.starts_with("kits/report-writing/")).collect();
    assert!(!kit.is_empty());
    let delegated = format!(
        "{rules}[[rule]]\ndecision='config'\nfiles={}\nmode='live'\n\
        [[rule]]\ndecision='label'\ncompartment='customer-c'\nwhat=['widen']\nmode='live'\n\
        [[rule]]\ndecision='define'\ncompartment='customer-c'\nmode='live'\n",
        serde_json::json!(kit)
    );
    fs::write(t.config.join("autonomy.toml"), delegated).unwrap();
    let q = invoke(&request, None, true);
    assert_eq!(q["action"], "update");
    assert_eq!(q["diagnosis"]["handoffs"][0]["next"], "missing");
    invoke(&request, pin, false);
    let work = invoke(&request, q["plan_sha256"].as_str(), true);
    assert_eq!(work["works"][0]["work"], "w1");
    let again = invoke(&request, None, true);
    assert_eq!(again["action"], "reuse");
    // A concurrent poll holds the nonblocking intake lock. Fail without
    // claiming success, then replan and recover the original Work.
    let poll = cpt::intake::lock(&t.state).unwrap().unwrap();
    invoke(&request, again["plan_sha256"].as_str(), false);
    drop(poll);
    let fresh = invoke(&request, None, true);
    let retry = invoke(&request, fresh["plan_sha256"].as_str(), true);
    assert_eq!(retry["works"], work["works"]);
    assert!(!t.root.join("accounting/inbox").exists());
}

#[cfg(unix)]
#[test]
fn steward_matches_requests_and_separates_link_and_monthly_authority() {
    use serde_json::json;
    use std::io::Write;
    use std::process::{Command, Stdio};
    let t = Tree::new();
    let bin = planner();
    t.labels(&[("common", ""), ("client-orchid", ""), ("accounting", "")]);
    fs::create_dir_all(t.root.join("client-orchid/share")).unwrap();
    tree::program(&t.base.join("bin/claude"), "#!/bin/sh\necho '2.1.0 (Claude Code)'\n");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("projects/workflow/schemas");
    let mut request: Value = serde_json::from_str(include_str!("../projects/workflow/examples/steward.json")).unwrap();
    let run = |r: &Value, args: &[&str], success: bool| {
        schema::validate(&dir.join("cpt.compartment-steward-1.schema.json"), r);
        let mut cmd = Command::new(&bin);
        tree::without_cpt_env(&mut cmd);
        let mut child = cmd
            .current_dir(&t.root)
            .env("HOME", &t.base)
            .env("PATH", t.base.join("bin"))
            .env("CPT_CONFIG_DIR", &t.config)
            .env("CPT_STATE_DIR", &t.state)
            .arg("--steward")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(r.to_string().as_bytes()).unwrap();
        let o = child.wait_with_output().unwrap();
        assert_eq!(o.status.success(), success, "{o:?}");
        if o.stdout.is_empty() {
            assert!(!success);
            return Value::Null;
        }
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        schema::validate(&dir.join("cpt.steward-plan-1.schema.json"), &v);
        assert!(!v.to_string().contains("private-clause"));
        v
    };
    for (text, reason) in [
        ("C社の毎月の請求を停止してください", "review_schedule"),
        ("Cancel monthly billing for C社", "review_schedule"),
        ("C社の毎月の請求", "check_billing_file"),
    ] {
        let mut ambiguous = request.clone();
        ambiguous["what"] = json!(text);
        if reason == "check_billing_file" {
            ambiguous["file"] = json!("contract.txt");
        }
        let result = run(&ambiguous, &[], true);
        assert_eq!(result["actions"].as_array().unwrap().len(), 1);
        assert_eq!(result["actions"][0]["next"], reason);
        assert!(result["actions"][0].get("apply_sha256").is_none());
    }
    let mut fresh = request.clone();
    fresh["clients"][0].as_object_mut().unwrap().remove("compartment");
    let collision = run(&fresh, &[], true);
    assert_eq!(collision["actions"][0]["next"], "confirm_compartment");
    fresh["clients"][0]["boundary"]["owner"] = json!("new-client");
    let create = run(&fresh, &[], true);
    assert_eq!(create["actions"][2]["preview"]["action"], "create");
    assert_eq!(create["actions"][2]["compartment"], "client-new-client");
    assert!(!t.root.join("client-new-client").exists());
    let mut reuse = request.clone();
    reuse["clients"][0]["aliases"] = json!(["Project-Orchid"]);
    reuse["clients"][0]["boundary"]["owner"] = json!("new-client");
    fresh["clients"].as_array_mut().unwrap().push(reuse["clients"][0].clone());
    assert_eq!(run(&fresh, &[], true)["actions"][0]["next"], "review_reuse");
    let mut other = request.clone();
    other["what"] = json!("ABC社との契約");
    assert_eq!(run(&other, &[], true)["stage"], "need_client");
    let mut second = request["clients"][0].clone();
    second["compartment"] = json!("second");
    other = request.clone();
    other["clients"].as_array_mut().unwrap().push(second);
    assert_eq!(run(&other, &[], true)["stage"], "choose_client");
    let preview = run(&request, &[], true);
    assert_eq!(preview["actions"][1]["preview"]["stage"], "input", "{preview}");
    assert_eq!(preview["actions"][2]["preview"]["plan"]["task"]["task"], "solo-office");
    t.write("contract.txt", "private-clause");
    request["file"] = json!("contract.txt");
    let preview = run(&request, &[], true);
    assert_eq!(preview["actions"][1]["preview"]["plan"]["task"]["task"], "contract-review");
    let link = &preview["actions"][3];
    let apply = ["--apply", link["apply_sha256"].as_str().unwrap()];
    assert!(run(&request, &apply, false).is_null());
    let rule =
        format!("owner='person:t'\n[[rule]]\ndecision='agreement'\ncompartment='client-orchid'\nwhat=[{}]\nmode='live'\n", link["preview"]["plan_sha256"]);
    fs::write(t.config.join("autonomy.toml"), rule).unwrap();
    let mut changed = request.clone();
    changed["clients"][0]["reader"] = json!("second");
    run(&changed, &apply, false);
    assert!(!t.root.join(cpt::AGREEMENTS_FILE).exists());
    assert_eq!(run(&request, &apply, true)["result"]["stage"], "linked");
    run(&request, &apply, false);
    assert!(!t.root.join("client-orchid/share/accounting").exists());
    run(&request, &["--tick"], false);
    request.as_object_mut().unwrap().remove("what");
    request.as_object_mut().unwrap().remove("file");
    run(&request, &["--tick"], false);
    request["managed_root"] = json!(t.root);
    let mut missing = request.clone();
    missing["clients"][0]["compartment"] = json!("absent");
    missing["clients"][0].as_object_mut().unwrap().remove("reader");
    assert_eq!(run(&missing, &["--tick"], false)["stage"], "partial");
    assert!(!t.root.join("absent").exists());
    let route = t.root.join(cpt::AGREEMENTS_FILE);
    let saved = fs::read_to_string(&route).unwrap();
    fs::write(&route, saved.replace("backup = false", "backup = true")).unwrap();
    assert_eq!(run(&request, &[], true)["actions"][2]["next"], "review_agreement");
    fs::write(&route, saved).unwrap();
    let partial = run(&request, &["--tick"], false);
    assert_eq!(partial["stage"], "partial");
    assert!(partial["actions"][1]["reason"].is_string());
    let files: Value = serde_json::from_slice(&t.cpt("").args(["ext", "files"]).output().unwrap().stdout).unwrap();
    let kit: Vec<_> = files["items"].as_array().unwrap().iter().filter_map(|i| i["file"].as_str()).filter(|n| n.starts_with("kits/solo-office/")).collect();
    assert!(!kit.is_empty());
    let grants = format!(
        "owner='person:t'\n[[rule]]\ndecision='config'\nfiles={}\nmode='live'\n\
        [[rule]]\ndecision='label'\ncompartment='client-orchid'\nwhat=['widen']\nmode='live'\n\
        [[rule]]\ndecision='define'\ncompartment='client-orchid'\nmode='live'\n",
        json!(kit)
    );
    // First client accepts the shared kit. The second must plan against that new state.
    let grants = format!(
        "{grants}[[rule]]\ndecision='label'\ncompartment='other'\nwhat=['widen']\nmode='live'\n\
      [[rule]]\ndecision='define'\ncompartment='other'\nmode='live'\n"
    );
    fs::write(t.config.join("autonomy.toml"), grants).unwrap();
    t.label("other", "other", "");
    let mut roster = request.clone();
    let mut profile = roster["clients"][0].clone();
    profile["compartment"] = json!("other");
    profile["boundary"]["owner"] = json!("other");
    profile.as_object_mut().unwrap().remove("reader");
    roster["clients"].as_array_mut().unwrap().push(profile);
    for _ in 0..2 {
        let tick = run(&roster, &["--tick"], true);
        assert_eq!(tick["actions"][4]["result"]["compartment"], "other");
        assert_eq!(tick["actions"][4]["result"]["works"][0]["work"], "w1");
        assert_eq!(tick["actions"][2]["next"], "review_handoff");
        assert_eq!(tick["actions"][1]["result"]["works"][0]["work"], "w1", "{tick}");
    }
    request["clients"][0]["until"] = json!("2020-01-01");
    let expired = run(&request, &["--tick"], true);
    assert_eq!(expired["actions"][0]["next"], "review_handover");
    assert_eq!(expired["actions"].as_array().unwrap().len(), 1);
}
