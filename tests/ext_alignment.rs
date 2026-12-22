use cpt::ext;

#[test]
fn check_includes_judges_and_loops_and_distinguishes_unsupported_pins() {
    let d = tempfile::tempdir().unwrap();
    let config = d.path();
    #[cfg(unix)]
    let prog = std::path::PathBuf::from("/bin/sh");
    #[cfg(not(unix))]
    let prog = std::env::current_exe().unwrap();
    let hash = cpt::runtime::sha256_file(&prog).unwrap();
    let path = prog.display();
    std::fs::write(config.join("gate.toml"), format!("command=['{path}']\n")).unwrap();
    for (pin, n) in [(&hash, 0), (&"0".repeat(64), 2)] {
        std::fs::write(config.join("judges.toml"), format!("[judge.review]\ncommand=['{path}']\nsha256='{pin}'\n")).unwrap();
        std::fs::write(config.join("loops.toml"),format!("[loop.tick]\ncompartment='demo'\nprogram='{path}'\nevery='5m'\nsha256='{pin}'\n[loop.free]\ncompartment='demo'\nprogram='{path}'\nevery='5m'\n")).unwrap();
        let (bad, warn) = ext::check(config).unwrap();
        assert_eq!(bad.len(), n, "{bad:?}");
        assert!(warn.iter().any(|s| s.contains("gate") && s.contains("unsupported")), "{warn:?}");
        assert!(warn.iter().any(|s| s.contains("free") && s.contains("not pinned")));
    }
}

fn contracts_match(doc: &str) -> bool {
    let section = |key: &str| doc.split_once(&format!("<!-- {key} -->")).unwrap().1.split_once(&format!("<!-- /{key} -->")).unwrap().0;
    let mut actual: Vec<_> = section("governed").split('`').skip(1).step_by(2).collect();
    let mut expected = ext::GOVERNED.to_vec();
    actual.sort();
    expected.sort();
    let mut kinds = Vec::new();
    for row in section("points").trim().lines().skip(2) {
        let mut cells = row.split('|').skip(1);
        let names = cells.next().unwrap();
        let class = cells.next().unwrap().trim().split('（').next().unwrap();
        for name in names.split('`').skip(1).step_by(2) {
            kinds.push((name, class.to_owned()));
        }
    }
    let mut catalog: Vec<_> = ext::POINTS.iter().map(|p| (p.kind, format!("{:?}", p.class).to_lowercase())).collect();
    kinds.sort();
    catalog.sort();
    actual == expected && kinds == catalog
}

#[test]
fn handbook_inventory_is_exact() {
    let doc = include_str!("../docs/extending.md");
    assert!(contracts_match(doc));
    for (from, to) in [
        ("`proof-solvers.toml`、`generation-extensions/`", "`generation-extensions/`"),
        ("| `kit-index` |", "| `kit` |"),
        ("| `adapter` `driver` |", "| `adapter` `driver` `extra` |"),
    ] {
        assert!(!contracts_match(&doc.replace(from, to)));
    }
}
