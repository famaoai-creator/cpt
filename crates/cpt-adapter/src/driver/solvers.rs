//! Launch recipes for the compatibility proof solvers.

use std::ffi::OsString;

pub struct Solver {
    pub command: OsString,
    pub args: &'static [&'static str],
    pub start_hint: &'static str,
    pub error_hint: Option<&'static str>,
    /// It has no time limit of its own, so cpt bounds the whole proof (its deadline and its
    /// answers' size): cvc5 takes `--tlimit`, z3 nothing alike.
    pub bounded: bool,
}

pub const PROGRAM_VAR: &str = "CVC5";
pub fn builtin(name: &str, program: Option<OsString>) -> Option<Solver> {
    match name {
        "cvc5" => Some(Solver {
            command: program.unwrap_or_else(|| "cvc5".into()),
            args: &["--lang", "smt", "--tlimit=60000"],
            start_hint: " (CVC5 or PATH)",
            error_hint: None,
            bounded: false,
        }),
        "z3" => Some(Solver {
            command: "z3".into(),
            args: &["-in", "-smt2"],
            start_hint: "",
            error_hint: Some("z3 does not take what cpt's analysis writes for some policies: install cvc5 and set CVC5 to its path, or CPT_SMT=cvc5"),
            bounded: true,
        }),
        _ => None,
    }
}

/// cvc5 when `CVC5` is set or it is on PATH (`on_path`: the host's lookup), else z3.
pub fn default_name(configured: bool, on_path: &dyn Fn(&str) -> bool) -> &'static str {
    if configured || on_path("cvc5") {
        "cvc5"
    } else {
        "z3"
    }
}
