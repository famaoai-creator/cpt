//! UTC dates without a date library.

/// Now, in seconds since 1970 (UTC).
pub use cpt_client::now_unix;

pub use cpt_services::clock::{date, is_date, parse, rfc3339};

/// Today (`YYYY-MM-DD`, UTC) for the rules of the tree at `root`: never earlier than the
/// day of the last line of its audit log, so a clock set back does not bring an ended
/// agreement back into force.
pub fn today(root: &std::path::Path) -> Result<String, String> {
    let now = date(now_unix());
    let index = crate::index::load(root)?;
    let logged = index.last_time().map(|t| t.get(..10).unwrap_or_default().to_owned()).unwrap_or_default();
    Ok(if logged > now { logged } else { now })
}
