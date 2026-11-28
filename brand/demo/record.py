"""Record a real fsx session and render it as an animated SVG terminal (brand/demo/fsx-demo.svg).

Every output line in the SVG is captured from the fsx binary at record time; nothing is typed by hand.

    python brand/demo/mkdemo.py C:\\fsx-demo
    python brand/demo/record.py <path-to-fsx.exe> C:\\fsx-demo C:\\fsx-demo-rec brand/demo

The third argument is a new, empty folder for the index and vault (FSX_HOME, FSX_VAULT): use neutral paths
so no user name appears in the recording, and delete both folders afterwards.
"""
import html
import json
import os
import subprocess
import sys

fsx, root, home, out_dir = sys.argv[1:5]
if os.path.exists(home):
    sys.exit(f"{home} exists: the recording needs a fresh index and vault folder")
env = dict(os.environ, FSX_HOME=home, FSX_VAULT=os.path.join(home, "vault"))
for k in ("FSX_DENY",):
    env.pop(k, None)

# Scenes: each is a list of commands (argv after `fsx`). The terminal clears between scenes.
SCENES = [
    [["scan", root], ["du", root, "--top", "5"]],
    [["find", root, "--ext", "mp4,mov", "--min-size", "1GB"], ["dups", root, "--top", "3"]],
    [
        ["mem", "add", "--type", "decision", "--title", "Raw video lives on the archive disk",
         "--body", "Move raw footage after the edit."],
        ["mem", "recall", "where does raw footage go"],
    ],
]


def run(args):
    r = subprocess.run([fsx, *args], env=env, capture_output=True, text=True, encoding="utf-8")
    if r.returncode != 0:
        sys.exit(f"fsx {' '.join(args)} failed: {r.stderr}")
    return r.stdout.rstrip("\n").splitlines()


def shown(args):
    q = [f'"{a}"' if (" " in a) else a for a in args]
    return "fsx " + " ".join(q)


def trim(line, n=118):
    return line if len(line) <= n else line[: n - 1] + "…"


transcript = []
for scene in SCENES:
    block = []
    for args in scene:
        block.append({"cmd": shown(args), "out": run(args)})
    transcript.append(block)

os.makedirs(out_dir, exist_ok=True)
with open(os.path.join(out_dir, "transcript.json"), "w", encoding="utf-8") as f:
    json.dump(transcript, f, indent=1, ensure_ascii=False)

# ---------- SVG ----------
W, LH, PAD, TOP = 1000, 19, 22, 46
CH = 7.8  # JetBrains Mono / Consolas advance at 13px
rows = max(sum(1 + len(c["out"]) + 1 for c in block) for block in transcript)
H = TOP + rows * LH + PAD
TYPE_CPS = 38  # typed characters per second
LINE_GAP = 0.05
HOLD = 2.6

parts, t = [], 0.4
scene_windows = []
for block in transcript:
    start = t
    y = TOP + LH
    items = []
    for c in block:
        cmd = c["cmd"]
        dur = len(cmd) / TYPE_CPS
        items.append(("cmd", cmd, y, t, dur))
        t += dur + 0.35
        y += LH
        for line in c["out"]:
            items.append(("out", trim(line), y, t, 0))
            t += LINE_GAP
            y += LH
        y += LH
        t += 0.9
    t += HOLD
    scene_windows.append((start, t, items))
    t += 0.15
TOTAL = round(t, 2)


def pct(x):
    return f"{100 * x / TOTAL:.3f}%"


css = [
    "text{font-family:'JetBrains Mono',Consolas,'Cascadia Mono',monospace;font-size:13px;white-space:pre}",
    ".p{fill:#00E5FF}.c{fill:#FFFFFF}.o{fill:#B9C2CC}.k{fill:#7E8A97}",
]
body = []
for si, (s0, s1, items) in enumerate(scene_windows):
    css.append(
        f"@keyframes s{si}{{0%,{pct(s0 - 0.001)}{{opacity:0}}{pct(s0)},{pct(s1)}{{opacity:1}}"
        f"{pct(s1 + 0.001)},100%{{opacity:0}}}}.s{si}{{animation:s{si} {TOTAL}s linear infinite;opacity:0}}"
    )
    g = [f'<g class="s{si}">']
    for ii, (kind, txt, y, t0, dur) in enumerate(items):
        cid = f"r{si}_{ii}"
        if kind == "cmd":
            w = 24 + len(txt) * CH + 4
            steps = max(1, len(txt))
            # scaleX, not width: CSS geometry properties on SVG rects are not animated in every browser.
            css.append(
                f"@keyframes {cid}{{0%,{pct(t0)}{{transform:scaleX(0)}}{pct(t0 + dur)},100%{{transform:scaleX(1)}}}}"
                f"#{cid}{{animation:{cid} {TOTAL}s steps({steps},end) infinite;transform:scaleX(0);"
                f"transform-box:fill-box;transform-origin:0 0}}"
            )
            g.append(f'<clipPath id="c{cid}"><rect id="{cid}" x="{PAD}" y="{y - 14}" height="{LH}" width="{w:.0f}"/></clipPath>')
            g.append(
                f'<g clip-path="url(#c{cid})"><text x="{PAD}" y="{y}"><tspan class="p">&gt; </tspan>'
                f'<tspan class="c">{html.escape(txt)}</tspan></text></g>'
            )
        else:
            css.append(
                f"@keyframes {cid}{{0%,{pct(t0 - 0.001)}{{opacity:0}}{pct(t0)},100%{{opacity:1}}}}"
                f".{cid}{{animation:{cid} {TOTAL}s linear infinite;opacity:0}}"
            )
            cls = "k" if txt.startswith(("  ", "files:", "dirs:", "top:", "hits:")) is False and "=" in txt else "o"
            g.append(f'<text class="{cls} {cid}" x="{PAD}" y="{y}">{html.escape(txt)}</text>')
    g.append("</g>")
    body.append("".join(g))

# Start the loop at the end of scene 1, so a static viewer (or the first frame) shows a finished command, not a blank.
OFFSET = round(scene_windows[0][1] - HOLD + 0.2, 2)
css.append(f"*{{animation-delay:-{OFFSET}s !important}}")

svg = f"""<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}" role="img" aria-label="Recorded fsx session: scan, du, find, dups and memory recall on a demo folder">
<style>{''.join(css)}</style>
<rect width="{W}" height="{H}" rx="6" fill="#07090D"/>
<rect x=".5" y=".5" width="{W - 1}" height="{H - 1}" rx="6" fill="none" stroke="#1E2530"/>
<rect x="1" y="1" width="{W - 2}" height="30" rx="5" fill="#0E1218"/>
<path d="M1 31H{W - 1}" stroke="#1E2530"/>
<g transform="translate(16 8) scale(0.6)" fill="none" stroke="#00E5FF" stroke-width="3" stroke-linecap="square" stroke-linejoin="miter"><path d="M5 19V5H19M5 12H15"/><rect x="10" y="17.5" width="3" height="3" fill="#00E5FF" stroke="none"/></g>
<text x="{W / 2}" y="20" text-anchor="middle" style="font-size:11px;letter-spacing:.2em" fill="#7E8A97">FSX ISOLINE // RECORDED SESSION</text>
{''.join(body)}
</svg>
"""
with open(os.path.join(out_dir, "fsx-demo.svg"), "w", encoding="utf-8") as f:
    f.write(svg)
print(f"ok {TOTAL}s {W}x{H}")
