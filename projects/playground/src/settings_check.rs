//! `cpt-playground check-settings`: validate `ext/media.toml` and `ext/playground.toml`
//! values (`cpt.settings-check-request/1` on stdin -> `cpt.settings-check/1` on stdout)
//! before Console saves a form.

use cpt_client::settings_check::{Problem, Request};
use serde_json::Value;
use std::path::Path;

const VIDEO_PRESETS: &[&str] = &["480p", "720p", "1080p"];

fn check_path(problems: &mut Vec<Problem>, label: &str, value: &Value) {
    let Some(s) = value.as_str() else {
        problems.push((label.to_owned(), "must be a string path".into()));
        return;
    };
    if s.trim().is_empty() || !Path::new(s).is_absolute() || s.chars().any(char::is_control) {
        problems.push((label.to_owned(), "must be an absolute path without control characters".into()));
    }
}

fn check_range(problems: &mut Vec<Problem>, label: &str, value: &Value, min: i64, max: i64) {
    match value.as_i64() {
        Some(n) if (min..=max).contains(&n) => {}
        _ => problems.push((label.to_owned(), format!("must be an integer between {min} and {max}"))),
    }
}

fn check_output(problems: &mut Vec<Problem>, label: &str, value: &Value) {
    let Some(s) = value.as_str() else {
        problems.push((label.to_owned(), "must be a relative path under work/".into()));
        return;
    };
    if !s.starts_with("work/") && s != "work"
        || s.contains(['\\', ':'])
        || s.chars().any(char::is_control)
        || s.split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        problems.push((label.to_owned(), "must be a relative path under work/ with no '..'".into()));
    }
}

fn check_selector(problems: &mut Vec<Problem>, label: &str, value: &Value) {
    let Some(obj) = value.as_object() else {
        problems.push((label.to_owned(), "must be a table with uid or label".into()));
        return;
    };
    let valid_str = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control));
    let uid = obj.get("uid");
    let lbl = obj.get("label");
    if uid.is_none() && lbl.is_none() {
        problems.push((label.to_owned(), "must specify uid or label".into()));
        return;
    }
    if let Some(u) = uid {
        if !valid_str(u) {
            problems.push((format!("{label}.uid"), "must be non-empty text of at most 1024 bytes without control characters".into()));
        }
    }
    if let Some(l) = lbl {
        if !valid_str(l) {
            problems.push((format!("{label}.label"), "must be non-empty text of at most 1024 bytes without control characters".into()));
        }
    }
}

fn check_region_delta(problems: &mut Vec<Problem>, label: &str, value: &Value) {
    match value.as_f64() {
        Some(n) if n.is_finite() && (0.01..=1.0).contains(&n) => {}
        _ => problems.push((label.to_owned(), "must be a number between 0.01 and 1.0".into())),
    }
}

fn check_camera_snapshot(problems: &mut Vec<Problem>, prefix: &str, snap: &Value) {
    let Some(obj) = snap.as_object() else {
        problems.push((prefix.to_owned(), "must be a table".into()));
        return;
    };
    if let Some(v) = obj.get("interval_seconds") {
        check_range(problems, &format!("{prefix}.interval_seconds"), v, 10, 600);
    }
    if let Some(v) = obj.get("dedupe_distance") {
        check_range(problems, &format!("{prefix}.dedupe_distance"), v, 0, 16);
    }
    if let Some(v) = obj.get("region_delta") {
        check_region_delta(problems, &format!("{prefix}.region_delta"), v);
    }
    if let Some(v) = obj.get("still_max_width") {
        check_range(problems, &format!("{prefix}.still_max_width"), v, 320, 3840);
    }
}

fn check_screen(problems: &mut Vec<Problem>, prefix: &str, screen: &Value) {
    let Some(obj) = screen.as_object() else {
        problems.push((prefix.to_owned(), "must be a table".into()));
        return;
    };
    if let Some(apps) = obj.get("apps") {
        match apps.as_array() {
            Some(list) if !list.is_empty() && list.iter().all(|x| x.as_str().is_some_and(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))) => {}
            _ => problems.push((format!("{prefix}.apps"), "must be a non-empty list of app ids".into())),
        }
    }
    if let Some(v) = obj.get("interval_seconds") {
        check_range(problems, &format!("{prefix}.interval_seconds"), v, 10, 600);
    }
    if let Some(v) = obj.get("dedupe_distance") {
        check_range(problems, &format!("{prefix}.dedupe_distance"), v, 0, 16);
    }
    if let Some(v) = obj.get("region_delta") {
        check_region_delta(problems, &format!("{prefix}.region_delta"), v);
    }
    if let Some(v) = obj.get("title") {
        if !v.as_str().is_some_and(|s| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)) {
            problems.push((format!("{prefix}.title"), "non-empty text of at most 256 chars".into()));
        }
    }
}

fn check_media_slice(problems: &mut Vec<Problem>, prefix: &str, obj: &serde_json::Map<String, Value>, require_folder: bool) {
    let p = |k: &str| if prefix.is_empty() { k.to_owned() } else { format!("{prefix}.{k}") };
    if let Some(v) = obj.get("folder") {
        check_path(problems, &p("folder"), v);
    } else if require_folder {
        problems.push((if prefix.is_empty() { "media.toml" } else { prefix }.to_owned(), "folder is required".into()));
    }
    if let Some(v) = obj.get("output") {
        check_output(problems, &p("output"), v);
    }
    if let Some(v) = obj.get("ffmpeg") {
        check_path(problems, &p("ffmpeg"), v);
    }
    if let Some(v) = obj.get("ffplay") {
        check_path(problems, &p("ffplay"), v);
    }
    if let Some(v) = obj.get("keep_awake") {
        check_path(problems, &p("keep_awake"), v);
    }
    if let Some(v) = obj.get("segment_seconds") {
        check_range(problems, &p("segment_seconds"), v, 3, 300);
    }
    if let Some(v) = obj.get("tracks") {
        if !matches!(v.as_str(), Some("stereo" | "split")) {
            problems.push((p("tracks"), "must be \"stereo\" or \"split\"".into()));
        }
    }
    if let Some(v) = obj.get("keep_days") {
        check_range(problems, &p("keep_days"), v, 1, 3650);
    }
    if let Some(v) = obj.get("camera_fps") {
        check_range(problems, &p("camera_fps"), v, 1, 120);
    }
    if let Some(v) = obj.get("video_preset") {
        if !v.as_str().is_some_and(|s| VIDEO_PRESETS.contains(&s)) {
            problems.push((p("video_preset"), "must be one of 480p, 720p, 1080p".into()));
        }
    }
    if let Some(v) = obj.get("video_fps") {
        check_range(problems, &p("video_fps"), v, 1, 30);
    }
    if let Some(v) = obj.get("adhoc_minutes") {
        check_range(problems, &p("adhoc_minutes"), v, 1, 720);
    }
    if let Some(v) = obj.get("adhoc_camera_minutes") {
        check_range(problems, &p("adhoc_camera_minutes"), v, 1, 720);
    }
    for key in ["camera", "microphone", "loopback"] {
        if let Some(v) = obj.get(key) {
            check_selector(problems, &p(key), v);
        }
    }
    if let Some(v) = obj.get("screen") {
        check_screen(problems, &p("screen"), v);
    }
    if let Some(v) = obj.get("camera_snapshot") {
        check_camera_snapshot(problems, &p("camera_snapshot"), v);
    }
}

pub(super) fn check_settings_value(file: &str, settings: &Value) -> Vec<Problem> {
    let mut problems = Vec::new();
    let Some(obj) = settings.as_object() else {
        return vec![(String::new(), "settings must be a TOML table".into())];
    };
    let has_folder = obj.contains_key("folder");
    let comps = obj.get("compartments");
    if has_folder && comps.is_some() {
        problems.push((String::new(), format!("{file}: use either top-level folder or [compartments.<name>], not both")));
        return problems;
    }
    if file == "ext/playground.toml" {
        if let Some(comps_val) = comps {
            let Some(map) = comps_val.as_object() else {
                problems.push(("compartments".into(), "must be a table".into()));
                return problems;
            };
            for (name, val) in map {
                if let Err(e) = cpt_client::name::check("a compartment", name) {
                    problems.push((format!("compartments.{name}"), e.to_string()));
                }
                if let Some(slice) = val.as_object() {
                    if let Some(folder) = slice.get("folder") {
                        check_path(&mut problems, &format!("compartments.{name}.folder"), folder);
                    } else {
                        problems.push((format!("compartments.{name}"), "folder is required".into()));
                    }
                } else {
                    problems.push((format!("compartments.{name}"), "must be a table".into()));
                }
            }
        } else if let Some(folder) = obj.get("folder") {
            check_path(&mut problems, "folder", folder);
        }
        return problems;
    }

    if file != "ext/media.toml" {
        problems.push((String::new(), format!("{file}: unsupported settings file (expected ext/media.toml or ext/playground.toml)")));
        return problems;
    }

    // ext/media.toml
    let top_has_adhoc_cam = obj.contains_key("adhoc_camera_minutes");
    let top_has_output = obj.contains_key("output");
    let top_has_segment = obj.contains_key("segment_seconds");
    if let Some(comps_val) = comps {
        check_media_slice(&mut problems, "", obj, false);
        let Some(map) = comps_val.as_object() else {
            problems.push(("compartments".into(), "must be a table".into()));
            return problems;
        };
        for (name, val) in map {
            if let Err(e) = cpt_client::name::check("a compartment", name) {
                problems.push((format!("compartments.{name}"), e.to_string()));
            }
            if let Some(slice) = val.as_object() {
                check_media_slice(&mut problems, &format!("compartments.{name}"), slice, true);
                if !slice.contains_key("output") && !top_has_output {
                    problems.push((format!("compartments.{name}"), "output is required (either per-compartment or top-level)".into()));
                }
                if !slice.contains_key("segment_seconds") && !top_has_segment {
                    problems.push((format!("compartments.{name}"), "segment_seconds is required (either per-compartment or top-level)".into()));
                }
                if slice.get("adhoc_camera_video") == Some(&Value::Bool(true)) && !slice.contains_key("adhoc_camera_minutes") && !top_has_adhoc_cam {
                    problems.push((format!("compartments.{name}.adhoc_camera_video"), "requires adhoc_camera_minutes".into()));
                }
            } else {
                problems.push((format!("compartments.{name}"), "must be a table".into()));
            }
        }
        if obj.get("adhoc_camera_video") == Some(&Value::Bool(true)) && !top_has_adhoc_cam {
            problems.push(("adhoc_camera_video".into(), "requires adhoc_camera_minutes".into()));
        }
    } else {
        check_media_slice(&mut problems, "", obj, false);
        if obj.get("adhoc_camera_video") == Some(&Value::Bool(true)) && !top_has_adhoc_cam {
            problems.push(("adhoc_camera_video".into(), "requires adhoc_camera_minutes".into()));
        }
    }
    problems
}

pub(super) fn check(request: &Request) -> Vec<Problem> {
    check_settings_value(request.file.as_deref().unwrap_or("ext/media.toml"), &request.settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::abs;
    use serde_json::json;

    #[test]
    fn a_problem_names_its_key_and_says_why_as_the_console_shows_it() {
        let raw = json!({ "schema": "cpt.settings-check-request/1", "file": "ext/media.toml", "text": "",
            "settings": { "video_preset": "4k", "camera": {}, "compartments": { "a": { "folder": abs("/a"), "output": "work/x" } } } });
        let answer = cpt_client::settings_check::answer(&raw.to_string(), check).unwrap();
        let schema: Value = serde_json::from_str(include_str!("../../console/schemas/cpt.settings-check-1.schema.json")).unwrap();
        assert!(jsonschema::validator_for(&schema).unwrap().is_valid(&answer), "{answer}");
        assert_eq!(answer["ok"], false);
        for (key, why) in [
            ("video_preset", "must be one of 480p, 720p, 1080p"),
            ("camera", "must specify uid or label"),
            ("compartments.a", "segment_seconds is required (either per-compartment or top-level)"),
        ] {
            assert!(answer["problems"].as_array().unwrap().contains(&json!({ "key": key, "message": why })), "{key}: {answer}");
        }
    }

    #[test]
    fn validates_media_single_multi_and_mixed() {
        assert!(check_settings_value("ext/media.toml", &json!({"segment_seconds": 60, "video_preset": "1080p", "video_fps": 24})).is_empty());
        assert!(!check_settings_value("ext/media.toml", &json!({"video_preset": "4k"})).is_empty());
        assert!(!check_settings_value("ext/media.toml", &json!({"video_fps": 31})).is_empty());
        assert!(!check_settings_value("ext/media.toml", &json!({"adhoc_camera_video": true})).is_empty());
        assert!(check_settings_value("ext/media.toml", &json!({"adhoc_camera_minutes": 15, "adhoc_camera_video": true})).is_empty());
        assert!(!check_settings_value("ext/media.toml", &json!({"folder": abs("/a"), "compartments": {"a": {"folder": abs("/a")}}})).is_empty());
        assert!(check_settings_value(
            "ext/media.toml",
            &json!({"ffmpeg": abs("/usr/bin/ffmpeg"), "segment_seconds": 60, "compartments": {"a": {"folder": abs("/tree/a"), "output": "work/clips"}}})
        )
        .is_empty());
        assert!(!check_settings_value("ext/media.toml", &json!({"compartments": {"Bad": {"folder": abs("/tree/a")}}})).is_empty());
        assert!(!check_settings_value("ext/media.toml", &json!({"camera": {}})).is_empty());
        assert!(!check_settings_value("ext/media.toml", &json!({"camera": {"uid": ""}})).is_empty());
        assert!(check_settings_value("ext/media.toml", &json!({"camera": {"uid": "cam0"}})).is_empty());
        assert!(!check_settings_value("ext/media.toml", &json!({"compartments": {"a": {"folder": abs("/tree/a")}}})).is_empty());
        assert!(!check_settings_value("ext/other.toml", &json!({})).is_empty());
        assert!(check_settings_value("ext/media.toml", &json!({"camera_snapshot": {"interval_seconds": 30, "region_delta": 0.12}})).is_empty());
        assert!(!check_settings_value("ext/media.toml", &json!({"camera_snapshot": {"region_delta": 0.0}})).is_empty());
        assert!(!check_settings_value("ext/media.toml", &json!({"screen": {"apps": ["a"], "region_delta": 1.5}})).is_empty());
    }
}
