use super::*;
use crate::origin::Source;

fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    let root = base.join("tree");
    let state = base.join("state");
    std::fs::create_dir_all(root.join("alpha")).unwrap();
    std::fs::create_dir_all(root.join("beta")).unwrap();
    std::fs::write(root.join(crate::ROOT_FILE), "").unwrap();
    std::fs::write(
        root.join("alpha/.label.toml"),
        "compartment = \"alpha\"\nallow = [\"agy\", \"local-llm\"]\n\n[role.reader]\nllms = [\"agy\"]\nwrite = []\nshell = false\n\n[role.local]\nllms = [\"local-llm\"]\n",
    )
    .unwrap();
    std::fs::write(root.join("beta/.label.toml"), "compartment = \"beta\"\nallow = [\"local-llm\"]\n").unwrap();
    (d, root, state)
}

#[test]
fn grant_verify_list_and_revoke_round_trip() {
    let (_d, root, state) = setup();
    let alpha = CompartmentId::new("alpha").unwrap();
    let (g, token) = grant(&root, &state, &alpha, "agy", Some("reader"), Mode::Both, 2, "person:test").unwrap();
    assert!(g.id.starts_with("e-"));
    assert_eq!(g.compartment, alpha);
    assert_eq!(g.destination, "agy");
    assert_eq!(g.role.as_deref(), Some("reader"));
    assert_eq!(g.mode, Mode::Both);

    // Plaintext secret is never written to disk.
    let secret = token.split_once('.').unwrap().1;
    let stored = std::fs::read_to_string(path(&state, &g.id)).unwrap();
    assert!(!stored.contains(secret));

    let verified = verify(&state, &token).unwrap();
    assert_eq!(verified.id, g.id);
    assert!(verify(&state, &format!("{}.deadbeef", g.id)).is_err());
    assert!(verify(&state, "bad-token").is_err());
    assert_eq!(list(&state).len(), 1);

    assert!(revoke(Some(&root), &state, &g.id, "person:test").unwrap());
    assert!(verify(&state, &token).is_err());
    assert!(list(&state).is_empty());
    assert!(!revoke(Some(&root), &state, &g.id, "person:test").unwrap());
}

#[test]
fn grant_validates_inputs_and_expiry() {
    let (_d, root, state) = setup();
    let alpha = CompartmentId::new("alpha").unwrap();
    assert!(grant(&root, &state, &alpha, "agy", None, Mode::Both, 0, "person:t").is_err());
    assert!(grant(&root, &state, &alpha, "agy", None, Mode::Both, MAX_HOURS + 1, "person:t").is_err());
    assert!(grant(&root, &state, &alpha, "bad dest", None, Mode::Both, 1, "person:t").is_err());
    assert!(grant(&root, &state, &alpha, ":agy", None, Mode::Both, 1, "person:t").is_err());
    assert!(grant(&root, &state, &alpha, "agy", Some("read-only:alpha:reader"), Mode::Both, 1, "person:t").is_err());
    assert!(grant(&root, &state, &alpha, "agy", Some("missing"), Mode::Both, 1, "person:t").is_err());

    // Expired grant is rejected and cleaned up by list.
    let (g, token) = grant(&root, &state, &alpha, "agy", None, Mode::Tools, 1, "person:t").unwrap();
    let p = path(&state, &g.id);
    let mut expired: Grant = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    expired.expires = now().saturating_sub(1);
    std::fs::write(&p, serde_json::to_string(&expired).unwrap()).unwrap();
    assert!(verify(&state, &token).is_err());
    assert!(list(&state).is_empty());
}

#[test]
fn destination_role_and_origin_checks() {
    let (_d, root, _state) = setup();
    let alpha = crate::label::read(&root.join("alpha")).unwrap();
    let beta = crate::label::read(&root.join("beta")).unwrap();
    let empty = Origin::new();

    assert!(check_destination(&root, &alpha, None, "agy", &empty).is_ok());
    assert!(check_destination(&root, &alpha, Some("reader"), "agy", &empty).is_ok());
    assert!(check_destination(&root, &alpha, Some("local"), "agy", &empty).is_err());
    assert!(check_destination(&root, &beta, None, "agy", &empty).is_err());

    let mut from_beta = Origin::new();
    from_beta.insert(Source { owner: CompartmentId::new("beta").unwrap(), agreement: "nda".into() });
    let err = check_destination(&root, &alpha, None, "agy", &from_beta).unwrap_err();
    assert!(err.contains("beta"), "{err}");
    assert!(check_destination(&root, &alpha, None, "local-llm", &from_beta).is_ok());
}

#[test]
fn revoke_matching_filters_by_compartment_and_all() {
    let (_d, root, state) = setup();
    let alpha = CompartmentId::new("alpha").unwrap();
    let beta = CompartmentId::new("beta").unwrap();
    let (ga1, _) = grant(&root, &state, &alpha, "agy", None, Mode::Both, 1, "person:t").unwrap();
    let (ga2, _) = grant(&root, &state, &alpha, "local-llm", None, Mode::Tools, 1, "person:t").unwrap();
    let (gb, _) = grant(&root, &state, &beta, "local-llm", None, Mode::Delegate, 1, "person:t").unwrap();

    let mut removed_alpha = revoke_matching(Some(&root), &state, Some(&alpha), "person:t").unwrap();
    removed_alpha.sort();
    let mut expected_alpha = vec![ga1.id, ga2.id];
    expected_alpha.sort();
    assert_eq!(removed_alpha, expected_alpha);

    let left = list(&state);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, gb.id);

    let removed_all = revoke_matching(Some(&root), &state, None, "person:t").unwrap();
    assert_eq!(removed_all, vec![gb.id]);
    assert!(list(&state).is_empty());
}

#[test]
fn valid_destination_accepts_names_and_rejects_bad_chars() {
    assert!(valid_destination("agy"));
    assert!(valid_destination("claude-ai:google-drive"));
    assert!(valid_destination("llm_v2.example"));
    assert!(!valid_destination(""));
    assert!(!valid_destination(":agy"));
    assert!(!valid_destination("agy:"));
    assert!(!valid_destination("a b"));
    assert!(!valid_destination("a/b"));
    assert!(!valid_destination(&"a".repeat(129)));
}

#[test]
fn token_file_is_private_and_cleaned_on_revoke_and_expiry() {
    let (_d, root, state) = setup();
    let alpha = CompartmentId::new("alpha").unwrap();
    let (g, token) = grant(&root, &state, &alpha, "agy", None, Mode::Both, 1, "person:t").unwrap();
    let tp = write_token_file(&state, &g.id, &token).unwrap();
    assert!(tp.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&tp).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(revoke(Some(&root), &state, &g.id, "person:t").unwrap());
    assert!(!tp.exists());

    // Expired grant cleanup also removes matching token file.
    let (g2, token2) = grant(&root, &state, &alpha, "agy", None, Mode::Tools, 1, "person:t").unwrap();
    let tp2 = write_token_file(&state, &g2.id, &token2).unwrap();
    let p2 = path(&state, &g2.id);
    let mut expired: Grant = serde_json::from_str(&std::fs::read_to_string(&p2).unwrap()).unwrap();
    expired.expires = now().saturating_sub(1);
    std::fs::write(&p2, serde_json::to_string(&expired).unwrap()).unwrap();
    assert!(list(&state).is_empty());
    assert!(!tp2.exists());
}

#[test]
fn validate_grant_checks_without_creating_state() {
    let (_d, root, state) = setup();
    let alpha = CompartmentId::new("alpha").unwrap();
    let missing = CompartmentId::new("missing").unwrap();
    assert!(validate_grant(&root, &alpha, "agy", Some("reader"), 2).is_ok());
    assert!(validate_grant(&root, &missing, "agy", None, 2).is_err());
    assert!(validate_grant(&root, &alpha, "agy", Some("nope"), 2).is_err());
    assert!(validate_grant(&root, &alpha, "agy", None, 0).is_err());
    assert!(list(&state).is_empty());
}

#[test]
fn keyring_file_backend_round_trips_and_cleans_on_revoke_and_expiry() {
    let (_d, root, state) = setup();
    let prev = std::env::var_os("CPT_SECRET_BACKEND");
    std::env::set_var("CPT_SECRET_BACKEND", "file");
    let alpha = CompartmentId::new("alpha").unwrap();
    let (g, token) = grant(&root, &state, &alpha, "agy", None, Mode::Both, 1, "person:t").unwrap();
    assert_eq!(write_token_keyring(&state, &g.id, &token).unwrap(), g.id);
    assert_eq!(read_token_keyring(&state, &g.id).unwrap().as_deref(), Some(token.as_str()));
    assert!(revoke(Some(&root), &state, &g.id, "person:t").unwrap());
    assert!(read_token_keyring(&state, &g.id).unwrap().is_none());

    let (g2, token2) = grant(&root, &state, &alpha, "agy", None, Mode::Tools, 1, "person:t").unwrap();
    write_token_keyring(&state, &g2.id, &token2).unwrap();
    let p2 = path(&state, &g2.id);
    let mut expired: Grant = serde_json::from_str(&std::fs::read_to_string(&p2).unwrap()).unwrap();
    expired.expires = now().saturating_sub(1);
    std::fs::write(&p2, serde_json::to_string(&expired).unwrap()).unwrap();
    assert!(list(&state).is_empty());
    assert!(read_token_keyring(&state, &g2.id).unwrap().is_none());
    match prev {
        Some(v) => std::env::set_var("CPT_SECRET_BACKEND", v),
        None => std::env::remove_var("CPT_SECRET_BACKEND"),
    }
}

#[test]
fn named_token_collision_preserves_the_winning_grant() {
    use crate::external_setup_plan::{execute, prepare, GrantSetupRequest};
    let (dir, root, state) = setup();
    let path = dir.path().join("named");
    let request = GrantSetupRequest {
        compartment: "alpha".into(),
        destination: "agy".into(),
        role: None,
        mode: Mode::Both,
        profile: Profile::Full,
        hours: 1,
        minutes: Some(5),
        token_file: Some(path.clone()),
        client: None,
        server_name: "cpt".into(),
        token_storage: TokenStorage::GrantFile,
        install_skill: false,
        force: false,
    };
    let first = prepare(request.clone(), &root, &state, None).unwrap();
    let second = prepare(request, &root, &state, None).unwrap();
    execute(&first, "person:test", None).unwrap();
    let original = std::fs::read(&path).unwrap();
    assert!(execute(&second, "person:test", None).is_err());
    assert!(std::fs::read(&path).unwrap() == original);
    assert_eq!(list(&state).len(), 1);
}
