# FSX Isoline brand guide

Every value here is taken from the files that use it: `brand/build.py` (logo geometry and palette), `site/assets/site.css`
(site tokens) and `brand/social/card.html` (card tokens). If a value changes, change it there and here together.

## Name

| Use | Write it as |
|---|---|
| Product, in prose and titles | **FSX Isoline** (two words, FSX in capitals) |
| The command, in code | `fsx` (lowercase, in backticks) |
| Crate, repository, release archives | `fsx-isoline` |
| Rust library path | `fsx_isoline` |
| MCP server name and tool prefix | `fsx`, `fsx_du`, `fsx_find`, ... |

On first mention, write "FSX Isoline (the command is `fsx`)". After that, "FSX Isoline" for the product and `fsx` for
something you type. Never write "Isoline" alone, "FSX-Isoline", "FsxIsoline" or "fsx isoline" in prose.

The name: an isoline is a contour line, a line through points of equal height. The terrain drawn behind the site and
the social card is made of isolines, and the index is a map of a disk. Say it once, plainly; do not build puns on it.

**Trademark note.** "FSX" alone is a registered US mark held by Amazon (USPTO reg. 7614261, class 42, found in the
2026-11-28 name check). Always pair it with "Isoline" in names, never use "FSX" alone as the product name, and do not
imitate Amazon FSx branding.

## Voice

- Say what it does, with the measured number when there is one: "du from the index in 23.7 ms", not "blazing fast".
- Every number cites its source (`docs/BENCHMARKS.md`, a transcript, a test count) and its conditions (machine,
  warm cache).
- Say what is not done or not measured (macOS untested, no cold-cache benchmark) next to what is.
- Short declarative sentences. No emojis, no exclamation marks, no "revolutionary", "magic", "AI-powered".
- Public posts in pt-BR use the same rules; technical terms (`du`, MCP, index) stay in English.

## Logo

The mark is a constructed F: a spine with two branches, the upper one longer (a `du` ranking), on a 24-unit grid,
stroke 3, square caps, miter joins, never filled. One solid square node sits at the foot like a terminal cursor. The node
is the only colored part.

| File (`brand/logo/`) | Use |
|---|---|
| `fsx-lockup-dark.svg` / `-light.svg` (+ `.png`) | Headers, README, slides: mark, FSX, `//`, ISOLINE |
| `fsx-mark-dark.svg` / `-light.svg` | Small spaces, avatars |
| `fsx-mark.svg` | One color, inherits `currentColor` |
| `fsx-wordmark-dark.svg` / `-light.svg` | FSX letters only, when the mark is already nearby |
| `fsx-icon.svg`, `fsx-icon-512.png` | App icon, GitHub org avatar, favicon source |

Rules: keep clear space of one stroke cell (5 units at 24) around the lockup; minimum height 16 px for the mark and
20 px for the lockup; do not recolor the strokes, rotate, outline, add shadows or gradients, or set the words in a font
instead of the constructed letters. Regenerate everything with `python brand/build.py`.

## Palette

One hue. Cyan marks the signal (the node, a winning number, focus); everything else is neutral.

| Token | Dark | Light | Use |
|---|---|---|---|
| void / bg | `#07090D` | `#F5F7FA` | Page |
| panel / slab | `#0E1218` (card), `#10151C` (site) | `#FFFFFF` | Raised surfaces |
| ink | `#FFFFFF` | `#07090D` | Headlines, strokes |
| body | `#B9C2CC` (card), `#C3CBD4` (site) | `#3A4350` | Body text |
| mute | `#7E8A97` | `#5B6573` | Labels, captions, the `//` |
| rule | `#1E2530` (card), `#222A35` (site) | `#D5DBE3` | Borders |
| signal | `#00E5FF` | `#0086A8` (4.4:1 on white, per `build.py`) | Node, key numbers, links on hover, focus |

The light signal is for large text and graphics; for small text on white use ink.

## Type

- **Inter** (400, 500, 600, 800): headlines and body. Headlines 800, tight tracking (-0.025em).
- **JetBrains Mono** (500, 600): commands, numbers, labels. Labels are uppercase with wide tracking (0.14 to 0.2em).
- Fallbacks: "Segoe UI", system-ui; Cascadia Mono, Consolas.
- Numbers use tabular figures.

## Shapes and motion

- Corners 2 px. Borders 1 px. No soft shadows.
- The terrain (`site/assets/topo.js`) is the only decoration: contour lines, a single glow in the signal color.
- Motion eases with `cubic-bezier(0.22, 1, 0.36, 1)` and stops under `prefers-reduced-motion`.

## Do and don't

| Do | Don't |
|---|---|
| Show real output (recorded transcripts, measured tables) | Mock up terminal output by hand |
| Lead with one measured number and its conditions | Stack adjectives ("fast, lightweight, powerful") |
| Use the dark assets on dark, light on light | Put the dark lockup on a light page |
| Keep demo paths neutral (`C:\fsx-demo`) | Show a user name or home folder in any asset |
| Pair "FSX" with "Isoline" | Use "FSX" alone as a product name |

## Asset sources

| Asset | Made by |
|---|---|
| Logos, favicons | `brand/build.py` |
| Social preview, README hero | `brand/social/card.html` via `brand/social/render.py` |
| Demo SVG and GIF | `brand/demo/record.py` (real run), `brand/demo/frames.py` |
| Screenshots | `brand/screens/readme.py`, `brand/screens/shoot.py` |
