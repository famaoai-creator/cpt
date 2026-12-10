//! The subcommands of `cpt`, one file per area. `main.rs` parses the command line and
//! hands each subcommand here; what they share stays in `main.rs`.

mod talk;
pub(crate) use talk::*;
mod connectors;
pub(crate) use connectors::*;
mod intake;
pub(crate) use intake::*;
mod loops;
pub(crate) use loops::*;
mod secrets;
pub(crate) use secrets::*;
mod documents;
pub(crate) use documents::*;
mod decide;
pub(crate) use decide::*;
mod agenda;
pub(crate) use agenda::*;
mod defs;
pub(crate) use defs::*;
mod work;
pub(crate) use work::*;
mod autonomy;
pub(crate) use autonomy::*;
mod matters;
pub(crate) use matters::*;
mod messages;
pub(crate) use messages::*;
mod launch;
pub(crate) use launch::*;
mod records;
pub(crate) use records::*;
mod knowledge;
pub(crate) use knowledge::*;
mod setup;
pub(crate) use setup::*;
mod handover;
pub(crate) use handover::*;
