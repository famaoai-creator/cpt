//! The panels for making full use of cpt: what is worth doing next (`next`), who decides
//! what and how far each rule has come (`delegation`), the matters on their way (`matters`),
//! how each recipe does (`recipes`), what was learned (`knowledge`) and what went or may go
//! outside (`outside`). Like the others, each only reads; what the person does goes through
//! the console's checked actions.

use super::day::{held_scopes, hold_or_lift};
use super::*;
use crate::model::Lane;

/// The decisions a bare rule can take and whose shadow is compared with what the person
/// decides (cpt marks the shadow agreed or not when the person answers): the ones a rule can
/// learn from the person's own answers. Others need more said (keys, tools, a source) first.
const LEARNABLE: &[&str] = &["accept", "rework", "dispatch", "send", "act"];
/// Shadow decisions agreed in a row before the console calls a rule ready to decide.
const READY: u64 = 5;
/// Decisions made by hand before the console says a rule could take them.
const OFTEN: u64 = 3;
/// How many suggestions `next` shows at once.
const SHOWN: usize = 6;

/// A rule as the ladder shows it.
struct Rung {
    id: String,
    decision: String,
    compartment: String,
    live: bool,
    /// Written live, whether or not it decides yet.
    written_live: bool,
    /// Why it stays in the shadow although it is written live (a pack, its own record).
    kept: Option<String>,
    /// Agreements in a row a control pack asks for before it decides.
    pack_min: Option<u64>,
    /// The hold that stops it: its own (`rule:<id>`), or one of all it could decide.
    held: Option<String>,
    /// Written in autonomy.toml: `cpt autonomy mode` changes it.
    ours: bool,
    agreed: u64,
    disagreed: u64,
    in_a_row: u64,
    decided: u64,
    detail: Value,
}

impl Rung {
    fn ready(&self) -> bool {
        !self.live && self.ours && self.held.is_none() && self.kept.is_none() && self.in_a_row >= READY
    }
    fn title(&self, a: &Ask) -> String {
        format!("{} · {}", decision_name(a, &self.decision), place(a, &self.compartment))
    }
    /// What it covers, and who proposed it and why: what tells two rules of one decision
    /// apart, and what the person reads before it decides in their name.
    fn says(&self, a: &Ask) -> Vec<String> {
        let rule = &self.detail["rule"];
        // The reason first: a card shows only the first lines.
        let mut out: Vec<String> = rule["why"].as_str().map(str::to_owned).into_iter().collect();
        out.extend(crate::explain::rule_bounds(rule, a.ja()));
        out.extend(self.proposed_by().map(|by| format!("{}{by}", a.t("提案：", "Proposed by: "))));
        out
    }
    /// Its title and what it says, a line each: what a confirmation starts with.
    fn described(&self, a: &Ask) -> String {
        std::iter::once(format!("{}\n", self.title(a))).chain(self.says(a).into_iter().map(|l| format!("・{l}\n"))).collect()
    }
    fn proposed_by(&self) -> Option<&str> {
        self.detail["rule"]["proposed_by"].as_str()
    }
    /// A rule a program wrote that was compared with nothing yet: the person may not have seen it.
    fn new_to_the_person(&self) -> bool {
        self.proposed_by().is_some() && !self.written_live && self.held.is_none() && self.agreed + self.disagreed == 0
    }
}

/// Who decides what: the policy's rules with their record, and what the person decided by
/// hand (the queue's answers of the last 30 days).
struct Ladder {
    /// Whether there is a policy with a person who answers for it.
    policy: bool,
    rungs: Vec<Rung>,
    /// (decision, compartment) → how many times, where no rule takes it.
    by_hand: Vec<(String, String, u64)>,
    /// Rules proposed and not applied yet: their text, as the queue shows it.
    proposed: Vec<String>,
    /// Whether autonomy.toml is there (with nobody named in it, if `policy` is not).
    exists: bool,
    /// (decision, why): where a control pack leaves no bare rule to try.
    barred: Vec<(String, String)>,
}

impl Ladder {
    /// Why no rule could take this, if the packs say so.
    fn barred(&self, decision: &str) -> Option<&str> {
        self.barred.iter().find(|(d, _)| d == decision).map(|(_, why)| why.as_str())
    }
    /// Whether a rule for this waits in the queue already.
    fn waits(&self, decision: &str, compartment: &str) -> bool {
        let said = |k: &str, v: &str| format!("{k} = \"{v}\"");
        self.proposed.iter().any(|t| t.contains(&said("decision", decision)) && t.contains(&said("compartment", compartment)))
    }
}

fn place(a: &Ask, compartment: &str) -> String {
    if compartment == "*" {
        a.t("すべて", "everywhere").into()
    } else {
        compartment.into()
    }
}

/// A decision of the policy in words, if this console has them.
pub(crate) fn decision_word(d: &str, ja: bool) -> Option<&'static str> {
    let t = |j: &'static str, e: &'static str| if ja { j } else { e };
    Some(match d {
        "accept" => t("成果物を受理する", "Accept works"),
        "rework" => t("成果物を差し戻す", "Send works back"),
        "dispatch" => t("届いたものを振り分ける", "Dispatch what came in"),
        "send" => t("メッセージを送る", "Send messages"),
        "act" => t("外のサービスに書き込む", "Write to outside services"),
        "answer" => t("質問に答える", "Answer questions"),
        "agenda" => t("予定の候補を入れる", "Take agenda proposals"),
        "knowledge" => t("知識を取り入れる", "Take in knowledge"),
        "schedule" => t("定期実行を登録する", "Schedule runs"),
        "unhold" => t("保留を解く", "Lift holds"),
        "release" => t("成果物を持ち出す", "Release files"),
        "share" => t("ほかへ共有する", "Share"),
        _ => return None,
    })
}

fn decision_name(a: &Ask, d: &str) -> String {
    decision_word(d, a.ja()).unwrap_or(d).into()
}

fn ladder(src: &Source) -> Result<Ladder, String> {
    let shown = src.json(None, &["autonomy", "show"], "cpt.autonomy/1")?;
    let digest = src.json(None, &["autonomy", "digest", "--since", "30d"], "cpt.autonomy-digest/1")?;
    let queue = items(&src.json(None, &["queue", "list", "--all"], "cpt.queue/1")?);
    Ok(ladder_of(&shown, &digest, &queue, &held_scopes(src)?))
}

fn ladder_of(shown: &Value, digest: &Value, queue: &[Value], held: &[String]) -> Ladder {
    let policy = &shown["policy"];
    let packs: Vec<(&String, &Value)> = policy["packs"].as_object().into_iter().flatten().collect();
    // The digest's own counts are of all time: these are of its period.
    let decided = digest["decided"].as_array().map(Vec::as_slice).unwrap_or_default();
    let rungs: Vec<Rung> = policy["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let id = s(&r["id"]);
            let d = &digest["rules"][id.as_str()];
            let n = |k: &str| d[k].as_u64().unwrap_or_default();
            let in_a_row = n("agreed_in_a_row");
            let (decision, compartment) = (s(&r["decision"]), s(&r["compartment"]));
            let decisions = decisions_of(r);
            let written_live = r["mode"] == "live";
            let pack_min = r["shadow_agreed_min"].as_u64();
            let pack = |why: &str, of: &dyn Fn(&Value) -> bool| packs.iter().find(|(_, p)| of(p)).map(|(n, _)| format!("{why} ({n})"));
            let short_of_keys = r["keys_short"].as_object().and_then(|k| k.values().next()).and_then(Value::as_str).map(str::to_owned);
            let kept = r["shadowed_by"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| pack("live = false", &|p| p["live"] == false))
                .or(short_of_keys)
                .or_else(|| pack_min.filter(|m| in_a_row < *m && written_live).map(|m| format!("{in_a_row}/{m}")));
            let own = format!("rule:{id}");
            let stopped = held.iter().find(|h| {
                **h == own
                    || *h == "all"
                    || h.strip_prefix("compartment:").is_some_and(|c| c == compartment)
                    || h.strip_prefix("decision:").is_some_and(|d| decisions.iter().all(|x| x == d))
            });
            let count = |of: &dyn Fn(&Value) -> bool| decided.iter().filter(|x| x["rule"] == id.as_str() && of(x)).count() as u64;
            Rung {
                live: written_live && kept.is_none(),
                written_live,
                kept,
                pack_min,
                held: stopped.cloned(),
                ours: r["written_in"] == "autonomy.toml",
                agreed: count(&|x| x["agreed"] == true),
                disagreed: count(&|x| x["agreed"] == false),
                in_a_row,
                decided: count(&|x| x["mode"] == "live"),
                detail: json!({ "rule": r, "record": d }),
                decision,
                compartment,
                id,
            }
        })
        .collect();
    let proposed = queue.iter().filter(|q| q["state"] == "open" && q["decision"] == "policy").map(|q| s(&q["title"])).collect();
    let mut by_hand: BTreeMap<(String, String), u64> = BTreeMap::new();
    for q in queue.iter().filter(|q| q["state"] != "open" && q["kind"] == "decide") {
        // Closed without a word: what it asked about changed, nobody decided it.
        let (by, word) = (q["answer"]["by"].as_str().unwrap_or_default(), q["answer"]["word"].as_str().unwrap_or_default());
        if by.is_empty() || word.is_empty() || matches!(cpt_client::actor::Actor::parse(by), cpt_client::actor::Actor::Rule(_)) {
            continue;
        }
        // One question, two rules: accepting a work and sending it back.
        let d = match (s(&q["decision"]), q["answer"]["word"].as_str()) {
            (d, Some("rework")) if d == "accept" => "rework".to_owned(),
            // The queue asks to promote a note; the rule that does it is a knowledge rule.
            (d, _) if d == "promote" => "knowledge".to_owned(),
            (d, _) => d,
        };
        let c = s(&q["compartment"]);
        let ruled = rungs.iter().any(|r| decisions_of(&r.detail["rule"]).contains(&d) && (r.compartment == "*" || r.compartment == c));
        // What is never delegated (the policy itself) is not a decision a rule could take.
        let never = shown["never"].as_array().is_some_and(|n| n.iter().any(|x| x == d.as_str()));
        if !ruled && !never && !d.is_empty() {
            *by_hand.entry((d, c)).or_default() += 1;
        }
    }
    let mut by_hand: Vec<(String, String, u64)> = by_hand.into_iter().map(|((d, c), n)| (d, c, n)).collect();
    by_hand.sort_by_key(|x| std::cmp::Reverse(x.2));
    let mut barred = vec![];
    for (name, p) in &packs {
        barred.extend(p["forbid"].as_array().into_iter().flatten().map(|d| (s(d), format!("forbid ({name})"))));
        barred.extend(p["keys_min"].as_object().into_iter().flatten().map(|(d, n)| (d.clone(), format!("keys_min = {n} ({name})"))));
    }
    Ladder { policy: policy["owner"].as_str().is_some_and(|o| !o.is_empty()), rungs, by_hand, proposed, exists: shown["exists"] == true, barred }
}

/// Every decision a rule takes (a Cedar rule may take several).
fn decisions_of(r: &Value) -> Vec<String> {
    match r["decisions"].as_array().filter(|d| !d.is_empty()) {
        Some(d) => d.iter().map(s).collect(),
        None => vec![s(&r["decision"])],
    }
}

/// A row for what cpt did not answer: the rest of the panel stands, and this is not taken
/// for "nothing there".
fn unread(a: &Ask, what: &str, why: &str) -> Item {
    Item {
        title: format!("{}: {what}", a.t("読めませんでした", "Could not be read")),
        subtitle: Some(why.to_owned()),
        tone: Some("bad".into()),
        badges: vec![],
        compartment: None,
        actions: vec![],
        detail: Value::Null,
    }
}

/// Its items, or none and a row saying why.
fn part(a: &Ask, what: &str, got: Result<Value, String>, missing: &mut Vec<Item>) -> Value {
    got.unwrap_or_else(|e| {
        missing.push(unread(a, what, &e));
        Value::Null
    })
}

fn go_live(a: &Ask, r: &Rung) -> Action {
    // The person may be sure before the record is; the console says it is early.
    let early = match r.ready() {
        true => String::new(),
        false => format!(
            "\n{} ({}/{READY})",
            a.t(
                "まだ一致の記録が足りません。続けて一致してから任せるのが安全です。",
                "Its record is still short: it is safer to wait until it agrees in a row."
            ),
            r.in_a_row
        ),
    };
    let pack = r.pack_min.map_or(String::new(), |m| {
        format!(
            "\n{} {m} {}",
            a.t("統制パックがあるので、このあと続けて", "A control pack asks for"),
            a.t("回一致するまでは影のままです。", "agreements in a row first: until then it stays in the shadow.")
        )
    });
    person(
        if r.ready() { a.t("任せる", "Let it decide") } else { a.t("早めに任せる", "Let it decide early") },
        &["autonomy", "mode", &r.id, "live"],
        None,
        vec![],
        Some(format!(
            "{}{}{pack}{early}",
            r.described(a),
            a.t(
                "この規則があなたの名前で決めるようになります。抜き取りの確認や保留で、いつでも止められます。規則の番号は変わり、記録は新しく数え始めます。",
                "This rule will decide in your name. You can stop it at any time with a hold. Its id changes and its record starts anew.",
            )
        )),
        if r.ready() { "ok" } else { "warn" },
    )
}

fn try_shadow(a: &Ask, decision: &str, compartment: &str, times: u64) -> Action {
    // A rule judges a work only by its reviewer's advice: without one it records nothing.
    let limit = match decision {
        "accept" => a.t("\n対象は、レビュー役が ok と言った作業だけです。", "\nIt covers only works whose reviewer role said ok."),
        "rework" => a.t("\n対象は、レビュー役が懸念を挙げた作業だけです。", "\nIt covers only works whose reviewer role had concerns."),
        "act" => a.t("\n対象は、元に戻せる書き込みだけです。", "\nIt covers only writes that can be undone."),
        _ => "",
    };
    Action::Rule {
        label: a.t("影で試す", "Try in the shadow").into(),
        decision: decision.into(),
        compartment: compartment.into(),
        why: format!("{} {times} {}", a.t("この30日に手で", "decided by hand"), a.t("回決めた", "times in 30 days")),
        confirm: format!(
            "{} · {}\n{}{limit}",
            decision_name(a, decision),
            place(a, compartment),
            a.t(
                "規則は記録するだけで、まだ何も決めません。あなたの判断と一致するかを見てから任せられます。いつでも止められます。",
                "The rule only records what it would have decided, so you can compare it with your own decisions first. You can stop it at any time.",
            )
        ),
    }
}

/// The first policy: who answers for the rules.
fn first_policy(a: &Ask, exists: bool) -> Action {
    if exists {
        // It is the person's file: the one line is theirs to add, nothing is replaced.
        let mut filter = Map::new();
        filter.insert("file".into(), json!("autonomy.toml"));
        return Action::Go { label: a.t("owner を書く", "Name the owner").into(), layout: "settings:operator".into(), filter };
    }
    person(
        a.t("始める", "Start"),
        &["autonomy", "init"],
        None,
        vec![
            Field::new("owner", a.t("規則に責任を持つ人", "Who answers for the rules"), "text").flag("--owner").required(),
            Field::new("template", a.t("始め方", "How to start"), "choice")
                .flag("--template")
                .options(&["by-hand", "autonomous"])
                .value("by-hand")
                .required()
                .hint(a.t(
                    "by-hand：規則なし。あなたが決め、ひとつずつ任せます。autonomous：受理・差し戻し・振り分け・送信などを、すぐに規則が決め始めます",
                    "by-hand: no rules; you decide and delegate one at a time. autonomous: rules accept, send back, dispatch, send and more, at once",
                )),
            Field::new("tz", a.t("時刻帯（例 Asia/Tokyo、+09:00）", "Time zone (Asia/Tokyo, +09:00)"), "text").flag("--tz"),
        ],
        Some(
            a.t(
                "autonomy.toml を作ります。規則に任せた判断の責任は、ここに書いた人が持ちます。",
                "Writes autonomy.toml: the person named here answers for what its rules decide.",
            )
            .into(),
        ),
        "ok",
    )
}

/// Who decides what, as a ladder: by hand, tried in the shadow, decided by a rule, stopped.
/// Badge: the rules ready to decide.
pub(super) fn delegation(src: &Source, a: &Ask) -> Result<Panel, String> {
    Ok(delegation_of(&ladder(src)?, a))
}

fn delegation_of(l: &Ladder, a: &Ask) -> Panel {
    let hand = l
        .by_hand
        .iter()
        .map(|(d, c, n)| {
            let learnable = LEARNABLE.contains(&d.as_str());
            let waits = l.waits(d, c);
            let barred = l.barred(d);
            let note = if let Some(why) = barred {
                &format!("{}: {why}", a.t("。統制パックが規則に任せることを止めています", ". A control pack keeps rules from taking it"))
            } else if waits {
                a.t("。規則の追加が「あなたを待つこと」で待っています", ". A rule for it waits in your queue")
            } else if learnable {
                ""
            } else {
                a.t("。規則には鍵役などの指定が要ります", ". A rule needs more said (keys, a source)")
            };
            Item {
                title: format!("{} · {c}", decision_name(a, d)),
                subtitle: Some(format!("{} {n} {}{note}", a.t("30日で", "Decided"), a.t("回、手で決めました", "times by hand in 30 days"))),
                tone: (*n >= OFTEN && learnable && barred.is_none()).then(|| "info".into()),
                badges: vec![],
                compartment: Some(c.clone()),
                actions: if a.person && l.policy && learnable && !waits && barred.is_none() { vec![try_shadow(a, d, c, *n)] } else { vec![] },
                detail: json!({ "decision": d, "compartment": c, "times": n }),
            }
        })
        .collect();
    let (mut shadow, mut live, mut stopped) = (vec![], vec![], vec![]);
    for (at, r) in l.rungs.iter().enumerate() {
        let mut actions = vec![];
        let mode =
            |word: &str, label: &str, tone: &str, confirm: &str| person(label, &["autonomy", "mode", &r.id, word], None, vec![], Some(confirm.into()), tone);
        if a.person && r.ours && r.held.is_none() {
            if r.written_live {
                actions.push(mode(
                    "shadow",
                    a.t("影に戻す", "Back to the shadow"),
                    "warn",
                    a.t("この規則は決めるのをやめ、記録だけにします。判断はあなたに戻ります。", "The rule stops deciding and only records; you decide again."),
                ));
            } else if r.kept.is_none() {
                actions.push(go_live(a, r));
                // The first rule that takes a request answers: without this one, the next does.
                let next = l.rungs[at + 1..].iter().find(|x| {
                    x.live && x.held.is_none() && (x.compartment == "*" || r.compartment == "*" || x.compartment == r.compartment) && {
                        let theirs = decisions_of(&x.detail["rule"]);
                        decisions_of(&r.detail["rule"]).iter().any(|d| theirs.contains(d))
                    }
                });
                let then = match next {
                    Some(x) => format!(
                        "{} {}",
                        a.t("消すと、後ろにある次の規則があなたの名前で決め始めます：", "Without it, the rule behind it starts to decide in your name:"),
                        x.id
                    ),
                    None => a
                        .t("まだ何も決めていない規則なので、いまの判断は変わりません。", "It decides nothing yet, so what is decided now stays as it is.")
                        .into(),
                };
                actions.push(person(
                    a.t("消す", "Remove"),
                    &["autonomy", "remove", &r.id],
                    None,
                    vec![],
                    Some(format!("{}{}\n{then}", r.described(a), a.t("この規則を autonomy.toml から消します。", "Takes this rule out of autonomy.toml."))),
                    "warn",
                ));
            }
        }
        // What cpt decides itself (a built-in rule) has no hold of its own.
        let own = format!("rule:{}", r.id);
        match &r.held {
            // A wider hold stops more than this rule: it is lifted where all holds are.
            Some(h) if *h != own => actions.extend(a.go(&["holds"], a.t("保留を見る", "See the hold"))),
            _ if r.id.starts_with("r-") => actions.extend(hold_or_lift(a, &own, r.held.is_some())),
            _ => {}
        }
        let record = if r.agreed + r.disagreed == 0 {
            a.t("まだ照らし合わせていません", "not compared with you yet").to_owned()
        } else {
            format!("{} {} · {} {}", a.t("一致", "agreed"), r.agreed, a.t("不一致", "disagreed"), r.disagreed)
        };
        let (subtitle, tone, lane) = if let Some(h) = &r.held {
            let by = if *h == own { String::new() } else { format!(" ({h})") };
            (format!("{}{by} · {record}", a.t("止めています", "Held")), "bad", &mut stopped)
        } else if r.live {
            (format!("{} {} {} · {record}", a.t("30日で", "Decided"), r.decided, a.t("件を決めました", "in 30 days")), "ok", &mut live)
        } else if let Some(k) = &r.kept {
            (format!("{}: {k} · {record}", a.t("まだ影のまま", "Still in the shadow")), "warn", &mut shadow)
        } else if r.ready() {
            (format!("{} {} {}", a.t("続けて", "Agreed"), r.in_a_row, a.t("回一致。任せられます", "times in a row: ready to decide")), "ok", &mut shadow)
        } else {
            let compared = if r.agreed + r.disagreed == 0 { String::new() } else { format!(" · {record}") };
            (format!("{} {}/{READY}{compared}", a.t("続けて一致", "Agreed in a row"), r.in_a_row), "info", &mut shadow)
        };
        lane.push(Item {
            title: r.title(a),
            subtitle: Some(std::iter::once(subtitle).chain(r.says(a)).collect::<Vec<_>>().join(" · ")),
            tone: Some(tone.into()),
            badges: r.proposed_by().map(|_| a.t("AI の提案", "Proposed by an AI").to_owned()).into_iter().collect(),
            compartment: Some(r.compartment.clone()).filter(|c| c != "*"),
            actions,
            detail: r.detail.clone(),
        });
    }
    let lane = |key: &str, title: &str, tone: &str, items: Vec<Item>| Lane { key: key.into(), title: title.into(), tone: Some(tone.into()), items };
    let lanes = vec![
        lane("hand", a.t("あなたが決めている", "You decide"), "muted", hand),
        lane("shadow", a.t("影で試している", "Tried in the shadow"), "info", shadow),
        lane("live", a.t("任せている", "Rules decide"), "ok", live),
        lane("held", a.t("止めている", "Held"), "bad", stopped),
    ];
    let ready = l.rungs.iter().filter(|r| r.ready() && a.compartment().is_none_or(|c| r.compartment == "*" || r.compartment == c)).count() as u64;
    let mut p = panel(View::Board { lanes, empty: Some(a.t("まだ判断の記録がありません", "Nothing decided yet").into()) }, Some(ready));
    if a.person && !l.policy {
        p.actions.push(first_policy(a, l.exists));
        p.hint = Some(a.t("規則がまだありません。まず責任を持つ人を決めます", "No rules yet: first say who answers for them").into());
    }
    p
}

/// `cpt matter list` as lanes: what waits, what goes on, what is stopped, what ended.
/// Badge: the matters that wait on a person.
pub(super) fn matters(src: &Source, a: &Ask) -> Result<Panel, String> {
    Ok(matters_of(&items(&src.json(None, &["matter", "list"], "cpt.matter-list/1")?), &held_scopes(src)?, a))
}

fn matters_of(list: &[Value], held: &[String], a: &Ask) -> Panel {
    let (mut waits, mut going, mut stopped, mut ended) = (vec![], vec![], vec![], vec![]);
    let mut waiting = 0u64;
    for m in list {
        let r = s(&m["matter"]);
        let c = r.split('/').next().unwrap_or_default().to_owned();
        let over = m["status"] != "active";
        let on_person = m["acts_waiting"].as_array().is_some_and(|x| !x.is_empty());
        let for_ = s(&m["waits_for"]);
        let mut actions = vec![];
        if !over {
            let scope = format!("matter:{r}");
            actions.extend(hold_or_lift(a, &scope, held.contains(&scope)));
            if a.person {
                actions.push(person(
                    a.t("打ち切る", "Abandon"),
                    &["matter", "abandon", &r],
                    None,
                    vec![Field::new("reason", a.t("理由", "Reason"), "text").flag("--reason").required()],
                    Some(format!("{r}: {}", a.t("この案件を終わりにします。元には戻せません。", "Ends this matter. It cannot be undone."))),
                    "bad",
                ));
            }
        }
        let (lane, tone) = if over {
            (&mut ended, if m["status"] == "done" { "ok" } else { "muted" })
        } else if m["held"].is_string() {
            (&mut stopped, "bad")
        } else if on_person {
            waiting += u64::from(a.compartment().is_none_or(|x| x == c));
            (&mut waits, "warn")
        } else {
            (&mut going, "info")
        };
        lane.push(Item {
            title: format!("{} · {}", s(&m["process"]), s(&m["state"])),
            subtitle: (!for_.is_empty() && !over).then(|| format!("{}{}", a.t("待っているもの: ", "Waits for: "), short(&m["waits_for"], 160))),
            tone: Some(tone.into()),
            badges: vec![c.clone(), r.clone()],
            compartment: Some(c),
            actions,
            detail: m.clone(),
        });
    }
    // Newest last in cpt's list: the ones that ended last first, and not all of them.
    ended.reverse();
    ended.truncate(20);
    let lane = |key: &str, title: &str, tone: &str, items: Vec<Item>| Lane { key: key.into(), title: title.into(), tone: Some(tone.into()), items };
    let lanes = vec![
        lane("waits", a.t("判断を待つ", "Waiting on a decision"), "warn", waits),
        lane("going", a.t("進んでいる", "Going on"), "info", going),
        lane("held", a.t("止めている", "Held"), "bad", stopped),
        lane("ended", a.t("終わった", "Ended"), "muted", ended),
    ];
    let empty =
        a.t("案件はありません。決まった手順で進む仕事（process）を定義すると、ここに並びます", "No matters: work that follows a defined process shows here");
    panel(View::Board { lanes, empty: Some(empty.into()) }, Some(waiting))
}

/// `cpt work stats`: how the works of each recipe went. Badge: the recipes worth mending.
pub(super) fn recipes(src: &Source, a: &Ask) -> Result<Panel, String> {
    Ok(recipes_of(&items(&src.json(None, &["work", "stats"], "cpt.work-stats/1")?), a))
}

/// What `cpt work stats` calls the works opened without a recipe.
const BY_HAND: &str = "(by hand)";

/// Most first deliveries were sent back, over enough works to say so.
fn needs_mending(w: &Value) -> bool {
    // Works opened by hand have no recipe to mend.
    if w["recipe"] == BY_HAND {
        return false;
    }
    let judged = w["accepted"].as_u64().unwrap_or_default() + w["rejected"].as_u64().unwrap_or_default();
    judged >= 3 && w["accepted_first_time"].as_f64().is_some_and(|x| x < 0.5)
}

fn recipes_of(list: &[Value], a: &Ask) -> Panel {
    let mut rows: Vec<Row> = list
        .iter()
        .map(|w| {
            let c = s(&w["compartment"]);
            let recipe = s(&w["recipe"]);
            let last = w["review_notes"].as_array().and_then(|n| n.last());
            let note = last.map(|n| if n.is_string() { short(n, 80) } else { short(&n["note"], 80) }).unwrap_or_default();
            Row {
                key: format!("{c}:{recipe}"),
                cells: cells(&[
                    ("recipe", json!(if recipe == BY_HAND { a.t("（型なし）", "(by hand)").to_owned() } else { recipe })),
                    ("compartment", json!(c)),
                    ("opened", w["opened"].clone()),
                    ("first", w["accepted_first_time"].clone()),
                    ("reworks", w["reworks"].clone()),
                    ("stuck", json!(w["stuck"].as_array().map_or(0, Vec::len))),
                    ("note", json!(note)),
                ]),
                tone: Some(if needs_mending(w) { "warn" } else { "ok" }.into()),
                compartment: Some(c),
                actions: vec![],
                detail: w.clone(),
            }
        })
        .collect();
    rows.sort_by_key(|r| r.tone.as_deref() != Some("warn"));
    let n = list.iter().filter(|w| needs_mending(w) && a.compartment().is_none_or(|c| w["compartment"] == c)).count() as u64;
    let cols = vec![
        col("recipe", a.t("型", "Recipe"), "text"),
        col("compartment", a.t("コンパートメント", "Compartment"), "badge"),
        col("opened", a.t("作業", "Works"), "number"),
        col("first", a.t("一回で受理", "Accepted first time"), "rate"),
        col("reworks", a.t("差し戻し", "Sent back"), "number"),
        col("stuck", a.t("行き詰まり", "Stuck"), "number"),
        col("note", a.t("最近の指摘", "Last review note"), "text"),
    ];
    panel(table(cols, rows, a.t("まだ作業がありません", "No works yet")), Some(n))
}

/// `cpt knowledge list` and `health`: what waits to be taken in, then what needs a look.
/// Badge: the proposals and the reported problems.
pub(super) fn knowledge(src: &Source, a: &Ask) -> Result<Panel, String> {
    let mut missing = vec![];
    let list = part(a, a.t("提案", "proposals"), src.json(None, &["knowledge", "list"], "cpt.knowledge/1"), &mut missing);
    let health = part(a, a.t("メモの状態", "how notes do"), src.json(None, &["knowledge", "health"], "cpt.knowledge-health/1"), &mut missing);
    Ok(with_missing(knowledge_of(&list, &health, a), missing))
}

fn knowledge_of(list: &Value, health: &Value, a: &Ask) -> Panel {
    let mine = |c: &str| a.compartment().is_none_or(|x| x == c);
    let mut out = vec![];
    let mut n = 0u64;
    for p in list["proposed"].as_array().into_iter().flatten() {
        let (c, note) = (s(&p["compartment"]), s(&p["note"]));
        n += u64::from(mine(&c));
        let mut actions = vec![];
        if a.person {
            actions.push(person(
                a.t("共通に取り入れる", "Take into common"),
                &["knowledge", "promote", &c, &note],
                None,
                vec![Field::new("as", a.t("別の名前で（任意）", "Under another name (optional)"), "text").flag("--as")],
                Some(format!("{c}: {note}\n{}", a.t("すべてのコンパートメントが読めるようになります。", "Every compartment will be able to read it."))),
                "ok",
            ));
        }
        out.push(Item {
            title: note,
            subtitle: Some(format!("{} — {}", short(&p["why"], 160), s(&p["by"]))),
            tone: Some("warn".into()),
            badges: vec![c.clone(), a.t("提案", "Proposed").into()],
            compartment: Some(c),
            actions,
            detail: p.clone(),
        });
    }
    let rank = |i: &Value| match i["state"].as_str() {
        Some("reported_problem") => 0,
        Some("changed_since_verified") => 1,
        Some("unverified") => 2,
        _ => 3,
    };
    let mut notes = items(health);
    notes.sort_by_key(|i| (rank(i), std::cmp::Reverse(i["used"].as_u64().unwrap_or_default())));
    n += notes.iter().filter(|i| rank(i) == 0 && mine(&s(&i["compartment"]))).count() as u64;
    for i in notes.iter().take(200) {
        let (state, tone) = match rank(i) {
            0 => (a.t("問題の報告あり", "Problem reported"), "bad"),
            1 => (a.t("確認後に変わった", "Changed since checked"), "warn"),
            2 => (a.t("未確認", "Not checked"), "muted"),
            _ => (a.t("確認済み", "Checked"), "ok"),
        };
        let count = |k: &str| i[k].as_u64().unwrap_or_default();
        let c = s(&i["compartment"]);
        out.push(Item {
            title: s(&i["item"]),
            subtitle: Some(format!("{} {} · {} {}", a.t("渡した", "given"), count("delivered"), a.t("役立った", "used"), count("used"))),
            tone: Some(tone.into()),
            badges: vec![c.clone(), state.into()],
            compartment: Some(c),
            actions: vec![],
            detail: i.clone(),
        });
    }
    panel(View::List { items: out, empty: Some(a.t("知識のメモはまだありません", "No notes yet").into()) }, Some(n))
}

/// What went out and may go out: writes nobody knows the outcome of, messages that wait, and
/// the programs outside that hold a key to a compartment. Badge: the writes to settle.
pub(super) fn outside(src: &Source, a: &Ask) -> Result<Panel, String> {
    let mut missing = vec![];
    let acts = part(a, a.t("書き込み", "writes"), src.json(None, &["act", "list"], "cpt.act-list/1"), &mut missing);
    let sends = part(a, a.t("メッセージ", "messages"), src.json(None, &["send", "list"], "cpt.send-list/1"), &mut missing);
    let grants = part(a, a.t("外のプログラムへの許可", "programs outside"), src.json(None, &["mcp", "grants"], "cpt.mcp-grants/1"), &mut missing);
    // cpt lists the grants of every tree this person manages: another tree's are not this one's.
    let root = std::fs::canonicalize(&src.root).unwrap_or_else(|_| src.root.clone());
    let grants: Vec<Value> = items(&grants).into_iter().filter(|g| g["root"].as_str().is_none_or(|r| std::path::Path::new(r) == root)).collect();
    Ok(with_missing(outside_of(&items(&acts), &items(&sends), &grants, a), missing))
}

/// `p` with what could not be read said first.
fn with_missing(mut p: Panel, missing: Vec<Item>) -> Panel {
    if let View::List { items, .. } = &mut p.view {
        items.splice(0..0, missing);
    }
    p
}

fn act_ref(x: &Value) -> String {
    s(&x["act"])
}

fn outside_of(acts: &[Value], sends: &[Value], grants: &[Value], a: &Ask) -> Panel {
    let mut out = vec![];
    let mut n = 0u64;
    let settle_first = |x: &&Value| x["requires_settlement"] != true;
    let mut acts: Vec<&Value> = acts.iter().filter(|x| x["requires_settlement"] == true || !x["waits"].is_null()).collect();
    acts.sort_by_key(settle_first);
    for x in acts {
        let r = act_ref(x);
        let c = r.split('/').next().unwrap_or_default().to_owned();
        let settle = x["requires_settlement"] == true;
        n += u64::from(settle && a.compartment().is_none_or(|w| w == c));
        let mut actions = vec![];
        if settle && a.person {
            for (word, label, tone) in
                [("made", a.t("書き込まれていた", "It was made"), "ok"), ("not-made", a.t("書き込まれていない", "It was not made"), "warn")]
            {
                actions.push(person(
                    label,
                    &["act", "settle", &r, word],
                    None,
                    vec![Field::new("reason", a.t("何を見て確かめたか", "What you looked at, and what it showed"), "textarea").flag("--reason").required()],
                    Some(a.t("相手のサービスを実際に見て、確かめた結果を記録します。", "Look at the service itself first, then record what you saw.").into()),
                    tone,
                ));
            }
        }
        out.push(Item {
            title: format!("{} · {}", s(&x["tool"]), r),
            subtitle: Some(
                if settle {
                    a.t("書き込みが届いたか分かりません。相手のサービスで確かめてください", "Nobody knows whether this write was made: look at the service")
                } else {
                    a.t("書き込みが判断を待っています", "A write that waits on a decision")
                }
                .into(),
            ),
            tone: Some(if settle { "bad" } else { "warn" }.into()),
            badges: vec![c.clone(), a.t("書き込み", "Write").into()],
            compartment: Some(c),
            actions,
            detail: x.clone(),
        });
    }
    for e in sends {
        let c = s(&e["compartment"]);
        // Its text is not here: it is read whole where it is approved, in the queue, or at the
        // terminal on a channel that asks for the exact text.
        let exact = e["exact_review"] == true;
        let action = if exact {
            Some(copy(a.t("コマンドをコピー", "Copy the command"), format!("cpt send inspect {}", s(&e["envelope"]))))
        } else {
            a.go(&["queue"], a.t("読んで決める", "Read and decide"))
        };
        out.push(Item {
            title: format!("{} → {}", s(&e["channel"]), s(&e["to"])),
            subtitle: Some(format!(
                "{} {}",
                s(&e["chars"]),
                if exact {
                    a.t(
                        "文字。全文の確認が要るので、端末の cpt send inspect で読んで承認します",
                        "characters: read and approve its exact text at the terminal (cpt send inspect)",
                    )
                } else {
                    a.t("文字。送る前に「あなたを待つこと」で読んで決めます", "characters: read it in your queue before it goes")
                }
            )),
            tone: Some("warn".into()),
            badges: vec![c.clone(), a.t("メッセージ", "Message").into()],
            compartment: Some(c),
            actions: action.into_iter().collect(),
            detail: e.clone(),
        });
    }
    for g in grants {
        let c = s(&g["compartment"]);
        let id = s(&g["grant"]);
        let mut actions = vec![];
        if a.person {
            actions.push(person(
                a.t("つながりを切る", "Cut it off"),
                &["mcp", "revoke", &id],
                None,
                vec![],
                Some(format!(
                    "{} → {c}: {}",
                    s(&g["destination"]),
                    a.t("このプログラムは cpt の中を読めなくなります。", "This program will no longer reach what cpt holds.")
                )),
                "bad",
            ));
        }
        out.push(Item {
            title: format!("{} ({})", s(&g["destination"]), s(&g["mode"])),
            subtitle: Some(format!("{}{}", a.t("外のプログラムが読めます。期限: ", "An outside program reaches it until "), s(&when(&g["expires"])))),
            tone: Some("info".into()),
            badges: vec![c.clone(), a.t("接続", "Connection").into()],
            compartment: Some(c),
            actions,
            detail: g.clone(),
        });
    }
    panel(
        View::List {
            items: out, empty: Some(a.t("外へ出るもの、外からのつながりはありません", "Nothing going out, and nothing outside is connected").into())
        },
        Some(n),
    )
}

/// What `next` looks at. Each part is what cpt said, or `null` when it could not (one
/// question that fails does not take the others with it).
#[derive(Default)]
struct Seen {
    ladder: Option<Ladder>,
    digest: Value,
    loops: Value,
    stats: Value,
    knowledge: Value,
    health: Value,
    cost: Value,
    kits: Value,
    acts: Value,
    queue: Value,
    works: Value,
    /// What could not be read: these suggestions are without it.
    failed: Vec<String>,
}

/// What is worth doing next to get more out of cpt, from how it is used now: the most
/// pressing first, each with why and one thing to do.
pub(super) fn next(src: &Source, a: &Ask) -> Result<Panel, String> {
    if src.compartments.is_empty() {
        return Ok(next_of(&Seen::default(), false, a));
    }
    let get = |args: &'static [&'static str], schema: &'static str| move || src.json(None, args, schema).map_err(|e| format!("cpt {}: {e}", args.join(" ")));
    // A dozen questions, each a process of its own: asked at once, four at a time or so.
    let seen = std::thread::scope(|t| {
        let ladder = t.spawn(|| ladder(src));
        let digest = t.spawn(get(&["autonomy", "digest", "--since", "7d"], "cpt.autonomy-digest/1"));
        let loops = t.spawn(get(&["loop", "list"], "cpt.loops/1"));
        let stats = t.spawn(get(&["work", "stats"], "cpt.work-stats/1"));
        let (ladder, digest, loops, stats) = (ladder.join(), digest.join(), loops.join(), stats.join());
        let knowledge = t.spawn(get(&["knowledge", "list"], "cpt.knowledge/1"));
        let health = t.spawn(get(&["knowledge", "health"], "cpt.knowledge-health/1"));
        let cost = t.spawn(get(&["cost"], "cpt.cost/1"));
        let kits = t.spawn(get(&["kit", "list"], "cpt.kit-list/1"));
        let (knowledge, health, cost, kits) = (knowledge.join(), health.join(), cost.join(), kits.join());
        let acts = t.spawn(get(&["act", "list"], "cpt.act-list/1"));
        let queue = t.spawn(get(&["queue", "list"], "cpt.queue/1"));
        let works = t.spawn(get(&["work", "list"], "cpt.work-list/2"));
        let mut failed = vec![];
        let mut take = |r: std::thread::Result<Result<Value, String>>| match r {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                failed.push(e);
                Value::Null
            }
            Err(_) => Value::Null,
        };
        let (digest, loops, stats) = (take(digest), take(loops), take(stats));
        let (knowledge, health, cost, kits) = (take(knowledge), take(health), take(cost), take(kits));
        let (acts, queue, works) = (take(acts.join()), take(queue.join()), take(works.join()));
        let ladder = match ladder {
            Ok(Ok(l)) => Some(l),
            Ok(Err(e)) => {
                failed.push(e);
                None
            }
            Err(_) => None,
        };
        Seen { ladder, digest, loops, stats, knowledge, health, cost, kits, acts, queue, works, failed }
    });
    Ok(next_of(&seen, true, a))
}

fn next_of(x: &Seen, compartments: bool, a: &Ask) -> Panel {
    let mut out: Vec<Item> = vec![];
    let mut add = |tone: &str, title: String, why: String, c: Option<&str>, action: Option<Action>| {
        if c.is_none_or(|c| a.compartment().is_none_or(|w| w == c)) {
            out.push(Item {
                title,
                subtitle: Some(why),
                tone: Some(tone.into()),
                badges: c.map(str::to_owned).into_iter().collect(),
                compartment: c.map(str::to_owned),
                actions: action.into_iter().collect(),
                detail: Value::Null,
            });
        }
    };
    let open = |label: &str, command: &str| Some(Action::Open { label: label.into(), command: command.into() });
    if !compartments {
        add(
            "warn",
            a.t("最初のコンパートメントを作る", "Make the first compartment").into(),
            a.t(
                "仕事や相手ごとに分けた場所です。エージェントはその中だけを読み書きします",
                "A place per client or purpose: agents read and write only inside it",
            )
            .into(),
            None,
            open(a.t("作る", "Make one"), "settings compartments"),
        );
    }
    let list = |v: &Value| items(v);
    let none = |v: &Value| v["items"].as_array().is_some_and(Vec::is_empty);
    // 1. What keeps something stopped or unknown.
    for c in count_by(&list(&x.acts), |v| (v["requires_settlement"] == true).then(|| act_ref(v).split('/').next().unwrap_or_default().to_owned())) {
        add(
            "bad",
            format!("{} {}", a.t("届いたか分からない書き込みを確かめる:", "Settle writes of unknown outcome:"), c.1),
            a.t("確かめるまで、続きの処理は止まったままです", "What follows them stays stopped until someone looks").into(),
            Some(&c.0),
            a.go(&["outside"], a.t("見る", "Open")),
        );
    }
    let stalled = list(&x.loops).iter().filter(|l| !l["stalled"].is_null()).count();
    if stalled > 0 {
        add(
            "bad",
            format!("{} {stalled}", a.t("止まったループを直す:", "Mend the stalled loops:")),
            a.t("繰り返し動くはずの処理が動いていません", "Work that should run again and again does not").into(),
            None,
            a.go(&["loops"], a.t("見る", "Open")),
        );
    }
    if let Some(l) = &x.ladder {
        for r in l.rungs.iter().filter(|r| r.held.as_ref().is_some_and(|h| h.starts_with("rule:"))) {
            add(
                "bad",
                format!("{} {}", a.t("止めた規則をどうするか決める:", "Decide about a held rule:"), r.title(a)),
                a.t("止めた理由を見て、解くかどうかを決めます", "Look at why it was held, then lift the hold or leave it").into(),
                Some(&r.compartment).filter(|c| *c != "*").map(String::as_str),
                a.go(&["delegation"], a.t("見る", "Open")),
            );
        }
    }
    if let Some(l) = &x.ladder {
        let new = l.rungs.iter().filter(|r| r.new_to_the_person() && a.compartment().is_none_or(|c| r.compartment == "*" || r.compartment == c)).count();
        if new > 0 {
            add(
                "info",
                format!("{} {new}", a.t("AI が書いた規則を見る:", "Look at rules an AI wrote:")),
                a.t("まだ記録するだけです。よければ任せ、要らなければ消せます", "They only record so far: let the good ones decide, remove the others").into(),
                None,
                a.go(&["delegation"], a.t("見る", "Open")),
            );
        }
    }
    // 2. What the person can clear now.
    let waiting = list(&x.queue).iter().filter(|q| a.compartment().is_none_or(|c| q["compartment"] == c)).count();
    if waiting >= 3 {
        add(
            "warn",
            format!("{} {waiting}", a.t("待っている判断を続けて片付ける:", "Clear what waits on you, one after another:")),
            a.t("一件ずつ、理由と影響を見ながら決められます", "One at a time, each with why and what happens").into(),
            None,
            open(a.t("始める", "Start"), "triage"),
        );
    }
    let samples = match a.compartment() {
        Some(c) => list_at(&x.digest, "decided").filter(|d| d["sampled"] == true && d["agreed"].is_null() && d["compartment"] == c).count() as u64,
        None => x.digest["samples_waiting"].as_u64().unwrap_or_default(),
    };
    if samples > 0 {
        add(
            "warn",
            format!("{} {samples}", a.t("規則の判断を抜き取りで確かめる:", "Check sampled rule decisions:")),
            a.t("確かめるほど、安心して任せられる範囲が広がります", "Each check tells how far the rules can be trusted").into(),
            None,
            a.go(&["rules"], a.t("確かめる", "Check")),
        );
    }
    // 3. What makes the next weeks lighter.
    if let Some(l) = &x.ladder {
        for r in l.rungs.iter().filter(|r| r.ready()) {
            add(
                "ok",
                format!("{} {}", a.t("規則に任せる:", "Let a rule decide:"), r.title(a)),
                format!(
                    "{} {} {}",
                    a.t("影での判断が、続けて", "Its shadow decisions agreed with yours"),
                    r.in_a_row,
                    a.t("回あなたと一致しました", "times in a row")
                ),
                Some(&r.compartment).filter(|c| *c != "*").map(String::as_str),
                if a.person { Some(go_live(a, r)) } else { a.go(&["delegation"], a.t("見る", "Open")) },
            );
        }
        for (d, c, n) in l.by_hand.iter().filter(|(d, c, n)| *n >= OFTEN && !l.waits(d, c) && l.barred(d).is_none() && LEARNABLE.contains(&d.as_str())).take(2)
        {
            let act = match (a.person, l.policy) {
                (true, true) => Some(try_shadow(a, d, c, *n)),
                (true, false) => Some(first_policy(a, l.exists)),
                _ => a.go(&["delegation"], a.t("見る", "Open")),
            };
            add(
                "info",
                format!("{} {}", a.t("同じ判断を規則で試す:", "Try a rule for a repeated decision:"), decision_name(a, d)),
                format!("{} {n} {}", a.t("この30日に", "You decided it"), a.t("回、手で決めています", "times by hand in 30 days")),
                Some(c),
                act,
            );
        }
    }
    for w in list(&x.stats).iter().filter(|w| needs_mending(w)) {
        add(
            "warn",
            format!("{} {}", a.t("差し戻しの多い型を直す:", "Mend a recipe that is often sent back:"), s(&w["recipe"])),
            a.t("レビューの指摘を型に書き足すと、次から一回で通りやすくなります", "Write the review notes into the recipe, and the next works pass sooner")
                .into(),
            w["compartment"].as_str(),
            a.go(&["recipes"], a.t("成績を見る", "See how it does")),
        );
    }
    let proposed = x.knowledge["proposed"].as_array().map_or(0, |p| p.iter().filter(|p| a.compartment().is_none_or(|c| p["compartment"] == c)).count());
    if proposed > 0 {
        add(
            "info",
            format!("{} {proposed}", a.t("提案された知識を取り入れる:", "Take in proposed knowledge:")),
            a.t("一度の学びを、ほかの仕事でも使えるようにします", "What one work learned serves the others").into(),
            None,
            a.go(&["knowledge"], a.t("読む", "Read")),
        );
    }
    for c in count_by(&list(&x.health), |v| (v["state"] == "reported_problem").then(|| s(&v["compartment"]))) {
        add(
            "warn",
            format!("{} {}", a.t("問題が報告された知識を直す:", "Mend notes with a reported problem:"), c.1),
            a.t("エージェントが誤った前提で動くのを防ぎます", "Agents stop working from something wrong").into(),
            Some(&c.0),
            a.go(&["knowledge"], a.t("見る", "Open")),
        );
    }
    // 4. What to set up, once.
    if !list(&x.loops).is_empty() && x.loops["watch"].is_object() && x.loops["watch"]["installed_at"].is_null() {
        add(
            "info",
            a.t("ループの見張りを登録する", "Install the loops' watch").into(),
            a.t("ループが止まったときに知らせます", "It tells you when a loop stops").into(),
            None,
            Some(copy(a.t("コマンドをコピー", "Copy the command"), "cpt loop watch schedule install")),
        );
    }
    if x.cost["total"]["cost"].as_f64().is_some_and(|c| c > 0.0) && x.cost["budgets"].as_array().is_none_or(Vec::is_empty) {
        let mut filter = Map::new();
        filter.insert("file".into(), json!("budgets.toml"));
        add(
            "info",
            a.t("月の予算を決める", "Set a monthly budget").into(),
            a.t("8割で知らせ、上限で止めます", "It warns at 80% and stops at the limit").into(),
            None,
            Some(Action::Go { label: a.t("決める", "Set it").into(), layout: "settings:operator".into(), filter }),
        );
    }
    if compartments && (none(&x.kits) || none(&x.works)) {
        add(
            "info",
            a.t("やりたいことを言葉で頼む", "Say what you want done").into(),
            a.t("合う仕事の型（キット）と必要な準備を cpt が示し、下書きまで進めます", "cpt finds the kit that fits and what it needs, and goes on to a draft")
                .into(),
            None,
            open(a.t("頼む", "Ask"), "request do"),
        );
    }
    if a.person && !["delegation", "recipes", "outside"].iter().any(|k| a.has(k)) {
        add(
            "info",
            a.t("目的別のタブを足す", "Add the tabs by purpose").into(),
            a.t("任せる・育てる・見守るのタブが、いまの設定にはありません", "Your settings have no Delegate, Grow and Watch tabs").into(),
            None,
            open(a.t("足す", "Add them"), "settings layouts"),
        );
    }
    let more = out.len().saturating_sub(SHOWN);
    out.truncate(SHOWN);
    let mut p = panel(
        View::List {
            items: out,
            empty: Some(
                if x.failed.is_empty() {
                    a.t("いまは特にありません。順調です", "Nothing for now: all is well")
                } else {
                    a.t("分かる範囲ではありません", "Nothing, as far as could be read")
                }
                .into(),
            ),
        },
        None,
    );
    if !x.failed.is_empty() {
        p.hint = Some(format!("{}: {}", a.t("一部を読めませんでした", "Some could not be read"), short(&json!(x.failed.join(" / ")), 300)));
    } else if more > 0 {
        p.hint = Some(format!("{} {more} {}", a.t("ほかに", "And"), a.t("件。上から順に片付けてください", "more, after these")));
    }
    p
}

/// The array at `k`.
fn list_at<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}

/// How many of `list` fall under each key `of` gives, by key.
fn count_by(list: &[Value], of: impl Fn(&Value) -> Option<String>) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for k in list.iter().filter_map(of) {
        *out.entry(k).or_default() += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask() -> Ask {
        Ask {
            locale: "en".into(),
            person: true,
            layouts: vec![("today".into(), vec!["queue".into()]), ("delegate".into(), vec!["delegation".into(), "rules".into()])],
            ..Ask::default()
        }
    }
    #[test]
    fn the_first_time_rate_is_judged_by_the_row_not_by_its_height() {
        let stat =
            |r: &str, accepted: u64, first: f64| json!({ "compartment": "a", "recipe": r, "accepted": accepted, "rejected": 0, "accepted_first_time": first });
        let p = recipes_of(&[stat("good@1", 9, 0.95), stat("weak@1", 3, 0.33), stat("new@1", 1, 0.0)], &ask());
        let View::Table { columns, rows, .. } = p.view else { panic!() };
        assert_eq!(columns.iter().find(|c| c.key == "first").unwrap().kind, "rate");
        let tones: BTreeMap<_, _> = rows.iter().map(|r| (r.key.as_str(), r.tone.as_deref().unwrap())).collect();
        assert_eq!(tones, BTreeMap::from([("a:good@1", "ok"), ("a:weak@1", "warn"), ("a:new@1", "ok")]));
    }

    fn answered(d: &str, c: &str, word: &str, by: &str) -> Value {
        json!({ "state": "answered", "kind": "decide", "decision": d, "compartment": c, "answer": { "word": word, "by": by } })
    }
    fn rule(id: &str, d: &str, c: &str, mode: &str) -> Value {
        json!({ "id": id, "decision": d, "compartment": c, "mode": mode, "written_in": "autonomy.toml" })
    }
    fn lane<'a>(p: &'a Panel, key: &str) -> &'a [Item] {
        let View::Board { lanes, .. } = &p.view else { panic!("a board") };
        &lanes.iter().find(|l| l.key == key).unwrap().items
    }
    fn argvs(i: &Item) -> Vec<String> {
        i.actions.iter().filter_map(|x| if let Action::Person { argv, .. } = x { Some(argv.join(" ")) } else { None }).collect()
    }

    fn a_ladder() -> Ladder {
        let shown = json!({ "policy": { "owner": "t", "rules": [
            rule("r-ready", "accept", "a", "shadow"), rule("r-new", "send", "*", "shadow"), rule("r-live", "dispatch", "a", "live"),
            rule("r-held", "act", "a", "live"), { "id": "r-pack", "decision": "agenda", "compartment": "a", "mode": "live", "written_in": "autonomy.toml", "shadowed_by": "pack x" },
        ] }, "never": ["policy"] });
        let digest = json!({ "rules": { "r-ready": { "shadow": 6, "shadow_agreed": 6, "agreed_in_a_row": 6 }, "r-new": { "shadow": 1, "shadow_agreed": 1, "agreed_in_a_row": 1 } } });
        let queue: Vec<Value> = (0..3)
            .map(|_| answered("accept", "b", "rework", "person"))
            .chain([answered("accept", "a", "accept", "person"), answered("policy", "a", "apply", "person"), answered("dispatch", "b", "a", "policy:r-1")])
            .collect();
        ladder_of(&shown, &digest, &queue, &["rule:r-held".into()])
    }

    #[test]
    fn the_ladder_says_who_decides_and_offers_the_next_rung() {
        let l = a_ladder();
        // Ruled already, never delegated, decided by a rule: none is the person's by hand.
        assert_eq!(l.by_hand, [("rework".to_owned(), "b".to_owned(), 3)]);
        let p = delegation_of(&l, &ask());
        assert_eq!(p.badge, Some(1));
        assert!(matches!(&lane(&p, "hand")[0].actions[0], Action::Rule { decision, compartment, .. } if decision == "rework" && compartment == "b"));
        let shadow = lane(&p, "shadow");
        assert_eq!(argvs(&shadow[0]), ["autonomy mode r-ready live", "autonomy remove r-ready"]);
        // A pack keeps it: it is not offered as if the person could let it decide.
        assert_eq!(argvs(&shadow[2]), ["autonomy mode r-pack shadow"]);
        assert_eq!(argvs(&lane(&p, "live")[0]), ["autonomy mode r-live shadow"]);
        // Held: lifted first, its mode is not changed.
        assert_eq!(argvs(&lane(&p, "held")[0]), ["unhold rule:r-held"]);
        // Nobody's console offers none of it.
        let seen = delegation_of(&l, &Ask { person: false, ..ask() });
        assert!(seen.all_actions().iter().all(|x| !matches!(x, Action::Person { .. } | Action::Rule { .. })));
    }

    #[test]
    fn a_rule_an_ai_wrote_says_what_it_covers_and_who_wrote_it_before_it_goes_live() {
        let mut r = rule("r-ai", "act", "a", "shadow");
        r.as_object_mut().unwrap().extend(
            json!({ "irreversible": true, "tools": ["merge"], "sample": 0.0, "keys": [], "windows": [], "proposed_by": "external:x", "why": "merges are routine" }).as_object().unwrap().clone(),
        );
        let l = ladder_of(&json!({ "exists": true, "policy": { "owner": "t", "rules": [r] } }), &Value::Null, &[], &[]);
        let p = delegation_of(&l, &ask());
        let i = &lane(&p, "shadow")[0];
        assert_eq!(i.badges, ["Proposed by an AI"]);
        assert_eq!(argvs(i), ["autonomy mode r-ai live", "autonomy remove r-ai"]);
        for x in &i.actions {
            let Action::Person { confirm: Some(c), .. } = x else { continue };
            for w in ["merges are routine", "Operations: merge", "cannot be undone", "Proposed by: external:x"] {
                assert!(c.contains(w) && i.subtitle.as_deref().unwrap().contains(w), "{w}: {c}");
            }
            assert!(!c.contains("windows") && !c.contains("sample"), "{c}");
        }
        // Taking out one that a live rule stands behind lets that one decide: said before it is done.
        let behind = json!({ "exists": true, "policy": { "owner": "t", "rules": [rule("r-1", "send", "a", "shadow"), rule("r-2", "send", "*", "live")] } });
        let p = delegation_of(&ladder_of(&behind, &Value::Null, &[], &[]), &ask());
        assert!(lane(&p, "shadow")[0]
            .actions
            .iter()
            .any(|x| matches!(x, Action::Person { argv, confirm: Some(c), .. } if argv[1] == "remove" && c.contains("starts to decide") && c.contains("r-2"))));
        // Told once in what to do next, until it was compared with the person's own answers.
        let told = |l: Ladder| next_of(&Seen { ladder: Some(l), ..Seen::default() }, true, &ask());
        assert!(serde_json::to_string(&told(l)).unwrap().contains("rules an AI wrote"));
        assert!(!serde_json::to_string(&told(a_ladder())).unwrap().contains("rules an AI wrote"));
    }

    #[test]
    fn a_pack_a_wider_hold_and_a_rule_of_several_decisions_are_seen_as_they_apply() {
        let mut kept = rule("r-kept", "accept", "a", "shadow");
        kept["shadow_agreed_min"] = json!(20);
        let mut both = rule("cedar-1", "accept,rework", "b", "live");
        both["decisions"] = json!(["accept", "rework"]);
        let shown = |packs: Value| json!({ "exists": true, "policy": { "owner": "t", "rules": [kept.clone(), both.clone(), rule("r-send", "send", "*", "live")], "packs": packs } });
        let digest = json!({ "rules": { "r-kept": { "agreed_in_a_row": 6 } },
            "decided": [{ "rule": "r-send", "mode": "live" }, { "rule": "r-send", "mode": "shadow", "agreed": true }] });
        let queue: Vec<Value> = [
            answered("accept", "b", "rework", "person"),
            answered("act", "a", "deliver", "person"),
            answered("promote", "a", "promote", "person"),
        ]
        .into_iter()
        .chain([json!({ "state": "closed", "kind": "decide", "decision": "dispatch", "compartment": "a", "answer": { "word": "company-b", "by": "person" } })])
        .chain([json!({ "state": "closed", "kind": "decide", "decision": "send", "compartment": "a", "answer": { "word": "", "by": "" } })])
        .collect();
        let l = ladder_of(&shown(json!({ "p": { "live": true, "keys_min": { "act": 1 } } })), &digest, &queue, &["decision:send".into()]);
        // A decision a rule of several takes is not by hand; one made where the work was looked at is.
        assert_eq!(l.by_hand.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["act", "dispatch", "knowledge"]);
        let p = delegation_of(&l, &ask());
        assert!(lane(&p, "hand")[0].actions.is_empty(), "a pack asks for keys: a bare rule would never decide");
        // The person hears that the pack still asks for its own record.
        assert!(matches!(&lane(&p, "shadow")[0].actions[0], Action::Person { confirm: Some(c), .. } if c.contains("20")));
        // Held by its decision: not shown as deciding, nor lifted from here.
        let held = lane(&p, "held");
        assert!(held[0].subtitle.as_deref().unwrap().contains("decision:send") && argvs(&held[0]).is_empty(), "{held:?}");
        assert_eq!((l.rungs[2].decided, l.rungs[2].agreed), (1, 1), "of the period, live ones as decided");
        // A pack that keeps everything in the shadow: not offered, and why.
        let l = ladder_of(&shown(json!({ "p": { "live": false } })), &digest, &[], &[]);
        assert!(l.rungs.iter().all(|r| !r.ready() && !r.live));
        assert!(argvs(&lane(&delegation_of(&l, &ask()), "shadow")[0]).iter().all(|x| !x.contains("autonomy mode")));
    }

    #[test]
    fn what_could_not_be_read_is_said_and_is_never_all_is_well() {
        let src = Source {
            exe: "/nonexistent/cpt".into(),
            root: "/t".into(),
            compartments: vec![("a".into(), "/t/a".into())],
            person: None,
            person_until: None,
            refresh: None,
        };
        let p = next(&src, &ask()).unwrap();
        let View::List { empty, .. } = &p.view else { panic!("a list") };
        assert!(p.hint.as_deref().unwrap().contains("could not be read") && !empty.as_deref().unwrap().contains("all is well"));
        // One part missing leaves the others: here, a row for each.
        let View::List { items, .. } = outside(&src, &ask()).unwrap().view else { panic!("a list") };
        assert_eq!(items.len(), 3);
        assert!(delegation(&src, &ask()).is_err());
    }

    #[test]
    fn a_rule_that_waits_in_the_queue_is_not_proposed_again() {
        let mut queue: Vec<Value> = (0..4).map(|_| answered("send", "a", "send", "person")).collect();
        queue.push(json!({ "state": "open", "kind": "decide", "decision": "policy", "compartment": "a", "title": "add\n+ decision = \"send\"\n+ compartment = \"a\"" }));
        let l = ladder_of(&json!({ "policy": { "owner": "t", "rules": [] } }), &json!({}), &queue, &[]);
        assert!(lane(&delegation_of(&l, &ask()), "hand")[0].actions.is_empty());
        let p = next_of(&Seen { ladder: Some(l), ..Seen::default() }, true, &ask());
        assert!(p.all_actions().iter().all(|x| !matches!(x, Action::Rule { .. })));
    }

    #[test]
    fn without_a_policy_the_first_step_is_who_answers_for_it() {
        let l = ladder_of(&json!({ "policy": { "rules": [] } }), &json!({}), &[answered("send", "a", "send", "person")], &[]);
        let p = delegation_of(&l, &ask());
        assert!(lane(&p, "hand")[0].actions.is_empty(), "a rule needs a policy first");
        assert!(matches!(&p.actions[0], Action::Person { argv, .. } if argv.join(" ") == "autonomy init"));
        // A file without an owner is the person's to edit: init would refuse to replace it.
        let l = ladder_of(&json!({ "exists": true, "policy": { "rules": [] } }), &json!({}), &[], &[]);
        assert!(matches!(&delegation_of(&l, &ask()).actions[0], Action::Go { layout, .. } if layout == "settings:operator"));
    }

    #[test]
    fn next_puts_the_pressing_first_and_every_action_leads_somewhere() {
        let x = Seen {
            ladder: Some(a_ladder()),
            digest: json!({ "samples_waiting": 2 }),
            kits: json!({ "items": [] }),
            stats: json!({ "items": [{ "compartment": "a", "recipe": "(by hand)", "accepted": 1, "rejected": 5, "accepted_first_time": 0.1 }, { "compartment": "a", "recipe": "r@1", "accepted": 3, "rejected": 1, "accepted_first_time": 0.25 }] }),
            ..Seen::default()
        };
        let p = next_of(&x, true, &ask());
        let View::List { items, .. } = &p.view else { panic!("a list") };
        let titles: Vec<&str> = items.iter().map(|i| i.title.split(':').next().unwrap()).collect();
        assert_eq!(
            titles,
            [
                "Decide about a held rule",
                "Check sampled rule decisions",
                "Let a rule decide",
                "Try a rule for a repeated decision",
                "Mend a recipe that is often sent back",
                "Say what you want done"
            ]
        );
        // The layout that has the panel, by what is in it; one nobody shows is not offered.
        assert!(matches!(&items[1].actions[0], Action::Go { layout, .. } if layout == "delegate"));
        assert!(items[4].actions.is_empty(), "no layout has the recipes");
        // Another compartment's are not this one's.
        let b = next_of(&x, true, &Ask { compartment: Some("b".into()), ..ask() });
        let View::List { items, .. } = &b.view else { panic!("a list") };
        assert!(items.iter().all(|i| i.compartment.as_deref().is_none_or(|c| c == "b")));
        // Nothing there yet: one way in.
        let p = next_of(&Seen::default(), false, &ask());
        assert!(matches!(&p.all_actions()[0], Action::Open { command, .. } if command == "settings compartments"));
    }

    #[test]
    fn what_is_outside_is_settled_or_cut_off_and_no_message_text_is_shown() {
        let acts = [
            json!({ "act": "a/a1", "tool": "create_issue", "requires_settlement": true }),
            json!({ "act": "a/a2", "tool": "x", "requires_settlement": false, "waits": null }),
        ];
        let sends = [json!({ "envelope": "e1", "compartment": "a", "channel": "mail", "to": "x", "chars": 10 })];
        let grants = [json!({ "grant": "g1", "compartment": "a", "destination": "codex", "mode": "read", "expires": 1_800_000_000 })];
        let p = outside_of(&acts, &sends, &grants, &ask());
        assert_eq!(p.badge, Some(1));
        let View::List { items, .. } = &p.view else { panic!("a list") };
        assert_eq!(items.len(), 3, "a write that is over is not shown");
        assert_eq!(argvs(&items[0]), ["act settle a/a1 made", "act settle a/a1 not-made"]);
        assert_eq!(argvs(&items[2]), ["mcp revoke g1"]);
        // One whose exact text must be approved is not in the queue: the command is given.
        let exact = [json!({ "envelope": "e2", "compartment": "a", "channel": "mail", "to": "x", "chars": 1, "exact_review": true })];
        assert!(matches!(&outside_of(&[], &exact, &[], &ask()).all_actions()[0], Action::Copy { text, .. } if text == "cpt send inspect e2"));
    }

    #[test]
    fn matters_stand_where_they_wait_and_an_ended_one_offers_nothing() {
        let m = |id: &str, status: &str, held: Value, acts: Value| json!({ "matter": format!("a/{id}"), "process": "p", "state": "s", "status": status, "held": held, "acts_waiting": acts, "waits_for": "x" });
        let list = [
            m("1", "active", Value::Null, json!(["w1"])),
            m("2", "active", Value::Null, json!([])),
            m("3", "active", json!("matter:a/3"), json!([])),
            m("4", "done", Value::Null, json!([])),
        ];
        let p = matters_of(&list, &["matter:a/3".into()], &ask());
        assert_eq!(p.badge, Some(1));
        assert_eq!(argvs(&lane(&p, "waits")[0]), ["matter abandon a/1"]);
        assert_eq!(argvs(&lane(&p, "held")[0]), ["unhold matter:a/3", "matter abandon a/3"]);
        assert!(lane(&p, "ended")[0].actions.is_empty() && lane(&p, "going").len() == 1);
    }

    #[test]
    fn knowledge_shows_proposals_then_problems() {
        let p = knowledge_of(
            &json!({ "proposed": [{ "compartment": "a", "note": "n.md", "why": "w", "by": "run" }] }),
            &json!({ "items": [{ "compartment": "a", "item": "ok.md", "state": "verified" }, { "compartment": "a", "item": "bad.md", "state": "reported_problem" }] }),
            &ask(),
        );
        let View::List { items, .. } = &p.view else { panic!("a list") };
        assert_eq!(items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["n.md", "bad.md", "ok.md"]);
        assert_eq!((p.badge, argvs(&items[0])), (Some(2), vec!["knowledge promote a n.md".to_owned()]));
    }
}
