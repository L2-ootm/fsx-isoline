# FSX Isoline v0.1.0 launch kit (English)

Drafts only. Nothing here is posted until the maintainer approves publishing. Every number comes from `docs/BENCHMARKS.md`
(measured 2026-11-28, `C:\Windows`, warm cache, Ryzen 7 5700X, NVMe, Windows 11 build 26200) or from the test runs
recorded in the README "Platforms" table. Patterns follow `brand/RESEARCH.md`.

## Repository

**Description** (GitHub "About", 140 chars max):

> Disk index for people and AI agents: du, find, changes and duplicates in milliseconds, as a CLI and an MCP server. One Rust binary.

**Website:** `https://l2-ootm.github.io/fsx-isoline/`

**Topics:** `rust`, `cli`, `mcp`, `mcp-server`, `model-context-protocol`, `ai-agents`, `filesystem`, `disk-usage`,
`du`, `duplicate-files`, `file-search`, `indexer`, `sqlite`, `windows`, `claude-code`

**Social preview:** upload `brand/social/social-preview.png` (1280x640) in Settings.

## Release notes: v0.1.0

> **FSX Isoline 0.1.0** is the first public release. The command is `fsx`.
>
> FSX Isoline walks a drive once, keeps the result in a local SQLite index, and answers "what is using space", "where
> is that file", "what changed" and "what is duplicated" from the index. The same queries are served to AI agents as
> MCP tools, with small JSON answers instead of directory dumps.
>
> On `C:\Windows` (181,515 files, warm cache) a full scan took 2.6 s, against 36.3 s for `Get-ChildItem -Recurse`.
> Both counted the same files and bytes. `du` from the index took 23.7 ms. Method and caveats: docs/BENCHMARKS.md.
>
> **In this release**
> - `fsx scan` with `adaptive`, `exact` and `fast` modes; slow subtrees cut by `adaptive` are reported in `cut_dirs`.
> - `du`, `find`, `since`, `dups`, `status`, all with `--json` and `index_age_s`.
> - Duplicates by size, head and tail, then full BLAKE3; hashes cached across rescans.
> - `fsx mcp`: nine MCP tools over stdio.
> - `fsx mem`: a Markdown memory vault with token-budgeted recall and optional local semantic recall.
>
> **Known limits**
> - Tests pass on Windows (24) and Linux (23); macOS builds in CI but has not been run by hand.
> - Benchmarks exist for Windows only. No cold-cache numbers yet.
> - A rescan rebuilds the index (keeping cached hashes); there are no file-system-event updates yet.
>
> **Install:** archives for Windows x64, Linux x64 and macOS arm64 below, with `SHA256SUMS.txt`, or
> `cargo install fsx-isoline`.

## Launch post (Hacker News "Show HN" / blog)

**Title:** Show HN: FSX Isoline, a disk index that answers du/find/dups in milliseconds, also over MCP

> Coding agents answer "what is using space here" and "where is that file" by walking the disk: `Get-ChildItem
> -Recurse`, `find`, `dir /s`. Every session pays for the walk again, and the output fills the model's context.
>
> FSX Isoline walks a drive once and keeps a SQLite index. After that, `du`, `find`, `since` (what changed) and `dups`
> answer from the index. On `C:\Windows`, 181,515 files, warm cache, on a Ryzen 7 5700X with NVMe:
>
> - `Get-ChildItem -Recurse -File` plus a size sum: 36.3 s
> - `fsx scan --mode exact` (walk and write the index): 2.6 s
> - `fsx du` from the index: 23.7 ms (includes process start)
>
> Both tools counted the same 181,515 files and 46,273,462,957 bytes. The script is `bench/bench.ps1` and the method
> is in docs/BENCHMARKS.md. On a 1 TB spinning disk with the Windows file cache purged, the first scan
> takes 14.5 s against 28.3 s for Get-ChildItem (seek-bound, so about 2x); warm it is 0.98 s against 16.9 s.
> I have not benchmarked Linux or macOS yet.
>
> The same binary runs `fsx mcp`, an MCP server with nine tools, so Claude Code, Cursor and others get a JSON answer of
> a few lines instead of a directory dump. Each answer carries `index_age_s` so the agent knows how stale it is.
>
> Other details:
> - The default `adaptive` mode times each directory listing and cuts subtrees that are pathologically slow (Windows
>   container layers, for example). It lists every cut, so the gap is visible instead of silent.
> - Duplicates: size, then 64 KB head and tail, then full BLAKE3. Hashes survive rescans.
> - A small memory vault (Markdown notes, FTS5, optional static embeddings) lets agents recall decisions and runbooks
>   within a token budget.
> - Local only. The only network access is an opt-in model download. `.ssh`, `.gnupg` and your own deny list never
>   appear in results.
>
> It was built and used on Windows; Linux passes the tests; macOS is untested by hand. Feedback on other platforms is
> what I need most.
>
> https://github.com/L2-ootm/fsx-isoline

## Social posts

**1. Launch (X / Bluesky / LinkedIn)**

> FSX Isoline 0.1.0: scan a drive once, then du, find, "what changed" and duplicates answer from a local index.
> C:\Windows, 181,515 files: 2.6 s scan vs 36.3 s Get-ChildItem. du from the index: 23.7 ms.
> CLI and MCP server, one Rust binary, MIT or Apache-2.0.
> https://github.com/L2-ootm/fsx-isoline
> [attach brand/demo/fsx-demo.gif]

**2. The agent angle**

> Agents explore disks by walking them, every session, and paste the dump into their context.
> FSX Isoline gives them nine MCP tools that answer from an index instead: a few lines of JSON, with the index age attached.
> `claude mcp add fsx --scope user -- fsx mcp`
> https://github.com/L2-ootm/fsx-isoline

**3. The honest-gap angle**

> A detail I like in FSX Isoline: the default scan mode times every directory and skips the pathologically slow ones
> (Windows container layers), but it lists every cut in `cut_dirs`. A partial answer says it is partial.
> `--mode exact` when you need every file.
> https://github.com/L2-ootm/fsx-isoline
