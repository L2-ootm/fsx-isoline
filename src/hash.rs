//! Duplicate detection: size -> partial hash (head + tail) -> full blake3.
//!
//! Each stage only keeps files that still collide with another file, so most bytes are never read.
//! For files up to `2 * PARTIAL` bytes, head and tail are contiguous and cover the whole file, so
//! the partial hash already is the full hash and the file skips the last stage.
//!
//! Hashing runs on its own thread pool. The default is small because on a spinning disk many
//! concurrent readers turn sequential reads into seeks.
use crate::walk::Index;
use blake3::{Hash, Hasher};
use rayon::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub const PARTIAL: u64 = 64 * 1024;
const BUF: usize = 1 << 20;
const HEARTBEAT: Duration = Duration::from_secs(15);

thread_local! {
    static BUFFER: RefCell<Vec<u8>> = RefCell::new(vec![0u8; BUF]);
}

pub struct Opts {
    pub threads: usize,
    pub min_bytes: u64,
    /// Skip the size/partial filters and fully hash every file (manifest mode).
    pub all: bool,
}

#[derive(Default, Debug, Clone)]
pub struct Stats {
    pub candidates: u64,
    pub candidate_bytes: u64,
    pub partial_files: u64,
    pub partial_bytes: u64,
    pub full_files: u64,
    pub full_bytes: u64,
    pub errors: u64,
    pub secs_partial: f64,
    pub secs_full: f64,
}

pub struct DupGroup {
    pub size: u64,
    pub files: Vec<usize>,
}

impl DupGroup {
    pub fn wasted(&self) -> u64 {
        self.size * (self.files.len() as u64 - 1)
    }
}

pub struct Outcome {
    /// Full-content hash per file index, present only for files that reached a full hash.
    pub hashes: Vec<Option<Hash>>,
    pub groups: Vec<DupGroup>,
    pub stats: Stats,
}

struct Progress {
    label: &'static str,
    done_bytes: AtomicU64,
    /// Per pool thread: file index + 1 currently being read, 0 when idle.
    inflight: Vec<AtomicUsize>,
}

fn full_hash(path: &Path, buf: &mut [u8]) -> io::Result<Hash> {
    let mut f = File::open(path)?;
    let mut h = Hasher::new();
    loop {
        let n = f.read(buf)?;
        if n == 0 {
            return Ok(h.finalize());
        }
        h.update(&buf[..n]);
    }
}

fn partial_hash(path: &Path, size: u64, buf: &mut [u8]) -> io::Result<Hash> {
    let mut f = File::open(path)?;
    let mut h = Hasher::new();
    let head = size.min(PARTIAL) as usize;
    f.read_exact(&mut buf[..head])?;
    h.update(&buf[..head]);
    if size > PARTIAL {
        let start = size.saturating_sub(PARTIAL).max(PARTIAL);
        f.seek(SeekFrom::Start(start))?;
        let tail = (size - start) as usize;
        f.read_exact(&mut buf[..tail])?;
        h.update(&buf[..tail]);
    }
    Ok(h.finalize())
}

fn covers_whole_file(size: u64) -> bool {
    size <= 2 * PARTIAL
}

/// Run `op` over `items` on `pool`, with a heartbeat that names the stuck files on a stall.
fn run_stage(
    pool: &rayon::ThreadPool,
    idx: &Index,
    items: &[usize],
    label: &'static str,
    // Bytes this stage actually reads for a file of the given size, for progress reporting.
    cost: impl Fn(u64) -> u64 + Sync,
    op: impl Fn(&Path, u64, &mut [u8]) -> io::Result<Hash> + Sync,
) -> Vec<(usize, Option<Hash>)> {
    let prog =
        Progress { label, done_bytes: AtomicU64::new(0), inflight: (0..pool.current_num_threads()).map(|_| AtomicUsize::new(0)).collect() };
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| heartbeat(idx, &prog, &stop));
        let out = pool.install(|| {
            items
                .par_iter()
                .map(|&i| {
                    let slot = rayon::current_thread_index().unwrap_or(0);
                    prog.inflight[slot].store(i + 1, Relaxed);
                    let size = idx.files[i].size;
                    let r = BUFFER.with(|b| op(&idx.file_path(i), size, &mut b.borrow_mut()));
                    prog.inflight[slot].store(0, Relaxed);
                    prog.done_bytes.fetch_add(cost(size), Relaxed);
                    (i, r.ok())
                })
                .collect::<Vec<_>>()
        });
        stop.store(true, Relaxed);
        out
    })
}

fn heartbeat(idx: &Index, prog: &Progress, stop: &AtomicBool) {
    let (mut last_print, mut last_done) = (Instant::now(), u64::MAX);
    while !stop.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
        if last_print.elapsed() < HEARTBEAT {
            continue;
        }
        last_print = Instant::now();
        let d = prog.done_bytes.load(Relaxed);
        let stalled = d == last_done;
        eprintln!("  [{}] {:.1} GB read{}", prog.label, d as f64 / 1e9, if stalled { "  (NO PROGRESS)" } else { "" });
        if stalled {
            for slot in &prog.inflight {
                let v = slot.load(Relaxed);
                if v != 0 {
                    eprintln!("     in flight: {}", idx.file_path(v - 1).display());
                }
            }
        }
        last_done = d;
    }
}

pub fn find_dups(idx: &Index, o: &Opts) -> Outcome {
    let mut stats = Stats::default();
    let mut hashes: Vec<Option<Hash>> = vec![None; idx.files.len()];
    let pool = rayon::ThreadPoolBuilder::new().num_threads(o.threads.max(1)).build().expect("hash pool");
    let min = o.min_bytes.max(1);

    // Stage 0: size collisions (or everything in `all` mode). Indices stay in walk (path) order.
    let mut size_count: HashMap<u64, u32> = HashMap::new();
    for f in idx.files.iter().filter(|f| f.size >= min) {
        *size_count.entry(f.size).or_default() += 1;
    }
    let cands: Vec<usize> = (0..idx.files.len())
        .filter(|&i| {
            let s = idx.files[i].size;
            s >= min && (o.all || size_count[&s] > 1)
        })
        .collect();
    stats.candidates = cands.len() as u64;
    stats.candidate_bytes = cands.iter().map(|&i| idx.files[i].size).sum();

    let full_list: Vec<usize> = if o.all {
        cands
    } else {
        // Stage 1: head + tail.
        let t = Instant::now();
        let res = run_stage(&pool, idx, &cands, "partial", |s| s.min(2 * PARTIAL), partial_hash);
        stats.secs_partial = t.elapsed().as_secs_f64();
        stats.partial_files = cands.len() as u64;
        stats.partial_bytes = cands.iter().map(|&i| idx.files[i].size.min(2 * PARTIAL)).sum();
        let mut buckets: HashMap<(u64, [u8; 32]), Vec<usize>> = HashMap::new();
        for (i, h) in res {
            match h {
                None => stats.errors += 1,
                Some(h) => {
                    let size = idx.files[i].size;
                    if covers_whole_file(size) {
                        hashes[i] = Some(h);
                    }
                    buckets.entry((size, *h.as_bytes())).or_default().push(i);
                }
            }
        }
        let mut survivors: Vec<usize> =
            buckets.into_values().filter(|v| v.len() > 1).flatten().filter(|&i| !covers_whole_file(idx.files[i].size)).collect();
        survivors.sort_unstable();
        survivors
    };

    // Stage 2: full hash of the files still colliding.
    let t = Instant::now();
    let res = run_stage(&pool, idx, &full_list, "full", |s| s, |p, _, buf| full_hash(p, buf));
    stats.secs_full = t.elapsed().as_secs_f64();
    stats.full_files = full_list.len() as u64;
    stats.full_bytes = full_list.iter().map(|&i| idx.files[i].size).sum();
    for (i, h) in res {
        match h {
            Some(h) => hashes[i] = Some(h),
            None => stats.errors += 1,
        }
    }

    let mut by_hash: HashMap<(u64, [u8; 32]), Vec<usize>> = HashMap::new();
    for (i, h) in hashes.iter().enumerate() {
        if let Some(h) = h {
            by_hash.entry((idx.files[i].size, *h.as_bytes())).or_default().push(i);
        }
    }
    let mut groups: Vec<DupGroup> =
        by_hash.into_iter().filter(|(_, v)| v.len() > 1).map(|((size, _), files)| DupGroup { size, files }).collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.wasted()));
    Outcome { hashes, groups, stats }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walk::scan;
    use std::fs;

    const BIG: usize = 300 * 1024;

    fn blob(fill: u8) -> Vec<u8> {
        vec![fill; BIG]
    }

    fn names(idx: &Index, g: &DupGroup) -> Vec<String> {
        let mut v: Vec<String> = g.files.iter().map(|&i| idx.files[i].name.to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn partial_stage_filters_and_full_stage_confirms() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        let base = blob(1);
        fs::write(r.join("a1"), &base).unwrap();
        fs::write(r.join("a2"), &base).unwrap();
        // Same size, tail differs.
        let mut tail = base.clone();
        *tail.last_mut().unwrap() = 9;
        fs::write(r.join("b_tail"), tail).unwrap();
        // Same size, head differs.
        let mut head = base.clone();
        head[0] = 9;
        fs::write(r.join("c_head"), head).unwrap();
        // Same size, only the middle differs: partial hashes collide, full hash must separate it.
        let mut mid = base.clone();
        mid[BIG / 2] = 9;
        fs::write(r.join("d_mid"), mid).unwrap();
        // Small duplicate pair (covered entirely by the partial stage) and a unique size.
        fs::write(r.join("s1"), b"hello world").unwrap();
        fs::write(r.join("s2"), b"hello world").unwrap();
        fs::write(r.join("unique"), b"x").unwrap();
        fs::write(r.join("empty1"), b"").unwrap();
        fs::write(r.join("empty2"), b"").unwrap();

        let idx = scan(r, crate::walk::Mode::Exact);
        let out = find_dups(&idx, &Opts { threads: 2, min_bytes: 0, all: false });
        let mut found: Vec<Vec<String>> = out.groups.iter().map(|g| names(&idx, g)).collect();
        found.sort();
        assert_eq!(found, vec![vec!["a1", "a2"], vec!["s1", "s2"]]);
        assert_eq!(out.stats.errors, 0);
        // Only a1, a2 and d_mid collide on head+tail and reach the full stage.
        assert_eq!(out.stats.full_files, 3);
        assert_eq!(out.groups[0].wasted(), BIG as u64);
    }

    #[test]
    fn all_mode_hashes_every_file() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("a"), blob(1)).unwrap();
        fs::write(t.path().join("b"), b"unique-size").unwrap();
        let idx = scan(t.path(), crate::walk::Mode::Exact);
        let out = find_dups(&idx, &Opts { threads: 1, min_bytes: 0, all: true });
        assert_eq!(out.stats.full_files, 2);
        assert!(out.hashes.iter().all(Option::is_some));
        assert!(out.groups.is_empty());
    }

    #[test]
    fn partial_hash_of_small_file_equals_full_hash() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("f");
        let data: Vec<u8> = (0..(2 * PARTIAL) as usize).map(|i| (i % 251) as u8).collect();
        fs::write(&p, &data).unwrap();
        let mut buf = vec![0u8; BUF];
        let part = partial_hash(&p, data.len() as u64, &mut buf).unwrap();
        assert_eq!(part, full_hash(&p, &mut buf).unwrap());
        assert_eq!(part, blake3::hash(&data));
    }
}
