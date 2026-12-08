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
        let file = entry.path().join("console.panel.json");
        if !file.is_file() {
            continue;
        }
        let c = read_contribution(&file, &[]).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        assert_eq!(c.project, entry.file_name().to_string_lossy());
        seen += 1;
    }
    assert!(seen > 0, "no project panel contributions found");
}
