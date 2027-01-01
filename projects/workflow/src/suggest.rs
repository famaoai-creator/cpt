//! Advisory only. A later plan --role-from rechecks the source independently.
use super::*;
use std::collections::BTreeSet;

pub(super) fn grams(goal: &str) -> BTreeSet<[char; 3]> {
    // Character triples also work for goals without whitespace between words.
    let chars: Vec<_> = goal.chars().take(2048).flat_map(char::to_lowercase).filter(|c| c.is_alphanumeric()).collect();
    chars.windows(3).map(|w| [w[0], w[1], w[2]]).collect()
}

fn formats(work: &Work) -> Vec<String> {
    let mut formats: Vec<_> = work
        .criteria
        .iter()
        .filter_map(|c| match c {
            Criterion::Artifact(path) => Some(path.extension().unwrap_or_default().to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    formats.sort();
    formats
}

fn similarity(a: &BTreeSet<[char; 3]>, b: &BTreeSet<[char; 3]>) -> usize {
    let shared = a.intersection(b).count();
    if shared < 3 {
        0
    } else {
        200 * shared / (a.len() + b.len())
    }
}

fn recent(db: &dyn Db, scope: &str, compartment: &str, id: &str) -> Result<Vec<Value>> {
    Ok(db.query(
        sql("SELECT DISTINCT a.work, length(a.work) AS work_length FROM attempts a JOIN plans p ON p.reference=a.reference
        WHERE a.compartment_path=?1 AND p.compartment=?2 AND a.work!=?3 AND a.phase='submitted'
        AND NOT EXISTS (SELECT 1 FROM plan_project j WHERE j.reference=a.reference)
        ORDER BY length(a.work) DESC, a.work DESC LIMIT 8"),
        &[json!(scope), json!(compartment), json!(id)],
    )?)
}

pub(super) fn report(cpt: &Cpt, db: &dyn Db, scope: &str, target: &Work, quality: bool) -> Result<Value> {
    let expected = formats(target);
    if target.status != "open" || target.recipe.is_some() || expected.is_empty() {
        return Err("suggest-role requires an open manual Work with an artifact".into());
    }
    let rows = recent(db, scope, &target.compartment, &target.id)?;
    let goal = grams(&target.goal);
    let mut candidates = Vec::new();
    let mut skipped = 0;
    let mut history = quality::History::default();
    let mut profiles = BTreeMap::new();
    let mut exclusions = BTreeMap::<quality::Exclusion, usize>::new();
    let mut similar = Vec::new();
    let mut sources = Vec::new();
    for row in &rows {
        let id = row["work"].as_str().filter(|id| cpt_client::name::ok(id)).ok_or("invalid recorded Work id")?;
        let Ok(source) = cpt.work(id) else {
            skipped += 1;
            continue;
        };
        if formats(&source) != expected || source.compartment != target.compartment || source.recipe.is_some() {
            continue;
        }
        if quality || source.status == "accepted" {
            sources.push(source);
        }
    }
    for source in sources {
        let score = similarity(&goal, &grams(&source.goal));
        if score < 30 {
            continue;
        }
        let role = if source.status == "accepted" {
            let Ok(role) = verified_role(cpt, db, scope, target, &source) else {
                skipped += 1;
                continue;
            };
            Some(role)
        } else {
            None
        };
        similar.push((source, score, role));
    }
    // First establish the set of eligible roles. Never probe a role with no
    // verified accepted source, even if it appears in many earlier revisions.
    let roles: BTreeSet<_> = similar.iter().filter_map(|(_, _, role)| role.clone()).collect();
    let mut measure = |role: &str, run: &str| {
        use quality::Exclusion::*;
        if !roles.contains(role) {
            return None;
        }
        let profile = profiles.entry(role.to_owned()).or_insert_with(|| {
            let plan = cpt.launch_plan(role, None).map_err(|_| PlanUnavailable)?;
            let digest = plan["connection_profile_sha256"].as_str().filter(|s| cpt_client::is_sha256(s)).ok_or(MissingProfile)?;
            Ok((digest.to_owned(), plan["session_knowledge_read"].as_bool()))
        });
        let measurement = profile.as_ref().map_err(|e| *e).and_then(|(digest, _)| {
            let report = cpt.output(&["context", run], "cpt.context/1").map_err(|_| ContextUnavailable)?;
            quality::matched_peak(&report, run, &target.compartment, digest)
        });
        match measurement {
            Ok(tokens) => Some(tokens),
            Err(reason) => {
                *exclusions.entry(reason).or_default() += 1;
                None
            }
        }
    };
    for (source, score, role) in similar {
        if quality && !roles.is_empty() && !history.observe(db, scope, &source, role.as_deref(), &mut measure)? {
            skipped += usize::from(role.is_some());
            continue;
        }
        if let Some(role) = role {
            candidates.push((score, role, source.id));
        }
    }
    let comparison = quality.then(|| history.rank(&mut candidates));
    let mut result = select(target.id.as_str(), rows.len(), skipped, candidates, |role| {
        if let Some(Ok((_, available))) = profiles.get(role) {
            return Ok(*available);
        }
        Ok(cpt.launch_plan(role, None)?["session_knowledge_read"].as_bool())
    })?;
    if let Some(rows) = comparison {
        result["quality"] = rows;
        result["excluded_profile_runs"] = json!(exclusions.values().sum::<usize>());
        result["profile_exclusions"] = json!(exclusions);
    }
    result["explanation"] = explain(&result);
    Ok(result)
}

fn explain(answer: &Value) -> Value {
    let s = &answer["suggestion"];
    if let (Some(role), Some(id), Some(score)) = (s["role"].as_str(), s["source"].as_str(), s["similarity_percent"].as_u64()) {
        let mut ja = format!("成果物の形式が一致し、目標の文字列類似度が{score}%の{id}で受け入れられた担当 {role} を推薦します。");
        let mut en = format!("Suggest role {role}, accepted on {id} with matching artifact format and {score}% goal text similarity.");
        if let Some(row) = answer["quality"].as_array().and_then(|rows| rows.first()) {
            ja.push_str(&format!("この担当の受け入れ{}件、差し戻し{}件、却下{}件を比較に使いました。", row["accepted"], row["reworked"], row["rejected"]));
            en.push_str(&format!(" Compared {} accepted, {} reworked, and {} rejected runs for this role.", row["accepted"], row["reworked"], row["rejected"]));
        }
        if s["session_knowledge_read"] == false {
            ja.push_str("この設定ではMCPで知識を取得できません。");
            en.push_str(" This launch configuration cannot read knowledge over MCP.");
        }
        return json!({"ja": ja, "en": en});
    }
    if answer["reason"] == "ambiguous" {
        return json!({
            "ja": "複数の担当が同点です。実績を確認して役割を指定してください。",
            "en": "Multiple roles tied for top rank. Review past outcomes and choose a role explicitly."
        });
    }
    if answer["excluded_profile_runs"].as_u64().unwrap_or(0) > 0 {
        return json!({
            "ja": "現在の設定で照合できる候補がありません。除外理由を確認してください。",
            "en": "No candidates matched the current connection profile. Check profile_exclusions."
        });
    }
    if answer["skipped"].as_u64().unwrap_or(0) > 0 {
        return json!({
            "ja": "確認できない実績があります。元の仕事と成果物を確認してください。",
            "en": "Some prior outcomes could not be verified. Inspect the source work and artifacts."
        });
    }
    json!({
        "ja": "検索範囲に成果物の形式と目標の文字列類似度の条件を満たす受け入れ実績がありません。",
        "en": "No accepted work in the search window matches the artifact format and goal similarity threshold."
    })
}

fn select(
    work: &str,
    examined: usize,
    skipped: usize,
    mut candidates: Vec<(usize, String, String)>,
    knowledge: impl FnOnce(&str) -> Result<Option<bool>>,
) -> Result<Value> {
    candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
    let mut answer = json!({"schema":"cpt.workflow-role-suggestion/1", "work":work,
        "examined":examined, "skipped":skipped, "suggestion":null, "reason":"no_match"});
    if let Some((score, role, source)) = candidates.first() {
        if candidates.iter().any(|(s, r, _)| s == score && r != role) {
            answer["reason"] = json!("ambiguous");
        } else {
            let available = knowledge(role)?;
            answer["reason"] = json!("matching_artifacts_and_goal");
            answer["suggestion"] = json!({"source":source, "role":role, "similarity_percent":score,
                "session_knowledge_read":available});
        }
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_or_unrelated_goals_do_not_qualify() {
        let a = grams("売上集計を作成");
        assert_eq!(similarity(&a, &grams("売上集計 を作成。")), 100);
        assert!(similarity(&a, &grams("売上集計を更新")) >= 30);
        assert_eq!(similarity(&a, &grams("採用面接の評価")), 0);
        assert_eq!(similarity(&grams("test"), &grams("test")), 0);
        assert_eq!(grams("Write"), grams("WRITE"));
    }

    #[test]
    fn different_top_roles_abstain_without_inspecting_a_launch() {
        let a = (60, "editor".to_owned(), "w3".to_owned());
        let b = (60, "writer".to_owned(), "w2".to_owned());
        let tie = select("w4", 2, 0, vec![a.clone(), b], |_| panic!()).unwrap();
        assert_eq!(tie["reason"], "ambiguous");
        assert!(tie["suggestion"].is_null());
        let other = (35, "other".to_owned(), "w1".to_owned());
        let same = (60, "editor".to_owned(), "w2".to_owned());
        let best = select("w4", 3, 0, vec![other, a, same], |_| Ok(None)).unwrap();
        assert_eq!(best["suggestion"]["source"], "w3");
        assert!(best["suggestion"]["session_knowledge_read"].is_null());
    }

    #[test]
    fn explanations_are_provided_in_both_ja_and_en() {
        let matched = explain(&json!({
            "reason": "matching_artifacts_and_goal",
            "suggestion": {"source": "w1", "role": "editor", "similarity_percent": 75, "session_knowledge_read": false},
            "quality": [{"accepted": 2, "reworked": 1, "rejected": 0}]
        }));
        assert!(matched["ja"].as_str().unwrap().contains("受け入れ2件"));
        assert!(matched["ja"].as_str().unwrap().contains("MCP"));
        assert!(matched["en"].as_str().unwrap().contains("2 accepted, 1 reworked, and 0 rejected"));
        assert!(matched["en"].as_str().unwrap().contains("MCP"));
        for (input, ja_part, en_part) in [
            (json!({"reason": "ambiguous", "suggestion": null}), "同点", "tied"),
            (json!({"reason": "no_match", "suggestion": null, "excluded_profile_runs": 1}), "除外理由", "profile_exclusions"),
            (json!({"reason": "no_match", "suggestion": null, "skipped": 1}), "確認できない実績", "could not be verified"),
            (json!({"reason": "no_match", "suggestion": null}), "受け入れ実績がありません", "No accepted work"),
        ] {
            let out = explain(&input);
            assert!(out["ja"].as_str().unwrap().contains(ja_part), "{out}");
            assert!(out["en"].as_str().unwrap().contains(en_part), "{out}");
        }
    }
}

#[cfg(test)]
mod load {
    use super::*;
    use cpt_client::local::Local;

    fn fixture(n: usize) -> Local {
        let db = Local::new(&steps()[..3]);
        db.exec(&format!(
            "WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<{n})
          INSERT INTO attempts SELECT '/s','w'||i,0,'r'||i,'submitted','run',100,NULL FROM ids;
          INSERT INTO plans SELECT reference,'editor','hash','demo' FROM attempts;
          INSERT INTO attempts VALUES ('/s','w8',1,'retry','submitted','run',100,NULL);
          INSERT INTO plans VALUES ('retry','editor','hash','demo');
          INSERT INTO plan_project VALUES ('r9','project');"
        ));
        db
    }

    #[test]
    fn index_preserves_order_and_exclusions() {
        let db = fixture(12);
        let query = || recent(&db, "/s", "demo", "w11").unwrap();
        let before = query();
        db.migrate(&steps()).unwrap();
        assert_eq!(query(), before);
        let ids: Vec<_> = before.iter().map(|row| row["work"].as_str().unwrap()).collect();
        assert_eq!(ids, ["w12", "w10", "w8", "w7", "w6", "w5", "w4", "w3"]);
        assert!(recent(&db, "/s", "other", "w1").unwrap().is_empty());
    }

    #[test]
    #[ignore = "synthetic in-memory candidate selection benchmark"]
    fn suggestion_load() {
        for n in [1000, 10000, 100000] {
            let db = fixture(n);
            let query = || recent(&db, "/s", "demo", "w0").unwrap();
            let expected = query();
            assert_eq!(expected.len(), 8);
            for indexed in [false, true] {
                if indexed {
                    db.migrate(&steps()).unwrap();
                }
                assert_eq!(query(), expected);
                let mut times = Vec::new();
                for _ in 0..21 {
                    let start = Instant::now();
                    let rows = query();
                    times.push(start.elapsed().as_micros());
                    assert_eq!(rows, expected);
                }
                times.sort_unstable();
                println!("works={n} indexed={indexed} p50_us={} p95_us={}", times[10], times[19]);
            }
        }
    }
}
