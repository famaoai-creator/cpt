//! A proof solver bounded in time and in what it answers: what `cpt autonomy verify --prove`
//! runs a built-in solver as when the solver has no time limit of its own (z3).
//!
//! It speaks what symcc's own `LocalSolver` speaks (SMT-LIB on stdin, `sat`/`unsat`/`unknown`,
//! a model between `(` and `)` lines, `(error "…")`), and holds to:
//! * every answer is waited for until one deadline for the whole proof ([`DEADLINE`]): a
//!   solver still checking then is stopped, and the proof fails;
//! * a model is at most [`ANSWER_LIMIT`] bytes, a line at most
//!   [`crate::stdio_rpc::LINE_LIMIT`]: more, and the solver is stopped and the proof fails.
//!   One line at most is read ahead, so what waits in memory stays within the model and two
//!   lines, not a queue of long lines;
//! * its standard error goes nowhere: a solver that writes much there is never held by a
//!   full pipe nobody reads;
//! * what cpt writes goes through a thread of its own, so a solver that does not read holds
//!   only that thread, never the deadline;
//! * dropping it stops the solver ([`crate::platform::end`]).
//!
//! The solver stays in cpt's process group: `verify --prove` does not listen
//! ([`crate::interrupt`]), so a Ctrl-C reaches the solver as it reaches cpt.

use crate::stdio_rpc::{Failure, Reader};
use cedar_policy_symcc::solver::{Decision, DecisionWithModel, Solver, SolverError};
use std::io::Write;
use std::pin::Pin;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

/// The longest a whole proof waits on a solver with no time limit of its own.
pub const DEADLINE: Duration = Duration::from_secs(120);

/// The most bytes of one model the solver may answer with.
pub const ANSWER_LIMIT: usize = 16 << 20;

/// What cpt writes to the solver: kept until a flush, then handed to the writer thread.
struct Input {
    buf: Vec<u8>,
    to: Option<mpsc::Sender<Vec<u8>>>,
}

impl Input {
    fn hand_over(&mut self) -> std::io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let to = self.to.as_ref().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
        to.send(std::mem::take(&mut self.buf)).map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))
    }
}

impl tokio::io::AsyncWrite for Input {
    fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        self.get_mut().buf.extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(self.get_mut().hand_over())
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let me = self.get_mut();
        let r = me.hand_over();
        me.to = None;
        Poll::Ready(r)
    }
}

/// One solver process, bounded. See the module's notes.
pub struct Bounded {
    child: Child,
    input: Input,
    output: Reader,
    until: Instant,
    who: String,
    /// Why cpt stopped the solver (late, too long, interrupted): said in place of what symcc
    /// makes of the error it got, which would read as the solver's own.
    stopped: Arc<Mutex<Option<String>>>,
    /// The solver was stopped: no more is asked of it.
    over: bool,
}

impl Bounded {
    /// Start `cmd` as solver `who`, every answer due by `until`.
    pub fn start(mut cmd: Command, who: &str, until: Instant) -> std::io::Result<Bounded> {
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = crate::platform::end(&mut child, Instant::now());
            return Err(std::io::Error::other("the solver's stdio is not piped"));
        };
        let (to, queue) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for chunk in queue {
                if stdin.write_all(&chunk).and_then(|()| stdin.flush()).is_err() {
                    return;
                }
            }
        });
        Ok(Bounded {
            child,
            input: Input { buf: Vec::new(), to: Some(to) },
            output: Reader::new(stdout, 1),
            until,
            who: who.to_owned(),
            stopped: Arc::new(Mutex::new(None)),
            over: false,
        })
    }

    /// Why cpt stopped the solver, once it did: read after the proof, which this outlives.
    pub fn stopped(&self) -> Arc<Mutex<Option<String>>> {
        self.stopped.clone()
    }

    /// cpt stops the solver for `why`: the proof fails with it.
    fn stop(&mut self, why: String) -> SolverError {
        self.over = true;
        self.input.to = None;
        let _ = crate::platform::end(&mut self.child, Instant::now());
        *self.stopped.lock().unwrap_or_else(|e| e.into_inner()) = Some(why.clone());
        SolverError::Solver(why)
    }

    fn alive(&mut self) -> Result<(), SolverError> {
        if self.over {
            return Err(SolverError::SolverMarkedFailed);
        }
        if let Some(status) = self.child.try_wait()? {
            return Err(SolverError::Solver(format!("Solver process terminated unexpectedly with status: {:?}", status.code())));
        }
        Ok(())
    }

    fn send(&mut self, text: &str) -> Result<(), SolverError> {
        self.input.buf.extend_from_slice(text.as_bytes());
        self.input.hand_over().map_err(SolverError::from)
    }

    /// The solver's next line, by the deadline.
    fn line(&mut self) -> Result<String, SolverError> {
        match self.output.next(self.until) {
            Ok(l) => Ok(String::from_utf8_lossy(&l).into_owned()),
            Err(Failure::Late) => Err(self.stop(format!("proof solver {:?} exceeded {} seconds", self.who, DEADLINE.as_secs()))),
            Err(Failure::TooLong) => Err(self.stop(over(&self.who))),
            Err(Failure::Interrupted) => Err(self.stop(format!("cpt was interrupted while proof solver {:?} worked", self.who))),
            Err(_) => {
                // Its output closed: it ended, or is about to.
                let _ = crate::platform::wait_until(&mut self.child, Instant::now() + Duration::from_secs(1));
                self.alive()?;
                Err(SolverError::Solver("Solver process closed its output".into()))
            }
        }
    }

    fn error_output(&mut self, s: &str) -> SolverError {
        match s.strip_prefix("(error \"").and_then(|s| s.strip_suffix("\")")) {
            Some(e) => {
                if e.starts_with("Parse Error: ") {
                    // A parse error ends some solvers' sessions (cvc5's): stopped here, as
                    // symcc's own solver does, the next ask finds it ended.
                    let _ = crate::platform::end(&mut self.child, Instant::now());
                }
                SolverError::Solver(e.to_owned())
            }
            None => SolverError::UnrecognizedSolverOutput(s.to_owned()),
        }
    }

    fn decide(&mut self) -> Result<Decision, SolverError> {
        self.alive()?;
        self.send("(check-sat)\n")?;
        let out = self.line()?;
        match out.trim() {
            "sat" => Ok(Decision::Sat),
            "unsat" => Ok(Decision::Unsat),
            "unknown" => Ok(Decision::Unknown),
            s => Err(self.error_output(s)),
        }
    }

    fn model(&mut self) -> Result<DecisionWithModel, SolverError> {
        match self.decide()? {
            Decision::Sat => {
                self.send("(get-model)\n")?;
                let first = self.line()?;
                if first.trim() != "(" {
                    return Err(self.error_output(first.trim()));
                }
                let mut model = first;
                model.push('\n');
                loop {
                    let l = self.line()?;
                    if model.len() + l.len() + 1 > ANSWER_LIMIT {
                        return Err(self.stop(over(&self.who)));
                    }
                    model.push_str(&l);
                    model.push('\n');
                    if l.trim() == ")" {
                        return Ok(DecisionWithModel::Sat { model });
                    }
                }
            }
            Decision::Unsat => Ok(DecisionWithModel::Unsat),
            Decision::Unknown => Ok(DecisionWithModel::Unknown),
        }
    }
}

fn over(who: &str) -> String {
    format!("proof solver {who:?} wrote an answer over {} MiB, so cpt stopped it", ANSWER_LIMIT >> 20)
}

impl Solver for Bounded {
    fn smtlib_input(&mut self) -> &mut (dyn tokio::io::AsyncWrite + Unpin + Send) {
        &mut self.input
    }

    async fn enable_models(&mut self) -> Result<(), SolverError> {
        self.send("(set-option :produce-models true)\n")
    }

    async fn check_sat(&mut self) -> Result<Decision, SolverError> {
        self.decide()
    }

    async fn check_sat_with_model(&mut self) -> Result<DecisionWithModel, SolverError> {
        self.model()
    }
}

impl Drop for Bounded {
    fn drop(&mut self) {
        self.input.to = None;
        let _ = crate::platform::end(&mut self.child, Instant::now());
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use cedar_policy_symcc::solver::LocalSolver;

    /// A stand-in solver: answers each `(check-sat)` with the next of `answers` (`MODEL`: sat,
    /// then a model at the `(get-model)`), first writing `noise` bytes to its standard error.
    fn script(answers: &[&str], noise: usize) -> String {
        let mut s = format!("head -c {noise} /dev/zero >&2\n");
        for a in answers {
            s.push_str("while read l; do case \"$l\" in *check-sat*) break;; esac; done\n");
            match *a {
                "MODEL" => {
                    s.push_str("echo sat\nwhile read l; do case \"$l\" in *get-model*) break;; esac; done\nprintf '(\\n  (define-fun x () Int 1)\\n)\\n'\n")
                }
                "EXIT" => s.push_str("exit 3\n"),
                "SILENT" => s.push_str("sleep 30\n"),
                other => s.push_str(&format!("echo '{other}'\n")),
            }
        }
        s.push_str("cat > /dev/null\n");
        s
    }

    fn bounded(answers: &[&str], noise: usize, within: Duration) -> Bounded {
        let mut c = Command::new("sh");
        c.args(["-c", &script(answers, noise)]);
        Bounded::start(c, "fake", Instant::now() + within).unwrap()
    }

    fn local(answers: &[&str]) -> LocalSolver {
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", &script(answers, 0)]).kill_on_drop(true);
        LocalSolver::from_command(&mut c).unwrap()
    }

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_io().enable_time().build().unwrap()
    }

    /// What a solver answered to each step: the check, then the check with a model.
    async fn steps(s: &mut impl Solver) -> Vec<String> {
        let mut out = Vec::new();
        out.push(format!("{:?}", s.check_sat().await.map_err(|e| e.to_string())));
        let _ = s.enable_models().await;
        out.push(format!("{:?}", s.check_sat_with_model().await.map_err(|e| e.to_string())));
        out.push(format!("{:?}", s.check_sat().await.map_err(|e| e.to_string())));
        out
    }

    #[test]
    fn it_answers_as_symcc_s_own_solver_does() {
        let rt = rt();
        for answers in [
            &["unsat", "MODEL", "unknown"][..],
            &["sat", "unsat", "(error \"bad sort\")"][..],
            &["(error \"Parse Error: x\")", "unsat", "unsat"][..],
            &["what", "unsat", "unsat"][..],
        ] {
            let ours = rt.block_on(steps(&mut bounded(answers, 0, Duration::from_secs(30))));
            let theirs = rt.block_on(async { steps(&mut local(answers)).await });
            assert_eq!(ours, theirs, "{answers:?}");
        }
        // A solver that ended.
        let ours = rt.block_on(steps(&mut bounded(&["EXIT"], 0, Duration::from_secs(30))));
        let theirs = rt.block_on(async { steps(&mut local(&["EXIT"])).await });
        assert_eq!(ours, theirs);
    }

    #[test]
    fn a_solver_that_fills_its_standard_error_still_answers() {
        let ours = rt().block_on(steps(&mut bounded(&["unsat", "MODEL", "sat"], 1 << 20, Duration::from_secs(30))));
        assert_eq!(ours[0], "Ok(Unsat)");
        assert!(ours[1].contains("define-fun"), "{ours:?}");
    }

    #[test]
    fn a_solver_past_the_deadline_is_stopped_and_said_so() {
        let mut s = bounded(&["SILENT"], 0, Duration::from_millis(500));
        let stopped = s.stopped();
        let t = Instant::now();
        let e = rt().block_on(s.check_sat()).unwrap_err();
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        assert!(s.child.try_wait().unwrap().is_some(), "the solver was stopped");
        let said = stopped.lock().unwrap().clone().unwrap();
        assert_eq!(said, "proof solver \"fake\" exceeded 120 seconds");
        assert!(e.to_string().contains("exceeded"), "{e}");
        assert!(matches!(rt().block_on(s.check_sat()), Err(SolverError::SolverMarkedFailed)), "no more is asked of it");
    }

    /// What the solver writes past what is asked for is held back in its pipe, not read
    /// ahead into memory a queue of long lines at a time.
    #[test]
    fn a_solver_writing_ahead_is_held_back() {
        let dir = tempfile::tempdir().unwrap();
        let done = dir.path().join("done");
        let mut c = Command::new("sh");
        c.args([
            "-c",
            &format!(
                "read l; echo unsat; i=0; while [ $i -lt 8 ]; do head -c 1048576 /dev/zero | tr '\\0' x; echo; i=$((i+1)); done; : > '{}'; cat >/dev/null",
                done.display()
            ),
        ]);
        let mut s = Bounded::start(c, "fake", Instant::now() + Duration::from_secs(30)).unwrap();
        assert!(matches!(rt().block_on(s.check_sat()), Ok(Decision::Unsat)));
        std::thread::sleep(Duration::from_millis(500));
        assert!(!done.exists(), "8 lines of 1 MiB were read ahead of the caller");
    }

    #[test]
    fn a_model_over_the_limit_is_refused_not_cut() {
        let mut c = Command::new("sh");
        let rows = ANSWER_LIMIT / 32 + 2;
        c.args([
            "-c",
            &format!(
                "read l; echo sat; read l; read l; echo '('; i=0; while [ $i -lt {rows} ]; do echo '  (define-fun x () Int 1234567)'; i=$((i+1)); done; echo ')'; cat >/dev/null"
            ),
        ]);
        let mut s = Bounded::start(c, "fake", Instant::now() + Duration::from_secs(60)).unwrap();
        let stopped = s.stopped();
        let rt = rt();
        rt.block_on(s.enable_models()).unwrap();
        assert!(rt.block_on(s.check_sat_with_model()).is_err());
        assert_eq!(stopped.lock().unwrap().clone().unwrap(), "proof solver \"fake\" wrote an answer over 16 MiB, so cpt stopped it");
        assert!(s.child.try_wait().unwrap().is_some(), "the solver was stopped");
    }
}
