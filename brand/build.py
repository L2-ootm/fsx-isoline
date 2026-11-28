"""Generate every FSX Isoline logo file from one geometry, then rasterize PNG/ICO variants with headless Chrome.

    python brand/build.py [--chrome PATH]

Geometry follows the L2 glyph rules: 24-unit grid, stroke 3, square caps, miter joins, never filled, one solid node.
The mark: the constructed F of FSX (a tree spine with two branches, the first longer: a `du` ranking) and the
solid node at its foot, set like a terminal cursor: the file you were looking for. The node is the only color.
Outputs land in brand/logo/ and site/ (favicon). Needs Pillow for PNG resizing and the .ico.
"""
import argparse
import os
import subprocess
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "logo")
SITE = os.path.join(HERE, "..", "site")

# ---- palette (see brand/BRAND.md) ----
VOID = "#07090D"  # page background, dark
INK = "#FFFFFF"  # strokes on dark
INK_LIGHT = "#07090D"  # strokes on light
CYAN = "#00E5FF"  # FSX signal on dark
CYAN_LIGHT = "#0086A8"  # FSX signal on light (4.4:1 on white)

STROKE = 'fill="none" stroke-width="3" stroke-linecap="square" stroke-linejoin="miter"'

MARK_PATH = "M5 19V5H19M5 12H15"
MARK_NODE = (10, 17.5, 3, 3)

# Constructed letters, each on its own 24-unit cell (centerlines 5..19).
GLYPHS = {
    "F": "M5 19V5H19M5 12H15",
    "S": "M19 5H5V12H19V19H5",
    "X": "M5 5L19 19M19 5L5 19",
    "I": "M5 5V19",
    "N": "M5 19V5L19 19V5",
    "D": "M5 5H13L19 11V13L13 19H5Z",
    "E": "M19 5H5V19H19M5 12H15",
    "R": "M5 19V5H19V12H5M12 12L19 19",
    "O": "M5 5H19V19H5Z",
    "L": "M5 5V19H19",
}
ADV = 20  # advance per letter cell
NARROW = {"I": 10}  # letters with a narrower cell


def word(text, x0=0.0, y0=0.0, scale=1.0, color=INK, sw=3.0):
    parts = []
    tx = x0
    for ch in text:
        if ch == " ":
            tx += ADV * scale
            continue
        here, tx = tx, tx + NARROW.get(ch, ADV) * scale
        parts.append(
            f'<path d="{GLYPHS[ch]}" transform="translate({here:g} {y0:g}) scale({scale:g})" stroke="{color}" '
            f'fill="none" stroke-width="{sw / scale:g}" stroke-linecap="square" stroke-linejoin="miter"/>'
        )
    return "".join(parts)


def mark(ink, node, x=0.0, y=0.0, s=1.0):
    nx, ny, nw, nh = MARK_NODE
    return (
        f'<g transform="translate({x:g} {y:g}) scale({s:g})"><path d="{MARK_PATH}" stroke="{ink}" {STROKE}/>'
        f'<rect x="{nx}" y="{ny}" width="{nw}" height="{nh}" fill="{node}"/></g>'
    )


def svg(w, h, body, title, bg=None):
    rect = f'<rect width="{w}" height="{h}" fill="{bg}"/>' if bg else ""
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" role="img" '
        f'aria-label="{title}"><title>{title}</title>{rect}{body}</svg>\n'
    )


def lockup(ink, node, label):
    # mark | FSX | // | ISOLINE (half scale, label weight)
    body = mark(ink, node)
    body += word("FSX", x0=28, color=ink)
    body += f'<path d="M94.5 19L98.5 5M100.5 19L104.5 5" stroke="{label}" fill="none" stroke-width="1.5" stroke-linecap="square"/>'
    body += word("ISOLINE", x0=110, y0=9.5, scale=0.5, color=ink, sw=1.75)
    return body


def write(name, text, folder=OUT):
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, name), "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    return os.path.join(folder, name)


def build_svgs():
    files = {}
    files["fsx-mark.svg"] = svg(24, 24, (
        f'<path d="{MARK_PATH}" stroke="currentColor" {STROKE}/>'
        f'<rect x="{MARK_NODE[0]}" y="{MARK_NODE[1]}" width="3" height="3" fill="currentColor"/>'), "FSX")
    files["fsx-mark-dark.svg"] = svg(24, 24, mark(INK, CYAN), "FSX")
    files["fsx-mark-light.svg"] = svg(24, 24, mark(INK_LIGHT, CYAN_LIGHT), "FSX")
    files["fsx-wordmark-dark.svg"] = svg(64, 24, word("FSX", color=INK), "FSX")
    files["fsx-wordmark-light.svg"] = svg(64, 24, word("FSX", color=INK_LIGHT), "FSX")
    files["fsx-lockup-dark.svg"] = svg(180, 24, lockup(INK, CYAN, "#7E8A97"), "FSX Isoline")
    files["fsx-lockup-light.svg"] = svg(180, 24, lockup(INK_LIGHT, CYAN_LIGHT, "#5B6573"), "FSX Isoline")
    # App icon: void square, 2px-class corner (rx 2 on 32), mark inset.
    icon = (f'<rect width="32" height="32" rx="2" fill="{VOID}"/>' + mark(INK, CYAN, x=4, y=4))
    files["fsx-icon.svg"] = svg(32, 32, icon, "FSX")
    for n, t in files.items():
        write(n, t)
    write("favicon.svg", files["fsx-icon.svg"], SITE)
    return files


def rasterize(chrome, svg_path, png_path, w, h, bg="transparent"):
    tmp = tempfile.mkdtemp(prefix="fsx-brand-")
    page = os.path.join(tmp, "p.html")
    with open(svg_path, encoding="utf-8") as f:
        inner = f.read()
    with open(page, "w", encoding="utf-8") as f:
        f.write(f"<!doctype html><style>html,body{{margin:0;background:{bg}}}svg{{width:{w}px;height:{h}px;display:block}}</style>{inner}")
    subprocess.run([chrome, "--headless=new", "--disable-gpu", "--hide-scrollbars", "--default-background-color=00000000",
                    f"--window-size={w},{h}", f"--screenshot={png_path}", "file:///" + page.replace("\\", "/")],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--chrome", default=r"C:\Program Files\Google\Chrome\Application\chrome.exe")
    a = ap.parse_args()
    build_svgs()
    from PIL import Image

    big = os.path.join(OUT, "fsx-icon-512.png")
    rasterize(a.chrome, os.path.join(OUT, "fsx-icon.svg"), big, 512, 512)
    im = Image.open(big).convert("RGBA")
    im.resize((180, 180), Image.LANCZOS).save(os.path.join(SITE, "apple-touch-icon.png"))
    im.resize((32, 32), Image.LANCZOS).save(os.path.join(SITE, "favicon-32.png"))
    im.save(os.path.join(SITE, "favicon.ico"), sizes=[(16, 16), (32, 32), (48, 48)])
    rasterize(a.chrome, os.path.join(OUT, "fsx-lockup-dark.svg"), os.path.join(OUT, "fsx-lockup-dark.png"), 1104, 144)
    rasterize(a.chrome, os.path.join(OUT, "fsx-lockup-light.svg"), os.path.join(OUT, "fsx-lockup-light.png"), 1104, 144)
    print("ok")


if __name__ == "__main__":
    main()
