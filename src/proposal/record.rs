//! What the audit log says of a proposal when it is made, and whether a stored one is still that.
use super::{def_relative, ext_relative, label_file, sha, Proposal, What};
use serde_json::{json, Value};
use std::path::Path;

pub(super) fn proposal_event(root: &Path, p: &Proposal) -> Result<Value, String> {
    let mut event = json!({"proposal":p.id, "compartment":p.compartment, "allowed":true,
        "sha256":sha(&p.text), "before_sha256":p.base_sha256, "by":p.by});
    if p.what == What::Ext {
        let name = p.ext.as_deref().ok_or("missing extension name")?;
        event["tool"] = "cpt ext".into();
        event["access"] = "ext".into();
        event["event"] = "ext-proposed".into();
        event["extension"] = name.into();
        event["file"] = ext_relative(name).into();
    } else {
        event["tool"] = "cpt proposal".into();
        event["access"] = "proposal".into();
        event["event"] = "proposed".into();
        event["what"] = p.what_word().into();
        if let Some(change) = &p.change {
            event["change"] = json!(change);
        }
        event["file"] = match p.what {
            What::Label => {
                let file = label_file(root, &p.compartment)?;
                file.strip_prefix(root).unwrap_or(&file).to_string_lossy().into_owned().into()
            }
            What::Def => {
                let (h, file) = def_relative(root, p)?;
                event["type"] = h.kind.into();
                event["name"] = h.name.into();
                file.into()
            }
            What::Policy => crate::autonomy::POLICY_FILE.into(),
            What::Mcp => "external-mcp".into(),
            What::Frame => crate::frame::relative(&p.compartment).into(),
            What::Ext => unreachable!("extension grants are handled above"),
        };
    }
    Ok(event)
}

/// The caller selects the proposal by canonical tree identity. Only that tree's
/// audit may establish the target, version and content of the pending decision.
pub(super) fn audited(root: &Path, p: &Proposal) -> Result<bool, String> {
    if (p.what == What::Ext) != p.ext.is_some() {
        return Ok(false);
    }
    let expected = proposal_event(root, p)?;
    let mut actual = None;
    crate::audit::each(root, &mut |e| {
        if (e["event"] == "proposed" || e["event"] == "ext-proposed") && e["proposal"] == p.id {
            actual = Some(e);
        }
        Ok(true)
    })?;
    Ok(actual.is_some_and(|e| expected.as_object().unwrap().iter().all(|(key, value)| e.get(key) == Some(value))))
}
