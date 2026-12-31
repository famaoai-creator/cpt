//! Local concept matching and revision-specific review policy. Nothing here grants access.
use super::{json, Result, Value};
use cpt_client::{days_of, files, name, now_unix, sha256_pin};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    owner: String,
    note: String,
    sha256: String,
    as_of: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    concepts: Vec<Vec<String>>,
    max_age_days: u32,
    #[serde(default)]
    reviewed: Vec<Review>,
}

pub struct Analysis {
    concepts: Vec<Vec<String>>,
    reviews: BTreeMap<(String, String), (String, i64)>,
    max_age: i64,
    today: i64,
    wanted: Vec<usize>,
    index: Option<std::cell::RefCell<Index>>,
}

impl Analysis {
    pub fn load(path: &str, task: Option<&str>) -> Result<Self> {
        let bytes = files::read_file_at_most(Path::new(path), 256 * 1024)?;
        Self::parse(&bytes, task, now_unix().div_euclid(86400))
    }

    pub(super) fn parse(bytes: &[u8], task: Option<&str>, today: i64) -> Result<Self> {
        let mut p: Policy = serde_json::from_slice(bytes)
            .map_err(|e| format!("invalid policy at line {}, column {}; check concepts, max_age_days and reviewed", e.line(), e.column()))?;
        if !(1..=32).contains(&p.concepts.len()) || p.reviewed.len() > 512 || p.max_age_days > 36500 {
            return Err("expected 1-32 concepts, up to 512 reviews and 0-36500 days".into());
        }
        let mut seen = BTreeSet::new();
        for group in &mut p.concepts {
            if !(1..=8).contains(&group.len()) {
                return Err("expected 1-8 terms per concept".into());
            }
            for term in group {
                *term = term.to_lowercase();
                if !name::line_ok(term, 64) || term.trim() != term || !seen.insert(term.clone()) {
                    return Err("expected distinct short concept terms".into());
                }
            }
        }
        let mut reviews = BTreeMap::new();
        for (i, r) in p.reviewed.into_iter().enumerate() {
            let day = days_of(&r.as_of).ok_or_else(|| format!("reviewed[{i}].as_of must be a valid YYYY-MM-DD date"))?;
            let pin = sha256_pin(&r.sha256).ok_or_else(|| format!("reviewed[{i}].sha256 must be the 64 hex digits of the note revision"))?;
            if !name::ok(&r.owner) || !name::line_ok(&r.note, 512) {
                return Err(format!("invalid owner or note in reviewed[{i}]").into());
            }
            if reviews.insert((r.owner, r.note), (pin, day)).is_some() {
                return Err(format!("duplicate owner and note in reviewed[{i}]").into());
            }
        }
        let mut a = Self { concepts: p.concepts, reviews, max_age: p.max_age_days.into(), today, wanted: vec![], index: Default::default() };
        if let Some(task) = task {
            a.set_task(task)?;
        }
        Ok(a)
    }

    pub fn validate(bytes: &[u8]) -> Result<()> {
        if bytes.len() > 256 * 1024 {
            return Err("updated policy exceeds 256 KiB".into());
        }
        Self::parse(bytes, None, now_unix().div_euclid(86400)).map(|_| ())
    }

    pub fn enable_index(&mut self) {
        self.index = Some(Default::default());
    }

    pub fn set_task(&mut self, task: &str) -> Result<()> {
        if !name::line_ok(task, 512) {
            return Err("expected a single-line task of 1 to 512 characters".into());
        }
        self.wanted = self.identify(task);
        if self.wanted.is_empty() {
            return Err("task matches no configured concept; add a term to the policy or use search".into());
        }
        Ok(())
    }

    fn identify(&self, text: &str) -> Vec<usize> {
        let lower = text.to_lowercase();
        (0..self.concepts.len()).filter(|&i| self.has_concept(&lower, i)).collect()
    }

    fn has_concept(&self, lower: &str, i: usize) -> bool {
        self.concepts[i].iter().any(|s| contains_term(lower, s))
    }

    fn score(&self, found: &[usize]) -> usize {
        self.wanted.iter().filter(|i| found.contains(i)).count()
    }

    pub fn paragraph_score(&self, lines: &[String]) -> (usize, &str) {
        // Extraction needs only the task's concepts. Terms cannot span a line break.
        let lower = lines.join("\n").to_lowercase();
        let mut matched = self.wanted.iter().copied().filter(|&i| self.has_concept(&lower, i));
        match matched.next() {
            Some(i) => (1 + matched.count(), &self.concepts[i][0]),
            None => (0, ""),
        }
    }

    /// Compare one claim to one chosen line. A match is evidence for review, never approval.
    pub fn check_claim(&self, owner: &str, note: &str, hash: &str, source: &str, claim: &str) -> Result<Value> {
        let (status, _) = self.assessment(&(owner.into(), note.into()), hash);
        if status != "current" {
            return Err(format!("claim check requires a current reviewed revision ({status})").into());
        }
        if !name::line_ok(claim, 2048) || claim.trim().is_empty() || source.trim().is_empty() || source.len() > 8192 {
            return Err("expected a nonempty single claim and a short source line".into());
        }
        let from = self.identify(source);
        let to = self.identify(claim);
        let shared = to.iter().filter(|term| from.contains(term)).count();
        let verdict = if source.trim() == claim.trim() {
            "exact"
        } else if shared == 0 {
            "insufficient"
        } else if quantities(source) != quantities(claim) {
            "quantity_mismatch"
        } else if polarity(source) != polarity(claim) {
            "polarity_mismatch"
        } else if shared >= 2 && shared == to.len() && shared == from.len() {
            "possible_paraphrase"
        } else {
            "insufficient"
        };
        Ok(json!({"verdict":verdict,"shared_concepts":shared,"requires_review":true}))
    }

    fn assessment(&self, key: &(String, String), hash: &str) -> (&'static str, Option<i64>) {
        let Some((pin, day)) = self.reviews.get(key) else { return ("unreviewed", None) };
        if hash != pin {
            return ("changed", None);
        }
        let age = self.today - day;
        let status = if age < 0 {
            "future"
        } else if age > self.max_age {
            "stale"
        } else {
            "current"
        };
        (status, Some(age))
    }
}

// Preserve signs, decimal separators, units and order. Do not silently convert quantities.
fn quantities(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    let normalized = text.replace('％', "%").replace(['−', '－'], "-").replace('＋', "+");
    let mut chars = normalized.chars().peekable();
    while let Some(ch) = chars.next() {
        let mut token = String::new();
        if matches!(ch, '+' | '-' | '¥' | '￥' | '$' | '€' | '£') {
            token.push(ch);
            while chars.next_if(|c| c.is_whitespace()).is_some() {}
            if !chars.peek().is_some_and(|c| c.is_numeric()) {
                continue;
            }
        } else if ch.is_numeric() {
            token.push(ch);
        } else {
            continue;
        }
        while let Some(c) = chars.next_if(|c| c.is_numeric() || matches!(c, '.' | ',')) {
            token.push(c);
        }
        while token.ends_with(['.', ',']) {
            token.pop();
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        while let Some(unit) = chars.next_if(|c| matches!(c, '%' | '円' | '倍' | '万' | '億' | '人' | '千' | '兆' | '件' | '年' | '月' | '日')) {
            token.push(unit);
        }
        result.push(token);
    }
    result
}

fn polarity(text: &str) -> [bool; 3] {
    let lower = text.to_lowercase();
    let any = |terms: &[&str]| terms.iter().any(|t| contains_term(&lower, t));
    [
        any(&["not", "never", "no", "ない", "なし", "未公表", "ません"]),
        any(&["増加", "上昇", "伸び", "増", "rose", "up", "grew", "increased"]),
        any(&["減少", "低下", "下落", "減", "fell", "down", "declined", "decreased"]),
    ]
}

// Treat ASCII words as units (e.g. AI must not match paid), while allowing
// Japanese particles directly adjacent to a term.
fn contains_term(text: &str, term: &str) -> bool {
    let word = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
    let bytes = text.as_bytes();
    text.match_indices(term).any(|(i, _)| {
        let end = i + term.len();
        !(i > 0 && word(&bytes[i - 1]) && word(&bytes[i]) || end < bytes.len() && word(&bytes[end - 1]) && word(&bytes[end]))
    })
}

// One dictionary and scope per stream. No text, provenance, or decisions are cached.
#[derive(Default)]
struct Index {
    entries: BTreeMap<(String, String), Features>,
}

struct Features {
    hash: String,
    concepts: Vec<usize>,
    links: BTreeSet<String>,
}

struct Node {
    features: Features,
    provenance: Vec<u8>,
}

#[derive(Default)]
pub struct Graph {
    notes: BTreeMap<(String, String), Node>,
    bytes: usize,
    reused: usize,
}

impl Graph {
    pub fn add(&mut self, a: &Analysis, owner: String, note: String, hash: String, text: &str, provenance: Vec<Value>) -> Result<()> {
        // Bound retained provenance by serialized size, even for deeply nested JSON.
        let provenance = serde_json::to_vec(&provenance)?;
        self.bytes += text.len() + note.len() + provenance.len();
        if !name::line_ok(&note, 512) {
            return Err("invalid snapshot note name".into());
        }
        if self.notes.len() >= 512 || self.bytes > 32 * 1024 * 1024 {
            return Err("graph exceeds 512 notes or 32 MiB".into());
        }
        if cpt_client::sha256_hex(text.as_bytes()) != hash {
            return Err("snapshot content hash mismatch".into());
        }
        let key = (owner, note);
        let cached = a.index.as_ref().and_then(|index| index.borrow_mut().entries.remove(&key)).filter(|f| f.hash == hash);
        let features = if let Some(features) = cached {
            self.reused += 1;
            features
        } else {
            let (body, links) = markdown(&key.1, text)?;
            Features { hash, concepts: a.identify(&body), links }
        };
        let node = Node { features, provenance };
        if self.notes.insert(key, node).is_some() {
            return Err("duplicate snapshot note".into());
        }
        Ok(())
    }

    pub fn finish(self, a: &Analysis, scope: String) -> Result<Value> {
        let mut index = a.index.as_ref().map(|index| index.borrow_mut());
        if let Some(index) = index.as_mut() {
            index.entries.clear();
        }
        let mut nodes = vec![];
        let mut edges = vec![];
        let mut ranked = vec![];
        let mut relevant = BTreeMap::new();
        let ids: BTreeMap<_, _> = self.notes.keys().cloned().enumerate().map(|(i, k)| (k, i)).collect();
        for (i, (key, n)) in self.notes.into_iter().enumerate() {
            let Node { features: n, provenance } = n;
            let (status, age) = a.assessment(&key, &n.hash);
            let score = a.score(&n.concepts);
            let (owner, note) = key;
            for link in &n.links {
                if let Some(target) = ids.get(&(owner.clone(), link.clone())) {
                    edges.push(json!({"from":i,"to":target}));
                }
            }
            let concepts: Vec<_> = n.concepts.iter().map(|&c| &a.concepts[c][0]).collect();
            nodes.push(json!({"compartment":owner,"note":note,"sha256":n.hash,"status":status,"age_days":age,"concepts":concepts,"score":score}));
            if let Some(index) = index.as_mut() {
                index.entries.insert((owner, note), n);
            }
            if score > 0 {
                *relevant.entry(status).or_insert(0usize) += 1;
            }
            if status == "current" && score > 0 {
                ranked.push((std::cmp::Reverse(score), age, i, provenance));
            }
        }
        ranked.sort_by_key(|r| (r.0, r.1, r.2));
        let eligible = ranked.len();
        let hits: Vec<_> = ranked
            .into_iter()
            .take(20)
            .map(|(_, _, i, derived)| {
                let mut hit = nodes[i].clone();
                hit["derived_from"] = serde_json::from_slice(&derived)?;
                Ok(hit)
            })
            .collect::<Result<_>>()?;
        let mut answer = json!({"schema":"cpt.knowledge-search/1","compartment":scope,"scanned":nodes.len(),"graph":{}});
        answer["matches"] = Value::Array(hits);
        answer["graph"]["nodes"] = Value::Array(nodes);
        answer["graph"]["links"] = Value::Array(edges);
        answer["graph"]["reused"] = json!(self.reused);
        if !a.wanted.is_empty() {
            answer["selection"] = json!({"concepts":a.wanted.iter().map(|&i|&a.concepts[i][0]).collect::<Vec<_>>(),
                "relevant_by_status":relevant, "eligible":eligible, "truncated":eligible>20});
        }
        Ok(answer)
    }
}

// Keep the original byte hash above. Only normalize the view used for ranking.
fn markdown(note: &str, text: &str) -> Result<(String, BTreeSet<String>)> {
    let normalized = text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n");
    let body = normalized.strip_prefix("---\n").and_then(|s| s.split_once("\n---\n")).map_or(normalized.as_str(), |(_, b)| b);
    let mut searchable = String::with_capacity(body.len());
    let mut links = BTreeSet::new();
    let prefix = note.rsplit_once('/').map_or("", |(dir, _)| &note[..=dir.len()]);
    let mut fence = None;
    for line in body.lines() {
        let trimmed = line.trim_start_matches(' ');
        let marker = trimmed.chars().next().filter(|c| matches!(c, '`' | '~') && line.len() - trimmed.len() <= 3);
        if let Some(mark) = marker {
            let rest = trimmed.trim_start_matches(mark);
            let width = trimmed.len() - rest.len();
            match fence {
                Some((start, n)) if start == mark && width >= n && rest.trim().is_empty() => {
                    fence = None;
                    continue;
                }
                None if width >= 3 => fence = Some((mark, width)),
                _ => {}
            }
        }
        if fence.is_some() {
            continue;
        }
        if trimmed.trim_end() == "# Citations" && line.len() - trimmed.len() <= 3 {
            break;
        }
        // List references describe relationships, not claims in this note.
        if let Some((_, target)) =
            line.strip_prefix("- [").or_else(|| line.strip_prefix("* [")).and_then(|s| s.strip_suffix(')')).and_then(|s| s.split_once("]("))
        {
            if target.ends_with(".md") && !target.contains(['/', '\\', ':']) && name::line_ok(target, 256) {
                links.insert(format!("{prefix}{target}"));
                if links.len() > 32 {
                    return Err("more than 32 distinct local links in one note".into());
                }
            }
            continue;
        }
        searchable.push_str(line);
        searchable.push('\n');
    }
    Ok((searchable, links))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::okf::Source;

    #[test]
    fn claims_preserve_numbers_polarity_and_review_boundaries() {
        let mut p = policy();
        let hash = "b".repeat(64);
        p["reviewed"] = json!([{"owner":"team","note":"n.md","sha256":hash,"as_of":"1970-01-01"}]);
        let a = Analysis::parse(&serde_json::to_vec(&p).unwrap(), None, 0).unwrap();
        let compare = |claim: &str| a.check_claim("team", "n.md", &hash, "Revenue growth 17%", claim).unwrap();
        assert_eq!(compare("売上成長率17％")["verdict"], "possible_paraphrase");
        assert_eq!(compare("Revenue growth 17%")["verdict"], "exact");
        assert_eq!(compare("売上成長率-17%")["verdict"], "quantity_mismatch");
        assert_eq!(compare("売上成長率− 17％")["verdict"], "quantity_mismatch");
        assert_ne!(quantities("17万円"), quantities("17万人"));
        assert_ne!(quantities("$17"), quantities("€17"));
        assert_ne!(quantities("2026年3月"), quantities("2026年3日"));
        assert_eq!(compare("売上成長率17円")["verdict"], "quantity_mismatch");
        assert_eq!(compare("売上成長率17%ではない")["verdict"], "polarity_mismatch");
        assert_eq!(compare("revenue 17%")["verdict"], "insufficient");
        assert!(a.check_claim("team", "other.md", &hash, "a", "a").is_err());
        assert!(a.check_claim("team", "n.md", &hash, "a", "a\nb").is_err());
    }

    fn policy() -> Value {
        json!({"concepts":[["売上","revenue"],["成長率","growth"]],"max_age_days":2})
    }

    fn parse(p: Value) -> Result<Analysis> {
        Analysis::parse(&serde_json::to_vec(&p)?, Some("売上の成長率"), days_of("2024-03-01").unwrap())
    }

    #[test]
    fn exact_and_repeated_terms_do_not_outweigh_distinct_concepts() {
        assert!(!contains_term("paid", "ai"));
        assert!(contains_term("生成aiの費用", "ai"));
        let a = parse(policy()).unwrap();
        let best = |s: &str| Source::read(s.as_bytes()).unwrap().best("metric", "source", |p| a.paragraph_score(p));
        let draft = best("売上売上\n\n売上\n\nRevenue\nGROWTH").unwrap();
        assert!(draft.contains("cpt_first: 5\ncpt_last: 6"));
        assert!(best("売上\n\nRevenue").is_err());
        assert!(best("unrelated").is_err());
        assert!(best("growth").unwrap().contains("title: \"成長率\""));
    }

    #[test]
    fn age_is_inclusive_and_review_is_bound_to_owner_path_and_revision() {
        let key = ("team".to_owned(), "a.md".to_owned());
        let hash = cpt_client::sha256_hex("a");
        for (date, expected) in [("2024-02-28", "current"), ("2024-02-27", "stale"), ("2024-03-02", "future")] {
            let mut p = policy();
            let review = json!({"owner":"team","note":"a.md","sha256":hash,"as_of":date});
            p["reviewed"] = json!([review]);
            let a = parse(p.clone()).unwrap();
            assert_eq!(a.assessment(&key, &hash).0, expected);
            assert_eq!(a.assessment(&key, "other").0, "changed");
            assert_eq!(a.assessment(&("common".into(), "a.md".into()), &hash).0, "unreviewed");
            p["reviewed"] = json!([review, review]);
            assert!(parse(p).is_err());
        }
    }

    #[test]
    fn scoped_graph_omits_dangling_targets_and_does_not_promote_neighbors() {
        let mut a = parse(policy()).unwrap();
        let mut graph = Graph::default();
        for (owner, name, body) in [
            ("team", "a.md", "Revenue\n- [b](b.md)\n- [c](private.md)\n- [url](https://x)"),
            ("team", "b.md", "Growth\n- [back](a.md)"),
            ("common", "private.md", "Revenue Growth"),
            ("team", "c.md", "---\ntitle: Growth\n---\nother\n# Citations\nRevenue"),
            ("team", "d.md", "Revenue Growth"),
        ] {
            let hash = cpt_client::sha256_hex(body);
            if name != "b.md" {
                a.reviews.insert((owner.into(), name.into()), (hash.clone(), a.today - if owner == "common" { 4 } else { 0 }));
            }
            graph.add(&a, owner.into(), name.into(), hash, body, vec![]).unwrap();
        }
        let answer = graph.finish(&a, "team".into()).unwrap();
        assert_eq!(answer["graph"]["links"], json!([{"from":1,"to":2},{"from":2,"to":1}]));
        assert_eq!(answer["matches"].as_array().unwrap().len(), 2);
        assert_eq!(answer["matches"][0]["note"], "d.md");
        assert_eq!(answer["matches"][1]["note"], "a.md");
        assert!(!answer.to_string().contains("https://"));
    }

    #[test]
    fn invalid_policy_or_corrupt_snapshot_fails_closed() {
        let mut p = policy();
        p["concepts"] = json!([["Growth"], ["growth"]]);
        assert!(parse(p).is_err());
        assert!(Analysis::parse(&serde_json::to_vec(&policy()).unwrap(), Some("unknown"), 0).is_err());
        let mut g = Graph::default();
        assert!(g.add(&parse(policy()).unwrap(), "team".into(), "a.md".into(), "0".repeat(64), "body", vec![]).is_err());
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;

    #[test]
    fn markdown_ignores_metadata_citation_code_and_reference_only_matches() {
        let raw =
            "\u{feff}---\r\ntitle: Revenue\r\n---\r\nBody\r\n- [Revenue](revenue.md)\r\n  ~~~~\r\n~~~\r\n- [fake](fake.md)\r\n~~~~\r\n# Citations\r\nRevenue";
        let (body, links) = markdown("dir/n.md", raw).unwrap();
        assert_eq!(body, "Body\n");
        assert_eq!(links, BTreeSet::from(["dir/revenue.md".to_string()]));
        assert_eq!(markdown("n.md", "    # Citations\n    Revenue\n# Citations\nsource").unwrap().0, "    # Citations\n    Revenue\n");
    }

    #[test]
    fn recommendation_explains_omissions_and_preserves_provenance() {
        let hash = cpt_client::sha256_hex("revenue");
        let reviews: Vec<_> = (0..21).map(|i| json!({"owner":"team","note":format!("{i:02}.md"),"sha256":hash.to_uppercase(),"as_of":"2024-01-01"})).collect();
        let policy = json!({"concepts":[["revenue"]],"max_age_days":0,"reviewed":reviews});
        let a = Analysis::parse(&serde_json::to_vec(&policy).unwrap(), Some("Revenue"), days_of("2024-01-01").unwrap()).unwrap();
        let mut g = Graph::default();
        for i in (0..22).rev() {
            g.add(&a, "team".into(), format!("{i:02}.md"), hash.clone(), "revenue", vec![json!(i)]).unwrap();
        }
        let answer = g.finish(&a, "team".into()).unwrap();
        assert_eq!(answer["selection"], json!({"concepts":["revenue"],"eligible":21,"truncated":true,"relevant_by_status":{"current":21,"unreviewed":1}}));
        assert_eq!(answer["matches"].as_array().unwrap().len(), 20);
        assert_eq!(answer["matches"][19]["derived_from"], json!([19]));
    }

    #[test]
    fn policy_diagnostics_do_not_echo_input() {
        let err = Analysis::parse(br#"{"private term":true}"#, None, 0).err().unwrap().to_string();
        assert!(err.contains("line 1") && err.contains("column") && !err.contains("private term"));
        let p = json!({"concepts":[["tax"]],"max_age_days":1,"reviewed":[{"owner":"team","note":"a.md","sha256":"private","as_of":"2025-01-01"}]});
        let err = Analysis::parse(&serde_json::to_vec(&p).unwrap(), None, 0).err().unwrap().to_string();
        assert!(err.contains("reviewed[0].sha256") && !err.contains("private"));
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    #[test]
    fn changing_removing_or_hiding_a_note_invalidates_the_index() {
        let mut a = Analysis::parse(br#"{"concepts":[["tax"]],"max_age_days":1}"#, Some("tax"), 0).unwrap();
        a.enable_index();
        let scan = |text: Option<&str>, scope: &str| {
            let mut graph = Graph::default();
            if let Some(s) = text {
                graph.add(&a, "team".into(), "n.md".into(), cpt_client::sha256_hex(s), s, vec![]).unwrap();
            }
            graph.finish(&a, scope.into())
        };
        for (s, count) in [("tax", 0), ("tax", 1), ("other", 0)] {
            let result = scan(Some(s), "team").unwrap();
            assert_eq!(result["graph"]["reused"], count);
            assert_eq!(result["graph"]["nodes"][0]["score"], usize::from(s == "tax"));
        }
        assert_eq!(scan(None, "team").unwrap()["graph"]["nodes"], json!([]));
        assert_eq!(scan(Some("other"), "team").unwrap()["graph"]["reused"], 0);
    }
}
