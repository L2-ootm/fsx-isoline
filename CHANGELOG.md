# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/).
Before 1.0, minor versions may change the index format and JSON fields.

## [Unreleased]

## [0.1.1] - 2026-12-10

### Added

- `fsx mem recall`: optional query expansion from `<vault>/_design/synonyms.txt` (one group of equivalent words
  per line, e.g. `cota quota`). Expanded words join the full-text search and entity matching, not the type hint or
  the embedding. The answer lists them in an `expanded` field. No file, no change.

### Changed

- Entity matching in recall uses the whole entity name or its first word only. Later words of a slug
  (`wadesk-whatsapp-desk` -> "whatsapp") are often generic and boosted every note tied to the entity.
- The semantic list leaves out superseded notes (unless `--all`), so they no longer take slots from live notes.

Measured on a private 114-note vault, 35 labelled questions (pt-BR and English), budget 1200, 8 hits, semantic on:
hit@1 17 -> 22, hit@3 24 -> 29, found in 8 33 -> 33, MRR 0.636 -> 0.745. No question ranked lower. The synonym
groups and the questions were written in the same session, so treat the size of the gain as optimistic.

## [0.1.0] - 2026-11-28

First public release, as FSX Isoline (crate `fsx-isoline`, command `fsx`).

### Added

- `fsx scan`: parallel walker (`std::fs::read_dir` + rayon) with three modes. `adaptive` (default) times every
  directory listing, cuts subtrees more than 20x slower than a measured baseline and reports each cut; `exact` lists
  everything; `fast` cuts sooner and skips reparse-point directories. Junctions and directory symlinks are never
  followed.
- Persistent SQLite index per root, written atomically (temp file and rename). Hashes of unchanged files are kept
  across rescans.
- Queries from the index: `du`, `find`, `since`, `dups`, `status`, all with `--json`.
- Duplicate detection: size, then head and tail (64 KB each), then full BLAKE3, with its own thread pool.
- Memory vault (`fsx mem`): Markdown notes with front matter, FTS5 index, entity and type-aware ranking fused with
  Reciprocal Rank Fusion, token-budgeted recall, supersede and link, refusal of e-mails, phone numbers and secrets.
- Optional semantic recall with a static embedding model (`fsx mem model pull`), tokenizer implemented in Rust.
- MCP server (`fsx mcp`) with nine tools over stdio.
- Deny list for result listings: `.ssh`, `.gnupg`, `.fsx`, plus `FSX_DENY`.
- Builds on Windows, Linux and macOS; the index uses the platform path separator. Data folder follows
  `%LOCALAPPDATA%` on Windows and XDG elsewhere.
- `examples/walkbench.rs`: walk, roll-up and duplicate benchmark without writing an index.

[Unreleased]: https://github.com/L2-ootm/fsx-isoline/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/L2-ootm/fsx-isoline/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/L2-ootm/fsx-isoline/releases/tag/v0.1.0
