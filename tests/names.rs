//! The names a person gives cpt's things follow one rule (cpt_client::name), whatever
//! the thing: see docs/development-policy.md, "名前の規則".
use cpt::label::{CompartmentId, Label};

/// A check of a name.
type Check = fn(&str) -> bool;

/// Every check of a person's name, by the thing it names.
fn kinds() -> Vec<(&'static str, Check)> {
    vec![
        ("compartment", |s| CompartmentId::new(s).is_ok()),
        ("secret", |s| cpt::secrets::valid_name(s).is_ok()),
        // A good name gets as far as looking for the file (not there: not registered).
        (
            "extension",
            |s| !matches!(cpt::store::registered(std::path::Path::new("/nonexistent-cpt"), s), Err(e) if e.to_string().starts_with("invalid extension name")),
        ),
        ("loop", cpt::loops::name_ok),
        ("definition", cpt::defs::name_ok),
        ("process", cpt::process::name_ok),
        ("role", |s| Label::parse(&format!("compartment = \"a\"\n[role.{s}]\n")).is_ok()),
    ]
}

#[test]
fn every_kind_of_name_takes_the_same_names_and_refuses_the_same() {
    let longest = "a".repeat(63);
    let too_long = "a".repeat(64);
    for (kind, ok) in kinds() {
        for good in ["a", "company-b", "2026_terms", longest.as_str()] {
            assert!(ok(good), "{kind}: {good:?} is a name");
        }
        // Upper case (macOS, Windows and the Windows credential store do not tell it from
        // lower), a leading '-' or '_', a device name of Windows, a size past 63.
        for bad in ["", "Company", "-x", "_x", "con", "nul", "com1", too_long.as_str()] {
            assert!(!ok(bad), "{kind}: {bad:?} is not a name");
        }
    }
}

#[test]
fn a_name_within_another_is_joined_by_a_dot_only_where_that_is_meant() {
    assert!(cpt::process::name_ok("gh.checks"));
    assert!(!cpt::process::name_ok("gh..checks") && !cpt::process::name_ok(".checks") && !cpt::process::name_ok("gh.Checks"));
    assert!(!cpt::defs::name_ok("gh.checks") && CompartmentId::new("a.b").is_err());
}

#[test]
fn a_label_carries_no_control_character() {
    assert!(Label::parse("compartment = \"a\"\nallow = [\"github.com\", \"web\"]\n").is_ok());
    for bad in ["web\\u001b[2J", "we\\u0007b", "a b", "a\\nb", ""] {
        let text = format!("compartment = \"a\"\nallow = [\"{bad}\"]\n");
        assert!(Label::parse(&text).unwrap_err().contains("allow has an invalid name"), "{bad:?}");
    }
    assert!(Label::parse("compartment = \"a\\u0007\"\n").is_err());
}

#[test]
fn the_owner_of_a_policy_is_a_line_without_control_characters() {
    assert!(cpt::templates::render("autonomous", "経理 山田", "+09:00").is_ok());
    for bad in ["a\u{1b}[2J", "a\nb", "a\u{2028}b", "a\"b", "  "] {
        assert!(cpt::templates::render("autonomous", bad, "+09:00").is_err(), "{bad:?}");
    }
}
