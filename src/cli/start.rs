//! `cpt do`: say what you want done (see [`cpt::start`]).

use crate::*;
use cpt::start::{self, Ask, Env, Plan};

/// Japanese when the person writes it or their locale is it.
pub(crate) fn japanese(what: &str) -> bool {
    let kana = |c: char| ('\u{3040}'..='\u{30ff}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c);
    what.chars().any(kana)
        || ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).is_some_and(|v| v.starts_with("ja"))
}

/// A path as a person types or drops it at a prompt.
fn typed_path(a: &str, home: &Path) -> PathBuf {
    let quoted = ['\'', '"'].iter().find_map(|q| a.strip_prefix(*q).and_then(|r| r.strip_suffix(*q)));
    // A terminal escapes what a person drops on it (not on Windows, where \ parts folders).
    let a = match quoted {
        Some(q) => q.to_owned(),
        None if cfg!(windows) => a.to_owned(),
        None => {
            let mut out = String::new();
            let mut it = a.chars();
            while let Some(c) = it.next() {
                out.extend(if c == '\\' { it.next() } else { Some(c) });
            }
            out
        }
    };
    match a.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(a),
    }
}

/// The plan in words, for a person.
fn say(plan: &Plan, ja: bool) {
    let v = &plan.answer;
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    if let Some(t) = v["task"]["title"].as_str() {
        eprintln!("\n■ {t}");
    }
    eprintln!("{}", v["message"].as_str().unwrap_or_default());
    for (i, t) in list("tasks").iter().enumerate() {
        let later = if t["words_enough"] == false {
            if ja {
                "（ファイルの内容だけを渡します）"
            } else {
                " (file contents only)"
            }
        } else if t["starts_here"] == true {
            ""
        } else if ja {
            "（準備が要ります）"
        } else {
            " (needs setting up first)"
        };
        eprintln!("  {:>2}. {}{later}\n      {}", i + 1, t["title"].as_str().unwrap_or_default(), t["gives"].as_str().unwrap_or_default());
    }
    for link in list("handoffs") {
        let from = link["from"].as_str().unwrap_or_default();
        let to = link["to"].as_str().unwrap_or_default();
        let note =
            if ja { "受理後に別途引き渡せます。自動では実行しません。" } else { "Possible after acceptance. No automatic handoff." };
        let format = link["format"].as_str().unwrap_or_default();
        cpt::diag::note("handoff", format!("{from} → {to} ({format})  {note}"));
    }
    for link in list("handoff_chains") {
        let chain = link["tasks"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str).collect::<Vec<_>>().join(" → ");
        cpt::diag::note("handoff", format!("{}  {chain}", if ja { "各段階で受理が必要です。" } else { "Each step requires acceptance." }));
    }
    if v["handoffs_truncated"] == true {
        cpt::diag::note("handoff", if ja { "候補の一部を表示しています。" } else { "Showing a subset of handoff candidates." });
    }
    for k in ["compartments", "llms"] {
        for (i, n) in list(k).iter().enumerate() {
            eprintln!("  {}. {}", i + 1, n.as_str().unwrap_or_default());
        }
    }
    for (i, s) in list("will").iter().enumerate() {
        eprintln!("  {}. {}", i + 1, s["text"].as_str().unwrap_or_default());
    }
    if let Some(n) = v["suggest"].as_str() {
        eprintln!("  {}{n}", if ja { "名前の例（y で使います）: " } else { "for example (y takes it): " });
    }
    for n in list("notes") {
        eprintln!("  ! {}", n.as_str().unwrap_or_default());
    }
    if let Some(r) = v["readme"].as_str().filter(|_| plan.stage() != "open") {
        eprintln!("{}{r}", if ja { "くわしく: " } else { "More: " });
    }
    if let Some(p) = v["program"]["found"].as_str() {
        let args: Vec<&str> = v["program"]["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str()).collect();
        eprintln!("  {p} {}", args.join(" "));
    }
}

/// One of `list` by its number or its name.
fn pick(answer: &str, list: &[String]) -> Option<String> {
    answer.parse::<usize>().ok().and_then(|n| list.get(n.checked_sub(1)?).cloned()).or_else(|| list.iter().find(|x| *x == answer).cloned())
}

/// Ask the person what the plan stopped at. `false`: they left it.
fn settle(plan: &Plan, a: &mut Ask, env: &Env) -> Result<bool, CptError> {
    let t = |j: &'static str, e: &'static str| if env.ja { j } else { e };
    let names = |k: &str, field: Option<&str>| -> Vec<String> {
        let items = plan.answer[k].as_array().into_iter().flatten();
        items.filter_map(|x| field.map_or(x, |f| &x[f]).as_str().map(str::to_owned)).collect()
    };
    let (prompt, list) = match plan.stage() {
        "choose" => (t("番号（やめるときは Enter）: ", "Number (Enter to leave): "), names("tasks", Some("task"))),
        "where" => (
            t("番号、または新しく作る区画の英数字の名前（やめるときは Enter）: ", "Number, or a name for a new one (Enter to leave): "),
            names("compartments", None),
        ),
        "llm" => (t("番号（やめるときは Enter）: ", "Number (Enter to leave): "), names("llms", None)),
        "input" => (t("ファイル（ここにドラッグできます。やめるときは Enter）: ", "File (you can drop it here; Enter to leave): "), Vec::new()),
        "conflict" => (t("別の区画の名前（やめるときは Enter）: ", "Another compartment's name (Enter to leave): "), Vec::new()),
        _ => return Ok(false),
    };
    if list.is_empty() && matches!(plan.stage(), "choose" | "llm") {
        return Ok(false);
    }
    loop {
        let said = ask(prompt)?;
        if said.is_empty() {
            return Ok(false);
        }
        let one = pick(&said, &list);
        match (plan.stage(), one) {
            ("choose", Some(x)) => a.task = Some(x),
            ("llm", Some(x)) => a.llm = Some(x),
            ("where", Some(x)) => a.compartment = Some(x),
            ("conflict", None) if said.eq_ignore_ascii_case("y") => a.compartment = plan.answer["suggest"].as_str().map(str::to_owned),
            ("where" | "conflict", None) if cpt::CompartmentId::new(&said).is_ok() => a.compartment = Some(said),
            ("input", _) => {
                let p = typed_path(&said, &env.home);
                if !env.cwd.join(&p).is_file() {
                    eprintln!("{}: {}", p.display(), t("ファイルがありません", "no such file"));
                    continue;
                }
                a.file = Some(p);
            }
            _ => continue,
        }
        return Ok(true);
    }
}

/// `cpt do ["<what>"] [--file f] ...`: plan it, show it, and at a terminal ask once and do it.
/// A program is given the plan (`cpt.do/1`) and does the one it showed: `--apply <sha256>`.
pub(crate) fn do_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    use std::io::IsTerminal;
    operator_program("cpt do", env_session)?;
    let (mut a, mut words, mut lang, mut apply, mut no_run, mut as_json) = (Ask::default(), Vec::new(), None, None, false, false);
    let mut it = args.iter();
    while let Some(x) = it.next() {
        let mut val = || it.next().copied().ok_or_else(|| CptError::usage(format!("{x} needs a value")));
        match *x {
            "--file" => a.file = Some(PathBuf::from(val()?)),
            "--compartment" => a.compartment = Some(cpt::CompartmentId::new(val()?)?.to_string()),
            "--task" => a.task = Some(val()?.to_owned()),
            "--llm" => a.llm = Some(val()?.to_owned()),
            "--lang" => lang = Some(val()?),
            "--apply" => apply = Some(cpt_client::sha256_pin(val()?).ok_or_else(|| CptError::usage("--apply takes the plan's sha256 (64 hex digits)"))?),
            "--no-run" => no_run = true,
            "--json" => as_json = true,
            // What is asked, when a program gives it: never read as an option.
            "--what" => words.push(val()?),
            w if w.starts_with("--") => return Err(usage_of(&["do"])),
            w => words.push(w),
        }
    }
    // `cpt do <what> notes.txt`: a file among the words is what is given.
    if a.file.is_none() {
        if let Some(i) = words.iter().position(|w| (w.contains('.') || w.contains('/')) && cwd.join(w).is_file()) {
            a.file = Some(PathBuf::from(words.remove(i)));
        }
    }
    a.what = words.join(" ");
    let ja = match lang {
        Some("ja") => true,
        Some("en") => false,
        Some(_) => return Err(CptError::usage("--lang is ja or en")),
        None => japanese(&a.what),
    };
    let home = cpt_client::env::home().ok_or("HOME is not set")?;
    let exe = std::env::current_exe().ok();
    let env = Env {
        root: find_root(cwd),
        cwd: cwd.to_path_buf(),
        shelves: start::shelves(&home, exe.as_deref()),
        config: config_folder()?,
        state: state_folder()?,
        home,
        exe,
        ja,
    };
    let is_person = person(env_session);
    let talks = !as_json && apply.is_none() && is_person && std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    let mut plan = start::plan(&env, &a)?;
    if talks {
        loop {
            say(&plan, ja);
            if plan.stage() == "ready" {
                break;
            }
            if !settle(&plan, &mut a, &env)? {
                return Ok(ExitCode::SUCCESS);
            }
            plan = start::plan(&env, &a)?;
        }
        let said = ask(if ja { "\n進めますか？ [y/N] " } else { "\nGo ahead? [y/N] " })?.to_lowercase();
        if !matches!(said.as_str(), "y" | "yes" | "はい") {
            eprintln!("{}", if ja { "何も変えていません。" } else { "Nothing was changed." });
            return Ok(ExitCode::SUCCESS);
        }
        // What the person said yes to is what they saw: the plan of now must be that one.
        apply = plan.sha256().map(str::to_owned);
        plan = start::plan(&env, &a)?;
    }
    let Some(shown) = apply else {
        print_json("cpt.do/1", &plan.answer);
        return Ok(ExitCode::SUCCESS);
    };
    if plan.sha256() != Some(shown.as_str()) {
        return Err(CptError::refused("this is not the plan that was shown (something changed since): look at the new plan and say yes to that one"));
    }
    let mut launcher = ask_agent();
    if plan.answer["pin_llm"] == true {
        launcher.planned_llm = plan.answer["llm"].as_str().map(str::to_owned);
    }
    let task = plan.answer["task"].clone();
    let handoffs = plan.answer.get("handoffs").cloned().unwrap_or_else(|| json!([]));
    let chains = plan.answer.get("handoff_chains").cloned().unwrap_or_else(|| json!([]));
    let truncated = plan.answer["handoffs_truncated"] == true;
    let source = plan.answer["source"].clone();
    let decide = |what: &str, q: &cpt::autonomy::Ask, root: &Path| person_or_rule(what, q, env_session, root, None).map(|(by, _)| by);
    let placed = start::carry_out(&env, plan, is_person, &caller(), &decide)?;
    let works = placed.take_in(&env.state)?;
    if works.is_empty() {
        return Err(format!("what you gave is in {}, but no work opened for it: cpt intake status", placed.dir.display()).into());
    }
    let place = cpt::work::Place { compartment: placed.compartment.clone(), dir: placed.dir.clone(), root: placed.root.clone() };
    // Only what still waits for its agent: asked for again, a work that was handed on is not.
    let due: Vec<String> = works.iter().filter(|w| cpt::work::show(&place, w).is_ok_and(|w| w.due)).cloned().collect();
    let mut ran = Vec::new();
    if !no_run && !due.is_empty() {
        eprintln!(
            "cpt: {}",
            if ja {
                "AI が下書きを作っています。数分かかることがあります…"
            } else {
                "the AI is drafting it; this can take some minutes..."
            }
        );
        let these = cpt::handoff::Pick::These(&due, None);
        ran = cpt::handoff::run(&placed.root, &env.state, Some(&placed.compartment), these, &launcher, &caller())?;
    }
    let mut shown = Vec::new();
    for id in &works {
        let w = cpt::work::show(&place, id)?;
        let files: Vec<&PathBuf> = w.criteria.iter().filter_map(|c| if let cpt::work::Criterion::Artifact(p) = c { Some(p) } else { None }).collect();
        shown.push(json!({ "work": id, "status": w.status, "due": w.due, "artifacts": files }));
    }
    let failed = ran.iter().any(|r| !["delivered", "reviewed"].contains(&r.outcome));
    let error = ran.iter().find_map(|r| r.handed.error.clone());
    if talks {
        for w in &shown {
            let (id, file) = (w["work"].as_str().unwrap_or_default(), w["artifacts"][0].as_str().unwrap_or_default());
            let go = format!("cd {} && cpt work review {id}", placed.dir.display());
            match w["status"].as_str() {
                Some("delivered") if ja => eprintln!("\n下書きができました: {file}\n読んで、受け取るか直しを頼むか決めてください:\n  {go}"),
                Some("delivered") => eprintln!("\nThe draft is ready: {file}\nRead it, then take it or ask for changes:\n  {go}"),
                Some("accepted") => eprintln!("\n{}: {file}", if ja { "前に受け取り済みです" } else { "You took this one before" }),
                _ => {
                    let why = error.clone().unwrap_or_default();
                    eprintln!(
                        "\n{} {why}\n  cd {} && cpt work run {id}",
                        if ja { "まだできていません。もう一度やるには:" } else { "Not done yet. To try again:" },
                        placed.dir.display()
                    );
                }
            }
        }
    }
    if !talks || !std::io::stdout().is_terminal() {
        print_json(
            "cpt.do/1",
            &json!({ "stage": "started", "task": task, "handoffs": handoffs, "handoff_chains":chains,"handoffs_truncated":truncated, "source": source, "compartment": placed.compartment, "folder": placed.dir, "works": shown, "handed": ran }),
        );
    }
    Ok(if failed { ExitCode::from(1) } else { ExitCode::SUCCESS })
}
