//! Proofs about the person's policy (`cpt autonomy verify --prove`): Cedar's symbolic
//! compiler turns the rules and the packs into SMT, and a solver (cvc5, or z3) decides.
//!
//! What is proved, for every decision (each request environment of the schema):
//! * `packs-only-take-away`: whatever the rules and packs allow, the rules alone allow.
//! * `release-has-keys`: no release is delegated live without a key.
//! * `never-errors`: no rule, pack or gate policy errors on any request (an error refuses,
//!   so a policy that can error refuses more than it says).
//! * the person's own properties, `<config>/autonomy.properties.cedar`: each permit there
//!   names requests that must never be delegated live; it is proved disjoint from what is.
//!
//! "Delegated live" is modelled as: a rule takes it (TOML rules written as Cedar, see
//! `autonomy::as_cedar`, with daily caps, hours and agreed-in-a-row bounds), its mode is
//! live, and no pack forbids it (`@then("shadow")` forbids count: they keep it from going
//! live). Holds, breakers and keys answering are run-time state, outside the proof.

use crate::autonomy::{as_cedar, Mode, Policy};
use cedar_policy::{PolicySet, RequestEnv, Schema};
use cedar_policy_symcc::solver::{LocalSolver, Solver};
use cedar_policy_symcc::{CedarSymCompiler, CompiledPolicy, CompiledPolicySet, CompiledSchema};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

mod solver;

pub const PROPERTIES_FILE: &str = "autonomy.properties.cedar";
pub const SOLVERS_FILE: &str = "proof-solvers.toml";

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub property: String,
    /// The decision (request environment) it was checked for.
    pub decision: String,
    pub holds: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<String>,
    /// Why the solver could not decide (inconclusive findings only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub solver: String,
    pub properties: Vec<String>,
    pub checked: usize,
    /// Disproved: the solver produced a request that breaks the property.
    pub failed: Vec<Finding>,
    /// Neither proved nor disproved: the solver could not decide (its error is in the
    /// finding's note). An inconclusive property is not a proved one.
    pub inconclusive: Vec<Finding>,
    /// Every check reached a verdict.
    pub complete: bool,
    /// What every proof here relies on: the requests cpt itself can build. Holds outside
    /// of them are not claimed (Greenlight's "verified, assuming" made explicit).
    pub assuming: Vec<String>,
    pub ok: bool,
    /// The decisions some request can be delegated live for (the others never are: a rule
    /// that never runs live is worth knowing about too).
    pub can_go_live: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Solvers {
    solvers: BTreeMap<String, SolverConfig>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SolverConfig {
    command: Vec<String>,
    protocol: SolverProtocol,
}

#[derive(Deserialize)]
enum SolverProtocol {
    #[serde(rename = "smtlib2-stdio")]
    Smtlib2Stdio,
}

fn parse_solvers(text: &str) -> Result<Solvers, String> {
    let solvers: Solvers = toml::from_str(text).map_err(|e| e.to_string())?;
    for (name, solver) in &solvers.solvers {
        if !crate::runtime::valid_id(name) || cpt_adapter::driver::solvers::builtin(name, None).is_some() {
            return Err(format!("invalid or reserved proof solver name {name:?}"));
        }
        let (program, _) = solver.command.split_first().ok_or_else(|| format!("proof solver {name:?}: command is empty"))?;
        if !Path::new(program).is_absolute() || solver.command.iter().any(|word| word.contains('\0')) {
            return Err(format!("proof solver {name:?}: command needs an absolute executable path and arguments without NUL"));
        }
    }
    Ok(solvers)
}

/// The proof solvers the operator declares (`proof-solvers.toml`), each with its command:
/// what `cpt ext list` shows. None when the file is not there.
pub fn declared_solvers(config: &Path) -> Result<Vec<(String, Vec<String>)>, String> {
    let path = config.join(SOLVERS_FILE);
    let text = match cpt_client::files::read_text_at_most(&path, crate::ext::MAX_CONFIG_TEXT as u64) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    Ok(parse_solvers(&text).map_err(|e| format!("{}: {e}", path.display()))?.solvers.into_iter().map(|(name, s)| (name, s.command)).collect())
}

pub(crate) fn check_solver_config(text: &str) -> Result<(), String> {
    parse_solvers(text).map(|_| ())
}

fn custom_solver(config: &Path, state: &Path, name: &str) -> Result<SolverConfig, String> {
    let path = config.join(SOLVERS_FILE);
    let metadata = std::fs::symlink_metadata(&path).map_err(|e| format!("proof solver {name:?}: {}: {e}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("proof solver {name:?}: {} must be a regular operator configuration file", path.display()));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("proof solver {name:?}: {}: {e}", path.display()))?;
    crate::ext::require_accepted_file(state, SOLVERS_FILE, &crate::audit::sha256_hex(text.as_bytes())).map_err(String::from)?;
    let mut registry = parse_solvers(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    registry.solvers.remove(name).ok_or_else(|| format!("proof solver {name:?} is not declared in {}", path.display()))
}

/// The solver to use: `CPT_SMT` if set, otherwise the adapter's compatibility default.
pub fn default_solver() -> String {
    std::env::var("CPT_SMT").unwrap_or_else(|_| {
        cpt_adapter::driver::solvers::default_name(std::env::var_os(cpt_adapter::driver::solvers::PROGRAM_VAR).is_some(), &|p| {
            crate::platform::Facts::host().find(p).is_some()
        })
        .into()
    })
}

/// What cpt guarantees of every request it builds (`autonomy::decision_context`), as forbids
/// an analysis assumes: without them the solver answers with requests cpt never makes
/// (minute -1, a share whose context says accept).
fn assumptions(decision: &str) -> String {
    format!(
        "@id(\"cpt-assume\") forbid (principal, action, resource) unless {{ \
         context.decision == \"{decision}\" && \
         context.minute >= 0 && context.minute <= 1439 && context.weekday >= 0 && context.weekday <= 6 && \
         context.decided_today >= 0 && context.agreed_in_a_row >= 0 && context.keys_named >= 0 && \
         context.sample_permille >= 0 && context.sample_permille <= 1000 && \
         (context.mode == \"live\" || context.mode == \"shadow\") && \
         (if context has spend then context.spend.amount >= 0 else true) && \
         (if context has age_days then context.age_days >= 0 else true) }};\n"
    )
}

fn assumed(pol: &cedar_policy::Policy) -> bool {
    pol.annotation("id").is_some_and(|i| i.starts_with("cpt-assume"))
}

fn set(text: &str, what: &str) -> Result<PolicySet, String> {
    PolicySet::from_str(text).map_err(|e| format!("{what}: {e}"))
}

/// The texts the proofs read.
struct Sets {
    /// Every rule, as it applies at all.
    rules: String,
    /// Every rule that can be live, bound to being live.
    live_rules: String,
    /// Every pack's forbids (the autonomy.cedar forbids among them).
    forbids: String,
}

fn sets(p: &Policy) -> Sets {
    let mut rules = String::new();
    let mut live_rules = String::new();
    for e in &p.rules {
        let text = as_cedar(e);
        rules.push_str(&text);
        rules.push('\n');
        if e.rule.mode == Mode::Live && e.shadowed_by.is_none() {
            let mut live = crate::cedar::bind(&text, "context.mode == \"live\"");
            if let Some(n) = e.shadow_agreed_min {
                live = crate::cedar::bind(&live, &format!("context.agreed_in_a_row >= {n}"));
            }
            live_rules.push_str(&live);
            live_rules.push('\n');
        }
    }
    let forbids = p.cedar.iter().map(|(_, f)| f.text.clone()).collect::<Vec<_>>().join("\n");
    Sets { rules, live_rules, forbids }
}

/// Prove the properties. `properties`: the text of autonomy.properties.cedar, if any;
/// `gate`: gate.cedar's text, if any.
pub fn prove(p: &Policy, properties: Option<&str>, gate: Option<&str>, which: &str) -> Result<Report, String> {
    prove_with_config(p, properties, gate, which, None)
}

/// How the proof's solver is started.
enum Start {
    /// symcc's own solver (a built-in with a time limit of its own, or the operator's, bounded
    /// by `timeout` when given).
    Local(tokio::process::Command, Option<Duration>),
    /// cpt's bounded solver ([`solver::Bounded`]): a built-in with no time limit of its own.
    Bounded(std::process::Command),
}

/// Run a proof using a built-in solver or an executable declared in the operator's config.
pub fn prove_with_config(
    p: &Policy,
    properties: Option<&str>,
    gate: Option<&str>,
    which: &str,
    config_and_state: Option<(&Path, &Path)>,
) -> Result<Report, String> {
    let program = std::env::var_os(cpt_adapter::driver::solvers::PROGRAM_VAR);
    let (start, start_hint, error_hint) = if let Some(builtin) = cpt_adapter::driver::solvers::builtin(which, program) {
        // The solver that was looked for is the one that runs: resolved once, started by its path.
        let named = builtin.command.to_str().ok_or_else(|| format!("cannot start {which}{}: its path is not text", builtin.start_hint))?;
        let program = cpt_client::platform::program_on_path(named).map_err(|e| format!("cannot start {which}{}: {e}", builtin.start_hint))?;
        let start = if builtin.bounded {
            let mut command = std::process::Command::new(program);
            command.args(builtin.args);
            Start::Bounded(command)
        } else {
            let mut command = tokio::process::Command::new(program);
            command.args(builtin.args);
            Start::Local(command, None)
        };
        (start, builtin.start_hint, builtin.error_hint)
    } else {
        let (config, state) = config_and_state.ok_or_else(|| format!("unknown built-in proof solver {which:?}"))?;
        let custom = custom_solver(config, state, which)?;
        let SolverProtocol::Smtlib2Stdio = custom.protocol;
        let (program, args) = custom.command.split_first().ok_or("proof solver command is empty")?;
        let program = cpt_client::platform::program_on_path(program).map_err(|e| format!("proof solver {which:?}: {e}"))?;
        let mut command = tokio::process::Command::new(program);
        command.args(args).current_dir(config).kill_on_drop(true);
        (Start::Local(command, Some(solver::DEADLINE)), "", None)
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_io().enable_time().build().map_err(|e| e.to_string())?;
    let hinted = |e: String| match error_hint {
        Some(hint) if e.contains("solver error") => format!("{e} ({hint})"),
        _ => e,
    };
    match start {
        Start::Local(mut command, timeout) => rt
            .block_on(async {
                let solver = LocalSolver::from_command(&mut command).map_err(|e| format!("cannot start {which}{start_hint}: {e}"))?;
                let proof = prove_async(p, properties, gate, which, solver);
                match timeout {
                    Some(limit) => {
                        tokio::time::timeout(limit, proof).await.map_err(|_| format!("proof solver {which:?} exceeded {} seconds", limit.as_secs()))?
                    }
                    None => proof.await,
                }
            })
            .map_err(hinted),
        Start::Bounded(command) => {
            let solver = solver::Bounded::start(command, which, std::time::Instant::now() + solver::DEADLINE)
                .map_err(|e| format!("cannot start {which}{start_hint}: {e}"))?;
            let stopped = solver.stopped();
            let proof = rt.block_on(prove_async(p, properties, gate, which, solver));
            // Once cpt stopped the solver (late, an answer too long), that is the proof's
            // error, said as cpt's: not a check left inconclusive, nor the solver's own error
            // (with its hint).
            if let Some(why) = stopped.lock().unwrap_or_else(|e| e.into_inner()).take() {
                return Err(why);
            }
            proof.map_err(hinted)
        }
    }
}

async fn prove_async(p: &Policy, properties: Option<&str>, gate: Option<&str>, which: &str, solver: impl Solver + Send) -> Result<Report, String> {
    let mut compiler = CedarSymCompiler::new(solver).map_err(|e| e.to_string())?;
    let schema = crate::cedar::Kind::Pack.schema()?;
    let cschema = CompiledSchema::new(&schema).map_err(|e| e.to_string())?;
    let s = sets(p);

    // The properties: (name, the requests that must never be delegated live).
    let mut props: Vec<(String, PolicySet)> = vec![(
        "release-has-keys".into(),
        set("permit (principal, action == Cpt::Action::\"release\", resource) when { context.keys_named < 1 };", "built-in")?,
    )];
    if let Some(text) = properties {
        let all = set(text, PROPERTIES_FILE)?;
        for pol in all.policies() {
            let name = pol.annotation("id").map(str::to_owned).unwrap_or_else(|| pol.id().to_string());
            if pol.effect() != cedar_policy::Effect::Permit {
                return Err(format!("{PROPERTIES_FILE}: {name}: a property is a permit naming what must never be delegated live"));
            }
            let mut one = PolicySet::new();
            one.add(pol.clone()).map_err(|e| e.to_string())?;
            props.push((name, one));
        }
        let v = cedar_policy::Validator::new(schema.clone()).validate(&all, cedar_policy::ValidationMode::Strict);
        if !v.validation_passed() {
            return Err(format!(
                "{PROPERTIES_FILE}: does not fit cpt's schema: {}",
                v.validation_errors().map(|e| e.to_string()).collect::<Vec<_>>().join("; ")
            ));
        }
    }
    let mut names = vec!["packs-only-take-away".to_owned(), "never-errors".to_owned()];
    names.extend(props.iter().map(|(n, _)| n.clone()));
    let mut failed: Vec<Finding> = Vec::new();
    let mut inconclusive: Vec<Finding> = Vec::new();
    let mut can_go_live = Vec::new();
    let mut checked = 0;
    let envs: Vec<RequestEnv> = schema.request_envs().collect();
    for env in &envs {
        let decision = env.action().id().unescaped().to_owned();
        // What cpt guarantees of the requests of this decision, assumed by every set.
        let assume = assumptions(&decision);
        let with_packs = set(&format!("{}\n{}\n{assume}", s.rules, s.forbids), "rules and packs")?;
        let without = set(&format!("{}\n{assume}", s.rules), "rules")?;
        let live = set(&format!("{}\n{}\n{assume}", s.live_rules, s.forbids), "live rules and packs")?;
        let compile = |ps: &PolicySet| {
            CompiledPolicySet::compile(ps, env, &cschema).map_err(|e| {
                // Name the policy that does not type, and why.
                let bad: Vec<String> = ps
                    .policies()
                    .filter_map(|p| {
                        let mut one = PolicySet::new();
                        one.add(p.clone()).ok()?;
                        CompiledPolicySet::compile(&one, env, &cschema).err().map(|e| format!("{} ({e:?}): {}", p.annotation("id").unwrap_or("?"), p))
                    })
                    .collect();
                format!("{decision}: {e}: {}", bad.join("; "))
            })
        };
        let (w, wo, l) = (compile(&with_packs)?, compile(&without)?, compile(&live)?);
        checked += 1;
        // A check the solver cannot decide is inconclusive — recorded, never taken as proved —
        // and does not stop the others.
        macro_rules! verdict {
            ($call:expr, $property:expr) => {
                match $call.await {
                    Ok(Some(cex)) => failed.push(Finding {
                        property: $property,
                        decision: decision.clone(),
                        holds: false,
                        counterexample: Some(cex.request.to_string()),
                        note: None,
                    }),
                    Ok(None) => {}
                    Err(e) => inconclusive.push(Finding {
                        property: $property,
                        decision: decision.clone(),
                        holds: false,
                        counterexample: None,
                        note: Some(e.to_string()),
                    }),
                }
            };
        }
        verdict!(compiler.check_implies_with_counterexample_opt(&w, &wo), "packs-only-take-away".into());
        for (name, ps) in &props {
            let pc = compile(ps)?;
            checked += 1;
            verdict!(compiler.check_disjoint_with_counterexample_opt(&l, &pc), name.clone());
        }
        match compiler.check_always_denies_opt(&l).await {
            Ok(false) => can_go_live.push(decision.clone()),
            Ok(true) => {}
            Err(e) => inconclusive.push(Finding {
                property: "can-go-live".into(),
                decision: decision.clone(),
                holds: false,
                counterexample: None,
                note: Some(e.to_string()),
            }),
        }
        for pol in with_packs.policies().filter(|p| !assumed(p)) {
            let cp = CompiledPolicy::compile(pol, env, &cschema).map_err(|e| format!("{decision}: {e}"))?;
            checked += 1;
            let name = pol.annotation("id").map(str::to_owned).unwrap_or_else(|| pol.id().to_string());
            verdict!(compiler.check_never_errors_with_counterexample_opt(&cp), format!("never-errors: {name}"));
        }
    }
    if let Some(g) = gate {
        let gschema: Schema = crate::cedar::Kind::Gate.schema()?;
        let gcs = CompiledSchema::new(&gschema).map_err(|e| e.to_string())?;
        let gset = set(g, "gate.cedar")?;
        for env in gschema.request_envs() {
            let point = env.action().id().unescaped().to_owned();
            for pol in gset.policies() {
                let cp = CompiledPolicy::compile(pol, &env, &gcs).map_err(|e| format!("gate {point}: {e}"))?;
                checked += 1;
                let name = pol.annotation("id").map(str::to_owned).unwrap_or_else(|| pol.id().to_string());
                let property = format!("never-errors: gate {name}");
                match compiler.check_never_errors_with_counterexample_opt(&cp).await {
                    Ok(Some(cex)) => {
                        failed.push(Finding { property, decision: point.clone(), holds: false, counterexample: Some(cex.request.to_string()), note: None })
                    }
                    Ok(None) => {}
                    Err(e) => inconclusive.push(Finding { property, decision: point.clone(), holds: false, counterexample: None, note: Some(e.to_string()) }),
                }
            }
        }
    }
    can_go_live.sort();
    failed.sort_by(|a: &Finding, b: &Finding| (&a.decision, &a.property).cmp(&(&b.decision, &b.property)));
    inconclusive.sort_by(|a: &Finding, b: &Finding| (&a.decision, &a.property).cmp(&(&b.decision, &b.property)));
    let assuming = vec![
        "every request is one cpt itself builds: minute within the day, weekday 0-6, non-negative counters, sample permille within 0-1000, mode live or shadow"
            .to_owned(),
        "holds, breakers and keys answering are run-time state: outside the proof".to_owned(),
    ];
    let complete = inconclusive.is_empty();
    let ok = failed.is_empty() && complete;
    Ok(Report { solver: which.into(), properties: names, checked, failed, inconclusive, complete, assuming, ok, can_go_live })
}

#[cfg(test)]
mod tests {
    #[test]
    fn assumptions_are_well_typed() {
        let schema = crate::cedar::Kind::Pack.schema().unwrap();
        for d in crate::autonomy::DELEGABLE {
            let set = super::set(&super::assumptions(d), "a").unwrap();
            let v = cedar_policy::Validator::new(schema.clone()).validate(&set, cedar_policy::ValidationMode::Strict);
            assert!(v.validation_passed(), "{d}: {:?}", v.validation_errors().map(|e| e.to_string()).collect::<Vec<_>>());
            let cs = cedar_policy_symcc::CompiledSchema::new(&schema).unwrap();
            for env in schema.request_envs() {
                if let Err(e) = cedar_policy_symcc::CompiledPolicySet::compile(&set, &env, &cs) {
                    panic!("{d} in {}: {e:?}", env.action());
                }
            }
        }
    }
}
