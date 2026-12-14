//! One action, several engines (Kyberion's generate_image / generate_video with seam
//! selection): the engine named, the first usable one, one after another until one
//! works, or all of them. Which engines may see the prompt is the data's label's say.
use cpt::perceive::{self, Pick, Strategy, Verb};
use cpt::*;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
#[path = "support/tree.rs"]
mod tree;

struct M {
    _tmp: tempfile::TempDir,
    config: PathBuf,
    state: PathBuf,
    root: PathBuf,
}

fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    platform::make_executable(path).unwrap();
}

/// Engines (in name order): img-a writes "A", img-b copies the prompt, img-bad fails,
/// img-cloud is not in company-b's allow.
fn machine() -> M {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let m = M { config: base.join("config"), state: base.join("state"), root: base.join("tree"), _tmp: tmp };
    let bin = base.join("bin");
    script(&bin.join("img-a"), "printf A > \"$2\"");
    script(&bin.join("img-b"), "cat \"$1\" > \"$2\"");
    script(&bin.join("img-bad"), "echo no quota >&2; exit 3");
    let engine = |name: &str, prog: &str| {
        format!("[{name}]\nkind = \"engine\"\nverb = \"image\"\nexts = [\"txt\"]\ncommand = [\"{}\", \"{{in}}\", \"{{out}}\"]\n", bin.join(prog).display())
    };
    fs::create_dir_all(&m.config).unwrap();
    fs::write(
        m.config.join("connections.toml"),
        [engine("img-a", "img-a"), engine("img-b", "img-b"), engine("img-bad", "img-bad"), engine("img-cloud", "img-a")].concat(),
    )
    .unwrap();
    fs::create_dir_all(m.root.join("b/work")).unwrap();
    fs::create_dir_all(m.root.join("a")).unwrap();
    fs::write(m.root.join(ROOT_FILE), "").unwrap();
    fs::write(m.root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"img-a\", \"img-b\", \"img-bad\"]\n").unwrap();
    fs::write(m.root.join("a/.label.toml"), "compartment = \"company-a\"\n").unwrap();
    fs::write(m.root.join("b/work/prompt.txt"), "a quiet harbour at dawn").unwrap();
    m
}

impl M {
    fn act(&self, pick: Pick, out: &str) -> Result<perceive::Acted, String> {
        let b = CompartmentId::new("company-b").unwrap();
        let who = hook::Who { claude_session: None, run: Some("r1"), session: Some(&b) };
        let env = perceive::Env { config_dir: Some(&self.config), state_dir: &self.state };
        perceive::act(Verb::Image, &self.root.join("b/work/prompt.txt"), Some(&self.root.join(out)), &self.root.join("b"), &who, &env, &pick)
            .map_err(String::from)
    }
    fn engine_rows(&self) -> Vec<Value> {
        audit::read(&self.root, None, None).unwrap().into_iter().filter(|l| l["event"] == "engine").collect()
    }
}

fn pick(engines: &[&str], strategy: Strategy) -> Pick {
    Pick { engines: engines.iter().map(|s| (*s).into()).collect(), strategy }
}

#[test]
fn the_first_usable_engine_or_the_one_named() {
    let m = machine();
    let a = m.act(Pick::default(), "b/work/x.png").unwrap();
    assert_eq!((a.results.len(), a.results[0].engine.as_str()), (1, "img-a"));
    assert_eq!(fs::read_to_string(m.root.join("b/work/x.png")).unwrap(), "A");
    // img-cloud is not in B's allow: left out, and said why.
    assert!(a.excluded.iter().any(|f| f.engine == "img-cloud" && f.why.contains("allow")));
    let a = m.act(pick(&["img-b"], Strategy::First), "b/work/y.png").unwrap();
    assert_eq!(a.results[0].engine, "img-b");
    assert_eq!(fs::read_to_string(m.root.join("b/work/y.png")).unwrap(), "a quiet harbour at dawn");
    // Named, failing: the failure is the answer.
    let e = m.act(pick(&["img-bad"], Strategy::First), "b/work/z.png").unwrap_err();
    assert!(e.contains("no quota"), "{e}");
    // Named, not allowed or not there: said, with those that can.
    assert!(m.act(pick(&["img-cloud"], Strategy::First), "b/work/z.png").unwrap_err().contains("allow list"));
    assert!(m.act(pick(&["dalle"], Strategy::First), "b/work/z.png").unwrap_err().contains("img-a, img-b"));
}

#[test]
fn a_chain_goes_on_to_the_next_when_one_fails() {
    let m = machine();
    let a = m.act(pick(&["img-bad", "img-b", "img-a"], Strategy::Chain), "b/work/x.png").unwrap();
    assert_eq!(a.results.len(), 1);
    assert_eq!(a.results[0].engine, "img-b", "it stops at the first that works");
    assert_eq!(a.failed[0].engine, "img-bad");
    let e = m.act(pick(&["img-bad"], Strategy::Chain), "b/work/x.png").unwrap_err();
    assert!(e.contains("every engine failed"), "{e}");
}

#[test]
fn all_keeps_every_result_beside_the_name_asked() {
    let m = machine();
    let a = m.act(pick(&[], Strategy::All), "b/work/cover.png").unwrap();
    let got: Vec<&str> = a.results.iter().map(|p| p.engine.as_str()).collect();
    assert_eq!(got, vec!["img-a", "img-b"]);
    assert_eq!(fs::read_to_string(m.root.join("b/work/cover.img-a.png")).unwrap(), "A");
    assert!(m.root.join("b/work/cover.img-b.png").is_file());
    assert!(!m.root.join("b/work/cover.img-bad.png").exists());
    assert_eq!(a.failed.len(), 1);
    // Every engine that saw the prompt is in the log, with the file it wrote; never the prompt.
    let rows = m.engine_rows();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r["builtin"] == false && r["out"].is_string()));
    assert!(!serde_json::to_string(&audit::read(&m.root, None, None).unwrap()).unwrap().contains("quiet harbour"));
}

#[test]
fn nothing_runs_when_a_file_may_not_be_written() {
    let m = machine();
    // Into compartment A's folder: refused before any engine sees the prompt.
    assert!(m.act(Pick::default(), "a/x.png").is_err());
    assert!(m.act(pick(&[], Strategy::All), "a/x.png").is_err());
    assert!(m.engine_rows().is_empty());
    // A verb no engine does: what the operator adds.
    let b = CompartmentId::new("company-b").unwrap();
    let who = hook::Who { claude_session: None, run: None, session: Some(&b) };
    let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
    let e = perceive::act(Verb::Video, &m.root.join("b/work/prompt.txt"), Some(&m.root.join("b/work/v.mp4")), &m.root.join("b"), &who, &env, &Pick::default())
        .unwrap_err();
    assert!(e.message.contains("connections.toml") && e.message.contains("verb = \"video\""), "{e}");
    assert_eq!("generate_movie".parse::<Verb>().unwrap(), Verb::Video);
    assert!(Pick::parse(Some("a, b"), Some("fallback")).is_ok_and(|p| p.engines == ["a", "b"] && p.strategy == Strategy::Chain));
    assert!(Pick::parse(None, Some("best")).is_err());
}

#[test]
fn the_command_and_a_session_ask_the_same_way() {
    let m = machine();
    let o = tree::cpt()
        .args(["generate", "image", "work/prompt.txt", "-o", "work/c.png", "--engine", "img-bad,img-a", "--try", "chain"])
        .current_dir(m.root.join("b"))
        .env("CPT_STATE_DIR", &m.state)
        .env("CPT_CONFIG_DIR", &m.config)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let body = if v.get("results").is_some() { v.clone() } else { v["data"].clone() };
    assert_eq!(body["results"][0]["engine"], "img-a", "{v}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("img-bad failed"));
    // The MCP tool of a session.
    let s = mcp::Server {
        session: Some(CompartmentId::new("company-b").unwrap()),
        run: Some("r2".into()),
        cwd: m.root.join("b"),
        config_dir: Some(m.config.clone()),
        state_dir: m.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let (_, text) = tree::mcp_call(&s, "generate", serde_json::json!({ "kind": "image", "path": "work/prompt.txt", "out": "work/d.png", "try": "all" }));
    assert!(text.contains("[engine: img-a") && text.contains("[engine: img-b") && text.contains("img-bad failed"), "{text}");
    assert!(m.root.join("b/work/d.img-b.png").is_file());
}

#[test]
fn a_registered_generation_command_may_not_use_the_internal_namespace() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    fs::create_dir(&config).unwrap();
    let manifest = dir.path().join("internal-image.json");
    let program = std::env::current_exe().unwrap().to_string_lossy().into_owned();
    let definition = serde_json::json!({
        "schema": "cpt.generation-extension/1", "id": "internal-image", "backend": "model-tool", "capability": "image",
        "network": false, "transport": {
            "kind":"command",
            "argv":[program, "{in}", "{out}", "internal:text"],
            "sha256":"0".repeat(64),
        }
    });
    fs::write(&manifest, definition.to_string()).unwrap();
    let error = generation_registry::check(&config, &manifest).unwrap_err();
    assert!(error.contains("reserved internal: namespace"), "{error}");
}

#[test]
fn a_registered_native_engine_runs_the_verified_copy_inside_the_job_box() {
    let m = machine();
    let bin = m.config.join("native-image");
    script(&bin, r#"printf '%s' "$0" > "$2""#);
    let manifest = m.config.join("register.json");
    let definition = serde_json::json!({
        "schema": "cpt.generation-extension/1", "id": "native-image", "backend": "model-tool", "capability": "image",
        "network": false, "transport": {
            "kind":"command",
            "argv":[bin, "{in}", "{out}"],
            "sha256":audit::sha256_hex(&fs::read(&bin).unwrap()),
        }
    });
    let bytes = definition.to_string();
    fs::write(&manifest, &bytes).unwrap();
    generation_registry::register(Some(&m.root), &m.config, &m.state, &manifest, &audit::sha256_hex(bytes.as_bytes())).unwrap();
    fs::write(m.root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"native-image\"]\n").unwrap();
    let run = || m.act(pick(&["native-image"], Strategy::First), "b/work/native.png");
    assert!(run().unwrap_err().contains("pending approval"));
    ext::accept(Some(&m.root), &m.config, &m.state, "person:test").unwrap();
    run().unwrap();
    let executed = PathBuf::from(fs::read_to_string(m.root.join("b/work/native.png")).unwrap());
    assert_ne!(executed, bin);
    assert_eq!(executed.file_name(), bin.file_name());
    assert!(!executed.exists(), "the verified file is released when the job returns");
    script(&bin, "exit 0");
    assert!(run().unwrap_err().contains("SHA-256"));
}

fn model_config(url: &str, verb: &str, api: &str) -> String {
    format!(
        r#"
[art]
kind="engine"
verb="{verb}"
model_ref="provider"
exts=["txt"]
network=true

[provider]
kind="llm"
agent="api"
model="model.1"
settings.protocol="openai"
settings.url="{url}"
settings.generation."model.1".{verb}="{api}"
"#
    )
}

fn model_machine(url: &str, verb: &str, api: &str) -> M {
    let m = machine();
    fs::write(m.config.join("connections.toml"), model_config(url, verb, api)).unwrap();
    fs::write(m.root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"art\",\"provider\"]\n").unwrap();
    m
}

fn media_server(replies: Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    media_server_with_hook(replies, |_| {})
}

fn media_server_with_hook(replies: Vec<Vec<u8>>, before_reply: impl Fn(&str) + Send + 'static) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", server.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for reply in replies {
            let reply = if reply.starts_with(b"{") {
                String::from_utf8(reply).unwrap().replace("$BASE", &format!("http://{}/v1", server.local_addr().unwrap())).into_bytes()
            } else {
                reply
            };
            let (mut socket, _) = server.accept().unwrap();
            let mut reader = BufReader::new(&socket);
            let mut request = String::new();
            let mut len = 0;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                    len = size.trim().parse().unwrap();
                }
                request.push_str(&line);
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            request.push_str(&String::from_utf8_lossy(&body));
            before_reply(&request);
            requests.push(request);
            write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", reply.len()).unwrap();
            socket.write_all(&reply).unwrap();
        }
        requests
    });
    (url, thread)
}

#[test]
fn model_requires_declared_output_and_both_permissions() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let config = model_config(&url, "image", "responses");
    for bad in [
        config.replace("network=true", "network=false"),
        config.replace(".image=", ".video="),
        config.replace("responses", "videos"),
        config.replace(&url, "http://localhost.example.com"),
        config.replace("model_ref=\"provider\"", "model_ref=\"unknown\""),
        config.replace("network=true", "network=true\ncommand=[\"echo\"]"),
    ] {
        assert!(connect::Connections::parse(&bad).is_err(), "{bad}");
    }
    let m = model_machine(&url, "image", "responses");
    assert!(m.act(Pick::default(), "b/work/x.jpg").unwrap_err().contains(".png"));
    for name in ["provider", "art"] {
        fs::write(m.root.join("b/.label.toml"), format!("compartment = \"company-b\"\nallow = [\"{name}\"]\n")).unwrap();
        assert!(m.act(Pick::default(), "b/work/x.png").unwrap_err().contains("allow"));
    }
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
}

#[test]
fn cli_generates_png_with_each_image_transport() {
    use base64::Engine as _;
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let encoded = base64::engine::general_purpose::STANDARD.encode(png.get_ref());
    for (api, path, reply) in [
        (
            "chat",
            "chat/completions",
            serde_json::json!({"choices":[{"message":{"images":[{"image_url":{"url":format!("data:image/png;base64,{encoded}")}}]}}]}),
        ),
        (
            "gemini",
            "models/model.1:generateContent",
            serde_json::json!({"candidates":[{"content":{"parts":[{"text":"ok"},{"inlineData":{"mimeType":"image/png","data":encoded}}]}}]}),
        ),
        ("responses", "responses", serde_json::json!({"output":[{"type":"image_generation_call","status":"completed","result":encoded}]})),
        ("images", "images/generations", serde_json::json!({"data":[{"b64_json":encoded}]})),
    ] {
        let (url, server) = media_server(vec![reply.to_string().into_bytes()]);
        let m = model_machine(&url, "image", api);
        let o = tree::cpt()
            .args(["generate", "image", "work/prompt.txt", "-o", "work/art.png", "--engine", "art"])
            .current_dir(m.root.join("b"))
            .env("CPT_CONFIG_DIR", &m.config)
            .env("CPT_STATE_DIR", &m.state)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let result: Value = serde_json::from_slice(&o.stdout).unwrap();
        let schema: Value = serde_json::from_str(include_str!("../schemas/cpt.generated-media-1.schema.json")).unwrap();
        assert!(jsonschema::is_valid(&schema, &result["results"][0]["payload"]));
        assert_eq!(fs::read(m.root.join("b/work/art.png")).unwrap(), *png.get_ref());
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with(&format!("POST /v1/{path} ")));
        assert!(requests[0].contains("a quiet harbour at dawn"));
        assert_eq!(m.engine_rows()[0]["model"], "model.1");
        assert!(!m.engine_rows()[0].to_string().contains("harbour"));
    }
}

#[test]
fn invalid_media_preserves_destination() {
    let (url, server) = media_server(vec![br#"{"data":[{"b64_json":"YWJj"}]}"#.to_vec()]);
    let m = model_machine(&url, "image", "images");
    fs::write(m.root.join("b/work/art.png"), "original").unwrap();
    assert!(m.act(Pick::default(), "b/work/art.png").unwrap_err().contains("PNG"));
    server.join().unwrap();
    assert_eq!(fs::read_to_string(m.root.join("b/work/art.png")).unwrap(), "original");
}

#[test]
fn mcp_polls_video_and_fetches_content() {
    let mp4 = b"\0\0\0\x10ftypisom0000\0\0\0\x2cmoov\0\0\0\x24trak\0\0\0\x1cmdia\0\0\0\x14hdlr00000000vide\0\0\0\x09mdatY";
    let (url, server) =
        media_server(vec![br#"{"id":"video_1","status":"queued"}"#.to_vec(), br#"{"id":"video_1","status":"completed","seconds":"4"}"#.to_vec(), mp4.to_vec()]);
    let m = model_machine(&url, "video", "videos");
    fs::write(m.root.join("b/work/still.png"), reference_fixture()).unwrap();
    let s = mcp::Server {
        session: Some(CompartmentId::new("company-b").unwrap()),
        run: Some("media".into()),
        cwd: m.root.join("b"),
        config_dir: Some(m.config.clone()),
        state_dir: m.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let (ok, text) = tree::mcp_call(
        &s,
        "generate",
        serde_json::json!({"kind":"video","path":"work/prompt.txt","out":"work/art.mp4","engine":"art","reference":"work/still.png"}),
    );
    assert!(ok, "{text}");
    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("POST /v1/videos ") && requests[0].contains("a quiet harbour at dawn"));
    assert!(requests[0].contains("name=\"input_reference\"") && requests[0].contains("image/png"));
    assert!(requests[1].starts_with("GET /v1/videos/video_1 "));
    assert!(requests[2].starts_with("GET /v1/videos/video_1/content "));
    assert_eq!(fs::read(m.root.join("b/work/art.mp4")).unwrap(), mp4);
}

fn cli_engine(agent: &str, kind: &str) -> String {
    format!("[art]\nkind='engine'\nmodel_ref='{agent}'\nverb='{kind}'\nnetwork=true\nexts=['txt']\n")
}

#[test]
fn built_in_agents_declare_media_explicitly() {
    for (agent, verb) in [("codex", "image"), ("grok", "image"), ("grok", "video"), ("agy", "image")] {
        connect::Connections::parse(&cli_engine(agent, verb)).unwrap();
    }
    for (agent, verb) in [("codex", "video"), ("claude", "image"), ("agy", "video"), ("cursor", "video"), ("devin", "image")] {
        assert!(connect::Connections::parse(&cli_engine(agent, verb)).is_err());
    }
}

#[cfg(unix)]
#[test]
fn cli_generation_uses_only_scoped_sign_in_and_fresh_job_output() {
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let darwin_home_check = if cfg!(target_os = "macos") { "test \"$CFFIXED_USER_HOME\" = \"$HOME\"" } else { "true" };
    let agy_check = format!(
        r#"
test "${{AGY_CLI_FORCE_FILE_TOKEN_STORAGE:-}}" = true
{darwin_home_check}
grep -q '"includeDefaultCustomizations": false' "$HOME/.gemini/antigravity-cli/settings.json"
grep -q '"mcpServers": {{}}' "$HOME/.gemini/config/mcp_config.json"
grep -q '\\"decision\\":\\"deny\\"' "$HOME/.gemini/config/hooks.json"
hook_bin=$(sed -n 's/.*"command": "\([^"]*\) || printf.*/\1/p' "$HOME/.gemini/config/hooks.json")
test -n "$hook_bin"
deny_out=$(printf '%s' '{{"hookEventName":"PreToolUse","cwd":"'"$PWD"'","toolCall":{{"name":"run_command","args":{{"CommandLine":"ls"}}}}}}' | eval "$hook_bin")
printf '%s' "$deny_out" | grep -q '"deny"'
allow_out=$(printf '%s' '{{"hookEventName":"PreToolUse","cwd":"'"$PWD"'","toolCall":{{"name":"invoke_subagent","args":{{"TypeName":"image-generator"}}}}}}' | eval "$hook_bin")
test -z "$allow_out"
test -s reference.png
grep -q 'quiet harbour' prompt.txt
case "$*" in *--dangerously-skip-permissions*--disable-slash-commands*--output-format*json*--print*) ;; *) exit 4;; esac
mkdir -p "$HOME/.gemini/antigravity-cli/builtin" "$HOME/.gemini/antigravity-cli/brain/c1/.system_generated/logs/media"
printf 'decoy' > "$HOME/.gemini/antigravity-cli/builtin/decoy.png"
printf 'media-log-preview' > "$HOME/.gemini/antigravity-cli/brain/c1/.system_generated/logs/media/step_2_media_0.jpg"
dest="$HOME/.gemini/antigravity-cli/brain/c1/generated.png""#
    );
    struct CliCase<'a> {
        agent: &'a str,
        verb: &'a str,
        ext: &'a str,
        auths: Vec<&'a str>,
        missing_hint: &'a str,
        with_ref: bool,
        check: String,
    }
    let cases = vec![
        CliCase {
            agent: "codex",
            verb: "image",
            ext: "png",
            auths: vec!["company-b.codex/auth.json"],
            missing_hint: "auth.json",
            with_ref: true,
            check: r#"
test "$(cat "$CODEX_HOME/auth.json")" = fixture
test ! -f "$CODEX_HOME/config.toml"
test -s reference.png
case "$*" in *"--image reference.png -- -"*) ;; *) exit 5;; esac
grep -q 'quiet harbour'
case "$*" in *--ignore-user-config*--disable*shell_tool*image_generation*) ;; *) exit 4;; esac
mkdir -p "$CODEX_HOME/generated_images/run"
dest="$CODEX_HOME/generated_images/run/img.png""#
                .into(),
        },
        CliCase {
            agent: "grok",
            verb: "image",
            ext: "png",
            auths: vec!["company-b.grok/.grok/auth.json"],
            missing_hint: "auth.json",
            with_ref: false,
            check: r#"
test "$(cat "$GROK_HOME/auth.json")" = fixture
grep -q 'quiet harbour' prompt.txt
case "$*" in *"--tools image_gen --allow image_gen"*) ;; *) exit 4;; esac
dest=result.png"#
                .into(),
        },
        CliCase {
            agent: "grok",
            verb: "video",
            ext: "mp4",
            auths: vec!["company-b.grok/.grok/auth.json"],
            missing_hint: "auth.json",
            with_ref: false,
            check: r#"
test "$(cat "$GROK_HOME/auth.json")" = fixture
grep -q 'quiet harbour' prompt.txt
case "$*" in *"--tools video_gen --allow video_gen"*) ;; *) exit 4;; esac
dest=result.mp4"#
                .into(),
        },
        CliCase {
            agent: "agy",
            verb: "image",
            ext: "png",
            auths: vec!["company-b.agy/.gemini/antigravity-cli/antigravity-oauth-token"],
            missing_hint: "antigravity-oauth-token",
            with_ref: true,
            check: format!("test \"$(cat \"$HOME/.gemini/antigravity-cli/antigravity-oauth-token\")\" = fixture\n{agy_check}"),
        },
        CliCase {
            agent: "agy",
            verb: "image",
            ext: "png",
            auths: vec![
                "company-b.agy/.gemini/antigravity-cli/antigravity-oauth-token-unified-session",
                "company-b.agy/.gemini/antigravity-cli/antigravity-oauth-token-unified",
            ],
            missing_hint: "antigravity-oauth-token",
            with_ref: true,
            check: format!(
                "test \"$(cat \"$HOME/.gemini/antigravity-cli/antigravity-oauth-token-unified-session\")\" = fixture\n\
                 test \"$(cat \"$HOME/.gemini/antigravity-cli/antigravity-oauth-token-unified\")\" = fixture\n{agy_check}"
            ),
        },
    ];
    for CliCase { agent, verb, ext, auths, missing_hint, with_ref, check } in cases {
        let m = machine();
        let bytes: &[u8] = if ext == "png" {
            png.get_ref()
        } else {
            b"\0\0\0\x10ftypisom0000\0\0\0\x2cmoov\0\0\0\x24trak\0\0\0\x1cmdia\0\0\0\x14hdlr00000000vide\0\0\0\x09mdatY"
        };
        let escaped = bytes.iter().map(|b| format!("\\{b:03o}")).collect::<String>();
        let bin = m.config.join("bin");
        script(&bin.join(agent), &format!("set -eu\ntest -z \"${{INHERITED_SECRET:-}}\"\n{check}\nprintf '{escaped}' > \"$dest\""));
        fs::write(m.config.join("connections.toml"), cli_engine(agent, verb)).unwrap();
        fs::write(m.root.join("b/.label.toml"), format!("compartment='company-b'\nallow=['art','{agent}']\n")).unwrap();
        fs::write(m.root.join("b/work/original.png"), reference_fixture()).unwrap();
        let dest = format!("work/art.{ext}");
        let call = || {
            tree::cpt()
                .args(["generate", verb, "work/prompt.txt", "-o", &dest, "--engine", "art"])
                .args(if with_ref { vec!["--reference", "work/original.png"] } else { vec![] })
                .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
                .env("INHERITED_SECRET", "hidden")
                .env("CPT_CONFIG_DIR", &m.config)
                .env("CPT_STATE_DIR", &m.state)
                .current_dir(m.root.join("b"))
                .output()
                .unwrap()
        };
        let missing = call();
        assert!(!missing.status.success() && String::from_utf8_lossy(&missing.stderr).contains(missing_hint), "{missing:?}");
        for auth in &auths {
            let credential = m.state.join("agents").join(auth);
            fs::create_dir_all(credential.parent().unwrap()).unwrap();
            fs::write(&credential, "fixture").unwrap();
            fs::write(credential.with_file_name("config.toml"), "private").unwrap();
        }
        let output = call();
        assert!(output.status.success(), "{agent} {verb}: {output:?}");
        assert_eq!(fs::read(m.root.join("b").join(dest)).unwrap(), bytes);
        for auth in &auths {
            assert_eq!(fs::read_to_string(m.state.join("agents").join(auth)).unwrap(), "fixture");
        }
        assert_eq!(fs::read_dir(m.state.join("engines")).unwrap().count(), 0);
    }
}

#[test]
fn veo_fetches_only_same_base_files() {
    let mp4 = b"\0\0\0\x10ftypisom0000\0\0\0\x2cmoov\0\0\0\x24trak\0\0\0\x1cmdia\0\0\0\x14hdlr00000000vide\0\0\0\x09mdatY";
    for base in ["$BASE", "https://unexpected.invalid/v1"] {
        let name = "models/model.1/operations/job";
        let mut replies=vec![serde_json::json!({"name":name}).to_string().into_bytes(),
        serde_json::json!({"name":name,"done":true,"response":{"generateVideoResponse":{"generatedSamples":[{"video":{"uri":format!("{base}/files/file1:download?alt=media")}}]}}}).to_string().into_bytes()];
        if base == "$BASE" {
            replies.push(mp4.to_vec());
        }
        let (url, server) = media_server(replies);
        let m = model_machine(&format!("{url}/openai"), "video", "veo");
        let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
        let id = CompartmentId::new("company-b").unwrap();
        let who = hook::Who { claude_session: None, run: Some("run"), session: Some(&id) };
        let out = m.root.join("b/work/art.mp4");
        let still = m.root.join("b/work/still.png");
        fs::write(&still, reference_fixture()).unwrap();
        let result = perceive::generate(
            Verb::Video,
            &m.root.join("b/work/prompt.txt"),
            Some(&out),
            &m.root.join("b"),
            &who,
            &env,
            &Pick::default(),
            perceive::GenerationOptions { reference: Some(still), ..Default::default() },
        );
        if base == "$BASE" {
            result.unwrap();
            assert_eq!(fs::read(out).unwrap(), mp4);
        } else {
            assert!(result.unwrap_err().to_string().contains("unexpected Veo file URL"));
            assert!(!out.exists());
        }
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("POST /v1/models/model.1:predictLongRunning "));
        assert!(requests[0].contains("bytesBase64Encoded") && requests[0].contains("image/png"));
        assert!(requests[1].starts_with("GET /v1/models/model.1/operations/job "));
        if base == "$BASE" {
            assert!(requests[2].starts_with("GET /v1/files/file1:download?alt=media "));
        }
    }
}

fn reference_fixture() -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(3, 4).write_to(&mut buf, image::ImageFormat::Png).unwrap();
    buf.into_inner()
}

impl M {
    fn generate_cli(&self, extra: &[&str]) -> std::process::Output {
        tree::cpt()
            .args(["generate", "image", "work/prompt.txt", "-o", "work/result.png"])
            .args(extra)
            .current_dir(self.root.join("b"))
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_STATE_DIR", &self.state)
            .output()
            .unwrap()
    }
}

#[test]
fn reference_images_are_forwarded_without_path_or_trailing_data() {
    use base64::Engine as _;
    let png = reference_fixture();
    let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
    for (api, expected, reply) in [
        ("chat", "image_url", serde_json::json!({"choices":[{"message":{"images":[{"image_url":{"url":format!("data:image/png;base64,{encoded}")}}]}}]})),
        ("gemini", "inlineData", serde_json::json!({"candidates":[{"content":{"parts":[{"inlineData":{"mimeType":"image/png","data":encoded}}]}}]})),
        ("responses", "input_image", serde_json::json!({"output":[{"type":"image_generation_call","status":"completed","result":encoded}]})),
        ("images", "POST /v1/images/edits ", serde_json::json!({"data":[{"b64_json":encoded}]})),
    ] {
        let (url, server) = media_server(vec![reply.to_string().into_bytes()]);
        let m = model_machine(&url, "image", api);
        let path = m.root.join("b/work/private-name.png");
        fs::write(&path, [png.as_slice(), b"secret-tail"].concat()).unwrap();
        let o = m.generate_cli(&["--reference", "work/private-name.png"]);
        assert!(o.status.success(), "{o:?}");
        let r: Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(r["reference"], path.to_string_lossy().as_ref());
        let sent = &server.join().unwrap()[0];
        assert!(sent.contains(expected) && sent.contains("quiet harbour"));
        assert!(!sent.contains("private-name") && !sent.contains("secret-tail"));
        if api != "images" {
            assert!(sent.contains(&encoded));
        }
        assert_eq!(m.engine_rows()[0]["reference"], r["reference"]);
    }
}

#[test]
fn reference_permission_and_origin_are_combined_with_prompt() {
    use base64::Engine as _;
    let png = reference_fixture();
    let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
    let reply = serde_json::json!({"data":[{"b64_json":encoded}]});
    let (url, server) = media_server(vec![reply.to_string().into_bytes()]);
    let m = model_machine(&url, "image", "images");
    fs::write(m.root.join(AGREEMENTS_FILE), "[[agreement]]\nid='nda-ab'\nowner='company-a'\nreader='company-b'\npath='to-b'\n").unwrap();
    fs::create_dir_all(m.root.join("a/to-b")).unwrap();
    fs::write(m.root.join("a/to-b/still.png"), &png).unwrap();
    fs::write(m.root.join("a/private.png"), &png).unwrap();
    let id = CompartmentId::new("company-b").unwrap();
    let who = hook::Who { claude_session: None, run: Some("edit"), session: Some(&id) };
    let env = perceive::Env { config_dir: Some(&m.config), state_dir: &m.state };
    let out = m.root.join("b/work/result.png");
    let call = |file: &str| {
        perceive::generate(
            Verb::Image,
            &m.root.join("b/work/prompt.txt"),
            Some(&out),
            &m.root.join("b"),
            &who,
            &env,
            &Pick::default(),
            perceive::GenerationOptions { reference: Some(m.root.join(file)), ..Default::default() },
        )
    };
    assert!(call("a/private.png").is_err());
    assert!(call("a/to-b/still.png").unwrap_err().to_string().contains("allow"));
    assert!(m.engine_rows().is_empty());
    fs::write(m.root.join("a/.label.toml"), "compartment='company-a'\nallow=['art','provider']\n").unwrap();
    let acted = call("a/to-b/still.png").unwrap();
    assert!(acted.derived_from.iter().any(|o| o.agreement == "nda-ab"));
    assert_eq!(origin::of_path(&m.root, &out).unwrap(), acted.derived_from);
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn generation_selection_and_budget_cover_every_attempt() {
    let m = machine();
    let unpriced = m.generate_cli(&["--engine", "img-a", "--max-estimate-microusd", "100"]);
    assert!(!unpriced.status.success() && String::from_utf8_lossy(&unpriced.stderr).contains("no per-attempt cost"));
    let cfg = m.config.join("connections.toml");
    let text = fs::read_to_string(&cfg)
        .unwrap()
        .replace("[img-a]", "[img-a]\nnetwork=true\nestimate_microusd=30")
        .replace("[img-b]", "[img-b]\nquality_rank=5\nestimate_microusd=50")
        .replace("[img-bad]", "[img-bad]\nestimate_microusd=10");
    fs::write(cfg, text).unwrap();
    for mode in ["chain", "all"] {
        let o = m.generate_cli(&["--engine", "img-a,img-b", "--try", mode, "--max-estimate-microusd", "70"]);
        assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("combined"), "{o:?}");
    }
    let o = m.generate_cli(&["--engine", "img-a", "--local"]);
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("network disabled"));
    let o = m.generate_cli(&["--engine", "img-b", "--reference", "work/prompt.txt"]);
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("reference"));
    assert!(m.engine_rows().is_empty());
    for (args, engine, cost) in [
        (vec!["--engine", "img-a,img-b", "--prefer", "local"], "img-b", 50),
        (vec!["--engine", "img-a,img-b", "--prefer", "quality"], "img-b", 50),
        (vec!["--engine", "img-b,img-a", "--prefer", "cheapest"], "img-a", 30),
        (vec!["--engine", "img-bad,img-b", "--try", "chain", "--max-estimate-microusd", "60"], "img-b", 60),
    ] {
        let o = m.generate_cli(&args);
        assert!(o.status.success(), "{o:?}");
        let r: Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(r["results"][0]["engine"], engine);
        assert_eq!(r["estimated_microusd"], cost);
    }
}

impl M {
    fn cli(&self, args: &[&str]) -> std::process::Output {
        tree::cpt().args(args).current_dir(self.root.join("b")).env("CPT_CONFIG_DIR", &self.config).env("CPT_STATE_DIR", &self.state).output().unwrap()
    }
    fn video_action(&self, action: &[&str]) -> std::process::Output {
        let mut args = vec!["generate", "video", "work/prompt.txt", "-o", "work/movie.mp4", "--engine", "art"];
        args.extend_from_slice(action);
        self.cli(&args)
    }
}
fn cli_json(output: std::process::Output) -> Value {
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn video_receipt_rechecks_inputs_resumes_without_reposting_and_prices_once() {
    let mp4 = b"\0\0\0\x10ftypisom0000\0\0\0\x2cmoov\0\0\0\x24trak\0\0\0\x1cmdia\0\0\0\x14hdlr00000000vide\0\0\0\x09mdatY";
    let (url, server) = media_server(vec![
        br#"{"id":"video_22","status":"queued"}"#.to_vec(),
        br#"{"id":"video_22","status":"in_progress","progress":41}"#.to_vec(),
        br#"{"id":"video_22","status":"completed","seconds":"4"}"#.to_vec(),
        mp4.to_vec(),
    ]);
    let m = model_machine(&url, "video", "videos");
    let submit = cli_json(m.video_action(&["--submit"]));
    let receipt = &submit["results"][0]["payload"];
    let id = receipt["id"].as_str().unwrap();
    assert_eq!(receipt["status"], "queued");
    assert!(submit["results"][0]["out"].is_null());
    assert_eq!(cli_json(m.cli(&["generate", "jobs"]))["items"][0]["id"], id);
    let out = m.root.join("b/work/movie.mp4");
    assert!(!out.exists());
    let prompt = m.root.join("b/work/prompt.txt");
    let original = fs::read(&prompt).unwrap();
    fs::write(&prompt, "changed").unwrap();
    let changed = m.video_action(&["--resume", id]);
    assert!(!changed.status.success() && String::from_utf8_lossy(&changed.stderr).contains("does not match"), "{changed:?}");
    fs::write(&prompt, original).unwrap();
    let label = m.root.join("b/.label.toml");
    let original = fs::read(&label).unwrap();
    fs::write(&label, "compartment='company-b'\nallow=['art']\n").unwrap();
    assert!(!m.video_action(&["--poll", id]).status.success());
    fs::write(&label, original).unwrap();
    let poll = cli_json(m.video_action(&["--poll", id, "--max-estimate-microusd", "0"]));
    assert_eq!(poll["estimated_microusd"], 0);
    assert_eq!(poll["results"][0]["payload"]["progress"], 41);
    assert!(!out.exists());
    let done = cli_json(m.video_action(&["--resume", id]));
    assert_eq!(done["results"][0]["payload"]["job_id"], id);
    assert_eq!(fs::read(out).unwrap(), mp4);
    let again = m.video_action(&["--resume", id]);
    assert!(!again.status.success() && String::from_utf8_lossy(&again.stderr).contains("delivered"), "{again:?}");
    let requests = server.join().unwrap();
    assert_eq!(requests.iter().filter(|r| r.starts_with("POST ")).count(), 1);
    assert!(requests[3].starts_with("GET /v1/videos/video_22/content "));
    assert_eq!(cli_json(m.cli(&["cost"]))["generation"]["total"]["unpriced"], 1);
    fs::write(m.config.join("model-prices.json"), r#"{"models":{},"generation":{"art":{"per_second":0.05}}}"#).unwrap();
    let costs = cli_json(m.cli(&["cost"]));
    assert_eq!(costs["generation"]["total"]["outputs"], 1);
    assert_eq!(costs["generation"]["total"]["priced_subtotal"], 0.2);
    assert_eq!(costs["generation"]["total"]["reported_seconds"], 4);
    assert_eq!(costs["generation"]["complete"], true);
    assert_eq!(cli_json(m.cli(&["cost", "--until", "2001-01-01"]))["generation"]["total"]["outputs"], 0);
}

#[test]
fn cancellation_is_local_and_terminal_for_veo() {
    let (url, server) = media_server(vec![br#"{"name":"models/model.1/operations/job"}"#.to_vec()]);
    let m = model_machine(&url, "video", "veo");
    let submit = cli_json(m.video_action(&["--submit"]));
    let id = submit["results"][0]["payload"]["id"].as_str().unwrap();
    let cancelled = cli_json(m.cli(&["generate", "cancel", id]));
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["remote_cancelled"], false);
    let resume = m.video_action(&["--resume", id]);
    assert!(!resume.status.success() && String::from_utf8_lossy(&resume.stderr).contains("cancelled"));
    assert!(!m.root.join("b/work/movie.mp4").exists());
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn media_prices_use_only_configured_units_and_known_usage() {
    let m = machine();
    let rates = prices::Prices::parse(
        r#"{"models":{"draw":{"prompt":1,"completion":2}},"generation":{"image-api":"tokens","fixed":{"per_image":0.1},"video":{"per_second":1}}}"#,
    )
    .unwrap();
    for (engine, kind, usage) in [
        ("image-api", "image", serde_json::json!({"input_tokens":1000,"output_tokens":500})),
        ("fixed", "image", serde_json::json!({})),
        ("video", "video", serde_json::json!({})),
    ] {
        audit::append(
            &m.root,
            &serde_json::json!({"event":"generation-usage","compartment":"company-b","kind":kind,"engine":engine,"model":"draw","usage":usage}),
        )
        .unwrap();
    }
    let r = usage::generation_report(&m.root, Some(&rates), &["compartment"], None, None).unwrap();
    assert_eq!(r["total"]["priced_subtotal"], 2.1);
    assert_eq!(r["total"]["unpriced"], 1);
    assert_eq!(r["complete"], false);
}

#[test]
fn local_model_lists_report_output_not_input_and_never_register_engines() {
    let local = detect::local_servers(&|port, _| {
        (port == 11434).then(|| {
            Ok(r#"{"models":[
      {"name":"image-vision","input_modalities":["image"],"output_modalities":["text"]},
      {"name":"editor","output_modalities":["image","image","junk"]},
      {"name":"motion","architecture":{"output_modalities":[{"type":"video"}]}}
    ]}"#
            .to_owned())
        })
    });
    assert_eq!(local.len(), 3);
    assert!(local[0].advertised_generation.is_empty());
    assert_eq!(local[1].advertised_generation, ["image"]);
    assert_eq!(local[2].advertised_generation, ["video"]);
    for row in local {
        assert!(connect::Connections::parse(&row.connection.unwrap()).unwrap().engines().is_empty());
    }
}

#[test]
fn source_video_requires_an_edit_transport_and_a_valid_mp4() {
    let mp4 = b"\0\0\0\x10ftypisom0000\0\0\0\x2cmoov\0\0\0\x24trak\0\0\0\x1cmdia\0\0\0\x14hdlr00000000vide\0\0\0\x09mdatY";
    let (url, server) = media_server(vec![br#"{"id":"v1","status":"completed","seconds":"2"}"#.to_vec(), mp4.to_vec()]);
    let m = model_machine(&url, "video", "videos");
    let src = m.root.join("b/work/private.mp4");
    fs::write(&src, "bad").unwrap();
    let args = ["--source-video", "work/private.mp4"];
    assert!(!m.video_action(&args).status.success());
    fs::write(&src, mp4).unwrap();
    assert!(!m.video_action(&["--source-video", "work/private.mp4", "--reference", "work/private.mp4"]).status.success());
    let result = cli_json(m.video_action(&args));
    assert_eq!(result["reference"], src.to_string_lossy().as_ref());
    assert_eq!(fs::read(m.root.join("b/work/movie.mp4")).unwrap(), mp4);
    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("POST /v1/videos/edits ") && requests[0].contains("name=\"video\""));
    assert!(requests[0].contains("video/mp4") && !requests[0].contains("private.mp4"));
}

#[test]
fn unknown_status_preserves_receipt_and_corrupt_neighbour_does_not_block_recovery() {
    let (url, server) = media_server(vec![br#"{"id":"operation_1","status":"scheduled"}"#.to_vec(), br#"{"id":"operation_1","status":"completed"}"#.to_vec()]);
    let m = model_machine(&url, "video", "videos");
    let submit = m.video_action(&["--submit"]);
    assert!(!submit.status.success());
    let dir = m.state.join("generation-jobs").join(audit::sha256_hex(m.root.as_os_str().as_encoded_bytes()));
    fs::write(dir.join("broken.json"), b"{").unwrap();
    let jobs = cli_json(m.cli(&["generate", "jobs"]));
    assert_eq!(jobs["unreadable"], 1);
    let item = &jobs["items"][0];
    assert_eq!(item["status"], "submitted");
    assert_eq!(item["next_action"], "poll");
    let id = item["id"].as_str().unwrap();
    assert!(String::from_utf8_lossy(&submit.stderr).contains(&format!("--poll {id}")));
    let poll = cli_json(m.video_action(&["--poll", id]));
    assert_eq!(poll["results"][0]["payload"]["next_action"], "resume");
    let requests = server.join().unwrap();
    assert_eq!(requests.iter().filter(|r| r.starts_with("POST ")).count(), 1);
    assert!(requests[1].starts_with("GET /v1/videos/operation_1 "));
}

#[test]
fn rechecks_destination_after_provider_returns_and_allows_retry_without_reposting() {
    let m = machine();
    let label = m.root.join("b/.label.toml");
    let allowed = "compartment='company-b'\nallow=['art','provider']\n";
    fs::write(&label, allowed).unwrap();
    let changed = label.clone();
    let mp4 = b"\0\0\0\x10ftypisom0000\0\0\0\x2cmoov\0\0\0\x24trak\0\0\0\x1cmdia\0\0\0\x14hdlr00000000vide\0\0\0\x09mdatY";
    let completed = br#"{"id":"operation_1","status":"completed"}"#;
    let once = std::sync::atomic::AtomicBool::new(true);
    let (url, server) = media_server_with_hook(vec![completed.to_vec(), completed.to_vec(), mp4.to_vec(), completed.to_vec(), mp4.to_vec()], move |request| {
        if request.starts_with("GET /v1/videos/operation_1/content ") && once.swap(false, std::sync::atomic::Ordering::SeqCst) {
            fs::write(&changed, "compartment='company-b'\nallow=['art']\n").unwrap();
        }
    });
    fs::write(m.config.join("connections.toml"), model_config(&url, "video", "videos")).unwrap();
    let out = m.root.join("b/work/movie.mp4");
    fs::write(&out, "previous").unwrap();
    let submit = cli_json(m.video_action(&["--submit"]));
    let id = submit["results"][0]["payload"]["id"].as_str().unwrap();
    let error = m.video_action(&["--resume", id]);
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("changed before delivery"));
    assert_eq!(fs::read(&out).unwrap(), b"previous");
    fs::write(label, allowed).unwrap();
    cli_json(m.video_action(&["--resume", id]));
    assert_eq!(fs::read(out).unwrap(), mp4);
    assert_eq!(server.join().unwrap().iter().filter(|r| r.starts_with("POST ")).count(), 1);
}

#[test]
fn generation_help_includes_limits_and_recovery_and_rejects_prompt_overwrite() {
    let m = machine();
    let help = m.cli(&["generate", "video", "--help"]);
    let text = String::from_utf8(help.stdout).unwrap();
    for arg in ["--reference", "--max-estimate-microusd", "--local", "--resume", "results[0].payload.id", "charges"] {
        assert!(text.contains(arg), "{text}");
    }
    let prompt = m.root.join("b/work/prompt.txt");
    let original = fs::read(&prompt).unwrap();
    assert!(m.act(Pick::default(), "b/work/prompt.txt").unwrap_err().contains("distinct"));
    assert_eq!(fs::read(prompt).unwrap(), original);
    assert!(m.engine_rows().is_empty());
}

#[test]
fn mcp_generate_ignores_null_optional_fields() {
    let m = machine();
    let s = mcp::Server {
        session: Some(CompartmentId::new("company-b").unwrap()),
        run: Some("media".into()),
        cwd: m.root.join("b"),
        config_dir: Some(m.config.clone()),
        state_dir: m.state.clone(),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let (ok, text) = tree::mcp_call(
        &s,
        "generate",
        serde_json::json!({
            "kind": "image",
            "path": "work/prompt.txt",
            "out": "work/nulls.png",
            "engine": null,
            "try": null,
            "reference": null,
            "source_video": null,
            "submit": null,
            "poll": null,
            "resume": null,
            "prefer": null,
            "local": null,
            "max_estimate_microusd": null
        }),
    );
    assert!(ok, "{text}");
    assert_eq!(fs::read_to_string(m.root.join("b/work/nulls.png")).unwrap(), "A");
}

#[test]
fn generation_job_rejects_uppercase_hex_id() {
    let m = model_machine("http://127.0.0.1:1/v1", "video", "videos");
    let upper = "0123456789ABCDEF0123456789ABCDEF";
    let err = generation_jobs::cancel(&m.state, &m.root, upper).unwrap_err();
    assert!(err.contains("invalid generation job ID"), "{err}");
    let out = m.video_action(&["--poll", upper]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("invalid generation job ID"), "{out:?}");
}

#[test]
fn cancel_during_submit_preserves_provider_id_and_reports_cancelled() {
    let m = machine();
    let dir = m.state.join("generation-jobs").join(audit::sha256_hex(m.root.as_os_str().as_encoded_bytes()));
    let state_clone = m.state.clone();
    let root_clone = m.root.clone();
    let dir_clone = dir.clone();
    let (url, server) = media_server_with_hook(vec![br#"{"id":"video_cancel_1","status":"queued"}"#.to_vec()], move |request| {
        if request.starts_with("POST /v1/videos ") {
            let entry = fs::read_dir(&dir_clone)
                .unwrap()
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|e| e == "json"))
                .expect("submitting receipt");
            let id = entry.file_stem().unwrap().to_string_lossy().into_owned();
            generation_jobs::cancel(&state_clone, &root_clone, &id).unwrap();
        }
    });
    fs::write(m.config.join("connections.toml"), model_config(&url, "video", "videos")).unwrap();
    fs::write(m.root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"art\",\"provider\"]\n").unwrap();
    let submit = m.video_action(&["--submit"]);
    assert!(!submit.status.success());
    let stderr = String::from_utf8_lossy(&submit.stderr);
    assert!(stderr.contains("cancelled"), "{stderr}");
    assert!(!stderr.contains("no confirmed provider ID"), "{stderr}");
    server.join().unwrap();
    let entry = fs::read_dir(&dir).unwrap().filter_map(Result::ok).map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "json")).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(entry).unwrap()).unwrap();
    assert_eq!(saved["status"], "cancelled");
    assert_eq!(saved["remote"], "video_cancel_1");
}

#[test]
fn chat_image_transport_accepts_jpeg_data_uri() {
    use base64::Engine as _;
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2).write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    let encoded = base64::engine::general_purpose::STANDARD.encode(jpeg.get_ref());
    let reply = serde_json::json!({"choices":[{"message":{"images":[{"image_url":{"url":format!("data:image/jpeg;base64,{encoded}")}}]}}]});
    let (url, server) = media_server(vec![reply.to_string().into_bytes()]);
    let m = model_machine(&url, "image", "chat");
    let out = m.generate_cli(&["--engine", "art"]);
    assert!(out.status.success(), "{out:?}");
    let written = fs::read(m.root.join("b/work/result.png")).unwrap();
    assert!(written.starts_with(b"\x89PNG\r\n\x1a\n"));
    server.join().unwrap();
}

#[test]
fn llms_omits_generation_source_for_non_adapter_without_model_list() {
    let m = machine();
    let out = tree::cpt()
        .args(["llms"])
        .current_dir(&m.root)
        .env("CPT_CONFIG_DIR", &m.config)
        .env("CPT_STATE_DIR", &m.state)
        .env("OPENAI_API_KEY", "sk-test-123456")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let schema: Value = serde_json::from_str(include_str!("../schemas/cpt.llms-1.schema.json")).unwrap();
    assert!(jsonschema::is_valid(&schema, &doc), "{doc}");
    let items = doc["items"].as_array().unwrap();
    let env_item = items.iter().find(|i| i["found"]["name"] == "openai").expect("detected env key");
    assert_eq!(env_item["generation"], serde_json::json!([]));
    assert!(env_item.get("generation_source").is_none());
}
