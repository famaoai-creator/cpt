//! Local operator only. Text selects a client and work, never a reader or a grant.
use super::*;
use cpt_client::{days_of, sha256_hex};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    schema: String,
    clients: Vec<Client>,
    #[serde(default)]
    managed_root: String,
    #[serde(default)]
    what: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    llm: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Client {
    aliases: Vec<String>,
    #[serde(skip)]
    generated: bool,
    boundary: Boundary,
    #[serde(default)]
    compartment: String,
    until: String,
    #[serde(default)]
    reader: String,
    #[serde(default)]
    monthly: bool,
}

fn decode(bytes: &[u8]) -> Result<Input, &'static str> {
    let mut r: Input = serde_json::from_slice(bytes).map_err(|_| "invalid steward request")?;
    if r.schema != "cpt.compartment-steward/1"
        || !(1..=16).contains(&r.clients.len())
        || (!r.managed_root.is_empty() && !name::line_ok(&r.managed_root, 4096))
        || (!r.what.is_empty() && !name::line_ok(&r.what, 2048))
        || (!r.file.is_empty() && (r.what.is_empty() || !name::line_ok(&r.file, 4096)))
        || (!r.llm.is_empty() && !name::ok(&r.llm))
    {
        return Err("check request schema, single-line inputs and 1-16 client profiles");
    }
    let mut names = BTreeSet::new();
    for c in &mut r.clients {
        let b = &c.boundary;
        if c.compartment.is_empty() {
            c.generated = true;
            c.compartment = format!("client-{}", b.owner);
        }
        if ![&c.compartment, &b.owner, &b.access, &b.retention].iter().all(|s| name::ok(s))
            || c.compartment == "common"
            || !names.insert(c.compartment.clone())
            || !(1..=16).contains(&c.aliases.len())
            || c.aliases.iter().any(|a| !name::line_ok(a, 80) || a.trim() != a)
            || (!c.reader.is_empty() && (!name::ok(&c.reader) || c.reader == "common" || c.reader == c.compartment))
            || days_of(&c.until).is_none()
        {
            return Err("invalid or duplicate client profile");
        }
    }
    Ok(r)
}

fn mentions(text: &str, alias: &str) -> bool {
    let word = |x: char| x.is_ascii_alphanumeric() || x == '_' || x == '-';
    text.match_indices(alias).any(|(at, _)| {
        let left = text[..at].chars().next_back();
        let right = text[at + alias.len()..].chars().next();
        !(left.is_some_and(word) && alias.starts_with(word) || right.is_some_and(word) && alias.ends_with(word))
    })
}

fn monthly(text: &str) -> bool {
    (text.contains("毎月") || text.contains("月次") || text.contains("monthly"))
        && (text.contains("請求") || text.contains("invoic") || text.contains("billing"))
}

enum Operation {
    Work(Vec<u8>),
    Link(Vec<String>),
}
impl Operation {
    fn call(&self, cpt: &Cpt, pin: Option<&str>) -> Result<Value, &'static str> {
        match self {
            Self::Work(bytes) => request::execute(bytes, cpt, pin),
            Self::Link(words) => {
                let mut args: Vec<_> = words.iter().map(String::as_str).collect();
                if let Some(hash) = pin {
                    args.extend(["--apply", hash]);
                }
                let v = read(cpt, &args, "cpt.agreement-link/1").map_err(|_| "check agreement scope, existing folders and delegation")?;
                if v["owner"] != words[2]
                    || v["reader"] != words[3]
                    || v["id"] != words[4]
                    || v["until"] != words[5]
                    || v["backup"] != false
                    || v["path"] != format!("share/{}", words[3])
                    || v["stage"] != if pin.is_some() { "linked" } else { "planned" }
                    || pin.is_some_and(|p| v["plan_sha256"] != p)
                {
                    return Err("unexpected agreement result");
                }
                Ok(v)
            }
        }
    }
}

fn work(r: &Input, c: &Client, month: Option<&str>, contract: bool) -> Operation {
    let mut task = "";
    let mut what = r.what.clone();
    let mut file = r.file.as_str();
    if let Some(period) = month {
        task = "solo-office";
        file = "";
        what = format!("{} {period} 月次請求の準備。品目・金額・日付の不足を確認し、送信しない。", c.boundary.owner);
    } else if contract {
        task = "contract-review";
    }
    let req = json!({"schema":"cpt.compartment-request/1","boundary":c.boundary,"create":c.compartment,"task":task,"what":what,"file":file,"llm":r.llm,
        "template":{"schema":"cpt.compartment-template/1","compartments":[{"name":c.compartment,"boundaries":[c.boundary],"kits":[]}]}});
    Operation::Work(req.to_string().into_bytes())
}

// Keep command arguments out of the response. Bind each operation to its own
// input and current core plan, so a successful step never authorizes the next.
struct Plan<'a> {
    root: &'a str,
    cpt: &'a Cpt,
    input: String,
    rows: Vec<Value>,
    ready: Vec<(String, Operation, String)>,
}
impl Plan<'_> {
    fn offer(&mut self, c: &Client, kind: &str, op: Operation) -> Result<(), &'static str> {
        let mut row = json!({"compartment":c.compartment,"kind":kind});
        match op.call(self.cpt, None) {
            Ok(v) => {
                if v["managed_root"].as_str().or(v["plan"]["managed_root"].as_str()) != Some(self.root)
                    || matches!(op, Operation::Work(_)) && v["compartment"] != c.compartment
                {
                    return Err("steward scope changed");
                }
                if let Some(inner) = v["plan_sha256"].as_str().filter(|p| cpt_client::is_sha256(p)) {
                    let pin = sha256_hex(json!([self.input, self.root, kind, inner]).to_string());
                    row["apply_sha256"] = json!(pin);
                    self.ready.push((pin, op, inner.to_owned()));
                }
                row["preview"] = v;
            }
            Err(reason) => {
                row["next"] = json!("check_setup");
                row["reason"] = json!(reason);
            }
        }
        self.rows.push(row);
        Ok(())
    }
}

pub(super) fn execute(bytes: &[u8], cpt: &Cpt, apply: Option<&str>, tick: bool) -> Result<Value, &'static str> {
    request::operator(cpt)?;
    let r = decode(bytes)?;
    let text = r.what.to_ascii_lowercase();
    let review = text.is_empty();
    if tick && (!review || r.managed_root.is_empty()) {
        return Err("--tick requires the exact root and no request text");
    }
    let selected: Vec<_> = r.clients.iter().filter(|c| review || c.aliases.iter().any(|a| mentions(&text, &a.to_ascii_lowercase()))).collect();
    let mut out = json!({"schema":"cpt.steward-plan/1","stage":"preview"});
    if !review && selected.len() != 1 {
        if apply.is_some() {
            return Err("resolve client first");
        }
        out["stage"] = json!(if selected.is_empty() { "need_client" } else { "choose_client" });
        out["candidates"] = json!(selected.iter().map(|c| &c.compartment).collect::<Vec<_>>());
        return Ok(out);
    }
    let base = read(cpt, &["guide"], "cpt.guide/1")?;
    let root = base["managed_root"].as_str().ok_or("run inside a managed tree")?;
    if !r.managed_root.is_empty() && root != r.managed_root {
        return Err("managed_root mismatch");
    }
    let existing = base["compartments"].as_array().ok_or("missing compartment list")?;
    let agreements = read(cpt, &["agreement", "list"], "cpt.agreements/1")?;
    let items = agreements["items"].as_array().ok_or("missing agreements")?;
    let now = cpt_client::rfc3339_unix(cpt_client::now_unix());
    let today = days_of(&now[..10]).ok_or("invalid UTC date")?;
    let mut plan = Plan { root, cpt, input: sha256_hex(bytes), rows: vec![], ready: vec![] };
    let mut scopes = Vec::new();
    for c in selected {
        let id = &c.compartment;
        let active = existing.iter().any(|n| n == id);
        let mut days = days_of(&c.until).ok_or("invalid end date")? - today;
        let mut state = json!({"kind":"review","compartment":id,"active":active,"days_left":days});
        if !active && c.generated {
            let matching: Vec<_> = r
                .clients
                .iter()
                .filter(|other| other.boundary == c.boundary && !other.generated && existing.iter().any(|n| n == &other.compartment))
                .map(|other| &other.compartment)
                .collect();
            if !matching.is_empty() {
                state["next"] = json!("review_reuse");
                state["candidates"] = json!(matching);
                plan.rows.push(state);
                continue;
            }
        }
        if active && c.generated {
            state["next"] = json!("confirm_compartment");
            plan.rows.push(state);
            continue;
        }
        if active {
            let guide = guide_for(cpt, root, id)?;
            let life = &guide["lifecycle"];
            if life["personal"] != false || !(life["until"].is_string() || life.get("until").is_some_and(Value::is_null)) || !life["phase"].is_string() {
                return Err("need a current CPT and a non-personal client compartment");
            }
            let day = life["today"].as_str().and_then(days_of).ok_or("invalid tree date")?;
            let until = life["until"].as_str().unwrap_or(&c.until).min(&c.until);
            days = days_of(until).ok_or("invalid compartment date")? - day;
            state["days_left"] = json!(days);
            state["phase"] = life["phase"].clone();
            let inv = inventory(cpt, root, id, guide["folder"].as_str().ok_or("missing folder")?)?;
            let works = inv["items"].as_array().ok_or("missing Work list")?;
            let pending = works.iter().filter(|w| w["status"] != "accepted" && w["status"] != "rejected").count();
            state["unfinished"] = json!(pending);
            state["next"] = json!(if days < 0 && pending > 0 {
                "review_handover"
            } else if days < 0 {
                "review_close"
            } else if days <= 30 {
                "review_expiry"
            } else if works.is_empty() {
                "review_unused"
            } else {
                "monitor"
            });
            if life["phase"] != "open" || day != today {
                if day != today {
                    state["next"] = json!("check_clock");
                }
                plan.rows.push(state);
                continue;
            }
            scopes.push(Scope { name: id.clone(), kits: vec![], track: vec![], boundaries: vec![c.boundary.clone()] });
        } else {
            state["next"] = json!(if days < 0 { "expired" } else { "check_or_create" });
        }
        plan.rows.push(state);
        if days < 0 {
            continue;
        }
        let contract = text.contains("契約") || text.contains("contract") || mentions(&text, "nda");
        let recurring = monthly(&text);
        if !review && (!recurring || contract) {
            // Keep single-task routing on the CPT shelf (including contract offboarding).
            plan.offer(c, "work", work(&r, c, None, recurring && contract))?;
        }
        if recurring && !c.monthly {
            plan.rows.push(json!({"kind":"monthly","compartment":id,"next":"confirm_monthly"}));
        }
        if c.monthly && (recurring || review && active) {
            plan.offer(c, "monthly", work(&r, c, Some(&now[..7]), false))?;
        }
        if !c.reader.is_empty() {
            let key = format!("link-{}", &sha256_hex(json!([id, c.reader]).to_string())[..24]);
            let routes: Vec<_> = items.iter().filter(|a| a["owner"] == *id && a["reader"] == c.reader).collect();
            let next = if !active || !existing.iter().any(|n| n == &c.reader) {
                "check_compartments"
            } else if routes.is_empty() {
                plan.offer(c, "agreement", Operation::Link(vec!["agreement".into(), "link".into(), id.clone(), c.reader.clone(), key, c.until.clone()]))?;
                continue;
            } else if routes.len() == 1 && routes[0]["in_force"] == true && routes[0]["path"] == format!("share/{}", c.reader) && routes[0]["until"] == c.until
            {
                "review_handoff"
            } else {
                "review_agreement"
            };
            let mut route = json!({"kind":"agreement","compartment":id,"reader":c.reader,"next":next});
            if next == "review_handoff" {
                if let Some(agreement) = routes[0]["id"].as_str().filter(|s| name::reference_ok(s)) {
                    route["agreement"] = json!(agreement);
                } else {
                    route["next"] = json!("review_agreement");
                }
            }
            plan.rows.push(route);
        }
    }
    if tick {
        let mut partial = plan.rows.iter().any(|row| row["next"] == "check_clock" || row["next"] == "confirm_compartment" || row["next"] == "check_setup");
        for row in plan.rows.iter_mut().filter(|row| row["kind"] == "monthly") {
            let step = plan.ready.iter().find(|(pin, _, _)| row["apply_sha256"] == *pin);
            if let Some((_, op, inner)) = step.filter(|_| matches!(row["preview"]["action"].as_str(), Some("update" | "reuse"))) {
                if let Ok(result) = op.call(cpt, Some(inner)) {
                    *row = json!({"kind":"monthly","compartment":row["compartment"],"result":result});
                    continue;
                }
            }
            row["next"] = json!("check_monthly");
            partial = true;
        }
        out["stage"] = json!(if partial { "partial" } else { "checked" });
    }
    if let Some(shown) = apply {
        let (_, op, inner) = plan.ready.into_iter().find(|(p, _, _)| p == shown).ok_or("stale or unavailable action; preview again")?;
        out["result"] = op.call(cpt, Some(&inner))?;
        out["stage"] = json!("applied");
    } else {
        out["actions"] = json!(plan.rows);
        out["boundary_review"] = json!(boundary_review(&scopes));
    }
    Ok(out)
}
