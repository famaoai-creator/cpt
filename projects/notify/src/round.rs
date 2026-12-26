//! One round: judge every candidate against the ledger and, for a tick,
//! record what was decided.

use crate::candidate::{Candidate, Decision, Verdict};
use crate::judge::{judge, Context, FactState};
use crate::{ledger, Policy};
use cpt_client::{Db, Error};
use std::collections::{BTreeMap, BTreeSet};

/// How often a compartment is judged again when another tick changed its
/// facts meanwhile.
const TRIES: usize = 3;

/// The stores a round uses: one per compartment the person registered, and
/// the operator's when registered.
pub struct Stores<D> {
    pub compartments: BTreeMap<String, D>,
    pub operator: Option<D>,
}

#[derive(Debug, Default)]
pub struct Round {
    pub decisions: Vec<Decision>,
    /// Compartments whose decisions could not be recorded, and why. Their
    /// decisions are left out; the others stand.
    pub failed: Vec<(String, Error)>,
}

struct Judging<'a, D> {
    stores: &'a Stores<D>,
    policy: &'a Policy,
    held: &'a dyn Fn(&Candidate) -> bool,
    now: i64,
    recording: bool,
    /// Notifications that count toward the daily limit.
    sent: BTreeSet<String>,
}

impl<D: Db> Judging<'_, D> {
    fn decide(&mut self, candidate: &Candidate, fact: &FactState) -> Result<Decision, Error> {
        let id = ledger::sent_id(&candidate.fact_key, fact.notify_count);
        let others = self.sent.iter().filter(|s| **s != id).count() as u32;
        let mut ctx = Context { now_unix: self.now, held: (self.held)(candidate), resolved: false, sent_last_24h: others };
        let mut decision = judge(candidate, self.policy, fact, &ctx);
        if decision.verdict == Verdict::Notify && !decision.urgent {
            if let (true, Some(operator)) = (self.recording, &self.stores.operator) {
                // Another tick may have taken the last place since `sent` was read.
                if !ledger::reserve(operator, &id, self.policy.daily_limit, self.now)? {
                    ctx.sent_last_24h = others.max(self.policy.daily_limit);
                    decision = judge(candidate, self.policy, fact, &ctx);
                }
            }
            if decision.verdict == Verdict::Notify {
                self.sent.insert(id.clone());
            }
        }
        // Live outlet: name the delivery this decision queues. The id is the
        // notification's own (or its digest place's), so repeated ticks
        // queue it once.
        if self.policy.outlet.live {
            decision.delivery_id = match decision.verdict {
                Verdict::Notify => Some(id),
                Verdict::Batch => Some(ledger::batch_id(&candidate.fact_key, decision.next_review_at_unix.unwrap_or(self.now))),
                Verdict::Silent => None,
            };
        }
        Ok(decision)
    }

    fn facts(&self, compartment: &str, candidates: &[&Candidate]) -> Result<BTreeMap<String, FactState>, Error> {
        let keys: Vec<&str> = candidates.iter().map(|c| c.fact_key.as_str()).collect();
        let db = self.stores.compartments.get(compartment).ok_or_else(|| Error::from(format!("no store for '{compartment}'")))?;
        ledger::facts(db, &keys, self.policy.outlet.live)
    }
}

/// Judge `candidates` in their order, the most urgent first, so that they get
/// the places under the daily limit. With `recording`, write the decisions.
pub fn run<D: Db>(
    candidates: &[Candidate],
    policy: &Policy,
    held: &dyn Fn(&Candidate) -> bool,
    stores: &Stores<D>,
    now: i64,
    recording: bool,
) -> Result<Round, Error> {
    let sent = match &stores.operator {
        Some(operator) => ledger::sent(operator, now)?,
        None => {
            let mut all = BTreeSet::new();
            for db in stores.compartments.values() {
                all.extend(ledger::sent_of_compartment(db, now)?);
            }
            all
        }
    };
    let mut judging = Judging { stores, policy, held, now, recording, sent };
    let mut by_compartment: BTreeMap<&str, Vec<&Candidate>> = BTreeMap::new();
    for c in candidates {
        by_compartment.entry(&c.compartment).or_default().push(c);
    }
    let mut facts = BTreeMap::new();
    for (compartment, its) in &by_compartment {
        facts.extend(judging.facts(compartment, its)?);
    }
    let state = |facts: &BTreeMap<String, FactState>, c: &Candidate| facts.get(&c.fact_key).cloned().unwrap_or_default();
    let mut decided: BTreeMap<&str, Decision> = BTreeMap::new();
    for c in candidates {
        decided.insert(&c.fact_key, judging.decide(c, &state(&facts, c))?);
    }
    let mut failed = Vec::new();
    if recording {
        for (compartment, its) in &by_compartment {
            let mut settle = || -> Result<(), Error> {
                for _ in 0..TRIES {
                    let states: Vec<FactState> = its.iter().map(|c| state(&facts, c)).collect();
                    let seeds: Vec<Option<ledger::DeliverySeed>> =
                        its.iter().map(|c| decided[c.fact_key.as_str()].delivery_id.clone().map(|id| ledger::DeliverySeed { id, candidate: c })).collect();
                    let rows: Vec<(&Decision, &FactState, Option<&ledger::DeliverySeed>)> =
                        its.iter().map(|c| &decided[c.fact_key.as_str()]).zip(&states).zip(&seeds).map(|((d, f), s)| (d, f, s.as_ref())).collect();
                    if ledger::record(&stores.compartments[*compartment], &rows, policy.outlet.live, now)? {
                        return Ok(());
                    }
                    // Another tick recorded some of these facts: judge from what it left.
                    let fresh = judging.facts(compartment, its)?;
                    for c in its {
                        let fact = state(&fresh, c);
                        decided.insert(&c.fact_key, judging.decide(c, &fact)?);
                        facts.insert(c.fact_key.clone(), fact);
                    }
                }
                Err("other ticks kept changing its facts; run the tick again".into())
            };
            if let Err(e) = settle() {
                failed.push(((*compartment).to_owned(), e));
            }
        }
    }
    let decisions =
        candidates.iter().filter(|c| !failed.iter().any(|(f, _)| *f == c.compartment)).filter_map(|c| decided.remove(c.fact_key.as_str())).collect();
    Ok(Round { decisions, failed })
}
