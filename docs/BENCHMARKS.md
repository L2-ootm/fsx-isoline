# Benchmarks

Every number in this repository comes from this page. Each one was measured, with the method below, on the date shown.
No number was estimated or carried over from another machine.

## 2026-11-28: `C:\Windows`, warm cache

`C:\Windows` was chosen because every Windows machine has it, it is large, and it holds no personal files.

| Measure | Result |
|---|---|
| Files (fsx `scan --mode exact`) | 181,515 |
| Files (`Get-ChildItem -Recurse -File -Force`) | 181,515 (same) |
| Bytes, both tools | 46,273,462,957 (same) |
| Directories | 108,382 |
| **Full scan, `fsx scan --mode exact`** (walk + index write, median of 3) | **2.62 s** (walk 1.57 s) |
| Full walk, `Get-ChildItem -Recurse -File -Force \| Measure-Object Length -Sum` (median of 3) | 36.3 s |
| **`fsx du C:\Windows --top 15`** from the index (median of 15) | **23.7 ms** |
| `fsx find C:\Windows --ext dll --min-size 10MB` (median of 15) | 133.8 ms |
| `fsx since 7d C:\Windows` (median of 15) | 457.0 ms |
| Subtrees cut by the adaptive walker | 0 |

Query times are end to end: process start, open the SQLite index, run the query, print JSON.

Machine: AMD Ryzen 7 5700X (16 logical CPUs), Windows 11 Pro build 26200, NVMe system disk, fsx 0.1.0 release build.

### Method

[`bench/bench.ps1`](../bench/bench.ps1) does exactly this:

1. One warm-up pass of each tool, so both read from a warm OS metadata cache. A cold first scan is slower and was not
   measured here.
2. Baseline: `Get-ChildItem -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object Length -Sum`, 3 runs.
3. `fsx scan <root> --mode exact --json`, 3 runs, into a throwaway `FSX_HOME`.
4. `du`, `find` and `since` from the index, 15 runs each.
5. Medians are reported. The script prints one JSON object; it deletes its temporary index at the end.

Run it yourself:

```powershell
cargo build --release
pwsh bench/bench.ps1 -Fsx target/release/fsx.exe -Root C:\Windows
```

### What this does not show

- Cold cache and spinning disks: see the next section.
- Hashing speed. `dups` reads file content; its speed is the disk's read speed, not the CPU's.
- Linux and macOS. The code builds and its tests pass on Linux (see CI), but no Linux benchmark has been run yet.

## 2026-11-28: data drive on a spinning disk, cold and warm cache

A 1 TB 7200 rpm SATA hard disk (WD10EZEX), NTFS, used as a data drive: 157,108 files, 27,205 directories, 506 GB.
Same machine as above, fsx 0.1.0 (the published v0.1.0 Windows binary).

| Measure | Cold (median of 3) | Warm (median of 3) |
|---|---|---|
| Files / bytes, both tools | 157,108 / 506,074,843,075 (same) | same |
| **`fsx scan --mode exact`** (walk + index write, wall clock) | **14.5 s** (walk 13.6 s) | **0.98 s** (walk 0.34 s) |
| `Get-ChildItem -Recurse -File -Force \| Measure-Object Length -Sum` | 28.3 s | 16.9 s |
| `fsx du --top 15` from the index (median of 5) | | 98 ms |

Cold runs (each one): [`bench/purge-standby.ps1`](../bench/purge-standby.ps1) in an elevated shell first. It flushes
modified pages and purges the Windows standby list, which holds cached file data and NTFS metadata. Warm runs follow
a run of the same tool with no purge. Cold individual runs: fsx 15.6 / 13.5 / 14.5 s, Get-ChildItem 26.5 / 30.6 / 28.3 s.

What this shows and what it does not:

- On a cold spinning disk the walk is bound by disk seeks, so fsx is about 2x faster than `Get-ChildItem`, not 15x.
  Warm, fsx is about 17x faster. After the first scan, `du`, `find` and `since` answer from the index in milliseconds
  whatever the cache state.
- The standby purge does not reproduce a fresh boot exactly. The first fsx scan after a reboot on the same day took
  40.6 s (one run, default `adaptive` mode, nothing cut), slower than the purged cold runs. Some metadata survives the
  purge (for example in the disk's own cache or in memory the purge does not touch).
- In one of four cold runs in the default `adaptive` mode, the walker cut a few slow subtrees on the cold disk and
  indexed 1,672 fewer files (it reports such cuts in `cut_dirs` and `partial`). Use `--mode exact` on a cold spinning
  disk when completeness matters. All table rows above are `--mode exact` with `cut_dirs=0`.

## Why a whole drive can be slow to walk

During development on one machine, a full walk of a system drive took 119 to 140 s in `exact` mode while
`adaptive` mode finished in 9.6 to 10.7 s. Nearly all the time was one subtree: Windows container base layers under
`C:\ProgramData\Microsoft\Windows\Containers\Layers`, where a single directory listing took about 124 s.
`adaptive` (the default) measures every listing against a baseline, cuts subtrees that are more than 20x slower,
and reports each cut so the gap is visible (`cut_dirs`, `partial`). Use `--mode exact` when completeness matters
more than time. These figures were measured on the development machine (16 logical CPUs, NVMe) before this
repository existed; the script above did not produce them, and they depend on that machine's state.
