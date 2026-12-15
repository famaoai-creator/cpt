//! The JSON that `cpt read` actually prints: the core envelope validates, document and
//! payload agree on every route, and extracted-image metadata is part of the contract.
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Output;

#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn json_stdout(output: Output) -> Value {
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    serde_json::from_str(&stdout(&output)).unwrap()
}

fn validate_act(act: &Value) {
    schema::validate(&root().join("schemas/cpt.act-1.schema.json"), act);
}

fn assert_document_and_payload(result: &Value) {
    let document = result.get("document").expect("document metadata");
    let payload = result.get("payload").expect("document payload");
    assert_eq!(payload, document, "document and payload must be the same final value");
    schema::validate(&root().join("crates/cpt-document/schemas/cpt.document-read-1.schema.json"), payload);
}

fn fixture(name: &str) -> std::path::PathBuf {
    root().join("crates/cpt-document/tests/fixtures").join(name)
}

#[test]
fn local_read_output_validates_and_document_matches_payload() {
    let t = tree::Tree::new();
    t.label("b", "company-b", "");
    fs::copy(fixture("japanese-table.pdf"), t.root.join("b/report.pdf")).unwrap();
    let out = t.cpt("b").env("CPT_SESSION", "company-b").args(["read", "report.pdf"]).output().unwrap();
    let act = json_stdout(out);
    assert_eq!(act["schema"], "cpt.act/1");
    validate_act(&act);
    let result = &act["results"][0];
    assert_eq!(result["engine"], "document");
    assert_document_and_payload(result);
    assert_eq!(result["payload"]["format"], "pdf");
    assert!(result["text"].as_str().unwrap().contains("これは PDF の本文です。"));
}

#[test]
fn read_images_output_includes_validated_extracted_image_metadata() {
    let t = tree::Tree::new();
    t.label("b", "company-b", "");
    fs::copy(fixture("deck-image.pptx"), t.root.join("b/deck.pptx")).unwrap();
    let out = t.cpt("b").env("CPT_SESSION", "company-b").args(["read", "deck.pptx", "--images", "extracted"]).output().unwrap();
    let act = json_stdout(out);
    validate_act(&act);
    let result = &act["results"][0];
    assert_document_and_payload(result);
    let images = result["extracted_images"].as_array().expect("extracted_images is an array");
    assert_eq!(images.len(), 1);
    let image = &images[0];
    assert_eq!(image["format"], "png");
    assert_eq!(image["sha256"].as_str().unwrap().len(), 64);
    assert!(image["bytes"].as_u64().unwrap() > 1000);
    assert!(Path::new(image["path"].as_str().unwrap()).is_file(), "extracted image exists: {image}");
}

// OCR engines are tool processes in cpt's native unix box; Windows has no native box yet.
#[cfg(unix)]
#[test]
fn ocr_read_replaces_text_document_and_payload_with_the_recognized_result() {
    let t = tree::Tree::new();
    t.label("b", "company-b", "");
    fs::copy(fixture("deck-image.pptx"), t.root.join("b/deck.pptx")).unwrap();

    // Apple Vision is the first OCR engine on a Mac. A PATH without swiftc makes it
    // unavailable in this child only; the managed tesseract runtime is the fake local OCR.
    let registry = cpt::runtime::Registry::load(Some(&t.config), &t.state).unwrap();
    let tesseract = registry.get("tesseract").unwrap();
    tree::program(&registry.env_dir(tesseract).join("bin/tesseract"), "#!/bin/sh\nprintf 'OCR-recognized text\\n'\n");

    let out = t.cpt("b").env("CPT_SESSION", "company-b").env("PATH", "/bin").args(["read", "deck.pptx", "--ocr"]).output().unwrap();
    let act = json_stdout(out);
    validate_act(&act);
    let result = &act["results"][0];
    assert_document_and_payload(result);
    assert!(result["text"].as_str().unwrap().contains("OCR-recognized text"), "{}", result["text"]);
    let ocr = result["payload"]["ocr"].as_array().expect("OCR results in the document payload");
    assert!(ocr.iter().any(|o| o["text"].as_str().unwrap().contains("OCR-recognized text")), "{ocr:?}");
}

#[test]
#[cfg(unix)]
fn ocr_role_requires_permission_and_builtin_receives_selected_languages() {
    let t = tree::Tree::new();
    t.label("b", "company-b", "allow = []\n");
    fs::copy(fixture("deck-image.pptx"), t.root.join("b/deck.pptx")).unwrap();
    let registry = cpt::runtime::Registry::load(Some(&t.config), &t.state).unwrap();
    let dir = registry.env_dir(registry.get("tesseract").unwrap());
    tree::program(&dir.join("bin/tesseract"), "#!/bin/sh\necho languages-$4\n");
    let alt = t.base.join("custom-ocr");
    tree::program(&alt, "#!/bin/sh\necho alternative-ocr\n");
    let config = format!(
        r#"[alternate]
kind="engine"
verb="read"
exts=["png","jpg","jpeg"]
roles=["ocr"]
command=["{}", "{{in}}"]
"#,
        alt.display()
    );
    for opt in ["network=true", "hosts=['example.com']", "driver='builtin:example'"] {
        assert!(cpt::connect::Connections::parse(&format!("{config}{opt}\n")).is_err());
    }
    fs::write(t.config.join("connections.toml"), config).unwrap();
    let read = || {
        json_stdout(
            t.cpt("b")
                .env("CPT_SESSION", "company-b")
                .env("PATH", "/bin")
                .env("CPT_OCR_TESSERACT_LANGUAGES", "deu+eng")
                .args(["read", "deck.pptx", "--ocr"])
                .output()
                .unwrap(),
        )
    };
    let first = read();
    assert!(first["results"][0]["text"].as_str().unwrap().contains("languages-deu+eng"), "{first}");
    t.label("b", "company-b", "allow = [\"alternate\"]\n");
    let second = read();
    assert!(second["results"][0]["text"].as_str().unwrap().contains("alternative-ocr"), "{second}");
    assert_document_and_payload(&second["results"][0]);
}
