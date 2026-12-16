//! One way to stop: a signal to `cpt ask` (or to what runs it) stops its agent with what the
//! agent started, records the end, and exits 130; a second signal exits at once; `cpt run`,
//! which becomes its agent, does not listen and ends by the signal as before. The real binary, a stand-in
//! agent, and real signals.
#![cfg(unix)]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};
#[path = "support/tree.rs"]
mod tree;

/// A Codex stand-in in `company-b` that opens its thread (leaving a helper running in its
/// group), then takes its turn and never answers it. It writes its pid (`.pid`), that the turn
/// began (`.turn`), and, unless `deaf`, that it was asked to end (`.term`) before it ends.
fn agent(t: &tree::Tree, deaf: bool) -> PathBuf {
    t.label("company-b", "company-b", "allow = [\"codex\"]\n");
    let bin = t.base.join("codex");
    let hooks = r#"{"data":[{"hooks":[{"source":"user","command":"cpt hook codex","trustStatus":"trusted","key":"key","currentHash":"hash1"}]}]}"#;
    let on_term = if deaf { "trap '' TERM".to_owned() } else { r#"trap ': > "$0.term"; exit 0' TERM"#.to_owned() };
    tree::program(
        &bin,
        &r#"#!/bin/sh
[ "$1" = --version ] && exit 0
echo $$ > "$0.pid"
echo $$ >> "$0.pids"
ON_TERM
while IFS= read -r msg; do
    id=$(printf '%s' "$msg" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
    case "$msg" in
        *'"method":"initialize"'*) r='{}' ;;
        *'"method":"hooks/list"'*) r='HOOKS' ;;
        *'"method":"thread/start"'*) sleep 60 & r='{"thread":{"id":"thread1"}}' ;;
        *'"method":"turn/start"'*) : > "$0.turn"; sleep 60 & wait $!; continue ;;
        *) exit 1 ;;
    esac
    printf '{"id":%s,"result":%s}\n' "$id" "$r"
done
"#
        .replace("HOOKS", hooks)
        .replace("ON_TERM", &on_term),
    );
    bin
}

fn wait_for(p: &Path) {
    let until = Instant::now() + Duration::from_secs(60);
    while !p.exists() {
        assert!(Instant::now() < until, "{} never came", p.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn pid_of(bin: &Path) -> u32 {
    wait_for(&bin.with_extension("pid"));
    fs::read_to_string(bin.with_extension("pid")).unwrap().trim().parse().unwrap()
}

fn signal(pid: u32) {
    assert!(cpt::platform::stop(pid, cpt::platform::Stop::Ask), "TERM to {pid}");
}

/// Wait at most `within` for `child` to end.
fn ended(child: &mut Child, within: Duration) -> std::process::ExitStatus {
    let until = Instant::now() + within;
    loop {
        if let Some(s) = child.try_wait().unwrap() {
            return s;
        }
        assert!(Instant::now() < until, "it did not end within {within:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether the launch's end was recorded with `reason` in the tree's audit log.
fn ended_as(t: &tree::Tree, reason: &str) -> bool {
    ends_as(t, reason) > 0
}

/// How many launches' ends were recorded with `reason`.
fn ends_as(t: &tree::Tree, reason: &str) -> usize {
    fs::read_to_string(t.root.join(".cpt/audit.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|e| e["event"] == "end" && e["reason"] == reason)
        .count()
}

fn ask(t: &tree::Tree, bin: &Path) -> Child {
    t.cpt("company-b").env("CPT_CODEX", bin).args(["ask", "--llm", "codex", "go"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
}

#[test]
fn a_process_group_of_zombies_is_not_alive() {
    let tmp = tempfile::tempdir().unwrap();
    let ready = tmp.path().join("ready");
    // wait_for checks existence, so publish the PID only once the file is complete.
    let script = r#"import os, sys, time
pid = os.fork()
if pid == 0:
    os._exit(0)
ready = sys.argv[1]
with open(ready + ".tmp", "w") as f:
    f.write(str(pid))
os.replace(ready + ".tmp", ready)
time.sleep(30)
"#;
    let mut cmd = std::process::Command::new("python3");
    cmd.arg("-c").arg(script).arg(&ready);
    cpt::platform::isolate(&mut cmd);
    let mut child = cmd.spawn().unwrap();
    let pid = child.id();
    wait_for(&ready);
    let grandchild: u32 = fs::read_to_string(&ready).unwrap().trim().parse().unwrap();
    assert!(cpt::platform::launch_group_alive(pid), "the leader runs");
    let until = Instant::now() + Duration::from_secs(5);
    while cpt::platform::alive(grandchild) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!cpt::platform::alive(grandchild), "the forked child is a zombie, not running");

    assert!(cpt::platform::stop(pid, cpt::platform::Stop::Force), "end the group leader");
    let until = Instant::now() + Duration::from_secs(5);
    while cpt::platform::launch_group_alive(pid) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!cpt::platform::alive(pid), "the unreaped leader is a zombie, not running");
    assert_eq!(cpt::platform::launch_groups_alive(&[pid]), [false], "zombies cannot write: the group is not alive");
    cpt::platform::stop(pid, cpt::platform::Stop::Tree);
    let _ = child.wait();
}

#[test]
fn a_signal_to_cpt_ask_stops_its_agent_with_what_it_started_and_records_the_end() {
    let t = tree::Tree::new();
    let bin = agent(&t, false);
    let mut ask = ask(&t, &bin);
    wait_for(&bin.with_extension("turn"));
    let agent = pid_of(&bin);
    assert!(cpt::platform::launch_group_alive(agent), "the agent heads its group");
    let sent = Instant::now();
    signal(ask.id());
    let status = ended(&mut ask, Duration::from_secs(10));
    assert_eq!(status.code(), Some(130), "{}", String::from_utf8_lossy(&ask.wait_with_output().unwrap().stderr));
    assert!(sent.elapsed() < Duration::from_secs(8), "{:?}", sent.elapsed());
    assert!(bin.with_extension("term").exists(), "the agent was asked to end before it was killed");
    assert!(!cpt::platform::launch_group_alive(agent), "nothing of the agent's group is left");
    assert!(ended_as(&t, "cpt ask interrupted"), "the end is recorded");
}

#[test]
fn a_second_signal_ends_cpt_ask_at_once() {
    let t = tree::Tree::new();
    // The agent does not take the request: cpt ask would wait the interrupt's grace for it.
    let bin = agent(&t, true);
    let mut ask = ask(&t, &bin);
    wait_for(&bin.with_extension("turn"));
    let agent = pid_of(&bin);
    signal(ask.id());
    std::thread::sleep(Duration::from_millis(300));
    let second = Instant::now();
    signal(ask.id());
    let status = ended(&mut ask, Duration::from_secs(10));
    let took = second.elapsed();
    // What is left is left (the stated exception); this test cleans it up.
    cpt::platform::stop(agent, cpt::platform::Stop::Tree);
    assert_eq!(status.code(), Some(130));
    assert!(took < Duration::from_secs(1), "{took:?}: not after the interrupt's grace");
}

#[test]
fn cpt_run_still_ends_on_a_signal_as_the_agent_it_became() {
    let t = tree::Tree::new();
    t.label("company-b", "company-b", "allow = [\"codex\"]\n");
    let bin = t.base.join("codex");
    // (cpt run asks its version first.)
    tree::program(&bin, "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\necho $$ > \"$0.pid\"\nexec sleep 60\n");
    let mut run = t.cpt("company-b").env("CPT_CODEX", &bin).args(["run", "--llm", "codex"]).stdin(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    assert_eq!(pid_of(&bin), run.id(), "cpt run became the agent");
    signal(run.id());
    use std::os::unix::process::ExitStatusExt;
    let status = ended(&mut run, Duration::from_secs(10));
    assert_eq!(status.signal(), Some(15), "it ended by the signal, as before: {status:?}");
}

#[test]
fn a_loop_past_its_timeout_lets_the_cpt_ask_it_runs_stop_its_agent() {
    let t = tree::Tree::new();
    let bin = agent(&t, false);
    // A wrapper that does not exec: it ends at once on the loop's TERM, and cpt ask, left in
    // its group, still has the loop's grace to stop its agent.
    let script = format!("cd '{}' && \"$0\" ask --llm codex go; exit $?", t.root.join("company-b").display());
    fs::write(
        t.config.join("loops.toml"),
        format!("[loop.x]\ncompartment = \"company-b\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", {script:?}, \"{{cpt}}\"]\nevery = \"5m\"\ntimeout = \"5s\"\n"),
    )
    .unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let started = Instant::now();
    let out = t.cpt("").env("CPT_CODEX", &bin).args(["loop", "run", "x"]).output().unwrap();
    // cpt ask's report comes first (the loop's program writes where cpt does), then the loop's.
    let v = serde_json::Deserializer::from_slice(&out.stdout).into_iter::<serde_json::Value>().filter_map(Result::ok).last().unwrap_or_default();
    assert!(
        v["run"]["error"].as_str().is_some_and(|e| e.contains("timeout")),
        "{} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(started.elapsed() < Duration::from_secs(5 + 10), "{:?}", started.elapsed());
    let agent = pid_of(&bin);
    assert!(bin.with_extension("term").exists(), "cpt ask asked its agent to end");
    assert!(!cpt::platform::launch_group_alive(agent), "nothing of the agent's group is left");
    assert!(ended_as(&t, "cpt ask interrupted"), "cpt ask recorded the end before the loop's kill");
}

#[test]
fn a_signal_to_cpt_talk_stops_every_member_at_once_and_records_each_end() {
    let t = tree::Tree::new();
    let bin = agent(&t, false);
    let mut talk = t
        .cpt("company-b")
        .env("CPT_CODEX", &bin)
        .args(["talk", "--member", "a=codex", "--member", "b=codex", "--turns", "2", "go"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The first member takes its turn (and never answers it); the second waits for its own.
    wait_for(&bin.with_extension("turn"));
    let members: Vec<u32> = fs::read_to_string(bin.with_extension("pids")).unwrap().lines().map(|l| l.trim().parse().unwrap()).collect();
    assert_eq!(members.len(), 2);
    assert!(members.iter().all(|m| cpt::platform::launch_group_alive(*m)), "each member heads its group");
    let sent = Instant::now();
    signal(talk.id());
    let status = ended(&mut talk, Duration::from_secs(10));
    let out = talk.wait_with_output().unwrap();
    assert_eq!(status.code(), Some(130), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(sent.elapsed() < Duration::from_secs(8), "{:?}", sent.elapsed());
    for m in &members {
        assert!(!cpt::platform::launch_group_alive(*m), "nothing of member {m}'s group is left");
    }
    assert_eq!(ends_as(&t, "cpt ask interrupted"), 2, "both ends are recorded");
    // What was said so far is reported: the interrupted turn, as an error.
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    assert_eq!(v["said"][0]["error"], "cpt ask was interrupted", "{}", String::from_utf8_lossy(&out.stdout));
}

/// A Claude stand-in in `company-b`, whose sessions may each start one talk peer. As cpt
/// ask's agent it starts its own `cpt mcp`, has it start a peer (`talk_start`), and never
/// answers its turn; as the peer, it heads its group with a helper in it, answers, and runs on
/// even once its input is closed (with `leaves` in `base`: ends then, leaving its helper).
/// Files in `base`: `mcp.pid`, `peer.pid`, `started`.
fn talker(t: &tree::Tree, hold_peer_probe: bool) -> PathBuf {
    t.label("company-b", "company-b", "allow = [\"claude\"]\n[talk]\npeers = 1\n");
    let base = t.base.join("talker");
    fs::create_dir_all(&base).unwrap();
    let bin = base.join("claude");
    let py = format!(
        r#"
import json, os, subprocess, sys, time
BASE, BIN, CPT = {base:?}, {bin:?}, {cpt:?}
def say(v):
    print(json.dumps(v), flush=True)
def put(name, text=""):
    open(BASE + "/" + name + ".tmp", "w").write(text)
    os.rename(BASE + "/" + name + ".tmp", BASE + "/" + name)
if "--version" in sys.argv:
    if {hold_peer_probe}:
        parent = subprocess.check_output(["ps", "-o", "args=", "-p", str(os.getppid())], text=True)
        if "--talk-peer-of" in parent:
            put("probe.pid", str(os.getpid()))
            for _ in range(1500):
                if os.path.exists(BASE + "/probe.release"):
                    break
                time.sleep(0.02)
    sys.exit(0)
if os.environ.get("CPT_TALK_PEER_OF"):
    put("peer.pid", str(os.getpid()))
    subprocess.Popen(["sleep", "60"])
    say({{"type": "system", "subtype": "init", "session_id": "peer"}})
    for line in sys.stdin:
        say({{"type": "result", "subtype": "success", "is_error": False, "result": "heard", "session_id": "peer"}})
    if os.path.exists(BASE + "/leaves"):
        sys.exit(0)
    time.sleep(60)
    sys.exit(0)
say({{"type": "system", "subtype": "init", "session_id": "main"}})
sys.stdin.readline()
env = dict(os.environ, CPT_CLAUDE=BIN, CPT_STATE_DIR={state:?}, CPT_CONFIG_DIR={config:?})
mcp = subprocess.Popen([CPT, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env)
put("mcp.pid", str(mcp.pid))
call = {{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {{"name": "talk_start", "arguments": {{"name": "p", "llm": "claude", "text": "hi"}}}}}}
mcp.stdin.write((json.dumps(call) + "\n").encode())
mcp.stdin.flush()
put("started", mcp.stdout.readline().decode())
time.sleep(60)
"#,
        base = base.display().to_string(),
        bin = bin.display().to_string(),
        cpt = env!("CARGO_BIN_EXE_cpt"),
        state = t.state.display().to_string(),
        config = t.config.display().to_string(),
        hold_peer_probe = if hold_peer_probe { "True" } else { "False" },
    );
    fs::write(base.join("agent.py"), py).unwrap();
    tree::program(&bin, &format!("#!/bin/sh\nexec python3 '{}' \"$@\"\n", base.join("agent.py").display()));
    bin
}

fn a_signal_to_cpt_ask_stops_the_talk_peers_its_run_started(kill_mcp_first: bool, peer_leaves: bool) {
    let t = tree::Tree::new();
    let bin = talker(&t, false);
    let base = bin.parent().unwrap().to_path_buf();
    if peer_leaves {
        fs::write(base.join("leaves"), "").unwrap();
    }
    let mut ask =
        t.cpt("company-b").env("CPT_CLAUDE", &bin).args(["ask", "--llm", "claude", "go"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    wait_for(&base.join("started"));
    let started = fs::read_to_string(base.join("started")).unwrap();
    assert!(started.contains("\"isError\":false"), "{started}");
    wait_for(&base.join("peer.pid"));
    let peer: u32 = fs::read_to_string(base.join("peer.pid")).unwrap().trim().parse().unwrap();
    assert!(cpt::platform::launch_group_alive(peer), "the peer heads a group of its own");
    if kill_mcp_first {
        // The agent killed its server: nothing of cpt mcp is left to end the peer.
        let mcp: u32 = fs::read_to_string(base.join("mcp.pid")).unwrap().trim().parse().unwrap();
        assert!(cpt::platform::stop(mcp, cpt::platform::Stop::Force));
        let until = Instant::now() + Duration::from_secs(10);
        while cpt::platform::alive(mcp) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(cpt::platform::launch_group_alive(peer), "the peer outlives its server");
    }
    if peer_leaves {
        // Its input closed with its server: the peer ended, its helper runs on in its group.
        let until = Instant::now() + Duration::from_secs(10);
        while cpt::platform::alive(peer) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!cpt::platform::alive(peer), "the peer ended by itself");
        assert!(cpt::platform::launch_group_alive(peer), "its helper is left in its group");
    }
    signal(ask.id());
    let status = ended(&mut ask, Duration::from_secs(15));
    let out = ask.wait_with_output().unwrap();
    // Whatever is left is this test's to clean up, after looking.
    let left = cpt::platform::launch_group_alive(peer);
    cpt::platform::stop(peer, cpt::platform::Stop::Tree);
    assert_eq!(status.code(), Some(130), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!left, "nothing of the peer's group is left");
    assert!(ended_as(&t, "cpt ask interrupted"), "cpt ask's own end is recorded");
    assert_eq!(ends_as(&t, "the session that started it to talk ended"), 1, "the peer's end is recorded");
}

#[test]
fn a_signal_to_cpt_ask_stops_the_talk_peers_its_run_started_by_their_record() {
    a_signal_to_cpt_ask_stops_the_talk_peers_its_run_started(false, false);
}

#[test]
fn the_peers_are_stopped_also_when_the_agent_killed_its_cpt_mcp_first() {
    a_signal_to_cpt_ask_stops_the_talk_peers_its_run_started(true, false);
}

/// A peer that ended by itself (its input closed with its server) leaves its helper in its
/// group; the group is stopped all the same. Also what a peer that died writing to its gone
/// server leaves, the race behind an intermittent failure of the test above.
#[test]
fn what_a_peer_that_ended_left_in_its_group_is_stopped() {
    a_signal_to_cpt_ask_stops_the_talk_peers_its_run_started(true, true);
}

/// A close in the window between the peer's `cpt run` starting and its launch being recorded
/// cannot lose the peer: until the record exists the run shares the starter's group, so it
/// ends with that group. The stand-in holds the peer's version probe while `cpt ask` is
/// interrupted, then releases it; a run that escaped the group before recording would finish
/// the probe and record or start the peer afterwards.
#[test]
fn a_close_while_a_talk_peers_launch_is_not_recorded_yet_cannot_lose_it() {
    let t = tree::Tree::new();
    let bin = talker(&t, true);
    let base = bin.parent().unwrap().to_path_buf();
    let mut ask =
        t.cpt("company-b").env("CPT_CLAUDE", &bin).args(["ask", "--llm", "claude", "go"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    wait_for(&base.join("started"));
    wait_for(&base.join("probe.pid"));
    signal(ask.id());
    let status = ended(&mut ask, Duration::from_secs(15));
    let out = ask.wait_with_output().unwrap();
    fs::write(base.join("probe.release"), "").unwrap();

    // A `cpt run` that wrongly escaped the starter's group before recording needs this time
    // to finish the probe and become the peer.
    let until = Instant::now() + Duration::from_secs(2);
    while !base.join("peer.pid").exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    let started = base.join("peer.pid").exists();
    if started {
        let peer: u32 = fs::read_to_string(base.join("peer.pid")).unwrap().trim().parse().unwrap();
        cpt::platform::stop(peer, cpt::platform::Stop::Tree);
    }
    let audit = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap_or_default();
    let recorded_after_close =
        audit.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).any(|e| e["event"] == "start" && e["peer_of"].is_string());
    assert_eq!(status.code(), Some(130), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!recorded_after_close, "the peer's launch was recorded after its starter's close had already looked");
    assert!(!started, "the unrecorded peer started after its starter was gone");
    assert!(ended_as(&t, "cpt ask interrupted"), "cpt ask's own end is recorded");
    assert_eq!(ends_as(&t, "the session that started it to talk ended"), 0, "there was no recorded peer to end");
}

/// Stand-ins for a talk peer of each protocol (`claude`: stream-json, `codex`: Codex's
/// app-server, `devin`: ACP), in `company-b`, whose sessions may each start one peer. Each
/// opens its session, leaves a helper running in its group, takes its turn and never answers
/// it, and runs on once its input is closed. Files in `base`, by kind: `<kind>.pid`,
/// `<kind>.turn` (the turn began), `<kind>.in` (every line it read), `<kind>.eof`.
fn peers(t: &tree::Tree) -> PathBuf {
    t.label("company-b", "company-b", "allow = [\"claude\", \"codex\", \"devin\"]\n[talk]\npeers = 1\n");
    let base = t.base.join("peers");
    fs::create_dir_all(&base).unwrap();
    let hooks = r#"{"data":[{"hooks":[{"source":"user","command":"cpt hook codex","trustStatus":"trusted","key":"key","currentHash":"hash1"}]}]}"#;
    let py = format!(
        r#"
import json, os, subprocess, sys, time
KIND, ARGS = sys.argv[1], sys.argv[2:]
if "--version" in ARGS:
    sys.exit(0)
BASE = {base:?}
def say(v):
    print(json.dumps(v), flush=True)
def put(name, text=""):
    p = BASE + "/" + KIND + "." + name
    open(p + ".tmp", "w").write(text)
    os.rename(p + ".tmp", p)
put("pid", str(os.getpid()))
subprocess.Popen(["sleep", "60"])
log = open(BASE + "/" + KIND + ".in", "a")
turn = None
for line in sys.stdin:
    log.write(line)
    log.flush()
    m = json.loads(line)
    if KIND == "claude":
        if m.get("type") == "user":
            put("turn")
        continue
    method, rid = m.get("method"), m.get("id")
    if method == "initialize":
        say({{"jsonrpc": "2.0", "id": rid, "result": {{}}}})
    elif method == "hooks/list":
        say({{"jsonrpc": "2.0", "id": rid, "result": {hooks}}})
    elif method == "thread/start":
        say({{"jsonrpc": "2.0", "id": rid, "result": {{"thread": {{"id": "thread1"}}}}}})
    elif method == "session/new":
        say({{"jsonrpc": "2.0", "id": rid, "result": {{"sessionId": "session1"}}}})
    elif method in ("turn/start", "session/prompt"):
        turn = rid
        if method == "turn/start":
            say({{"jsonrpc": "2.0", "id": rid, "result": {{"turn": {{"id": "turn1", "status": "inProgress", "items": []}}}}}})
        put("turn")
    elif method == "turn/interrupt":
        say({{"jsonrpc": "2.0", "id": rid, "result": {{}}}})
        say({{"jsonrpc": "2.0", "method": "turn/completed", "params": {{"threadId": "thread1", "turn": {{"id": "turn1", "status": "interrupted"}}}}}})
    elif method == "session/cancel":
        say({{"jsonrpc": "2.0", "id": turn, "result": {{"stopReason": "cancelled"}}}})
put("eof")
time.sleep(60)
"#,
        base = base.display().to_string(),
    );
    fs::write(base.join("peer.py"), py).unwrap();
    for kind in ["claude", "codex", "devin"] {
        tree::program(&base.join(kind), &format!("#!/bin/sh\nexec python3 '{}' {kind} \"$@\"\n", base.join("peer.py").display()));
    }
    // The starting session: a launch this test stands for.
    let b = cpt::label::CompartmentId::new("company-b").unwrap();
    cpt::life::start_with(&t.root, &b, "run-1-1", "claude", std::process::id(), Default::default()).unwrap();
    base
}

/// `cpt mcp` of the starting session, with the stand-ins as the agents, and a way to call its
/// tools: each call writes one request and reads its answer.
struct Mcp {
    child: Child,
    input: Option<std::process::ChildStdin>,
    output: std::io::BufReader<std::process::ChildStdout>,
    n: u64,
}

impl Mcp {
    fn start(t: &tree::Tree, base: &Path) -> Mcp {
        let mut child = t
            .cpt("company-b")
            .arg("mcp")
            .env("CPT_SESSION", "company-b")
            .env("CPT_RUN", "run-1-1")
            .env("CPT_CLAUDE", base.join("claude"))
            .env("CPT_CODEX", base.join("codex"))
            .env("CPT_DEVIN", base.join("devin"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        let output = std::io::BufReader::new(child.stdout.take().unwrap());
        Mcp { child, input, output, n: 0 }
    }

    fn call(&mut self, name: &str, args: serde_json::Value) -> (bool, String) {
        use std::io::{BufRead, Write};
        self.n += 1;
        let msg = serde_json::json!({ "jsonrpc": "2.0", "id": self.n, "method": "tools/call", "params": { "name": name, "arguments": args } });
        writeln!(self.input.as_mut().unwrap(), "{msg}").unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let r: serde_json::Value = serde_json::from_str(&line).unwrap();
        (r["result"]["isError"] == false, r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned())
    }
}

impl Drop for Mcp {
    /// A test that failed leaves no `cpt mcp` behind (it would hold the test's output open).
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The peer's launch (`cpt run` became the agent, so it has the agent's pid).
fn peer_launch(t: &tree::Tree, pid: u32) -> Option<cpt::life::Run> {
    cpt::life::runs(&t.root).unwrap().into_iter().find(|r| r.pid == pid)
}

/// Start a peer of `kind` and wait until its turn began: its pid.
fn peer_in_its_turn(t: &tree::Tree, base: &Path, mcp: &mut Mcp, kind: &str) -> u32 {
    let (ok, out) = mcp.call("talk_start", serde_json::json!({ "name": "p", "llm": kind, "text": "hi" }));
    assert!(ok, "{out}");
    wait_for(&base.join(format!("{kind}.turn")));
    let pid: u32 = fs::read_to_string(base.join(format!("{kind}.pid"))).unwrap().trim().parse().unwrap();
    assert!(cpt::platform::launch_group_alive(pid), "the peer heads a group of its own");
    let until = Instant::now() + Duration::from_secs(30);
    while peer_launch(t, pid).is_none() {
        assert!(Instant::now() < until, "the peer's launch was never recorded");
        std::thread::sleep(Duration::from_millis(20));
    }
    pid
}

/// Wait at most `within` for the peer's group to be gone and its end recorded: how long it took.
fn peer_ended(t: &tree::Tree, pid: u32, within: Duration) -> Duration {
    let from = Instant::now();
    loop {
        let recorded = peer_launch(t, pid).is_some_and(|r| r.status != cpt::life::RunStatus::Running);
        if recorded && !cpt::platform::launch_group_alive(pid) {
            return from.elapsed();
        }
        if from.elapsed() > within {
            cpt::platform::stop(pid, cpt::platform::Stop::Tree);
            panic!("the peer was not stopped and recorded within {within:?} (recorded: {recorded})");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// How many messages `run` sent (mailed replies, for a peer).
fn sent_by(t: &tree::Tree, run: &str) -> usize {
    cpt::audit::read(&t.root, None, None).unwrap().iter().filter(|e| e["event"] == "sent" && e["run"] == run).count()
}

/// `talk_end` on a peer in the middle of its turn: the turn is cut, a message queued behind it
/// is dropped, no reply is mailed, and the peer's group is gone and its end recorded within
/// the close (CLOSE_GRACE, CLOSE_GONE, the recording), not after its turn's 600 s. The agent
/// is asked to cancel its turn in its own protocol, ahead of its input's end, when it has one
/// (`cancel`: the line it reads, by its method); this one ignores it, so the close stops it.
fn talk_end_cuts_a_peer_turn(kind: &str, cancel: Option<(&str, serde_json::Value)>) {
    let t = tree::Tree::new();
    let base = peers(&t);
    let mut mcp = Mcp::start(&t, &base);
    let pid = peer_in_its_turn(&t, &base, &mut mcp, kind);
    let run = peer_launch(&t, pid).unwrap().run;
    let (ok, out) = mcp.call("talk_send", serde_json::json!({ "to": "p", "text": "and then" }));
    assert!(ok, "{out}");
    let asked = Instant::now();
    let (ok, out) = mcp.call("talk_end", serde_json::json!({ "name": "p" }));
    assert!(ok, "{out}");
    assert!(asked.elapsed() < Duration::from_secs(5), "talk_end does not wait for the close: {:?}", asked.elapsed());
    let took = peer_ended(&t, pid, Duration::from_secs(20));
    assert!(took < Duration::from_secs(16), "{took:?}");
    let (ok, inbox) = mcp.call("talk_inbox", serde_json::json!({}));
    assert!(ok && inbox == "no messages", "no reply is mailed for a cut turn: {inbox}");
    assert_eq!(sent_by(&t, &run), 0, "no reply is mailed for a cut turn");
    let read = fs::read_to_string(base.join(format!("{kind}.in"))).unwrap();
    assert!(!read.contains("and then"), "the queued message was dropped: {read}");
    let lines: Vec<serde_json::Value> = read.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let prompt = lines.iter().position(|l| ["user", "turn/start", "session/prompt"].iter().any(|m| l["type"] == *m || l["method"] == *m)).unwrap();
    let after: Vec<&serde_json::Value> = lines[prompt + 1..].iter().collect();
    match cancel {
        Some((method, params)) => {
            assert_eq!(after.len(), 1, "{read}");
            assert_eq!(after[0]["method"], method, "{read}");
            assert_eq!(after[0]["params"], params, "{read}");
            assert!(base.join(format!("{kind}.eof")).exists(), "then its input closed");
        }
        None => assert!(after.is_empty(), "{read}"),
    }
    drop(mcp.input.take());
    assert!(ended(&mut mcp.child, Duration::from_secs(10)).success());
}

#[test]
fn talk_end_cuts_a_stream_json_peer_turn() {
    // Claude Code's interrupt is not checked: nothing is sent.
    talk_end_cuts_a_peer_turn("claude", None);
}

#[test]
fn talk_end_cuts_a_codex_peer_turn() {
    talk_end_cuts_a_peer_turn("codex", Some(("turn/interrupt", serde_json::json!({ "threadId": "thread1", "turnId": "turn1" }))));
}

#[test]
fn talk_end_cuts_an_acp_peer_turn() {
    talk_end_cuts_a_peer_turn("devin", Some(("session/cancel", serde_json::json!({ "sessionId": "session1" }))));
}

#[test]
fn the_end_of_cpt_mcps_input_does_not_wait_for_a_peer_turn() {
    let t = tree::Tree::new();
    let base = peers(&t);
    let mut mcp = Mcp::start(&t, &base);
    let pid = peer_in_its_turn(&t, &base, &mut mcp, "claude");
    let closed = Instant::now();
    drop(mcp.input.take());
    let status = ended(&mut mcp.child, Duration::from_secs(20));
    assert!(status.success(), "{status:?}");
    assert!(closed.elapsed() < Duration::from_secs(16), "{:?}", closed.elapsed());
    peer_ended(&t, pid, Duration::from_secs(1));
}
