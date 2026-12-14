//! What a proposed change to a TOML setting file shows the person. Text only: the host
//! reads the files, checks the versions and applies what the person accepted.

/// The most lines a proposal may show the person: a larger change is split into proposals,
/// so that nothing is applied that the person did not see.
pub const MAX_SHOWN: usize = 40;

/// Each setting of a TOML text with the table it is in (`[role.writer] shell = false`), so
/// that a line moved or taken from one table is seen even when another table has the same.
fn settings(text: &str) -> Vec<String> {
    let mut table = String::new();
    let mut out = Vec::new();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if l.starts_with('[') {
            table = l.to_owned();
            out.push(l.to_owned());
        } else if table.is_empty() {
            out.push(l.to_owned());
        } else {
            out.push(format!("{table} {l}"));
        }
    }
    out
}

/// The settings a change takes away (`-`) and adds (`+`), each with its table: what the
/// person reads. Comments are not shown.
pub fn changes(before: &str, after: &str) -> Vec<String> {
    let old = settings(before);
    let new = settings(after);
    let mut out: Vec<String> = old.iter().filter(|l| !new.contains(l)).map(|l| format!("- {l}")).collect();
    out.extend(new.iter().filter(|l| !old.contains(l)).map(|l| format!("+ {l}")));
    out
}

/// Whether a change of `lines` lines is shown to the person in full ([`MAX_SHOWN`]).
pub fn shown_in_full(lines: usize) -> Result<(), String> {
    if lines > MAX_SHOWN {
        return Err(format!("the change is {lines} lines, more than the {MAX_SHOWN} the person is shown: propose it in smaller parts"));
    }
    Ok(())
}
