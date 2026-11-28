//! Persistent index: one SQLite DB per scanned root, plus queries that return small JSON.
//!
//! DBs live in `%LOCALAPPDATA%\fsx` on Windows and `~/.local/share/fsx` elsewhere (override with `FSX_HOME`).
//! A scan writes a fresh DB to a
//! temp file and renames it over the old one, so readers never see a half-written index.
//! Full hashes from the previous DB are carried over for files whose (path, size, mtime) did
//! not change, so `dups` only re-reads new or changed files.
use crate::{hash, walk};
use rusqlite::types::Value as Sql;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub type Res<T> = Result<T, String>;

/// Tests that set FSX_HOME / FSX_VAULT hold this, so they do not race (env is process-wide).
#[cfg(test)]
pub(crate) static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn e<E: std::fmt::Display>(x: E) -> String {
    x.to_string()
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("FSX_HOME") {
        return PathBuf::from(p);
    }
    // Windows: %LOCALAPPDATA%\fsx. Elsewhere: $XDG_DATA_HOME/fsx, else ~/.local/share/fsx.
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("fsx")
}

/// Path separator used in stored keys: `\` on Windows, `/` elsewhere.
pub const SEP: char = std::path::MAIN_SEPARATOR;

/// Absolute path with the platform separator and no trailing separator, except a root (`D:\` or `/`).
pub fn norm(p: &Path) -> String {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut s = abs.to_string_lossy().into_owned();
    if cfg!(windows) {
        s = s.replace('/', "\\");
    }
    let root_len = if cfg!(windows) { 3 } else { 1 };
    while s.len() > root_len && s.ends_with(SEP) {
        s.pop();
    }
    if cfg!(windows) && s.len() == 2 && s.ends_with(':') {
        s.push(SEP);
    }
    s
}

/// `[prefix, end)` selects every lowercased path strictly below `key`: the byte after the separator
/// (`]` after `\`, `0` after `/`) closes the range.
fn subtree(key: &str) -> (String, String) {
    let prefix = if key.ends_with(SEP) { key.to_string() } else { format!("{key}{SEP}") };
    let end = format!("{}{}", &prefix[..prefix.len() - 1], char::from(SEP as u8 + 1));
    (prefix, end)
}

fn join(dir: &str, name: &str) -> String {
    if dir.ends_with(SEP) {
        format!("{dir}{name}")
    } else {
        format!("{dir}{SEP}{name}")
    }
}

/// `full` relative to `base` (both as stored), or `full` itself if it is not below `base`.
fn rel<'a>(base: &str, full: &'a str) -> &'a str {
    let b = if base.ends_with(SEP) { base.len() } else { base.len() + 1 };
    if full.len() > b && full[..base.len()].eq_ignore_ascii_case(base) {
        &full[b..]
    } else {
        full
    }
}

/// Folders that hold keys and credentials: hidden from listings, and never accepted as (part of) a vault path.
pub const SECRET_DIRS: &[&str] = &[".ssh", ".gnupg"];

/// The folder under the home directory that holds the memory vault (`~/.fsx/vault`). Hidden from listings, so
/// notes about people and decisions never show up in `find` or `du` results.
pub const VAULT_HOME: &str = ".fsx";

/// Directory names never listed in results (they still count in folder totals).
/// Defaults: `.ssh`, `.gnupg`, `.fsx`, plus `FSX_DENY` (semicolon separated, case-insensitive),
/// e.g. `FSX_DENY=.aws;secrets`.
pub fn deny_list() -> Vec<String> {
    let mut v: Vec<String> = SECRET_DIRS.iter().chain(&[VAULT_HOME]).map(|s| s.to_string()).collect();
    if let Ok(x) = std::env::var("FSX_DENY") {
        v.extend(x.split(';').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()));
    }
    v
}

/// SQL fragment excluding denied directories on column `col` (a lowercased dir path), and its params.
fn deny_sql(col: &str) -> (String, Vec<Sql>) {
    let d = deny_list();
    let sql = d.iter().map(|_| format!(" AND instr({col} || '{SEP}', ?) = 0")).collect();
    (sql, d.into_iter().map(|n| Sql::Text(format!("{SEP}{n}{SEP}"))).collect())
}

fn db_path(root_norm: &str) -> PathBuf {
    let s: String = root_norm.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    data_dir().join(format!("{}.db", s.trim_end_matches('_')))
}

fn status_code(s: walk::Status) -> i64 {
    match s {
        walk::Status::Complete => 0,
        walk::Status::Cut => 1,
        walk::Status::Stalled => 2,
        walk::Status::Skipped => 3,
    }
}

pub fn human(b: i64) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        format!("{b} B")
    }
}

/// Unix seconds -> `YYYY-MM-DD HH:MM` (UTC).
pub fn date(t: i64) -> String {
    let (days, secs) = (t.div_euclid(86400), t.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// `7d`, `12h`, `30m`, `2w` (ago), `2026-10-01[ HH:MM]` (UTC), or unix seconds.
pub fn parse_time(s: &str) -> Res<i64> {
    let s = s.trim();
    let bad = || format!("bad time '{s}': use 7d, 12h, 30m, 2w, YYYY-MM-DD[ HH:MM] or unix seconds");
    if let Some(unit) = s.chars().last().filter(|c| "dhmw".contains(*c)) {
        if let Ok(n) = s[..s.len() - 1].parse::<f64>() {
            let mul = match unit {
                'w' => 604800.0,
                'd' => 86400.0,
                'h' => 3600.0,
                _ => 60.0,
            };
            return Ok(now() - (n * mul) as i64);
        }
    }
    if s.bytes().all(|b| b.is_ascii_digit()) && s.len() >= 9 {
        return s.parse().map_err(|_| bad());
    }
    let (day, time) = s.split_once([' ', 'T']).unwrap_or((s, "00:00"));
    let p: Vec<i64> = day.split('-').map(|x| x.parse().map_err(|_| bad())).collect::<Res<_>>()?;
    let t: Vec<i64> = time.split(':').take(2).map(|x| x.parse().map_err(|_| bad())).collect::<Res<_>>()?;
    if p.len() != 3 || t.is_empty() {
        return Err(bad());
    }
    Ok(days_from_civil(p[0], p[1], p[2]) * 86400 + t[0] * 3600 + t.get(1).copied().unwrap_or(0) * 60)
}

/// `1048576`, `500KB`, `1.5GB`, `20M` (decimal units, like the rest of the output).
pub fn parse_size(s: &str) -> Res<u64> {
    let l = s.trim().to_lowercase();
    let l = l.trim_end_matches('b').trim_end_matches('i');
    let (num, mul) = match l.chars().last() {
        Some('k') => (&l[..l.len() - 1], 1e3),
        Some('m') => (&l[..l.len() - 1], 1e6),
        Some('g') => (&l[..l.len() - 1], 1e9),
        Some('t') => (&l[..l.len() - 1], 1e12),
        _ => (l, 1.0),
    };
    num.trim().parse::<f64>().map(|n| (n * mul) as u64).map_err(|_| format!("bad size '{s}': use e.g. 500KB, 20MB, 1.5GB"))
}

// ---------------------------------------------------------------- scan

pub fn scan(root: &Path, mode: walk::Mode) -> Res<Value> {
    let root_s = norm(root);
    let rootp = PathBuf::from(&root_s);
    if !rootp.is_dir() {
        return Err(format!("{root_s} is not a readable directory"));
    }
    std::fs::create_dir_all(data_dir()).map_err(e)?;
    let db = db_path(&root_s);
    let tmp = db.with_extension("db.tmp");
    let _ = std::fs::remove_file(&tmp);

    let t0 = Instant::now();
    let idx = walk::scan(&rootp, mode);
    let walk_s = t0.elapsed().as_secs_f64();
    let ru = idx.rollup();
    let cuts = idx.cut_report(&ru);

    let t1 = Instant::now();
    let mut c = Connection::open(&tmp).map_err(e)?;
    c.execute_batch(
        "PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA temp_store=MEMORY;
         CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT);
         CREATE TABLE dirs(id INTEGER PRIMARY KEY, parent INTEGER, path TEXT, pkey TEXT, depth INTEGER,
                           bytes INTEGER, files INTEGER, status INTEGER, list_ns INTEGER);
         CREATE TABLE files(dir INTEGER, name TEXT, size INTEGER, mtime INTEGER, ctime INTEGER,
                            attrs INTEGER, ext TEXT, hash TEXT);",
    )
    .map_err(e)?;
    let tx = c.transaction().map_err(e)?;
    {
        // Parent ids are always lower than child ids, so each parent path exists before its children.
        let mut paths: Vec<String> = Vec::with_capacity(idx.dirs.len());
        let mut sd = tx.prepare("INSERT INTO dirs VALUES(?,?,?,?,?,?,?,?,?)").map_err(e)?;
        for (id, d) in idx.dirs.iter().enumerate() {
            let (p, parent) = if d.parent == walk::NO_PARENT {
                (root_s.clone(), -1)
            } else {
                (join(&paths[d.parent as usize], &d.name.to_string_lossy()), d.parent as i64)
            };
            sd.execute(params![
                id as i64,
                parent,
                p,
                p.to_lowercase(),
                ru.depth[id] as i64,
                ru.bytes[id] as i64,
                ru.files[id] as i64,
                status_code(d.status),
                d.list_ns as i64
            ])
            .map_err(e)?;
            paths.push(p);
        }
        let mut sf = tx.prepare("INSERT INTO files VALUES(?,?,?,?,?,?,?,NULL)").map_err(e)?;
        for f in &idx.files {
            let ext = Path::new(&*f.name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            sf.execute(params![f.dir as i64, f.name.to_string_lossy(), f.size as i64, f.mtime, f.ctime, f.attrs as i64, ext]).map_err(e)?;
        }
    }
    tx.commit().map_err(e)?;
    c.execute_batch(
        "CREATE INDEX dirs_pkey ON dirs(pkey); CREATE INDEX dirs_parent ON dirs(parent); CREATE INDEX files_dir ON files(dir);
         CREATE INDEX files_size ON files(size); CREATE INDEX files_mtime ON files(mtime);
         CREATE INDEX files_ext ON files(ext);
         PRAGMA analysis_limit = 2000; ANALYZE;",
    )
    .map_err(e)?;

    let (mut carried, mut prev_files) = (0usize, None::<i64>);
    if db.exists() {
        c.execute("ATTACH DATABASE ?1 AS old", params![db.to_string_lossy()]).map_err(e)?;
        let has: i64 = c.query_row("SELECT count(*) FROM old.sqlite_master WHERE name IN ('files','meta')", [], |r| r.get(0)).unwrap_or(0);
        if has == 2 {
            prev_files =
                c.query_row("SELECT v FROM old.meta WHERE k='files'", [], |r| r.get::<_, String>(0)).ok().and_then(|v| v.parse().ok());
            carried = c
                .execute(
                    "UPDATE files SET hash = o.hash
                     FROM (SELECT d.pkey AS pk, f.name AS name, f.size AS size, f.mtime AS mtime, f.hash AS hash
                           FROM old.files f JOIN old.dirs d ON d.id = f.dir WHERE f.hash IS NOT NULL) AS o,
                          dirs AS nd
                     WHERE nd.id = files.dir AND nd.pkey = o.pk AND files.name = o.name
                       AND files.size = o.size AND files.mtime = o.mtime",
                    [],
                )
                .map_err(e)?;
        }
        c.execute_batch("DETACH DATABASE old").map_err(e)?;
    }

    let cut_paths: Vec<String> = cuts.iter().take(20).map(|r| idx.dir_path(r.dir).display().to_string()).collect();
    let bytes = idx.total_bytes() as i64;
    let meta: Vec<(&str, String)> = vec![
        ("root", root_s.clone()),
        ("root_key", root_s.to_lowercase()),
        ("scanned_at", now().to_string()),
        ("mode", format!("{mode:?}").to_lowercase()),
        ("walk_s", format!("{walk_s:.2}")),
        ("files", idx.files.len().to_string()),
        ("dirs", idx.dirs.len().to_string()),
        ("bytes", bytes.to_string()),
        ("errors", idx.counters.errors.to_string()),
        ("cut_count", cuts.len().to_string()),
        ("cuts", serde_json::to_string(&cut_paths).map_err(e)?),
    ];
    for (k, v) in &meta {
        c.execute("INSERT INTO meta VALUES(?1, ?2)", params![k, v]).map_err(e)?;
    }
    drop(c);
    std::fs::rename(&tmp, &db).map_err(|x| format!("could not replace {} (is it open?): {x}", db.display()))?;

    let mut out = json!({
        "root": root_s, "files": idx.files.len(), "dirs": idx.dirs.len(), "size": human(bytes),
        "errors": idx.counters.errors, "walk_s": (walk_s * 100.0).round() / 100.0,
        "store_s": (t1.elapsed().as_secs_f64() * 100.0).round() / 100.0,
        "hashes_kept": carried, "cut_dirs": cuts.len(), "db": db.display().to_string(),
    });
    if let Some(p) = prev_files {
        out["files_delta"] = json!(idx.files.len() as i64 - p);
    }
    if !cut_paths.is_empty() {
        out["cuts"] = json!(cut_paths);
    }
    Ok(out)
}

// ---------------------------------------------------------------- open

struct Ix {
    conn: Connection,
    meta: HashMap<String, String>,
}

impl Ix {
    fn m(&self, k: &str) -> &str {
        self.meta.get(k).map(String::as_str).unwrap_or("")
    }
    fn mi(&self, k: &str) -> i64 {
        self.m(k).parse().unwrap_or(0)
    }
    /// Freshness and completeness, attached to every answer.
    fn head(&self) -> Value {
        let age = now() - self.mi("scanned_at");
        let mut h = json!({"root": self.m("root"), "index_age_s": age, "cut_dirs": self.mi("cut_count")});
        if self.mi("cut_count") > 0 {
            h["partial"] = json!(true);
        }
        if age > 86400 {
            h["hint"] = json!(format!("index is {} h old; rescan with fsx scan \"{}\"", age / 3600, self.m("root")));
        }
        h
    }
}

fn read_meta(c: &Connection) -> Res<HashMap<String, String>> {
    let mut st = c.prepare("SELECT k, v FROM meta").map_err(e)?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
    rows.collect::<Result<_, _>>().map_err(e)
}

fn all_indexes() -> Vec<(PathBuf, HashMap<String, String>)> {
    let Ok(rd) = std::fs::read_dir(data_dir()) else {
        return Vec::new();
    };
    rd.flatten()
        .map(|d| d.path())
        .filter(|p| p.extension().is_some_and(|x| x == "db"))
        .filter_map(|p| {
            let c = Connection::open(&p).ok()?;
            let m = read_meta(&c).ok()?;
            Some((p, m))
        })
        .collect()
}

/// The index whose root is the deepest ancestor of `path` (or `path` itself), and `path` normalized.
fn open_for(path: &Path) -> Res<(Ix, String)> {
    let p = norm(path);
    let k = p.to_lowercase();
    let best = all_indexes()
        .into_iter()
        .filter(|(_, m)| m.get("root_key").is_some_and(|rk| k == *rk || k.starts_with(&subtree(rk).0)))
        .max_by_key(|(_, m)| m["root_key"].len());
    let Some((db, meta)) = best else {
        return Err(format!("{p} is not indexed. Run: fsx scan \"{p}\" (or scan its drive root)"));
    };
    let conn = Connection::open(&db).map_err(e)?;
    conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(e)?;
    Ok((Ix { conn, meta }, p))
}

/// SQL condition selecting a dir row `col` equal to or below `key`, with its params.
fn under_sql(col: &str, key: &str) -> (String, Vec<Sql>) {
    let (pre, end) = subtree(key);
    (format!("({col} = ? OR ({col} >= ? AND {col} < ?))"), vec![Sql::Text(key.into()), Sql::Text(pre), Sql::Text(end)])
}

// ---------------------------------------------------------------- queries

pub fn du(path: &Path, depth: u32, top: usize) -> Res<Value> {
    let (ix, p) = open_for(path)?;
    let k = p.to_lowercase();
    let base: Option<(i64, String, i64, i64)> = ix
        .conn
        .query_row("SELECT id, path, bytes, files FROM dirs WHERE pkey = ?1", [&k], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()
        .map_err(e)?;
    let Some((id0, bp, b0, f0)) = base else {
        return Err(format!("{p} is not a directory in the index of {} (rescan if it is new)", ix.m("root")));
    };
    // Walk down from the base through the parent index: touches only the rows within `depth`,
    // instead of every directory below the base (79k under a projects folder full of node_modules).
    // CROSS JOIN pins t as the outer loop; otherwise SQLite may scan all of dirs per step.
    let (dsql, dpar) = deny_sql("d.pkey");
    let cte = "WITH RECURSIVE t(id, lvl) AS (SELECT ?, 0 UNION ALL \
               SELECT d.id, t.lvl + 1 FROM t CROSS JOIN dirs d WHERE d.parent = t.id AND t.lvl < ?)";
    let cond = format!("FROM t CROSS JOIN dirs d WHERE d.id = t.id AND t.lvl > 0{dsql}");
    let mut par = vec![Sql::Integer(id0), Sql::Integer(depth.max(1) as i64)];
    par.extend(dpar);
    let total: i64 = ix.conn.query_row(&format!("{cte} SELECT count(*) {cond}"), params_from_iter(par.iter()), |r| r.get(0)).map_err(e)?;
    par.push(Sql::Integer(top as i64));
    let mut st = ix.conn.prepare(&format!("{cte} SELECT d.path, d.bytes, d.files {cond} ORDER BY d.bytes DESC LIMIT ?")).map_err(e)?;
    let rows: Vec<Value> = st
        .query_map(params_from_iter(par.iter()), |r| {
            let (p, b, f): (String, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
            Ok(json!({"dir": rel(&bp, &p), "size": human(b), "bytes": b, "files": f}))
        })
        .map_err(e)?
        .collect::<Result<_, _>>()
        .map_err(e)?;
    let mut out = ix.head();
    out["path"] = json!(bp);
    out["size"] = json!(human(b0));
    out["bytes"] = json!(b0);
    out["files"] = json!(f0);
    out["more"] = json!(total - rows.len() as i64);
    out["dirs"] = json!(rows);
    Ok(out)
}

#[derive(Default)]
pub struct FindQ {
    pub under: PathBuf,
    pub name: Option<String>,
    pub ext: Option<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    /// Unix seconds. With `changed`, compared to max(mtime, ctime) so copied-in files count.
    pub newer: Option<i64>,
    pub older: Option<i64>,
    pub changed: bool,
    /// size | recent | name
    pub sort: String,
    pub limit: usize,
}

fn like_pattern(g: &str) -> String {
    let mut s = String::new();
    for ch in g.chars() {
        match ch {
            '*' => s.push('%'),
            '?' => s.push('_'),
            '%' | '_' | '^' => {
                s.push('^');
                s.push(ch)
            }
            c => s.push(c),
        }
    }
    if g.contains(['*', '?']) {
        s
    } else {
        format!("%{s}%")
    }
}

pub fn find(q: &FindQ) -> Res<Value> {
    let (ix, p) = open_for(&q.under)?;
    let k = p.to_lowercase();
    let (mut cond, mut par) = under_sql("d.pkey", &k);
    let (dsql, dpar) = deny_sql("d.pkey");
    let t = if q.changed { "max(f.mtime, f.ctime)" } else { "f.mtime" };
    if let Some(n) = &q.name {
        // `*.ext` is an extension filter: it can use the ext index instead of scanning every name.
        match n.strip_prefix("*.").filter(|x| !x.is_empty() && !x.contains(['*', '?', '.'])) {
            Some(x) => {
                cond += " AND f.ext = ?";
                par.push(Sql::Text(x.to_lowercase()));
            }
            None => {
                cond += " AND f.name LIKE ? ESCAPE '^'";
                par.push(Sql::Text(like_pattern(n)));
            }
        }
    }
    if let Some(x) = &q.ext {
        let exts: Vec<String> = x.split(',').map(|s| s.trim().trim_start_matches('.').to_lowercase()).filter(|s| !s.is_empty()).collect();
        cond += &format!(" AND f.ext IN ({})", vec!["?"; exts.len()].join(","));
        par.extend(exts.into_iter().map(Sql::Text));
    }
    for (v, op) in [(q.min_size, ">="), (q.max_size, "<=")] {
        if let Some(v) = v {
            cond += &format!(" AND f.size {op} ?");
            par.push(Sql::Integer(v as i64));
        }
    }
    for (v, op) in [(q.newer, ">="), (q.older, "<")] {
        if let Some(v) = v {
            cond += &format!(" AND {t} {op} ?");
            par.push(Sql::Integer(v));
        }
    }
    let hidden_par = par.clone();
    let hidden_cond = cond.clone();
    cond += &dsql;
    par.extend(dpar);
    let from = "FROM files f JOIN dirs d ON d.id = f.dir";
    let count = |c: &str, p: &[Sql]| -> Res<i64> {
        ix.conn.query_row(&format!("SELECT count(*), 0 {from} WHERE {c}"), params_from_iter(p.iter()), |r| r.get(0)).map_err(e)
    };
    let total = count(&cond, &par)?;
    // The second count (without the deny filter) only runs if a denied folder exists below `p`.
    let (ucond, mut upar) = under_sql("pkey", &k);
    let deny = deny_list();
    let any = deny.iter().map(|_| format!("instr(pkey || '{SEP}', ?) > 0")).collect::<Vec<_>>().join(" OR ");
    upar.extend(deny.into_iter().map(|n| Sql::Text(format!("{SEP}{n}{SEP}"))));
    let has_denied: bool = ix
        .conn
        .query_row(&format!("SELECT EXISTS(SELECT 1 FROM dirs WHERE {ucond} AND ({any}))"), params_from_iter(upar.iter()), |r| r.get(0))
        .map_err(e)?;
    let hidden = if has_denied { count(&hidden_cond, &hidden_par)? - total } else { 0 };
    let order = match q.sort.as_str() {
        "recent" => format!("{t} DESC"),
        "name" => "f.name".into(),
        _ => "f.size DESC".into(),
    };
    par.push(Sql::Integer(q.limit.max(1) as i64));
    let sql = format!("SELECT d.path, f.name, f.size, {t} {from} WHERE {cond} ORDER BY {order} LIMIT ?");
    let mut st = ix.conn.prepare(&sql).map_err(e)?;
    let rows: Vec<Value> = st
        .query_map(params_from_iter(par.iter()), |r| {
            let (d, n, s, m): (String, String, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
            let full = join(&d, &n);
            Ok(json!({"path": rel(&p, &full), "size": human(s), "bytes": s, "time": date(m)}))
        })
        .map_err(e)?
        .collect::<Result<_, _>>()
        .map_err(e)?;
    let mut out = ix.head();
    out["under"] = json!(p);
    out["matched"] = json!(total);
    out["more"] = json!(total - rows.len() as i64);
    if hidden > 0 {
        out["hidden_by_deny_list"] = json!(hidden);
    }
    out["files"] = json!(rows);
    Ok(out)
}

pub fn since(when: i64, under: &Path, limit: usize) -> Res<Value> {
    find(&FindQ { under: under.into(), newer: Some(when), changed: true, sort: "recent".into(), limit, ..Default::default() })
}

pub fn dups(under: &Path, min_size: u64, top: usize, threads: usize) -> Res<Value> {
    let t0 = Instant::now();
    let (ix, p) = open_for(under)?;
    let k = p.to_lowercase();
    let (mut cond, mut par) = under_sql("d.pkey", &k);
    let (dsql, dpar) = deny_sql("d.pkey");
    cond += &dsql;
    par.extend(dpar);
    cond += " AND f.size >= ?";
    par.push(Sql::Integer(min_size.max(1) as i64));
    struct Row {
        rowid: i64,
        dir: String,
        name: String,
        size: i64,
        hash: Option<String>,
    }
    let mut st = ix
        .conn
        .prepare(&format!("SELECT f.rowid, d.path, f.name, f.size, f.hash FROM files f JOIN dirs d ON d.id = f.dir WHERE {cond}"))
        .map_err(e)?;
    let all: Vec<Row> = st
        .query_map(params_from_iter(par.iter()), |r| {
            Ok(Row { rowid: r.get(0)?, dir: r.get(1)?, name: r.get(2)?, size: r.get(3)?, hash: r.get(4)? })
        })
        .map_err(e)?
        .collect::<Result<_, _>>()
        .map_err(e)?;
    drop(st);
    let mut by_size: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, r) in all.iter().enumerate() {
        by_size.entry(r.size).or_default().push(i);
    }
    let mut rows = all;
    // Size groups where some member has no stored hash go through the walker's hasher.
    // shortcut: only full hashes are stored, so a file whose head+tail already differs from its
    // same-size peers is re-read (128 KB) on every call; store the partial hash too if that shows up in timings.
    let need: Vec<usize> =
        by_size.values().filter(|v| v.len() > 1 && v.iter().any(|&i| rows[i].hash.is_none())).flatten().copied().collect();
    let cached = by_size.values().filter(|v| v.len() > 1).flatten().filter(|&&i| rows[i].hash.is_some()).count();
    let (mut hashed, mut errors) = (0usize, 0u64);
    if !need.is_empty() {
        let mut dir_ids: HashMap<&str, u32> = HashMap::new();
        let mut idx = walk::Index { dirs: Vec::new(), files: Vec::new(), counters: Default::default(), baseline_ns: 0 };
        for &i in &need {
            let r = &rows[i];
            let id = *dir_ids.entry(r.dir.as_str()).or_insert_with(|| {
                idx.dirs.push(walk::DirNode {
                    parent: walk::NO_PARENT,
                    attrs: 0,
                    list_ns: 0,
                    entries: 0,
                    status: walk::Status::Complete,
                    name: std::ffi::OsString::from(&r.dir).into_boxed_os_str(),
                });
                idx.dirs.len() as u32 - 1
            });
            idx.files.push(walk::FileRow {
                dir: id,
                name: std::ffi::OsString::from(&r.name).into_boxed_os_str(),
                size: r.size as u64,
                mtime: 0,
                ctime: 0,
                attrs: 0,
            });
        }
        let out = hash::find_dups(&idx, &hash::Opts { threads: threads.max(1), min_bytes: 1, all: false });
        errors = out.stats.errors;
        let tx = ix.conn.unchecked_transaction().map_err(e)?;
        {
            let mut up = tx.prepare("UPDATE files SET hash = ?1 WHERE rowid = ?2").map_err(e)?;
            for (j, h) in out.hashes.iter().enumerate() {
                if let Some(h) = h {
                    let r = &mut rows[need[j]];
                    let hex = h.to_hex().to_string();
                    up.execute(params![hex, r.rowid]).map_err(e)?;
                    r.hash = Some(hex);
                    hashed += 1;
                }
            }
        }
        tx.commit().map_err(e)?;
    }
    let mut groups: HashMap<(i64, &str), Vec<usize>> = HashMap::new();
    for v in by_size.values().filter(|v| v.len() > 1) {
        for &i in v {
            if let Some(h) = &rows[i].hash {
                groups.entry((rows[i].size, h.as_str())).or_default().push(i);
            }
        }
    }
    let mut g: Vec<(i64, Vec<usize>)> = groups.into_iter().filter(|(_, v)| v.len() > 1).map(|((s, _), v)| (s, v)).collect();
    g.sort_by_key(|(s, v)| std::cmp::Reverse(s * (v.len() as i64 - 1)));
    let reclaim: i64 = g.iter().map(|(s, v)| s * (v.len() as i64 - 1)).sum();
    let list: Vec<Value> = g
        .iter()
        .take(top)
        .map(|(s, v)| {
            let paths: Vec<String> = v.iter().take(5).map(|&i| rel(&p, &join(&rows[i].dir, &rows[i].name)).to_string()).collect();
            json!({"copies": v.len(), "size": human(*s), "reclaimable": human(s * (v.len() as i64 - 1)), "paths": paths})
        })
        .collect();
    let mut out = ix.head();
    out["under"] = json!(p);
    out["min_size"] = json!(human(min_size as i64));
    out["groups"] = json!(g.len());
    out["reclaimable"] = json!(human(reclaim));
    out["reclaimable_bytes"] = json!(reclaim);
    out["hashed_now"] = json!(hashed);
    out["hashes_cached"] = json!(cached);
    if errors > 0 {
        out["read_errors"] = json!(errors);
    }
    out["secs"] = json!((t0.elapsed().as_secs_f64() * 10.0).round() / 10.0);
    out["more"] = json!(g.len().saturating_sub(top));
    out["top"] = json!(list);
    Ok(out)
}

pub fn status() -> Res<Value> {
    let mut v: Vec<Value> = all_indexes()
        .into_iter()
        .map(|(db, m)| {
            let g = |k: &str| m.get(k).cloned().unwrap_or_default();
            let gi = |k: &str| g(k).parse::<i64>().unwrap_or(0);
            json!({
                "root": g("root"), "age_h": ((now() - gi("scanned_at")) as f64 / 360.0).round() / 10.0,
                "scanned": date(gi("scanned_at")), "files": gi("files"), "size": human(gi("bytes")),
                "cut_dirs": gi("cut_count"), "mode": g("mode"), "walk_s": g("walk_s"),
                "db_mb": std::fs::metadata(&db).map(|x| x.len() / 1_000_000).unwrap_or(0),
            })
        })
        .collect();
    v.sort_by(|a, b| a["root"].as_str().cmp(&b["root"].as_str()));
    Ok(json!({"data_dir": data_dir().display().to_string(), "indexes": v}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_and_size_parsing() {
        assert_eq!(parse_time("2026-11-04").unwrap(), 1_793_750_400);
        assert_eq!(date(1_793_750_400 + 3600 + 120), "2026-11-04 01:02");
        assert_eq!(parse_time("1793750400").unwrap(), 1_793_750_400);
        assert!((now() - 86400 * 7 - parse_time("7d").unwrap()).abs() <= 1);
        assert!(parse_time("yesterday").is_err());
        assert_eq!(parse_size("1MB").unwrap(), 1_000_000);
        assert_eq!(parse_size("1.5g").unwrap(), 1_500_000_000);
        assert_eq!(parse_size("2048").unwrap(), 2048);
    }

    #[test]
    #[cfg(windows)]
    fn subtree_ranges() {
        let (p, e) = subtree("d:\\a");
        assert!(p.as_str() <= "d:\\a\\b" && "d:\\a\\b" < e.as_str());
        assert!(!("d:\\ab" >= p.as_str() && "d:\\ab" < e.as_str()), "sibling with same prefix must not match");
        let (p, _) = subtree("d:\\");
        assert_eq!(p, "d:\\");
        assert_eq!(rel("D:\\", "D:\\x\\y"), "x\\y");
        assert_eq!(rel("D:\\a", "D:\\a\\y"), "y");
        assert_eq!(like_pattern("*.mp4"), "%.mp4");
        assert_eq!(like_pattern("50_"), "%50^_%");
    }

    /// Full cycle on a temp tree: scan, du, find, since, deny list, dups, hash carry-over on rescan.
    #[test]
    fn index_roundtrip() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let home = tempfile::tempdir().unwrap();
        let tree = tempfile::tempdir().unwrap();
        // SAFETY: every test that touches FSX_HOME / FSX_DENY holds ENV_LOCK.
        unsafe {
            std::env::set_var("FSX_HOME", home.path());
            std::env::set_var("FSX_DENY", "private_do_not_index");
        }
        let r = tree.path();
        std::fs::create_dir_all(r.join("a/sub")).unwrap();
        std::fs::create_dir_all(r.join("PRIVATE_DO_NOT_INDEX")).unwrap();
        let big = vec![7u8; 300_000];
        std::fs::write(r.join("a/one.bin"), &big).unwrap();
        std::fs::write(r.join("a/sub/two.bin"), &big).unwrap();
        let mut other = big.clone();
        other[150_000] = 1; // same size, same head and tail, different middle
        std::fs::write(r.join("a/three.bin"), &other).unwrap();
        std::fs::write(r.join("note.txt"), b"hello").unwrap();
        std::fs::write(r.join("PRIVATE_DO_NOT_INDEX/key.txt"), b"secret").unwrap();

        let s = scan(r, walk::Mode::Exact).unwrap();
        assert_eq!(s["files"], 5);

        let d = du(r, 1, 10).unwrap();
        assert_eq!(d["files"], 5);
        let dirs = d["dirs"].as_array().unwrap();
        assert_eq!(dirs[0]["dir"], "a");
        assert_eq!(dirs[0]["files"], 3);
        assert!(dirs.iter().all(|x| x["dir"] != "PRIVATE_DO_NOT_INDEX"), "denied dir listed");
        assert_eq!(d["more"], 0);
        let d2 = du(r, 2, 10).unwrap();
        let names: Vec<&str> = d2["dirs"].as_array().unwrap().iter().map(|x| x["dir"].as_str().unwrap()).collect();
        assert_eq!(names, ["a".to_string(), format!("a{SEP}sub")]);

        let f = find(&FindQ { under: r.into(), ext: Some("bin".into()), sort: "size".into(), limit: 2, ..Default::default() }).unwrap();
        assert_eq!(f["matched"], 3);
        assert_eq!(f["more"], 1);
        let t = find(&FindQ { under: r.into(), name: Some("*.txt".into()), limit: 10, ..Default::default() }).unwrap();
        assert_eq!(t["matched"], 1, "secret must be hidden: {t}");
        assert_eq!(t["hidden_by_deny_list"], 1);
        let n = since(now() - 3600, &r.join("a"), 10).unwrap();
        assert_eq!(n["matched"], 3);

        let g = dups(r, 1, 10, 2).unwrap();
        assert_eq!(g["groups"], 1, "{g}");
        assert_eq!(g["reclaimable_bytes"], 300_000);
        assert_eq!(g["hashed_now"], 3, "one.bin, two.bin and three.bin all reach the full stage");

        let s2 = scan(r, walk::Mode::Exact).unwrap();
        assert_eq!(s2["hashes_kept"], 3);
        let g2 = dups(r, 1, 10, 2).unwrap();
        assert_eq!(g2["groups"], 1);
        assert_eq!(g2["hashes_cached"], 3);
        assert_eq!(g2["hashed_now"], 0);

        assert!(du(&r.join("missing"), 1, 5).is_err());
        let st = status().unwrap();
        assert_eq!(st["indexes"].as_array().unwrap().len(), 1);
        unsafe { std::env::remove_var("FSX_DENY") };
    }

    #[test]
    #[cfg(not(windows))]
    fn subtree_ranges_unix() {
        let (p, e) = subtree("/a");
        assert!(p.as_str() <= "/a/b" && "/a/b" < e.as_str());
        assert!(!("/ab" >= p.as_str() && "/ab" < e.as_str()), "sibling with same prefix must not match");
        let (p, _) = subtree("/");
        assert_eq!(p, "/");
        assert_eq!(rel("/", "/x/y"), "x/y");
        assert_eq!(rel("/a", "/a/y"), "y");
        assert_eq!(norm(Path::new("/a/b/")), "/a/b");
        assert_eq!(norm(Path::new("/")), "/");
    }
}
