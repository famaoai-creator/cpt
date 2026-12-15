//! The one way a session is given text that carries another compartment's information
//! ([`cpt_core::carried`]): its run is first recorded as having read where the text came from,
//! in the audit log as any read (`derived_from`), so its origin holds it as if it had read it
//! itself. The person's terminal is the other way (`Terminal::person`, `cpt queue`).

use crate::label::CompartmentId;
use crate::queue::Said;
use std::path::Path;

/// `text` for the session of run `run` in `c`, through the cpt tool `tool`. Own text is given
/// as it is. Carried text was said in a question of run `asked_by`: what that run took in from
/// other compartments is recorded as read by `run`, and only then is the text given. With
/// nothing on record of where it came from, it is not given: the person sees it at the
/// terminal (cpt queue).
pub fn read_by(root: &Path, c: &CompartmentId, run: &str, asked_by: &str, tool: &str, text: &Said) -> Result<String, String> {
    let carried = match text {
        Said::Own(t) => return Ok(t.clone()),
        Said::Carried(x) => x,
    };
    let origin = crate::ledger::session_carries(root, c, Some(asked_by))?;
    let recorded = || {
        if origin.is_empty() {
            return Err(format!(
                "it carries another compartment's information, and run {asked_by} has no read of another compartment on record: it is shown only at the person's terminal (cpt queue)"
            ));
        }
        crate::ledger::note_read_for(root, c, Some(run), tool, &origin, "carried text")
    };
    carried.read_by(recorded).map(str::to_owned)
}
