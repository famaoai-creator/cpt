//! Launch recipes for the compatibility proof solvers.

use std::ffi::OsString;

pub struct Solver {
    pub command: OsString,
    pub args: &'static [&'static str],
    pub start_hint: &'static str,
    pub error_hint: Option<&'static str>,
}

pub fn builtin(name: &str) -> Option<Solver> {
    match name {
        "cvc5" => Some(Solver {
            command: std::env::var("CVC5").map_or_else(|_| "cvc5".into(), OsString::from),
            args: &["--lang", "smt", "--tlimit=60000"],
            start_hint: " (CVC5 or PATH)",
            error_hint: None,
        }),
        "z3" => Some(Solver {
            command: "z3".into(),
            args: &["-in", "-smt2"],
            start_hint: "",
            error_hint: Some("z3 does not take what cpt's analysis writes for some policies: install cvc5 and set CVC5 to its path, or CPT_SMT=cvc5"),
        }),
        _ => None,
    }
}

pub fn default_name() -> &'static str {
    let cvc5_on_path = std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|d| d.join("cvc5").is_file()));
    if std::env::var_os("CVC5").is_some() || cvc5_on_path {
        "cvc5"
    } else {
        "z3"
    }
}
