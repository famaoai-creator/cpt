//! A kit's page, made from what cpt already says (`cpt kit list`, `cpt kit status`,
//! `cpt ext status`, `cpt intake status`, `cpt work list`): the steps before it works in a
//! compartment, how to start it, and what it made. Kits declare nothing for the console.
//!
//! A step is one of a closed set ([`STEPS`]), each checked by reading cpt, never by the page:
//! a step is done when cpt reads it done. Adopting what a kit requests is the person's: the
//! console shows the text and what it widens, and writes it only through cpt (`cpt label
//! set` with the person's grant, or `cpt config put` for the operator's files, which then wait
//! for `cpt ext accept`). A kit's request is never adopted in one go for the person.

use serde_json::{json, Value};
use toml_edit::{DocumentMut, Item, Table};

/// The kinds of step a kit's page has.
pub const STEPS: &[&str] = &["kit-installed", "ext-accepted", "kit-adopted", "requires-present"];

/// The page of one kit: `list` its row of `cpt kit list`, `status` its `cpt kit status` for
/// the compartment (or why there is none), `accepted` whether the operator's files are as
/// accepted (`cpt ext status`).
pub fn kit_page(list: &Value, status: Result<&Value, &str>, accepted: bool, compartment: Option<&str>, ja: bool) -> Value {
    let t = |j: &str, e: &str| if ja { j.to_owned() } else { e.to_owned() };
    let mut steps = vec![json!({
        "kind": "kit-installed", "done": true, "required": true,
        "title": t("キットを入れる", "Install the kit"),
        "detail": format!("{} v{}", list["kit"].as_str().unwrap_or_default(), list["version"]),
    })];
    steps.push(json!({
        "kind": "ext-accepted", "done": accepted, "required": true,
        "title": t("入った変更を承認する", "Accept what it installed"),
        "detail": t("cpt ext accept（人の操作：責任を引き受けます）", "cpt ext accept (the person's: it takes responsibility)"),
        "fix": if accepted { Value::Null } else { json!({ "kind": "terminal", "argv": ["ext", "accept"] }) },
    }));
    let mut entrances = Vec::new();
    let mut recipes = Vec::new();
    match status {
        Err(why) => steps
            .push(json!({ "kind": "kit-adopted", "done": false, "required": true, "title": t("状態を読めません", "Its state cannot be read"), "detail": why })),
        Ok(st) => {
            for r in st["requests"].as_array().into_iter().flatten() {
                let what = r["request"].as_str().unwrap_or("label");
                let text = r["text"].as_str().unwrap_or_default();
                if what == "label" {
                    let (e, rs) = entrances_of(text);
                    entrances.extend(e);
                    recipes.extend(rs);
                }
                let title = match what {
                    "label" => t("コンパートメントのラベルに足す（取り込み元・レシピ・役割）", "Add to the compartment's label (intakes, recipes, roles)"),
                    "connections" => t("接続の設定に足す（connections.toml）", "Add to the connections (connections.toml)"),
                    _ => t("任せる規則に足す（autonomy.toml、影モードから）", "Add to the rules (autonomy.toml, in shadow first)"),
                };
                let done = r["adopted"] == true;
                steps.push(json!({
                    "kind": "kit-adopted", "request": what, "done": done, "required": true, "title": title,
                    "file": r["file"], "text": text, "summary": summary(what, text, ja),
                    "fix": if done || (what == "label" && compartment.is_none()) { Value::Null } else { json!({ "kind": "adopt", "request": what }) },
                }));
            }
            for q in st["requires"].as_array().into_iter().flatten() {
                let required = q["need"] == "required";
                let ty = q["type"].as_str().unwrap_or_default();
                steps.push(json!({
                    "kind": "requires-present", "done": q["present"] == true, "required": required,
                    "title": format!("{}{ty}", if required { t("必須の定義：", "Required definition: ") } else { t("任意の定義：", "Optional definition: ") }),
                    "detail": q["why"], "names": q["names"],
                    "fix": if q["present"] == true { Value::Null } else {
                        json!({ "kind": "copy", "text": format!("cpt def add {} <file.toml>   # schema = \"{ty}\"", compartment.unwrap_or("<compartment>")) })
                    },
                }));
            }
        }
    }
    let left = steps.iter().filter(|s| s["required"] == true && s["done"] != true).count();
    json!({
        "kit": list["kit"], "version": list["version"], "description": list["description"],
        "compartment": compartment, "steps": steps, "left": left, "ready": left == 0,
        "entrances": entrances, "recipes": recipes,
    })
}

/// The ways a person starts a kit (its drop intakes, each with the recipes it opens), and the
/// kit's recipe names, from its label request.
pub fn entrances_of(label_text: &str) -> (Vec<Value>, Vec<String>) {
    let v: toml::Table = toml::from_str(label_text).unwrap_or_default();
    let recipes: Vec<(String, Vec<String>)> = v
        .get("recipe")
        .and_then(|r| r.as_table())
        .into_iter()
        .flatten()
        .map(|(name, r)| (name.clone(), r.get("on").and_then(|o| o.as_array()).into_iter().flatten().filter_map(|x| x.as_str().map(str::to_owned)).collect()))
        .collect();
    let entrances = v
        .get("intake")
        .and_then(|r| r.as_table())
        .into_iter()
        .flatten()
        .filter(|(_, i)| i.get("kind").and_then(|k| k.as_str()) == Some("drop"))
        .map(|(name, _)| json!({ "intake": name, "opens": recipes.iter().filter(|(_, on)| on.contains(name)).map(|(r, _)| r.clone()).collect::<Vec<_>>() }))
        .collect();
    (entrances, recipes.into_iter().map(|(r, _)| r).collect())
}

/// What a request adds, in words: its tables (a role says where it writes, whether it has a
/// shell and which connections), so a person sees what it gives before adopting it.
pub fn summary(what: &str, text: &str, ja: bool) -> Vec<String> {
    let v: toml::Table = match toml::from_str(text) {
        Ok(v) => v,
        Err(_) => return vec![],
    };
    let t = |j: &str, e: &str| if ja { j.to_owned() } else { e.to_owned() };
    let list = |x: Option<&toml::Value>| x.and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|y| y.as_str()).collect::<Vec<_>>().join(", "));
    let mut out = Vec::new();
    if what != "label" {
        for (k, x) in &v {
            match x {
                toml::Value::Array(a) => out.push(format!("{} {k} × {}", t("＋", "+"), a.len())),
                _ => out.push(format!("{} [{k}]", t("＋", "+"))),
            }
        }
        return out;
    }
    for (k, x) in v.get("intake").and_then(|x| x.as_table()).into_iter().flatten() {
        out.push(format!("{}{k}（{}）", t("＋ 取り込み元 ", "+ intake "), x.get("kind").and_then(|k| k.as_str()).unwrap_or("?")));
    }
    for (k, x) in v.get("recipe").and_then(|x| x.as_table()).into_iter().flatten() {
        let daily = x.get("daily").and_then(|d| d.as_integer()).map(|d| format!("{}{d}", t("・1日", ", daily "))).unwrap_or_default();
        out.push(format!("{}{k}{daily}", t("＋ レシピ ", "+ recipe ")));
    }
    for (k, x) in v.get("role").and_then(|x| x.as_table()).into_iter().flatten() {
        let write = list(x.get("write")).map(|w| if w.is_empty() { t("書かない", "writes nothing") } else { format!("{}{w}", t("書く：", "writes ")) });
        let shell = match x.get("shell").and_then(|s| s.as_bool()) {
            Some(false) => t("シェルなし", "no shell"),
            _ => t("シェルあり", "shell"),
        };
        let conns =
            list(x.get("connections")).map(|c| if c.is_empty() { t("接続なし", "no connections") } else { format!("{}{c}", t("接続：", "connections ")) });
        let parts: Vec<String> = [write, Some(shell), conns].into_iter().flatten().collect();
        out.push(format!("{}{k}：{}", t("＋ 役割 ", "+ role "), parts.join(t("・", ", ").as_str())));
    }
    if v.contains_key("process") {
        out.push(t("＋ プロセスの固定（sha256）", "+ process pins (sha256)"));
    }
    out
}

/// `current` with `request` added (a kit's request, as `cpt kit status` gives its text): a
/// table the file lacks is added, a key it lacks is set, an entry of an array of tables is
/// appended unless the same is there. A key the file sets to another value is not changed:
/// that is refused, naming it, so the person decides. Comments and the rest stay.
pub fn merge(current: &str, request: &str) -> Result<String, String> {
    let mut d: DocumentMut = current.parse().map_err(|e| format!("the current file: {e}"))?;
    let r: DocumentMut = request.parse().map_err(|e| format!("the kit's request: {e}"))?;
    merge_table(d.as_table_mut(), r.as_table(), "")?;
    Ok(d.to_string())
}

fn merge_table(into: &mut Table, from: &Table, at: &str) -> Result<(), String> {
    for (k, v) in from.iter() {
        let path = if at.is_empty() { k.to_owned() } else { format!("{at}.{k}") };
        match (into.get_mut(k), v) {
            (None, v) => {
                into.insert(k, v.clone());
            }
            (Some(Item::Table(mine)), Item::Table(theirs)) => merge_table(mine, theirs, &path)?,
            (Some(Item::ArrayOfTables(mine)), Item::ArrayOfTables(theirs)) => {
                for t in theirs.iter() {
                    let same = |m: &Table| m.to_string() == t.to_string() || plain(m) == plain(t);
                    if !mine.iter().any(same) {
                        mine.push(t.clone());
                    }
                }
            }
            (Some(Item::Value(mine)), Item::Value(theirs)) => {
                if plain_value(mine) != plain_value(theirs) {
                    return Err(format!(
                        "{path}: the file says {}, the kit asks {} — change it yourself if the kit's is wanted",
                        mine.to_string().trim(),
                        theirs.to_string().trim()
                    ));
                }
            }
            (Some(_), _) => return Err(format!("{path}: the file and the kit give it different shapes")),
        }
    }
    Ok(())
}

fn plain(t: &Table) -> Option<toml::Value> {
    toml::from_str::<toml::Table>(&t.to_string()).ok().map(toml::Value::Table)
}

fn plain_value(v: &toml_edit::Value) -> Option<toml::Value> {
    toml::from_str::<toml::Table>(&format!("x = {}", v.to_string().trim())).ok().and_then(|t| t.get("x").cloned())
}

/// The kit's Works: the rows of `cpt work list` whose recipe is one of the kit's, newest
/// stand first (what waits for the person, then what runs, then what is done).
pub fn works_of(rows: &[Value], recipes: &[String]) -> Vec<Value> {
    let rank = |s: &str| match s {
        "delivered" => 0,
        "due" | "stuck" => 1,
        "open" => 2,
        "rejected" => 3,
        _ => 4,
    };
    let mut out: Vec<Value> = rows.iter().filter(|w| w["recipe"].as_str().is_some_and(|r| recipes.iter().any(|x| x == r))).cloned().collect();
    out.sort_by_key(|w| rank(w["stands"].as_str().unwrap_or_default()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LABEL: &str = "[intake.transcripts]\nkind = \"drop\"\n\n[intake.materials]\nkind = \"drop\"\n\n[recipe.minutes]\non = [\"transcripts\"]\ndaily = 10\n\n[role.minutes-writer]\nwrite = [\"work/minutes\"]\nshell = false\nconnections = []\n";

    fn status(adopted: bool, present: bool) -> Value {
        json!({ "requests": [{ "file": "/t/a/label", "adopted": adopted, "text": LABEL }],
                "requires": [{ "type": "cpt.minutes-format/1", "need": "required", "why": "how", "present": present },
                             { "type": "cpt.glossary/1", "need": "optional", "why": "names", "present": false }] })
    }

    #[test]
    fn a_kits_page_is_made_from_what_cpt_says_and_counts_only_what_is_required() {
        let list = json!({ "kit": "meeting-minutes", "version": 2, "description": "Minutes" });
        let p = kit_page(&list, Ok(&status(false, false)), true, Some("company-a"), true);
        assert_eq!(p["left"], 2, "the label and the required definition; the optional one does not count");
        let kinds: Vec<&str> = p["steps"].as_array().unwrap().iter().map(|s| s["kind"].as_str().unwrap()).collect();
        assert!(kinds.iter().all(|k| STEPS.contains(k)), "{kinds:?}");
        assert_eq!(p["entrances"][0]["intake"], "materials");
        assert_eq!(p["entrances"][1], json!({ "intake": "transcripts", "opens": ["minutes"] }));
        assert_eq!(p["recipes"], json!(["minutes"]));
        let adopt = p["steps"].as_array().unwrap().iter().find(|s| s["kind"] == "kit-adopted").unwrap();
        assert!(adopt["summary"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l.as_str().unwrap().contains("work/minutes") && l.as_str().unwrap().contains("シェルなし")));
        assert_eq!(adopt["fix"]["kind"], "adopt");
        // Done only when cpt reads it done.
        let p = kit_page(&list, Ok(&status(true, true)), true, Some("company-a"), true);
        assert_eq!((p["left"].as_u64(), p["ready"].as_bool()), (Some(0), Some(true)));
        // Not accepted yet: the person's step, at the terminal.
        let p = kit_page(&list, Ok(&status(true, true)), false, Some("company-a"), true);
        assert_eq!(p["left"], 1);
        assert_eq!(p["steps"][1]["fix"]["argv"], json!(["ext", "accept"]));
        // Without a compartment, a label request is not adopted from here.
        let p = kit_page(&list, Ok(&status(false, true)), true, None, false);
        assert!(p["steps"].as_array().unwrap().iter().find(|s| s["kind"] == "kit-adopted").unwrap()["fix"].is_null());
    }

    #[test]
    fn adopting_adds_what_is_missing_and_never_overwrites_the_persons_value() {
        let mine = "# acme\ncompartment = \"a\"\nallow = [\"claude\"]\n\n[intake.mail]\nkind = \"folder\" # mine\n";
        let t = merge(mine, LABEL).unwrap();
        assert!(t.contains("# acme") && t.contains("# mine") && t.contains("[role.minutes-writer]"), "{t}");
        // Adopting twice changes nothing more.
        assert_eq!(merge(&t, LABEL).unwrap(), t);
        // A value of the person's is theirs to change.
        let other = t.replace("daily = 10", "daily = 3");
        let e = merge(&other, LABEL).unwrap_err();
        assert!(e.contains("recipe.minutes.daily"), "{e}");
        // Rules (arrays of tables) are appended once.
        let rules = "[[rule]]\ndecision = \"act\"\nmode = \"shadow\"\n";
        let a = merge("# rules\n", rules).unwrap();
        assert_eq!(merge(&a, rules).unwrap(), a);
        assert_eq!(toml::from_str::<toml::Table>(&a).unwrap()["rule"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_kits_works_are_its_recipes_and_what_waits_comes_first() {
        let rows = vec![
            json!({ "work": "w1", "recipe": "minutes", "stands": "accepted" }),
            json!({ "work": "w2", "recipe": "other", "stands": "delivered" }),
            json!({ "work": "w3", "recipe": "minutes", "stands": "delivered" }),
            json!({ "work": "w4", "recipe": null, "stands": "open" }),
        ];
        let w = works_of(&rows, &["minutes".into()]);
        assert_eq!(w.iter().map(|x| x["work"].as_str().unwrap()).collect::<Vec<_>>(), ["w3", "w1"]);
    }
}
