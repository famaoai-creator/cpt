//! An item a filter holds is handed to no agent; once the person lets it through, it is.
//! (Its own test binary: it sets cpt's config folder for the library calls in-process.)
#![cfg_attr(not(target_os = "macos"), allow(dead_code, unused_imports))]
use cpt::handoff::{Agent, Pick};
use cpt::work::Handed;
use std::fs;
use std::path::Path;
use std::sync::Mutex;

struct Seen(Mutex<Vec<String>>);

impl Agent for Seen {
    fn ask(&self, _dir: &Path, role: &str, _resume: Option<&str>, _task: &str, _ext: &str) -> Handed {
        self.0.lock().unwrap().push(role.to_owned());
        Handed { role: role.to_owned(), llm: "fake".into(), ..Default::default() }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_work_whose_item_a_filter_holds_goes_to_no_agent_until_the_person_lets_it_through() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (root, config, state) = (base.join("tree"), base.join("config"), base.join("state"));
    for d in [root.join("b/inbox/mail"), config.clone(), state.clone()] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    fs::write(
        root.join("b/.label.toml"),
        "compartment = \"company-b\"\nallow = [\"claude\"]\n[intake.mail]\nkind = \"drop\"\n\
         [recipe.reply]\non = [\"mail\"]\ngoal = \"answer {path}\"\nartifact = [\"work/{sid}.md\"]\nrun = \"writer\"\n\
         [role.writer]\nllms = [\"claude\"]\nshell = false\nwrite = [\"work\"]\nconnections = []\n",
    )
    .unwrap();
    let prog = base.join("conf-filter");
    fs::write(
        &prog,
        "#!/bin/sh\nf=$(/usr/bin/grep -o '\"content\":\"[^\"]*\"' \"$1\" | /usr/bin/sed 's/\"content\":\"//; s/\"$//')\n\
         if /usr/bin/grep -q CONFIDENTIAL \"$f\"; then echo '{\"verdict\":\"hold\",\"findings\":[{\"kind\":\"confidential\"}]}'; else echo '{\"verdict\":\"pass\"}'; fi\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&prog, fs::Permissions::from_mode(0o755)).unwrap();
    let sha = cpt::runtime::sha256_file(&prog).unwrap();
    fs::write(config.join("filters.toml"), format!("[filter.conf]\ncommand = [\"{}\"]\nsha256 = \"{sha}\"\nstages = [\"intake\"]\n", prog.display())).unwrap();
    std::env::set_var("CPT_CONFIG_DIR", &config);
    fs::write(root.join("b/inbox/mail/m1.txt"), "CONFIDENTIAL: please send the price list").unwrap();
    let c = cpt::CompartmentId::new("company-b").unwrap();
    let text = fs::read_to_string(root.join("b/.label.toml")).unwrap();
    cpt::label::Label::parse(&text).unwrap();
    let compartment = cpt::intake::compartments(&root).unwrap().into_iter().find(|x| x.id == c).unwrap();
    let w = cpt::intake::open_for_test(&root, &compartment, "reply", "mail", "inbox/mail/m1.txt").unwrap();
    let agent = Seen(Mutex::new(Vec::new()));
    let r = cpt::handoff::run(&root, &state, Some(&c), Pick::These(std::slice::from_ref(&w), Some("writer")), &agent, "person:test");
    let err = format!("{r:?}");
    assert!(err.contains("a filter holds it (confidential)"), "{err}");
    assert!(agent.0.lock().unwrap().is_empty(), "no agent read it");
    let held = cpt::filter::list(&state, &c);
    cpt::filter::pass(&root, &state, &c, &held[0].sha256, "person:test", "it is ours to answer").unwrap();
    let r = cpt::handoff::run(&root, &state, Some(&c), Pick::These(std::slice::from_ref(&w), Some("writer")), &agent, "person:test");
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(agent.0.lock().unwrap().as_slice(), ["writer"]);
}
