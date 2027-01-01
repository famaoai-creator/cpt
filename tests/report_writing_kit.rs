//! The report-writing kit (kits/report-writing): it checks as a cpt.kit/2 kit, asks for one
//! report Work per brief, needs the compartment's report style, and its programs lint a
//! document against that style and render it as HTML that fetches nothing.
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;

fn kit_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/report-writing")
}

struct T {
    _t: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    config: PathBuf,
    state: PathBuf,
}

impl T {
    fn new() -> T {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (root, config, state) = (base.join("tree"), base.join("config"), base.join("state"));
        for d in [root.join("common"), root.join("b"), config.clone(), state.clone()] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(root.join("common/.label.toml"), "compartment = \"common\"\n").unwrap();
        fs::write(root.join("b/.label.toml"), "compartment = \"example-co\"\n").unwrap();
        T { _t: t, base, root, config, state }
    }

    fn cpt(&self, args: &[&str]) -> (bool, Value, String) {
        let o = tree::cpt()
            .args(args)
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .env("HOME", &self.base)
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_STATE_DIR", &self.state)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    /// A file of this test's folder, written.
    fn file(&self, name: &str, text: &str) -> String {
        let p = self.base.join(name);
        fs::write(&p, text).unwrap();
        p.to_str().unwrap().to_owned()
    }

    /// A kit example definition as `cpt def show` prints it (the programs take definitions only that way).
    fn shown(&self, example: &str, edit: impl Fn(String) -> String) -> String {
        let text = edit(fs::read_to_string(kit_dir().join("examples").join(example)).unwrap());
        let content = toml::from_str::<toml::Table>(&text).unwrap();
        self.file(&format!("{example}.json"), &json!({"schema": "cpt.def-show/1", "content": content}).to_string())
    }

    /// A sources folder: the example's status note, and a note that only plans.
    fn sources(&self) -> String {
        let dir = self.base.join("sources");
        fs::create_dir_all(&dir).unwrap();
        fs::copy(kit_dir().join("examples/sources/aoba-status-2026-12.md"), dir.join("aoba-status-2026-12.md")).unwrap();
        fs::write(dir.join("plan.md"), "# 帳票の移行の計画（架空）\n\n- 移行チームが 2027-01-15 までに移す予定\n").unwrap();
        dir.to_str().unwrap().to_owned()
    }
}

/// Run one of the kit's programs; its exit code, JSON answer and all it printed.
fn program(name: &str, args: &[&str]) -> (Option<i32>, Value, String) {
    let o = Command::new("python3").arg(kit_dir().join("bin").join(name)).args(args).stdin(Stdio::null()).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    (o.status.code(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
}

/// A program's error: exit 2, nothing on stdout, one cpt.error/1 line on stderr, no traceback.
fn error((code, v, all): (Option<i32>, Value, String)) -> String {
    assert_eq!((code, &v), (Some(2), &Value::Null), "{all}");
    assert!(all.contains("cpt.error/1") && !all.contains("Traceback"), "{all}");
    all
}

fn example_report() -> String {
    fs::read_to_string(kit_dir().join("examples/report.md")).unwrap()
}

#[test]
fn the_report_writing_kit_checks_and_asks_for_exactly_one_report_work() {
    let t = T::new();
    let (ok, v, all) = t.cpt(&["kit", "check", kit_dir().to_str().unwrap()]);
    assert!(ok, "{all}");
    let need = |kind: &str| v["requires"].as_array().unwrap().iter().find(|r| r["type"] == kind).map(|r| r["need"].clone());
    assert_eq!(need("cpt.report-style/1"), Some(json!("required")));
    assert_eq!(need("cpt.design/1"), Some(json!("optional")));
    let (k, _) = cpt::kit::load(&kit_dir()).unwrap();
    let text = format!("compartment = \"example-co\"\n{}", k.request.label.unwrap());
    let label = cpt::label::Label::parse(&text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(label.recipe.len(), 1);
    let report = &label.recipe["report"];
    assert_eq!(report.on, ["briefs"]);
    assert_eq!(report.artifact, ["work/reports/{sid}.md"]);
    assert_eq!((report.run.as_deref(), report.review.as_deref()), (Some("report-writer"), Some("report-check")));
    // Sources and the person's review rounds land in drop sources no recipe reads.
    for source in ["briefs", "sources", "reviews"] {
        assert!(label.intake.contains_key(source), "{text}");
    }
    assert!(label.recipe.values().all(|r| !r.on.iter().any(|o| o == "reviews" || o == "sources")), "{text}");
    // The kit carries the client's copy, as it is.
    let canonical = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-client/python/cpt_client.py")).unwrap();
    assert!(fs::read(kit_dir().join("bin/cpt_client.py")).unwrap() == canonical, "copy crates/cpt-client/python/cpt_client.py over the kit's");
}

#[test]
fn installing_needs_the_report_style_and_the_shown_example_lints_clean() {
    let t = T::new();
    let (ok, _, all) = t.cpt(&["kit", "install", kit_dir().to_str().unwrap()]);
    assert!(ok, "{all}");
    assert!(t.root.join("common/knowledge/skills/report-writer/SKILL.md").is_file());
    assert!(t.root.join("common/knowledge/skills/report-check/SKILL.md").is_file());
    for p in ["report-share.py", "report-lint.py", "render-report.py", "reportlib.py", "cpt_client.py"] {
        assert!(t.config.join("kits/report-writing/bin").join(p).is_file(), "{p}");
    }
    let (ok, v, all) = t.cpt(&["kit", "status", "report-writing", "--compartment", "example-co"]);
    assert!(!ok && v["missing_required"] == json!(["cpt.report-style/1"]), "{all}");
    let c = cpt::CompartmentId::new("example-co").unwrap();
    for f in ["report-style", "design"] {
        let text = fs::read_to_string(kit_dir().join(format!("examples/{f}.toml"))).unwrap();
        cpt::defs::put(&t.root, &c, &text, cpt::defs::Put::Add, "person:me").unwrap_or_else(|e| panic!("{f}: {e}"));
    }
    let (_, v, all) = t.cpt(&["kit", "status", "report-writing", "--compartment", "example-co"]);
    assert!(v["requires_satisfied"] == true && v["missing_required"] == json!([]), "{all}");
    // The definition as cpt itself shows it drives the lint: the example report is clean.
    let (ok, v, all) = t.cpt(&["def", "show", "example-co", "cpt.report-style/1", "default"]);
    assert!(ok, "{all}");
    let style = t.file("style.json", &v.to_string());
    let report = kit_dir().join("examples/report.md");
    let sources = kit_dir().join("examples/sources");
    let (code, v, all) = program("report-lint.py", &[report.to_str().unwrap(), "--style", &style, "--sources", sources.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{all}");
    assert_eq!((v["schema"].as_str(), v["kind"].as_str(), v["unknowns"].as_i64()), (Some("cpt.report-lint/1"), Some("exec-update"), Some(1)), "{v}");
    assert_eq!((v["meeting_date"].as_str(), v["ok"].as_bool()), (Some("2026-12-20"), Some(true)), "{v}");
}

/// report-lint on `doc`: its exit code and the rules it found, in order.
fn lint(t: &T, doc: &str, extra: &[&str]) -> (Option<i32>, Vec<String>, String) {
    let file = t.file("doc.md", doc);
    let style = t.shown("report-style.toml", |s| s);
    let sources = t.sources();
    let mut args = vec![file.as_str(), "--style", style.as_str(), "--sources", sources.as_str()];
    args.extend(extra);
    let (code, v, all) = program("report-lint.py", &args);
    let rules = v["findings"].as_array().map(|f| f.iter().map(|x| x["rule"].as_str().unwrap().to_owned()).collect()).unwrap_or_default();
    (code, rules, all)
}

#[test]
fn report_lint_passes_the_example_and_catches_each_rule_on_its_own() {
    let t = T::new();
    let clean = example_report();
    let (code, rules, all) = lint(&t, &clean, &[]);
    assert_eq!((code, rules.len()), (Some(0), 0), "{all}");
    // One edit of the clean report per rule: (what to replace, with what, the rule found).
    let cases: &[(&str, &str, &str)] = &[
        ("# 青葉プロジェクト 進捗報告（12月）", "# 青葉プロジェクト 進捗報告（12月）と帳票の移行の今後の見通しについて", "title-too-long"),
        ("# 青葉プロジェクト 進捗報告（12月）\n", "", "title-missing"),
        ("- 読み手：Example Co. 経営会議\n", "", "header-missing"),
        ("- 種類：exec-update", "- 種類：memo", "kind-unknown"),
        ("## 課題と対応", "## 課題", "section-missing"),
        ("## 今後の予定\n", "## 付録\n\n- なし\n\n## 補足\n\n- なし\n\n## 今後の予定\n", "too-many-sections"),
        ("次の課題は帳票の移行で", "前回報告のとおり、次の課題は帳票の移行で", "banned-phrase"),
        ("次の課題は帳票の移行で", "緊急の課題は帳票の移行で", "alarm-word"),
        ("月 120 件から 85 件に減った。[source: aoba-status-2026-12.md]", "月 120 件から 85 件に減った。", "no-source"),
        ("85 件に減った。[source: aoba-status-2026-12.md]", "85 件に減った。[source: missing.md]", "unknown-source"),
        ("月 120 件から 85 件", "月 120 件から 80 件", "number-not-in-source"),
        (
            "残り 2 種類の手順を見直している。[source: aoba-status-2026-12.md]",
            "残り 2 種類の手順を見直している。[source: aoba-status-2026-12.md]\n- 帳票の移行は完了した。",
            "done-no-source",
        ),
        (
            "残りの帳票を 2027-01-15 までに移す計画である。[source: aoba-status-2026-12.md]",
            "残りの帳票は 2027-01-15 に移行完了した。[source: plan.md]",
            "done-not-in-source",
        ),
        ("2027-01-15 までに移す", "2026-12-01 までに移す", "date-before-meeting"),
    ];
    for (from, to, rule) in cases {
        assert!(clean.contains(from), "{rule}: the example no longer has {from:?}");
        let doc = clean.replacen(from, to, 1);
        let (code, rules, all) = lint(&t, &doc, &[]);
        assert_eq!(code, Some(1), "{rule}: {all}");
        assert!(rules.iter().any(|r| r == rule), "{rule} not found in {rules:?}: {all}");
        // Nothing else is found.
        assert_eq!(rules, [*rule], "{rule}: {all}");
    }
    // Sections out of the kind's order, and the conclusion not first.
    let swapped = clean.replace("## 要旨", "## X").replace("## できていること", "## 要旨").replace("## X", "## できていること");
    let (_, rules, all) = lint(&t, &swapped, &[]);
    assert_eq!(rules, ["section-order", "summary-not-first"], "{all}");
    // A plan is not a done statement: 完了予定 needs no done source.
    let planned = clean.replace("移す計画である。", "移す。移行完了予定。");
    assert_eq!(lint(&t, &planned, &[]).1, Vec::<String>::new());
    // A quotation is not the writer's emphasis; a line marked unknown needs no source for its number.
    let quoted = clean.replace(
        "担当は【要確認】。[source: aoba-status-2026-12.md]",
        "担当は「至急」と書かれていた。[source: aoba-status-2026-12.md]\n- 確認の件数 7 件は【要確認】。",
    );
    assert_eq!(lint(&t, &quoted, &[]).1, Vec::<String>::new());
    // --meeting-date overrides the header's.
    let (_, rules, all) = lint(&t, &clean, &["--meeting-date", "2027-02-01"]);
    assert_eq!(rules, ["date-before-meeting"], "{all}");
}

#[test]
fn report_lint_refuses_bad_input_and_a_definition_not_shown_by_cpt() {
    let t = T::new();
    let doc = t.file("doc.md", &example_report());
    let style = t.shown("report-style.toml", |s| s);
    // The TOML file itself is not a definition cpt showed.
    let toml = kit_dir().join("examples/report-style.toml");
    assert!(error(program("report-lint.py", &[&doc, "--style", toml.to_str().unwrap()])).contains("cpt def show"));
    // A design is not a report style.
    let design = t.shown("design.toml", |s| s);
    error(program("report-lint.py", &[&doc, "--style", &design]));
    // No style, an unknown kind, a bad meeting date, a missing sources folder.
    error(program("report-lint.py", &[&doc]));
    error(program("report-lint.py", &[&doc, "--style", &style, "--kind", "memo"]));
    error(program("report-lint.py", &[&doc, "--style", &style, "--meeting-date", "12/20"]));
    error(program("report-lint.py", &[&doc, "--style", &style, "--sources", t.base.join("nowhere").to_str().unwrap()]));
    // A document that is not UTF-8.
    let bad = t.base.join("bad.md");
    fs::write(&bad, b"# \xff\xfe\n").unwrap();
    error(program("report-lint.py", &[bad.to_str().unwrap(), "--style", &style]));
    // Without a kind in the header the style's kinds are ambiguous: an error, never a guess.
    let unnamed = t.file("unnamed.md", &example_report().replace("- 種類：exec-update\n", ""));
    error(program("report-lint.py", &[&unnamed, "--style", &style]));
    let (code, v, all) = program("report-lint.py", &[&unnamed, "--style", &style, "--kind", "exec-update"]);
    assert_eq!((code, v["findings"][0]["rule"].as_str()), (Some(1), Some("header-missing")), "{all}");
}

fn assert_fetches_nothing(html: &str) {
    for bad in ["http://", "https://", "<link", "<script", "src=\"http", "href=", "@import", "url("] {
        assert!(!html.contains(bad), "the page has {bad:?}:\n{html}");
    }
}

/// The smallest file that reads as a PNG of `w`×`h` (its header).
fn png(w: u32, h: u32) -> Vec<u8> {
    let mut p = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    p.extend(w.to_be_bytes());
    p.extend(h.to_be_bytes());
    p.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    p
}

#[test]
fn render_report_writes_self_contained_html_with_the_design_and_ignores_loading_values() {
    let t = T::new();
    let doc = t.file("doc.md", &format!("{}\nSee [the plan](https://example.invalid/plan) ![chart](https://example.invalid/c.png)\n", example_report()));
    // Without a design: plain HTML, citations shown, the unknown counted.
    let plain = t.base.join("plain.html");
    let (code, v, all) = program("render-report.py", &[&doc, plain.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{all}");
    assert!(v["schema"] == "cpt.report-render/1" && v["design"].is_null() && v["unknowns"] == 1 && v["sources_shown"] == true, "{v}");
    let html = fs::read_to_string(&plain).unwrap();
    assert_eq!(v["sha256"].as_str(), Some(cpt::audit::sha256_hex(html.as_bytes()).as_str()));
    assert!(html.contains("<h1>青葉プロジェクト 進捗報告（12月）</h1>") && html.contains("<h2>要旨</h2>"), "{html}");
    assert!(html.contains("Content-Security-Policy") && html.contains("default-src 'none'"), "{html}");
    assert!(html.contains(r#"<span class="src">[source: aoba-status-2026-12.md]</span>"#) && html.contains(r#"<span class="tbc">【要確認】</span>"#), "{html}");
    assert!(html.contains("the plan") && html.contains("[image: chart]"), "{html}");
    assert_fetches_nothing(&html);
    // With the example design, plus a value that would load something and an unknown token.
    let design = t.shown("design.toml", |s| {
        s.replace("font_mono = \"Menlo, monospace\"", "font_mono = \"x; src: url(https://example.invalid/f.woff)\"\nshadow = \"none\"")
    });
    let styled = t.base.join("styled.html");
    let (code, v, all) = program("render-report.py", &[&doc, styled.to_str().unwrap(), "--design", &design, "--hide-sources"]);
    assert_eq!(code, Some(0), "{all}");
    assert!(v["design"] == "plain-green" && v["ignored_tokens"] == json!(["font_mono", "shadow"]) && v["sources_shown"] == false, "{v}");
    let html = fs::read_to_string(&styled).unwrap();
    assert!(
        html.contains("--accent: #2f6b4f;") && html.contains("--font-mono: monospace;") && html.contains("<footer>Example Co. 社内資料</footer>"),
        "{html}"
    );
    assert!(!html.contains("[source:") && !html.contains("img-src"), "{html}");
    assert_fetches_nothing(&html);
    // A pinned logo is embedded from --assets; one that does not match its pin is refused.
    let assets = t.base.join("assets");
    fs::create_dir_all(&assets).unwrap();
    fs::write(assets.join("logo.png"), png(40, 20)).unwrap();
    let sha = cpt::audit::sha256_hex(&png(40, 20));
    let with_logo = |sha: &str| {
        let sha = sha.to_owned();
        t.shown("design.toml", move |s| format!("{s}\n[logo]\npath = \"logo.png\"\nsha256 = \"{sha}\"\nalt = \"Example Co.\"\n"))
    };
    let out = t.base.join("logo.html");
    let (code, v, all) = program("render-report.py", &[&doc, out.to_str().unwrap(), "--design", &with_logo(&sha), "--assets", assets.to_str().unwrap()]);
    assert_eq!((code, v["logo_sha256"].as_str()), (Some(0), Some(sha.as_str())), "{all}");
    let html = fs::read_to_string(&out).unwrap();
    assert!(html.contains("img-src data:") && html.contains(r#"alt="Example Co." src="data:image/png;base64,"#), "{html}");
    assert_fetches_nothing(&html);
    error(program("render-report.py", &[&doc, out.to_str().unwrap(), "--design", &with_logo(&"0".repeat(64)), "--assets", assets.to_str().unwrap()]));
    error(program("render-report.py", &[&doc, out.to_str().unwrap(), "--design", &with_logo(&sha)]));
    // The design's TOML file itself is refused.
    let toml = kit_dir().join("examples/design.toml");
    error(program("render-report.py", &[&doc, out.to_str().unwrap(), "--design", toml.to_str().unwrap()]));
}

#[test]
fn report_share_compares_counts_before_rounding() {
    let t = T::new();
    for (part, total, percent) in [(29, 37, 78.4), (1, 16, 6.3), (0, 5, 0.0), (3, 3, 100.0)] {
        let source = json!({"part":part,"total":total}).to_string();
        let path = t.file("verified.json", &source);
        let extracted = t.file("extracted.json", &format!(r#"{{"total":{total},"part":{part}}}"#));
        let (code, result, _) = program("report-share.py", &[&path, &extracted]);
        assert_eq!(code, Some(0));
        assert_eq!(result["percent"], percent);
        schema::validate(&kit_dir().join("schemas/cpt.report-share-1.schema.json"), &result);
        assert_eq!(result["source_sha256"], cpt::audit::sha256_hex(source.as_bytes()));
    }
    let reference = t.file("reference.json", r#"{"part":1,"total":2}"#);
    let mismatch = t.file("other.json", r#"{"part":2,"total":2}"#);
    assert!(error(program("report-share.py", &[&reference, &mismatch])).contains("differ"));
    for bad in [
        r#"{"part":-1,"total":2}"#,
        r#"{"part":1.0,"total":2}"#,
        r#"{"part":1,"total":9007199254740992}"#,
        r#"{"part":true,"total":2}"#,
        r#"{"part":1,"total":2,"percent":50}"#,
        r#"{"part":0,"part":1,"total":2}"#,
        r#"{"part":0,"total":0}"#,
        r#"{"part":3,"total":2}"#,
        &" ".repeat(1025),
    ] {
        let path = t.file("bad.json", bad);
        error(program("report-share.py", &[&reference, &path]));
        error(program("report-share.py", &[&path, &reference]));
    }
}

#[test]
fn report_share_must_be_cited_to_support_a_derived_number() {
    let t = T::new();
    let sources = PathBuf::from(t.sources());
    let verified = sources.join("reviewed.json");
    fs::write(&verified, r#"{"part":29,"total":37}"#).unwrap();
    let extracted = t.file("extracted.json", r#"{"total":37,"part":29}"#);
    let (code, result, _) = program("report-share.py", &[verified.to_str().unwrap(), &extracted]);
    assert_eq!(code, Some(0));
    fs::write(sources.join("share.json"), result.to_string()).unwrap();
    let doc = example_report().replace("## 課題と対応", "- 満足度は 78.4% だった。[source: reviewed.json]\n\n## 課題と対応");
    assert_eq!(lint(&t, &doc, &[]).1, ["number-not-in-source"]);
    let cited = doc.replace("[source: reviewed.json]", "[source: reviewed.json] [source: share.json]");
    let (code, _, output) = lint(&t, &cited, &[]);
    assert_eq!(code, Some(0), "{output}");
}
