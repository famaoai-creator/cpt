//! Read-only advice from scoped Work snapshots. Nothing here dispatches or approves.
use super::{Cpt, Host, Result};
use serde_json::{json, Value};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

const PAGE: usize = 25;
const DRAFTS: usize = 10;

fn options(args: &[String]) -> Result<(Option<&str>, usize)> {
    let (ids, page) = match args {
        [ids @ .., flag, n] if flag == "--page" => {
            (ids, n.parse::<usize>().ok().filter(|n| (1..=1_000_000).contains(n)).ok_or("plan --page expects 1 to 1000000")?)
        }
        _ => (args, 1),
    };
    let id = match ids {
        [] => None,
        [id] => {
            cpt_client::name::id_check("work", id)?;
            Some(id.as_str())
        }
        _ => return Err("plan [work-id] [--page N]".into()),
    };
    Ok((id, page))
}

pub(super) fn plan(host: &Cpt, args: &[String]) -> Result<Value> {
    let (target, page) = options(args)?;
    let rows = host.planning_rows()?;
    build(&host.1, &rows, &host.holds()?, &host.work_stats(None)?, target, cpt_client::now_unix() as u64, page)
}

fn deps(row: &Value) -> impl Iterator<Item = &str> {
    row["checkpoint"]["depends_on"].as_array().into_iter().flatten().filter_map(Value::as_str)
}

fn build(c: &str, rows: &[Value], holds: &[String], stats: &[Value], target: Option<&str>, now: u64, page: usize) -> Result<Value> {
    evaluate(c, rows, holds, now, View::Page { target, page, stats })
}

enum View<'a> {
    Page { target: Option<&'a str>, page: usize, stats: &'a [Value] },
    Waits,
}

pub(super) fn recheck(host: &dyn Host, c: &str) -> Result<Value> {
    let rows = host.planning_rows()?;
    evaluate(c, &rows, &host.holds()?, cpt_client::now_unix() as u64, View::Waits)
}

fn deadline_state(p: &Value, now: u64) -> (&'static str, u8) {
    match p["deadline"].as_u64() {
        Some(d) if d < now => ("overdue", 0),
        Some(d) if d <= now.saturating_add(86400) => ("due_soon", 1),
        Some(_) => ("later", 2),
        None => ("none", 2),
    }
}

// Only members of an open strongly connected component are cyclic.
// A task downstream of one still has an ordinary unmet dependency.
fn cycles<'a>(works: &BTreeMap<&'a str, &'a Value>) -> BTreeMap<&'a str, (&'a str, usize)> {
    let mut graph = petgraph::graphmap::DiGraphMap::<&str, ()>::new();
    let open = |r: &Value| r["status"] == "open" && r["why"].is_null();
    for (&id, &r) in works {
        if open(r) {
            for d in deps(r).filter(|d| works.get(d).is_some_and(|w| open(w))) {
                graph.add_edge(id, d, ());
            }
        }
    }
    let mut out = BTreeMap::new();
    for group in petgraph::algo::kosaraju_scc(&graph) {
        if group.len() > 1 || graph.contains_edge(group[0], group[0]) {
            let key = (*group.iter().min().expect("nonempty component"), group.len());
            for id in group {
                out.insert(id, key);
            }
        }
    }
    out
}

fn evaluate(c: &str, rows: &[Value], holds: &[String], now: u64, view: View<'_>) -> Result<Value> {
    let (target, page, stats) = match view {
        View::Page { target, page, stats } => (target, page, stats),
        View::Waits => (None, 1, &[][..]),
    };
    cpt_client::name::check("compartment", c)?;
    let mut works = BTreeMap::new();
    let mut dependents = BTreeMap::new();
    for r in rows.iter().filter(|r| r["compartment"] == c) {
        let id = r["work"].as_str().ok_or("missing local id")?;
        cpt_client::name::id_check("work", id)?;
        if works.insert(id, r).is_some() {
            return Err("duplicate work".into());
        }
        if r["status"] == "open" && r["why"].is_null() {
            for d in deps(r).collect::<BTreeSet<_>>() {
                *dependents.entry(d).or_insert(0usize) += 1;
            }
        }
    }
    let cyclic = cycles(&works);
    let desk_hold = format!("ext:desk/{c}");
    let holds: BTreeSet<_> = holds.iter().map(String::as_str).collect();
    let start = (page - 1) * PAGE;
    let mut focused = None;
    let mut ready = Vec::new();
    let mut waiting = Vec::new();
    for (&id, &r) in &works {
        if r["status"] == "accepted" || r["status"] == "rejected" {
            continue;
        }
        let p = &r["checkpoint"];
        if matches!(view, View::Waits) && (r["status"] != "open" || (deps(r).next().is_none() && p["revisit_at"].is_null() && p["wait_for"].is_null())) {
            continue;
        }
        let scopes = r["hold_scopes"].as_array();
        let held_by = ["all", desk_hold.as_str()].into_iter().chain(scopes.into_iter().flatten().filter_map(Value::as_str)).find(|scope| holds.contains(scope));
        let reason = if scopes.is_none_or(|s| s.is_empty() || s.iter().any(|v| !v.is_string())) || r["daily_wait_known"] != true {
            Some("scope_or_limits_unknown")
        } else if held_by.is_some() {
            Some("held")
        } else if !r["why"].is_null() {
            Some("matter_ended")
        } else if r["status"] == "delivered" {
            Some("review")
        } else if r["status"] != "open" || !matches!(r["stands"].as_str(), Some("open" | "due")) {
            Some("inspect")
        } else if !r["waits"].is_null() {
            Some("limit")
        } else if cyclic.contains_key(id) {
            Some("dependency_cycle")
        } else if deps(r).any(|d| works.get(d).is_none_or(|w| w["status"] != "accepted")) {
            Some("dependency")
        } else if p["revisit_at"].as_u64().is_some_and(|t| t > now) {
            Some("scheduled")
        } else if p["wait_for"].is_string() {
            Some("verify_condition")
        } else {
            None
        };
        let deadline = p["deadline"].as_u64().unwrap_or(u64::MAX);
        let (timing, urgency) = deadline_state(p, now);
        let priority = p["priority"].as_u64().unwrap_or_default();
        let count = dependents.get(id).copied().unwrap_or_default();
        let why = reason.unwrap_or(if urgency < 2 {
            timing
        } else if priority > 0 {
            "priority"
        } else if count > 0 {
            "unblocks"
        } else {
            "open"
        });
        let entry = (id, why, held_by, count);
        if target == Some(id) {
            focused = Some(entry);
        }
        if reason.is_some() {
            waiting.push(entry);
        } else {
            ready.push(((urgency, Reverse(priority), Reverse(count), deadline, id), entry));
        }
    }
    ready.sort_unstable_by_key(|(k, _)| *k);
    if matches!(view, View::Waits) {
        return Ok(json!({"ready_count":ready.len(),"waiting_count":waiting.len(),
            "ready":ready.iter().take(PAGE).map(|(_,e)|e.0).collect::<Vec<_>>(),
            "waiting":waiting.iter().take(PAGE).map(|e|json!({"work":e.0,"reason":e.1})).collect::<Vec<_>>() }));
    }
    // Build JSON only for the requested page, even with a large backlog.
    let describe = |&(id, why, held_by, count): &(&str, &str, Option<&str>, usize)| {
        let r = works[id];
        let p = &r["checkpoint"];
        let blocked: BTreeMap<_, _> = deps(r)
            .filter_map(|d| {
                let state = works.get(d).and_then(|w| w["status"].as_str()).unwrap_or("missing");
                (state != "accepted").then_some((d, state))
            })
            .collect();
        let goal = r["goal"].as_str().unwrap_or_default();
        let preview = cpt_client::clip(goal, 240);
        json!({"work":id,"status":r["status"],"goal":preview,"goal_truncated":preview!=goal,
            "deadline_state":deadline_state(p,now).0,
            "cycle":cyclic.get(id).map(|(key,n)|json!({"group":key,"size":n})),
            "cycle_dependencies":deps(r).filter(|d|cyclic.contains_key(id) && cyclic.get(d)==cyclic.get(id)).collect::<BTreeSet<_>>(),
            "reason":why,"held_by":held_by,"priority":p["priority"].as_u64().unwrap_or_default(),"deadline":p["deadline"],
            "dependents":count,"blocked_by":blocked.keys().collect::<Vec<_>>(),"dependency_status":blocked,
            "revisit_at":p["revisit_at"],"wait_for":p["wait_for"],"next":p["next"],"waits":r["waits"]})
    };
    let mut drafts = stats.iter().filter_map(|s| proposal(c, s)).skip((page - 1) * DRAFTS);
    let proposals: Vec<_> = drafts.by_ref().take(DRAFTS).collect();
    let more = ready.len() > start + PAGE || waiting.len() > start + PAGE || drafts.next().is_some();
    let first = ready.get(start).map(|(_, entry)| *entry);
    let selected = target.or_else(|| first.map(|e| e.0));
    let mut result = json!({"schema":"cpt.desk-plan/1","compartment":c,"advisory":true,
        "page":page,"next_page":more.then_some(page+1),
        "ready_count":ready.len(),"waiting_count":waiting.len(),
        "ready":ready.iter().skip(start).take(PAGE).map(|(_,e)|describe(e)).collect::<Vec<_>>(),
        "waiting":waiting.iter().skip(start).take(PAGE).map(describe).collect::<Vec<_>>(),
        "proposals":proposals});
    if let Some(id) = selected {
        let r = works.get(id).ok_or("unknown work in this desk")?;
        let entry = if target.is_some() { focused } else { first };
        result["focus"] = json!({"work":id,"status":r["status"],"goal":r["goal"],"plan":entry.as_ref().map(describe),
            "checkpoint":r["checkpoint"],"past_attempts":r["past_attempts"],"rework_note":r["rework_note"],"similar":similar(r,works.values().copied())});
    }
    Ok(result)
}

// Character pairs also work for goals without spaces.
fn pairs(r: &Value) -> BTreeSet<(char, char)> {
    let goal = r["goal"].as_str().unwrap_or_default().chars().take(320).collect::<String>().to_lowercase();
    goal.chars().zip(goal.chars().skip(1)).filter(|(a, b)| a.is_alphanumeric() && b.is_alphanumeric()).collect()
}

// Quote recorded feedback only. A successful outcome alone does not tell us why.
fn outcome_summary(r: &Value) -> Value {
    let attempts = r["past_attempts"].as_array().and_then(|v| v.last());
    let tried = r["checkpoint"]["tried"].as_str().or_else(|| attempts.and_then(|a| a["tried"].as_str()));
    let feedback =
        |key: &str| r[key].as_str().and_then(|s| s.lines().map(str::trim).find(|s| !s.is_empty())).map(|s| cpt_client::clip(&cpt_client::name::shown(s), 160));
    let review = feedback("verdict_note");
    json!({"result":r["status"],"reworks":r["reworks"],"review":review,"reason_recorded":review.is_some(),
        "last_correction":feedback("rework_note"),"attempt":tried.map(|s|cpt_client::clip(s,160))})
}

fn similar<'a>(focus: &Value, rows: impl Iterator<Item = &'a Value>) -> Vec<Value> {
    let keys = pairs(focus);
    let mut found = Vec::new();
    for r in rows {
        if r["work"] == focus["work"] || !matches!(r["status"].as_str(), Some("accepted" | "rejected")) {
            continue;
        }
        let same = r["recipe"].is_string() && r["recipe"] == focus["recipe"];
        let other = pairs(r);
        let overlap = keys.intersection(&other).count();
        let score = 200 * overlap / (keys.len() + other.len()).max(1);
        if !same && (overlap == 0 || score < 30) {
            continue;
        }
        // Retain at most the five best matches. The input is in stable id order.
        let key = Reverse((same, score));
        let at = found.partition_point(|(k, _)| *k <= key);
        if at < 5 {
            found.insert(at, (key, r));
            found.truncate(5);
        }
    }

    found
        .into_iter()
        .take(5)
        .map(|(Reverse((same, score)), r)| {
            json!({
                "work":r["work"],"result":r["status"],"summary":outcome_summary(r),"same_recipe":same,"similarity_pct":score,
                "goal":cpt_client::clip(r["goal"].as_str().unwrap_or_default(),240),
                "tried":r["checkpoint"]["tried"],"reason":r["checkpoint"]["reason"],"rework_note":r["rework_note"],"review":r["last_review"]
            })
        })
        .collect()
}

// Only matched human verdicts following an independent OK. Never promote to live.
fn proposal(c: &str, r: &Value) -> Option<Value> {
    let n = r["human_reviews_after_ok"].as_u64()?;
    let yes = r["human_accepts_after_ok"].as_u64()?;
    let (recipe, _) = r["recipe"].as_str()?.split_once('@')?;
    if r["current_recipe"] != true || r["compartment"] != c || !cpt_client::name::ok(recipe) || n < 10 || yes > n || yes as f64 / (n as f64) < 0.95 {
        return None;
    }
    let rules = format!("[[rule]]\ndecision = \"accept\"\ncompartment = \"{c}\"\nrecipe = \"{recipe}\"\nadvice = \"ok\"\nmode = \"shadow\"\n");
    Some(json!({"recipe":r["recipe"],"reviews":n,"accepted":yes,"draft":{"rules":rules,
        "why":format!("{yes}/{n} human accepts after reviewer OK. Check existing rules and all versions of {recipe} before proposing.")}}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(id: &str) -> Value {
        json!({"compartment":"dev","work":id,"status":"open","stands":"open","goal":"月次報告","daily_wait_known":true,"hold_scopes":["compartment:dev"],"checkpoint":{}})
    }
    #[test]
    fn deadline_boundaries_and_cycle_membership_are_independent_of_holds() {
        let mut rows: Vec<_> = (1..=7).map(|i| row(&format!("w{i}"))).collect();
        rows[0]["checkpoint"] = json!({"deadline":100,"priority":3});
        rows[1]["checkpoint"] = json!({"deadline":99});
        rows[2]["checkpoint"] = json!({"deadline":86500});
        rows[3]["checkpoint"] = json!({"deadline":86501});
        rows[4]["checkpoint"] = json!({"depends_on":["w6"]});
        rows[5]["checkpoint"] = json!({"depends_on":["w5"]});
        rows[6]["checkpoint"] = json!({"depends_on":["w6"]});
        let v = build("dev", &rows, &[], &[], None, 100, 1).unwrap();
        assert_eq!(v["ready"][0]["work"], "w2");
        assert_eq!(v["ready"][0]["reason"], "overdue");
        assert_eq!(v["ready"][1]["reason"], "due_soon");
        assert_eq!(v["ready"][2]["deadline_state"], "due_soon");
        assert_eq!(v["ready"][3]["deadline_state"], "later");
        assert_eq!(v["waiting"][0]["cycle"], json!({"group":"w5","size":2}));
        assert_eq!(v["waiting"][1]["reason"], "dependency_cycle");
        assert_eq!(v["waiting"][2]["reason"], "dependency");
        assert!(v["waiting"][2]["cycle"].is_null());
        let held = build("dev", &rows, &["all".into()], &[], Some("w5"), 100, 1).unwrap();
        assert_eq!(held["focus"]["plan"]["reason"], "held");
        assert_eq!(held["focus"]["plan"]["cycle_dependencies"], json!(["w6"]));
        rows[5]["status"] = json!("accepted");
        let released = build("dev", &rows, &[], &[], None, 100, 1).unwrap();
        assert_eq!(released["waiting_count"], 0);
    }

    #[test]
    fn outcome_uses_only_the_actual_review_and_distinguishes_earlier_attempts() {
        let mut r =
            json!({"status":"accepted","reworks":1,"past_attempts":[{"tried":"manual check"}],"rework_note":"incorrect amount","last_review":"old note"});
        let v = outcome_summary(&r);
        assert!(v["review"].is_null());
        assert_eq!(v["reason_recorded"], false);
        assert_eq!(v["attempt"], "manual check");
        assert_eq!(v["last_correction"], "incorrect amount");
        r["status"] = json!("rejected");
        r["verdict_note"] = json!("  Missing signature\nmore detail");
        assert_eq!(outcome_summary(&r)["review"], "Missing signature");
    }

    #[test]
    fn ordering_and_waits() {
        let mut rows: Vec<_> = (1..=8).map(|i| row(&format!("w{i}"))).collect();
        rows[2]["checkpoint"] = json!({"depends_on":["w2","w2","missing"]});
        rows[3]["checkpoint"] = json!({"priority":3});
        rows[4]["checkpoint"] = json!({"deadline":99});
        rows[5]["checkpoint"] = json!({"wait_for":"confirmation","revisit_at":100});
        rows[6]["waits"] = json!({"daily":1});
        rows[7]["checkpoint"] = json!({"revisit_at":101});
        let v = build("dev", &rows, &[], &[], None, 100, 1).unwrap();
        let ids: Vec<_> = v["ready"].as_array().unwrap().iter().map(|r| r["work"].as_str().unwrap()).collect();
        assert_eq!(ids, ["w5", "w4", "w2", "w1"]);
        assert_eq!(v["ready"][2]["dependents"], 1);
        assert_eq!(v["waiting"][0]["reason"], "dependency");
        assert_eq!(v["waiting"][1]["reason"], "verify_condition");
        assert_eq!(v["waiting"][2]["reason"], "limit");
        assert_eq!(v["waiting"][3]["reason"], "scheduled");
        let held = build("dev", &rows, &["compartment:dev".into()], &[], None, 100, 1).unwrap();
        assert_eq!(held["ready_count"], 0);
        assert_eq!(held["waiting"][0]["held_by"], "compartment:dev");
    }
    #[test]
    fn pages_and_explicit_focus_explain_waits_beyond_the_preview() {
        let mut rows: Vec<_> = (1..=51).map(|i| row(&format!("w{i:02}"))).collect();
        for r in &mut rows[25..] {
            r["checkpoint"] = json!({"depends_on":["absent"]});
        }
        let first = build("dev", &rows, &[], &[], Some("w51"), 0, 1).unwrap();
        assert_eq!(first["next_page"], 2);
        assert_eq!(first["focus"]["plan"]["dependency_status"]["absent"], "missing");
        let second = build("dev", &rows, &[], &[], None, 0, 2).unwrap();
        assert_eq!(second["waiting"][0]["work"], "w51");
        assert!(second["next_page"].is_null());
        assert!(options(&["--page".into(), "0".into()]).is_err());
        assert_eq!(options(&["w1".into(), "--page".into(), "2".into()]).unwrap(), (Some("w1"), 2));
    }
    #[test]
    fn retrieval_and_drafts_stay_local() {
        let mut rows = [row("w1"), row("w2"), row("w3"), row("w4")];
        rows[0]["checkpoint"] = json!({"depends_on":["w2"]});
        rows[1]["status"] = json!("accepted");
        rows[2]["status"] = json!("rejected");
        rows[2]["goal"] = json!("月次報告書");
        rows[3]["status"] = json!("accepted");
        rows[3]["compartment"] = json!("other");
        let mut stats = json!({"compartment":"dev","recipe":"reply@2","current_recipe":true,"human_reviews_after_ok":20,"human_accepts_after_ok":19});
        let v = build("dev", &rows, &[], &[stats.clone()], None, 0, 1).unwrap();
        assert_eq!(v["focus"]["similar"].as_array().unwrap().len(), 2);
        assert_eq!(v["focus"]["similar"][1]["result"], "rejected");
        assert!(v["proposals"][0]["draft"]["rules"].as_str().unwrap().contains("mode = \"shadow\""));
        assert!(proposal("other", &stats).is_none());
        stats["current_recipe"] = json!(false);
        assert!(proposal("dev", &stats).is_none());
        stats["current_recipe"] = json!(true);
        stats["human_accepts_after_ok"] = json!(18);
        assert!(proposal("dev", &stats).is_none());
        assert!(build("dev", &rows, &[], &[], Some("w4"), 0, 1).is_err());
    }
}
