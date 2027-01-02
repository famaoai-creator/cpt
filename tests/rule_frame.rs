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
