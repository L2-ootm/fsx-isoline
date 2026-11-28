"""Screenshot local pages with headless Chrome for brand/screens/.

    python brand/screens/shoot.py <page.html> <out.png> <width> <height> [--chrome PATH]
"""
import argparse
import os
import subprocess

ap = argparse.ArgumentParser()
ap.add_argument("page")
ap.add_argument("out")
ap.add_argument("width", type=int)
ap.add_argument("height", type=int)
ap.add_argument("--budget", type=int, default=6000, help="virtual time in ms before the shot (animated SVGs: pick a moment inside a scene)")
ap.add_argument("--chrome", default=r"C:\Program Files\Google\Chrome\Application\chrome.exe")
a = ap.parse_args()
url = a.page if "://" in a.page else "file:///" + os.path.abspath(a.page).replace("\\", "/")
if a.width < 500:
    # Headless Chrome never lays out narrower than 500 px; render phone widths inside an iframe of the exact width.
    import tempfile

    wrap = os.path.join(tempfile.mkdtemp(prefix="fsx-shot-"), "wrap.html")
    with open(wrap, "w", encoding="utf-8") as f:
        f.write(f'<!doctype html><style>html,body{{margin:0;background:#07090D}}iframe{{border:0;display:block}}</style>'
                f'<iframe src="{url}" width="{a.width}" height="{a.height}"></iframe>')
    url, a.width = "file:///" + wrap.replace("\\", "/"), 500
subprocess.run([a.chrome, "--headless=new", "--disable-gpu", "--hide-scrollbars", f"--window-size={a.width},{a.height}",
                f"--virtual-time-budget={a.budget}", f"--screenshot={os.path.abspath(a.out)}", url],
               check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
if url.endswith("wrap.html"):
    from PIL import Image  # crop the 500 px capture back to the iframe width

    want = int(open(wrap, encoding="utf-8").read().split('width="')[1].split('"')[0])
    Image.open(a.out).crop((0, 0, want, a.height)).save(a.out)
print(a.out, os.path.getsize(a.out) // 1024, "KB")
