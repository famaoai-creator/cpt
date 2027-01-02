//! What a change of the operator's files allows, in words: one item for each thing that
//! changes, instead of a file's name or its whole text. Used where the person is asked: when a
//! kit's request is adopted, and when the changed files are accepted (`cpt ext changes`, which
//! already leaves out values that may be secret). What it does not know is told by its own
//! name and value, so nothing that changes goes unsaid.

use serde_json::{json, Map, Value};

struct Say {
    ja: bool,
}

/// One item: `mark` (+ added, - removed, ~ changed), what in one line, the rest in `details`,
/// and whether it deserves a second look (`warn`).
fn item(mark: &str, text: String, details: Vec<String>, warn: bool) -> Value {
    json!({ "mark": mark, "text": text, "details": details, "warn": warn })
}

/// The files as the person knows them.
pub fn title(file: &str, ja: bool) -> String {
    let s = Say { ja };
    let known = match file {
        "connections.toml" => s.t("AI と外部サービスへの接続", "Connections to AI and outside services"),
        "autonomy.toml" => s.t("任せる規則", "The rules you delegate by"),
        "gate.toml" | "gate.cedar" => s.t("持ち出しと操作の制限", "Limits on what may leave and run"),
        "channels.toml" => s.t("通知・連絡の経路", "Channels"),
        "devices.toml" => s.t("マイクやカメラなどの機器", "Devices"),
        "budgets.toml" => s.t("使ってよい量", "Budgets"),
        "loops.toml" => s.t("くり返し動く処理", "What runs again and again"),
        "mcp-clients.toml" => s.t("cpt につなぐ外の AI ツール", "AI tools connected to cpt"),
        "models.toml" => s.t("AI のモデル", "AI models"),
        "sources.toml" => s.t("取り込み元", "Sources"),
        "ext/console.toml" => s.t("この画面の拡張", "This console's extensions"),
        "ext/desk.toml" => s.t("窓口（desk）", "The desk"),
        _ => match file.split('/').next().unwrap_or_default() {
            "controls" => s.t("必須の制限", "Control packs"),
            "kits" | "kits-local" => s.t("キットのファイル", "A kit's file"),
            "processes" => s.t("仕事の進め方", "A process"),
            "tool-runtimes" => s.t("道具の実行環境", "A tool's runtime"),
            "ext" => s.t("拡張の設定", "An extension's settings"),
            _ => return file.to_owned(),
        },
    };
    known.to_owned()
}

/// `cpt.ext-changes/1` as the page shows it.
pub fn changes(v: &Value, ja: bool) -> Value {
    let files: Vec<Value> = v["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            let file = f["file"].as_str().unwrap_or_default();
            json!({ "file": file, "title": title(file, ja), "change": f["change"], "sha256": f["sha256"], "more": f["more"], "guards": f["guards"],
                    "compared": f["compared"], "items": f["items"].as_array().map(|l| explain(file, l, ja)) })
        })
        .collect();
    json!({ "accepted": v["accepted"], "fingerprint": v["fingerprint"], "files": files })
}

/// What a kit asks to add to `file` (TOML), item by item.
pub fn fragment(file: &str, text: &str, ja: bool) -> Vec<Value> {
    let Some(Value::Object(all)) = toml::from_str::<toml::Table>(text).ok().and_then(|t| serde_json::to_value(t).ok()) else { return vec![] };
    let items: Vec<Value> = all.into_iter().map(|(k, v)| json!({ "path": [k], "was": null, "now": v })).collect();
    explain(file, &items, ja)
}

/// What a rule of `cpt autonomy show` covers beyond its decision and compartment, in words.
pub fn rule_bounds(rule: &Value, ja: bool) -> Vec<String> {
    // What cpt says of the rule beside what is written in it, and what is told elsewhere.
    const BESIDE: &[&str] = &[
        "id",
        "decision",
        "decisions",
        "compartment",
        "mode",
        "written_in",
        "windows",
        "shadowed_by",
        "shadow_agreed_min",
        "keys_short",
        "proposed_by",
        "why",
    ];
    let mut m = rule.as_object().cloned().unwrap_or_default();
    m.retain(|k, v| !(BESIDE.contains(&k.as_str()) || v.is_null() || v == &json!(0.0) || v == &json!(false) || v.as_array().is_some_and(Vec::is_empty)));
    Say { ja }.bounds(m).0
}

/// Items (`{path, was, now}`) of `file`, each in words.
pub fn explain(file: &str, items: &[Value], ja: bool) -> Vec<Value> {
    let s = Say { ja };
    let mut out = Vec::new();
    for i in items {
        let path: Vec<&str> = i["path"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        // A list of tables that came or went: each on its own.
        match (tables(&i["was"]), tables(&i["now"])) {
            (None, Some(list)) if i["was"].is_null() => out.extend(list.iter().map(|x| s.one(file, &path, &Value::Null, x))),
            (Some(list), None) if i["now"].is_null() => out.extend(list.iter().map(|x| s.one(file, &path, x, &Value::Null))),
            _ => out.push(s.one(file, &path, &i["was"], &i["now"])),
        }
    }
    out
}

fn tables(v: &Value) -> Option<&Vec<Value>> {
    v.as_array().filter(|l| !l.is_empty() && l.iter().all(Value::is_object))
}

fn names(v: &Value) -> String {
    match v {
        Value::Object(m) => m.keys().cloned().collect::<Vec<_>>().join(", "),
        Value::Array(l) => l.iter().map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_owned)).collect::<Vec<_>>().join(", "),
        Value::String(t) => t.clone(),
        _ => String::new(),
    }
}

/// The names of the secrets a value refers to (`{secret:<name>}`).
fn secrets(v: &Value) -> Vec<String> {
    match v {
        Value::String(t) => t.split("{secret:").skip(1).filter_map(|r| r.split('}').next()).map(str::to_owned).collect(),
        Value::Array(l) => l.iter().flat_map(secrets).collect(),
        Value::Object(m) => m.values().flat_map(secrets).collect(),
        _ => vec![],
    }
}

fn take(m: &mut Map<String, Value>, k: &str) -> Option<Value> {
    m.remove(k).filter(|v| !v.is_null())
}

impl Say {
    fn t<'a>(&self, ja: &'a str, en: &'a str) -> &'a str {
        if self.ja {
            ja
        } else {
            en
        }
    }

    fn pair(&self, label: &str, value: &str) -> String {
        format!("{label}{}{value}", self.t("：", ": "))
    }

    fn one(&self, file: &str, path: &[&str], was: &Value, now: &Value) -> Value {
        let (mark, whole) = match (was.is_null(), now.is_null()) {
            (true, _) => ("+", now),
            (_, true) => ("-", was),
            _ => ("~", now),
        };
        if let (true, Value::Object(m)) = (mark != "~", whole) {
            let m = m.clone();
            match (file, path) {
                ("connections.toml", [name]) => return self.connection(mark, name, m),
                ("autonomy.toml", ["rule"]) => return self.rule(mark, m),
                ("ext/console.toml", [kind @ ("panel" | "form"), ..]) => return self.view(mark, kind, m),
                _ => {}
            }
        }
        let place = match (file, path) {
            ("connections.toml", [name, "effects", op]) => format!("{} {name} › {}", self.t("接続", "Connection"), self.pair(self.t("操作", "operation"), op)),
            _ => self.place(file, path),
        };
        if mark == "~" {
            return item(
                mark,
                place,
                vec![self.pair(self.t("前", "was"), &self.value(was)), self.pair(self.t("後", "now"), &self.value(now))],
                loosens(path, was, now),
            );
        }
        match whole {
            Value::Object(m) if !m.is_empty() => item(mark, place, self.rest(m), loosens(path, was, now)),
            v => item(mark, self.pair(&place, &self.value(v)), vec![], loosens(path, was, now)),
        }
    }

    fn connection(&self, mark: &str, name: &str, mut m: Map<String, Value>) -> Value {
        let kind = take(&mut m, "kind").and_then(|k| k.as_str().map(str::to_owned)).unwrap_or_default();
        let what = match kind.as_str() {
            "llm" => self.t("AI", "an AI").to_owned(),
            "connector" => self.t("AI が使う道具", "tools an AI uses").to_owned(),
            k => k.to_owned(),
        };
        let mut details = Vec::new();
        if let Some(command) = take(&mut m, "command") {
            let args =
                take(&mut m, "args").map(|a| a.as_array().into_iter().flatten().map(|x| self.value(x)).collect::<Vec<_>>().join(" ")).unwrap_or_default();
            details.push(self.pair(self.t("動かすプログラム", "Program it runs"), format!("{} {args}", self.value(&command)).trim()));
        }
        let mut warn = false;
        if let Some(effects) = take(&mut m, "effects") {
            let of = |kind: &str| effects.as_object().into_iter().flatten().filter(|(_, v)| *v == kind).map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(", ");
            let (back, never) = (of("reversible"), of("irreversible"));
            if !back.is_empty() {
                details.push(self.pair(self.t("元に戻せる操作", "Operations that can be undone"), &back));
            }
            if !never.is_empty() {
                warn = true;
                details.push(self.pair(self.t("元に戻せない操作", "Operations that cannot be undone"), &never));
            }
            let other: Vec<String> = effects
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, v)| *v != "reversible" && *v != "irreversible")
                .map(|(k, v)| self.pair(k, &self.value(v)))
                .collect();
            details.extend(other);
        }
        let mut used: Vec<String> = m.values().flat_map(secrets).collect();
        used.sort();
        used.dedup();
        if !used.is_empty() {
            details.push(self.pair(self.t("使う秘密の値の名前", "Secrets it uses, by name"), &used.join(", ")));
        }
        for (k, ja, en) in
            [("env", "渡す環境変数の名前", "Environment variables it is given, by name"), ("headers", "送るヘッダーの名前", "Headers it sends, by name")]
        {
            if let Some(v) = take(&mut m, k) {
                details.push(self.pair(self.t(ja, en), &names(&v)));
            }
        }
        details.extend(self.rest(&m));
        item(mark, self.pair(self.t("接続", "Connection"), &format!("{name}{}{what}{}", self.t("（", " ("), self.t("）", ")"))), details, warn && mark == "+")
    }

    fn rule(&self, mark: &str, mut m: Map<String, Value>) -> Value {
        let decision = take(&mut m, "decision").and_then(|d| d.as_str().map(str::to_owned)).unwrap_or_default();
        let compartment = take(&mut m, "compartment").map(|c| names(&c)).unwrap_or_default();
        let live = take(&mut m, "mode").is_some_and(|x| x == "live");
        let mut details = vec![if live {
            self.t("すぐ働きます：当てはまるものは、あなたに聞かずに進みます", "Live: what matches goes on without asking you").to_owned()
        } else {
            self.t("影モード：判断を記録するだけで、いまはあなたに聞きます", "In the shadow: it only records what it would decide; you are still asked")
                .to_owned()
        }];
        let (bounds, forever) = self.bounds(m);
        details.extend(bounds);
        let text = format!(
            "{} — {compartment}",
            self.pair(self.t("任せること", "Delegates"), crate::panels::master::decision_word(&decision, self.ja).unwrap_or(&decision))
        );
        item(mark, text, details, live && forever && mark == "+")
    }

    /// What a rule covers beyond its decision and compartment, and whether that includes what
    /// cannot be undone.
    fn bounds(&self, mut m: Map<String, Value>) -> (Vec<String>, bool) {
        let mut details = Vec::new();
        if let Some(tools) = take(&mut m, "tools") {
            details.push(self.pair(self.t("対象の操作", "Operations"), &names(&tools)));
        }
        let forever = take(&mut m, "irreversible").is_some_and(|x| x == true);
        if forever {
            details.push(self.t("元に戻せない操作も含みます", "It covers operations that cannot be undone").to_owned());
        }
        if let Some(keys) = take(&mut m, "keys") {
            details.push(self.pair(self.t("先に OK が必要な確認役", "Reviewers that must say OK first"), &names(&keys)));
        }
        details.extend(self.rest(&m));
        (details, forever)
    }

    fn view(&self, mark: &str, kind: &str, mut m: Map<String, Value>) -> Value {
        let name = take(&mut m, "name").map(|n| names(&n)).unwrap_or_default();
        let title = take(&mut m, "title").map(|n| names(&n)).unwrap_or_else(|| name.clone());
        let what = if kind == "panel" { self.t("画面の部品", "Panel") } else { self.t("設定の入力欄", "Settings form") };
        let mut details = Vec::new();
        if let Some(c) = take(&mut m, "command") {
            details.push(
                self.pair(
                    self.t("動かすプログラム", "Program it runs"),
                    &c.as_array().into_iter().flatten().map(|x| self.value(x)).collect::<Vec<_>>().join(" "),
                ),
            );
        }
        details.extend(self.rest(&m));
        item(mark, self.pair(what, &format!("{title}{}{name}{}", self.t("（", " ("), self.t("）", ")"))), details, false)
    }

    /// What is left, by its name: nothing is dropped.
    fn rest(&self, m: &Map<String, Value>) -> Vec<String> {
        let mut out = Vec::new();
        for (k, v) in m {
            match v {
                Value::Object(inner) if !inner.is_empty() => out.extend(self.rest(inner).into_iter().map(|l| format!("{} › {l}", self.key(k)))),
                _ => out.push(self.pair(&self.key(k), &self.value(v))),
            }
        }
        out
    }

    fn place(&self, file: &str, path: &[&str]) -> String {
        let mut words: Vec<String> = Vec::new();
        for (i, k) in path.iter().enumerate() {
            words.push(match (file, i) {
                ("connections.toml", 0) => format!("{} {k}", self.t("接続", "Connection")),
                _ => self.key(k),
            });
        }
        words.join(" › ")
    }

    /// A key as the person knows it, with its own name where the words alone could be another.
    fn key(&self, k: &str) -> String {
        let w = match k {
            "cpt" => ("cpt から使えるもの", "What it may use of cpt"),
            "command" => ("動かすプログラム", "Program it runs"),
            "args" => ("プログラムへの引数", "Its arguments"),
            "sha256" => ("プログラムの指紋", "Fingerprint of the program"),
            "scopes" => ("使えるコンパートメント", "Compartments it may use"),
            "surface" => ("質問に答えられる画面", "May answer questions"),
            "desks" => ("窓口", "Desks"),
            "folder" => ("フォルダー", "Folder"),
            "compartment" => ("コンパートメント", "Compartment"),
            "coordinator" => ("まとめ役の役割", "Coordinator role"),
            "roles" => ("使える役割", "Roles it may use"),
            "max_open" => ("同時に開ける数", "Open at once"),
            "max_turns" => ("1回に進める数", "Turns at a time"),
            "daily_turns" => ("1日に進める数", "Turns a day"),
            "daily" => ("1日の上限", "At most a day"),
            "until" => ("この時刻から決めない", "Decides nothing from"),
            "parallel" => ("並べて進める数", "In parallel"),
            "timeout" => ("待つ時間の上限（秒）", "Time limit (seconds)"),
            "agent" => ("使う AI のプログラム", "The AI program"),
            "model" | "models" | "tiers" => ("モデル", "Model"),
            "url" | "base_url" => ("つなぐ先", "Address"),
            "env" => ("環境変数", "Environment"),
            "headers" => ("ヘッダー", "Headers"),
            "effects" => ("操作の種類", "Kinds of operation"),
            "reads" => ("読むだけの操作", "Operations that only read"),
            "hours" => ("働く時間帯", "Hours"),
            "sample" => ("あとで確かめる割合", "Share you check later"),
            "to" => ("渡してよい先", "May go to"),
            "files" => ("対象のファイル", "Files"),
            "recipe" => ("対象のレシピ", "Recipe"),
            "note" => ("メモ", "Note"),
            "title" => ("名前", "Title"),
            _ => return k.to_owned(),
        };
        format!("{}{}{k}{}", self.t(w.0, w.1), self.t("（", " ("), self.t("）", ")"))
    }

    fn value(&self, v: &Value) -> String {
        match v {
            Value::Null => self.t("なし", "none").to_owned(),
            Value::Bool(true) => self.t("はい", "yes").to_owned(),
            Value::Bool(false) => self.t("いいえ", "no").to_owned(),
            Value::String(s) if s == "(hidden)" => self.t("（見せません）", "(not shown)").to_owned(),
            Value::String(s) if s == "reversible" => self.t("元に戻せる", "can be undone").to_owned(),
            Value::String(s) if s == "irreversible" => self.t("元に戻せない", "cannot be undone").to_owned(),
            Value::String(s) if s.is_empty() => self.t("（空）", "(empty)").to_owned(),
            Value::String(s) => s.clone(),
            Value::Array(l) if l.is_empty() => self.t("なし", "none").to_owned(),
            Value::Array(l) => l.iter().map(|x| self.value(x)).collect::<Vec<_>>().join(", "),
            Value::Object(m) => self.rest(m).join(self.t("、", "; ")),
            Value::Number(n) => n.to_string(),
        }
    }
}

/// A single setting whose new value lets more happen on its own. An operation no longer called
/// irreversible is one (rules decide those that can be undone more freely), and so is a new
/// one that cannot be undone.
fn loosens(path: &[&str], was: &Value, now: &Value) -> bool {
    match path.last() {
        // The whole table, written or taken away at once: as each of its operations.
        Some(&"effects") => {
            let ops: std::collections::BTreeSet<&String> = [was, now].into_iter().filter_map(Value::as_object).flat_map(|m| m.keys()).collect();
            ops.iter().any(|op| was[op.as_str()] != now[op.as_str()] && loosens(&["effects", op], &was[op.as_str()], &now[op.as_str()]))
        }
        Some(&"irreversible") => now == true,
        Some(&"mode") => now == "live",
        _ => path.contains(&"effects") && (was == "irreversible" || was.is_null() && now == "irreversible"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_written_or_taken_away_at_once_are_told_as_one_by_one() {
        let (back, never) = (json!({ "test": "reversible" }), json!({ "merge": "irreversible" }));
        let whole = |was: &Value, now: &Value| loosens(&["dev", "effects"], was, now);
        assert!(whole(&Value::Null, &never) && whole(&never, &Value::Null) && whole(&never, &back));
        assert!(!whole(&Value::Null, &back) && !whole(&back, &Value::Null) && !whole(&never, &never));
    }

    #[test]
    fn a_connection_and_a_rule_say_what_they_allow_and_never_a_value_of_the_environment() {
        let v = fragment(
            "connections.toml",
            "[dev]\nkind = \"connector\"\ncommand = \"python3\"\nargs = [\"/k/dev.py\"]\neffects = { test = \"reversible\", merge = \"irreversible\" }\nenv = { T = \"Bearer {secret:github}\", DIR = \"/secret-place\" }\nodd = 3\n",
            true,
        );
        let text = v[0].to_string();
        for w in ["接続：dev（AI が使う道具）", "python3 /k/dev.py", "元に戻せない操作：merge", "使う秘密の値の名前：github", "名前：DIR, T", "odd：3"]
        {
            assert!(text.contains(w), "{w}: {text}");
        }
        assert!(!text.contains("secret-place"), "{text}");
        assert_eq!((v.len(), &v[0]["warn"]), (1, &json!(true)));
        let v = fragment(
            "autonomy.toml",
            "[[rule]]\ndecision = \"act\"\ncompartment = \"a\"\ntools = [\"tidy\"]\nirreversible = true\nmode = \"live\"\ndaily = 3\n[[rule]]\ndecision = \"act\"\ncompartment = \"b\"\n",
            true,
        );
        assert_eq!(v.len(), 2, "each rule on its own");
        assert!(v[0]["warn"] == true && v[0].to_string().contains("聞かずに進みます") && v[0].to_string().contains("daily"), "{}", v[0]);
        assert!(v[1]["warn"] == false && v[1].to_string().contains("影モード"), "{}", v[1]);
    }

    #[test]
    fn a_change_is_said_with_what_it_was_and_what_is_unknown_by_its_own_name() {
        let given = json!({ "accepted": false, "fingerprint": "f", "items": [
            { "file": "connections.toml", "change": "changed", "more": 0, "compared": true, "items": [
                { "path": ["dev", "command"], "was": "a", "now": "b" },
                { "path": ["dev", "effects", "merge"], "was": "irreversible", "now": "reversible" },
                { "path": ["old"], "was": { "kind": "llm" }, "now": null } ] },
            { "file": "ext/x.toml", "change": "added", "more": 0, "compared": true, "items": [{ "path": ["unheard"], "was": null, "now": { "of": [1, 2] } }] },
            { "file": "kits/k/bin/p.py", "change": "changed", "more": 0, "compared": false, "items": null }] });
        let v = changes(&given, true);
        let c = &v["files"][0]["items"];
        assert_eq!((c[0]["text"].as_str().unwrap(), &c[0]["details"]), ("接続 dev › 動かすプログラム（command）", &json!(["前：a", "後：b"])));
        assert_eq!((c[1]["text"].as_str().unwrap(), &c[1]["details"]), ("接続 dev › 操作：merge", &json!(["前：元に戻せない", "後：元に戻せる"])));
        assert_eq!((&c[0]["warn"], &c[1]["warn"]), (&json!(false), &json!(true)));
        assert_eq!((c[2]["mark"].as_str(), c[2]["text"].as_str()), (Some("-"), Some("接続：old（AI）")));
        assert!(v["files"][1]["items"][0].to_string().contains("of：1, 2"), "{v}");
        assert!(v["files"][2]["items"].is_null());
        assert_eq!(v["fingerprint"], "f");
        assert!(changes(&given, false)["files"][0].to_string().contains("was: a"));
    }
}
