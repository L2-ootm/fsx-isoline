# Secret and personal-data scan

Run 2026-11-28 on branch `worktree-oss-v0.1` before the merge into `main`. **Result: 0 real findings.**

## Scope

- Git history: every commit reachable from any ref (`gitleaks git . --log-opts=--all`). The commit author and
  committer on both commits is `L2-ootm <251473459+L2-ootm@users.noreply.github.com>`, a GitHub noreply address.
- Working tree: every tracked and untracked, non-ignored file (`git ls-files -co --exclude-standard`), copied to a
  scratch folder and scanned with `gitleaks dir`. `target/` is ignored and not shipped.
- Crate contents: `cargo package --allow-dirty --no-verify --list` (17 files: sources, `Cargo.*`, README, CHANGELOG,
  licenses).

## Tools

1. **gitleaks 8.30.1**, default rules, on history and on the working tree.
2. **Regex pass** (Python, over every file above): e-mail addresses, Brazilian and international phone numbers, the
   maintainer's personal names and handles, home-folder paths (`C:\Users\…`, `/home/…`, `/Users/…`, `%USERPROFILE%`,
   `~/`), names of private L2 projects, IPv4 addresses.
3. **Binary assets** (`.png`, `.gif`, `.ico`): searched the raw bytes for a user name, `Users`, `@gmail`, and the PNG
   text/EXIF chunks (`tEXt`, `iTXt`, `eXIf`). None present.

## Findings and verdicts

| Hit | Where | Verdict |
|---|---|---|
| gitleaks `generic-api-key` | `src/embed.rs:424`, the doc comment "Mean of the token rows, L2-normalized…" | False positive: the rule matched the word "token" followed by text. No key. |
| 40-hex string | `src/embed.rs:26`, `DEFAULT_REVISION = "73908c34…"` | Not a secret: the public Hugging Face commit SHA of `minishlab/potion-multilingual-128M`, pinned so `fsx mem model pull` downloads a fixed revision. gitleaks did not flag it. |
| `x@example.com`, `a@b.com` | `src/mem.rs:851`, `src/mem.rs:1011` | Test fixtures that check the vault refuses e-mail addresses. Reserved/dummy domains. |
| `rust-toolchain@1.88`, `github-markdown-css@5.8.1` | `.github/workflows/ci.yml:46`, `brand/screens/readme.py:25` | Version pins matched by the e-mail pattern. |
| `/home/x/...` | `src/mem.rs:862-867` | Test fixtures for vault path checks. Placeholder user `x`. |
| `~/.fsx/vault`, `%LOCALAPPDATA%\fsx`, `~/.cursor/mcp.json`, … | README, docs, install.md, site, source comments | Generic default locations, no user name. |
| `46.273.462.957` | `launch/pt-BR.md:43` | Byte count in pt-BR number format, matched by the IP pattern. |
| `C:\fsx-demo`, `C:\isoline-rec` | `brand/demo/transcript.json`, `fsx-demo.svg`, `fsx-demo.gif` | Neutral demo folders made for the recording. No user name. |

Personal names: the only hits were in `launch/*.md`, which named the maintainer. Both were rewritten to "the
maintainer" before this scan was final; a rerun shows none.

## Not covered

- Images were checked for metadata and embedded strings, not by OCR. The screenshots show only the README, the site,
  the social card and the demo, which were reviewed visually.
- `Cargo.lock` dependencies were not audited for vulnerabilities (`cargo audit` is not part of this scan).
