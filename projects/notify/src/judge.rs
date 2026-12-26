//! The judgment: a deterministic rule list, evaluated top to bottom.
//! Mandatory suppressions (hold, resolved, already notified) cannot be
//! relaxed by policy; everything else is the person's policy file.

use crate::candidate::{Candidate, Decision, Kind, Verdict};
use crate::policy::Policy;

/// What the ledger remembers about one fact.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FactState {
    pub last_notified_at_unix: Option<i64>,
    pub notify_count: u32,
    /// Digests that listed it as a plain batch item. Counted apart, so that
    /// being listed early does not silence it once it becomes urgent.
    pub last_batched_at_unix: Option<i64>,
    pub batch_count: u32,
    /// How often it was recorded (0: never), so that a write finds it as read.
    pub rev: i64,
}

/// The situation at judgment time. State is read again here, never frozen
/// at the moment the event happened: a reason that has been resolved
/// produces silence.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub now_unix: i64,
    /// A hold covers the candidate's compartment, its loop, or everything.
    pub held: bool,
    /// The underlying thing is already dealt with.
    pub resolved: bool,
    /// Notifications in the rolling last 24 hours, urgent ones not counted.
    pub sent_last_24h: u32,
}

#[allow(clippy::too_many_arguments)]
fn decide(
    candidate: &Candidate,
    verdict: Verdict,
    reason_code: &str,
    reason: String,
    policy_ref: &str,
    ctx: &Context,
    next_review_at_unix: Option<i64>,
    shadow: bool,
) -> Decision {
    Decision {
        schema: crate::DECISION_SCHEMA.to_owned(),
        candidate_id: candidate.id.clone(),
        compartment: candidate.compartment.clone(),
        kind: candidate.kind,
        fact_key: candidate.fact_key.clone(),
        verdict,
        reason_code: reason_code.to_owned(),
        reason,
        decided_at_unix: ctx.now_unix,
        policy_ref: policy_ref.to_owned(),
        next_review_at_unix,
        urgent: false,
        shadow,
        delivery_id: None,
    }
}

/// Silence for an item a digest has listed as often, or as lately, as the
/// renotify settings allow.
fn listed_already(candidate: &Candidate, policy: &Policy, fact: &FactState, ctx: &Context, shadow: bool) -> Option<Decision> {
    let last = fact.last_batched_at_unix?;
    let silent = |reason: String, next| decide(candidate, Verdict::Silent, "already_notified", reason, "notify.toml#renotify", ctx, next, shadow);
    if fact.batch_count >= policy.renotify_max.max(1) {
        return Some(silent(format!("already in {} digests (renotify_max)", fact.batch_count), None));
    }
    let earliest = last + policy.renotify_interval_hours as i64 * 3600;
    (ctx.now_unix < earliest).then(|| silent("already in a digest; the renotify interval has not passed".into(), Some(earliest)))
}

/// Judge one candidate. Pure: the same candidate, policy, ledger state and
/// context always give the same decision.
pub fn judge(candidate: &Candidate, policy: &Policy, fact: &FactState, ctx: &Context) -> Decision {
    let now = ctx.now_unix;
    let shadow = !policy.outlet.live;

    // Mandatory suppressions, in order. Policy cannot relax these.
    if ctx.held {
        return decide(candidate, Verdict::Silent, "hold_active", "a hold covers this".into(), "notify.toml#hold", ctx, None, shadow);
    }
    if ctx.resolved {
        return decide(candidate, Verdict::Silent, "reason_resolved", "the reason no longer stands".into(), "notify.toml#resolved", ctx, None, shadow);
    }
    if fact.notify_count >= policy.renotify_max.max(1) && fact.last_notified_at_unix.is_some() {
        return decide(
            candidate,
            Verdict::Silent,
            "already_notified",
            format!("already notified {} times (renotify_max)", fact.notify_count),
            "notify.toml#renotify",
            ctx,
            None,
            shadow,
        );
    }
    if let Some(last) = fact.last_notified_at_unix {
        let earliest = last + policy.renotify_interval_hours as i64 * 3600;
        if now < earliest {
            return decide(
                candidate,
                Verdict::Silent,
                "already_notified",
                "already notified; the renotify interval has not passed".into(),
                "notify.toml#renotify",
                ctx,
                Some(earliest),
                shadow,
            );
        }
    }

    // The person's per-kind base verdict.
    if let Some(base) = policy.kind_verdicts.get(candidate.kind.as_str()) {
        match base.as_str() {
            "silent" => {
                return decide(
                    candidate,
                    Verdict::Silent,
                    "suppressed_by_policy",
                    format!("policy keeps {} silent", candidate.kind.as_str()),
                    "notify.toml#rule",
                    ctx,
                    None,
                    shadow,
                );
            }
            "batch" => {
                if let Some(d) = listed_already(candidate, policy, fact, ctx, shadow) {
                    return d;
                }
                return decide(
                    candidate,
                    Verdict::Batch,
                    "batched",
                    format!("policy batches {}", candidate.kind.as_str()),
                    "notify.toml#rule",
                    ctx,
                    Some(policy.next_batch_at(now)),
                    shadow,
                );
            }
            _ => {} // "notify": fall through to urgency, quiet hours and the rate limit
        }
    }

    // Urgency from the candidate itself.
    let (mut verdict, reason_code, reason, policy_ref, urgent) = match candidate.kind {
        Kind::Deadline => {
            let deadline = candidate.deadline_unix.unwrap_or(now);
            if candidate.overdue {
                (Verdict::Notify, "deadline_overdue", "the deadline has passed and it is still open".to_owned(), "notify.toml#deadline", true)
            } else if deadline - now <= policy.deadline_notify_within_hours as i64 * 3600 {
                (
                    Verdict::Notify,
                    "deadline_within_24h",
                    format!("the deadline is within {} hours", policy.deadline_notify_within_hours),
                    "notify.toml#deadline",
                    false,
                )
            } else {
                (
                    Verdict::Batch,
                    "deadline_within_7d",
                    format!("the deadline is within {} days", policy.deadline_batch_within_days),
                    "notify.toml#deadline",
                    false,
                )
            }
        }
        Kind::LoopStalled => (Verdict::Notify, "loop_stalled", "a loop stalled; the person can stop or fix it".to_owned(), "notify.toml#loop", false),
        Kind::QueueDecision => {
            let waiting = candidate.since_unix.map(|since| now - since).unwrap_or(0);
            if waiting >= policy.queue_notify_after_hours as i64 * 3600 {
                (Verdict::Notify, "queue_waiting", format!("it has waited in the queue for {} hours", waiting / 3600), "notify.toml#queue", false)
            } else {
                (Verdict::Batch, "batched", "new in the queue; batched unless it waits longer".to_owned(), "notify.toml#queue", false)
            }
        }
    };
    if policy.kind_verdicts.get(candidate.kind.as_str()).map(String::as_str) == Some("notify") && verdict == Verdict::Batch {
        verdict = Verdict::Notify;
    }

    // Time and frequency: quiet hours and the daily limit turn a
    // notification into a batch item, except for the most urgent.
    if verdict == Verdict::Notify && !urgent {
        if policy.in_quiet_hours(now) {
            return decide(
                candidate,
                Verdict::Batch,
                "quiet_hours",
                "quiet hours; held for the next batch time".into(),
                "notify.toml#quiet_hours",
                ctx,
                Some(policy.next_batch_at(now)),
                shadow,
            );
        }
        if ctx.sent_last_24h >= policy.daily_limit {
            return decide(
                candidate,
                Verdict::Batch,
                "rate_limited",
                format!("{} notifications in the last 24 hours (daily_limit)", ctx.sent_last_24h),
                "notify.toml#daily_limit",
                ctx,
                Some(policy.next_batch_at(now)),
                shadow,
            );
        }
    }

    // A digest does not repeat an item either, within the same limits.
    if verdict == Verdict::Batch {
        if let Some(d) = listed_already(candidate, policy, fact, ctx, shadow) {
            return d;
        }
    }
    let next_review = if verdict == Verdict::Batch { Some(policy.next_batch_at(now)) } else { None };
    Decision { urgent, ..decide(candidate, verdict, reason_code, reason, policy_ref, ctx, next_review, shadow) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candidate::Kind;

    fn candidate(kind: Kind, deadline_unix: Option<i64>, since_unix: Option<i64>) -> Candidate {
        Candidate {
            schema: crate::CANDIDATE_SCHEMA.into(),
            id: "nc-test".into(),
            compartment: "acme".into(),
            kind,
            subject_ref: "x".into(),
            fact: "fact".into(),
            outside: None,
            fact_key: "queue:acme:q1".into(),
            deadline_unix,
            overdue: false,
            since_unix,
            evidence_ref: "queue:q1".into(),
        }
    }

    // Local noon under the default +09:00 offset.
    const NOON: i64 = 12 * 3600 - 9 * 3600;

    #[test]
    fn a_hold_always_silences() {
        let p = Policy::default();
        let c = Candidate { overdue: true, ..candidate(Kind::Deadline, Some(NOON - 3600), None) };
        let ctx = Context { now_unix: NOON, held: true, ..Default::default() };
        let d = judge(&c, &p, &FactState::default(), &ctx);
        assert_eq!(d.verdict, Verdict::Silent);
        assert_eq!(d.reason_code, "hold_active");
    }

    #[test]
    fn the_same_fact_is_not_notified_twice_without_the_conditions() {
        let p = Policy::default();
        let c = candidate(Kind::LoopStalled, None, None);
        let ctx = Context { now_unix: NOON, ..Default::default() };
        let fact = FactState { last_notified_at_unix: Some(NOON - 3600), notify_count: 1, rev: 1, ..Default::default() };
        assert_eq!(judge(&c, &p, &fact, &ctx).reason_code, "already_notified");
        // After the interval, a renotify is allowed once more...
        let later = Context { now_unix: NOON + 24 * 3600, ..Default::default() };
        assert_eq!(judge(&c, &p, &fact, &later).verdict, Verdict::Notify);
        // ...but never past renotify_max.
        let spent = FactState { last_notified_at_unix: Some(NOON - 48 * 3600), notify_count: 2, rev: 2, ..Default::default() };
        assert_eq!(judge(&c, &p, &spent, &ctx).verdict, Verdict::Silent);
    }

    #[test]
    fn quiet_hours_and_the_daily_limit_batch_instead_of_notifying() {
        let p = Policy::default();
        let c = candidate(Kind::LoopStalled, None, None);
        let night = Context { now_unix: 2 * 3600 - 9 * 3600, ..Default::default() };
        assert_eq!(judge(&c, &p, &FactState::default(), &night).reason_code, "quiet_hours");
        let busy = Context { now_unix: NOON, sent_last_24h: 3, ..Default::default() };
        assert_eq!(judge(&c, &p, &FactState::default(), &busy).reason_code, "rate_limited");
        // An overdue deadline is the one thing that still notifies at night.
        let overdue = Candidate { overdue: true, ..candidate(Kind::Deadline, Some(night.now_unix - 3600), None) };
        let d = judge(&overdue, &p, &FactState::default(), &night);
        assert!(d.verdict == Verdict::Notify && d.urgent);
        // One that is only close waits for the morning.
        let close = candidate(Kind::Deadline, Some(night.now_unix + 3600), None);
        assert_eq!(judge(&close, &p, &FactState::default(), &night).reason_code, "quiet_hours");
    }

    #[test]
    fn a_fresh_queue_decision_batches_and_an_old_one_notifies() {
        let p = Policy::default();
        let fresh = candidate(Kind::QueueDecision, None, Some(NOON - 3600));
        let ctx = Context { now_unix: NOON, ..Default::default() };
        assert_eq!(judge(&fresh, &p, &FactState::default(), &ctx).verdict, Verdict::Batch);
        let old = candidate(Kind::QueueDecision, None, Some(NOON - 25 * 3600));
        assert_eq!(judge(&old, &p, &FactState::default(), &ctx).verdict, Verdict::Notify);
    }
}
