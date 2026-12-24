# API and local LLMs now get the skills

A session run by `cpt agent` (the `api` adapter: Anthropic or OpenAI compatible APIs, local servers) was told that skills were "not given", so a kit's role worked without its instructions. cpt now places the session's skills for it as for Claude Code and Codex, and `cpt agent` reads them at its start: whole up to 48 KiB together, and past that by name, description and the file to read.

If you use the `api` adapter as a WebAssembly module of your own build, rebuild it from `adapters/builtin-wasm` (`--features api`) and update its `adapter_sha256`: an older module still says that it takes no skills.

Such sessions use more input tokens than before. To give a role fewer skills, name them in `[role.<name>] skills` of the label. If the agent's folder already holds a `skills` folder that cpt did not make, the launch stops and says where to move it.
