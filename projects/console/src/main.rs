//! cpt-console: the person's console for cpt.
//!
//!   cpt-console gui [--port N] [--no-open]   the GUI on 127.0.0.1 (prints its address)
//!   cpt-console show [<layout>] [--compartment C] [--width N] [--ascii]
//!                                            a layout as text
//!   cpt-console panel <name> [--compartment C] [--json]
//!                                            one panel (built-in or ext:<name>)
//!   cpt-console review <compartment> <work> [--reason]
//!                                            a Work's review rounds (cpt.artifact-review-history/1),
//!                                            or the latest round's rework note
//!   cpt-console check                        what is wrong with the settings
//!   cpt-console project-panel check <file>     check a project panel contribution
//!   cpt-console project-panel install <file>... install them (the person then runs cpt ext accept; --no-layout only registers)
//!   cpt-console init [--force]               write <config>/console.toml with comments
//!   cpt-console path                         where the settings are
//!
//! Options for all: --settings <file> (else <config>/console.toml).

use cpt_console::config::{self, PanelSpec};
use cpt_console::{text, Console};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "cpt-console: the person's console for cpt

  cpt-console gui [--port N] [--no-open] [--view-only]
                                               the GUI, on 127.0.0.1 (prints its address). Started at a
                                               terminal it acts for you (cpt console grant), else it only shows
  cpt-console show [<layout>] [--compartment C] [--width N] [--ascii]
                                               a layout, as text
  cpt-console panel <name> [--compartment C] [--json]
                                               one panel (built-in or ext:<name>)
  cpt-console review <compartment> <work> [--reason]
                                               the review rounds of a Work's artifact (cpt.artifact-review-history/1;
                                               rounds are saved from the GUI), or the latest round's rework note
  cpt-console check                            what is wrong with the settings
  cpt-console project-panel check <file>       check a cpt.console-project-panel/1 file
  cpt-console project-panel install <file>...   install into <config>/ext/console* (then: cpt ext accept); --no-layout only registers
  cpt-console init [--force]                   write <config>/console.toml, with comments
  cpt-console path                             where the settings are

  --cpt <file>        the cpt to run (else beside cpt-console, else on PATH)
  --settings <file>   the settings (else <config>/console.toml, shared by the GUI and the text views)
";

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cpt-console: {e}");
            ExitCode::from(1)
        }
    }
}

struct Args {
    words: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(a: Vec<String>) -> Result<Args, String> {
        let valued = ["--settings", "--port", "--compartment", "--width", "--cpt"];
        let mut words = Vec::new();
        let mut flags = Vec::new();
        let mut it = a.into_iter();
        while let Some(x) = it.next() {
            if valued.contains(&x.as_str()) {
                let v = it.next().ok_or(format!("{x} needs a value"))?;
                flags.push((x, Some(v)));
            } else if x.starts_with("--") {
                flags.push((x, None));
            } else {
                words.push(x);
            }
        }
        Ok(Args { words, flags })
    }
    fn get(&self, f: &str) -> Option<&str> {
        self.flags
            .iter()
            .find(|(k, _)| k == f)
            .and_then(|(_, v)| v.as_deref())
    }
    fn has(&self, f: &str) -> bool {
        self.flags.iter().any(|(k, _)| k == f)
    }
}

/// The settings: the file given, else console.toml in cpt's configuration folder (asked of cpt).
fn settings_path(a: &Args, exe: &std::path::Path) -> Result<PathBuf, String> {
    match a.get("--settings") {
        Some(p) => Ok(PathBuf::from(p)),
        None => Ok(cpt_console::source::config_folder(exe)?.join(config::FILE)),
    }
}

fn term_width(a: &Args, c: &Console) -> usize {
    a.get("--width")
        .and_then(|w| w.parse().ok())
        .or((c.config.tui.width > 0).then_some(c.config.tui.width as usize))
        .or(std::env::var("COLUMNS").ok().and_then(|w| w.parse().ok()))
        .unwrap_or(100)
}

fn run(args: Vec<String>) -> Result<ExitCode, String> {
    let a = Args::parse(args)?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let words: Vec<&str> = a.words.iter().map(String::as_str).collect();
    if matches!(words.as_slice(), [] | ["help"]) {
        print!("{USAGE}");
        return Ok(ExitCode::SUCCESS);
    }
    let exe = cpt_console::source::find_cpt(a.get("--cpt").map(std::path::Path::new))?;
    let path = settings_path(&a, &exe)?;
    match words.as_slice() {
        ["path"] => {
            println!("{}", path.display());
            Ok(ExitCode::SUCCESS)
        }
        ["init"] => {
            if path.exists() && !a.has("--force") {
                return Err(format!(
                    "{} is there already (--force writes over it)",
                    path.display()
                ));
            }
            if let Some(d) = path.parent() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, config::DEFAULT)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            println!("{}", path.display());
            Ok(ExitCode::SUCCESS)
        }
        ["project-panel", "check", file] => {
            let files_answer = cpt_client::Cpt::new(&exe)
                .call(&["ext", "files"], "cpt.ext-files/1")
                .map_err(|e| e.to_string())?;
            let config = files_answer.value["config"]
                .as_str()
                .map(std::path::PathBuf::from)
                .ok_or("cpt did not say where its configuration is")?;
            let registration = config.join("ext").join("console.toml");
            let text = cpt_console::project_panel::read_registration(&registration)?;
            let views = cpt_console::project_panel::registered_views(&text)
                .map_err(|e| format!("{}: {e}", registration.display()))?;
            let c =
                cpt_console::project_panel::read_contribution(std::path::Path::new(file), &views)?;
            let installation = cpt_console::project_panel::installation_status(&c, &text, &config)
                .map_err(|e| format!("{}: {e}", registration.display()))?;
            println!("ok       {} ({})", c.project, c.panel.title);
            println!(
                "install  {} ({}, sha256 {})",
                installation.state.word(),
                installation.panel,
                installation.sha256
            );

            let asset_file = format!("ext/console/panels/{}.json", c.project);
            let state_of = |name: &str| {
                files_answer.value["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|x| x["file"].as_str() == Some(name))
                    .and_then(|x| x["state"].as_str())
                    .unwrap_or("absent")
            };
            let registration_state = state_of("ext/console.toml");
            let asset_state = state_of(&asset_file);
            let asset_relevant = !matches!(
                installation.state,
                cpt_console::project_panel::InstallState::NotRegistered
                    | cpt_console::project_panel::InstallState::RegistrationConflict
            );
            let governed_pending = installation.state
                != cpt_console::project_panel::InstallState::NotRegistered
                && (registration_state != "accepted"
                    || (asset_relevant && asset_state != "accepted"));
            if installation.state == cpt_console::project_panel::InstallState::NotRegistered {
                println!("governed not-installed");
            } else if governed_pending {
                println!(
                    "governed pending (ext/console.toml: {registration_state}; {asset_file}: {asset_state})"
                );
            } else {
                println!("governed accepted");
            }

            match installation.state {
                cpt_console::project_panel::InstallState::Current => {
                    if governed_pending {
                        println!("next       look at the change, then run: cpt ext accept")
                    }
                }
                cpt_console::project_panel::InstallState::NotRegistered => {
                    println!("next       install it: cpt-console project-panel install {file}")
                }
                cpt_console::project_panel::InstallState::UpdateAvailable => {
                    println!("next       install this version again: cpt-console project-panel install {file}")
                }
                cpt_console::project_panel::InstallState::AssetMissing => {
                    println!("next       restore it with: cpt-console project-panel install {file}")
                }
                cpt_console::project_panel::InstallState::RegistrationConflict => println!(
                    "next       ext:{} names another file; review {} before installing",
                    installation.panel,
                    registration.display()
                ),
            }
            Ok(ExitCode::SUCCESS)
        }
        ["project-panel", "install", files @ ..] if !files.is_empty() => {
            // The operator's files are read and written through cpt (cpt config get|put).
            let cpt = cpt_client::Cpt::new(&exe);
            let (old_registration, _) = cpt_console::project_panel::registration_of(&cpt)?;
            let views = cpt_console::project_panel::registered_views(&old_registration)
                .map_err(|e| format!("ext/console.toml: {e}"))?;
            // Check the whole batch before writing anything. One bad file should not leave
            // the earlier panels half-installed.
            let paths: Vec<&std::path::Path> = files.iter().map(std::path::Path::new).collect();
            let checked = cpt_console::project_panel::read_contributions(&paths, &views)?;
            let contributions: Vec<(&str, _)> = files.iter().copied().zip(checked).collect();
            // Establish cpt's extension baseline only after the batch is known to be valid,
            // but before writing governed files. Otherwise, on a first-ever cpt use, the
            // newly installed files themselves would become that baseline.
            cpt_client::Cpt::new(&exe)
                .call(&["ext", "status"], "cpt.ext-status/1")
                .map_err(|e| e.to_string())?;
            let mut installed = Vec::new();
            for (file, c) in &contributions {
                installed.push(
                    cpt_console::project_panel::install_contribution_with_layout(
                        c,
                        &path,
                        &cpt,
                        !a.has("--no-layout"),
                    )
                    .map_err(|e| format!("{file}: {e}"))?,
                );
            }
            for one in &installed {
                println!(
                    "installed  {} as ext:{} ({})",
                    one.project,
                    one.panel,
                    if a.has("--no-layout") {
                        "layout untouched"
                    } else if one.layout_added {
                        "layout added"
                    } else {
                        "already in layout"
                    }
                );
            }
            if let Some(one) = installed.first() {
                println!(
                    "assets     {}",
                    one.asset.parent().unwrap_or(one.asset.as_path()).display()
                );
                println!("registration {}", one.registration.display());
                if !a.has("--no-layout") {
                    println!("settings   {}", one.settings.display());
                }
            }
            println!("next       look at the change, then run: cpt ext accept");
            Ok(ExitCode::SUCCESS)
        }
        ["review", compartment, work] => {
            let c = Console::open(&path, exe.clone(), &cwd)?;
            let t = cpt_console::review::target(&c.source, compartment, work)?;
            let h = cpt_console::review::history(&t);
            if !a.has("--reason") {
                println!("{}", serde_json::to_string_pretty(&h).map_err(|e| e.to_string())?);
                return Ok(ExitCode::SUCCESS);
            }
            let last = h["rounds"]
                .as_array()
                .and_then(|r| r.last())
                .ok_or(format!("{work} has no review round yet: save one from the GUI (cpt-console gui, the works panel, Review)"))?;
            let n = |k: &str| last[k].as_u64().unwrap_or(0) as usize;
            println!(
                "{}",
                cpt_console::review::reason(&t, n("round") as u32, last["file"].as_str().unwrap_or_default(), n("comments"), n("edits"), c.config.locale != "en")
            );
            Ok(ExitCode::SUCCESS)
        }
        ["check"] => {
            let c = Console::open(&path, exe.clone(), &cwd)?;
            let p = c.problems();
            println!(
                "settings  {}{}",
                path.display(),
                if path.is_file() {
                    ""
                } else {
                    " (not written: the defaults)"
                }
            );
            println!("cpt       {}", c.source.exe.display());
            println!("tree      {}", c.source.root.display());
            println!(
                "compartments {}",
                c.source
                    .compartments
                    .iter()
                    .map(|(x, _)| x.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            println!("layouts   {}", c.config.tab_order().join(", "));
            println!("panels    {}", c.panel_names().join(", "));
            println!(
                "surface   {}",
                c.config
                    .surface
                    .as_deref()
                    .filter(|_| c.ext.surface)
                    .unwrap_or("(none: questions are answered at the terminal)")
            );
            if p.is_empty() {
                println!("ok");
                Ok(ExitCode::SUCCESS)
            } else {
                for x in &p {
                    println!("problem   {x}");
                }
                Ok(ExitCode::from(1))
            }
        }
        ["show", rest @ ..] if rest.len() <= 1 => {
            let c = Console::open(&path, exe.clone(), &cwd)?;
            let name = rest
                .first()
                .copied()
                .unwrap_or(c.config.start.as_str())
                .to_owned();
            let w = term_width(&a, &c);
            let uni = c.config.tui.unicode && !a.has("--ascii");
            let title = c
                .config
                .layout
                .get(&name)
                .and_then(|l| l.title.clone())
                .unwrap_or_else(|| name.clone());
            println!(
                "{title}  [{}]",
                c.config
                    .tab_order()
                    .iter()
                    .map(|k| if *k == name {
                        format!("*{k}")
                    } else {
                        k.clone()
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            for (_, p) in c.layout(&name, a.get("--compartment"))? {
                println!();
                for l in text::render(&p, w, uni) {
                    println!("{l}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        ["panel", name] => {
            let c = Console::open(&path, exe.clone(), &cwd)?;
            let spec = PanelSpec {
                kind: (*name).to_owned(),
                title: None,
                span: 12,
                rows: 1,
                refresh: None,
                filter: Default::default(),
                options: Default::default(),
            };
            if !c.panel_names().contains(&spec.kind) {
                return Err(format!(
                    "no panel {name} (there are {})",
                    c.panel_names().join(", ")
                ));
            }
            let p = c.panel(&spec, a.get("--compartment"));
            if a.has("--json") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&p).map_err(|e| e.to_string())?
                );
            } else {
                for l in text::render(
                    &p,
                    term_width(&a, &c),
                    c.config.tui.unicode && !a.has("--ascii"),
                ) {
                    println!("{l}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        ["gui"] => {
            let mut c = Console::open(&path, exe.clone(), &cwd)?;
            for p in c.problems() {
                eprintln!("cpt-console: settings: {p}");
            }
            // At a terminal, the person lets this console act for them (cpt checks it is a
            // person there). Elsewhere, or with --view-only, it only shows.
            use std::io::IsTerminal;
            if a.has("--view-only") {
                eprintln!("cpt-console: view only (--view-only)");
            } else if !std::io::stdin().is_terminal() {
                eprintln!("cpt-console: view only: started without a terminal, so no person gave it the right to act");
            } else {
                match c.source.ask_grant(c.config.gui.grant_hours) {
                    Ok(()) => eprintln!("cpt-console: it acts for you for {} hours, while it runs (cpt console list; cpt console revoke <grant>)", c.config.gui.grant_hours),
                    Err(e) => eprintln!("cpt-console: view only: {e}"),
                }
            }
            let port = a
                .get("--port")
                .map(|p| p.parse::<u16>().map_err(|_| "--port: a number"))
                .transpose()?
                .unwrap_or(c.config.gui.port);
            let open = c.config.gui.open_browser && !a.has("--no-open");
            let s = cpt_console::server::Server::bind(c, port)?;
            let url = s.url();
            println!("{url}");
            eprintln!("cpt-console: the console is at the address above (this machine only; Ctrl-C ends it)");
            if open {
                let opener = if cfg!(target_os = "macos") {
                    "open"
                } else if cfg!(windows) {
                    "explorer"
                } else {
                    "xdg-open"
                };
                let _ = std::process::Command::new(opener).arg(&url).spawn();
            }
            s.serve()?;
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            eprint!("{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}
