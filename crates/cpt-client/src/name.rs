//! The names cpt takes, in one place: cpt itself checks with these, and so does a program
//! built on it, so a name one accepts the other does too.
//!
//! The rules (see `docs/development-policy.md`, "名前の規則"):
//!
//! * A size is the one every system a name reaches accepts: a file name of any OS, a DNS
//!   label, a database identifier (63).
//! * Lowercase only: the file systems of macOS and Windows, and the Windows credential
//!   store, do not tell `A` from `a`.
//! * No name is one Windows keeps for a device (`con`, `nul`, `com1`, ...).
//! * No control character anywhere, in a name or in a line of text: it would write to the
//!   terminal and the log that show it.

/// The longest [`ok`] name.
pub const NAME_MAX: usize = 63;
/// The longest [`id_ok`] id and [`reference_ok`] reference: with a suffix (`.json`,
/// `.lock`) and a prefix it is still a file name everywhere (255).
pub const ID_MAX: usize = 128;

/// [`ok`], in words, for an error.
pub const RULE: &str = "lowercase letters, digits, '-' and '_', a letter or digit first, at most 63, and not a Windows device name (con, nul, com1, ...)";

/// Whether `s` is a name Windows keeps for a device, in any case and with any extension.
fn windows_device(s: &str) -> bool {
    let stem = s.split('.').next().unwrap_or_default().to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.as_bytes()[3].is_ascii_digit())
}

/// A name a person gives a thing of cpt's (a compartment, a role, a connection, a secret,
/// a loop, a definition, an extension, ...): [`RULE`]. Such a name is safe as a file
/// name, a TOML key, a lock, an OS job and a database identifier.
pub fn ok(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= NAME_MAX
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
        && !windows_device(s)
}

/// Names joined by `.`, where one thing is named within another (a fact of a source,
/// `gh.checks`): each part as [`ok`] takes it, at most [`NAME_MAX`] in all.
pub fn dotted_ok(s: &str) -> bool {
    s.len() <= NAME_MAX && !windows_device(s) && s.split('.').all(ok)
}

/// [`ok`], or what to write instead: `<what> "<s>": use <RULE>`.
pub fn check(what: &str, s: &str) -> Result<(), String> {
    if ok(s) {
        Ok(())
    } else {
        Err(format!("{what} {s:?}: use {RULE}"))
    }
}

/// [`id_ok`], in words, for an error.
pub const ID_RULE: &str = "ASCII letters, digits, '-' and '_', at most 128, and not a Windows device name";
/// [`reference_ok`], in words, for an error.
pub const REFERENCE_RULE: &str = "ASCII letters, digits and '.', '_', ':', '/' or '-', at most 128";

/// An id a program made (a launch, a session, an event, a tool): letters of either case,
/// digits, `-` and `_`, at most [`ID_MAX`]. Safe in a path; not a name a person chooses.
pub fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= ID_MAX && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && !windows_device(s)
}

/// A reference to something outside cpt, as its owner writes it (a ticket, a task,
/// `org/repo:12`): letters, digits and `._:/-`, at most [`ID_MAX`]. Never used as a path.
pub fn reference_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= ID_MAX && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
}

/// [`id_ok`], or what to write instead: `<what> "<s>": use <ID_RULE>`.
pub fn id_check(what: &str, s: &str) -> Result<(), String> {
    if id_ok(s) {
        Ok(())
    } else {
        Err(format!("{what} {s:?}: use {ID_RULE}"))
    }
}

/// [`reference_ok`], or what to write instead: `<what> "<s>": use <REFERENCE_RULE>`.
pub fn reference_check(what: &str, s: &str) -> Result<(), String> {
    if reference_ok(s) {
        Ok(())
    } else {
        Err(format!("{what} {s:?}: use {REFERENCE_RULE}"))
    }
}

/// Whether `c` is a character no name or text carries: a control character, or a
/// Unicode line or paragraph separator (which ends a line where JSON lines are read).
pub fn control(c: char) -> bool {
    c.is_control() || c == '\u{2028}' || c == '\u{2029}'
}

/// A line of text a person or a program wrote (a title, an owner, a note): not empty
/// once trimmed, at most `max` characters, no [`control`] character.
pub fn line_ok(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.chars().count() <= max && !s.chars().any(control)
}

/// Whether `s` is text of several lines a person or a program wrote (a goal, a command to
/// run): not empty once trimmed, at most `max` bytes, and no [`control`] character but a
/// tab and the end of a line (a line feed, or a carriage return right before one).
pub fn text_check(what: &str, s: &str, max: usize) -> Result<(), String> {
    if s.trim().is_empty() {
        return Err(format!("{what} is empty"));
    }
    if s.len() > max {
        return Err(format!("{what} is {} bytes; at most {max}", s.len()));
    }
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        let line_end = c == '\n' || (c == '\r' && it.peek() == Some(&'\n'));
        if control(c) && c != '\t' && !line_end {
            return Err(format!("{what} has a control character (U+{:04X}); write it without", c as u32));
        }
    }
    Ok(())
}

/// `s` for a terminal: every [`control`] character but a line feed is written as its escape
/// (`\u{1b}`), so the terminal shows the text and obeys none of it.
pub fn shown(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if control(c) && c != '\n' {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// A word naming something defined elsewhere (a host, a connection of another system):
/// not empty, at most `max` bytes, no whitespace and no [`control`] character.
pub fn word_ok(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.chars().any(|c| c.is_whitespace() || control(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_takes_lines_and_tabs_and_no_other_control_character() {
        assert!(text_check("the goal", "one\n\ttwo\r\nthree", 100).is_ok());
        for bad in ["", "  \n", "a\u{1b}[2Kb", "a\rb", "a\u{2028}b", "a\u{7}"] {
            assert!(text_check("the goal", bad, 100).is_err(), "{bad:?}");
        }
        assert!(text_check("the goal", "abcd", 3).unwrap_err().contains("at most 3"));
        assert!(text_check("the goal", "a\u{1b}b", 9).unwrap_err().contains("U+001B"));
    }

    #[test]
    fn shown_text_obeys_no_escape() {
        assert_eq!(shown("ls\u{1b}[2K\rrm -rf x\nnext"), "ls\\u{1b}[2K\\u{d}rm -rf x\nnext");
        assert_eq!(shown("grep \"x\" 'y' 日本"), "grep \"x\" 'y' 日本");
    }

    #[test]
    fn a_name_is_lowercase_starts_with_a_letter_or_digit_and_fits_every_system() {
        for good in ["a", "company-b", "2026_terms", "slack-bot", &"a".repeat(63)] {
            assert!(ok(good), "{good}");
        }
        for bad in ["", "A", "Company", "-x", "_x", ".x", "a.b", "a b", "a/b", "../x", "é", "a\n", "a\u{1b}", &"a".repeat(64)] {
            assert!(!ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_name_windows_keeps_for_a_device_is_refused() {
        for bad in ["con", "nul", "prn", "aux", "com1", "lpt9"] {
            assert!(!ok(bad) && !id_ok(bad), "{bad}");
            assert!(!id_ok(&bad.to_uppercase()), "{bad}");
        }
        assert!(ok("console") && ok("com10") && ok("null") && ok("comx"));
    }

    #[test]
    fn a_dotted_name_is_names_joined_by_dots() {
        assert!(dotted_ok("gh.checks") && dotted_ok("staff") && dotted_ok("a.b.c"));
        for bad in ["", ".", "a.", ".a", "a..b", "gh.Checks", "a.-b", "con.x", "../x", &format!("{}.b", "a".repeat(62))] {
            assert!(!dotted_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn an_id_takes_both_cases_and_a_reference_takes_its_owners_punctuation() {
        assert!(id_ok("run-1733800000-4242") && id_ok("A_b-9") && id_ok(&"x".repeat(128)));
        assert!(!id_ok("") && !id_ok("a.b") && !id_ok("a/b") && !id_ok(&"x".repeat(129)));
        assert!(reference_ok("org/repo:12") && reference_ok("TASK-1.2"));
        assert!(!reference_ok("") && !reference_ok("a b") && !reference_ok("a#b") && !reference_ok(&"x".repeat(129)));
    }

    #[test]
    fn text_carries_no_control_character() {
        assert!(line_ok("経理 山田", 100) && !line_ok("  ", 100) && !line_ok("a\u{1b}[2J", 100) && !line_ok("a\nb", 100) && !line_ok("a\u{2028}b", 100));
        assert!(!line_ok("abc", 2));
        assert!(word_ok("github.com", 200) && !word_ok("a b", 200) && !word_ok("a\u{7}", 200) && !word_ok("", 200));
    }

    #[test]
    fn check_says_what_to_write() {
        assert!(check("loop", "Nightly").unwrap_err().contains("loop \"Nightly\": use lowercase letters"));
        assert!(check("loop", "nightly").is_ok());
        assert!(id_check("work id", "bad/id").unwrap_err().contains("work id \"bad/id\": use ASCII letters, digits, '-' and '_', at most 128"));
        assert!(id_check("work id", "w12").is_ok());
        assert!(reference_check("project reference", "bad ref")
            .unwrap_err()
            .contains("project reference \"bad ref\": use ASCII letters, digits and '.', '_', ':', '/' or '-', at most 128"));
        assert!(reference_check("project reference", "org/repo:12").is_ok());
    }
}
