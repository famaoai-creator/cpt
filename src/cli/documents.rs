//! `cpt document` and the perceiving verbs (`cpt read`, `cpt listen`, `cpt speak`).

use crate::*;

/// `cpt document digest|patch|pdf ...` — write operations judged, audited and atomic
/// (see cpt::document). Every receipt is `cpt.document-op/1`.
pub(crate) fn document_cmd(rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    let session = hook::session_for(env_session, cwd)?;
    let run = std::env::var("CPT_RUN").ok();
    let who = who_for(session.as_ref(), run.as_deref());

    let args = &rest[1..];
    if rest[0] == "diff" {
        let usage = "usage: cpt document diff <before> <after> (exactly two files, no options)";
        let [before, after] = args else { return Err(usage.into()) };
        if before.starts_with('-') || after.starts_with('-') {
            return Err(usage.into());
        }
        let diff = cpt::document::diff(Path::new(before), Path::new(after), cwd, &who)?;
        print_json("", &diff);
        return Ok(ExitCode::SUCCESS);
    }

    if matches!(rest[0], "digest" | "check") {
        let [file] = args else { return Err(format!("usage: cpt document {} <file> (exactly one file, no options)", rest[0]).into()) };
        if file.starts_with('-') {
            return Err(usage_of(&["document"]));
        }
        let result = if rest[0] == "digest" { cpt::document::digest(Path::new(file), cwd, &who)? } else { cpt::document::check(Path::new(file), cwd, &who)? };
        print_json("", &result);
    } else {
        let host = DocumentHost { cwd, who: &who };
        let receipt = cpt_document::command::write(&host, rest, cwd)?;
        print_json("", &cpt::document::receipt(receipt));
    }
    Ok(ExitCode::SUCCESS)
}

struct DocumentHost<'a> {
    cwd: &'a Path,
    who: &'a hook::Who<'a>,
}
impl cpt_document::command::Host for DocumentHost<'_> {
    type Error = CptError;
    fn document_password(&self) -> Option<String> {
        std::env::var("CPT_DOCUMENT_PASSWORD").ok()
    }

    fn usage(&self, words: &[&str]) -> CptError {
        usage_of(words)
    }
    fn run(
        &self,
        request: &cpt::document::OpRequest,
        transform: impl FnOnce(&[&[u8]]) -> Result<cpt::document::OpResult, String>,
    ) -> Result<serde_json::Value, CptError> {
        cpt::document::run_op(request, self.cwd, self.who, transform)
    }
}

/// `cpt read|listen|watch|speak <file>` and `cpt generate image|video|music <prompt>`, with
/// `-o <file>`, `--engine <a,b>` and `--try first|chain|all`.
pub(crate) fn perceive_cmd(verb: &str, rest: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    let verb: cpt::perceive::Verb = verb.parse()?;
    let (mut file, mut out, mut engines, mut strategy) = (None, None, None, None);
    let (mut local_only, mut into) = (false, None);
    let (mut images_dir, mut ocr) = (None, false);
    let mut generation = cpt::perceive::GenerationOptions::default();
    let (mut submit, mut poll, mut resume) = (false, None, None);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().copied().ok_or(format!("{a} needs a value"));
        match *a {
            "-o" | "--out" => out = Some(val()?),
            "--engine" => engines = Some(val()?),
            "--try" => strategy = Some(val()?),
            "--source-video" if verb.generates() && generation.source_video.is_none() => generation.source_video = Some(PathBuf::from(val()?)),
            "--submit" if verb.generates() && !submit => submit = true,
            "--poll" if verb.generates() && poll.is_none() => poll = Some(val()?),
            "--resume" if verb.generates() && resume.is_none() => resume = Some(val()?),
            "--reference" if verb.generates() && generation.reference.is_none() => generation.reference = Some(PathBuf::from(val()?)),
            "--prefer" if verb.generates() => generation.prefer = val()?.parse()?,
            "--local" if verb.generates() => generation.local = true,
            "--max-estimate-microusd" if verb.generates() && generation.max_estimate_microusd.is_none() => {
                generation.max_estimate_microusd = Some(val()?.parse().map_err(|_| "expected a nonnegative integer in micro-USD")?);
            }
            // The answer is always JSON; --json is still taken, as before.
            "--json" => {}
            "--into" if verb == cpt::perceive::Verb::Read => into = Some(val()?),
            "--local" if verb == cpt::perceive::Verb::Read => local_only = true,
            "--images" if verb == cpt::perceive::Verb::Read => images_dir = Some(val()?),
            "--ocr" if verb == cpt::perceive::Verb::Read => ocr = true,
            w if !w.starts_with('-') && file.is_none() => file = Some(w),
            _ => return Err(usage_of(&[if verb.generates() { "generate" } else { verb.name() }])),
        }
    }
    let file = file.ok_or_else(|| usage_of(&[if verb.generates() { "generate" } else { verb.name() }]))?;
    generation.action = cpt::generation_jobs::Action::parse(submit, poll, resume)?;
    let pick = cpt::perceive::Pick::parse(engines, strategy)?;
    if verb.generates() && engines.is_some() && pick.engines.is_empty() {
        return Err("specify at least one engine".into());
    }
    let session = hook::session_for(env_session, cwd)?;
    let run = std::env::var("CPT_RUN").ok();
    let state = state_folder()?;
    let config = config_dir();
    let env = cpt::perceive::Env { config_dir: config.as_deref(), state_dir: &state };
    let who = who_for(session.as_ref(), run.as_deref());
    if let Some(path) = into {
        if images_dir.is_some() {
            return Err("cpt read --into and --images are separate extraction modes".into());
        }
        if !local_only || out.is_some() || env_session.is_some() || under_a_session() {
            return Err("cpt read --into requires --local and an operator process".into());
        }
        let receipt = cpt::perceive::read_local_into(Path::new(file), Path::new(path), cwd, &who, &env, &pick, &caller())?;
        print_json("cpt.document-artifact/1", &receipt);
        return Ok(ExitCode::SUCCESS);
    }
    let is_url = file.starts_with("https://") || file.starts_with("http://");
    if is_url && (verb != cpt::perceive::Verb::Read || out.is_some() || images_dir.is_some() || ocr || into.is_some() || local_only) {
        return Err("cpt read of a URL takes no -o/--images/--ocr/--into/--local (yet); fetch is read-only".into());
    }
    let mut a = if is_url {
        cpt::perceive::read_url(file, cwd, &who, &env)?
    } else if verb.generates() {
        cpt::perceive::generate(verb, Path::new(file), out.map(Path::new), cwd, &who, &env, &pick, generation)?
    } else if local_only {
        if env_session.is_some() || under_a_session() {
            return Err(cpt::CptError::people_only("cpt read --local is for an operator process"));
        }
        cpt::perceive::read_local(Path::new(file), cwd, &who, &env, &pick)?
    } else {
        cpt::perceive::act(verb, Path::new(file), out.map(Path::new), cwd, &who, &env, &pick)?
    };
    if ocr {
        cpt::perceive::apply_read_ocr(&mut a, cwd, &who, &env, local_only)?;
    }
    if let Some(dir) = images_dir {
        let written = cpt::perceive::write_extracted_images(Path::new(file), Path::new(dir), cwd, &who)?;
        if let Some(first) = a.results.first_mut() {
            first.extracted_images = written;
        }
    }
    // Always the JSON answer (the text is in results[].text): one shape for every caller.
    for f in &a.failed {
        cpt::diag::warn("document.engine", format!("engine {} failed: {}", f.engine, f.why));
    }
    print_json("cpt.act/1", &serde_json::to_value(&a).map_err(|e| e.to_string())?);
    Ok(ExitCode::SUCCESS)
}
