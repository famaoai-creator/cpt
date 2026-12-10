#![forbid(unsafe_code)]
//! A read-only Box client for cpt (`cpt-box`), spoken to as an MCP connector.
//!
//! * **Only reads.** The [`Transport`] has one method, `get`. There is no code that
//!   uploads, changes, moves, shares or deletes anything in Box: a test reads this crate's
//!   source and refuses any other HTTP method.
//! * **Only the granted folders.** Every call is limited to the folder ids of
//!   `CPT_BOX_FOLDERS` (the compartment's grant; put it in the compartment's secret
//!   `box-folders` so only the person sets it). A search runs under those folders, its
//!   results are checked again by their path, and a file is downloaded only when one of
//!   its ancestors is a granted folder. Without a grant, every call is refused.
//! * **The compartment's own sign-in.** The token is `CPT_BOX_TOKEN`, which cpt fills
//!   from the compartment's secret (`env = { CPT_BOX_TOKEN = "{secret:box}" }`); it is
//!   sent only to `https://api.box.com`, and never on a redirect.
//! * **Bounded.** At most [`MAX_RESULTS`] results, files of at most [`MAX_FILE`] bytes.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::Duration;

/// The largest file downloaded.
pub const MAX_FILE: u64 = 8 << 20;
/// The most results one search returns.
pub const MAX_RESULTS: u64 = 20;
const MAX_JSON: u64 = 4 << 20;
pub const API: &str = "https://api.box.com/2.0";

/// What a GET came back with.
pub struct Got {
    pub status: u16,
    pub body: Vec<u8>,
}

/// How cpt-box reaches Box. Reading is all it can do: there is no other method.
pub trait Transport {
    /// GET `path` (under the API's root, e.g. `/search`) with `query`; at most `limit` bytes.
    fn get(&self, path: &str, query: &[(&str, String)], limit: u64) -> Result<Got, String>;
}

/// Box's HTTPS API, with the compartment's token.
pub struct Https {
    token: String,
    agent: ureq::Agent,
}

impl Https {
    pub fn new(token: String) -> Https {
        // The proxy comes from the environment (cpt's egress door, HTTPS_PROXY) when the
        // connector's `hosts` names Box. A download answers with a redirect to Box's
        // download host; the token is not sent there (ureq drops it on a redirect).
        let agent = ureq::Agent::config_builder().max_redirects(3).timeout_global(Some(Duration::from_secs(120))).http_status_as_error(false).build().into();
        Https { token, agent }
    }
}

/// The URL of a GET: the API's root, the path, the query (percent-encoded).
pub fn url_of(path: &str, query: &[(&str, String)]) -> String {
    let mut u = format!("{API}{path}");
    for (i, (k, v)) in query.iter().enumerate() {
        u.push(if i == 0 { '?' } else { '&' });
        u.push_str(k);
        u.push('=');
        u.push_str(&encode(v));
    }
    u
}

fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~,".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

impl Transport for Https {
    fn get(&self, path: &str, query: &[(&str, String)], limit: u64) -> Result<Got, String> {
        let mut r = self
            .agent
            .get(url_of(path, query))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .map_err(|e| format!("Box did not answer: {e}"))?;
        let status = r.status().as_u16();
        let body = r.body_mut().with_config().limit(limit + 1).read_to_vec().map_err(|e| format!("Box's answer could not be read: {e}"))?;
        Ok(Got { status, body })
    }
}

/// A folder of this machine that answers like Box's API (for tests and a dry run): an
/// `items.json` (`[{"id", "type": "file"|"folder", "name", "parent", "modified_at", "size"}]`)
/// and each file's bytes in `content/<id>`.
pub struct Dir {
    root: PathBuf,
}

impl Dir {
    pub fn new(root: impl Into<PathBuf>) -> Dir {
        Dir { root: root.into() }
    }
    fn items(&self) -> Result<Vec<Value>, String> {
        let text = std::fs::read_to_string(self.root.join("items.json")).map_err(|e| format!("items.json: {e}"))?;
        serde_json::from_str::<Vec<Value>>(&text).map_err(|e| format!("items.json: {e}"))
    }
    fn path_of(items: &[Value], id: &str) -> Vec<Value> {
        let mut chain = Vec::new();
        let mut at = items.iter().find(|i| i["id"] == id).and_then(|i| i["parent"].as_str()).map(str::to_owned);
        while let Some(p) = at.take() {
            if chain.len() > 64 {
                break;
            }
            chain.push(json!({ "type": "folder", "id": p }));
            at = items.iter().find(|i| i["id"] == p.as_str()).and_then(|i| i["parent"].as_str()).map(str::to_owned);
        }
        chain.reverse();
        chain
    }
    fn shown(items: &[Value], i: &Value) -> Value {
        let id = i["id"].as_str().unwrap_or_default();
        json!({ "type": i["type"], "id": id, "name": i["name"], "modified_at": i["modified_at"], "size": i["size"],
                "path_collection": { "entries": Dir::path_of(items, id) } })
    }
}

fn ok(v: Value) -> Result<Got, String> {
    Ok(Got { status: 200, body: v.to_string().into_bytes() })
}

impl Transport for Dir {
    fn get(&self, path: &str, query: &[(&str, String)], limit: u64) -> Result<Got, String> {
        let items = self.items()?;
        let q = |k: &str| query.iter().find(|(x, _)| *x == k).map(|(_, v)| v.as_str()).unwrap_or_default();
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let not_found = Ok(Got { status: 404, body: b"{\"type\":\"error\",\"status\":404}".to_vec() });
        match parts.as_slice() {
            ["search"] => {
                let want = q("query").to_lowercase();
                let under: Vec<&str> = q("ancestor_folder_ids").split(',').filter(|s| !s.is_empty()).collect();
                let entries: Vec<Value> = items
                    .iter()
                    .filter(|i| i["type"] == "file" && i["name"].as_str().is_some_and(|n| n.to_lowercase().contains(&want)))
                    .filter(|i| {
                        Dir::path_of(&items, i["id"].as_str().unwrap_or_default()).iter().any(|p| under.contains(&p["id"].as_str().unwrap_or_default()))
                    })
                    .map(|i| Dir::shown(&items, i))
                    .collect();
                ok(json!({ "total_count": entries.len(), "entries": entries }))
            }
            ["files", id] => match items.iter().find(|i| i["id"] == *id) {
                Some(i) => ok(Dir::shown(&items, i)),
                None => not_found,
            },
            ["files", id, "content"] => match std::fs::read(self.root.join("content").join(id)) {
                Ok(b) if b.len() as u64 <= limit => Ok(Got { status: 200, body: b }),
                Ok(_) => Err("the file is larger than the limit".into()),
                Err(_) => not_found,
            },
            ["folders", id, "items"] => {
                let entries: Vec<Value> = items.iter().filter(|i| i["parent"] == *id).map(|i| Dir::shown(&items, i)).collect();
                ok(json!({ "total_count": entries.len(), "entries": entries }))
            }
            _ => not_found,
        }
    }
}

/// The granted folders of `CPT_BOX_FOLDERS`: Box ids (digits), comma-separated.
pub fn grant_of(text: &str) -> Result<Vec<String>, String> {
    let v: Vec<String> = text.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
    if v.is_empty() {
        return Err("no folders are granted (CPT_BOX_FOLDERS, from the compartment's secret box-folders): nothing is read".into());
    }
    if let Some(bad) = v.iter().find(|s| !is_id(s)) {
        return Err(format!("{bad:?} is not a Box folder id (digits)"));
    }
    Ok(v)
}

fn is_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_digit())
}

/// Box, limited to the granted folders.
pub struct Client<T: Transport> {
    pub transport: T,
    pub folders: Vec<String>,
}

fn json_of(g: Got, what: &str) -> Result<Value, String> {
    if g.status != 200 {
        return Err(format!("Box answered {} to {what}", g.status));
    }
    if g.body.len() as u64 > MAX_JSON {
        return Err(format!("Box's answer to {what} is too large"));
    }
    serde_json::from_slice(&g.body).map_err(|_| format!("Box's answer to {what} is not JSON"))
}

const FIELDS: &str = "id,type,name,modified_at,size,path_collection";

impl<T: Transport> Client<T> {
    /// Whether an item (with its `path_collection`) is under a granted folder.
    fn granted(&self, item: &Value) -> bool {
        item["path_collection"]["entries"].as_array().is_some_and(|e| e.iter().any(|p| p["id"].as_str().is_some_and(|id| self.folders.iter().any(|f| f == id))))
    }

    fn row(i: &Value) -> Value {
        json!({ "id": i["id"], "name": i["name"], "modified_at": i["modified_at"], "size": i["size"] })
    }

    /// Files whose name or text matches `query`, under `folder` (one of the grant) or under
    /// every granted folder; with no query, the files directly in `folder`.
    pub fn search(&self, query: &str, folder: Option<&str>, limit: u64) -> Result<Value, String> {
        if let Some(f) = folder {
            if !self.folders.iter().any(|x| x == f) {
                return Err(format!("folder {f} is not among the folders granted to this compartment"));
            }
        }
        let limit = limit.clamp(1, MAX_RESULTS);
        let query = query.trim();
        if query.chars().count() > 200 {
            return Err("the query is longer than 200 characters".into());
        }
        let entries = if query.is_empty() {
            let f = folder.ok_or("give a query, or a folder to list")?;
            let v = json_of(
                self.transport.get(&format!("/folders/{f}/items"), &[("fields", FIELDS.into()), ("limit", limit.to_string())], MAX_JSON)?,
                "the folder listing",
            )?;
            v["entries"].as_array().cloned().unwrap_or_default()
        } else {
            let under = folder.map(|f| f.to_owned()).unwrap_or_else(|| self.folders.join(","));
            let v = json_of(
                self.transport.get(
                    "/search",
                    &[
                        ("query", query.into()),
                        ("ancestor_folder_ids", under),
                        ("type", "file".into()),
                        ("limit", limit.to_string()),
                        ("fields", FIELDS.into()),
                    ],
                    MAX_JSON,
                )?,
                "the search",
            )?;
            v["entries"].as_array().cloned().unwrap_or_default()
        };
        let items: Vec<Value> = entries.iter().filter(|i| i["type"] == "file" && self.granted(i)).take(limit as usize).map(Self::row).collect();
        Ok(json!({ "items": items }))
    }

    /// One file's bytes, when it is under a granted folder and small enough.
    pub fn download(&self, id: &str) -> Result<Value, String> {
        if !is_id(id) {
            return Err(format!("{id:?} is not a Box file id (digits)"));
        }
        let meta = json_of(self.transport.get(&format!("/files/{id}"), &[("fields", FIELDS.into())], MAX_JSON)?, "the file's details")?;
        if meta["type"] != "file" {
            return Err(format!("{id} is not a file"));
        }
        if !self.granted(&meta) {
            return Err(format!("file {id} is outside the folders granted to this compartment"));
        }
        if meta["size"].as_u64().is_some_and(|s| s > MAX_FILE) {
            return Err(format!("file {id} is larger than {} MiB", MAX_FILE >> 20));
        }
        let got = self.transport.get(&format!("/files/{id}/content"), &[], MAX_FILE)?;
        if got.status != 200 {
            return Err(format!("Box answered {} to the download", got.status));
        }
        if got.body.len() as u64 > MAX_FILE {
            return Err(format!("file {id} is larger than {} MiB", MAX_FILE >> 20));
        }
        let sha = format!("{:x}", Sha256::digest(&got.body));
        Ok(
            json!({ "id": id, "name": meta["name"], "modified_at": meta["modified_at"], "bytes": got.body.len(), "sha256": sha, "content_base64": base64(&got.body) }),
        )
    }
}

/// Standard base64 with padding.
pub fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                s.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// The MCP tools: both only read.
pub fn tools() -> Vec<Value> {
    vec![
        json!({ "name": "box_search", "description": "Find files in the Box folders granted to this compartment: by words (query), under one granted folder (folder) or all of them; with only a folder, the files in it. Reads only.",
                "annotations": { "readOnlyHint": true },
                "inputSchema": { "type": "object", "properties": { "query": { "type": "string" }, "folder": { "type": "string" }, "limit": { "type": "integer", "minimum": 1, "maximum": MAX_RESULTS } } } }),
        json!({ "name": "box_download", "description": "The content of one file (base64) under the granted folders, with its name and SHA-256. Reads only.",
                "annotations": { "readOnlyHint": true },
                "inputSchema": { "type": "object", "properties": { "id": { "type": "string" } }, "required": ["id"] } }),
    ]
}

/// Answer one tool call.
pub fn call<T: Transport>(c: &Client<T>, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "box_search" => c.search(args["query"].as_str().unwrap_or_default(), args["folder"].as_str(), args["limit"].as_u64().unwrap_or(5)),
        "box_download" => c.download(args["id"].as_str().ok_or("box_download needs id")?),
        other => Err(format!("no tool {other}: cpt-box only reads (box_search, box_download)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn the_search_url_is_box_s_search_under_the_granted_folders() {
        let u = url_of("/search", &[("query", "週次 定例".into()), ("ancestor_folder_ids", "1,2".into())]);
        assert_eq!(u, "https://api.box.com/2.0/search?query=%E9%80%B1%E6%AC%A1%20%E5%AE%9A%E4%BE%8B&ancestor_folder_ids=1,2");
    }

    #[test]
    fn no_grant_reads_nothing() {
        assert!(grant_of("").is_err());
        assert!(grant_of("12,abc").is_err());
        assert_eq!(grant_of(" 12, 34 ").unwrap(), vec!["12", "34"]);
    }
}
