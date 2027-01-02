#![forbid(unsafe_code)]
use cpt::{audit, find_root, hook, judge, locate, merge_traced, Access, CptError, Location, ROOT_FILE};
use serde_json::json;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod cli;
use cli::*;

/// What `cpt` alone says: the person's daily loop, and where the rest is.
const DAILY: &str = "\
cpt: one person, several compartments, agents in compartments.

Just say what you want done:
  cpt do                             what you can ask for
  cpt do 'write the minutes' <file>  cpt works out the setup, asks you once, and starts it
First time? cpt guide                inspect setup and see the next step (no agent started)

What waits on you, and answering it:
  cpt queue                          everything that waits on you, in one list
  cpt queue answer <q> <word> [--remember once|task|connection|always] [--days <n>] [note]
                                           --days: what a proposed label adds is taken back after n days
                                     answer one (deliver | withdraw | pass | keep | accept | send ...);
                                     --remember writes a live rule that decides like this from now on
  cpt autonomy digest                what rules decided for you, and what they would have
What is in motion:
  cpt matter list                    matters, the state each is in, what each waits for
  cpt act list                       writes: made, waiting, withdrawn
  cpt filter list                    what filters flagged, hold or refused
  cpt judgment stats                 how the keys' judgments compare with your decisions

cpt help                             every command
cpt help <command>                   one command (cpt help act)";

const USAGE: &str = "\
cpt — compartment model: one person runs AI agents for several compartments on one machine,
each compartment's information in its own folder (compartment), shared only by agreement.

Start here:
  cpt do ['<what you want>'] [--file <file>] [--compartment <c>] [--task <name>] [--llm <name>]
         [--lang ja|en] [--no-run] [--json] [--apply <plan sha256>]
                                           say what you want done: cpt finds what does it, says what
                                           it will set up, asks once, then starts the work
  cpt guide [--compartment <c>] [--kit <name>]   inspect setup without running an agent or accepting changes
  cpt status [--json] [<dir>]              how cpt stands here, in one answer: its folders, the operator's files,
                                           loops and their watch, labels, the audit log and its index, intake,
                                           backups; each with what to run next (cpt.status/1; exit 1 if one is
                                           not well; it changes nothing)
  cpt new <compartment> [--personal] [--until YYYY-MM-DD] [--grace <n>d] [--end stop|close]
                                           make a compartment here (label, inbox/ work/ out/ share/
                                           knowledge/); --until: its last day, then its sessions only
                                           read for --grace days, then nothing uses it  [person or new rule]
  cpt run [--llm <name>] [--role <role>] [--model <m>] [--effort <e>] [--ref <id>]
          [--carries <owner>:<agreement>]... [--print] [-- <agent args>...]
                                           start the agent of an LLM the label allows (Claude Code,
                                           Codex, Devin, Grok Build, Cursor Agent, Antigravity or cpt's API agent)
                                           in the current folder's compartment, with the hook, the OS
                                           sandbox and the cpt MCP server (--print: show the plan)
  cpt sessions [<compartment>]             sessions and how they ended (running / ended / aborted)
  cpt sessions --ref <correlation-id>       scoped lookup of recorded starts
  cpt llms --compartment <id> [--apply <plan_sha256>]  preview or adopt eligible LLMs
  cpt llms                                 LLMs this machine can reach, as connections.toml entries
  cpt connections [list] | check           the connections defined (LLMs: model, models, effort); check: whether
                                           a candidate connections.toml (JSON text on stdin) holds
  cpt models                               context windows: cpt's table and <config>/models.toml
  cpt agents                               the agents, their efforts and models to choose from (cpt.agents/1)
  cpt agenda [--compartment <c> | --here] [--from <date>] [--to <date>] [--all]
                                           what has a time, per compartment: due dates, events, reminders, agreements' ends
  cpt agenda add --compartment <c> --title <t> --at <when> [--end <when>] [--kind due|event|reminder] [--ref <r>]... [--note <n>]
  cpt agenda change <id> [--title <t>] [--at <when>] [--end <when>] [--kind <k>] [--ref <r>]... [--note <n>]
  cpt agenda done|reopen <id> [--reason <why>] | cancel <id> --reason <why>
  cpt agenda accept <proposal> [--title <t>] [--at <when>] [--end <when>] [--kind <k>] | decline <proposal> [--reason <why>]
                                           the person's (<when>: YYYY-MM-DD, or YYYY-MM-DDThh:mm with its zone)
  cpt label show | set <compartment>       the compartments' labels; set: write one (JSON text, was
                                           on stdin), checked, recorded  [person or label rule]
  cpt label edit <compartment> [--in file] change one by parts: merge a TOML fragment in and take keys away
                                           (JSON merge, remove [{path, entry?}], was on stdin); add-only,
                                           conflicts reported, never overwritten; days (1-366): what it
                                           adds is taken back then  [person or label rule]
  cpt label check <compartment>            read only: would the label on stdin hold, and what it widens;
                                           the text whole ({\"text\"}) or by parts ({\"merge\", \"remove\"}:
                                           merged text and conflicts answered), and how it stands to the frame
  cpt label frame show <compartment>       the frame: the most the label may come to be without asking you
  cpt label frame propose <compartment>    propose one (stdin: text or merge/remove on the label, why); the
                                           person's apply in cpt queue sets it. It only marks proposals so far
  cpt def add <compartment> <file> | change <compartment> <file> [--was <sha256>]
                                           install one typed definition (TOML: schema = \"cpt.<type>/<n>\",
                                           name) in the compartment's defs/; cpt reads only that head
                                           [person, or a live define rule]
  cpt def remove <compartment> <cpt.type/N> <name>  take one away  [person, or a live define rule]
  cpt def propose <compartment> <file> --why <one line> [--was <sha256>]
                                           propose a definition's whole new text (a session: its own
                                           compartment's); it waits in cpt queue as a define decision
  cpt def apply <proposal>                 apply a proposed definition  [person, or a live define rule]
  cpt def list [<compartment>] [--type <cpt.type/N>] | show <compartment> <cpt.type/N> <name>
                                           the definitions (a session: its own compartment's and common's)
  cpt agreement list | holdings <id> | dispose <id>
                                           the agreements of this tree and whether each is in force
                                           (holdings, dispose: below)
  cpt queue                                what waits on you, in one queue (below)

Matters (案件: one run of a declared process; cpt passes its edges on recorded causes):
  cpt process check <file> [--compartment <c>]  a declaration's shape: no choice left, loops bounded,
                                           requirements kept; prints its sha256 for the label's pin
  cpt process list                         which compartment uses which declaration, and whether it holds
  cpt kit check <dir> | install <dir>      a packaged way of working (cpt.kit/1 to /3): installs its processes and
                                           pinned sources; what would grant it only requests
  cpt kit status <name> [--compartment <c>]    each request, whether the person's files say it, and its text;
                                           which required/optional definitions <c> has, and which
                                           other extensions' programs the kit may use there
  cpt kit adopt <name> --compartment <c>   adopt a kit's requests: connections and the label merged in
                                           (never overwritten; conflicts are listed), the policy's rules
                                           proposed; what may not be written waits in the queue
  cpt kit list [detached]
  cpt kit detach <name> | reattach <name>  move the private kit folder only. Shared processes, sources,
                                           skills and adopted settings stay in place. Check cpt ext status.
  cpt kit fork <name> <file> [--as <name>]    copy a process or program for one's own customization;
                                           a skill is recorded as edited in place. cpt kit diff <name> shows drift
  cpt kit upgrade <name> [<dir>]           move between versions without breaking pins in use (no dir: the newest the origin index claims)  [person, or a live update rule naming the kit]
  cpt kit pack <dir> [--publisher <text>]   build an artifact of a kit, verified, at <state>/kit-packs/<hash>
  cpt kit search <index> <query>           the candidates a kit index claims (kit-indexes.toml)
  cpt kit fetch <index> <name>@<version> [--hash <sha256>]
                                           fetch an artifact, verified against its manifest and hash
  cpt kit publish <dir> --to <index> [--publisher <text>]
                                           pack, screen and carry a kit to an index: a disclosure
                                           that cannot be taken back  [person or publish rule]
  cpt filter check <c> <file> [--stage intake|fact|act|send|promote|kit]
                                           what cpt's filters say about a content (filters.toml)
  cpt filter list [--compartment <c>]          what filters flagged, hold or refused
  cpt filter pass <c> <sha256> --reason <text>  let held content through  [person or filter rule]
  cpt judgment stats                       each judge's record against the person's later decisions
  cpt judgment list [--judge <role:r|judge:id>]  the judgments recorded
  cpt process replay <file> --compartment <c>  where a candidate declaration would have sent each recorded
                                           move (nothing is done); [process.<n>] shadow = { file, sha256 }
                                           replays one on every tick and audits where it differs
  cpt matter list [--compartment <c>]          the matters, their state and what they wait for
  cpt matter show <c>/<id>                 one matter: its path, facts, works and values
  cpt matter preview [--shadow]            what the next tick would hold, write or move by the records as
                                           they are; asks nobody and changes nothing. --shadow: only what
                                           the labels' shadow candidates would do besides
  cpt matter tick                          make the waiting writes live rules decide (their keys read them
                                           first), open matters, ask the sources, pass edges (also in
                                           cpt autonomy tick)
  cpt matter move <c>/<id> --to <state> [--reason <why>]
                                           along an edge declared for a person  [person or move rule]
  cpt matter abandon <c>/<id> --reason <why>
                                           end a matter (anyone outside sessions: it only narrows)
  cpt act list [--compartment <c>] | show <c>/<id>
                                           connector writes: done inline, or waiting for a decision
  cpt act request <c> --tool <conn:tool> [--args <json>] [--matter <id>] [--ext <extension>]
                                           ask for a write from outside sessions: the same decision
                                           (--ext: the program's name, needed where asked_by names it)
  cpt act read <c> --tool <conn:tool> [--args <json>] [--ext <extension>]
                                           call a tool of the connector's reads, as the compartment, from outside
                                           sessions; the answer passes cpt's intake filters (--ext: the program's name)
  cpt act deliver <c>/<id>                 make a waiting write now  [person, or a live rule]
  cpt act withdraw <c>/<id>                drop a waiting write (anyone outside sessions)
  cpt act settle <c>/<id> made|not-made --reason <text> [--values <json>]
                                           a write no answer came back from (outcome unknown): say, once you
                                           looked, that it was not made (a state's do asks again) or that it
                                           was (its matter goes on; --values: what the answer would have
                                           carried)  [person, or a live act rule with what = [\"made\"|\"not-made\"]]
  cpt fact record <c>/<id> --name <fact> --value <json>
                                           a fact declared from = any, or from = person  [person, or a live
                                           move rule with what = [\"fact:<process>/<fact>\"]]

Knowledge (each compartment's knowledge/ folder; common/knowledge/ is read by every compartment):
  cpt knowledge [list] | promote <compartment> <note|skills/<name>> [--as <name>]
  cpt knowledge health [--compartment <c>]  given, used, flagged and state per note and skill
  cpt knowledge snapshot [--note <owner> <note>]  scoped JSON lines for an operator integration
  cpt knowledge used <work> <criterion> <owner> <note> <sha256>  attest use in an accepted artifact
  cpt knowledge recipe-observations <recipe@version> <start> [<cutoff>]
  cpt knowledge adopt-recipe <recipe@version> <definition-sha256> <evaluation-sha256> <cutoff>  [person or knowledge rule]
  cpt knowledge measure-recipe <recipe@version>
                                           list: the notes, what they carry, the sessions' proposals;
                                           promote: make a note common (never one carrying another
                                           compartment's information)  [person or knowledge rule]

Decisions (a compartment's ledger: who decided what on which issue, when and how; run inside its folder):
  cpt decisions [list [<case>]] [--as-of <time>] [--known-at <time>] [--all]
                                           each issue folded: the decision that stands, who, when, via,
                                           stated or confirmed, how often it changed (--all: withdrawn too)
  cpt decisions show <case> <issue> [--as-of <time>] [--known-at <time>]
                                           one issue with its whole history
  cpt decisions raise <case> --title <text> [--subject <s>] [--ref <id>]
  cpt decisions propose <case> <issue> --value <v> [--reason <text>]
                                           sessions may raise and propose; the rest needs a person or a decisions rule
  cpt decisions decide <case> <issue> --value <v> --by <kind:id> [--role <r>] --at <time> [--via <v>]
          [--evidence <file>[=<kind>]]... [--options <json>] [--supersedes <E-id> --change overturn|change
          --reason <text>]                 record a decision (a customer's too: --by customer:acme/suzuki)  [person or decisions rule]
  cpt decisions confirm <case> <issue> --at <time> --evidence <file>[=<kind>]... [--by <kind:id>] [--via <v>]  [person or decisions rule]
  cpt decisions reopen <case> <issue> --at <time> --reason <text>  [person or decisions rule]
  cpt decisions withdraw <case> <issue> --at <time> --reason <text>  [person or decisions rule]
  cpt decisions correct <case> <E-id> --reason <text> [--title <t>] [--value <v>] [--by <kind:id>] [--at <time>]
          [--via <v>] [--evidence <file>[=<kind>]]...  a record that was wrong from the start  [person or decisions rule]
  cpt decisions affected                   works resting on decisions that no longer stand
  cpt decisions policy                     <config>/ledger.toml as it applies here
                                           times: 2026-11-20 or 2026-11-20T15:00+09:00

Extensions (one catalog; an extension may narrow, observe, carry, compute or translate, never grant):
  cpt ext points | list | check            points: every extension point, its class, contract and trust;
                                           list: what <config> installs; check: pins hold (exit 1 if not),
                                           and which programs are not pinned
  cpt ext resolve <ext> <use> --compartment <c>
                                           the program another extension provides for [cpt.uses.<use>] of <ext>,
                                           or why there is none (exit 1)  [operator's programs, not a session]
  cpt ext call <ext> <use> --compartment <c> --contract <contract> --within <seconds> [--max-answer <bytes>]
                                           ask that program: the request (a JSON object) on standard input, its answer
                                           in cpt.ext-call/1, or why there is none (exit 1)  [operator's programs]
  cpt ext generation list | check <manifest> | register <manifest> <sha256>
                                           register generation engine extensions
  cpt ext status | accept                  the operator's files (connections, channels, devices, gate,
                                           controls, tool runtimes, store, ext/) against what the person accepted;
                                           changed ones stop what runs on its own until accept  [person]
  cpt ext changes                          what changed in them since then, item by item (no secret values), and the
                                           fingerprint of what is shown  [operator's programs, not a session]
  cpt ext accept --shown <fingerprint>     accept only if they still are what cpt ext changes showed  [person]
  cpt ext files                            the operator's files: each, its sha256, and whether it changed since accepted
  cpt ext propose <file> [--why <reason>] [--name <ext>] [--compartment <c>]
                                           propose <config>/ext/<name>.toml (scopes = [own compartment] only);
                                           it waits in cpt queue; the person applies (writes + accepts it) or rejects
  cpt config get <file> | put [--in <file>]
                                           one of the operator's files (as cpt ext files names it), read, or
                                           written from a cpt.config-put/1 request: whole ({file, text, if_sha256?})
                                           or by parts ({file, merge, remove, if_sha256?}: add-only, conflicts
                                           answered, never overwritten) after cpt checks it as it reads that
                                           file; it then waits for cpt ext accept  [operator's programs, not a session]
  cpt console grant --pid <pid> [--hours N] | revoke <grant> | list
                                           the person's console (cpt-console): at a terminal, the person lets
                                           the console that ran this act for them until it ends  [person]
  cpt mcp grant <compartment> --destination <name> [--role <role>] [--mode tools|delegate|both] [--profile full|read|work|minimal] [--hours N|--minutes N] [--client <id>] [--server-name <name>] [--token-storage grant-file|keychain|inline] [--token-file <path>] [--inline-token] [--install-skill] [--force] [--dry-run|--propose --why <one line>]
  cpt mcp clients [--installed] [--server-name <name>]
  cpt mcp install-skill <client|--all> [--force] [--dry-run]
  cpt mcp uninstall <client> [--server-name <name>] [--remove-skill] [--force]
  cpt mcp grants | revoke <grant> | revoke --compartment <c> | revoke --all
                                           issue, list or revoke scoped grants and configure external MCP
                                           clients (never grants person authority). Actual issuance,
                                           install, uninstall and revoke --all are [person]; dry-run only
                                           previews, proposals only queue an inert candidate; narrow revocation
                                           may follow a live external rule
  cpt mcp --external [--profile full|read|work|minimal]  serve an external MCP client using CPT_EXTERNAL_GRANT or CPT_EXTERNAL_GRANT_FILE

Programs built on cpt (registered by the person in <config>/ext/<name>.toml; crates/cpt-client):
  cpt store [--in <file>]                  a program's state (cpt.store/1, JSON on stdin): a key-value
                                           table (kv.get|list|put|cas|delete); a database per program
                                           and scope; the backend is <config>/store.toml's
  cpt dialog [--in <file>]                 a program's questions to the person (cpt.dialog/1): ask,
                                           inform, status; asked at the terminal when the person is
                                           there, else queued. Surfaces: pending, answer
  cpt settings [<name>]                    a program's settings as the person wrote them (read only)

People and channels (receive, send, ask; a label's [channel.<name>], autonomy.toml's [[via]]):
  cpt queue [list [--all]] | answer <id> <word> [<note>...] | post | auto
      list shows answer eligibility, reason and retryability. auto reports skipped candidates.
                                           what waits on the person, in one queue: works to accept,
                                           envelopes to send, items to dispatch, sessions' questions
                                           (answer: the person only; post: on each compartment's own channels;
                                           auto: answer session questions and explicitly delegated extension text questions)
  cpt send [list] | <channel> <to> (--text <t> | --file <f>) [--thread <id>] | deliver <id> | withdraw <id>
  cpt send --prepare <channel> <to> --ref <stable-id> --file <path> [--thread <id>]
  cpt send draft-work <channel> <to> <work-id> <criterion>
  cpt send inspect <id> | status <id> | confirm <id> <review-sha256> <expiry-unix> | reconcile <id> <receipt>
                                           envelopes: the only way words leave a compartment (a person sends at
                                           once; a program's or a session's waits for a rule or the person)
  cpt channel [list] | check | poll        the compartments' channels; check: token stored, places, which
                                           rules and [[via]] cover each; poll: read them (answers, inbox,
                                           converse roles), send what rules decide, post the questions
    label:  [channel.<name>] kind = \"slack\"|\"http\"|\"program\", token = \"<secret>\", to = [...],
            person = \"<id>\", questions = \"<place>\", listen = [...], inbox = \"<drop source>\", converse = \"<role>\"
    policy: [[rule]] decision = \"send\" to = [\"<channel name>\"]; [[via]] channel = \"<c>/<name>\"
            decisions = [\"accept\"|\"send\"|\"dispatch\"|\"answer\"]
    connections.toml: reads = [\"search_*\", ...] per connector: the tools a session may call there

For programs that hand out work (orchestrators; every answer is JSON with a schema field):
  cpt channel message <compartment> <audit line>
                                           a message cpt took from a channel for the compartment (its
                                           received line): channel, place, speaker, thread, text,
                                           checked against the file cpt wrote; the read is audited
  cpt ask [--llm <name>] [--role <role>] [--model <m>] [--effort <e>] [--resume <id>] [--ref <id>]
          [--require-gate-sha256 <command-sha256>]
          [--carries <owner>:<agreement>]... <task>...
                                           starts the compartment's agent as cpt run would, gives it one
                                           task per turn, and prints the answers and what cpt recorded
                                           (--carries: the task text holds information an agreement
                                           brought in, as <owner>:<agreement id>)
  cpt talk --member <name>=<llm> --member <name>=<llm> [...] [--model <name>=<m>] [--effort <name>=<e>]
           [--role <name>=<text>] [--resume <name>=<id>] [--order a,b,...] [--turns N] [--until <text>]
           [--ref <id>] [--carries <owner>:<agreement>]... [--stdin] <topic>...
                                           agents of this compartment talk in turn (--stdin: a program
                                           names each next speaker, one JSON line per turn)
  cpt stop <run> --reason <text>...        stop a running session (its run id, from cpt sessions): every
                                           further call refused, then SIGTERM; an ended one: stopped false
  cpt tell <run> (--carries <owner>:<agreement>... | --carries-nothing) <text>...
                                           a message for a running session, given when it next stops
  cpt hold [list]                          what is held (delegated decisions and automatic handoffs stop
                                           there; the person decides)
  cpt hold <scope> [--stop] --reason <text>...
                                           hold all, compartment:<c>, recipe:<c>/<r>, source:<c>/<s>,
                                           decision:<d>, rule:<id>, loop:<name> or ext:<name>/<c>[/<id>]
                                           (--stop: its sessions stop too)
  cpt work retract <id> --reason <text>... take back an accepted work: its results leave out/ (and
                                           share/), kept under work/retracted/<id>/; it waits for review
  cpt audit follow [--from <line> [--after-hash <prev>]] [--until-now | --until-stdin-closes] [--compartment <c>] [<dir>]
                                           the audit log's lines as they are written, one JSON per line
                                           (--until-now: those there are now, then stop; --compartment:
                                           only that compartment's)
  cpt context [<run>] [--compartment <c>] [--over <share>]
                                           how full each conversation's context is: tokens given in
                                           the last call, the model's window (<config>/models.toml,
                                           then cpt's table), the share, compactions; runs not ended
                                           unless named (a session: its own run only)
  cpt cost [--since <date>] [--until <date>] [--by compartment,llm,model,effort,role,work,run,day,month] [<dir>]
                                           tokens used, their list price, and the budgets (outside sessions)
  cpt agreement holdings <id>              what carries an agreement's information (outside sessions)
  cpt work open --goal <text> [--artifact <path>]... [--check <cmd>]... [--ask <question>]...
          [--decision <case>/<E-id>]...    the decisions it rests on (cpt decisions affected)
  cpt work basis <id> <case>/<E-id>...     add decisions a work rests on
  cpt work handoff <work>:<criterion> <reader> <agreement> [--kit <kit> --format <format>] [--apply <plan sha256>]
                                           inspect or share an accepted artifact and open one follow-up Work
  cpt work open ... --ref <source-id> --source-sha256 <sha256>
  cpt work checkpoint <id>  (JSON on stdin)
  cpt work list | show <id> | evidence <id> <n> [--note <text>] | deliver <id> [--note <text>]
                                           (open answers cpt.work-open/1, deliver cpt.work-deliver/1)

Outside sessions (sessions cannot grant themselves authority):
  Automatic checks need no decision. A live rule can delegate supported decisions.
  A person can reserve a question. Person-only actions require a terminal.
  A forbidden action cannot be delegated. See Autonomy.
  cpt close <compartment> [--delete-data]  remove its memory and credentials (and data); keep the label
  cpt memory [<compartment>] [--about <text>]    what its agents remember (notes, transcripts, knowledge)
  cpt memory forget <compartment> --file <unit>... | --about <text>
                                                forget memory units, recorded before they go [person or memory rule]
  cpt share <file in out/> <compartment>   show an accepted result to another compartment (share/<it>/)
  cpt handover plan <compartment> <place>  what a bundle to the label's [handover.<place>] would hold, and what stays
  cpt handover pack <compartment> <place>  make the bundle there (a person, or a handover rule with its keys)
  cpt handover verify <bundle folder>      check a bundle against its manifest (and this tree's log)
  cpt handover list [<compartment>]        the bundles made and acknowledged
  cpt handover ack <bundle id>             record that the other side has it
  cpt backup plan <compartment> <place>    what a generation at the label's [backup.<place>] would hold, and what stays out
  cpt backup pack <compartment> <place>    make the generation there (a person, or a backup rule)
  cpt backup verify <generation folder>    check a generation against its manifest (and this tree's log)
  cpt backup list [<compartment>]          the generations made, removed, and the parts disposed of
  cpt backup audit <place>                 copy the audit log to <config>/backup.toml's [audit.<place>]
  cpt restore plan <generation> [--as <name> | --missing | --replace]
                                           what restoring a generation would put back, and what stays out
  cpt restore <generation> --as <name>     a new compartment of it (the default name: the generation's)
  cpt restore <generation> --missing       only the files the compartment no longer has (a person, or a restore rule)
  cpt restore <generation> --replace       in place of what it holds, backed up first (a person)
  cpt audit restore <place>                a new tree's audit log from its copy (a person)
  cpt audit verify --against <place>       does the tree's log go on from its copy's head (cpt backup audit)
  cpt release <file> --reason <text>       clear the tags of a file you have read and found clean
  cpt work accepted-artifacts <id>:<criterion>...  verify multiple accepted artifacts
  cpt work fingerprint <id>                current artifact hashes for an operator integration
  cpt work review [--compartment <name>] <id>                     run the checks, answer the questions, give the verdict
  cpt work review [--compartment <name>] <id> --auto              apply an opted-in rule to a reviewed recipe delivery
  cpt work review [--compartment <name>] <id> --verdict accept|rework|reject [--note T] [--answer <i>=yes|no ...]
                                           the same without questions (the person's console): checks are
                                           not run here, questions are answered by --answer  [person]
  cpt work rounds <id> --more <n> --reason <text>
                                           give a recipe's work that used its rounds up some more (6
                                           at most beyond the recipe's): it is handed on again. A
                                           person, or a rework rule whose what names rounds
  cpt work run [--compartment <c>] [--limit <n>]
                                           hand the works that wait for their agents (a recipe's run;
                                           sent back for rework) to them, oldest first, at most the
                                           recipe's daily a day: cpt ask --role, rework continues the
                                           conversation; cpt delivers what was written (changed files)
  cpt work run [--compartment <c>] [--role <r>] <id>...
                                           hand these open works on (--role: as this role)
  cpt work list [--planning] [--compartment <c>] [--status due|stuck|delivered|open|accepted|rejected] [<dir>]
                                           the works of every compartment (or one): where each stands
                                           (due: waits for its agent; stuck: handed on, nothing came;
                                           delivered: waits for your review), its round, the advice,
                                           and what to run next. Ids as compartment:w3, which run takes
  cpt work stats [--compartment <c>] [--since-line <n>] [<dir>]
                                           each recipe version: accepted the first time, reworks,
                                           rejects, the reviewers' notes, works stuck after a handoff
                                           (--since-line: only works opened at or after that audit
                                           log line, to compare before and after a change)
  cpt unhold <scope>                       lift a hold
  cpt autonomy check <n> agree|disagree [--note <text>...]
                                           your check of a sampled decision (a disagreement can trip the
                                           breaker, which holds the rule)
  cpt autonomy mode <rule> live|shadow     let a rule decide (after its shadow agreed with you), or put it
                                           back to only recording; its id changes, its record starts anew
  cpt autonomy changes                     what of the rules was changed outside cpt since you accepted them
  cpt autonomy accept [--shown <fingerprint>]
                                           take the rules as they are now: what a change made outside cpt
                                           allows is in force only then  [person]
  cpt autonomy remove <rule>               take a rule out of autonomy.toml
  cpt agreement dispose <id>               delete what an ended agreement left (files, memory, records)
  cpt audit prune --before <date> [<dir>]  remove sealed segments of the audit log older than the date

Autonomy (what you delegate in <config>/autonomy.toml; new rules run in the shadow):
  cpt autonomy templates                   list bundled and <config>/templates/autonomy/<name>/ templates
  cpt autonomy init --owner <name> [--template <t>] [--tz +09:00|Asia/Tokyo] [--replace]
                                           write the template's autonomy.toml (and its packs)  [person]
  cpt autonomy [show]                      the policy as it applies (control packs folded in), rules not
                                           used and why, the holds
  cpt autonomy digest [--since 24h|7d|<day>] what rules decided (default: the last 24 hours), shadow
                                           agreement, holds, samples waiting: for watching from the loop
  cpt autonomy samples                     sampled decisions waiting for your check
  cpt autonomy allow <decision> [--compartment <c>] [--recipe <r>] [--source <s>] [--advice ok|any]
                                           [--to <dest>]... [--tool <t>]... [--what <op>]... [--key <role>]...
                                           [--hours <hh:mm-hh:mm>] [--daily <n>] [--sample <f>] [--live] [--irreversible]
                                           write one rule into the policy (shadow unless --live)  [person]
  cpt autonomy doubtful [<dir>]            doubtful decisions from the audit log (a key did not say OK
                                           and it went ahead, keys disagreed, ...; cpt tells of new
                                           ones at once) and how doubtful.toml applies
  cpt autonomy verify                      read and check the policy, its packs (.toml and .cedar) and the
                                           gate (gate.toml, gate.cedar): Cedar policies forbid only and fit
                                           cpt's schemas (strict); exit 1 with the reason otherwise
  cpt autonomy verify --prove [--solver NAME]
                                           prove, with an SMT solver, for every decision: packs only take
                                           away, no release goes live without keys, no policy errors, and
                                           each property of <config>/autonomy.properties.cedar (requests
                                           that must never be delegated live); a counterexample if not
  cpt autonomy schema pack|gate            the Cedar schema packs or the gate are written against
  cpt autonomy tick [<dir>]                what rules do on their own: dispose of what ended agreements
                                           left, prune log segments past keep_days (cpt intake poll runs it)

The audit log:
  cpt audit snapshot                       inspect the tree and audit chain without repair or probes
  cpt audit verify [<dir>]                 recompute the whole chain, rebuild the index (exit 1 = broken)
  cpt audit show [--agreement <id>] [--compartment <c>] [--run <id>] [--tool <name>] [--denied] [--since YYYY-MM-DD] [-n N] [<dir>]
                                           print lines, those every condition given holds for; --agreement gives
                                           the disclosure ledger, --compartment one compartment's lines, --run one launch, --tool lines of that tool,
                                           --denied refusals, --since that day (UTC) and later; -n: the last N
                                           of them (100000 at most)
  cpt audit denials <compartment> [--since YYYY-MM-DD]
                                           how often what kind of operation was refused there: counts
                                           by access and tool, no names
  cpt audit stats [<dir>]                  sizes: lines, segments, the index, launches
  cpt audit seal [<dir>]                   seal the open segment now (cpt run seals it past 64 MiB)
  cpt gate replay [--cedar <file>] [--since <days>]
                                           what the gate's policies would have decided about the
                                           connector calls that happened, before they are turned on

Documents and media (engines the data's label allows; checked and logged):
  cpt read|listen|watch <file>             text of a document, image, recording or video, as cpt.act/1 JSON
                                           (results[].text; read: --images <dir> extracts embedded images; --ocr reads image text;
                                           watch is currently the limited audio-track alias for a video)
  cpt document digest <file>               what a document holds (format, sections, counts)
  cpt document patch <in> -o <out>         replace text (--replace a=b) in pptx/docx,
                                           set cells (--set-cell 1:A1=v) in xlsx [--force]
  cpt document pdf extract|delete|reorder <in> --pages 1-3,5 -o <out>   [--force]
  cpt document pdf rotate <in> --degrees 90 [--pages 1] -o <out>        [--force]
  cpt document pdf merge <in...> -o <out>                               [--force]
  cpt document pdf metadata <in> --set title=... -o <out>               [--force]
  cpt document pdf stamp <in> --image <png> [--pages 1] [--x 36 --y 36 --width 144] [--height <points>] -o <out> [--force]
  cpt document pdf encrypt <in> --password pw [--owner-password pw] -o <out>   [--force]
  cpt document pdf decrypt <in> [--password pw] -o <out>                      [--force]
  cpt document pdf replace-text <in> --replace find=replace [--pages 1] -o <out> [--force]
  cpt document pdf watermark <in> --text ... --font <ttf|otf> [--pages 1] [--size 48] [--opacity 0.2] [--degrees 45] -o <out> [--force]
  cpt document pptx filter <in> --remove 2,4 -o <out>                   remove those slides [--force]
  cpt document render <in.md|design.json> --to pptx|docx|xlsx|pdf -o <out> [--force] [--font ttf]
  cpt document diff <before> <after>      compare two documents as cpt reads them
  cpt document check <file>               preflight: empty/dense slides, missing title, uneven tables
  cpt speak <file> -o <audio>              synthesize a text file into an audio file (speaker playback is device_speak)
  cpt generate jobs | cancel <id>           list video receipts or cancel local retrieval
  cpt generate video <prompt file> -o <file> --engine <name> [--source-video <mp4>] [--submit | --poll <id> | --resume <id>]
  cpt generate image|video|music <prompt file> -o <file>
     [--reference <png|jpeg>] [--local] [--prefer local|cheapest|quality] [--max-estimate-microusd <integer>]
                                           make an image, a video or music from a prompt (engines the
                                           operator adds in connections.toml, verb = image|video|music)
     ... [--engine <a,b>] [--try first|chain|all]
                                           any of these: only these engines, in this order; first (the
                                           default): the first usable one; chain: the next when one
                                           fails; all: every one (a file each, <name>.<engine>.<ext>)
  cpt capture-audio inputs | outputs | select <event-id> --stream <microphone> [<loopback>]   CPAL devices
  cpt capture-audio devices | select <event-id> [<microphone> <loopback>] | probe <event-id> | capture <event-id> | stream <event-id> [--to <host>] | play <event-id> | stop <event-id> | done <event-id>
                                           record a granted or scheduled agenda event from approved audio inputs; stop: stop recording
                                           (early, it holds the rule that started it); done: the event is over
  cpt capture-audio probe <event-id> --stream    check selected CPAL inputs for one second without saving audio
  cpt capture-audio check-stream <event-id> [--track auto|microphone|loopback]    inspect the live grant without opening devices
  cpt capture-audio stream-mono <event-id> microphone|loopback [--to <host>]
  cpt capture-audio begin-stream|check-stream <event-id> --to <host> [--invocation <id>]
  cpt capture-audio begin-replay|check-replay <event-id> --to <host> --file <path> [--invocation <id>]
  cpt capture-audio end-io <invocation>     begin, re-check or end one bounded continuous-I/O invocation
  cpt capture-audio start <event-id> [--minutes <n>]
                                           start an ad hoc recording now: no calendar event, no grant
                                           (media.toml adhoc_minutes; the person, or a record rule with
                                           adhoc_minutes); each segment is capture, the end done
  cpt capture-audio recordings             the ad hoc recordings running or ended this week (JSON)
  cpt capture-audio evidence <event-id>    the verified segments and screenshots of an event (JSON)
  cpt capture-audio screen <event-id> [--app <app-id>] [--title <text>]
                                           a picture of the app window the event is held in, in front or not
                                           ([screen] in media.toml)
  cpt capture-audio expire                 remove the recordings and screenshots cpt wrote longer ago
                                           than keep_days (media.toml); others' files stay
  cpt capture-camera devices | status [<event-id>] | select <event-id> [<camera>] | probe <event-id> | probe --device <selector> | capture <event-id> | snapshot <event-id>
                                           select, inspect and capture a camera frame (the system's approved profile)
  cpt capture-camera start <event-id> [--minutes <n>] [--video] | recordings | stop <event-id> | done <event-id> | evidence <event-id>
                                           ad hoc camera session (media.toml adhoc_camera_minutes, adhoc_camera_video), stop/done, and verified evidence
  cpt capture-camera record <event-id> [--seconds <n>]
  cpt capture-window record <event-id> [--seconds <n>]
                                           silent MP4 segments until stop or grant end (explicit video permission)
  cpt capture-window capture <event-id> --window <start> <end>
                                           a picture of the front window during a granted or scheduled agenda event
  cpt engines [<dir>]                      the perception engines, and which are installed
  cpt box                                  the box agents' checks run in (<config>/box.toml), and
                                           whether it holds (a probe tries to break out of it)
  cpt tools [list] | check <id>... | plan <id>...
                                           the tool runtimes engines use (ffmpeg, whisper.cpp, Python
                                           environments): where each stands on this OS, what an
                                           install would run (Kyberion's tool-runtimes records)
  cpt tools install|pin|remove <id>...     install into cpt's managed folder, record its hash (a
                                           changed pinned tool is not used), or remove  [person or tools rule]

Intake (what comes into the compartments: the labels' [intake.<name>] and [recipe.<name>]):
  cpt intake [status] [<dir>]              each source: armed or what it misses, last run, stalled
  cpt intake poll [--now] [--no-run] [--compartment <c>] [<dir>]
                                           read the sources that are due (--now: all), land new items
                                           in inbox/, open the recipes' works and hand those of recipes
                                           with run to their agents (--no-run: not); exit 1 if one failed
                                           --compartment limits origins, keeps allowed routes and skips global autonomy
  cpt intake watch [--tick <dur>] [--compartment <c>] [<dir>]  poll again and again in this terminal (one JSON line a round)
  cpt intake put <compartment> <source> --name <file> (--text <t> | --file <path>)
                                           a program places an item in a drop source, as a person
                                           would in inbox/<source>/: checked (a drop source of the
                                           label, no hold, a plain new name), never replacing one
                                           already there, audited (cpt.intake-put/1)
  cpt intake dispatch [list]               items a source's classifier (classify = \"<role>\") read: its
                                           proposals, and those still waiting for it
  cpt intake dispatch <c>/<source>/<sid> <compartment>|--keep
                                           send it to a compartment that accepts it (the one proposed or
                                           another), or keep it where it came in  [person or dispatch rule]
  cpt intake scout [list]                  proposals of next work a label's [scout] role made from the
                                           compartment's own records, and what became of them
  cpt intake scout records <c>             the records summary the scout reads (no agent): each
                                           recipe's works, the compartment's holds, its record files
  cpt intake scout take|drop <c> <id>      a proposal becomes an item of the [scout] into source (its
                                           recipes work on it), or is dropped  [person, or dispatch rule
                                           of source <c>/scout; a proposal of rules or rights: person]
  cpt intake triage [me|others|info|all] [--compartment <c>]
                                           what the classifier said items ask of whom: your own
                                           actions (me, the default; also in cpt queue), the actions of
                                           someone named or of the organisation to follow up (others),
                                           what is only to know (info), or everything (all)
  cpt intake triage done <c>/<source>/<sid>
                                           an action is done: its note leaves the queue
  cpt intake schedule [show|export] [--every <dur>] [<dir>]
                                           the OS's scheduled run of cpt intake poll (launchd, systemd
                                           user timer, Task Scheduler): what it would write and run
  cpt intake schedule install|remove [--every <dur>] [<dir>]
                                           put it in place or take it away  [person or schedule rule]

Loops (<config>/loops.toml [loop.<name>]: a program the OS runs for a compartment, such as an
extension's tick; held by all, compartment:<c> or loop:<name>):
  cpt loop group <name> run               run members in order, continuing after failure (exit 2)
  cpt loop group <name> status            member freshness and watch health (exit 1 if unhealthy)
  cpt loop group <name> schedule [show|export|install|remove]  one OS job for [loop_group.<name>]
  cpt loop [list]                          each loop: its last runs and whether it stalled
  cpt loop status [<name>]                 the same; exit 1 if one stalled or the watch is late
  cpt loop run <name>                      what the OS runs: one run (skipped when held or still
                                           running; stopped past its timeout), recorded; a loop
                                           that stalled is told in its compartment's queue
  cpt loop schedule <name> [show|export]          the OS's scheduled run of cpt loop run <name>
  cpt loop schedule <name> install|remove  put it in place or take it away  [person, or a schedule
                                           rule]; the first install also installs the watch
  cpt loop watch                           what the watch's OS job runs: tells each stalled loop in
                                           its compartment's queue (once per stall), starts nothing
  cpt loop watch schedule [show|export|install|remove]
                                           the watch's own OS job (every 10 minutes)

Updates (<config>/updates.toml [update.<name>]: a new build of cpt, of a kit's programs or of a
tool; held by all, decision:update or update:<name>):
  cpt update [list]                        each update: its target, what is there, whether it is held
  cpt update run <name>                    install the build its provenance names once it is on the base
                                           with its checks passed, waited and not marked bad; between the
                                           loops' runs; checked, and put back and held if a check fails.
                                           rehearse: what only the new one would do waits for you; watch:
                                           stays until the loops ran well on it, or puts it back
                                           [person, or an update rule naming it]

The person's devices (device sources in the personal compartment, with routed sources in
any receiving compartment). The personal compartment lends an output via [lend], and the
borrowing compartment asks for it via devices. Backends and extra classes are declared in
<config>/devices.toml:
  cpt focus [<compartment> [--for <dur>] | --clear]
                                           the compartment you work for now (2h unless --for; 12h at most)
                                           [outside sessions]
  cpt device [list]                        available input and output devices and what each needs
  cpt device status [<dir>]                the personal compartment, focus, device sources and lending
  cpt device doctor [<device>...]          try screen and window, or the named devices, once [person or capture rule]
  cpt device capture <source> [<dir>]      capture and land the named source in an inbox [person,
                                           or a capture rule for screen and window]

Connections and secrets (what a label's allow can name; connections.toml in cpt's config folder):
  cpt connectors [detect]                  the MCP servers the LLMs here are set up with (Claude Code,
                                           Codex, Cursor, Gemini, Claude Desktop), with a connections.toml
                                           entry for each; names only, never values (detect: the default)
  cpt connectors setup <compartment> --interactive  select connectors, review changes and set missing secrets
  cpt connectors status <compartment>      registered connectors, with what each starts or reaches, and the
                                           permissions or secrets it lacks
  cpt connectors doctor <compartment> [--hosted]
                                           also the servers the LLMs here are set up with and whether their
                                           programs are found; --hosted asks the sign-ins for their apps
  cpt connectors setup <compartment> <name>... [--apply <plan>]
                                           preview registering and allowing the selection (missing settings
                                           only); repeat with the preview's plan to apply just that
  cpt connectors remove <compartment> <name>... [--apply <plan>]  revoke exact label entries only
  cpt connectors chatgpt <compartment>     the ChatGPT apps of that compartment's Codex sign-in, and which
                                           its label allows (chatgpt:<app>); no model is used
  cpt connectors claude-ai <compartment>   the claude.ai connectors of that compartment's Claude sign-in, and
                                           which its label allows (claude-ai:<name>)
  cpt secret [list] [<compartment>]        the names of a compartment's secrets and where they are kept
                                           (the OS's store); never the values
  cpt secret set|remove <compartment> <name>
                                           store (typed, not shown) or remove a compartment's secret, for
                                           its API key (key_secret) or connectors ({secret:<name>})
                                           [person or secret-set or secret-remove rule]
  cpt secret setup <compartment>           walk through the secrets its allowed connections still
                                           need, one at a time (typed, not shown; piped as
                                           name=value lines)
  cpt secret setup <compartment> --window [--lang ja|en]
                                           the same, each typed into a window of the OS's own
                                           (cpt.secret-setup/1: names, never values) [person]
  (secret list also names the secrets the connections a compartment's label allows still need: missing)

Low-level:
  cpt which <path>                         which compartment a path belongs to
  cpt caller                               whether the caller runs in an agent session (cpt.caller/1)
  cpt check name <name>
  cpt check [--as <id>] <read|write> <path>
                                           may the session read/write it (exit 1 = deny)
  cpt policy <path>...                     the connections every input allows
  cpt hook <agent> | cpt hook llm <connection>  the agents' hook (JSON on stdin)
  cpt mcp                                  the MCP server cpt run gives each session
  cpt help | cpt --version

The session is --as, else $CPT_SESSION, else the compartment of the current directory.
Exit codes: 0 done; 1 refused, declined, broken or a turn failed; 2 an error (the message says).
Errors go to stderr as `cpt: <message>`; when stderr is not a terminal (or CPT_OUTPUT=json), a
JSON line follows: {\"schema\":\"cpt.error/1\",\"error\":...,\"kind\":...}.";

/// The usage error of the command `a` starts, for a call that does not fit it.
fn usage_of(a: &[&str]) -> CptError {
    CptError::usage(usage_text(a))
}

/// The usage line of the command `a` starts.
fn usage_text(a: &[&str]) -> String {
    if matches!(a, ["generate"] | ["generate", "image" | "video" | "movie" | "music", ..]) {
        return "usage: cpt generate image|video|music <prompt file> -o <file> [--engine <a,b>] [--try first|chain|all]
       [--local] [--prefer local|cheapest|quality] [--max-estimate-microusd <integer>]
       [--reference <png|jpeg> | --source-video <mp4>]
       cpt generate video <prompt file> -o <file> --engine <name> [--submit | --poll <id> | --resume <id>]
       cpt generate jobs
       cpt generate cancel <id>
Use --reference for image or video. --source-video uploads the entire MP4 including audio and metadata.
Each --submit starts a new job. Use results[0].payload.id and repeat the original arguments with
--poll to check progress or --resume to save the MP4. Cancel stops local retrieval only. Provider charges may continue."
            .into();
    }
    let words: Vec<&str> = a.iter().take(2).copied().collect();
    let lines: Vec<&str> = USAGE.lines().filter(|l| l.trim_start().starts_with("cpt ")).collect();
    let find = |n: usize| -> Vec<&str> {
        let want = format!("cpt {}", words[..n].join(" "));
        lines
            .iter()
            .filter(|l| {
                let l = l.trim_start();
                // `cpt <command> a | b <x>` lists subcommands: `| b` names one of
                // <command>'s, never a top-level command of the same name.
                let alternative = n == 2 && l.starts_with(&format!("cpt {} ", words[0])) && l.contains(&format!("| {} ", words[1]));
                l.starts_with(&format!("{want} ")) || *l == want || l.starts_with(&format!("{want}|")) || alternative
            })
            .map(|l| l.trim().split("  ").next().unwrap_or_default().trim())
            .collect()
    };
    let found = (words.len() >= 2).then(|| find(2)).filter(|f| !f.is_empty()).or_else(|| (!words.is_empty()).then(|| find(1)).filter(|f| !f.is_empty()));
    match found {
        Some(ls) => {
            let mut text = format!("usage: {}", ls.join("\n       "));
            if matches!(words.as_slice(), ["capture-camera" | "capture-window"] | ["capture-camera" | "capture-window", "record"]) {
                text.push_str(if words[0] == "capture-camera" {
                    "\nRequires camera = true and camera_video = true (or ad hoc start --video). Uses the selected or default camera."
                } else {
                    "\nRequires window_video = true, an exact window app and title, and an app-window backend with stable IDs."
                });
                text.push_str("\nSilent H.264 MP4. --seconds 1..43200 includes startup and is limited by the grant.\nWithout --seconds, record until the grant ends or cpt capture-audio stop <event-id> (or cpt capture-camera stop <event-id>) stops all tracks.\nCtrl-C (or SIGTERM) stops it the same way, keeping what was recorded, and exits 130.\nInspect saved segments with cpt capture-camera evidence <event-id> (or cpt capture-audio evidence <event-id>).");
            }
            text
        }
        None => match words.first() {
            Some(w) => format!("unknown command '{w}'; see cpt help"),
            None => "see cpt help".into(),
        },
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Where a caller that keeps the person's terminal for stderr wants the error too: this
    // process's, not its children's.
    let error_file = std::env::var_os(cpt::error::ERROR_FILE_ENV).filter(|p| !p.is_empty());
    std::env::remove_var(cpt::error::ERROR_FILE_ENV);
    let code = match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("cpt: {e}");
            use std::io::IsTerminal;
            if std::env::var("CPT_OUTPUT").is_ok_and(|v| v == "json") || !std::io::stderr().is_terminal() {
                eprintln!("{}", e.to_json());
            }
            if let Some(path) = error_file {
                // The caller made the file; failing to write it loses only the copy.
                let _ = write_error_file(std::path::Path::new(&path), &format!("{}\n", e.to_json()));
            }
            ExitCode::from(e.kind.exit_code())
        }
    };
    // Interrupted (a command that listens, see cpt::interrupt): what it started was stopped
    // and its end recorded; the error, if any, was said above.
    if cpt::interrupt::by().is_some() {
        return ExitCode::from(130);
    }
    code
}

/// Write the error line to the caller's `CPT_ERROR_FILE`: only into a file that is there,
/// regular, empty (as `cpt_client` makes it) and not a link, and never for a session. cpt
/// writes it, not the agent, so the hook's write checks do not see it: it may not be a way
/// to overwrite another file.
fn write_error_file(path: &std::path::Path, line: &str) -> Result<(), String> {
    use std::io::Write;
    if std::env::var_os("CPT_SESSION").is_some() || under_a_session() {
        return Err("a session's error file is not written".into());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.file_type().is_file() || meta.len() != 0 {
        return Err("not an empty regular file".into());
    }
    #[cfg(unix)]
    let mut f: std::fs::File = {
        use rustix::fs::{Mode, OFlags};
        rustix::fs::open(path, OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty())
            .map_err(|e| format!("cannot open {}: {e}", path.display()))?
            .into()
    };
    #[cfg(not(unix))]
    let mut f = std::fs::OpenOptions::new().write(true).open(path).map_err(cpt_client::files::failed("open", path))?;
    let opened = f.metadata().map_err(cpt_client::files::failed("read", path))?;
    if !opened.is_file() || opened.len() != 0 {
        return Err("not an empty regular file".into());
    }
    f.write_all(line.as_bytes()).map_err(cpt_client::files::failed("write", path))
}

fn run(args: &[String]) -> Result<ExitCode, CptError> {
    let cwd = std::env::current_dir().map_err(|e| format!("no current directory: {e}"))?;
    let env_session = std::env::var("CPT_SESSION").ok();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    // `cpt <command> --help`: its usage, on stdout, and done. After `--` the words are
    // another program's (`cpt run -- auth login --help`).
    if a.iter().skip(1).take_while(|w| **w != "--").any(|w| ["--help", "-h"].contains(w)) {
        let words: Vec<&str> = a.iter().copied().take_while(|w| !w.starts_with('-')).collect();
        println!("{}", usage_text(&words).trim_start_matches("usage: "));
        return Ok(ExitCode::SUCCESS);
    }
    // What `run` decides from the words alone is said once per command (cli::commands).
    let (row, rest) = match a.split_first() {
        Some((word, rest)) => (command(word), rest),
        None => (None, &[][..]),
    };
    // What says it is a launch (CPT_RUN) is held to that launch's record.
    let launch = match row {
        Some(c) if !c.held_to_launch(rest) => None,
        _ => claimed_launch(&cwd, env_session.as_deref())?,
    };
    // What starts agents or runs extensions uses the operator's files only as the person
    // accepted them (see cpt::ext).
    if row.is_some_and(|c| c.governed(rest)) {
        extensions_ok(&cwd, env_session.as_deref())?;
    }
    // A word without a row is no command, whatever arm below names it: an arm added
    // without saying whether it is governed does not run.
    if row.is_none() && !a.is_empty() {
        return Err(usage_of(&a));
    }
    match a.as_slice() {
        // Who calls: an agent session or not, as cpt decides it for its own commands. For
        // programs built on cpt (cpt_client::Cpt::require_operator), so none has to guess
        // from variables a session can remove.
        ["caller"] => {
            let evidence = session_evidence();
            let (session, by, unclear) = match evidence {
                SessionEvidence::Inside(by) => (true, Some(by), None),
                SessionEvidence::Outside => (false, None, None),
                // What cannot be told apart from a session is treated as one, here as in
                // every person-only command: `session` stays true and `unclear` says why.
                SessionEvidence::Indeterminate(why) => (true, None, Some(why)),
            };
            print_json("cpt.caller/1", &json!({ "session": session, "by": by, "unclear": unclear, "person": !session && operator_present() }));
            Ok(ExitCode::SUCCESS)
        }
        ["which", path] => {
            let r = locate(Path::new(path), &cwd)?;
            let out = match &r.location {
                Location::Compartment { label, label_dir, root } => json!({
                    "path": r.path, "compartment": label.compartment, "label_dir": label_dir,
                    "allow": label.allow, "root": root,
                }),
                Location::Unlabeled { root } => json!({ "path": r.path, "unlabeled_in": root, "root": root }),
                Location::Unmanaged => json!({ "path": r.path, "unmanaged": true, "root": null }),
            };
            print_json("cpt.which/1", &out);
            Ok(ExitCode::SUCCESS)
        }
        ["check", "name", name] => {
            print_json("cpt.name-check/1", &json!({"valid":cpt::name::ok(name),"rule":cpt::name::RULE}));
            Ok(ExitCode::SUCCESS)
        }
        ["check", rest @ ..] => {
            let (as_id, rest) = match rest {
                ["--as", id, rest @ ..] => (Some(*id), rest),
                _ => (None, rest),
            };
            let [access, path] = rest else { return Err(usage_of(&a)) };
            let access: Access = access.parse()?;
            if let Some(id) = as_id {
                known_compartment(id, &cwd)?;
            }
            let session = hook::session_for(as_id.or(env_session.as_deref()), &cwd)?;
            let (_, d) = judge(session.as_ref(), access, Path::new(path), &cwd)?;
            print_json("cpt.check/1", &json!({ "session": session, "access": access, "decision": d }));
            Ok(if d.allowed { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["status", rest @ ..] => status_cmd(rest, &cwd, env_session.as_deref()),
        ["audit", ..] => audit_cmd(&a, &cwd, env_session.as_deref()),
        ["policy", paths @ ..] if !paths.is_empty() => {
            let inputs = paths.iter().map(|p| locate(&PathBuf::from(p), &cwd)).collect::<Result<Vec<_>, _>>()?;
            print_json("cpt.policy/1", &serde_json::to_value(merge_traced(&inputs)?).map_err(|e| e.to_string())?);
            Ok(ExitCode::SUCCESS)
        }
        [device @ ("capture-audio" | "capture-camera" | "capture-window"), rest @ ..] => {
            let tool = format!("cpt {device}");
            let camera = *device == "capture-camera";
            let window = *device == "capture-window";
            operator_program(&tool, env_session.as_deref())?;
            let config = config_folder()?;
            let state = state_folder()?;
            let scope = hook::session_for(None, &cwd)?;
            let place = cpt::work::place(scope.as_ref(), &cwd)?;
            if let ["select", event, ..] = rest {
                // Which inputs an event's recording uses, inside the grant the event already
                // has (it starts nothing): the person, or for a program a live `capture`
                // rule of the compartment.
                let compartment = place.compartment.as_str().to_owned();
                let subject = format!("{compartment}:capture:{event}");
                let a = cpt::autonomy::Ask { decision: "capture", compartment: &compartment, subject: &subject, what: "select", ..Default::default() };
                person_or_rule(&format!("{tool} select"), &a, env_session.as_deref(), &place.root, None)?;
            }
            if let (true, ["probe", "--device", _]) = (camera, rest) {
                let compartment = place.compartment.as_str().to_owned();
                let source = format!("{compartment}/camera");
                let subject = format!("{compartment}:camera:probe");
                let a = camera_capture_ask(&compartment, &source, &subject, "probe");
                person_or_rule(&format!("{tool} probe --device"), &a, env_session.as_deref(), &place.root, None)?;
            }
            if let (false, false, ["end-io", invocation]) = (camera, window, rest) {
                // Ending one continuous-I/O invocation only narrows what may continue. It is
                // not person-only: an operator program may end what it started, and a timer may
                // end it even while changed extension files wait for the person's accept.
                let by = caller();
                let ended = cpt::capture_io::end(&state, &place.root, place.compartment.as_str(), invocation, &by)?;
                audit::append(
                    &place.root,
                    &json!({"tool":tool,"access":"send","event":"capture-io-end","event_id":ended.event,
                    "compartment":place.compartment,"invocation":ended.id,"operation":ended.operation,
                    "status":ended.status,"by":by}),
                )?;
                print_json(
                    "cpt.capture-audio/1",
                    &json!({"invocation":ended.id,"event":ended.event,"operation":ended.operation,
                    "status":ended.status,"ended_unix":ended.ended_unix}),
                );
                return Ok(ExitCode::SUCCESS);
            }
            if let (false, [verb @ ("stop" | "done"), event]) = (window, rest) {
                // Anyone outside a session stops a recording, or says the event is over
                // (`done`: it only narrows, and the evidence is final sooner). The person
                // stopping what a rule started before the event ended trips its breaker;
                // saying the event is over is not the rule's mistake and does not.
                let done = *verb == "done";
                let mut report = cpt::capture::stop(&config, &state, &place, event, &caller(), done)?;
                if let (true, false, Some(rule), true) =
                    (person(env_session.as_deref()), done, report["rule"].as_str().map(str::to_owned), report["early"] == true)
                {
                    cpt::autonomy::hold(
                        &place.root,
                        &state,
                        &format!("rule:{rule}"),
                        &format!("breaker: the person stopped recording {event}, which the rule started, before the event ended"),
                        "breaker",
                    )?;
                    report["held"] = json!(format!("rule:{rule}"));
                    report["next"] = json!(format!("cpt unhold rule:{rule} lets the rule decide again"));
                    cpt::diag::warn("capture.rule", format!("rule {rule} started this recording; stopping it before the event ended holds the rule (breaker). cpt unhold rule:{rule} lifts it; {tool} done says the event is over without holding it"));
                }
                print_json(if camera { "cpt.capture-camera/1" } else { "cpt.capture-audio/1" }, &report);
                return Ok(ExitCode::SUCCESS);
            }
            let start = |event: &str, c: &cpt::agenda_in::Calendared| record_start(&place, event, c, env_session.as_deref());
            let goes_on = |event: &str, c: &cpt::agenda_in::Calendared| record_goes_on(&place, event, c, env_session.as_deref());
            let accepted = |reg: &cpt::store::Registered| cpt::ext::registration_accepted(&state, reg, person(env_session.as_deref()));
            let adhoc = |event: &str, minutes: u32| adhoc_start(&place, event, minutes, env_session.as_deref());
            let adhoc_on = |event: &str, minutes: u32| adhoc_goes_on(&place, event, minutes, env_session.as_deref());
            let cam_adhoc = |event: &str, minutes: u32| camera_adhoc_start(&place, event, minutes, env_session.as_deref());
            let cam_adhoc_on = |event: &str, minutes: u32| camera_adhoc_goes_on(&place, event, minutes, env_session.as_deref());
            let rule_hook = cpt::capture::RuleHook {
                start: &start,
                goes_on: &goes_on,
                adhoc: &adhoc,
                adhoc_goes_on: &adhoc_on,
                camera_adhoc: &cam_adhoc,
                camera_adhoc_goes_on: &cam_adhoc_on,
                accepted: &accepted,
                started: Default::default(),
            };
            // One request byte authorizes one fresh check. EOF closes the
            // monitor. No queued timer ticks can masquerade as fresh approvals.
            if let (false, false, [check @ ("check-stream" | "check-replay"), args @ .., "--invocation", id, "--watch"]) = (camera, window, rest) {
                let mut command = vec![*check];
                command.extend_from_slice(args);
                command.extend(["--invocation", *id]);
                let mut input = std::io::stdin().lock();
                let mut output = std::io::stdout().lock();
                let mut request = [0];
                while input.read(&mut request).map_err(|e| e.to_string())? != 0 {
                    if request != [1] {
                        return Err("invalid audio check request".into());
                    }
                    extensions_ok(&cwd, env_session.as_deref())?;
                    operator_program(&tool, env_session.as_deref())?;
                    let current = cpt::work::place(hook::session_for(None, &cwd)?.as_ref(), &cwd)?;
                    let result = cpt::capture::run(&config, &state, &current, &command, false, false, Some(&rule_hook))?;
                    if result["authorized"] != true {
                        return Err("audio permission ended".into());
                    }
                    output.write_all(&[1]).map_err(|e| e.to_string())?;
                    output.flush().map_err(|e| e.to_string())?;
                }
                return Ok(ExitCode::SUCCESS);
            }
            let report = cpt::capture::run(&config, &state, &place, rest, camera, window, Some(&rule_hook));
            // What a rule started counts toward its breaker: failures in a row hold the rule.
            if let Some(rule) = rule_hook.started.take() {
                let policy = cpt::autonomy::load(&config)?;
                cpt::autonomy::rule_outcome(&place.root, &state, &policy, &rule, report.is_ok())?;
            }
            let report = report?;
            if !matches!(rest.first(), Some(&("stream" | "stream-mono"))) {
                print_json(
                    if camera {
                        "cpt.capture-camera/1"
                    } else if window {
                        "cpt.capture-window/1"
                    } else {
                        "cpt.capture-audio/1"
                    },
                    &report,
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        ["gate", ..] => gate_cmd(&a, &cwd, env_session.as_deref()),
        ["ask", ..] => ask_cmd(&a, &cwd, env_session.as_deref()),
        ["talk", rest @ ..] => talk_cmd(rest, &cwd, env_session.as_deref()),
        ["agreement", ..] => agreement_cmd(&a, &cwd, env_session.as_deref()),
        ["stop", run, "--reason", reason @ ..] if !reason.is_empty() => {
            if env_session.is_some() {
                return Err(CptError::people_only("cpt stop is the operator's; a session does not stop others"));
            }
            let root = root_of(None, &cwd)?;
            let r = cpt::life::run_info(&root, run)?.ok_or_else(|| CptError::not_found(format!("no run '{run}'; cpt sessions lists them")))?;
            if r.status != cpt::life::RunStatus::Running {
                // Ended before the stop came: nothing to stop, and no error to a program that lost the race.
                print_json("cpt.stop/1", &json!({ "run": run, "stopped": false, "signalled": false, "status": r.status }));
                return Ok(ExitCode::SUCCESS);
            }
            let signalled = cpt::life::stop(&root, run, &reason.join(" "), &caller())?;
            print_json("cpt.stop/1", &json!({ "schema": "cpt.stop/1", "run": run, "stopped": true, "signalled": signalled }));
            Ok(ExitCode::SUCCESS)
        }
        ["hold", ..] => hold_cmd(&a, &cwd, env_session.as_deref()),
        ["unhold", scope] => {
            if env_session.is_some() || under_a_session() {
                return Err(cpt::CptError::people_only("cpt unhold is for a person at a terminal, or a program outside sessions by an unhold rule"));
            }
            let root = root_of(None, &cwd)?;
            cpt::autonomy::check_scope(scope)?;
            let state = state_folder()?;
            // The hold as it is now: a rule lifts this one only. Nothing held there: nothing
            // for a rule to decide (its day is not spent on it).
            let seen = cpt::autonomy::holds(&state)?.into_iter().find(|h| h.scope == *scope);
            let lifted = if person(env_session.as_deref()) || seen.is_some() {
                let a = cpt::autonomy::Ask {
                    decision: "unhold",
                    compartment: cpt::autonomy::scope_compartment(scope),
                    subject: scope,
                    what: scope,
                    ..Default::default()
                };
                match (person_or_rule("cpt unhold", &a, env_session.as_deref(), &root, None)?, seen) {
                    ((by, true), Some(seen)) => {
                        let rule = cpt::autonomy::rule_of(&by).ok_or("a rule decided, but its id is not in its name")?;
                        cpt::autonomy::unhold_by_rule(&root, &state, &seen, rule, &by)?
                    }
                    ((by, _), _) => cpt::autonomy::unhold(&root, &state, scope, &by)?,
                }
            } else {
                false
            };
            print_json("cpt.hold/1", &json!({ "scope": scope, "held": false, "lifted": lifted }));
            Ok(if lifted { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["autonomy", rest @ ..] => autonomy_cmd(rest, &cwd, env_session.as_deref()),
        ["tell", ..] => tell_cmd(&a, &cwd, env_session.as_deref()),
        ["agent", rest @ ..] => cpt::agent::main(rest).map(|_| ExitCode::SUCCESS),
        ["run", ..] => run_cmd(&a, &cwd, env_session.as_deref()),
        [verb @ ("read" | "listen" | "watch" | "speak"), rest @ ..] if !rest.is_empty() => perceive_cmd(verb, rest, &cwd, env_session.as_deref()),
        ["generate", "jobs"] | ["generate", "cancel", _] => {
            operator_program("cpt generate jobs/cancel", env_session.as_deref())?;
            let state = state_folder()?;
            let root = root_of(None, &cwd)?;
            if let Some(id) = a.get(2) {
                print_json("cpt.generation-job/1", &cpt::generation_jobs::cancel(&state, &root, id)?);
            } else {
                print_json("cpt.generation-jobs/1", &cpt::generation_jobs::list(&state, &root)?);
            }
            Ok(ExitCode::SUCCESS)
        }
        ["generate", verb @ ("image" | "video" | "movie" | "music"), rest @ ..] if !rest.is_empty() => perceive_cmd(verb, rest, &cwd, env_session.as_deref()),
        ["document", rest @ ..] if !rest.is_empty() => document_cmd(rest, &cwd, env_session.as_deref()),
        ["tools", rest @ ..] => tools_cmd(rest, env_session.as_deref(), &cwd),
        ["send", rest @ ..] => send_cmd(rest, env_session.as_deref(), &cwd),
        ["queue", rest @ ..] => queue_cmd(rest, env_session.as_deref(), &cwd),
        ["store", rest @ ..] => store_cmd(rest, env_session.as_deref(), &cwd),
        ["dialog", rest @ ..] => dialog_cmd(rest, env_session.as_deref(), &cwd),
        ["settings", rest @ ..] => settings_cmd(rest, env_session.as_deref(), &cwd),
        ["channel", rest @ ..] => channel_cmd(rest, env_session.as_deref(), &cwd),
        ["knowledge", ..] => knowledge_cmd(&a, &cwd, env_session.as_deref()),
        ["ext", ..] => ext_cmd(&a, &cwd, env_session.as_deref()),
        ["config", rest @ ..] => config_cmd(rest, env_session.as_deref()),
        ["connections", ..] => connections_cmd(&a, &cwd, env_session.as_deref()),
        ["agents"] => {
            let config = config_dir();
            print_json("cpt.agents/1", &cpt::context::agents(config.as_deref())?);
            Ok(ExitCode::SUCCESS)
        }
        ["models"] => {
            let config = config_dir();
            print_json("cpt.models/1", &cpt::context::windows(config.as_deref())?);
            Ok(ExitCode::SUCCESS)
        }
        ["label", ..] => label_cmd(&a, &cwd, env_session.as_deref()),
        ["console", ..] => console_cmd(&a, &cwd, env_session.as_deref()),
        ["box"] => {
            let kind = box_kind()?;
            let name = kind.label();
            let r = cpt::platform::probe(&kind, net_client().as_deref());
            print_json("cpt.box/1", &json!({ "box": name, "holds": r.is_ok(), "faults": r.err() }));
            Ok(ExitCode::SUCCESS)
        }
        // The start of a boxed command, and its watcher (see cpt::boxed::sessioned).
        #[cfg(unix)]
        ["__session", rest @ ..] => {
            let (tty, rest) = match rest {
                ["--tty", "--", r @ ..] => (true, r),
                ["--", r @ ..] => (false, r),
                _ => return Err("cpt __session [--tty] -- <program> <args>".into()),
            };
            let argv: Vec<String> = rest.iter().map(|s| s.to_string()).collect();
            Err(cpt::boxed::session_main(tty, &argv).into())
        }
        #[cfg(unix)]
        ["__watch", pid, seconds @ ..] if seconds.len() <= 1 => {
            let usage = "cpt __watch <pid> [<seconds>]";
            let seconds = seconds.first().map(|s| s.parse()).transpose().map_err(|_| usage)?;
            cpt::boxed::watch_main(pid.parse().map_err(|_| usage)?, seconds);
            Ok(ExitCode::SUCCESS)
        }
        // The box's probe: exit 0 if a connection to host:port can be made.
        ["__netprobe", addr] => {
            let ok =
                addr.parse::<std::net::SocketAddr>().ok().is_some_and(|a| std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_secs(2)).is_ok());
            Ok(if ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        // Fail-closed hook for an isolated CLI media job.
        ["__media-hook", name] => {
            let Some(adapter) = cpt::adapter::by_name(name) else {
                let reason = format!("unknown media adapter '{name}'");
                println!("{}", cpt::adapter::fallback_deny(&reason));
                eprintln!("{reason}");
                return Ok(ExitCode::from(2));
            };
            let deny = match cpt_client::files::read_string_at_most(std::io::stdin().lock(), 65536) {
                Err(e) if cpt_client::files::too_large(&e).is_some() => Some("media hook input exceeds 64 KiB".into()),
                Err(e) => Some(format!("cannot read media hook input: {e}")),
                Ok(input) => match serde_json::from_str::<serde_json::Value>(&input) {
                    Ok(value) => adapter.check_media_tool(&value),
                    Err(e) => Some(format!("invalid media hook input: {e}")),
                },
            };
            let out = adapter.render(deny.as_deref());
            if let Some(s) = out.stdout {
                println!("{s}");
            }
            if let Some(s) = out.stderr {
                eprintln!("{s}");
            }
            Ok(ExitCode::from(out.exit))
        }
        ["secret", rest @ ..] => secret_cmd(rest, env_session.as_deref(), &cwd),
        ["connectors", rest @ ..] => connectors_cmd(rest, env_session.as_deref(), &cwd),
        ["intake", rest @ ..] => intake_cmd(rest, env_session.as_deref(), &cwd),
        ["loop", rest @ ..] => loop_cmd(rest, env_session.as_deref(), &cwd),
        ["update", rest @ ..] => update_cmd(rest, env_session.as_deref(), &cwd),
        ["focus", rest @ ..] => focus_cmd(rest, env_session.as_deref(), &cwd),
        ["device", rest @ ..] => device_cmd(rest, env_session.as_deref(), &cwd),
        // A connector started with its compartment's secrets in its environment.
        ["__mcp-bridge", compartment] => mcp_bridge(compartment, false),
        ["__mcp-bridge", compartment, "--own-call"] => mcp_bridge(compartment, true),
        ["__with-secrets", compartment, ..] => with_secrets(compartment),
        ["__egress-proxy"] => {
            // The one door out of a confined network: hidden, spawn it through `cpt run` only.
            let list = std::env::var("CPT_EGRESS_ALLOW")
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            let (run, root) =
                (std::env::var("CPT_RUN").unwrap_or_default(), std::env::var("CPT_ROOT").map(std::path::PathBuf::from).unwrap_or_else(|_| cwd.clone()));
            cpt::egress::run(&list, &root, &run)?;
            Ok(ExitCode::SUCCESS)
        }
        ["engines", ..] => engines_cmd(&a, &cwd, env_session.as_deref()),
        ["mcp"] => {
            let server = cpt::mcp::Server {
                session: match env_session.as_deref() {
                    Some(s) => Some(cpt::CompartmentId::new(s)?),
                    None => None,
                },
                run: std::env::var("CPT_RUN").ok(),
                cwd: cwd.clone(),
                config_dir: config_dir(),
                state_dir: state_folder()?,
                peer_of: std::env::var(cpt::mail::PEER_OF_ENV).ok(),
                // The role is the launch's, as recorded: a session that drops the variable
                // is still held to it.
                role: match &launch {
                    Some(l) => l.start["role"].as_str().map(str::to_owned),
                    None => std::env::var(cpt::label::ROLE_ENV).ok().filter(|r| !r.is_empty()),
                },
                talks: Default::default(),
                terminals: Default::default(),
            };
            server.serve()?;
            Ok(ExitCode::SUCCESS)
        }
        ["mcp", "--external", rest @ ..] => {
            if env_session.is_some() || under_a_session() {
                return Err(CptError::people_only("cpt mcp --external is for an external client outside cpt run"));
            }
            let mut profile_arg: Option<cpt::external::Profile> = None;
            let mut it = rest.iter();
            while let Some(flag) = it.next() {
                match *flag {
                    "--profile" => {
                        let raw = it.next().ok_or_else(|| CptError::usage("usage: cpt mcp --external [--profile full|read|work|minimal]"))?;
                        profile_arg = Some(raw.parse().map_err(CptError::usage)?);
                    }
                    other => return Err(CptError::usage(format!("unknown flag {other}"))),
                }
            }
            let profile = match profile_arg {
                Some(p) => p,
                None => match std::env::var(cpt::external::PROFILE_ENV).ok().filter(|v| !v.is_empty()) {
                    Some(raw) => raw.parse().map_err(CptError::usage)?,
                    None => cpt::external::Profile::Full,
                },
            };
            let state = state_folder()?;
            let source = cpt::external::token_source_from_env(&state)?.ok_or_else(|| {
                CptError::usage(format!(
                    "cpt mcp --external requires {} or {} (issue one with: cpt mcp grant <compartment> --destination <name>)",
                    cpt::external::ENV,
                    cpt::external::FILE_ENV
                ))
            })?;
            let token = source.read(&state)?;
            cpt::external::verify(&state, &token)?;
            let server = cpt::mcp::ExternalServer::new(source, config_dir(), state, profile);
            server.serve()?;
            Ok(ExitCode::SUCCESS)
        }
        ["mcp", "clients", rest @ ..] => {
            if env_session.is_some() || under_a_session() {
                return Err(CptError::people_only("cpt mcp clients is for the person, not an agent session"));
            }
            let mut server_name = "cpt";
            let mut installed_only = false;
            let mut it = rest.iter();
            while let Some(flag) = it.next() {
                match *flag {
                    "--installed" => installed_only = true,
                    "--server-name" => {
                        server_name = it.next().ok_or_else(|| CptError::usage("usage: cpt mcp clients [--installed] [--server-name <name>]"))?;
                    }
                    other => return Err(CptError::usage(format!("unknown flag {other}"))),
                }
            }
            cpt::name::check("server name", server_name)?;
            let state = state_folder()?;
            let known = cpt::mcp_clients::load(config_dir().as_deref(), &state)?;
            let host = cpt::external_setup::host_paths(&known)?;
            let mut clients = cpt::external_setup::inspect_clients(&known, &host, &state, std::env::var_os("PATH").as_deref(), server_name);
            if installed_only {
                clients.retain(|c| c.installed);
            }
            let skill = cpt_adapter::external_clients::bundled_skill();
            let skill_sha256 = format!("sha256:{}", cpt::audit::sha256_hex(skill.content.as_bytes()));
            print_json(
                "cpt.mcp-clients/1",
                &json!({
                    "server_name": server_name,
                    "skill_uri": skill.uri,
                    "skill_sha256": skill_sha256,
                    "clients": clients,
                }),
            );
            Ok(ExitCode::SUCCESS)
        }
        ["mcp", "install-skill", rest @ ..] => {
            let mut target: Option<&str> = None;
            let mut all = false;
            let mut force = false;
            let mut dry_run = false;
            for arg in rest {
                match *arg {
                    "--all" => all = true,
                    "--force" => force = true,
                    "--dry-run" => dry_run = true,
                    other if other.starts_with('-') => return Err(CptError::usage(format!("unknown flag {other}"))),
                    other if target.is_none() => target = Some(other),
                    other => return Err(CptError::usage(format!("unexpected argument {other}"))),
                }
            }
            let root = find_root(&cwd);
            let subject = format!("external-skill:{}", target.filter(|_| !all).unwrap_or("all"));
            let who = if dry_run {
                outside_delegated_authority("cpt mcp install-skill --dry-run", env_session.as_deref())?;
                None
            } else {
                // Writing over a copy someone edited is its own operation.
                let op = if force { "replace-skill" } else { "install-skill" };
                Some(external_by("cpt mcp install-skill", op, "*", &subject, None, env_session.as_deref(), root.as_deref())?.0)
            };
            let state = state_folder()?;
            let clients = cpt::mcp_clients::load(config_dir().as_deref(), &state)?;
            let host = cpt::external_setup::host_paths(&clients)?;
            let specs: Vec<_> = if all && target.is_none() {
                let statuses = cpt::external_setup::inspect_clients(&clients, &host, &state, std::env::var_os("PATH").as_deref(), "cpt");
                statuses.into_iter().filter(|s| s.installed).filter_map(|st| clients.find(&st.id).ok()).filter(|spec| spec.skills.is_some()).collect()
            } else if let Some(id) = target.filter(|_| !all) {
                vec![clients.find(id).map_err(CptError::usage)?]
            } else {
                return Err(CptError::usage("usage: cpt mcp install-skill <client|--all> [--force] [--dry-run]"));
            };
            let results = cpt::external_setup::install_skills_batch(&specs, &host, &state, force, dry_run);
            let failures: Vec<String> = results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.client))).collect();
            if let Some(by) = who {
                if let Some(root) = root {
                    let entries: Vec<serde_json::Value> = results.iter().map(|r| json!({ "client": r.client, "status": r.status })).collect();
                    cpt::audit::append(
                        &root,
                        &json!({
                            "tool": "cpt mcp",
                            "access": "person",
                            "event": "external-skill-install",
                            "results": entries,
                            "by": by,
                            "allowed": true,
                        }),
                    )?;
                }
            }
            print_json("cpt.mcp-skill/1", &json!({ "dry_run": dry_run, "results": results }));
            if !failures.is_empty() {
                return Err(failures.join("; ").into());
            }
            Ok(ExitCode::SUCCESS)
        }
        ["mcp", "uninstall", client_id, rest @ ..] => {
            let mut server_name = "cpt";
            let mut remove_skill_flag = false;
            let mut force = false;
            let mut it = rest.iter();
            while let Some(flag) = it.next() {
                match *flag {
                    "--server-name" => {
                        server_name =
                            it.next().ok_or_else(|| CptError::usage("usage: cpt mcp uninstall <client> [--server-name <name>] [--remove-skill] [--force]"))?;
                    }
                    "--remove-skill" => remove_skill_flag = true,
                    "--force" => force = true,
                    other => return Err(CptError::usage(format!("unknown flag {other}"))),
                }
            }
            let state = state_folder()?;
            let clients = cpt::mcp_clients::load(config_dir().as_deref(), &state)?;
            let host = cpt::external_setup::host_paths(&clients)?;
            let spec = clients.find(client_id).map_err(CptError::usage)?;
            let root = find_root(&cwd);
            let path_env = std::env::var_os("PATH");
            let place = cpt::external_setup::Place { spec, host: &host, state: &state, server_name, path_env: path_env.as_deref() };
            // Taking the entry out ends its grant: decided as revoking that grant is, for its
            // compartment and in its tree.
            const WHAT: &str = "cpt mcp uninstall";
            let is_person = person(env_session.as_deref()) && !cpt::external::has_env();
            if !is_person && (cpt::external::has_env() || env_session.is_some() || under_a_session()) {
                people_only(WHAT, env_session.as_deref())?;
            }
            let grant = if is_person { None } else { cpt::external_setup::installed_grant(&place)? };
            let stored = grant.as_deref().and_then(|g| cpt::external::stored(&state, g));
            if stored.as_ref().is_some_and(|g| root.as_ref().and_then(|r| r.canonicalize().ok()).as_ref() != Some(&g.root)) {
                people_only("cpt mcp uninstall of a grant of another managed tree", env_session.as_deref())?;
            }
            let compartment = stored.as_ref().map_or("*", |g| g.compartment.as_str());
            let subject = format!("external-client:{}/{server_name}", spec.id);
            let destination = stored.as_ref().map(|g| g.destination.as_str());
            let take_out = || external_by(WHAT, "uninstall", compartment, &subject, destination, env_session.as_deref(), root.as_deref());
            // A skill is for the whole machine, so removing it is a decision of its own.
            let skill = format!("external-skill:{}", spec.id);
            let op = if force { "replace-skill" } else { "remove-skill" };
            if let (true, false, Some(root)) = (remove_skill_flag, is_person, root.as_deref()) {
                let ask = |compartment, subject, what, to| cpt::autonomy::Ask {
                    decision: "external",
                    compartment,
                    subject,
                    what,
                    to,
                    actor: Some("program"),
                    ..Default::default()
                };
                // Refused before the other is recorded as done.
                if !would_decide(WHAT, &ask(compartment, subject.as_str(), "uninstall", destination), root)? {
                    take_out()?;
                }
                would_decide(WHAT, &ask("*", skill.as_str(), op, None), root)?;
            }
            if remove_skill_flag {
                external_by(WHAT, op, "*", &skill, None, env_session.as_deref(), root.as_deref())?;
            }
            let (by, delegated) = take_out()?;
            if remove_skill_flag {
                cpt::external_setup::check_skill_target(spec, &host)?;
            }
            let gone = cpt::external_setup::uninstall_mcp(&place, delegated.then_some(&grant))?;
            // The entry is gone: what fails from here on is reported with what was done.
            let mut problems: Vec<String> = Vec::new();
            let mut revoked_grant = None;
            if let Some(g) = &gone.grant {
                match cpt::external::revoke(None, &state, g, &by) {
                    Ok(true) => revoked_grant = Some(g),
                    Ok(false) => {}
                    Err(e) => problems.push(format!("grant {g} may still be live (cpt mcp revoke {g}): {e}")),
                }
            }
            let mut removed_skill = None;
            if remove_skill_flag {
                match cpt::external_setup::remove_skill(&clients, spec, &host, &state, path_env.as_deref(), force) {
                    Ok(r) => removed_skill = Some(r),
                    Err(e) => problems.push(e),
                }
            }
            if let Some(root) = root {
                cpt::audit::append(
                    &root,
                    &json!({
                        "tool": "cpt mcp",
                        "access": "person",
                        "event": "external-client-uninstall",
                        "client": spec.id,
                        "server_name": server_name,
                        "removed_config": gone.removed,
                        "install_method": gone.method,
                        "grant": gone.grant,
                        "skill_status": removed_skill.as_ref().map(|r| r.status),
                        "by": by,
                        "allowed": true,
                    }),
                )?;
            }
            print_json(
                "cpt.mcp-uninstall/1",
                &json!({
                    "client": spec.id,
                    "server_name": server_name,
                    "config_path": gone.path,
                    "removed_config": gone.removed,
                    "install_method": gone.method,
                    "revoked_grant": revoked_grant,
                    "skill": removed_skill,
                }),
            );
            if !problems.is_empty() {
                return Err(problems.join("; ").into());
            }
            Ok(ExitCode::SUCCESS)
        }
        ["mcp", "grant", compartment, rest @ ..] => {
            let usage = "usage: cpt mcp grant <compartment> --destination <name> [--role <role>] [--mode tools|delegate|both] [--profile full|read|work|minimal] [--hours N|--minutes N] [--client <id>] [--server-name <name>] [--token-storage grant-file|keychain|inline] [--token-file <path>] [--inline-token] [--install-skill] [--force] [--dry-run|--propose --why <one line>]";
            let mut destination: Option<&str> = None;
            let mut role: Option<&str> = None;
            let mut mode = cpt::external::Mode::Both;
            let mut profile = cpt::external::Profile::Full;
            let mut hours = cpt::external::DEFAULT_HOURS;
            let mut hours_set = false;
            let mut minutes: Option<u64> = None;
            let mut token_file: Option<std::path::PathBuf> = None;
            let mut client: Option<&str> = None;
            let mut server_name = "cpt";
            let mut server_name_set = false;
            let mut inline_token = false;
            let mut explicit_storage: Option<cpt::external::TokenStorage> = None;
            let mut install_skill_flag = false;
            let mut force = false;
            let mut dry_run = false;
            let mut propose = false;
            let mut propose_why: Option<&str> = None;
            let mut it = rest.iter();
            while let Some(flag) = it.next() {
                match *flag {
                    "--install-skill" => install_skill_flag = true,
                    "--inline-token" => inline_token = true,
                    "--force" => force = true,
                    "--dry-run" => dry_run = true,
                    "--propose" => propose = true,
                    "--why" => propose_why = Some(it.next().ok_or_else(|| CptError::usage(usage))?),
                    "--destination" => destination = Some(it.next().ok_or_else(|| CptError::usage(usage))?),
                    "--role" => role = Some(it.next().ok_or_else(|| CptError::usage(usage))?),
                    "--mode" => mode = it.next().ok_or_else(|| CptError::usage(usage))?.parse().map_err(CptError::usage)?,
                    "--profile" => profile = it.next().ok_or_else(|| CptError::usage(usage))?.parse().map_err(CptError::usage)?,
                    "--hours" => {
                        hours = it.next().ok_or_else(|| CptError::usage(usage))?.parse().map_err(|_| CptError::usage("--hours takes a number"))?;
                        hours_set = true;
                    }
                    "--minutes" => {
                        minutes = Some(it.next().ok_or_else(|| CptError::usage(usage))?.parse().map_err(|_| CptError::usage("--minutes takes a number"))?)
                    }
                    "--token-file" => token_file = Some(std::path::PathBuf::from(it.next().ok_or_else(|| CptError::usage(usage))?)),
                    "--client" => client = Some(it.next().ok_or_else(|| CptError::usage(usage))?),
                    "--token-storage" => {
                        explicit_storage = Some(it.next().ok_or_else(|| CptError::usage(usage))?.parse().map_err(CptError::usage)?);
                    }
                    "--server-name" => {
                        server_name = it.next().ok_or_else(|| CptError::usage(usage))?;
                        server_name_set = true;
                    }
                    other => return Err(CptError::usage(format!("unknown flag {other}"))),
                }
            }
            let destination = destination.ok_or_else(|| CptError::usage(usage))?;
            if propose && dry_run {
                return Err(CptError::usage("--propose already validates without issuing anything; do not pass --dry-run too"));
            }
            if propose && client.is_none() {
                return Err(CptError::usage(
                    "--propose requires --client <id>: without one the applied grant's token would have to be shown in the queue answer",
                ));
            }
            if propose {
                let why = propose_why.ok_or_else(|| CptError::usage("--propose requires --why <one line>"))?;
                cpt::name::text_check("why", why, 500).map_err(CptError::usage)?;
            } else if propose_why.is_some() {
                return Err(CptError::usage("--why requires --propose"));
            }
            if dry_run || propose {
                outside_delegated_authority(if dry_run { "cpt mcp grant --dry-run" } else { "cpt mcp grant --propose" }, env_session.as_deref())?;
            } else {
                people_only("cpt mcp grant", env_session.as_deref())?;
            }
            if install_skill_flag && client.is_none() {
                return Err(CptError::usage("--install-skill requires --client <id> (or use: cpt mcp install-skill <client|--all>)"));
            }
            if server_name_set && client.is_none() {
                return Err(CptError::usage("--server-name requires --client <id>"));
            }
            if hours_set && minutes.is_some() {
                return Err(CptError::usage("--hours and --minutes are two ways to say the lifetime; pass one"));
            }
            if inline_token && client.is_none() {
                return Err(CptError::usage(
                    "--inline-token requires --client <id>; without a client the token is printed, or stored with --token-storage grant-file|keychain or --token-file <path>",
                ));
            }
            if token_file.is_some() && client.is_some() {
                return Err(CptError::usage("--token-file is for issuing without a client; with --client use --token-storage"));
            }
            if token_file.is_some() && (inline_token || explicit_storage.is_some()) {
                return Err(CptError::usage("--token-file already says where the token goes; do not pass --token-storage / --inline-token too"));
            }
            if inline_token && explicit_storage.is_some_and(|s| s != cpt::external::TokenStorage::Inline) {
                return Err(CptError::usage("--inline-token conflicts with --token-storage"));
            }
            if force && !install_skill_flag {
                return Err(CptError::usage("--force requires --install-skill"));
            }
            let storage = if token_file.is_some() {
                cpt::external::TokenStorage::GrantFile
            } else if inline_token || (client.is_none() && explicit_storage.is_none()) {
                cpt::external::TokenStorage::Inline
            } else {
                explicit_storage.unwrap_or(cpt::external::TokenStorage::GrantFile)
            };
            let root = root_of(None, &cwd)?;
            let state = state_folder()?;
            let request = cpt::external_setup_plan::GrantSetupRequest {
                compartment: compartment.to_string(),
                destination: destination.to_string(),
                role: role.map(str::to_owned),
                mode,
                profile,
                hours,
                minutes,
                token_file,
                client: client.map(str::to_owned),
                server_name: server_name.to_string(),
                token_storage: storage,
                install_skill: install_skill_flag,
                force,
            };
            let prepared = cpt::external_setup_plan::prepare(request, &root, &state, config_dir().as_deref())?;
            if dry_run {
                print_json("cpt.mcp-grant/1", &prepared.dry_run_json());
                return Ok(ExitCode::SUCCESS);
            }
            if propose {
                let payload = prepared.proposal_payload()?;
                let proposed_by = caller();
                let p = cpt::proposal::propose_mcp(
                    prepared.root(),
                    &state,
                    prepared.compartment(),
                    &payload,
                    propose_why.expect("checked above"),
                    &proposed_by,
                    cpt::clock::now_unix(),
                )?;
                cpt::queue::sync(prepared.root(), &state, cpt::clock::now_unix())?;
                print_json("cpt.proposal/1", &serde_json::to_value(&p).map_err(|e| format!("the proposal cannot be written as JSON: {e}"))?);
                return Ok(ExitCode::SUCCESS);
            }
            let by = cpt::work::actor(true, None);
            let out = cpt::external_setup_plan::execute(&prepared, &by, None)?;
            print_json("cpt.mcp-grant/1", &out);
            Ok(ExitCode::SUCCESS)
        }
        ["mcp", "revoke", "--all"] => {
            people_only("cpt mcp revoke", env_session.as_deref())?;
            let state = state_folder()?;
            let by = cpt::work::actor(true, None);
            let ids = cpt::external::revoke_matching(find_root(&cwd).as_deref(), &state, None, &by)?;
            print_json("cpt.mcp-revoke/1", &json!({ "grant": "all", "revoked": !ids.is_empty(), "revoked_count": ids.len(), "revoked_ids": ids }));
            Ok(ExitCode::SUCCESS)
        }
        ["mcp", "revoke", "--compartment", c] => {
            let state = state_folder()?;
            let id = cpt::CompartmentId::new(c)?;
            let subject = format!("external-mcp-compartment:{id}");
            let root = find_root(&cwd);
            let (by, delegated) = external_by("cpt mcp revoke --compartment", "revoke", id.as_str(), &subject, None, env_session.as_deref(), root.as_deref())?;
            let ids = if delegated {
                cpt::external::revoke_compartment_in_tree(root.as_deref().ok_or("missing managed tree")?, &state, &id, &by)?
            } else {
                cpt::external::revoke_matching(root.as_deref(), &state, Some(&id), &by)?
            };
            print_json(
                "cpt.mcp-revoke/1",
                &json!({ "grant": format!("compartment:{id}"), "revoked": !ids.is_empty(), "revoked_count": ids.len(), "revoked_ids": ids }),
            );
            Ok(ExitCode::SUCCESS)
        }
        ["mcp", "revoke", id] => {
            let state = state_folder()?;
            let stored = cpt::external::stored(&state, id);
            let compartment = stored.as_ref().map(|g| g.compartment.to_string()).unwrap_or_else(|| "*".to_owned());
            let destination = stored.as_ref().map(|g| g.destination.clone());
            let subject = format!("external-mcp-grant:{id}");
            let root = find_root(&cwd);
            let by = if stored.as_ref().is_some_and(|g| root.as_ref().and_then(|r| r.canonicalize().ok()).as_ref() != Some(&g.root)) {
                people_only("cpt mcp revoke outside the grant's managed tree", env_session.as_deref())?;
                cpt::work::actor(true, None)
            } else {
                external_by("cpt mcp revoke", "revoke", &compartment, &subject, destination.as_deref(), env_session.as_deref(), root.as_deref())?.0
            };
            let gone = cpt::external::revoke(root.as_deref(), &state, id, &by)?;
            print_json("cpt.mcp-revoke/1", &json!({ "grant": id, "revoked": gone }));
            Ok(ExitCode::SUCCESS)
        }
        ["mcp", "grants" | "list"] => {
            if env_session.is_some() || under_a_session() {
                return Err(CptError::people_only("cpt mcp grants is for the person, not an agent session"));
            }
            let state = state_folder()?;
            let now_u64 = u64::try_from(cpt::clock::now_unix()).unwrap_or(0);
            let items: Vec<serde_json::Value> = cpt::external::list(&state)
                .into_iter()
                .map(|g| {
                    let direct_egress_allowed = cpt::run::compartments(&g.root)
                        .ok()
                        .and_then(|all| all.into_iter().find(|(c, _)| c == &g.compartment).map(|(_, d)| d))
                        .and_then(|d| cpt::label::read(&d).ok())
                        .map(|l| cpt::external::check_destination(&g.root, &l, g.role.as_deref(), &g.destination, &cpt::Origin::new()).is_ok());
                    json!({
                        "grant": g.id,
                        "compartment": g.compartment,
                        "destination": g.destination,
                        "role": g.role,
                        "mode": g.mode.as_str(),
                        "root": g.root,
                        "by": g.by,
                        "created": g.created,
                        "expires": g.expires,
                        "expires_in_seconds": g.expires.saturating_sub(now_u64),
                        "renewal":g.renewal(now_u64),
                        "direct_egress_allowed": direct_egress_allowed,
                    })
                })
                .collect();
            print_json("cpt.mcp-grants/1", &json!({ "items": items }));
            Ok(ExitCode::SUCCESS)
        }
        ["mcp", ..] => Err(usage_of(&["mcp"])),
        ["work", rest @ ..] => work_cmd(rest, &cwd, env_session.as_deref()),
        ["decisions", rest @ ..] => decisions_cmd(rest, &cwd, env_session.as_deref()),
        ["agenda", rest @ ..] => agenda_cmd(rest, &cwd, env_session.as_deref()),
        ["def", rest @ ..] => def_cmd(rest, &cwd, env_session.as_deref()),
        ["process", rest @ ..] => process_cmd(rest, &cwd, env_session.as_deref()),
        ["matter", rest @ ..] => matter_cmd(rest, &cwd, env_session.as_deref()),
        ["fact", "record", rest @ ..] => fact_cmd(rest, &cwd, env_session.as_deref()),
        ["act", rest @ ..] => act_cmd(rest, &cwd, env_session.as_deref()),
        ["kit", rest @ ..] => kit_cmd(rest, &cwd, env_session.as_deref()),
        ["filter", rest @ ..] => filter_cmd(rest, &cwd, env_session.as_deref()),
        ["judgment", rest @ ..] => judgment_cmd(rest, &cwd, env_session.as_deref()),
        ["context", ..] => context_cmd(&a, &cwd, env_session.as_deref()),
        ["cost", ..] => cost_cmd(&a, &cwd, env_session.as_deref()),
        ["release", file, "--reason", reason] => release(file, reason, &cwd, env_session.as_deref()),
        ["do", rest @ ..] => do_cmd(rest, &cwd, env_session.as_deref()),
        ["guide", rest @ ..] => guide_cmd(rest, &cwd, env_session.as_deref()),
        ["new", name, opts @ ..] => {
            let id = cpt::CompartmentId::new(name)?;
            // A new compartment's label allows nothing: a rule may make one.
            let root = root_of(None, &cwd)?;
            let mut ends = cpt::life::Ends::default();
            let mut personal = false;
            let mut it = opts.iter();
            while let Some(o) = it.next() {
                if *o == "--personal" && !personal {
                    personal = true;
                    continue;
                }
                let v =
                    it.next().ok_or_else(|| CptError::usage("usage: cpt new <name> [--personal] [--until YYYY-MM-DD] [--grace <n>d] [--end stop|close]"))?;
                match *o {
                    "--until" => ends.until = Some((*v).to_owned()),
                    "--grace" => ends.grace = Some((*v).to_owned()),
                    "--end" => ends.end = serde_json::from_value(serde_json::json!(v)).map_err(|_| CptError::usage("--end is stop or close"))?,
                    _ => return Err(CptError::usage("usage: cpt new <name> [--personal] [--until YYYY-MM-DD] [--grace <n>d] [--end stop|close]")),
                }
            }
            let today = cpt::clock::today(&root)?;
            let until_days = match &ends.until {
                Some(u) => {
                    let (t, d) = (cpt::clock::parse(&today), cpt::clock::parse(u).filter(|_| cpt::clock::is_date(u)));
                    let d = d.ok_or_else(|| CptError::usage(format!("--until {u:?}: a date, YYYY-MM-DD")))?;
                    let days = (d - t.unwrap_or(d)) / 86_400;
                    if days < 0 {
                        return Err(CptError::usage(format!("--until {u}: a day not past (today is {today})")));
                    }
                    Some(days as u32)
                }
                None => None,
            };
            let grace_days = ends.grace.as_deref().map(|g| cpt::expiry::days("--grace", g)).transpose()?.map(|d| d as u32);
            let a = cpt::autonomy::Ask {
                decision: "new",
                compartment: id.as_str(),
                subject: id.as_str(),
                what: if personal { "personal" } else { "new" },
                until_days,
                grace_days,
                ..Default::default()
            };
            let (by, _) = person_or_rule("cpt new", &a, env_session.as_deref(), &root, None)?;
            let dir = if personal {
                let widen = cpt::autonomy::Ask { decision: "label", compartment: id.as_str(), subject: id.as_str(), what: "widen", ..Default::default() };
                let (label_by, _) = person_or_rule("cpt new --personal", &widen, env_session.as_deref(), &root, None)?;
                cpt::life::new_personal(&cwd, &id, &by, &ends, &label_by)?
            } else {
                cpt::life::new_compartment_ending(&cwd, &id, &by, &ends)?
            };
            println!("{}", dir.display());
            let next = if personal {
                format!("Run cpt guide --compartment {id}, then cpt device list. No device has been enabled by this command.")
            } else if id.is_common() {
                "common is shared. Use a separate work compartment for private files. Run cpt guide.".to_owned()
            } else {
                format!(
                    "  1. cpt guide --compartment {id}  (setup and next steps)\n  2. In that folder: cpt work open --goal 'First summary' --artifact work/summary.md\n  3. Write work/summary.md, then follow cpt work list and cpt queue.\nOptional AI: cpt llms, allow the chosen LLM in .label.toml, then cpt run --print before cpt run.\nDelegation is optional. Review cpt autonomy templates first: the default enables live rules."
                )
            };
            cpt::diag::CPT
                .compartment(id.as_str())
                .note("compartment.made", format!("made compartment '{id}' (inbox/ work/ out/ share/ knowledge/). Next:\n{next}"));
            Ok(ExitCode::SUCCESS)
        }
        ["close", ..] => close_cmd(&a, &cwd, env_session.as_deref()),
        ["memory", ..] => memory_cmd(&a, &cwd, env_session.as_deref()),
        ["llms", ..] => llms_cmd(&a, &cwd, env_session.as_deref()),
        ["sessions", ..] => sessions_cmd(&a, &cwd, env_session.as_deref()),
        ["handover", rest @ ..] => handover_cmd(rest, &cwd, env_session.as_deref()),
        ["backup", rest @ ..] => backup_cmd(rest, &cwd, env_session.as_deref()),
        ["restore", rest @ ..] => restore_cmd(rest, &cwd, env_session.as_deref()),
        ["share", file, to] => {
            let to = cpt::CompartmentId::new(to)?;
            let r = locate(Path::new(file), &cwd)?;
            let (Some(from), Location::Compartment { root, .. }) = (r.location.compartment().cloned(), &r.location) else {
                return Err(CptError::not_found(format!("{} is in no compartment", r.path.display())));
            };
            let (by, hash) = approve_share(root, &from, &r.path, &to, env_session.as_deref(), None)?;
            // The bytes the filters saw are the bytes shared, or none.
            let dest = cpt::life::share(&r.path, &to, &cwd, &by, Some(&hash))?;
            println!("{}", dest.display());
            Ok(ExitCode::SUCCESS)
        }
        ["hook", ..] => hook_cmd(&a, &cwd, env_session.as_deref()),
        [] => {
            println!("{DAILY}");
            Ok(ExitCode::SUCCESS)
        }
        ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        ["help", rest @ ..] => {
            let u = usage_text(rest);
            if u.starts_with("unknown command") {
                return Err(CptError::usage(u));
            }
            println!("{}", u.trim_start_matches("usage: "));
            Ok(ExitCode::SUCCESS)
        }
        ["--version" | "version" | "-V"] => {
            // The commit it was built from (build.rs); `unknown` for a build without git.
            println!("cpt {} (commit {})", env!("CARGO_PKG_VERSION"), env!("CPT_COMMIT"));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&a)),
    }
}

/// The adapter of `cpt hook <name>` (built in) or `cpt hook llm <connection>` (loaded);
/// `None` when the words name neither.
fn hook_adapter(words: &[&str]) -> Option<Result<cpt::adapter::Handle, CptError>> {
    match words {
        [name] => cpt::adapter::handle_by_name(name).map(Ok),
        ["llm", name] => Some((|| -> Result<cpt::adapter::Handle, CptError> {
            let config = config_folder()?;
            Ok(cpt::adapter::of_llm(&config, name)?)
        })()),
        _ => None,
    }
}

/// The first argument that would take a launch outside the compartment's rules.
fn refused_arg<'a>(r: &cpt::adapter::Refusals, extra: &[&'a str], from_ask: bool) -> Option<&'a str> {
    let has = |list: &[String], a: &str| list.iter().any(|x| x == a);
    if let Some(first) = extra.first().filter(|a| has(&r.subcommands, a) || (!from_ask && has(&r.ask_only, a))) {
        return Some(first);
    }
    // After `--` comes the prompt. An option may carry its value: `--opt=value`, `-cvalue`.
    let refused = |a: &str, f: &str| {
        let short = f.len() == 2 && f.starts_with('-') && !f.starts_with("--");
        a == f || a.starts_with(&format!("{f}=")) || (short && a.starts_with(f) && !a.starts_with("--"))
    };
    extra.iter().take_while(|a| **a != "--").find(|a| r.flags.iter().any(|f| refused(a, f))).copied()
}

/// `cpt work run` hands works to `cpt ask` launches.
fn ask_agent() -> cpt::ask::Launcher {
    cpt::ask::Launcher { planned_llm: None, config: config_dir(), state: state_dir(), delegated_by: None, person: person(None) }
}

fn who_for<'a>(session: Option<&'a cpt::CompartmentId>, run: Option<&'a str>) -> hook::Who<'a> {
    hook::Who { agent_session: None, run, session }
}

/// Refuse unless a person runs this at a terminal, outside every agent session.
/// Who runs an operator's command: a person at a terminal, or a program (Kyberion).
fn caller() -> String {
    if person(None) {
        cpt::work::actor(true, None)
    } else {
        "program".into()
    }
}

/// An id of the caller's own (`--ref`): a Kyberion task, a ticket.
fn valid_ref(r: &str) -> bool {
    cpt::name::reference_ok(r)
}

/// The operator's files as the person accepted them; the person at a terminal goes on, told.
fn extensions_ok(cwd: &Path, env_session: Option<&str>) -> Result<(), CptError> {
    let (Some(config), Some(state)) = (config_dir(), state_dir()) else { return Ok(()) };
    files_accepted(find_root(cwd).as_deref(), &config, &state, env_session).map(|_| ())
}

/// [`extensions_ok`], for a handler that goes on to run what those files declare: the proof
/// of the check, which `cpt`'s functions that start such a program take.
fn files_accepted(root: Option<&Path>, config: &Path, state: &Path, env_session: Option<&str>) -> Result<cpt::ext::Accepted, CptError> {
    let accepted = cpt::ext::require(root, config, state, person(env_session))?;
    if let Some(s) = accepted.pending() {
        let what: Vec<&String> = s.added.iter().chain(&s.changed).chain(&s.removed).collect();
        cpt::diag::warn(
            "ext.changed",
            format!(
                "the operator's files changed since you accepted them ({}): nothing runs on its own until you run cpt ext accept",
                what.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(", ")
            ),
        );
    }
    // The rules stand apart: a change of them stops nothing, and gives nothing either.
    if !cpt::autonomy::accepted::standing(root, config, state)?.accepted {
        cpt::diag::warn(
            "policy.changed",
            "the rules (autonomy.toml, autonomy.cedar) were changed outside cpt: what the change allows is not in force until you look (cpt autonomy changes) and run cpt autonomy accept",
        );
    }
    Ok(accepted)
}

/// Who revokes external MCP grants, takes a client's entry out or writes its skill: the
/// person, or a program outside sessions under an `external` rule that names `op`. A process
/// carrying an external grant never uses one grant's authority to decide the fate of grants.
fn external_by(
    what: &str,
    op: &str,
    compartment: &str,
    subject: &str,
    destination: Option<&str>,
    env_session: Option<&str>,
    root: Option<&Path>,
) -> Result<(String, bool), CptError> {
    if cpt::external::has_env() {
        return Err(CptError::people_only(format!("{what} is not for an external MCP grant")));
    }
    let Some(root) = root else {
        people_only(what, env_session)?;
        return Ok((cpt::work::actor(true, None), false));
    };
    let a = cpt::autonomy::Ask { decision: "external", compartment, subject, what: op, to: destination, ..Default::default() };
    person_or_rule(what, &a, env_session, root, None)
}

/// A non-executing preview or proposal an operator program may run: outside every session,
/// and never with an external-client grant. Unlike a person's operation it needs no terminal
/// or console; unlike execution it neither issues a grant nor installs client state.
fn outside_delegated_authority(what: &str, env_session: Option<&str>) -> Result<(), CptError> {
    if cpt::external::has_env() {
        return Err(CptError::people_only(format!("{what} is not for an external MCP grant")));
    }
    let evidence = if env_session.is_some() { SessionEvidence::Inside("variables") } else { session_evidence() };
    if matches!(evidence, SessionEvidence::Outside) {
        return Ok(());
    }
    if let SessionEvidence::Indeterminate(why) = evidence {
        let why = match why {
            "launches" => "the tree's launches cannot be read",
            _ => "the parent processes cannot all be read",
        };
        return Err(CptError::people_only(format!(
            "cpt cannot tell whether this process runs inside a session ({why}), so it is treated as one: {what} is not for a session"
        )));
    }
    Err(CptError::people_only(format!("{what} is not for a session")))
}

fn people_only(what: &str, env_session: Option<&str>) -> Result<(), CptError> {
    if cpt::external::has_env() {
        return Err(CptError::people_only(format!("{what} is for a person at a terminal, outside external MCP grants and cpt run")));
    }
    let evidence = if env_session.is_some() { SessionEvidence::Inside("variables") } else { session_evidence() };
    if matches!(evidence, SessionEvidence::Outside) && operator_present() {
        return Ok(());
    }
    if let SessionEvidence::Indeterminate(why) = evidence {
        let why = match why {
            "launches" => "the tree's launches cannot be read",
            _ => "the parent processes cannot all be read",
        };
        return Err(CptError::people_only(format!(
            "cpt cannot tell whether this process runs inside a session ({why}), so it is treated as one: {what} is for a person at a terminal, outside cpt run"
        )));
    }
    Err(CptError::people_only(format!("{what} is for a person at a terminal, outside cpt run")))
}

/// The box for agents' checks, chosen by the operator.
fn box_kind() -> Result<cpt::platform::BoxKind, CptError> {
    match config_dir() {
        Some(config) => Ok(cpt::boxed::box_kind(&config)?),
        None => Ok(cpt::platform::BoxKind::Native),
    }
}

/// How the box's probe reaches the network: this cpt, `__netprobe <host:port>`.
fn net_client() -> Option<Vec<String>> {
    std::env::current_exe().ok().map(|e| vec![e.display().to_string(), "__netprobe".into()])
}

/// A check an agent wrote, to run in a box like its session's: it reads the compartment
/// and common but nothing else of the tree, writes only the compartment's work/, and its
/// network — when the compartment allows hosts — is one audited door (see cpt::boxed).
/// The box is tried on a probe first; `Err` says why there is none.
fn check_command(root: &Path, dir: &Path, cmd: &str) -> Result<cpt::boxed::Prepared, CptError> {
    let config = config_folder()?;
    let state = state_folder()?;
    Ok(cpt::boxed::prepare(root, dir, cmd, &config, &state, "")?)
}

/// A person at a terminal, outside every agent session.
/// Whether the hook has given its answer (or its deadline's refusal).
static HOOK_ANSWERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How long the hook may take: 25 s (the agents give a hook 30 s or more), or
/// `CPT_HOOK_DEADLINE_MS`.
fn hook_deadline() -> std::time::Duration {
    let ms = std::env::var("CPT_HOOK_DEADLINE_MS").ok().and_then(|v| v.parse().ok()).filter(|n: &u64| *n > 0).unwrap_or(25_000);
    std::time::Duration::from_millis(ms)
}

fn person(env_session: Option<&str>) -> bool {
    env_session.is_none() && !cpt::external::has_env() && !under_a_session() && operator_present()
}

fn operator_present() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() || by_console()
}

/// Whether the person's console runs this cpt, with the grant the person gave it at a
/// terminal (see `cpt::console`).
fn by_console() -> bool {
    std::env::var_os(cpt::console::ENV).is_some()
        && state_dir().is_some_and(|s| cpt::console::held(&s, std::env::current_dir().ok().and_then(|d| find_root(&d)).as_deref()).is_some())
}

/// Whether this process runs under an agent session, though its variables were removed
/// (`env -u CPT_SESSION script -q /dev/null cpt release ...` gives a terminal too): a cpt
/// variable is set, or a running launch's agent is among its parents. When neither can
/// be told — the tree's launches cannot be read, or the parent processes cannot all be
/// read — the process is treated as a session's: what cannot be told apart from a
/// session does not do a person's operations.
fn under_a_session() -> bool {
    under_a_session_for(None)
}

fn under_a_session_for(target_root: Option<&Path>) -> bool {
    !matches!(session_evidence_for(target_root), SessionEvidence::Outside)
}

/// The launch this process says it is (`CPT_RUN`), once it has shown that it is: it holds
/// the launch's key, the launch has not ended, and the compartment and role it names are
/// the recorded ones (see `cpt::life::Launch::claimed`). The launch is looked for in its
/// tree (`CPT_ROOT`) and in the tree of the current folder; a name neither knows is no
/// launch (`None`), and has nothing recorded to act with.
fn claimed_launch(cwd: &Path, env_session: Option<&str>) -> Result<Option<cpt::life::Launch>, CptError> {
    let Some(run) = std::env::var("CPT_RUN").ok().filter(|r| !r.is_empty()) else { return Ok(None) };
    let named = std::env::var_os(cpt::hook::ROOT_ENV).filter(|r| !r.is_empty()).map(PathBuf::from);
    let key = std::env::var(cpt::life::KEY_ENV).ok();
    let role = std::env::var(cpt::label::ROLE_ENV).ok();
    let mut found = None;
    for root in named.into_iter().chain(find_root(cwd)) {
        let Some(l) = cpt::life::launch(&root, &run).map_err(|e| CptError::refused(format!("cannot read the launch {run} this says it is ({e}); refused")))?
        else {
            continue;
        };
        l.claimed(key.as_deref(), env_session, role.as_deref()).map_err(CptError::refused)?;
        found.get_or_insert(l);
    }
    Ok(found)
}

/// Why this process is taken to run under an agent session, or why that cannot be told.
enum SessionEvidence {
    /// `variables`: a cpt variable of a launch is set. `parents`: a running launch's
    /// agent, in the managed tree of the current folder, is among this process's parents.
    Inside(&'static str),
    /// The checks ran and found nothing.
    Outside,
    /// The checks could not finish: `launches` — the tree's launches cannot be read;
    /// `parents` — the parent processes cannot all be read (a sandbox refusing the
    /// look-up, a `/proc` one cannot see). Treated as a session would be: what cannot
    /// be told apart from a session does not do a person's operations.
    Indeterminate(&'static str),
}

/// The evidence, from the pieces the system can give: whether a session's variables are
/// set, the candidate launches' pids of the current folder's tree (`None`: the folder is
/// in no managed tree, so there is nothing to match the parents against), and the parent
/// chain — asked for only when there is something to match it against.
fn evidence_of(vars: bool, scan: Option<Result<Vec<u32>, ()>>, chain: impl FnOnce() -> cpt::platform::Ancestry) -> SessionEvidence {
    if vars {
        return SessionEvidence::Inside("variables");
    }
    let Some(scan) = scan else { return SessionEvidence::Outside };
    let running = match scan {
        Ok(r) => r,
        Err(()) => return SessionEvidence::Indeterminate("launches"),
    };
    if running.is_empty() {
        return SessionEvidence::Outside;
    }
    match chain() {
        // A launch among the parents read is evidence enough, however the walk ended.
        c if c.chain().iter().any(|p| running.contains(p)) => SessionEvidence::Inside("parents"),
        cpt::platform::Ancestry::Cut(_) => SessionEvidence::Indeterminate("parents"),
        _ => SessionEvidence::Outside,
    }
}

fn session_evidence() -> SessionEvidence {
    session_evidence_for(None)
}

/// The evidence for this process: its variables, the tree of its current folder (and any
/// explicit target tree), active launches recorded in `state_dir`, and its parent processes.
fn session_evidence_for(target_root: Option<&Path>) -> SessionEvidence {
    let vars = ["CPT_SESSION", "CPT_RUN", "CPT_ROOT", "CPT_ROLE", "CPT_AGENT_HOME"].iter().any(|v| std::env::var_os(v).is_some());
    let scan = || -> Result<Option<Vec<u32>>, ()> {
        let mut pids = Vec::new();
        let mut in_tree = false;
        let cwd = std::env::current_dir().map_err(|_| ())?;
        let cwd_root = cpt::locate::checked_root(&cwd).map_err(|_| ())?;
        for root in cwd_root.as_deref().into_iter().chain(target_root.filter(|r| cwd_root.as_deref() != Some(*r))) {
            in_tree = true;
            // A separate alive() probe conflates "not running" with "cannot
            // inspect". Match unfinished launches against the actual ancestry.
            let runs = cpt::life::unfinished_runs(root).map_err(|_| ())?;
            pids.extend(runs.into_iter().filter(cpt::life::matches_launch_pid).map(|r| r.pid));
        }
        if let Some(state) = state_dir() {
            pids.extend(cpt::life::active_launch_pids(&state).map_err(|_| ())?);
        }
        if !in_tree && pids.is_empty() {
            return Ok(None);
        }
        Ok(Some(pids))
    };
    evidence_of(vars, if vars { None } else { scan().transpose() }, || cpt::platform::ancestry(std::process::id(), 64))
}

fn ask(prompt: &str) -> Result<String, CptError> {
    eprint!("{prompt}");
    let mut a = String::new();
    std::io::stdin().read_line(&mut a).map_err(|e| e.to_string())?;
    Ok(a.trim().to_owned())
}

/// The most a command reads as its request on standard input (`cpt label set`, `cpt
/// autonomy propose` and others).
const STDIN_REQUEST_BYTES: u64 = 1 << 20;

/// All of standard input as text, when it is at most [`STDIN_REQUEST_BYTES`]: a longer
/// request is refused, never cut and read in part.
fn stdin_request(what: &str) -> Result<String, String> {
    let bytes = cpt_client::files::read_at_most(std::io::stdin().lock(), STDIN_REQUEST_BYTES).map_err(|e| match cpt_client::files::too_large(&e) {
        Some(_) => format!("{what}: the request on standard input is larger than {} MiB: send a smaller one", STDIN_REQUEST_BYTES >> 20),
        None => format!("{what}: cannot read standard input: {e}"),
    })?;
    String::from_utf8(bytes).map_err(|_| format!("{what}: the request on standard input is not UTF-8 text"))
}

/// The operator's configuration: `$CPT_CONFIG_DIR`, else `~/.config/cpt`.
fn config_dir() -> Option<PathBuf> {
    cpt_client::env::config_dir().map(|p| settled(&p))
}

/// Where sessions are pinned: `$CPT_STATE_DIR`, else `~/.local/state/cpt`.
fn state_dir() -> Option<PathBuf> {
    cpt_client::env::state_dir().map(|p| settled(&p))
}

/// [`config_dir`], or what to set when there is none. Said in one place: a job the OS starts
/// often has no `HOME`, and the person is told which of the two folders was not found.
pub(crate) fn config_folder() -> Result<PathBuf, CptError> {
    config_dir().ok_or_else(|| CptError::from("cpt's configuration folder is not known: set CPT_CONFIG_DIR, or HOME (it is then ~/.config/cpt)"))
}

/// [`state_dir`], or what to set when there is none (see [`config_folder`]).
pub(crate) fn state_folder() -> Result<PathBuf, CptError> {
    state_dir().ok_or_else(|| CptError::from("cpt's state folder is not known: set CPT_STATE_DIR, or HOME (it is then ~/.local/state/cpt)"))
}

/// A folder as the rules compare it: absolute, links resolved, no `.` or `..` (the part
/// that does not exist yet is taken as written, less `.` and `..`).
fn settled(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(p) };
    if let Ok(c) = abs.canonicalize() {
        return c;
    }
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    match (out.parent(), out.file_name()) {
        (Some(d), Some(n)) if d.exists() => d.canonicalize().map(|d| d.join(n)).unwrap_or(out),
        _ => out,
    }
}

/// The managed root at or above `dir` (default: the current directory).
fn root_of(dir: Option<&str>, cwd: &Path) -> Result<PathBuf, CptError> {
    let start = dir.map_or_else(|| cwd.to_path_buf(), |d| cwd.join(d));
    let start = start.canonicalize().map_err(|e| format!("{}: {e}", start.display()))?;
    find_root(&start).ok_or_else(|| not_managed(&start))
}

/// A compartment named on the command line must be one of the tree's: a typo is an error,
/// not a compartment that holds nothing.
fn known_compartment(id: &str, cwd: &Path) -> Result<(), CptError> {
    // Outside a tree there is nothing to check the name against.
    let Ok(root) = root_of(None, cwd) else { return Ok(()) };
    let all = cpt::run::compartments(&root)?;
    if all.iter().any(|(c, _)| c.as_str() == id) {
        return Ok(());
    }
    let names: Vec<&str> = all.iter().map(|(c, _)| c.as_str()).collect();
    Err(CptError::not_found(format!("no compartment '{id}' under {} (there are: {})", root.display(), names.join(", "))))
}

/// The error for a folder outside every managed tree, with what to do.
fn not_managed(dir: &Path) -> CptError {
    CptError::not_found(format!("no {ROOT_FILE} at or above {}: cd into your managed tree, or make one with `touch <folder>/{ROOT_FILE}`", dir.display()))
}

/// Print what a command answers, as JSON that names its form (`schema`, see schemas/): an
/// object gets the field, a list is given as `items`.
fn print_json(schema: &str, v: &serde_json::Value) {
    let v = match v {
        serde_json::Value::Array(items) => json!({ "schema": schema, "items": items }),
        serde_json::Value::Object(m) if !m.contains_key("schema") => {
            let mut m = m.clone();
            m.insert("schema".into(), json!(schema));
            serde_json::Value::Object(m)
        }
        other => other.clone(),
    };
    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::{evidence_of, SessionEvidence};
    use cpt::platform::Ancestry;

    fn inside(ev: &SessionEvidence) -> Option<&'static str> {
        match ev {
            SessionEvidence::Inside(by) => Some(by),
            _ => None,
        }
    }

    fn unclear(ev: &SessionEvidence) -> Option<&'static str> {
        match ev {
            SessionEvidence::Indeterminate(why) => Some(why),
            _ => None,
        }
    }

    #[test]
    fn the_session_evidence_fails_closed_and_never_invents() {
        let whole = |c: Vec<u32>| Ancestry::Whole(c);
        let cut = |c: Vec<u32>| Ancestry::Cut(c);
        // A session's variables settle it at once, whatever the rest says.
        assert_eq!(inside(&evidence_of(true, None, || panic!())), Some("variables"));
        // Outside every managed tree there is nothing to match the parents against.
        assert!(matches!(evidence_of(false, None, || panic!()), SessionEvidence::Outside));
        // A tree whose launches cannot be read: nothing is known, so not outside.
        assert_eq!(unclear(&evidence_of(false, Some(Err(())), || panic!())), Some("launches"));
        // No running launches: outside, the parents are never walked.
        assert!(matches!(evidence_of(false, Some(Ok(vec![])), || panic!()), SessionEvidence::Outside));
        // A running launch among the parents: inside, however the variables look.
        assert_eq!(inside(&evidence_of(false, Some(Ok(vec![7, 9])), || whole(vec![4, 7, 2]))), Some("parents"));
        // A whole chain without a launch: outside.
        assert!(matches!(evidence_of(false, Some(Ok(vec![7, 9])), || whole(vec![4, 3, 2])), SessionEvidence::Outside));
        // A chain cut short may continue past what was read: not outside, though no
        // launch is among the parents read — and not inside either, since none was seen.
        let ev = evidence_of(false, Some(Ok(vec![7, 9])), || cut(vec![4, 3]));
        assert_eq!(unclear(&ev), Some("parents"), "cut short, so not outside");
        assert_eq!(inside(&ev), None, "nothing seen, so not inside");
        // A launch in even a cut chain's read part is evidence enough: the launch
        // really is a parent, whatever the walk missed past the cut.
        assert_eq!(inside(&evidence_of(false, Some(Ok(vec![7])), || cut(vec![4, 7]))), Some("parents"));
    }
}
