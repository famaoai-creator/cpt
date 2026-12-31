#![forbid(unsafe_code)]
//! `cpt-box`: the read-only Box connector, an MCP server over stdio (see the crate's lib).
use cpt_box::{call, grant_of, tools, Client, Dir, Https, Transport};
use cpt_client::connector;

fn serve<T: Transport>(c: Result<Client<T>, String>) {
    connector::serve("cpt-box", env!("CARGO_PKG_VERSION"), tools(), |name, args| {
        let v = c.as_ref().map_err(Clone::clone).and_then(|c| call(c, name, args))?;
        let mut said = connector::text(v.to_string());
        said["structuredContent"] = v;
        Ok(said)
    });
}

fn main() {
    let folders = grant_of(&std::env::var("CPT_BOX_FOLDERS").unwrap_or_default());
    // The transport: Box's API (the default), or a folder of this machine that answers like
    // it (`dir:<absolute path>`, for tests and a dry run).
    match std::env::var("CPT_BOX_TRANSPORT").ok().as_deref().unwrap_or("https") {
        "https" => {
            let token = std::env::var("CPT_BOX_TOKEN").ok().filter(|t| !t.trim().is_empty());
            let c = token
                .ok_or_else(|| "no Box token (CPT_BOX_TOKEN, from the compartment's secret box: cpt secret set <compartment> box)".to_owned())
                .and_then(|t| folders.map(|f| Client { transport: Https::new(t), folders: f }));
            serve(c);
        }
        dir if dir.starts_with("dir:/") => serve(folders.map(|f| Client { transport: Dir::new(&dir[4..]), folders: f })),
        other => serve::<Dir>(Err(format!("CPT_BOX_TRANSPORT {other:?}: https, or dir:<absolute path>"))),
    }
}
