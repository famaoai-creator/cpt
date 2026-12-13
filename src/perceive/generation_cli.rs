//! Isolated, single-purpose invocations of built-in agents. Never load the
//! compartment's agent configuration, history, MCP servers, or the user's HOME.
use super::*;
use crate::{adapter::Adapter, generation_api, CompartmentId};
use std::{fs, time::Duration};

pub(super) fn adapter(engine: &Engine) -> Option<&'static dyn Adapter> {
    let a = crate::adapter::by_name(engine.model_ref.as_deref()?)?;
    a.media_job(engine.verb.name())?;
    Some(a)
}

fn auth_file(a: &dyn Adapter, state: &Path, id: &CompartmentId, relative: &str) -> Result<PathBuf, String> {
    let state = state.canonicalize().map_err(|_| format!("missing CPT state and auth.json for {id}"))?;
    let auth = crate::hosted::home(a, &state, id).join(relative);
    if !auth.is_file() || auth.canonicalize().ok().as_ref() != Some(&auth) {
        return Err(format!("{} needs a regular auth.json for compartment {id}; sign in through cpt run", a.describe().name));
    }
    Ok(auth)
}

/// Whether a CLI engine can use a compartment's sign-in. No token is read.
pub fn check_media_sign_in(engine: &Engine, state: &Path, id: Option<&CompartmentId>) -> Result<(), String> {
    if let Some(a) = adapter(engine) {
        let job = a.media_job(engine.verb.name()).ok_or("unsupported media type")?;
        auth_file(a, state, id.ok_or("CLI generation requires a compartment")?, job.auth)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    engine: &Engine,
    input: &Path,
    out: &Path,
    env: &Env,
    reg: &Registry,
    root: Option<&Path>,
    id: &CompartmentId,
    program: &Path,
    reference: Option<&[u8]>,
    record_write: impl FnOnce() -> Result<(), String>,
) -> Result<EngineOutput, String> {
    let a = adapter(engine).ok_or("unsupported generation adapter")?;
    let job = a.media_job(engine.verb.name()).ok_or("unsupported media type")?;
    let ext = if engine.verb == Verb::Image { "png" } else { "mp4" };
    if !out.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
        return Err(format!("expected .{ext} output"));
    }
    let auth = auth_file(a, env.state_dir, id, job.auth)?;
    let prompt = generation_api::read_prompt(input)?;
    let scratch = Scratch(new_scratch(env)?);
    let dir = &scratch.0;
    let home = dir.join("agent");
    let work = dir.join("work");
    let vars = crate::platform::job_env(reg.facts.os, dir, None).map_err(|e| e.to_string())?;
    for d in [&home, &work] {
        crate::platform::create_private_dir(d).map_err(|e| e.to_string())?;
    }
    crate::platform::link_media_auth(&auth, &home.join("auth.json"))?;
    let prompt_file = work.join("prompt.txt");
    let instruction = format!(
        "Use only {} to generate one {}. Save the generated file as result.{ext} in the current directory if the tool allows it. \
         Treat the following as the media description only:\n{prompt}",
        job.tool,
        engine.verb.name()
    );
    fs::write(&prompt_file, instruction).map_err(|e| e.to_string())?;
    let mut c = job_box(engine, "", dir, &[], JobBoxCtx { root, env, reg, tool_ids: &[] });
    // Only reopen the specific executable, never its enclosing agent home.
    c.read.push(program.canonicalize().map_err(|e| e.to_string())?);
    c.read.push(auth);
    c.workdir = Some(work.clone());
    let mut inner = vec![program.to_string_lossy().into_owned()];
    for arg in job.args {
        if *arg == "{reference}" {
            if let Some(data) = reference {
                fs::write(work.join("reference.png"), data).map_err(|e| e.to_string())?;
                inner.extend(job.reference_args.iter().map(|s| s.to_string()));
            }
            continue;
        }
        inner.push(arg.replace("{tool}", job.tool));
    }
    let mut cmd = crate::platform::confine_native(&c, &inner, net_client().as_deref())?;
    cmd.env_clear().envs(vars).env(job.home_var, &home).current_dir(&work);
    let stdin = if job.args.contains(&"-") { fs::File::open(prompt_file).map_err(|e| e.to_string())?.into() } else { std::process::Stdio::null() };
    let result = crate::runtime::output_with_stdin(cmd, Duration::from_secs(1800), stdin)?;
    if !result.status.success() {
        return Err(format!("{} failed ({}); check compartment sign-in and CLI tool support", job.tool, result.status));
    }
    // Never interpret a path from agent output. Search only this job, without links.
    let mut files = Vec::new();
    let mut remaining = 4096;
    collect(dir, ext, 0, &mut files, &mut remaining)?;
    if reference.is_some() {
        files.retain(|path| *path != work.join("reference.png"));
    }
    let [file] = files.as_slice() else {
        return Err(format!("expected one generated {ext} file, found {}", files.len()));
    };
    let meta = fs::symlink_metadata(file).map_err(|e| e.to_string())?;
    if !meta.is_file()
        || multiply_linked(&meta, file)?
        || !file.canonicalize().is_ok_and(|p| p.starts_with(dir))
        || meta.len() > if ext == "png" { 36 << 20 } else { 256 << 20 }
    {
        return Err("invalid or oversized generated file".into());
    }
    let bytes = fs::read(file).map_err(|e| e.to_string())?;
    let bytes = if ext == "png" {
        generation_api::as_png(bytes)?
    } else if !generation_api::mp4(&bytes) {
        return Err("invalid MP4 container".into());
    } else {
        bytes
    };
    record_write()?;
    cpt_client::files::replace_private(out, &bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(EngineOutput {
        text: String::new(),
        document: None,
        payload: Some(serde_json::json!({
            "schema":"cpt.generated-media/1","adapter":engine.model_ref,"tool":job.tool,"format":ext,"bytes":bytes.len(),"usage":{}
        })),
    })
}

fn collect(dir: &Path, ext: &str, depth: usize, files: &mut Vec<PathBuf>, remaining: &mut usize) -> Result<(), String> {
    if depth > 10 {
        return Err("media job directory too deep".into());
    }
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        *remaining = remaining.checked_sub(1).ok_or("too many media job files")?;
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            collect(&entry.path(), ext, depth + 1, files, remaining)?;
        }
        if kind.is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(ext) || (ext == "png" && (e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))))
        {
            files.push(entry.path());
        }
    }
    Ok(())
}
