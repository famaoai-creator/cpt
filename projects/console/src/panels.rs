//! The built-in panels: cpt's answers made into `cpt.panel/1`. Each reads what a person may
//! read outside a session; none decides anything.

use crate::config::{LayoutPanels, TODAY};
use crate::model::{Action, Column, DecisionBrief, Entry, Event, Field, Item, Panel, Row, Tile, View};
use crate::source::Source;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

mod answer_metrics;
pub use answer_metrics::review_one;
pub(crate) use answer_metrics::save_grade;
mod day;
pub(crate) mod master;

/// A built-in panel: its name (what a layout's `use` says), titles and the filters it takes.
pub struct Builtin {
    pub name: &'static str,
    pub ja: &'static str,
    pub en: &'static str,
    pub hint_ja: &'static str,
    pub hint_en: &'static str,
    pub filters: &'static [&'static str],
}

pub const BUILTIN: &[Builtin] = &[
    Builtin {
        name: "today",
        ja: "今日",
        en: "Today",
        hint_ja: "あなたを待つこと、判定、規則の確認、ループ、予定、保留、予算",
        hint_en: "What waits on you, reviews, rule checks, loops, agenda, holds, budgets",
        filters: &["compartment"],
    },
    Builtin {
        name: "next",
        ja: "次の一手",
        en: "Worth doing next",
        hint_ja: "いまの使い方から見て、次にやると効くこと",
        hint_en: "What would help most, from how you use cpt now",
        filters: &["compartment"],
    },
    Builtin {
        name: "delegation",
        ja: "任せ方",
        en: "Who decides",
        hint_ja: "手で決めていることを影で試し、一致したら任せる。いつでも止められます",
        hint_en: "Try in the shadow what you decide by hand, let it decide once it agrees, stop it any time",
        filters: &["compartment"],
    },
    Builtin {
        name: "matters",
        ja: "案件",
        en: "Matters",
        hint_ja: "決まった手順で進む仕事が、いまどこにあり、何を待っているか",
        hint_en: "Work that follows a process: where each stands and what it waits for",
        filters: &["compartment"],
    },
    Builtin {
        name: "answer_metrics",
        ja: "回答の品質と費用",
        en: "Reply quality and cost",
        hint_ja: "保管中の質問。正答率は採点済みの AI 回答のみ。費用は記録のある質問の推定定価。",
        hint_en: "Retained questions. Accuracy covers graded agent replies only. Cost is estimated list price for priced questions.",
        filters: &["compartment"],
    },
    Builtin {
        name: "recipes",
        ja: "仕事の型の成績",
        en: "How recipes do",
        hint_ja: "一回で受理された割合と、差し戻しの理由",
        hint_en: "How often a recipe's works pass the first time, and why not",
        filters: &["compartment"],
    },
    Builtin {
        name: "knowledge",
        ja: "知識",
        en: "Knowledge",
        hint_ja: "取り入れを待つ提案と、エージェントに渡しているメモの状態",
        hint_en: "Proposals to take in, and the state of the notes agents are given",
        filters: &["compartment"],
    },
    Builtin {
        name: "outside",
        ja: "外とのつながり",
        en: "In and out",
        hint_ja: "結果の分からない書き込み、送る前のメッセージ、外のプログラムへの許可",
        hint_en: "Writes of unknown outcome, messages not sent yet, programs let in from outside",
        filters: &["compartment"],
    },
    Builtin {
        name: "activity",
        ja: "いま動いているもの",
        en: "Active now",
        hint_ja: "実行中のセッション、進行中の作業、定期ループと保留",
        hint_en: "Running sessions, works in progress, loops and active holds",
        filters: &["compartment"],
    },
    Builtin {
        name: "artifacts",
        ja: "成果物",
        en: "Artifacts",
        hint_ja: "制作中からレビュー待ち・受け入れ済みまで、成果物の進み具合",
        hint_en: "Deliverables across in-progress, ready for review, accepted, and closed",
        filters: &["compartment", "status"],
    },
    Builtin {
        name: "rules",
        ja: "規則が決めたこと",
        en: "What rules decided",
        hint_ja: "あなたの名前で規則が決めたこと。抜き取りに同意・不同意を返します",
        hint_en: "What rules decided in your name; agree or disagree with the samples",
        filters: &["compartment"],
    },
    Builtin {
        name: "loops",
        ja: "ループ",
        en: "Loops",
        hint_ja: "OS が繰り返し動かすプログラムと、止まったことを知らせるループの監視",
        hint_en: "Programs the OS runs again and again, and the watch that tells a stall",
        filters: &["compartment"],
    },
    Builtin {
        name: "budget",
        ja: "予算",
        en: "Budgets",
        hint_ja: "今月の使った分（定価）と、コンパートメントごとの上限",
        hint_en: "This month's spending (list price) against each compartment's limit",
        filters: &[],
    },
    Builtin {
        name: "summary",
        ja: "いまの状況",
        en: "At a glance",
        hint_ja: "待っていること、判定待ち、動いているセッション、統制の状態",
        hint_en: "What waits, what to review, what runs, the controls",
        filters: &["compartment"],
    },
    Builtin {
        name: "queue",
        ja: "待っていること",
        en: "Waiting on you",
        hint_ja: "受理・送信・振り分け・質問。人の許可がある画面ではここで答え、見るだけの画面は端末を開きます",
        hint_en: "Accept, send, dispatch, questions. With the person's grant the console answers here; a view-only one opens a terminal",
        filters: &["compartment", "kind"],
    },
    Builtin {
        name: "questions",
        ja: "拡張からの質問",
        en: "Questions from extensions",
        hint_ja: "この画面で答えられる質問（cpt dialog）",
        hint_en: "Questions this console may answer (cpt dialog)",
        filters: &["compartment"],
    },
    Builtin {
        name: "works",
        ja: "作業",
        en: "Works",
        hint_ja: "目的・受理条件・証跡・判定",
        hint_en: "Goals, criteria, evidence, verdicts",
        filters: &["compartment", "status"],
    },
    Builtin {
        name: "sessions", ja: "セッション", en: "Sessions", hint_ja: "エージェントの実行", hint_en: "Agent runs", filters: &["compartment", "status"]
    },
    Builtin {
        name: "context",
        ja: "コンテクスト",
        en: "Context",
        hint_ja: "会話ごとの埋まり具合",
        hint_en: "How full each conversation is",
        filters: &["compartment"],
    },
    Builtin {
        name: "decisions",
        ja: "決定",
        en: "Decisions",
        hint_ja: "課題ごとに、誰が・いつ・どう決めたか",
        hint_en: "Who decided what, when and how, per issue",
        filters: &["compartment", "case", "state"],
    },
    Builtin {
        name: "agreements",
        ja: "契約",
        en: "Agreements",
        hint_ja: "コンパートメントのあいだで見せてよいもの",
        hint_en: "What compartments may show each other",
        filters: &["compartment"],
    },
    Builtin { name: "holds", ja: "保留", en: "Holds", hint_ja: "止めている自動の判断", hint_en: "Automatic decisions held", filters: &[] },
    Builtin {
        name: "cost",
        ja: "使った分",
        en: "Usage",
        hint_ja: "トークンと定価（請求額ではありません）",
        hint_en: "Tokens and list price (not a bill)",
        filters: &["compartment"],
    },
    Builtin {
        name: "agenda",
        ja: "予定",
        en: "Agenda",
        hint_ja: "期限・予定・リマインダー・契約の終わり（コンパートメントごと）。点線は取り込んだカレンダーからの候補",
        hint_en: "Due dates, events, reminders, agreements' ends (per compartment). Dashed: proposals from calendars",
        filters: &["compartment", "kind"],
    },
    Builtin {
        name: "audit", ja: "監査ログ", en: "Audit log", hint_ja: "記録の新しい順", hint_en: "The latest records", filters: &["compartment", "allowed"]
    },
    Builtin {
        name: "extensions",
        ja: "拡張と設定",
        en: "Extensions",
        hint_ja: "運用者のファイルと登録された拡張",
        hint_en: "The operator's files and registered extensions",
        filters: &[],
    },
];

/// What a panel is asked for.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    pub kind: String,
    pub title: Option<String>,
    pub filter: BTreeMap<String, String>,
    pub options: Map<String, Value>,
    pub locale: String,
    /// The console's compartment filter (the sidebar).
    pub compartment: Option<String>,
    /// The surface that answers questions, if one is registered.
    pub surface: Option<String>,
    /// The layouts there are, in their tabs' order, with the panels each shows.
    pub layouts: Vec<LayoutPanels>,
    /// The console acts for the person (a grant from the terminal).
    pub person: bool,
}

impl Ask {
    fn ja(&self) -> bool {
        self.locale != "en"
    }
    fn t<'a>(&self, ja: &'a str, en: &'a str) -> &'a str {
        if self.ja() {
            ja
        } else {
            en
        }
    }
    fn compartment(&self) -> Option<&str> {
        self.compartment.as_deref().or(self.filter.get("compartment").map(String::as_str))
    }
    /// Go where one of the panels `kinds` is (see [`home`]); none when no layout shows one.
    fn go(&self, kinds: &[&str], label: &str) -> Option<Action> {
        home(&self.layouts, kinds).map(|l| Action::Go { label: label.into(), layout: l.into(), filter: Map::new() })
    }
    /// Whether some layout shows panel `kind`.
    fn has(&self, kind: &str) -> bool {
        self.layouts.iter().any(|(_, panels)| panels.iter().any(|p| p == kind))
    }
}

/// Where works are judged: the deliverables' own panel, else the works'.
const WORKS: &[&str] = &["artifacts", "works"];

/// The layout where the panels `kinds` are at home: the first tab that shows the first of
/// them, else the next of them. The day's layout gathers from the others, so it is the home
/// only of what no other layout shows. Found by what a layout holds, not by its name: the
/// person names and arranges the tabs.
fn home<'a>(layouts: &'a [LayoutPanels], kinds: &[&str]) -> Option<&'a str> {
    let first =
        |day: bool| kinds.iter().find_map(|k| layouts.iter().find(|(n, panels)| (n == TODAY) == day && panels.iter().any(|p| p == k))).map(|(n, _)| n.as_str());
    first(false).or_else(|| first(true))
}

pub fn builtin(name: &str) -> Option<&'static Builtin> {
    BUILTIN.iter().find(|b| b.name == name)
}

/// Build built-in panel `ask.kind`.
pub fn build(src: &Source, ask: &Ask) -> Panel {
    let Some(b) = builtin(&ask.kind) else {
        return Panel::error(&ask.kind, format!("no built-in panel {:?}", ask.kind), None);
    };
    let title = ask.title.clone().unwrap_or_else(|| ask.t(b.ja, b.en).to_owned());
    let made = match b.name {
        "summary" => summary(src, ask),
        "today" => day::today(src, ask),
        "next" => master::next(src, ask),
        "delegation" => master::delegation(src, ask),
        "matters" => master::matters(src, ask),
        "recipes" => master::recipes(src, ask),
        "knowledge" => master::knowledge(src, ask),
        "outside" => master::outside(src, ask),
        "activity" => day::activity(src, ask),
        "artifacts" => day::artifacts(src, ask),
        "rules" => day::rules(src, ask),
        "loops" => day::loops(src, ask),
        "budget" => day::budget(src, ask),
        "queue" => queue(src, ask),
        "answer_metrics" => answer_metrics::build(src, ask),
        "questions" => questions(src, ask),
        "works" => works(src, ask),
        "sessions" => sessions(src, ask),
        "context" => context(src, ask),
        "decisions" => decisions(src, ask),
        "agreements" => agreements(src, ask),
        "holds" => holds(src, ask),
        "agenda" => agenda(src, ask),
        "cost" => cost(src, ask),
        "audit" => audit(src, ask),
        "extensions" => extensions(src, ask),
        _ => Err("not built".into()),
    };
    let mut p = match made {
        Ok(p) => p,
        Err(e) => {
            return Panel::error(
                &title,
                e,
                Some(
                    ask.t(
                        "cpt の設定（console.toml の cpt / root）と、cpt がこの画面から動くかを確かめてください",
                        "Check cpt and root in console.toml, and that cpt runs from here",
                    )
                    .into(),
                ),
            )
        }
    };
    p.title = title;
    // What the panel says of itself now (errors, the period read) over what it is.
    p.hint = Some(p.hint.take().unwrap_or_else(|| ask.t(b.hint_ja, b.hint_en).into()));
    match ask.compartment() {
        Some(c) => p.only(c),
        None => p,
    }
}

/// A time for a `time` cell: cpt gives unix seconds in some places and RFC 3339 in others;
/// the face reads RFC 3339 (a bare number would be taken for milliseconds).
pub(crate) fn when(v: &Value) -> Value {
    match v.as_i64() {
        Some(t) => json!(cpt_client::rfc3339_unix(t)),
        None if v.is_string() => v.clone(),
        None => Value::Null,
    }
}

fn col(key: &str, label: &str, kind: &str) -> Column {
    Column { key: key.into(), label: label.into(), kind: kind.into() }
}

fn cells(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect()
}

fn s(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn short(v: &Value, n: usize) -> String {
    let t = s(v);
    if t.chars().count() > n {
        format!("{}…", t.chars().take(n).collect::<String>())
    } else {
        t
    }
}

fn table(columns: Vec<Column>, rows: Vec<Row>, empty: &str) -> View {
    View::Table { columns, rows, empty: Some(empty.into()) }
}

fn panel(view: View, badge: Option<u64>) -> Panel {
    Panel { schema: crate::model::SCHEMA.into(), title: String::new(), badge, hint: None, view, actions: vec![] }
}

pub(crate) fn items(v: &Value) -> Vec<Value> {
    v["items"].as_array().cloned().unwrap_or_default()
}

fn copy(label: &str, text: impl Into<String>) -> Action {
    Action::Copy { label: label.into(), text: text.into() }
}

fn terminal(label: &str, argv: &[&str], compartment: Option<&str>) -> Action {
    Action::Terminal { label: label.into(), argv: argv.iter().map(|x| x.to_string()).collect(), compartment: compartment.map(str::to_owned) }
}

// ---- the panels ----

pub(crate) fn person(label: &str, argv: &[&str], compartment: Option<&str>, fields: Vec<Field>, confirm: Option<String>, tone: &str) -> Action {
    Action::Person {
        label: label.into(),
        argv: argv.iter().map(|x| x.to_string()).collect(),
        compartment: compartment.map(str::to_owned),
        fields,
        confirm,
        tone: Some(tone.into()),
        brief: None,
    }
}

pub use day::{pulse, triage};

fn automation_why(reason: Option<&str>, ja: bool) -> Option<String> {
    let t = |j: &str, e: &str| if ja { j } else { e }.to_owned();
    match reason {
        Some("cross_compartment") => {
            Some(t("他のコンパートメントの情報を含むため、自動で答えられません", "Carries information across compartments, so automation cannot answer"))
        }
        Some("person_only") => Some(t("本人による判断が指定されています", "Marked as person-only")),
        Some("human_choice") => Some(t("人の選択として開かれた質問です", "Opened specifically for human choice")),
        Some("no_matching_rule") => Some(t("autonomy.toml に一致する自動判断の規則がありません", "No matching rule in autonomy.toml")),
        Some("shadow") => {
            Some(t("一致する規則が影モード（shadow）のため、実行は人待ちです", "Matching rule is in shadow mode, waiting for human confirmation"))
        }
        Some("escalate") => {
            Some(t("回答役の AI が人に確認を求めています。この質問に回答してください", "The answering agent deferred to you. Reply to this question."))
        }
        Some("empty_answer") | Some("no_verdict") => {
            Some(t("自動回答が答えを出せなかったため、確認を待っています", "Automation produced no verdict and held for review"))
        }
        Some("policy_changed") | Some("authority_changed") => {
            Some(t("権限または方針が変わったため、人の確認が必要です", "Policy or authority changed; human sign-off required"))
        }
        Some("role_not_found") | Some("role_must_only_read") => {
            Some(t("回答役の設定を確認してください（読み取り専用の制限など）", "Check the answering role configuration"))
        }
        Some("in_progress") => Some(t("自動回答を準備中です", "Automation is preparing a reply")),
        Some(_) => Some(t("手動での確認・回答を待っています", "Waiting for manual reply")),
        None => None,
    }
}

fn queue(src: &Source, a: &Ask) -> Result<Panel, String> {
    let qs = items(&src.json(None, &["queue", "list"], "cpt.queue/1")?);
    Ok(queue_panel(&qs, a))
}

fn session_question(q: &Value) -> bool {
    q["kind"] == "answer" && q["from"].as_str().is_some_and(|s| s.starts_with("run:")) && q["decides"].is_null() && q["person_only"] != true
}

fn queue_panel(qs: &[Value], a: &Ask) -> Panel {
    let mut rows = Vec::new();
    for q in qs {
        let id = s(&q["id"]);
        let c = s(&q["compartment"]);
        let kind = s(&q["kind"]);
        if a.filter.get("kind").is_some_and(|k| k != &kind) {
            continue;
        }
        let carries = q["carries"] == true;
        // The person's own console shows what the person's terminal shows.
        let title = if carries && !a.person {
            a.t(
                "（ほかのコンパートメントの情報を含みます。この画面が人の代わりに動くときに表示します）",
                "(holds another compartment's information: shown when this console acts for you)",
            )
            .to_owned()
        } else {
            s(&q["title"])
        };
        let what = match (kind.as_str(), s(&q["decision"]).as_str()) {
            ("decide", d) => d.to_owned(),
            (k, _) => k.to_owned(),
        };
        let subject = s(&q["subject"]);
        let options: Vec<String> = q["options"].as_array().map(|o| o.iter().map(s).collect()).unwrap_or_default();
        let mut actions = Vec::new();
        let work = subject.strip_prefix("work:").and_then(|r| r.split_once(':')).map(|(_, w)| w.to_owned());
        let created_iso = when(&q["created"]).as_str().map(str::to_owned);
        let brief = DecisionBrief {
            summary: title.clone(),
            why: automation_why(q["automation"]["reason"].as_str(), a.ja()),
            target: (!subject.is_empty()).then(|| subject.clone()),
            compartment: (!c.is_empty()).then(|| c.clone()),
            from: q["from"].as_str().filter(|x| !x.is_empty()).map(str::to_owned),
            since: created_iso,
            impact: Some(
                if kind == "inform" {
                    a.t("確認済みとしてキューから消します", "Marks as seen and clears from the queue")
                } else if kind == "decide" {
                    a.t("選んだ判断が記録され、待っていた処理が進みます", "Records your decision and unblocks waiting work")
                } else if !q["decides"].is_null() {
                    a.t(
                        "回答を論点の決定として記録します。記録の成否を確認してください",
                        "Attempts to record your reply as an issue decision. Check the outcome.",
                    )
                } else if session_question(q) {
                    a.t(
                        "質問した実行が回答を読めます。終了した実行は再開しません。成果物の受理や送信の承認は別です",
                        "The asking run can read your reply. This does not restart a finished run, accept work or authorize sending.",
                    )
                } else {
                    a.t("依頼元が回答を取得できます", "The requester can retrieve your reply")
                }
                .to_owned(),
            ),
        };
        if a.person {
            if let Some(w) = &work {
                actions.push(review_action_with_goal(a, w, &c, None, Some(&title)));
            }
            if kind != "inform" {
                let word = if options.is_empty() {
                    Field::new("word", a.t("答え", "Answer"), "textarea").required()
                } else {
                    let o: Vec<&str> = options.iter().map(String::as_str).collect();
                    Field::new("word", a.t("答え", "Answer"), "choice").options(&o).required()
                };
                let note = Field::new("note", a.t("補足", "Note"), "text");
                // A decision the queue waits on can be remembered: answering writes a live
                // rule that decides like this from then on (cpt queue answer --remember;
                // a sample of its decisions still comes to you). What the scopes narrow to
                // depends on the decision, as cpt derives them.
                let remember = match (kind.as_str(), subject.split(':').next().unwrap_or_default()) {
                    ("decide", "work") => Some(
                        Field::new("remember", a.t("この判断を覚える", "Remember"), "choice")
                            .options(&["once", "task", "always"])
                            .hint(a.t(
                                "受け入れるとき: task ならこのレシピの作業を、always ならこの区画の作業を、規則が受け入れるようになります（レビューが ok のもの。抜き取りはあなたに届きます）",
                                "when accepting: task lets a rule accept this recipe's work, always this compartment's (reviewed ok; samples still come to you)",
                            )),
                    ),
                    ("decide", "send") => Some(
                        Field::new("remember", a.t("この判断を覚える", "Remember"), "choice")
                            .options(&["once", "connection", "always"])
                            .hint(a.t(
                                "送るとき: connection ならこのチャネル宛てを、always ならこの区画の送信を、規則が進めるようになります（抜き取りはあなたに届きます）",
                                "when sending: connection lets a rule send on this channel, always this compartment's (samples still come to you)",
                            )),
                    ),
                    ("decide", "act") => Some(
                        Field::new("remember", a.t("この判断を覚える", "Remember"), "choice")
                            .options(&["once", "task", "connection", "always"])
                            .hint(a.t(
                                "届けるとき: task ならこの接続先のこの道具を、connection ならこの接続先を、always ならこの区画の書き込みを、規則が届けるようになります（不可逆は対象外。抜き取りはあなたに届きます）",
                                "when delivering: task lets a rule deliver this tool of this connection, connection this connection's, always this compartment's writes (never irreversible; samples still come to you)",
                            )),
                    ),
                    ("decide", "dispatch") => Some(
                        Field::new("remember", a.t("この判断を覚える", "Remember"), "choice")
                            .options(&["once", "task", "connection", "always"])
                            .hint(a.t(
                                "振り分けるとき: task ならこの取り込み元のこの行き先を、connection ならこの取り込み元を、always ならこの区画の振り分けを、規則が決めるようになります（抜き取りはあなたに届きます）",
                                "when dispatching: task lets a rule send this source's items here, connection this source's anywhere, always this compartment's dispatches (samples still come to you)",
                            )),
                    ),
                    _ => None,
                };
                let mut fields = if options.is_empty() { vec![word] } else { vec![word, note] };
                if let Some(r) = remember {
                    // After the answer word, before the note.
                    let note = if options.is_empty() { None } else { fields.pop() };
                    fields.push(r.flag("--remember").value("once"));
                    fields.extend(note);
                }
                let label = if session_question(q) { a.t("回答を返す", "Reply") } else { a.t("答える", "Answer") };
                actions.push(person(label, &["queue", "answer", &id], None, fields, None, "ok").with_brief(brief.clone()));
            } else {
                actions.push(person(a.t("確認した", "Seen"), &["queue", "answer", &id], None, vec![], None, "ok").with_brief(brief.clone()));
            }
        } else {
            let from_ext = s(&q["from"]).starts_with("ext:");
            if from_ext && !carries && q["person_only"] != true && kind == "answer" && a.surface.is_some() {
                actions.push(Action::Answer {
                    label: a.t("答える", "Answer").into(),
                    id: id.clone(),
                    text: options.is_empty(),
                    options: options.clone(),
                    brief: Some(brief.clone()),
                });
            }
            if let Some(w) = &work {
                actions.push(terminal(a.t("端末で判定する", "Review at the terminal"), &["work", "review", w], Some(&c)));
            } else if actions.is_empty() {
                actions.push(terminal(a.t("端末で答える", "Answer at the terminal"), &["queue"], None));
            }
        }
        actions.push(copy(a.t("ID をコピー", "Copy id"), id.clone()));
        let mut detail = q.clone();
        if carries && !a.person {
            detail["title"] = Value::Null;
            detail["options"] = json!([]);
        }
        rows.push(Row {
            key: id.clone(),
            cells: cells(&[
                ("compartment", json!(c)),
                ("what", json!(what)),
                (
                    "automation",
                    match q["automation"]["reason"].as_str() {
                        Some("eligible") => json!(a.t("自動回答可", "Eligible")),
                        Some("shadow") => json!(a.t("記録のみ", "Shadow only")),
                        Some("person_only") => json!(a.t("本人指定", "Reserved")),
                        Some("cross_compartment") => json!(a.t("区画をまたぐ情報", "Cross-compartment")),
                        Some("human_choice") => json!(a.t("本人の選択", "Your choice")),
                        Some("no_matching_rule") => json!(a.t("委任なし", "No delegation")),
                        Some("escalate") => json!(a.t("AI からの引き継ぎ", "Agent deferred")),
                        Some("empty_answer") => json!(a.t("空回答のため保留", "Empty reply")),
                        Some("no_verdict") => json!(a.t("回答の行が無いため保留", "No reply line")),
                        Some("policy_changed" | "authority_changed") => json!(a.t("権限が変更されました", "Authority changed")),
                        Some("role_not_found" | "role_must_only_read") => json!(a.t("回答役の設定を確認", "Check role settings")),
                        Some("in_progress") => json!(a.t("回答中", "In progress")),
                        Some(_) if q["automation"]["retryable"] == true => json!(a.t("再試行可", "Retry possible")),
                        Some(_) => json!(a.t("手動回答待ち", "Manual reply needed")),
                        None => Value::Null,
                    },
                ),
                ("title", json!(title)),
                ("created", when(&q["created"])),
                ("from", q["from"].clone()),
            ]),
            tone: Some(
                if kind == "decide" {
                    "warn"
                } else if carries {
                    "info"
                } else {
                    "muted"
                }
                .into(),
            ),
            compartment: Some(c),
            actions,
            detail,
        });
    }
    let n = rows.len() as u64;
    let cols = vec![
        col("compartment", a.t("コンパートメント", "Compartment"), "badge"),
        col("what", a.t("種類", "Kind"), "badge"),
        col("automation", a.t("自動回答", "Auto-answer"), "badge"),
        col("title", a.t("内容", "What"), "text"),
        col("created", a.t("いつから", "Since"), "time"),
        col("from", a.t("から", "From"), "code"),
    ];
    panel(table(cols, rows, a.t("待っていることはありません", "Nothing waits on you")), Some(n))
}

#[test]
fn session_replies_keep_line_breaks_and_distinguish_ledger_decisions() {
    let questions = [
        json!({"id":"q1","kind":"answer","from":"run:r1","title":"Date and terms?"}),
        json!({"id":"q2","kind":"answer","from":"run:r1","title":"Decide?","person_only":true,"decides":{"issue":"I-1"}}),
    ];
    for (locale, reply, warning, decision) in [("ja", "回答を返す", "再開しません", "論点の決定"), ("en", "Reply", "does not restart", "issue decision")]
    {
        let panel = queue_panel(&questions, &Ask { person: true, locale: locale.into(), ..Default::default() });
        let View::Table { rows, .. } = panel.view else { panic!() };
        let Action::Person { label, argv, fields, brief: Some(brief), .. } = &rows[0].actions[0] else { panic!() };
        assert_eq!(label, reply);
        assert!(brief.impact.as_deref().unwrap().contains(warning));
        let memo = "4月1日\n変更なし";
        let (args, _) = crate::actions::person_argv(argv, fields, &json!({"word":memo})).unwrap();
        assert_eq!(args, ["queue", "answer", "q1", memo]);
        assert!(crate::actions::person_argv(argv, fields, &json!({"word":" "})).is_err());
        let Action::Person { label, brief: Some(brief), .. } = &rows[1].actions[0] else { panic!() };
        assert_ne!(label, reply);
        assert!(brief.impact.as_deref().unwrap().contains(decision));
    }
    let view = queue_panel(&questions, &Ask::default());
    assert!(!view.all_actions().iter().any(|a| matches!(a, Action::Person { .. } | Action::Answer { .. })));
}

#[test]
fn queue_marks_a_deferred_question_and_keeps_its_original_reply_action() {
    let q = json!({"id":"q7","kind":"answer","from":"run:r1","title":"Date?","automation":{"reason":"escalate","retryable":false}});
    for (locale, badge, why) in [("ja", "AI からの引き継ぎ", "この質問に回答"), ("en", "Agent deferred", "Reply to this question")] {
        let panel = queue_panel(std::slice::from_ref(&q), &Ask { person: true, locale: locale.into(), ..Default::default() });
        let rendered = serde_json::to_string(&panel).unwrap();
        assert!(rendered.contains(badge) && rendered.contains(why), "{rendered}");
        let View::Table { rows, .. } = panel.view else { panic!() };
        let Action::Person { argv, .. } = &rows[0].actions[0] else { panic!() };
        assert!(argv.iter().any(|x| x == "q7"));
    }
}

#[test]
fn queue_explains_automation_without_exposing_hidden_choices() {
    let rows = [
        json!({"id":"q1","kind":"answer","from":"ext:notes","carries":true,"title":"private question","options":["private option"],"automation":{"reason":"cross_compartment","retryable":false}}),
    ];
    let visible = serde_json::to_string(&queue_panel(&rows, &Ask { surface: Some("console".into()), ..Default::default() })).unwrap();
    assert!(visible.contains("区画をまたぐ情報") && visible.contains("cross_compartment"));
    assert!(!visible.contains("private"));
    let person = serde_json::to_string(&queue_panel(&rows, &Ask { person: true, ..Default::default() })).unwrap();
    assert!(person.contains("private question") && person.contains("private option"));
    assert!(person.contains("\"brief\"") && person.contains("他のコンパートメントの情報を含むため"), "{person}");
}

/// The queue's words follow the grant: a console that acts for the person answers in the
/// page; a view-only one still opens a terminal. The hint says the same split.
#[test]
fn a_granted_queue_row_answers_here_and_a_view_only_row_opens_a_terminal() {
    let rows = [json!({
        "id": "q-9",
        "kind": "decide",
        "decision": "accept",
        "from": "session",
        "compartment": "company-a",
        "title": "Ship it",
        "subject": "envelope:e1",
        "options": ["yes", "no"]
    })];
    let kinds = |person: bool, locale: &str| -> Vec<(String, String)> {
        let panel = queue_panel(&rows, &Ask { person, locale: locale.into(), surface: Some("console".into()), ..Default::default() });
        let View::Table { rows, .. } = panel.view else { panic!("queue is a table") };
        rows[0]
            .actions
            .iter()
            .filter_map(|a| match a {
                Action::Person { label, argv, .. } => Some((label.clone(), format!("person {}", argv.join(" ")))),
                Action::Terminal { label, argv, .. } => Some((label.clone(), format!("terminal {}", argv.join(" ")))),
                Action::Answer { label, .. } => Some((label.clone(), "dialog".into())),
                Action::Copy { .. } => None,
                other => Some(("?".into(), format!("{other:?}"))),
            })
            .collect()
    };
    let ja = kinds(true, "ja");
    assert!(ja.iter().any(|(label, kind)| label == "答える" && kind == "person queue answer q-9"), "{ja:?}");
    assert!(ja.iter().all(|(_, kind)| !kind.starts_with("terminal")), "{ja:?}");
    let view = kinds(false, "ja");
    assert!(view.iter().any(|(label, kind)| label == "端末で答える" && kind == "terminal queue"), "{view:?}");
    assert!(view.iter().all(|(label, _)| label != "答える"), "{view:?}");
    let en = kinds(true, "en");
    assert!(en.iter().any(|(label, kind)| label == "Answer" && kind == "person queue answer q-9"), "{en:?}");
    let en_view = kinds(false, "en");
    assert!(en_view.iter().any(|(label, kind)| label == "Answer at the terminal" && kind == "terminal queue"), "{en_view:?}");
    let hint = builtin("queue").expect("queue");
    assert_eq!(hint.hint_ja, "受理・送信・振り分け・質問。人の許可がある画面ではここで答え、見るだけの画面は端末を開きます");
    assert_eq!(hint.hint_en, "Accept, send, dispatch, questions. With the person's grant the console answers here; a view-only one opens a terminal");
}

#[test]
fn activity_and_artifacts_panels_are_builtin() {
    assert!(builtin("activity").is_some());
    assert!(builtin("artifacts").is_some());
}

/// The review form of work `w`: its questions, the verdict, a note (filled with `note`, such
/// as the rework note of the artifact's latest review round).
pub(crate) fn review_action_with_goal(a: &Ask, w: &str, c: &str, note: Option<String>, goal: Option<&str>) -> Action {
    let mut fields = vec![
        Field::new("verdict", a.t("判定", "Verdict"), "choice").flag("--verdict").options(&["accept", "rework", "reject"]).required(),
        Field::new("note", a.t("メモ（差し戻すときは直してほしいこと）", "Note (what to fix, when sent back)"), "textarea").flag("--note"),
    ];
    if let Some(n) = note {
        fields[1] = fields[1].clone().value(n);
    }
    fields.push(
        Field::new("answer", a.t("受理条件の質問への答え（番号=yes|no を1行ずつ）", "Answers to the criteria's questions (i=yes|no, one a line)"), "textarea")
            .flag("--answer")
            .multi()
            .hint(a.t(
                "例: 2=yes。質問は詳細の「元のデータ」の criteria にあります。エージェントが書いた検査コマンドはここでは動かしません",
                "e.g. 2=yes. The questions are the criteria in the raw data. The agent's checks are not run from here",
            )),
    );
    let summary = match goal.map(str::trim).filter(|g| !g.is_empty()) {
        Some(g) => format!("{w}: {g}"),
        None => format!("{} {w}", a.t("作業の判定:", "Review work:")),
    };
    person(a.t("判定する", "Review"), &["work", "review", w], Some(c), fields, None, "warn").with_brief(DecisionBrief {
        summary,
        why: Some(a.t("成果物が納品され、受け入れ・差し戻し・却下の判定を待っています", "Artifact was delivered and awaits accept, rework, or reject").into()),
        target: Some(format!("work:{w}")),
        compartment: (!c.is_empty()).then(|| c.to_owned()),
        from: None,
        since: None,
        impact: Some(
            a.t(
                "accept で完了、rework でメモ付きでやり直し、reject で却下します",
                "accept completes it, rework sends it back with your note, reject closes it",
            )
            .into(),
        ),
    })
}

fn questions(src: &Source, a: &Ask) -> Result<Panel, String> {
    let Some(ext) = &a.surface else {
        return Ok(panel(
            View::Text {
                text: a
                    .t(
                        "この画面で質問に答えるには、<config>/ext/console.toml に [cpt] surface = true と scopes を書き、cpt ext accept のあと console.toml に surface = \"console\" を書きます。",
                        "To answer questions here, write [cpt] surface = true and scopes in <config>/ext/console.toml, run cpt ext accept, then set surface = \"console\" in console.toml.",
                    )
                    .into(),
            },
            None,
        ));
    };
    let pending = src.client(None).dialog(ext).pending().map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    for q in &pending {
        let id = s(&q["id"]);
        let c = s(&q["scope"]);
        let answerable = q["answerable"] == true;
        let options: Vec<String> = q["options"].as_array().map(|o| o.iter().map(s).collect()).unwrap_or_default();
        let prompt = if q["prompt"].is_null() {
            a.t("（ほかのコンパートメントの情報を含みます）", "(holds another compartment's information)").to_owned()
        } else {
            s(&q["prompt"])
        };
        let created_iso = when(&q["created"]).as_str().map(str::to_owned);
        let mut actions = Vec::new();
        if answerable {
            actions.push(Action::Answer {
                label: a.t("答える", "Answer").into(),
                id: id.clone(),
                text: options.is_empty(),
                options,
                brief: Some(DecisionBrief {
                    summary: prompt.clone(),
                    why: Some(a.t("拡張プログラムから人への確認・質問です", "Question raised by an extension for human reply").into()),
                    target: Some(id.clone()),
                    compartment: (!c.is_empty()).then(|| c.clone()),
                    from: q["from"].as_str().filter(|x| !x.is_empty()).map(str::to_owned),
                    since: created_iso,
                    impact: Some(a.t("回答が拡張プログラムに渡り、処理が続きます", "Sends your answer to the extension so it can proceed").into()),
                }),
            });
        } else {
            actions.push(terminal(a.t("端末で答える", "Answer at the terminal"), &["queue"], None));
        }
        rows.push(Row {
            key: id,
            cells: cells(&[
                ("compartment", json!(c)),
                ("prompt", json!(prompt)),
                ("kind", q["kind"].clone()),
                ("from", q["from"].clone()),
                ("created", when(&q["created"])),
            ]),
            tone: Some(if answerable { "warn" } else { "info" }.into()),
            compartment: Some(c),
            actions,
            detail: q.clone(),
        });
    }
    let n = rows.len() as u64;
    let cols = vec![
        col("compartment", a.t("コンパートメント", "Compartment"), "badge"),
        col("prompt", a.t("質問", "Question"), "text"),
        col("kind", a.t("形", "Kind"), "badge"),
        col("from", a.t("から", "From"), "code"),
        col("created", a.t("いつから", "Since"), "time"),
    ];
    Ok(panel(table(cols, rows, a.t("質問はありません", "No questions")), Some(n)))
}

/// Summarize comparisons supplied by the host. Never open a source in Console.
pub(crate) fn input_notice(w: &Value, ja: bool) -> Option<String> {
    let mut warnings = Vec::new();
    let text = |j: &'static str, e: &'static str| if ja { j } else { e };
    if w["artifact_conflict"] == true {
        warnings.push(text("別の作業と成果物の保存先が重複", "Another work targets the same output").to_owned());
    }
    let history = &w["input_history"];
    for (stage, state) in [
        (text("現在", "Now"), &w["input_state"]),
        (text("起動前", "Before run"), &history["start"]),
        (text("提出時", "At delivery"), &history["delivery"]),
        (text("受理時", "At acceptance"), &history["acceptance"]),
    ] {
        let label = match state.as_str() {
            None | Some("same") => continue,
            Some("changed") => text("取り込み後に資料が変更", "Input differs from intake"),
            Some("missing") => text("資料なし", "Input missing"),
            Some("unchecked") => text("照合上限のため未確認。詳細は work show", "List limit reached. Check work show"),
            _ => text("資料を照合できません", "Cannot verify input"),
        };
        warnings.push(format!("{stage} · {label}"));
    }
    if !warnings.is_empty() && w["input_state"] == "same" {
        warnings.insert(0, text("現在 · 取り込み時と一致", "Now · Matches intake").to_owned());
    }
    (!warnings.is_empty()).then(|| warnings.join(" / "))
}

fn works(src: &Source, a: &Ask) -> Result<Panel, String> {
    let mut args = vec!["work", "list"];
    let compartment = a.compartment().map(str::to_owned);
    if let Some(c) = &compartment {
        args.extend(["--compartment", c.as_str()]);
    }
    let status = a.filter.get("status").cloned();
    if let Some(st) = &status {
        args.extend(["--status", st.as_str()]);
    }
    let ws = items(&src.json(None, &args, "cpt.work-list/2")?);
    let rows: Vec<Row> = ws
        .iter()
        .map(|w| {
            let c = s(&w["compartment"]);
            let id = s(&w["work"]);
            let st = s(&w["status"]);
            let mut goal_full = s(&w["goal"]);
            let notice = input_notice(w, a.ja());
            if let Some(n) = &notice {
                goal_full = format!("{n} — {goal_full}");
            }
            let mut actions = Vec::new();
            if st == "delivered" {
                actions.push(Action::Review { label: a.t("レビューする", "Review the artifact").into(), compartment: c.clone(), work: id.clone() });
                actions.push(if a.person {
                    review_action_with_goal(a, &id, &c, None, Some(&goal_full))
                } else {
                    terminal(a.t("端末で判定する", "Review at the terminal"), &["work", "review", &id], Some(&c))
                });
            } else {
                actions.push(Action::Review { label: a.t("成果物を見る", "View artifact").into(), compartment: c.clone(), work: id.clone() });
            }
            actions.push(copy(a.t("ID をコピー", "Copy id"), s(&w["id"])));
            let tone = if !w["last_error"].is_null() {
                "bad"
            } else if notice.is_some() {
                "warn"
            } else {
                match st.as_str() {
                    "delivered" => "warn",
                    "accepted" => "ok",
                    "rejected" => "muted",
                    _ => "info",
                }
            };
            Row {
                key: s(&w["id"]),
                cells: cells(&[
                    ("compartment", json!(c)),
                    ("work", json!(id)),
                    ("status", json!(st)),
                    ("input", json!(notice.as_deref().or_else(|| (w["input_state"] == "same").then(|| a.t("取り込み時と一致", "Matches intake"))))),
                    ("goal", json!(short(&w["goal"], 120))),
                    ("next", w["next"].clone()),
                    ("round", w["round"].clone()),
                ]),
                tone: Some(tone.into()),
                compartment: Some(c),
                actions,
                detail: w.clone(),
            }
        })
        .collect();
    let n = rows.len() as u64;
    let cols = vec![
        col("compartment", a.t("コンパートメント", "Compartment"), "badge"),
        col("work", "ID", "code"),
        col("status", a.t("状態", "Status"), "badge"),
        col("input", a.t("資料・保存先", "Input / output"), "text"),
        col("goal", a.t("目的", "Goal"), "text"),
        col("next", a.t("次", "Next"), "text"),
        col("round", a.t("回", "Round"), "number"),
    ];
    Ok(panel(table(cols, rows, a.t("作業はありません", "No works")), Some(n)))
}

fn sessions(src: &Source, a: &Ask) -> Result<Panel, String> {
    let rs = items(&src.json(None, &["sessions"], "cpt.sessions/1")?);
    let want = a.filter.get("status");
    let mut rows: Vec<Row> = rs
        .iter()
        .filter(|r| want.is_none_or(|w| s(&r["status"]) == *w))
        .map(|r| {
            let run = s(&r["run"]);
            let st = s(&r["status"]);
            let mut actions = Vec::new();
            if st == "running" {
                actions.push(Action::Cpt {
                    label: a.t("止める", "Stop").into(),
                    argv: vec!["stop".into(), run.clone(), "--reason".into()],
                    ask: Some(a.t("止める理由", "Why stop it").into()),
                    confirm: Some(
                        a.t("このセッションを止めます。以後のツール呼び出しはすべて拒否されます。", "This session stops: every further tool call is refused.")
                            .into(),
                    ),
                    brief: Some(DecisionBrief {
                        summary: format!("{} {run}", a.t("実行中のセッションを停止:", "Stop running session:")),
                        why: Some(a.t("人が介入してエージェントの実行を止めます", "Operator intervention to stop an active session").into()),
                        target: Some(run.clone()),
                        compartment: r["compartment"].as_str().filter(|x| !x.is_empty()).map(str::to_owned),
                        from: r["llm"].as_str().filter(|x| !x.is_empty()).map(str::to_owned),
                        since: when(&r["started"]).as_str().map(str::to_owned),
                        impact: Some(
                            a.t("以後のツール呼び出しがすべて拒否され、中断が監査ログに記録されます", "Refuses further tool calls and logs the stop").into(),
                        ),
                    }),
                });
            }
            actions.push(copy(a.t("run をコピー", "Copy run"), run.clone()));
            Row {
                key: run.clone(),
                cells: cells(&[
                    ("compartment", r["compartment"].clone()),
                    ("run", json!(run)),
                    ("llm", r["llm"].clone()),
                    ("status", json!(st)),
                    ("started", when(&r["started"])),
                    ("reason", r["reason"].clone()),
                ]),
                tone: Some(
                    match st.as_str() {
                        "running" => "ok",
                        "aborted" => "bad",
                        _ => "muted",
                    }
                    .into(),
                ),
                compartment: Some(s(&r["compartment"])),
                actions,
                detail: r.clone(),
            }
        })
        .collect();
    rows.reverse();
    let n = rows.iter().filter(|r| r.cells["status"] == "running").count() as u64;
    let cols = vec![
        col("compartment", a.t("コンパートメント", "Compartment"), "badge"),
        col("run", "run", "code"),
        col("llm", "LLM", "badge"),
        col("status", a.t("状態", "Status"), "badge"),
        col("started", a.t("開始", "Started"), "time"),
        col("reason", a.t("理由", "Reason"), "text"),
    ];
    Ok(panel(table(cols, rows, a.t("セッションはありません", "No sessions")), Some(n)))
}

fn context(src: &Source, a: &Ask) -> Result<Panel, String> {
    let mut args = vec!["context"];
    let compartment = a.compartment().map(str::to_owned);
    if let Some(c) = &compartment {
        args.extend(["--compartment", c.as_str()]);
    }
    let snaps = items(&src.json(None, &args, "cpt.context/1")?);
    let mut rows = Vec::new();
    for sn in &snaps {
        let run = s(&sn["run"]);
        let c = s(&sn["compartment"]);
        let convs = sn["conversations"].as_array().cloned().unwrap_or_default();
        if convs.is_empty() {
            rows.push(Row {
                key: run.clone(),
                cells: cells(&[
                    ("compartment", json!(c)),
                    ("run", json!(run)),
                    ("model", sn["model_chosen"].clone()),
                    ("used", Value::Null),
                    ("window", Value::Null),
                    ("ratio", Value::Null),
                    ("compactions", Value::Null),
                ]),
                tone: Some(if sn["error"].is_null() { "muted" } else { "bad" }.into()),
                compartment: Some(c.clone()),
                actions: vec![],
                detail: sn.clone(),
            });
        }
        for (i, cv) in convs.iter().enumerate() {
            let ratio = cv["ratio"].as_f64();
            rows.push(Row {
                key: format!("{run}#{i}"),
                cells: cells(&[
                    ("compartment", json!(c)),
                    ("run", json!(run)),
                    ("model", cv["model"].clone()),
                    ("used", cv["used"].clone()),
                    ("window", cv["window"]["context"].clone()),
                    ("ratio", cv["ratio"].clone()),
                    ("compactions", cv["compactions"].clone()),
                ]),
                tone: Some(
                    match ratio {
                        Some(r) if r >= 0.9 => "bad",
                        Some(r) if r >= 0.75 => "warn",
                        Some(_) => "ok",
                        None => "muted",
                    }
                    .into(),
                ),
                compartment: Some(c.clone()),
                actions: vec![
                    Action::Cpt {
                        label: a.t("止める", "Stop").into(),
                        argv: vec!["stop".into(), run.clone(), "--reason".into()],
                        ask: Some(a.t("止める理由", "Why stop it").into()),
                        confirm: Some(a.t("このセッションを止めます。", "This session stops.").into()),
                        brief: Some(DecisionBrief {
                            summary: format!("{} {run}", a.t("セッションを停止:", "Stop session:")),
                            why: Some(a.t("コンテクスト消費や進行状況を確認して停止します", "Stop an active session").into()),
                            target: Some(run.clone()),
                            compartment: (!c.is_empty()).then(|| c.clone()),
                            from: cv["model"].as_str().filter(|x| !x.is_empty()).map(str::to_owned),
                            since: None,
                            impact: Some(a.t("以後のツール呼び出しがすべて拒否されます", "Refuses all further tool calls").into()),
                        }),
                    },
                    copy(a.t("締めくくりを促すコマンド", "Copy a wrap-up message"), format!("cpt tell {run} --carries-nothing ")),
                ],
                detail: json!({ "run": sn, "conversation": cv }),
            });
        }
    }
    let n = rows.iter().filter(|r| r.tone.as_deref() == Some("warn") || r.tone.as_deref() == Some("bad")).count() as u64;
    let cols = vec![
        col("compartment", a.t("コンパートメント", "Compartment"), "badge"),
        col("run", "run", "code"),
        col("model", a.t("モデル", "Model"), "code"),
        col("used", a.t("使用", "Used"), "tokens"),
        col("window", a.t("窓", "Window"), "tokens"),
        col("ratio", a.t("割合", "Share"), "ratio"),
        col("compactions", a.t("要約", "Compactions"), "number"),
    ];
    Ok(panel(table(cols, rows, a.t("動いているセッションはありません", "No session runs")), Some(n)))
}

fn decisions(src: &Source, a: &Ask) -> Result<Panel, String> {
    let mut rows = Vec::new();
    let mut errors = Vec::new();
    let mut head = Vec::new();
    let today = crate::clock_today();
    let at = || {
        Field::new("at", a.t("いつ決まったか（時刻は省略できます）", "When it was decided (the time may be left out)"), "datetime")
            .flag("--at")
            .value(today.clone())
            .required()
    };
    let evidence = || {
        Field::new(
            "evidence",
            a.t("証拠（コンパートメントのフォルダのファイル。path=種類、1行ずつ）", "Evidence (files of the compartment's folder, path=kind, one a line)"),
            "textarea",
        )
        .flag("--evidence")
        .multi()
    };
    for (c, dir) in &src.compartments {
        if c == "common" || a.compartment().is_some_and(|x| x != c) {
            continue;
        }
        if a.person {
            head.push(person(
                &format!("{} ({c})", a.t("課題を挙げる", "Raise an issue")),
                &["decisions", "raise"],
                Some(c),
                vec![
                    Field::new("case", a.t("案件（req-x など）", "Case (req-x, ...)"), "text").required(),
                    Field::new("title", a.t("課題", "Issue"), "text").flag("--title").required(),
                    Field::new("subject", a.t("対象（任意）", "Subject (optional)"), "text").flag("--subject"),
                ],
                None,
                "ok",
            ));
        }
        let mut args = vec!["decisions", "list"];
        if let Some(case) = a.filter.get("case") {
            args.push(case.as_str());
        }
        args.push("--all");
        let v = match src.json(Some(dir), &args, "cpt.decisions/1") {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{c}: {e}"));
                continue;
            }
        };
        for i in items(&v) {
            let state = s(&i["state"]);
            if a.filter.get("state").is_some_and(|w| w != &state) {
                continue;
            }
            let assurance = s(&i["assurance"]);
            let case = s(&i["case"]);
            let issue = s(&i["issue"]);
            let decision = s(&i["decision"]);
            let by = if i["decided_by"].is_null() { String::new() } else { format!("{}:{}", s(&i["decided_by"]["kind"]), s(&i["decided_by"]["id"])) };
            let mut actions = Vec::new();
            if a.person {
                let standing = state == "decided";
                let mut f = vec![
                    Field::new("value", a.t("決めたこと", "What was decided"), "textarea").flag("--value").required(),
                    Field::new("by", a.t("決めた人（customer:acme/suzuki、person:me など）", "Who decided (customer:acme/suzuki, person:me, ...)"), "text")
                        .flag("--by")
                        .required(),
                    at(),
                    Field::new("via", a.t("どうやって（meeting、mail など。任意）", "How (meeting, mail, ...; optional)"), "text").flag("--via"),
                    evidence(),
                ];
                if standing {
                    f.push(
                        Field::new("supersedes", a.t("覆す決定", "The decision it replaces"), "text").flag("--supersedes").value(decision.clone()).required(),
                    );
                    f.push(
                        Field::new("change", a.t("覆す／変える", "Overturn or change"), "choice").flag("--change").options(&["overturn", "change"]).required(),
                    );
                    f.push(Field::new("reason", a.t("理由", "Reason"), "text").flag("--reason").required());
                }
                actions.push(person(
                    if standing { a.t("決め直す", "Decide again") } else { a.t("決定を記録", "Record the decision") },
                    &["decisions", "decide", &case, &issue],
                    Some(c),
                    f,
                    None,
                    "ok",
                ));
                if standing && assurance == "stated" {
                    actions.push(person(
                        a.t("証拠で確認", "Confirm with evidence"),
                        &["decisions", "confirm", &case, &issue],
                        Some(c),
                        vec![
                            at(),
                            {
                                let mut e = evidence();
                                e.required = true;
                                e
                            },
                            Field::new("by", a.t("確認した人（任意）", "Who confirmed (optional)"), "text").flag("--by"),
                        ],
                        None,
                        "ok",
                    ));
                }
                if standing {
                    for (verb, label) in [("reopen", a.t("再開する", "Reopen")), ("withdraw", a.t("取り下げる", "Withdraw"))] {
                        actions.push(person(
                            label,
                            &["decisions", verb, &case, &issue],
                            Some(c),
                            vec![at(), Field::new("reason", a.t("理由", "Reason"), "text").flag("--reason").required()],
                            None,
                            "warn",
                        ));
                    }
                }
                if !decision.is_empty() {
                    actions.push(person(
                        a.t("記録の誤りを直す", "Correct the record"),
                        &["decisions", "correct", &case, &decision],
                        Some(c),
                        vec![
                            Field::new("reason", a.t("何が誤りか", "What was wrong"), "text").flag("--reason").required(),
                            Field::new("value", a.t("正しい内容（任意）", "The right value (optional)"), "textarea").flag("--value"),
                            Field::new("by", a.t("正しい決めた人（任意）", "The right decider (optional)"), "text").flag("--by"),
                            Field::new("at", a.t("正しい時（任意）", "The right time (optional)"), "text").flag("--at"),
                        ],
                        None,
                        "bad",
                    ));
                }
            }
            actions.push(copy(a.t("課題をコピー", "Copy the issue"), format!("{case} {issue}")));
            rows.push(Row {
                key: format!("{c}/{case}/{issue}"),
                cells: cells(&[
                    ("compartment", json!(c)),
                    ("issue", json!(format!("{case}/{issue}"))),
                    ("title", i["title"].clone()),
                    ("state", json!(state)),
                    ("value", json!(short(&i["value"], 80))),
                    ("by", json!(by)),
                    ("at", when(&i["decided_at"])),
                    ("assurance", i["assurance"].clone()),
                    ("changes", i["changes"].clone()),
                ]),
                tone: Some(
                    match (state.as_str(), assurance.as_str()) {
                        ("withdrawn", _) => "muted",
                        ("reopened", _) | ("decided", "stated") => "warn",
                        ("decided", _) => "ok",
                        _ => "info",
                    }
                    .into(),
                ),
                compartment: Some(c.clone()),
                actions,
                detail: i.clone(),
            });
        }
    }
    let n = rows.iter().filter(|r| matches!(r.cells["state"].as_str(), Some("open" | "proposed" | "reopened"))).count() as u64;
    let cols = vec![
        col("compartment", a.t("コンパートメント", "Compartment"), "badge"),
        col("issue", a.t("課題", "Issue"), "code"),
        col("title", a.t("件名", "Title"), "text"),
        col("state", a.t("状態", "State"), "badge"),
        col("value", a.t("決定", "Decision"), "text"),
        col("by", a.t("決めた人", "By"), "code"),
        col("at", a.t("いつ", "When"), "time"),
        col("assurance", a.t("確かさ", "Assurance"), "badge"),
        col("changes", a.t("変更", "Changes"), "number"),
    ];
    let empty = if errors.is_empty() { a.t("決定の記録はありません", "No decisions recorded").to_owned() } else { errors.join("; ") };
    let mut p = panel(View::Table { columns: cols, rows, empty: Some(empty) }, Some(n));
    p.actions = head;
    if !errors.is_empty() {
        p.hint = Some(errors.join("; "));
    }
    Ok(p)
}

fn generic(list: &[Value], compartment_key: &str, tone: impl Fn(&Value) -> &'static str, empty: &str) -> View {
    let mut keys: Vec<String> = Vec::new();
    for v in list.iter().take(20) {
        for (k, x) in v.as_object().into_iter().flatten() {
            if !x.is_object() && !x.is_array() && !keys.contains(k) && keys.len() < 8 {
                keys.push(k.clone());
            }
        }
    }
    let rows = list
        .iter()
        .enumerate()
        .map(|(i, v)| Row {
            key: v["id"].as_str().map(str::to_owned).unwrap_or_else(|| i.to_string()),
            cells: keys.iter().map(|k| (k.clone(), v[k].clone())).collect(),
            tone: Some(tone(v).into()),
            compartment: v[compartment_key].as_str().map(str::to_owned),
            actions: vec![],
            detail: v.clone(),
        })
        .collect();
    table(keys.iter().map(|k| col(k, k, "text")).collect(), rows, empty)
}

fn agreements(src: &Source, a: &Ask) -> Result<Panel, String> {
    let list = items(&src.json(None, &["agreement", "list"], "cpt.agreements/1")?);
    let n = list.iter().filter(|x| x["in_force"] == true).count() as u64;
    let mut p = panel(generic(&list, "reader", |v| if v["in_force"] == true { "ok" } else { "muted" }, a.t("契約はありません", "No agreements")), Some(n));
    // The owner's side is the compartment's too.
    if let (Some(c), View::Table { rows, .. }) = (a.compartment(), &mut p.view) {
        for r in rows.iter_mut() {
            if r.detail["owner"] == c {
                r.compartment = Some(c.to_owned());
            }
        }
    }
    Ok(p)
}

fn holds(src: &Source, a: &Ask) -> Result<Panel, String> {
    let list = items(&src.json(None, &["hold", "list"], "cpt.holds/1")?);
    let rows: Vec<Row> = list
        .iter()
        .map(|h| {
            let scope = s(&h["scope"]);
            let mut actions = vec![];
            if a.person {
                actions.push(
                    person(
                        a.t("保留を解く", "Lift the hold"),
                        &["unhold", &scope],
                        None,
                        vec![],
                        Some(format!("{} {scope}", a.t("保留を解きます:", "Lift the hold on"))),
                        "warn",
                    )
                    .with_brief(DecisionBrief {
                        summary: format!("{} {scope}", a.t("保留の解除:", "Lift hold on:")),
                        why: Some(s(&h["reason"])),
                        target: Some(scope.clone()),
                        compartment: None,
                        from: h["by"].as_str().filter(|x| !x.is_empty()).map(str::to_owned),
                        since: when(&h["at"]).as_str().map(str::to_owned),
                        impact: Some(a.t("止められていた自動処理が再開できるようになります", "Allows held automated runs and rules to resume").into()),
                    }),
                );
            }
            Row {
                key: scope.clone(),
                cells: cells(&[("scope", json!(scope)), ("reason", h["reason"].clone()), ("by", h["by"].clone()), ("at", when(&h["at"]))]),
                tone: Some("warn".into()),
                compartment: None,
                actions,
                detail: h.clone(),
            }
        })
        .collect();
    let n = rows.len() as u64;
    let cols = vec![
        col("scope", a.t("範囲", "Scope"), "code"),
        col("reason", a.t("理由", "Reason"), "text"),
        col("by", a.t("誰が", "By"), "code"),
        col("at", a.t("いつ", "When"), "time"),
    ];
    let mut p = panel(table(cols, rows, a.t("保留はありません", "Nothing is held")), Some(n));
    if a.person {
        p.actions.push(Action::Person {
            label: a.t("すべて保留する", "Hold everything").into(),
            argv: vec!["hold".into(), "all".into()],
            compartment: None,
            fields: vec![Field::new("reason", a.t("理由", "Reason"), "text").flag("--reason").required()],
            confirm: Some(a.t("任せている判断と自動の引き継ぎを、すべて止めます。", "Every delegated decision and automatic handoff stops.").into()),
            tone: Some("bad".into()),
            brief: Some(DecisionBrief {
                summary: a.t("すべての自動判断・自動引き継ぎを一時停止する", "Pause all delegated decisions and automatic handoffs").into(),
                why: Some(a.t("緊急停止または全体の見直しのため", "Emergency pause or manual inspection").into()),
                target: Some("all".into()),
                compartment: None,
                from: None,
                since: None,
                impact: Some(a.t("人が保留を解くまで、すべての自動処理が止まります", "All automation stays paused until a person lifts the hold").into()),
            }),
        });
    }
    Ok(p)
}

fn cost(src: &Source, a: &Ask) -> Result<Panel, String> {
    let v = src.json(None, &["cost", "--by", "compartment,llm,model"], "cpt.cost/1")?;
    let rows: Vec<Row> = v["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, r)| {
            let t = &r["tokens"];
            let total = ["input", "output", "cache_read", "cache_write", "cache_write_1h"].iter().map(|k| t[k].as_u64().unwrap_or(0)).sum::<u64>();
            Row {
                key: i.to_string(),
                cells: cells(&[
                    ("compartment", r["key"]["compartment"].clone()),
                    ("llm", r["key"]["llm"].clone()),
                    ("model", r["key"]["model"].clone()),
                    ("launches", r["launches"].clone()),
                    ("tokens", json!(total)),
                    ("cost", r["cost"].clone()),
                ]),
                tone: Some(if r["cost"].is_null() { "muted" } else { "info" }.into()),
                compartment: r["key"]["compartment"].as_str().map(str::to_owned),
                actions: vec![],
                detail: r.clone(),
            }
        })
        .collect();
    let cols = vec![
        col("compartment", a.t("コンパートメント", "Compartment"), "badge"),
        col("llm", "LLM", "badge"),
        col("model", a.t("モデル", "Model"), "code"),
        col("launches", a.t("起動", "Launches"), "number"),
        col("tokens", a.t("トークン", "Tokens"), "tokens"),
        col("cost", a.t("定価", "List price"), "number"),
    ];
    Ok(panel(table(cols, rows, a.t("記録はまだありません", "Nothing recorded yet")), None))
}

fn audit(src: &Source, a: &Ask) -> Result<Panel, String> {
    let n = a.options.get("lines").and_then(Value::as_u64).unwrap_or(50).clamp(1, 1000).to_string();
    let lines = src.lines(&["audit", "show", "-n", &n], "cpt.audit-show/1")?;
    let mut events: Vec<Event> = lines
        .iter()
        .filter_map(|l| {
            let e = &l["event"];
            let allowed = e["allowed"].as_bool();
            if a.filter.get("allowed").is_some_and(|w| Some(w == "true") != allowed) {
                return None;
            }
            let what = [s(&e["tool"]), s(&e["event"]), s(&e["access"])].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
            let body =
                [s(&e["path"]), s(&e["work"]), s(&e["run"]), s(&e["by"]), s(&e["reason"])].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("  ");
            Some(Event {
                time: s(&e["time"]),
                title: format!("#{} {what}", l["line"]),
                body: (!body.is_empty()).then_some(body),
                tone: Some(
                    match allowed {
                        Some(false) => "bad",
                        _ if e["access"] == "ledger" || e["access"] == "work" => "info",
                        _ => "muted",
                    }
                    .into(),
                ),
                compartment: e["compartment"].as_str().map(str::to_owned),
                detail: e.clone(),
            })
        })
        .collect();
    events.reverse();
    Ok(panel(View::Timeline { events, empty: Some(a.t("記録はありません", "No records").into()) }, None))
}

fn extensions(src: &Source, a: &Ask) -> Result<Panel, String> {
    let st = src.json(None, &["ext", "status"], "cpt.ext-status/1")?;
    let accepted = st["accepted"] == true;
    let mut list = Vec::new();
    let changed: Vec<String> = ["added", "changed", "removed"].iter().flat_map(|k| st[k].as_array().cloned().unwrap_or_default()).map(|v| s(&v)).collect();
    let accept = || {
        person(
            a.t("承認する", "Accept"),
            &["ext", "accept"],
            None,
            vec![],
            Some(format!(
                "{} {}",
                a.t(
                    "運用者のファイルを今の内容で承認します。止まっていた自動の処理が動きます。変わったファイル:",
                    "Accept the operator's files as they are now: what stopped runs again. Changed:"
                ),
                changed.join(", ")
            )),
            "warn",
        )
        .with_brief(DecisionBrief {
            summary: format!("{} {}", a.t("変更された運用者ファイルを承認:", "Accept changed operator files:"), changed.join(", ")),
            why: Some(
                a.t(
                    "承認前のファイル変更があるため、この変更に依存する自動処理が停止しています",
                    "Pending operator file changes pause automation that depends on them",
                )
                .into(),
            ),
            target: Some(changed.join(", ")),
            compartment: None,
            from: Some("operator".into()),
            since: None,
            impact: Some(
                a.t(
                    "新しい内容とピン留めが有効になり、停止していた拡張や設定が動きます",
                    "Activates the updated files and pinned hashes so extensions can run",
                )
                .into(),
            ),
        })
    };
    let mut actions = vec![];
    if !accepted {
        actions.push(if a.person {
            accept()
        } else {
            terminal(a.t("端末で確かめて承認する", "Review and accept at the terminal"), &["ext", "status"], None)
        });
    }
    list.push(Item {
        title: if accepted {
            a.t("運用者のファイルは承認どおりです", "The operator's files are as accepted").into()
        } else {
            a.t("承認後に変わったファイルがあります", "Files changed since they were accepted").into()
        },
        subtitle: Some(if changed.is_empty() { format!("{} {}", a.t("承認:", "accepted by"), s(&st["by"])) } else { changed.join(", ") }),
        tone: Some(if accepted { "ok" } else { "bad" }.into()),
        badges: vec![],
        compartment: None,
        actions: actions.clone(),
        detail: st.clone(),
    });
    // Each file, and where to change it.
    if let Ok(v) = src.json(None, &["ext", "files"], "cpt.ext-files/1") {
        for f in items(&v) {
            let state = s(&f["state"]);
            if state == "absent" {
                continue;
            }
            list.push(Item {
                title: s(&f["file"]),
                subtitle: Some(s(&f["path"])),
                tone: Some(
                    match state.as_str() {
                        "accepted" => "ok",
                        "removed" => "muted",
                        _ => "warn",
                    }
                    .into(),
                ),
                badges: vec![state],
                compartment: None,
                actions: vec![Action::Go {
                    label: a.t("設定で開く", "Open in settings").into(),
                    layout: "settings:operator".into(),
                    filter: [("file".to_owned(), f["file"].clone())].into_iter().collect(),
                }],
                detail: f.clone(),
            });
        }
    }
    if let Ok(v) = src.json(None, &["settings"], "cpt.settings/1") {
        for e in items(&v) {
            let mut badges = vec![];
            if e["surface"] == true {
                badges.push("surface".to_owned());
            }
            badges.extend(e["scopes"].as_array().into_iter().flatten().map(s));
            list.push(Item {
                title: format!("ext:{}", s(&e["ext"])),
                subtitle: Some(s(&e["file"])),
                tone: Some("info".into()),
                badges,
                compartment: None,
                actions: vec![copy("sha256", s(&e["sha256"]))],
                detail: e.clone(),
            });
        }
    }
    let mut p = panel(View::List { items: list, empty: None }, Some(u64::from(!accepted)));
    p.actions = actions;
    p.actions.push(Action::Go {
        label: a.t("運用者のファイルを編集", "Edit the operator's files").into(),
        layout: "settings:operator".into(),
        filter: Map::new(),
    });
    Ok(p)
}

/// The fields of an agenda entry, as `cpt agenda add` and `change` take them.
fn agenda_fields(a: &Ask, compartments: Option<Vec<String>>, e: Option<&Value>) -> Vec<Field> {
    let v = |k: &str| e.and_then(|e| e[k].as_str()).map(str::to_owned);
    let mut f = vec![];
    if let Some(cs) = compartments {
        f.push(
            Field::new("compartment", a.t("コンパートメント", "Compartment"), "choice")
                .flag("--compartment")
                .required()
                .options(&cs.iter().map(String::as_str).collect::<Vec<_>>()),
        );
    }
    let title = Field::new("title", a.t("件名", "Title"), "text").flag("--title");
    f.push(if e.is_none() { title.required() } else { title });
    let mut at = Field::new("at", a.t("日時（時刻は省略できます）", "When (the time may be left out)"), "datetime").flag("--at");
    if e.is_none() {
        at = at.required();
    }
    f.push(at);
    f.push(Field::new("end", a.t("終わり（任意）", "Ends (optional)"), "datetime").flag("--end"));
    let kind = Field::new("kind", a.t("種類", "Kind"), "choice").flag("--kind").options(&["due", "event", "reminder"]);
    f.push(match v("kind") {
        Some(k) => kind.value(k),
        None if e.is_none() => kind.value("due"),
        None => kind,
    });
    f.push(
        Field::new(
            "ref",
            a.t("関係するもの（work:w1、capture:<録音のイベントID> など、1行に1つ）", "About (work:w1, capture:<recording event id>, ..., one a line)"),
            "textarea",
        )
        .flag("--ref")
        .multi(),
    );
    f.push(Field::new("note", a.t("メモ", "Note"), "textarea").flag("--note"));
    if e.is_some() {
        // The form starts from what the entry says now.
        for x in f.iter_mut().filter(|x| x.value.is_none()) {
            x.value = v(if x.name == "at" { "start" } else { &x.name });
        }
    }
    f
}

fn agenda(src: &Source, a: &Ask) -> Result<Panel, String> {
    let mut args = vec!["agenda"];
    // The panel's options may widen what it reads (cpt's default: a week back, 90 days on).
    let opt = |k: &str| a.options.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_owned);
    let (from, to) = (opt("from"), opt("to"));
    if let Some(f) = &from {
        args.extend(["--from", f.as_str()]);
    }
    if let Some(t) = &to {
        args.extend(["--to", t.as_str()]);
    }
    let v = src.json(None, &args, "cpt.agenda/1")?;
    let now_unix = cpt_client::now_unix();
    let list = items(&v);
    let kind_word = |k: &str| {
        match k {
            "due" => a.t("期限", "due"),
            "event" => a.t("予定", "event"),
            "reminder" => a.t("リマインダー", "reminder"),
            "expires" => a.t("契約の終わり", "ends"),
            other => other,
        }
        .to_owned()
    };
    let mut entries = vec![];
    let mut hot = 0u64;
    for e in &list {
        let kind = s(&e["kind"]);
        if a.filter.get("kind").is_some_and(|k| k != &kind) {
            continue;
        }
        let id = s(&e["id"]);
        let c = s(&e["compartment"]);
        let overdue = e["overdue"] == true;
        // Due within a day (times are compared, not dates: the person's day is not cpt's UTC one).
        let soon = kind == "due" && e["state"] == "open" && e["start_unix"].as_i64().is_some_and(|t| t <= now_unix + 86_400);
        if overdue || soon {
            hot += 1;
        }
        let tone = if overdue {
            "bad"
        } else if soon {
            "warn"
        } else {
            match kind.as_str() {
                "event" => "info",
                "expires" => "muted",
                _ => "ok",
            }
        };
        let mut badges = vec![kind_word(&kind), c.clone()];
        if overdue {
            badges.insert(0, a.t("期限切れ", "overdue").into());
        }
        if let Some(w) = e["work"].as_str() {
            badges.push(format!("work {w}"));
        }
        let meeting = e["refs"].as_array().into_iter().flatten().find_map(|r| r.as_str()?.strip_prefix("capture:"));
        if let Some(m) = meeting {
            badges.push(format!("{} {m}", a.t("録音", "recording")));
        }
        let mut actions = vec![];
        if a.person && e["source"] == "person" {
            actions.push(person(a.t("済みにする", "Mark done"), &["agenda", "done", &id], None, vec![], None, "ok"));
            actions.push(person(a.t("変える", "Change"), &["agenda", "change", &id], None, agenda_fields(a, None, Some(e)), None, "info"));
            actions.push(person(
                a.t("取りやめる", "Cancel"),
                &["agenda", "cancel", &id],
                None,
                vec![Field::new("reason", a.t("理由", "Reason"), "text").flag("--reason").required()],
                None,
                "bad",
            ));
        }
        for r in e["refs"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if r.starts_with("work:") {
                if let Some(g) = a.go(WORKS, a.t("作業へ", "Works")) {
                    actions.push(g);
                }
            } else if r.starts_with("case:") {
                if let Some(g) = a.go(&["decisions"], a.t("決定へ", "Decisions")) {
                    actions.push(g);
                }
            }
        }
        entries.push(Entry {
            key: id,
            start: s(&e["start"]),
            end: e["end"].as_str().map(str::to_owned),
            title: s(&e["title"]),
            subtitle: e["note"].as_str().map(str::to_owned),
            tone: Some(tone.into()),
            badges,
            compartment: Some(c),
            pending: false,
            actions,
            detail: e.clone(),
        });
    }
    // What calendars proposed: drawn dashed until a person accepts or declines it.
    for x in v["proposals"].as_array().into_iter().flatten() {
        let id = s(&x["id"]);
        let c = s(&x["compartment"]);
        let action = s(&x["action"]);
        hot += 1;
        let word = match action.as_str() {
            "add" => a.t("追加の候補", "to add"),
            "change" => a.t("変更の候補", "a change"),
            _ => a.t("取りやめの候補", "to cancel"),
        };
        let mut actions = vec![];
        if a.person {
            let mut fields = vec![];
            if action != "cancel" {
                fields.push(Field::new("title", a.t("件名", "Title"), "text").flag("--title").value(s(&x["title"])));
                fields.push(Field::new("at", a.t("日時", "When"), "datetime").flag("--at").value(s(&x["start"])));
                let end = Field::new("end", a.t("終わり（任意）", "Ends (optional)"), "datetime").flag("--end");
                fields.push(match x["end"].as_str() {
                    Some(e) => end.value(e),
                    None => end,
                });
            }
            let was = &x["was"];
            let proposal_summary = match action.as_str() {
                "change" => format!("{} ({} → {})", s(&x["title"]), s(&was["start"]), s(&x["start"])),
                "cancel" => format!("{}: {}", a.t("取りやめ候補", "Cancel proposal"), s(&x["title"])),
                _ => format!("{}: {} ({})", a.t("予定の候補", "Proposed event"), s(&x["title"]), s(&x["start"])),
            };
            let p_brief = DecisionBrief {
                summary: proposal_summary,
                why: Some(
                    a.t(
                        "取り込んだカレンダーからの候補です。人が確認するまで正式な予定にはなりません",
                        "Proposed from an external calendar; waits for your confirmation",
                    )
                    .into(),
                ),
                target: Some(id.clone()),
                compartment: (!c.is_empty()).then(|| c.clone()),
                from: x["source"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
                since: x["start"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
                impact: Some(
                    a.t("受け入れると予定に確定し、見送ると候補から外れます", "Accepting adds/updates the agenda; declining dismisses the proposal").into(),
                ),
            };
            actions.push(person(a.t("受け入れる", "Accept"), &["agenda", "accept", &id], None, fields, None, "ok").with_brief(p_brief.clone()));
            actions.push(
                person(
                    a.t("見送る", "Decline"),
                    &["agenda", "decline", &id],
                    None,
                    vec![Field::new("reason", a.t("理由（任意）", "Reason (optional)"), "text").flag("--reason")],
                    None,
                    "bad",
                )
                .with_brief(p_brief),
            );
        }
        if !a.person {
            // This face cannot act for the person: the command for the terminal.
            actions.push(copy(a.t("受け入れるコマンドをコピー", "Copy the accept command"), format!("cpt agenda accept {id}")));
            actions.push(copy(a.t("見送るコマンドをコピー", "Copy the decline command"), format!("cpt agenda decline {id}")));
        }
        let was = &x["was"];
        let subtitle = match action.as_str() {
            "change" => Some(format!("{} {} → {}", a.t("いま：", "now:"), s(&was["start"]), s(&x["start"]))),
            _ => None,
        };
        entries.push(Entry {
            key: id,
            start: s(&x["start"]),
            end: x["end"].as_str().map(str::to_owned),
            title: s(&x["title"]),
            subtitle,
            tone: Some(if action == "cancel" { "bad" } else { "info" }.into()),
            badges: vec![word.into(), c.clone(), s(&x["source"])],
            compartment: Some(c),
            pending: true,
            actions,
            detail: x.clone(),
        });
    }
    entries.sort_by(|x, y| x.start.cmp(&y.start));
    let mut p = panel(View::Calendar { entries, empty: Some(a.t("予定はありません", "Nothing on the agenda").into()) }, Some(hot));
    if a.person {
        let compartments: Vec<String> = match a.compartment() {
            Some(c) => vec![c.to_owned()],
            None => src.compartments.iter().map(|(c, _)| c.clone()).collect(),
        };
        p.actions.push(Action::Person {
            label: a.t("予定を足す", "Add").into(),
            argv: vec!["agenda".into(), "add".into()],
            compartment: None,
            fields: agenda_fields(a, Some(compartments), None),
            confirm: None,
            tone: Some("info".into()),
            brief: None,
        });
    }
    Ok(p)
}

fn summary(src: &Source, a: &Ask) -> Result<Panel, String> {
    // Each tile is another panel's badge (what waits, what is open), never a count of its own.
    let tile = |label: &str, kind: &str, filter: &[(&str, &str)], tone: &'static str, go: Option<Action>| {
        let ask = Ask { kind: kind.into(), title: None, filter: filter.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect(), ..a.clone() };
        let p = build(src, &ask);
        let (value, hint, tone) = match (&p.view, p.badge) {
            (View::Error { message, .. }, _) => (json!("—"), Some(message.clone()), "muted"),
            (_, Some(n)) => (json!(n), None, if n > 0 { tone } else { "ok" }),
            (_, None) => (json!("—"), None, "muted"),
        };
        Tile { label: label.into(), value, tone: Some(tone.into()), hint, go, panel: None }
    };
    let tiles = vec![
        tile(a.t("待っていること", "Waiting on you"), "queue", &[], "warn", a.go(&["queue"], a.t("見る", "Open"))),
        tile(a.t("判定を待つ作業", "Works to review"), "works", &[("status", "delivered")], "warn", a.go(WORKS, a.t("作業へ", "Works"))),
        tile(
            a.t("動いているセッション", "Sessions running"),
            "sessions",
            &[("status", "running")],
            "info",
            a.go(&["sessions"], a.t("セッションへ", "Sessions")),
        ),
        tile(a.t("コンテクスト 75% 超", "Context over 75%"), "context", &[], "warn", a.go(&["sessions"], a.t("セッションへ", "Sessions"))),
        tile(a.t("決まっていない課題", "Issues not decided"), "decisions", &[], "info", a.go(&["decisions"], a.t("決定へ", "Decisions"))),
        tile(a.t("予定：期限と候補", "Agenda: due, proposed"), "agenda", &[], "warn", a.go(&["agenda"], a.t("予定へ", "Agenda"))),
        tile(a.t("保留", "Holds"), "holds", &[], "warn", a.go(&["holds"], a.t("見る", "Open"))),
        tile(a.t("承認待ちの設定変更", "Settings to accept"), "extensions", &[], "bad", a.go(&["extensions"], a.t("統制へ", "Controls"))),
    ];
    Ok(panel(View::Tiles { tiles }, None))
}

#[test]
fn input_warning_keeps_the_observed_stage_and_conflict_visible_after_restore() {
    let w = json!({"input_state":"same","input_history":{"start":"changed","delivery":"missing","acceptance":"unknown"},"artifact_conflict":true});
    let notice = input_notice(&w, true).unwrap();
    for msg in ["保存先が重複", "起動前", "提出時", "受理時", "資料を照合できません"] {
        assert!(notice.contains(msg), "{notice}");
    }
    assert!(notice.contains("現在 · 取り込み時と一致"));
    assert!(input_notice(&json!({"input_state":"unchecked"}), false).unwrap().contains("work show"));
    assert!(input_notice(&json!({"input_state":"same"}), true).is_none());
    assert!(input_notice(&json!({}), false).is_none());
}
