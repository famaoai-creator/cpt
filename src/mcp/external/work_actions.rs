use super::*;

impl ExternalServer {
    pub(super) fn work_actions(&self, live: &Live, name: &str, a: &Value) -> Result<String, CptError> {
        let s = |k: &str| a[k].as_str().ok_or_else(|| format!("missing '{k}'"));
        let work_id = || briefing::work_id(a);
        let work_note = || -> Result<&str, String> {
            let note = a.get("note").map(|v| v.as_str().ok_or("note must be text")).transpose()?.unwrap_or("");
            if !note.is_empty() {
                crate::name::text_check("work note", note, work::MAX_GOAL_BYTES)?;
            }
            Ok(note)
        };
        let result: Result<String, String> = match name {
            "work_show" => {
                self.require_egress(live, "work_show", &Origin::new())?;
                let w = work::show(&Self::place(live), work_id()?)?;
                let origins = self.work_origins(live, name, &w, None)?;
                self.audit(live, "work_show", "read", true, None, json!({ "work": w.id, "derived_from":origins }))?;
                Ok(pretty(&w))
            }
            "work_open" => {
                self.require_action(live, "work_open", "write")?;
                let strings = |key: &str| -> Result<Vec<String>, String> {
                    let Some(raw) = a.get(key) else { return Ok(Vec::new()) };
                    let values = raw.as_array().ok_or_else(|| format!("{key} must be an array of strings"))?;
                    if values.len() > work::MAX_CRITERIA {
                        return Err(format!("too many {key}"));
                    }
                    values.iter().map(|v| v.as_str().map(str::to_owned).ok_or_else(|| format!("{key} must contain only strings"))).collect()
                };
                let artifacts = strings("artifacts")?;
                let checks = strings("checks")?;
                let asks = strings("asks")?;
                // A conflict can disclose the id of an existing Work.
                if !artifacts.is_empty() {
                    self.require_egress(live, name, &Origin::new())?;
                }
                for art in &artifacts {
                    if art.len() > work::MAX_CRITERION_BYTES || !crate::name::line_ok(art, work::MAX_CRITERION_BYTES) {
                        return Err("invalid artifact path".into());
                    }
                    let target = crate::locate::locate(Path::new(art), &live.dir)?;
                    if !self.role_allows_write(live, &target.path)? {
                        let msg = format!("role does not allow writing {}", target.path.display());
                        let _ = self.audit(live, "work_open", "write", false, Some(&msg), json!({}));
                        return Err(CptError::refused(msg));
                    }
                }
                let mut c: Vec<Criterion> = artifacts.into_iter().map(|p| Criterion::Artifact(p.into())).collect();
                c.extend(checks.into_iter().map(Criterion::Check));
                c.extend(asks.into_iter().map(Criterion::Ask));
                let by = Self::actor(&live.grant);
                let id = work::open(&Self::place(live), s("goal")?, c, &by)?;
                self.audit(live, "work_open", "write", true, None, json!({ "work": id }))?;
                Ok(format!("opened {id}"))
            }
            "work_checkpoint" => {
                self.require_action(live, name, "write")?;
                self.require_egress(live, name, &Origin::new())?;
                let id = work_id()?;
                let mut origins = Origin::new();
                work::checkpoint(&Self::place(live), id, a["checkpoint"].clone(), &Self::actor(&live.grant), |w| {
                    origins = self.work_origins(live, name, w, None)?;
                    live.recovery.set(Recovery::CheckWork);
                    Ok(())
                })?;
                self.audit(live, name, "write", true, None, json!({"work":id,"derived_from":origins}))?;
                Ok(pretty(&json!({"id":id,"saved":true})))
            }
            "work_evidence" => {
                self.require_action(live, "work_evidence", "write")?;
                self.require_egress(live, name, &Origin::new())?;
                let id = work_id()?;
                let i = a["criterion"].as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < work::MAX_CRITERIA).ok_or("invalid criterion index")?;
                let place = Self::place(live);
                let shown = work::show(&place, id)?;
                if let Some(Criterion::Artifact(path)) = shown.criteria.get(i) {
                    if !self.role_allows_write(live, &crate::locate::locate(path, &live.dir)?.path)? {
                        let msg = "role does not allow writing this artifact";
                        self.audit(live, name, "write", false, Some(msg), json!({"work":id,"criterion":i}))?;
                        return Err(CptError::refused(msg));
                    }
                }
                let mut origins = Origin::new();
                let e = work::evidence_checked(&place, id, i, work_note()?, &Self::actor(&live.grant), |w, ev| {
                    origins = self.work_origins(live, name, w, ev.sha256.as_deref().map(|hash| (i, hash)))?;
                    Ok(())
                })?;
                self.audit(live, name, "write", true, None, json!({"work":id,"criterion":i,"derived_from":origins}))?;
                Ok(pretty(&e))
            }
            "work_write" => return self.work_write(live, a),
            "work_handoff_preview" => return self.work_handoff_preview(live, a),
            "work_deliver" => {
                self.require_action(live, "work_deliver", "write")?;
                self.require_egress(live, name, &Origin::new())?;
                let id = work_id()?;
                let mut origins = Origin::new();
                work::deliver_checked(&Self::place(live), id, work_note()?, &Self::actor(&live.grant), |w| {
                    origins = self.work_origins(live, name, w, None)?;
                    live.recovery.set(Recovery::CheckWork);
                    Ok(())
                })?;
                live.recovery.set(Recovery::Inspect);
                self.audit(live, name, "write", true, None, json!({"work":id,"derived_from":origins}))?;
                Ok(format!("{id} delivered for independent review by a person or rule"))
            }
            _ => unreachable!(),
        };
        Ok(result?)
    }
}
