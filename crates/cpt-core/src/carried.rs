//! Text that carries another compartment's information: a session's question asked after it
//! read another compartment, the person's answer to it, anything cpt marks so.
//!
//! It is held in [`Carried`], which has no `Display`, no `Deref<Target = str>`, no
//! `Serialize` (this crate has no serde) and no `Into<String>`: it cannot be formatted,
//! joined or written into a task, a note, an envelope, a channel message or a key's input by
//! mistake. Its text comes out only through:
//!
//! * [`Carried::at_terminal`]: the person's own view (`cpt queue`), where every compartment of
//!   their tree is theirs to read;
//! * [`Carried::read_by`]: for a receiver, only once the host has recorded it as having read
//!   the compartments the text came from (its origin, as if it had read them itself).
//!
//! [`Carried::kept`] gives it to the file that keeps it (cpt's queue), never to a receiver.
//! The host's tests check where each of the three is called.
//!
//! `format!("{}", carried)` does not compile:
//!
//! ```compile_fail
//! let carried = cpt_core::carried::Carried::new("what company-c said");
//! let _ = format!("{}", carried);
//! ```
//!
//! Nor does turning it into a `String`:
//!
//! ```compile_fail
//! let carried = cpt_core::carried::Carried::new("what company-c said");
//! let _: String = carried.into();
//! ```
//!
//! The terminal and a recorded read do:
//!
//! ```
//! use cpt_core::carried::{Carried, Terminal};
//! let carried = Carried::new("what company-c said");
//! assert_eq!(carried.at_terminal(Terminal::person()), "what company-c said");
//! assert_eq!(carried.read_by(|| Err::<(), _>("not recorded")), Err("not recorded"));
//! assert_eq!(carried.read_by(|| Ok::<(), ()>(())), Ok("what company-c said"));
//! ```

use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::String;
use core::fmt;

/// Text that carries information of compartments other than the one that holds it.
#[derive(Clone, PartialEq, Eq)]
pub struct Carried(String);

/// The person's terminal (`cpt queue`, and `cpt dialog` answered there): the one place
/// carried text is shown with nothing recorded, as the person reads every compartment of
/// their own tree.
#[derive(Debug, Clone, Copy)]
pub struct Terminal(());

impl Terminal {
    /// For what is shown to the person at their terminal, and nowhere else.
    pub fn person() -> Self {
        Terminal(())
    }
}

impl Carried {
    pub fn new(text: impl Into<String>) -> Self {
        Carried(text.into())
    }

    /// The text between `before` and `after`, trimmed: still carried, as what is made of it
    /// carries what it does.
    pub fn framed(&self, before: &str, after: &str) -> Carried {
        Carried(format!("{before}{}{after}", self.0).trim().to_owned())
    }

    /// The text, at the person's terminal.
    pub fn at_terminal(&self, _: Terminal) -> &str {
        &self.0
    }

    /// The text for a receiver, once `record` has recorded it as having read the compartments
    /// the text came from; if it could not, the text is not given (fail closed).
    pub fn read_by<E>(&self, record: impl FnOnce() -> Result<(), E>) -> Result<&str, E> {
        record()?;
        Ok(&self.0)
    }

    /// The text, for the file that keeps it (cpt's queue): never for a receiver.
    pub fn kept(&self) -> &str {
        &self.0
    }
}

/// Only that it is there and how long: a debug print is an output too.
impl fmt::Debug for Carried {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Carried({} bytes of another compartment's information)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_debug_print_does_not_show_the_text() {
        let c = Carried::new("secret plans of company-c");
        assert!(!format!("{c:?}").contains("company-c"));
    }
}
