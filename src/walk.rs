//! Parallel, self-timing directory walker producing a compact in-memory index.
//!
//! Layout: directories live in a table (`dirs`, id = position, parent id < child id), files carry
//! only `dir id + file name`. Full paths are rebuilt on demand, so memory per file is the name plus
//! a few integers instead of a full `PathBuf`. Because a parent always has a lower id than its
//! children, recursive size roll-ups are one reverse pass over the table.
//!
//! Adaptive pruning: every directory listing is timed. The walker keeps a running baseline of
//! nanoseconds per entry from healthy listings. A listing whose recent rate is more than `ratio`
//! times that baseline, after a grace period, is cut off and everything below it is skipped.
//! Nothing is configured per path: a filter-backed tree (container layers, cloud placeholders, a
//! stalled network share) identifies itself by being orders of magnitude slower than the rest of
//! the drive. Nothing is judged until a baseline exists, so a cold cache is not mistaken for an
//! anomaly.
//!
//! Stalls: a single blocked call cannot be interrupted, so a watchdog tracks the last sign of
//! progress of every listing. One that makes no progress for seconds (once the rest of the walk
//! has shown normal speed) is abandoned: the walk finishes without it and reports it as stalled.
//! Without this a hung network share would block the walk forever.
//!
//! Junctions and directory symlinks are never entered.
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub const ATTR_DIRECTORY: u32 = 0x10;
pub const ATTR_REPARSE_POINT: u32 = 0x400;
pub const NO_PARENT: u32 = u32::MAX;

/// How hard the walker tries to be complete versus fast.
#[derive(Clone, Copy, PartialEq, Eq, Debug, clap::ValueEnum)]
pub enum Mode {
    /// List everything, however slow.
    Exact,
    /// Cut subtrees that prove to be far slower than the rest of the walk.
    Adaptive,
    /// Cut sooner and also skip non-link reparse directories (cloud placeholders and similar).
    Fast,
}

#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub enabled: bool,
    /// A listing may run this long before it is judged at all.
    pub grace_ns: u64,
    /// Slow means more than `ratio` times the baseline nanoseconds per entry.
    pub ratio: u64,
    /// No judgment until this many entries from healthy listings have been timed.
    pub warmup_entries: u64,
    /// A listing with no progress for this long is abandoned. 0 disables the watchdog.
    pub stall_ns: u64,
    pub skip_reparse: bool,
}

impl Mode {
    pub fn policy(self) -> Policy {
        match self {
            Mode::Exact => Policy { enabled: false, grace_ns: 0, ratio: 0, warmup_entries: 0, stall_ns: 0, skip_reparse: false },
            Mode::Adaptive => Policy {
                enabled: true,
                grace_ns: 2_000_000_000,
                ratio: 20,
                warmup_entries: 2_000,
                stall_ns: 3_000_000_000,
                skip_reparse: false,
            },
            Mode::Fast => Policy {
                enabled: true,
                grace_ns: 250_000_000,
                ratio: 8,
                warmup_entries: 2_000,
                stall_ns: 1_000_000_000,
                skip_reparse: true,
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Complete,
    /// The listing was judged too slow and cut; its subdirectories are not walked.
    Cut,
    /// The listing made no progress for too long and was abandoned; what it had read is lost.
    Stalled,
    /// Not listed because an ancestor was cut.
    Skipped,
}

impl Status {
    pub fn is_cut(self) -> bool {
        matches!(self, Status::Cut | Status::Stalled)
    }
}

pub struct FileRow {
    pub dir: u32,
    pub name: Box<OsStr>,
    pub size: u64,
    pub mtime: i64,
    pub ctime: i64,
    pub attrs: u32,
}

pub struct DirNode {
    pub parent: u32,
    /// Windows file attributes of the directory itself (0 for the root and on other platforms).
    pub attrs: u32,
    /// Wall time spent listing this directory (read_dir plus per-entry metadata), nanoseconds.
    pub list_ns: u64,
    /// Entries (files and directories) seen in this directory.
    pub entries: u32,
    pub status: Status,
    /// Root: the root path as given. Others: the directory's own name.
    pub name: Box<OsStr>,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Counters {
    pub errors: u64,
    /// Junctions and directory symlinks (and, in fast mode, reparse directories) not entered.
    pub reparse_dirs: u64,
    /// File symlinks skipped, plus regular files that are reparse points (placeholders).
    pub reparse_files: u64,
}

pub struct Index {
    pub dirs: Vec<DirNode>,
    pub files: Vec<FileRow>,
    pub counters: Counters,
    /// Final baseline: nanoseconds per entry over listings that were not cut (0 if never formed).
    pub baseline_ns: u64,
}

pub struct Rollup {
    pub bytes: Vec<u64>,
    pub files: Vec<u64>,
    /// Directories in the subtree, itself included.
    pub dirs: Vec<u64>,
    pub depth: Vec<u16>,
}

struct DirMeta {
    id: u32,
    parent: u32,
    attrs: u32,
    name: Box<OsStr>,
}

struct Batch {
    meta: Arc<DirMeta>,
    list_ns: u64,
    entries: u32,
    status: Status,
    files: Vec<FileRow>,
    counters: Counters,
}

#[cfg(windows)]
fn attrs_of(m: &Metadata) -> u32 {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes()
}
#[cfg(not(windows))]
fn attrs_of(_: &Metadata) -> u32 {
    0
}

fn unix_secs(t: std::io::Result<std::time::SystemTime>) -> i64 {
    t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

/// Running nanoseconds-per-entry of listings that were not judged slow.
#[derive(Default)]
struct Baseline {
    ns: AtomicU64,
    entries: AtomicU64,
}

impl Baseline {
    /// `None` until `warmup` entries have been timed: nothing is judged against a guess.
    fn ns_per_entry(&self, warmup: u64) -> Option<u64> {
        let e = self.entries.load(Relaxed);
        (e >= warmup).then(|| (self.ns.load(Relaxed) / e.max(1)).max(2_000))
    }
    fn record(&self, ns: u64, entries: u32) {
        self.ns.fetch_add(ns, Relaxed);
        self.entries.fetch_add(entries as u64, Relaxed);
    }
}

/// The verdict. Pure so it can be tested without a slow file system.
///
/// `total_ns` is how long this listing has run; it must exceed the grace period before anything is
/// judged. The rate compared with the baseline is the recent one (`window_ns` over
/// `window_entries`), so a listing that turns slow halfway is caught without waiting for its
/// lifetime average to drift up.
fn is_slow(p: &Policy, total_ns: u64, window_ns: u64, window_entries: u64, baseline_ns_per_entry: Option<u64>) -> bool {
    match baseline_ns_per_entry {
        Some(base) if p.enabled => total_ns > p.grace_ns && window_ns / window_entries.max(1) > base.saturating_mul(p.ratio),
        _ => false,
    }
}

/// The watchdog verdict: no progress for `idle_ns`, and the rest of the walk has shown normal speed.
fn is_stalled(p: &Policy, idle_ns: u64, baseline_known: bool) -> bool {
    p.enabled && p.stall_ns > 0 && baseline_known && idle_ns > p.stall_ns
}

/// One node per directory; a cut sets `slow` and every descendant sees it through the chain.
struct Cancel {
    slow: AtomicBool,
    parent: Option<Arc<Cancel>>,
}

impl Cancel {
    fn new(parent: Option<Arc<Cancel>>) -> Arc<Cancel> {
        Arc::new(Cancel { slow: AtomicBool::new(false), parent })
    }
    fn tripped(&self) -> bool {
        let mut c = Some(self);
        while let Some(n) = c {
            if n.slow.load(Relaxed) {
                return true;
            }
            c = n.parent.as_deref();
        }
        false
    }
}

/// What one worker thread is listing right now, for the watchdog.
struct Active {
    meta: Arc<DirMeta>,
    me: Arc<Cancel>,
    start_ns: u64,
}

#[derive(Default)]
struct Slot {
    active: Mutex<Option<Active>>,
    /// Time of the last sign of progress, nanoseconds since the scan started.
    last_ns: AtomicU64,
}

struct Shared {
    next: AtomicU32,
    policy: Policy,
    baseline: Baseline,
    slots: Vec<Slot>,
    t0: Instant,
}

impl Shared {
    fn now(&self) -> u64 {
        self.t0.elapsed().as_nanos() as u64
    }
    fn baseline(&self) -> Option<u64> {
        self.baseline.ns_per_entry(self.policy.warmup_entries)
    }
}

/// State carried to every directory task. `cancel` is the parent directory's node.
#[derive(Clone)]
struct Ctx {
    shared: Arc<Shared>,
    cancel: Arc<Cancel>,
    tx: mpsc::Sender<Batch>,
}

fn spawn_dir(ctx: Ctx, meta: Arc<DirMeta>, path: PathBuf) {
    rayon::spawn(move || run_dir(ctx, meta, path));
}

fn run_dir(ctx: Ctx, meta: Arc<DirMeta>, path: PathBuf) {
    let sh = &ctx.shared;
    let mut batch =
        Batch { meta: meta.clone(), list_ns: 0, entries: 0, status: Status::Complete, files: Vec::new(), counters: Counters::default() };
    if ctx.cancel.tripped() {
        batch.status = Status::Skipped;
        let _ = ctx.tx.send(batch);
        return;
    }
    let me = Cancel::new(Some(ctx.cancel.clone()));
    let start_ns = sh.now();
    let slot = rayon::current_thread_index().and_then(|i| sh.slots.get(i));
    if let Some(sl) = slot {
        sl.last_ns.store(start_ns, Relaxed);
        *sl.active.lock().unwrap() = Some(Active { meta: meta.clone(), me: me.clone(), start_ns });
    }
    // Window checkpoint (listing-relative ns, entries) at the last healthy evaluation.
    let (mut ck_ns, mut ck_entries) = (0u64, 0u32);
    let window_ns = (sh.policy.grace_ns / 2).max(1);
    match std::fs::read_dir(&path) {
        Err(_) => batch.counters.errors += 1,
        Ok(rd) => {
            for e in rd {
                batch.entries += 1;
                // The watchdog abandoned this listing while it was blocked: stop right away.
                if me.slow.load(Relaxed) {
                    batch.status = Status::Cut;
                    break;
                }
                // Judged on every entry, not every Nth: single calls on a filter-backed tree can
                // block for seconds, and a clock read (~25 ns) is cheap next to ~40 us per entry.
                if sh.policy.enabled {
                    let now = sh.now();
                    if let Some(sl) = slot {
                        sl.last_ns.store(now, Relaxed);
                    }
                    let listed = now - start_ns;
                    if listed - ck_ns >= window_ns {
                        let n = (batch.entries - ck_entries) as u64;
                        if is_slow(&sh.policy, listed, listed - ck_ns, n, sh.baseline()) {
                            batch.status = Status::Cut;
                            break;
                        }
                        (ck_ns, ck_entries) = (listed, batch.entries);
                    }
                }
                let Ok(e) = e else {
                    batch.counters.errors += 1;
                    continue;
                };
                // On Windows this comes from the directory listing record: no extra syscall.
                let Ok(md) = e.metadata() else {
                    batch.counters.errors += 1;
                    continue;
                };
                let ft = md.file_type();
                let attrs = attrs_of(&md);
                let reparse = attrs & ATTR_REPARSE_POINT != 0;
                // Junctions and directory symlinks report is_symlink() and not is_dir(); they can
                // point back up the tree and are never entered.
                if ft.is_symlink() {
                    if attrs & ATTR_DIRECTORY != 0 {
                        batch.counters.reparse_dirs += 1;
                    } else {
                        batch.counters.reparse_files += 1;
                    }
                } else if ft.is_dir() && reparse && sh.policy.skip_reparse {
                    batch.counters.reparse_dirs += 1;
                } else if ft.is_dir() {
                    let child = sh.next.fetch_add(1, Relaxed);
                    let cm = Arc::new(DirMeta { id: child, parent: meta.id, attrs, name: e.file_name().into_boxed_os_str() });
                    spawn_dir(Ctx { cancel: me.clone(), ..ctx.clone() }, cm, e.path());
                } else if ft.is_file() {
                    if reparse {
                        batch.counters.reparse_files += 1;
                    }
                    batch.files.push(FileRow {
                        dir: meta.id,
                        name: e.file_name().into_boxed_os_str(),
                        size: md.len(),
                        mtime: unix_secs(md.modified()),
                        ctime: unix_secs(md.created()),
                        attrs,
                    });
                }
            }
        }
    }
    let ns = sh.now() - start_ns;
    if batch.status == Status::Complete && is_slow(&sh.policy, ns, ns, batch.entries as u64, sh.baseline()) {
        batch.status = Status::Cut;
    }
    if batch.status.is_cut() {
        // Directories below this one that have not started yet will skip themselves.
        me.slow.store(true, Relaxed);
    } else {
        sh.baseline.record(ns, batch.entries);
    }
    if let Some(sl) = slot {
        *sl.active.lock().unwrap() = None;
    }
    batch.list_ns = ns;
    let _ = ctx.tx.send(batch);
}

/// Abandon listings that have shown no progress for too long. Returns placeholder batches.
fn watchdog(sh: &Shared, abandoned: &mut HashSet<u32>) -> Vec<Batch> {
    let mut out = Vec::new();
    if !sh.policy.enabled || sh.policy.stall_ns == 0 {
        return out;
    }
    let known = sh.baseline().is_some();
    let now = sh.now();
    for sl in &sh.slots {
        let g = sl.active.lock().unwrap();
        let Some(a) = g.as_ref() else { continue };
        if is_stalled(&sh.policy, now.saturating_sub(sl.last_ns.load(Relaxed)), known) && abandoned.insert(a.meta.id) {
            a.me.slow.store(true, Relaxed);
            out.push(Batch {
                meta: a.meta.clone(),
                list_ns: now - a.start_ns,
                entries: 0,
                status: Status::Stalled,
                files: Vec::new(),
                counters: Counters::default(),
            });
        }
    }
    out
}

/// Walk `root` on rayon's global pool.
pub fn scan(root: &Path, mode: Mode) -> Index {
    scan_with(root, mode.policy(), None)
}

/// Walk `root` on `pool`, or the global pool when `None`. The calling thread must not be a worker
/// of that pool: it blocks collecting results and running the watchdog.
pub fn scan_with(root: &Path, policy: Policy, pool: Option<&rayon::ThreadPool>) -> Index {
    let threads = pool.map_or_else(rayon::current_num_threads, |p| p.current_num_threads());
    let shared = Arc::new(Shared {
        next: AtomicU32::new(1),
        policy,
        baseline: Baseline::default(),
        slots: (0..threads).map(|_| Slot::default()).collect(),
        t0: Instant::now(),
    });
    let (tx, rx) = mpsc::channel();
    let root_meta = Arc::new(DirMeta { id: 0, parent: NO_PARENT, attrs: 0, name: root.as_os_str().into() });
    let ctx = Ctx { shared: shared.clone(), cancel: Cancel::new(None), tx };
    let root_path = root.to_path_buf();
    match pool {
        Some(p) => p.spawn(move || run_dir(ctx, root_meta, root_path)),
        None => spawn_dir(ctx, root_meta, root_path),
    }

    // Every allocated id must report exactly once. Ids are allocated before their task runs, so
    // `received == next` can only hold when nothing is left in flight. Abandoned listings are
    // answered by the watchdog; a late real answer replaces its placeholder.
    let mut slots: Vec<Option<Batch>> = Vec::new();
    let mut received = 0usize;
    let mut abandoned = HashSet::new();
    let accept = |b: Batch, slots: &mut Vec<Option<Batch>>, received: &mut usize| {
        let i = b.meta.id as usize;
        if slots.len() <= i {
            slots.resize_with(i + 1, || None);
        }
        match &slots[i] {
            None => *received += 1,
            Some(old) if old.status == Status::Stalled && b.status != Status::Stalled => {}
            Some(_) => return,
        }
        slots[i] = Some(b);
    };
    while received < shared.next.load(Relaxed) as usize {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(b) => accept(b, &mut slots, &mut received),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        for b in watchdog(&shared, &mut abandoned) {
            accept(b, &mut slots, &mut received);
        }
    }

    let mut counters = Counters::default();
    let mut dirs = Vec::with_capacity(slots.len());
    let mut files = Vec::new();
    for b in slots.into_iter().flatten() {
        counters.errors += b.counters.errors;
        counters.reparse_dirs += b.counters.reparse_dirs;
        counters.reparse_files += b.counters.reparse_files;
        dirs.push(DirNode {
            parent: b.meta.parent,
            attrs: b.meta.attrs,
            list_ns: b.list_ns,
            entries: b.entries,
            status: b.status,
            name: b.meta.name.clone(),
        });
        files.extend(b.files);
    }
    Index { dirs, files, counters, baseline_ns: shared.baseline().unwrap_or(0) }
}

/// An outermost subtree the walker cut, with what it cost before being cut.
pub struct CutReport {
    pub dir: u32,
    pub stalled: bool,
    pub list_ns: u64,
    pub entries: u32,
    /// Directories below it that were discovered but not listed.
    pub dirs_below: u64,
}

impl Index {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    pub fn dir_path(&self, id: u32) -> PathBuf {
        let mut chain = Vec::new();
        let mut c = id;
        while c != NO_PARENT {
            chain.push(c);
            c = self.dirs[c as usize].parent;
        }
        let mut p = PathBuf::new();
        for &c in chain.iter().rev() {
            p.push(&*self.dirs[c as usize].name);
        }
        p
    }

    pub fn file_path(&self, i: usize) -> PathBuf {
        let f = &self.files[i];
        self.dir_path(f.dir).join(&*f.name)
    }

    /// Visit every file with its full path, rebuilding each directory path only once.
    pub fn each_file_path(&self, mut f: impl FnMut(usize, &FileRow, &Path)) {
        let mut cur = NO_PARENT;
        let mut dir = PathBuf::new();
        let mut full = PathBuf::new();
        for (i, row) in self.files.iter().enumerate() {
            if row.dir != cur {
                cur = row.dir;
                dir = self.dir_path(cur);
            }
            full.clear();
            full.push(&dir);
            full.push(&*row.name);
            f(i, row, &full);
        }
    }

    /// Outermost reparse-point directories that were walked, largest file count first.
    pub fn walked_reparse_dirs(&self, ru: &Rollup, n: usize) -> Vec<(u32, u64, u64)> {
        let is_rp = |id: u32| self.dirs[id as usize].attrs & ATTR_REPARSE_POINT != 0;
        let mut v: Vec<_> = (1..self.dirs.len() as u32)
            .filter(|&id| {
                is_rp(id) && {
                    let mut p = self.dirs[id as usize].parent;
                    while p != NO_PARENT && !is_rp(p) {
                        p = self.dirs[p as usize].parent;
                    }
                    p == NO_PARENT
                }
            })
            .map(|id| (id, ru.bytes[id as usize], ru.files[id as usize]))
            .collect();
        v.sort_by_key(|&(_, _, f)| std::cmp::Reverse(f));
        v.truncate(n);
        v
    }

    /// Outermost cut subtrees, slowest listing first.
    pub fn cut_report(&self, ru: &Rollup) -> Vec<CutReport> {
        let mut v: Vec<CutReport> = (0..self.dirs.len() as u32)
            .filter(|&id| self.dirs[id as usize].status.is_cut())
            .filter(|&id| {
                let mut p = self.dirs[id as usize].parent;
                while p != NO_PARENT {
                    if self.dirs[p as usize].status.is_cut() {
                        return false;
                    }
                    p = self.dirs[p as usize].parent;
                }
                true
            })
            .map(|id| {
                let d = &self.dirs[id as usize];
                CutReport {
                    dir: id,
                    stalled: d.status == Status::Stalled,
                    list_ns: d.list_ns,
                    entries: d.entries,
                    dirs_below: ru.dirs[id as usize] - 1,
                }
            })
            .collect();
        v.sort_by_key(|c| std::cmp::Reverse(c.list_ns));
        v
    }

    /// Exact recursive size and file count for every directory in one reverse pass.
    pub fn rollup(&self) -> Rollup {
        let n = self.dirs.len();
        let (mut bytes, mut files, mut dirs) = (vec![0u64; n], vec![0u64; n], vec![1u64; n]);
        for f in &self.files {
            bytes[f.dir as usize] += f.size;
            files[f.dir as usize] += 1;
        }
        let mut depth = vec![0u16; n];
        for id in 1..n {
            depth[id] = depth[self.dirs[id].parent as usize] + 1;
        }
        for id in (1..n).rev() {
            let p = self.dirs[id].parent as usize;
            bytes[p] += bytes[id];
            files[p] += files[id];
            dirs[p] += dirs[id];
        }
        Rollup { bytes, files, dirs, depth }
    }

    /// Largest directories (excluding the root) up to `max_depth` below it.
    pub fn top_dirs(&self, ru: &Rollup, max_depth: u16, n: usize) -> Vec<(u32, u64, u64)> {
        let mut v: Vec<_> = (1..self.dirs.len() as u32)
            .filter(|&id| ru.depth[id as usize] <= max_depth)
            .map(|id| (id, ru.bytes[id as usize], ru.files[id as usize]))
            .collect();
        v.sort_by_key(|&(_, b, _)| std::cmp::Reverse(b));
        v.truncate(n);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(p: &Path, n: usize) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![b'x'; n]).unwrap();
    }

    #[test]
    fn rollup_is_exact_at_every_level() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        write(&r.join("a/one.bin"), 100);
        write(&r.join("a/b/two.bin"), 200);
        write(&r.join("a/b/c/three.BIN"), 300);
        write(&r.join("top.txt"), 7);
        fs::create_dir_all(r.join("empty")).unwrap();

        let idx = scan(r, Mode::Exact);
        assert_eq!(idx.files.len(), 4);
        assert_eq!(idx.dirs.len(), 5); // root, a, a/b, a/b/c, empty
        assert_eq!(idx.counters.errors, 0);
        assert!(idx.dirs.iter().all(|d| d.status == Status::Complete));
        let ru = idx.rollup();
        assert_eq!((ru.bytes[0], ru.files[0], ru.dirs[0]), (607, 4, 5));

        let by_name = |n: &str| (0..idx.dirs.len() as u32).find(|&i| idx.dirs[i as usize].name.to_str() == Some(n)).unwrap();
        let (a, b, c, e) = (by_name("a"), by_name("b"), by_name("c"), by_name("empty"));
        assert_eq!(ru.bytes[a as usize], 600);
        assert_eq!(ru.bytes[b as usize], 500);
        assert_eq!(ru.bytes[c as usize], 300);
        assert_eq!(ru.bytes[e as usize], 0);
        assert_eq!((ru.depth[a as usize], ru.depth[b as usize], ru.depth[c as usize]), (1, 2, 3));
        assert_eq!(idx.top_dirs(&ru, 1, 10).len(), 2); // a and empty only
        assert_eq!(idx.top_dirs(&ru, 3, 1)[0].1, 600);
    }

    #[test]
    fn paths_round_trip() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("x/y/file.txt"), 3);
        write(&t.path().join("x/other.txt"), 3);
        let idx = scan(t.path(), Mode::Exact);
        let mut seen = 0;
        idx.each_file_path(|i, _, p| {
            assert!(p.is_file(), "{p:?}");
            assert_eq!(p, idx.file_path(i));
            seen += 1;
        });
        assert_eq!(seen, 2);
    }

    #[cfg(windows)]
    #[test]
    fn junction_is_not_followed() {
        let t = tempfile::tempdir().unwrap();
        let (real, link) = (t.path().join("real"), t.path().join("link"));
        write(&real.join("data.bin"), 1000);
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("mklink /J unavailable, skipping");
            return;
        }
        let idx = scan(t.path(), Mode::Exact);
        assert_eq!(idx.files.len(), 1, "junction target counted twice");
        assert_eq!(idx.counters.reparse_dirs, 1);
        assert_eq!(idx.total_bytes(), 1000);
    }

    #[test]
    fn verdict_needs_baseline_grace_and_ratio() {
        let p = Mode::Adaptive.policy(); // grace 2 s, ratio 20
        let base = Some(30_000); // 30 us per entry
        let s = 1_000_000_000;
        // Slow rate but inside the grace period: not judged yet.
        assert!(!is_slow(&p, s, s, 1, base));
        // Past grace, 9 ms/entry (the measured WinSxS listing): cut.
        assert!(is_slow(&p, 3 * s, 3 * s, 330, base));
        // Past grace but only 2x the baseline per entry (a big healthy directory): kept.
        assert!(!is_slow(&p, 3 * s, 3 * s, 50_000, base));
        // No baseline yet (cold start): never judged, however slow.
        assert!(!is_slow(&p, 100 * s, 100 * s, 1, None));
        // Exact mode never cuts.
        assert!(!is_slow(&Mode::Exact.policy(), 1_000 * s, 1_000 * s, 1, base));
        // Fast is stricter than adaptive.
        assert!(is_slow(&Mode::Fast.policy(), s / 2, s / 2, 100, base));
        assert!(!is_slow(&p, s / 2, s / 2, 100, base));
    }

    #[test]
    fn recent_rate_catches_a_listing_that_turns_slow() {
        let p = Mode::Adaptive.policy();
        let base = Some(40_000); // 40 us; threshold is 800 us per entry
        let s = 1_000_000_000;
        // 10 s total: the first 8 s were healthy (200k entries), the last 2 s only 1.5k entries.
        // Lifetime average is 10 s / 201.5k = 50 us (not slow), the recent window is 1.3 ms (slow).
        assert!(10 * s / 201_500 <= 40_000 * p.ratio);
        assert!(is_slow(&p, 10 * s, 2 * s, 1_500, base));
        // The same listing while still healthy in its window is kept.
        assert!(!is_slow(&p, 10 * s, 2 * s, 100_000, base));
    }

    #[test]
    fn stall_needs_a_known_baseline_and_a_long_silence() {
        let a = Mode::Adaptive.policy(); // stall after 3 s
        let s = 1_000_000_000;
        assert!(is_stalled(&a, 4 * s, true));
        assert!(!is_stalled(&a, 2 * s, true));
        // A spun-down disk waking up on the very first directory must not be abandoned.
        assert!(!is_stalled(&a, 30 * s, false));
        assert!(!is_stalled(&Mode::Exact.policy(), 1_000 * s, true));
        assert!(is_stalled(&Mode::Fast.policy(), 2 * s, true));
    }

    #[test]
    fn baseline_waits_for_warmup_and_tracks_healthy_listings() {
        let b = Baseline::default();
        assert_eq!(b.ns_per_entry(2_000), None);
        b.record(10_000_000, 1_000);
        assert_eq!(b.ns_per_entry(2_000), None);
        b.record(30_000_000, 3_000);
        assert_eq!(b.ns_per_entry(2_000), Some(10_000));
        b.record(1, 1_000_000);
        assert_eq!(b.ns_per_entry(2_000), Some(2_000)); // floored
    }

    #[test]
    fn cancel_is_seen_by_descendants_only() {
        let root = Cancel::new(None);
        let a = Cancel::new(Some(root.clone()));
        let b = Cancel::new(Some(a.clone()));
        let sibling = Cancel::new(Some(root.clone()));
        assert!(!b.tripped());
        a.slow.store(true, Relaxed);
        assert!(a.tripped() && b.tripped());
        assert!(!sibling.tripped() && !root.tripped());
    }

    #[test]
    fn a_cut_directory_prunes_everything_below_it() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        write(&r.join("a/b/c/deep.bin"), 10);
        write(&r.join("a/mid.bin"), 10);
        write(&r.join("top.bin"), 10);
        // No warm-up, no grace, ratio 0: every judged listing is slow.
        let always = Policy { enabled: true, grace_ns: 0, ratio: 0, warmup_entries: 0, stall_ns: 0, skip_reparse: false };
        // One worker thread, so children start only after their parent finished and set the cut.
        let one = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
        let idx = scan_with(r, always, Some(&one));
        // The root is cut as soon as it is judged; nothing below it may be listed.
        assert_eq!(idx.dirs[0].status, Status::Cut);
        assert!(!idx.files.iter().any(|f| &*f.name == "deep.bin"));
        assert!(idx.dirs.iter().skip(1).all(|d| d.status == Status::Skipped), "children that were discovered must skip");
        let ru = idx.rollup();
        let cuts = idx.cut_report(&ru);
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].dir, 0);

        let full = scan(r, Mode::Exact);
        assert_eq!(full.files.len(), 3);
    }

    #[test]
    fn walk_terminates_with_the_watchdog_enabled() {
        let t = tempfile::tempdir().unwrap();
        for i in 0..50 {
            write(&t.path().join(format!("d{i}/f.bin")), 5);
        }
        let idx = scan(t.path(), Mode::Fast);
        assert_eq!(idx.files.len(), 50);
        assert!(idx.dirs.iter().all(|d| d.status == Status::Complete));
    }
}
