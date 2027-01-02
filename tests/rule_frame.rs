//! A frame of rules (`controls/rule-frames/<compartment>.toml`): what the person reads beside
//! proposed rules, and that it counts only as they accepted it and decides nothing.
use std::fs;
#[path = "support/tree.rs"]
mod tree;

const FRAME: &str = "[[rule]]\ndecision = \"dispatch\"\ncompartment = \"company-a\"\nmode = \"live\"\ndaily = 10\n";

fn rule(daily: u32) -> String {
    format!("[[rule]]\ndecision = \"dispatch\"\ncompartment = \"company-a\"\nmode = \"live\"\ndaily = {daily}\n")
}

struct T(tree::Tree);

impl T {
    fn new() -> T {
        let t = tree::Tree::new();
        t.write("a/.label.toml", "compartment = \"company-a\"\nallow = [\"claude\"]\n");
        tree::w(&t.config.join("autonomy.toml"), "owner = \"t\"\n");
        T(t)
    }

    fn put(&self, text: &str) -> Result<(), cpt::CptError> {
        let t = &self.0;
        cpt::ext::config_put(Some(&t.root), &t.config, &t.state, &cpt::frame::rules::relative("company-a"), text, None, "program").map(|_| ())
    }

    fn accept(&self) {
        cpt::ext::accept(Some(&self.0.root), &self.0.config, &self.0.state, "person:t").unwrap();
    }

    /// The first line the person reads of a proposal of `rules`.
    fn head(&self, rules: &str) -> String {
        let t = &self.0;
        let c = cpt::label::CompartmentId::new("company-a").unwrap();
        let now = cpt::clock::now_unix();
        let p = cpt::proposal::propose_policy(&t.root, &t.config, &t.state, &c, rules, "often asked", "program", now).unwrap();
        let title = cpt::proposal::title(&t.root, &t.config, &t.state, &p);
        cpt::proposal::decide(&t.root, &t.state, &t.config, &p.id, "reject", "person:t", &|_| true).unwrap();
        title.lines().next().unwrap().to_owned()
    }
}

#[test]
fn the_person_reads_whether_the_rules_stay_inside_the_frame() {
    let t = T::new();
    assert!(!t.head(&rule(5)).contains("frame"));
    t.put(FRAME).unwrap();
    // Written by a program, and not yet the person's.
    assert!(t.head(&rule(5)).contains("its frame is not used: you have not accepted it"));
    t.accept();
    let policy = fs::read_to_string(t.0.config.join("autonomy.toml")).unwrap();
    assert!(t.head(&rule(5)).contains("INSIDE the frame you set"));
    assert!(t.head(&rule(11)).contains("OVER the frame you set (daily"));
    assert!(t.head(&rule(5).replace("dispatch", "share")).contains("OVER the frame you set"));
    assert_eq!(fs::read_to_string(t.0.config.join("autonomy.toml")).unwrap(), policy, "a mark decides nothing");

    // With the rules there are: small ones do not add up past it, nor beside a wider one.
    tree::w(&t.0.config.join("autonomy.toml"), &format!("owner = \"t\"\n{}", rule(6)));
    assert!(t.head(&rule(4)).contains("INSIDE"));
    assert!(t.head(&rule(5)).contains("OVER the frame you set (daily, with the other rules,"));
    tree::w(&t.0.config.join("autonomy.toml"), "owner = \"t\"\n[[rule]]\ndecision = \"dispatch\"\nmode = \"live\"\n");
    assert!(t.head(&rule(4)).contains("OVER"));
    tree::w(&t.0.config.join("autonomy.toml"), "owner = \"t\"\n");
    let cedar = "@id(\"c\") @mode(\"live\") permit (principal, action == Cpt::Action::\"dispatch\", resource == Cpt::Compartment::\"company-a\");\n";
    tree::w(&t.0.config.join("autonomy.cedar"), cedar);
    assert!(t.head(&rule(4)).contains("OVER"), "{}", t.head(&rule(4)));
}

#[test]
fn what_the_person_took_away_is_asked_though_the_frame_holds_it() {
    let t = T::new();
    let (root, config, state) = (&t.0.root, &t.0.config, &t.0.state);
    let policy = config.join("autonomy.toml");
    tree::w(&policy, &format!("owner = \"t\"\n{}", rule(3)));
    t.put(FRAME).unwrap();
    t.accept();
    assert!(t.head(&rule(4)).contains("INSIDE"));
    // Through cpt: the rule goes, and comes back only on the person's word.
    let p = cpt::autonomy::load(config).unwrap();
    let id = p.rules.iter().find(|r| r.rule.daily == Some(3)).unwrap().id.clone();
    cpt::proposal::remove_rule(root, config, state, &id, "person:t").unwrap();
    for again in [rule(3), rule(1)] {
        let head = t.head(&again);
        assert!(head.contains("it GIVES BACK what you took away") && head.contains(&id), "{head}");
    }
    // Accepting the other files again does not forget it; the rule written again does.
    t.accept();
    assert!(t.head(&rule(1)).contains("GIVES BACK"));
    tree::w(&policy, &format!("owner = \"t\"\n{}", rule(3)));
    assert!(t.head(&rule(1)).contains("INSIDE"));
    // By hand, with no write of cpt's: held against what was seen last.
    tree::w(&policy, "owner = \"t\"\n");
    assert!(t.head(&rule(1)).contains("GIVES BACK"));
    // Another frame starts anew.
    t.put(&format!("# again\n{FRAME}")).unwrap();
    t.accept();
    assert!(t.head(&rule(1)).contains("INSIDE"));
    fs::remove_dir_all(state.join("rule-frames")).unwrap();
    assert!(t.head(&rule(1)).contains("its frame is not used: cpt does not know which rules you took away"));
}

#[test]
fn a_rule_in_the_shadow_is_compared_with_the_persons_answer_and_applies_nothing() {
    let t = T::new();
    let (root, config, state) = (&t.0.root, &t.0.config, &t.0.state);
    let shadow = "owner = \"t\"\n[[rule]]\ndecision = \"rule\"\ncompartment = \"company-a\"\nwhat = [\"frame-add\"]\n";
    tree::w(&config.join("autonomy.toml"), shadow);
    t.put(FRAME).unwrap();
    t.accept();
    let c = cpt::label::CompartmentId::new("company-a").unwrap();
    let agreed = || cpt::autonomy::digest(state, &cpt::autonomy::load(config).unwrap(), "").unwrap().to_string();
    let now = cpt::clock::now_unix();
    let propose = |r: &str| cpt::proposal::propose_policy(root, config, state, &c, r, "often asked", "program", now).unwrap().id;
    let decide = |id: &str, word: &str| cpt::proposal::decide(root, state, config, id, word, "person:t", &|_| true).unwrap();
    // Over the frame: no rule is asked.
    decide(&propose(&rule(11)), "reject");
    assert!(!agreed().contains("\"shadow_disagreed\":1"), "{}", agreed());
    let inside = propose(&rule(5));
    assert_eq!(fs::read_to_string(config.join("autonomy.toml")).unwrap(), shadow);
    decide(&inside, "apply");
    assert!(agreed().contains("\"shadow_agreed\":1"), "{}", agreed());
    decide(&propose(&rule(2)), "reject");
    assert!(agreed().contains("\"shadow_disagreed\":1"), "{}", agreed());
}

#[test]
fn a_frame_changed_or_gone_since_is_not_taken_as_none() {
    let t = T::new();
    t.put(FRAME).unwrap();
    t.accept();
    t.put(&FRAME.replace("10", "1000")).unwrap();
    assert!(t.head(&rule(50)).contains("its frame is not used"));
    fs::remove_file(t.0.config.join(cpt::frame::rules::relative("company-a"))).unwrap();
    assert!(t.head(&rule(5)).contains("its frame is not used: the file you accepted is gone"));
}

#[test]
fn only_the_person_accepts_one_and_what_is_none_is_not_written() {
    let t = T::new();
    let file = cpt::frame::rules::relative("company-a");
    assert!(cpt::ext::rule_may_accept(&file).is_err() && cpt::ext::guards(&file));
    for bad in [&FRAME.replace("company-a", "company-b"), &FRAME.replace("dispatch", "policy"), "[[rules]]\n", "owner = \"x\"\n"] {
        assert!(t.put(bad).is_err(), "{bad}");
    }
}
