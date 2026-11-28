//! fsx: persistent disk index for people and agents.
//!
//!   fsx scan D:\                 build or refresh the index of a root
//!   fsx du D:\Media              biggest subfolders (from the index)
//!   fsx find D:\ --ext mp4 --min-size 1GB
//!   fsx since 7d D:\             what changed (as of the last scan)
//!   fsx dups D:\ --min-size 1MB  duplicates, hashes cached in the index
//!   fsx status                   indexed roots
//!   fsx mem recall "question"    memory vault (~/.fsx/vault): add|recall|get|link|supersede|reindex|stats
//!   fsx mcp                      MCP server on stdio
//! Add --json for machine output.
use clap::{Parser, Subcommand};
use fsx_isoline::{mcp, mem, store, walk};
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "fsx", version, about = "Persistent disk index: scan once, then du/find/since/dups in milliseconds")]
struct Cli {
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Walk a root and (re)build its index.
    Scan {
        root: PathBuf,
        #[arg(long, value_enum, default_value_t = walk::Mode::Adaptive)]
        mode: walk::Mode,
    },
    /// Biggest subfolders under a path.
    Du {
        path: PathBuf,
        #[arg(long, default_value_t = 1)]
        depth: u32,
        #[arg(long, default_value_t = 15)]
        top: usize,
    },
    /// Find files by name glob, extension, size and modification time.
    Find {
        under: PathBuf,
        #[arg(long)]
        name: Option<String>,
        /// Comma separated, e.g. mp4,mkv
        #[arg(long)]
        ext: Option<String>,
        #[arg(long)]
        min_size: Option<String>,
        #[arg(long)]
        max_size: Option<String>,
        /// 7d, 12h, 2026-10-01
        #[arg(long)]
        newer: Option<String>,
        #[arg(long)]
        older: Option<String>,
        /// size | recent | name
        #[arg(long, default_value = "size")]
        sort: String,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Files created or modified after WHEN (7d, 12h, 2026-10-01), newest first.
    Since {
        when: String,
        under: PathBuf,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Duplicate files (hashes are cached in the index).
    Dups {
        under: PathBuf,
        #[arg(long, default_value = "1MB")]
        min_size: String,
        #[arg(long, default_value_t = 20)]
        top: usize,
        /// Keep low on a spinning disk.
        #[arg(long, default_value_t = 4)]
        hash_threads: usize,
    },
    /// List indexed roots.
    Status,
    /// Memory vault (~/.fsx/vault, or FSX_VAULT): markdown notes + FTS5 index.
    Mem {
        #[command(subcommand)]
        cmd: MemCmd,
    },
    /// Serve the same queries as MCP tools over stdio.
    Mcp,
}

#[derive(Subcommand)]
enum MemCmd {
    /// Write a new note (person, project, decision, lesson, runbook, open, fact, design).
    Add {
        #[arg(long = "type")]
        kind: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        summary: String,
        /// Body text; "-" reads stdin.
        #[arg(long, default_value = "")]
        body: String,
        #[arg(long)]
        body_file: Option<PathBuf>,
        /// Comma separated.
        #[arg(long, default_value = "")]
        tags: String,
        #[arg(long, default_value = "")]
        entities: String,
        #[arg(long, default_value = "")]
        aliases: String,
        #[arg(long, default_value = "")]
        links: String,
        /// Where it came from, e.g. notes/log.md:123
        #[arg(long, default_value = "")]
        source: String,
        /// YYYY-MM-DD (default today).
        #[arg(long, default_value = "")]
        valid_from: String,
        /// operator | observed | verified | asserted
        #[arg(long, default_value = "asserted")]
        grade: String,
    },
    /// Budgeted search: ids, titles and one-line summaries.
    Recall {
        query: Vec<String>,
        /// Max tokens of the answer (default: mem.toml `budget`, else 1200).
        #[arg(long)]
        budget: Option<usize>,
        #[arg(long, default_value_t = 8)]
        limit: usize,
        #[arg(long = "type")]
        kind: Option<String>,
        /// Include superseded notes.
        #[arg(long)]
        all: bool,
        /// Override mem.toml `semantic` for this call: on | off.
        #[arg(long)]
        semantic: Option<String>,
    },
    /// Full text of notes by id.
    Get {
        ids: Vec<String>,
        #[arg(long, default_value_t = 4000)]
        max_tokens: usize,
    },
    /// Link FROM to TO (adds TO to FROM's links).
    Link { from: String, to: String },
    /// Mark OLD as superseded by NEW (OLD stays on disk, stops being recalled).
    Supersede { old: String, new: String },
    /// Rebuild the index from the vault files.
    Reindex,
    /// Counts, index age, vault path.
    Stats,
    /// Semantic recall model: `pull` downloads it once (explicit, never automatic); `status` shows config and files.
    Model {
        #[command(subcommand)]
        cmd: ModelCmd,
    },
}

#[derive(Subcommand)]
enum ModelCmd {
    /// Download the model named in mem.toml into <data dir>/models (skips files already valid).
    Pull,
    /// Config, files, vectors stored, and whether recall will use the model.
    Status,
}

fn csv(s: &str) -> Vec<String> {
    s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

fn run_mem(cmd: &MemCmd) -> store::Res<Value> {
    match cmd {
        MemCmd::Add { kind, title, summary, body, body_file, tags, entities, aliases, links, source, valid_from, grade } => {
            let body = match (body_file, body.as_str()) {
                (Some(f), _) => std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?,
                (None, "-") => std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?,
                (None, b) => b.to_string(),
            };
            mem::add(&mem::AddQ {
                kind: kind.clone(),
                title: title.clone(),
                summary: summary.clone(),
                body,
                tags: csv(tags),
                entities: csv(entities),
                aliases: csv(aliases),
                links: csv(links),
                source: source.clone(),
                valid_from: valid_from.clone(),
                grade: grade.clone(),
            })
        }
        MemCmd::Recall { query, budget, limit, kind, all, semantic } => mem::recall(&mem::RecallQ {
            query: query.join(" "),
            budget: budget.unwrap_or(0),
            limit: *limit,
            kind: kind.clone(),
            include_superseded: *all,
            semantic: match semantic.as_deref() {
                None => None,
                Some("on" | "true") => Some(true),
                Some("off" | "false") => Some(false),
                Some(x) => return Err(format!("--semantic {x}: on | off")),
            },
        }),
        MemCmd::Get { ids, max_tokens } => mem::get(ids, *max_tokens),
        MemCmd::Link { from, to } => mem::link(from, to),
        MemCmd::Supersede { old, new } => mem::supersede(old, new),
        MemCmd::Reindex => mem::reindex_cmd(),
        MemCmd::Model { cmd: ModelCmd::Pull } => fsx_isoline::embed::pull(),
        MemCmd::Model { cmd: ModelCmd::Status } => mem::model_status(),
        MemCmd::Stats => mem::stats(),
    }
}

fn run(cli: &Cli) -> store::Res<Value> {
    match &cli.cmd {
        Cmd::Scan { root, mode } => store::scan(root, *mode),
        Cmd::Du { path, depth, top } => store::du(path, *depth, *top),
        Cmd::Find { under, name, ext, min_size, max_size, newer, older, sort, limit } => store::find(&store::FindQ {
            under: under.clone(),
            name: name.clone(),
            ext: ext.clone(),
            min_size: min_size.as_deref().map(store::parse_size).transpose()?,
            max_size: max_size.as_deref().map(store::parse_size).transpose()?,
            newer: newer.as_deref().map(store::parse_time).transpose()?,
            older: older.as_deref().map(store::parse_time).transpose()?,
            changed: false,
            sort: sort.clone(),
            limit: *limit,
        }),
        Cmd::Since { when, under, limit } => store::since(store::parse_time(when)?, under, *limit),
        Cmd::Dups { under, min_size, top, hash_threads } => store::dups(under, store::parse_size(min_size)?, *top, *hash_threads),
        Cmd::Status => store::status(),
        Cmd::Mem { cmd } => run_mem(cmd),
        Cmd::Mcp => unreachable!(),
    }
}

fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) if a.iter().all(|x| !x.is_object()) => a.iter().map(scalar).collect::<Vec<_>>().join(" | "),
        other => other.to_string(),
    }
}

/// Text: scalar fields on one line, then one line per row of each list (byte counts dropped, sizes kept).
fn render(v: &Value, out: &mut impl Write) -> std::io::Result<()> {
    let Value::Object(m) = v else {
        return writeln!(out, "{v}");
    };
    let head: Vec<String> = m
        .iter()
        .filter(|(_, x)| !matches!(x, Value::Array(a) if a.iter().any(Value::is_object)))
        .map(|(k, x)| format!("{k}={}", scalar(x)))
        .collect();
    writeln!(out, "{}", head.join("  "))?;
    for (k, x) in m {
        if let Value::Array(rows) = x {
            if rows.iter().any(Value::is_object) {
                writeln!(out, "{k}:")?;
                for r in rows {
                    if let Value::Object(o) = r {
                        let cells: Vec<String> = o.iter().filter(|(k, _)| !k.ends_with("bytes")).map(|(_, c)| scalar(c)).collect();
                        writeln!(out, "  {}", cells.join("  "))?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn main() {
    let cli = Cli::parse();
    if matches!(cli.cmd, Cmd::Mcp) {
        if let Err(e) = mcp::serve() {
            eprintln!("fsx mcp: {e}");
            std::process::exit(1);
        }
        return;
    }
    let mut out = std::io::stdout().lock();
    match run(&cli) {
        Ok(v) => {
            let get = matches!(&cli.cmd, Cmd::Mem { cmd: MemCmd::Get { .. } });
            let _ = if cli.json {
                writeln!(out, "{v}")
            } else if get {
                // Full note text as written, not one cell per line.
                v["notes"].as_array().into_iter().flatten().try_for_each(|n| writeln!(out, "{}", n["text"].as_str().unwrap_or("")))
            } else {
                render(&v, &mut out)
            };
        }
        Err(e) => {
            if cli.json {
                let _ = writeln!(out, "{}", json!({"error": e}));
            } else {
                eprintln!("error: {e}");
            }
            std::process::exit(2);
        }
    }
}
