//! Request-scoped generation policy shared by CLI and MCP.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preference {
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

#[derive(Default, Debug, PartialEq, Eq)]
pub struct GenerationOptions {
    pub action: crate::generation_jobs::Action,
    pub reference: Option<PathBuf>,
    pub source_video: Option<PathBuf>,
    pub prefer: Preference,
    pub local: bool,
    pub max_estimate_microusd: Option<u64>,
}

pub fn accepts_reference(e: &Engine) -> bool {
    e.generation_model.is_some() || generation_cli::adapter(e).and_then(|a| a.media_job(e.verb.name())).is_some_and(|job| job.accepts_reference)
}

pub fn accepts_video(e: &Engine) -> bool {
    e.generation_model.as_ref().is_some_and(|m| m.api.supports_video_edit())
}

fn remote(e: &Engine) -> bool {
    e.network || !e.hosts.is_empty()
}

impl GenerationOptions {
    pub(super) fn admit(&self, e: &Engine) -> Result<(), String> {
        if self.action != crate::generation_jobs::Action::Wait && e.generation_model.is_none() {
            return Err("asynchronous video requires an API model".into());
        }
        if self.local && remote(e) {
            return Err("network disabled for this generation".into());
        }
        if self.source_video.is_some() && !accepts_video(e) {
            return Err("engine cannot edit a source video".into());
        }
        if self.reference.is_some() && !accepts_reference(e) {
            return Err("engine cannot take a reference image".into());
        }
        if let Some(cap) = self.max_estimate_microusd.filter(|_| self.action.new_request()) {
            let estimate = e.estimate_microusd.ok_or("no per-attempt cost estimate")?;
            if estimate > cap {
                return Err("engine exceeds the estimate limit".into());
            }
        }
        Ok(())
    }

    pub(super) fn order(&self, engines: &mut [&Engine]) {
        match self.prefer {
            Preference::Ordered => {}
            Preference::Quality => engines.sort_by_key(|e| std::cmp::Reverse(e.quality_rank)),
            Preference::Local => engines.sort_by_key(|e| remote(e)),
            Preference::Cheapest => engines.sort_by_key(|e| (e.estimate_microusd.is_none(), e.estimate_microusd)),
        }
    }

    pub(super) fn check_total(&self, engines: &[&Engine]) -> Result<(), String> {
        if let Some(cap) = self.max_estimate_microusd.filter(|_| self.action.new_request()) {
            let sum = engines.iter().try_fold(0u64, |total, e| total.checked_add(e.estimate_microusd?));
            if sum.is_none_or(|v| v > cap) {
                return Err("combined generation estimates exceed the limit; narrow the engine list".into());
            }
        }
        Ok(())
    }
}

pub(super) struct Reference {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub video: bool,
}
impl Reference {
    pub fn read(path: &Path, video: bool) -> Result<Self, String> {
        let limit = if video { 64 << 20 } else { 16 << 20 };
        let data = cpt_document::read_at_most(std::fs::File::open(path).map_err(|e| e.to_string())?, limit).map_err(|e| match e.kind() {
            std::io::ErrorKind::FileTooLarge => format!("reference exceeds {} MiB", limit >> 20),
            _ => e.to_string(),
        })?;
        if video {
            if !cpt_adapter::driver::media::mp4::is_video(&data) {
                return Err("source video requires a valid MP4 container with a video track".into());
            }
            return Ok(Self { path: path.to_owned(), bytes: data, video });
        }
        let png = crate::generation_api::reference_png(data)?;
        if png.len() > limit {
            return Err("normalized reference exceeds 16 MiB".into());
        }
        Ok(Self { path: path.to_owned(), bytes: png, video })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generation_jobs::Action;

    fn engine(name: &str, extra: serde_json::Value) -> Engine {
        let mut v = serde_json::json!({"name": name, "verb": "image", "exts": ["txt"], "command": ["sh", "{in}", "{out}"]});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    fn names(engines: &[&Engine]) -> Vec<String> {
        engines.iter().map(|e| e.name.clone()).collect()
    }

    #[test]
    fn preferences_parse_only_the_three_words() {
        assert_eq!("local".parse::<Preference>(), Ok(Preference::Local));
        assert_eq!("cheapest".parse::<Preference>(), Ok(Preference::Cheapest));
        assert_eq!("quality".parse::<Preference>(), Ok(Preference::Quality));
        for bad in ["", "ordered", "Local", "fast"] {
            assert_eq!(bad.parse::<Preference>().unwrap_err(), "prefer must be local, cheapest or quality");
        }
        assert_eq!(Preference::default(), Preference::Ordered);
    }

    #[test]
    fn order_is_stable_and_follows_the_preference() {
        let a = engine("a", serde_json::json!({"network": true, "estimate_microusd": 30, "quality_rank": 1}));
        let b = engine("b", serde_json::json!({"estimate_microusd": 10}));
        let c = engine("c", serde_json::json!({"hosts": ["example.com"], "quality_rank": 5}));
        let d = engine("d", serde_json::json!({"estimate_microusd": 10, "quality_rank": 5}));
        let order = |prefer| {
            let mut v = vec![&a, &b, &c, &d];
            GenerationOptions { prefer, ..GenerationOptions::default() }.order(&mut v);
            names(&v)
        };
        assert_eq!(order(Preference::Ordered), ["a", "b", "c", "d"]);
        assert_eq!(order(Preference::Local), ["b", "d", "a", "c"]);
        assert_eq!(order(Preference::Cheapest), ["b", "d", "a", "c"]);
        assert_eq!(order(Preference::Quality), ["c", "d", "a", "b"]);
    }

    #[test]
    fn the_total_cap_counts_every_attempt_of_a_new_request() {
        let a = engine("a", serde_json::json!({"estimate_microusd": 30}));
        let b = engine("b", serde_json::json!({"estimate_microusd": 20}));
        let none = engine("n", serde_json::json!({}));
        let huge = engine("h", serde_json::json!({"estimate_microusd": u64::MAX}));
        let cap = |cap, action| GenerationOptions { max_estimate_microusd: cap, action, ..GenerationOptions::default() };
        let refused = "combined generation estimates exceed the limit; narrow the engine list";
        assert_eq!(cap(Some(50), Action::Wait).check_total(&[&a, &b]), Ok(()));
        assert_eq!(cap(Some(49), Action::Submit).check_total(&[&a, &b]), Err(refused.into()));
        assert_eq!(cap(Some(u64::MAX), Action::Wait).check_total(&[&a, &none]), Err(refused.into()));
        assert_eq!(cap(Some(u64::MAX), Action::Wait).check_total(&[&huge, &a]), Err(refused.into()));
        assert_eq!(cap(Some(0), Action::Poll("x".into())).check_total(&[&a, &none]), Ok(()));
        assert_eq!(cap(None, Action::Wait).check_total(&[&a, &none]), Ok(()));
    }

    #[test]
    fn admission_refuses_what_the_engine_cannot_do() {
        let plain = engine("p", serde_json::json!({"estimate_microusd": 10}));
        let remote = engine("r", serde_json::json!({"network": true, "estimate_microusd": 10}));
        let hosts = engine("h", serde_json::json!({"hosts": ["example.com"]}));
        let ok = GenerationOptions::default();
        assert_eq!(ok.admit(&plain), Ok(()));
        let submit = GenerationOptions { action: Action::Submit, ..GenerationOptions::default() };
        assert_eq!(submit.admit(&plain).unwrap_err(), "asynchronous video requires an API model");
        let local = GenerationOptions { local: true, ..GenerationOptions::default() };
        assert_eq!(local.admit(&plain), Ok(()));
        assert_eq!(local.admit(&remote).unwrap_err(), "network disabled for this generation");
        assert_eq!(local.admit(&hosts).unwrap_err(), "network disabled for this generation");
        let video = GenerationOptions { source_video: Some("v.mp4".into()), ..GenerationOptions::default() };
        assert_eq!(video.admit(&plain).unwrap_err(), "engine cannot edit a source video");
        let reference = GenerationOptions { reference: Some("r.png".into()), ..GenerationOptions::default() };
        assert_eq!(reference.admit(&plain).unwrap_err(), "engine cannot take a reference image");
        let cap = |cap| GenerationOptions { max_estimate_microusd: Some(cap), ..GenerationOptions::default() };
        assert_eq!(cap(10).admit(&plain), Ok(()));
        assert_eq!(cap(9).admit(&plain).unwrap_err(), "engine exceeds the estimate limit");
        assert_eq!(cap(10).admit(&hosts).unwrap_err(), "no per-attempt cost estimate");
        assert!(!accepts_reference(&plain) && !accepts_video(&plain));
    }
}
