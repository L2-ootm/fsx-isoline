//! walkbench: measure walk speed, exact size roll-ups and duplicate detection on one tree (no index written).
//!
//! cargo run --release --example walkbench -- <root> [--mode exact|adaptive|fast] [--profile] [--sweep 4,16] [--hash]
//!
//! Default: walk + exact per-directory roll-up + top extensions.
//! --sweep 4,8,16  walk the tree once per thread count (after one warm-up) and print each time.
//! --hash          duplicate detection: size -> head+tail hash -> full blake3 (only colliding files).
//! --hash-all      fully hash every file (for a complete manifest).
use fsx_indexer::{hash, walk};

use clap::Parser;
use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::time::Instant;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Directory (or drive root) to index.
    root: PathBuf,
    /// Walker threads (default: rayon's default, one per logical CPU).
    #[arg(long)]
    threads: Option<usize>,
    /// Comma-separated thread counts: time one walk per count, then continue with the normal run.
    #[arg(long, value_delimiter = ',')]
    sweep: Vec<usize>,
    /// How many directories / duplicate groups to print.
    #[arg(long, default_value_t = 15)]
    top: usize,
    /// exact: list everything. adaptive: cut subtrees the walker finds far slower than the rest.
    /// fast: cut sooner and skip non-link reparse directories.
    #[arg(long, value_enum, default_value_t = walk::Mode::Adaptive)]
    mode: walk::Mode,
    /// Print the slowest directory listings.
    #[arg(long)]
    profile: bool,
    /// Roll-up depth below the root.
    #[arg(long, default_value_t = 3)]
    depth: u16,
    /// Find duplicates (size -> partial -> full hash).
    #[arg(long)]
    hash: bool,
    /// Fully hash every file; implies --hash.
    #[arg(long)]
    hash_all: bool,
    /// Hash threads. Keep this low on a spinning disk.
    #[arg(long, default_value_t = 4)]
    hash_threads: usize,
    /// Ignore files smaller than this when hashing.
    #[arg(long, default_value_t = 0)]
    min_hash_bytes: u64,
    /// Write TSV: size, mtime_unix, ctime_unix, attrs, hash_or_dash, path.
    #[arg(long)]
    manifest: Option<PathBuf>,
    /// Write duplicate groups as CSV: group, size, hash, path.
    #[arg(long)]
    dups_csv: Option<PathBuf>,
}

/// println! that ignores a closed pipe (`walkbench ... | head`) instead of panicking.
macro_rules! say {
    ($($a:tt)*) => {{
        let _ = writeln!(std::io::stdout(), $($a)*);
    }};
}

fn gb(b: u64) -> f64 {
    b as f64 / 1e9
}

fn pool(threads: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new().num_threads(threads).build().expect("walker pool")
}

fn scan(root: &std::path::Path, mode: walk::Mode, threads: Option<usize>) -> walk::Index {
    match threads {
        Some(n) => walk::scan_with(root, mode.policy(), Some(&pool(n))),
        None => walk::scan(root, mode),
    }
}

fn csv_field(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn main() -> std::io::Result<()> {
    let cli = Cli::parse();
    if !cli.root.is_dir() {
        eprintln!("error: {} is not a readable directory", cli.root.display());
        std::process::exit(2);
    }

    if !cli.sweep.is_empty() {
        // The first pass only warms the OS cache so the counts are comparable.
        scan(&cli.root, cli.mode, Some(cli.sweep[0]));
        for &n in &cli.sweep {
            let t = Instant::now();
            let idx = scan(&cli.root, cli.mode, Some(n));
            let s = t.elapsed().as_secs_f64();
            let entries = (idx.files.len() + idx.dirs.len()) as f64;
            say!("SWEEP threads={n:<3} {s:>8.2}s  ({:.0} entries/s)", entries / s);
        }
    }

    let t0 = Instant::now();
    let idx = scan(&cli.root, cli.mode, cli.threads);
    let walk_s = t0.elapsed().as_secs_f64();
    let c = idx.counters;
    say!(
        "WALK  {:>9} files {:>8} dirs {:>6} errors {:>5} reparse-dirs {:>5} reparse-files {:>8.1} GB  in {walk_s:.2}s  ({:.0} entries/s)",
        idx.files.len(),
        idx.dirs.len(),
        c.errors,
        c.reparse_dirs,
        c.reparse_files,
        gb(idx.total_bytes()),
        (idx.files.len() + idx.dirs.len()) as f64 / walk_s
    );

    let ru = idx.rollup();
    say!("ROLLUP top {} dirs (depth<={}):", cli.top, cli.depth);
    for (id, bytes, files) in idx.top_dirs(&ru, cli.depth, cli.top) {
        say!("  {:>8.2} GB {:>9} files  {}", gb(bytes), files, idx.dir_path(id).display());
    }
    say!("BASE  {:.1} us/entry over listings that were not cut", idx.baseline_ns as f64 / 1e3);
    let cuts = idx.cut_report(&ru);
    if !cuts.is_empty() {
        say!("CUT   {} slow subtrees skipped (totals above exclude what was not listed):", cuts.len());
        for c in cuts.iter().take(cli.top) {
            say!(
                "  {} after {:>7.0} ms, {:>6} entries seen, {:>7} dirs below skipped  {}",
                if c.stalled { "STALLED" } else { "cut    " },
                c.list_ns as f64 / 1e6,
                c.entries,
                c.dirs_below,
                idx.dir_path(c.dir).display()
            );
        }
    }
    let rp = idx.walked_reparse_dirs(&ru, 5);
    if !rp.is_empty() {
        say!("REPARSE outermost reparse dirs walked:");
        for (id, bytes, files) in rp {
            say!("  {:>8.2} GB {:>9} files  {}", gb(bytes), files, idx.dir_path(id).display());
        }
    }
    if cli.profile {
        say!(
            "PROFILE slowest directory listings (sum of listing time across threads: {:.1}s):",
            idx.dirs.iter().map(|d| d.list_ns).sum::<u64>() as f64 / 1e9
        );
        let mut order: Vec<u32> = (0..idx.dirs.len() as u32).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(idx.dirs[i as usize].list_ns));
        for &i in order.iter().take(cli.top) {
            let d = &idx.dirs[i as usize];
            say!(
                "  {:>8.0} ms {:>8} entries {:>8.1} us/entry  {}",
                d.list_ns as f64 / 1e6,
                d.entries,
                d.list_ns as f64 / 1e3 / d.entries.max(1) as f64,
                idx.dir_path(i).display()
            );
        }
        let (ns, en) = idx.dirs.iter().fold((0u64, 0u64), |a, d| (a.0 + d.list_ns, a.1 + d.entries as u64));
        say!("  mean {:.1} us/entry over {} entries", ns as f64 / 1e3 / en.max(1) as f64, en);
    }
    let mut ext: HashMap<String, u64> = HashMap::new();
    for f in &idx.files {
        let e = std::path::Path::new(&f.name).extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        *ext.entry(e).or_default() += f.size;
    }
    let mut ext: Vec<_> = ext.into_iter().collect();
    ext.sort_by_key(|&(_, b)| std::cmp::Reverse(b));
    say!("EXT   {}", ext.iter().take(8).map(|(e, b)| format!(".{e}={:.1}GB", gb(*b))).collect::<Vec<_>>().join(" "));

    let mut result = None;
    if cli.hash || cli.hash_all {
        let t = Instant::now();
        let out = hash::find_dups(&idx, &hash::Opts { threads: cli.hash_threads, min_bytes: cli.min_hash_bytes, all: cli.hash_all });
        let s = &out.stats;
        say!(
            "HASH  candidates {} files {:.1} GB | partial: {} files, {:.2} GB read in {:.1}s | full: {} files, {:.1} GB in {:.1}s ({:.0} MB/s) | {} errors",
            s.candidates,
            gb(s.candidate_bytes),
            s.partial_files,
            gb(s.partial_bytes),
            s.secs_partial,
            s.full_files,
            gb(s.full_bytes),
            s.secs_full,
            s.full_bytes as f64 / 1e6 / s.secs_full.max(1e-9),
            s.errors
        );
        let wasted: u64 = out.groups.iter().map(|g| g.wasted()).sum();
        say!("DUPS  {} groups, {:.2} GB reclaimable ({:.1}s total)", out.groups.len(), gb(wasted), t.elapsed().as_secs_f64());
        for g in out.groups.iter().take(cli.top) {
            say!("  {:>8.3} GB x{:<3} {}", gb(g.wasted()), g.files.len(), idx.file_path(g.files[0]).display());
        }
        if let Some(path) = &cli.dups_csv {
            let mut w = BufWriter::new(std::fs::File::create(path)?);
            writeln!(w, "group,size,hash,path")?;
            for (n, g) in out.groups.iter().enumerate() {
                for &i in &g.files {
                    let h = out.hashes[i].map(|h| h.to_hex().to_string()).unwrap_or_default();
                    writeln!(w, "{},{},{},{}", n + 1, g.size, h, csv_field(&idx.file_path(i).to_string_lossy()))?;
                }
            }
            say!("DUPS-CSV {} groups -> {}", out.groups.len(), path.display());
        }
        result = Some(out);
    }

    if let Some(path) = &cli.manifest {
        let mut w = BufWriter::new(std::fs::File::create(path)?);
        let mut err = None;
        idx.each_file_path(|i, f, p| {
            let h = result.as_ref().and_then(|r| r.hashes[i]).map(|h| h.to_hex().to_string());
            if let Err(e) =
                writeln!(w, "{}\t{}\t{}\t{}\t{}\t{}", f.size, f.mtime, f.ctime, f.attrs, h.as_deref().unwrap_or("-"), p.display())
            {
                err = Some(e);
            }
        });
        if let Some(e) = err {
            return Err(e);
        }
        w.flush()?;
        say!("MANIFEST {} rows -> {}", idx.files.len(), path.display());
    }
    Ok(())
}
