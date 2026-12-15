//! Native terminal launchers and their matching shell syntax.
use crate::extension::Extensions;
use std::process::Command;

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub(super) fn render(dir: &str, exe: &str, argv: &[String], windows: bool) -> Result<String, String> {
    if [dir, exe].iter().any(|v| v.chars().any(char::is_control)) {
        return Err("terminal paths may not contain control characters".into());
    }
    if windows {
        // PowerShell treats typographic single quotes as delimiters too.
        let literal = |s: &str| {
            format!("'{}'", s.chars().flat_map(|c| std::iter::repeat_n(c, if matches!(c, '\'' | '‘' | '’' | '‚' | '‛') { 2 } else { 1 })).collect::<String>())
        };
        let mut line = format!("Set-Location -LiteralPath {} -ErrorAction Stop", literal(dir));
        if !argv.is_empty() {
            line.push_str(&format!("; & {}", literal(exe)));
            for arg in argv {
                line.push(' ');
                line.push_str(&literal(arg));
            }
        }
        return Ok(line);
    }
    let mut line = format!("cd {}", quote(dir));
    if !argv.is_empty() {
        line.push_str(" && ");
        line.push_str(&quote(exe));
        for a in argv {
            line.push(' ');
            line.push_str(&quote(a));
        }
    }
    Ok(line)
}

/// Open a terminal that runs `line` (the person's own terminal program, or the OS's).
pub(super) fn open_terminal(ext: &Extensions, line: &str) -> Result<(), String> {
    if std::env::var_os("CPT_CONSOLE_TERMINAL_DRYRUN").is_some() {
        return Ok(());
    }
    let mut cmd = if let Some(t) = &ext.terminal {
        let mut c = Command::new(&t.command[0]);
        c.args(t.command[1..].iter().map(|a| a.replace("{script}", line)));
        c
    } else if cfg!(target_os = "macos") {
        let esc = line.replace('\\', "\\\\").replace('"', "\\\"");
        let mut c = Command::new("/usr/bin/osascript");
        c.args(["-e", "tell application \"Terminal\" to activate", "-e", &format!("tell application \"Terminal\" to do script \"{esc}\"")]);
        c
    } else if cfg!(windows) {
        let mut c = Command::new("powershell.exe");
        c.args(["-NoLogo", "-NoProfile", "-NoExit", "-Command", line]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_CONSOLE: u32 = 0x10;
            c.creation_flags(CREATE_NEW_CONSOLE);
        }
        c
    } else {
        let term = std::env::var("TERMINAL").unwrap_or_else(|_| "x-terminal-emulator".into());
        let mut c = Command::new(term);
        c.args(["-e", "sh", "-c", &format!("{line}; exec \"${{SHELL:-sh}}\"")]);
        c
    };
    cmd.spawn().map(|_| ()).map_err(|e| format!("the terminal could not be opened ({e}); run it yourself: {line}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn powershell_paths_are_literal_and_the_drive_can_change() {
        let line = render(r"D:\company's [box]", r"C:\app bin\cpt.exe", &["work".into(), "review".into(), "w1".into()], true).unwrap();
        assert_eq!(line, r"Set-Location -LiteralPath 'D:\company''s [box]' -ErrorAction Stop; & 'C:\app bin\cpt.exe' 'work' 'review' 'w1'");
        assert!(!render("d", "e", &[], true).unwrap().contains("& "));
        assert!(render("a\nb", "e", &[], false).is_err());
    }
}
