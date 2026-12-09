//! `cpt handle`: bounded handles for continuous I/O.

use crate::*;

/// `cpt handle open | check | close | revoke | list`: bounded handles for continuous I/O.
/// The handle grants nothing by itself; what takes it re-checks it while a device is open,
/// so closing, revoking or expiry ends the I/O from the host's side.
pub(crate) fn handle_cmd(args: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, String> {
    operator_program("cpt handle", env_session)?;
    let state = state_dir().ok_or("HOME is not set")?;
    match args {
        ["open", rest @ ..] => {
            let (words, flags) = flags_of(rest, &["kind", "seconds", "purpose"], "cpt handle open")?;
            if !words.is_empty() {
                return Err(usage_of(&["handle", "open"]));
            }
            let scope = hook::session_for(None, cwd)?;
            let place = cpt::work::place(scope.as_ref(), cwd)?;
            let kind = flags.get("kind").ok_or_else(|| usage_of(&["handle", "open"]))?;
            let purpose = flags.get("purpose").ok_or_else(|| usage_of(&["handle", "open"]))?;
            let seconds: i64 = flags
                .get("seconds")
                .and_then(|s| s.parse().ok())
                .ok_or("cpt handle open needs --seconds <n>")?;
            let by = caller();
            let (s, handle) = cpt::session::open(&state, &place.root, place.compartment.as_str(), kind, purpose, seconds, &by)?;
            audit::append(
                &place.root,
                &json!({"tool":"cpt session","event":"session-open","session":s.id,
                "compartment":s.compartment,"kind":s.kind,"purpose":s.purpose,
                "seconds":seconds,"expires_unix":s.expires_unix,"by":by}),
            )?;
            print_json(
                "cpt.handle-open/1",
                &json!({"session":s.id,"handle":handle,"compartment":s.compartment,"kind":s.kind,"expires_unix":s.expires_unix}),
            );
            Ok(ExitCode::SUCCESS)
        }
        ["check", handle] => {
            let v = cpt::session::check(&state, handle);
            let authorized = v["authorized"] == true;
            print_json("cpt.handle-check/1", &v);
            Ok(if authorized { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        ["close", handle] => {
            let s = cpt::session::close(&state, handle)?;
            audit::append(
                &s.root,
                &json!({"tool":"cpt session","event":"session-close","session":s.id,
                "compartment":s.compartment,"kind":s.kind,"by":caller()}),
            )?;
            print_json("cpt.handle-close/1", &json!({"session":s.id,"status":s.status}));
            Ok(ExitCode::SUCCESS)
        }
        ["revoke", id] => {
            people_only("cpt handle revoke", env_session)?;
            let s = cpt::session::revoke(&state, id, "person")?;
            audit::append(
                &s.root,
                &json!({"tool":"cpt session","event":"session-revoke","session":s.id,
                "compartment":s.compartment,"kind":s.kind,"by":caller()}),
            )?;
            print_json("cpt.handle-revoke/1", &json!({"session":s.id,"status":s.status}));
            Ok(ExitCode::SUCCESS)
        }
        ["list"] | [] => {
            print_json("cpt.handle-list/1", &json!(cpt::session::list(&state)));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(&["handle"])),
    }
}
