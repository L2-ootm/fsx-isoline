# Memory vault

A small, local, file-based memory for agents. Markdown notes are the source of truth; a SQLite FTS5 index in the
fsx data folder is derived from them. Source: [`src/mem.rs`](../src/mem.rs), [`src/embed.rs`](../src/embed.rs).

## Where

- Vault: `~/.fsx/vault` (`%USERPROFILE%\.fsx\vault` on Windows). Override with `FSX_VAULT`.
- Index: `<data dir>/mem.sqlite`.
- A vault path may pass through a deny-listed folder only as `<denied>/vault`, never through `.ssh` or `.gnupg`,
  and may not contain `..`. With `FSX_DENY=.private`, `~/.private/vault` is accepted and `~/.private/other` is refused.
- The vault folder is hidden from `find` and `du` results.

## Notes

```markdown
---
type: decision
title: Raw video lives on the archive disk
tags: []
entities: []
valid_from: 2026-11-28
superseded_by:
source: notes/2026-11-28.md:4
grade: asserted
---

Move raw footage after the edit.
```

| Type | Folder | Id example |
|---|---|---|
| `person` | `people/` | `people/marlow` |
| `project` | `projects/` | `projects/estacao-norte` |
| `decision` | `decisions/` | `decisions/2026-11-28-raw-video-lives-on-the-archive-disk` (date-prefixed) |
| `lesson` | `lessons/` | |
| `runbook` | `runbooks/` | |
| `open` | `open/` | open items |
| `fact` | `facts/` | |
| `design` | `_design/` | also holds `mem.toml` |

Fields: `summary` (one line shown by recall; defaults to the first body line), `tags`, `entities` (slugs of the
people or projects a note is about), `aliases`, `links`, `source` (where the fact came from, e.g. `log.md:123`),
`valid_from` (`YYYY-MM-DD`), `grade` (`operator` \| `observed` \| `verified` \| `asserted`), `superseded_by`.

A note with `noindex: true` stays in the vault and is never recalled (reports, READMEs).

Notes can be written by hand. Before each recall, fsx checks the vault files (a cheap stat walk) and rebuilds the
index if anything changed or the vault moved.

## Commands

```sh
fsx mem add --type person --title "Marlow" --summary "Tester of the Estação Norte pilot" --entities marlow
fsx mem recall "who is Marlow"                  # --budget 1200 --limit 8 --type person --all --semantic on|off
fsx mem get people/marlow                        # full text; --max-tokens 4000
fsx mem link decisions/2026-11-28-x people/marlow
fsx mem supersede <old-id> <new-id>              # old note stays on disk, hidden from recall
fsx mem reindex
fsx mem stats
fsx mem model pull | status
```

`add` refuses text containing e-mail addresses, phone numbers or token-like secrets (`sk-`, `ghp_`, `AKIA`, and
long letter-digit strings). A note that already exists is never overwritten: write a new note and supersede the old.

## Ranking

1. BM25 over weighted columns (title 6, summary 3, tags 4, entities 5, body 1), prefix match for terms of four or
   more characters. Diacritics fold (`Estacao` finds `Estação`). English and Portuguese stop words are dropped.
2. Entities named in the question: the entity's own note first, then notes that mention it.
3. A type hint from the question (`decide`, `decision`, `decidiu` favour decisions, and so on).
4. Optional: nearest notes by embedding (below).
5. Lists are fused with Reciprocal Rank Fusion (k = 60). Superseded notes are hidden unless asked for.

Recall stops adding hits when the token budget is spent (estimate: bytes / 3) and reports `more`.

## Semantic recall (optional)

`fsx mem model pull` downloads `config.json`, `tokenizer.json` and `model.safetensors` of
[minishlab/potion-multilingual-128M](https://huggingface.co/minishlab/potion-multilingual-128M) (MIT) at commit
`73908c3438cf03b6a01bcb9611d62b23d0726f08` over HTTPS with `curl`, into `<data dir>/models/`. This is the only network
access in fsx and it only happens on `pull`.

The tokenizer (Unigram with the model2vec normalizer) is implemented in Rust; there is no Python and no `tokenizers`
crate. A recall reads only the embedding rows of the tokens it needs. If the model is missing, off, or its files
are invalid, recall is exactly the FTS5 ranking, byte for byte (tested).

`<vault>/_design/mem.toml`, read on every call:

```toml
semantic = true      # false turns vectors off
model = "minishlab/potion-multilingual-128M"
revision = "73908c3438cf03b6a01bcb9611d62b23d0726f08"
weight = 1.0         # RRF weight of the vector list (FTS list weight is 1)
top = 10             # nearest notes that enter the fusion
min_sim = 0.0        # cosine floor
max_tokens = 512     # tokens embedded per note
budget = 1200        # default recall budget
```

A bad value keeps the default and adds a warning; a typo never breaks recall.
