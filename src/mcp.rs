//! Minimal MCP server over stdio (newline-delimited JSON-RPC 2.0): initialize, ping, tools/list, tools/call.
//! Only JSON-RPC goes to stdout; the walker and hasher report progress on stderr.
use crate::{mem, store, walk};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;

const INSTRUCTIONS: &str = "Persistent file-system index. Answers come from a persistent index, not a live walk: \
check index_age_s, and if partial=true say the totals exclude cut subtrees. If a path is not indexed, call fsx_scan \
on its folder or drive root first (adaptive mode cuts pathologically slow subtrees and reports them). Results hold real paths: do not send them to third parties. Memory vault: fsx_mem_recall first (ids, titles, one-line summaries within a token budget), then fsx_mem_get only the ids you need. Write durable decisions, lessons, people and open items with fsx_mem_add, citing the source line.";

fn tools() -> Value {
    let s = |d: &str| json!({"type": "string", "description": d});
    let i = |d: &str, def: u64| json!({"type": "integer", "description": d, "default": def});
    json!([
        {"name": "fsx_scan", "description": "Walk a folder or drive and (re)build its index. Needed before other tools on a new root, or to refresh an old index.",
         "inputSchema": {"type": "object", "properties": {"root": s("Folder or drive root, e.g. D:\\"),
            "mode": {"type": "string", "enum": ["adaptive", "exact", "fast"], "default": "adaptive", "description": "exact lists everything; adaptive cuts pathologically slow subtrees and reports them"}},
            "required": ["root"]}},
        {"name": "fsx_du", "description": "Biggest subfolders under a path, from the index.",
         "inputSchema": {"type": "object", "properties": {"path": s("Folder"), "depth": i("Levels below path", 1), "top": i("Rows", 15)}, "required": ["path"]}},
        {"name": "fsx_find", "description": "Find files under a folder by name glob, extension, size and time.",
         "inputSchema": {"type": "object", "properties": {"under": s("Folder to search"), "name": s("Glob (*.mp4) or substring, case-insensitive"),
            "ext": s("Extensions, comma separated, e.g. mp4,mkv"), "min_size": s("e.g. 100MB"), "max_size": s("e.g. 1GB"),
            "newer": s("Modified after: 7d, 12h, 2026-10-01"), "older": s("Modified before"),
            "sort": {"type": "string", "enum": ["size", "recent", "name"], "default": "size"}, "limit": i("Rows", 50)}, "required": ["under"]}},
        {"name": "fsx_since", "description": "Files created or modified after a time under a folder (as of the last scan), newest first.",
         "inputSchema": {"type": "object", "properties": {"when": s("7d, 12h, 30m or 2026-10-01 14:00 (UTC)"), "under": s("Folder"), "limit": i("Rows", 50)}, "required": ["when", "under"]}},
        {"name": "fsx_dups", "description": "Duplicate files under a folder (size, then head+tail, then full blake3). Hashes are cached in the index, so repeat calls are fast; the first call on a large tree reads the candidate files.",
         "inputSchema": {"type": "object", "properties": {"under": s("Folder"), "min_size": {"type": "string", "default": "1MB"}, "top": i("Groups", 20)}, "required": ["under"]}},
        {"name": "fsx_status", "description": "List indexed roots with age, size and completeness.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "fsx_mem_recall", "description": "Search the memory vault (~/.fsx/vault, or FSX_VAULT). Returns note ids, types, dates, titles and one-line summaries, ranked, within a token budget. Superseded notes are hidden unless include_superseded. Then call fsx_mem_get for the few ids you need.",
         "inputSchema": {"type": "object", "properties": {"query": s("Question or keywords, e.g. 'who is Marlow, what did we decide about deploys'"),
            "budget": i("Max tokens of the answer (default: mem.toml budget, else 1200)", mem::DEFAULT_BUDGET as u64), "limit": i("Max hits", 8),
            "type": {"type": "string", "enum": ["person", "project", "decision", "lesson", "runbook", "open", "fact", "design"]},
            "include_superseded": {"type": "boolean", "default": false}}, "required": ["query"]}},
        {"name": "fsx_mem_get", "description": "Full text (front matter + body) and links of vault notes by id.",
         "inputSchema": {"type": "object", "properties": {"ids": {"type": "array", "items": {"type": "string"}, "description": "Note ids from fsx_mem_recall, e.g. people/marlow"},
            "max_tokens": i("Cap on returned text", 4000)}, "required": ["ids"]}},
        {"name": "fsx_mem_add", "description": "Write a new vault note. Never include e-mails, phone numbers or secrets (refused). To change a fact, add a new note and supersede the old one (CLI: fsx mem supersede OLD NEW).",
         "inputSchema": {"type": "object", "properties": {
            "type": {"type": "string", "enum": ["person", "project", "decision", "lesson", "runbook", "open", "fact", "design"]},
            "title": s("Short title"), "summary": s("One line, shown by recall"), "body": s("Markdown body"),
            "tags": {"type": "array", "items": {"type": "string"}}, "entities": {"type": "array", "items": {"type": "string"}, "description": "People/projects this is about (slugs, e.g. marlow)"},
            "aliases": {"type": "array", "items": {"type": "string"}}, "links": {"type": "array", "items": {"type": "string"}},
            "source": s("Where it came from, e.g. notes/log.md:123"), "valid_from": s("YYYY-MM-DD, default today"),
            "grade": {"type": "string", "enum": ["operator", "observed", "verified", "asserted"], "default": "asserted"}},
            "required": ["type", "title"]}}
    ])
}

fn arg_s<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}
fn arg_u(a: &Value, k: &str, d: u64) -> u64 {
    a.get(k).and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(d)
}
/// A string array argument; a single string is accepted too (split on commas).
fn arr(a: &Value, k: &str) -> Vec<String> {
    match a.get(k) {
        Some(Value::Array(v)) => v.iter().filter_map(Value::as_str).map(String::from).filter(|s| !s.is_empty()).collect(),
        Some(Value::String(s)) => s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
        _ => Vec::new(),
    }
}
fn req<'a>(a: &'a Value, k: &str) -> store::Res<&'a str> {
    arg_s(a, k).ok_or_else(|| format!("missing argument '{k}'"))
}

pub fn run_tool(name: &str, a: &Value) -> store::Res<Value> {
    match name {
        "fsx_scan" => {
            let mode = arg_s(a, "mode").unwrap_or("adaptive");
            let mode = <walk::Mode as clap::ValueEnum>::from_str(mode, true).map_err(|_| format!("bad mode '{mode}'"))?;
            store::scan(&PathBuf::from(req(a, "root")?), mode)
        }
        "fsx_du" => store::du(&PathBuf::from(req(a, "path")?), arg_u(a, "depth", 1) as u32, arg_u(a, "top", 15) as usize),
        "fsx_find" => store::find(&store::FindQ {
            under: req(a, "under")?.into(),
            name: arg_s(a, "name").map(Into::into),
            ext: arg_s(a, "ext").map(Into::into),
            min_size: arg_s(a, "min_size").map(store::parse_size).transpose()?,
            max_size: arg_s(a, "max_size").map(store::parse_size).transpose()?,
            newer: arg_s(a, "newer").map(store::parse_time).transpose()?,
            older: arg_s(a, "older").map(store::parse_time).transpose()?,
            changed: false,
            sort: arg_s(a, "sort").unwrap_or("size").into(),
            limit: arg_u(a, "limit", 50) as usize,
        }),
        "fsx_since" => store::since(store::parse_time(req(a, "when")?)?, &PathBuf::from(req(a, "under")?), arg_u(a, "limit", 50) as usize),
        "fsx_dups" => store::dups(
            &PathBuf::from(req(a, "under")?),
            store::parse_size(arg_s(a, "min_size").unwrap_or("1MB"))?,
            arg_u(a, "top", 20) as usize,
            4,
        ),
        "fsx_status" => store::status(),
        "fsx_mem_recall" => mem::recall(&mem::RecallQ {
            query: req(a, "query")?.into(),
            budget: arg_u(a, "budget", 0) as usize,
            limit: arg_u(a, "limit", 8) as usize,
            kind: arg_s(a, "type").map(Into::into),
            include_superseded: a.get("include_superseded").and_then(Value::as_bool).unwrap_or(false),
            semantic: None,
        }),
        "fsx_mem_get" => {
            let ids = arr(a, "ids");
            if ids.is_empty() {
                return Err("missing argument 'ids'".into());
            }
            mem::get(&ids, arg_u(a, "max_tokens", 4000) as usize)
        }
        "fsx_mem_add" => mem::add(&mem::AddQ {
            kind: req(a, "type")?.into(),
            title: req(a, "title")?.into(),
            summary: arg_s(a, "summary").unwrap_or("").into(),
            body: arg_s(a, "body").unwrap_or("").into(),
            tags: arr(a, "tags"),
            entities: arr(a, "entities"),
            aliases: arr(a, "aliases"),
            links: arr(a, "links"),
            source: arg_s(a, "source").unwrap_or("").into(),
            valid_from: arg_s(a, "valid_from").unwrap_or("").into(),
            grade: arg_s(a, "grade").unwrap_or("").into(),
        }),
        _ => Err(format!("unknown tool '{name}'")),
    }
}

fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone(); // notifications get no reply
    let method = msg.get("method")?.as_str().unwrap_or("");
    let p = msg.get("params").cloned().unwrap_or(json!({}));
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": p.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "fsx", "version": env!("CARGO_PKG_VERSION")},
            "instructions": INSTRUCTIONS,
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            let args = p.get("arguments").cloned().unwrap_or(json!({}));
            // A panic in a walk or hash must not kill the server.
            let r = std::panic::catch_unwind(|| run_tool(&name, &args)).unwrap_or_else(|_| Err(format!("{name} panicked")));
            Ok(match r {
                Ok(v) => json!({"content": [{"type": "text", "text": v.to_string()}]}),
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            })
        }
        _ => Err(json!({"code": -32601, "message": format!("method not found: {method}")})),
    };
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
    })
}

pub fn serve() -> std::io::Result<()> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(m) => handle(&m),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(r) = reply {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_basics() {
        let init =
            handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}})).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert!(handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        let list = handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 9);
        let bad =
            handle(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "fsx_du", "arguments": {}}})).unwrap();
        assert_eq!(bad["result"]["isError"], true);
        let none = handle(&json!({"jsonrpc": "2.0", "id": 4, "method": "nope"})).unwrap();
        assert_eq!(none["error"]["code"], -32601);
    }
}
