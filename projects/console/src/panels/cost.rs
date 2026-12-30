//! What the agents used, run by run: `cpt cost` over the last days (`options.days`, 30).
//! An amount that is not known is said so, never counted as zero.
use super::*;
use crate::model::{Days, Explore, MAX_DAYS};
use crate::text::money;

/// The dearest runs a panel carries; the sentence counts them all.
const MOST: usize = 5000;
const TOKENS: [&str; 5] = ["input", "output", "cache_read", "cache_write", "cache_write_1h"];

#[derive(Default)]
struct Run {
    /// What has a price, if anything has.
    cost: Option<f64>,
    unpriced: std::collections::BTreeSet<String>,
    models: std::collections::BTreeSet<String>,
    llms: std::collections::BTreeSet<String>,
    tokens: BTreeMap<&'static str, u64>,
    key: Value,
}

pub(super) fn build(src: &Source, a: &Ask) -> Result<Panel, String> {
    let days = a.options.get("days").and_then(Value::as_i64).unwrap_or(30).clamp(1, MAX_DAYS);
    let now = cpt_client::now_unix();
    let date = |t: i64| cpt_client::rfc3339_unix(t)[..10].to_owned();
    let (since, until) = (date(now - (days - 1) * 86_400), date(now));
    let v = src.json(None, &["cost", "--by", "compartment,run,day,role,work,llm,model", "--since", &since], "cpt.cost/1")?;
    report(a, &v, Days { key: "day".into(), since, until })
}

fn report(a: &Ask, v: &Value, days: Days) -> Result<Panel, String> {
    let mut runs = BTreeMap::<(String, String), Run>::new();
    for r in v["rows"].as_array().ok_or("missing cost rows")? {
        let k = &r["key"];
        if a.compartment().is_some_and(|c| k["compartment"] != c) {
            continue;
        }
        let run = runs.entry((s(&k["compartment"]), s(&k["run"]))).or_default();
        run.models.insert(s(&k["model"]));
        run.llms.insert(s(&k["llm"]));
        run.unpriced.extend(r["unpriced"].as_array().into_iter().flatten().map(s));
        // A row with one part unknown still says what the rest came to.
        let part = r["priced_subtotal"].as_f64().unwrap_or_default();
        if r["cost"].is_number() || part > 0.0 {
            *run.cost.get_or_insert(0.0) += part;
        }
        for t in TOKENS {
            *run.tokens.entry(t).or_default() += r["tokens"][t].as_u64().unwrap_or(0);
        }
        run.key = k.clone();
    }
    let currency = s(&v["currency"]);
    let mut runs: Vec<_> = runs.into_iter().collect();
    runs.sort_by(|(_, x), (_, y)| y.cost.unwrap_or(-1.0).total_cmp(&x.cost.unwrap_or(-1.0)));
    let explore = Explore {
        lead: lead(a, &runs, &days, &currency),
        note: note(a, &runs),
        measure: "cost".into(),
        unit: Some(currency),
        days: Some(days),
        groups: ["role", "model", "work", "compartment"].map(str::to_owned).to_vec(),
    };
    let rows = runs
        .into_iter()
        .take(MOST)
        .map(|((compartment, id), run)| Row {
            cells: cells(&[
                ("cost", json!(run.cost)),
                ("work", run.key["work"].clone()),
                ("role", run.key["role"].clone()),
                ("model", json!(joined(&run.models))),
                ("compartment", json!(compartment)),
                ("day", run.key["day"].clone()),
                ("tokens", json!(run.tokens.values().sum::<u64>())),
            ]),
            tone: (!run.unpriced.is_empty()).then(|| "warn".into()),
            compartment: Some(compartment),
            actions: vec![],
            detail: json!({ "run": id, "llm": run.llms, "tokens": run.tokens, "unpriced": run.unpriced }),
            key: id,
        })
        .collect();
    let columns = vec![
        col("cost", a.t("費用", "Cost"), "money"),
        col("work", a.t("仕事", "Work"), "code"),
        col("role", a.t("役割", "Role"), "code"),
        col("model", a.t("モデル", "Model"), "code"),
        col("compartment", a.t("区画", "Compartment"), "badge"),
        col("day", a.t("日付（UTC）", "Day (UTC)"), "code"),
        col("tokens", a.t("トークン", "Tokens"), "tokens"),
    ];
    let empty = a.t("この期間の記録はありません", "Nothing recorded in this period");
    Ok(panel(View::Table { columns, rows, empty: Some(empty.into()), explore: Some(Box::new(explore)) }, None))
}

fn joined(names: &std::collections::BTreeSet<String>) -> String {
    names.iter().map(String::as_str).collect::<Vec<_>>().join(" + ")
}

/// The sum and, with enough runs to say it, how much of it the dearest tenth took.
fn lead(a: &Ask, runs: &[((String, String), Run)], days: &Days, currency: &str) -> String {
    let known: Vec<f64> = runs.iter().filter_map(|(_, r)| r.cost).collect();
    let total: f64 = known.iter().sum();
    let (from, sum, n) = (days.since[5..].replace('-', "/"), money(total, currency), runs.len());
    let first = if a.ja() { format!("{from}からの{n}回の実行で推定{sum}") } else { format!("{n} runs since {from}: an estimated {sum}") };
    if known.len() < 10 || total <= 0.0 {
        return first;
    }
    let top = known.len().div_ceil(10);
    let share = 100.0 * known[..top].iter().sum::<f64>() / total;
    if a.ja() {
        format!("{first}。費用の高い{top}回が全体の{share:.0}%を占めています")
    } else {
        format!("{first}. The dearest {top} took {share:.0}% of it")
    }
}

fn note(a: &Ask, runs: &[((String, String), Run)]) -> Option<String> {
    let mut said = Vec::new();
    let unpriced = runs.iter().filter(|(_, r)| !r.unpriced.is_empty()).count();
    if unpriced > 0 {
        said.push(if a.ja() {
            format!("{unpriced}回は料金の分からないモデルを使っています。合計は分かった分だけです。")
        } else {
            format!("{unpriced} runs used a model with no known price. The sum has only what is known.")
        });
    }
    if runs.len() > MOST {
        said.push(if a.ja() {
            format!("実行が多いため、下のグラフと一覧は費用の高い{MOST}回だけです。")
        } else {
            format!("Too many runs: the charts and the list below have only the dearest {MOST}.")
        });
    }
    (!said.is_empty()).then(|| said.join(if a.ja() { "" } else { " " }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn used(c: &str, run: &str, model: &str, cost: Option<f64>, part: f64) -> Value {
        let unpriced: Vec<&str> = if cost.is_none() { vec![model] } else { vec![] };
        json!({ "key": { "compartment": c, "run": run, "day": "2026-12-20", "role": "writer", "work": "w-1", "llm": "claude", "model": model },
                "launches": 1, "tokens": { "input": 10, "output": 5 }, "cost": cost, "priced_subtotal": part, "unpriced": unpriced })
    }

    fn made(rows: Vec<Value>, a: &Ask) -> (Vec<Row>, Explore) {
        let days = Days { key: "day".into(), since: "2026-12-01".into(), until: "2026-12-30".into() };
        let p = report(a, &json!({ "rows": rows, "currency": "USD" }), days).unwrap();
        p.check(&[]).unwrap();
        let View::Table { rows, explore, .. } = p.view else { panic!() };
        (rows, *explore.unwrap())
    }

    #[test]
    fn a_run_is_one_row_and_an_unknown_price_is_not_zero() {
        let rows = vec![
            used("a", "r1", "m1", Some(1.0), 1.0),
            used("a", "r1", "m2", Some(0.5), 0.5),
            used("a", "r2", "m1", Some(2.0), 2.0),
            used("a", "r2", "odd", None, 0.0),
            used("a", "r3", "odd", None, 0.0),
            used("b", "r1", "m1", Some(9.0), 9.0),
        ];
        let (all, x) = made(rows.clone(), &Ask::default());
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].cells["cost"], 9.0);
        assert!(x.lead.contains("4回の実行で推定$12.50"), "{}", x.lead);
        let (only, x) = made(rows, &Ask { compartment: Some("a".into()), ..Ask::default() });
        assert_eq!(only.iter().map(|r| r.cells["cost"].clone()).collect::<Vec<_>>(), [json!(2.0), json!(1.5), Value::Null]);
        assert_eq!(only[1].cells["model"], "m1 + m2");
        assert_eq!(only[1].cells["tokens"], 30);
        assert_eq!(only[0].tone.as_deref(), Some("warn"));
        assert!(x.lead.contains("$3.50") && !x.lead.contains('%'), "{}", x.lead);
        assert!(x.note.unwrap().starts_with("2回は"));
    }

    #[test]
    fn the_sentence_counts_every_run_and_says_what_the_dearest_took() {
        let mut rows: Vec<Value> = (0..19).map(|i| used("a", &format!("r{i}"), "m", Some(1.0), 1.0)).collect();
        rows.push(used("a", "dear", "m", Some(81.0), 81.0));
        let (_, x) = made(rows, &Ask { locale: "en".into(), ..Ask::default() });
        assert_eq!(x.lead, "20 runs since 12/01: an estimated $100.00. The dearest 2 took 82% of it");
        let many = (0..MOST + 3).map(|i| used("a", &format!("r{i}"), "m", Some(1.0), 1.0)).collect();
        let (rows, x) = made(many, &Ask::default());
        assert_eq!(rows.len(), MOST);
        assert!(x.lead.contains("$5003.00") && x.note.unwrap().contains("5000回だけ"));
    }
}
