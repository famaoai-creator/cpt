//! One accepted artifact, one shared file and one receiving Work. Never copy its
//! contents into a goal or inbox. The reader still needs normal agreement access.
use super::*;
use crate::{life, CptError};

pub struct Request<'a> {
    pub work: &'a str,
    pub criterion: usize,
    pub reader: &'a CompartmentId,
    pub agreement: &'a str,
}

/// An operator-selected draft. Never take instructions or paths from a shelf.
pub struct KitTarget<'a> {
    pub kit: &'a str,
    pub format: &'a str,
    pub config: &'a Path,
}

impl KitTarget<'_> {
    fn version(&self, receiver: &Place, state: &Path) -> Result<u32, CptError> {
        let version = crate::start::input_version(self.kit, self.format)?;
        let c = crate::intake::Compartment { id: receiver.compartment.clone(), dir: receiver.dir.clone(), label: crate::label::read(&receiver.dir)? };
        if c.id != c.label.compartment || !crate::ext::preview(self.config, state)?.accepted {
            return Err(CptError::refused("check the receiving kit and extension acceptance"));
        }
        if !crate::kit::configured(&receiver.root, self.config, state, &c, self.kit, version)? {
            return Err(CptError::refused("check the receiving kit version, adoption, conflicts, required definitions and required uses"));
        }
        Ok(version)
    }
}

pub(super) fn filename(opening: &str, slot: usize, reader: &str) -> String {
    let digest = audit::sha256_hex(json!([opening, slot, reader]).to_string().as_bytes());
    format!("handoff-{digest}")
}

/// Keep the opaque reference stable but retain the file type needed by CPT readers.
pub(crate) fn typed_path(legacy: &Path, source: &Path) -> PathBuf {
    match source.extension().and_then(|s| s.to_str()) {
        Some(ext) if !ext.is_empty() && ext.len() <= 16 && ext.bytes().all(|b| b.is_ascii_alphanumeric()) => legacy.with_extension(ext),
        _ => legacy.to_owned(),
    }
}

struct Plan {
    receiver: Place,
    source: PathBuf,
    dest: PathBuf,
    goal: String,
    result: PathBuf,
    reference: SourceReference,
    proof: AcceptedArtifact,
    answer: Value,
}

// Called under the sender's acceptance lock, including the final check after
// any slow approval. A re-acceptance of identical bytes changes the plan.
fn inspect(p: &Place, state: &Path, r: &Request, target: Option<&KitTarget>, sender_view: bool) -> Result<Plan, CptError> {
    let owner = &p.compartment;
    let reader = r.reader;
    if reader == owner || owner.is_common() || reader.is_common() || !crate::name::reference_ok(r.agreement) {
        return Err(CptError::usage("expected distinct work compartments and an agreement reference"));
    }
    if crate::autonomy::held(state, &[format!("compartment:{owner}"), format!("compartment:{reader}"), "decision:share".into()])?.is_some() {
        return Err(CptError::refused("handoff is held"));
    }
    let receiver = Place { root: p.root.clone(), dir: life::folder_of(&p.root, reader)?, compartment: reader.clone() };
    let w = show(p, r.work)?;
    let limit = crate::filter::MAX_CONTENT as u64;
    let proof = verify_artifact(p, &w, r.criterion, limit).map_err(CptError::refused)?;
    let source = p.dir.join(life::OUT).join(&proof.path);
    let slot = w.criteria[..r.criterion].iter().filter(|c| matches!(c, Criterion::Artifact(_))).count();
    let name = filename(&w.opened_sha256, slot, reader.as_str());
    let legacy = p.dir.join(life::SHARE).join(reader.as_str()).join(&name);
    let typed = typed_path(&legacy, &source);
    let dest = if legacy.try_exists().map_err(|_| "cannot inspect legacy handoff")? {
        if typed != legacy && typed.try_exists().map_err(|_| "cannot inspect handoff")? {
            return Err(CptError::refused("ambiguous handoff copies"));
        }
        legacy
    } else {
        typed
    };
    let agreements = crate::agreement::load(&p.root)?;
    let today = crate::clock::today(&p.root)?;
    let mut routes = agreements.iter().filter(|a| a.id == r.agreement);
    let route = routes.next().ok_or_else(|| CptError::refused("no such agreement"))?;
    if routes.next().is_some()
        || &route.owner != owner
        || &route.reader != reader
        || !route.in_force(&today)
        || !route.covers(&p.dir, &dest)
        || agreements.iter().any(|a| &a.owner == owner && a.id != route.id && a.in_force(&today) && a.covers(&p.dir, &dest))
    {
        return Err(CptError::refused("need one active agreement covering only the requested handoff route"));
    }
    let (resolved_share, d) = crate::judge(Some(reader), crate::Access::Read, &dest, &p.dir)?;
    if resolved_share.path != dest
        || resolved_share.location.root() != Some(&p.root)
        || resolved_share.location.compartment() != Some(owner)
        || !d.allowed
        || d.agreement.as_deref() != Some(r.agreement)
    {
        return Err(CptError::refused("shared destination is not readable under the requested agreement"));
    }
    if crate::origin::of_content(&p.root, &source, &proof.sha256)?.iter().any(|s| &s.owner != reader) {
        return Err(CptError::refused("artifact carries information from another compartment"));
    }
    let rel = dest.strip_prefix(&p.root).ok().and_then(Path::to_str).ok_or("invalid handoff path")?;
    crate::name::text_check("handoff path", rel, 4096)?;
    let index = crate::index::load(&p.root)?;
    let existing = if let Some(id) = index.work_by_source(reader.as_str(), &name).map_err(CptError::refused)? {
        Some(load_selected(&index, reader, Some(std::slice::from_ref(&id)))?.remove(&id).ok_or("missing referenced Work")?)
    } else {
        None
    };
    // Sender MCP may verify the original plan digest, but cannot select a kit,
    // query receiver configuration or read the receiver goal.
    let goal = if let Some(work) = existing.as_ref().filter(|_| sender_view) {
        work.goal.clone()
    } else if let Some(t) = target {
        let version = t.version(&receiver, state)?;
        format!("Use kit {} v{version} to prepare a draft from the accepted {} artifact at managed-tree path {rel} using CPT file tools. Verify the format and cite the source. Record missing inputs instead of guessing. Do not send or publish.",t.kit,t.format)
    } else {
        format!("Review the accepted artifact at managed-tree path {rel} using CPT file tools. Record the outcome and outstanding issues.")
    };
    let result = receiver.dir.join(life::WORK).join("handoffs").join(format!("{name}.md"));
    let resolved = locate(&result, &receiver.dir)?;
    if resolved.path != result || resolved.location.compartment() != Some(reader) || resolved.location.root() != Some(&p.root) {
        return Err(CptError::refused("invalid follow-up destination"));
    }
    let mut answer = json!({"managed_root":p.root,"opened_sha256":w.opened_sha256,"owner":owner,"reader":reader,"agreement":route.id,"artifact":proof,"shared":rel,"reference":name,"goal":goal,"result":result});
    let hash = audit::sha256_hex(json!([&answer, &route.path, &route.until, route.backup]).to_string().as_bytes());
    let reference = SourceReference { reference: name, sha256: hash.clone() };
    if let Some(t) = target {
        answer["target"] = json!({"kit":t.kit,"format":t.format});
    }
    answer["plan_sha256"] = json!(hash);
    answer["stage"] = json!("planned");
    answer["completed"] = json!(false);
    let published = dest.try_exists().map_err(|_| "cannot inspect shared file")?;
    if published && fingerprint_with_limit(&dest, limit).map_err(CptError::refused)?.0 != proof.sha256 {
        return Err(CptError::refused("existing shared file differs from the accepted artifact"));
    }
    answer["copy_present"] = json!(published);
    if let Some(work) = existing {
        if !published || work.source.as_ref() != Some(&reference) || work.goal != goal || work.criteria != [Criterion::Artifact(result.clone())] {
            return Err(CptError::refused("existing follow-up no longer matches this handoff, inspect it before proceeding"));
        }
        answer["stage"] = json!("linked");
        if !sender_view {
            answer["completed"] = json!(work.status == Status::Accepted && verify_artifact(&receiver, &work, 0, u64::MAX).is_ok());
            answer["follow_up"] = json!({"work":work.id,"opened_sha256":work.opened_sha256,"status":work.status,"revision":work.reworks});
        }
    }
    Ok(Plan { receiver, source, dest, goal, result, reference, proof, answer })
}

/// Read-only preview of a handoff plan under the sender's acceptance lock.
pub(crate) fn preview(p: &Place, state: &Path, r: &Request<'_>) -> Result<Value, CptError> {
    if !crate::name::id_ok(r.work) {
        return Err(CptError::usage("invalid Work id"));
    }
    let _lock = lock_acceptance(p, r.work)?;
    let raw = inspect(p, state, r, None, true)?.answer;
    let mut view = json!({});
    for key in ["owner", "reader", "agreement", "artifact", "shared", "stage", "copy_present", "plan_sha256"] {
        view[key] = raw[key].clone();
    }
    Ok(view)
}

pub fn handoff(
    p: &Place,
    state: &Path,
    r: Request<'_>,
    apply: Option<&str>,
    approve: impl FnOnce(&Path, &str) -> Result<String, CptError>,
) -> Result<Value, CptError> {
    handoff_to(p, state, r, None, apply, approve)
}

pub fn handoff_to(
    p: &Place,
    state: &Path,
    r: Request<'_>,
    target: Option<&KitTarget>,
    apply: Option<&str>,
    approve: impl FnOnce(&Path, &str) -> Result<String, CptError>,
) -> Result<Value, CptError> {
    if !crate::name::id_ok(r.work) {
        return Err(CptError::usage("invalid Work id"));
    }
    // Serialize the decision as well as the copy. Retraction takes only the
    // acceptance lock, so it can still invalidate the plan while keys run.
    let _applying = if apply.is_some() {
        let dir = p.root.join(audit::AUDIT_DIR).join("handoffs");
        crate::platform::create_private_dir(&dir).map_err(|_| "cannot prepare handoff lock")?;
        let key = audit::sha256_hex(json!([p.compartment, r.work, r.criterion, r.reader]).to_string().as_bytes());
        Some(crate::platform::lock_file(&dir.join(key))?)
    } else {
        None
    };
    let plan = {
        let _lock = lock_acceptance(p, r.work)?;
        inspect(p, state, &r, target, false)?
    };
    let Some(hash) = apply else { return Ok(plan.answer) };
    let current = |v: &Plan| if v.reference.sha256 == hash { Ok(()) } else { Err(CptError::refused("handoff changed, preview it again")) };
    current(&plan)?;
    if plan.answer["stage"] == "linked" {
        return Ok(plan.answer);
    }
    let by = approve(&plan.source, &plan.proof.sha256)?;
    let _lock = lock_acceptance(p, r.work)?;
    let checked = inspect(p, state, &r, target, false)?;
    current(&checked)?;
    if checked.answer["stage"] == "linked" {
        return Ok(checked.answer);
    }
    let dest = life::share_as(&checked.source, r.reader, &p.dir, &by, Some(&checked.proof.sha256), Some((&checked.reference.reference, &checked.dest)))?;
    if dest != checked.dest {
        return Err(CptError::refused("unexpected shared location"));
    }
    let shared = inspect(p, state, &r, target, false)?;
    current(&shared)?;
    if !dest.is_file() {
        return Err(CptError::refused("shared artifact unavailable"));
    }
    open_referenced(&shared.receiver, &shared.goal, vec![Criterion::Artifact(shared.result)], &by, shared.reference)?;
    let linked = inspect(p, state, &r, target, false)?;
    current(&linked)?;
    Ok(linked.answer)
}
