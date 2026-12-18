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

/// Definitions can contain ordered arrays, repeated tables and multiline strings.
/// Compare raw lines by position. When the length changes, omit only the common
/// prefix and suffix around the edit.
pub fn definition_changes(before: &str, after: &str) -> Vec<String> {
    let old: Vec<_> = before.split_terminator('\n').collect();
    let new: Vec<_> = after.split_terminator('\n').collect();
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let mut out = Vec::new();
    for (sign, lines, other) in [("-", &old, &new), ("+", &new, &old)] {
        for (i, line) in lines.iter().enumerate().take(lines.len() - end).skip(start) {
            if lines.len() != other.len() || line != &other[i] {
                out.push(format!("{sign} {}: {line}", i + 1));
            }
        }
    }
    out
}

#[test]
fn a_definition_shows_reordering_and_hash_lines_in_multiline_values() {
    let changes = definition_changes("a = [\n1,\n2,\n]\n", "a = [\n2,\n1,\n]\n");
    assert_eq!(changes, ["- 2: 1,", "- 3: 2,", "+ 2: 2,", "+ 3: 1,"]);
    assert_eq!(definition_changes("x = \"\"\"\n# old\n\"\"\"", "x = \"\"\"\n# new\n\"\"\""), ["- 2: # old", "+ 2: # new"]);
}
