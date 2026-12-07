use super::{transcribe, Cpt, Result, MAX_RESPONSE, MAX_SECONDS, SAMPLE_RATE};
use hound::WavReader;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Timeline {
    schema: String,
    vad_peak: u16,
    captures: Vec<Capture>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Capture {
    start_ms: u64,
    wav: String,
    sha256: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Activity {
    pub(super) start_ms: u64,
    pub(super) end_ms: u64,
}

pub(super) fn recording(folder: &Path, relative: &str) -> Result<PathBuf> {
    if Path::new(relative).is_absolute() {
        return Err("the recording path must be relative to the configured folder".into());
    }
    let path = folder.join(relative).canonicalize()?;
    if !path.starts_with(folder) || !path.is_file() {
        return Err("recording is outside the configured folder or is not a file".into());
    }
    Ok(path)
}

pub(super) fn activity(wav: &Path, threshold: u16) -> Result<Vec<Activity>> {
    const FRAME_MS: u64 = 20;
    const FRAME_SAMPLES: usize = SAMPLE_RATE as usize * FRAME_MS as usize / 1000;
    const HANGOVER_MS: u64 = 200;

    let mut reader = WavReader::open(wav)?;
    let duration = (u64::from(reader.duration()) * 1000).div_ceil(u64::from(SAMPLE_RATE));
    let mut samples = reader.samples::<i16>();
    let mut activity: Vec<Activity> = Vec::new();
    for start_ms in (0..duration).step_by(FRAME_MS as usize) {
        let mut peak = 0;
        for sample in samples.by_ref().take(FRAME_SAMPLES) {
            peak = peak.max(sample?.unsigned_abs());
        }
        if peak < threshold {
            continue;
        }
        let end_ms = (start_ms + FRAME_MS).min(duration);
        match activity.last_mut() {
            Some(last) if start_ms <= last.end_ms + HANGOVER_MS => last.end_ms = end_ms,
            _ => activity.push(Activity { start_ms, end_ms }),
        }
    }
    Ok(activity)
}

pub(super) fn timeline(
    settings: &Value,
    folder: &Path,
    path: &Path,
    provider: &str,
) -> Result<Value> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(64 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 64 * 1024 {
        return Err("meeting timeline exceeded 64 KiB".into());
    }
    transcribe_intervals(settings, folder, serde_json::from_slice(&bytes)?, provider)
}

pub(super) fn event(
    cpt: &Cpt,
    settings: &Value,
    folder: &Path,
    event: &str,
    provider: &str,
) -> Result<Value> {
    let evidence = event_evidence(cpt, folder, event)?;
    transcribe_evidence(settings, folder, evidence, provider)
}

fn event_evidence(cpt: &Cpt, folder: &Path, event: &str) -> Result<Value> {
    let answer = cpt.clone().in_dir(folder).call_bounded(
        &["meeting-audio", "evidence", event],
        "cpt.meeting-audio/1",
        MAX_RESPONSE,
    )?;
    let evidence = answer.value;
    if !answer.held
        || evidence["event"] != event
        || evidence["ended"] != true
        || evidence["folder"].as_str().map(Path::new) != Some(folder)
    {
        return Err(
            "event must have ended and its recording directory must match the Voice folder".into(),
        );
    }
    Ok(evidence)
}

fn transcribe_evidence(
    settings: &Value,
    folder: &Path,
    evidence: Value,
    provider: &str,
) -> Result<Value> {
    let start_ms = evidence["start_unix"]
        .as_u64()
        .and_then(|start| start.checked_mul(1000))
        .ok_or("event start missing or invalid")?;
    let end_ms = evidence["end_unix"]
        .as_u64()
        .and_then(|end| end.checked_mul(1000))
        .and_then(|end| end.checked_sub(start_ms))
        .ok_or("event end missing or invalid")?;
    let mut captures = Vec::new();
    for entry in evidence["artifacts"]
        .as_array()
        .ok_or("event artifacts missing")?
    {
        if entry["kind"] != "audio" || entry["status"] != "verified" {
            continue;
        }
        let slot_ms = entry["slot"]
            .as_u64()
            .and_then(|slot| slot.checked_mul(1000))
            .ok_or("artifact slot missing or invalid")?;
        let requested_ms = entry
            .get("capture_requested_unix_ms")
            .map(|value| value.as_u64().ok_or("invalid capture request timestamp"))
            .transpose()?
            .unwrap_or(slot_ms);
        if requested_ms < slot_ms {
            return Err("capture request predates its slot".into());
        }
        let file = entry["file"].as_str().ok_or("artifact filename missing")?;
        let sha256 = entry["sha256"]
            .as_str()
            .ok_or("artifact identity missing")?;
        captures.push(Capture {
            start_ms: requested_ms
                .checked_sub(start_ms)
                .ok_or("artifact predates meeting")?,
            wav: file.into(),
            sha256: Some(sha256.into()),
        });
    }
    let vad_peak = settings
        .get("meeting_vad_peak")
        .map_or(Some(120), Value::as_u64)
        .filter(|level| (1..=32768).contains(level))
        .ok_or("invalid meeting_vad_peak")? as u16;
    let mut output = if captures.is_empty() {
        json!({
            "schema": "cpt.meeting-timeline/1",
            "duration_ms": 0,
            "vad_peak": vad_peak,
            "captures": [],
        })
    } else {
        let manifest = Timeline {
            schema: "cpt.voice-timeline/1".into(),
            vad_peak,
            captures,
        };
        transcribe_intervals(settings, folder, manifest, provider)?
    };
    output["unrecorded_audio_ranges_ms"] = json!(unrecorded_audio_ranges(
        output["captures"]
            .as_array()
            .ok_or("transcript captures missing")?,
        end_ms,
    )?);
    output["meeting_evidence"] = evidence;
    if serde_json::to_vec(&output)?.len() > MAX_RESPONSE {
        return Err("meeting transcript and evidence exceeded 4 MiB".into());
    }
    Ok(output)
}

fn unrecorded_audio_ranges(captures: &[Value], end_ms: u64) -> Result<Vec<[u64; 2]>> {
    let mut ranges = Vec::new();
    let mut cursor = 0;
    for capture in captures {
        let start = capture["start_ms"]
            .as_u64()
            .ok_or("capture start missing")?;
        let duration = capture["duration_ms"]
            .as_u64()
            .ok_or("capture duration missing")?;
        let end = start.checked_add(duration).ok_or("capture time overflow")?;
        if start < cursor || end > end_ms {
            return Err("capture time is outside the meeting or overlaps other recordings".into());
        }
        if start > cursor {
            ranges.push([cursor, start]);
        }
        cursor = end;
    }
    if cursor < end_ms {
        ranges.push([cursor, end_ms]);
    }
    Ok(ranges)
}

fn knowledge(
    executable: &str,
    cpt: &str,
    folder: &Path,
    args: &[&str],
    schema: &str,
) -> Result<Value> {
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mut child = tokio::process::Command::new(executable)
            .arg(cpt)
            .arg(folder)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let result = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            let mut data = Vec::new();
            child
                .stdout
                .take()
                .ok_or("missing Knowledge response")?
                .take(MAX_RESPONSE as u64 + 1)
                .read_to_end(&mut data)
                .await?;
            if data.len() > MAX_RESPONSE || !child.wait().await?.success() {
                return Err("Knowledge failed or exceeded its response limit".into());
            }
            let value: Value = serde_json::from_slice(&data)?;
            if value["schema"] != schema {
                return Err("unexpected Knowledge response".into());
            }
            Ok(value)
        })
        .await;
        result.map_err(|_| "Knowledge timed out")?
    })
}

pub(super) fn memo_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace(['\r', '\n'], " ")
        .replace('\\', r"\\")
        .replace('[', r"\[")
        .replace(']', r"\]")
        .replace('`', r"\`")
}

pub(super) fn memo(
    exe: &str,
    settings: &Value,
    folder: &Path,
    id: &str,
    provider: &str,
    query: &str,
    expected_window: Option<(u64, u64)>,
) -> Result<Value> {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    if query.trim().is_empty() || query.len() > 1024 {
        return Err("meeting history query must contain 1–1024 bytes".into());
    }
    let executable = Cpt::path_setting(settings, "knowledge")?;
    let cpt = Cpt::new(exe).in_dir(folder);
    let evidence = event_evidence(&cpt, folder, id)?;
    if let Some((start, end)) = expected_window {
        if evidence["start_unix"] != start || evidence["end_unix"] != end {
            return Err("meeting evidence does not match the scheduled occurrence".into());
        }
    }
    let transcript = transcribe_evidence(settings, folder, evidence, provider)?;
    let evidence = &transcript["meeting_evidence"];
    let scope = evidence["compartment"]
        .as_str()
        .ok_or("missing meeting compartment")?;
    let start = evidence["start_unix"]
        .as_u64()
        .ok_or("missing meeting start")?;
    let reference = format!("meeting:{id}:{start}");
    let history = knowledge(
        executable,
        exe,
        folder,
        &["search", query],
        "cpt.knowledge-search/1",
    )?;
    if history["compartment"] != scope {
        return Err("history search returned another compartment".into());
    }
    let mut markdown = format!("# 会議メモ（要確認）\n\n会議 ID `{id}`\n\n## 過去の記録\n\n");
    let mut prior = Vec::new();
    for hit in history["matches"]
        .as_array()
        .ok_or("history matches missing")?
        .iter()
        .filter(|hit| hit["compartment"] == scope)
        .take(3)
    {
        let note = hit["note"].as_str().ok_or("history note missing")?;
        let hash = hit["sha256"].as_str().ok_or("history hash missing")?;
        let record = knowledge(
            executable,
            exe,
            folder,
            &["resolve", scope, note, hash, &reference],
            "cpt.knowledge-retrieval/1",
        )?;
        if record["compartment"] != scope
            || record["source"]["compartment"] != scope
            || record["source"]["note"] != note
            || record["source"]["sha256"] != hash
        {
            return Err("history revision changed or belongs to another compartment".into());
        }
        let text = record["text"].as_str().ok_or("history text missing")?;
        writeln!(markdown, "- {}（`{hash}`）", memo_text(note))?;
        for line in text.lines().take(12) {
            writeln!(
                markdown,
                "  > {}",
                memo_text(&line.chars().take(300).collect::<String>())
            )?;
        }
        prior.push(record["source"].clone());
    }
    if prior.is_empty() {
        writeln!(markdown, "関連する同一コンパートメントの記録なし")?;
    }
    let captures = transcript["captures"]
        .as_array()
        .ok_or("transcript captures missing")?;
    if let Some(summary) = settings.get("meeting_summary") {
        super::meeting_summary::render(summary, captures, &mut markdown)?;
    }
    writeln!(markdown, "\n## 今回の発言（自動文字起こし）\n")?;
    if captures.is_empty() {
        writeln!(markdown, "照合済みの音声記録なし")?;
    }
    for capture in captures {
        let source = capture["source_wav"].as_str().ok_or("source WAV missing")?;
        for track in capture["tracks"]
            .as_array()
            .ok_or("transcript tracks missing")?
        {
            for segment in track["segments"]
                .as_array()
                .ok_or("transcript segments missing")?
            {
                let text = memo_text(segment["text"].as_str().ok_or("segment text missing")?);
                writeln!(
                    markdown,
                    "- {}–{} ms（{}、`{}`） {text}",
                    segment["start_ms"],
                    segment["end_ms"],
                    track["track"].as_str().ok_or("track missing")?,
                    memo_text(source)
                )?;
            }
        }
    }
    writeln!(
        markdown,
        "\n## 記録の根拠\n\n録音の欠測枠（Unix 秒）: {}",
        evidence["missing_audio_slots"]
    )?;
    let artifacts = evidence["artifacts"]
        .as_array()
        .ok_or("artifact references missing")?;
    if artifacts
        .iter()
        .any(|artifact| artifact.get("capture_requested_unix_ms").is_some())
    {
        writeln!(
            markdown,
            "録音のない概算区間（会議開始からのミリ秒）: {}",
            transcript["unrecorded_audio_ranges_ms"]
        )?;
    }
    for artifact in artifacts {
        writeln!(
            markdown,
            "- {} `{}` `{}`（{}）",
            artifact["kind"].as_str().ok_or("artifact kind missing")?,
            memo_text(artifact["file"].as_str().ok_or("artifact file missing")?),
            artifact["sha256"].as_str().ok_or("artifact hash missing")?,
            artifact["status"]
                .as_str()
                .ok_or("artifact status missing")?
        )?;
    }
    if let Some(ocr) = settings.get("meeting_screen_ocr") {
        super::meeting_screen::render(ocr, folder, evidence, artifacts, &mut markdown)?;
    }
    let hash = format!("{:x}", Sha256::digest(markdown.as_bytes()));
    let filename = format!("{id}-{start}-memo.md");
    let path = folder.join(&filename);
    let relative = Path::new(
        evidence["work_folder"]
            .as_str()
            .ok_or("missing work folder")?,
    )
    .join(&filename);
    let relative = relative.to_str().ok_or("invalid memo artifact path")?;
    let mut staged = tempfile::NamedTempFile::new_in(folder)?;
    staged.write_all(markdown.as_bytes())?;
    match staged.persist_noclobber(&path) {
        Ok(_) => {}
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            if path.symlink_metadata()?.file_type().is_symlink() || path.canonicalize()? != path {
                return Err("existing memo artifact may not be a link".into());
            }
            verify_capture(&path, Some(&hash))?;
        }
        Err(error) => return Err(error.into()),
    }
    let opening = cpt.call_bounded(
        &[
            "work",
            "open",
            "--json",
            "--goal",
            "会議メモと録音の根拠を確認する",
            "--ref",
            &reference,
            "--source-sha256",
            &hash,
            "--artifact",
            relative,
        ],
        "cpt.work-open/1",
        1024 * 1024,
    )?;
    if !opening.held
        || opening.value["compartment"] != scope
        || opening.value["source"]["reference"] != reference
        || opening.value["source"]["sha256"] != hash
    {
        return Err("unexpected Work opening for meeting memo".into());
    }
    let work = opening.value["work"].as_str().ok_or("memo Work missing")?;
    let mut status = cpt.call(&["work", "show", work], "cpt.work/1")?.value;
    if status["status"] == "open" {
        let proof = cpt.call(&["work", "evidence", work, "0"], "cpt.work/1")?;
        if !proof.held || proof.value["sha256"] != hash {
            return Err("CPT evidence does not match the drafted memo".into());
        }
        let delivered = cpt.call(&["work", "deliver", work, "--json"], "cpt.work-deliver/1")?;
        if !delivered.held
            || delivered.value["work"] != work
            || delivered.value["status"] != "delivered"
        {
            return Err("CPT did not confirm meeting memo submission".into());
        }
        status = delivered.value;
    }
    Ok(
        json!({"schema":"cpt.meeting-memo/1","event":id,"work":work,"status":status["status"],
              "file":relative,"sha256":hash,"history":prior}),
    )
}

fn verify_capture(wav: &Path, expected: Option<&str>) -> Result<()> {
    if let Some(expected) = expected {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        let bytes = std::io::copy(
            &mut std::fs::File::open(wav)?.take(64 * 1024 * 1024 + 1),
            &mut hasher,
        )?;
        if bytes > 64 * 1024 * 1024 || format!("{:x}", hasher.finalize()) != expected {
            return Err("meeting artifact no longer matches its recorded SHA-256".into());
        }
    }
    Ok(())
}

fn transcribe_intervals(
    settings: &Value,
    folder: &Path,
    manifest: Timeline,
    provider: &str,
) -> Result<Value> {
    if manifest.schema != "cpt.voice-timeline/1"
        || !(1..=256).contains(&manifest.captures.len())
        || !(1..=32768).contains(&manifest.vad_peak)
    {
        return Err("invalid timeline schema, capture count or VAD threshold".into());
    }
    let mut intervals = Vec::with_capacity(manifest.captures.len());
    let mut previous_end = 0;
    for capture in manifest.captures {
        let wav = recording(folder, &capture.wav)?;
        let reader = WavReader::open(&wav)?;
        let duration_ms = (u64::from(reader.duration()) * 1000).div_ceil(u64::from(SAMPLE_RATE));
        let end = capture
            .start_ms
            .checked_add(duration_ms)
            .ok_or("timeline overflow")?;
        if capture.start_ms < previous_end
            || duration_ms == 0
            || end > u64::from(MAX_SECONDS) * 1000
        {
            return Err("timeline captures must be ordered, disjoint and within two hours".into());
        }
        intervals.push((capture.start_ms, duration_ms, wav, capture.sha256));
        previous_end = end;
    }

    let mut captures = Vec::with_capacity(intervals.len());
    let mut output_bytes = 0;
    for (start_ms, duration_ms, wav, sha256) in intervals {
        verify_capture(&wav, sha256.as_deref())?;
        let mut transcript = transcribe(settings, &wav, provider, Some(manifest.vad_peak))?;
        verify_capture(&wav, sha256.as_deref())?;
        if transcript["duration_ms"].as_u64() != Some(duration_ms) {
            return Err("recording duration changed while processing timeline".into());
        }
        transcript["start_ms"] = json!(start_ms);
        transcript["source_wav"] = json!(wav
            .strip_prefix(folder)?
            .to_str()
            .ok_or("invalid WAV path")?);
        for track in transcript["tracks"]
            .as_array_mut()
            .ok_or("missing tracks")?
        {
            for field in ["segments", "activity"] {
                for range in track[field]
                    .as_array_mut()
                    .ok_or("missing timeline ranges")?
                {
                    for key in ["start_ms", "end_ms"] {
                        range[key] = json!(range[key].as_u64().ok_or("missing time")? + start_ms);
                    }
                }
            }
        }
        output_bytes += serde_json::to_vec(&transcript)?.len();
        if output_bytes > MAX_RESPONSE {
            return Err("combined meeting transcript exceeded 4 MiB".into());
        }
        captures.push(transcript);
    }
    Ok(json!({
        "schema": "cpt.meeting-timeline/1",
        "duration_ms": previous_end,
        "vad_peak": manifest.vad_peak,
        "captures": captures,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_ranges_include_late_start_between_captures_and_meeting_end() {
        let captures = [
            json!({"start_ms": 1500, "duration_ms": 8000}),
            json!({"start_ms": 12000, "duration_ms": 2000}),
        ];
        assert_eq!(
            unrecorded_audio_ranges(&captures, 15000).unwrap(),
            [[0, 1500], [9500, 12000], [14000, 15000]]
        );
        assert_eq!(unrecorded_audio_ranges(&[], 15000).unwrap(), [[0, 15000]]);
        assert!(unrecorded_audio_ranges(&captures, 13000).is_err());
    }
}
