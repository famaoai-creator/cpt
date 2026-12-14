//! How a generation request picks among engines: the caller's preference, what each
//! engine can take, and the per-attempt and combined cost caps. Pure rules over engine
//! declarations; the host builds [`Limits`] from the request and applies the answer.
use crate::Engine;

/// The order the caller prefers among usable engines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preference {
    /// The order given, else the operator's then the built-in ones.
    #[default]
    Ordered,
    Local,
    Cheapest,
    Quality,
}

impl std::str::FromStr for Preference {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "local" => Ok(Self::Local),
            "cheapest" => Ok(Self::Cheapest),
            "quality" => Ok(Self::Quality),
            _ => Err("prefer must be local, cheapest or quality".into()),
        }
    }
}

/// The engine reaches the network: open, or through named hosts.
pub fn remote(e: &Engine) -> bool {
    e.network || !e.hosts.is_empty()
}

/// The engine's API model can edit a source video.
pub fn accepts_video(e: &Engine) -> bool {
    e.generation_model.as_ref().is_some_and(|m| m.api.supports_video_edit())
}

/// Sort `engines` by `prefer`, keeping the given order among equals.
pub fn order(prefer: Preference, engines: &mut [&Engine]) {
    match prefer {
        Preference::Ordered => {}
        Preference::Quality => engines.sort_by_key(|e| std::cmp::Reverse(e.quality_rank)),
        Preference::Local => engines.sort_by_key(|e| remote(e)),
        Preference::Cheapest => engines.sort_by_key(|e| (e.estimate_microusd.is_none(), e.estimate_microusd)),
    }
}

/// What one generation request asks of every engine it may use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// Only an engine with an API model (an asynchronous video job).
    pub api_only: bool,
    /// No engine that reaches the network.
    pub local: bool,
    /// A source video goes with the prompt.
    pub source_video: bool,
    /// A reference image goes with the prompt.
    pub reference: bool,
    /// The cap on estimates, for a request that starts a new generation; `None` otherwise.
    pub max_estimate_microusd: Option<u64>,
}

impl Limits {
    /// Whether `e` may serve the request. `accepts_reference` is asked only when a
    /// reference image goes with it.
    pub fn admit(&self, e: &Engine, accepts_reference: impl FnOnce(&Engine) -> bool) -> Result<(), String> {
        if self.api_only && e.generation_model.is_none() {
            return Err("asynchronous video requires an API model".into());
        }
        if self.local && remote(e) {
            return Err("network disabled for this generation".into());
        }
        if self.source_video && !accepts_video(e) {
            return Err("engine cannot edit a source video".into());
        }
        if self.reference && !accepts_reference(e) {
            return Err("engine cannot take a reference image".into());
        }
        if let Some(cap) = self.max_estimate_microusd {
            let estimate = e.estimate_microusd.ok_or("no per-attempt cost estimate")?;
            if estimate > cap {
                return Err("engine exceeds the estimate limit".into());
            }
        }
        Ok(())
    }

    /// Every chosen engine may be attempted: their estimates together stay within the cap.
    pub fn check_total(&self, engines: &[&Engine]) -> Result<(), String> {
        if let Some(cap) = self.max_estimate_microusd {
            let sum = engines.iter().try_fold(0u64, |total, e| total.checked_add(e.estimate_microusd?));
            if sum.is_none_or(|v| v > cap) {
                return Err("combined generation estimates exceed the limit; narrow the engine list".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn engine(name: &str, extra: serde_json::Value) -> Engine {
        let mut v = json!({"name": name, "verb": "image", "exts": ["txt"], "command": ["sh", "{in}", "{out}"]});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn order_is_stable_and_follows_the_preference() {
        let a = engine("a", json!({"network": true, "estimate_microusd": 30, "quality_rank": 1}));
        let b = engine("b", json!({"estimate_microusd": 10}));
        let c = engine("c", json!({"hosts": ["example.com"], "quality_rank": 5}));
        let d = engine("d", json!({"estimate_microusd": 10, "quality_rank": 5}));
        let sorted = |prefer| {
            let mut v = vec![&a, &b, &c, &d];
            order(prefer, &mut v);
            v.iter().map(|e| e.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(sorted(Preference::Ordered), ["a", "b", "c", "d"]);
        assert_eq!(sorted(Preference::Local), ["b", "d", "a", "c"]);
        assert_eq!(sorted(Preference::Cheapest), ["b", "d", "a", "c"]);
        assert_eq!(sorted(Preference::Quality), ["c", "d", "a", "b"]);
        assert!("fast".parse::<Preference>().is_err());
    }

    #[test]
    fn limits_admit_and_total_only_what_the_request_allows() {
        let plain = engine("p", json!({"estimate_microusd": 10}));
        let open = Limits::default();
        assert_eq!(open.admit(&plain, |_| unreachable!("no reference")), Ok(()));
        let reference = Limits { reference: true, ..open };
        assert_eq!(reference.admit(&plain, |_| true), Ok(()));
        assert_eq!(reference.admit(&plain, |_| false).unwrap_err(), "engine cannot take a reference image");
        let capped = Limits { max_estimate_microusd: Some(19), ..open };
        assert_eq!(capped.admit(&plain, |_| false), Ok(()));
        assert!(capped.check_total(&[&plain, &plain]).is_err());
        assert_eq!(Limits { max_estimate_microusd: Some(20), ..open }.check_total(&[&plain, &plain]), Ok(()));
        assert_eq!(open.check_total(&[&plain, &engine("n", json!({}))]), Ok(()));
    }
}
