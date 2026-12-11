//! The built-in capturers, recorders and speakers of the device seam (`cpt device`,
//! `devices.toml`): which program takes a picture of the screen or a window, records a
//! microphone, takes a camera's photo or reads text aloud on each system, and its
//! arguments. The seam asks for a tool-neutral request (the whole screen or a window, the
//! output file; a device, its input, seconds; the file to read aloud); this module says
//! how. No I/O: cpt runs the command, after its own checks.

/// A built-in way to capture, record or play one device on one system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorder {
    pub id: String,
    /// microphone, camera.
    pub device: String,
    /// darwin, linux, win32.
    pub os: String,
    /// The programs it needs on PATH.
    pub needs: Vec<String>,
    /// The file it writes (wav, jpg).
    pub ext: String,
    /// What the person grants first, said to them when the recording fails.
    pub grant: Option<String>,
    /// Set in the environment for it to work (the display session it needs).
    pub when_env: Option<String>,
    /// Higher is chosen first among those that can run.
    pub priority: i32,
}

const MAC_MIC: &str = "System Settings > Privacy & Security > Microphone: the terminal (or app) that runs cpt";
const MAC_CAM: &str = "System Settings > Privacy & Security > Camera: the terminal (or app) that runs cpt";
const WIN_DEVICE: &str = "the source's input: the device's name, as ffmpeg -list_devices true -f dshow -i dummy shows it";

/// The built-in recorders, in the order the seam lists them.
pub fn recorders() -> Vec<Recorder> {
    let r = |id: &str, device: &str, os: &str, ext: &str, grant: Option<&str>| Recorder {
        id: id.into(),
        device: device.into(),
        os: os.into(),
        needs: vec!["ffmpeg".into()],
        ext: ext.into(),
        grant: grant.map(str::to_owned),
        when_env: None,
        priority: 10,
    };
    vec![
        r("ffmpeg-avfoundation", "microphone", "darwin", "wav", Some(MAC_MIC)),
        r("ffmpeg-avfoundation", "camera", "darwin", "jpg", Some(MAC_CAM)),
        r("ffmpeg-alsa", "microphone", "linux", "wav", None),
        r("ffmpeg-v4l2", "camera", "linux", "jpg", None),
        r("ffmpeg-dshow", "microphone", "win32", "wav", Some(WIN_DEVICE)),
        r("ffmpeg-dshow", "camera", "win32", "jpg", Some(WIN_DEVICE)),
    ]
}

/// The built-in speakers, in the order the seam lists them.
pub fn speakers() -> Vec<Recorder> {
    let r = |id: &str, os: &str, program: &str| Recorder {
        id: id.into(),
        device: "speaker".into(),
        os: os.into(),
        needs: vec![program.into()],
        ext: String::new(),
        grant: None,
        when_env: None,
        priority: 10,
    };
    vec![r("macos-say", "darwin", "say"), r("espeak-ng", "linux", "espeak-ng"), r("windows-sapi", "win32", "powershell")]
}

const MAC_SCREEN: &str = "System Settings > Privacy & Security > Screen Recording: the terminal (or app) that runs cpt";
const MAC_WINDOW: &str = "System Settings > Privacy & Security > Screen Recording and Accessibility: the terminal (or app) that runs cpt";

/// The built-in capturers of the screen and the front window, in the order the seam lists
/// them. On Wayland, grim comes before X11's import.
pub fn capturers() -> Vec<Recorder> {
    let r = |id: &str, device: &str, os: &str, needs: &[&str], grant: Option<&str>, when_env: Option<&str>, priority: i32| Recorder {
        id: id.into(),
        device: device.into(),
        os: os.into(),
        needs: needs.iter().map(|s| s.to_string()).collect(),
        ext: "png".into(),
        grant: grant.map(str::to_owned),
        when_env: when_env.map(str::to_owned),
        priority,
    };
    vec![
        r("macos-screencapture", "screen", "darwin", &["screencapture"], Some(MAC_SCREEN), None, 10),
        r("macos-window", "window", "darwin", &["screencapture", "osascript"], Some(MAC_WINDOW), None, 10),
        r("x11-import", "screen", "linux", &["import"], None, Some("DISPLAY"), 10),
        r("x11-window", "window", "linux", &["import", "xdotool", "xprop"], None, Some("DISPLAY"), 10),
        r("wayland-grim", "screen", "linux", &["grim"], None, Some("WAYLAND_DISPLAY"), 20),
        r("windows-gdi", "screen", "win32", &["powershell"], None, None, 10),
        r("windows-window", "window", "win32", &["powershell"], None, None, 10),
    ]
}

/// What a capturer is asked to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shot<'a> {
    /// The whole screen.
    Screen,
    /// The front window, by its place on the screen (x, y, width, height) or its id, as
    /// the capturer's [`window_probe`] printed them.
    Window { bounds: Option<(i64, i64, i64, i64)>, id: Option<&'a str> },
}

/// The command with which the capturer `capturer` writes a PNG of `shot` to `out`.
pub fn capture_argv(capturer: &str, shot: &Shot, out: &str) -> Result<Vec<String>, String> {
    let o = out.to_owned();
    match (capturer, shot) {
        // -x: no sound. The region of the front window: what is on top there is that window.
        ("macos-screencapture" | "macos-window", Shot::Screen) => Ok(vec!["screencapture".into(), "-x".into(), "-t".into(), "png".into(), o]),
        ("macos-screencapture" | "macos-window", Shot::Window { bounds: Some((x, y, w, h)), .. }) => {
            Ok(vec!["screencapture".into(), "-x".into(), "-t".into(), "png".into(), format!("-R{x},{y},{w},{h}"), o])
        }
        ("x11-import" | "x11-window", Shot::Screen) => Ok(vec!["import".into(), "-window".into(), "root".into(), o]),
        ("x11-import" | "x11-window", Shot::Window { id: Some(id), .. }) => Ok(vec!["import".into(), "-window".into(), (*id).to_owned(), o]),
        ("wayland-grim", Shot::Screen) => Ok(vec!["grim".into(), o]),
        ("wayland-grim", _) => Err("grim captures the whole screen".into()),
        ("windows-gdi" | "windows-window", Shot::Screen) => powershell(&format!(
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[System.Windows.Forms.SystemInformation]::VirtualScreen; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; $g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen($b.Left,$b.Top,0,0,$i.Size); $i.Save('{}',[System.Drawing.Imaging.ImageFormat]::Png)",
            powershell_quoted(&o)?
        )),
        // The window's place on the screen, as the probe (in the same DPI awareness) gave it.
        ("windows-window", Shot::Window { bounds: Some((x, y, w, h)), .. }) => powershell(&format!(
            "{WIN_DPI} Add-Type -AssemblyName System.Drawing; $i=New-Object System.Drawing.Bitmap {w},{h}; $g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen({x},{y},0,0,$i.Size); $i.Save('{}',[System.Drawing.Imaging.ImageFormat]::Png)",
            powershell_quoted(&o)?
        )),
        ("macos-screencapture" | "macos-window" | "x11-import" | "x11-window" | "windows-gdi" | "windows-window", _) => Err("this window cannot be captured here".into()),
        _ => Err("cpt does not know how to capture this system's screen".into()),
    }
}

/// The command with which the capturer `capturer` prints the front window: one line,
/// `app<TAB>title<TAB>place`, the place being `x,y,w,h` or a window id.
pub fn window_probe(capturer: &str) -> Result<Vec<String>, String> {
    match capturer {
        "macos-screencapture" | "macos-window" => Ok(vec![
            "osascript".into(),
            "-e".into(),
            concat!(
                "tell application \"System Events\"\n",
                "set p to first application process whose frontmost is true\n",
                "set w to front window of p\n",
                "set {x, y} to position of w\n",
                "set {ww, hh} to size of w\n",
                "return (name of p) & tab & (name of w) & tab & x & \",\" & y & \",\" & ww & \",\" & hh\n",
                "end tell"
            )
            .into(),
        ]),
        "x11-import" | "x11-window" => Ok(vec![
            "sh".into(),
            "-c".into(),
            // The class of WM_CLASS through xprop: xdotool before 3.2021 (Ubuntu 24.04's) has
            // no getwindowclassname.
            r#"id=$(xdotool getactivewindow) && c=$(xprop -id "$id" -notype -f WM_CLASS 8s ' $1\n' WM_CLASS | sed -n 's/^WM_CLASS "\(.*\)"$/\1/p') && [ -n "$c" ] && printf '%s\t%s\t%s\n' "$c" "$(xdotool getwindowname "$id")" "$id""#.into(),
        ]),
        "wayland-grim" => Err("grim captures the whole screen".into()),
        "windows-window" => powershell(WIN_PROBE),
        "windows-gdi" => Err("windows-gdi captures the whole screen (windows-window takes the front window)".into()),
        _ => Err("cpt does not know how to see this system's windows".into()),
    }
}

/// Windows: the coordinates of this process are the screen's pixels (not scaled).
const WIN_DPI: &str = "Add-Type -Name Dpi -Namespace Cpt -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool SetProcessDPIAware();'; [void][Cpt.Dpi]::SetProcessDPIAware();";

/// Windows: the window in front, as `process<TAB>title<TAB>x,y,w,h` in UTF-8 (a tab in its
/// title is written as a space).
const WIN_PROBE: &str = concat!(
    "[Console]::OutputEncoding=[Text.Encoding]::UTF8; ",
    "Add-Type -TypeDefinition 'using System;using System.Text;using System.Runtime.InteropServices;",
    "public static class CptFront{",
    "[DllImport(\"user32.dll\")]public static extern bool SetProcessDPIAware();",
    "[DllImport(\"user32.dll\")]public static extern IntPtr GetForegroundWindow();",
    "[DllImport(\"user32.dll\",CharSet=CharSet.Unicode)]public static extern int GetWindowText(IntPtr h,StringBuilder s,int n);",
    "[DllImport(\"user32.dll\")]public static extern bool GetWindowRect(IntPtr h,out Rect r);",
    "[DllImport(\"user32.dll\")]public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);",
    "public struct Rect{public int L,T,R,B;}}'; ",
    "[void][CptFront]::SetProcessDPIAware(); $h=[CptFront]::GetForegroundWindow(); ",
    "$s=New-Object System.Text.StringBuilder 1024; [void][CptFront]::GetWindowText($h,$s,1024); ",
    "$r=New-Object CptFront+Rect; [void][CptFront]::GetWindowRect($h,[ref]$r); ",
    "$p=[uint32]0; [void][CptFront]::GetWindowThreadProcessId($h,[ref]$p); $n=(Get-Process -Id $p).ProcessName; ",
    "$t=$s.ToString() -replace \"`t\",' '; ",
    "[Console]::Out.Write(\"$n`t$t`t$($r.L),$($r.T),$($r.R-$r.L),$($r.B-$r.T)`n\")"
);

fn powershell(script: &str) -> Result<Vec<String>, String> {
    Ok(vec!["powershell".into(), "-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), script.to_owned()])
}

/// `path`, to put between single quotes in a PowerShell script: refused when it holds one
/// of the quotes PowerShell ends such a string at (' and the typographic ones).
fn powershell_quoted(path: &str) -> Result<&str, String> {
    if path.contains(['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}']) {
        return Err(format!("{path}: a path with a single quote (' or \u{2018} \u{2019} \u{201A} \u{201B}) cannot be given to PowerShell here"));
    }
    Ok(path)
}

/// The command that reads the text in `file` aloud on the system `os`.
pub fn speak_argv(os: &str, file: &str) -> Result<Vec<String>, String> {
    let f = file.to_owned();
    match os {
        "darwin" => Ok(vec!["say".into(), "-f".into(), f]),
        "linux" => Ok(vec!["espeak-ng".into(), "-f".into(), f]),
        // PowerShell ends a '...' string at any single quote, the typographic ones too.
        "win32" => powershell(&format!(
            "Add-Type -AssemblyName System.Speech; (New-Object System.Speech.Synthesis.SpeechSynthesizer).Speak([IO.File]::ReadAllText('{}'))",
            powershell_quoted(&f)?
        )),
        _ => Err("cpt does not know how this system speaks".into()),
    }
}

/// The command that records `seconds` (1 to 60) of a microphone (WAV) or one photo of a
/// camera (JPEG) to `out`, on the system `os`. `input`: which one, as the system names it
/// (the seam has checked it is a plain name).
pub fn record_argv(os: &str, device: &str, input: Option<&str>, seconds: u32, out: &str) -> Result<Vec<String>, String> {
    let (format, source) = match (os, device) {
        ("darwin", "microphone") => ("avfoundation", format!(":{}", input.unwrap_or("0"))),
        ("darwin", "camera") => ("avfoundation", input.unwrap_or("0").to_owned()),
        ("linux", "microphone") => ("alsa", input.unwrap_or("default").to_owned()),
        ("linux", "camera") => ("v4l2", input.unwrap_or("/dev/video0").to_owned()),
        ("win32", "microphone") => ("dshow", format!("audio={}", input.ok_or("on Windows the source names its microphone: input = \"<name>\"")?)),
        ("win32", "camera") => ("dshow", format!("video={}", input.ok_or("on Windows the source names its camera: input = \"<name>\"")?)),
        ("darwin" | "linux" | "win32", d) => return Err(format!("cpt does not record '{d}'")),
        _ => return Err("cpt does not know this system's devices".into()),
    };
    let mut a: Vec<String> = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin", "-f", format].iter().map(|s| s.to_string()).collect();
    if device == "camera" && os == "darwin" {
        a.extend(["-framerate".into(), "30".into()]);
    }
    a.extend(["-i".into(), source]);
    if device == "microphone" {
        a.extend(["-t".into(), seconds.clamp(1, 60).to_string()]);
    } else {
        a.extend(["-frames:v".into(), "1".into()]);
    }
    a.extend(["-y".into(), out.to_owned()]);
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::speak_argv;
    use super::{capture_argv, capturers, window_probe, Shot};

    #[test]
    fn each_capturer_builds_its_own_command_for_the_screen_and_the_front_window() {
        let window = Shot::Window { bounds: Some((-20, 25, 1440, 900)), id: None };
        assert_eq!(capture_argv("macos-window", &window, "/tmp/c.png").unwrap(), vec!["screencapture", "-x", "-t", "png", "-R-20,25,1440,900", "/tmp/c.png"]);
        let x = Shot::Window { bounds: None, id: Some("41943047") };
        assert_eq!(capture_argv("x11-window", &x, "/tmp/c.png").unwrap(), vec!["import", "-window", "41943047", "/tmp/c.png"]);
        assert_eq!(capture_argv("x11-import", &Shot::Screen, "/tmp/c.png").unwrap(), vec!["import", "-window", "root", "/tmp/c.png"]);
        assert_eq!(capture_argv("wayland-grim", &Shot::Screen, "/tmp/c.png").unwrap(), vec!["grim", "/tmp/c.png"]);
        assert!(capture_argv("wayland-grim", &x, "/tmp/c.png").unwrap_err().contains("whole screen"));
        assert!(capture_argv("windows-gdi", &Shot::Screen, "/tmp/c.png").unwrap()[4].contains("CopyFromScreen"));
        assert!(capture_argv("windows-gdi", &Shot::Screen, "C:/it's.png").is_err());
        assert!(capture_argv("windows-gdi", &window, "/tmp/c.png").unwrap_err().contains("cannot be captured here"));
        let region = capture_argv("windows-window", &window, "C:/t/c.png").unwrap();
        assert!(
            region[4].contains("SetProcessDPIAware")
                && region[4].contains("Bitmap 1440,900")
                && region[4].contains("CopyFromScreen(-20,25,0,0")
                && region[4].contains("Save('C:/t/c.png'"),
            "{region:?}"
        );
        assert!(
            capture_argv("windows-window", &window, "C:/t/it\u{2019}s.png").is_err()
                && capture_argv("windows-gdi", &Shot::Screen, "C:/t/it\u{2018}s.png").is_err()
        );
        assert!(capture_argv("windows-window", &x, "/tmp/c.png").unwrap_err().contains("cannot be captured here"));
        let probe = window_probe("windows-window").unwrap();
        assert_eq!(probe[..4], ["powershell", "-NoProfile", "-NonInteractive", "-Command"]);
        assert!(probe[4].contains("GetForegroundWindow") && probe[4].contains("UTF8"));
        assert!(capture_argv("macos-window", &x, "/tmp/c.png").unwrap_err().contains("cannot be captured here"));
        assert!(window_probe("windows-gdi").is_err() && window_probe("plan9").is_err() && window_probe("wayland-grim").is_err());
        assert_eq!(window_probe("macos-window").unwrap()[0], "osascript");
        assert_eq!(window_probe("x11-window").unwrap()[0], "sh");
        for c in capturers() {
            assert!(capture_argv(&c.id, &Shot::Screen, "/tmp/c.png").is_ok(), "{}", c.id);
        }
    }

    #[test]
    fn a_path_with_any_quote_powershell_ends_a_string_at_is_refused_on_windows() {
        for q in ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'] {
            let f = format!("C:\\t\\a{q});calc;('.txt");
            assert!(speak_argv("win32", &f).is_err(), "{q:?}");
        }
        assert!(speak_argv("win32", "C:\\t\\plain.txt").unwrap()[4].contains("'C:\\t\\plain.txt'"));
    }
}
