//! Memory vault: markdown notes are the source of truth, a SQLite FTS5 index (in the fsx data dir) is derived.
//!
//! Vault: `~/.fsx/vault` (`%USERPROFILE%\.fsx\vault` on Windows; override with `FSX_VAULT`). A vault path may
//! pass through a deny-listed folder only as `<denied>\vault` (so `~/.fsx/vault` is allowed and `~/.fsx/other`
//! is not), never through `.ssh`/`.gnupg`, and never contain `..`. File listings (`find`, `du`, ...) still hide
//! every deny-listed folder, vault included.
//!
//! Recall is budgeted: it returns ids, titles and one-line summaries until the token budget is spent;
//! `get` returns full text. Ranking: FTS5 BM25 (weighted columns), entity matches and a type hint, fused with
//! Reciprocal Rank Fusion (k = 60). Superseded notes are hidden unless asked for.
use crate::store::{self, Res};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

fn e<E: std::fmt::Display>(x: E) -> String {
    x.to_string()
}

const RRF_K: f64 = 60.0;
pub const DEFAULT_BUDGET: usize = 1200;

/// Note types and the folder each lives in.
const TYPES: &[(&str, &str)] = &[
    ("person", "people"),
    ("project", "projects"),
    ("decision", "decisions"),
    ("lesson", "lessons"),
    ("runbook", "runbooks"),
    ("open", "open"),
    ("fact", "facts"),
    ("design", "_design"),
];

/// Token estimate: bytes / 3, rounded up. Conservative for English (~4 chars/token) and Portuguese.
/// shortcut: no real tokenizer offline; swap in one if budgets need to be exact.
pub fn tokens(s: &str) -> usize {
    s.len().div_ceil(3)
}

// ---------- paths ----------

/// Refuse a vault path that enters a secrets folder, or a deny-listed folder anywhere but `<denied>\vault`.
pub fn check_vault_path(p: &Path) -> Res<()> {
    let comps: Vec<String> = p
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    let deny = store::deny_list();
    for (i, c) in comps.iter().enumerate() {
        if store::SECRET_DIRS.contains(&c.as_str()) {
            return Err(format!("refused: {} is inside a secrets folder ({c})", p.display()));
        }
        if deny.contains(c) && comps.get(i + 1).map(String::as_str) != Some("vault") {
            return Err(format!("refused: {} is inside the denied folder {c} but not {c}\\vault", p.display()));
        }
    }
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(format!("refused: {} contains '..'", p.display()));
    }
    Ok(())
}

pub fn vault_dir() -> Res<PathBuf> {
    let p = match std::env::var_os("FSX_VAULT") {
        Some(v) => PathBuf::from(v),
        None => {
            let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).ok_or("no USERPROFILE")?;
            PathBuf::from(home).join(store::VAULT_HOME).join("vault")
        }
    };
    check_vault_path(&p)?;
    Ok(p)
}

/// `.sqlite`, not `.db`: `fsx status` treats every `*.db` in the data dir as a disk index.
fn db_path() -> PathBuf {
    store::data_dir().join("mem.sqlite")
}

// ---------- text ----------

/// Lowercase and strip Latin diacritics, so "Sábado" and "sabado" meet.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

pub fn slug(s: &str) -> String {
    let f = fold(s);
    let mut out = String::new();
    for c in f.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    out.chars().take(60).collect::<String>().trim_end_matches('-').to_string()
}

const STOP: &[&str] = &[
    // en
    "a", "an", "the", "is", "are", "was", "were", "be", "been", "of", "to", "in", "on", "at", "for", "and", "or", "with", "what", "who",
    "whom", "which", "when", "where", "why", "how", "did", "does", "do", "about", "may", "can", "could", "should", "would", "he", "she",
    "it", "they", "his", "her", "its", "their", "this", "that", "these", "those", "from", "by", "as", "we", "our", "i", "me", "my", "any",
    "there", "has", "have", "had", "not", "no", "yes", "s", "t", "him", // pt
    "o", "os", "as", "de", "do", "da", "dos", "das", "que", "quem", "qual", "quais", "quando", "como", "onde", "por", "para", "um", "uma",
    "e", "em", "no", "na", "nos", "nas", "sobre", "ele", "ela", "foi", "ser", "pode", "se", "ao", "mais", "mas", "com", "sem", "ja",
];

/// Query terms: folded, alphanumeric, stopwords and 1-char tokens dropped, deduplicated in order.
pub fn terms(q: &str) -> Vec<String> {
    let f = fold(q);
    let mut seen = HashSet::new();
    f.split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= 2 && !STOP.contains(t))
        .filter(|t| seen.insert(t.to_string()))
        .map(String::from)
        .collect()
}

/// Synonym groups from `<vault>\_design\synonyms.txt`: one group per line, words separated by spaces, commas or
/// `=`, `#` starts a comment. Words are folded like query terms. A missing file means no groups.
pub fn synonym_groups() -> Vec<Vec<String>> {
    let Some(text) = vault_dir().ok().and_then(|v| std::fs::read_to_string(v.join("_design").join("synonyms.txt")).ok()) else {
        return Vec::new();
    };
    parse_synonyms(&text)
}

pub fn parse_synonyms(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or(""))
        .map(|l| fold(l).split(|c: char| c.is_whitespace() || c == ',' || c == '=').filter(|w| w.len() >= 2).map(String::from).collect::<Vec<_>>())
        .filter(|g| g.len() >= 2)
        .collect()
}

/// Words that share a synonym group with a query term and are not query terms already (cross-language bridging
/// for FTS5).
pub fn expand(ts: &[String], groups: &[Vec<String>]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for g in groups.iter().filter(|g| g.iter().any(|w| ts.contains(w))) {
        for w in g {
            if !ts.contains(w) && !out.contains(w) {
                out.push(w.clone());
            }
        }
    }
    out
}

/// What `add` refuses to store: e-mail addresses, phone-like digit runs, and token-like secrets.
pub fn pii_check(s: &str) -> Res<()> {
    for w in s.split(|c: char| c.is_whitespace() || "<>()[]{},;\"'`".contains(c)) {
        if let Some(at) = w.find('@') {
            let (u, d) = (&w[..at], &w[at + 1..]);
            if !u.is_empty() && d.contains('.') && d.len() > 3 && !d.starts_with('.') {
                return Err("refused: note contains an e-mail address".into());
            }
        }
        // A name like 2026_report_q3_final_draft is not a token: require one segment longer than 12 chars.
        let long = w.len() >= 32
            && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            && w.split(['_', '-']).any(|seg| seg.len() > 12);
        if long && w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(|c| c.is_ascii_alphabetic()) && !w.contains("--") {
            return Err("refused: note contains a token-like string (32+ chars of letters and digits)".into());
        }
        for p in ["sk-", "ghp_", "gho_", "xoxb-", "xoxp-", "AKIA", "AIza"] {
            if w.starts_with(p) && w.len() >= p.len() + 16 {
                return Err(format!("refused: note contains what looks like a '{p}' secret"));
            }
        }
    }
    // Phone: 10+ digits with only separators between them. ISO dates (YYYY-MM-DD) are blanked first so
    // "2026-11-28 10:07" is not a phone.
    let mut b: Vec<char> = s.chars().collect();
    let d = |c: char| c.is_ascii_digit();
    let mut i = 0;
    while i + 10 <= b.len() {
        let w = &b[i..i + 10];
        if w[..4].iter().all(|c| d(*c)) && w[4] == '-' && d(w[5]) && d(w[6]) && w[7] == '-' && d(w[8]) && d(w[9]) {
            b[i..i + 10].iter_mut().for_each(|c| *c = '_');
            i += 10;
        } else {
            i += 1;
        }
    }
    let mut digits = 0;
    let mut gap = 0;
    for c in b {
        if c.is_ascii_digit() {
            digits += 1;
            gap = 0;
            if digits >= 10 {
                return Err("refused: note contains a phone-like number (10+ digits)".into());
            }
        } else if " -().+".contains(c) && digits > 0 && gap < 2 {
            gap += 1;
        } else {
            digits = 0;
            gap = 0;
        }
    }
    Ok(())
}

// ---------- notes ----------

#[derive(Debug, Default, Clone)]
pub struct Note {
    pub id: String,
    pub path: PathBuf,
    /// Front matter keys in file order, raw values.
    pub meta: Vec<(String, String)>,
    pub body: String,
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\''))) {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

pub fn list_val(raw: &str) -> Vec<String> {
    let r = raw.trim();
    let inner = r.strip_prefix('[').and_then(|x| x.strip_suffix(']')).unwrap_or(r);
    inner.split(',').map(unquote).filter(|x| !x.is_empty()).collect()
}

fn list_raw(v: &[String]) -> String {
    format!("[{}]", v.join(", "))
}

impl Note {
    pub fn parse(id: &str, path: &Path, text: &str) -> Note {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut meta = Vec::new();
        let mut body = text.to_string();
        if let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) {
            if let Some(end) = rest.find("\n---") {
                for line in rest[..end].lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        let k = k.trim();
                        if !k.is_empty() && !k.starts_with('#') && !k.contains(' ') {
                            meta.push((k.to_string(), v.trim().to_string()));
                        }
                    }
                }
                let after = &rest[end + 4..];
                body = after.trim_start_matches(['\r', '\n']).to_string();
            }
        }
        Note { id: id.to_string(), path: path.to_path_buf(), meta, body }
    }

    pub fn get(&self, k: &str) -> String {
        self.meta.iter().find(|(x, _)| x == k).map(|(_, v)| unquote(v)).unwrap_or_default()
    }
    pub fn list(&self, k: &str) -> Vec<String> {
        self.meta.iter().find(|(x, _)| x == k).map(|(_, v)| list_val(v)).unwrap_or_default()
    }
    pub fn set(&mut self, k: &str, v: String) {
        match self.meta.iter_mut().find(|(x, _)| x == k) {
            Some(slot) => slot.1 = v,
            None => self.meta.push((k.to_string(), v)),
        }
    }

    pub fn title(&self) -> String {
        let t = self.get("title");
        if !t.is_empty() {
            return t;
        }
        self.body
            .lines()
            .find(|l| l.starts_with('#'))
            .map(|l| l.trim_start_matches('#').trim().to_string())
            .unwrap_or_else(|| self.id.rsplit('/').next().unwrap_or(&self.id).to_string())
    }

    pub fn kind(&self) -> String {
        let t = self.get("type");
        if t.is_empty() {
            "doc".into()
        } else {
            t
        }
    }

    /// `summary`, else the first prose line of the body, cut to 200 chars.
    pub fn summary(&self) -> String {
        let s = self.get("summary");
        let s = if s.is_empty() {
            self.body.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('|')).unwrap_or("").to_string()
        } else {
            s
        };
        cut(&s, 200)
    }

    pub fn render(&self) -> String {
        let mut s = String::from("---\n");
        for (k, v) in &self.meta {
            if v.is_empty() {
                s.push_str(&format!("{k}:\n"));
            } else {
                s.push_str(&format!("{k}: {v}\n"));
            }
        }
        s.push_str("---\n\n");
        s.push_str(self.body.trim_end());
        s.push('\n');
        s
    }
}

fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n - 1).collect();
        t.push('…');
        t
    }
}

/// Every `.md` under the vault, skipping dot-folders and links (a junction must not lead out of the vault).
fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf, std::fs::Metadata)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        let Ok(md) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        let name = ent.file_name().to_string_lossy().to_string();
        if md.file_type().is_symlink() || name.starts_with('.') {
            continue;
        }
        if md.is_dir() {
            walk(&p, base, out);
        } else if name.to_lowercase().ends_with(".md") {
            let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            let id = rel[..rel.len() - 3].to_string();
            out.push((id, p, md));
        }
    }
}

fn fingerprint(files: &[(String, PathBuf, std::fs::Metadata)]) -> String {
    let mut h: u64 = files.len() as u64;
    for (id, _, md) in files {
        let mt = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0);
        for b in id.bytes() {
            h = h.wrapping_mul(1_099_511_628_211).wrapping_add(b as u64);
        }
        h = h.wrapping_mul(31).wrapping_add(mt).wrapping_add(md.len());
    }
    format!("{h:x}")
}

// ---------- index ----------

fn open_db() -> Res<Connection> {
    std::fs::create_dir_all(store::data_dir()).map_err(e)?;
    let c = Connection::open(db_path()).map_err(e)?;
    c.busy_timeout(std::time::Duration::from_secs(5)).map_err(e)?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v TEXT);
         CREATE TABLE IF NOT EXISTS notes(id TEXT PRIMARY KEY, path TEXT, type TEXT, title TEXT, summary TEXT,
            date TEXT, superseded_by TEXT, source TEXT, grade TEXT, body TEXT);
         CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(id UNINDEXED, title, summary, tags, entities, body,
            tokenize = 'porter unicode61 remove_diacritics 2');
         CREATE TABLE IF NOT EXISTS entities(name TEXT, note_id TEXT, own INTEGER);
         CREATE INDEX IF NOT EXISTS entities_name ON entities(name);
         CREATE TABLE IF NOT EXISTS links(src TEXT, dst TEXT, rel TEXT);",
    )
    .map_err(e)?;
    crate::embed::ensure_table(&c)?;
    Ok(c)
}

/// Rebuild the index from the vault files, in one transaction (readers see the old or the new index).
/// shortcut: full rebuild on any change; fine for thousands of notes, go incremental past ~20k.
pub fn reindex() -> Res<Value> {
    let t0 = std::time::Instant::now();
    let vault = vault_dir()?;
    let mut files = Vec::new();
    walk(&vault, &vault, &mut files);
    let mut c = open_db()?;
    let tx = c.transaction().map_err(e)?;
    tx.execute_batch("DELETE FROM notes; DELETE FROM notes_fts; DELETE FROM entities; DELETE FROM links;").map_err(e)?;
    let mut n = 0;
    for (id, path, _) in &files {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let note = Note::parse(id, path, &text);
        if note.get("noindex") == "true" {
            continue; // reports, READMEs: kept in the vault, kept out of recall
        }
        let kind = note.kind();
        let ents: Vec<String> = note.list("entities").iter().map(|x| slug(x)).filter(|x| !x.is_empty()).collect();
        let aliases: Vec<String> = note.list("aliases");
        let tags = [note.list("tags"), aliases.clone()].concat().join(" ");
        tx.execute(
            "INSERT OR REPLACE INTO notes VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                id,
                path.to_string_lossy(),
                kind,
                note.title(),
                note.summary(),
                note.get("valid_from"),
                note.get("superseded_by"),
                note.get("source"),
                note.get("grade"),
                note.body
            ],
        )
        .map_err(e)?;
        tx.execute(
            "INSERT INTO notes_fts(id, title, summary, tags, entities, body) VALUES (?1,?2,?3,?4,?5,?6)",
            params![id, note.title(), note.summary(), tags, ents.join(" ").replace('-', " "), note.body],
        )
        .map_err(e)?;
        for en in &ents {
            tx.execute("INSERT INTO entities VALUES (?1, ?2, 0)", params![en, id]).map_err(e)?;
        }
        if kind == "person" || kind == "project" {
            let own: Vec<String> =
                std::iter::once(id.rsplit('/').next().unwrap_or(id).to_string()).chain(aliases.iter().map(|a| slug(a))).collect();
            for en in own.iter().filter(|x| !x.is_empty()) {
                tx.execute("INSERT INTO entities VALUES (?1, ?2, 1)", params![en, id]).map_err(e)?;
            }
        }
        for l in note.list("links") {
            tx.execute("INSERT INTO links VALUES (?1, ?2, 'relates')", params![id, l]).map_err(e)?;
        }
        let sb = note.get("superseded_by");
        if !sb.is_empty() {
            tx.execute("INSERT INTO links VALUES (?1, ?2, 'superseded_by')", params![id, sb]).map_err(e)?;
        }
        n += 1;
    }
    tx.execute("INSERT OR REPLACE INTO meta VALUES ('fingerprint', ?1)", params![fingerprint(&files)]).map_err(e)?;
    tx.execute("INSERT OR REPLACE INTO meta VALUES ('built', ?1)", params![store::now().to_string()]).map_err(e)?;
    tx.execute("INSERT OR REPLACE INTO meta VALUES ('vault', ?1)", params![vault.to_string_lossy()]).map_err(e)?;
    tx.commit().map_err(e)?;
    Ok(json!({"vault": vault.to_string_lossy(), "notes": n, "ms": t0.elapsed().as_millis() as u64}))
}

/// `fsx mem reindex`: the FTS rebuild, then vectors for changed notes when semantic recall is on and the
/// model is present (`vectors` says what happened; a missing model is not an error).
pub fn reindex_cmd() -> Res<Value> {
    let mut out = reindex()?;
    out["vectors"] = json!(embed_changed());
    Ok(out)
}

/// Embed notes whose text changed; a short status string, never an error (FTS recall must keep working).
fn embed_changed() -> String {
    let (cfg, _) = crate::embed::load_cfg();
    if !cfg.on {
        return "off".into();
    }
    let t0 = std::time::Instant::now();
    match crate::embed::Model::open(&cfg).and_then(|mut m| fresh_db().and_then(|c| crate::embed::refresh(&c, &mut m))) {
        Ok(n) => format!("{n} embedded in {} ms", t0.elapsed().as_millis()),
        Err(x) => format!("skipped: {x}"),
    }
}

/// `fsx mem model status`.
pub fn model_status() -> Res<Value> {
    let c = fresh_db()?;
    crate::embed::status(Some(&c))
}

/// Open the index, rebuilding it first if any vault file changed (cheap stat walk) or the vault moved.
fn fresh_db() -> Res<Connection> {
    let vault = vault_dir()?;
    let mut files = Vec::new();
    walk(&vault, &vault, &mut files);
    let c = open_db()?;
    let get = |k: &str| c.query_row("SELECT v FROM meta WHERE k = ?1", [k], |r| r.get::<_, String>(0)).ok();
    if get("fingerprint").as_deref() != Some(&fingerprint(&files)) || get("vault").as_deref() != Some(&vault.to_string_lossy()) {
        drop(c);
        reindex()?;
        return open_db();
    }
    Ok(c)
}

// ---------- recall ----------

pub struct RecallQ {
    pub query: String,
    pub budget: usize,
    pub limit: usize,
    pub kind: Option<String>,
    pub include_superseded: bool,
    /// Override mem.toml `semantic` for this call.
    pub semantic: Option<bool>,
}

/// Type the question hints at, if any.
fn type_hint(ts: &[String]) -> Option<&'static str> {
    let has = |p: &[&str]| ts.iter().any(|t| p.iter().any(|x| t.starts_with(x)));
    if has(&["decid", "decis", "decisao", "decidiu", "approv", "aprov"]) {
        Some("decision")
    } else if has(&["lesson", "learn", "licao", "aprend", "mistake", "erro"]) {
        Some("lesson")
    } else if has(&["runbook", "procedure", "steps", "passo"]) {
        Some("runbook")
    } else if has(&["pending", "pendente", "todo", "open"]) {
        Some("open")
    } else {
        None
    }
}

pub fn recall(q: &RecallQ) -> Res<Value> {
    let c = fresh_db()?;
    let (cfg, _) = crate::embed::load_cfg();
    let budget = if q.budget == 0 { cfg.budget } else { q.budget };
    let ts = terms(&q.query);
    if ts.is_empty() {
        return Err("query has no searchable words".into());
    }
    // 1. BM25 over weighted columns: title, summary, tags, entities, body. Synonyms (synonyms.txt) widen this
    //    list and entity matching; the type hint and the embedding use the question's own words.
    let xs = expand(&ts, &synonym_groups());
    let fts_q = ts.iter().chain(xs.iter()).map(|t| if t.len() >= 4 { format!("\"{t}\"*") } else { format!("\"{t}\"") }).collect::<Vec<_>>().join(" OR ");
    let mut fts: Vec<String> = Vec::new();
    {
        let mut st = c
            .prepare("SELECT id FROM notes_fts WHERE notes_fts MATCH ?1 ORDER BY bm25(notes_fts, 0.0, 6.0, 3.0, 4.0, 5.0, 1.0) LIMIT 200")
            .map_err(e)?;
        let rows = st.query_map([&fts_q], |r| r.get::<_, String>(0)).map_err(e)?;
        for r in rows.flatten() {
            fts.push(r);
        }
    }
    let fts_rank: HashMap<&str, usize> = fts.iter().enumerate().map(|(i, x)| (x.as_str(), i + 1)).collect();

    // 2. Entities named in the question: their own notes first, then notes that mention them.
    let mut ent_list: Vec<String> = Vec::new();
    let own_n; // the first own_n entries of ent_list are the entities' own notes
    {
        let mut names: Vec<(String, String, i64)> = Vec::new();
        let mut st = c.prepare("SELECT name, note_id, own FROM entities").map_err(e)?;
        for r in st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(e)?.flatten() {
            names.push(r);
        }
        // Whole name, or its first word ("ana" -> ana-souza, "acme" -> acme-dental-...). Later words are
        // often generic ("whatsapp", "outreach", "memory") and pulled every note tied to the entity.
        let matches = |name: &str| ts.iter().chain(xs.iter()).any(|t| t.len() >= 3 && (name == t || name.split('-').next() == Some(t.as_str())));
        let hit: HashSet<String> = names.iter().filter(|(n, _, _)| matches(n)).map(|(n, _, _)| n.clone()).collect();
        let own: Vec<&String> = names.iter().filter(|(n, _, o)| *o == 1 && hit.contains(n)).map(|(_, id, _)| id).collect();
        // Canonical names of matched own notes (an alias match also pulls notes that use the canonical slug).
        let canon: HashSet<String> =
            own.iter().map(|id| id.rsplit('/').next().unwrap_or(id).to_string()).chain(hit.iter().cloned()).collect();
        let mut seen = HashSet::new();
        for id in own {
            if seen.insert(id.clone()) {
                ent_list.push(id.clone());
            }
        }
        own_n = ent_list.len();
        let mut mentions: Vec<String> = names
            .iter()
            .filter(|(n, _, o)| *o == 0 && canon.contains(n))
            .map(|(_, id, _)| id.clone())
            .filter(|id| seen.insert(id.clone()))
            .collect();
        mentions.sort_by_key(|id| fts_rank.get(id.as_str()).copied().unwrap_or(usize::MAX));
        ent_list.extend(mentions);
    }

    // 3. Type hinted by the question ("decided" -> decisions), among the BM25 matches.
    let hint = type_hint(&ts);
    let mut kinds: HashMap<String, (String, String, String, String, String)> = HashMap::new();
    {
        let mut st = c.prepare("SELECT id, type, title, summary, date, superseded_by FROM notes").map_err(e)?;
        for r in st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))))
            .map_err(e)?
            .flatten()
        {
            kinds.insert(r.0, r.1);
        }
    }
    let type_list: Vec<&String> = match hint {
        Some(h) => fts.iter().filter(|id| kinds.get(*id).map(|k| k.0 == h).unwrap_or(false)).collect(),
        None => Vec::new(),
    };

    // 4. Semantic: notes nearest to the query embedding, when on and the model files are present. Any failure
    //    (no model, bad file) leaves the ranking exactly as without it.
    let vec_list: Vec<String> = if q.semantic.unwrap_or(cfg.on) {
        crate::embed::Model::open(&cfg)
            .and_then(|mut m| crate::embed::nearest(&c, &mut m, &q.query, &cfg, q.include_superseded))
            .map(|v| v.into_iter().map(|(id, _)| id).collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    // RRF fusion.
    let mut score: BTreeMap<String, f64> = BTreeMap::new();
    for (i, id) in fts.iter().enumerate() {
        *score.entry(id.clone()).or_default() += 1.0 / (RRF_K + i as f64 + 1.0);
    }
    for (i, id) in ent_list.iter().enumerate() {
        // An entity named in the question: its own note (people/x, projects/x) counts double.
        let w = if i < own_n { 2.0 } else { 1.0 };
        *score.entry(id.clone()).or_default() += w / (RRF_K + i as f64 + 1.0);
    }
    for (i, id) in type_list.iter().enumerate() {
        *score.entry((*id).clone()).or_default() += 0.5 / (RRF_K + i as f64 + 1.0);
    }
    for (i, id) in vec_list.iter().enumerate() {
        *score.entry(id.clone()).or_default() += cfg.weight / (RRF_K + i as f64 + 1.0);
    }
    let mut ranked: Vec<(String, f64)> = score.into_iter().collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));

    let mut hits = Vec::new();
    let mut hidden = 0;
    let mut more = 0;
    let mut used = tokens(&q.query) + 60; // envelope
    for (id, _) in ranked {
        let Some((kind, title, summary, date, sup)) = kinds.get(&id) else {
            continue;
        };
        if let Some(k) = &q.kind {
            if k != kind {
                continue;
            }
        }
        if !sup.is_empty() && !q.include_superseded {
            hidden += 1;
            continue;
        }
        let mut h = json!({"id": id, "type": kind, "date": date, "title": title, "summary": summary});
        if !sup.is_empty() {
            h["superseded_by"] = json!(sup);
        }
        let cost = tokens(&h.to_string()) + 2;
        if hits.len() >= q.limit || used + cost > budget {
            more += 1;
            continue;
        }
        used += cost;
        hits.push(h);
    }
    let mut out = json!({"query": q.query, "hits": hits, "more": more, "superseded_hidden": hidden, "budget": budget,
        "next": "fsx_mem_get with ids for full text"});
    if !xs.is_empty() {
        out["expanded"] = json!(xs);
    }
    if !vec_list.is_empty() {
        out["semantic"] = json!(cfg.model.rsplit('/').next().unwrap_or(""));
    }
    out["tokens"] = json!(tokens(&out.to_string()) + 4);
    Ok(out)
}

// ---------- get / add / link / supersede / stats ----------

fn valid_id(id: &str) -> Res<()> {
    let ok = !id.is_empty() && !id.contains("..") && !id.starts_with('/') && id.chars().all(|c| c.is_alphanumeric() || "-_/.".contains(c));
    if ok {
        Ok(())
    } else {
        Err(format!("bad note id '{id}'"))
    }
}

fn note_path(c: &Connection, id: &str) -> Res<PathBuf> {
    valid_id(id)?;
    let id = id.trim_end_matches(".md");
    c.query_row("SELECT path FROM notes WHERE id = ?1", [id], |r| r.get::<_, String>(0))
        .map(PathBuf::from)
        .map_err(|_| format!("no note '{id}' (try fsx mem recall)"))
}

pub fn get(ids: &[String], max_tokens: usize) -> Res<Value> {
    let c = fresh_db()?;
    let mut notes = Vec::new();
    let mut used = 0;
    for id in ids {
        let p = note_path(&c, id)?;
        let text = std::fs::read_to_string(&p).map_err(e)?;
        let t = tokens(&text);
        let text = if used + t > max_tokens {
            let room = max_tokens.saturating_sub(used) * 3;
            let mut end = room.min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}\n[truncated at the {max_tokens}-token cap]", &text[..end])
        } else {
            text
        };
        used += tokens(&text);
        let mut links = Vec::new();
        let mut st = c.prepare("SELECT src, dst, rel FROM links WHERE src = ?1 OR dst = ?1").map_err(e)?;
        for r in st
            .query_map([id.trim_end_matches(".md")], |r| {
                Ok(json!({"src": r.get::<_, String>(0)?, "dst": r.get::<_, String>(1)?, "rel": r.get::<_, String>(2)?}))
            })
            .map_err(e)?
            .flatten()
        {
            links.push(r);
        }
        notes.push(json!({"id": id, "text": text, "links": links}));
        if used >= max_tokens {
            break;
        }
    }
    Ok(json!({"notes": notes, "tokens": used}))
}

#[derive(Default)]
pub struct AddQ {
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub body: String,
    pub tags: Vec<String>,
    pub entities: Vec<String>,
    pub aliases: Vec<String>,
    pub source: String,
    pub valid_from: String,
    pub grade: String,
    pub links: Vec<String>,
}

pub fn today() -> String {
    store::date(store::now())[..10].to_string()
}

pub fn add(q: &AddQ) -> Res<Value> {
    let dir = TYPES
        .iter()
        .find(|(t, _)| *t == q.kind)
        .map(|(_, d)| *d)
        .ok_or_else(|| format!("bad type '{}': one of {}", q.kind, TYPES.iter().map(|(t, _)| *t).collect::<Vec<_>>().join(", ")))?;
    if q.title.trim().is_empty() {
        return Err("title is required".into());
    }
    let grade = if q.grade.is_empty() { "asserted" } else { q.grade.as_str() };
    if !["operator", "observed", "verified", "asserted"].contains(&grade) {
        return Err(format!("bad grade '{grade}': operator | observed | verified | asserted"));
    }
    let date = if q.valid_from.is_empty() { today() } else { q.valid_from.clone() };
    store::parse_time(&date).map_err(|_| format!("bad valid_from '{date}' (YYYY-MM-DD)"))?;
    let all = format!("{} {} {} {} {} {}", q.title, q.summary, q.body, q.tags.join(" "), q.entities.join(" "), q.aliases.join(" "));
    pii_check(&all)?;
    let s = slug(&q.title);
    if s.is_empty() {
        return Err("title has no letters or digits".into());
    }
    let name = if q.kind == "decision" { format!("{}-{s}", &date[..10.min(date.len())]) } else { s };
    let id = format!("{dir}/{name}");
    let vault = vault_dir()?;
    let path = vault.join(dir).join(format!("{name}.md"));
    if path.exists() {
        return Err(format!("note '{id}' exists: write a new note and `fsx mem supersede {id} <new>`, or `fsx mem link`"));
    }
    let mut n = Note { id: id.clone(), path: path.clone(), meta: Vec::new(), body: String::new() };
    n.set("type", q.kind.clone());
    n.set("title", q.title.replace('\n', " "));
    if !q.summary.is_empty() {
        n.set("summary", q.summary.replace('\n', " "));
    }
    n.set("tags", list_raw(&q.tags));
    n.set("entities", list_raw(&q.entities.iter().map(|x| slug(x)).collect::<Vec<_>>()));
    if !q.aliases.is_empty() {
        n.set("aliases", list_raw(&q.aliases));
    }
    n.set("valid_from", date);
    n.set("superseded_by", String::new());
    n.set("source", q.source.clone());
    n.set("grade", grade.into());
    if !q.links.is_empty() {
        n.set("links", list_raw(&q.links));
    }
    n.body = if q.body.trim().is_empty() { format!("# {}\n", q.title) } else { q.body.clone() };
    std::fs::create_dir_all(path.parent().unwrap()).map_err(e)?;
    let text = n.render();
    std::fs::write(&path, &text).map_err(e)?;
    Ok(json!({"id": id, "path": path.to_string_lossy(), "tokens": tokens(&text), "vectors": embed_changed()}))
}

fn load(c: &Connection, id: &str) -> Res<Note> {
    let p = note_path(c, id)?;
    let text = std::fs::read_to_string(&p).map_err(e)?;
    Ok(Note::parse(id.trim_end_matches(".md"), &p, &text))
}

pub fn link(from: &str, to: &str) -> Res<Value> {
    let c = fresh_db()?;
    let mut a = load(&c, from)?;
    load(&c, to)?;
    let mut l = a.list("links");
    if !l.iter().any(|x| x == to) {
        l.push(to.into());
    }
    a.set("links", list_raw(&l));
    std::fs::write(&a.path, a.render()).map_err(e)?;
    Ok(json!({"from": from, "to": to, "links": l}))
}

/// `old` stops being recalled; it keeps its text, gains `superseded_by` and `valid_to`. `new` gains `supersedes`.
pub fn supersede(old: &str, new: &str) -> Res<Value> {
    if old == new {
        return Err("a note cannot supersede itself".into());
    }
    let c = fresh_db()?;
    let mut o = load(&c, old)?;
    let mut n = load(&c, new)?;
    let prev = o.get("superseded_by");
    if !prev.is_empty() && prev != new {
        return Err(format!("'{old}' is already superseded by '{prev}'; supersede that one instead"));
    }
    o.set("superseded_by", new.into());
    o.set("valid_to", today());
    n.set("supersedes", old.into());
    std::fs::write(&o.path, o.render()).map_err(e)?;
    std::fs::write(&n.path, n.render()).map_err(e)?;
    Ok(json!({"superseded": old, "by": new}))
}

pub fn stats() -> Res<Value> {
    let c = fresh_db()?;
    let mut by_type = serde_json::Map::new();
    let mut st = c.prepare("SELECT type, count(*) FROM notes GROUP BY type ORDER BY 2 DESC").map_err(e)?;
    for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(e)?.flatten() {
        by_type.insert(r.0, json!(r.1));
    }
    let one = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
    let built: i64 =
        c.query_row("SELECT v FROM meta WHERE k='built'", [], |r| r.get::<_, String>(0)).ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    Ok(json!({
        "vault": vault_dir()?.to_string_lossy(), "index": db_path().to_string_lossy(),
        "notes": one("SELECT count(*) FROM notes"), "superseded": one("SELECT count(*) FROM notes WHERE superseded_by <> ''"),
        "entities": one("SELECT count(DISTINCT name) FROM entities"), "links": one("SELECT count(*) FROM links"),
        "body_tokens": one("SELECT coalesce(sum(length(body)),0) FROM notes") / 3, "vectors": one("SELECT count(*) FROM vecs"),
        "index_age_s": store::now() - built, "by_type": by_type,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_helpers() {
        assert_eq!(fold("Sábado Estação"), "sabado estacao");
        assert_eq!(slug("Who is Marlow? (test)"), "who-is-marlow-test");
        assert_eq!(terms("What did Robin decide about Saturday deploys?"), ["robin", "decide", "saturday", "deploys"]);
        assert_eq!(list_val("[a, \"b c\", ]"), ["a", "b c"]);
        let g = parse_synonyms("# c\nRobô bot, x\ncota = quota # note\nalone\n");
        assert_eq!(g, [vec!["robo", "bot"], vec!["cota", "quota"]]);
        assert_eq!(expand(&["robo".into(), "bot".into(), "cota".into()], &g), ["quota"]);
        assert!(pii_check("ping x@example.com today").is_err());
        assert!(pii_check("call +1 (555) 010-1234").is_err());
        assert!(pii_check("key sk-abcdefghijklmnopqrstuv").is_err());
        assert!(pii_check("token a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8").is_err());
        assert!(pii_check("on 2026-11-28 at 10:07, log.md:123, D53, 14 per day, @marlow").is_ok());
        assert!(pii_check("2026-11-28 10:07 | 2026-11-29 08:13 | queue cap 14").is_ok());
        assert!(pii_check("case 2026_report_q3_final_draft_v2_team done").is_ok());
    }

    #[test]
    fn vault_path_rule() {
        assert!(check_vault_path(Path::new("/home/x/.fsx/vault")).is_ok());
        assert!(check_vault_path(Path::new("/home/x/.fsx/vault/people")).is_ok());
        assert!(check_vault_path(Path::new("/home/x/.fsx")).is_err());
        assert!(check_vault_path(Path::new("/home/x/.FSX/agent")).is_err());
        assert!(check_vault_path(Path::new("/home/x/.gnupg/vault")).is_err());
        assert!(check_vault_path(Path::new("/home/x/.fsx/vault/../secrets")).is_err());
        assert!(check_vault_path(Path::new("/data/x/.ssh/vault")).is_err());
        assert!(valid_id("people/marlow").is_ok());
        assert!(valid_id("../.fsx/agent").is_err());
        assert!(valid_id("C:/x").is_err());
    }

    fn add_note(kind: &str, title: &str, summary: &str, body: &str, ents: &[&str], date: &str) -> String {
        let r = add(&AddQ {
            kind: kind.into(),
            title: title.into(),
            summary: summary.into(),
            body: body.into(),
            entities: ents.iter().map(|x| x.to_string()).collect(),
            valid_from: date.into(),
            source: "notes/log.md:1".into(),
            grade: "operator".into(),
            ..Default::default()
        })
        .unwrap();
        r["id"].as_str().unwrap().to_string()
    }

    fn ids(v: &Value) -> Vec<String> {
        v["hits"].as_array().unwrap().iter().map(|h| h["id"].as_str().unwrap().to_string()).collect()
    }

    fn rq(q: &str) -> RecallQ {
        RecallQ { query: q.into(), budget: DEFAULT_BUDGET, limit: 8, kind: None, include_superseded: false, semantic: None }
    }

    /// add, recall (entities, type hint, budget), get, link, supersede, hand edits, PII refusal, and the
    /// vault rule: only `.fsx\vault` is read by mem, and `find` still lists nothing under `.fsx`.
    #[test]
    fn vault_cycle_and_deny_rule() {
        let _env = store::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let l2 = root.path().join(".fsx");
        let vault = l2.join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(l2.join("agent")).unwrap();
        std::fs::write(l2.join("agent/log.md"), "SECRETWORD zebra token").unwrap();
        // SAFETY: every test that touches FSX_HOME / FSX_VAULT holds ENV_LOCK.
        unsafe {
            std::env::set_var("FSX_HOME", home.path());
            std::env::set_var("FSX_VAULT", l2.join("agent"));
        }
        assert!(reindex().is_err(), ".fsx outside vault must be refused");
        unsafe { std::env::set_var("FSX_VAULT", &vault) };

        let marlow = add_note(
            "person",
            "Marlow",
            "Tester of Estação Norte; may ask about the pilot",
            "Marlow is a test contact.",
            &[],
            "2026-11-27",
        );
        assert_eq!(marlow, "people/marlow");
        let d1 = add_note(
            "decision",
            "Saturday deploys paused",
            "No deploys on Saturdays",
            "Robin decided deploys stop on Saturday.",
            &["deploys"],
            "2026-11-20",
        );
        let d2 = add_note(
            "decision",
            "Saturday deploys resume at half volume",
            "Saturday deploys at 50%",
            "Robin decided Saturday deploys run at half volume.",
            &["deploys"],
            "2026-11-27",
        );
        let _l = add_note(
            "lesson",
            "Pilot test with Marlow needs rollback",
            "Always roll back test data",
            "Lesson from the Estação Norte test.",
            &["marlow"],
            "2026-11-28",
        );
        for i in 0..30 {
            add_note("fact", &format!("Filler fact {i} about deploys volume"), &"x".repeat(150), "deploys deploys", &[], "2026-11-01");
        }
        assert!(add_note_err("decision", "Saturday deploys paused", "2026-11-20").contains("exists"));

        // Entity: "who is Marlow" puts their own note first, and notes mentioning them after.
        assert_eq!(ids(&recall(&rq("Marlow")).unwrap())[0], marlow);
        let r = recall(&rq("who is Marlow, what may they ask?")).unwrap();
        let got = ids(&r);
        assert_eq!(got[0], marlow, "{r}");
        assert!(got.iter().take(3).any(|x| x.starts_with("lessons/")), "{r}");
        // Diacritics fold: "Estacao" finds "Estação".
        assert!(ids(&recall(&rq("estacao norte")).unwrap()).contains(&marlow));

        // Type hint + supersede: both decisions match, the newer one wins once the old is superseded.
        let r = recall(&rq("what did Robin decide about Saturday deploys")).unwrap();
        assert!(ids(&r).iter().take(3).any(|x| *x == d1) && ids(&r).iter().take(3).any(|x| *x == d2), "{r}");
        supersede(&d1, &d2).unwrap();
        let r = recall(&rq("what did Robin decide about Saturday deploys")).unwrap();
        assert_eq!(ids(&r)[0], d2, "{r}");
        assert!(!ids(&r).contains(&d1));
        assert_eq!(r["superseded_hidden"], 1);
        let all = recall(&RecallQ { include_superseded: true, ..rq("Saturday deploys paused") }).unwrap();
        assert!(ids(&all).contains(&d1));
        let old = get(std::slice::from_ref(&d1), 4000).unwrap();
        assert!(old["notes"][0]["text"].as_str().unwrap().contains(&format!("superseded_by: {d2}")));
        assert!(supersede(&d1, &marlow).is_err(), "already superseded");

        // Budget: 30 filler facts match "deploys", the answer must stay within the budget.
        let r = recall(&RecallQ { budget: 400, limit: 50, ..rq("deploys volume") }).unwrap();
        assert!(r["tokens"].as_u64().unwrap() <= 400, "{r}");
        assert!(r["more"].as_u64().unwrap() > 0);
        let r = recall(&RecallQ { limit: 50, ..rq("deploys volume") }).unwrap();
        assert!(r["tokens"].as_u64().unwrap() as usize <= DEFAULT_BUDGET, "{r}");

        // Link and get.
        link(&d2, &marlow).unwrap();
        let g = get(std::slice::from_ref(&d2), 4000).unwrap();
        assert!(g["notes"][0]["links"].as_array().unwrap().iter().any(|l| l["dst"] == marlow));
        assert!(get(&["../agent/log".into()], 4000).is_err());
        assert!(get(&["people/nobody".into()], 4000).is_err());

        // A hand-written note is picked up without an explicit reindex.
        std::fs::create_dir_all(vault.join("runbooks")).unwrap();
        std::fs::write(vault.join("runbooks/restart.md"), "---\ntype: runbook\ntitle: Restart the relay\n---\n\nSteps to restart.\n")
            .unwrap();
        assert_eq!(ids(&recall(&rq("restart relay")).unwrap())[0], "runbooks/restart");
        std::fs::write(
            vault.join("REPORT.md"),
            "---
noindex: true
---

restart relay quokka
",
        )
        .unwrap();
        assert!(recall(&rq("quokka")).unwrap()["hits"].as_array().unwrap().is_empty(), "noindex note recalled");

        // PII is refused; nothing from .fsx/agent is ever indexed.
        let pii = add(&AddQ { kind: "person".into(), title: "Someone".into(), body: "mail a@b.com".into(), ..Default::default() });
        assert!(pii.is_err());
        assert!(recall(&rq("SECRETWORD zebra")).unwrap()["hits"].as_array().unwrap().is_empty());
        assert_eq!(stats().unwrap()["superseded"], 1);

        // Entities match on the whole name or its first word only: "whatsapp" (a later word) gives the entity's
        // notes no boost, so the note that is about WhatsApp ranks first.
        let desk = add_note("project", "Wadesk WhatsApp desk", "desk", "The desk.", &[], "2026-11-01");
        let tied = add_note("fact", "Zebra cap note", "cap 25", "Cap is 25.", &["wadesk-whatsapp-desk"], "2026-11-30");
        let plain = add_note("fact", "WhatsApp groups", "whatsapp groups", "WhatsApp groups and WhatsApp stickers.", &[], "2026-11-30");
        let r = recall(&rq("wadesk")).unwrap();
        assert!(ids(&r).contains(&desk) && ids(&r).contains(&tied), "{r}");
        let r = recall(&rq("whatsapp")).unwrap();
        assert_eq!(ids(&r)[0], plain, "{r}");

        // Synonyms: `_design/synonyms.txt` bridges words across languages for FTS and entity matching.
        let q = add_note("fact", "Buffer quota resets 22/12", "posts wait", "Quota is used up.", &[], "2026-11-30");
        assert!(recall(&rq("cota")).unwrap()["hits"].as_array().unwrap().is_empty());
        std::fs::create_dir_all(vault.join("_design")).unwrap();
        std::fs::write(vault.join("_design/synonyms.txt"), "# pt en\ncota quota\nmesa desk\n").unwrap();
        let r = recall(&rq("cota")).unwrap();
        assert_eq!(ids(&r)[0], q, "{r}");
        assert_eq!(r["expanded"], json!(["quota"]));
        assert!(ids(&recall(&rq("mesa")).unwrap()).contains(&tied), "synonym reaches the entity");
        std::fs::remove_file(vault.join("_design/synonyms.txt")).unwrap();

        // File listings still hide all of .fsx, vault included.
        store::scan(root.path(), crate::walk::Mode::Exact).unwrap();
        let f =
            store::find(&store::FindQ { under: root.path().into(), name: Some("*.md".into()), limit: 100, ..Default::default() }).unwrap();
        assert_eq!(f["matched"], 0, "{f}");
        assert!(f["hidden_by_deny_list"].as_u64().unwrap() >= 30);
        unsafe { std::env::remove_var("FSX_VAULT") };
    }

    /// Semantic recall: missing model or `semantic = false` gives the FTS-only answer byte for byte; with the model
    /// a paraphrase with no shared word is found through the vector list; vectors follow edits, supersede, deletes
    /// and model settings.
    #[test]
    fn semantic_recall() {
        let _env = store::ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let vault = root.path().join(".fsx").join("vault");
        std::fs::create_dir_all(vault.join("_design")).unwrap();
        // SAFETY: every test that touches FSX_HOME / FSX_VAULT holds ENV_LOCK.
        unsafe {
            std::env::set_var("FSX_HOME", home.path());
            std::env::set_var("FSX_VAULT", &vault);
        }
        let cfg = vault.join("_design/mem.toml");
        std::fs::write(&cfg, "model = test/tiny\n").unwrap();
        let price = add_note("decision", "Bakery prices", "pilot 40", "The bakery pilot costs 40.", &[], "2026-11-27");
        let sat = add_note("decision", "No deploys on Saturday", "weekend rest", "Saturday has no deploys.", &[], "2026-11-27");
        let _f = add_note("fact", "Garden list", "gardens in town", "A list of gardens.", &[], "2026-11-01");
        let v = add_note_raw("lesson", "Saturday lesson")["vectors"].as_str().unwrap().to_string();
        assert!(v.starts_with("skipped: model file missing:") && v.ends_with("(run `fsx mem model pull`)"), "{v}");

        // 1. No model files: same answer as semantic off, no `semantic` field.
        let qs = ["bakery pilot price", "saturday deploys", "gardens"];
        let no_model: Vec<String> = qs.iter().map(|q| recall(&rq(q)).unwrap().to_string()).collect();
        assert!(recall(&rq("padaria")).unwrap()["hits"].as_array().unwrap().is_empty());
        crate::embed::tests::write_test_model(
            &home.path().join("models/test__tiny"),
            &[&["bakery", "padaria"], &["saturday", "fim"], &["garden", "gardens"]],
        );
        for (q, want) in qs.iter().zip(&no_model) {
            let off = recall(&RecallQ { semantic: Some(false), ..rq(q) }).unwrap().to_string();
            assert_eq!(&off, want, "semantic off must equal the no-model answer");
            assert!(!off.contains("\"semantic\""));
        }
        std::fs::write(&cfg, "model = test/tiny\nsemantic = false\n").unwrap();
        for (q, want) in qs.iter().zip(&no_model) {
            assert_eq!(&recall(&rq(q)).unwrap().to_string(), want, "mem.toml semantic = false");
        }
        assert_eq!(stats().unwrap()["vectors"], 0, "off: nothing embedded");

        // 2. On: the paraphrase shares no word with the note, the vector list finds it; fused with FTS otherwise.
        std::fs::write(&cfg, "model = test/tiny\n").unwrap();
        let r = recall(&rq("padaria")).unwrap();
        assert_eq!(ids(&r)[0], price, "{r}");
        assert_eq!(r["semantic"], "tiny");
        assert_eq!(ids(&recall(&rq("bakery pilot price")).unwrap())[0], price);
        let r = recall(&rq("fim de semana")).unwrap();
        assert!(ids(&r).iter().take(2).any(|x| *x == sat), "{r}");
        let notes = stats().unwrap()["notes"].as_i64().unwrap();
        assert_eq!(stats().unwrap()["vectors"].as_i64().unwrap(), notes, "every note has a vector");

        // 3. Refresh: unchanged notes are not re-embedded; a hand edit, a supersede and a delete are followed.
        let mut m = crate::embed::Model::open(&crate::embed::load_cfg().0).unwrap();
        assert_eq!(crate::embed::refresh(&fresh_db().unwrap(), &mut m).unwrap(), 0);
        let vec_of = |id: &str| fresh_db().unwrap().query_row("SELECT v FROM vecs WHERE id = ?1", [id], |r| r.get::<_, Vec<u8>>(0)).ok();
        let before = vec_of(&price).unwrap();
        let p = vault.join(format!("{price}.md"));
        let t = std::fs::read_to_string(&p).unwrap().replace("The bakery pilot costs 40.", "Saturday saturday saturday.");
        std::fs::write(&p, t).unwrap();
        assert!(recall(&rq("gardens")).is_ok());
        assert_ne!(vec_of(&price).unwrap(), before, "edited note re-embedded at recall");
        assert_eq!(crate::embed::refresh(&fresh_db().unwrap(), &mut m).unwrap(), 0);
        let new_sat = add_note("decision", "Saturday deploys at half volume", "weekend half", "Saturday runs at half.", &[], "2026-11-28");
        assert!(vec_of(&new_sat).is_some(), "add embeds the new note");
        supersede(&sat, &new_sat).unwrap();
        let r = recall(&rq("fim de semana")).unwrap();
        assert!(!ids(&r).contains(&sat), "superseded note must stay hidden even when its vector matches: {r}");
        assert!(ids(&r).contains(&new_sat), "{r}");
        let mut near = |all: bool| crate::embed::nearest(&fresh_db().unwrap(), &mut m, "fim de semana", &crate::embed::load_cfg().0, all).unwrap();
        assert!(!near(false).iter().any(|(id, _)| *id == sat), "superseded notes take no vector slot");
        assert!(near(true).iter().any(|(id, _)| *id == sat));
        std::fs::remove_file(vault.join(format!("{sat}.md"))).unwrap();
        let out = reindex_cmd().unwrap();
        assert!(out["vectors"].as_str().unwrap().starts_with("0 embedded"), "{out}");
        assert!(vec_of(&sat).is_none(), "deleted note's vector dropped");
        std::fs::write(&cfg, "model = test/tiny\nmax_tokens = 64\n").unwrap();
        let n = stats().unwrap()["notes"].as_i64().unwrap() as usize;
        assert_eq!(
            crate::embed::refresh(&fresh_db().unwrap(), &mut crate::embed::Model::open(&crate::embed::load_cfg().0).unwrap()).unwrap(),
            n,
            "a model setting change re-embeds all"
        );

        // A broken model file: recall falls back to FTS only, never errors.
        std::fs::write(home.path().join("models/test__tiny/model.safetensors"), b"junk").unwrap();
        let r = recall(&rq("bakery")).unwrap();
        assert!(r.get("semantic").is_none(), "{r}");
        assert!(crate::embed::status(None).unwrap()["ready"] == false);
        unsafe { std::env::remove_var("FSX_VAULT") };
    }

    fn add_note_raw(kind: &str, title: &str) -> Value {
        add(&AddQ { kind: kind.into(), title: title.into(), valid_from: "2026-11-28".into(), ..Default::default() }).unwrap()
    }

    fn add_note_err(kind: &str, title: &str, date: &str) -> String {
        add(&AddQ { kind: kind.into(), title: title.into(), valid_from: date.into(), ..Default::default() }).unwrap_err()
    }

    #[test]
    fn note_roundtrip() {
        let n = Note::parse(
            "decisions/x",
            Path::new("x.md"),
            "---\ntype: decision\ntitle: \"A: b\"\ntags: [x, y]\n---\n\n# Head\n\nFirst line.\n",
        );
        assert_eq!(n.title(), "A: b");
        assert_eq!(n.list("tags"), ["x", "y"]);
        assert_eq!(n.summary(), "First line.");
        let again = Note::parse("decisions/x", Path::new("x.md"), &n.render());
        assert_eq!(again.meta, n.meta);
        assert_eq!(again.body.trim(), n.body.trim());
    }
}
