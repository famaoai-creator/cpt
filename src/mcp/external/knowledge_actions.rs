use super::*;

impl ExternalServer {
    pub(super) fn knowledge_actions(&self, live: &Live, name: &str, a: &Value) -> Result<String, CptError> {
        let s = |k: &str| a[k].as_str().ok_or_else(|| format!("missing '{k}'"));
        let result: Result<String, String> = match name {
            "knowledge_health" => {
                self.require_egress(live, "knowledge_health", &Origin::new())?;
                let v = crate::knowledge::health_with_proposals(
                    &live.grant.root,
                    Some(&self.state_dir),
                    std::slice::from_ref(&live.grant.compartment),
                    crate::clock::now_unix(),
                )?;
                self.audit(live, "knowledge_health", "read", true, None, json!({}))?;
                Ok(pretty(&v))
            }
            "flag_knowledge" => {
                self.require_action(live, "flag_knowledge", "write")?;
                self.require_egress(live, "flag_knowledge", &Origin::new())?;
                let what = s("what")?;
                crate::name::text_check("what", what, 8_000)?;
                let opt = |k: &str| a[k].as_str().filter(|x| !x.is_empty());
                let suggestion = opt("suggestion");
                if let Some(sug) = suggestion {
                    crate::name::text_check("suggestion", sug, 8_000)?;
                }
                crate::knowledge::flag_for(
                    &live.grant.root,
                    &live.grant.compartment,
                    &format!("grant:{}", live.grant.id),
                    &Self::actor(&live.grant),
                    None,
                    Some(&live.grant.id),
                    Some(&live.grant.destination),
                    s("target")?,
                    s("kind")?,
                    what,
                    suggestion,
                    opt("sha256"),
                    crate::clock::now_unix(),
                )
            }
            "propose_knowledge" => {
                self.require_action(live, "propose_knowledge", "write")?;
                self.require_egress(live, "propose_knowledge", &Origin::new())?;
                let note = s("note")?;
                let why = s("why")?;
                crate::name::text_check("why", why, 500)?;
                let path = crate::knowledge::note_path(&live.grant.root, &live.grant.compartment, note)?;
                let note_origins = crate::origin::of_path(&live.grant.root, &path)?;
                self.require_egress(live, "propose_knowledge", &note_origins)?;
                // Audit-first, fail-closed: record before modifying proposals.
                self.audit(live, "propose_knowledge", "write", true, None, json!({ "note": note, "derived_from": note_origins }))?;
                crate::knowledge::propose(
                    &live.grant.root,
                    &self.state_dir,
                    &live.grant.compartment,
                    note,
                    why,
                    &Self::actor(&live.grant),
                    crate::clock::now_unix(),
                )
            }
            _ => unreachable!(),
        };
        Ok(result?)
    }
}
