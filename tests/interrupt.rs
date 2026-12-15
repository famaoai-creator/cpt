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
/// even once its input is closed. Files in `base`: `mcp.pid`, `peer.pid`, `started`.
fn talker(t: &tree::Tree) -> PathBuf {
    t.label("company-b", "company-b", "allow = [\"claude\"]\n[talk]\npeers = 1\n");
    let base = t.base.join("talker");
    fs::create_dir_all(&base).unwrap();
    let bin = base.join("claude");
    let py = format!(
        r#"
import json, os, subprocess, sys, time
if "--version" in sys.argv:
    sys.exit(0)
BASE, BIN, CPT = {base:?}, {bin:?}, {cpt:?}
def say(v):
    print(json.dumps(v), flush=True)
def put(name, text):
    open(BASE + "/" + name + ".tmp", "w").write(text)
    os.rename(BASE + "/" + name + ".tmp", BASE + "/" + name)
if os.environ.get("CPT_TALK_PEER_OF"):
    put("peer.pid", str(os.getpid()))
    subprocess.Popen(["sleep", "60"])
    say({{"type": "system", "subtype": "init", "session_id": "peer"}})
    for line in sys.stdin:
        say({{"type": "result", "subtype": "success", "is_error": False, "result": "heard", "session_id": "peer"}})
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
    );
    fs::write(base.join("agent.py"), py).unwrap();
    tree::program(&bin, &format!("#!/bin/sh\nexec python3 '{}' \"$@\"\n", base.join("agent.py").display()));
    bin
}

fn a_signal_to_cpt_ask_stops_the_talk_peers_its_run_started(kill_mcp_first: bool) {
    let t = tree::Tree::new();
    let bin = talker(&t);
    let base = bin.parent().unwrap().to_path_buf();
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
    a_signal_to_cpt_ask_stops_the_talk_peers_its_run_started(false);
}

#[test]
fn the_peers_are_stopped_also_when_the_agent_killed_its_cpt_mcp_first() {
    a_signal_to_cpt_ask_stops_the_talk_peers_its_run_started(true);
}
