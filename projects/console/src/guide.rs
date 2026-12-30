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

/// The kinds of step a kit's page has.
pub const STEPS: &[&str] = &["kit-installed", "ext-accepted", "kit-adopted", "requires-present", "uses-ready"];

/// Whether a kit's request (a row of `cpt kit status`) is of one compartment: a label, or a
/// text that still names none (`<compartment>`, which cpt fills once it is chosen). Adopted as
/// it is, it would name a compartment that does not exist.
pub fn needs_compartment(r: &Value) -> bool {
    let asks = |k: &str| r[k].as_str().is_some_and(|t| t.lines().any(|l| !l.trim_start().starts_with('#') && l.contains("<compartment>")));
    r["request"].as_str().unwrap_or("label") == "label" || if r["missing"].is_string() { asks("missing") } else { asks("text") }
}

/// The CLI gives one combined suggestion. A per-use button must never copy
/// another optional grant or offer an unrelated fix for a conflicting declaration.
fn use_copy(request: &Value, table: Option<&toml::Table>, item: &Value) -> Option<Value> {
    let file = request["file"].as_str().filter(|p| !p.chars().any(char::is_control))?;
    let name = item["use"].as_str()?;
    let cpt = table?.get("cpt")?.as_table()?;
    let entry = cpt.get("uses")?.get(name)?;
    if entry.get("contract")?.as_str()? != item["contract"].as_str()? {
        return None;
    }
    let uses = toml::Table::from_iter([(name.to_owned(), entry.clone())]);
    let mut single = toml::Table::from_iter([("uses".to_owned(), toml::Value::Table(uses))]);
    if let Some(scopes) = cpt.get("scopes") {
        single.insert("scopes".into(), scopes.clone());
    }
    let text = toml::to_string(&toml::Table::from_iter([("cpt".to_owned(), toml::Value::Table(single))])).ok()?;
    Some(json!({"kind":"copy","text":format!("# {file}\n{text}")}))
}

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
                // What the person set otherwise is theirs (a merge never overwrites it): with
                // nothing left to add, there is nothing left to do.
                let nothing_missing = r["missing_paths"].as_array().is_some_and(Vec::is_empty);
                let done = r["adopted"] == true || nothing_missing;
                let choose = !done && compartment.is_none() && needs_compartment(r);
                steps.push(json!({
                    "kind": "kit-adopted", "choose": choose, "request": what, "done": done, "required": true, "title": title,
                    "file": r["file"], "text": text, "summary": summary(what, r["missing"].as_str().unwrap_or(text), ja),
                    "differs": r["differs"],
                    "fix": if done || choose { Value::Null } else { json!({ "kind": "adopt", "request": what }) },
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
            // What the kit's programs use of other extensions. The file that lets them is the
            // person's: the page shows what to add, and writes nothing.
            let request = &st["uses_request"];
            let table = request["text"].as_str().and_then(|text| toml::from_str::<toml::Table>(text).ok());
            for u in st["uses"].as_array().into_iter().flatten() {
                let (required, done, contract) = (u["need"] == "required", u["state"] == "ready", u["contract"].as_str().unwrap_or_default());
                let state = u["once_declared"].as_str().or_else(|| u["state"].as_str());
                let hint = match state {
                    Some("out-of-scope") => t(
                        "対象区画が利用範囲外です。追記だけでは利用できません。",
                        "Outside the allowed scope. Adding the declaration alone will not enable it.",
                    ),
                    Some("ambiguous") => t("提供元を一つ選んでください。", "Choose one provider."),
                    Some("absent") => t("利用できる提供元がありません。", "No matching provider."),
                    Some("changed") => t("提供元のプログラムを確認してください。", "Verify the provider's program."),
                    Some("not-accepted") => t("登録内容の確認と承認が必要です。", "Review and accept the registration."),
                    _ => String::new(),
                };
                let detail =
                    [u["why"].as_str(), Some(hint.as_str()), u["fix"].as_str()].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" — ");
                let name = u["use"].as_str().unwrap_or_default();
                steps.push(json!({
                    "kind": "uses-ready", "done": done, "required": required,
                    "title": format!("{}{name} ({contract})", if required { t("使えるようにする機能：", "Another extension's program to let: ") } else { t("あれば使う機能：", "Used if there: ") }),
                    "detail": detail,
                    "fix": if !done && u["once_declared"].is_string() { use_copy(request,table.as_ref(),u) } else { None },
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
pub fn summary(what: &str, text: &str, ja: bool) -> Vec<Value> {
    if what != "label" {
        return crate::explain::fragment(&format!("{what}.toml"), text, ja);
    }
    let v: toml::Table = match toml::from_str(text) {
        Ok(v) => v,
        Err(_) => return vec![],
    };
    let t = |j: &str, e: &str| if ja { j.to_owned() } else { e.to_owned() };
    let list = |x: Option<&toml::Value>| x.and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|y| y.as_str()).collect::<Vec<_>>().join(", "));
    let mut out = Vec::new();
    if let Some(names) = list(v.get("allow")).filter(|n| !n.is_empty()) {
        out.push(format!("{}{names}", t("＋ 使ってよい接続：", "+ connections allowed: ")));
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
    out.into_iter().map(Value::from).collect()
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
        // What its programs use of other extensions: shown with what to write, never written.
        let mut using = status(true, true);
        using["uses"] = json!([{ "use": "coverage", "contract": "another.read/1", "need": "required", "why": "flags", "state": "not-declared", "once_declared": "ready", "fix": "add it" },
                               { "use": "extra", "contract": "another.extra/1", "need": "optional", "why": null, "state": "absent", "fix": "register it" }]);
        using["uses_request"] = json!({ "file": "/c/ext/m.toml", "text": "[cpt.uses.coverage]\ncontract = \"another.read/1\"\n" });
        let p = kit_page(&list, Ok(&using), true, Some("company-a"), true);
        let steps: Vec<&Value> = p["steps"].as_array().unwrap().iter().filter(|s| s["kind"] == "uses-ready").collect();
        assert_eq!((&p["left"], steps.len()), (&json!(1), 2));
        assert_eq!(
            (&steps[0]["fix"]["text"], &steps[0]["detail"]),
            (&json!("# /c/ext/m.toml\n[cpt.uses.coverage]\ncontract = \"another.read/1\"\n"), &json!("flags — add it"))
        );
        assert!(steps[1]["fix"].is_null() && steps[1]["required"] == false);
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
    fn copy_only_the_use_named_on_the_step() {
        let mut st = status(true, true);
        st["uses"] = json!([
            {"use":"read","contract":"another.read/1","need":"required","state":"not-declared","once_declared":"ready"},
            {"use":"send","contract":"another.send/1","need":"optional","state":"not-declared","once_declared":"out-of-scope"},
            {"use":"edit","contract":"another.edit/1","need":"required","state":"not-declared","once_declared":"ready"}
        ]);
        st["uses_request"] = json!({"file":"ext/m.toml","text":"[cpt]\nscopes=['company-a']\n[cpt.uses.read]\ncontract='another.read/1'\n[cpt.uses.send]\ncontract='another.send/1'\n"});
        let page = kit_page(&json!({}), Ok(&st), true, Some("company-a"), true);
        let steps: Vec<_> = page["steps"].as_array().unwrap().iter().filter(|s| s["kind"] == "uses-ready").collect();
        for (step, name) in steps.iter().zip(["read", "send"]) {
            let doc: toml::Table = toml::from_str(step["fix"]["text"].as_str().unwrap()).unwrap();
            assert_eq!(doc["cpt"]["uses"].as_table().unwrap().len(), 1);
            assert_eq!(doc["cpt"]["uses"][name]["contract"].as_str(), Some(format!("another.{name}/1").as_str()));
            assert_eq!(doc["cpt"]["scopes"][0].as_str(), Some("company-a"));
        }
        assert!(steps[1]["detail"].as_str().unwrap().contains("範囲外"));
        assert!(steps[2]["fix"].is_null(), "a conflicting use needs an edit, not an unrelated addition");
    }

    #[test]
    fn a_value_the_person_set_otherwise_is_kept_and_leaves_nothing_to_do() {
        let list = json!({ "kit": "k", "version": 1, "description": "" });
        let differs = json!([{ "path": "dev.command", "existing": "\"/usr/bin/python3\"", "requested": "\"python3\"" }]);
        let st = |missing: Value| json!({ "requests": [{ "request": "connections", "adopted": false, "text": "[dev]\nkind = \"connector\"\n", "missing_paths": missing, "differs": differs }], "requires": [] });
        let p = kit_page(&list, Ok(&st(json!([]))), true, None, true);
        assert!(p["ready"] == true && p["steps"][2]["fix"].is_null() && p["steps"][2]["differs"] == differs, "{p}");
        let p = kit_page(&list, Ok(&st(json!(["dev.args"]))), true, None, true);
        assert!(p["left"] == 1 && p["steps"][2]["fix"]["kind"] == "adopt", "{p}");
        // A rule of no compartment yet is not proposed: the page asks which first.
        let bare = |text: &str| json!({ "requests": [{ "request": "autonomy", "adopted": false, "text": text, "missing": text }], "requires": [] });
        let p = kit_page(&list, Ok(&bare("[[rule]]\ndecision = \"act\"\ncompartment = \"<compartment>\"\n")), true, None, true);
        assert!(p["steps"][2]["fix"].is_null() && p["steps"][2]["choose"] == true, "{p}");
        assert_eq!(kit_page(&list, Ok(&bare("# for <compartment>\n[[rule]]\ndecision = \"act\"\n")), true, None, true)["steps"][2]["choose"], false);
        // Only the rules that are missing are told.
        let st = json!({ "requests": [{ "request": "autonomy", "adopted": false, "text": "[[rule]]\ndecision = \"act\"\ncompartment = \"a\"\n[[rule]]\ndecision = \"act\"\ncompartment = \"b\"\n", "missing": "[[rule]]\ndecision = \"act\"\ncompartment = \"b\"\n" }], "requires": [] });
        assert_eq!(kit_page(&list, Ok(&st), true, None, true)["steps"][2]["summary"].as_array().unwrap().len(), 1);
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
