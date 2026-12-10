//! Optional semantic recall for `fsx mem`: a static (model2vec) embedding model, loaded only during a call.
//!
//! Nothing is resident: a call reads the vocabulary cache (~7 MB) and only the embedding rows of the tokens it
//! needs from `model.safetensors` (one seek per distinct token, ~1 KB each); the process drops it all on exit.
//! Model files live in `<fsx data dir>\models\<org>__<name>\` and are downloaded only by `fsx mem model pull`.
//! Settings: `<vault>\_design\mem.toml` (read on every call, so it can be tuned without a rebuild).
//! If the model is off or its files are missing or invalid, recall is exactly the FTS5 + entity ranking.
//!
//! Tokenizer: Hugging Face Unigram with the model2vec/bge-m3 normalizer (NFKC, ASCII punctuation split,
//! whitespace collapse) and Metaspace pre-tokenizer, re-implemented here (no Python, no `tokenizers` crate).
//! No vocabulary piece contains an inner `▁`, so a Viterbi pass per word equals one pass over the text.
use crate::store::{self, Res};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

fn e<E: std::fmt::Display>(x: E) -> String {
    x.to_string()
}

pub const DEFAULT_MODEL: &str = "minishlab/potion-multilingual-128M";
/// Pinned Hugging Face commit of DEFAULT_MODEL (checked 2026-11-28); other models default to `main`.
pub const DEFAULT_REVISION: &str = "73908c3438cf03b6a01bcb9611d62b23d0726f08";
/// On when mem.toml does not say otherwise; with no model files on disk, recall is FTS-only anyway.
pub const DEFAULT_ON: bool = true;
const FILES: &[&str] = &["config.json", "tokenizer.json", "model.safetensors"];

// ---------- config ----------

#[derive(Clone, Debug, PartialEq)]
pub struct Cfg {
    pub on: bool,
    pub model: String,
    pub revision: String,
    /// RRF weight of the vector list (the FTS5 list has weight 1).
    pub weight: f64,
    /// Nearest notes that enter the fusion.
    pub top: usize,
    /// Cosine floor for the vector list.
    pub min_sim: f32,
    /// Tokens embedded per note (model2vec's default is 512).
    pub max_tokens: usize,
    /// Default recall budget when the caller gives none.
    pub budget: usize,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            on: DEFAULT_ON,
            model: DEFAULT_MODEL.into(),
            revision: DEFAULT_REVISION.into(),
            weight: 1.0,
            top: 10,
            min_sim: 0.0,
            max_tokens: 512,
            budget: crate::mem::DEFAULT_BUDGET,
        }
    }
}

pub fn cfg_path() -> Res<PathBuf> {
    Ok(crate::mem::vault_dir()?.join("_design").join("mem.toml"))
}

/// `key = value` lines, `#` comments; strings may be quoted. A bad value keeps the default and adds a warning,
/// so a typo never breaks recall.
pub fn parse_cfg(text: &str) -> (Cfg, Vec<String>) {
    let mut c = Cfg::default();
    let mut warn = Vec::new();
    let mut rev_set = false;
    for (n, line) in text.lines().enumerate() {
        let line = line.split_once('#').map(|(a, _)| a).unwrap_or(line).trim();
        if line.is_empty() || line.starts_with('[') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            warn.push(format!("mem.toml:{}: not key = value", n + 1));
            continue;
        };
        let (k, v) = (k.trim(), v.trim().trim_matches('"').trim_matches('\''));
        let bad = |w: &mut Vec<String>| w.push(format!("mem.toml:{}: bad value for {k}: '{v}'", n + 1));
        match k {
            "semantic" => match v {
                "true" | "on" => c.on = true,
                "false" | "off" => c.on = false,
                _ => bad(&mut warn),
            },
            "model" => match valid_model(v) {
                Ok(()) => c.model = v.into(),
                Err(_) => bad(&mut warn),
            },
            "revision" if !v.is_empty() && v.chars().all(|x| x.is_ascii_alphanumeric() || "._-".contains(x)) => {
                c.revision = v.into();
                rev_set = true;
            }
            "weight" => match v.parse::<f64>() {
                Ok(x) if (0.0..=10.0).contains(&x) => c.weight = x,
                _ => bad(&mut warn),
            },
            "top" => match v.parse::<usize>() {
                Ok(x) if (1..=200).contains(&x) => c.top = x,
                _ => bad(&mut warn),
            },
            "min_sim" => match v.parse::<f32>() {
                Ok(x) if (-1.0..=1.0).contains(&x) => c.min_sim = x,
                _ => bad(&mut warn),
            },
            "max_tokens" => match v.parse::<usize>() {
                Ok(x) if (8..=8192).contains(&x) => c.max_tokens = x,
                _ => bad(&mut warn),
            },
            "budget" => match v.parse::<usize>() {
                Ok(x) if (100..=20000).contains(&x) => c.budget = x,
                _ => bad(&mut warn),
            },
            _ => warn.push(format!("mem.toml:{}: unknown key '{k}'", n + 1)),
        }
    }
    if !rev_set && c.model != DEFAULT_MODEL {
        c.revision = "main".into();
    }
    (c, warn)
}

pub fn load_cfg() -> (Cfg, Vec<String>) {
    match cfg_path().ok().and_then(|p| std::fs::read_to_string(p).ok()) {
        Some(t) => parse_cfg(&t),
        None => (Cfg::default(), Vec::new()),
    }
}

/// `org/name`, letters, digits, `.`, `_`, `-` only: the id becomes a folder name and a URL path.
fn valid_model(m: &str) -> Res<()> {
    let parts: Vec<&str> = m.split('/').collect();
    let ok = parts.len() == 2
        && parts.iter().all(|p| !p.is_empty() && !p.starts_with('.') && p.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)));
    if ok {
        Ok(())
    } else {
        Err(format!("bad model id '{m}' (org/name)"))
    }
}

pub fn model_dir(model: &str) -> Res<PathBuf> {
    valid_model(model)?;
    Ok(store::data_dir().join("models").join(model.replace('/', "__")))
}

// ---------- file checks ----------

struct StInfo {
    data_start: u64,
    rows: usize,
    dim: usize,
}

/// Parse and check the safetensors header: one F32 2-D tensor `embeddings`, file length matching the header.
fn safetensors_info(p: &Path) -> Res<StInfo> {
    let mut f = std::fs::File::open(p).map_err(|x| format!("{}: {x}", p.display()))?;
    let len = f.metadata().map_err(e)?.len();
    let mut n8 = [0u8; 8];
    f.read_exact(&mut n8).map_err(e)?;
    let n = u64::from_le_bytes(n8);
    if n == 0 || n > 100_000_000 || 8 + n > len {
        return Err("model.safetensors: bad header length".into());
    }
    let mut h = vec![0u8; n as usize];
    f.read_exact(&mut h).map_err(e)?;
    let h: Value = serde_json::from_slice(&h).map_err(|x| format!("model.safetensors header: {x}"))?;
    let t = h.get("embeddings").ok_or("model.safetensors: no 'embeddings' tensor")?;
    if h.as_object().map(|o| o.keys().any(|k| k != "embeddings" && k != "__metadata__")).unwrap_or(false) {
        return Err("model.safetensors: extra tensors (weights/mapping) are not supported".into());
    }
    if t["dtype"] != "F32" {
        return Err(format!("model.safetensors: dtype {} not supported (F32 only)", t["dtype"]));
    }
    let shape: Vec<usize> =
        t["shape"].as_array().map(|a| a.iter().filter_map(|x| x.as_u64().map(|x| x as usize)).collect()).unwrap_or_default();
    let off: Vec<u64> = t["data_offsets"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    if shape.len() != 2 || off.len() != 2 || shape[0] == 0 || shape[1] == 0 {
        return Err("model.safetensors: embeddings must be 2-D".into());
    }
    if off[1] - off[0] != (shape[0] * shape[1] * 4) as u64 || 8 + n + off[1] != len {
        return Err(format!("model.safetensors: size mismatch (file {len} bytes; incomplete download?)"));
    }
    Ok(StInfo { data_start: 8 + n + off[0], rows: shape[0], dim: shape[1] })
}

fn check_config(p: &Path) -> Res<bool> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(p).map_err(|x| format!("{}: {x}", p.display()))?)
        .map_err(|x| format!("config.json: {x}"))?;
    if v["model_type"] != "model2vec" {
        return Err("config.json: not a model2vec model".into());
    }
    Ok(v["normalize"].as_bool().unwrap_or(true))
}

// ---------- vocabulary ----------

/// Sorted vocabulary: pieces in one blob, (offset, len, id, score) per piece, sorted by bytes.
struct Vocab {
    blob: Vec<u8>,
    ent: Vec<(u32, u32, u32, f32)>,
    unk: u32,
    min_score: f32,
    max_chars: usize,
}

const VOCAB_MAGIC: &[u8; 8] = b"FSXVOC01";

impl Vocab {
    fn piece(&self, i: usize) -> &[u8] {
        let (o, l, _, _) = self.ent[i];
        &self.blob[o as usize..(o + l) as usize]
    }
    fn get(&self, s: &[u8]) -> Option<(u32, f32)> {
        self.ent.binary_search_by(|x| self.blob[x.0 as usize..(x.0 + x.1) as usize].cmp(s)).ok().map(|i| (self.ent[i].2, self.ent[i].3))
    }

    /// From tokenizer.json: only a Unigram model with the normalizer this file implements is accepted.
    fn from_tokenizer_json(p: &Path) -> Res<Vocab> {
        let v: Value = serde_json::from_slice(&std::fs::read(p).map_err(|x| format!("{}: {x}", p.display()))?)
            .map_err(|x| format!("tokenizer.json: {x}"))?;
        let m = &v["model"];
        if m["type"] != "Unigram" || m["byte_fallback"].as_bool().unwrap_or(false) {
            return Err("tokenizer.json: only a Unigram tokenizer without byte fallback is supported".into());
        }
        let pt = &v["pre_tokenizer"];
        if pt["type"] != "Metaspace" || pt["replacement"] != "\u{2581}" {
            return Err("tokenizer.json: only the Metaspace pre-tokenizer is supported".into());
        }
        let unk = m["unk_id"].as_u64().ok_or("tokenizer.json: no unk_id")? as u32;
        let list = m["vocab"].as_array().ok_or("tokenizer.json: no vocab")?;
        let mut items: Vec<(&str, u32, f32)> = Vec::with_capacity(list.len());
        for (id, it) in list.iter().enumerate() {
            let s = it[0].as_str().ok_or("tokenizer.json: bad vocab entry")?;
            let sc = it[1].as_f64().ok_or("tokenizer.json: bad vocab score")? as f32;
            items.push((s, id as u32, sc));
        }
        items.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        let mut blob = Vec::new();
        let mut ent = Vec::with_capacity(items.len());
        for (s, id, sc) in &items {
            ent.push((blob.len() as u32, s.len() as u32, *id, *sc));
            blob.extend_from_slice(s.as_bytes());
        }
        Ok(Vocab::finish(blob, ent, unk))
    }

    fn finish(blob: Vec<u8>, ent: Vec<(u32, u32, u32, f32)>, unk: u32) -> Vocab {
        let mut v = Vocab { blob, ent, unk, min_score: 0.0, max_chars: 1 };
        v.min_score = v.ent.iter().map(|x| x.3).fold(f32::INFINITY, f32::min);
        v.max_chars = (0..v.ent.len()).map(|i| String::from_utf8_lossy(v.piece(i)).chars().count()).max().unwrap_or(1);
        v
    }

    fn save(&self, p: &Path, src_len: u64) -> Res<()> {
        let mut b = Vec::with_capacity(self.blob.len() + self.ent.len() * 16 + 32);
        b.extend_from_slice(VOCAB_MAGIC);
        b.extend_from_slice(&src_len.to_le_bytes());
        b.extend_from_slice(&self.unk.to_le_bytes());
        b.extend_from_slice(&(self.ent.len() as u32).to_le_bytes());
        b.extend_from_slice(&(self.blob.len() as u32).to_le_bytes());
        for (o, l, id, sc) in &self.ent {
            b.extend_from_slice(&o.to_le_bytes());
            b.extend_from_slice(&l.to_le_bytes());
            b.extend_from_slice(&id.to_le_bytes());
            b.extend_from_slice(&sc.to_le_bytes());
        }
        b.extend_from_slice(&self.blob);
        let tmp = p.with_extension("bin.part");
        std::fs::write(&tmp, &b).map_err(e)?;
        std::fs::rename(&tmp, p).map_err(e)
    }

    fn load_cache(p: &Path, src_len: u64) -> Option<Vocab> {
        let b = std::fs::read(p).ok()?;
        let u32at = |i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
        if b.get(..8)? != VOCAB_MAGIC || u64::from_le_bytes(b.get(8..16)?.try_into().ok()?) != src_len {
            return None;
        }
        let (unk, n, bl) = (u32at(16)?, u32at(20)? as usize, u32at(24)? as usize);
        let base = 28;
        if b.len() != base + n * 16 + bl {
            return None;
        }
        let mut ent = Vec::with_capacity(n);
        for i in 0..n {
            let o = base + i * 16;
            ent.push((u32at(o)?, u32at(o + 4)?, u32at(o + 8)?, f32::from_le_bytes(b[o + 12..o + 16].try_into().ok()?)));
        }
        let blob = b[base + n * 16..].to_vec();
        if ent.iter().any(|x| (x.0 + x.1) as usize > blob.len()) {
            return None;
        }
        Some(Vocab::finish(blob, ent, unk))
    }
}

/// The bge-m3 normalizer as model2vec saved it: NFKC (stand-in for the precompiled charsmap), control characters
/// dropped, every other space-like character a space, ASCII punctuation padded with spaces, whitespace collapsed.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.nfkc() {
        if c.is_whitespace() || matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}' | '\u{feff}') {
            out.push(' ');
        } else if c.is_control() {
            continue;
        } else if c.is_ascii_punctuation() {
            out.push(' ');
            out.push(c);
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

impl Vocab {
    /// Token ids of `text` (unknown pieces dropped), stopping after `max` ids.
    fn ids(&self, text: &str, max: usize) -> Vec<u32> {
        let mut ids = Vec::new();
        for w in normalize(text).split(' ') {
            if ids.len() >= max {
                break;
            }
            let word = format!("\u{2581}{w}");
            self.viterbi(&word, &mut ids);
        }
        ids.truncate(max);
        ids
    }

    /// Best-scoring segmentation of one word (Unigram Viterbi; an unknown char costs min_score - 10, as in HF).
    fn viterbi(&self, w: &str, out: &mut Vec<u32>) {
        let b: Vec<usize> = w.char_indices().map(|(i, _)| i).chain(std::iter::once(w.len())).collect();
        let n = b.len() - 1;
        let mut best = vec![(f32::NEG_INFINITY, 0usize, u32::MAX); n + 1];
        best[0].0 = 0.0;
        for i in 0..n {
            let base = best[i].0;
            if base == f32::NEG_INFINITY {
                continue;
            }
            let mut single = false;
            for l in 1..=self.max_chars.min(n - i) {
                if let Some((id, sc)) = self.get(&w.as_bytes()[b[i]..b[i + l]]) {
                    single |= l == 1;
                    if base + sc > best[i + l].0 {
                        best[i + l] = (base + sc, i, id);
                    }
                }
            }
            if !single {
                let sc = base + self.min_score - 10.0;
                if sc > best[i + 1].0 {
                    best[i + 1] = (sc, i, self.unk);
                }
            }
        }
        let mut seg = Vec::new();
        let mut j = n;
        while j > 0 {
            seg.push(best[j].2);
            j = best[j].1;
        }
        out.extend(seg.into_iter().rev().filter(|&id| id != self.unk));
    }
}

// ---------- model ----------

pub struct Model {
    pub id: String,
    vocab: Vocab,
    st: std::fs::File,
    info: StInfo,
    normalize: bool,
    max_tokens: usize,
}

impl Model {
    /// Open the model of `cfg`; Err when a file is missing or invalid (the caller then skips semantic recall).
    pub fn open(cfg: &Cfg) -> Res<Model> {
        let dir = model_dir(&cfg.model)?;
        for f in FILES {
            if !dir.join(f).is_file() {
                return Err(format!("model file missing: {} (run `fsx mem model pull`)", dir.join(f).display()));
            }
        }
        let normalize = check_config(&dir.join("config.json"))?;
        let info = safetensors_info(&dir.join("model.safetensors"))?;
        let tj = dir.join("tokenizer.json");
        let tj_len = std::fs::metadata(&tj).map_err(e)?.len();
        let cache = dir.join("vocab.bin");
        let vocab = match Vocab::load_cache(&cache, tj_len) {
            Some(v) => v,
            None => {
                let v = Vocab::from_tokenizer_json(&tj)?;
                let _ = v.save(&cache, tj_len); // a read-only folder only costs speed
                v
            }
        };
        if vocab.ent.len() != info.rows {
            return Err(format!("vocab has {} pieces, embeddings {} rows", vocab.ent.len(), info.rows));
        }
        let st = std::fs::File::open(dir.join("model.safetensors")).map_err(e)?;
        Ok(Model { id: cfg.model.clone(), vocab, st, info, normalize, max_tokens: cfg.max_tokens })
    }

    pub fn dim(&self) -> usize {
        self.info.dim
    }

    pub fn tokens(&self, text: &str) -> Vec<u32> {
        self.vocab.ids(text, self.max_tokens)
    }

    /// Mean of the token rows, L2-normalized when the model says so (model2vec `encode`). Empty text: zeros.
    pub fn embed(&mut self, text: &str) -> Res<Vec<f32>> {
        let ids = self.tokens(text);
        let dim = self.info.dim;
        let mut acc = vec![0f32; dim];
        if ids.is_empty() {
            return Ok(acc);
        }
        let mut count: HashMap<u32, usize> = HashMap::new();
        for id in &ids {
            *count.entry(*id).or_default() += 1;
        }
        let mut uniq: Vec<(u32, usize)> = count.into_iter().collect();
        uniq.sort_unstable();
        let mut row = vec![0u8; dim * 4];
        for (id, k) in uniq {
            if id as usize >= self.info.rows {
                continue;
            }
            self.st.seek(SeekFrom::Start(self.info.data_start + id as u64 * dim as u64 * 4)).map_err(e)?;
            self.st.read_exact(&mut row).map_err(e)?;
            for (a, ch) in acc.iter_mut().zip(row.as_chunks::<4>().0) {
                *a += f32::from_le_bytes(*ch) * k as f32;
            }
        }
        let n = ids.len() as f32;
        acc.iter_mut().for_each(|a| *a /= n);
        if self.normalize {
            let norm = acc.iter().map(|a| a * a).sum::<f32>().sqrt();
            if norm > 0.0 {
                acc.iter_mut().for_each(|a| *a /= norm);
            }
        }
        Ok(acc)
    }
}

fn cos(a: &[f32], b: &[f32]) -> f32 {
    let (mut d, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        d += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        d / (na.sqrt() * nb.sqrt())
    }
}

fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn from_blob(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()
}

// ---------- vectors in the mem index ----------

pub fn ensure_table(c: &Connection) -> Res<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS vecs(id TEXT PRIMARY KEY, hash TEXT, v BLOB);").map_err(e)
}

fn note_hash(model: &Model, text: &str) -> String {
    let mut h = blake3::Hasher::new();
    h.update(model.id.as_bytes());
    h.update(&(model.max_tokens as u64).to_le_bytes());
    h.update(text.as_bytes());
    h.finalize().to_hex()[..32].to_string()
}

/// Embed notes whose text (or the model) changed since their vector was stored; drop vectors of removed notes.
pub fn refresh(c: &Connection, model: &mut Model) -> Res<usize> {
    ensure_table(c)?;
    let mut notes: Vec<(String, String)> = Vec::new();
    {
        let mut st = c.prepare("SELECT id, title, summary, body FROM notes").map_err(e)?;
        for r in st
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, format!("{}\n{}\n{}", r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))
            })
            .map_err(e)?
            .flatten()
        {
            notes.push(r);
        }
    }
    let mut have: HashMap<String, String> = HashMap::new();
    {
        let mut st = c.prepare("SELECT id, hash FROM vecs").map_err(e)?;
        for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(e)?.flatten() {
            have.insert(r.0, r.1);
        }
    }
    let tx = c.unchecked_transaction().map_err(e)?;
    let live: std::collections::HashSet<&str> = notes.iter().map(|(id, _)| id.as_str()).collect();
    for id in have.keys().filter(|id| !live.contains(id.as_str())) {
        tx.execute("DELETE FROM vecs WHERE id = ?1", [id]).map_err(e)?;
    }
    let mut n = 0;
    for (id, text) in &notes {
        let h = note_hash(model, text);
        if have.get(id) == Some(&h) {
            continue;
        }
        let v = model.embed(text)?;
        tx.execute("INSERT OR REPLACE INTO vecs VALUES (?1, ?2, ?3)", params![id, h, to_blob(&v)]).map_err(e)?;
        n += 1;
    }
    tx.commit().map_err(e)?;
    Ok(n)
}

/// Note ids nearest to `query`, best first, at most `cfg.top`, cosine >= `cfg.min_sim`. Superseded notes are
/// left out unless `with_superseded` (recall hides them anyway, so they would only take slots from live notes).
pub fn nearest(c: &Connection, model: &mut Model, query: &str, cfg: &Cfg, with_superseded: bool) -> Res<Vec<(String, f32)>> {
    refresh(c, model)?;
    let q = model.embed(query)?;
    if q.iter().all(|x| *x == 0.0) {
        return Ok(Vec::new());
    }
    let mut out: Vec<(String, f32)> = Vec::new();
    let mut st = c
        .prepare("SELECT v.id, v.v FROM vecs v JOIN notes n ON n.id = v.id WHERE ?1 OR n.superseded_by = ''")
        .map_err(e)?;
    for r in st.query_map([with_superseded], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))).map_err(e)?.flatten() {
        let s = cos(&q, &from_blob(&r.1));
        if s >= cfg.min_sim {
            out.push((r.0, s));
        }
    }
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));
    out.truncate(cfg.top);
    Ok(out)
}

// ---------- commands ----------

/// `fsx mem model pull`: download the configured model's files once (curl.exe, HTTPS only), each to `.part`,
/// checked, then renamed. Files already present and valid are kept, so a repeat pull is a no-op.
pub fn pull() -> Res<Value> {
    let (cfg, warn) = load_cfg();
    let dir = model_dir(&cfg.model)?;
    std::fs::create_dir_all(&dir).map_err(e)?;
    let mut got = Vec::new();
    for f in FILES {
        let p = dir.join(f);
        if p.is_file() && check_file(&dir, f).is_ok() {
            continue;
        }
        let url = format!("https://huggingface.co/{}/resolve/{}/{}", cfg.model, cfg.revision, f);
        let part = dir.join(format!("{f}.part"));
        let st = std::process::Command::new("curl")
            .args(["-fsSL", "--proto", "=https", "--tlsv1.2", "--retry", "3", "-o"])
            .arg(&part)
            .arg(&url)
            .status()
            .map_err(|x| format!("curl: {x}"))?;
        if !st.success() {
            let _ = std::fs::remove_file(&part);
            return Err(format!("download failed ({st}): {url}"));
        }
        std::fs::rename(&part, &p).map_err(e)?;
        if let Err(x) = check_file(&dir, f) {
            let _ = std::fs::remove_file(&p);
            return Err(format!("{f} downloaded but invalid: {x}"));
        }
        got.push(*f);
    }
    let _ = std::fs::remove_file(dir.join("vocab.bin"));
    let t0 = std::time::Instant::now();
    let m = Model::open(&cfg)?; // also writes vocab.bin
    Ok(json!({"model": cfg.model, "revision": cfg.revision, "dir": dir.to_string_lossy(), "downloaded": got,
        "dim": m.dim(), "open_ms": t0.elapsed().as_millis() as u64, "warnings": warn}))
}

fn check_file(dir: &Path, f: &str) -> Res<()> {
    match f {
        "config.json" => check_config(&dir.join(f)).map(|_| ()),
        "model.safetensors" => safetensors_info(&dir.join(f)).map(|_| ()),
        _ => Vocab::from_tokenizer_json(&dir.join(f)).map(|_| ()),
    }
}

/// `fsx mem model status`: config, files, vectors stored, and whether recall will use the model.
pub fn status(c: Option<&Connection>) -> Res<Value> {
    let (cfg, warn) = load_cfg();
    let dir = model_dir(&cfg.model)?;
    let files: Vec<Value> =
        FILES.iter().map(|f| json!({"file": f, "bytes": std::fs::metadata(dir.join(f)).map(|m| m.len()).unwrap_or(0)})).collect();
    let t0 = std::time::Instant::now();
    let usable = Model::open(&cfg).map(|_| ()).err();
    let vectors = c.map(|c| c.query_row("SELECT count(*) FROM vecs", [], |r| r.get::<_, i64>(0)).unwrap_or(0)).unwrap_or(0);
    Ok(json!({
        "config": cfg_path()?.to_string_lossy(), "semantic": cfg.on, "model": cfg.model, "revision": cfg.revision,
        "weight": cfg.weight, "top": cfg.top, "min_sim": cfg.min_sim, "max_tokens": cfg.max_tokens, "budget": cfg.budget,
        "dir": dir.to_string_lossy(), "files": files, "vectors": vectors,
        "ready": usable.is_none(), "problem": usable.unwrap_or_default(), "open_ms": t0.elapsed().as_millis() as u64,
        "warnings": warn,
    }))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A tiny model2vec model in `dir`: pieces get one-hot-ish vectors in `dim` dims; `groups` maps pieces that
    /// should mean the same thing to the same axis (a stand-in for learned synonyms).
    pub fn write_test_model(dir: &Path, groups: &[&[&str]]) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("config.json"), r#"{"model_type":"model2vec","normalize":true,"hidden_dim":8}"#).unwrap();
        let mut vocab: Vec<(String, f64)> = vec![("[PAD]".into(), -20.0), ("[UNK]".into(), -20.0), ("\u{2581}".into(), -3.0)];
        let mut axis: Vec<usize> = vec![0, 0, 0];
        for (g, words) in groups.iter().enumerate() {
            for w in *words {
                vocab.push((format!("\u{2581}{w}"), -5.0));
                axis.push(g + 1);
            }
        }
        for ch in "abcdefghijklmnopqrstuvwxyz0123456789".chars() {
            vocab.push((ch.to_string(), -8.0));
            axis.push(0);
        }
        let dim = groups.len() + 1;
        let tj = json!({"model": {"type": "Unigram", "unk_id": 1, "byte_fallback": false, "vocab": vocab.iter().map(|(p, s)| json!([p, s])).collect::<Vec<_>>()},
            "pre_tokenizer": {"type": "Metaspace", "replacement": "\u{2581}", "prepend_scheme": "always", "split": false}});
        std::fs::write(dir.join("tokenizer.json"), tj.to_string()).unwrap();
        let mut data = Vec::new();
        for a in &axis {
            for d in 0..dim {
                let x: f32 = if d == *a { 1.0 } else { 0.01 };
                data.extend_from_slice(&x.to_le_bytes());
            }
        }
        let h = json!({"embeddings": {"dtype": "F32", "shape": [axis.len(), dim], "data_offsets": [0, data.len()]}}).to_string();
        let mut f = (h.len() as u64).to_le_bytes().to_vec();
        f.extend_from_slice(h.as_bytes());
        f.extend_from_slice(&data);
        std::fs::write(dir.join("model.safetensors"), f).unwrap();
    }

    #[test]
    fn config_parse() {
        let (c, w) = parse_cfg("# x\nsemantic = false\nweight = 0.5\ntop = 7 # near\nmodel = \"a/b\"\nbogus = 1\ntop2\nmin_sim = 9\n");
        assert!(!c.on);
        assert_eq!((c.weight, c.top, c.model.as_str(), c.revision.as_str()), (0.5, 7, "a/b", "main"));
        assert_eq!(c.min_sim, 0.0);
        assert_eq!(w.len(), 3, "{w:?}");
        let (c, w) = parse_cfg("model = ../../x\n");
        assert_eq!(c.model, DEFAULT_MODEL);
        assert_eq!(w.len(), 1);
        assert!(model_dir("../x").is_err() && model_dir("a/b/c").is_err() && model_dir("a/.b").is_err());
        assert_eq!(parse_cfg("").0, Cfg::default());
    }

    #[test]
    fn normalizer_and_viterbi() {
        assert_eq!(normalize("  Robin decidiu: sem   deploys!\t\n"), "Robin decidiu : sem deploys !");
        assert_eq!(normalize("x\u{200b}y ① ﬁ"), "x y 1 fi");
        let dir = tempfile::tempdir().unwrap();
        write_test_model(dir.path(), &[&["preco", "valor"], &["piloto"]]);
        let v = Vocab::from_tokenizer_json(&dir.path().join("tokenizer.json")).unwrap();
        let id = |p: &str| v.get(p.as_bytes()).unwrap().0;
        // Whole-word pieces win over characters; unknown chars (é) are dropped.
        assert_eq!(v.ids("preco piloto", 100), vec![id("\u{2581}preco"), id("\u{2581}piloto")]);
        assert_eq!(v.ids("xé", 100), vec![id("\u{2581}"), id("x")]);
        assert_eq!(v.ids("preco piloto valor", 2).len(), 2);
        // Cache round trip.
        v.save(&dir.path().join("vocab.bin"), 42).unwrap();
        let w = Vocab::load_cache(&dir.path().join("vocab.bin"), 42).unwrap();
        assert_eq!(w.ids("valor piloto x", 100), v.ids("valor piloto x", 100));
        assert!(Vocab::load_cache(&dir.path().join("vocab.bin"), 43).is_none(), "stale cache must be rebuilt");
    }
}
