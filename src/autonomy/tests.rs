/// The rules the person wrote (not cpt's built-in ones).
fn written(p: &super::Policy) -> usize {
    p.rules.iter().filter(|e| e.written_in != super::BUILTIN).count()
}
use super::decide::ledger_path;
use super::holds::{dir, write_json};
use super::matching::matches;
use super::zone::{in_window, parse_hours};
use super::*;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

fn write(dir: &Path, name: &str, text: &str) {
    fs::create_dir_all(dir.join(Path::new(name).parent().unwrap())).unwrap();
    fs::write(dir.join(name), text).unwrap();
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("cpt-autonomy-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn only_writing_and_ratifying_the_rules_stays_undelegated() {
    assert_eq!(NEVER, &["policy", "ratify", "admin", "ext"]);
    for d in ["unhold", "secret-set", "filter", "move", "decisions", "console"] {
        assert!(DELEGABLE.contains(&d) && !NEVER.contains(&d), "{d}");
    }
    // Every delegable decision is an action of the Cedar schema, so a pack forbids it.
    let schema = crate::cedar::Kind::Pack.schema_text();
    for d in DELEGABLE {
        assert!(schema.contains(&format!("\"{d}\"")), "{d} is not in the Cedar schema");
    }
    let d = tmp("never");
    for x in NEVER {
        write(&d, POLICY_FILE, &format!("owner = \"P\"\n[[rule]]\ndecision = \"{x}\"\n"));
        assert!(load(&d).unwrap_err().contains("never delegated"), "{x}");
    }
}

#[test]
fn a_rule_about_rules_names_what_it_is_for_and_when_live_its_keys_and_days() {
    let d = tmp("rule-rules");
    let rule = |rest: &str| write(&d, POLICY_FILE, &format!("owner = \"P\"\n[[rule]]\ndecision = \"rule\"\n{rest}"));
    rule("what = [\"frame-add\"]\n");
    assert!(load(&d).is_ok());
    for (bad, why) in [("", "is for what ="), ("what = [\"*\"]\n", "is for what ="), ("what = [\"frame-add\"]\nmode = \"live\"\n", "keys with keys_in")] {
        rule(bad);
        assert!(load(&d).unwrap_err().contains(why), "{bad}");
    }
}

#[test]
fn a_rule_decides_nothing_from_the_moment_its_time_is_over() {
    let (state, d) = (tmp("until-state"), tmp("until"));
    let text = |until: &str| format!("owner = \"P\"\n[[rule]]\ndecision = \"close\"\ncompartment = \"a\"\nmode = \"live\"\n{until}");
    let ask = Ask { decision: "close", compartment: "a", subject: "a", what: "close", actor: Some("program"), ..Default::default() };
    write(&d, POLICY_FILE, &text("until = \"2027-01-16T00:00:00Z\"\n"));
    let p = load(&d).unwrap();
    let end = crate::clock::parse("2027-01-16").unwrap();
    for (now, live) in [(end - 1, true), (end, false), (end + 1, false)] {
        let Considered::Rule(r) = consider(&state, &p, &ask, now).unwrap() else { panic!("{now}") };
        assert_eq!(r.mode == Mode::Live, live, "{now}: {}", r.why);
        assert!(live || r.why.contains("it is over (until 2027-01-16T00:00:00Z)"), "{}", r.why);
    }
    // What it started does not go on either, and a rule without one keeps the id it had.
    write(&d, POLICY_FILE, &text("until = \"2020-01-01\"\n"));
    let p = load(&d).unwrap();
    assert!(goes_on(&state, &p, &ask, &p.rules[0].id).unwrap().unwrap().contains("it is over"));
    let bare: Rule = toml::from_str("decision = \"close\"").unwrap();
    assert!(!serde_json::to_string(&bare).unwrap().contains("until"));
}

#[test]
fn an_operation_newly_delegable_is_taken_only_by_a_rule_that_names_it() {
    let (state, noon, d) = (tmp("optin-state"), 1_765_368_000, tmp("optin"));
    let ask = |decision, what| Ask { decision, compartment: "company-b", subject: "company-b", what, actor: Some("program"), ..Default::default() };
    let took = |p: &Policy, a: &Ask| matches!(consider(&state, p, a, noon).unwrap(), Considered::Rule(_));
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"label\"\n[[rule]]\ndecision = \"restore\"\n[[rule]]\ndecision = \"send\"\n");
    let p = load(&d).unwrap();
    assert!(took(&p, &ask("label", "narrow")) && took(&p, &ask("restore", "restore")) && took(&p, &ask("send", "send")));
    for (decision, what) in OPT_IN {
        assert!(!took(&p, &ask(decision, what)), "a rule written before takes no {decision} {what}");
    }
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"label\"\nwhat = [\"widen\"]\n[[rule]]\ndecision = \"restore\"\nwhat = [\"*\"]\n");
    let p = load(&d).unwrap();
    assert!(took(&p, &ask("label", "widen")) && !took(&p, &ask("label", "narrow")));
    assert!(took(&p, &ask("restore", "restore")) && !took(&p, &ask("restore", "replace")), "a pattern never names an opt-in operation");
    // A Cedar rule takes none of them either.
    write(&d, POLICY_FILE, "owner = \"P\"\n");
    write(&d, CEDAR_FILE, "permit(principal, action in [Cpt::Action::\"label\", Cpt::Action::\"filter\"], resource);\n");
    let p = load(&d).unwrap();
    assert!(took(&p, &ask("label", "narrow")) && !took(&p, &ask("label", "widen")));
    let mut f = ask("filter", "pass");
    f.flags = vec!["pii".into()];
    assert!(!took(&p, &f));
    // A pack forbids one operation, and leaves the rest of the decision delegated.
    write(&d, CEDAR_FILE, "");
    write(&d, "controls/least.toml", "forbid = [\"label:widen\"]\n");
    write(&d, POLICY_FILE, "owner = \"P\"\npacks = [\"least\"]\n[[rule]]\ndecision = \"label\"\nwhat = [\"narrow\", \"widen\"]\n");
    let p = load(&d).unwrap();
    assert!(took(&p, &ask("label", "narrow")) && !took(&p, &ask("label", "widen")));
    // `what` is for the decisions that have operations to name.
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nwhat = [\"x\"]\n");
    assert!(load(&d).unwrap_err().contains("what is for"));
}

/// A rule for the proposals a scout keeps for the operator names them alone, where they come
/// from and who reads them; a compartment of any name is still a dispatch's destination.
#[test]
fn a_rule_for_a_scouts_reserved_proposals_names_only_them_their_source_and_keys() {
    let (state, d) = (tmp("scout-reserved-state"), tmp("scout-reserved"));
    let good = "what = [\"scout:reserved\"]\ncompartment = \"company-b\"\nsource = \"company-b/scout\"\nkeys = [\"checker\"]\n";
    let rule = |x: &str| write(&d, POLICY_FILE, &format!("owner = \"P\"\n[[rule]]\ndecision = \"dispatch\"\n{x}"));
    for (was, is) in [
        ("[\"scout:reserved\"]", "[\"take\", \"scout:reserved\"]"),
        ("compartment = \"company-b\"\n", ""),
        ("source = \"company-b/scout\"\n", ""),
        ("company-b/scout", "company-c/scout"),
        ("keys = [\"checker\"]\n", ""),
    ] {
        rule(&good.replace(was, is));
        assert!(load(&d).unwrap_err().contains("reserved words keep for the operator"), "{is}");
    }
    let took = |p: &Policy, what: &str, source: &str| {
        let a = Ask { decision: "dispatch", compartment: "company-b", source: Some(source), subject: "s", what, ..Default::default() };
        matches!(consider(&state, p, &a, 1_765_368_000).unwrap(), Considered::Rule(_))
    };
    rule(good);
    let p = load(&d).unwrap();
    assert!(took(&p, crate::scout::RESERVED, "company-b/scout") && !took(&p, "take", "company-b/scout"));
    rule("");
    let p = load(&d).unwrap();
    assert!(took(&p, "take", "company-b/scout") && took(&p, "reserved", "company-b/from-me") && !took(&p, crate::scout::RESERVED, "company-b/scout"));
    assert!(!crate::name::ok(crate::scout::RESERVED));
    write(&d, "controls/least.toml", "forbid = [\"dispatch:scout:reserved\"]\n");
    write(&d, POLICY_FILE, &format!("owner = \"P\"\npacks = [\"least\"]\n[[rule]]\ndecision = \"dispatch\"\n{good}"));
    assert!(!took(&load(&d).unwrap(), crate::scout::RESERVED, "company-b/scout"));
}

/// A move rule that lets a program record a person's fact names the fact whole and one compartment.
#[test]
fn a_rule_for_a_persons_fact_names_it_whole_and_one_compartment() {
    let (state, d) = (tmp("fact-rule-state"), tmp("fact-rule"));
    let rule = |rest: &str| write(&d, POLICY_FILE, &format!("owner = \"P\"\n[[rule]]\ndecision = \"move\"\n{rest}"));
    for bad in ["fact:", "fact:*", "fact:fix-issue", "fact:fix-issue/*", "fact:fix-issue/Approved", "fact:a/b/c"] {
        rule(&format!("compartment = \"company-b\"\nwhat = [\"done\", \"{bad}\"]\n"));
        assert!(load(&d).unwrap_err().contains("fact:<process>/<fact>"), "{bad}");
    }
    rule("what = [\"fact:fix-issue/approved\"]\n");
    assert!(load(&d).unwrap_err().contains("names one compartment"));
    let took = |what: &str| {
        let a = Ask { decision: "move", compartment: "company-b", subject: "s", what, ..Default::default() };
        matches!(consider(&state, &load(&d).unwrap(), &a, 1_765_368_000).unwrap(), Considered::Rule(_))
    };
    let good = "compartment = \"company-b\"\nwhat = [\"fact:fix-issue/approved\"]\n";
    rule(good);
    assert!(took("fact:fix-issue/approved") && !took("fact:fix-issue/paid") && !took("done"));
    for older in ["", "what = [\"*\"]\n", "what = [\"f*\"]\n"] {
        rule(older);
        assert!(took("finished") && !took("fact:fix-issue/approved"), "{older}");
    }
    write(&d, CEDAR_FILE, "permit(principal, action == Cpt::Action::\"move\", resource);\n");
    rule("compartment = \"company-c\"\n");
    assert!(took("done") && !took("fact:fix-issue/approved"), "nor a Cedar rule");
    write(&d, "controls/least.toml", "forbid = [\"move:fact:fix-issue/approved\"]\n");
    write(&d, POLICY_FILE, &format!("owner = \"P\"\npacks = [\"least\"]\n[[rule]]\ndecision = \"move\"\n{good}"));
    assert!(!took("fact:fix-issue/approved"), "a pack forbids it by its name");
}

/// `what` and an act rule's `tools` take the one wildcard of permissions
/// (`cpt_core::pattern`). A `*<end>` in `what` named only itself before, so it is refused
/// rather than widened, and so is a `*` that matched by a literal `*`.
#[test]
fn a_rules_patterns_are_the_one_wildcard_and_one_that_changed_is_refused() {
    let (state, noon, d) = (tmp("pattern-state"), 1_765_368_000, tmp("pattern"));
    for (rule, why) in [
        ("decision = \"move\"\nwhat = [\"*-done\"]\n", "what has \"*-done\""),
        ("decision = \"move\"\nwhat = [\"**\"]\n", "what has \"**\""),
        ("decision = \"unhold\"\nwhat = [\"matter:a*/1\"]\n", "what has \"matter:a*/1\""),
        ("decision = \"move\"\nwhat = [\"\"]\n", "what has \"\""),
        ("decision = \"act\"\ntools = [\"*merge*\"]\n", "tools has \"*merge*\""),
    ] {
        write(&d, POLICY_FILE, &format!("owner = \"P\"\n[[rule]]\n{rule}"));
        let e = load(&d).unwrap_err();
        assert!(e.contains(why) && e.contains("write the"), "{rule}: {e}");
    }
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"unhold\"\nwhat = [\"matter:company-b/*\"]\n[[rule]]\ndecision = \"act\"\ntools = [\"create_*\", \"*_comment\"]\n");
    let p = load(&d).unwrap();
    let took = |a: &Ask| matches!(consider(&state, &p, a, noon).unwrap(), Considered::Rule(_));
    let unhold = |what| Ask { decision: "unhold", compartment: "company-b", subject: "company-b", what, actor: Some("program"), ..Default::default() };
    assert!(took(&unhold("matter:company-b/1")) && !took(&unhold("matter:company-c/1")));
    let act = |tool| Ask {
        decision: "act",
        compartment: "company-b",
        subject: "company-b",
        what: "act",
        tool: Some(tool),
        actor: Some("program"),
        ..Default::default()
    };
    assert!(took(&act("create_issue")) && took(&act("pr_comment")) && !took(&act("merge")) && !took(&act("Create_issue")));
}

#[test]
fn a_filter_rule_names_the_kinds_and_never_a_secret() {
    let (state, noon, d) = (tmp("filter-state"), 1_765_368_000, tmp("filter"));
    for (rule, why) in [
        ("", "names the kinds"),
        ("what = [\"pii\", \"secret\"]\n", "never let through"),
        ("what = [\"company-secret\"]\n", "never let through"),
        ("what = [\"flag:secret\"]\n", "never let through"),
        ("what = [\"Bad Kind\"]\n", "no kind"),
        ("what = [\"flag:*\"]\n", "no kind"),
        ("what = [\"?\"]\n", "no kind"),
    ] {
        write(&d, POLICY_FILE, &format!("owner = \"P\"\n[[rule]]\ndecision = \"filter\"\n{rule}"));
        assert!(load(&d).unwrap_err().contains(why), "{rule}");
    }
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"filter\"\nwhat = [\"pii\", \"card\", \"flag:injection\"]\n");
    let p = load(&d).unwrap();
    let ask = |flags: &[&str]| Ask {
        decision: "filter",
        compartment: "company-b",
        subject: "company-b:x",
        what: "pass",
        to_name: flags.iter().map(|x| x.to_string()).collect(),
        actor: Some("program"),
        ..Default::default()
    };
    let took = |a: &Ask| matches!(consider(&state, &p, a, noon).unwrap(), Considered::Rule(_));
    assert!(took(&ask(&["card"])) && took(&ask(&["card", "pii"])));
    assert!(!took(&ask(&["card", "injection"])) && !took(&ask(&["flag:card"])), "every kind found must be named, as it was found");
    assert!(took(&ask(&["card", "flag:injection"])));
    assert!(!took(&ask(&[])), "nothing found: nothing to let through");
}

#[test]
fn an_unhold_rule_never_frees_itself_another_unhold_rule_or_every_hold() {
    let (state, noon, d) = (tmp("unhold-state"), 1_765_368_000, tmp("unhold"));
    write(
        &d,
        POLICY_FILE,
        "owner = \"P\"\n[[rule]]\ndecision = \"unhold\"\n[[rule]]\ndecision = \"unhold\"\ncompartment = \"company-b\"\n[[rule]]\ndecision = \"new\"\n",
    );
    let p = load(&d).unwrap();
    let ids: Vec<String> = p.rules.iter().map(|e| e.id.clone()).collect();
    let ask = |scope: &'static str| Ask {
        decision: "unhold",
        compartment: scope_compartment(scope),
        subject: scope,
        what: scope,
        actor: Some("program"),
        ..Default::default()
    };
    let person = |scope: String| {
        let s: &'static str = Box::leak(scope.into_boxed_str());
        matches!(consider(&state, &p, &ask(s), noon).unwrap(), Considered::Person(_))
    };
    assert!(!person("compartment:company-b".into()) && !person(format!("rule:{}", ids[2])), "another rule's hold, a compartment's");
    for scope in [format!("rule:{}", ids[0]), format!("rule:{}", ids[1]), "decision:unhold".into(), "all".into()] {
        assert!(person(scope.clone()), "{scope}");
    }
    // The hold being lifted does not hold its own lifting; another hold over it does.
    let root = tmp("unhold-root");
    hold(&root, &state, "compartment:company-b", "x", "person:t").unwrap();
    assert!(!person("compartment:company-b".into()));
    assert!(person("recipe:company-b/digest".into()), "its compartment is held");
    assert_eq!(scope_compartment("matter:company-b/m1"), "company-b");
    assert_eq!(scope_compartment("ext:mail/company-b/x"), "company-b");
    assert_eq!(scope_compartment("decision:new"), "*");
}

#[test]
fn hours_wrap_and_check() {
    assert!(in_window("09:00-18:00", 9 * 60));
    assert!(!in_window("09:00-18:00", 18 * 60));
    assert!(in_window("22:00-06:00", 23 * 60));
    assert!(in_window("22:00-06:00", 60));
    assert!(!in_window("22:00-06:00", 12 * 60));
    assert!(parse_hours("9-18").is_err());
    assert_eq!(parse_tz("+09:00").unwrap().offset_at(0), 540 * 60);
    assert_eq!(parse_tz("-05:30").unwrap().offset_at(0), -330 * 60);
    assert!(parse_tz("09:00").is_err());
    // A name: its offset at each moment, summer time followed.
    assert_eq!(parse_tz("Asia/Tokyo").unwrap().offset_at(1_796_000_000), 9 * 3600);
    let ny = parse_tz("America/New_York").unwrap();
    assert_eq!(ny.offset_at(1_767_225_600), -5 * 3600, "2026-01-01: standard time");
    assert_eq!(ny.offset_at(1_782_864_000), -4 * 3600, "2026-07-01: summer time");
    for bad in ["++1:30", "+01:+30", "+-1:30", "-01:-30", "+-9223372036854775808:00", "Mars/Base", "", "Asia/Tokyo\"x", "../../etc/passwd"] {
        assert!(parse_tz(bad).is_err(), "{bad}");
    }
}

#[test]
fn recording_a_knowledge_use_passes_by_cpts_built_in_rule_until_the_person_says_otherwise() {
    let (state, noon) = (tmp("builtin-state"), 1_765_368_000);
    let ask = |what| Ask { decision: "knowledge", compartment: "company-b", subject: "company-b:w1:0", what, actor: Some("program"), ..Default::default() };
    // No policy: recording a use passes, live, by cpt's rule; adopting a recipe does not.
    let d = tmp("builtin-none");
    let p = load(&d).unwrap();
    assert!(matches!(consider(&state, &p, &ask("used"), noon).unwrap(), Considered::Rule(Ready { mode: Mode::Live, .. })));
    assert!(matches!(consider(&state, &p, &ask("adopt"), noon).unwrap(), Considered::Person(_)));
    assert_eq!(decided_by("default-knowledge-used", Some("P")), "policy:default-knowledge-used (cpt (built-in))");
    assert_eq!(decided_by("r-1", Some("P")), "policy:r-1 (owner P)");
    // A rule of the person's for knowledge replaces it, even one in the shadow.
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"knowledge\"\n");
    let p = load(&d).unwrap();
    assert!(p.rules.iter().all(|e| e.written_in != BUILTIN));
    assert!(matches!(consider(&state, &p, &ask("used"), noon).unwrap(), Considered::Rule(Ready { mode: Mode::Shadow, .. })));
    // One for another compartment too: the person's rules govern knowledge from then on.
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"knowledge\"\ncompartment = \"company-a\"\nmode = \"live\"\n");
    let p = load(&d).unwrap();
    assert!(matches!(consider(&state, &p, &ask("used"), noon).unwrap(), Considered::Person(_)));
    // A pack that forbids delegating knowledge stops it, and says so.
    write(&d, POLICY_FILE, "owner = \"P\"\npacks = [\"strict\"]\n");
    write(&d, "controls/strict.toml", "title = \"t\"\nforbid = [\"knowledge\"]\n");
    let p = load(&d).unwrap();
    assert!(p.rules.is_empty() && p.dropped.iter().any(|x| x["id"] == "default-knowledge-used"), "{:?}", p.dropped);
    assert!(matches!(consider(&state, &p, &ask("used"), noon).unwrap(), Considered::Person(_)));
}

#[test]
fn no_file_delegates_nothing_and_rules_need_an_owner() {
    let d = tmp("owner");
    assert_eq!(written(&load(&d).unwrap()), 0);
    assert_eq!(load(&d).unwrap().rules.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["default-knowledge-used"], "only cpt's built-in rule");
    write(&d, POLICY_FILE, "[[rule]]\ndecision = \"accept\"\n");
    assert!(load(&d).unwrap_err().contains("owner"));
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"policy\"\n");
    assert!(load(&d).unwrap_err().contains("never delegated"));
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"release\"\n");
    assert!(load(&d).unwrap_err().contains("keys"), "a release nobody reads is no release");
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"prune\"\n");
    assert!(load(&d).unwrap_err().contains("keep_days"));
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nkeys = [\"x\"]\n");
    assert!(load(&d).unwrap_err().contains("keys is for"));
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"share\"\n[[rule]]\ndecision = \"accept\"\n");
    let p = load(&d).unwrap();
    assert_eq!(written(&p), 2);
    assert_eq!(p.rules[0].rule.mode, Mode::Shadow, "a new rule starts in the shadow");
}

#[test]
fn packs_only_tighten() {
    let d = tmp("packs");
    write(
        &d,
        "controls/strict.toml",
        "title = \"t\"\nforbid = [\"dispatch\"]\nsample_min = 0.2\ndaily_max = 5\nhours = \"09:00-17:00\"\nshadow_agreed_min = 3\n[breaker]\nfailures = 2\n",
    );
    write(
        &d,
        POLICY_FILE,
        "owner = \"P\"\npacks = [\"strict\"]\n[breaker]\nfailures = 5\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\nsample = 0.05\ndaily = 50\n[[rule]]\ndecision = \"dispatch\"\n",
    );
    let p = load(&d).unwrap();
    assert_eq!(written(&p), 1);
    let r = &p.rules[0];
    assert_eq!(r.rule.sample, 0.2);
    assert_eq!(r.rule.daily, Some(5));
    assert_eq!(r.windows, vec!["09:00-17:00".to_string()]);
    assert_eq!(r.shadow_agreed_min, Some(3));
    assert_eq!(p.breaker.failures(), 2);
    assert!(p.dropped[0]["why"].as_str().unwrap().contains("forbids"));
    write(&d, "controls/strict.toml", "live = false\n");
    assert!(load(&d).unwrap().rules[0].shadowed_by.is_some());
}

#[test]
fn a_rule_made_compartment_carries_an_until_within_until_max() {
    let d = tmp("until-max");
    write(&d, "controls/ends.toml", "until_max_days = 90\ngrace_max_days = 7\n");
    write(&d, POLICY_FILE, "owner = \"P\"\npacks = [\"ends\"]\n[[rule]]\ndecision = \"new\"\nuntil_max_days = 180\n");
    let p = load(&d).unwrap();
    let new = &p.rules.iter().find(|e| e.rule.decision == "new").unwrap().rule;
    assert_eq!(new.until_max_days, Some(90), "the pack tightens the rule");
    assert_eq!(new.grace_max_days, Some(7), "and adds its own limit");
    let ask = |until: Option<u32>, grace: Option<u32>| Ask { decision: "new", compartment: "c", until_days: until, grace_days: grace, ..Default::default() };
    assert!(matches(new, &ask(Some(30), None)));
    assert!(matches(new, &ask(Some(90), Some(7))));
    assert!(!matches(new, &ask(None, None)), "a compartment that never ends is the person's to make");
    assert!(!matches(new, &ask(Some(91), None)));
    assert!(!matches(new, &ask(Some(30), Some(8))));
    // The limits are for new only.
    write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"close\"\nuntil_max_days = 3\n");
    assert!(load(&d).unwrap_err().contains("until_max_days is for new"));
}

#[test]
fn packs_count_keys_and_rules_check_the_facts() {
    let d = tmp("keys");
    write(&d, "controls/k.toml", "keys_min = { share = 2 }\nkeep_days_min = 400\n");
    write(
        &d,
        POLICY_FILE,
        "owner = \"P\"\npacks = [\"k\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\"]\n[[rule]]\ndecision = \"prune\"\nkeep_days = 30\n[[rule]]\ndecision = \"close\"\n",
    );
    let p = load(&d).unwrap();
    assert!(p.dropped[0]["why"].as_str().unwrap().contains("2 key"));
    let prune = p.rules.iter().find(|e| e.rule.decision == "prune").unwrap();
    assert_eq!(prune.rule.keep_days, Some(400));
    let young = Ask { decision: "prune", compartment: "*", age_days: Some(100), ..Default::default() };
    assert!(!matches(&prune.rule, &young));
    let close = &p.rules.iter().find(|e| e.rule.decision == "close").unwrap().rule;
    assert!(matches(close, &Ask { decision: "close", compartment: "c", ..Default::default() }));
    assert!(!matches(close, &Ask { decision: "close", compartment: "c", delete_data: true, ..Default::default() }));
    assert_eq!(word_of("**OK.** fine"), "ok");
}

#[test]
fn a_cedar_pack_forbids_or_keeps_in_the_shadow() {
    let d = tmp("cedar");
    let (cfg, state) = (d.join("cfg"), d.join("state"));
    write(
        &cfg,
        "controls/g.cedar",
        "@id(\"b-only-by-day\") @then(\"shadow\")\nforbid (principal, action, resource == Cpt::Compartment::\"company-b\") when { context.minute < 540 };\n\
         @id(\"no-concerns\")\nforbid (principal, action == Cpt::Action::\"accept\", resource) when { context has advice && context.advice != \"ok\" };\n",
    );
    write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"g\"]\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\nadvice = \"any\"\n");
    let p = load(&cfg).unwrap();
    assert_eq!(p.cedar_policies["g"], vec!["b-only-by-day", "no-concerns"]);
    let noon = 1_765_022_400; // 12:00 UTC
    assert!(matches!(consider(&state, &p, &ask("company-b:w1"), noon).unwrap(), Considered::Rule(Ready { mode: Mode::Live, .. })));
    let early = noon - 6 * 3600;
    let r = consider(&state, &p, &ask("company-b:w1"), early).unwrap();
    assert!(matches!(&r, Considered::Rule(Ready { mode: Mode::Shadow, why, .. }) if why.contains("b-only-by-day")), "{r:?}");
    let mut c = ask("company-b:w2");
    c.advice = Some("concerns");
    let r = consider(&state, &p, &c, noon).unwrap();
    assert!(matches!(&r, Considered::Person(why) if why.contains("no-concerns")), "{r:?}");
    write(&cfg, "controls/g.cedar", "permit (principal, action, resource);\n");
    assert!(load(&cfg).unwrap_err().contains("only forbid"));
}

#[test]
fn rules_written_in_cedar_decide_like_toml_ones() {
    let d = tmp("cedar-rules");
    let (cfg, state) = (d.join("cfg"), d.join("state"));
    write(&cfg, POLICY_FILE, "owner = \"P\"\n");
    write(
        &cfg,
        CEDAR_FILE,
        r#"@id("b-accept") @mode("live") @sample("0.1")
           permit (principal, action == Cpt::Action::"accept", resource == Cpt::Compartment::"company-b")
           when { context has advice && context.advice == "ok" && context.minute >= 540 };
           @id("share-to-c") @mode("live") @keys("checker,second")
           permit (principal, action == Cpt::Action::"share", resource) when { context has to && context.to == "company-c" };
           @id("no-friday") forbid (principal, action, resource) when { context.weekday == 5 };"#,
    );
    let p = load(&cfg).unwrap();
    assert_eq!(written(&p), 2);
    assert!(p.rules[0].written_in.contains("b-accept"));
    assert_eq!(p.cedar_policies[CEDAR_FILE], vec!["no-friday"]);
    let sat_noon = 1_765_022_400; // Saturday 2025-12-06 12:00 UTC
    let r = consider(&state, &p, &ask("company-b:w1"), sat_noon).unwrap();
    assert!(matches!(&r, Considered::Rule(Ready { mode: Mode::Live, .. })), "{r:?}");
    assert!(matches!(consider(&state, &p, &ask("company-b:w1"), sat_noon - 4 * 3600).unwrap(), Considered::Person(_)), "before 09:00");
    let fri = consider(&state, &p, &ask("company-b:w1"), sat_noon - 86_400).unwrap();
    assert!(matches!(&fri, Considered::Person(why) if why.contains("no-friday")), "{fri:?}");
    let share = |to| Ask { decision: "share", compartment: "company-b", subject: "s", what: "share", to: Some(to), ..Default::default() };
    let r = consider(&state, &p, &share("company-c"), sat_noon).unwrap();
    assert!(matches!(&r, Considered::Rule(Ready { keys, .. }) if keys.len() == 2), "{r:?}");
    assert!(matches!(consider(&state, &p, &share("company-a"), sat_noon).unwrap(), Considered::Person(_)));
    // Typos and missing keys are errors, not silent misses.
    write(&cfg, CEDAR_FILE, "@modee(\"live\") permit (principal, action == Cpt::Action::\"new\", resource);");
    assert!(load(&cfg).unwrap_err().contains("no annotation @modee"));
    write(&cfg, CEDAR_FILE, "permit (principal, action == Cpt::Action::\"release\", resource);");
    assert!(load(&cfg).unwrap_err().contains("@keys"));
}

#[test]
fn every_toml_rule_reads_as_valid_cedar() {
    let d = tmp("as-cedar");
    write(
        &d,
        POLICY_FILE,
        "owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nrecipe = \"r\"\nhours = \"22:00-06:00\"\ndaily = 3\n\
         [[rule]]\ndecision = \"share\"\nto = [\"company-c\"]\nkeys = [\"k\"]\n[[rule]]\ndecision = \"release\"\nfrom = [\"company-a\"]\nkeys = [\"k\"]\n\
         [[rule]]\ndecision = \"prune\"\nkeep_days = 30\n[[rule]]\ndecision = \"close\"\ncompartment = \"company-x\"\n[[rule]]\ndecision = \"tools\"\ntools = [\"ffmpeg\"]\n\
         [[rule]]\ndecision = \"record\"\ncompartment = \"company-b\"\nsource = \"company-b/cal\"\ndaily = 1\n\
         [[rule]]\ndecision = \"act\"\n[[rule]]\ndecision = \"act\"\nspend = { currency = \"JPY\", each = 1, month = 2, payees = [\"a:\\\"1\"] }\n",
    );
    let p = load(&d).unwrap();
    for e in &p.rules {
        let text = as_cedar(e);
        crate::cedar::Bound::new(&text, &e.id).unwrap_or_else(|err| panic!("{text}\n{err}"));
    }
}

const RECORD: &str = "owner = \"P\"\n[[rule]]\ndecision = \"record\"\ncompartment = \"company-b\"\nsource = \"company-b/cal\"\ndaily = 1\nlead_minutes = 5\n";

#[test]
fn a_record_rule_names_one_compartment_its_calendar_a_daily_cap_and_bounded_windows() {
    let d = tmp("record-load");
    write(&d, POLICY_FILE, RECORD);
    let p = load(&d).unwrap();
    assert_eq!((written(&p), p.rules[0].rule.mode), (1, Mode::Shadow), "a new record rule starts in the shadow");
    assert_eq!(p.rules[0].rule.record_window(), (300, 300, 0));
    for (bad, why) in [
        (RECORD.replace("compartment = \"company-b\"", "compartment = \"*\""), "one compartment"),
        (RECORD.replace("source = \"company-b/cal\"\n", ""), "calendar"),
        (RECORD.replace("company-b/cal", "company-c/cal"), "calendar"),
        (RECORD.replace("daily = 1\n", ""), "daily"),
        (RECORD.replace("daily = 1", "daily = 21"), "daily"),
        (RECORD.replace("lead_minutes = 5", "lead_minutes = 11"), "lead_minutes is at most 10"),
        (format!("{RECORD}grace_minutes = 16\n"), "grace_minutes is at most 15"),
        (format!("{RECORD}overrun_minutes = 31\n"), "overrun_minutes is at most 30"),
        (RECORD.replace("lead_minutes", "lead_minute"), "unknown field"),
        ("owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nlead_minutes = 5\n".to_owned(), "lead_minutes is for record"),
        ("owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nrule_accepted = true\n".to_owned(), "rule_accepted is for record"),
    ] {
        write(&d, POLICY_FILE, &bad);
        let e = load(&d).unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
    }
    // A Cedar rule may not take it (cpt checks the window and the cap); a Cedar forbid may.
    write(&d, POLICY_FILE, "owner = \"P\"\n");
    write(&d, CEDAR_FILE, "permit (principal, action == Cpt::Action::\"record\", resource);");
    assert!(load(&d).unwrap_err().contains("record rule is written in"));
    write(&d, CEDAR_FILE, "forbid (principal, action == Cpt::Action::\"record\", resource == Cpt::Compartment::\"company-b\");");
    assert!(load(&d).is_ok());
}

#[test]
fn a_record_rule_starts_a_scheduled_event_only_in_its_window_and_daily_cap() {
    let d = tmp("record-window");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, POLICY_FILE, &format!("{RECORD}mode = \"live\"\n"));
    let p = load(&cfg).unwrap();
    let start = 1_765_000_000;
    let rec = |subject: &'static str, compartment: &'static str, scheduled: Option<(i64, i64)>| Ask {
        decision: "record",
        compartment,
        source: Some(if compartment == "company-b" { "company-b/cal" } else { "company-c/cal" }),
        subject,
        what: "record",
        scheduled,
        ..Default::default()
    };
    let m = rec("company-b:event:m1@1", "company-b", Some((start, start + 3600)));
    let person = |now| matches!(consider(&state, &p, &m, now).unwrap(), Considered::Person(_));
    assert!(person(start - 301), "before the lead");
    assert!(!person(start - 299) && !person(start + 299));
    assert!(person(start + 301), "past the grace");
    assert!(matches!(consider(&state, &p, &rec("company-b:event:x@1", "company-b", None), start).unwrap(), Considered::Person(_)), "not scheduled");
    assert!(
        matches!(consider(&state, &p, &rec("company-c:event:m1@1", "company-c", Some((start, start + 3600))), start).unwrap(), Considered::Person(_)),
        "another compartment"
    );
    let over = consider(&state, &p, &rec("company-b:event:m2@1", "company-b", Some((start - 120, start - 60))), start).unwrap();
    assert!(matches!(&over, Considered::Person(why) if why.contains("over")), "{over:?}");
    assert!(matches!(decide(&root, &state, &p, &m, start).unwrap(), Outcome::Live { .. }));
    let second = decide(&root, &state, &p, &rec("company-b:event:m3@1", "company-b", Some((start, start + 600))), start).unwrap();
    assert!(matches!(&second, Outcome::Person { why } if why.contains("daily")), "{second:?}");
    // What it started goes on while the rule is live and nothing holds it.
    assert_eq!(live_on(&state, "record", "company-b:event:m1@1").unwrap().unwrap().rule, p.rules[0].id);
    assert_eq!(goes_on(&state, &p, &m, &p.rules[0].id).unwrap(), None);
    hold(&root, &state, "decision:record", "not today", "person").unwrap();
    assert!(goes_on(&state, &p, &m, &p.rules[0].id).unwrap().unwrap().contains("held"));
    // Failures in a row hold the rule.
    unhold(&root, &state, "decision:record", "person").unwrap();
    assert_eq!(rule_outcome(&root, &state, &p, &p.rules[0].id, false).unwrap(), None);
    assert_eq!(rule_outcome(&root, &state, &p, &p.rules[0].id, false).unwrap(), None);
    let scope = rule_outcome(&root, &state, &p, &p.rules[0].id, false).unwrap().unwrap();
    assert_eq!(scope, format!("rule:{}", p.rules[0].id));
}

#[test]
fn an_adhoc_record_rule_starts_only_adhoc_recordings_no_longer_than_it_says() {
    let d = tmp("record-adhoc");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    let adhoc = "owner = \"P\"\n[[rule]]\ndecision = \"record\"\ncompartment = \"company-b\"\nadhoc_minutes = 60\ndaily = 1\nmode = \"live\"\n";
    write(&cfg, POLICY_FILE, adhoc);
    let p = load(&cfg).unwrap();
    let now = 1_765_000_000;
    let ask = |subject: &'static str, minutes: Option<u32>, scheduled: Option<(i64, i64)>| Ask {
        decision: "record",
        compartment: "company-b",
        source: scheduled.map(|_| "company-b/cal"),
        subject,
        what: "record",
        scheduled,
        adhoc_minutes: minutes,
        ..Default::default()
    };
    let person = |a: &Ask| matches!(consider(&state, &p, a, now).unwrap(), Considered::Person(_));
    assert!(!person(&ask("company-b:capture:a@adhoc", Some(60), None)));
    assert!(person(&ask("company-b:capture:a@adhoc", Some(61), None)), "longer than the rule says");
    assert!(person(&ask("company-b:event:m1@1", None, Some((now, now + 600)))), "an ad hoc rule starts nothing the calendar scheduled");
    assert!(matches!(decide(&root, &state, &p, &ask("company-b:capture:a@adhoc", Some(30), None), now).unwrap(), Outcome::Live { .. }));
    let second = decide(&root, &state, &p, &ask("company-b:capture:b@adhoc", Some(30), None), now).unwrap();
    assert!(matches!(&second, Outcome::Person { why } if why.contains("daily")), "{second:?}");
    // A calendar rule starts no ad hoc recording.
    write(&cfg, POLICY_FILE, &format!("{RECORD}mode = \"live\"\n"));
    let p = load(&cfg).unwrap();
    assert!(matches!(consider(&state, &p, &ask("company-b:capture:c@adhoc", Some(5), None), now).unwrap(), Considered::Person(_)));
    // What an ad hoc rule may not say.
    for bad in ["source = \"company-b/cal\"\n", "lead_minutes = 2\n", "rule_accepted = true\n", "adhoc_minutes = 721\n"] {
        write(
            &cfg,
            POLICY_FILE,
            &adhoc
                .replace("adhoc_minutes = 60\n", &format!("adhoc_minutes = 60\n{bad}"))
                .replace("adhoc_minutes = 60\nadhoc_minutes = 721", "adhoc_minutes = 721"),
        );
        assert!(load(&cfg).is_err(), "{bad}");
    }
    write(&cfg, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"capture\"\nadhoc_minutes = 5\n");
    assert!(load(&cfg).unwrap_err().contains("adhoc_minutes is for record"));
}

#[test]
fn a_second_start_of_one_event_takes_the_decision_that_stands() {
    let d = tmp("record-once");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, POLICY_FILE, &format!("{RECORD}mode = \"live\"\n"));
    let p = load(&cfg).unwrap();
    let start = 1_765_000_000;
    let m = Ask {
        decision: "record",
        compartment: "company-b",
        source: Some("company-b/cal"),
        subject: "company-b:event:m1@1",
        what: "record",
        scheduled: Some((start, start + 3600)),
        ..Default::default()
    };
    // Two processes considered it before either recorded: both record, one decision stands.
    let Considered::Rule(r) = consider(&state, &p, &m, start).unwrap() else { panic!("a rule decides it") };
    assert!(matches!(record(&root, &state, &p, &m, &r, start).unwrap(), Outcome::Live { .. }));
    assert!(matches!(record(&root, &state, &p, &m, &r, start + 1).unwrap(), Outcome::Live { .. }));
    assert_eq!(ledger(&state).unwrap().iter().filter(|d| d.decision == "record").count(), 1);
}

#[test]
fn a_second_start_of_one_event_at_once_is_not_a_fresh_start() {
    let d = tmp("record-again");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, POLICY_FILE, &format!("{RECORD}mode = \"live\"\n"));
    let p = load(&cfg).unwrap();
    let start = 1_765_000_000;
    let m = Ask {
        decision: "record",
        compartment: "company-b",
        source: Some("company-b/cal"),
        subject: "company-b:event:m1@1",
        what: "record",
        scheduled: Some((start, start + 3600)),
        ..Default::default()
    };
    let Considered::Rule(r) = consider(&state, &p, &m, start).unwrap() else { panic!("a rule decides it") };
    // The first decides (a fresh start); the second, at once, takes that decision.
    assert!(matches!(record(&root, &state, &p, &m, &r, start).unwrap(), Outcome::Live { again: false, .. }));
    assert!(matches!(record(&root, &state, &p, &m, &r, start).unwrap(), Outcome::Live { again: true, .. }));
    let decided = crate::audit::read(&root, None, None).unwrap().iter().filter(|l| l["event"] == "decided").count();
    assert_eq!(decided, 1);
}

#[test]
fn a_capture_started_yesterday_goes_on_counted_against_all_of_todays_starts() {
    let d = tmp("record-midnight");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(
        &cfg,
        "controls/one-a-day.cedar",
        "@id(\"one-a-day\")\nforbid (principal, action == Cpt::Action::\"record\", resource) when { context.decided_today >= 1 };\n",
    );
    write(&cfg, POLICY_FILE, &format!("packs = [\"one-a-day\"]\n{}mode = \"live\"\n", RECORD.replace("daily = 1", "daily = 5")));
    let p = load(&cfg).unwrap();
    let rule = p.rules[0].id.clone();
    let local = p.local(crate::clock::now_unix());
    let started = |n: u64, day: String, subject: &str| Decided {
        before_mode_change: false,
        n,
        at: String::new(),
        day,
        rule: rule.clone(),
        decision: "record".into(),
        compartment: "company-b".into(),
        subject: subject.into(),
        what: "record".into(),
        spend: None,
        mode: Mode::Live,
        sampled: false,
        agreed: None,
        checked_by: None,
        note: None,
        chose: None,
    };
    // Last night's event runs past midnight; this morning's started today.
    write_json(
        &ledger_path(&state),
        &vec![started(1, crate::clock::date(local - 86_400), "company-b:event:night@1"), started(2, crate::clock::date(local), "company-b:event:morning@2")],
    )
    .unwrap();
    let ask = |subject| Ask {
        decision: "record",
        compartment: "company-b",
        source: Some("company-b/cal"),
        subject,
        what: "record",
        scheduled: Some((0, 1)),
        actor: Some("program"),
        ..Default::default()
    };
    // This morning's: decided as the first today, it goes on.
    assert_eq!(goes_on(&state, &p, &ask("company-b:event:morning@2"), &rule).unwrap(), None);
    // Last night's: today already has one start, so the forbid stops it.
    let why = goes_on(&state, &p, &ask("company-b:event:night@1"), &rule).unwrap().expect("the forbid counts this morning's");
    assert!(why.contains("one-a-day"), "{why}");
}

#[test]
fn a_cedar_forbid_added_after_the_start_stops_what_the_rule_started() {
    let d = tmp("record-forbid");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, POLICY_FILE, &format!("{RECORD}mode = \"live\"\n"));
    let p = load(&cfg).unwrap();
    let start = 1_765_000_000;
    let m = Ask {
        decision: "record",
        compartment: "company-b",
        source: Some("company-b/cal"),
        subject: "company-b:event:m1@1",
        what: "record",
        scheduled: Some((start, start + 3600)),
        actor: Some("program"),
        ..Default::default()
    };
    assert!(matches!(decide(&root, &state, &p, &m, start).unwrap(), Outcome::Live { .. }));
    assert_eq!(goes_on(&state, &p, &m, &p.rules[0].id).unwrap(), None);
    write(
        &cfg,
        "controls/no-rec.cedar",
        "@id(\"no-recording-b\")\nforbid (principal, action == Cpt::Action::\"record\", resource == Cpt::Compartment::\"company-b\");\n",
    );
    write(&cfg, POLICY_FILE, &format!("packs = [\"no-rec\"]\n{RECORD}mode = \"live\"\n"));
    let p = load(&cfg).unwrap();
    let why = goes_on(&state, &p, &m, &p.rules[0].id).unwrap().expect("the forbid stops it");
    assert!(why.contains("no-recording-b"), "{why}");
}

fn ask<'a>(subject: &'a str) -> Ask<'a> {
    Ask { decision: "accept", compartment: "company-b", recipe: Some("r"), source: None, subject, what: "accept", advice: Some("ok"), ..Default::default() }
}

#[test]
fn decide_respects_holds_caps_shadow_and_concerns() {
    let d = tmp("decide");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(
        &cfg,
        POLICY_FILE,
        "owner = \"P\"\n[[rule]]\ndecision = \"accept\"\ncompartment = \"company-b\"\nmode = \"live\"\ndaily = 2\nhours = \"00:00-24:00\"\n",
    );
    let p = load(&cfg).unwrap();
    let now = 1_765_000_000;
    assert!(matches!(decide(&root, &state, &p, &ask("company-b:w1"), now).unwrap(), Outcome::Live { .. }));
    let mut concerned = ask("company-b:w2");
    concerned.advice = Some("concerns");
    assert!(matches!(decide(&root, &state, &p, &concerned, now).unwrap(), Outcome::Person { .. }), "concerns are not accepted by default");
    assert!(matches!(decide(&root, &state, &p, &ask("company-b:w3"), now).unwrap(), Outcome::Live { .. }));
    let capped = decide(&root, &state, &p, &ask("company-b:w4"), now).unwrap();
    assert!(matches!(&capped, Outcome::Person { why } if why.contains("daily")), "{capped:?}");
    hold(&root, &state, "compartment:company-b", "looking into it", "test").unwrap();
    let o = decide(&root, &state, &p, &ask("company-b:w5"), now + 86_400).unwrap();
    assert!(matches!(&o, Outcome::Person { why } if why.contains("held")), "{o:?}");
    assert!(unhold(&root, &state, "compartment:company-b", "test").unwrap());
    assert!(matches!(decide(&root, &state, &p, &ask("company-b:w5"), now + 86_400).unwrap(), Outcome::Live { .. }));
    assert!(check_scope("compartment:Nope/x").is_err());
    // An extension's scope: its name, a compartment, and what of it.
    assert!(check_scope("ext:desk/company-b").is_ok() && check_scope("ext:desk/company-b/t1").is_ok());
    for bad in ["ext:desk", "ext:Desk/company-b", "ext:desk/Nope", "ext:desk/company-b/", "ext:desk/company-b/a/b"] {
        assert!(check_scope(bad).is_err(), "{bad}");
    }
}

fn share_ask<'a>() -> Ask<'a> {
    Ask { decision: "share", compartment: "company-b", subject: "company-b:w1", what: "share", ..Default::default() }
}

#[test]
fn a_short_cedar_rule_reserves_its_place_only_when_it_matches() {
    let d = tmp("short_cedar");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"k\"]\n");
    write(&cfg, "controls/k.toml", "keys_min = { share = 2 }");
    write(
        &cfg,
        CEDAR_FILE,
        r#"@id("first") @keys("a")
        permit (principal, action == Cpt::Action::"share", resource == Cpt::Compartment::"company-b");
        @id("second") @mode("live") @keys("a,b")
        permit (principal, action == Cpt::Action::"share", resource);"#,
    );
    let p = load(&cfg).unwrap();
    let mut a = share_ask();
    let now = 1_765_000_000;
    assert!(matches!(decide(&root, &state, &p, &a, now).unwrap(), Outcome::Person { .. }));
    a.compartment = "company-c";
    assert!(matches!(decide(&root, &state, &p, &a, now).unwrap(), Outcome::Live { .. }));
}

#[test]
fn tightening_two_packs_cannot_promote_the_third_rule() {
    let d = tmp("three_rules");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(
        &cfg,
        POLICY_FILE,
        r#"
owner = "P"
packs = ["base", "k"]
[[rule]]
decision = "share"
keys = ["a"]
mode = "live"
[[rule]]
decision = "share"
keys = ["a","b"]
mode = "shadow"
[[rule]]
decision = "share"
keys = ["a","b","c"]
mode = "live"
"#,
    );
    write(&cfg, "controls/base.toml", "keys_min = { share = 2 }");
    for n in [2, 3] {
        write(&cfg, "controls/k.toml", &format!("keys_min = {{ share = {n} }}\n"));
        let o = decide(&root, &state.join(n.to_string()), &load(&cfg).unwrap(), &share_ask(), 1_765_000_000).unwrap();
        assert!(matches!(o, Outcome::Person { .. }), "minimum {n}: {o:?}");
    }
}

#[test]
fn a_rule_short_of_keys_never_passes_the_decision_to_a_wider_rule() {
    let d = tmp("keysmin");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, "controls/k.toml", "keys_min = { share = 2 }\n");
    let now = 1_765_000_000;
    // A shadow rule short of keys, a live one behind it: the share is the person's,
    // not the live rule's (before the fix the live rule decided).
    write(
        &cfg,
        POLICY_FILE,
        "owner = \"P\"\npacks = [\"k\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\"]\nmode = \"shadow\"\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\", \"b\"]\nmode = \"live\"\n",
    );
    let p = load(&cfg).unwrap();
    let o = decide(&root, &state, &p, &share_ask(), now).unwrap();
    assert!(matches!(&o, Outcome::Person { .. }), "{o:?}");
    // A live rule short of keys, even a later shadow rule cannot take over.
    write(
        &cfg,
        POLICY_FILE,
        "owner = \"P\"\npacks = [\"k\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\"]\nmode = \"live\"\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\", \"b\"]\nmode = \"shadow\"\n",
    );
    let p = load(&cfg).unwrap();
    let o = decide(&root, &state, &p, &share_ask(), now).unwrap();
    assert!(matches!(&o, Outcome::Person { .. }), "{o:?}");
    // Keys enough from the start: unchanged.
    write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"k\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\", \"b\"]\nmode = \"live\"\n");
    let p = load(&cfg).unwrap();
    assert!(matches!(decide(&root, &state, &p, &share_ask(), now).unwrap(), Outcome::Live { .. }));
    // No rule behind it: the person, told why (the rule names too few keys).
    write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"k\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\"]\nmode = \"shadow\"\n");
    let p = load(&cfg).unwrap();
    let o = decide(&root, &state, &p, &share_ask(), now).unwrap();
    assert!(matches!(&o, Outcome::Person { why } if why.contains("key")), "{o:?}");
}

#[test]
fn shadow_agreement_opens_the_way_live() {
    let d = tmp("shadow");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, "controls/g.toml", "shadow_agreed_min = 2\n");
    write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"g\"]\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\n");
    let p = load(&cfg).unwrap();
    let now = 1_765_000_000;
    for i in 1..=2 {
        let s = format!("company-b:w{i}");
        assert!(matches!(decide(&root, &state, &p, &ask(&s), now).unwrap(), Outcome::Shadow { .. }));
        person_decided(&state, &["accept", "rework"], &s, "accept", "person").unwrap();
    }
    assert!(matches!(decide(&root, &state, &p, &ask("company-b:w3"), now).unwrap(), Outcome::Live { .. }));
}

#[test]
fn a_record_from_before_a_mode_change_opens_nothing() {
    let d = tmp("restart");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, "controls/g.toml", "shadow_agreed_min = 1\n");
    write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"g\"]\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\n");
    let p = load(&cfg).unwrap();
    let now = 1_765_000_000;
    let agree = |w: &str| {
        assert!(matches!(decide(&root, &state, &p, &ask(w), now).unwrap(), Outcome::Shadow { .. }), "{w}");
        person_decided(&state, &["accept"], w, "accept", "person").unwrap();
    };
    agree("company-b:w1");
    let id = &p.rules[0].id;
    let row = |k: &str| digest(&state, &p, "").unwrap()["rules"][id][k].clone();
    assert_eq!(row("agreed_in_a_row"), 1);
    unless_rule_held(&state, id, false, || restart_record(&state, id)).unwrap();
    // Kept, and no longer a reason to go live: it is tried again first.
    assert_eq!((row("agreed_in_a_row"), row("shadow_agreed")), (0.into(), 1.into()));
    agree("company-b:w2");
    assert!(matches!(decide(&root, &state, &p, &ask("company-b:w3"), now).unwrap(), Outcome::Live { .. }));
}

#[test]
fn disagreeing_with_a_sample_holds_the_rule_and_failures_hold_the_recipe() {
    let d = tmp("breaker");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, POLICY_FILE, "owner = \"P\"\n[breaker]\nfailures = 2\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\nsample = 1.0\n");
    let p = load(&cfg).unwrap();
    let o = decide(&root, &state, &p, &ask("company-b:w1"), 1_765_000_000).unwrap();
    assert!(matches!(o, Outcome::Live { sampled: true, .. }));
    let n = samples(&state).unwrap()[0].n;
    let scope = check(&root, &state, &p, n, false, "wrong", "person").unwrap().unwrap();
    assert!(scope.starts_with("rule:"));
    assert!(matches!(decide(&root, &state, &p, &ask("company-b:w2"), 1_765_000_000).unwrap(), Outcome::Person { .. }));
    assert_eq!(handoff_outcome(&root, &state, &p, "company-b", "r", false).unwrap(), None);
    assert_eq!(handoff_outcome(&root, &state, &p, "company-b", "r", false).unwrap().as_deref(), Some("recipe:company-b/r"));
}

#[test]
fn a_failure_that_trips_the_breaker_holds_the_rule_even_if_its_count_is_not_written() {
    let d = tmp("trip-first");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, POLICY_FILE, "owner = \"P\"\n[breaker]\nfailures = 1\n");
    let p = load(&cfg).unwrap();
    // The count cannot be written (its path is a folder): the failure is not recorded...
    fs::create_dir_all(dir(&state).join("failures.json").join("x")).unwrap();
    assert!(rule_outcome(&root, &state, &p, "r-000000000001", true).is_err(), "a success is not written either");
    assert!(held(&state, &["rule:r-000000000001".into()]).unwrap().is_none(), "a success holds nothing");
    assert!(rule_outcome(&root, &state, &p, "r-000000000001", false).is_err());
    // ...but the hold it trips is, first: the rule never runs on with its breaker tripped.
    assert!(held(&state, &["rule:r-000000000001".into()]).unwrap().is_some());
}

#[test]
fn a_rule_that_waits_for_agreed_shadow_decisions_is_checked_again_when_it_records() {
    let d = tmp("streak");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, "controls/g.toml", "shadow_agreed_min = 1\n");
    write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"g\"]\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\n");
    let p = load(&cfg).unwrap();
    let now = 1_765_000_000;
    // w1 in the shadow, the person agrees: the rule may go live.
    assert!(matches!(decide(&root, &state, &p, &ask("company-b:w1"), now).unwrap(), Outcome::Shadow { .. }));
    person_decided(&state, &["accept"], "company-b:w1", "accept", "person").unwrap();
    let Considered::Rule(ready) = consider(&state, &p, &ask("company-b:w2"), now).unwrap() else { panic!("a rule decides") };
    assert_eq!(ready.mode, Mode::Live);
    assert!(matches!(record(&root, &state, &p, &ask("company-b:w2"), &ready, now).unwrap(), Outcome::Live { .. }), "agreed: it decides live");
    // w3 pending in the shadow (written before the rule went live): considered live,
    // then the person disagrees with w3 while its keys turn: it records in the shadow.
    let shadow = Ready { mode: Mode::Shadow, ..ready.clone() };
    assert!(matches!(record(&root, &state, &p, &ask("company-b:w3"), &shadow, now).unwrap(), Outcome::Shadow { .. }));
    let Considered::Rule(ready) = consider(&state, &p, &ask("company-b:w4"), now).unwrap() else { panic!("a rule decides") };
    assert_eq!(ready.mode, Mode::Live);
    person_decided(&state, &["accept"], "company-b:w3", "rework", "person").unwrap();
    let o = record(&root, &state, &p, &ask("company-b:w4"), &ready, now).unwrap();
    assert!(matches!(&o, Outcome::Shadow { why, .. } if why.contains("0 of 1")), "{o:?}");
}

#[test]
fn a_packs_breaker_limit_tightens_the_default_and_never_loosens_it() {
    let d = tmp("pack-breaker");
    write(&d, "controls/loose.toml", "[breaker]\nfailures = 5\ndisagreements = 4\n");
    write(&d, "controls/tight.toml", "[breaker]\nfailures = 2\n");
    write(&d, POLICY_FILE, "owner = \"P\"\npacks = [\"loose\"]\n");
    let p = load(&d).unwrap();
    assert_eq!((p.breaker.failures(), p.breaker.disagreements()), (3, 1), "the defaults stand against a looser pack");
    write(&d, POLICY_FILE, "owner = \"P\"\npacks = [\"tight\"]\n");
    assert_eq!(load(&d).unwrap().breaker.failures(), 2, "a tighter pack tightens the default");
}

/// The order `consider` reads and refuses in: the ledger is read before anything, so its
/// error comes first; the holds are read only once a rule got past its own refusals, so a
/// refusal before them stands even when the holds cannot be read.
#[test]
fn consider_reads_the_ledger_first_and_the_holds_only_after_the_rules_own_refusals() {
    let d = tmp("consider-order");
    let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
    fs::create_dir_all(root.join(".cpt")).unwrap();
    write(&cfg, "controls/k.toml", "keys_min = { share = 2 }\nforbid = [\"accept:accept\"]\n");
    write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"k\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\"]\nmode = \"live\"\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\n[[rule]]\ndecision = \"rework\"\nmode = \"live\"\nhours = \"09:00-10:00\"\n");
    let p = load(&cfg).unwrap();
    let noon = 1_765_022_400;
    let rework = Ask {
        decision: "rework",
        compartment: "company-b",
        recipe: Some("r"),
        subject: "company-b:w1",
        what: "rework",
        advice: Some("concerns"),
        ..Default::default()
    };
    let none = Ask { decision: "dispatch", compartment: "company-b", subject: "company-b:x", what: "dispatch", ..Default::default() };
    let why = |r: Result<Considered, String>| match r {
        Ok(Considered::Person(w)) => w,
        other => panic!("the person decides: {other:?}"),
    };
    // The holds cannot be read: what refuses before them still refuses, the rest errs.
    write(&state, "autonomy/holds.json", "not json");
    assert_eq!(why(consider(&state, &p, &none, noon)), "no rule delegates it");
    assert!(why(consider(&state, &p, &share_ask(), noon)).contains("key"));
    assert!(why(consider(&state, &p, &ask("company-b:w1"), noon)).contains("forbids delegating accept accept"));
    let e = consider(&state, &p, &rework, noon).unwrap_err();
    assert!(e.contains("holds.json"), "{e}");
    // The ledger cannot be read either: its error comes first, even where no rule matches.
    write(&state, "autonomy/decided.json", "not json");
    for a in [&none, &share_ask(), &ask("company-b:w1"), &rework] {
        let e = consider(&state, &p, a, noon).unwrap_err();
        assert!(e.contains("decided.json"), "{e}");
    }
    // Both readable: a hold refuses before the hours do.
    fs::remove_file(state.join("autonomy/decided.json")).unwrap();
    fs::remove_file(state.join("autonomy/holds.json")).unwrap();
    assert!(why(consider(&state, &p, &rework, noon)).contains("outside the hours"));
    hold(&root, &state, "compartment:company-b", "looking", "test").unwrap();
    assert!(why(consider(&state, &p, &rework, noon)).contains("held (compartment:company-b)"));
}

/// The keys' records reach the decision twice: a rule's `key_record` keeps it in the
/// shadow until each key has it, and a Cedar pack reads the weakest (`keys_weakest`).
#[test]
fn the_keys_records_keep_a_rule_in_the_shadow_and_reach_cedar_as_the_weakest() {
    let d = tmp("key-records");
    let (cfg, state) = (d.join("cfg"), d.join("state"));
    write(&cfg, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\"]\nmode = \"live\"\nkey_record = { settled = 2, agreement = 1.0 }\n");
    let p = load(&cfg).unwrap();
    let noon = 1_765_022_400;
    let stat = |settled: u32| json!({ "role:a@company-b/share": { "judged": settled, "settled": settled, "agreed": settled, "false_ok": 0, "false_no": 0, "unanswered": 0 } });
    let r = consider(&state, &p, &share_ask(), noon).unwrap();
    assert!(matches!(&r, Considered::Rule(Ready { mode: Mode::Shadow, why, record_keys: true, .. }) if why.contains("no record yet")), "{r:?}");
    write(&state, "judgment/stats.json", &stat(1).to_string());
    let r = consider(&state, &p, &share_ask(), noon).unwrap();
    assert!(matches!(&r, Considered::Rule(Ready { mode: Mode::Shadow, why, .. }) if why.contains("key a has 1 settled")), "{r:?}");
    write(&state, "judgment/stats.json", &stat(2).to_string());
    assert!(matches!(consider(&state, &p, &share_ask(), noon).unwrap(), Considered::Rule(Ready { mode: Mode::Live, .. })), "the record exactly at the limit");
    // A Cedar pack that reads the weakest record.
    write(
        &cfg,
        "controls/w.cedar",
        "@id(\"seasoned\")\nforbid (principal, action, resource) when { context has keys_weakest && context.keys_weakest.settled < 3 };\n",
    );
    write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"w\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\"]\nmode = \"live\"\n");
    let p = load(&cfg).unwrap();
    let r = consider(&state, &p, &share_ask(), noon).unwrap();
    assert!(matches!(&r, Considered::Person(why) if why.contains("seasoned")), "{r:?}");
    write(&state, "judgment/stats.json", &stat(3).to_string());
    assert!(matches!(consider(&state, &p, &share_ask(), noon).unwrap(), Considered::Rule(Ready { mode: Mode::Live, .. })));
}

// ---- the pure decision, from hand-built facts ----

/// Facts with no ledger, no holds and no keys' records.
fn facts() -> kernel::Facts {
    kernel::Facts { ledger: Vec::new(), holds: Ok(Vec::new()), judgment: Default::default() }
}

/// A line of the ledger: rule `rule`'s decision on `day`, and whether the person agreed.
fn decided(rule: &str, mode: Mode, day: &str, agreed: Option<bool>) -> Decided {
    Decided {
        before_mode_change: false,
        n: 0,
        at: format!("{day}T12:00:00Z"),
        day: day.into(),
        rule: rule.into(),
        decision: "accept".into(),
        compartment: "company-b".into(),
        subject: "company-b:w0".into(),
        what: "accept".into(),
        spend: None,
        mode,
        sampled: false,
        agreed,
        checked_by: None,
        note: None,
        chose: None,
    }
}

fn policy(text: &str) -> Policy {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = tmp(&format!("kernel-{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    write(&d, POLICY_FILE, text);
    let packs = text.lines().find_map(|l| l.strip_prefix("# pack ")).map(|l| l.split_once(' ').unwrap());
    if let Some((name, body)) = packs {
        write(&d, &format!("controls/{name}.toml"), &body.replace("\\n", "\n"));
    }
    load(&d).unwrap()
}

fn mode_of(r: Result<Considered, String>) -> Result<Mode, String> {
    match r? {
        Considered::Rule(r) => Ok(r.mode),
        Considered::Person(why) => Err(why),
    }
}

#[test]
fn the_kernel_goes_live_at_exactly_the_agreed_shadow_decisions_a_pack_asks() {
    let p = policy("# pack g shadow_agreed_min = 2\nowner = \"P\"\npacks = [\"g\"]\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\n");
    let id = p.rules[0].id.clone();
    let noon = 1_765_022_400;
    let with = |agreed: &[Option<bool>]| kernel::Facts { ledger: agreed.iter().map(|g| decided(&id, Mode::Shadow, "2025-12-06", *g)).collect(), ..facts() };
    let at = |f: &kernel::Facts| kernel::decide(&p, &ask("company-b:w1"), f, noon);
    let one = at(&with(&[Some(true)])).unwrap();
    assert!(
        matches!(&one, Considered::Rule(Ready { mode: Mode::Shadow, why, .. }) if why == "1 of 2 agreed shadow decisions in a row before it goes live"),
        "{one:?}"
    );
    assert_eq!(mode_of(at(&with(&[Some(true), Some(true)]))), Ok(Mode::Live), "at the threshold");
    assert_eq!(mode_of(at(&with(&[Some(true), Some(true), None]))), Ok(Mode::Live), "one not yet checked breaks no streak");
    let broken = at(&with(&[Some(true), Some(true), Some(false)])).unwrap();
    assert!(matches!(&broken, Considered::Rule(Ready { mode: Mode::Shadow, why, .. }) if why.starts_with("0 of 2")), "{broken:?}");
    // Another rule's agreements are not this one's.
    let other = kernel::Facts { ledger: vec![decided("r-000000000000", Mode::Shadow, "2025-12-06", Some(true)); 2], ..facts() };
    assert_eq!(mode_of(at(&other)), Ok(Mode::Shadow));
}

#[test]
fn the_kernel_takes_the_hours_start_inclusive_end_exclusive_and_the_record_window_inclusive() {
    let p = policy("owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\nhours = \"09:00-17:00\"\n");
    let day = 1_764_979_200; // 2025-12-06T00:00:00Z
    let at = |minute: i64| mode_of(kernel::decide(&p, &ask("company-b:w1"), &facts(), day + minute * 60));
    assert!(at(9 * 60 - 1).unwrap_err().contains("outside the hours 09:00-17:00"));
    assert_eq!(at(9 * 60), Ok(Mode::Live));
    assert_eq!(at(17 * 60 - 1), Ok(Mode::Live));
    assert!(at(17 * 60).is_err());
    // record: from lead before the start to grace after it; never at end + overrun.
    let p = policy(&format!("{RECORD}mode = \"live\"\noverrun_minutes = 2\n"));
    let start = 1_765_000_000;
    let rec = |end: i64| Ask {
        decision: "record",
        compartment: "company-b",
        source: Some("company-b/cal"),
        subject: "company-b:event:m1@1",
        what: "record",
        scheduled: Some((start, end)),
        ..Default::default()
    };
    let at = |now: i64, end: i64| mode_of(kernel::decide(&p, &rec(end), &facts(), now));
    assert!(at(start - 301, start + 3600).unwrap_err().contains("outside the start window"));
    assert_eq!(at(start - 300, start + 3600), Ok(Mode::Live), "exactly the lead");
    assert_eq!(at(start + 300, start + 3600), Ok(Mode::Live), "exactly the grace");
    assert!(at(start + 301, start + 3600).unwrap_err().contains("outside the start window"));
    assert_eq!(at(start, start - 119), Ok(Mode::Live), "a second before end + overrun");
    assert!(at(start, start - 120).unwrap_err().contains("the event is over"), "at end + overrun");
}

#[test]
fn the_kernel_counts_only_todays_live_decisions_against_daily() {
    let p = policy("owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\ndaily = 2\n");
    let id = p.rules[0].id.clone();
    let noon = 1_765_022_400; // 2025-12-06
    let at = |ledger: Vec<Decided>| mode_of(kernel::decide(&p, &ask("company-b:w1"), &kernel::Facts { ledger, ..facts() }, noon));
    assert_eq!(at(vec![decided(&id, Mode::Live, "2025-12-06", None)]), Ok(Mode::Live), "one under the cap");
    assert_eq!(at(vec![decided(&id, Mode::Live, "2025-12-06", None); 2]), Err("2 decided today already (daily)".into()), "at the cap");
    assert_eq!(at(vec![decided(&id, Mode::Live, "2025-12-05", None); 2]), Ok(Mode::Live), "yesterday's");
    assert_eq!(at(vec![decided(&id, Mode::Shadow, "2025-12-06", None); 2]), Ok(Mode::Live), "shadow decisions");
}

#[test]
fn the_kernel_keeps_a_rule_in_the_shadow_until_each_key_has_its_record_exactly() {
    let p = policy("owner = \"P\"\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\", \"judge:b\"]\nmode = \"live\"\nkey_record = { settled = 2, agreement = 0.5, false_ok = 1 }\n");
    let noon = 1_765_022_400;
    let stat = |settled, agreed, false_ok| crate::judgment::Stat { judged: settled, settled, agreed, false_ok, ..Default::default() };
    let at = |a: crate::judgment::Stat, b: crate::judgment::Stat| {
        let judgment = [("role:a@company-b/share".to_owned(), a), ("judge:b@company-b/share".to_owned(), b)].into_iter().collect();
        kernel::decide(&p, &share_ask(), &kernel::Facts { judgment, ..facts() }, noon).unwrap()
    };
    let exactly = stat(2, 1, 1);
    assert!(matches!(at(exactly, exactly), Considered::Rule(Ready { mode: Mode::Live, .. })), "each key exactly at the limit");
    for (short, what) in [(stat(1, 1, 0), "settled"), (stat(2, 0, 0), "agreement"), (stat(2, 1, 2), "false OKs")] {
        let r = at(exactly, short);
        assert!(matches!(&r, Considered::Rule(Ready { mode: Mode::Shadow, why, .. }) if why.contains("key judge:b has")), "{what}: {r:?}");
    }
    // A record kept for another compartment does not count here.
    let elsewhere = [("role:a@company-c/share".to_owned(), exactly), ("judge:b@company-c/share".to_owned(), exactly)].into_iter().collect();
    let r = kernel::decide(&p, &share_ask(), &kernel::Facts { judgment: elsewhere, ..facts() }, noon).unwrap();
    assert!(matches!(&r, Considered::Rule(Ready { mode: Mode::Shadow, why, .. }) if why.contains("key a has 0 settled")), "{r:?}");
}

#[test]
fn the_kernel_refuses_on_a_hold_in_scope_and_gives_the_holds_error_only_where_it_asks_them() {
    let p = policy("owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\n");
    let noon = 1_765_022_400;
    let h = |scope: &str| Hold { scope: scope.into(), reason: "looking".into(), by: "person".into(), at: "2025-12-06T00:00:00Z".into() };
    // What it came to: the mode a rule decides in, the person's, or an error.
    let at = |holds: Result<Vec<Hold>, String>, a: &Ask| match kernel::decide(&p, a, &kernel::Facts { holds, ..facts() }, noon) {
        Ok(Considered::Rule(r)) => format!("{:?}", r.mode),
        Ok(Considered::Person(why)) => format!("person: {why}"),
        Err(e) => format!("error: {e}"),
    };
    assert_eq!(at(Ok(vec![]), &ask("company-b:w1")), "Live", "no hold");
    assert_eq!(at(Ok(vec![h("compartment:company-c"), h("decision:rework")]), &ask("company-b:w1")), "Live", "holds out of scope");
    for scope in ["all", "compartment:company-b", "decision:accept", "recipe:company-b/r", &format!("rule:{}", p.rules[0].id)] {
        assert_eq!(at(Ok(vec![h(scope)]), &ask("company-b:w1")), format!("person: held ({scope}): looking"), "{scope}");
    }
    // The holds could not be read: the error is the decision's once a rule takes it, not before.
    assert_eq!(at(Err("holds.json: bad".into()), &ask("company-b:w1")), "error: holds.json: bad");
    let mut concerned = ask("company-b:w1");
    concerned.advice = Some("concerns");
    assert_eq!(at(Err("holds.json: bad".into()), &concerned), "person: no rule delegates it");
}

#[test]
fn cedar_integer_annotations_reject_negative_fractional_and_nan() {
    for bad in [
        "@keep_days(\"-1\")\npermit(principal, action == Cpt::Action::\"audit\", resource);",
        "@daily(\"NaN\")\npermit(principal, action == Cpt::Action::\"accept\", resource);",
        "@daily(\"1.5\")\npermit(principal, action == Cpt::Action::\"accept\", resource);",
    ] {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("autonomy.cedar"), bad).unwrap();
        assert!(crate::autonomy::load(d.path()).is_err(), "{bad}");
    }
}

const SPEND: &str = "[[rule]]\ndecision = \"act\"\ncompartment = \"company-b\"\nto = [\"pay\"]\nirreversible = true\nmode = \"live\"\n\
                     spend = { currency = \"JPY\", each = 500, day = 700, month = 1000, payees = [\"a:1\", \"b:2\"] }\n";

/// A write that pays `amount` to `to`.
fn pay<'a>(subject: &'a str, amount: i64, currency: &str, to: &[&str]) -> Ask<'a> {
    Ask {
        decision: "act",
        compartment: "company-b",
        subject,
        what: "irreversible",
        to: Some("pay"),
        tool: Some("execute"),
        effect: Some("irreversible"),
        spend: Some(crate::spend::Spend { amount, currency: currency.into(), to: to.iter().map(|x| x.to_string()).collect() }),
        ..Default::default()
    }
}

#[test]
fn a_write_that_spends_is_decided_only_by_a_rule_with_a_limit_for_everyone_it_pays() {
    let noon = 1_765_022_400; // 2025-12-06
    let at = |p: &Policy, a: &Ask| mode_of(kernel::decide(p, a, &facts(), noon));
    let wide = "[[rule]]\ndecision = \"act\"\nirreversible = true\nmode = \"live\"\n";
    let old = policy(&format!("owner = \"P\"\n{wide}"));
    let plain = Ask { spend: None, ..pay("company-b:a-1", 1, "JPY", &["a:1"]) };
    assert_eq!(at(&old, &plain), Ok(Mode::Live));
    assert!(at(&old, &pay("company-b:a-1", 1, "JPY", &["a:1"])).unwrap_err().contains("no act rule with a spend limit"));
    // Nor does a Cedar rule.
    let d = tmp("spend-cedar");
    write(&d, POLICY_FILE, "owner = \"P\"\n");
    write(&d, CEDAR_FILE, "@mode(\"live\") @irreversible(\"true\") permit (principal, action == Cpt::Action::\"act\", resource);\n");
    let cedar = load(&d).unwrap();
    assert_eq!(at(&cedar, &plain), Ok(Mode::Live));
    assert!(at(&cedar, &pay("company-b:a-1", 1, "JPY", &["a:1"])).is_err());

    // The wide rule stays behind the one with a limit, and takes nothing it leaves.
    let p = policy(&format!("owner = \"P\"\n{SPEND}{wide}"));
    assert_eq!(at(&p, &pay("company-b:a-1", 500, "JPY", &["a:1", "b:2"])), Ok(Mode::Live), "exactly each");
    assert!(at(&p, &pay("company-b:a-1", 501, "JPY", &["a:1"])).unwrap_err().contains("spend.each"));
    for other in [pay("company-b:a-1", 1, "USD", &["a:1"]), pay("company-b:a-1", 1, "JPY", &["a:1", "c:3"]), pay("company-b:a-1", 1, "JPY", &["a:11"])] {
        assert!(at(&p, &other).is_err(), "{other:?}");
    }
    assert_eq!(at(&policy(&format!("owner = \"P\"\n{SPEND}")), &plain), Err("no rule delegates it".into()), "a limit takes no other write");
}

#[test]
fn what_rules_spent_counts_over_every_rule_of_the_compartment_and_currency() {
    let p = policy(&format!("owner = \"P\"\n{SPEND}"));
    let noon = 1_765_022_400; // 2025-12-06
    let spent = |rule: &str, mode, day: &str, compartment: &str, amount, currency: &str| Decided {
        decision: "act".into(),
        compartment: compartment.into(),
        spend: Some(crate::spend::Counted { amount, currency: currency.into() }),
        ..decided(rule, mode, day, None)
    };
    let at =
        |ledger: Vec<Decided>, amount| mode_of(kernel::decide(&p, &pay("company-b:a-1", amount, "JPY", &["a:1"]), &kernel::Facts { ledger, ..facts() }, noon));
    // Another rule's, as after the rule was rewritten: its id is new, the count is not.
    let today = || spent("r-before", Mode::Live, "2025-12-06", "company-b", 400, "JPY");
    assert_eq!(at(vec![today()], 300), Ok(Mode::Live), "exactly the day");
    assert!(at(vec![today()], 301).unwrap_err().contains("spend.day"));
    let earlier = || spent("r-before", Mode::Live, "2025-12-01", "company-b", 600, "JPY");
    assert_eq!(at(vec![earlier()], 400), Ok(Mode::Live), "exactly the month");
    assert!(at(vec![earlier()], 401).unwrap_err().contains("spend.month"));
    assert!(at(vec![spent("r-x", Mode::Live, "2025-12-07", "company-b", 700, "JPY")], 1).is_err(), "a clock set back forgets nothing");
    for not_counted in [
        spent("r-x", Mode::Live, "2025-11-30", "company-b", 1000, "JPY"),
        spent("r-x", Mode::Shadow, "2025-12-06", "company-b", 1000, "JPY"),
        spent("r-x", Mode::Live, "2025-12-06", "company-c", 1000, "JPY"),
        spent("r-x", Mode::Live, "2025-12-06", "company-b", 1000, "USD"),
    ] {
        assert_eq!(at(vec![not_counted.clone()], 500), Ok(Mode::Live), "{not_counted:?}");
    }
    assert!(at(vec![spent("r-x", Mode::Live, "2025-12-06", "company-b", i64::MAX, "JPY"); 2], 1).is_err(), "no overflow");
}

#[test]
fn a_pack_lowers_what_a_rule_may_spend_and_cedar_reads_the_amount() {
    let noon = 1_765_022_400;
    let at = |p: &Policy, amount| mode_of(kernel::decide(p, &pay("company-b:a-1", amount, "JPY", &["a:1"]), &facts(), noon));
    let p = policy(&format!("# pack low [spend_max.JPY]\\neach = 100\\nday = 9000\nowner = \"P\"\npacks = [\"low\"]\n{SPEND}"));
    assert_eq!(at(&p, 100), Ok(Mode::Live));
    assert!(at(&p, 101).unwrap_err().contains("(100: spend.each)"));
    assert_eq!(p.rules[0].rule.spend.as_ref().unwrap().day, Some(700), "a looser limit changes nothing");
    let d = tmp("spend-pack");
    write(&d, POLICY_FILE, &format!("owner = \"P\"\npacks = [\"big\"]\n{SPEND}"));
    write(&d, "controls/big.cedar", "@reason(\"big\") forbid (principal, action == Cpt::Action::\"act\", resource) when { context has spend && context.spend.amount >= 200 && context.spend.to.contains(\"a:1\") };");
    let p = load(&d).unwrap();
    assert_eq!(at(&p, 199), Ok(Mode::Live));
    assert!(at(&p, 200).unwrap_err().contains("big"));
    for (bad, why) in [
        (SPEND.replace("month = 1000, ", ""), "month"),
        (SPEND.replace("each = 500", "each = 800"), "at most day"),
        (SPEND.replace("decision = \"act\"", "decision = \"send\"").replace("irreversible = true\n", ""), "spend is for act"),
    ] {
        write(&d, POLICY_FILE, &format!("owner = \"P\"\n{bad}"));
        assert!(load(&d).unwrap_err().contains(why), "{bad}");
    }
}

#[test]
fn writes_decided_at_once_never_pass_the_limit_together() {
    let (root, state, d) = (tmp("spend-root"), tmp("spend-state"), tmp("spend-config"));
    write(&root, crate::ROOT_FILE, "");
    write(&d, POLICY_FILE, &format!("owner = \"P\"\n{SPEND}"));
    let (p, now) = (load(&d).unwrap(), 1_765_022_400);
    // Each was considered while nothing was spent: only the record can tell them apart.
    let subjects: Vec<String> = (0..8).map(|n| format!("company-b:a-{n}")).collect();
    let ready: Vec<_> = subjects
        .iter()
        .map(|s| match consider(&state, &p, &pay(s, 200, "JPY", &["a:1"]), now).unwrap() {
            Considered::Rule(r) => r,
            Considered::Person(why) => panic!("{why}"),
        })
        .collect();
    let live = std::thread::scope(|t| {
        let all: Vec<_> =
            subjects.iter().zip(&ready).map(|(s, r)| t.spawn(|| record(&root, &state, &p, &pay(s, 200, "JPY", &["a:1"]), r, now).unwrap())).collect();
        all.into_iter().map(|h| h.join().unwrap()).filter(|o| matches!(o, Outcome::Live { .. })).count()
    });
    assert_eq!(live, 3, "600 of 700");
    let l = ledger(&state).unwrap();
    assert_eq!(l.iter().filter_map(|d| d.spend.as_ref()).map(|s| s.amount).sum::<i64>(), 600);
}
