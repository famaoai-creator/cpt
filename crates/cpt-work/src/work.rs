//! Restore work from a compartment's verified audit rows. The identity type is
//! supplied by the host so the service never needs access to the label store.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "spec", rename_all = "lowercase")]
pub enum Criterion {
    Artifact(PathBuf),
    Check(String),
    Ask(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Open,
    Delivered,
    Accepted,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Done.
    Accept,
    /// Not yet: back to open.
    Rework,
    /// Will not be done.
    Reject,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Work<C> {
    pub id: String,
    pub compartment: C,
    pub goal: String,
    #[serde(skip)]
    opened_seq: u64,
    pub opened_sha256: String,
    /// The delivery or retraction being reviewed, even if the same bytes are delivered again.
    #[serde(skip)]
    pub delivery_hash: Option<String>,
    pub criteria: Vec<Criterion>,
    pub opened_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceReference>,
    pub status: Status,
    /// Latest evidence per criterion (index into `criteria`).
    pub evidence: BTreeMap<usize, Evidence>,
    pub notes: Vec<String>,
    /// The recipe (`name@version`) that opened it, and whose agent does it.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub from: Option<FromRecipe>,
    /// Times it was handed to an agent, and the conversation to continue.
    pub handoffs: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// The role the conversation was with: another role starts a new one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_role: Option<String>,
    pub reworks: u32,
    /// Waits for its agent: opened by a recipe with `run`, or sent back for rework since
    /// it was last handed on.
    pub due: bool,
    /// Why it waits for nobody: the matter that opened it ended (was abandoned, or reached
    /// a final state) while it was open or delivered. Such a work is never `due`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matter_ended: Option<String>,
    /// The reviewer's note of the last rework: what the agent is told next.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rework_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// The reviewing agent's advice on the last delivery: its verdict (ok, concerns, or
    /// none), and the text. A person or a delegated rule decides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advice: Option<Value>,
    /// When it was handed on (the log's times).
    #[serde(skip)]
    pub handed_at: Vec<String>,
    /// An orchestrator's last plan (its steps' ids, roles and files), and the steps run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Value>,
    /// Where the last accept put the results in `out/`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub out: Vec<PathBuf>,
    /// The decisions it rests on (`<case>/<E-id>` of the ledger): when one no longer
    /// stands, `cpt decisions affected` names the work.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<String>,
}

/// One externally owned revision imported into CPT Work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceReference {
    pub reference: String,
    pub sha256: String,
}

/// What a recipe says of the works it opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FromRecipe {
    pub recipe: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe_sha256: Option<String>,
    /// The role of the label its agent runs as.
    #[serde(rename = "run_as", skip_serializing_if = "Option::is_none", default)]
    pub run: Option<String>,
    pub rounds: u32,
    /// The role whose agent advises the reviewer.
    #[serde(rename = "review_by", skip_serializing_if = "Option::is_none", default)]
    pub review: Option<String>,
    /// The role whose agent plans the work and directs the team (instead of run).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub orchestrate: Option<String>,
    /// The item it was opened for (`inbox/<source>/<file>`, in the compartment's folder):
    /// what cpt's filters look at before an agent reads it.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub item: Option<String>,
    /// The item's hash when an intake opened it: one work per recipe, item and content,
    /// even when the intake's own note of it was not saved.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub item_sha256: Option<String>,
}

/// List filters and suggestions are descriptive. They never grant a handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Open,
    Due,
    Stuck,
    Delivered,
    Accepted,
    Rejected,
}

impl Standing {
    pub const ALL: [Self; 6] = [Self::Open, Self::Due, Self::Stuck, Self::Delivered, Self::Accepted, Self::Rejected];

    pub fn word(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Due => "due",
            Self::Stuck => "stuck",
            Self::Delivered => "delivered",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
        }
    }

    pub fn matches(self, filter: &str) -> bool {
        self.word() == filter || (filter == "open" && matches!(self, Self::Due | Self::Stuck))
    }
}

impl<C> Work<C> {
    pub fn standing(&self) -> Standing {
        match self.status {
            Status::Open if self.matter_ended.is_some() => Standing::Open,
            Status::Open if self.due => Standing::Due,
            Status::Open if self.handoffs > 0 => Standing::Stuck,
            Status::Open => Standing::Open,
            Status::Delivered => Standing::Delivered,
            Status::Accepted => Standing::Accepted,
            Status::Rejected => Standing::Rejected,
        }
    }

    pub fn next_action(&self) -> String
    where
        C: std::fmt::Display,
    {
        let (c, id) = (&self.compartment, &self.id);
        match self.standing() {
            Standing::Delivered => format!("cpt work review {id} (in {c}'s folder)"),
            Standing::Due => format!("cpt work run --compartment {c} {id}"),
            Standing::Stuck => format!("cpt work show {id}: then cpt work run --compartment {c} {id} (--role to change who)"),
            Standing::Open | Standing::Accepted | Standing::Rejected => String::new(),
        }
    }

    pub fn opened_seq(&self) -> u64 {
        self.opened_seq
    }

    /// Checks and answers are valid for this delivery only.
    pub fn pending_review(&self) -> impl Iterator<Item = usize> + '_ {
        self.criteria
            .iter()
            .enumerate()
            .filter_map(|(i, c)| (!matches!(c, Criterion::Artifact(_)) && !self.evidence.get(&i).is_some_and(|e| e.ok)).then_some(i))
    }
}

pub fn fold<C: Clone + std::fmt::Display>(compartment: &C, events: impl IntoIterator<Item = Value>) -> Result<BTreeMap<String, Work<C>>, String> {
    let name = compartment.to_string();
    let mut works: BTreeMap<String, Work<C>> = BTreeMap::new();
    for l in events {
        if l["access"] != "work" || l["compartment"] != name {
            continue;
        }
        let id = l["work"].as_str().unwrap_or_default().to_owned();
        let by = l["by"].as_str().unwrap_or_default().to_owned();
        match l["event"].as_str() {
            // A second open of one id (a log written before ids were taken under a lock)
            // does not replace the first.
            Some("open") if works.contains_key(&id) => {}
            Some("open") => {
                let criteria: Vec<Criterion> = serde_json::from_value(l["criteria"].clone()).map_err(|e| e.to_string())?;
                let from: Option<FromRecipe> = l.get("recipe").and_then(|_| serde_json::from_value(l.clone()).ok());
                let due = from.as_ref().is_some_and(|f| f.run.is_some() || f.orchestrate.is_some());
                works.insert(
                    id.clone(),
                    Work {
                        id,
                        opened_seq: l["seq"].as_u64().ok_or("work event has no sequence")?,
                        delivery_hash: None,
                        opened_sha256: l["hash"].as_str().ok_or("work event has no hash")?.to_owned(),
                        compartment: compartment.clone(),
                        goal: l["goal"].as_str().unwrap_or_default().into(),
                        criteria,
                        opened_by: by,
                        source: l.get("source").map(|value| serde_json::from_value(value.clone())).transpose().map_err(|err| err.to_string())?,
                        status: Status::Open,
                        evidence: BTreeMap::new(),
                        notes: Vec::new(),
                        from,
                        handoffs: 0,
                        conversation: None,
                        last_role: None,
                        reworks: 0,
                        due,
                        matter_ended: None,
                        rework_note: None,
                        last_error: None,
                        advice: None,
                        handed_at: Vec::new(),
                        plan: None,
                        steps: Vec::new(),
                        out: Vec::new(),
                        decisions: Vec::new(),
                    },
                );
            }
            Some(ev) => {
                let w = works.get_mut(&id).ok_or_else(|| format!("audit log names unknown work {id}"))?;
                if let Some(n) = l["note"].as_str().filter(|n| !n.is_empty()) {
                    w.notes.push(format!("{ev} by {by}: {n}"));
                }
                match ev {
                    "basis" => {
                        for d in l["decisions"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                            if !w.decisions.iter().any(|x| x == d) {
                                w.decisions.push(d.to_owned());
                            }
                        }
                    }
                    "evidence" => {
                        let i = l["criterion"].as_u64().unwrap_or(u64::MAX) as usize;
                        let e: Evidence = serde_json::from_value(l["result"].clone()).map_err(|e| e.to_string())?;
                        w.evidence.insert(i, e);
                    }
                    "deliver" => {
                        w.status = Status::Delivered;
                        w.delivery_hash = l["hash"].as_str().map(str::to_owned);
                        w.advice = None;
                    }
                    "advice" => {
                        w.advice = Some(json!({ "by": by, "role": l["role"], "verdict": l["verdict"], "run": l["run"], "error": l["error"],
                                                "file": l["advice"]["file"], "sha256": l["advice"]["sha256"], "chars": l["advice"]["chars"] }))
                    }
                    "plan" if l["steps"].is_array() => w.plan = Some(json!({ "round": l["round"], "steps": l["steps"], "role": l["role"] })),
                    "step" | "direct" | "plan" => {
                        w.steps.push(json!({ "event": l["event"], "step": l["step"], "role": l["role"], "outcome": l["outcome"],
                                             "mode": l["mode"], "error": l["error"], "run": l["run"], "time": l["time"] }));
                    }
                    "handoff" => {
                        w.handoffs += 1;
                        w.handed_at.push(l["time"].as_str().unwrap_or_default().to_owned());
                        // A handoff that ended in error delivered nothing, so the work is due
                        // for a bounded retry (rounds and the recipe's daily limit still apply).
                        // A completed turn that simply wrote nothing stays stuck for a person.
                        w.due =
                            l["error"].is_string() && w.from.as_ref().is_some_and(|f| (f.run.is_some() || f.orchestrate.is_some()) && w.handoffs < f.rounds);
                        if let Some(c) = l["conversation"].as_str() {
                            w.conversation = Some(c.to_owned());
                        }
                        w.last_role = l["role"].as_str().map(str::to_owned);
                        w.last_error = l["error"].as_str().map(str::to_owned);
                    }
                    "retract" => {
                        // A withdrawn acceptance invalidates the previous review.
                        w.advice = None;
                        w.status = Status::Delivered;
                        w.delivery_hash = l["hash"].as_str().map(str::to_owned);
                        w.out.clear();
                    }
                    "verdict" => {
                        if let Ok(out) = serde_json::from_value::<Vec<PathBuf>>(l["out"].clone()) {
                            w.out = out;
                        }
                        w.status = match serde_json::from_value(l["verdict"].clone()).map_err(|e| e.to_string())? {
                            Verdict::Accept => Status::Accepted,
                            Verdict::Reject => Status::Rejected,
                            Verdict::Rework => {
                                w.reworks += 1;
                                w.rework_note = l["note"].as_str().map(str::to_owned);
                                w.due = w.from.as_ref().is_some_and(|f| (f.run.is_some() || f.orchestrate.is_some()) && w.handoffs < f.rounds);
                                // Answers and check results belong to the review that gave
                                // them: the next delivery is reviewed afresh.
                                let criteria = &w.criteria;
                                w.evidence.retain(|i, _| matches!(criteria.get(*i), Some(Criterion::Artifact(_))));
                                Status::Open
                            }
                        }
                    }
                    _ => {}
                }
            }
            None => {}
        }
    }
    Ok(works)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(kind: &str, mut fields: Value) -> Value {
        fields["access"] = json!("work");
        fields["compartment"] = json!("b");
        fields["work"] = json!("w1");
        fields["event"] = json!(kind);
        fields
    }

    #[test]
    fn open_includes_due_and_stuck_but_only_a_delivery_suggests_review() {
        let mut rows = vec![event("open", json!({"seq":1,"hash":"h","criteria":[],"recipe":"r@1","run_as":"writer","rounds":2}))];
        let read = |rows: &[Value]| fold(&"b", rows.to_vec()).unwrap().remove("w1").unwrap();
        let due = read(&rows);
        assert_eq!(due.standing(), Standing::Due);
        assert!(due.standing().matches("open"));
        assert_eq!(due.next_action(), "cpt work run --compartment b w1");
        rows.push(event("handoff", json!({})));
        let mut stuck = read(&rows);
        assert_eq!(stuck.standing(), Standing::Stuck);
        assert!(stuck.standing().matches("open") && !stuck.standing().matches("due"));
        assert!(stuck.next_action().starts_with("cpt work show w1"));
        stuck.matter_ended = Some("ended".into());
        assert_eq!(stuck.standing(), Standing::Open);
        assert!(stuck.next_action().is_empty());

        rows.push(event("deliver", json!({})));
        let delivery = read(&rows);
        assert!(!delivery.standing().matches("open"));
        assert_eq!(delivery.next_action(), "cpt work review w1 (in b's folder)");
        for (verdict, standing) in [("accept", Standing::Accepted), ("reject", Standing::Rejected)] {
            rows.push(event("verdict", json!({"verdict":verdict})));
            let done = read(&rows);
            assert_eq!(done.standing(), standing);
            assert!(done.next_action().is_empty());
            rows.pop();
        }
    }

    #[test]
    fn rework_preserves_artifacts_but_requires_fresh_answers() {
        let mut events = vec![event("open", json!({"seq":1,"hash":"h","criteria":[{"kind":"artifact","spec":"a"},{"kind":"ask","spec":"done?"}]}))];
        for i in 0..2 {
            events.push(event("evidence", json!({"criterion":i,"result":{"ok":true,"detail":"verified"}})));
        }
        events.push(event("deliver", json!({})));
        assert_eq!(fold(&"b", events.clone()).unwrap()["w1"].pending_review().count(), 0);
        events.push(event("verdict", json!({"verdict":"rework"})));
        assert!(fold(&"a", events.clone()).unwrap().is_empty());
        let works = fold(&"b", events).unwrap();
        let work = &works["w1"];
        assert_eq!(work.status, Status::Open);
        assert_eq!(work.pending_review().collect::<Vec<_>>(), [1]);
        assert!(work.evidence.contains_key(&0));
        assert!(serde_json::to_value(work).unwrap().get("opened_seq").is_none());
    }
}
