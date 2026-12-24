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
        let items = ext::installed(config).unwrap();
        for (id, status) in [("gate", "unsupported"), ("free", "unpinned"), ("tick", "pinned"), ("review", "pinned")] {
            assert_eq!(items.iter().find(|i| i["id"] == id).unwrap()["pin_status"], status);
        }
        let (bad, warn) = ext::check(config).unwrap();
        assert_eq!(bad.len(), n, "{bad:?}");
        assert!(warn.iter().any(|s| s.contains("gate") && s.contains("unsupported")), "{warn:?}");
        assert!(warn.iter().any(|s| s.contains("free") && s.contains("not pinned") && s.contains("loops.toml")));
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

#[path = "support/tree.rs"]
mod tree;

#[test]
fn direct_command_cannot_claim_a_driver_pin() {
    let t = tree::Tree::new();
    let path = t.config.join("connections.toml");
    let engine = "[demo]\nkind='engine'\nverb='read'\nexts=['pdf']\ncommand=['local-reader','{in}']\n";
    std::fs::write(&path, format!("{engine}driver_sha256='{}'\n", "a".repeat(64))).unwrap();
    for op in ["check", "list"] {
        let out = t.cpt("").args(["ext", op]).output().unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("remove driver_sha256"), "{out:?}");
    }
    std::fs::write(&path, engine).unwrap();
    let out = t.cpt("").args(["ext", "list"]).output().unwrap();
    assert!(out.status.success());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let entry = report["items"].as_array().unwrap().iter().find(|i| i["id"] == "demo").unwrap();
    assert_eq!(entry["pinned"], false);
    assert_eq!(entry["pin_status"], "unsupported");
}

#[test]
fn driver_check_requires_the_pinned_bytes_and_a_valid_module() {
    let config = tempfile::tempdir().unwrap();
    let file = config.path().join("driver.wasm");
    std::fs::write(&file, b"invalid").unwrap();
    let pin = cpt::runtime::sha256_file(&file).unwrap();
    std::fs::write(
        config.path().join("connections.toml"),
        format!("[sample]\nkind='engine'\nverb='listen'\nexts=['m4a']\ndriver='driver.wasm'\ndriver_sha256='{pin}'\n"),
    )
    .unwrap();
    let items = ext::installed(config.path()).unwrap();
    for id in ["sample", "sample/driver"] {
        let entry = items.iter().find(|entry| entry["id"] == id).unwrap();
        assert_eq!(entry["pin_status"], "pinned");
        assert_eq!(entry["sha256"], pin);
    }
    assert!(ext::check(config.path()).unwrap().0[0].contains("no WebAssembly module"));
    std::fs::write(&file, b"changed").unwrap();
    assert!(ext::check(config.path()).unwrap().0[0].contains("sha256"));
}

/// `cpt ext list` shows the kinds the operator's files declare: processes, kits and proof
/// solvers too.
#[test]
fn processes_kits_and_proof_solvers_are_listed() {
    let d = tempfile::tempdir().unwrap();
    let config = d.path();
    std::fs::create_dir_all(config.join("processes")).unwrap();
    std::fs::write(config.join("processes/review.toml"), "schema = \"cpt.process/1\"\n").unwrap();
    std::fs::create_dir_all(config.join("kits/minutes")).unwrap();
    std::fs::write(config.join("kits/minutes/kit.toml"), "schema = \"cpt.kit/1\"\nname = \"minutes\"\nversion = 3\n").unwrap();
    #[cfg(unix)]
    let solver = "/bin/sh";
    #[cfg(not(unix))]
    let solver = "C:/solver.exe";
    std::fs::write(config.join("proof-solvers.toml"), format!("[solvers.mine]\ncommand = ['{solver}']\nprotocol = 'smtlib2-stdio'\n")).unwrap();
    let items = ext::installed(config).unwrap();
    let of = |kind: &str| items.iter().find(|i| i["kind"] == kind).unwrap_or_else(|| panic!("no {kind} in {items:?}")).clone();
    assert_eq!((of("process")["id"].as_str(), of("process")["class"].as_str()), (Some("review.toml"), Some("narrow")));
    assert_eq!(
        (of("kit")["id"].as_str(), of("kit")["version"].as_u64(), of("kit")["file"].as_str()),
        (Some("minutes"), Some(3), Some("kits/minutes/kit.toml"))
    );
    assert_eq!((of("proof-solver")["id"].as_str(), of("proof-solver")["pin_status"].as_str()), (Some("mine"), Some("unsupported")));
    let (wrong, unpinned) = ext::check(config).unwrap();
    assert!(wrong.is_empty(), "{wrong:?}");
    assert!(unpinned.iter().any(|u| u.contains("proof-solver 'mine'")), "{unpinned:?}");
    // Every kind of the catalogue that is listed is one of the catalogue.
    for i in &items {
        assert!(ext::POINTS.iter().any(|p| p.kind == i["kind"]), "{i}");
    }
}
