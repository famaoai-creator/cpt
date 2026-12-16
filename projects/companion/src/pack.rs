//! Character pack manifest loader, verifier, TOCTOU-free asset reader, and starter 2D SVG pack generator.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const PACK_SCHEMA: &str = "cpt.companion-pack/1";
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
pub const MAX_ASSET_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_MODEL_ASSET_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_ASSETS: usize = 32;

const ALLOWED_ASSET_KEYS: &[&str] = &["neutral", "joy", "thinking", "listening", "alert", "blink", "mouth_open", "model", "reference"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CharacterKind {
    #[serde(rename = "animal")]
    Animal,
    #[serde(rename = "stylized-2d")]
    Stylized2d,
    #[serde(rename = "vrm-3d")]
    Vrm3d,
    #[serde(rename = "human-copy")]
    HumanCopy,
}

impl CharacterKind {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "animal" => Ok(Self::Animal),
            "stylized-2d" => Ok(Self::Stylized2d),
            "vrm-3d" => Ok(Self::Vrm3d),
            "human-copy" => Ok(Self::HumanCopy),
            _ => Err(format!("unknown character kind {s:?}: expected animal, stylized-2d, vrm-3d, or human-copy")),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Animal => "animal",
            Self::Stylized2d => "stylized-2d",
            Self::Vrm3d => "vrm-3d",
            Self::HumanCopy => "human-copy",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RendererKind {
    #[serde(rename = "sprite-2d")]
    Sprite2d,
    #[serde(rename = "vrm-3d")]
    Vrm3d,
    #[serde(rename = "video-worker")]
    VideoWorker,
}

impl RendererKind {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "sprite-2d" => Ok(Self::Sprite2d),
            "vrm-3d" => Ok(Self::Vrm3d),
            "video-worker" => Ok(Self::VideoWorker),
            _ => Err(format!("unknown renderer {s:?}: expected sprite-2d, vrm-3d, or video-worker")),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Sprite2d => "sprite-2d",
            Self::Vrm3d => "vrm-3d",
            Self::VideoWorker => "video-worker",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouthMode {
    Auto,
    Frames,
    Overlay,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MouthAnchor {
    pub x: f64,
    pub y: f64,
    pub width: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalizedText {
    pub ja: String,
    pub en: String,
}

impl LocalizedText {
    pub fn for_locale(&self, is_en: bool) -> &str {
        if is_en {
            &self.en
        } else {
            &self.ja
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disclosure {
    pub ai_proxy: bool,
    pub badge_text: LocalizedText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetRef {
    pub path: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceHint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CharacterPack {
    pub schema: String,
    pub id: String,
    pub kind: CharacterKind,
    pub renderer: RendererKind,
    pub display_name: LocalizedText,
    pub disclosure: Disclosure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mouth_mode: Option<MouthMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mouth_anchor: Option<MouthAnchor>,
    pub assets: BTreeMap<String, AssetRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<VoiceHint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation_recipe: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterSummary {
    pub id: String,
    pub kind: CharacterKind,
    pub renderer: RendererKind,
    pub display_name_ja: String,
    pub display_name_en: String,
    pub badge_ja: String,
    pub badge_en: String,
    pub ai_proxy: bool,
}

impl CharacterSummary {
    pub fn default_builtin() -> Self {
        Self::builtin(StarterPreset::Fox)
    }

    pub fn builtin(preset: StarterPreset) -> Self {
        match preset {
            StarterPreset::Fox => Self {
                id: "cpt-fox".into(),
                kind: CharacterKind::Animal,
                renderer: RendererKind::Sprite2d,
                display_name_ja: "コハク (きつねガイド)".into(),
                display_name_en: "Kohaku (Fox Guide)".into(),
                badge_ja: "AI ガイド".into(),
                badge_en: "AI Guide".into(),
                ai_proxy: true,
            },
            StarterPreset::Owl => Self {
                id: "cpt-owl".into(),
                kind: CharacterKind::Animal,
                renderer: RendererKind::Sprite2d,
                display_name_ja: "フクロウ先生".into(),
                display_name_en: "Professor Owl".into(),
                badge_ja: "AI ガイド".into(),
                badge_en: "AI Guide".into(),
                ai_proxy: true,
            },
            StarterPreset::Guide => Self {
                id: "cpt-guide".into(),
                kind: CharacterKind::Stylized2d,
                renderer: RendererKind::Sprite2d,
                display_name_ja: "ハル (擬人化ガイド)".into(),
                display_name_en: "Haru (Anthropomorphic Guide)".into(),
                badge_ja: "AI ガイド".into(),
                badge_en: "AI Guide".into(),
                ai_proxy: true,
            },
        }
    }

    pub fn from_pack(pack: &CharacterPack) -> Self {
        Self {
            id: pack.id.clone(),
            kind: pack.kind,
            renderer: pack.renderer,
            display_name_ja: pack.display_name.ja.clone(),
            display_name_en: pack.display_name.en.clone(),
            badge_ja: pack.disclosure.badge_text.ja.clone(),
            badge_en: pack.disclosure.badge_text.en.clone(),
            ai_proxy: pack.disclosure.ai_proxy,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterPreset {
    Fox,
    Owl,
    Guide,
}

impl StarterPreset {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "fox" => Ok(Self::Fox),
            "owl" => Ok(Self::Owl),
            "guide" => Ok(Self::Guide),
            _ => Err(format!("unknown starter preset {s:?}: expected fox, owl, or guide")),
        }
    }

    pub fn default_id(self) -> &'static str {
        match self {
            Self::Fox => "cpt-fox",
            Self::Owl => "cpt-owl",
            Self::Guide => "cpt-guide",
        }
    }
}

fn validate_line(field: &str, text: &str, max_chars: usize) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || !cpt_client::name::line_ok(text, max_chars) {
        return Err(format!("{field}: must be non-empty, <= {max_chars} chars, and contain no control characters"));
    }
    Ok(())
}

fn has_inline_event_handler(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        let prev_ok = i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'/';
        if prev_ok && bytes[i] == b'o' && bytes[i + 1] == b'n' && bytes[i + 2].is_ascii_lowercase() {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_lowercase() {
                j += 1;
            }
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'=' {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Reject active SVG content (scripts, foreignObject, inline event handlers, external URLs).
pub fn validate_svg_safety(bytes: &[u8], path: &Path) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|_| format!("{}: SVG must be valid UTF-8", path.display()))?;
    let lower = text.to_ascii_lowercase();
    for forbidden in ["<script", "</script", "<foreignobject", "javascript:", "data:text/html"] {
        if lower.contains(forbidden) {
            return Err(format!("{}: forbidden SVG construct {forbidden:?}", path.display()));
        }
    }
    if has_inline_event_handler(&lower) {
        return Err(format!("{}: inline SVG event handlers (on*=) are forbidden", path.display()));
    }
    let scrubbed = lower.replace("http://www.w3.org/2000/svg", "").replace("http://www.w3.org/1999/xlink", "");
    if scrubbed.contains("http://") || scrubbed.contains("https://") {
        return Err(format!("{}: external http(s) references inside SVG are forbidden", path.display()));
    }
    Ok(())
}

fn is_svg_asset(resolved: &Path, asset: &AssetRef) -> bool {
    resolved.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) || asset.mime.as_deref() == Some("image/svg+xml")
}

fn asset_size_limit(rel: &str, mime: Option<&str>) -> u64 {
    let lower = rel.to_ascii_lowercase();
    if lower.ends_with(".vrm") || lower.ends_with(".glb") || mime == Some("model/gltf-binary") {
        MAX_MODEL_ASSET_BYTES
    } else {
        MAX_ASSET_BYTES
    }
}

fn validate_relative_asset_path(pack_root: &Path, rel: &str, max_bytes: u64) -> Result<PathBuf, String> {
    if rel.is_empty() || rel.len() > 256 || rel.contains('\\') || !cpt_client::name::line_ok(rel, 256) {
        return Err(format!("asset path {rel:?}: invalid relative path"));
    }
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return Err(format!("asset path {rel:?}: absolute paths are forbidden"));
    }
    let mut cur = pack_root.to_path_buf();
    let pack_meta = fs::symlink_metadata(pack_root).map_err(|e| format!("{}: {e}", pack_root.display()))?;
    if pack_meta.file_type().is_symlink() {
        return Err(format!("pack root {}: symlinks are not allowed", pack_root.display()));
    }
    for comp in rel_path.components() {
        match comp {
            Component::Normal(part) => {
                cur.push(part);
                let meta = fs::symlink_metadata(&cur).map_err(|e| format!("asset {}: {e}", cur.display()))?;
                if meta.file_type().is_symlink() {
                    return Err(format!("asset {}: symlinks are not allowed", cur.display()));
                }
            }
            _ => return Err(format!("asset path {rel:?}: traversal or special component is forbidden")),
        }
    }
    let meta = fs::symlink_metadata(&cur).map_err(|e| format!("asset {}: {e}", cur.display()))?;
    if !meta.is_file() {
        return Err(format!("asset {}: must be a regular file", cur.display()));
    }
    if meta.len() > max_bytes {
        return Err(format!("asset {}: {} bytes exceeds {max_bytes} byte limit", cur.display(), meta.len()));
    }
    let canon_root = fs::canonicalize(pack_root).map_err(|e| format!("{}: {e}", pack_root.display()))?;
    let canon_file = fs::canonicalize(&cur).map_err(|e| format!("{}: {e}", cur.display()))?;
    if !canon_file.starts_with(&canon_root) {
        return Err(format!("asset {}: escapes pack directory", cur.display()));
    }
    Ok(cur)
}

/// Read an asset once and verify path safety, SVG safety, and SHA-256 digest (TOCTOU-free).
pub fn read_verified_asset(pack_root: &Path, asset: &AssetRef) -> Result<Vec<u8>, String> {
    if !cpt_client::is_sha256(&asset.sha256) {
        return Err(format!("asset {:?}: sha256 must be 64 lowercase hex chars", asset.path));
    }
    let limit = asset_size_limit(&asset.path, asset.mime.as_deref());
    let resolved = validate_relative_asset_path(pack_root, &asset.path, limit)?;
    let bytes = cpt_client::files::read_file_at_most(&resolved, limit).map_err(|e| format!("{}: {e}", resolved.display()))?;
    let actual = cpt_client::sha256_hex(&bytes);
    if actual != asset.sha256 {
        return Err(format!("{}: sha256 mismatch (expected {}, got {actual})", resolved.display(), asset.sha256));
    }
    if is_svg_asset(&resolved, asset) {
        validate_svg_safety(&bytes, &resolved)?;
    }
    Ok(bytes)
}

fn parse_and_validate_manifest(path: &Path) -> Result<(PathBuf, PathBuf, CharacterPack), String> {
    let manifest_path = if path.is_dir() { path.join("pack.json") } else { path.to_path_buf() };
    let pack_root = manifest_path.parent().ok_or_else(|| format!("{}: missing parent directory", manifest_path.display()))?.to_path_buf();

    let meta = fs::symlink_metadata(&manifest_path).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("{}: manifest must be a regular non-symlink file", manifest_path.display()));
    }

    let raw = cpt_client::files::read_text_at_most(&manifest_path, MAX_MANIFEST_BYTES).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let pack: CharacterPack = serde_json::from_str(&raw).map_err(|e| format!("{}: invalid JSON: {e}", manifest_path.display()))?;

    if pack.schema != PACK_SCHEMA {
        return Err(format!("{}: schema {:?} is not {PACK_SCHEMA}", manifest_path.display(), pack.schema));
    }
    cpt_client::name::check("pack id", &pack.id)?;
    validate_line("display_name.ja", &pack.display_name.ja, 80)?;
    validate_line("display_name.en", &pack.display_name.en, 80)?;

    if !pack.disclosure.ai_proxy {
        return Err(format!("{}: disclosure.ai_proxy must be true", manifest_path.display()));
    }
    validate_line("disclosure.badge_text.ja", &pack.disclosure.badge_text.ja, 80)?;
    validate_line("disclosure.badge_text.en", &pack.disclosure.badge_text.en, 80)?;
    if pack.kind == CharacterKind::HumanCopy {
        let consent = pack.disclosure.consent_ref.as_deref().unwrap_or("");
        validate_line("disclosure.consent_ref (required for human-copy)", consent, 128)?;
    } else if let Some(consent) = &pack.disclosure.consent_ref {
        validate_line("disclosure.consent_ref", consent, 128)?;
    }

    if let Some(anchor) = &pack.mouth_anchor {
        if !(0.0..=1.0).contains(&anchor.x) || !(0.0..=1.0).contains(&anchor.y) || !(0.02..=1.0).contains(&anchor.width) {
            return Err(format!("{}: mouth_anchor values out of range (x/y in 0..=1, width in 0.02..=1)", manifest_path.display()));
        }
    }

    if pack.assets.is_empty() || pack.assets.len() > MAX_ASSETS {
        return Err(format!("{}: assets must contain 1..={MAX_ASSETS} entries", manifest_path.display()));
    }
    match pack.renderer {
        RendererKind::Sprite2d if !pack.assets.contains_key("neutral") => {
            return Err(format!("{}: sprite-2d renderer requires a 'neutral' asset", manifest_path.display()));
        }
        RendererKind::Vrm3d if !pack.assets.contains_key("model") => {
            return Err(format!("{}: vrm-3d renderer requires a 'model' asset", manifest_path.display()));
        }
        RendererKind::VideoWorker if !pack.assets.contains_key("reference") && !pack.assets.contains_key("neutral") => {
            return Err(format!("{}: video-worker renderer requires a 'reference' or 'neutral' asset", manifest_path.display()));
        }
        _ => {}
    }
    for key in pack.assets.keys() {
        if !ALLOWED_ASSET_KEYS.contains(&key.as_str()) {
            return Err(format!("{}: unsupported asset key {key:?}", manifest_path.display()));
        }
    }

    Ok((pack_root, manifest_path, pack))
}

/// Load and strictly verify a `cpt.companion-pack/1` directory or `pack.json`.
pub fn load_and_verify(path: &Path) -> Result<CharacterPack, String> {
    let (pack_root, manifest_path, pack) = parse_and_validate_manifest(path)?;
    for (key, asset) in &pack.assets {
        read_verified_asset(&pack_root, asset).map_err(|e| format!("{}: asset {key:?}: {e}", manifest_path.display()))?;
    }
    Ok(pack)
}

/// Recompute SHA-256 digests for all assets in a pack (e.g. after swapping images via
/// `cpt generate`), validate SVG safety and pack metadata, and atomically update `pack.json`.
pub fn rehash_pack(path: &Path) -> Result<CharacterPack, String> {
    let (pack_root, manifest_path, mut pack) = parse_and_validate_manifest(path)?;
    for (key, asset) in &mut pack.assets {
        let limit = asset_size_limit(&asset.path, asset.mime.as_deref());
        let resolved = validate_relative_asset_path(&pack_root, &asset.path, limit).map_err(|e| format!("{}: asset {key:?}: {e}", manifest_path.display()))?;
        let bytes = cpt_client::files::read_file_at_most(&resolved, limit).map_err(|e| format!("{}: {e}", resolved.display()))?;
        if is_svg_asset(&resolved, asset) {
            validate_svg_safety(&bytes, &resolved)?;
        }
        asset.sha256 = cpt_client::sha256_hex(&bytes);
    }
    let json_text = serde_json::to_string_pretty(&pack).map_err(|e| format!("serialize pack: {e}"))?;
    cpt_client::files::replace(&manifest_path, json_text.as_bytes()).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    load_and_verify(&manifest_path)
}

fn starter_svg(preset: StarterPreset, expr: &str) -> String {
    let (bg, fur, ear_inner, accent, cheek) = match preset {
        StarterPreset::Fox => ("#fef3e7", "#e8772e", "#fbd4b4", "#2f6fed", "#f4978e"),
        StarterPreset::Owl => ("#eef4fb", "#5b6f8e", "#cbd8ea", "#5fb3a1", "#9ec5d6"),
        StarterPreset::Guide => ("#edf7f5", "#3b4252", "#fde4d4", "#12805c", "#f4a59d"),
    };

    // `mouth_open` is a transparent-background lower-muzzle/mouth overlay so alpha blending
    // over `neutral` / `joy` / `thinking` / `listening` never ghosts eyes or ears.
    if expr == "mouth_open" {
        let muzzle = match preset {
            StarterPreset::Fox => r##"<path d="M98 148 Q128 190 158 148 Q144 176 128 176 Q112 176 98 148 Z" fill="#fff8f0"/>"##,
            StarterPreset::Owl => r##"<ellipse cx="128" cy="160" rx="28" ry="18" fill="#cbd8ea"/>"##,
            StarterPreset::Guide => r##"<ellipse cx="128" cy="160" rx="26" ry="15" fill="#fde4d4"/>"##,
        };
        return format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">{muzzle}<ellipse cx="128" cy="160" rx="15" ry="12" fill="#7a1c24" stroke="#1f2430" stroke-width="4"/><ellipse cx="128" cy="166" rx="8.5" ry="4.5" fill="#e06c75"/></svg>"##
        );
    }

    let (eye_left, eye_right, brow, mouth, halo) = match expr {
        "joy" => (
            r##"<path d="M84 114 Q96 100 108 114" fill="none" stroke="#1f2430" stroke-width="5" stroke-linecap="round"/>"##,
            r##"<path d="M148 114 Q160 100 172 114" fill="none" stroke="#1f2430" stroke-width="5" stroke-linecap="round"/>"##,
            r##"<path d="M84 94 Q96 88 108 94 M148 94 Q160 88 172 94" fill="none" stroke="#1f2430" stroke-width="3.5" stroke-linecap="round"/>"##,
            r##"<path d="M110 154 Q128 172 146 154" fill="#d95b5b" stroke="#1f2430" stroke-width="4" stroke-linecap="round"/>"##,
            "",
        ),
        "thinking" => (
            r##"<circle cx="96" cy="110" r="7" fill="#1f2430"/><circle cx="98" cy="108" r="2.2" fill="#fff"/>"##,
            r##"<path d="M148 112 L170 112" stroke="#1f2430" stroke-width="5" stroke-linecap="round"/>"##,
            r##"<path d="M82 95 L108 98 M146 92 L172 86" fill="none" stroke="#1f2430" stroke-width="4" stroke-linecap="round"/>"##,
            r##"<path d="M116 158 Q128 154 142 158" fill="none" stroke="#1f2430" stroke-width="4" stroke-linecap="round"/>"##,
            "",
        ),
        "listening" => (
            r##"<circle cx="96" cy="112" r="8" fill="#1f2430"/><circle cx="99" cy="109" r="3" fill="#fff"/>"##,
            r##"<circle cx="160" cy="112" r="8" fill="#1f2430"/><circle cx="163" cy="109" r="3" fill="#fff"/>"##,
            r##"<path d="M82 93 Q96 84 110 93 M146 93 Q160 84 174 93" fill="none" stroke="#1f2430" stroke-width="4" stroke-linecap="round"/>"##,
            r##"<ellipse cx="128" cy="158" rx="6" ry="5" fill="#1f2430"/>"##,
            "",
        ),
        "alert" => (
            r##"<circle cx="96" cy="112" r="7" fill="#1f2430"/><circle cx="98" cy="110" r="2" fill="#fff"/>"##,
            r##"<circle cx="160" cy="112" r="7" fill="#1f2430"/><circle cx="162" cy="110" r="2" fill="#fff"/>"##,
            r##"<path d="M82 92 L110 100 M174 92 L146 100" fill="none" stroke="#b42318" stroke-width="5" stroke-linecap="round"/>"##,
            r##"<path d="M112 162 Q128 150 144 162" fill="none" stroke="#b42318" stroke-width="4.5" stroke-linecap="round"/>"##,
            r##"<rect x="6" y="6" width="244" height="244" rx="36" fill="none" stroke="#d92d20" stroke-width="6" stroke-dasharray="12 8"/>"##,
        ),
        "blink" => (
            r##"<path d="M84 114 L108 114" stroke="#1f2430" stroke-width="5" stroke-linecap="round"/>"##,
            r##"<path d="M148 114 L172 114" stroke="#1f2430" stroke-width="5" stroke-linecap="round"/>"##,
            "",
            r##"<path d="M114 156 Q128 164 142 156" fill="none" stroke="#1f2430" stroke-width="4" stroke-linecap="round"/>"##,
            "",
        ),
        _ => (
            r##"<circle cx="96" cy="112" r="7" fill="#1f2430"/><circle cx="98" cy="110" r="2.5" fill="#fff"/>"##,
            r##"<circle cx="160" cy="112" r="7" fill="#1f2430"/><circle cx="162" cy="110" r="2.5" fill="#fff"/>"##,
            r##"<path d="M84 96 Q96 92 108 96 M148 96 Q160 92 172 96" fill="none" stroke="#1f2430" stroke-width="3" stroke-linecap="round"/>"##,
            r##"<path d="M114 156 Q128 164 142 156" fill="none" stroke="#1f2430" stroke-width="4" stroke-linecap="round"/>"##,
            "",
        ),
    };

    let head = match preset {
        StarterPreset::Fox => format!(
            r##"<path d="M90 190 Q128 214 166 190 L176 226 Q128 236 80 226 Z" fill="{accent}" opacity="0.88"/><polygon points="54,96 70,34 108,76" fill="{fur}"/><polygon points="62,88 73,48 98,76" fill="{ear_inner}"/><polygon points="202,96 186,34 148,76" fill="{fur}"/><polygon points="194,88 183,48 158,76" fill="{ear_inner}"/><ellipse cx="128" cy="130" rx="76" ry="66" fill="{fur}"/><path d="M64 142 Q128 196 192 142 Q162 190 128 190 Q94 190 64 142 Z" fill="#fff8f0"/><ellipse cx="78" cy="136" rx="11" ry="6.5" fill="{cheek}" opacity="0.45"/><ellipse cx="178" cy="136" rx="11" ry="6.5" fill="{cheek}" opacity="0.45"/><ellipse cx="128" cy="138" rx="9" ry="6" fill="#1f2430"/>"##
        ),
        StarterPreset::Owl => format!(
            r##"<path d="M90 190 Q128 214 166 190 L176 226 Q128 236 80 226 Z" fill="{accent}" opacity="0.88"/><polygon points="62,86 76,42 104,70" fill="{fur}"/><polygon points="194,86 180,42 152,70" fill="{fur}"/><ellipse cx="128" cy="130" rx="74" ry="68" fill="{fur}"/><circle cx="96" cy="114" r="26" fill="#f7fafc"/><circle cx="160" cy="114" r="26" fill="#f7fafc"/><ellipse cx="128" cy="158" rx="34" ry="26" fill="{ear_inner}"/><ellipse cx="76" cy="142" rx="10" ry="6" fill="{cheek}" opacity="0.45"/><ellipse cx="180" cy="142" rx="10" ry="6" fill="{cheek}" opacity="0.45"/><polygon points="122,126 134,126 128,140" fill="#e5a93c"/>"##
        ),
        StarterPreset::Guide => format!(
            r##"<path d="M72 228 C78 190 98 182 128 182 C158 182 178 190 184 228 Z" fill="{accent}"/><path d="M112 184 L128 202 L144 184 Z" fill="#ffffff"/><ellipse cx="128" cy="96" rx="64" ry="60" fill="{fur}"/><circle cx="72" cy="126" r="11" fill="{ear_inner}"/><circle cx="184" cy="126" r="11" fill="{ear_inner}"/><ellipse cx="128" cy="124" rx="54" ry="58" fill="{ear_inner}"/><path d="M72 114 C76 62 180 62 184 114 C166 86 142 94 128 76 C112 94 90 88 72 114 Z" fill="{fur}"/><ellipse cx="86" cy="134" rx="9" ry="5" fill="{cheek}" opacity="0.45"/><ellipse cx="170" cy="134" rx="9" ry="5" fill="{cheek}" opacity="0.45"/><path d="M124 134 Q128 139 132 134" fill="none" stroke="#c98d73" stroke-width="2.5" stroke-linecap="round"/>"##
        ),
    };

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256"><rect width="256" height="256" rx="40" fill="{bg}"/>{halo}{head}{brow}{eye_left}{eye_right}{mouth}<rect x="166" y="216" width="74" height="24" rx="12" fill="{accent}"/><text x="203" y="232" text-anchor="middle" font-family="sans-serif" font-size="11" font-weight="700" fill="#ffffff">AI</text></svg>"##
    )
}

pub const STARTER_ASSET_KEYS: &[&str] = &["neutral", "joy", "thinking", "listening", "alert", "blink", "mouth_open"];

/// Return a built-in starter SVG string for in-memory serving when no `--pack` directory is provided.
pub fn builtin_asset_svg(preset: StarterPreset, key: &str) -> Option<String> {
    STARTER_ASSET_KEYS.contains(&key).then(|| starter_svg(preset, key))
}

/// Generate a self-contained starter 2D animal/character pack with SHA-256 pinned SVGs
/// and a `generate-prompts.json` recipe for replacing sprites with `cpt generate`.
pub fn init_starter_pack(dir: &Path, preset: StarterPreset, id: &str, kind: CharacterKind) -> Result<CharacterPack, String> {
    cpt_client::name::check("pack id", id)?;
    if kind == CharacterKind::HumanCopy {
        return Err("starter SVG packs cannot use kind 'human-copy'; supply real assets with consent_ref".into());
    }
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;

    let mut assets = BTreeMap::new();
    for &key in STARTER_ASSET_KEYS {
        let file_name = format!("{key}.svg");
        let file_path = dir.join(&file_name);
        let svg = starter_svg(preset, key);
        cpt_client::files::replace(&file_path, svg.as_bytes()).map_err(|e| format!("{}: {e}", file_path.display()))?;
        let digest = cpt_client::sha256_file(&file_path)?;
        assets.insert(key.to_owned(), AssetRef { path: file_name, sha256: digest, mime: Some("image/svg+xml".into()) });
    }

    let (display_name, style_prompt) = match preset {
        StarterPreset::Fox => (
            LocalizedText { ja: "コハク (きつねガイド)".into(), en: "Kohaku (Fox Guide)".into() },
            "friendly stylized 2D fox companion bust portrait, clean vector lines, warm amber fur, soft cream background, centered face",
        ),
        StarterPreset::Owl => (
            LocalizedText { ja: "フクロウ先生".into(), en: "Professor Owl".into() },
            "friendly stylized 2D owl companion bust portrait, clean vector lines, slate blue feathers, soft sky background, centered face",
        ),
        StarterPreset::Guide => (
            LocalizedText { ja: "ハル (擬人化ガイド)".into(), en: "Haru (Anthropomorphic Guide)".into() },
            "friendly stylized 2D anime guide bust portrait, emerald cardigan, warm smile, clean vector lines, soft mint background, centered face",
        ),
    };

    let generation_recipe = json!({
        "style_prompt": style_prompt,
        "expressions": {
            "neutral": "calm attentive expression, mouth gently closed",
            "joy": "happy smiling expression, bright eyes",
            "thinking": "thoughtful expression, eyes slightly upward",
            "listening": "attentive listening expression, ears perked",
            "alert": "concerned focused expression, warning posture",
            "blink": "calm expression with eyes closed",
            "mouth_open": "same calm pose with mouth clearly open for lip-sync blending"
        }
    });

    let pack = CharacterPack {
        schema: PACK_SCHEMA.into(),
        id: id.to_owned(),
        kind,
        renderer: RendererKind::Sprite2d,
        display_name,
        disclosure: Disclosure { ai_proxy: true, badge_text: LocalizedText { ja: "AI ガイド".into(), en: "AI Guide".into() }, consent_ref: None },
        mouth_mode: Some(MouthMode::Frames),
        mouth_anchor: Some(MouthAnchor { x: 0.5, y: 0.62, width: 0.20 }),
        assets,
        voice: Some(VoiceHint { provider: Some("local".into()), voice_id: None, locale: Some("ja".into()) }),
        generation_recipe: Some(generation_recipe.clone()),
    };

    let pack_json = serde_json::to_string_pretty(&pack).map_err(|e| format!("serialize pack: {e}"))?;
    let manifest_path = dir.join("pack.json");
    cpt_client::files::replace(&manifest_path, pack_json.as_bytes()).map_err(|e| format!("{}: {e}", manifest_path.display()))?;

    let prompts_path = dir.join("generate-prompts.json");
    let prompts_doc = serde_json::to_string_pretty(&json!({
        "pack_id": id,
        "preset": match preset { StarterPreset::Fox => "fox", StarterPreset::Owl => "owl", StarterPreset::Guide => "guide" },
        "hint": "Use `cpt generate` with neutral.png as reference to produce matching expression frames, then run `cpt-companion rehash-pack`.",
        "recipe": generation_recipe
    }))
    .map_err(|e| format!("serialize prompts: {e}"))?;
    cpt_client::files::replace(&prompts_path, prompts_doc.as_bytes()).map_err(|e| format!("{}: {e}", prompts_path.display()))?;

    load_and_verify(&manifest_path)
}

pub struct CustomPackSpec<'a> {
    pub id: &'a str,
    pub kind: CharacterKind,
    pub renderer: Option<RendererKind>,
    pub image_path: Option<&'a Path>,
    pub vrm_path: Option<&'a Path>,
    pub consent_ref: Option<&'a str>,
    pub name_ja: Option<&'a str>,
    pub name_en: Option<&'a str>,
}

fn image_ext_and_mime(src: &Path) -> Result<(&'static str, &'static str), String> {
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => Ok(("png", "image/png")),
        "jpg" | "jpeg" => Ok(("jpg", "image/jpeg")),
        "webp" => Ok(("webp", "image/webp")),
        "svg" => Ok(("svg", "image/svg+xml")),
        _ => Err(format!("{}: unsupported image extension (expected .png, .jpg, .webp, or .svg)", src.display())),
    }
}

fn copy_verified_source_asset(src: &Path, dst: &Path, max_bytes: u64, is_svg: bool) -> Result<String, String> {
    let meta = fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("{}: source asset must be a regular non-symlink file", src.display()));
    }
    if meta.len() > max_bytes {
        return Err(format!("{}: {} bytes exceeds {max_bytes} byte limit", src.display(), meta.len()));
    }
    let bytes = cpt_client::files::read_file_at_most(src, max_bytes).map_err(|e| format!("{}: {e}", src.display()))?;
    if is_svg {
        validate_svg_safety(&bytes, src)?;
    }
    cpt_client::files::replace(dst, &bytes).map_err(|e| format!("{}: {e}", dst.display()))?;
    Ok(cpt_client::sha256_hex(&bytes))
}

/// Create a SHA-256 verified custom `cpt.companion-pack/1` from a portrait image
/// (required for `human-copy` with `consent_ref`) and/or a `.vrm` / `.glb` 3D model.
pub fn init_custom_pack(dir: &Path, spec: &CustomPackSpec<'_>) -> Result<CharacterPack, String> {
    cpt_client::name::check("pack id", spec.id)?;
    let default_ja = match spec.kind {
        CharacterKind::HumanCopy => format!("{} (AI 本人コピー)", spec.id),
        CharacterKind::Vrm3d => format!("{} (3D アバター)", spec.id),
        _ => spec.id.to_owned(),
    };
    let default_en = match spec.kind {
        CharacterKind::HumanCopy => format!("{} (AI Copy)", spec.id),
        CharacterKind::Vrm3d => format!("{} (3D Avatar)", spec.id),
        _ => spec.id.to_owned(),
    };
    let ja = spec.name_ja.unwrap_or(&default_ja);
    let en = spec.name_en.unwrap_or(&default_en);
    validate_line("name_ja", ja, 80)?;
    validate_line("name_en", en, 80)?;

    let consent_ref = match spec.consent_ref {
        Some(c) => {
            validate_line("consent_ref", c, 128)?;
            Some(c.to_owned())
        }
        None if spec.kind == CharacterKind::HumanCopy => {
            return Err("human-copy packs require --consent-ref <ref>".into());
        }
        None => None,
    };

    if spec.kind == CharacterKind::HumanCopy && spec.image_path.is_none() {
        return Err("human-copy packs require --image <portrait-path>".into());
    }
    let want_vrm = spec.vrm_path.is_some() || spec.renderer == Some(RendererKind::Vrm3d) || spec.kind == CharacterKind::Vrm3d;
    if want_vrm && spec.vrm_path.is_none() {
        return Err("vrm-3d packs require --vrm <model.vrm|model.glb>".into());
    }
    if spec.renderer == Some(RendererKind::VideoWorker) && spec.image_path.is_none() {
        return Err("video-worker packs require --image <portrait-path>".into());
    }
    if spec.image_path.is_none() && spec.vrm_path.is_none() {
        return Err("custom pack requires --image <path> and/or --vrm <path>".into());
    }

    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut assets = BTreeMap::new();

    if let Some(img_src) = spec.image_path {
        let (ext, mime) = image_ext_and_mime(img_src)?;
        let need_ref = spec.kind == CharacterKind::HumanCopy || spec.renderer == Some(RendererKind::VideoWorker);
        let file_name = if need_ref { format!("reference.{ext}") } else { format!("neutral.{ext}") };
        let dst = dir.join(&file_name);
        let digest = copy_verified_source_asset(img_src, &dst, MAX_ASSET_BYTES, ext == "svg")?;
        let asset_ref = AssetRef { path: file_name, sha256: digest, mime: Some(mime.into()) };
        if need_ref {
            assets.insert("reference".into(), asset_ref.clone());
        }
        assets.insert("neutral".into(), asset_ref);
    }

    let renderer = if let Some(vrm_src) = spec.vrm_path {
        let ext = vrm_src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if ext != "vrm" && ext != "glb" {
            return Err(format!("{}: expected .vrm or .glb 3D model", vrm_src.display()));
        }
        let file_name = format!("character.{ext}");
        let dst = dir.join(&file_name);
        let digest = copy_verified_source_asset(vrm_src, &dst, MAX_MODEL_ASSET_BYTES, false)?;
        assets.insert("model".into(), AssetRef { path: file_name, sha256: digest, mime: Some("model/gltf-binary".into()) });
        spec.renderer.unwrap_or(RendererKind::Vrm3d)
    } else {
        spec.renderer.unwrap_or(RendererKind::Sprite2d)
    };

    let badge_text = if spec.kind == CharacterKind::HumanCopy {
        LocalizedText { ja: "AI 本人コピー".into(), en: "AI Human Copy".into() }
    } else {
        LocalizedText { ja: "AI ガイド".into(), en: "AI Guide".into() }
    };

    let pack = CharacterPack {
        schema: PACK_SCHEMA.into(),
        id: spec.id.to_owned(),
        kind: spec.kind,
        renderer,
        display_name: LocalizedText { ja: ja.to_owned(), en: en.to_owned() },
        disclosure: Disclosure { ai_proxy: true, badge_text, consent_ref },
        mouth_mode: Some(MouthMode::Overlay),
        mouth_anchor: Some(MouthAnchor { x: 0.5, y: 0.65, width: 0.18 }),
        assets,
        voice: Some(VoiceHint { provider: Some("local".into()), voice_id: None, locale: Some("ja".into()) }),
        generation_recipe: None,
    };

    let pack_json = serde_json::to_string_pretty(&pack).map_err(|e| format!("serialize pack: {e}"))?;
    let manifest_path = dir.join("pack.json");
    cpt_client::files::replace(&manifest_path, pack_json.as_bytes()).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    load_and_verify(&manifest_path)
}

/// Resolve the preferred `CharacterSummary` for a compartment from governed settings
/// (`compartments.<c>.pack` -> `default_pack` -> verified `packs_dir` -> built-in presets).
pub fn resolve_compartment_pack(
    compartment: &str,
    default_pack: Option<&str>,
    compartment_packs: &BTreeMap<String, String>,
    packs_dir: Option<&Path>,
) -> CharacterSummary {
    let target_id = compartment_packs.get(compartment).map(String::as_str).or(default_pack);
    if let Some(pid) = target_id {
        if let Some(dir) = packs_dir {
            if let Ok(meta) = fs::symlink_metadata(dir) {
                if !meta.file_type().is_symlink() && meta.is_dir() {
                    if let Ok(rd) = fs::read_dir(dir) {
                        let mut subdirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
                        subdirs.sort();
                        for sub in subdirs.into_iter().take(64) {
                            let Ok(m) = fs::symlink_metadata(&sub) else { continue };
                            if m.file_type().is_symlink() || !m.is_dir() || !sub.join("pack.json").is_file() {
                                continue;
                            }
                            if let Ok(pack) = load_and_verify(&sub) {
                                if pack.id == pid {
                                    return CharacterSummary::from_pack(&pack);
                                }
                            }
                        }
                    }
                }
            }
        }
        for preset in [StarterPreset::Fox, StarterPreset::Owl, StarterPreset::Guide] {
            let s = CharacterSummary::builtin(preset);
            if s.id == pid {
                return s;
            }
        }
    }
    CharacterSummary::default_builtin()
}
