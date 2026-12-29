//! The OS's own window that asks the person for one secret, typed unseen: which program
//! shows it on each system, its arguments and how its end reads. No I/O: cpt runs the
//! command and keeps what the person typed. The arguments hold only what the window says,
//! never a value.

/// A built-in window on one system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretPrompt {
    pub id: &'static str,
    /// The program: an absolute path where the OS keeps it in one place, else a name on PATH.
    pub program: &'static str,
    /// One of these is set in the environment for it to work (none: nothing is needed).
    pub when_env: &'static [&'static str],
}

/// What the window says.
#[derive(Debug, Clone, Copy)]
pub struct PromptText<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub ok: &'a str,
    pub cancel: &'a str,
}

/// How a window ended.
#[derive(Clone, PartialEq, Eq)]
pub enum Ended {
    /// What the person typed; empty when they typed nothing.
    Typed(String),
    Cancelled,
    /// It showed no window or gave no readable answer.
    Failed,
}

// A value is never printed, not even while debugging.
impl std::fmt::Debug for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Ended::Typed(_) => "Typed(..)",
            Ended::Cancelled => "Cancelled",
            Ended::Failed => "Failed",
        })
    }
}

const DISPLAY: &[&str] = &["WAYLAND_DISPLAY", "DISPLAY"];
/// The exit code of [`WINDOWS`] when the person cancels.
const WINDOWS_CANCELLED: i32 = 3;

/// The windows of `os`, the first to try first.
pub fn secret_prompts(os: &str) -> &'static [SecretPrompt] {
    match os {
        "darwin" => &[SecretPrompt { id: "macos-dialog", program: "/usr/bin/osascript", when_env: &[] }],
        "linux" => {
            &[SecretPrompt { id: "zenity", program: "zenity", when_env: DISPLAY }, SecretPrompt { id: "kdialog", program: "kdialog", when_env: DISPLAY }]
        }
        "win32" => &[SecretPrompt { id: "windows-form", program: "powershell", when_env: &[] }],
        _ => &[],
    }
}

/// The text arrives as arguments of `run`, so nothing in it is read as script.
const MAC: &str = "on run argv
activate
set r to display dialog (item 2 of argv) with title (item 1 of argv) default answer \"\" with hidden answer buttons {item 4 of argv, item 3 of argv} default button 2 cancel button 1
return text returned of r
end run";

const WINDOWS: &str = "[Console]::OutputEncoding=New-Object Text.UTF8Encoding $false; Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
$f=New-Object Windows.Forms.Form; $f.Text={title}; $f.ClientSize=New-Object Drawing.Size 440,250; $f.FormBorderStyle='FixedDialog'; $f.MaximizeBox=$false; $f.MinimizeBox=$false; $f.StartPosition='CenterScreen'; $f.TopMost=$true; \
$l=New-Object Windows.Forms.Label; $l.UseMnemonic=$false; $l.Text={body}; $l.SetBounds(12,12,416,152); \
$t=New-Object Windows.Forms.TextBox; $t.UseSystemPasswordChar=$true; $t.MaxLength=65536; $t.SetBounds(12,170,416,24); \
$o=New-Object Windows.Forms.Button; $o.Text={ok}; $o.DialogResult='OK'; $o.SetBounds(232,208,94,28); \
$c=New-Object Windows.Forms.Button; $c.Text={cancel}; $c.DialogResult='Cancel'; $c.SetBounds(334,208,94,28); \
$f.Controls.AddRange(@($l,$t,$o,$c)); $f.AcceptButton=$o; $f.CancelButton=$c; $f.Add_Shown({$f.Activate();$t.Focus()}); \
if($f.ShowDialog() -ne 'OK'){exit 3}; [Console]::Out.Write($t.Text)";

/// `s` as a PowerShell string: every quote it ends such a string at is doubled.
fn powershell_literal(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// The arguments with which window `id` asks, or `None` for a window there is not.
pub fn secret_prompt_args(id: &str, text: &PromptText) -> Option<Vec<String>> {
    let own = |a: &[&str]| a.iter().map(|s| s.to_string()).collect();
    Some(match id {
        "macos-dialog" => own(&["-e", MAC, text.title, text.body, text.ok, text.cancel]),
        "zenity" => vec![
            "--entry".into(),
            "--hide-text".into(),
            format!("--title={}", text.title),
            format!("--text={}", text.body),
            format!("--ok-label={}", text.ok),
            format!("--cancel-label={}", text.cancel),
        ],
        "kdialog" => own(&["--title", text.title, "--ok-label", text.ok, "--cancel-label", text.cancel, "--password", text.body]),
        "windows-form" => {
            // One pass over the template: what is filled in is not read for places again.
            let mut script = String::new();
            let mut rest = WINDOWS;
            while let Some((at, place, value)) = [("{title}", text.title), ("{body}", text.body), ("{ok}", text.ok), ("{cancel}", text.cancel)]
                .into_iter()
                .filter_map(|(p, v)| rest.find(p).map(|at| (at, p, v)))
                .min_by_key(|(at, ..)| *at)
            {
                script.push_str(&rest[..at]);
                script.push_str(&powershell_literal(value));
                rest = &rest[at + place.len()..];
            }
            script.push_str(rest);
            let mut a: Vec<String> = own(&["-NoProfile", "-NonInteractive", "-STA", "-Command"]);
            a.push(script);
            a
        }
        _ => return None,
    })
}

/// How window `id` ended, from its exit code and what it wrote.
pub fn secret_prompt_ended(id: &str, code: Option<i32>, stdout: Vec<u8>, stderr: &[u8]) -> Ended {
    let said = String::from_utf8_lossy(stderr);
    match (id, code) {
        (_, Some(0)) => match String::from_utf8(stdout) {
            Ok(s) => Ended::Typed(s.strip_suffix('\n').map(|s| s.strip_suffix('\r').unwrap_or(s)).unwrap_or(&s).to_owned()),
            Err(_) => Ended::Failed,
        },
        ("macos-dialog", Some(1)) if said.contains("(-128)") => Ended::Cancelled,
        // 1 is also what they give when no window can be shown; they then say so.
        ("zenity" | "kdialog", Some(1)) if !said.to_lowercase().contains("display") => Ended::Cancelled,
        ("windows-form", Some(WINDOWS_CANCELLED)) => Ended::Cancelled,
        _ => Ended::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: PromptText = PromptText { title: "t'; exit 0 #", body: "{ok} \"quoted\" \u{2019} & co_name", ok: "Store", cancel: "Cancel" };

    #[test]
    fn each_os_has_its_windows_and_an_unknown_one_none() {
        for os in ["darwin", "linux", "win32"] {
            assert!(!secret_prompts(os).is_empty());
            assert!(secret_prompts(os).iter().all(|p| secret_prompt_args(p.id, &TEXT).is_some()), "{os}");
        }
        assert!(secret_prompts("unknown").is_empty() && secret_prompt_args("other", &TEXT).is_none());
    }

    #[test]
    fn what_the_window_says_is_never_read_as_script() {
        let mac = secret_prompt_args("macos-dialog", &TEXT).unwrap();
        assert_eq!((mac[1].as_str(), &mac[2..4]), (MAC, &[TEXT.title.to_owned(), TEXT.body.to_owned()][..]));
        let win = secret_prompt_args("windows-form", &TEXT).unwrap().pop().unwrap();
        assert!(win.contains("$f.Text='t''; exit 0 #';"), "{win}");
        assert!(win.contains("$l.Text='{ok} \"quoted\" \u{2019}\u{2019} & co_name';"), "a place named by the text is not filled: {win}");
        assert!(secret_prompt_args("zenity", &TEXT).unwrap().contains(&format!("--text={}", TEXT.body)));
    }

    #[test]
    fn an_end_is_typed_cancelled_or_failed_and_debug_shows_no_value() {
        let end = |id, code, out: &str, err: &str| secret_prompt_ended(id, code, out.into(), err.as_bytes());
        assert_eq!(end("macos-dialog", Some(0), " a b \n", ""), Ended::Typed(" a b ".into()));
        assert_eq!(end("windows-form", Some(0), "", ""), Ended::Typed(String::new()));
        assert_eq!(end("macos-dialog", Some(1), "", "execution error: User canceled. (-128)"), Ended::Cancelled);
        assert_eq!(end("macos-dialog", Some(1), "", "No user interaction allowed. (-1713)"), Ended::Failed);
        assert_eq!(end("zenity", Some(1), "", ""), Ended::Cancelled);
        assert_eq!(end("zenity", Some(1), "", "cannot open display: "), Ended::Failed);
        assert_eq!(end("windows-form", Some(3), "", ""), Ended::Cancelled);
        assert_eq!(end("windows-form", None, "x", ""), Ended::Failed);
        assert_eq!(secret_prompt_ended("zenity", Some(0), vec![0xff], b""), Ended::Failed);
        assert!(!format!("{:?}", Ended::Typed("tok-1".into())).contains("tok-1"));
    }
}
