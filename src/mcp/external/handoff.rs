use super::*;

impl ExternalServer {
    pub(super) fn work_handoff_preview(&self, live: &Live, args: &Value) -> Result<String, CptError> {
        self.require_egress(live, "work_handoff_preview", &Origin::new())?;
        let work_id = args["work"].as_str().filter(|id| crate::name::id_ok(id)).ok_or_else(|| CptError::usage("invalid 'work' id"))?;
        let criterion = args["criterion"]
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .filter(|i| *i < work::MAX_CRITERIA)
            .ok_or_else(|| CptError::usage("invalid 'criterion' index"))?;
        let reader_raw = args["reader"].as_str().ok_or_else(|| CptError::usage("missing 'reader'"))?;
        let reader = CompartmentId::new(reader_raw).map_err(CptError::usage)?;
        let agreement = args["agreement"].as_str().filter(|id| crate::name::reference_ok(id)).ok_or_else(|| CptError::usage("invalid 'agreement' id"))?;
        let me = &live.grant.compartment;
        // Avoid probing whether an arbitrary compartment exists when no active outgoing agreement matches.
        let agreements = crate::agreement::load(&live.grant.root)?;
        let today = crate::clock::today(&live.grant.root)?;
        let mut matched = agreements.iter().filter(|a| a.id == agreement && &a.owner == me && a.reader == reader && a.in_force(&today));
        if matched.next().is_none() || matched.next().is_some() {
            let msg = "no matching active agreement for this handoff";
            let _ = self.audit(live, "work_handoff_preview", "read", false, Some(msg), json!({ "work": work_id, "agreement": agreement }));
            return Err(CptError::refused(msg));
        }
        let place = Self::place(live);
        let w = work::show(&place, work_id)?;
        let origins = self.work_origins(live, "work_handoff_preview", &w, None)?;
        let req = work::transfer::Request { work: work_id, criterion, reader: &reader, agreement };
        let raw = work::transfer::preview(&place, &self.state_dir, &req)?;
        let mut out = json!({
            "owner": raw["owner"],
            "reader": raw["reader"],
            "agreement": raw["agreement"],
            "artifact": raw["artifact"],
            "shared": raw["shared"],
            "stage": raw["stage"],
            "copy_present": raw["copy_present"],
            "plan_sha256": raw["plan_sha256"],
        });
        if raw["stage"] == "planned" {
            out["operator_preview_args"] = json!(["work", "handoff", format!("{work_id}:{criterion}"), reader.as_str(), agreement]);
            out["executable"] = json!(false);
        }
        self.audit(
            live,
            "work_handoff_preview",
            "read",
            true,
            None,
            json!({
                "work": work_id,
                "criterion": criterion,
                "reader": reader,
                "agreement": agreement,
                "stage": raw["stage"],
                "derived_from": origins,
            }),
        )?;
        Ok(pretty(&out))
    }
}
