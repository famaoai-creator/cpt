//! Project panel contributions kept beside the projects are valid contributions.

use cpt_console::project_panel::read_contribution;
use std::path::Path;

#[test]
fn checked_in_project_panels_are_valid_contributions() {
    let projects = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut seen = 0;
    for entry in std::fs::read_dir(projects).unwrap().flatten() {
        if !entry.file_type().unwrap().is_dir() {
            continue;
        }
        // A panel, and a settings form (console.form.json), each a contribution.
        for name in ["console.panel.json", "console.form.json"] {
            let file = entry.path().join(name);
            if !file.is_file() {
                continue;
            }
            let c = read_contribution(&file, &[]).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            assert_eq!(c.project, entry.file_name().to_string_lossy());
            assert_eq!(c.place().0, if name == "console.form.json" { "form" } else { "panel" }, "{}", file.display());
            seen += 1;
        }
    }
    assert!(seen > 0, "no project panel contributions found");
}

#[test]
fn the_media_form_sets_its_keys_and_leaves_the_grants_and_the_scopes_as_they_were() {
    use cpt_console::project_panel::Body;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../playground/console.form.json");
    let Body::Form(form) = read_contribution(&path, &[]).unwrap().body else { panic!("a form") };
    assert_eq!(form.file, "ext/media.toml");
    let text = "# mine\nsegment_seconds = 300\n\n[cpt]\nscopes = [\"company-a\"]\n\n[[grants]]\nevent = \"e1\"\nfrom = 1\nuntil = 2\n";
    let v = serde_json::json!({ "segment_seconds": 120, "tracks": "split", "screen": { "apps": ["us.zoom.xos"], "interval_seconds": 30 } });
    let out = cpt_console::form::apply(&form, text, &v).unwrap();
    let t: toml::Table = toml::from_str(&out).unwrap();
    assert_eq!(t["segment_seconds"].as_integer(), Some(120));
    assert_eq!(t["tracks"].as_str(), Some("split"));
    assert_eq!(t["screen"]["apps"][0].as_str(), Some("us.zoom.xos"));
    assert_eq!(t["cpt"]["scopes"][0].as_str(), Some("company-a"), "{out}");
    assert_eq!(t["grants"][0]["event"].as_str(), Some("e1"), "{out}");
    assert!(out.starts_with("# mine"), "{out}");
    // Out of the range cpt takes: refused here, before cpt is asked.
    assert!(cpt_console::form::apply(&form, text, &serde_json::json!({ "segment_seconds": 900 })).is_err());
    assert!(cpt_console::form::apply(&form, text, &serde_json::json!({ "tracks": "mono" })).is_err());
}
