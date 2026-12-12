/// A record in Kyberion's format whose probe is `program`.
pub fn record(id: &str, ecosystem: &str, program: &str, args: &[&str], platforms: &[&str]) -> String {
    serde_json::json!({
        "version": "1.0.0",
        "default_tool_id": id,
        "tools": [{
            "tool_id": id, "display_name": format!("{id} tool"), "ecosystem": ecosystem, "status": "active",
            "platforms": platforms, "supported_modes": ["trial", "approved_install", "installed", "pinned"],
            "trial_backend": { "kind": "system", "command": program, "args": args },
            "install_backend": if ecosystem == "python" {
                serde_json::json!({ "kind": "uv", "command": "uv", "args": ["pip", "install", id] })
            } else {
                serde_json::json!({ "kind": "brew", "command": "brew", "args": ["install", id] })
            },
            "install_backend_platform_overrides": if ecosystem == "python" { serde_json::json!({}) } else {
                serde_json::json!({ "win32": { "kind": "winget", "command": "winget", "args": ["install", id] } })
            },
            "managed_env_subpath": format!("tool-runtimes/{id}")
        }]
    })
    .to_string()
}
