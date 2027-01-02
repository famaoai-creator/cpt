//! The programs built on cpt (`projects/*`) reach cpt only as a program: through its CLI and
//! versioned JSON (crates/cpt-client), never its internals or its files. Kept so, they can
//! move to a repository of their own at any time.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[path = "support/rust_lex.rs"]
mod rust_lex;
use rust_lex::blank;

fn projects() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("projects")
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.file_name().is_some_and(|n| n == "target") {
            continue;
        }
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn projects_depend_on_the_client_not_on_cpt() {
    let mut seen = 0;
    for e in fs::read_dir(projects()).unwrap().flatten() {
        let manifest = e.path().join("Cargo.toml");
        let Ok(text) = fs::read_to_string(&manifest) else { continue };
        seen += 1;
        let t: toml::Table = toml::from_str(&text).unwrap();
        for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
            for name in t.get(section).and_then(|d| d.as_table()).map(|d| d.keys().cloned().collect::<Vec<_>>()).unwrap_or_default() {
                assert!(name != "cpt" && name != "cpt-adapter", "{}: [{section}] {name}: use crates/cpt-client and cpt's CLI", manifest.display());
                if let Some(path) = t[section][&name].get("path").and_then(|p| p.as_str()) {
                    assert!(path.ends_with("crates/cpt-client"), "{}: {name} by path {path}: only crates/cpt-client", manifest.display());
                }
            }
        }
    }
    assert!(seen > 0, "no projects found");
}

#[test]
fn projects_reach_cpt_only_through_its_commands() {
    let mut files = Vec::new();
    sources(&projects(), &mut files);
    assert!(!files.is_empty());
    // cpt's internals, and the files only cpt reads and writes (state, config, audit, index,
    // queue, stores). The marker files' names live in cpt_client::layout, not here.
    let banned = [
        "cpt::",
        "cpt_adapter",
        ".cpt/",
        "audit.jsonl",
        "index.db",
        "queue.json",
        "tree-stores",
        "CPT_STATE_DIR",
        "CPT_CONFIG_DIR",
        ".local/state/cpt",
        ".config/cpt",
        ".cpt-root.toml",
        ".label.toml",
    ];
    let mut found = Vec::new();
    for f in &files {
        let text = fs::read_to_string(f).unwrap();
        for (i, line) in text.lines().enumerate() {
            for b in banned {
                if line.contains(b) {
                    found.push(format!("{}:{}: {b}", f.strip_prefix(projects()).unwrap().display(), i + 1));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "projects reach into cpt: go through what the core provides (its commands, cpt_client, MCP tools, adapter/WASM/seam ABIs, schemas):\n{}",
        found.join("\n")
    );
}

/// The channel programs bundled with cpt (adapters/channel-*) are outside the core too: they
/// depend on cpt-client at most, and name nothing of cpt's internals or files.
#[test]
fn bundled_channel_programs_stay_outside_the_core() {
    let adapters = Path::new(env!("CARGO_MANIFEST_DIR")).join("adapters");
    let mut seen = 0;
    for e in fs::read_dir(&adapters).unwrap().flatten() {
        if !e.file_name().to_string_lossy().starts_with("channel-") {
            continue;
        }
        seen += 1;
        let manifest = e.path().join("Cargo.toml");
        let t: toml::Table = toml::from_str(&fs::read_to_string(&manifest).unwrap()).unwrap();
        for (name, dep) in t.get("dependencies").and_then(|d| d.as_table()).cloned().unwrap_or_default() {
            assert!(name != "cpt" && name != "cpt-adapter", "{}: {name}", manifest.display());
            if let Some(path) = dep.get("path").and_then(|p| p.as_str()) {
                assert!(path.ends_with("crates/cpt-client"), "{}: {name} by path {path}", manifest.display());
            }
        }
        let mut files = Vec::new();
        sources(&e.path(), &mut files);
        for f in files {
            let text = fs::read_to_string(&f).unwrap();
            for b in ["cpt::", "cpt_adapter", "CPT_STATE_DIR", "CPT_CONFIG_DIR", ".label.toml"] {
                assert!(!text.contains(b), "{}: {b}", f.display());
            }
        }
    }
    assert!(seen > 0, "no bundled channel programs found");
}

/// The names of cpt's own environment variables, as `cpt_client::env` gives them (read from
/// its source, so a name added there is covered here).
fn cpt_env_names() -> Vec<String> {
    let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-client/src/lib.rs")).unwrap();
    let module = &text[text.find("pub mod env {").expect("cpt_client::env")..];
    let module = &module[..module.find("\n}").unwrap()];
    let names: Vec<String> =
        module.lines().filter(|l| l.trim_start().starts_with("pub const")).filter_map(|l| l.split('"').nth(1).map(str::to_owned)).collect();
    assert!(names.len() >= 5, "cpt_client::env lists too few names: {names:?}");
    names
}

/// A project names cpt's variables through cpt_client::env, never as its own string: a
/// renamed variable is then one change in the client, and a copy cannot drift.
#[test]
fn projects_name_cpts_variables_through_the_client() {
    let mut files = Vec::new();
    sources(&projects(), &mut files);
    let names = cpt_env_names();
    let mut found = Vec::new();
    for f in &files {
        let text = fs::read_to_string(f).unwrap();
        for (i, line) in text.lines().enumerate() {
            for n in &names {
                if line.contains(&format!("\"{n}\"")) {
                    found.push(format!("{}:{}: {n}", f.strip_prefix(projects()).unwrap().display(), i + 1));
                }
            }
        }
    }
    assert!(found.is_empty(), "use cpt_client::env for cpt's variables:\n{}", found.join("\n"));
}

/// A project starts cpt only through cpt_client (`call`, `lines`, `send`, `command`, ...),
/// which keeps cpt's environment rules and reads its errors with their kind. Spotted by
/// what a `Command::new` is given: a name that says it is cpt.
#[test]
fn projects_start_cpt_only_through_the_client() {
    let mut files = Vec::new();
    sources(&projects(), &mut files);
    let mut found = Vec::new();
    for f in &files {
        let text = fs::read_to_string(f).unwrap();
        for (i, line) in text.lines().enumerate() {
            let Some(at) = line.find("Command::new(") else { continue };
            let arg = &line[at + "Command::new(".len()..];
            let arg = &arg[..arg.find(')').unwrap_or(arg.len())];
            let names_cpt = arg.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|w| w == "cpt" || w.starts_with("cpt_"));
            if names_cpt {
                found.push(format!("{}:{}: {}", f.strip_prefix(projects()).unwrap().display(), i + 1, line.trim()));
            }
        }
    }
    assert!(found.is_empty(), "start cpt with cpt_client (Cpt::command for a terminal or a stream):\n{}", found.join("\n"));
}

/// The Python programs outside the core (kits, adapters) keep the same rules: no cpt
/// internals or files, cpt's variables only in the Python cpt_client, and they start
/// programs only through that client, except where a reason is written here.
#[test]
fn python_outside_the_core_reaches_cpt_through_its_client() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    // Programs that start something other than cpt, and why.
    let starts_others = [
        ("projects/console/tools/sync-kyberion-ui.py", "git for UI sync"),
        ("projects/playground/calendar/google.py", "calendar command"),
        ("projects/voice/adapters/macos/tts.py", "macOS speech tools"),
        ("projects/cpt-ai/cpt_ai/cli.py", "client transport for raw CLI output"),
        (
            "kits/software-factory/bin/dev-mcp.py",
            "runs the project's declared test and check commands, git, gh and the machine adapter for the development MCP server; never cpt",
        ),
        (
            "kits/meeting-minutes/bin/minutes-relay.py",
            "runs the kit's own segment-monitor on cpt's evidence, and the machine adapter for the battery while a meeting records; never cpt",
        ),
        ("adapters/generation/macos/mflux.py", "becomes mflux (execve) for the generation adapter; never cpt"),
        (
            "adapters/machine/cpt-machine.py",
            "the OS's own tools for the machine adapter (vm_stat, caffeinate, systemd-inhibit) and the program it runs gently; never cpt",
        ),
    ];
    fn python(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.file_name().is_some_and(|n| n == "target" || n == "__pycache__") {
                continue;
            }
            if p.is_dir() {
                python(&p, out);
            } else if p.extension().is_some_and(|x| x == "py") {
                out.push(p);
            }
        }
    }
    for (p, why) in starts_others {
        assert!(root.join(p).is_file() && !why.is_empty(), "{p}: listed as starting a program, but it is gone: take it off the list");
    }
    let mut files = Vec::new();
    python(&root.join("kits"), &mut files);
    python(&root.join("adapters"), &mut files);
    python(&root.join("projects"), &mut files);
    assert!(!files.is_empty(), "no Python found under kits/ or adapters/");
    let names = cpt_env_names();
    let banned = [".cpt/", "audit.jsonl", "index.db", "queue.json", "tree-stores", ".local/state/cpt", ".config/cpt", ".cpt-root.toml", ".label.toml"];
    let mut found = Vec::new();
    for f in &files {
        let rel = f.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        if rel.starts_with("projects/") && rel.contains("/tests/") {
            continue;
        }
        let bytes = fs::read(f).unwrap();
        // A copy of the Python client's files is that file, wherever it lies.
        let canonical = root.join("crates/cpt-client/python").join(f.file_name().unwrap());
        if canonical.is_file() {
            assert!(bytes == fs::read(&canonical).unwrap(), "{rel}: not a copy of {}: copy it over", canonical.display());
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        for (i, line) in text.lines().enumerate() {
            if rel.starts_with("projects/") && ["/Volumes/", "/Users/", "/opt/homebrew/"].iter().any(|p| line.contains(p)) {
                found.push(format!("{rel}:{}: machine-specific path", i + 1));
            }
            for b in banned {
                // The assistant describes public config names in prompts and validates supplied TOML.
                // It must still ask the CLI to discover them on disk.
                if rel == "projects/cpt-ai/scripts/eval_runner.py" && line.contains(".write_text(") && matches!(b, ".label.toml" | ".cpt-root.toml") {
                    // Synthetic sandbox fixture, never used for discovery.
                    continue;
                }
                if rel.starts_with("projects/cpt-ai/")
                    && matches!(b, ".label.toml" | ".cpt-root.toml")
                    && ![".is_file(", ".exists(", ".read_", " / \".", "open("].iter().any(|x| line.contains(x))
                {
                    continue;
                }
                if line.contains(b) {
                    found.push(format!("{rel}:{}: {b}", i + 1));
                }
            }
            for n in &names {
                if line.contains(n.as_str()) {
                    found.push(format!("{rel}:{}: {n} (cpt_client names it)", i + 1));
                }
            }
            let starts = ["subprocess", "os.system(", "os.popen(", "os.exec", "os.spawn"].iter().any(|s| line.contains(s));
            if starts && !starts_others.iter().any(|(p, _)| *p == rel) {
                found.push(format!("{rel}:{}: starts a program (use cpt_client for cpt; list another program with its reason here)", i + 1));
            }
        }
    }
    assert!(found.is_empty(), "Python outside the core reaches into cpt:\n{}", found.join("\n"));
}

/// A project decides whether it runs inside an agent session only by asking cpt
/// (`cpt_client::Cpt::require_operator`, `cpt caller`), never from the session's variables,
/// which a session can remove: cpt also looks at the caller's parents.
#[test]
fn projects_ask_cpt_whether_they_run_in_a_session() {
    let mut files = Vec::new();
    sources(&projects(), &mut files);
    let session = ["env::SESSION", "env::RUN", "env::ROOT", "env::ROLE", "env::AGENT_HOME"];
    let mut found = Vec::new();
    for f in files.iter().filter(|f| !f.components().any(|c| c.as_os_str() == "tests")) {
        let text = fs::read_to_string(f).unwrap();
        // A program's own tests module may set them to try the refusal.
        let text = text.split("#[cfg(test)]").next().unwrap_or_default();
        for (i, line) in text.lines().enumerate() {
            for v in session {
                if line.contains(v) {
                    found.push(format!("{}:{}: {v}", f.strip_prefix(projects()).unwrap().display(), i + 1));
                }
            }
        }
    }
    assert!(found.is_empty(), "ask cpt with cpt_client::Cpt::require_operator instead:\n{}", found.join("\n"));
}

/// The files of unit-test modules declared in their own file (`#[cfg(test)] mod tests;` in
/// `src/autonomy.rs` is `src/autonomy/tests.rs`): test code, like an inline test module.
/// A declaration counts as test code when `#[cfg(test)]` is on the line just before
/// `mod <name>;`, or when it sits inside an inline module so declared. Inline modules are
/// followed by brace depth, so `mod inner { #[cfg(test)] mod t; }` in `a.rs` is `a/inner/t.rs`.
/// A path the same file also declares without it is not skipped: when unsure, the file
/// stays core code.
fn test_module_files(files: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for f in files {
        let text = fs::read_to_string(f).unwrap();
        // A module of `x.rs` (or of `x/mod.rs`, `lib.rs`, `main.rs`) lives in `x/` (or beside it).
        let stem = f.file_stem().unwrap().to_string_lossy();
        let dir = if ["mod", "lib", "main"].contains(&stem.as_ref()) { f.parent().unwrap().to_path_buf() } else { f.with_extension("") };
        for path in test_module_paths(&text) {
            out.push(dir.join(format!("{path}.rs")));
            out.push(dir.join(&path).join("mod.rs"));
        }
    }
    out
}

/// The module paths (`inner/t`) of the file modules `text` declares only under cfg(test).
fn test_module_paths(text: &str) -> Vec<String> {
    // Each `mod <name>;` path with whether every declaration of it is under cfg(test).
    let mut gated: BTreeMap<String, bool> = BTreeMap::new();
    // The open inline modules: name, under cfg(test), and the depth inside their braces.
    let mut inline: Vec<(&str, bool, i32)> = Vec::new();
    let mut depth = 0;
    let mut previous = "";
    let code = blank(text, false);
    for line in code.lines().map(str::trim) {
        let decl = ["mod ", "pub mod ", "pub(crate) mod ", "pub(super) mod "].iter().find_map(|p| line.strip_prefix(p));
        let test = previous == "#[cfg(test)]" || inline.iter().any(|m| m.1);
        let mut opened = None;
        if let Some(rest) = decl {
            if let Some(name) = rest.strip_suffix(';') {
                let path = inline.iter().map(|m| m.0).chain([name]).collect::<Vec<_>>().join("/");
                *gated.entry(path).or_insert(test) &= test;
            } else if let Some(name) = rest.split('{').next().map(str::trim).filter(|n| rest.contains('{') && !n.is_empty()) {
                opened = Some((name, test));
            }
        }
        let before = depth;
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        if let Some((name, test)) = opened {
            inline.push((name, test, before + 1));
        }
        inline.retain(|m| m.2 <= depth);
        previous = line;
    }
    gated.into_iter().filter(|(_, test)| *test).map(|(path, _)| path).collect()
}

/// A file is skipped as unit tests only when its one declaration is under cfg(test): a path
/// declared plainly as well keeps the file core code. A nested module's files are found
/// under its path, whether the cfg(test) is on the declaration or on the inline module.
#[test]
fn only_modules_declared_under_cfg_test_are_skipped_as_tests() {
    let dir = std::env::temp_dir().join(format!("cpt-boundaries-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.rs");
    fs::write(&a, "mod shared;\nmod inner {\n    #[cfg(test)]\n    mod shared;\n}\n#[cfg(test)]\nmod tests;\nmod plain;\n").unwrap();
    let skipped = test_module_files(&[a]);
    fs::remove_dir_all(&dir).unwrap();
    assert!(skipped.contains(&dir.join("a/tests.rs")), "{skipped:?}");
    assert!(skipped.contains(&dir.join("a/inner/shared.rs")), "{skipped:?}");
    assert!(!skipped.contains(&dir.join("a/shared.rs")), "{skipped:?}");
    assert!(!skipped.contains(&dir.join("a/plain.rs")), "{skipped:?}");
}

#[test]
fn nested_test_modules_are_found_by_brace_depth() {
    let text = r##"
mod inner {
    fn f() -> &'static str { "}{" }
    let c = '{';
    #[cfg(test)]
    mod t;
    mod core_code;
    pub(crate) mod deeper {
        // } a brace in a comment
        /* } /* nested */ } */
        let j = r#"{"a":
            1}"#;
        #[cfg(test)]
        mod u;
    }
    mod after_deeper;
}
#[cfg(test)]
mod tests {
    mod helpers;
}
#[cfg(test)]
mod once {}
mod top;
#[cfg(test)]
mod twice;
mod twice;
"##;
    let paths = test_module_paths(text);
    assert_eq!(paths, ["inner/deeper/u", "inner/t", "tests/helpers"], "{paths:?}");
}

/// The core's code (`src/`, its unit tests aside): each line with what it says, its comments
/// (trailing and block ones too) blanked out and its strings kept. Lines left empty are not
/// returned.
fn core_code() -> Vec<(String, usize, String)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    let tests = test_module_files(&files);
    assert!(tests.contains(&src.join("autonomy/tests.rs")), "the unit tests in their own file were not found");
    let mut out = Vec::new();
    for f in files.into_iter().filter(|f| !tests.contains(f)) {
        let rel = f.strip_prefix(&src).unwrap().display().to_string();
        let text = fs::read_to_string(&f).unwrap();
        let code = blank(&text, true);
        // Braces are counted outside comments, strings and chars.
        let braces = blank(&text, false);
        let mut lines = code.lines().zip(braces.lines()).enumerate().peekable();
        while let Some((i, (line, _))) = lines.next() {
            let t = line.trim_start();
            // A unit-test module: skipped to its closing brace.
            if (t.starts_with("#[cfg(test)]") || t.starts_with("#[cfg(all(test,"))
                && lines.peek().is_some_and(|(_, (l, _))| l.trim_start().starts_with("mod ") && l.trim_end().ends_with('{'))
            {
                let mut depth = 0i32;
                for (_, (_, l)) in lines.by_ref() {
                    depth += l.matches('{').count() as i32 - l.matches('}').count() as i32;
                    if depth <= 0 && l.contains('}') {
                        break;
                    }
                }
                continue;
            }
            if t.is_empty() {
                continue;
            }
            out.push((rel.clone(), i + 1, line.to_owned()));
        }
    }
    out
}

/// Who a recorded `by` names, and so what it may decide, is read and written by
/// `cpt_core::actor` alone: a second reading of the text would be a second answer.
#[test]
fn who_acted_is_read_and_written_by_one_implementation() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut code = core_code();
    for dir in ["crates", "projects"] {
        let mut files = Vec::new();
        sources(&repo.join(dir), &mut files);
        for f in files {
            let rel = f.strip_prefix(repo).unwrap().display().to_string().replace('\\', "/");
            if rel.contains("/tests/") || rel == "crates/cpt-core/src/actor.rs" {
                continue;
            }
            let text = blank(&fs::read_to_string(&f).unwrap(), true);
            code.extend(text.lines().enumerate().map(|(i, l)| (rel.clone(), i + 1, l.to_owned())));
        }
    }
    let forms = ["person:", "person via ", "policy:", "agent:", "external:", "program:"];
    let found: Vec<String> = code
        .iter()
        // The desk names the speakers of its own conversations so; they are no `by` of cpt's.
        .filter(|(f, _, _)| !f.starts_with("projects/desk/src/"))
        // A matter's cause is `<kind>:<who>:<time>`, and a delegated session's `--ref` its client.
        .filter(|(_, _, l)| !l.contains("person:{by}:{}") && !l.contains("ext_ref = format!"))
        .filter(|(_, _, l)| forms.iter().any(|x| ["starts_with", "strip_prefix", "format!"].iter().any(|c| l.contains(&format!("{c}(\"{x}")))))
        .map(|(f, n, l)| format!("{f}:{n}: {}", l.trim()))
        .collect();
    assert!(found.is_empty(), "read or write who acted with cpt_core::actor::Actor (cpt_client::actor outside cpt):\n{}", found.join("\n"));
}

/// Text that carries another compartment's information (`cpt_core::carried`) cannot be
/// formatted or serialized (the doc tests there and in `cpt_services::queue::Said` show it does
/// not compile); it comes out only through named functions, each called only where it may be:
/// the person's terminal (`Terminal::person()`), a receiver once recorded as having read where
/// it came from (`.read_by(`, only in `cpt::carried::read_by`), the queue's own file (`.kept()`).
#[test]
fn carried_text_comes_out_only_where_it_may() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut code: Vec<(String, usize, String)> = core_code().into_iter().map(|(f, i, l)| (format!("src/{f}"), i, l)).collect();
    for dir in ["crates/cpt-core/src", "crates/cpt-services/src"] {
        let mut files = Vec::new();
        sources(&root.join(dir), &mut files);
        for f in files {
            let rel = f.strip_prefix(root).unwrap().display().to_string();
            let text = fs::read_to_string(&f).unwrap();
            code.extend(text.lines().enumerate().filter(|(_, l)| !l.trim_start().starts_with("//")).map(|(i, l)| (rel.clone(), i + 1, l.to_owned())));
        }
    }
    let allowed: [(&str, &[&str]); 3] = [
        ("Terminal::person()", &["src/queue.rs", "src/dialog.rs", "crates/cpt-services/src/dialog.rs"]),
        (".read_by(", &["src/carried.rs"]),
        (".kept()", &["crates/cpt-services/src/queue.rs"]),
    ];
    let mut found = Vec::new();
    for (f, i, line) in &code {
        let f = f.replace('\\', "/");
        for (call, places) in &allowed {
            if line.contains(call) && !places.contains(&f.as_str()) {
                found.push(format!("{f}:{i}: {call}"));
            }
        }
    }
    assert!(found.is_empty(), "carried text comes out where it may not; give it to a session with cpt::carried::read_by:\n{}", found.join("\n"));
}

/// The engine declarations and the registry order of the bundled perception engines are
/// the extension's (`crates/cpt-perception`), not the core's. The core admits, audits,
/// sandboxes and runs what the registry returns; it does not spell the bundled `internal:*`
/// entry points itself.
#[test]
fn perception_engine_declarations_are_owned_by_the_bundled_extension() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let extension = fs::read_to_string(root.join("crates/cpt-perception/src/catalog.rs")).unwrap();
    for needed in ["pub fn builtin", "pub fn internal_entry", "uses_internal_command", "engines::table()", "builtin_driver::NAMES"] {
        assert!(extension.contains(needed), "crates/cpt-perception no longer owns {needed}");
    }
    let src = root.join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    let mut found = Vec::new();
    for f in files {
        let text = fs::read_to_string(&f).unwrap();
        for (i, line) in text.lines().enumerate() {
            for name in ["internal:document", "internal:text", "internal:ooxml"] {
                if line.contains(name) {
                    found.push(format!("src/{}:{}: {name}", f.strip_prefix(&src).unwrap().display(), i + 1));
                }
            }
        }
    }
    assert!(found.is_empty(), "the core spells a bundled perception entry point; the name belongs to cpt-perception:\n{}", found.join("\n"));
    let perceive = fs::read_to_string(root.join("src/perceive.rs")).unwrap();
    assert!(perceive.contains("cpt_perception::builtin_with("), "the core does not use the extension's registry");
    assert!(!perceive.contains("builtin_driver::NAMES"), "the core rebuilt the engine registry");
    let adapter_driver = fs::read_to_string(root.join("crates/cpt-adapter/src/driver.rs")).unwrap();
    assert!(
        !adapter_driver.contains("pub mod engines") && !adapter_driver.contains("pub mod builtin"),
        "the adapter ABI crate still owns perception implementations"
    );
}

/// Generation selection, the extension manifest, connection resolution and pricing, and the
/// pure checks phase C moved (a queue answer's gate, a scout draft's refusal and reservation,
/// the verdict and reply lines, more rounds, a matter's key, the classifier's answer, device
/// selection and the recording window) are computed once, in the crates; the core passes
/// them checked data and keeps the I/O. Unit-test modules and comments are not code.
#[test]
fn generation_and_pricing_rules_have_one_implementation_in_the_crates() {
    let rules = [
        "pub enum Preference",
        "pub struct Candidates",
        "pub enum MediaRate",
        "fn name_glob",
        "generation supports bearer key_secret",
        "missing concrete model",
        "invalid generation rate",
        "exts must contain lowercase prompt file extensions",
        "is answered with one of",
        "about another compartment's information",
        "a proposal has PROPOSAL",
        "rights, rules, the judge and the checks",
        "\"verdict {}:\"",
        "give a reason: one line",
        "no plan in the answer",
        "not one of the compartments",
        "configured audio input is ambiguous",
        "outside its approved time window",
        "fn tally(",
        "fn full(",
        "cpt reads no issue of the case until it is fixed",
    ];
    let found: Vec<String> =
        core_code().into_iter().filter_map(|(f, n, line)| rules.iter().find(|r| line.contains(*r)).map(|r| format!("src/{f}:{n}: {r}"))).collect();
    assert!(found.is_empty(), "the core re-implements a rule a crate owns:\n{}", found.join("\n"));
}

/// Hashing, operating-system randomness and bounded reading are safety decisions, so they
/// have one implementation: `cpt_client`. A project or crate uses that implementation (or
/// `cpt`'s re-export), never another copy of the primitive or a second `read_at_most`.
#[test]
fn hashing_randomness_and_bounded_reading_have_one_implementation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace: toml::Table = toml::from_str(&fs::read_to_string(root.join("Cargo.toml")).unwrap()).unwrap();
    for member in workspace["workspace"]["members"].as_array().unwrap() {
        let member = member.as_str().unwrap();
        let rel = if member == "." { ".".to_owned() } else { member.replace('\\', "/") };
        let manifest_path = if member == "." { root.join("Cargo.toml") } else { root.join(member).join("Cargo.toml") };
        let manifest: toml::Table = toml::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
        let mut tables: Vec<(String, toml::Table)> = Vec::new();
        for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
            if let Some(deps) = manifest.get(section).and_then(|d| d.as_table()) {
                tables.push((section.to_owned(), deps.clone()));
            }
        }
        for (target, spec) in manifest.get("target").and_then(|t| t.as_table()).into_iter().flatten() {
            for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
                if let Some(deps) = spec.get(section).and_then(|d| d.as_table()) {
                    tables.push((format!("target.{target}.{section}"), deps.clone()));
                }
            }
        }
        for (section, deps) in tables {
            for (name, spec) in deps {
                let package = spec.get("package").and_then(|p| p.as_str()).unwrap_or(&name);
                let allowed = rel == "crates/cpt-client";
                assert!(
                    !["sha2", "hmac", "getrandom"].contains(&package) || allowed,
                    "{rel}: [{section}] {package}: hashing and randomness are cpt_client's one implementation"
                );
            }
        }
    }

    let mut files = Vec::new();
    for dir in ["src", "crates", "projects", "adapters"] {
        sources(&root.join(dir), &mut files);
    }
    let implementation = "crates/cpt-client/src/lib.rs";
    let files_implementation = "crates/cpt-client/src/files.rs";
    let mut found = Vec::new();
    for file in files {
        let rel = file.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        let code = blank(&fs::read_to_string(&file).unwrap(), true);
        for (n, line) in code.lines().enumerate() {
            if rel != implementation {
                for primitive in ["sha2::", "use sha2;", "use sha2::", "use sha2 ", "extern crate sha2", "getrandom::", "use getrandom"] {
                    if line.contains(primitive) {
                        found.push(format!("{rel}:{}: {primitive}", n + 1));
                    }
                }
            }
            if rel != files_implementation && line.contains("fn read_at_most(") {
                found.push(format!("{rel}:{}: a second read_at_most", n + 1));
            }
        }
    }
    assert!(
        found.is_empty(),
        "use cpt_client::{{sha256_hex, sha256_file, Sha256, random_bytes, random_hex, uuid4}} and cpt_client::files::read_at_most instead:\n{}",
        found.join("\n")
    );
}

/// The hook's core decides in agent-neutral terms. Claude's adapter type, Claude-shaped
/// event answers and the legacy `claude_session` audit field do not appear in `src/`;
/// the one allowed legacy field read is `audit::agent_session`'s compatibility fallback
/// for logs written before the field was renamed.
#[test]
fn the_core_keeps_agent_hooks_agent_neutral() {
    let refused =
        ["builtin::claude::Claude", "builtin::devin::Devin", "claude_stop(", "claude_block(", "claude_deny(", "claude_allow(", "claude_denied_reason("];
    let mut found = Vec::new();
    for (file, n, line) in core_code() {
        for name in refused {
            if line.contains(name) {
                found.push(format!("src/{file}:{n}: {name}"));
            }
        }
        if line.contains("claude_session") && !(file == "audit.rs" && line.contains("line[\"claude_session\"]")) {
            found.push(format!("src/{file}:{n}: claude_session outside audit::agent_session's compatibility fallback"));
        }
    }
    assert!(
        found.is_empty(),
        "the hook core must stay agent-neutral; use the adapter seam (HookEventAnswer, render_event, fallback_deny) or audit::agent_session:\n{}",
        found.join("\n")
    );
}

/// What the core once branched on and now leaves to the extension points (adapters, drivers,
/// the channel program): the core's code names none of these tools again. Where a name must
/// stay, it is listed below with its reason.
#[test]
fn the_core_names_no_tool_it_left_to_an_extension_point() {
    let refused: &[(&str, &str)] = &[
        ("templates/autonomy/fsa/", "bundled control templates belong to cpt-services"),
        ("templates/autonomy/nist/", "bundled control templates belong to cpt-services"),
        ("ppt/slides/slide", "Office archive parsing belongs to cpt-document"),
        ("xl/sharedStrings.xml", "Office archive parsing belongs to cpt-document"),
        ("MediaApi::", "media protocol selection belongs to cpt-perception"),
        ("predictLongRunning", "media API paths belong to cpt-perception"),
        ("item/agentMessage/delta", "conversation events belong to cpt-adapter"),
        ("agent_message_chunk", "conversation events belong to cpt-adapter"),
        ("anthropic.", "model normalization belongs to cpt-adapter"),
        ("Backend::Comfyui", "generation backend names belong to cpt-perception"),
        ("UV_CACHE_DIR", "installer planning belongs to the runtime driver"),
        ("UV_TOOL_DIR", "installer planning belongs to the runtime driver"),
        ("cpt_document::ops::pdf_", "document writes belong to the document extension"),
        ("/usr/bin:/bin", "restricted worker environment belongs to cpt-client"),
        ("pptx_remove_slides(", "slide selection belongs to cpt-document"),
        ("\"z3\"", "solver launch belongs to a proof solver driver"),
        ("\"cvc5\"", "solver launch belongs to a proof solver driver"),
        ("\"/usr/bin/sandbox-exec\"", "sandbox invocation belongs to the confinement driver"),
        ("\"bwrap\"", "sandbox invocation belongs to the confinement driver"),
        ("\"launchctl\"", "host job registration belongs to scheduler drivers"),
        ("\"systemctl\"", "host job registration belongs to scheduler drivers"),
        ("\"schtasks\"", "host job registration belongs to scheduler drivers"),
        ("\"unzip\"", "archive command plans belong to archive drivers"),
        ("\"tar\"", "archive command plans belong to archive drivers"),
        ("\"/bin/kill\"", "process control belongs to the host boundary"),
        // The channel program says where reading starts (cpt.channel/1's cursor).
        (".000000", "a Slack ts made up by the core"),
        // The agents are the adapter registry's (connect::Agent::Builtin(<name>)).
        ("Agent::Claude", "an agent enum"),
        ("Agent::Codex", "an agent enum"),
        ("Agent::Devin", "an agent enum"),
        ("Agent::Grok", "an agent enum"),
        ("Agent::Cursor", "an agent enum"),
        ("Agent::Agy", "an agent enum"),
        ("Agent::Api", "an agent enum"),
        ("BUILT_IN_LLMS", "a list of agents"),
        ("connect::CLAUDE", "an agent's name"),
        ("\"codex\"", "an agent's name"),
        ("starts_with(\"codex", "an agent's arguments chosen by name"),
        ("starts_with(\"CLAUDE", "an agent's variables named by the core"),
        ("starts_with(\"CODEX", "an agent's variables named by the core"),
        // What cpt llms looks for is the adapters' (Adapter::detect).
        ("\"gemini\"", "an agent CLI to detect"),
        ("\"opencode\"", "an agent CLI to detect"),
        ("ANTHROPIC_API_KEY", "a key to detect"),
        ("OPENAI_", "a key to detect or keep from sessions"),
        ("GEMINI_", "a key to detect or keep from sessions"),
        ("CLAUDE_CODE_USE_", "a backend's setting"),
        (".aws/config", "a cloud's profiles"),
        ("\"ollama\"", "a local server"),
        ("\"lmstudio\"", "a local server"),
        ("\"llamacpp\"", "a local server"),
        ("\"thread/start\"", "agent session creation belongs to cpt-adapter"),
        ("\"thread/resume\"", "agent session resumption belongs to cpt-adapter"),
        ("\"clientCapabilities\"", "ACP client initialization belongs to cpt-adapter"),
        ("\"text_elements\"", "agent turn encoding belongs to cpt-adapter"),
        // MCP's protocol version is said once (cpt_adapter::mcp::MCP_PROTOCOL_VERSION).
        ("\"2025-06-18\"", "the MCP protocol version belongs to cpt_adapter::mcp"),
        // The LLM APIs' wire protocols are cpt_adapter::llm_api's.
        ("anthropic-version", "a protocol's header"),
        ("/v1/messages", "a protocol's path"),
        ("/chat/completions", "a protocol's path"),
        ("tool_use_id", "a protocol's message"),
        // Recording, playing and speaking are the drivers' (driver::devices, ::media).
        ("\"ffmpeg", "a media tool"),
        ("\"ffplay", "a media tool"),
        ("FFmpeg", "a media tool"),
        ("avfoundation", "a media tool's device backend"),
        ("AvFoundation", "a media driver named by the core"),
        ("\"dshow\"", "a media tool's device backend"),
        ("\"v4l2\"", "a media tool's device backend"),
        ("\"alsa\"", "a media tool's device backend"),
        // Taking a picture of the screen or a window is the drivers' (driver::devices).
        ("screencapture", "a capture tool"),
        ("osascript", "a window probe's tool"),
        ("xdotool", "a window probe's tool"),
        ("\"grim\"", "a capture tool"),
        // The window that asks for a secret is the drivers' (driver::prompts).
        ("zenity", "a window's tool"),
        ("kdialog", "a window's tool"),
        ("display dialog", "a window's script"),
        ("Windows.Forms", "a window's script"),
        ("CopyFromScreen", "a capture tool's script"),
        ("WAYLAND_DISPLAY", "a capture tool's session"),
        // The tool-runtime records cpt ships are the distribution's (driver::runtimes).
        ("tool-runtimes/ffmpeg", "a bundled tool-runtime record"),
        ("tool-runtimes/whisper_cpp", "a bundled tool-runtime record"),
        // The built-in tool engines are the perception extension's.
        ("\"textutil\"", "an engine's tool"),
        ("\"tesseract\"", "an engine's tool"),
        ("\"pdftotext\"", "an engine's tool"),
        ("\"espeak-ng\"", "an engine's tool"),
        ("\"say\"", "an engine's tool"),
        ("\"apple-vision\"", "an engine chosen by name"),
        ("swiftc", "a helper's compiler"),
        ("import Vision", "a helper's source"),
        // The files an agent loads by itself are its adapter's (Describe::instructions).
        ("CLAUDE.md", "an agent's instruction file"),
        ("CLAUDE.local.md", "an agent's instruction file"),
        (".claude/", "an agent's instruction folder"),
        ("AGENTS.md", "an agent's instruction file"),
        ("GEMINI.md", "an agent's instruction file"),
        ("GROK.md", "an agent's instruction file"),
        ("copilot-instructions", "an agent's instruction file"),
        (".cursorrules", "an agent's instruction file"),
        (".windsurfrules", "an agent's instruction file"),
        (".agents/skills", "an agent's skills folder"),
        // The models' context windows are the adapters' (Describe::model_limits).
        ("claude-opus", "a model's window"),
        ("claude-sonnet", "a model's window"),
        ("claude-haiku", "a model's window"),
        ("starts_with(\"claude-\")", "provider-specific model pricing"),
        ("haiku55", "a model's long-context price"),
        // Where an agent loads MCP servers from is its adapter's (Describe::mcp).
        (".mcp.json", "an agent's project MCP file"),
        ("\"--mcp-config", "an agent's MCP argument"),
        ("--strict-mcp-config", "an agent's MCP argument"),
        // Live audio devices are the CPAL driver's (crates/cpt-cpal).
        ("use cpal", "an audio device library used by the core"),
        ("cpal::default_host", "an audio device library used by the core"),
        ("cpal::Stream", "an audio device library used by the core"),
        ("RingBuffer", "the audio driver's queues used by the core"),
        // Reading MP4 boxes is cpt_adapter::driver::media::mp4's: one reader for every video.
        ("b\"ftyp\"", "an MP4 box read by the core"),
        ("b\"moof\"", "an MP4 box read by the core"),
        ("b\"mdat\"", "an MP4 box read by the core"),
        // Why ffmpeg failed is cpt_adapter::driver::media::diagnose's: the core words the message.
        // ("not authorized" and "in use" are left out: the core says them of other things.)
        ("\"selected framerate\"", "ffmpeg's error read by the core"),
        ("\"permission denied\"", "ffmpeg's error read by the core"),
        ("\"access denied\"", "ffmpeg's error read by the core"),
        ("\"operation not permitted\"", "ffmpeg's error read by the core"),
        ("\"device or resource busy\"", "ffmpeg's error read by the core"),
        // The camera stream's framing is cpt_adapter::driver::media::mpjpeg's.
        ("mpjpeg\"", "a camera stream's format named by the core"),
        ("eq_ignore_ascii_case(\"content-length\")", "a camera frame's header read by the core"),
        // How a local LLM server lists its models is cpt_adapter::detect's.
        ("output_modalities", "a model list's format"),
        // Where an agent keeps its sign-in in the person's home is its adapter's (Describe::home_private).
        (".claude.json", "an agent's settings in the home"),
        ("\".claude\"", "an agent's folder in the home"),
        ("\".codex", "an agent's folder in the home"),
        (".config/devin", "an agent's folder in the home"),
        (".local/share/devin", "an agent's folder in the home"),
        // Which sign-ins' connectors a launch opens, and their lines, are the adapters'
        // (Rules::allow_sign_ins, sign_in_note).
        ("CLAUDE_AI", "a sign-in named by the core"),
        ("CHATGPT", "a sign-in named by the core"),
        ("\"claude.ai:", "an adapter's line on a sign-in"),
        ("\"chatgpt:", "an adapter's line on a sign-in"),
        // How each program writes its MCP servers is cpt_adapter::mcp_configs's.
        ("httpUrl", "a program's MCP server key"),
        ("serverUrl", "a program's MCP server key"),
        ("http_headers", "a program's MCP server key"),
        // The setting that says where an agent's calls go is its adapter's (Describe::endpoint_setting).
        ("builtin::api::Api", "an agent picked out by the core"),
        // The ACP that cpt's own agent serves is read and written by cpt_adapter::ask_event::acp_server.
        ("\"session/new\"", "an ACP method"),
        ("\"session/load\"", "an ACP method"),
        ("\"session/prompt\"", "an ACP method"),
        ("\"session/update\"", "an ACP method"),
        ("\"session/cancel\"", "an ACP method"),
        ("agentCapabilities", "an ACP field"),
        ("loadSession", "an ACP field"),
        ("authMethods", "an ACP field"),
        ("agentInfo", "an ACP field"),
        ("sessionUpdate", "an ACP field"),
        ("toolCallId", "an ACP field"),
        ("\"tool_call_update\"", "an ACP update"),
        ("\"end_turn\"", "an ACP stop reason"),
        // How a Codex turn is cancelled is cpt_adapter::ask_event::rpc's (Kind::cancel): the
        // core keeps the agent's response to the prompt as it is and hands it back.
        ("\"turn/interrupt\"", "a Codex method"),
        ("turnId", "a Codex field"),
        // How each OS's answers about processes read is cpt_adapter::driver::process's.
        ("tasklist", "a process listing's tool and format"),
        ("/proc/", "a process file's path and format"),
        ("CFFIXED_USER_HOME", "an OS's home variable (driver::process::home_aliases)"),
        // Installer packages are cpt_adapter::driver::packages's.
        ("pkgutil", "a package tool"),
        ("/usr/sbin/installer", "a package tool"),
        ("notary service", "a package signature's format"),
        // The OS credential stores are cpt_adapter::driver::secrets's. The calls into the
        // store (`keyring::`) are the core's I/O and stay.
        ("Library/Keychains", "a credential store's files"),
        (".local/share/keyrings", "a credential store's files"),
        ("kwalletd", "a credential store's files"),
        ("login keychain", "a credential store chosen by the core"),
        ("Credential Manager", "a credential store chosen by the core"),
        // How a hook's answer is written, and how an agent's hook payload reads, are the
        // adapters' (Adapter::render, translate_hook, translate_answer; cpt_adapter::claude_*).
        ("\"hookSpecificOutput\"", "a hook answer's shape"),
        ("\"permissionDecision", "a hook answer's shape"),
        ("\"continue\": false", "a hook answer's shape"),
        ("\"continue\":false", "a hook answer's shape"),
        ("\"decision\": \"block\"", "a hook answer's shape"),
        ("\"decision\":\"block\"", "a hook answer's shape"),
        ("\"decision\": \"continue\"", "an agent's hook answer"),
        ("\"decision\":\"continue\"", "an agent's hook answer"),
        ("\"decision\": go_on", "an agent's hook answer chosen by the core"),
        ("\"hookEventName\"", "an agent's hook payload"),
        ("\"conversationId\"", "an agent's hook payload"),
        ("\"toolCall\"", "an agent's hook payload"),
        ("antigravity", "an agent told apart by the core"),
    ];
    // Lines that may still say one of them, and why.
    // None today. Still named in the core because no extension point serves them yet:
    // none either. The screen-capture backends, the agents' instruction
    // files, the models' context limits, the agents' MCP settings and the bundled
    // tool-runtime recipes all moved to the adapters and drivers, and are refused above.
    let allowed: &[(&str, &str, &str)] = &[];
    let code = core_code();
    assert!(code.len() > 10_000 && code.iter().any(|(f, _, l)| f == "perceive.rs" && l.contains("helper(")), "the core's code was not read");
    let mut found = Vec::new();
    for (file, n, line) in code {
        for (name, what) in refused {
            if line.contains(name) && !allowed.iter().any(|(f, a, _)| *f == file && line.contains(a)) {
                found.push(format!("src/{file}:{n}: {name} ({what})"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "the core names a tool an extension point serves; move it behind the adapter, driver or program (or list it here with its reason):\n{}",
        found.join("\n")
    );
}

/// The commands of cpt (the first word), as its usage lists them (`  cpt read|listen ...`).
/// A command its usage does not list is not one a program should build on.
fn core_commands() -> BTreeSet<String> {
    let main = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs")).unwrap();
    main.lines()
        .filter_map(|l| l.strip_prefix("  cpt "))
        .filter_map(|l| l.split([' ', '\t']).next())
        .flat_map(|w| w.split('|'))
        .filter(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'))
        .map(str::to_owned)
        .collect()
}

/// The commands docs/core-surface.md calls stable (between its core-surface markers).
fn stable_commands() -> BTreeSet<String> {
    let doc = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/core-surface.md")).unwrap();
    let (_, rest) = doc.split_once("<!-- core-surface:begin -->").expect("docs/core-surface.md: core-surface:begin");
    let (list, _) = rest.split_once("<!-- core-surface:end -->").expect("docs/core-surface.md: core-surface:end");
    list.split_whitespace().filter(|w| !w.starts_with("```")).map(str::to_owned).collect()
}

/// The flags a program outside the core may pass to each stable command
/// (docs/core-surface.md, between `core-surface-flags` markers): command → flags.
fn stable_flags() -> BTreeMap<String, BTreeSet<String>> {
    let doc = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/core-surface.md")).unwrap();
    let (_, rest) = doc.split_once("<!-- core-surface-flags:begin -->").expect("docs/core-surface.md: core-surface-flags:begin");
    let (list, _) = rest.split_once("<!-- core-surface-flags:end -->").expect("docs/core-surface.md: core-surface-flags:end");
    list.lines()
        .filter(|l| !l.starts_with("```") && !l.trim().is_empty())
        .map(|l| {
            let mut w = l.split_whitespace();
            (w.next().unwrap().to_owned(), w.map(str::to_owned).collect())
        })
        .collect()
}

/// The (command, flag) pairs a program outside the core passes in one list of arguments
/// (`["work", "stats", "--compartment", c]`): the flags in the same brackets as the command.
fn flags_passed(dir: &Path, commands: &BTreeSet<String>, out: &mut BTreeMap<(String, String), String>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if !["target", "tests", "eval", ".venv", "__pycache__"].contains(&name.as_str()) {
                flags_passed(&p, commands, out);
            }
            continue;
        }
        if !(name.ends_with(".rs") || name.ends_with(".py")) {
            continue;
        }
        let text = fs::read_to_string(&p).unwrap_or_default();
        let text = text.split("#[cfg(test)]").next().unwrap_or_default();
        for (i, _) in text.match_indices("[\"") {
            if text[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ']' || c == ')') {
                continue;
            }
            let after = &text[i + 2..];
            let word: String = after.chars().take_while(|c| c.is_ascii_lowercase() || *c == '-').collect();
            if !after[word.len()..].starts_with('"') || !commands.contains(&word) {
                continue;
            }
            let inside = &after[..after.find(']').unwrap_or(after.len())];
            for (j, _) in inside.match_indices("\"--") {
                let flag: String = inside[j + 1..].chars().take_while(|c| c.is_ascii_lowercase() || *c == '-').collect();
                if inside[j + 1 + flag.len()..].starts_with('"') {
                    out.entry((word.clone(), flag)).or_insert_with(|| p.strip_prefix(env!("CARGO_MANIFEST_DIR")).unwrap_or(&p).display().to_string());
                }
            }
        }
    }
}

/// The text of the core's code, for a flag it handles (`"--since-line"`).
fn core_text(dir: &Path, out: &mut String) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            core_text(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push_str(&fs::read_to_string(&p).unwrap_or_default());
        }
    }
}

/// The flags programs outside the core pass are pinned too: each is listed for its command,
/// and each listed one is still handled by the core (matched as "--name", or taken by name by
/// a flag parser and shown in the command's usage).
#[test]
fn projects_pass_only_the_stable_flags() {
    let commands = core_commands();
    let stable = stable_commands();
    let flags = stable_flags();
    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut src = String::new();
    core_text(&base.join("src"), &mut src);
    let mut gone = Vec::new();
    for (c, fs_) in &flags {
        assert!(stable.contains(c), "docs/core-surface.md lists flags of {c}, which is not a stable command");
        // Handled: the core matches "--name", or its flag parser takes "name" and the usage
        // of the command shows --name.
        let usage: String = src.lines().filter(|l| l.starts_with(&format!("  cpt {c} "))).collect();
        let handled = |f: &str| src.contains(&format!("\"{f}\"")) || (src.contains(&format!("\"{}\"", &f[2..])) && usage.contains(f));
        gone.extend(fs_.iter().filter(|f| !handled(f)).map(|f| format!("{c} {f}")));
    }
    assert!(gone.is_empty(), "flags in docs/core-surface.md the core no longer handles:\n{}", gone.join("\n"));
    let mut passed = BTreeMap::new();
    for dir in ["projects", "kits", "adapters"] {
        flags_passed(&base.join(dir), &commands, &mut passed);
    }
    assert!(passed.contains_key(&("work".to_owned(), "--compartment".to_owned())), "{passed:?}");
    // Lists that begin with a word cpt also has but are arguments of another program:
    // (word, flag, file, whose they are).
    const NOT_CPT: [(&str, &str, &str, &str); 1] =
        [("status", "--porcelain", "kits/software-factory/bin/dev-mcp.py", "git status, appended to the git command")];
    for (c, f, file, _) in NOT_CPT {
        let found = passed.remove(&(c.to_owned(), f.to_owned()));
        assert_eq!(found.as_deref(), Some(file), "{c} {f} is no longer passed in {file}: take it out of NOT_CPT");
    }
    let unlisted: Vec<_> =
        passed.iter().filter(|((c, f), _)| !flags.get(c).is_some_and(|l| l.contains(f))).map(|((c, f), p)| format!("{c} {f} (in {p})")).collect();
    assert!(unlisted.is_empty(), "programs outside the core pass flags not in docs/core-surface.md:\n{}", unlisted.join("\n"));
}

/// The cpt commands a program outside the core calls: the first word of each list of
/// arguments it builds (`&["work", ...]`, `vec!["ask", ...]`, Python `["agenda", ...]`) that
/// is a command of cpt. Tests (a `tests/` folder, Rust after `#[cfg(test)]`) are left out.
fn commands_called(dir: &Path, commands: &BTreeSet<String>, out: &mut BTreeMap<String, String>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if !["target", "tests", "eval", ".venv", "__pycache__"].contains(&name.as_str()) {
                commands_called(&p, commands, out);
            }
            continue;
        }
        if !(name.ends_with(".rs") || name.ends_with(".py")) {
            continue;
        }
        let text = fs::read_to_string(&p).unwrap_or_default();
        let text = text.split("#[cfg(test)]").next().unwrap_or_default();
        let mut rest = text;
        while let Some(at) = rest.find("[\"") {
            let after = &rest[at + 2..];
            let word: String = after.chars().take_while(|c| c.is_ascii_lowercase() || *c == '-').collect();
            // `["word"` opens a list (an argument list), not an index into a value (`v["word"]`).
            let before = &text[..text.len() - rest.len() + at];
            let indexes = before.chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ']' || c == ')');
            // A JSON schema's `"required": ["name"]` lists fields, not arguments.
            let schema = before.trim_end().ends_with("\"required\":");
            if !indexes && !schema && after[word.len()..].starts_with('"') && commands.contains(&word) {
                out.entry(word).or_insert_with(|| p.strip_prefix(env!("CARGO_MANIFEST_DIR")).unwrap_or(&p).display().to_string());
            }
            rest = &rest[at + 2..];
        }
    }
}

/// Programs outside the core call only the commands docs/core-surface.md calls stable, and
/// that list names only commands cpt has.
#[test]
fn projects_call_only_the_stable_core_surface() {
    let commands = core_commands();
    assert!(commands.len() > 30 && commands.contains("work") && commands.contains("loop"), "{commands:?}");
    let stable = stable_commands();
    let unknown: Vec<_> = stable.difference(&commands).collect();
    assert!(unknown.is_empty(), "docs/core-surface.md lists commands cpt does not have: {unknown:?}");
    let mut called = BTreeMap::new();
    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    for dir in ["projects", "kits", "adapters"] {
        commands_called(&base.join(dir), &commands, &mut called);
    }
    assert!(called.contains_key("work") && called.contains_key("ask"), "{called:?}");
    let outside: Vec<_> = called.iter().filter(|(c, _)| !stable.contains(*c)).map(|(c, f)| format!("{c} (in {f})")).collect();
    assert!(
        outside.is_empty(),
        "programs outside the core call commands that are not in the stable surface: add them to docs/core-surface.md (with a schema for their output) or use a stable one:\n{}",
        outside.join("\n")
    );
}

/// The core holds no business: what is done around a meeting (when to record it, its
/// minutes, its transcript, its tick) is the projects' (`projects/voice`,
/// `projects/playground`, the meeting-minutes kit). The core keeps the generic,
/// host-enforced capture of a granted or scheduled agenda event (`cpt capture-audio`,
/// `capture-camera`, `capture-window`, the `record` decision), named without the business
/// it serves. Comments and unit tests count too: a word there is where the next business
/// branch starts. Nor does the core define functions named after one agent (`claude_…`):
/// the agents are the adapters'.
#[test]
fn the_core_speaks_no_business_and_names_no_agent_in_its_functions() {
    // (text a line may hold, why): none today. An entry needs its reason and a review.
    let allowed: &[(&str, &str)] = &[];
    let words = ["meeting"];
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    assert!(files.len() > 50, "the core's code was not read");
    let mut found = Vec::new();
    for f in files {
        let rel = f.strip_prefix(&src).unwrap().display().to_string();
        for (i, line) in fs::read_to_string(&f).unwrap().lines().enumerate() {
            let lower = line.to_lowercase();
            let excused = allowed.iter().any(|(a, _)| line.contains(a));
            for w in words {
                if lower.contains(w) && !excused {
                    found.push(format!("src/{rel}:{}: {w}: {}", i + 1, line.trim()));
                }
            }
            if line.contains("fn claude_") && !excused {
                found.push(format!("src/{rel}:{}: a function named after an agent: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(
        found.is_empty(),
        "the core speaks of a business or names an agent in a function (move it to projects/ or an adapter, or list it with its reason):\n{}",
        found.join("\n")
    );
}

#[test]
fn pure_policy_builds_without_the_runtime_or_extensions() {
    let manifest = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-core/Cargo.toml")).unwrap();
    let table: toml::Table = toml::from_str(&manifest).unwrap();
    for key in ["dependencies", "build-dependencies", "target"] {
        assert!(!table.contains_key(key), "keep enforcement inputs in the host: {key}");
    }
}

/// `cpt-core` decides from what the host passes in: the day comes from the host's clock
/// (`clock::today`, never earlier than the audit log), so the crate reads no clock, file,
/// environment or process. It is `#![no_std]` (with `alloc`), so the compiler refuses any of
/// them; `std` is linked for the test harness only. What the grace allows is decided there only.
#[test]
fn pure_policy_reads_no_clock_and_decides_the_grace_alone() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lib = fs::read_to_string(root.join("crates/cpt-core/src/lib.rs")).unwrap();
    // The crate attributes come before the first item: `#![no_std]` must be among them.
    let attrs: Vec<&str> = lib.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("//")).take_while(|l| l.starts_with("#![")).collect();
    assert!(
        attrs.contains(&"#![no_std]"),
        "crates/cpt-core/src/lib.rs must start with #![no_std]: the compiler keeps the file system, processes and the clock out"
    );
    for entry in fs::read_dir(root.join("crates/cpt-core/src")).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        for (i, line) in lines.iter().enumerate() {
            if line.contains("extern crate std") {
                assert!(
                    i > 0 && lines[i - 1] == "#[cfg(test)]",
                    "{}:{}: std is linked outside #[cfg(test)]: the host passes the day and the data in",
                    path.display(),
                    i + 1
                );
            }
        }
    }
    let host = fs::read_to_string(root.join("src/expiry.rs")).unwrap();
    assert!(!host.contains("GRACE_TOOLS.contains"), "src/expiry.rs decides the grace again: call cpt_core::expiry::allows");
}

/// The modules each path from `std`, `cpt_client` or `cpt_core` in `code` (comments and
/// strings blanked) starts with: `std::fs::read` gives `std::fs`, `use std::{env, fmt}` gives
/// `std::env` and `std::fmt`, `std::{self}` gives `std::self`, a glob `std::*`.
fn crate_modules(code: &str) -> Vec<String> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    for root in ["std", "cpt_client", "cpt_core"] {
        let pattern = format!("{root}::");
        for (i, _) in code.match_indices(&pattern) {
            if code[..i].chars().next_back().is_some_and(ident) {
                continue;
            }
            let rest = code[i + pattern.len()..].trim_start();
            if let Some(group) = rest.strip_prefix('{') {
                // Each item's first name, split at the commas outside nested braces.
                let mut depth = 0;
                let mut items = vec![String::new()];
                for c in group.chars() {
                    match c {
                        '}' if depth == 0 => break,
                        ',' if depth == 0 => items.push(String::new()),
                        _ => {
                            depth += i32::from(c == '{') - i32::from(c == '}');
                            items.last_mut().unwrap().push(c);
                        }
                    }
                }
                for item in items {
                    let name: String = item.trim_start().chars().take_while(|&c| ident(c) || c == '*').collect();
                    if !name.is_empty() {
                        out.push(format!("{root}::{name}"));
                    }
                }
            } else {
                let name: String = rest.chars().take_while(|&c| ident(c) || c == '*').collect();
                out.push(format!("{root}::{name}"));
            }
        }
    }
    out
}

/// What cpt-work may not name: in `code` (comments and strings blanked), each path from
/// `std`, `cpt_client` or `cpt_core` to a module not in `allowed`, a rename of one of those
/// crates, the clock, and the path probes that read the file system.
fn work_refusals(code: &str, allowed: &[&str]) -> Vec<String> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut found: Vec<String> = crate_modules(code).into_iter().filter(|m| !allowed.contains(&m.as_str())).collect();
    let words: Vec<&str> = code.split(|c: char| !ident(c)).filter(|w| !w.is_empty()).collect();
    for w in words.windows(2) {
        if ["std", "cpt_client", "cpt_core"].contains(&w[0]) && w[1] == "as" {
            found.push(format!("{} renamed", w[0]));
        }
    }
    for word in ["SystemTime", "Instant", "now_unix"] {
        if words.contains(&word) {
            found.push(word.to_owned());
        }
    }
    for probe in ["exists", "try_exists", "metadata", "symlink_metadata", "read_dir", "read_link", "canonicalize", "is_file", "is_dir", "is_symlink"] {
        if code.contains(&format!(".{probe}(")) {
            found.push(format!(".{probe}("));
        }
    }
    found
}

/// The modules cpt-work may reach in `std`, `cpt_client` and `cpt_core`: none reads a file,
/// the environment, a process or the clock.
const WORK_MODULES: [&str; 13] = [
    "std::fmt",
    "std::collections",
    "std::path",
    "std::ops",
    "std::mem",
    "std::iter",
    "cpt_client::name",
    "cpt_client::sha256_hex",
    "cpt_client::clip",
    "cpt_client::duration",
    "cpt_core::actor",
    "cpt_core::pattern",
    "cpt_core::clock",
];

#[test]
fn the_cpt_work_guard_sees_grouped_renamed_and_probing_spellings() {
    let code =
        "use std::{env, fs as f, collections::{BTreeMap, x::y}, self};\nlet t = std::time::Instant; use cpt_client::*; nostd::fs; ::cpt_core::clock::parse";
    assert_eq!(crate_modules(code), ["std::env", "std::fs", "std::collections", "std::self", "std::time", "cpt_client::*", "cpt_core::clock"]);
    for (code, refused) in [
        ("use std::{fs};", "std::fs"),
        ("use std::{collections::BTreeMap, env};", "std::env"),
        ("use std::fs as f;", "std::fs"),
        ("use std as s; s::fs::read(p);", "std renamed"),
        ("extern crate std as s;", "std renamed"),
        ("use cpt_client::files::read_text_at_most;", "cpt_client::files"),
        ("std::thread::sleep(d);", "std::thread"),
        ("use std::io::stdin;", "std::io"),
        ("let n = clock.now_unix();", "now_unix"),
        ("if Path::new(p).exists() {}", ".exists("),
    ] {
        let code = blank(code, false);
        assert!(work_refusals(&code, &WORK_MODULES).iter().any(|f| f == refused), "{code}: {:?}", work_refusals(&code, &WORK_MODULES));
    }
    let fine = blank("use std::collections::{BTreeMap, BTreeSet}; // std::fs\nlet s = \"std::env\"; cpt_core::clock::parse(x)", false);
    assert_eq!(work_refusals(&fine, &WORK_MODULES), Vec::<String>::new());
}

/// `cpt-work` restores state from what the host passes in: the decisions ledger's lines come
/// from the host's reading of the audit log, and the views' times as values. The crate reads
/// no clock, file, environment or process (a line's own times are read by `cpt_core::clock`).
///
/// An allow-list ([`WORK_MODULES`]): every path from `std`, `cpt_client` (which cpt-work
/// links, and which reads files) or `cpt_core` names one of its modules, so a new one is a
/// visible edit there. None of those crates is renamed, and the clock and the path probes
/// are not named. Every file under crates/cpt-work/src is read.
#[test]
fn work_replay_reads_no_clock_or_file() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(&root.join("crates/cpt-work/src"), &mut files);
    assert!(files.len() > 3, "cpt-work's sources were not found");
    let mut found = Vec::new();
    for path in &files {
        let rel = path.strip_prefix(root).unwrap().display().to_string();
        let code = blank(&fs::read_to_string(path).unwrap(), false);
        found.extend(work_refusals(&code, &WORK_MODULES).into_iter().map(|f| format!("{rel}: {f}")));
    }
    assert!(
        found.is_empty(),
        "cpt-work reads only what the host passes in (the host reads the ledger and passes the times in); a module of std, cpt_client or cpt_core that reads nothing is added to WORK_MODULES:\n{}",
        found.join("\n")
    );
}

/// Whether a rule decides is one pure function, `cpt::autonomy` kernel's `decide`, of the
/// policy, the ask, the facts the host gathered (`gather`: the ledger, the holds, the keys'
/// records) and the time as a value; the host records under the lock (`record`). The
/// kernel and the matching and hours it calls read no file or clock and take no lock: they
/// name no path, no `fs`, no environment, no process, no platform, no clock reading and no
/// lock, and call none of the host's readers. Comments are not code.
#[test]
fn the_autonomy_kernel_decides_from_values_alone() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    for file in ["src/autonomy/kernel.rs", "src/autonomy/matching.rs", "src/autonomy/zone.rs"] {
        let code = blank(&fs::read_to_string(root.join(file)).unwrap(), false);
        let words: BTreeSet<&str> = code.split(|c: char| !ident(c)).collect();
        for io in ["Path", "PathBuf", "fs", "env", "Command", "platform", "lock", "lock_file", "now_unix", "SystemTime", "Instant"] {
            assert!(!words.contains(io), "{file} names {io}: the host gathers the facts and passes the time in (src/autonomy/decide.rs gather)");
        }
        for reader in ["ledger", "holds", "held", "kept", "records", "weakest"] {
            let call = format!("{reader}(");
            let called = code.match_indices(&call).any(|(i, _)| !code[..i].chars().next_back().is_some_and(ident));
            assert!(!called, "{file} calls {reader}(: read it in gather and pass it in Facts");
        }
    }
}

/// The CPAL device driver is the only crate that knows CPAL. The host reaches it through
/// the features `cpal-input` and `cpal-playback` (on by default), and names neither CPAL nor
/// its queues in any dependency table, so the core cannot use them even without `use cpal`.
/// On Linux CPAL needs ALSA, to build and to start: only `cpal-alsa` brings it, never a default.
#[test]
fn live_audio_devices_are_reached_only_through_the_cpal_driver() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let host = fs::read_to_string(root.join("Cargo.toml")).unwrap().parse::<toml::Table>().unwrap();
    let mut tables = vec![("dependencies".to_owned(), &host["dependencies"])];
    for key in ["dev-dependencies", "build-dependencies"] {
        tables.extend(host.get(key).map(|t| (key.to_owned(), t)));
    }
    for (target, spec) in host.get("target").and_then(|t| t.as_table()).into_iter().flatten() {
        for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
            tables.extend(spec.get(key).map(|t| (format!("target.{target}.{key}"), t)));
        }
    }
    for (table, deps) in tables {
        for (name, spec) in deps.as_table().unwrap() {
            let package = spec.get("package").and_then(|s| s.as_str()).unwrap_or(name);
            assert!(!["cpal", "rtrb"].contains(&package), "the host depends on {package} in [{table}]; live audio belongs to crates/cpt-cpal");
        }
    }
    let driver = &host["dependencies"]["cpt-cpal"];
    assert_eq!(driver.get("optional").and_then(|o| o.as_bool()), Some(true), "cpt-cpal must stay behind a feature");
    let features = host["features"].as_table().unwrap();
    for feature in ["cpal-input", "cpal-playback"] {
        assert_eq!(features[feature].as_array().unwrap(), &vec![toml::Value::from("dep:cpt-cpal")], "{feature}");
        assert!(features["default"].as_array().unwrap().contains(&toml::Value::from(feature)), "{feature} is no longer on by default");
    }
    let enabling: Vec<_> = features
        .iter()
        .filter(|(_, v)| v.as_array().unwrap().iter().any(|f| f.as_str().is_some_and(|f| f.contains("cpt-cpal"))))
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(enabling, ["cpal-alsa", "cpal-input", "cpal-playback"], "only the CPAL features build the driver");
    assert_eq!(features["cpal-alsa"].as_array().unwrap(), &vec![toml::Value::from("cpt-cpal?/alsa")]);
    assert!(!features["default"].as_array().unwrap().contains(&toml::Value::from("cpal-alsa")), "a default build must not need ALSA");
    assert!(driver.get("features").is_none(), "the host's cpt-cpal dependency must not turn alsa on");
    let manifest = fs::read_to_string(root.join("crates/cpt-cpal/Cargo.toml")).unwrap().parse::<toml::Table>().unwrap();
    let targets = manifest["target"].as_table().unwrap();
    for table in std::iter::once(&manifest["dependencies"]).chain(targets.values().map(|t| &t["dependencies"])) {
        for (name, _) in table.as_table().unwrap() {
            assert!(["cpal", "rtrb", "cpt-adapter", "cpt-client", "serde_json"].contains(&name.as_str()), "unexpected cpt-cpal dependency {name}");
        }
    }
    assert!(manifest["dependencies"].get("cpal").is_none(), "cpal for every system would bring ALSA to Linux");
    let linux = &targets["cfg(target_os = \"linux\")"]["dependencies"]["cpal"];
    assert_eq!(linux.get("optional").and_then(|o| o.as_bool()), Some(true), "cpal on Linux must stay behind alsa");
    assert!(manifest["features"].get("default").is_none(), "cpt-cpal turns nothing on by itself");
}

/// The shared crates the host moved its pure computation into depend on no host, extension
/// or runtime crate: `cpt-adapter` (pricing, usage globs) only on cpt-core, Serde, serde_json and toml.
/// Siblings never depend on each other; both service crates may depend on `cpt-core`, the
/// bottom crate, which holds the one date arithmetic (`cpt_core::clock`) they share.
#[test]
fn shared_services_have_no_host_or_extension_dependencies() {
    for (service, allowed) in [
        ("cpt-work", &["cpt-client", "cpt-core", "serde", "serde_json", "toml"][..]),
        ("cpt-services", &["cpt-core", "serde", "serde_json"][..]),
        ("cpt-adapter", &["cpt-core", "serde", "serde_json", "toml"][..]),
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates").join(service).join("Cargo.toml");
        let manifest = fs::read_to_string(path).unwrap().parse::<toml::Table>().unwrap();
        for (name, spec) in manifest["dependencies"].as_table().unwrap() {
            let package = spec.get("package").and_then(|s| s.as_str()).unwrap_or(name);
            assert!(allowed.contains(&package), "unexpected {service} dependency {package}");
        }
    }
}

/// Workspace crates depend on one another by path and are unpublished.
#[test]
fn no_workspace_crate_is_published() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace: toml::Table = toml::from_str(&fs::read_to_string(root.join("Cargo.toml")).unwrap()).unwrap();
    for member in workspace["workspace"]["members"].as_array().unwrap() {
        let path = root.join(member.as_str().unwrap()).join("Cargo.toml");
        let manifest: toml::Table = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(manifest["package"].get("publish"), Some(&toml::Value::Boolean(false)), "{}: write publish = false", path.display());
    }
}

/// A program on PATH is found by one implementation, `cpt_client::platform::find_on`: what
/// cpt checks before it lets a program run (an extension grant's words, a pin) is then what
/// it starts. Splitting PATH elsewhere is allowed only where nothing is looked up.
#[test]
fn a_program_on_path_is_found_by_one_implementation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let allowed = [
        ("crates/cpt-client/src/platform.rs", "the lookup itself"),
        ("src/runtime.rs", "`path_for` builds a PATH; it looks nothing up"),
        ("projects/browser/src/cdp.rs", "walks PATH folder by folder, each name through find_on"),
    ];
    let mut files = Vec::new();
    for dir in ["src", "crates", "projects", "adapters"] {
        sources(&root.join(dir), &mut files);
    }
    let found: Vec<String> = files
        .iter()
        .filter(|f| fs::read_to_string(f).unwrap().contains("split_paths("))
        .map(|f| f.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"))
        .filter(|f| !allowed.iter().any(|(a, _)| a == f))
        .collect();
    assert!(found.is_empty(), "PATH is split outside cpt_client::platform::find_on: {found:?}");
}

/// Why a ratchet's count is exact, not a ceiling: a read removed must lower the constant in
/// the same change, so the room it left cannot be taken by a new read without anyone seeing.
const EXACT: &str = "The count is exact: lower (or, for a reviewed new read, raise) the constant to the count found, in the same change. \
Two changes that each lower it by one merge without a text conflict and then fail together on main: set it to the count found after the merge.";

/// The core's whole-file reads only become fewer: a new one reads what comes, however
/// large. Read through `cpt_client::files::read_at_most`, `read_file_at_most`,
/// `read_text_at_most` or `read_line_at_most` instead, with a limit. A whole HTTP answer as
/// text is read by `webread::body_text`, with a limit, and counted there once.
#[test]
fn unbounded_reads_in_the_core_do_not_grow() {
    const COUNT: usize = 123;
    let found: Vec<String> = core_code()
        .into_iter()
        .flat_map(|(file, n, line)| {
            let count = line.matches("read_to_string(").count() + line.matches("fs::read(").count();
            std::iter::repeat_n(format!("{file}:{n}"), count)
        })
        .collect();
    assert_eq!(
        found.len(),
        COUNT,
        "unbounded reads in src/: {} found, COUNT says {COUNT}. A new read reads with a limit through cpt_client::files (read_at_most, read_file_at_most, read_text_at_most, read_line_at_most) instead. {EXACT}\n{}",
        found.len(),
        found.join("\n")
    );
}

/// What cpt says to whoever operates it goes through `cpt::diag` (`cpt_client::diag`): the
/// sentence at a terminal, one `cpt.diagnostic/1` line with the time, the run and the
/// compartment anywhere else, and `CPT_LOG` deciding how much. A bare `eprintln!` has none
/// of that. Those left are not diagnostics: the screens a person reads and answers at a
/// terminal (`cli/start.rs`, the review and release of `cli/work.rs`), a hook's answer to
/// its agent (`cli/launch.rs`), the last words of a command that then exits with an error
/// (`main.rs`, `mcp_bridge.rs`), and the evaluation program's progress (`bin/cpt-eval.rs`).
#[test]
fn bare_diagnostics_in_the_core_do_not_grow() {
    const COUNT: usize = 55;
    let found: Vec<String> =
        core_code().into_iter().flat_map(|(file, n, line)| std::iter::repeat_n(format!("{file}:{n}"), line.matches("eprintln!(").count())).collect();
    assert_eq!(
        found.len(),
        COUNT,
        "eprintln! in src/: {} found, COUNT says {COUNT}. A warning or a notice is said with cpt::diag::warn or note (debug for what only helps find a fault). {EXACT}\n{}",
        found.len(),
        found.join("\n")
    );
}

/// How many times `line` turns an error into its bare text: `map_err(|e| e.to_string())`,
/// whatever the closure's argument is called.
fn bare_error_texts(line: &str) -> usize {
    line.split("map_err(|")
        .skip(1)
        .filter(|rest| {
            rest.split_once("| ").is_some_and(|(arg, body)| !arg.is_empty() && body.strip_prefix(arg).is_some_and(|b| b.starts_with(".to_string())")))
        })
        .count()
}

#[test]
fn a_bare_error_text_is_seen_whatever_its_argument_is_called() {
    assert_eq!(bare_error_texts("fs::read(p).map_err(|e| e.to_string())?"), 1);
    assert_eq!(bare_error_texts("a.map_err(|err| err.to_string()).and(b.map_err(|error| error.to_string()))"), 2);
    assert_eq!(bare_error_texts(r#"fs::read(p).map_err(|e| format!("cannot read: {e}"))"#), 0);
    assert_eq!(bare_error_texts(r#"fs::read(p).map_err(cpt_client::files::failed("read", p))"#), 0);
    assert_eq!(bare_error_texts("x.map_err(|e| other.to_string())"), 0);
}

/// An io error's own text (`Permission denied (os error 13)`) names neither the file nor
/// what was tried, and `map_err(|e| e.to_string())` passes on only that. Their number may
/// only fall. For an io error about a path, say it with `cpt_client::files::failed`
/// (`cannot read <path>: <why>`); for a label, `cpt::label::unread`. Those left turn other
/// errors into text (serde, TOML, SQLite, Cedar), or are io errors where no path is at hand
/// (a file handle, a pipe, a temporary folder not yet named, this program's own path).
#[test]
fn bare_error_texts_in_the_core_do_not_grow() {
    const COUNT: usize = 269;
    let found: Vec<String> = core_code().into_iter().flat_map(|(file, n, line)| std::iter::repeat_n(format!("{file}:{n}"), bare_error_texts(&line))).collect();
    assert_eq!(
        found.len(),
        COUNT,
        "map_err(|e| e.to_string()) in src/: {} found, COUNT says {COUNT}. An io error about a path is said with cpt_client::files::failed(verb, path). {EXACT}\n{}",
        found.len(),
        found.join("\n")
    );
}

/// Reading a stream to its end, or a line of it, holds what it sends however long it is:
/// `.lines()` on a reader (`BufReader::new(..)`, a locked stdin), `read_to_end(`,
/// `read_line(` and `from_reader(` (serde reading a stream whole) in src/ outside tests.
/// Their number may only fall: read with a limit through cpt_client::files (`read_at_most`,
/// `read_line_at_most`), or run a program with `runtime::run_bounded`, which keeps a bounded
/// part of its output and says when it cut.
///
/// Not seen: `std::io::copy` into a Vec, and a `BufReader::new` and its `.lines()` on
/// different lines. The copies in src/ go into a hasher or a sink, which keep nothing.
#[test]
fn unbounded_stream_reads_in_the_core_do_not_grow() {
    const COUNT: [(&str, usize); 4] = [("lines() on a reader", 0), ("read_to_end(", 6), ("read_line(", 8), ("from_reader(", 0)];
    let mut found: [Vec<String>; 4] = Default::default();
    for (file, n, line) in core_code() {
        let reader_lines = line.matches(".lock().lines()").count() + usize::from(line.contains("BufReader::new(") && line.contains(".lines()"));
        let counts = [reader_lines, line.matches("read_to_end(").count(), line.matches("read_line(").count(), line.matches("from_reader(").count()];
        for (i, count) in counts.into_iter().enumerate() {
            found[i].extend(std::iter::repeat_n(format!("{file}:{n}"), count));
        }
    }
    let off: Vec<String> = COUNT
        .iter()
        .zip(&found)
        .filter(|((_, count), f)| f.len() != *count)
        .map(|((what, count), f)| format!("{} {what}, COUNT says {count}:\n{}", f.len(), f.join("\n")))
        .collect();
    assert!(
        off.is_empty(),
        "unbounded stream reads in src/ changed. A new one reads with a limit through cpt_client::files (read_at_most, read_line_at_most) or runs the program with runtime::run_bounded. {EXACT}\n{}",
        off.join("\n")
    );
}

/// What `Command::new(` is given on each of `line`'s calls: the text up to its closing parenthesis.
fn command_new_args(line: &str) -> Vec<String> {
    line.match_indices("Command::new(")
        .map(|(i, m)| {
            let rest = &line[i + m.len()..];
            let mut depth = 1;
            let end = rest
                .char_indices()
                .find(|(_, c)| {
                    depth += match c {
                        '(' => 1,
                        ')' => -1,
                        _ => 0,
                    };
                    depth == 0
                })
                .map_or(rest.len(), |(j, _)| j);
            rest[..end].to_owned()
        })
        .collect()
}

/// Every program the core starts is resolved first, by `cpt_client::platform::program` (or
/// what is built on it: `program_on_path`, `Facts::find_on`, `adapter::program_to_run`,
/// `pinned::pinned_command`), and started by that absolute path: what cpt checked is what
/// runs, never what the OS finds for a name. `Command::new(` in src/ outside tests is given
/// only a value on this list, each with why it is resolved. A new start resolves its program
/// the same way and is added here.
#[test]
fn every_program_the_core_starts_is_resolved_first() {
    let allowed: &[(&str, &str, &str)] = &[
        ("act.rs", r#"spec["command"].as_str().ok_or("no command")?"#, "cpt's own bridge: the current_exe() connect::for_session was given"),
        ("agent.rs", "program", "platform::program, on the MCP server's PATH; key_command on this process's"),
        ("analyze.rs", "program", "platform::program_on_path, for the built-in and the operator's solvers"),
        ("ask.rs", "r.cpt_exe", "cpt itself (current_exe)"),
        ("bin/cpt-eval.rs", "cpt_bin", "cpt beside cpt-eval (current_exe's folder)"),
        ("boxed.rs", r#""""#, "a placeholder swapped in for the command taken out; never started"),
        ("boxed.rs", "resolved", "cpt __session: platform::program_on_path"),
        ("boxed.rs", "exe()?", "cpt itself (CPT_EXE or current_exe), a terminal's watcher"),
        ("channel.rs", "cpt_client::platform::program(prog, path.as_deref())?", "an unpinned backend, on the PATH it gets"),
        ("cli/intake.rs", "cpt_client::platform::program_on_path(&argv[0])?", "the host scheduler's program"),
        ("cli/launch.rs", "&program", "adapter::program_to_run"),
        ("detect.rs", "bin", "a candidate from Facts::find_on or adapter::installed_at"),
        ("device.rs", "program", "platform::program_on_path"),
        ("egress.rs", "exe", "cpt itself (current_exe)"),
        ("external_setup.rs", "owner_bin", "cpt_client::platform::find_on (OwnerCli resolved from PATH)"),
        ("gate.rs", "program", "platform::program_on_path"),
        ("hosted.rs", "&self.program", "adapter::program_to_run"),
        ("loops.rs", "&l.program", "a loop's program, refused at load unless absolute"),
        ("mcp_bridge.rs", "program", "platform::program, on the connector's PATH"),
        ("perceive.rs", "program", "Registry::on_path (a helper's compiler)"),
        ("platform.rs", "program", "quiet: platform::program_on_path; the sandbox runners: argv[0] is the sandbox driver's bin, which Sandbox::resolve found through Facts::find (or seatbelt's absolute path)"),
        ("platform.rs", "&argv[0]", "shell(): the OS's shell, /bin/sh, or cmd.exe, which Windows takes from its system folder"),
        ("platform.rs", "bin", "Sandbox::resolve's lookup: Facts::find, canonicalized"),
        ("runtime.rs", "&program", "Registry::find: a managed tool's own file, or Facts::find"),
        ("runtime.rs", "program", "Facts::find"),
        ("runtime.rs", "p", "Facts::find"),
        ("runtime.rs", "&argv[0]", "the package driver's absolute /usr/sbin/pkgutil and /usr/bin/sudo"),
        ("runtime.rs", "cpt_client::platform::program_exts(&list[0], path, exts)?", "the archive driver's program"),
        ("runtime.rs", "cpt_client::platform::program_exts(&unpack[0], path, exts)?", "the archive driver's program"),
        ("seam/media.rs", "executable", "the media settings' program, taken only as an absolute path to a file"),
        ("secret_window.rs", "&self.program", "platform::program, when the window is chosen"),
        ("update.rs", "cpt_client::platform::program_on_path(&argv[0])?", "the absolute check program after expanding the update target"),
        ("seam/snapshot.rs", "cpt_client::platform::program_on_path(&argv[0])?", "the capture backend's program"),
    ];
    let mut found = Vec::new();
    let mut used = BTreeSet::new();
    for (file, n, line) in core_code() {
        // A renamed Command (`use std::process::Command as Cmd`) would start programs this
        // list does not see.
        if line.contains("Command as ") {
            found.push(format!("src/{file}:{n}: Command renamed; call it Command"));
        }
        for arg in command_new_args(&line) {
            match allowed.iter().position(|(f, a, _)| *f == file && *a == arg) {
                Some(i) => {
                    used.insert(i);
                }
                None => found.push(format!("src/{file}:{n}: Command::new({arg})")),
            }
        }
    }
    assert!(
        found.is_empty(),
        "a program is started by a value not known to be resolved: resolve it with cpt_client::platform::program (program_on_path) and start that path, then list it here with why:\n{}",
        found.join("\n")
    );
    let stale: Vec<_> = allowed.iter().enumerate().filter(|(i, _)| !used.contains(i)).map(|(_, (f, a, _))| format!("{f}: {a}")).collect();
    assert!(stale.is_empty(), "listed but no longer in src/: {stale:?}");
}

#[test]
fn the_argument_of_command_new_is_read_to_its_closing_parenthesis() {
    assert_eq!(command_new_args(r#"let c = Command::new(f(a, b)?).arg(x); tokio::process::Command::new("z");"#), ["f(a, b)?", r#""z""#]);
}

#[test]
fn file_locks_in_the_core_go_through_platform_locked() {
    let mut found = Vec::new();
    for (file, n, line) in core_code() {
        for forbidden in ["lock.lock(", "file.lock(", "f.lock(", ".try_lock("] {
            if line.contains(forbidden) {
                found.push(format!("src/{file}:{n}: {forbidden}"));
            }
        }
    }
    assert!(found.is_empty(), "use crate::platform::lock_file / try_lock_file (Locked, Model M8):\n{}", found.join("\n"));
}

#[test]
fn client_sources_are_self_contained_and_driver_settings_come_from_the_host() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for dir in ["crates/cpt-client/src", "crates/cpt-adapter/src", "crates/cpt-perception/src"] {
        let mut files = Vec::new();
        sources(&root.join(dir), &mut files);
        for file in files {
            let text = fs::read_to_string(&file).unwrap();
            for line in text.lines() {
                assert!(!(line.contains("#[path") && line.contains("../")), "{}: {line}", file.display());
                if !dir.contains("cpt-client") {
                    assert!(!line.contains("env::var"), "{}: {line}", file.display());
                }
            }
        }
    }
}

#[test]
fn rpc_and_document_commands_require_host_capabilities() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in ["crates/cpt-document/src/command.rs", "crates/cpt-adapter/src/ask_event/rpc.rs"] {
        let source = fs::read_to_string(root.join(file)).unwrap();
        let code = blank(&source, false);
        for dependency in crate_modules(&code) {
            assert!(matches!(dependency.as_str(), "std::path" | "std::collections"), "{file} needs a host capability for {dependency}");
        }
        assert!(!code.contains("env!(") && !code.contains("option_env!("), "{file} reads build environment");
    }
    // Only the adapter maps concrete protocol variants to session semantics.
    let ask = fs::read_to_string(root.join("src/ask.rs")).unwrap();
    let production = blank(ask.split("#[cfg(test)]").next().unwrap(), false);
    assert!(!production.contains("AskProtocol::"));
    for call in production.split("RpcKind::").skip(1) {
        assert!(call.starts_with("for_protocol("), "RPC variant leaked into the session host");
    }
}

/// Which OS cpt runs on is asked of `platform` (and what differs per OS is the adapters' and
/// drivers'), not decided where a feature is written. The few `cfg!` decisions left outside
/// it are counted, so none is added: put a new one in `src/platform.rs`, or behind an
/// adapter or a driver.
#[test]
fn the_core_decides_the_os_in_platform() {
    let allowed: BTreeMap<&str, usize> = [("ask.rs", 1), ("boxed.rs", 1), ("life.rs", 1), ("cli/start.rs", 1)].into_iter().collect();
    let mut counted: BTreeMap<String, usize> = BTreeMap::new();
    let mut found = Vec::new();
    for (file, n, line) in core_code() {
        if file == "platform.rs" {
            continue;
        }
        let decisions = line.matches("cfg!(").filter(|_| ["windows", "unix", "target_os", "target_family"].iter().any(|os| line.contains(os))).count();
        if decisions > 0 {
            *counted.entry(file.clone()).or_default() += decisions;
        }
        // Where an OS keeps its applications is the registry's to say (cpt_adapter::external_clients).
        if line.contains("\"/Applications") {
            found.push(format!("src/{file}:{n}: a path of one OS"));
        }
    }
    for (file, n) in &counted {
        let most = allowed.get(file.as_str()).copied().unwrap_or(0);
        if *n > most {
            found.push(format!("src/{file}: {n} cfg!(<os>) decisions, at most {most}"));
        }
    }
    assert!(found.is_empty(), "the core decides the OS outside src/platform.rs:\n{}", found.join("\n"));
    assert!(
        counted.values().sum::<usize>() >= 1 && core_code().iter().any(|(f, _, l)| f == "platform.rs" && l.contains("cfg!(target_os")),
        "the core's code was not read"
    );
}

/// A file of more than 1,000 lines is hard to review as a whole, most of all where it decides
/// a permission. Their number in src/ only falls: a new part goes into a module of its own
/// (`src/<module>/<part>.rs`), and a file that grows past the limit is split first, as a pure
/// move in a change of its own.
#[test]
fn long_files_in_the_core_do_not_grow_in_number() {
    const LINES: usize = 1000;
    const COUNT: usize = 20;
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let mut found: Vec<String> = files
        .iter()
        .filter_map(|file| {
            let lines = fs::read_to_string(file).unwrap().lines().count();
            (lines > LINES).then(|| format!("{}: {lines} lines", file.strip_prefix(env!("CARGO_MANIFEST_DIR")).unwrap().display()))
        })
        .collect();
    found.sort();
    assert_eq!(
        found.len(),
        COUNT,
        "files of more than {LINES} lines in src/: {} found, COUNT says {COUNT}. Move a part of the file that grew into a module of its own \
         (a pure move, in its own change) instead of raising the count. The count is exact: when a split takes a file under {LINES} lines, \
         lower the constant in the same change, so the room is not taken by another file.\n{}",
        found.len(),
        found.join("\n")
    );
}
