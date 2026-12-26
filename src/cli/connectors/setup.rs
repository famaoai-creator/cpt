//! A compartment-scoped inventory and a reviewable, additive setup.
//! Only --hosted asks sign-in adapters to list apps. No MCP server is started.
use crate::*;
use cpt::connect::{Connections, Kind, CONNECTIONS_FILE};
use cpt::mcp_find::FoundServer;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MAX_SELECTED: usize = 32;

fn valid(name: &str) -> bool {
    match cpt::hosted::kind_of(name) {
        Some(kind) => name != kind && cpt::name::line_ok(name, 128) && name.split_once(':').is_some_and(|(_, app)| !cpt::label::connector_key(app).is_empty()),
        None => cpt::name::ok(name) && !cpt::connect::reserved(name),
    }
}

#[derive(Default)]
struct Candidate<'a> {
    source: Option<&'a FoundServer>,
    review: bool,
    different: bool,
}

fn candidates<'a>(found: &'a [FoundServer], current: &str) -> Result<BTreeMap<&'a str, Candidate<'a>>, CptError> {
    let configured = current.parse::<toml::Table>().map_err(|_| "invalid connections.toml")?;
    let mut out = BTreeMap::<&str, Candidate>::new();
    for f in found {
        if !valid(&f.allow_name) {
            continue;
        }
        let row = out.entry(&f.allow_name).or_default();
        // Never promote a project-controlled executable to a shared operator setting.
        row.review |= f.project.is_some() || !f.review.is_empty() || row.source.is_some_and(|old| old.connection != f.connection);
        if let Some(existing) = configured.get(&f.allow_name) {
            let proposal = f.connection.parse::<toml::Table>().ok();
            row.different |= !proposal.as_ref().and_then(|t| t.get(&f.allow_name)).is_some_and(|v| cpt::merge::says(existing, v));
        }
        row.source = Some(f);
    }
    Ok(out)
}

struct Inventory<'a> {
    defined: Connections,
    label: cpt::label::Label,
    stored: BTreeSet<String>,
    candidates: BTreeMap<&'a str, Candidate<'a>>,
    apps: BTreeMap<String, bool>,
    providers: BTreeMap<String, &'static str>,
}

impl Inventory<'_> {
    fn list_apps(&mut self, state: &Path, id: &cpt::CompartmentId) {
        for (adapter, h) in cpt::hosted::all() {
            let status = if !cpt::hosted::signed_in(adapter, &h, state, id) {
                "sign_in"
            } else {
                match cpt::hosted::Use::open(adapter, state, id).and_then(|mut client| client.run(&cpt::hosted::Op::List)) {
                    Ok(cpt::hosted::Answer::Connectors { connectors }) => {
                        for app in connectors {
                            if valid(&app.allow) && cpt::hosted::kind_of(&app.allow).as_ref() == Some(&h.kind) {
                                self.apps.insert(app.allow, app.connected);
                            }
                        }
                        "listed"
                    }
                    _ => "unavailable",
                }
            };
            self.providers.insert(h.kind, status);
        }
    }

    fn allowed(&self, name: &str) -> bool {
        self.label.allow.iter().any(|a| cpt::label::covers(a, name))
    }

    /// Whether the sign-in listed the app `name` as connected. The label compares an app's
    /// letters and digits only, so the listed spelling may differ from the label's.
    fn connected(&self, name: &str) -> Option<bool> {
        self.apps.iter().find(|(app, _)| cpt::label::covers(app, name)).map(|(_, on)| *on)
    }

    fn row(&self, name: &str, doctor: bool) -> Value {
        let allowed = self.allowed(name);
        let mut issues = Vec::new();
        let mut missing = Vec::new();
        let mut llm = None;
        let mut source = None;
        let mut transport = None;
        let mut target = None;
        let mut selectable = true;
        let mut import = false;
        if let Some((adapter, h)) = cpt::hosted::of_allow(name) {
            let agent = adapter.describe().name;
            if !self.label.allow.contains(&agent) {
                issues.push("missing_agent");
                llm = Some(agent);
            }
            match self.connected(name) {
                Some(false) => issues.push("disconnected"),
                // A whole kind names no one app, so the list says nothing about it.
                None if name != h.kind && self.providers.contains_key(&h.kind) => issues.push("check_sign_in"),
                _ => {}
            }
            selectable = valid(name);
        } else {
            let candidate = self.candidates.get(name);
            let found = candidate.and_then(|c| c.source);
            if !self.defined.defines(name) {
                source = found.map(|f| &f.source);
            }
            let (secrets, cmd) = match self.defined.defs.get(name) {
                Some(Kind::Connector(def)) => {
                    if self.defined.personal.contains(name) && !self.label.personal {
                        issues.push("personal_only");
                        selectable = false;
                    }
                    if candidate.is_some_and(|c| c.different) {
                        issues.push("source_differs");
                    }
                    let cmd = def.get("command").and_then(Value::as_str);
                    target = cmd.map(str::to_owned).or_else(|| def.get("url").and_then(Value::as_str).map(|u| cpt::mcp_find::show_url(u).0));
                    transport = Some(if cmd.is_some() { "stdio" } else { "remote" });
                    (cpt::connect::secret_names(def), cmd)
                }
                None if found.is_some() => {
                    let f = found.expect("candidate");
                    target = Some(f.target.clone());
                    import = true;
                    transport = Some(f.transport.as_str());
                    if candidate.is_some_and(|c| c.review) {
                        issues.push("review_source");
                        selectable = false;
                    }
                    issues.push("not_registered");
                    (f.secrets.clone(), (f.transport == "stdio").then_some(f.target.as_str()))
                }
                _ => {
                    issues.push("not_connector");
                    selectable = false;
                    (Vec::new(), None)
                }
            };
            if doctor && cmd.is_some_and(|p| cpt_client::platform::program_on_path(p).is_err()) {
                issues.push("missing_program");
            }
            missing = secrets.into_iter().filter(|s| !self.stored.contains(s) && cpt::secrets::valid_name(s).is_ok()).collect();
            missing.sort();
            missing.dedup();
            if !missing.is_empty() {
                issues.push("missing_secrets");
            }
        }
        if self.defined.defines(name) && self.defined.reads.get(name).is_none_or(Vec::is_empty) && self.defined.effects.get(name).is_none_or(BTreeMap::is_empty)
        {
            issues.push("review_tools");
        }
        if !allowed {
            issues.push("not_allowed");
        }
        let target = target.filter(|s| cpt::name::line_ok(s, 256) && cpt::mcp_find::plainly_safe(s) && !s.contains("{secret:"));
        json!({"target":target,"name":name,"allowed":allowed,"exact":self.label.allow.iter().any(|a|a==name),"selectable":selectable,
            "import":import,"source":source,"transport":transport,"issues":issues,"missing_secrets":missing,
            "missing_agent":llm,"connected":self.connected(name)})
    }

    fn fragment(&self, names: &[&str]) -> Result<String, CptError> {
        let mut text = String::new();
        for &name in names {
            if cpt::hosted::of_allow(name).is_some() {
                continue;
            }
            if let Some(kind) = self.defined.defs.get(name) {
                if !matches!(kind, Kind::Connector(_)) {
                    return Err("selected name is not a connector".into());
                }
                if self.defined.personal.contains(name) && !self.label.personal {
                    return Err("personal connector requires a personal compartment".into());
                }
                continue;
            }
            let f = self
                .candidates
                .get(name)
                .filter(|c| !c.review)
                .and_then(|c| c.source)
                .ok_or("unknown, ambiguous or project-specific connector, or manual review required: check cpt connectors detect")?;
            let parsed = f.connection.parse::<toml::Table>().map_err(|_| "invalid detected connector")?;
            if parsed.len() != 1 || !parsed.contains_key(name) || text.len() + f.connection.len() + 1 > cpt::ext::MAX_CONFIG_TEXT {
                return Err("invalid or oversized connector selection".into());
            }
            text.push_str(&f.connection);
            text.push('\n');
        }
        Ok(text)
    }
}

fn prompt(question: &str) -> Result<String, CptError> {
    eprint!("{question} ");
    let line = cpt_client::files::read_line_at_most(&mut std::io::stdin().lock(), 4096).map_err(|_| "an answer is at most 4096 bytes")?;
    Ok(line.unwrap_or_default().trim().to_owned())
}

fn interactive(id: &str, cwd: &Path) -> Result<ExitCode, CptError> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return Err(CptError::usage("--interactive requires a terminal; use setup <compartment> <name> for a preview"));
    }
    // The person's language, as `cpt do` decides it.
    let ja = japanese("");
    let t = |j: &'static str, e: &'static str| if ja { j } else { e };
    let hosted = prompt(t("サインイン済みのサービスにも一覧を問い合わせますか？ [y/N]", "Also ask the signed-in services for their apps? [y/N]"))?
        .eq_ignore_ascii_case("y");
    let inventory = execute("doctor", id, if hosted { &["--hosted"] } else { &[] }, cwd)?;
    let mut choices = vec![];
    let mut menu = String::new();
    for item in inventory["items"].as_array().ok_or("connector list")? {
        let name = item["name"].as_str().ok_or("connector name")?;
        let index = if item["selectable"] == true {
            choices.push(name);
            choices.len().to_string()
        } else {
            "-".into()
        };
        menu.push_str(&format!("[{index}] {name}  {}  {}\n", item["source"].as_str().unwrap_or_default(), item["issues"]));
    }
    if choices.is_empty() {
        cpt::diag::note(
            "connectors.empty",
            t(
                "自動設定できる候補がありません。cpt connectors detect で確認してください。",
                "Nothing here can be set up automatically. Check cpt connectors detect.",
            ),
        );
        return Ok(ExitCode::SUCCESS);
    }
    let selection = prompt(&format!(
        "{menu}{}",
        t("登録・許可する番号を空白で区切って入力してください（空欄で中止）", "Numbers to register and allow, separated by spaces (empty: stop)")
    ))?;
    if selection.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    let mut names: Vec<_> = selection
        .split_whitespace()
        .map(|n| {
            n.parse::<usize>()
                .ok()
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| choices.get(i))
                .copied()
                .ok_or(t("一覧の番号を選択してください", "choose numbers from the list"))
        })
        .collect::<Result<_, _>>()?;
    let preview = execute("setup", id, &names, cwd)?;
    let mut summary = format!(
        "{} {}\n{id}{} {}\n",
        t("共有の接続設定に登録", "Register in the shared connections"),
        preview["register"],
        t(" に許可", ": allow"),
        preview["allow"]
    );
    for item in preview["items"].as_array().ok_or("selection")? {
        summary.push_str(&format!("{}  {}  {}  {}\n", item["name"], item["transport"], item["target"], item["issues"]));
    }
    if !prompt(&format!("{summary}{}", t("この内容を反映しますか？ [y/N]", "Apply this? [y/N]")))?.eq_ignore_ascii_case("y") {
        return Ok(ExitCode::SUCCESS);
    }
    names.extend(["--apply", preview["plan"].as_str().ok_or("missing plan")?]);
    let result = execute("setup", id, &names, cwd)?;
    if result["accepted"] != true {
        cpt::diag::note(
            "connectors.accept",
            t(
                "cpt ext status で変更全体を確認し、承認する場合は cpt ext accept を実行してください。",
                "Review every pending change with cpt ext status, then run cpt ext accept to accept them.",
            ),
        );
    }
    if result["items"].as_array().is_some_and(|rows| rows.iter().any(|r| r["missing_secrets"].as_array().is_some_and(|a| !a.is_empty())))
        && prompt(&format!(
            "{id}: {}",
            t("不足する認証情報をすべて登録しますか？（各項目は空欄でスキップ） [y/N]", "Set every missing credential now? (empty skips one) [y/N]")
        ))?
        .eq_ignore_ascii_case("y")
    {
        let code = secret_cmd(&["setup", id], None, cwd)?;
        if code != ExitCode::SUCCESS {
            return Ok(code);
        }
    }
    let status = execute("status", id, &[], cwd)?;
    print_json("cpt.connector-setup/1", &status);
    Ok(ExitCode::SUCCESS)
}

pub(super) fn run(action: &str, compartment: &str, args: &[&str], cwd: &Path) -> Result<ExitCode, CptError> {
    if action == "setup" && args == ["--interactive"] {
        return interactive(compartment, cwd);
    }
    print_json("cpt.connector-setup/1", &execute(action, compartment, args, cwd)?);
    Ok(ExitCode::SUCCESS)
}

fn execute(action: &str, compartment: &str, args: &[&str], cwd: &Path) -> Result<Value, CptError> {
    let id = cpt::CompartmentId::new(compartment)?;
    if id.is_common() {
        return Err("select a compartment other than common".into());
    }
    let (args, apply) = match args {
        [names @ .., "--apply", hash] if cpt_client::is_sha256(hash) => (names, Some(*hash)),
        _ => (args, None),
    };
    let hosted = args == ["--hosted"] && matches!(action, "discover" | "doctor");
    let names = if hosted { &[][..] } else { args };
    if names.len() > MAX_SELECTED
        || names.iter().any(|n| !valid(n))
        || names.iter().collect::<BTreeSet<_>>().len() != names.len()
        || (names.is_empty() && (apply.is_some() || !matches!(action, "setup" | "status" | "discover" | "doctor")))
        || (!names.is_empty() && matches!(action, "status" | "discover" | "doctor"))
    {
        return Err(CptError::usage(
            "select 1 to 32 distinct connector names; use --apply with the preview hash, or connectors discover <compartment> [--hosted]",
        ));
    }
    let root = root_of(None, cwd)?;
    let dir = cpt::run::compartments(&root)?.into_iter().find(|(k, _)| k == &id).ok_or("unknown compartment")?.1;
    let raw = cpt::label::read_text(&dir).map_err(|_| "cannot read compartment label")?;
    let config = config_folder()?;
    let state = state_folder()?;
    let cfg = cpt::ext::config_get(&config, CONNECTIONS_FILE)?;
    let current = cfg["text"].as_str().unwrap_or_default();
    let was = cfg["sha256"].as_str().unwrap_or_default();
    let remove = action == "remove";
    let found = if remove || action == "status" { vec![] } else { cpt::mcp_find::local(&cpt_client::env::home().ok_or("HOME is not set")?, Some(cwd)) };
    let mut inv = Inventory {
        defined: Connections::parse(current).map_err(|_| "invalid connections.toml")?,
        label: cpt::label::Label::parse(&raw).map_err(|_| "invalid label")?,
        stored: cpt::secrets::Store::indexed_items(&config, &id)?.into_iter().map(|i| i.name).collect(),
        candidates: candidates(&found, current)?,
        apps: BTreeMap::new(),
        providers: BTreeMap::new(),
    };
    if hosted {
        inv.list_apps(&state, &id);
    }
    let mut report = json!({"compartment":id,"action":action,"providers":inv.providers,"applied":false,
        "accepted":cpt::ext::preview(&config,&state)?.accepted});
    if names.is_empty() {
        let mut all: BTreeSet<_> = inv.defined.defs.iter().filter(|(_, k)| matches!(k, Kind::Connector(_))).map(|(n, _)| n.as_str()).collect();
        all.extend(inv.candidates.keys().copied());
        // An app the label names under another spelling is the label's row.
        all.extend(
            inv.apps.keys().filter(|app| !inv.label.allow.iter().any(|a| a != *app && a.contains(':') && cpt::label::covers(a, app))).map(String::as_str),
        );
        all.extend(inv.label.allow.iter().filter(|n| cpt::hosted::of_allow(n).is_some() || inv.defined.kind(n).is_none()).map(String::as_str));
        report["items"] = all.into_iter().filter(|n| cpt::name::line_ok(n, 128)).map(|name| inv.row(name, action == "doctor")).collect();
    } else {
        if action == "sync" && names.iter().any(|name| inv.candidates.get(name).is_some_and(|c| c.different)) {
            return Err("detected connector differs from the registered one; review connections.toml before syncing".into());
        }
        let fragment = if remove { String::new() } else { inv.fragment(names)? };
        let desired = if fragment.is_empty() {
            current.to_owned()
        } else {
            let merged = cpt::merge::edit(current, Some(&fragment), &[]).map_err(|_| "cannot merge detected definitions")?;
            if !merged.conflicts.is_empty() {
                return Err("connector definition conflicts with existing settings".into());
            }
            merged.text
        };
        let prospective = Connections::parse(&desired).map_err(|_| "invalid connector proposal")?;
        let mut additions = vec![];
        let mut removals = vec![];
        for &name in names {
            if remove {
                if inv.label.allow.iter().any(|a| a != name && cpt::label::covers(a, name)) {
                    return Err("a broader or equivalent grant still covers this connector; review the label".into());
                }
                if !matches!(inv.defined.kind(name), Some(Kind::Connector(_) | Kind::Hosted(_))) {
                    return Err("only connector grants can be removed".into());
                }
                if inv.allowed(name) {
                    removals.push(cpt::merge::Removal { path: vec!["allow".into()], entry: Some(name.into()) });
                }
            } else if !inv.allowed(name) {
                additions.push(name);
            }
        }
        let allow = (!additions.is_empty()).then(|| format!("allow = {}\n", json!(additions)));
        let label_was = audit::sha256_hex(raw.as_bytes());
        let edit_label = allow.is_some() || !removals.is_empty();
        let preview = if edit_label {
            let out = cpt::merge::edit(&raw, allow.as_deref(), &removals)?;
            if !out.conflicts.is_empty() {
                return Err("label conflict".into());
            }
            cpt::label::check(&root, compartment, &out.text, &|n| prospective.kind(n).is_some())?;
            out.text
        } else {
            raw
        };
        let proposed_label = cpt::label::Label::parse(&preview)?;
        if !remove {
            prospective.resolve(&proposed_label)?;
        }
        let plan = cpt_client::sha256_hex(
            json!([&root, &config, compartment, action, names, was, label_was, cpt_client::sha256_hex(&desired), cpt_client::sha256_hex(&preview)]).to_string(),
        );
        let import: Vec<_> = names.iter().filter(|n| !inv.defined.defines(n) && cpt::hosted::of_allow(n).is_none()).collect();
        report["register"] = json!(import);
        report["allow"] = json!(additions);
        report["revoke"] = json!(removals.iter().map(|r| &r.entry).collect::<Vec<_>>());
        report["plan"] = json!(plan);
        if let Some(pin) = apply {
            if pin != plan {
                return Err(CptError::refused("setup changed; preview the selection again"));
            }
            // Decide before writing either file. The edit repeats the validation under lock.
            let authority = if edit_label { Some(label_authority(&root, compartment, &preview, None)?) } else { None };
            if !fragment.is_empty() {
                let result = cpt::ext::config_merge(Some(&root), &config, &state, CONNECTIONS_FILE, Some(&fragment), &[], Some(was), true, &caller())?;
                if result["written"] != true {
                    return Err("registration conflict; preview again".into());
                }
            }
            if let Some((by, widen)) = authority {
                let _guard = cpt::ext::config_lock(&state)?;
                if cpt::ext::config_get(&config, CONNECTIONS_FILE)?["text"].as_str().unwrap_or_default() != desired {
                    return Err("connections changed; check the registration and preview again".into());
                }
                cpt::label::edit(&root, compartment, allow.as_deref(), &removals, Some(&label_was), &|n| prospective.kind(n).is_some(), &by, widen)?;
            }
            inv.defined = prospective;
            inv.label = proposed_label;
            report["applied"] = json!(true);
            report["accepted"] = json!(cpt::ext::preview(&config, &state)?.accepted);
        }
        report["items"] = names.iter().map(|n| inv.row(n, false)).collect();
    }
    Ok(report)
}
