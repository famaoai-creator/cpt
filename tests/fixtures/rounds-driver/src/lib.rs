//! A driver test fixture: two rounds, optional steps, and a structured payload.
//! It does no I/O; the scripts it plans write the round files.

use cpt_adapter::driver::{join, Driver, DriverDescribe, DriverOutput, Job, Plan, RoundResult, Step};
use serde_json::json;
use std::collections::BTreeMap;

struct Rounds;

fn step(tool: &str, program: &str, args: Vec<String>, optional: bool) -> Step {
    Step { tool: tool.into(), program: program.into(), args, env: BTreeMap::new(), optional }
}

fn at(job: &Job, name: &str) -> String {
    format!("{}{}{}", job.scratch, job.host.sep, name)
}

impl Driver for Rounds {
    fn describe(&self) -> DriverDescribe {
        DriverDescribe {
            name: "rounds".into(),
            verbs: vec!["listen".into()],
            exts: vec!["mp4".into()],
            tools: vec!["ffmpeg".into()],
            optional_tools: vec!["ffprobe".into(), "tesseract".into()],
            platforms: vec![],
        }
    }

    fn next(&self, job: &Job, rounds: &[RoundResult]) -> Result<Option<Plan>, String> {
        match job.options.get("mode").map(String::as_str) {
            // Keep asking for one-step rounds; the host must enforce its round bound.
            Some("many-rounds") => return Ok(Some(Plan { steps: vec![step("ffmpeg", "ffmpeg", vec![], false)], result: cpt_adapter::driver::STDOUT.into() })),
            // The round's only step is optional and writes no result.
            Some("optional-missing") if rounds.is_empty() => {
                return Ok(Some(Plan { steps: vec![step("tesseract", "tesseract", vec![], true)], result: at(job, "round1.txt") }))
            }
            // A required step succeeds but writes no result.
            Some("required-missing") if rounds.is_empty() => {
                return Ok(Some(Plan { steps: vec![step("ffmpeg", "ffmpeg", vec![], false)], result: at(job, "round1.txt") }))
            }
            // Exactly the host's round bound is legal.
            Some("eight-rounds") if rounds.len() < 8 => {
                return Ok(Some(Plan { steps: vec![step("ffmpeg", "ffmpeg", vec![], false)], result: cpt_adapter::driver::STDOUT.into() }))
            }
            Some("eight-rounds") => return Ok(None),
            Some("parent-link") if rounds.len() == 1 => {
                let link = join(job, &job.scratch, "link");
                let result = join(job, &link, "round2.txt");
                return Ok(Some(Plan { steps: vec![step("ffprobe", "ffprobe", vec![result.clone()], false)], result }));
            }
            // Eight steps fit one round, but five such rounds cross the job bound.
            Some("many-steps") => {
                return Ok(Some(Plan {
                    steps: (0..8).map(|_| step("ffmpeg", "ffmpeg", vec![], false)).collect(),
                    result: cpt_adapter::driver::STDOUT.into(),
                }))
            }
            _ => {}
        }
        match rounds.len() {
            0 => {
                let mut steps = vec![step("ffmpeg", "ffmpeg", vec![at(job, "round1.txt")], false)];
                if job.tools.contains_key("tesseract") {
                    steps.push(step("tesseract", "tesseract", vec![], true));
                }
                Ok(Some(Plan { steps, result: at(job, "round1.txt") }))
            }
            1 => {
                if job.options.get("mode").map(String::as_str) == Some("optional-missing") {
                    return Ok(None);
                }
                if rounds[0].raw != "round-one" {
                    return Err(format!("round one said {:?}, not \"round-one\"", rounds[0].raw));
                }
                if !job.tools.contains_key("ffprobe") {
                    return Ok(None);
                }
                Ok(Some(Plan { steps: vec![step("ffprobe", "ffprobe", vec![at(job, "round2.txt")], false)], result: at(job, "round2.txt") }))
            }
            _ => Ok(None),
        }
    }

    fn read_result(&self, job: &Job, rounds: &[RoundResult]) -> Result<DriverOutput, String> {
        let warnings: Vec<&str> = rounds.iter().flat_map(|round| round.warnings.iter().map(String::as_str)).collect();
        let raws: Vec<&str> = rounds.iter().map(|round| round.raw.as_str()).collect();
        let payload = match job.options.get("mode").map(String::as_str) {
            Some("bad-payload") => json!(["not", "an", "object"]),
            Some("huge-payload") => json!({"schema": "cpt.test-rounds/1", "pad": "x".repeat(cpt_adapter::driver::PAYLOAD_BYTES_MAX)}),
            _ => json!({
                "schema": "cpt.test-rounds/1",
                "rounds": raws,
                "warnings": warnings,
                "tools": job.tools.keys().collect::<Vec<_>>(),
            }),
        };
        Ok(DriverOutput { text: format!("rounds={};warnings={}", raws.join(","), warnings.len()), payload: Some(payload) })
    }
}

cpt_adapter::export_driver!(Rounds);
