//! The person's notification policy (`<config>/ext/notify.toml`, read through
//! `cpt settings notify`). Defaults lean quiet: a notification too many
//! breaks trust, while one too few can be found later in the decision log.

use serde_json::Value;
use std::collections::BTreeMap;

/// Minutes from midnight, for quiet hours and batch times.
pub type MinuteOfDay = u16;

#[derive(Debug, Clone, PartialEq)]
pub struct Policy {
    /// Fixed offset from UTC for quiet hours and batch times, in minutes.
    /// A named zone needs a tz database; the offset is what the person
    /// writes, and changing it is a settings change they accept.
    pub utc_offset_minutes: i32,
    pub quiet_start: MinuteOfDay,
    pub quiet_end: MinuteOfDay,
    pub batch_times: Vec<MinuteOfDay>,
    /// Non-urgent notifications per rolling 24 hours.
    pub daily_limit: u32,
    /// How many times one fact may be notified in total.
    pub renotify_max: u32,
    pub renotify_interval_hours: u32,
    /// A deadline this close is notified.
    pub deadline_notify_within_hours: u32,
    /// A deadline this far out is batched; farther out (and outside the window
    /// above) is not a candidate.
    pub deadline_batch_within_days: u32,
    /// A queue decision waiting this long becomes a notification.
    pub queue_notify_after_hours: u32,
    /// Per-kind base verdict the person set (`[[rule]] kind = ..., verdict = ...`).
    /// It never overrides the mandatory suppressions (hold, resolved,
    /// already notified).
    pub kind_verdicts: BTreeMap<String, String>,
    /// Where decisions go: recorded only (shadow, the default), or handed to
    /// the compartment's own channel as a send envelope (live).
    pub outlet: Outlet,
}

/// One compartment's notification route: its own channel, and the place on
/// that channel the envelope is addressed to. A fact of one compartment is
/// never sent on another compartment's channel.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub compartment: String,
    pub channel: String,
    pub to: String,
    pub carry: Carry,
}

/// How much of a notification a route takes out of the compartment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carry {
    /// Only that something waits: compartment, kind, time and delivery id.
    Bell,
    /// The fact and why now, in the words that may leave (`Candidate::outside`).
    Summary,
}

impl Carry {
    pub fn as_str(self) -> &'static str {
        match self {
            Carry::Bell => "bell",
            Carry::Summary => "summary",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outlet {
    /// False: shadow. Decisions are recorded, nothing is handed out. Live
    /// only when the person writes `mode = "live"` under `[outlet]`.
    pub live: bool,
    /// How many times handing one notification to `cpt send` is tried before
    /// it is recorded as failed. Once an envelope exists, delivery is cpt's
    /// (the person or a live `send` rule decides; cpt never posts twice).
    pub retry_max: u32,
    /// Minutes between handing attempts.
    pub retry_interval_minutes: u32,
    /// In the order the person wrote them; a compartment may have several.
    pub routes: Vec<Route>,
}

impl Default for Outlet {
    fn default() -> Outlet {
        Outlet { live: false, retry_max: 3, retry_interval_minutes: 30, routes: Vec::new() }
    }
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            utc_offset_minutes: 9 * 60,
            quiet_start: 23 * 60,
            quiet_end: 7 * 60,
            batch_times: vec![7 * 60 + 40, 14 * 60 + 40, 20 * 60 + 40],
            daily_limit: 3,
            renotify_max: 2,
            renotify_interval_hours: 24,
            deadline_notify_within_hours: 24,
            deadline_batch_within_days: 7,
            queue_notify_after_hours: 24,
            kind_verdicts: BTreeMap::new(),
            outlet: Outlet::default(),
        }
    }
}

const KEYS: &[&str] = &[
    "utc_offset",
    "quiet_hours",
    "batch_times",
    "daily_limit",
    "renotify_max",
    "renotify_interval_hours",
    "queue_notify_after_hours",
    "deadline",
    "rule",
    "outlet",
    // The store registration table; cpt reads it, the policy ignores it.
    "cpt",
];

fn minute_of_day(what: &str, s: &str) -> Result<MinuteOfDay, String> {
    let two = |part: &str| -> Option<u16> { (part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse().ok())? };
    match s.split_once(':').and_then(|(h, m)| Some((two(h)?, two(m)?))) {
        Some((h, m)) if h <= 23 && m <= 59 => Ok(h * 60 + m),
        _ => Err(format!("notify settings: {what} {s:?}: HH:MM")),
    }
}

fn offset_minutes(s: &str) -> Result<i32, String> {
    let bad = || format!("notify settings: utc_offset {s:?}: +HH:MM or -HH:MM");
    let (sign, rest) = match s.strip_prefix('+') {
        Some(r) => (1, r),
        None => (-1, s.strip_prefix('-').ok_or_else(bad)?),
    };
    let minutes = minute_of_day("utc_offset", rest).map_err(|_| bad())? as i32;
    if minutes > 14 * 60 {
        return Err(bad());
    }
    Ok(sign * minutes)
}

fn count(v: &Value, key: &str, max: u32) -> Result<Option<u32>, String> {
    match v.get(key) {
        None => Ok(None),
        Some(x) => {
            let n = x.as_u64().filter(|n| *n <= max as u64).ok_or_else(|| format!("notify settings: {key} is 0 to {max}"))?;
            Ok(Some(n as u32))
        }
    }
}

impl Policy {
    /// Parse the settings table `cpt settings notify` returns. Unknown keys
    /// are refused: a typo must not silently widen or narrow notifications.
    pub fn from_settings(v: &Value) -> Result<Policy, String> {
        let table = v.as_object().ok_or("notify settings: a table")?;
        for key in table.keys() {
            if !KEYS.contains(&key.as_str()) {
                return Err(format!("notify settings: {key} is not a setting ({})", KEYS.join(", ")));
            }
        }
        let mut p = Policy::default();
        if let Some(s) = v.get("utc_offset") {
            p.utc_offset_minutes = offset_minutes(s.as_str().ok_or("notify settings: utc_offset is a string")?)?;
        }
        if let Some(q) = v.get("quiet_hours") {
            let pair = q.as_array().filter(|a| a.len() == 2).ok_or("notify settings: quiet_hours is [\"HH:MM\", \"HH:MM\"]")?;
            p.quiet_start = minute_of_day("quiet_hours", pair[0].as_str().ok_or("notify settings: quiet_hours holds strings")?)?;
            p.quiet_end = minute_of_day("quiet_hours", pair[1].as_str().ok_or("notify settings: quiet_hours holds strings")?)?;
        }
        if let Some(b) = v.get("batch_times") {
            let list = b.as_array().filter(|a| !a.is_empty() && a.len() <= 12).ok_or("notify settings: batch_times is 1 to 12 times")?;
            let mut times = Vec::new();
            for t in list {
                times.push(minute_of_day("batch_times", t.as_str().ok_or("notify settings: batch_times holds strings")?)?);
            }
            times.sort_unstable();
            times.dedup();
            p.batch_times = times;
        }
        if let Some(n) = count(v, "daily_limit", 100)? {
            p.daily_limit = n;
        }
        if let Some(n) = count(v, "renotify_max", 10)? {
            p.renotify_max = n;
        }
        if let Some(n) = count(v, "renotify_interval_hours", 24 * 30)? {
            p.renotify_interval_hours = n;
        }
        if let Some(n) = count(v, "queue_notify_after_hours", 24 * 30)? {
            p.queue_notify_after_hours = n;
        }
        if let Some(d) = v.get("deadline") {
            let d = d.as_object().ok_or("notify settings: deadline is a table")?;
            for key in d.keys() {
                if !["notify_within_hours", "batch_within_days"].contains(&key.as_str()) {
                    return Err(format!("notify settings: deadline.{key} is not a setting (notify_within_hours, batch_within_days)"));
                }
            }
            let dv = Value::Object(d.clone());
            if let Some(n) = count(&dv, "notify_within_hours", 24 * 30)? {
                p.deadline_notify_within_hours = n;
            }
            if let Some(n) = count(&dv, "batch_within_days", 90)? {
                p.deadline_batch_within_days = n;
            }
        }
        if let Some(rules) = v.get("rule") {
            let rules = rules.as_array().filter(|a| a.len() <= 32).ok_or("notify settings: rule is a list of at most 32 tables")?;
            for r in rules {
                let table = r.as_object().ok_or("notify settings: rule is a list of tables")?;
                if let Some(key) = table.keys().find(|k| !["kind", "verdict"].contains(&k.as_str())) {
                    return Err(format!("notify settings: rule.{key} is not a setting (kind, verdict); a rule covers its kind in every compartment"));
                }
                let kind = r["kind"].as_str().ok_or("notify settings: rule.kind is a string")?;
                let verdict = r["verdict"].as_str().ok_or("notify settings: rule.verdict is a string")?;
                if !crate::candidate::Kind::ALL.iter().any(|k| k.as_str() == kind) {
                    return Err(format!("notify settings: rule.kind {kind:?}: one of {}", crate::candidate::Kind::ALL.map(|k| k.as_str()).join(", ")));
                }
                if !["notify", "batch", "silent"].contains(&verdict) {
                    return Err(format!("notify settings: rule.verdict {verdict:?}: notify, batch or silent"));
                }
                if p.kind_verdicts.insert(kind.to_owned(), verdict.to_owned()).is_some() {
                    return Err(format!("notify settings: two rules for {kind}; keep one"));
                }
            }
        }
        if let Some(outlet) = v.get("outlet") {
            p.outlet = Outlet::from_settings(outlet)?;
        }
        Ok(p)
    }

    /// How far ahead a deadline is a candidate, in seconds.
    pub fn deadline_horizon(&self) -> i64 {
        (self.deadline_batch_within_days as i64 * 86_400).max(self.deadline_notify_within_hours as i64 * 3600)
    }

    /// Local minute of day for a Unix time under the policy offset.
    pub fn local_minute(&self, unix: i64) -> MinuteOfDay {
        let local = unix + self.utc_offset_minutes as i64 * 60;
        (local.rem_euclid(86_400) / 60) as MinuteOfDay
    }

    pub fn in_quiet_hours(&self, unix: i64) -> bool {
        if self.quiet_start == self.quiet_end {
            return false;
        }
        let m = self.local_minute(unix);
        if self.quiet_start < self.quiet_end {
            m >= self.quiet_start && m < self.quiet_end
        } else {
            m >= self.quiet_start || m < self.quiet_end
        }
    }

    /// When the quiet hours `unix` lies in end.
    pub fn quiet_ends_at(&self, unix: i64) -> i64 {
        let local = unix + self.utc_offset_minutes as i64 * 60;
        let left = (self.quiet_end as i64 * 60 - local.rem_euclid(86_400)).rem_euclid(86_400);
        unix + left
    }

    /// The next batch time strictly after `unix`, as a Unix time.
    pub fn next_batch_at(&self, unix: i64) -> i64 {
        let offset = self.utc_offset_minutes as i64 * 60;
        let local = unix + offset;
        let day_start = local - local.rem_euclid(86_400);
        for t in &self.batch_times {
            let at = day_start + *t as i64 * 60 - offset;
            if at > unix {
                return at;
            }
        }
        day_start + 86_400 + self.batch_times[0] as i64 * 60 - offset
    }
}

impl Outlet {
    /// The routes of `compartment`, in the order the person wrote them.
    pub fn routes_of(&self, compartment: &str) -> Vec<&Route> {
        self.routes.iter().filter(|r| r.compartment == compartment).collect()
    }

    fn from_settings(v: &Value) -> Result<Outlet, String> {
        let table = v.as_object().ok_or("notify settings: outlet is a table")?;
        for key in table.keys() {
            if !["mode", "retry_max", "retry_interval_minutes", "route"].contains(&key.as_str()) {
                return Err(format!("notify settings: outlet.{key} is not a setting (mode, retry_max, retry_interval_minutes, route)"));
            }
        }
        let mut o = Outlet::default();
        if let Some(mode) = v.get("mode") {
            o.live = match mode.as_str() {
                Some("shadow") => false,
                Some("live") => true,
                _ => return Err("notify settings: outlet.mode is \"shadow\" or \"live\"".into()),
            };
        }
        if let Some(n) = count(v, "retry_max", 10)? {
            if n == 0 {
                return Err("notify settings: outlet.retry_max is 1 to 10".into());
            }
            o.retry_max = n;
        }
        if let Some(n) = count(v, "retry_interval_minutes", 24 * 60)? {
            if n == 0 {
                return Err("notify settings: outlet.retry_interval_minutes is 1 to 1440".into());
            }
            o.retry_interval_minutes = n;
        }
        if let Some(routes) = v.get("route") {
            let routes = routes.as_array().filter(|a| a.len() <= 64).ok_or("notify settings: outlet.route is a list of at most 64 tables")?;
            for r in routes {
                let table = r.as_object().ok_or("notify settings: outlet.route is a list of tables")?;
                if let Some(key) = table.keys().find(|k| !["compartment", "channel", "to", "carry"].contains(&k.as_str())) {
                    return Err(format!("notify settings: outlet.route.{key} is not a setting (compartment, channel, to, carry)"));
                }
                let compartment = r["compartment"].as_str().ok_or("notify settings: outlet.route.compartment is a string")?;
                let channel = r["channel"].as_str().ok_or("notify settings: outlet.route.channel is a string")?;
                let to = r["to"].as_str().ok_or("notify settings: outlet.route.to is a string")?;
                cpt_client::name::check("compartment", compartment).map_err(|e| format!("notify settings: outlet.route: {e}"))?;
                cpt_client::name::check("channel", channel).map_err(|e| format!("notify settings: outlet.route: {e}"))?;
                // As `cpt send` takes a destination: a room, or a webhook's URL.
                if to.is_empty() || !cpt_client::name::word_ok(to, 200) {
                    return Err(format!("notify settings: outlet.route.to {to:?}: the place on the channel, at most 200 characters and no spaces"));
                }
                let carry = match table.get("carry").map(Value::as_str) {
                    None | Some(Some("bell")) => Carry::Bell,
                    Some(Some("summary")) => Carry::Summary,
                    _ => return Err("notify settings: outlet.route.carry is \"bell\" (only that something waits) or \"summary\" (the fact and why too)".into()),
                };
                if o.routes_of(compartment).iter().any(|r| r.channel == channel && r.to == to) {
                    return Err(format!("notify settings: two outlet routes for {compartment} to {to:?} on {channel}; keep one"));
                }
                o.routes.push(Route { compartment: compartment.to_owned(), channel: channel.to_owned(), to: to.to_owned(), carry });
            }
        }
        if o.live && o.routes.is_empty() {
            return Err("notify settings: outlet.mode is \"live\" but no [[outlet.route]] says where notifications go; add a route or keep \"shadow\"".into());
        }
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_lean_quiet_and_unknown_keys_are_refused() {
        let p = Policy::from_settings(&json!({})).unwrap();
        assert_eq!(p.daily_limit, 3);
        assert!(Policy::from_settings(&json!({ "daily_lmit": 3 })).is_err());
        assert!(Policy::from_settings(&json!({ "rule": [{ "kind": "nope", "verdict": "notify" }] })).is_err());
    }

    #[test]
    fn times_are_two_digits_each() {
        let p = Policy::from_settings(&json!({ "utc_offset": "-03:30", "quiet_hours": ["22:05", "06:00"], "batch_times": ["07:40", "00:00"] })).unwrap();
        assert_eq!((p.utc_offset_minutes, p.quiet_start, p.quiet_end), (-210, 22 * 60 + 5, 360));
        assert_eq!(p.batch_times, [0, 460]);
        for bad in ["7:40", "07:4", "007:40", "24:00", "07:60", "+7:40", "07-40", ""] {
            assert!(Policy::from_settings(&json!({ "batch_times": [bad] })).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_rule_that_would_cover_more_than_it_says_is_refused() {
        let rule = |r: Value| Policy::from_settings(&json!({ "rule": r }));
        assert!(rule(json!([{ "kind": "deadline", "verdict": "silent" }])).is_ok());
        assert!(rule(json!([{ "kind": "deadline", "verdict": "silent", "compartment": "acme" }])).is_err());
        assert!(rule(json!([{ "kind": "deadline", "verdict": "silent" }, { "kind": "deadline", "verdict": "notify" }])).is_err());
    }

    #[test]
    fn the_outlet_is_shadow_until_the_person_writes_live_with_a_route() {
        let p = Policy::from_settings(&json!({})).unwrap();
        assert!(!p.outlet.live && p.outlet.routes.is_empty());
        let live =
            Policy::from_settings(&json!({ "outlet": { "mode": "live", "route": [{ "compartment": "acme", "channel": "ops", "to": "room" }] } })).unwrap();
        assert!(live.outlet.live && live.outlet.routes_of("acme")[0].channel == "ops");
        // Live with nowhere to send, one route twice, and a typo are all
        // refused rather than silently narrowing the outlet.
        assert!(Policy::from_settings(&json!({ "outlet": { "mode": "live" } })).is_err());
        assert!(Policy::from_settings(&json!({ "outlet": { "mode": "live", "route": [
            { "compartment": "acme", "channel": "ops", "to": "room" },
            { "compartment": "acme", "channel": "ops", "to": "room", "carry": "summary" }] } }))
        .is_err());
        assert!(Policy::from_settings(&json!({ "outlet": { "mod": "live" } })).is_err());
        assert!(Policy::from_settings(&json!({ "outlet": { "mode": "live", "retry_max": 0,
            "route": [{ "compartment": "acme", "channel": "ops", "to": "room" }] } }))
        .is_err());
    }

    #[test]
    fn a_compartment_has_several_routes_and_each_is_a_bell_unless_the_person_says_more() {
        let url = format!("https://example.com/{}", "a".repeat(180));
        let routes = |extra: Value| {
            let mut second = json!({ "compartment": "acme", "channel": "hook", "to": url });
            second.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            Policy::from_settings(&json!({ "outlet": { "mode": "live", "route": [{ "compartment": "acme", "channel": "ops", "to": "room" }, second] } }))
        };
        let carries = |p: Policy| p.outlet.routes_of("acme").iter().map(|r| r.carry).collect::<Vec<_>>();
        assert_eq!(carries(routes(json!({})).unwrap()), [Carry::Bell, Carry::Bell]);
        assert_eq!(carries(routes(json!({ "carry": "summary" })).unwrap()), [Carry::Bell, Carry::Summary]);
        for bad in [json!({ "carry": "all" }), json!({ "carry": true }), json!({ "to": "a room" }), json!({ "to": "x".repeat(201) })] {
            assert!(routes(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn quiet_hours_wrap_midnight() {
        let p = Policy::default(); // +09:00, 23:00-07:00
        let at = |h: i64| h * 3600 - 9 * 3600; // local hour h on day 0
        assert!(p.in_quiet_hours(at(23)));
        assert!(p.in_quiet_hours(at(3)));
        assert!(!p.in_quiet_hours(at(12)));
        assert!(!p.in_quiet_hours(at(7)));
        assert_eq!(p.quiet_ends_at(at(23)), at(31));
        assert_eq!(p.quiet_ends_at(at(3) + 5), at(7));
    }

    #[test]
    fn next_batch_time_is_strictly_after() {
        let p = Policy::default();
        let noon = 12 * 3600 - 9 * 3600;
        assert_eq!(p.next_batch_at(noon), 14 * 3600 + 40 * 60 - 9 * 3600);
        let late = 21 * 3600 - 9 * 3600;
        assert_eq!(p.next_batch_at(late), 86_400 + 7 * 3600 + 40 * 60 - 9 * 3600);
    }
}
