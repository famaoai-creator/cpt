//! Bundled starting policies. External packs use the same base and cannot provide rules.
pub const DEFAULT: &str = "autonomous";
const BASE: &str = include_str!("../templates/autonomy/autonomous/autonomy.toml");
/// The bundled template with a policy of its own: no rules. Every other has [`BASE`]'s.
pub const BY_HAND: &str = "by-hand";
const NO_RULES: &str = include_str!("../templates/autonomy/by-hand/autonomy.toml");

pub type Pack = (&'static str, &'static str);
pub const BUNDLED: &[(&str, &str, &[Pack])] = &[
    ("autonomous", include_str!("../templates/autonomy/autonomous/template.toml"), &[]),
    (BY_HAND, include_str!("../templates/autonomy/by-hand/template.toml"), &[]),
    ("fsa", include_str!("../templates/autonomy/fsa/template.toml"), &[("fsa", include_str!("../templates/autonomy/fsa/fsa.toml"))]),
    ("nist", include_str!("../templates/autonomy/nist/template.toml"), &[("nist", include_str!("../templates/autonomy/nist/nist.toml"))]),
];

/// Only the host supplies validated names, owner and zone. Substitute the owner last
/// so literal placeholders in a person's name are preserved.
pub fn policy(name: &str, owner: &str, tz: &str, packs: &[&str]) -> String {
    let base = if name == BY_HAND { NO_RULES } else { BASE };
    let mut zone = format!("tz = \"{tz}\"");
    if !packs.is_empty() {
        let list = packs.iter().map(|n| format!("{n:?}")).collect::<Vec<_>>().join(", ");
        zone.push_str(&format!("\npacks = [{list}]"));
    }
    base.replace("\r\n", "\n").replace("tz = \"{tz}\"", &zone).replace("{owner}", owner)
}
