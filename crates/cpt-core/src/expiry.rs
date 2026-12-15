//! What a compartment past its `until` still allows, and whether a dated grant is in force.
//! The host reads the label and the clock and passes the day in: nothing here reads a clock.

/// Where a compartment is, on a given day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Active, and not past its `until`.
    Open,
    /// Past its `until`, within its `grace`: its own sessions read it, nothing more.
    Grace,
    /// Past its `until` and its grace: nobody uses it.
    Ended,
    Closing,
    Closed,
}

impl Phase {
    /// Whether anything may use it as an open compartment (write, connect, agreements).
    pub fn open(self) -> bool {
        self == Phase::Open
    }

    /// Its name, as the host writes it out.
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Open => "open",
            Phase::Grace => "grace",
            Phase::Ended => "ended",
            Phase::Closing => "closing",
            Phase::Closed => "closed",
        }
    }
}

/// The cpt tools a session uses within its compartment's grace: those that only read.
pub const GRACE_TOOLS: &[&str] = &["list", "inspect"];

/// What is asked of a compartment, for [`allows`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use<'a> {
    /// A session of the compartment reads its own files.
    OwnRead,
    /// A session of the compartment calls a cpt tool by name.
    Tool(&'a str),
    /// A session of the compartment starts, or goes on, narrowed in its grace.
    Session,
    /// Anything else: a write, a reach out, another compartment's read, a share into it.
    Any,
}

/// Whether a compartment in phase `p` allows `u`. The one place that says what the grace
/// keeps: its own reads, [`GRACE_TOOLS`] and a narrowed session.
pub fn allows(p: Phase, u: Use) -> bool {
    match p {
        Phase::Open => true,
        Phase::Grace => match u {
            Use::OwnRead | Use::Session => true,
            Use::Tool(name) => GRACE_TOOLS.contains(&name),
            Use::Any => false,
        },
        Phase::Ended | Phase::Closing | Phase::Closed => false,
    }
}

/// Whether `today` is on or before `last`, both `YYYY-MM-DD` (UTC, the last day included);
/// no `last` never ends. The host checks both are dates where they come in.
pub fn within(last: Option<&str>, today: &str) -> bool {
    last.is_none_or(|l| today <= l)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn the_grace_keeps_own_reads_read_tools_and_a_narrowed_session_only() {
        let all = [Use::OwnRead, Use::Tool("list"), Use::Tool("inspect"), Use::Tool("write"), Use::Tool(""), Use::Session, Use::Any];
        for u in all {
            assert!(allows(Phase::Open, u), "{u:?} while open");
            for p in [Phase::Ended, Phase::Closing, Phase::Closed] {
                assert!(!allows(p, u), "{u:?} while {p:?}");
            }
        }
        let in_grace: Vec<bool> = all.iter().map(|u| allows(Phase::Grace, *u)).collect();
        assert_eq!(in_grace, [true, true, true, false, false, true, false]);
    }

    #[test]
    fn the_last_day_is_included_and_no_last_day_never_ends() {
        assert!(within(Some("2027-03-31"), "2027-03-31"));
        assert!(within(Some("2027-03-31"), "2027-03-30"));
        assert!(!within(Some("2027-03-31"), "2027-04-01"));
        assert!(within(None, "2999-12-31"));
    }

    #[test]
    fn a_phase_names_itself_in_lowercase_and_only_open_is_open() {
        let all = [Phase::Open, Phase::Grace, Phase::Ended, Phase::Closing, Phase::Closed];
        assert_eq!(all.map(Phase::as_str), ["open", "grace", "ended", "closing", "closed"]);
        assert_eq!(all.map(Phase::open), [true, false, false, false, false]);
    }
}
