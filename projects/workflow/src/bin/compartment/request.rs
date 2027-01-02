//! An operator-supplied classification chooses the scope. Only CPT can grant access.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schema: String,
    template: Template,
    boundary: Boundary,
    what: String,
    #[serde(default)]
    select: String,
    #[serde(default)]
    create: String,
    #[serde(default)]
    task: String,
    #[serde(default)]
    llm: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    run: bool,
}

fn decode(bytes: &[u8]) -> Result<Request, &'static str> {
    let mut r: Request = serde_json::from_slice(bytes).map_err(|_| "invalid compartment request")?;
    let b = &r.boundary;
    if r.schema != "cpt.compartment-request/1"
        || ![&b.owner, &b.access, &b.retention].iter().all(|s| name::ok(s))
        || !name::line_ok(&r.what, 2048)
        || (!r.file.is_empty() && !name::line_ok(&r.file, 4096))
        || (!r.task.is_empty() && !name::dotted_ok(&r.task))
        || (!r.llm.is_empty() && !name::ok(&r.llm))
        || [&r.select, &r.create].iter().any(|s| !s.is_empty() && (!name::ok(s) || *s == "common"))
    {
        return Err("check request version, boundary, names and single-line input");
    }
    // cpt do also recognizes bare filenames. Require an explicit file in this interface.
    if r.file.is_empty() && (r.what.contains('.') || r.what.contains('/')) && std::path::Path::new(&r.what).is_file() {
        return Err("supply input paths in file");
    }
    if !r.create.is_empty() && !r.template.compartments.iter().any(|c| c.name == r.create) {
        r.template.compartments.push(Scope { name: r.create.clone(), kits: vec![], track: vec![], boundaries: vec![] });
    }
    r.template = validate(r.template)?;
    Ok(r)
}

fn resolve(r: &Request, existing: &[Value]) -> Result<String, Value> {
    let mut candidates = Vec::new();
    let mut can_create = false;
    for c in &r.template.compartments {
        if !c.boundaries.iter().all(|b| b == &r.boundary) {
            continue;
        }
        if existing.iter().any(|x| x == &c.name) {
            if !c.boundaries.is_empty() {
                candidates.push(c.name.as_str());
            }
        } else if c.name == r.create {
            can_create = true;
        }
    }
    if !r.select.is_empty() {
        if candidates.contains(&r.select.as_str()) {
            return Ok(r.select.clone());
        }
        return Err(json!({"stage":"check_boundary","candidates":candidates}));
    }
    match candidates.as_slice() {
        [one] => Ok((*one).to_owned()),
        [] if can_create => Ok(r.create.clone()),
        [] => Err(json!({"stage":"need_scope","candidates":[]})),
        _ => Err(json!({"stage":"choose_scope","candidates":candidates})),
    }
}

pub(super) fn execute(bytes: &[u8], cpt: &Cpt, apply: Option<&str>) -> Result<Value, &'static str> {
    operator(cpt)?;
    let mut r = decode(bytes)?;
    let base = read(cpt, &["guide"], "cpt.guide/1")?;
    let root = base["managed_root"].as_str().ok_or("run in a managed tree")?;
    let existing = base["compartments"].as_array().ok_or("missing compartment list")?;
    let chosen = resolve(&r, existing);
    let mut out = json!({"schema":"cpt.compartment-decision/1","run":r.run});
    let scope = match chosen {
        Ok(s) => s,
        Err(v) if apply.is_none() => {
            out["stage"] = v["stage"].clone();
            out["candidates"] = v["candidates"].clone();
            out["diagnosis"] = diagnose(r.template, cpt, &base)?;
            return Ok(out);
        }
        Err(_) => return Err("scope changed; preview again"),
    };
    let exists = existing.iter().any(|x| x == &scope);
    // Inspect only the chosen scope and its declared connections.
    r.template.handoffs.retain(|h| h.owner == scope || h.reader == scope);
    r.template.compartments.retain(|c| c.name == scope || r.template.handoffs.iter().any(|h| h.owner == c.name || h.reader == c.name));
    out["diagnosis"] = diagnose(r.template, cpt, &base)?;
    out["compartment"] = json!(scope);
    let mut args = vec!["do", "--json", "--compartment", &scope, "--what", &r.what];
    for (flag, value) in [("--llm", &r.llm), ("--file", &r.file), ("--task", &r.task)] {
        if !value.is_empty() {
            args.extend([flag, value]);
        }
    }
    if !r.run {
        args.push("--no-run");
    }
    let mut plan = read(cpt, &args, "cpt.do/1").map_err(|_| "cannot plan work; check input, scope and cpt do prerequisites")?;
    if plan["managed_root"] != root || plan.get("compartment").is_some_and(|c| c != &scope) {
        return Err("work scope changed");
    }
    let fields = plan.as_object_mut().ok_or("invalid plan")?;
    fields.remove("asked");
    fields.remove("schema");
    if !plan["stage"].is_string() {
        return Err("missing plan stage");
    }
    out["stage"] = plan["stage"].clone();
    if plan["stage"] != "ready" {
        if apply.is_some() {
            return Err("work plan no longer ready");
        }
        out["plan"] = plan;
        return Ok(out);
    }
    check_scope(&plan, root, &scope)?;
    let steps = plan["will"].as_array().ok_or("missing plan steps")?;
    let has = |kind: &str| steps.iter().any(|step| step["step"] == kind);
    if has("root") || has("compartment") == exists {
        return Err("compartment changed; preview again");
    }
    out["action"] = json!(if !exists {
        "create"
    } else if has("kit") || has("label") || has("define") {
        "update"
    } else {
        "reuse"
    });
    let core_pin = plan["plan_sha256"].as_str().filter(|s| cpt_client::is_sha256(s)).ok_or("missing CPT plan pin")?.to_owned();
    plan.as_object_mut().ok_or("invalid plan")?.remove("plan_sha256");
    if !r.run {
        plan["will"].as_array_mut().ok_or("missing steps")?.retain(|s| s["step"] != "run");
    }
    out["plan"] = plan;
    let pin = cpt_client::sha256_hex(json!({"request":cpt_client::sha256_hex(bytes),"core":core_pin,"decision":out}).to_string());
    let Some(shown) = apply else {
        out["plan_sha256"] = json!(pin);
        return Ok(out);
    };
    if shown != pin {
        return Err("request or plan changed; preview again");
    }
    args.extend(["--apply", &core_pin]);
    // A live session owns its timeout. Bound non-interactive setup and intake.
    let result = if r.run { cpt.call_bounded(&args, "cpt.do/1", 4 << 20) } else { cpt.call_within(&args, "cpt.do/1", 4 << 20, Duration::from_secs(90)) }
        .map_err(|e| match e.kind.as_str() {
            "timeout" => "application timed out; inspect setup and Work before retrying",
            "people_only" => "not delegated; inspect autonomy rules and replan",
            _ => "application failed; check autonomy and current Work before replanning",
        })?;
    let v = result.value;
    if !result.held || v["stage"] != "started" || v["compartment"] != scope || v["works"].as_array().is_none_or(Vec::is_empty) {
        return Err("work start unconfirmed; inspect Work before retrying");
    }
    Ok(json!({"schema":"cpt.compartment-decision/1","stage":"started","action":out["action"],"compartment":scope,"works":v["works"],"run":r.run}))
}

pub(super) fn operator(cpt: &Cpt) -> Result<(), &'static str> {
    cpt.require_operator("compartment request").map_err(|_| "run requests outside an agent session")?;
    if ["CPT_EXTERNAL_GRANT", "CPT_EXTERNAL_GRANT_FILE", "CPT_EXTERNAL_GRANT_KEYRING"].iter().any(|key| std::env::var_os(key).is_some()) {
        return Err("run requests outside a session or external grant");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Value {
        serde_json::from_str(include_str!("../../../examples/request.json")).unwrap()
    }

    fn choose(v: &Value, names: &[&str]) -> Result<String, Value> {
        resolve(&decode(v.to_string().as_bytes()).unwrap(), json!(names).as_array().unwrap())
    }

    #[test]
    fn reuse_beats_creation_and_ambiguous_scope_needs_an_exact_match() {
        let mut v = request();
        assert_eq!(choose(&v, &[]).unwrap(), "customer-c");
        let scopes = v["template"]["compartments"].as_array_mut().unwrap();
        let mut other = scopes[0].clone();
        other["name"] = json!("existing");
        scopes.push(other);
        assert_eq!(choose(&v, &["existing"]).unwrap(), "existing");
        let both = ["customer-c", "existing"];
        assert_eq!(choose(&v, &both).unwrap_err()["stage"], "choose_scope");
        v["select"] = json!("existing");
        assert_eq!(choose(&v, &both).unwrap(), "existing");
        v["template"]["compartments"][2]["boundaries"].as_array_mut().unwrap().push(json!({"owner":"client-c","access":"team","retention":"month"}));
        assert_eq!(choose(&v, &both).unwrap_err()["stage"], "check_boundary");
    }

    #[test]
    fn never_infer_classification_from_a_name_or_a_kit() {
        let mut v = request();
        v["template"]["compartments"][0]["boundaries"] = json!([]);
        assert_eq!(choose(&v, &["customer-c"]).unwrap_err()["stage"], "need_scope");
        v["template"]["compartments"].as_array_mut().unwrap().remove(0);
        assert_eq!(choose(&v, &["customer-c"]).unwrap_err()["stage"], "need_scope");
        for key in ["access", "retention", "owner"] {
            let mut x = request();
            x["boundary"][key] = json!("different");
            assert_eq!(choose(&x, &["customer-c"]).unwrap_err()["stage"], "need_scope");
            assert_eq!(choose(&x, &[]).unwrap_err()["stage"], "need_scope");
        }
    }

    #[test]
    fn reject_unsafe_input() {
        for (field, bad) in [
            ("create", json!("common")),
            ("select", json!("../x")),
            ("what", json!("a\nb")),
            ("what", json!("x".repeat(2049))),
            ("run", json!("true")),
            ("apply", json!(true)),
        ] {
            let mut v = request();
            v[field] = bad;
            assert!(decode(v.to_string().as_bytes()).is_err());
        }
    }
}
