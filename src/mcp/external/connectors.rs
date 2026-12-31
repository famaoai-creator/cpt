//! At most one connector process belongs to a stdio client. References never
//! cross clients or survive a changed grant, label, connector or timeout.
use super::{ExternalServer, Live, Origin, MAX_PERCEIVE_OUTPUT_BYTES};
use crate::{
    act,
    connect::{Connections, Kind},
    external, filter,
    label::Label,
    stdio_rpc::Session,
};
use cpt_core::expiry::Phase;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const SECONDS: u64 = 300;
const STALE: &str = "connector session unavailable or changed; start a new observation and discard old references";

pub(super) struct Lease {
    id: String,
    grant: external::Grant,
    label: Label,
    connection: String,
    binding: String,
    pub(super) until: Instant,
    wire: Option<Session>,
}

fn binding(conns: &Connections, name: &str) -> Option<String> {
    let Kind::Connector(def) = conns.defs.get(name)? else { return None };
    conns.external_session.contains(name).then(|| {
        crate::audit::sha256_hex(
            json!([def, conns.reads.get(name), conns.effects.get(name), conns.spend.get(name), conns.asked_by.get(name), conns.personal.contains(name)])
                .to_string()
                .as_bytes(),
        )
    })
}

impl Lease {
    pub(super) fn valid(&self, server: &ExternalServer) -> bool {
        Instant::now() < self.until
            && server.live().is_ok_and(|l| l.grant == self.grant && l.label == self.label && server.hold_reason(&l).is_ok_and(|h| h.is_none()))
            && crate::expiry::of(&self.grant.root, &self.grant.compartment).is_ok_and(|(_, phase)| phase == Phase::Open)
            && server.config_dir.as_deref().and_then(|p| Connections::load(p).ok()).and_then(|c| binding(&c, &self.connection)).as_ref() == Some(&self.binding)
    }
}

pub(super) fn close(slot: Option<&mut Option<Lease>>, a: &Value) -> Result<String, String> {
    let slot = slot.ok_or(STALE)?;
    if !slot.as_ref().is_some_and(|l| a["session"] == l.id) {
        return Err(STALE.into());
    }
    *slot = None;
    Ok(json!({"closed":true}).to_string())
}

fn allowed(l: &Live, name: &str) -> bool {
    l.label.allow.iter().any(|x| crate::label::covers(x, name))
        && l.grant.role.as_ref().is_none_or(|role| l.label.role(role).is_ok_and(|r| r.allows(name, false)))
}

impl ExternalServer {
    pub(super) fn capabilities(&self, l: &Live, phase: Phase, writable: bool) -> Result<Value, String> {
        let g = &l.grant;
        let role = g.role.as_deref().map(|r| l.label.role(r)).transpose()?;
        let mut links = Vec::new();
        let mut truncated = false;
        let mut remaining = 32 * 1024;
        let config = self.config_dir.as_deref().and_then(|p| Connections::load(p).ok());
        if let Some(c) = &config {
            for (name, kind) in &c.defs {
                if !matches!(kind, Kind::Connector(_)) || !allowed(l, name) || c.personal.contains(name) && !l.label.personal {
                    continue;
                }
                let enabled = c.external_session.contains(name);
                let reads = c
                    .reads
                    .get(name)
                    .into_iter()
                    .flatten()
                    .filter(|tool| enabled && (tool.contains('*') || c.effects.get(name).and_then(|m| act::effect_of(m, tool)).is_none()))
                    .collect::<Vec<_>>();
                let entry = json!({"connection":name,"session_enabled":enabled,"reads":reads,
                    "effects":c.effects.get(name).cloned().unwrap_or_default()});
                let len = entry.to_string().len();
                if len > remaining {
                    truncated = true;
                    continue;
                }
                remaining -= len;
                links.push(entry);
            }
        }
        // Report availability without naming the lender, holder or hardware.
        let visible = |d: &str| role.is_none_or(|r| r.uses_device(d));
        let mut devices = l
            .label
            .devices
            .iter()
            .filter(|d| visible(d))
            .take(33)
            .map(|d| {
                let permitted = crate::device::may_use(&g.root, &g.compartment, g.role.as_deref(), d).is_ok();
                json!({"device":d,"permitted":permitted,"busy":permitted.then(||crate::device::holder(&self.state_dir,d).is_some())})
            })
            .collect::<Vec<_>>();
        let mut inputs = l.label.intake.values().filter_map(|s| s.device.as_deref()).filter(|d| visible(d)).take(33).collect::<Vec<_>>();
        truncated |= inputs.len() > 32 || devices.len() > 32;
        inputs.truncate(32);
        devices.truncate(32);
        Ok(json!({"connectors":links,"configuration_available":config.is_some(),"truncated":truncated,
            "connector_actions_allowed":phase==Phase::Open && writable && config.is_some(),"session_max_seconds":SECONDS,
            "devices":devices,"capture_sources":inputs,"direct_capture":false}))
    }

    pub(super) fn connector(&self, l: &Live, name: &str, a: &Value, slot: Option<&mut Option<Lease>>) -> Result<String, String> {
        self.require_action(l, name, "act")?;
        let g = &l.grant;
        let config = self.config_dir.as_deref().ok_or("missing config directory")?;
        let connection = a["connection"].as_str().filter(|s| crate::name::ok(s)).ok_or("invalid connection")?;
        let tool = a["tool"].as_str().filter(|s| crate::name::word_ok(s, 256)).ok_or("invalid tool")?;
        let empty = json!({});
        let args = a.get("args").unwrap_or(&empty);
        if !args.is_object() {
            return Err("'args' must be an object".into());
        }
        let read = name == "connector_read";
        let matter = a.get("matter").map(|v| v.as_str().filter(|m| !read && crate::name::id_ok(m)).ok_or("invalid matter")).transpose()?;
        if !allowed(l, connection) {
            let msg = "compartment or role does not allow the connection";
            self.audit(l, name, "act", false, Some(msg), json!({"connection":connection,"target_tool":tool}))?;
            return Err(msg.into());
        }
        // The client is no person at a terminal: a connector starts only as the person accepted
        // it. Which files changed is the operator's to see (cpt ext status), not the client's.
        let Ok(accepted) = crate::ext::require(Some(&g.root), config, &self.state_dir, false) else {
            let msg = "the operator's files wait for the person: no connector is called until they run cpt ext accept";
            self.audit(l, name, "act", false, Some(msg), json!({"connection":connection,"target_tool":tool}))?;
            return Err(msg.into());
        };
        let conns = Connections::load(config)?;
        if conns.personal.contains(connection) && !l.label.personal {
            return Err("personal connector requires a personal compartment".into());
        }
        let requested = a.get("session").map(|v| v.as_str().filter(|s| crate::name::id_ok(s)).ok_or("invalid session")).transpose()?;
        // The single-message API has no transport lifetime. Only the stdio loop
        // owns a live process. Stateless writes remain available to both.
        let mut transient = None;
        if (read || requested.is_some()) && slot.is_none() {
            return Err("connector sessions require stdio".into());
        }
        let slot = slot.unwrap_or(&mut transient);
        if read || requested.is_some() {
            self.require_egress(l, name, &Origin::new())?;
            let binding = binding(&conns, connection).ok_or("connector has no external_session opt-in")?;
            match (&*slot, requested) {
                (Some(s), Some(id))
                    if id == s.id && s.connection == connection && s.binding == binding && &s.grant == g && s.label == l.label && Instant::now() < s.until => {}
                (None, None) if read => {}
                (Some(_), None) => return Err("use the current session or close it first".into()),
                _ => return Err(STALE.into()),
            }
        } else if slot.as_ref().is_some_and(|s| s.connection == connection) {
            return Err("include the session for this connection".into());
        }
        let by = Self::actor(g);
        let mut result = if read {
            // Refused here, nothing was sent: the client's connector and its references stay.
            let checked = act::Read::check(&conns, &g.root, config, &self.state_dir, &g.compartment, connection, tool, args, &by)?;
            let mut active = match slot.take() {
                Some(s) => s,
                None => Lease {
                    id: cpt_client::random_hex(16)?,
                    grant: g.clone(),
                    label: l.label.clone(),
                    connection: connection.to_owned(),
                    binding: binding(&conns, connection).ok_or(STALE)?,
                    until: Instant::now() + Duration::from_secs(SECONDS.min(g.expires.saturating_sub(crate::clock::now_unix().max(0) as u64))),
                    wire: None,
                },
            };
            let res = checked.make(Some(&mut active.wire), &accepted)?;
            // Keep the binding until disclosure has been checked, even on a failed read.
            *slot = Some(active);
            res
        } else {
            let effect = act::declared_in(&conns, connection, tool)?;
            let wire = if requested.is_some() { Some(slot.as_mut().and_then(|s| s.wire.as_mut()).ok_or(STALE)?) } else { None };
            act::request_via(
                act::Request {
                    root: &g.root,
                    config,
                    state: &self.state_dir,
                    compartment: &g.compartment,
                    run: None,
                    connection,
                    tool,
                    args,
                    effect,
                    matter,
                    derived_from: Origin::new(),
                    by: &by,
                    ext: None,
                    now: crate::clock::now_unix(),
                },
                wire,
                &accepted,
            )?
        };
        let session_bound = read || requested.is_some();
        let pending = result["done"] == false;
        let successful = result["outcome"] == "ok";
        // After dispatch, a disclosure failure must never look like a failed write to retry.
        let payload = result.to_string();
        let disclose = payload.len() <= MAX_PERCEIVE_OUTPUT_BYTES - 1024
            && result["outcome"] != "filtered"
            && self.live().is_ok_and(|fresh| {
                &fresh.grant == g
                    && fresh.label == l.label
                    && external::check_destination(&g.root, &fresh.label, g.role.as_deref(), &g.destination, &Origin::new()).is_ok()
            })
            && filter::check(
                &g.root,
                config,
                &self.state_dir,
                &g.compartment,
                "send",
                payload.as_bytes(),
                json!({"tool":name,"connection":connection,"target_tool":tool,"grant":g.id,"destination":g.destination}),
            )
            .is_ok_and(|o| o.verdict < filter::Verdict::Hold)
            && (!session_bound || slot.as_ref().is_some_and(|s| s.valid(self)));
        if !disclose {
            result.as_object_mut().expect("act result").retain(|k, _| matches!(k.as_str(), "act" | "done" | "outcome"));
            result["answer_withheld"] = json!(true);
        }
        result["succeeded"] = json!(successful);
        let next = match (pending, result["outcome"].as_str(), disclose) {
            (true, _, _) => "await_decision",
            (false, Some("unknown"), _) if !read => "verify_before_settlement",
            (_, _, false) => "review_withheld",
            (_, Some("ok"), _) => "continue",
            _ => "inspect_failure",
        };
        result["next_action"] = json!({"kind":next,"retryable":false});
        if session_bound {
            if !successful || !disclose || slot.as_ref().is_none_or(|s| s.wire.is_none()) {
                *slot = None
            }
            if let Some(s) = slot {
                result["session"] = json!(s.id);
                result["expires_in_seconds"] = json!(s.until.saturating_duration_since(Instant::now()).as_secs());
            }
        }
        self.audit(l, name, "act", true, None, json!({"connection":connection,"target_tool":tool,"outcome":result["outcome"],"answer_withheld":!disclose}))?;
        Ok(result.to_string())
    }
}
