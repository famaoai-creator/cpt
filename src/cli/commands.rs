//! Every command of `cpt` (the first word of the command line), with what `run` decides
//! from the words alone before it hands the command on. One table, so a command cannot be
//! added without saying each of these: `run` refuses a first word that has no row here,
//! whatever its `match` names.

/// Whether the command uses the operator's files only as the person accepted them
/// (`extensions_ok`, see `cpt::ext::require`): what starts agents or runs extensions does.
pub(crate) enum Governed {
    /// It starts no agent and runs no extension.
    Never,
    Always,
    /// For the words after the command that the function accepts.
    When(fn(&[&str]) -> bool),
    /// Its handler makes the check itself, where it knows what the call uses: the file of
    /// that handler, which a test reads.
    #[cfg_attr(not(test), allow(dead_code))]
    Handler(&'static str),
}

/// Whether a call that says it is a launch (CPT_RUN) is held to that launch's record
/// (`claimed_launch`).
pub(crate) enum Launch {
    Held,
    /// Not for the words after the command that the function accepts: the command answers
    /// for the launch in a form of its own.
    Own(fn(&[&str]) -> bool),
}

/// Whether `cpt help` lists the command (`USAGE`).
#[derive(PartialEq)]
pub(crate) enum Usage {
    Listed,
    /// cpt's own children and the spellings of help and version.
    Hidden,
}

pub(crate) struct Command {
    pub(crate) word: &'static str,
    pub(crate) governed: Governed,
    pub(crate) launch: Launch,
    /// Declared here and held to `USAGE` by a test: nothing at run time reads it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) usage: Usage,
}

impl Command {
    /// Whether `run` checks the operator's files before the command `rest` follows.
    pub(crate) fn governed(&self, rest: &[&str]) -> bool {
        match self.governed {
            Governed::Never | Governed::Handler(_) => false,
            Governed::Always => true,
            Governed::When(f) => f(rest),
        }
    }

    /// Whether a launch the call names is held to its record.
    pub(crate) fn held_to_launch(&self, rest: &[&str]) -> bool {
        match self.launch {
            Launch::Held => true,
            Launch::Own(f) => !f(rest),
        }
    }
}

/// The row of the command `word`.
pub(crate) fn command(word: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.word == word)
}

const fn row(word: &'static str, governed: Governed, launch: Launch, usage: Usage) -> Command {
    Command { word, governed, launch, usage }
}

use Governed::{Always, Handler, Never, When};
use Launch::{Held, Own};
use Usage::{Hidden, Listed};

/// In the order of the `match` in `run`.
pub(crate) const COMMANDS: &[Command] = &[
    row("caller", Never, Held, Listed),
    row("which", Never, Held, Listed),
    row("check", Never, Held, Listed),
    row("status", Never, Held, Listed),
    row("audit", Never, Held, Listed),
    row("policy", Never, Held, Listed),
    // Stopping a recording, or saying an event is over, only narrows: a timer may do it
    // while the operator's files wait for the person's accept.
    row("capture-audio", When(|rest| !matches!(rest, ["stop" | "done" | "end-io", ..])), Held, Listed),
    row("capture-camera", When(|rest| !matches!(rest, ["stop" | "done" | "end-io", ..])), Held, Listed),
    row("capture-window", Always, Held, Listed),
    row("gate", Never, Held, Listed),
    row("ask", Always, Held, Listed),
    row("talk", Always, Held, Listed),
    // A disposal goes on without what the check refuses: only a backup worker is not asked.
    row("agreement", Handler("src/cli/records.rs"), Held, Listed),
    row("stop", Never, Held, Listed),
    row("hold", Never, Held, Listed),
    row("unhold", Never, Held, Listed),
    row("autonomy", Handler("src/cli/autonomy.rs"), Held, Listed),
    row("tell", Never, Held, Listed),
    row("agent", Never, Held, Hidden),
    row("run", Always, Held, Listed),
    row("read", Never, Held, Listed),
    row("listen", Never, Held, Listed),
    row("watch", Never, Held, Listed),
    row("speak", Never, Held, Listed),
    row("generate", Never, Held, Listed),
    row("document", Never, Held, Listed),
    row("tools", Never, Held, Listed),
    row("send", When(|rest| matches!(rest, [x, ..] if !matches!(*x, "list" | "inspect" | "status"))), Held, Listed),
    row("queue", Handler("src/cli/messages.rs"), Held, Listed),
    row("store", Always, Held, Listed),
    row("dialog", Always, Held, Listed),
    row("settings", Always, Held, Listed),
    row("channel", When(|rest| matches!(rest, ["poll"])), Held, Listed),
    row("knowledge", Never, Held, Listed),
    row("ext", Never, Held, Listed),
    row("config", Never, Held, Listed),
    row("connections", Never, Held, Listed),
    row("agents", Never, Held, Listed),
    row("models", Never, Held, Listed),
    row("label", Never, Held, Listed),
    row("console", Never, Held, Listed),
    row("box", Never, Held, Listed),
    row("__session", Never, Held, Hidden),
    row("__watch", Never, Held, Hidden),
    row("__netprobe", Never, Held, Hidden),
    // The media hook answers in its agent's own form, as `hook` does.
    row("__media-hook", Never, Own(|_| true), Hidden),
    row("secret", Never, Held, Listed),
    row("connectors", Never, Held, Listed),
    row("intake", When(|rest| matches!(rest, ["poll" | "watch", ..])), Held, Listed),
    row("loop", When(|rest| matches!(rest, ["run", ..] | ["group", _, "run", ..])), Held, Listed),
    row("update", Handler("src/cli/update.rs"), Held, Listed),
    row("focus", Never, Held, Listed),
    row("device", Never, Held, Listed),
    row("__mcp-bridge", Never, Held, Hidden),
    row("__with-secrets", Never, Held, Hidden),
    // The egress door is cpt's own child and only records under the launch's name.
    row("__egress-proxy", Never, Own(|rest| rest.is_empty()), Hidden),
    row("engines", Never, Held, Listed),
    row("mcp", Never, Held, Listed),
    row("memory", Never, Held, Listed),
    row("work", When(|rest| matches!(rest, ["run", ..] | ["review", _, "--auto"])), Held, Listed),
    row("decisions", Handler("src/cli/agenda.rs"), Held, Listed),
    row("agenda", Never, Held, Listed),
    row("def", Never, Held, Listed),
    row("process", Never, Held, Listed),
    row("matter", Handler("src/cli/matters.rs"), Held, Listed),
    row("fact", Handler("src/cli/matters.rs"), Held, Listed),
    row("act", Handler("src/cli/matters.rs"), Held, Listed),
    row("kit", Handler("src/cli/matters.rs"), Held, Listed),
    row("filter", Never, Held, Listed),
    row("judgment", Never, Held, Listed),
    row("context", Never, Held, Listed),
    row("cost", Never, Held, Listed),
    row("release", Never, Held, Listed),
    row("do", Never, Held, Listed),
    row("guide", Never, Held, Listed),
    row("new", Never, Held, Listed),
    row("close", Never, Held, Listed),
    row("llms", Never, Held, Listed),
    row("sessions", Never, Held, Listed),
    row("handover", Never, Held, Listed),
    row("backup", Handler("src/cli/backup.rs"), Held, Listed),
    row("restore", Handler("src/cli/restore.rs"), Held, Listed),
    row("share", Never, Held, Listed),
    // The hook answers in its agent's own form (cpt::hook).
    row("hook", Never, Own(|_| true), Listed),
    row("help", Never, Held, Listed),
    row("--help", Never, Held, Hidden),
    row("-h", Never, Held, Hidden),
    row("version", Never, Held, Hidden),
    row("--version", Never, Held, Hidden),
    row("-V", Never, Held, Hidden),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// The first words the arms of the `match` in `run` accept, read from its source.
    fn arm_words() -> BTreeSet<String> {
        // A Windows checkout may end its lines with CR LF.
        let main = include_str!("../main.rs").replace("\r\n", "\n");
        let (_, run) = main.split_once("\nfn run(").expect("src/main.rs: fn run");
        let (_, arms) = run.split_once("\n    match a.as_slice() {\n").expect("src/main.rs: the match of run");
        let (arms, _) = arms.split_once("\n    }\n").expect("src/main.rs: the end of the match of run");
        let mut words = BTreeSet::new();
        let mut seen = 0;
        for line in arms.lines() {
            // An arm, or a further alternative of one that rustfmt wrapped.
            let Some(pattern) = line.strip_prefix("        [").or_else(|| line.strip_prefix("            | [")) else { continue };
            seen += 1;
            if pattern.starts_with(']') {
                continue;
            }
            let mut depth = 0;
            let end = pattern
                .find(|c: char| {
                    depth += i32::from(c == '(') - i32::from(c == ')');
                    depth == 0 && (c == ',' || c == ']')
                })
                .unwrap_or(pattern.len());
            let literals: Vec<&str> = pattern[..end].split('"').skip(1).step_by(2).collect();
            assert!(!literals.is_empty(), "an arm of run whose first word is not written out, so its row cannot be checked: {}", line.trim());
            words.extend(literals.into_iter().map(str::to_owned));
        }
        assert!(seen > 80, "the arms of run were not found ({seen}): src/cli/commands.rs reads them by their indentation");
        words
    }

    #[test]
    fn every_command_of_run_has_one_row_and_every_row_a_command() {
        let rows: BTreeSet<String> = COMMANDS.iter().map(|c| c.word.to_owned()).collect();
        assert_eq!(rows.len(), COMMANDS.len(), "a command has two rows in src/cli/commands.rs");
        let arms = arm_words();
        let no_row: Vec<_> = arms.difference(&rows).collect();
        assert!(
            no_row.is_empty(),
            "run in src/main.rs matches commands that have no row in COMMANDS (src/cli/commands.rs), so cpt refuses them: \
             add a row for each, saying whether it is governed (starts agents or runs extensions), held to a launch and listed in USAGE: {no_row:?}"
        );
        let no_arm: Vec<_> = rows.difference(&arms).collect();
        assert!(no_arm.is_empty(), "COMMANDS (src/cli/commands.rs) has rows of commands run in src/main.rs does not match: remove them: {no_arm:?}");
    }

    #[test]
    fn a_word_without_a_row_is_no_command() {
        assert!(command("no-such-command").is_none());
        assert!(command("").is_none());
        assert!(command("run").is_some());
    }

    /// The commands `cpt help` lists are the rows that say so.
    #[test]
    fn usage_lists_the_commands_the_rows_say() {
        let in_usage: BTreeSet<&str> = crate::USAGE
            .lines()
            .filter_map(|l| l.strip_prefix("  cpt "))
            .filter_map(|l| l.split([' ', '\t']).next())
            .flat_map(|w| w.split('|'))
            .filter(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'))
            .collect();
        let listed: BTreeSet<&str> = COMMANDS.iter().filter(|c| c.usage == Usage::Listed).map(|c| c.word).collect();
        assert_eq!(in_usage, listed, "USAGE in src/main.rs and the rows of COMMANDS (src/cli/commands.rs) that are Listed differ");
    }

    fn governed(line: &str) -> bool {
        let words: Vec<&str> = line.split_whitespace().collect();
        let (word, rest) = words.split_first().unwrap();
        command(word).unwrap().governed(rest)
    }

    #[test]
    fn what_starts_agents_or_runs_extensions_is_governed() {
        for line in [
            "run",
            "run x -- claude",
            "ask x",
            "talk",
            "intake poll",
            "intake watch --every 5",
            "loop run x",
            "loop group resident run",
            "channel poll",
            "work run",
            "work review w1 --auto",
            "store",
            "store get x",
            "dialog",
            "settings",
            "capture-audio",
            "capture-audio start e1",
            "capture-audio select e1",
            "capture-camera record e1",
            "capture-window",
            "capture-window stop e1",
            "capture-window done e1",
            "send x y",
            "send --to",
        ] {
            assert!(governed(line), "cpt {line} is governed");
        }
        for line in [
            "intake",
            "intake list",
            "loop",
            "loop list",
            "act",
            "act list",
            "act read x",
            "autonomy",
            "autonomy tick",
            "autonomy digest",
            "channel",
            "channel poll x",
            "channel list",
            "work",
            "work review w1",
            "work review w1 --auto x",
            "work review --auto w1",
            "capture-audio stop e1",
            "capture-audio done e1",
            "capture-audio end-io i1",
            "capture-camera stop e1",
            "capture-camera done e1",
            "capture-camera end-io i1",
            "send",
            "send list",
            "send inspect x",
            "send status x",
            "status",
            "queue answer q1 accept",
            "decisions decide x",
            "update",
            "hook claude",
            "help",
        ] {
            assert!(!governed(line), "cpt {line} is not governed by run");
        }
    }

    /// A row that leaves the check to its handler names a file that makes it.
    #[test]
    fn a_handler_that_checks_for_itself_does() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for c in COMMANDS {
            if let Governed::Handler(file) = c.governed {
                let text = std::fs::read_to_string(base.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
                assert!(
                    text.contains("extensions_ok(") || text.contains("files_accepted(") || text.contains("ext::require("),
                    "{file} (cpt {}) no longer checks the operator's files",
                    c.word
                );
            }
        }
    }

    #[test]
    fn only_the_hooks_and_the_egress_door_answer_for_a_launch_themselves() {
        let free: Vec<&str> = COMMANDS.iter().filter(|c| !c.held_to_launch(&[])).map(|c| c.word).collect();
        assert_eq!(free, ["__media-hook", "__egress-proxy", "hook"]);
        assert!(!command("hook").unwrap().held_to_launch(&["claude"]));
        assert!(!command("__media-hook").unwrap().held_to_launch(&["x"]));
        assert!(command("__egress-proxy").unwrap().held_to_launch(&["x"]));
    }
}
