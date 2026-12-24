use cpt_companion::bridge::{FusionEngine, MAX_WAV_EVENTS};
use cpt_companion::pack::{
    init_custom_pack, init_starter_pack, load_and_verify, rehash_pack, resolve_compartment_pack, CharacterKind, CharacterSummary, CustomPackSpec, RendererKind,
    StarterPreset,
};
use cpt_companion::panel::handle_panel_request;
use cpt_companion::server::{
    build_shared_state, handle, parse_desk_reply, read_http_request, read_http_request_from, validate_renderer_plugin_path, Request, Response, ServerConfig,
    SharedState,
};
use cpt_companion::settings::handle_check_settings;
use cpt_companion::state::{reduce_snapshot, Locale, SnapshotInput};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn schema_validator(file: &str) -> jsonschema::Validator {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas").join(file);
    let schema: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    jsonschema::validator_for(&schema).unwrap()
}

fn build_pcm16_wav(sample_rate: u32, samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

fn server_call(state: &SharedState, key: &str, method: &str, path: &str, extra_headers: &[(&str, &str)], body: &[u8]) -> Response {
    let mut headers: Vec<(String, String)> = extra_headers.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        headers.push(("Host".into(), "127.0.0.1:4567".into()));
    }
    let req = Request { method: method.into(), path: path.into(), headers, body: body.to_vec() };
    handle(&req, state, key, 4567)
}

#[test]
fn starter_packs_validate_against_schema_and_verify_integrity() {
    let dir = tempfile::tempdir().unwrap();
    let pack_validator = schema_validator("cpt.companion-pack-1.schema.json");

    for (preset, id) in [(StarterPreset::Fox, "fox-guide"), (StarterPreset::Owl, "owl-guide")] {
        let pdir = dir.path().join(id);
        let pack = init_starter_pack(&pdir, preset, id, CharacterKind::Animal).unwrap();
        let val = serde_json::to_value(&pack).unwrap();
        if let Err(err) = pack_validator.validate(&val) {
            panic!("starter pack {id} failed schema validation: {err}");
        }
        assert!(pdir.join("generate-prompts.json").is_file());
        let verified = load_and_verify(&pdir).unwrap();
        assert_eq!(verified.id, id);

        // mouth_open is a muzzle-only transparent overlay without eyes
        let mouth_svg = fs::read_to_string(pdir.join("mouth_open.svg")).unwrap();
        assert!(!mouth_svg.contains("cy=\"112\""), "mouth_open overlay must not duplicate eyes");
    }
}

#[test]
fn svg_active_content_is_rejected_and_rehash_updates_valid_sprites() {
    let dir = tempfile::tempdir().unwrap();
    let pdir = dir.path().join("fox");
    init_starter_pack(&pdir, StarterPreset::Fox, "fox-svg", CharacterKind::Animal).unwrap();

    for bad_svg in [
        r#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"></svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><foreignObject>x</foreignObject></svg>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="https://evil.example/x.png"/></svg>"#,
    ] {
        fs::write(pdir.join("neutral.svg"), bad_svg).unwrap();
        let err = rehash_pack(&pdir).unwrap_err();
        assert!(err.contains("forbidden"), "expected SVG safety rejection for {bad_svg}, got: {err}");
    }

    // Valid custom SVG passes rehash_pack and load_and_verify
    let clean_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"><circle cx="128" cy="128" r="80" fill="#2f6fed"/></svg>"##;
    fs::write(pdir.join("neutral.svg"), clean_svg).unwrap();
    let updated = rehash_pack(&pdir).unwrap();
    assert_eq!(updated.assets["neutral"].sha256, cpt_client::sha256_hex(clean_svg.as_bytes()));
    assert!(load_and_verify(&pdir).is_ok());
}

#[test]
fn tampered_asset_or_traversal_or_symlink_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let pdir = dir.path().join("fox");
    init_starter_pack(&pdir, StarterPreset::Fox, "fox-one", CharacterKind::Animal).unwrap();

    fs::write(pdir.join("neutral.svg"), "<svg/>").unwrap();
    let err = load_and_verify(&pdir).unwrap_err();
    assert!(err.contains("sha256 mismatch"), "unexpected err: {err}");

    let pdir2 = dir.path().join("fox2");
    init_starter_pack(&pdir2, StarterPreset::Fox, "fox-two", CharacterKind::Animal).unwrap();
    let mut manifest: Value = serde_json::from_str(&fs::read_to_string(pdir2.join("pack.json")).unwrap()).unwrap();
    manifest["assets"]["neutral"]["path"] = json!("../fox/neutral.svg");
    fs::write(pdir2.join("pack.json"), serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
    let err = load_and_verify(&pdir2).unwrap_err();
    assert!(err.contains("traversal") || err.contains("forbidden"), "unexpected err: {err}");

    #[cfg(unix)]
    {
        let pdir3 = dir.path().join("fox3");
        init_starter_pack(&pdir3, StarterPreset::Fox, "fox-three", CharacterKind::Animal).unwrap();
        let target = dir.path().join("outside.svg");
        fs::write(&target, "<svg/>").unwrap();
        let digest = cpt_client::sha256_file(&target).unwrap();
        let link = pdir3.join("neutral.svg");
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let mut m3: Value = serde_json::from_str(&fs::read_to_string(pdir3.join("pack.json")).unwrap()).unwrap();
        m3["assets"]["neutral"]["sha256"] = json!(digest);
        fs::write(pdir3.join("pack.json"), serde_json::to_string_pretty(&m3).unwrap()).unwrap();
        let err = load_and_verify(&pdir3).unwrap_err();
        assert!(err.contains("symlink"), "unexpected err: {err}");
    }
}

#[test]
fn human_copy_requires_consent_ref_and_ai_proxy_true() {
    let dir = tempfile::tempdir().unwrap();
    let pdir = dir.path().join("copy");
    fs::create_dir_all(&pdir).unwrap();
    let img = pdir.join("ref.png");
    fs::write(&img, b"fake-png-bytes").unwrap();
    let digest = cpt_client::sha256_file(&img).unwrap();

    let pack_validator = schema_validator("cpt.companion-pack-1.schema.json");

    let missing_consent = json!({
        "schema": "cpt.companion-pack/1",
        "id": "founder-copy",
        "kind": "human-copy",
        "renderer": "video-worker",
        "display_name": { "ja": "代表コピー", "en": "Founder Copy" },
        "disclosure": {
            "ai_proxy": true,
            "badge_text": { "ja": "AI コピー", "en": "AI Copy" }
        },
        "assets": {
            "reference": { "path": "ref.png", "sha256": digest }
        }
    });
    assert!(pack_validator.validate(&missing_consent).is_err());
    fs::write(pdir.join("pack.json"), serde_json::to_string_pretty(&missing_consent).unwrap()).unwrap();
    assert!(load_and_verify(&pdir).unwrap_err().contains("consent_ref"));

    let mut bad_proxy = missing_consent.clone();
    bad_proxy["disclosure"]["consent_ref"] = json!("consent-2026-01");
    bad_proxy["disclosure"]["ai_proxy"] = json!(false);
    assert!(pack_validator.validate(&bad_proxy).is_err());
    fs::write(pdir.join("pack.json"), serde_json::to_string_pretty(&bad_proxy).unwrap()).unwrap();
    assert!(load_and_verify(&pdir).unwrap_err().contains("ai_proxy"));

    let mut valid_copy = bad_proxy;
    valid_copy["disclosure"]["ai_proxy"] = json!(true);
    assert!(pack_validator.validate(&valid_copy).is_ok());
    fs::write(pdir.join("pack.json"), serde_json::to_string_pretty(&valid_copy).unwrap()).unwrap();
    let loaded = load_and_verify(&pdir).unwrap();
    assert_eq!(loaded.kind, CharacterKind::HumanCopy);
}

#[test]
fn state_reducer_isolates_compartments_sessions_and_hold_boundaries() {
    let state_validator = schema_validator("cpt.companion-state-1.schema.json");
    let pack = CharacterSummary::default_builtin();

    let queue_items = vec![json!({ "compartment": "company-b", "state": "open" })];
    // `ext:desk/company-a-extra/t1` must NOT hold `company-a`.
    let hold_items = vec![json!({ "scope": "compartment:company-b", "reason": "audit" }), json!({ "scope": "ext:desk/company-a-extra/t1", "reason": "other" })];
    let work_items = vec![json!({ "compartment": "company-b", "status": "delivered", "stands": "stuck" })];
    let session_items = vec![json!({ "compartment": "company-a", "status": "ended" }), json!({ "compartment": "company-c", "status": "running" })];

    let st_a = reduce_snapshot(&SnapshotInput {
        compartment: "company-a",
        locale: Locale::Ja,
        pack: &pack,
        queue_items: &queue_items,
        hold_items: &hold_items,
        work_items: &work_items,
        session_items: &session_items,
        desk_thinking: false,
        at_unix: 1_765_880_000,
    })
    .unwrap();
    assert_eq!(format!("{:?}", st_a.phase), "Idle");
    assert_eq!(st_a.counts.holds, 0);
    assert_eq!(st_a.counts.running_sessions, 0);
    if let Err(err) = state_validator.validate(&serde_json::to_value(&st_a).unwrap()) {
        panic!("st_a failed schema validation: {err}");
    }

    let st_b = reduce_snapshot(&SnapshotInput {
        compartment: "company-b",
        locale: Locale::En,
        pack: &pack,
        queue_items: &queue_items,
        hold_items: &hold_items,
        work_items: &work_items,
        session_items: &session_items,
        desk_thinking: false,
        at_unix: 1_765_880_000,
    })
    .unwrap();
    assert_eq!(format!("{:?}", st_b.phase), "Held");
    assert_eq!(st_b.counts.holds, 1);

    let st_c = reduce_snapshot(&SnapshotInput {
        compartment: "company-c",
        locale: Locale::En,
        pack: &pack,
        queue_items: &[],
        hold_items: &[],
        work_items: &[],
        session_items: &session_items,
        desk_thinking: false,
        at_unix: 1_765_880_000,
    })
    .unwrap();
    assert_eq!(format!("{:?}", st_c.phase), "Thinking");
    assert_eq!(st_c.counts.running_sessions, 1);

    // Exact `ext:desk/company-a/t1` holds `company-a`
    let st_a_held = reduce_snapshot(&SnapshotInput {
        compartment: "company-a",
        locale: Locale::Ja,
        pack: &pack,
        queue_items: &[],
        hold_items: &[json!({ "scope": "ext:desk/company-a/t1", "reason": "pause" })],
        work_items: &[],
        session_items: &[],
        desk_thinking: false,
        at_unix: 1_765_880_000,
    })
    .unwrap();
    assert_eq!(format!("{:?}", st_a_held.phase), "Held");
}

#[test]
fn bridge_fuses_voice_cues_ignores_malformed_and_enforces_holds() {
    let event_validator = schema_validator("cpt.companion-event-1.schema.json");
    let pack = CharacterSummary::default_builtin();

    let idle_a = reduce_snapshot(&SnapshotInput {
        compartment: "company-a",
        locale: Locale::Ja,
        pack: &pack,
        queue_items: &[],
        hold_items: &[],
        work_items: &[],
        session_items: &[],
        desk_thinking: false,
        at_unix: 1_765_880_000,
    })
    .unwrap();

    let mut engine = FusionEngine::new(idle_a);
    let snap_ev = engine.emit_snapshot(0);
    assert!(event_validator.validate(&serde_json::to_value(&snap_ev).unwrap()).is_ok());

    // Malformed unknown state at seq 1 must NOT poison sequence tracking
    assert!(engine
        .accept_voice_presentation(&json!({
            "schema": "cpt.voice-presentation/1",
            "seq": 1,
            "generation": 0,
            "pts_us": 10_000,
            "state": "unknown-state",
            "mouth": 100,
            "clock": "cpal"
        }))
        .is_none());

    // Valid speaking cue reusing seq 1 still succeeds
    let ev1 = engine
        .accept_voice_presentation(&json!({
            "schema": "cpt.voice-presentation/1",
            "seq": 1,
            "generation": 0,
            "pts_us": 20_000,
            "state": "speaking",
            "mouth": 640,
            "clock": "cpal"
        }))
        .unwrap();
    assert_eq!(ev1.mouth, 640);
    assert!(event_validator.validate(&serde_json::to_value(&ev1).unwrap()).is_ok());

    // Interruption advances generation and closes mouth
    let ev_int = engine
        .accept_voice_presentation(&json!({
            "schema": "cpt.voice-presentation/1",
            "seq": 2,
            "generation": 1,
            "pts_us": 40_000,
            "state": "interrupted",
            "mouth": 0,
            "clock": "cpal"
        }))
        .unwrap();
    assert_eq!(ev_int.mouth, 0);
    assert_eq!(ev_int.generation, 1);

    // Late speaking cue from old generation 0 is dropped
    assert!(engine
        .accept_voice_presentation(&json!({
            "schema": "cpt.voice-presentation/1",
            "seq": 3,
            "generation": 0,
            "pts_us": 60_000,
            "state": "speaking",
            "mouth": 900,
            "clock": "cpal"
        }))
        .is_none());

    // Activating hold forces mouth = 0 even if speaking cue arrives
    let held_a = reduce_snapshot(&SnapshotInput {
        compartment: "company-a",
        locale: Locale::Ja,
        pack: &pack,
        queue_items: &[],
        hold_items: &[json!({ "scope": "all", "reason": "stop" })],
        work_items: &[],
        session_items: &[],
        desk_thinking: false,
        at_unix: 1_765_880_010,
    })
    .unwrap();
    let ev_hold = engine.update_base(held_a, 80_000);
    assert_eq!(ev_hold.mouth, 0);

    let ev_suppressed = engine
        .accept_voice_presentation(&json!({
            "schema": "cpt.voice-presentation/1",
            "seq": 4,
            "generation": 1,
            "pts_us": 100_000,
            "state": "speaking",
            "mouth": 800,
            "clock": "cpal"
        }))
        .unwrap();
    assert_eq!(ev_suppressed.mouth, 0);
}

#[test]
fn wav_lipsync_produces_valid_events_and_enforces_frame_limit() {
    let event_validator = schema_validator("cpt.companion-event-1.schema.json");
    let pack = CharacterSummary::default_builtin();
    let idle = reduce_snapshot(&SnapshotInput {
        compartment: "acme",
        locale: Locale::En,
        pack: &pack,
        queue_items: &[],
        hold_items: &[],
        work_items: &[],
        session_items: &[],
        desk_thinking: false,
        at_unix: 1_765_880_000,
    })
    .unwrap();

    let mut pcm = Vec::new();
    pcm.extend(std::iter::repeat_n(16_384i16, 640));
    pcm.extend(std::iter::repeat_n(0i16, 640));
    pcm.extend(std::iter::repeat_n(8_192i16, 640));
    let wav = build_pcm16_wav(16_000, &pcm);

    let mut engine = FusionEngine::new(idle);
    let events = engine.wav_to_events(&wav, 40).unwrap();
    assert_eq!(events.len(), 4);
    assert!(events[0].mouth > 0);
    assert_eq!(events[1].mouth, 0);
    assert!(events[2].mouth > 0);
    assert_eq!(events[3].mouth, 0);
    for ev in &events {
        assert!(event_validator.validate(&serde_json::to_value(ev).unwrap()).is_ok());
    }

    // Exceeding MAX_WAV_EVENTS (e.g. > 15,000 * 10ms = 150s @ 16kHz -> 2,400,000 samples) is rejected cleanly
    let huge_pcm = vec![0i16; MAX_WAV_EVENTS * 160];
    let huge_wav = build_pcm16_wav(16_000, &huge_pcm);
    let err = engine.wav_to_events(&huge_wav, 10).unwrap_err();
    assert!(err.contains("frame limit"), "unexpected err: {err}");
}

#[test]
fn panel_renders_valid_a2ui_for_console_without_selection() {
    let pack = CharacterSummary::default_builtin();
    let req = json!({
        "schema": "cpt.panel-request/1",
        "panel": "companion",
        "filter": {},
        "options": {},
        "locale": "ja",
        "compartment": null
    });
    let panel = handle_panel_request(&req.to_string(), Some(&pack), None, None).unwrap();
    assert_eq!(panel["schema"], "cpt.panel/1");
    assert_eq!(panel["view"]["type"], "a2ui");
    let comps = panel["view"]["components"].as_array().unwrap();
    assert!(comps.iter().any(|c| c["type"] == "ui:talking-avatar"));

    let console_panel_schema = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../console/schemas/cpt.panel-1.schema.json");
    let schema: Value = serde_json::from_str(&fs::read_to_string(console_panel_schema).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    assert!(validator.validate(&panel).is_ok());
}

#[test]
fn server_enforces_auth_origin_toctou_safety_and_serves_interactive_apis() {
    let dir = tempfile::tempdir().unwrap();
    let pdir = dir.path().join("fox");
    let pack = init_starter_pack(&pdir, StarterPreset::Fox, "fox-srv", CharacterKind::Animal).unwrap();

    let state = build_shared_state(ServerConfig {
        compartment: "acme".into(),
        locale: Locale::Ja,
        pack: Some((pdir.clone(), pack)),
        packs_dir: None,
        default_pack: None,
        compartment_packs: BTreeMap::new(),
        cpt_exe: None,
        root: None,
        desk_exe: None,
        voice_stt: None,
        tts: None,
        renderer_plugin: None,
        offline: true,
        port: 0,
    })
    .unwrap();
    let key = "00112233445566778899aabbccddeeff0011223344556677";

    // Unauthenticated API request -> 401
    let r = server_call(&state, key, "GET", "/api/info", &[], &[]);
    assert_eq!(r.status, 401);

    // Foreign Origin -> 403
    let r = server_call(&state, key, "GET", "/api/info", &[("Origin", "https://evil.example"), ("X-Cpt-Companion", key)], &[]);
    assert_eq!(r.status, 403);

    // Wrong Host -> 403
    let r = server_call(&state, key, "GET", "/api/info", &[("Host", "evil.example"), ("X-Cpt-Companion", key)], &[]);
    assert_eq!(r.status, 403);

    // Shell assets load with CSP
    let r = server_call(&state, key, "GET", "/", &[], &[]);
    assert_eq!(r.status, 200);
    assert!(r.csp.contains("script-src 'self'"));
    assert!(String::from_utf8_lossy(&r.body).contains("cpt companion"));

    let r = server_call(&state, key, "GET", "/companion-client.mjs", &[], &[]);
    assert_eq!(r.status, 200);
    assert!(String::from_utf8_lossy(&r.body).contains("CompanionDriver"));

    // Authenticated /api/info and /api/pack/asset/neutral (with sandbox CSP)
    let r = server_call(&state, key, "GET", "/api/info", &[("X-Cpt-Companion", key)], &[]);
    assert_eq!(r.status, 200);
    let info: Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(info["compartment"], "acme");

    let r = server_call(&state, key, "GET", "/api/pack/asset/neutral", &[("X-Cpt-Companion", key)], &[]);
    assert_eq!(r.status, 200);
    assert_eq!(r.csp, "sandbox; default-src 'none'");
    assert!(String::from_utf8_lossy(&r.body).contains("<svg"));

    // Authenticated /api/demo-speak twice -> generation advances each utterance
    let r = server_call(&state, key, "POST", "/api/demo-speak", &[("X-Cpt-Companion", key)], b"{}");
    assert_eq!(r.status, 200);
    let demo1: Value = serde_json::from_slice(&r.body).unwrap();
    assert!(!demo1["wav_base64"].as_str().unwrap().is_empty());
    let evs1 = demo1["events"].as_array().unwrap();
    assert!(evs1.len() > 2);

    let r2 = server_call(&state, key, "POST", "/api/demo-speak", &[("X-Cpt-Companion", key)], b"{}");
    assert_eq!(r2.status, 200);
    let demo2: Value = serde_json::from_slice(&r2.body).unwrap();
    let evs2 = demo2["events"].as_array().unwrap();
    assert!(evs2[0]["generation"].as_u64().unwrap() > evs1[0]["generation"].as_u64().unwrap());

    // Unconfigured /api/voice -> 501
    let r_stt = server_call(&state, key, "POST", "/api/voice", &[("X-Cpt-Companion", key)], &build_pcm16_wav(16_000, &[0i16; 320]));
    assert_eq!(r_stt.status, 501);

    // Switch to built-in cpt-owl via POST /api/pack
    let r_pack = server_call(&state, key, "POST", "/api/pack", &[("X-Cpt-Companion", key)], br#"{"pack_id":"cpt-owl"}"#);
    assert_eq!(r_pack.status, 200);
    let sw_pack: Value = serde_json::from_slice(&r_pack.body).unwrap();
    assert_eq!(sw_pack["info"]["active_pack"], "cpt-owl");
    assert_eq!(sw_pack["state"]["character"]["id"], "cpt-owl");

    // Switch back to disk pack fox-srv and test disk tampering TOCTOU fail-closed
    let r_back = server_call(&state, key, "POST", "/api/pack", &[("X-Cpt-Companion", key)], br#"{"pack_id":"fox-srv"}"#);
    assert_eq!(r_back.status, 200);
    fs::write(pdir.join("neutral.svg"), "<svg><script>bad()</script></svg>").unwrap();
    let r = server_call(&state, key, "GET", "/api/pack/asset/neutral", &[("X-Cpt-Companion", key)], &[]);
    assert_eq!(r.status, 500);
}

#[cfg(unix)]
#[test]
fn server_supports_packs_dir_human_copy_stt_tts_and_hold_blocking() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let packs_dir = dir.path().join("packs");
    fs::create_dir_all(&packs_dir).unwrap();

    // Put a valid human-copy pack inside packs_dir
    let copy_dir = packs_dir.join("founder");
    fs::create_dir_all(&copy_dir).unwrap();
    let ref_img = copy_dir.join("ref.png");
    fs::write(&ref_img, b"fake-png-bytes").unwrap();
    let ref_sha = cpt_client::sha256_file(&ref_img).unwrap();
    fs::write(
        copy_dir.join("pack.json"),
        serde_json::to_string_pretty(&json!({
            "schema": "cpt.companion-pack/1",
            "id": "founder-copy",
            "kind": "human-copy",
            "renderer": "video-worker",
            "display_name": { "ja": "代表コピー", "en": "Founder Copy" },
            "disclosure": {
                "ai_proxy": true,
                "badge_text": { "ja": "AI コピー", "en": "AI Copy" },
                "consent_ref": "consent-2026-12"
            },
            "assets": {
                "reference": { "path": "ref.png", "sha256": ref_sha, "mime": "image/png" }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    // Mock STT script emitting cpt.voice-utterance/1
    let stt_script = dir.path().join("mock-stt.sh");
    fs::write(
        &stt_script,
        "#!/bin/sh\ncat >/dev/null\nprintf '{\"schema\":\"cpt.voice-utterance/1\",\"provider\":\"mock\",\"model\":\"m1\",\"language\":\"ja\",\"duration_ms\":500,\"pcm_sha256\":\"%064d\",\"text\":\"こんにちは世界\"}\\n' 0\n",
    )
    .unwrap();
    fs::set_permissions(&stt_script, fs::Permissions::from_mode(0o755)).unwrap();

    // Mock TTS script writing a valid 16 kHz PCM16 WAV on stdout
    let tts_wav = build_pcm16_wav(16_000, &[10_000i16; 640]);
    let tts_wav_path = dir.path().join("tts-out.wav");
    fs::write(&tts_wav_path, &tts_wav).unwrap();
    let tts_script = dir.path().join("mock-tts.sh");
    fs::write(&tts_script, format!("#!/bin/sh\ncat >/dev/null\ncat \"{}\"\n", tts_wav_path.display())).unwrap();
    fs::set_permissions(&tts_script, fs::Permissions::from_mode(0o755)).unwrap();

    let state = build_shared_state(ServerConfig {
        compartment: "acme".into(),
        locale: Locale::Ja,
        pack: None,
        packs_dir: Some(packs_dir),
        default_pack: None,
        compartment_packs: BTreeMap::new(),
        cpt_exe: None,
        root: None,
        desk_exe: None,
        voice_stt: Some((stt_script, vec![])),
        tts: Some((tts_script, vec![])),
        renderer_plugin: None,
        offline: true,
        port: 0,
    })
    .unwrap();
    let key = "00112233445566778899aabbccddeeff0011223344556677";

    // Discovered human-copy pack is listed in /api/info and switchable
    let r_info = server_call(&state, key, "GET", "/api/info", &[("X-Cpt-Companion", key)], &[]);
    assert_eq!(r_info.status, 200);
    let info: Value = serde_json::from_slice(&r_info.body).unwrap();
    assert_eq!(info["voice_stt_configured"], true);
    assert_eq!(info["tts_configured"], true);
    assert!(info["packs"].as_array().unwrap().iter().any(|p| p["id"] == "founder-copy"));

    let r_sw = server_call(&state, key, "POST", "/api/pack", &[("X-Cpt-Companion", key)], br#"{"pack_id":"founder-copy"}"#);
    assert_eq!(r_sw.status, 200);
    let sw: Value = serde_json::from_slice(&r_sw.body).unwrap();
    assert_eq!(sw["info"]["renderer"], "video-worker");
    assert_eq!(sw["info"]["consent_ref"], "consent-2026-12");

    // POST /api/voice transcribes via mock STT
    let r_v = server_call(&state, key, "POST", "/api/voice", &[("X-Cpt-Companion", key)], &build_pcm16_wav(16_000, &[100i16; 320]));
    assert_eq!(r_v.status, 200);
    let v_json: Value = serde_json::from_slice(&r_v.body).unwrap();
    assert_eq!(v_json["text"], "こんにちは世界");

    // POST /api/say synthesizes via mock TTS (events match mock WAV)
    let r_s = server_call(&state, key, "POST", "/api/say", &[("X-Cpt-Companion", key)], r#"{"text":"テスト"}"#.as_bytes());
    assert_eq!(r_s.status, 200);
    let s_json: Value = serde_json::from_slice(&r_s.body).unwrap();
    assert!(s_json.get("tts_warning").is_none(), "unexpected tts_warning: {s_json}");
    assert!(s_json["events"][0]["mouth"].as_u64().unwrap() > 0);

    // When compartment enters Held, /api/voice and /api/say are refused with 409
    let held_st = reduce_snapshot(&SnapshotInput {
        compartment: "acme",
        locale: Locale::Ja,
        pack: &CharacterSummary::default_builtin(),
        queue_items: &[],
        hold_items: &[json!({ "scope": "all", "reason": "stop" })],
        work_items: &[],
        session_items: &[],
        desk_thinking: false,
        at_unix: 1_765_880_000,
    })
    .unwrap();
    state.engine.lock().unwrap().update_base(held_st, 0);

    let r_v_held = server_call(&state, key, "POST", "/api/voice", &[("X-Cpt-Companion", key)], &build_pcm16_wav(16_000, &[100i16; 320]));
    assert_eq!(r_v_held.status, 409);
    let r_s_held = server_call(&state, key, "POST", "/api/say", &[("X-Cpt-Companion", key)], r#"{"text":"テスト"}"#.as_bytes());
    assert_eq!(r_s_held.status, 409);
}

#[test]
fn cli_subcommands_init_check_rehash_bridge_and_lipsync_run_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let bin = env!("CARGO_BIN_EXE_cpt-companion");
    let pack_dir = dir.path().join("owl");

    let out = Command::new(bin).args(["init-pack", pack_dir.to_str().unwrap(), "--preset", "owl", "--id", "owl-1"]).output().unwrap();
    assert!(out.status.success(), "init-pack failed: {}", String::from_utf8_lossy(&out.stderr));

    let out = Command::new(bin).args(["check-pack", pack_dir.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "check-pack failed: {}", String::from_utf8_lossy(&out.stderr));

    let out = Command::new(bin).args(["rehash-pack", pack_dir.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "rehash-pack failed: {}", String::from_utf8_lossy(&out.stderr));

    let wav_path = dir.path().join("tone.wav");
    fs::write(&wav_path, build_pcm16_wav(16_000, &[12_000i16; 640])).unwrap();
    let out = Command::new(bin)
        .args(["lipsync-wav", "--compartment", "acme", "--pack", pack_dir.to_str().unwrap(), "--wav", wav_path.to_str().unwrap(), "--offline"])
        .output()
        .unwrap();
    assert!(out.status.success(), "lipsync-wav failed: {}", String::from_utf8_lossy(&out.stderr));
    let lines: Vec<&str> = std::str::from_utf8(&out.stdout).unwrap().lines().collect();
    assert_eq!(lines.len(), 2);

    let mut child = Command::new(bin)
        .args(["bridge", "--compartment", "acme", "--pack", pack_dir.to_str().unwrap(), "--offline"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({
                "schema": "cpt.voice-presentation/1",
                "seq": 0,
                "generation": 0,
                "pts_us": 10_000,
                "state": "speaking",
                "mouth": 500,
                "clock": "worker"
            })
        )
        .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "bridge failed: {}", String::from_utf8_lossy(&out.stderr));
    let bridge_lines: Vec<Value> = std::str::from_utf8(&out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(bridge_lines.len(), 2);
    assert_eq!(bridge_lines[1]["mouth"], 500);

    let check_req = json!({
        "schema": "cpt.settings-check-request/1",
        "extension": "companion",
        "file": "ext/companion.toml",
        "settings": { "default_pack": "cpt-owl" }
    });
    let mut check_child = Command::new(bin).args(["check-settings"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    writeln!(check_child.stdin.as_mut().unwrap(), "{check_req}").unwrap();
    let check_out = check_child.wait_with_output().unwrap();
    assert!(check_out.status.success(), "check-settings failed: {}", String::from_utf8_lossy(&check_out.stderr));
    let check_resp: Value = serde_json::from_slice(&check_out.stdout).unwrap();
    assert_eq!(check_resp["schema"], "cpt.settings-check/1");
    assert_eq!(check_resp["ok"], true);
}

#[test]
fn console_form_and_panel_contributions_validate_against_console_schema() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let schema_path = manifest_dir.join("../console/schemas/cpt.console-project-panel-1.schema.json");
    let schema: Value = serde_json::from_str(&fs::read_to_string(&schema_path).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();

    for file in ["console.form.json", "console.panel.json"] {
        let p = manifest_dir.join(file);
        let doc: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(doc["schema"], "cpt.console-project-panel/1", "{file} schema mismatch");
        assert!(validator.is_valid(&doc), "{file} failed console-project-panel schema validation");
    }
}

#[test]
fn settings_check_validates_ext_companion_toml_and_rejects_bad_inputs() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let schema_path = manifest_dir.join("../console/schemas/cpt.settings-check-1.schema.json");
    let schema: Value = serde_json::from_str(&fs::read_to_string(&schema_path).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();

    let valid = handle_check_settings(
        r#"{"schema":"cpt.settings-check-request/1","extension":"companion","file":"ext/companion.toml","settings":{"default_pack":"cpt-fox","packs_dir":"/tmp/packs","compartments":{"acme":{"pack":"cpt-owl"}}}}"#,
    )
    .unwrap();
    assert!(validator.is_valid(&valid));
    assert_eq!(valid["ok"], true);
    assert!(valid["problems"].as_array().unwrap().is_empty());

    let bad_path = handle_check_settings(
        r#"{"schema":"cpt.settings-check-request/1","extension":"companion","file":"ext/companion.toml","settings":{"packs_dir":"../escape"}}"#,
    )
    .unwrap();
    assert!(validator.is_valid(&bad_path));
    assert_eq!(bad_path["ok"], false);
    assert!(!bad_path["problems"].as_array().unwrap().is_empty());

    let bad_comp = handle_check_settings(
        r#"{"schema":"cpt.settings-check-request/1","extension":"companion","file":"ext/companion.toml","settings":{"compartments":{"BAD_NAME":{"pack":"cpt-fox"}}}}"#,
    )
    .unwrap();
    assert!(validator.is_valid(&bad_comp));
    assert_eq!(bad_comp["ok"], false);

    let unknown_key =
        handle_check_settings(r#"{"schema":"cpt.settings-check-request/1","extension":"companion","file":"ext/companion.toml","settings":{"mystery":true}}"#)
            .unwrap();
    assert!(validator.is_valid(&unknown_key));
    assert_eq!(unknown_key["ok"], false);
}

#[test]
fn compartment_switch_auto_selects_configured_pack_and_advances_generation() {
    let mut comp_packs = BTreeMap::new();
    comp_packs.insert("company-a".into(), "cpt-fox".into());
    comp_packs.insert("company-b".into(), "cpt-owl".into());

    let state = build_shared_state(ServerConfig {
        compartment: "company-a".into(),
        locale: Locale::Ja,
        pack: None,
        packs_dir: None,
        default_pack: Some("cpt-fox".into()),
        compartment_packs: comp_packs,
        cpt_exe: None,
        root: None,
        desk_exe: None,
        voice_stt: None,
        tts: None,
        renderer_plugin: None,
        offline: true,
        port: 0,
    })
    .unwrap();
    let key = "00112233445566778899aabbccddeeff0011223344556677";

    let r0 = server_call(&state, key, "GET", "/api/info", &[("X-Cpt-Companion", key)], &[]);
    assert_eq!(r0.status, 200);
    let info0: Value = serde_json::from_slice(&r0.body).unwrap();
    assert_eq!(info0["active_pack"], "cpt-fox");

    let r_ev0 = server_call(&state, key, "GET", "/api/snapshot-event", &[("X-Cpt-Companion", key)], &[]);
    assert_eq!(r_ev0.status, 200);
    let ev0: Value = serde_json::from_slice(&r_ev0.body).unwrap();
    let gen0 = ev0["generation"].as_u64().unwrap();

    let r_sw = server_call(&state, key, "POST", "/api/compartment", &[("X-Cpt-Companion", key)], br#"{"compartment":"company-b"}"#);
    assert_eq!(r_sw.status, 200);
    let sw_body: Value = serde_json::from_slice(&r_sw.body).unwrap();
    assert_eq!(sw_body["info"]["compartment"], "company-b");
    assert_eq!(sw_body["info"]["active_pack"], "cpt-owl");
    assert_eq!(sw_body["state"]["character"]["id"], "cpt-owl");
    assert!(sw_body["event"]["generation"].as_u64().unwrap() > gen0);
}

#[cfg(unix)]
#[test]
fn desk_failure_emits_recovery_snapshot_and_sanitizes_child_env() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc::sync_channel;

    let dir = tempfile::tempdir().unwrap();
    let env_dump = dir.path().join("env.txt");
    let desk_script = dir.path().join("fail-desk.sh");
    fs::write(&desk_script, format!("#!/bin/sh\ncat >/dev/null\nenv > \"{}\"\necho 'desk error' >&2\nexit 1\n", env_dump.display())).unwrap();
    fs::set_permissions(&desk_script, fs::Permissions::from_mode(0o755)).unwrap();

    let state = build_shared_state(ServerConfig {
        compartment: "acme".into(),
        locale: Locale::Ja,
        pack: None,
        packs_dir: None,
        default_pack: None,
        compartment_packs: BTreeMap::new(),
        cpt_exe: Some(dir.path().join("cpt-unused")),
        root: Some(dir.path().to_path_buf()),
        desk_exe: Some(desk_script),
        voice_stt: None,
        tts: None,
        renderer_plugin: None,
        offline: true,
        port: 0,
    })
    .unwrap();
    let key = "00112233445566778899aabbccddeeff0011223344556677";

    let (tx, rx) = sync_channel(16);
    state.subscribers.lock().unwrap().push((1, tx));

    let r_fail = server_call(&state, key, "POST", "/api/say", &[("X-Cpt-Companion", key)], r#"{"text":"テスト"}"#.as_bytes());
    assert_eq!(r_fail.status, 500);

    // Subscriber must receive Thinking followed by an Idle recovery snapshot so UI does not stick in Thinking.
    let events: Vec<Value> = rx.try_iter().collect();
    assert!(events.len() >= 2, "expected Thinking + recovery snapshot, got {events:?}");
    assert_eq!(events[0]["phase"], "thinking");
    assert_eq!(events.last().unwrap()["phase"], "idle");

    // Child process environment must be stripped to cpt_client::kept_env() only (no CARGO_* leakage).
    let captured_env = fs::read_to_string(&env_dump).unwrap();
    assert!(!captured_env.lines().any(|line| line.starts_with("CARGO_")), "unexpected CARGO_* env leaked into child process:\n{captured_env}");
}

#[test]
fn parse_desk_reply_extracts_json_reply_and_report_and_handles_plain_text() {
    assert_eq!(parse_desk_reply(r#"{"compartment":"acme","reply":"了解しました"}"#.as_bytes()), "了解しました");
    assert_eq!(parse_desk_reply(r#"{"reply":"確認します","report":"問題ありませんでした"}"#.as_bytes()), "確認します\n\n問題ありませんでした");
    assert_eq!(parse_desk_reply(r#"{"reply":"同一","report":"同一"}"#.as_bytes()), "同一");
    assert_eq!(parse_desk_reply("  生テキスト応答  ".as_bytes()), "生テキスト応答");
}

#[cfg(unix)]
#[test]
fn desk_json_output_is_parsed_cleanly_in_say_and_sent_to_tts() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let tts_seen = dir.path().join("tts-input.txt");
    let desk_script = dir.path().join("mock-desk.sh");
    fs::write(&desk_script, "#!/bin/sh\nprintf '{\"compartment\":\"acme\",\"reply\":\"調査を開始します\",\"report\":\"完了しました\"}\\n'\n").unwrap();
    fs::set_permissions(&desk_script, fs::Permissions::from_mode(0o755)).unwrap();

    let wav_path = dir.path().join("reply.wav");
    fs::write(&wav_path, build_pcm16_wav(16_000, &[8_000i16; 640])).unwrap();
    let tts_script = dir.path().join("mock-tts.sh");
    fs::write(&tts_script, format!("#!/bin/sh\ncat > \"{}\"\ncat \"{}\"\n", tts_seen.display(), wav_path.display())).unwrap();
    fs::set_permissions(&tts_script, fs::Permissions::from_mode(0o755)).unwrap();

    let state = build_shared_state(ServerConfig {
        compartment: "acme".into(),
        locale: Locale::Ja,
        pack: None,
        packs_dir: None,
        default_pack: None,
        compartment_packs: BTreeMap::new(),
        cpt_exe: Some(dir.path().join("cpt-unused")),
        root: Some(dir.path().to_path_buf()),
        desk_exe: Some(desk_script),
        voice_stt: None,
        tts: Some((tts_script, vec![])),
        renderer_plugin: None,
        offline: true,
        port: 0,
    })
    .unwrap();
    let key = "00112233445566778899aabbccddeeff0011223344556677";

    let resp = server_call(&state, key, "POST", "/api/say", &[("X-Cpt-Companion", key)], br#"{"text":"status"}"#);
    assert_eq!(resp.status, 200);
    let body: Value = serde_json::from_slice(&resp.body).unwrap();
    assert_eq!(body["reply"], "調査を開始します\n\n完了しました");
    assert_eq!(fs::read_to_string(&tts_seen).unwrap(), "調査を開始します\n\n完了しました");
}

#[test]
fn starter_guide_and_custom_human_copy_and_vrm_packs_initialize_and_verify() {
    let dir = tempfile::tempdir().unwrap();
    let packs_root = dir.path().join("packs");

    let guide_dir = packs_root.join("guide");
    let guide_pack = init_starter_pack(&guide_dir, StarterPreset::Guide, "cpt-guide", CharacterKind::Stylized2d).unwrap();
    assert_eq!(guide_pack.id, "cpt-guide");
    assert_eq!(guide_pack.kind, CharacterKind::Stylized2d);
    assert!(guide_pack.assets.contains_key("mouth_open"));

    let portrait = dir.path().join("portrait.png");
    fs::write(&portrait, b"\x89PNG\r\n\x1a\nfake-png-bytes").unwrap();
    let copy_dir = packs_root.join("copy");
    assert!(init_custom_pack(
        &copy_dir,
        &CustomPackSpec {
            id: "ceo-copy",
            kind: CharacterKind::HumanCopy,
            renderer: None,
            image_path: Some(&portrait),
            vrm_path: None,
            consent_ref: None,
            name_ja: None,
            name_en: None,
        }
    )
    .is_err());

    let copy_pack = init_custom_pack(
        &copy_dir,
        &CustomPackSpec {
            id: "ceo-copy",
            kind: CharacterKind::HumanCopy,
            renderer: None,
            image_path: Some(&portrait),
            vrm_path: None,
            consent_ref: Some("consent-2026-01"),
            name_ja: Some("代表 (AI コピー)"),
            name_en: Some("Founder (AI Copy)"),
        },
    )
    .unwrap();
    assert_eq!(copy_pack.renderer, RendererKind::Sprite2d);
    assert_eq!(copy_pack.disclosure.consent_ref.as_deref(), Some("consent-2026-01"));
    assert!(copy_pack.assets.contains_key("reference"));
    load_and_verify(&copy_dir).unwrap();

    let vrm_src = dir.path().join("avatar.vrm");
    fs::write(&vrm_src, b"glTF\x02\x00\x00\x00").unwrap();
    let vrm_dir = packs_root.join("vrm");
    let vrm_pack = init_custom_pack(
        &vrm_dir,
        &CustomPackSpec {
            id: "haru-vrm",
            kind: CharacterKind::Vrm3d,
            renderer: None,
            image_path: None,
            vrm_path: Some(&vrm_src),
            consent_ref: None,
            name_ja: None,
            name_en: None,
        },
    )
    .unwrap();
    assert_eq!(vrm_pack.renderer, RendererKind::Vrm3d);
    assert!(vrm_pack.assets.contains_key("model"));
    load_and_verify(&vrm_dir).unwrap();

    let vid_dir = packs_root.join("vid");
    let vid_pack = init_custom_pack(
        &vid_dir,
        &CustomPackSpec {
            id: "avatar-vid",
            kind: CharacterKind::Stylized2d,
            renderer: Some(RendererKind::VideoWorker),
            image_path: Some(&portrait),
            vrm_path: None,
            consent_ref: None,
            name_ja: None,
            name_en: None,
        },
    )
    .unwrap();
    assert_eq!(vid_pack.renderer, RendererKind::VideoWorker);
    assert!(vid_pack.assets.contains_key("reference"));
    load_and_verify(&vid_dir).unwrap();
    let pack_validator = schema_validator("cpt.companion-pack-1.schema.json");
    assert!(pack_validator.is_valid(&serde_json::to_value(&vid_pack).unwrap()));

    let mut comp_map = BTreeMap::new();
    comp_map.insert("alpha".into(), "ceo-copy".into());
    comp_map.insert("beta".into(), "cpt-guide".into());
    assert_eq!(resolve_compartment_pack("alpha", Some("cpt-fox"), &comp_map, Some(&packs_root)).id, "ceo-copy");
    assert_eq!(resolve_compartment_pack("beta", Some("cpt-fox"), &comp_map, Some(&packs_root)).id, "cpt-guide");
    assert_eq!(resolve_compartment_pack("gamma", Some("cpt-owl"), &comp_map, Some(&packs_root)).id, "cpt-owl");

    // Verify CLI init-pack --preset guide
    let cli_guide = dir.path().join("cli-guide");
    let bin = env!("CARGO_BIN_EXE_cpt-companion");
    let out = Command::new(bin).args(["init-pack", cli_guide.to_str().unwrap(), "--preset", "guide"]).output().unwrap();
    assert!(out.status.success(), "init-pack --preset guide failed: {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn http_security_guards_block_cross_site_duplicate_content_length_and_transfer_encoding() {
    use std::io::BufReader;

    let state = build_shared_state(ServerConfig {
        compartment: "acme".into(),
        locale: Locale::Ja,
        pack: None,
        packs_dir: None,
        default_pack: None,
        compartment_packs: BTreeMap::new(),
        cpt_exe: None,
        root: None,
        desk_exe: None,
        voice_stt: None,
        tts: None,
        renderer_plugin: None,
        offline: true,
        port: 0,
    })
    .unwrap();
    let key = "00112233445566778899aabbccddeeff0011223344556677";

    let cross = server_call(&state, key, "GET", "/api/info", &[("Sec-Fetch-Site", "cross-site"), ("X-Cpt-Companion", key)], &[]);
    assert_eq!(cross.status, 403);

    let same = server_call(&state, key, "GET", "/api/info", &[("Sec-Fetch-Site", "same-origin"), ("X-Cpt-Companion", key)], &[]);
    assert_eq!(same.status, 200);

    let dup_cl = b"POST /api/say HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nContent-Length: 2\r\nContent-Length: 4\r\n\r\n{}";
    let err_dup = read_http_request_from(&mut BufReader::new(dup_cl.as_slice())).err().unwrap();
    assert_eq!(err_dup.0, 400);

    let chunked = b"POST /api/say HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
    let err_te = read_http_request_from(&mut BufReader::new(chunked.as_slice())).err().unwrap();
    assert_eq!(err_te.0, 400);
}

#[test]
fn builtin_renderers_and_optional_renderer_plugin_are_served_safely() {
    let dir = tempfile::tempdir().unwrap();
    let key = "00112233445566778899aabbccddeeff0011223344556677";

    let no_plugin_state = build_shared_state(ServerConfig {
        compartment: "acme".into(),
        locale: Locale::Ja,
        pack: None,
        packs_dir: None,
        default_pack: None,
        compartment_packs: BTreeMap::new(),
        cpt_exe: None,
        root: None,
        desk_exe: None,
        voice_stt: None,
        tts: None,
        renderer_plugin: None,
        offline: true,
        port: 0,
    })
    .unwrap();

    let r_builtin = server_call(&no_plugin_state, key, "GET", "/renderers.mjs", &[], &[]);
    assert_eq!(r_builtin.status, 200);
    assert!(std::str::from_utf8(&r_builtin.body).unwrap().contains("registerBuiltinRenderers"));

    let r_missing = server_call(&no_plugin_state, key, "GET", "/renderer-plugin.mjs", &[("X-Cpt-Companion", key)], &[]);
    assert_eq!(r_missing.status, 404);

    let plugin_path = dir.path().join("custom.mjs");
    fs::write(&plugin_path, "window.CptCompanionRenderers.register('vrm-3d', {});").unwrap();
    validate_renderer_plugin_path(&plugin_path).unwrap();

    let bad_ext = dir.path().join("custom.txt");
    fs::write(&bad_ext, "nope").unwrap();
    assert!(validate_renderer_plugin_path(&bad_ext).is_err());

    let with_plugin = build_shared_state(ServerConfig {
        compartment: "acme".into(),
        locale: Locale::Ja,
        pack: None,
        packs_dir: None,
        default_pack: None,
        compartment_packs: BTreeMap::new(),
        cpt_exe: None,
        root: None,
        desk_exe: None,
        voice_stt: None,
        tts: None,
        renderer_plugin: Some(plugin_path.clone()),
        offline: true,
        port: 0,
    })
    .unwrap();
    let r_plug = server_call(&with_plugin, key, "GET", "/renderer-plugin.mjs", &[("X-Cpt-Companion", key)], &[]);
    assert_eq!(r_plug.status, 200);
    assert!(std::str::from_utf8(&r_plug.body).unwrap().contains("window.CptCompanionRenderers"));

    let info_with: Value = serde_json::from_slice(&server_call(&with_plugin, key, "GET", "/api/info", &[("X-Cpt-Companion", key)], &[]).body).unwrap();
    assert_eq!(info_with["renderer_plugin_configured"], true);

    let ok_cfg = handle_check_settings(&format!(
        "{{\"schema\":\"cpt.settings-check-request/1\",\"extension\":\"companion\",\"file\":\"ext/companion.toml\",\"settings\":{{\"renderer_plugin\":\"{}\"}}}}",
        plugin_path.display()
    ))
    .unwrap();
    assert_eq!(ok_cfg["ok"], true);

    let bad_cfg = handle_check_settings(
        r#"{"schema":"cpt.settings-check-request/1","extension":"companion","file":"ext/companion.toml","settings":{"renderer_plugin":"/tmp/not-a-script.py"}}"#,
    )
    .unwrap();
    assert_eq!(bad_cfg["ok"], false);
}

#[cfg(unix)]
#[test]
fn failed_compartment_switch_rolls_back_active_pack() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(cpt_client::layout::ROOT_FILE), "").unwrap();
    let cpt_mock = dir.path().join("cpt");
    fs::write(
        &cpt_mock,
        r#"#!/bin/sh
case "$1 $2" in
  "label show") echo '{"schema":"cpt.labels/1","items":[{"compartment":"company-a"}]}' ;;
  "queue list") echo '{"schema":"cpt.queue/1","items":[]}' ;;
  "hold list") echo '{"schema":"cpt.holds/1","items":[]}' ;;
  "work list") echo '{"schema":"cpt.work-list/2","items":[]}' ;;
  "sessions ") echo '{"schema":"cpt.sessions/1","items":[]}' ;;
  *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&cpt_mock, fs::Permissions::from_mode(0o755)).unwrap();

    let mut comp_packs = BTreeMap::new();
    comp_packs.insert("company-a".into(), "cpt-fox".into());
    comp_packs.insert("company-b".into(), "cpt-owl".into());

    let state = build_shared_state(ServerConfig {
        compartment: "company-a".into(),
        locale: Locale::Ja,
        pack: None,
        packs_dir: None,
        default_pack: Some("cpt-fox".into()),
        compartment_packs: comp_packs,
        cpt_exe: Some(cpt_mock),
        root: Some(dir.path().to_path_buf()),
        desk_exe: None,
        voice_stt: None,
        tts: None,
        renderer_plugin: None,
        offline: false,
        port: 0,
    })
    .unwrap();
    let key = "00112233445566778899aabbccddeeff0011223344556677";

    // Switching to unlabeled `company-b` fails refresh and must roll back `active_pack` to `cpt-fox`.
    let r_fail = server_call(&state, key, "POST", "/api/compartment", &[("X-Cpt-Companion", key)], br#"{"compartment":"company-b"}"#);
    assert_eq!(r_fail.status, 400);
    let info: Value = serde_json::from_slice(&server_call(&state, key, "GET", "/api/info", &[("X-Cpt-Companion", key)], &[]).body).unwrap();
    assert_eq!(info["active_pack"], "cpt-fox");
}

#[test]
fn renderer_asset_requirements_enforce_vrm_model_and_video_reference() {
    let dir = tempfile::tempdir().unwrap();
    let pack_validator = schema_validator("cpt.companion-pack-1.schema.json");

    let img_path = dir.path().join("face.png");
    let img_bytes = b"\x89PNG\r\n\x1a\npngdata";
    fs::write(&img_path, img_bytes).unwrap();
    let img_sha = cpt_client::sha256_file(&img_path).unwrap();

    // vrm-3d without `model` asset must fail both Rust verifier and JSON schema
    let bad_vrm_dir = dir.path().join("bad-vrm");
    fs::create_dir_all(&bad_vrm_dir).unwrap();
    fs::write(bad_vrm_dir.join("face.png"), img_bytes).unwrap();
    let bad_vrm_manifest = json!({
        "schema": "cpt.companion-pack/1",
        "id": "bad-vrm",
        "kind": "vrm-3d",
        "renderer": "vrm-3d",
        "display_name": { "ja": "不正VRM", "en": "Bad VRM" },
        "disclosure": { "ai_proxy": true, "badge_text": { "ja": "AI", "en": "AI" } },
        "assets": { "neutral": { "path": "face.png", "sha256": img_sha } }
    });
    fs::write(bad_vrm_dir.join("pack.json"), serde_json::to_string_pretty(&bad_vrm_manifest).unwrap()).unwrap();
    assert!(load_and_verify(&bad_vrm_dir).is_err());
    assert!(!pack_validator.is_valid(&bad_vrm_manifest));

    // video-worker without `reference` or `neutral` must also fail both
    let bad_vid_dir = dir.path().join("bad-vid");
    fs::create_dir_all(&bad_vid_dir).unwrap();
    fs::write(bad_vid_dir.join("blink.png"), img_bytes).unwrap();
    let bad_vid_manifest = json!({
        "schema": "cpt.companion-pack/1",
        "id": "bad-vid",
        "kind": "stylized-2d",
        "renderer": "video-worker",
        "display_name": { "ja": "不正動画", "en": "Bad Video" },
        "disclosure": { "ai_proxy": true, "badge_text": { "ja": "AI", "en": "AI" } },
        "assets": { "blink": { "path": "blink.png", "sha256": img_sha } }
    });
    fs::write(bad_vid_dir.join("pack.json"), serde_json::to_string_pretty(&bad_vid_manifest).unwrap()).unwrap();
    assert!(load_and_verify(&bad_vid_dir).is_err());
    assert!(!pack_validator.is_valid(&bad_vid_manifest));
}

#[cfg(unix)]
#[test]
fn concurrent_turn_guard_returns_429_for_say_and_voice() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::Ordering;

    let dir = tempfile::tempdir().unwrap();
    let stt = dir.path().join("stt.sh");
    fs::write(&stt, "#!/bin/sh\necho '{}'\n").unwrap();
    fs::set_permissions(&stt, fs::Permissions::from_mode(0o755)).unwrap();

    let state = build_shared_state(ServerConfig {
        compartment: "acme".into(),
        locale: Locale::Ja,
        pack: None,
        packs_dir: None,
        default_pack: None,
        compartment_packs: BTreeMap::new(),
        cpt_exe: None,
        root: None,
        desk_exe: None,
        voice_stt: Some((stt, vec![])),
        tts: None,
        renderer_plugin: None,
        offline: true,
        port: 0,
    })
    .unwrap();
    let key = "00112233445566778899aabbccddeeff0011223344556677";

    state.turn_busy.store(true, Ordering::SeqCst);
    let r_say = server_call(&state, key, "POST", "/api/say", &[("X-Cpt-Companion", key)], br#"{"text":"hi"}"#);
    assert_eq!(r_say.status, 429);

    let wav = build_pcm16_wav(16_000, &[0i16; 320]);
    let r_voice = server_call(&state, key, "POST", "/api/voice", &[("X-Cpt-Companion", key)], &wav);
    assert_eq!(r_voice.status, 429);

    state.turn_busy.store(false, Ordering::SeqCst);
    let r_ok = server_call(&state, key, "POST", "/api/say", &[("X-Cpt-Companion", key)], br#"{"text":"hi"}"#);
    assert_eq!(r_ok.status, 200);
}

#[cfg(unix)]
#[test]
fn doctor_subcommand_checks_tree_settings_and_packs() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(cpt_client::layout::ROOT_FILE), "").unwrap();
    let packs_dir = dir.path().join("packs");
    init_starter_pack(&packs_dir.join("fox"), StarterPreset::Fox, "custom-fox", CharacterKind::Animal).unwrap();

    let cpt_mock = dir.path().join("cpt");
    let mode_file = dir.path().join("mode.txt");
    fs::write(&mode_file, "ok").unwrap();
    fs::write(
        &cpt_mock,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"settings\" ] && [ \"$2\" = \"companion\" ]; then\n  mode=$(cat \"{}\")\n  if [ \"$mode\" = \"ok\" ]; then\n    printf '{{\"schema\":\"cpt.settings/1\",\"ext\":\"companion\",\"settings\":{{\"packs_dir\":\"{}\"}}}}\\n'\n  elif [ \"$mode\" = \"typo\" ]; then\n    printf '{{\"schema\":\"cpt.settings/1\",\"ext\":\"companion\",\"settings\":{{\"packs_dir\":\"{}\",\"default_pack\":\"nonexistent-pack\"}}}}\\n'\n  else\n    printf '{{\"schema\":\"cpt.settings/1\",\"ext\":\"companion\",\"settings\":{{\"packs_dir\":\"../relative-bad\"}}}}\\n'\n  fi\n  exit 0\nfi\nexit 1\n",
            mode_file.display(),
            packs_dir.display(),
            packs_dir.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&cpt_mock, fs::Permissions::from_mode(0o755)).unwrap();

    let bin = env!("CARGO_BIN_EXE_cpt-companion");
    let out = Command::new(bin).args(["doctor", "--cpt", cpt_mock.to_str().unwrap(), "--root", dir.path().to_str().unwrap(), "--json"]).output().unwrap();
    assert!(out.status.success(), "doctor ok failed: stderr={}\nstdout={}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["ok"], true);
    assert!(doc["packs_ok"].as_array().unwrap().iter().any(|p| p == "custom-fox"));

    fs::write(&mode_file, "typo").unwrap();
    let typo_out = Command::new(bin).args(["doctor", "--cpt", cpt_mock.to_str().unwrap(), "--root", dir.path().to_str().unwrap(), "--json"]).output().unwrap();
    assert!(!typo_out.status.success());
    let typo_doc: Value = serde_json::from_slice(&typo_out.stdout).unwrap();
    assert_eq!(typo_doc["ok"], false);
    assert!(typo_doc["issues"].as_array().unwrap().iter().any(|i| i.as_str().unwrap_or("").contains("nonexistent-pack")));

    fs::write(&mode_file, "bad").unwrap();
    let bad_out = Command::new(bin).args(["doctor", "--cpt", cpt_mock.to_str().unwrap(), "--root", dir.path().to_str().unwrap(), "--json"]).output().unwrap();
    assert!(!bad_out.status.success());
    let bad_doc: Value = serde_json::from_slice(&bad_out.stdout).unwrap();
    assert_eq!(bad_doc["ok"], false);
}

#[test]
fn reload_packs_endpoint_picks_up_newly_added_pack_live() {
    let dir = tempfile::tempdir().unwrap();
    let packs_dir = dir.path().join("packs");
    fs::create_dir_all(&packs_dir).unwrap();

    let state = build_shared_state(ServerConfig {
        compartment: "acme".into(),
        locale: Locale::Ja,
        pack: None,
        packs_dir: Some(packs_dir.clone()),
        default_pack: None,
        compartment_packs: BTreeMap::new(),
        cpt_exe: None,
        root: None,
        desk_exe: None,
        voice_stt: None,
        tts: None,
        renderer_plugin: None,
        offline: true,
        port: 0,
    })
    .unwrap();
    let key = "00112233445566778899aabbccddeeff0011223344556677";

    // Add a new pack while the server is running
    init_starter_pack(&packs_dir.join("new-owl"), StarterPreset::Owl, "live-owl", CharacterKind::Animal).unwrap();

    let r_reload = server_call(&state, key, "POST", "/api/packs/reload", &[("X-Cpt-Companion", key)], b"{}");
    assert_eq!(r_reload.status, 200);
    let body: Value = serde_json::from_slice(&r_reload.body).unwrap();
    assert!(body["info"]["packs"].as_array().unwrap().iter().any(|p| p["id"] == "live-owl"));
}

#[cfg(unix)]
#[test]
fn live_say_refreshes_compartment_state_immediately_after_desk_creates_hold() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(cpt_client::layout::ROOT_FILE), "").unwrap();
    let hold_flag = dir.path().join("hold-active.txt");

    let cpt_mock = dir.path().join("cpt");
    fs::write(
        &cpt_mock,
        format!(
            "#!/bin/sh\ncase \"$1 $2\" in\n  \"label show\") echo '{{\"schema\":\"cpt.labels/1\",\"items\":[{{\"compartment\":\"acme\"}}]}}' ;;\n  \"queue list\") echo '{{\"schema\":\"cpt.queue/1\",\"items\":[]}}' ;;\n  \"hold list\") if [ -f \"{}\" ]; then echo '{{\"schema\":\"cpt.holds/1\",\"items\":[{{\"scope\":\"compartment:acme\"}}]}}'; else echo '{{\"schema\":\"cpt.holds/1\",\"items\":[]}}'; fi ;;\n  \"work list\") echo '{{\"schema\":\"cpt.work-list/2\",\"items\":[]}}' ;;\n  \"sessions \") echo '{{\"schema\":\"cpt.sessions/1\",\"items\":[]}}' ;;\n  *) exit 1 ;;\nesac\n",
            hold_flag.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&cpt_mock, fs::Permissions::from_mode(0o755)).unwrap();

    let desk_mock = dir.path().join("desk");
    fs::write(&desk_mock, format!("#!/bin/sh\ntouch \"{}\"\nprintf '{{\"reply\":\"保留に移行しました\"}}\\n'\n", hold_flag.display())).unwrap();
    fs::set_permissions(&desk_mock, fs::Permissions::from_mode(0o755)).unwrap();

    let state = build_shared_state(ServerConfig {
        compartment: "acme".into(),
        locale: Locale::Ja,
        pack: None,
        packs_dir: None,
        default_pack: None,
        compartment_packs: BTreeMap::new(),
        cpt_exe: Some(cpt_mock),
        root: Some(dir.path().to_path_buf()),
        desk_exe: Some(desk_mock),
        voice_stt: None,
        tts: None,
        renderer_plugin: None,
        offline: false,
        port: 0,
    })
    .unwrap();
    let key = "00112233445566778899aabbccddeeff0011223344556677";

    let resp = server_call(&state, key, "POST", "/api/say", &[("X-Cpt-Companion", key)], br#"{"text":"hold now"}"#);
    assert_eq!(resp.status, 200);
    let body: Value = serde_json::from_slice(&resp.body).unwrap();
    assert_eq!(body["reply"], "保留に移行しました");
    let events = body["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["phase"], "held");
    assert_eq!(events[0]["mouth"], 0);
}

/// The checks come before the body: a request that is not let in is answered on its
/// headers, and the body it announces is neither waited for nor given room.
#[test]
fn a_request_that_is_not_let_in_sends_no_body() {
    use std::net::{TcpListener, TcpStream};
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let ask = |head: String, body: &'static [u8]| {
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client.write_all(head.as_bytes()).unwrap();
        client.write_all(body).unwrap();
        let (mut served, _) = listener.accept().unwrap();
        served.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        let seen = std::cell::Cell::new(false);
        let permitted = |req: &Request| {
            seen.set(true);
            assert!(req.body.is_empty(), "the check sees the headers only");
            if req.header("x-cpt-companion") == Some("k") {
                Ok(())
            } else {
                Err(Response { status: 401, content_type: "text/plain", body: Vec::new(), csp: "" })
            }
        };
        let started = std::time::Instant::now();
        let read = read_http_request(&mut served, &permitted);
        assert!(seen.get() && started.elapsed() < std::time::Duration::from_secs(4), "the body was waited for");
        drop(client);
        read.map(|r| (r.method, r.body)).map_err(|r| r.status)
    };
    let head = |extra: &str, len: usize| format!("POST /api/say HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}Content-Length: {len}\r\n\r\n");
    // No key: refused at once, though the megabyte it announces never comes.
    assert_eq!(ask(head("", 1 << 20), b"").unwrap_err(), 401);
    assert_eq!(ask(head("X-Cpt-Companion: k\r\n", 2), b"{}").unwrap(), ("POST".to_owned(), b"{}".to_vec()));
    // Let in, and longer than its path may be.
    assert_eq!(ask(head("X-Cpt-Companion: k\r\n", 64 << 20), b"").unwrap_err(), 413);
    // A GET carries no body.
    let get = format!("GET /api/info HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Cpt-Companion: k\r\nContent-Length: 2\r\n\r\n");
    assert_eq!(ask(get, b"{}").unwrap_err(), 413);
}
