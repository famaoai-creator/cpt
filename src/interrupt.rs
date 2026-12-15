//! The one way cpt stops on a signal, for the commands that wait on programs they started
//! and must stop them: `cpt ask` (its agent), `cpt loop run` (its loop's program) and
//! `cpt-eval` (the `cpt` it runs), and the video recording of `cpt capture-camera` and
//! `cpt capture-window` (src/capture.rs, where a signal is an ordinary stop: the frames
//! taken are kept; the audio recording does not listen yet). Only they [`listen`]; a
//! command that execs (`cpt run`, `cpt __with-secrets`) never does, so the program it
//! becomes gets the signal as it is.
//! and must stop them: `cpt ask` (its agent), `cpt talk`
//! and must stop them: `cpt ask` (its agent, and the talk peers its run started), `cpt talk`
//! (its members, all at once), `cpt loop run` (its loop's program) and `cpt-eval` (the `cpt`
//! it runs). Only they [`listen`]; a command that execs (`cpt run`,
//! `cpt __with-secrets`) never does, so the program it becomes gets the signal as it is.
//!
//! The first SIGINT, SIGTERM or SIGHUP (Ctrl-C, or the console closing, on Windows) sets the
//! time by which the children must be stopped: [`by`]. The handler does nothing else and
//! never touches a process. The places that wait read [`by`] themselves and end their wait
//! (`stdio_rpc::Lines::next`, `runtime::run_bounded`, `platform::wait_until`); what they
//! started is then asked to end (its input closed, SIGTERM to its group) and killed at
//! [`by`] at the latest (`platform::end`); the command records its end and exits 130. A
//! second signal exits 130 at once, whatever is left.
//!
//! What it cannot do: SIGKILL is never seen. Where any of the three is not at its default
//! when cpt starts (under `nohup`, SIGHUP is ignored; started with `&` in a script, SIGINT
//! is), the handler is set for none of them and cpt stops on a signal as it did before. The handler cannot tell which signal came: the exit is 130 for
//! each.

use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant};

/// How long, from the first signal, what cpt started has to end once asked before it is
/// killed. With the wait for its group to be gone and the recording of the end, `cpt ask`
/// ends well within [`crate::runtime::STOP_GRACE`], the time a `cpt` it runs in turn is given.
pub const INTERRUPT_GRACE: Duration = Duration::from_secs(2);

/// The time by which the children must be stopped: set once, by the first signal.
static BY: OnceLock<Instant> = OnceLock::new();

/// The time by which what cpt started must be stopped, once a signal came; `None` before.
pub fn by() -> Option<Instant> {
    BY.get().copied()
}

/// Take SIGINT, SIGTERM and SIGHUP from now on (once; later calls do nothing). The first sets
/// [`by`]; the second exits 130. A signal already set away from its default (`nohup`) keeps
/// the handler from being set, and cpt stops on a signal as before.
pub fn listen() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = ctrlc::try_set_handler(|| {
            if BY.set(Instant::now() + INTERRUPT_GRACE).is_err() {
                std::process::exit(130);
            }
        });
    });
}
