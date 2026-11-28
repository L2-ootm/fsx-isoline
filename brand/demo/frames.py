"""Render frames of brand/demo/fsx-demo.svg with headless Chrome and assemble a GIF.

    python brand/demo/frames.py brand/demo/fsx-demo.svg brand/demo [--chrome PATH] [--step 0.25]

Each frame inlines the SVG in a page that pauses every animation and seeks it to time t (Web Animations API),
so frames are exact and independent of how fast Chrome starts. Writes fsx-demo.gif and fsx-demo-poster.png
(the last frame of the first scene). Needs Pillow.
"""
import argparse
import os
import re
import subprocess
import tempfile

from PIL import Image

ap = argparse.ArgumentParser()
ap.add_argument("svg")
ap.add_argument("out_dir")
ap.add_argument("--chrome", default=r"C:\Program Files\Google\Chrome\Application\chrome.exe")
ap.add_argument("--step", type=float, default=0.25)
ap.add_argument("--only", type=float, nargs="*", help="render just these times (seconds) to PNG, no GIF")
a = ap.parse_args()

svg = open(a.svg, encoding="utf-8").read()
w, h = (int(x) for x in re.search(r'width="(\d+)" height="(\d+)"', svg).groups())
total = float(re.search(r"animation:\w+ ([\d.]+)s", svg).group(1))
tmp = tempfile.mkdtemp(prefix="fsx-frames-")


def frame(t, png):
    page = os.path.join(tmp, "f.html")
    with open(page, "w", encoding="utf-8") as f:
        f.write(
            "<!doctype html><meta charset=utf-8><style>html,body{margin:0;background:#07090D}</style>"
            + svg
            + f"<script>document.getAnimations().forEach(x=>{{x.pause();x.currentTime={t * 1000:.0f}}})</script>"
        )
    subprocess.run(
        [a.chrome, "--headless=new", "--disable-gpu", "--hide-scrollbars", f"--window-size={w},{h}",
         "--virtual-time-budget=500", f"--screenshot={png}", "file:///" + page.replace("\\", "/")],
        check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )


if a.only:
    for t in a.only:
        p = os.path.join(a.out_dir, f"frame_{t:05.2f}.png")
        frame(t, p)
        print(p)
    raise SystemExit

times = [round(i * a.step, 3) for i in range(int(total / a.step))]
imgs = []
for i, t in enumerate(times):
    p = os.path.join(tmp, f"{i:04}.png")
    frame(t, p)
    imgs.append(Image.open(p).convert("RGB"))
# Drop identical consecutive frames, extending the previous frame's duration instead.
frames, durs = [], []
for im in imgs:
    if frames and list(im.getdata()) == list(frames[-1].getdata()):
        durs[-1] += int(a.step * 1000)
    else:
        frames.append(im)
        durs.append(int(a.step * 1000))
pal = [f.quantize(colors=64, method=Image.Quantize.MEDIANCUT) for f in frames]
gif = os.path.join(a.out_dir, "fsx-demo.gif")
pal[0].save(gif, save_all=True, append_images=pal[1:], duration=durs, loop=0, optimize=True)
print(f"ok {len(frames)} frames, {os.path.getsize(gif) // 1024} KB -> {gif}")
