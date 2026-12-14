//! UTC dates without a date library.

/// Now, in seconds since 1970 (UTC).
pub use cpt_client::now_unix;

pub use cpt_services::clock::{date, days_of, is_date, parse, rfc3339};

/// Today (`YYYY-MM-DD`, UTC) for the rules of the tree at `root`: never earlier than the
/// day of the last line of its audit log, so a clock set back does not bring an ended
/// agreement back into force.
pub fn today(root: &std::path::Path) -> Result<String, String> {
    let now = date(now_unix());
    let index = crate::index::load(root)?;
    let logged = index.last_time().map(|t| t.get(..10).unwrap_or_default().to_owned()).unwrap_or_default();
    Ok(if logged > now { logged } else { now })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// cpt-adapter keeps its own copy of the day count (it may depend on nothing of cpt's):
    /// it must agree with the clock's on every day, and refuse the days the clock refuses.
    #[test]
    fn the_adapters_day_count_is_the_clocks() {
        for day in days_of("1600-01-01").unwrap()..=days_of("2400-12-31").unwrap() {
            let d = date(day * 86_400);
            assert_eq!(days_of(&d), Some(day), "{d}");
            assert_eq!(cpt_adapter::unix_of_rfc3339(&format!("{d}T00:00:00Z")), Some(day * 86_400), "{d}");
        }
        for y in [1900, 2000, 2024, 2026, 2100] {
            for m in 1..=12 {
                for d in 28..=32 {
                    let s = format!("{y:04}-{m:02}-{d:02}");
                    assert_eq!(cpt_adapter::unix_of_rfc3339(&format!("{s}T00:00:00Z")).is_some(), days_of(&s).is_some(), "{s}");
                }
            }
        }
    }
}
