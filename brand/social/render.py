"""Render brand/social/card.html to PNG with headless Chrome (needs internet once for Google Fonts).

    python brand/social/render.py [--chrome PATH]

Writes brand/social/social-preview.png (1280x640, the GitHub social preview) and
brand/social/hero-dark.png, hero-light.png (1280x400, the README hero).
"""
import argparse
import os
import subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
ap = argparse.ArgumentParser()
ap.add_argument("--chrome", default=r"C:\Program Files\Google\Chrome\Application\chrome.exe")
a = ap.parse_args()
url = "file:///" + os.path.join(HERE, "card.html").replace("\\", "/")
for name, frag, h in [("social-preview.png", "social", 640), ("hero-dark.png", "hero-dark", 400), ("hero-light.png", "hero-light", 400)]:
    out = os.path.join(HERE, name)
    subprocess.run([a.chrome, "--headless=new", "--disable-gpu", "--hide-scrollbars", f"--window-size=1280,{h}",
                    "--virtual-time-budget=6000", f"--screenshot={out}", f"{url}#{frag}"],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    print(out, os.path.getsize(out) // 1024, "KB")
