<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/social/hero-dark.png">
    <img src="brand/social/hero-light.png" alt="FSX Isoline. Scan once. Ask in milliseconds. 181,515 files indexed, full scan 2.6 s against 36.3 s for Get-ChildItem, du from the index 24 ms." width="100%">
  </picture>

  <p>
    <a href="https://github.com/L2-ootm/fsx-isoline/actions/workflows/ci.yml"><img src="https://github.com/L2-ootm/fsx-isoline/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
    <a href="https://crates.io/crates/fsx-isoline"><img src="https://img.shields.io/crates/v/fsx-isoline?color=00A3B8&label=crates.io" alt="crates.io"></a>
    <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-0E1218" alt="License: MIT OR Apache-2.0"></a>
    <img src="https://img.shields.io/badge/MCP-server-0E1218" alt="MCP server">
  </p>

  <p>
    <a href="https://l2-ootm.github.io/fsx-isoline/"><b>Docs</b></a> ·
    <a href="#install">Install</a> ·
    <a href="#mcp-setup">MCP setup</a> ·
    <a href="docs/BENCHMARKS.md">Benchmarks</a> ·
    <a href="CHANGELOG.md">Changelog</a>
  </p>
</div>

**FSX Isoline** (the command is `fsx`) walks a drive once, keeps the result in a local SQLite index, and answers "what is using space", "where is
that file", "what changed" and "what is duplicated" from the index in milliseconds. The same queries are served to
AI agents as MCP tools, with small JSON answers instead of directory dumps. A local memory vault lets agents
recall notes about people, decisions and runbooks within a token budget.

One Rust binary. No service, no account, no network use except one opt-in model download.

The name: an isoline is a contour line on a map, a line through points of equal height. The index draws the same kind
of map of a disk, so you can see where the space is without walking the ground again.

## 30-second demo

<p align="center">
  <img src="brand/demo/fsx-demo.svg" alt="Recorded fsx session: scan, du, find, dups, and memory add and recall on a demo folder" width="100%">
</p>

Every line above is real output from `fsx` on a generated demo folder
([`brand/demo/record.py`](brand/demo/record.py) records it; the transcript is in
[`brand/demo/transcript.json`](brand/demo/transcript.json)).

```text
> fsx scan D:\              # walk once, write the index (adaptive mode by default)
> fsx du D:\ --top 10       # biggest folders, from the index
> fsx find D:\ --ext mp4,mkv --min-size 1GB
> fsx since 1d D:\Projects  # created or modified in the last day, as of the last scan
> fsx dups D:\ --min-size 1MB
```

## Why

Agents and scripts explore disks by walking them: recursive `Get-ChildItem`, `find`, `dir /s`. Every session pays
for the walk again, and the output floods the model's context. fsx pays once and then answers from an index:

| On `C:\Windows`, 181,515 files, warm cache | Time |
|---|---|
| `Get-ChildItem -Recurse -File` + sum of sizes | 36.3 s |
| `fsx scan --mode exact` (walk + write the index) | 2.6 s |
| `fsx du` from the index | 23.7 ms |
| `fsx find --ext dll --min-size 10MB` | 133.8 ms |

Both tools counted the same 181,515 files and 46,273,462,957 bytes.

| On a 1 TB spinning disk, 157,108 files | Cold cache | Warm cache |
|---|---|---|
| `Get-ChildItem -Recurse -File` + sum of sizes | 28.3 s | 16.9 s |
| `fsx scan --mode exact` | 14.5 s | 0.98 s |
| `fsx du` from the index | 98 ms | 98 ms |

Cold means the Windows file cache was purged before each run. On a cold spinning disk the walk is seek-bound, so the
first scan gains about 2x; every query after it comes from the index. Method, machine and caveats:
[docs/BENCHMARKS.md](docs/BENCHMARKS.md).

## Install

**From a release** (Windows x64, Linux x64, macOS arm64): download the archive for your platform from
[Releases](https://github.com/L2-ootm/fsx-isoline/releases), check it against `SHA256SUMS.txt`, and put `fsx` (or `fsx.exe`)
on your `PATH`.

**From source** (Rust 1.89 or newer):

```sh
cargo install fsx-isoline      # installs the `fsx` binary
# or
git clone https://github.com/L2-ootm/fsx-isoline && cd fsx-isoline && cargo build --release
```

SQLite is compiled in (`rusqlite` with `bundled`), so there is nothing else to install.
Agents can follow [install.md](install.md), which also registers the MCP server.

## Commands

| Command | What it does |
|---|---|
| `fsx scan <root> [--mode adaptive\|exact\|fast]` | Walk a folder or drive and (re)build its index. Hashes of unchanged files are kept. |
| `fsx du <path> [--depth 1] [--top 15]` | Biggest subfolders, with file counts and sizes. |
| `fsx find <under> [--name GLOB] [--ext a,b] [--min-size] [--max-size] [--newer] [--older] [--sort size\|recent\|name]` | Find files by name, extension, size and time. |
| `fsx since <7d\|12h\|2026-10-01> <under>` | Files created or modified after a time, newest first. |
| `fsx dups <under> [--min-size 1MB] [--hash-threads 4]` | Duplicate files: size, then head and tail, then full BLAKE3. Hashes are cached in the index. |
| `fsx status` | Indexed roots, their age, size and completeness. |
| `fsx mem <add\|recall\|get\|link\|supersede\|reindex\|stats\|model>` | The memory vault (below). |
| `fsx mcp` | MCP server on stdio. |

Add `--json` to any command for machine output. Answers reflect the last scan; each one carries `index_age_s`.

**Scan modes.** `adaptive` (default) times every directory listing and cuts subtrees that are pathologically slow,
for example Windows container layers, reporting each cut in `cut_dirs` so the gap is visible. `exact` lists
everything however long it takes. `fast` cuts sooner and skips reparse-point directories. Junctions and directory
symlinks are never followed in any mode.

## MCP setup

`fsx mcp` speaks MCP over stdio (JSON-RPC 2.0, newline-delimited) and exposes nine tools:
`fsx_scan`, `fsx_du`, `fsx_find`, `fsx_since`, `fsx_dups`, `fsx_status`, `fsx_mem_recall`, `fsx_mem_get`, `fsx_mem_add`.

**Claude Code**

```sh
claude mcp add fsx --scope user -- fsx mcp
```

**Claude Desktop, Cursor, Windsurf, VS Code and other clients** that read an `mcpServers` block:

```json
{
  "mcpServers": {
    "fsx": { "command": "fsx", "args": ["mcp"] }
  }
}
```

**One-click install** (registers `fsx mcp`; install the binary first):
[Install in VS Code](https://insiders.vscode.dev/redirect?url=vscode%3Amcp%2Finstall%3F%7B%22name%22%3A%22fsx%22%2C%22command%22%3A%22fsx%22%2C%22args%22%3A%5B%22mcp%22%5D%7D) ·
[Install in Cursor](https://cursor.com/en/install-mcp?name=fsx&config=eyJjb21tYW5kIjoiZnN4IiwiYXJncyI6WyJtY3AiXX0%3D)

Use the full path to the binary if it is not on the `PATH` of the client (on Windows, escape backslashes:
`"C:\\tools\\fsx.exe"`). Per-client file locations are in [docs/MCP.md](docs/MCP.md).

The server sends instructions with `initialize`: check `index_age_s`, say when totals are partial, recall memory
before fetching full notes. Results contain real paths; the instructions tell the agent not to send them to third
parties.

## Memory vault

The vault is a folder of Markdown notes with YAML front matter: `~/.fsx/vault` by default
(`%USERPROFILE%\.fsx\vault` on Windows), or `FSX_VAULT`. The notes are the source of truth; a SQLite FTS5 index is
derived from them and rebuilt when any file changes, so notes can be edited by hand.

```sh
fsx mem add --type decision --title "Raw video lives on the archive disk" --body "Move raw footage after the edit."
fsx mem recall "where does raw footage go"     # ids, titles, one-line summaries, within a token budget
fsx mem get decisions/2026-11-28-raw-video-lives-on-the-archive-disk
fsx mem supersede <old-id> <new-id>            # old note stays on disk, stops being recalled
```

- Note types: `person`, `project`, `decision`, `lesson`, `runbook`, `open`, `fact`, `design`, each in its own folder.
- Ranking: BM25 over weighted fields, entity matches and a type hint, fused with Reciprocal Rank Fusion.
- `add` refuses e-mail addresses, phone numbers and token-like secrets.
- The vault folder is hidden from `find` and `du` results.

Details: [docs/MEMORY.md](docs/MEMORY.md).

### Optional semantic recall

`fsx mem model pull` downloads a static embedding model
([minishlab/potion-multilingual-128M](https://huggingface.co/minishlab/potion-multilingual-128M), MIT, pinned to a
commit, 512 MB) into the data folder. With it, recall also finds paraphrases that share no word with the note. Nothing stays
resident: a call reads only the embedding rows it needs. Without the model, recall is FTS5 only. Turn it off with
`semantic = false` in `<vault>/_design/mem.toml`. This is the only network access fsx makes, and only when you run
`pull`.

## Privacy and safety

- Indexes live in `%LOCALAPPDATA%\fsx` (Windows) or `~/.local/share/fsx` (elsewhere), or `FSX_HOME`. An index of
  paths is sensitive: keep it out of synced folders.
- Folders named `.ssh`, `.gnupg` and `.fsx` are never listed in results (they still count in folder totals;
  `hidden_by_deny_list` says how many matches were hidden). Add your own with `FSX_DENY=.aws;private`.
- fsx never modifies, moves or deletes files outside its own index and vault.

See [SECURITY.md](SECURITY.md).

## Platforms

| | Windows | Linux | macOS |
|---|---|---|---|
| Tests pass | yes (24, CI) | yes (CI) | yes (CI) |
| Benchmarked | yes | no | no |
| Junction and reparse-point handling, file attributes | yes | n/a (symlinks are not followed) | n/a |
| `scan`, `du`, `find`, `since`, `dups`, `mem`, `mcp` | yes | yes | expected, unverified |

fsx was built and tuned on Windows and has had real use only there. The Windows-only parts are the file-attribute
bits and the junction test; everything else is portable Rust. Paths in the index use the platform separator.

## Status

Version 0.1.0. The index format and JSON fields may change before 1.0. Not done yet: incremental updates from
file-system events (today a rescan rebuilds the index, keeping cached hashes), and Linux/macOS benchmarks.

## Contributing

Issues and pull requests are welcome; read [CONTRIBUTING.md](CONTRIBUTING.md) first. Security reports:
[SECURITY.md](SECURITY.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work, as defined
in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

<sub>Designed and built by L2 Systems in the L2 Research Lab.</sub>
