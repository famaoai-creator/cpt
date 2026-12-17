#![forbid(unsafe_code)]

use cpt_client::Cpt;
use cpt_ops::model::{handle_check_settings, GoalStatus, Settings, MAX_PANEL_STDIN_BYTES, MAX_SETTINGS_CHECK_STDIN_BYTES};
use cpt_ops::observe::observe_tree;
use cpt_ops::panel::{build_panel, parse_panel_request, request_locale};
use cpt_ops::reconcile::RealCptBackend;
use cpt_ops::runner::{init_snippets, list_goals, say, set_goal_status, show_goal, status_snapshot, tick};
use cpt_ops::store::{CptOperatorStore, StateStore};
use serde_json::Value;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("cpt-ops: {e}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args.first().map(String::as_str), Some("-h" | "--help" | "help")) {
        print_usage();
        return Ok(ExitCode::SUCCESS);
    }

    if args[0] == "init-snippets" {
        return run_init_snippets(&args[1..]);
    }
    if args.as_slice() == ["check-settings"] {
        let raw = cpt_client::files::read_string_at_most(std::io::stdin(), MAX_SETTINGS_CHECK_STDIN_BYTES).map_err(|e| format!("read stdin: {e}"))?;
        let ans = handle_check_settings(&raw)?;
        println!("{ans}");
        return Ok(ExitCode::SUCCESS);
    }

    let (cpt, settings, rest) = parse_context(&args)?;
    cpt.require_operator("cpt-ops").map_err(|e| e.to_string())?;

    let store = CptOperatorStore::new(&cpt);
    let backend = RealCptBackend::new(cpt.clone(), settings.enable_dialog);
    let now = cpt_client::now_unix();

    let rest_refs: Vec<&str> = rest.iter().map(String::as_str).collect();
    match rest_refs.as_slice() {
        ["say", goal_and_flags @ ..] => {
            let mut dry_run = false;
            let mut as_json = false;
            let mut goal_parts = Vec::new();
            for a in goal_and_flags {
                match *a {
                    "--dry-run" => dry_run = true,
                    "--json" => as_json = true,
                    _ => goal_parts.push(*a),
                }
            }
            let goal_text = goal_parts.join(" ");
            let v = say(&cpt, &settings, &store, &backend, &goal_text, dry_run, now)?;
            print_result(&v, as_json, |v| {
                println!(
                    "goal {}: {} ({})",
                    v["goal"]["id"].as_str().unwrap_or(""),
                    v["plan"]["summary"].as_str().unwrap_or(""),
                    v["goal"]["status"].as_str().unwrap_or("")
                );
            });
            Ok(ExitCode::SUCCESS)
        }
        ["tick", flags @ ..] => {
            let mut live = false;
            let mut as_json = false;
            for f in flags {
                match *f {
                    "--live" => live = true,
                    "--json" => as_json = true,
                    other => return Err(format!("unknown tick flag {other:?}")),
                }
            }
            let report = tick(&cpt, &settings, &store, &backend, live, now)?;
            let v = serde_json::to_value(&report).map_err(|e| e.to_string())?;
            print_result(&v, as_json, |v| {
                println!(
                    "tick (live={}): goals={}, diagnoses={}, repairs={}, suggestions={}",
                    v["live"],
                    v["goals_checked"],
                    v["diagnoses"].as_array().map_or(0, Vec::len),
                    v["repair_outcomes"].as_array().map_or(0, Vec::len),
                    v["suggestions"].as_array().map_or(0, Vec::len)
                );
            });
            Ok(ExitCode::SUCCESS)
        }
        ["goals", flags @ ..] => {
            let as_json = check_json_only(flags)?;
            let v = list_goals(&store)?;
            print_result(&v, as_json, |v| {
                for g in v["items"].as_array().into_iter().flatten() {
                    println!("{}  {:<14}  {}", g["id"].as_str().unwrap_or(""), g["status"].as_str().unwrap_or(""), g["text"].as_str().unwrap_or(""));
                }
            });
            Ok(ExitCode::SUCCESS)
        }
        ["goal", id, flags @ ..] => {
            let as_json = check_json_only(flags)?;
            let v = show_goal(&store, id)?;
            print_result(&v, as_json, |v| {
                println!(
                    "{} [{}] {}",
                    v["goal"]["id"].as_str().unwrap_or(""),
                    v["goal"]["status"].as_str().unwrap_or(""),
                    v["goal"]["text"].as_str().unwrap_or("")
                );
            });
            Ok(ExitCode::SUCCESS)
        }
        ["status", flags @ ..] => {
            let as_json = check_json_only(flags)?;
            let v = status_snapshot(&cpt, &settings, &store, now)?;
            print_result(&v, as_json, |v| {
                println!(
                    "goals: {} | compartments: {} | loops: {} | holds: {} | works: {} | diagnoses: {}",
                    v["goals"].as_array().map_or(0, Vec::len),
                    v["health"]["compartments"],
                    v["health"]["loops"],
                    v["health"]["holds"],
                    v["health"]["works"],
                    v["health"]["diagnoses"].as_array().map_or(0, Vec::len),
                );
            });
            Ok(ExitCode::SUCCESS)
        }
        ["pause", id] => {
            let v = set_goal_status(&store, id, GoalStatus::Paused, now)?;
            println!("{v}");
            Ok(ExitCode::SUCCESS)
        }
        ["resume", id] => {
            let v = set_goal_status(&store, id, GoalStatus::Active, now)?;
            println!("{v}");
            Ok(ExitCode::SUCCESS)
        }
        ["complete", id] => {
            let v = set_goal_status(&store, id, GoalStatus::Done, now)?;
            println!("{v}");
            Ok(ExitCode::SUCCESS)
        }
        ["panel"] => {
            let raw = cpt_client::files::read_string_at_most(std::io::stdin(), MAX_PANEL_STDIN_BYTES).map_err(|e| format!("read stdin: {e}"))?;
            let req = parse_panel_request(&raw)?;
            let locale = request_locale(&req);
            let obs = observe_tree(&cpt);
            let state = store.load_state()?;
            println!("{}", build_panel(&obs, &state, &settings, locale, now));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err("unknown command (run `cpt-ops --help`)".into()),
    }
}

fn parse_context(args: &[String]) -> Result<(Cpt, Settings, Vec<String>), String> {
    if let [flag, cpt_path, rest @ ..] = args {
        if flag == "--settings" {
            let client = Cpt::new(cpt_path);
            let raw = client.extension_settings("ops").map_err(|e| e.to_string())?;
            let settings = Settings::from_extension(&raw)?;
            let client = client.in_dir(&settings.root);
            return Ok((client, settings, rest.to_vec()));
        }
    }

    let mut cpt_path: Option<PathBuf> = None;
    let mut root_path: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--cpt" => {
                let v = args.get(i + 1).ok_or("--cpt requires a path")?;
                cpt_path = Some(PathBuf::from(v));
                i += 2;
            }
            "--root" => {
                let v = args.get(i + 1).ok_or("--root requires a path")?;
                root_path = Some(PathBuf::from(v));
                i += 2;
            }
            _ => break,
        }
    }
    let rest = args[i..].to_vec();
    let cpt = match cpt_path {
        Some(p) => Cpt::new(p),
        None => Cpt::installed().map_err(|e| e.to_string())?,
    };
    let root = match root_path {
        Some(r) => r,
        None => {
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
            cpt_client::layout::managed_root(&cwd).map_err(|e| e.to_string())?.ok_or("pass --root <managed-tree> or run inside a managed tree")?
        }
    };
    let settings = Settings::for_root(root)?;
    let cpt = cpt.in_dir(&settings.root);
    Ok((cpt, settings, rest))
}

fn run_init_snippets(rest: &[String]) -> Result<ExitCode, String> {
    let mut root: Option<PathBuf> = None;
    let mut cpt_path: Option<PathBuf> = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--root" => {
                root = Some(PathBuf::from(rest.get(i + 1).ok_or("--root requires a path")?));
                i += 2;
            }
            "--cpt" => {
                cpt_path = Some(PathBuf::from(rest.get(i + 1).ok_or("--cpt requires a path")?));
                i += 2;
            }
            other => return Err(format!("unknown init-snippets flag {other:?}")),
        }
    }
    let root = root.unwrap_or_else(|| PathBuf::from("/path/to/tree"));
    let cpt_path = cpt_path.unwrap_or_else(|| PathBuf::from("/absolute/path/to/cpt"));
    let ops_bin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("/absolute/path/to/cpt-ops"));
    print!("{}", init_snippets(&root, &cpt_path, &ops_bin));
    Ok(ExitCode::SUCCESS)
}

fn check_json_only(flags: &[&str]) -> Result<bool, String> {
    match flags {
        [] => Ok(false),
        ["--json"] => Ok(true),
        [other, ..] => Err(format!("unknown flag {other:?}")),
    }
}

fn print_result(v: &Value, as_json: bool, pretty: impl FnOnce(&Value)) {
    if as_json {
        println!("{v}");
    } else {
        pretty(v);
    }
}

fn print_usage() {
    println!(
        "Usage:
  cpt-ops --settings <abs-cpt> <command>
  cpt-ops [--cpt <abs-cpt>] [--root <abs-tree>] <command>
  cpt-ops init-snippets [--root <abs-tree>] [--cpt <abs-cpt>]
  cpt-ops check-settings

Commands:
  say <goal> [--dry-run] [--json]
  tick [--live] [--json]
  goals [--json]
  goal <id> [--json]
  status [--json]
  pause <id> | resume <id> | complete <id>
  panel"
    );
}
