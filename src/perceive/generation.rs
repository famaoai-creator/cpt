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
    e.generation_model.is_some() || generation_cli::adapter(e).and_then(|a| a.media_job(e.verb.name())).is_some_and(|job| !job.reference_args.is_empty())
}

pub fn accepts_video(e: &Engine) -> bool {
    e.generation_model.as_ref().is_some_and(|m| m.api == cpt_perception::MediaApi::Videos)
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
        use std::io::Read;
        let limit = if video { 64 << 20 } else { 16 << 20 };
        let mut data = Vec::new();
        std::fs::File::open(path).map_err(|e| e.to_string())?.take(limit as u64 + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
        if data.len() > limit {
            return Err(format!("reference exceeds {} MiB", limit >> 20));
        }
        if video {
            if !crate::generation_api::mp4(&data) {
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
