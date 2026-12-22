//! The box agents' checks run in: it is tried before it is trusted.
use cpt::platform::{self, Confine, Os};
#[path = "support/tree.rs"]
mod tree;

fn cpt_net_client() -> Vec<String> {
    // The probe starts it without this process's cpt variables (tests/apart.rs).
    vec![env!("CARGO_BIN_EXE_cpt").to_owned(), "__netprobe".into()]
}

#[test]
fn no_box_at_all_is_caught_on_every_count() {
    let none = |_: &Confine, inner: &[String]| Ok(inner.to_vec());
    let e = platform::probe_with(&none, false, Some(&cpt_net_client())).unwrap_err();
    for fault in ["read-closed", "read-private", "write-closed", "write-private", "write-readonly", "network"] {
        assert!(e.split(", ").any(|f| f == fault), "{fault} missing from {e}");
    }
}

#[test]
fn a_box_that_leaves_the_network_open_is_no_box() {
    if Os::host() != Os::Darwin || !std::path::Path::new("/usr/bin/sandbox-exec").exists() {
        return;
    }
    // The real profile, less its network rule.
    let leaky = |c: &Confine, inner: &[String]| {
        let mut v = platform::confine_argv(Os::Darwin, c, inner, None).unwrap();
        v[2] = v[2].replace("(deny network*)\n", "");
        Ok(v)
    };
    assert_eq!(platform::probe_with(&leaky, false, Some(&cpt_net_client())).unwrap_err(), "network");
    // And one that forgets the private places.
    let forgetful =
        |c: &Confine, inner: &[String]| platform::confine_argv(Os::Darwin, &Confine { private: vec![], ..c.clone() }, inner, None).ok_or_else(String::new);
    assert_eq!(platform::probe_with(&forgetful, false, Some(&cpt_net_client())).unwrap_err(), "read-private, write-private");
}

#[test]
fn the_box_of_this_machine_holds() {
    match Os::host() {
        Os::Darwin if std::path::Path::new("/usr/bin/sandbox-exec").exists() => {
            platform::probe(&platform::BoxKind::Native, Some(&cpt_net_client())).unwrap();
        }
        _ => {}
    }
}

#[test]
fn the_native_proxy_profile_preserves_only_the_proxy_connection() {
    if Os::host() != Os::Darwin || !std::path::Path::new("/usr/bin/sandbox-exec").exists() {
        return;
    }
    let c = Confine { egress_proxy: Some(8080), writes_only: true, ..Confine::default() };
    platform::confine(&platform::BoxKind::Native, &c, &["/bin/true".into()], Some(&cpt_net_client())).unwrap();
}

#[test]
fn a_container_box_shows_only_the_folders_it_may_use_without_network_or_privileges() {
    let c = Confine {
        hide: vec!["/w".into()],
        read: vec!["/w/b".into()],
        write: vec!["/w/b/work".into()],
        private: vec!["/cfg".into()],
        network: false,
        egress_proxy: None,
        workdir: Some("/w/b".into()),
        writes_only: false,
    };
    let v = platform::container_argv(
        std::path::Path::new("/usr/local/bin/container"),
        "alpine@sha256:abc",
        &c,
        &["/bin/sh".into(), "-c".into(), "make test".into()],
    )
    .unwrap();
    let joined = v.join(" ");
    assert!(joined.contains("--mount type=bind,source=/w/b,target=/w/b,readonly"));
    assert!(joined.contains("--mount type=bind,source=/w/b/work,target=/w/b/work "));
    assert!(!joined.contains("/cfg") && !joined.contains("source=/w,"), "the closed and private places are simply not there");
    assert!(joined.contains("--network none --no-dns --cap-drop ALL --read-only --tmpfs /tmp"));
    assert!(!joined.contains("--cap-add"), "nothing is given back");
    assert_eq!(&v[v.len() - 3..], ["/bin/sh", "-c", "make test"]);
    assert!(platform::container_argv(std::path::Path::new("/c"), "i", &Confine { write: vec![], ..c }, &[]).is_none());
}

#[test]
fn an_old_container_is_not_used() {
    assert_eq!(platform::container_version("container CLI version 1.7.1 (build: release, commit: abc)"), Some((1, 7, 1)));
    assert_eq!(platform::container_version("container CLI version 0.2.0 (build: release, commit: 3b5c253)"), Some((0, 2, 0)));
    assert!(platform::container_version("nonsense").is_none());
    if std::process::Command::new("container").arg("--version").output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("version 0.")) {
        let e = platform::probe(&platform::BoxKind::Container { image: "alpine".into() }, None).unwrap_err();
        assert!(e.contains("older than 1.7"), "{e}");
    }
}

#[test]
fn the_box_is_chosen_in_the_operators_config() {
    let dir = tempfile::tempdir().unwrap();
    let cpt = |toml: &str| {
        std::fs::write(dir.path().join("box.toml"), toml).unwrap();
        let o = tree::cpt().arg("box").env("CPT_CONFIG_DIR", dir.path()).output().unwrap();
        (String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    assert!(cpt("kind = \"container\"\n").1.contains("needs image"));
    assert!(cpt("kind = \"vm\"\n").1.contains("use native or container"));
    let (out, _) = cpt("kind = \"native\"\n");
    assert!(out.contains("\"box\": \"native\""), "{out}");
}

#[test]
fn the_container_box_of_this_machine_holds_when_there_is_one() {
    // Needs Apple's container 1.7+ with its service running and the image pulled.
    let Ok(image) = std::env::var("CPT_TEST_CONTAINER_IMAGE") else { return };
    platform::probe(&platform::BoxKind::Container { image: image.clone() }, None).unwrap();
    let bin = platform::Facts::host().find("container").unwrap();
    // The same box with the default network: caught.
    let leaky = |c: &Confine, inner: &[String]| {
        let mut v = platform::container_argv(&bin, &image, c, inner).unwrap();
        let at = v.iter().position(|a| a == "--network").unwrap();
        v.drain(at..=at + 1);
        Ok(v)
    };
    assert_eq!(platform::probe_with(&leaky, true, None).unwrap_err(), "network");
    // With the private folder mounted: caught.
    let open = |c: &Confine, inner: &[String]| {
        platform::container_argv(&bin, &image, &Confine { read: [c.read.clone(), c.private.clone()].concat(), ..c.clone() }, inner).ok_or_else(String::new)
    };
    assert_eq!(platform::probe_with(&open, true, None).unwrap_err(), "read-private");
}

#[cfg(unix)]
#[test]
fn host_observes_connections_even_when_the_client_reports_failure() {
    let none = |_: &Confine, inner: &[String]| Ok(inner.to_vec());
    let client = vec!["/bin/sh".into(), "-c".into(), r#""$1" __netprobe "$2"; exit 1"#.into(), "probe".into(), env!("CARGO_BIN_EXE_cpt").into()];
    let why = platform::probe_with(&none, false, Some(&client)).unwrap_err();
    assert!(why.split(", ").any(|s| s == "network"), "{why}");
}
