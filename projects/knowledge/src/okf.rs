//! A narrow, reproducible OKF profile for excerpts. Metadata never grants authority.
use super::Result;
use cpt_client::{files, name, sha256_hex};

const LIMIT: usize = 1024 * 1024;

pub struct Source {
    hash: String,
    lines: Vec<String>,
}

impl Source {
    pub fn read(input: impl std::io::Read) -> Result<Self> {
        let raw = files::read_string_at_most(input, LIMIT as u64)?;
        let lines: Vec<_> = raw.lines().take(10001).map(|s| s.trim_end_matches([' ', '\t']).to_owned()).collect();
        if lines.len() > 10000 || raw.chars().any(|c| name::control(c) && !matches!(c, '\r' | '\n' | '\t')) {
            return Err("expected plain text with at most 10000 lines".into());
        }
        Ok(Self { hash: sha256_hex(raw.as_bytes()), lines })
    }

    /// Match one entire paragraph. Never silently choose between competing excerpts.
    pub fn extract(&self, kind: &str, source: &str, topic: &str) -> Result<String> {
        if !name::line_ok(topic, 160) || topic.trim() != topic {
            return Err("expected a short topic without surrounding whitespace".into());
        }
        self.best(kind, source, |lines| (usize::from(lines.iter().any(|line| line.contains(topic))), topic))
    }

    pub fn best<'a>(&self, kind: &str, source: &str, score: impl Fn(&[String]) -> (usize, &'a str)) -> Result<String> {
        let mut found = None;
        let mut high = 0;
        let mut tied = false;
        let mut first = 1;
        for paragraph in self.lines.split(|line| line.trim().is_empty()) {
            if !paragraph.is_empty() {
                let (rank, title) = score(paragraph);
                if rank > high {
                    high = rank;
                    tied = false;
                    found = Some((first, first + paragraph.len() - 1, title));
                } else if rank > 0 && rank == high {
                    tied = true;
                }
            }
            first += paragraph.len() + 1;
        }
        if tied {
            return Err("multiple top paragraphs; narrow the task or use draft".into());
        }
        let (first, last, topic) = found.ok_or("no matching paragraph")?;
        self.draft(kind, topic, source, first, last)
    }

    pub fn draft(&self, kind: &str, title: &str, source: &str, first: usize, last: usize) -> Result<String> {
        if !name::id_ok(kind) {
            return Err("expected a knowledge type ID".into());
        }
        if !name::line_ok(title, 160) || !name::id_ok(source) {
            return Err("expected a short title and a source ID".into());
        }
        let excerpt = self.lines.get(first.saturating_sub(1)..last).filter(|s| first > 0 && !s.is_empty()).ok_or("invalid inclusive line range")?;
        if excerpt.iter().all(|s| s.trim().is_empty()) || excerpt.iter().any(|s| s.chars().any(name::control)) {
            return Err("empty excerpt or control character".into());
        }
        let hash = &self.hash;
        let title = serde_json::to_string(title)?;
        let mut note = format!("---\ntype: \"{kind}\"\ntitle: {title}\ncpt_profile: \"excerpt/1\"\ncpt_source: \"{source}\"\ncpt_sha256: \"{hash}\"\ncpt_first: {first}\ncpt_last: {last}\n---\n\n");
        for line in excerpt {
            note.push_str("    ");
            note.push_str(line);
            note.push('\n');
        }
        note.push_str(&format!("\n# Citations\n\n1. `{source}`, lines {first}-{last}, SHA-256 `{hash}`\n"));
        if note.len() > LIMIT {
            return Err("draft exceeds 1 MiB".into());
        }
        Ok(note)
    }

    // Rebuild from the caller's original bytes. Never follow a reference in an untrusted note.
    pub fn verified_excerpt<'a>(&self, kind: &str, source: &str, text: &'a str) -> Option<&'a str> {
        let mut lines = text.strip_prefix(&format!("---\ntype: \"{kind}\"\ntitle: "))?.lines();
        let title: String = serde_json::from_str(lines.next()?).ok()?;
        if lines.next()? != "cpt_profile: \"excerpt/1\""
            || lines.next()? != format!("cpt_source: \"{source}\"")
            || lines.next()? != format!("cpt_sha256: \"{}\"", self.hash)
        {
            return None;
        }
        let first = lines.next()?.strip_prefix("cpt_first: ")?.parse().ok()?;
        let last = lines.next()?.strip_prefix("cpt_last: ")?.parse().ok()?;
        if self.draft(kind, &title, source, first, last).ok()? != text {
            return None;
        }
        let (_, rest) = text.split_once("\n---\n")?;
        let (excerpt, _) = rest.split_once("\n# Citations\n")?;
        Some(excerpt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_excerpt_keeps_original_identity() {
        let raw = "skip\r\n# heading  \r\n---\r\n";
        let source = Source::read(raw.as_bytes()).unwrap();
        let note = source.draft("metric", "売上 \"A\"", "report", 2, 3).unwrap();
        assert!(note.contains("\n    # heading\n    ---\n\n# Citations"));
        assert!(source.verified_excerpt("metric", "report", &note).is_some());
        assert!(source.verified_excerpt("fact", "report", &note).is_none());
        assert!(source.verified_excerpt("metric", "other", &note).is_none());
        assert!(source.verified_excerpt("metric", "report", &note.replace("heading", "edited")).is_none());
        assert!(Source::read(raw.replace("skip", "edit").as_bytes()).unwrap().verified_excerpt("metric", "report", &note).is_none());
    }

    #[test]
    fn rejects_bad_inputs() {
        assert!(Source::read(&vec![b'a'; LIMIT + 1][..]).is_err());
        assert!(Source::read("a\n".repeat(10001).as_bytes()).is_err());
        let source = Source::read("a\n   \nb".as_bytes()).unwrap();
        for (a, b) in [(0, 1), (2, 1), (2, 2), (1, 4)] {
            assert!(source.draft("fact", "title", "report", a, b).is_err());
        }
        assert!(source.draft("fact", "bad\ntitle", "report", 1, 1).is_err());
        assert!(source.draft("fact", "title", "../report", 1, 1).is_err());
    }
}
