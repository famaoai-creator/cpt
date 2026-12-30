//! External MCP proposal tools. Creating a proposal writes its own audited proposal event;
//! these actions add no second copy of the proposed text or hash.

use super::*;

impl ExternalServer {
    pub(super) fn proposal_actions(&self, live: &Live, name: &str, a: &Value) -> Result<String, CptError> {
        let s = |k: &str| required_text(a, k);
        let result: Result<String, String> = match name {
            "propose_mcp_setup" => {
                self.allow_proposal(live, "propose_mcp_setup")?;
                crate::mcp::setup_proposal::propose(
                    &live.grant.root,
                    &self.state_dir,
                    self.config_dir.as_deref(),
                    &live.grant.compartment,
                    &Self::actor(&live.grant),
                    a,
                )
            }
            "propose_autonomy" => {
                self.allow_proposal(live, "propose_autonomy")?;
                let rules = s("rules")?;
                let why = s("why")?;
                crate::name::text_check("why", why, 500)?;
                crate::proposal::rules_scoped_to(rules, &live.grant.compartment)?;
                let config = self.config_dir.as_deref().ok_or("missing config")?;
                let (g, by, now) = (&live.grant, Self::actor(&live.grant), crate::clock::now_unix());
                let not_saved = match crate::proposal::save_shadow(&g.root, config, &self.state_dir, &g.compartment, &g.destination, rules, why, &by, now)? {
                    Ok(saved) => {
                        let ids: Vec<&str> = saved.iter().map(|s| s.id.as_str()).collect();
                        let behind: String = saved
                            .iter()
                            .filter_map(|s| s.behind.as_ref().map(|b| format!("\n{b} is asked before {}: this one records only what {b} does not take", s.id)))
                            .collect();
                        return Ok(format!(
                            "saved in the shadow as {}: it decides nothing. What it would decide is recorded beside what the person decides; only the person makes it live (cpt autonomy mode <id> live, or the console){behind}",
                            ids.join(", ")
                        ));
                    }
                    Err(why) => why,
                };
                let p = crate::proposal::propose_policy(&g.root, config, &self.state_dir, &g.compartment, rules, why, &by, now)?;
                crate::queue::sync(&g.root, &self.state_dir, now)?;
                Ok(format!(
                    "proposed as {}: it waits in the person's queue for apply or reject; no rule is active until then (not saved in the shadow at once: {not_saved})",
                    p.id
                ))
            }
            "propose_label_change" => {
                self.allow_proposal(live, "propose_label_change")?;
                let text = s("text")?;
                let why = s("why")?;
                crate::name::text_check("why", why, 500)?;
                let p = crate::proposal::propose_label(
                    &live.grant.root,
                    &self.state_dir,
                    live.grant.compartment.as_str(),
                    text,
                    why,
                    &Self::actor(&live.grant),
                    crate::clock::now_unix(),
                )?;
                crate::queue::sync(&live.grant.root, &self.state_dir, crate::clock::now_unix())?;
                Ok(format!("proposed as {}: it waits in the person's queue for apply or reject; the label is unchanged until then", p.id))
            }
            "propose_extension_grant" => {
                self.allow_proposal(live, "propose_extension_grant")?;
                let name = s("name")?;
                let text = s("text")?;
                let why = s("why")?;
                crate::name::text_check("why", why, 500)?;
                let config = self.config_dir.as_deref().ok_or("missing config")?;
                let p = crate::proposal::propose_ext(
                    &live.grant.root,
                    config,
                    &self.state_dir,
                    &live.grant.compartment,
                    name,
                    text,
                    why,
                    &Self::actor(&live.grant),
                    crate::clock::now_unix(),
                )?;
                crate::queue::sync(&live.grant.root, &self.state_dir, crate::clock::now_unix())?;
                Ok(format!("proposed as {}: it waits in the person's queue for apply or reject; nothing is active until then", p.id))
            }
            _ => unreachable!(),
        };
        Ok(result?)
    }

    /// A proposal writes only the person's local queue, but it is still a write-like action:
    /// holds and read-only roles stop it, and direct use requires egress to this destination.
    fn allow_proposal(&self, live: &Live, name: &str) -> Result<(), String> {
        self.require_action(live, name, "write")?;
        self.require_egress(live, name, &Origin::new())
    }
}
