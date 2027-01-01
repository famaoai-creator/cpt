//! Optional local embeddings. Only same-compartment goals go to the trusted worker.
use super::*;

fn text(goal: &str) -> Result<&str> {
    if goal.trim().is_empty() || goal.len() > 512 || goal.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
        return Err("semantic search needs nonempty goals up to 512 UTF-8 bytes; omit --semantic for longer goals".into());
    }
    Ok(goal)
}

pub(super) fn search(cpt: &Cpt, lang: &str, target: &Work, sources: &[Work]) -> Result<BTreeMap<String, usize>> {
    let registration;
    let ext = if let Some(config) = &cpt.registered {
        config
    } else {
        registration = cpt.client().extension(EXT)?;
        &registration
    };
    let worker = cpt_client::Cpt::path_setting(&ext["settings"], "semantic_worker")?;
    let query = text(&target.goal)?;
    if sources.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut docs = Vec::new();
    for source in sources {
        if source.compartment != target.compartment {
            return Err("unexpected semantic search scope".into());
        }
        docs.push(json!({"id":source.id,"text":text(&source.goal)?}));
    }
    let binary = cpt.executable.canonicalize()?.with_file_name(format!("cpt-local-ai{}", std::env::consts::EXE_SUFFIX));
    let reply = cpt_client::Cpt::new(binary)
        .in_dir(&cpt.compartment)
        .send_within(&["search", lang, worker], &json!({"query":query,"documents":docs}), "cpt.ai-result/1", 32768, Duration::from_secs(70))
        .map_err(|_| "cpt-local-ai search failed; check semantic_worker or omit --semantic")?;
    if !reply.held || reply.value["operation"] != "search" {
        return Err("local search did not complete".into());
    }
    let mut ranked = scores(&reply.value["result"]["matches"], sources.iter().map(|w| w.id.as_str()).collect())?;
    for source in sources {
        if !corroborated(query, &source.goal) {
            ranked.insert(source.id.clone(), 0);
        }
    }
    Ok(ranked)
}

pub(super) const MIN_SCORE: usize = 70;

// A high cosine alone can also occur for unrelated goals in the same language.
// Require independent lexical evidence. Never let a generic shared verb override
// a known topic conflict.
const TOPICS: &[&[&str]] = &[
    &["売上", "売り上げ", "販売実績", "sales", "revenue"],
    &["採用", "面接", "招聘", "hiring", "recruitment", "interview"],
    &["請求", "インボイス", "invoice", "billing"],
    &["契約", "合意書", "contract", "agreement"],
    &["障害", "不具合", "故障", "incident", "outage", "defect"],
    &["議事録", "打合せ", "打ち合わせ", "会議", "meeting", "minutes"],
    &["顧客", "取引先", "customer", "client"],
];
const PURPOSES: &[&[&str]] = &[
    &["レポート", "報告", "report", "reporting"],
    &["要約", "要点", "まとめ", "概要", "summarize", "summary", "brief"],
    &["確認", "審査", "検証", "レビュー", "review", "check", "verify"],
    &["日程", "予定", "スケジュール", "schedule", "scheduling"],
    &["修正", "訂正", "直す", "fix", "correct", "revise"],
    &["翻訳", "訳す", "translate", "translation"],
];

fn concepts(text: &str, groups: &[&[&str]]) -> std::collections::BTreeSet<usize> {
    let lower = text.to_lowercase();
    let words: Vec<_> = lower.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    groups
        .iter()
        .enumerate()
        .filter(|(_, aliases)| aliases.iter().any(|alias| if alias.is_ascii() { words.contains(alias) } else { lower.contains(alias) }))
        .map(|(index, _)| index)
        .collect()
}

fn corroborated(a: &str, b: &str) -> bool {
    let mut paired = true;
    for groups in [TOPICS, PURPOSES] {
        let left = concepts(a, groups);
        let right = concepts(b, groups);
        if left.is_empty() || right.is_empty() {
            paired = false;
        } else if left.is_disjoint(&right) {
            return false;
        }
    }
    paired || super::suggest::grams(a).intersection(&super::suggest::grams(b)).take(3).count() == 3
}

fn scores(matches: &Value, mut expected: std::collections::BTreeSet<&str>) -> Result<BTreeMap<String, usize>> {
    let mut scores = BTreeMap::new();
    for hit in matches.as_array().ok_or("missing semantic matches")? {
        let id = hit["id"].as_str().ok_or("missing match id")?;
        if !expected.remove(id) {
            return Err("duplicate or unknown semantic match".into());
        }
        let score = hit["score"].as_f64().filter(|s| (-1.000001..=1.000001).contains(s)).ok_or("invalid semantic similarity")?;
        scores.insert(id.to_owned(), (100.0 * score.clamp(0.0, 1.0)).floor() as usize);
    }
    if !expected.is_empty() {
        return Err("incomplete semantic search".into());
    }
    Ok(scores)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn meanings_require_support_and_reject_topic_or_purpose_conflicts() {
        assert!(corroborated("売上の月次報告をまとめる", "毎月の販売実績を集計してレポートを作成"));
        assert!(corroborated("Review contract", "Check agreement"));
        assert!(!corroborated("Review contract", "Translate contract"));
        assert!(!corroborated("採用の月次報告を作成", "売上の月次報告を作成"));
        assert!(!corroborated("採用面接の日程を調整する", "毎月の販売実績を集計してレポートを作成"));
        assert!(!corroborated("Fix invoice", "fixation billing"));
    }
    #[test]
    fn only_complete_bounded_scores_are_used() {
        let read = |v: Value| scores(&v, ["w1"].into());
        assert_eq!(read(json!([{"id":"w1","score":0.735}])).unwrap()["w1"], 73);
        for invalid in [json!([]), json!([{"id":"w1","score":2}]), json!([{"id":"w9","score":1}]), json!([{"id":"w1","score":1},{"id":"w1","score":1}])] {
            assert!(read(invalid).is_err());
        }
        assert!(text(&"売".repeat(171)).is_err());
        assert!(text(" \n").is_err());
    }
}
