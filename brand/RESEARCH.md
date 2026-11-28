# How comparable repos brand themselves

Research for the FSX Isoline launch kit. Captured 2026-11-28.

**Method.** I pulled each repo's metadata (description, homepage, topics, stars) with `gh api repos/<owner>/<repo>` and
its README with `gh api repos/<owner>/<repo>/readme`, then counted badges, `<picture>` tags and demo media in the
README text with a script. Launch threads came from the Hacker News Algolia API
(`hn.algolia.com/api/v1/search?tags=story`). Stars are the API values on the capture date. Two repos redirect:
`block/goose` now resolves to `aaif-goose/goose` and `sst/opencode` to `anomalyco/opencode`. I list the resolved names.

The sample has 15 repos in three groups: MCP servers (closest to `fsx mcp`), agent CLIs (the audience), and Rust
file and disk CLIs (closest to `fsx du/find/dups`).

## What the repos show

| Repo | Stars | Description (GitHub "About") | README hero | Demo | Badges | Docs site |
|---|---|---|---|---|---|---|
| [modelcontextprotocol/servers](https://github.com/modelcontextprotocol/servers) | 92,313 | "Model Context Protocol Reference Servers" | Text title, no image | none | 0 | [modelcontextprotocol.io](https://modelcontextprotocol.io) |
| [github/github-mcp-server](https://github.com/github/github-mcp-server) | 34,811 | "GitHub's official MCP Server" | Text title, then one-click install badges | none | 13 | none (README) |
| [microsoft/playwright-mcp](https://github.com/microsoft/playwright-mcp) | 40,243 | "Playwright MCP server" | Text title, one-line definition | none | 8, mostly "Install in VS Code / Cursor / Goose" deeplinks | npm page |
| [upstash/context7](https://github.com/upstash/context7) | 65,578 | "Context7 Platform -- Up-to-date docs for AI agents" | Cover image, then "Without Context7 / With Context7" | none | 42 | [context7.com](https://context7.com) |
| [oraios/serena](https://github.com/oraios/serena) | 31,780 | "A powerful MCP toolkit for coding, providing semantic retrieval and editing capabilities..." | Logo with a separate dark-mode file | video section | 4 | [oraios.github.io/serena](https://oraios.github.io/serena) |
| [anomalyco/opencode](https://github.com/anomalyco/opencode) | 229,762 | "The open source coding agent." | Logo in `<picture>` (light/dark), screenshot | screenshot | 3 | [opencode.ai](https://opencode.ai) |
| [openai/codex](https://github.com/openai/codex) | 136,693 | "Lightweight coding agent that runs in your terminal" | Splash image, then Quickstart | splash PNG | 0 | developers.openai.com (linked) |
| [aaif-goose/goose](https://github.com/aaif-goose/goose) | 57,095 | "an open source, extensible AI agent that goes beyond code suggestions..." | Text, quick links | none | 7 | [goose-docs.ai](https://goose-docs.ai/) |
| [Aider-AI/aider](https://github.com/Aider-AI/aider) | 50,286 | "aider is AI pair programming in your terminal" | Logo, then an animated SVG screencast | `screencast.svg` | 9 | [aider.chat](https://aider.chat/) |
| [charmbracelet/crush](https://github.com/charmbracelet/crush) | 29,220 | "Glamourous agentic coding for all" | Banner image, CI badge | none at top | 2 | none (README) |
| [atuinsh/atuin](https://github.com/atuinsh/atuin) | 32,686 | "Making your shell magical" | Logo in `<picture>` (light/dark) | none at top | 22 | [atuin.sh](https://atuin.sh) |
| [BurntSushi/ripgrep](https://github.com/BurntSushi/ripgrep) | 70,423 | "ripgrep recursively searches directories for a regex pattern while respecting your gitignore" | Text, benchmark table, screenshot | screenshot | 3 | none (README + GUIDE.md) |
| [sharkdp/fd](https://github.com/sharkdp/fd) | 45,262 | "A simple, fast and user-friendly alternative to 'find'" | Text, "Demo" section | `## Demo` animation | 3 | none (README) |
| [bootandy/dust](https://github.com/bootandy/dust) | 12,768 | "A more intuitive version of du in rust" | "du + rust = dust", then `media/demo.gif` | GIF, section 2 | 3 | none (README) |
| [ast-grep/ast-grep](https://github.com/ast-grep/ast-grep) | 16,757 | "A CLI tool for code structural search, lint and rewriting. Written in Rust" | Logo, badges, "Screenshot" section | screenshot | 9 | [ast-grep.github.io](https://ast-grep.github.io/) |

Launch threads found on Hacker News:

| Thread | Points | Date | Linked to |
|---|---|---|---|
| [ripgrep: A new command line search tool](https://news.ycombinator.com/item?id=12564442) | 740 | 2016-09-23 | the author's benchmark essay, [blog.burntsushi.net/ripgrep](http://blog.burntsushi.net/ripgrep/) |
| [Atuin replaces your existing shell history with a SQLite database](https://news.ycombinator.com/item?id=35839470) | 551 | 2023-05-06 | the repo |
| [Aider: AI pair programming in your terminal](https://news.ycombinator.com/item?id=39995725) | 432 | 2024-04-10 | the repo |
| [Crush: Glamourous AI coding agent for your favourite terminal](https://news.ycombinator.com/item?id=44736176) | 367 | 2025-07-30 | the repo |
| [AST-grep(sg) is a CLI tool for code structural search, lint, and rewriting](https://news.ycombinator.com/item?id=38590984) | 292 | 2023-12-10 | the repo |
| [Show HN: Dust: A more intuitive version of du in rust](https://news.ycombinator.com/item?id=16830009) | 3 | 2018-04-13 | the repo |

## Patterns, and what FSX Isoline takes from each

1. **The "About" line says what the tool is, not what it aspires to.** fd ("alternative to 'find'"), dust
   ("version of du in rust"), ripgrep ("recursively searches directories for a regex pattern") and playwright-mcp
   ("Playwright MCP server") name the job in under 15 words. The vaguer lines in the table ("Making your shell
   magical", "Glamourous agentic coding") belong to projects whose brand was already known when they launched.
   *Taken:* the repo description names the job and the two audiences: "Disk index for people and AI agents: du, find,
   changes and duplicates in milliseconds, as a CLI and an MCP server. One Rust binary."

2. **Numbers beat adjectives in the README and in the launch post.** ripgrep's README opens with a benchmark table and
   its 740-point HN thread linked to a benchmark essay, not to the repo. *Taken:* the README "Why" table and the hero
   card keep the measured numbers from `docs/BENCHMARKS.md` (181,515 files, 2.6 s against 36.3 s, 23.7 ms `du`), and
   the launch post leads with the method, not with "fast".

3. **The demo comes in the first screen.** dust puts `media/demo.gif` in section two, aider shows an animated SVG
   screencast right under the logo, fd has a `## Demo` section near the top. *Taken:* the recorded-session SVG stays
   directly under the hero. Like aider, it is an animated SVG (text stays sharp and searchable), and the GIF is kept for
   places that do not run SVG animation (social posts, chat).

4. **MCP servers lower the install cost with one-click links.** playwright-mcp ships "Install in VS Code", "Install in
   Cursor" and "Install in Goose" deeplinks; github-mcp-server has 13 badges, mostly install buttons. *Taken:* the
   README's MCP section gets VS Code and Cursor install links, using the same URL format as playwright-mcp
   (`cursor.com/en/install-mcp?name=…&config=<base64 JSON>`, `insiders.vscode.dev/redirect?url=vscode:mcp/install?…`).
   They register `fsx mcp`, so they work only after the binary is installed; the README says so next to them.

5. **"Without / With" framing for agent tools.** context7 opens with "Without Context7" and "With Context7" lists.
   *Taken, in measured form:* the "Why" section already contrasts walking with `Get-ChildItem` against the index, with
   numbers. No unmeasured "with" claims are added (for example token savings: not measured yet, so not claimed).

6. **Light/dark assets via `<picture>`.** opencode and atuin swap the logo with `prefers-color-scheme`; serena keeps a
   separate dark-mode logo file. *Taken:* the README hero already uses `<picture>` with `hero-dark.png` and
   `hero-light.png`, and the logo set has dark and light variants of every file.

7. **Badges: few and functional.** The Rust CLIs carry 3 (CI, crates.io, packaging). The badge-heavy READMEs (context7:
   42, atuin: 22) are mostly install targets, translations or chat links. *Taken:* four badges (CI, crates.io, license,
   MCP), no vanity counters. A downloads badge waits until there are downloads.

8. **Names: short command, longer brand.** ast-grep runs as `sg`, fd is published as the crate `fd-find`, ripgrep runs
   as `rg`. A long, searchable product name with a short binary is normal. *Taken:* product "FSX Isoline", crate
   `fsx-isoline`, command `fsx`. "Isoline" is a contour line, the motif already drawn under the site and the social card.

9. **A docs site is optional at launch.** ripgrep, fd, dust and crush rely on the README alone; aider, atuin,
   ast-grep, serena and context7 have one. *Taken:* the one-page site in `site/` stays (it is built, and Pages deploys
   it), but the README is complete on its own, because most visitors never leave GitHub.

## Not checked

- Whether each repo's launch post was written by the author or by someone else; I only read thread metadata.
- Click-through or conversion effects of any pattern. Nothing here measures that, so no pattern is claimed to "work"
  beyond being common among the repos that grew.
- Social posts on X, Bluesky or LinkedIn: those need logged-in browsing, which this task did not do.
