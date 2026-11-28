---
name: fsx
description: Folder sizes, file search, recent changes and duplicates from a persistent disk index, plus a local memory vault of notes about people, decisions and runbooks. Use instead of recursive Get-ChildItem, dir /s, find or du, and before answering from memory about people or past decisions.
---

# fsx

A persistent index of folders and drives in SQLite. Queries answer in milliseconds and return small JSON.

**Preferred: MCP tools** (server `fsx`): `fsx_status`, `fsx_scan`, `fsx_du`, `fsx_find`, `fsx_since`, `fsx_dups`,
`fsx_mem_recall`, `fsx_mem_get`, `fsx_mem_add`.
**Fallback: CLI** `fsx <command> ... --json`.

| Need | MCP | CLI |
|---|---|---|
| What is indexed, how old | `fsx_status` | `fsx status` |
| Build or refresh an index | `fsx_scan {root}` | `fsx scan D:\` |
| Biggest folders | `fsx_du {path, depth, top}` | `fsx du D:\Projects --depth 1 --top 15` |
| Find files | `fsx_find {under, name, ext, min_size, newer, sort, limit}` | `fsx find D:\ --ext mp4 --min-size 1GB` |
| What changed | `fsx_since {when, under}` | `fsx since 1d D:\Projects` |
| Duplicates | `fsx_dups {under, min_size}` | `fsx dups D:\ --min-size 1MB` |
| Memory: search | `fsx_mem_recall {query, budget?, type?}` | `fsx mem recall "who is Marlow"` |
| Memory: read | `fsx_mem_get {ids}` | `fsx mem get people/marlow` |
| Memory: write | `fsx_mem_add {type, title, summary, body, entities, source, grade}` | `fsx mem add --type decision --title ... --source log.md:12` |
| Memory: correct | none | `fsx mem supersede <old> <new>`, `fsx mem link <a> <b>` |

Rules:

- Answers reflect the last scan. Read `index_age_s`; if the question is about recent changes or the index is hours
  old, call `fsx_scan` first.
- `partial=true` or `cut_dirs > 0`: some very slow subtrees were cut. Say so when giving totals. Use `mode: exact`
  when completeness matters.
- `fsx_since` compares the later of modification and creation time, so files copied in count as new.
- `.ssh`, `.gnupg`, `.fsx` and `FSX_DENY` folders are never listed (they count in totals;
  `hidden_by_deny_list` says how many matches were hidden).
- Memory: recall first, then get only the ids you need. To change a fact, add a new note and supersede the old one.
  Never put e-mails, phone numbers or secrets in a note (`add` refuses them). Cite where a fact came from in `source`.
- Results hold real paths and private notes: do not pass them to third parties.
- The first `dups` on a large tree reads the candidate files and is bound by disk speed; repeats use cached hashes.
