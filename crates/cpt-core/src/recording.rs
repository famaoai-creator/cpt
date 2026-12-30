//! How far a recording may reach around the scheduled event it is of. One rule for the host,
//! which decides whether an event is recorded, and for the programs that ask it to: they ask
//! in the same window, and take the same recordings for the event's.
//!
//! What the event is, who may record it and the clock are the caller's.

/// The most a rule may start before an event's scheduled start, and record past its scheduled
/// end (minutes).
pub const LEAD_MAX: u32 = 10;
pub const OVERRUN_MAX: u32 = 30;

/// Unix seconds from `start` to `end`: the times an event is scheduled, or was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: i64,
    pub end: i64,
}

impl Span {
    /// When a recording of this event ends that runs `overrun` seconds past it: an overrun
    /// stops at `next`, the start of the event after it (two events are never one recording),
    /// but never before the event's own end.
    pub fn until(self, overrun: i64, next: Option<i64>) -> i64 {
        self.end.saturating_add(overrun).min(next.map_or(i64::MAX, |next| next.max(self.end)))
    }

    /// The widest any rule may record this event, the next one starting at `next`.
    pub fn widest(self, next: Option<i64>) -> Span {
        Span { start: self.start.saturating_sub(i64::from(LEAD_MAX) * 60), end: self.until(i64::from(OVERRUN_MAX) * 60, next) }
    }

    /// Whether `now` is in the span: at its start, and before its end.
    pub fn holds(self, now: i64) -> bool {
        (self.start..self.end).contains(&now)
    }

    /// Whether what was `recorded` is of this scheduled event: all of it, and no more around
    /// it than a rule may take. A grant names its exact times (`exact`).
    pub fn is_recorded_as(self, recorded: Span, exact: bool) -> bool {
        let most = self.widest(None);
        if exact {
            recorded == self
        } else {
            (most.start..=self.start).contains(&recorded.start) && (self.end..=most.end).contains(&recorded.end)
        }
    }
}

/// The start of the event after the one that starts at `start`, of the `starts` that count
/// (a cancelled event stops nothing).
pub fn next_start(start: i64, starts: impl IntoIterator<Item = i64>) -> Option<i64> {
    starts.into_iter().filter(|other| *other > start).min()
}

/// Whether a schedule written at `written` may still start a recording at `now`: not older
/// than `max_age` seconds, and not from the future.
pub fn fresh(written: i64, now: i64, max_age: i64) -> bool {
    (now.saturating_sub(max_age)..=now).contains(&written)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENT: Span = Span { start: 10_000, end: 13_600 };

    #[test]
    fn a_recording_reaches_only_a_rules_lead_and_overrun_around_its_event() {
        let widest = EVENT.widest(None);
        assert_eq!(widest, Span { start: 9_400, end: 15_400 });
        assert!(widest.holds(9_400) && widest.holds(15_399) && !widest.holds(9_399) && !widest.holds(15_400));
        let of = |start, end| EVENT.is_recorded_as(Span { start, end }, false);
        assert!(of(9_400, 15_400) && of(10_000, 13_600));
        assert!(!of(9_399, 13_600) && !of(10_000, 15_401) && !of(10_001, 13_600) && !of(10_000, 13_599));
        assert!(EVENT.is_recorded_as(EVENT, true));
        assert!(!EVENT.is_recorded_as(Span { start: 9_999, end: 13_600 }, true), "a grant's times are exact");
    }

    #[test]
    fn an_overrun_stops_at_the_next_event_and_never_cuts_the_event_itself() {
        assert_eq!(EVENT.until(600, None), 14_200);
        assert_eq!(EVENT.until(600, Some(14_000)), 14_000);
        assert_eq!(EVENT.until(600, Some(14_300)), 14_200);
        assert_eq!(EVENT.until(600, Some(12_000)), 13_600, "an overlapping event does not cut this one");
        assert_eq!(next_start(100, [100, 300, 200, 50]), Some(200));
        assert_eq!(next_start(300, [100, 300]), None);
        assert_eq!(Span { start: i64::MIN, end: i64::MAX }.widest(None), Span { start: i64::MIN, end: i64::MAX });
    }

    #[test]
    fn a_schedule_is_fresh_up_to_its_age_and_never_from_the_future() {
        assert!(fresh(100, 100, 5) && fresh(95, 100, 5));
        assert!(!fresh(94, 100, 5) && !fresh(101, 100, 5));
    }
}
