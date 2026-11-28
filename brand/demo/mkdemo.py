"""Build a neutral demo tree for the fsx terminal recording. Deterministic (seeded)."""
import os
import random
import shutil
import sys

root = sys.argv[1]
if os.path.exists(root):
    sys.exit(f"{root} exists: pick a new folder (this script never deletes anything)")
rnd = random.Random(7)


def blob(path, size):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        left = size
        while left:
            n = min(left, 1 << 20)
            f.write(rnd.randbytes(n))
            left -= n


def sparse(path, size):
    # Large media stand-ins: size is real metadata, content is a hole (fast to create, never hashed: unique sizes).
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.truncate(size)


MB = 1_000_000
for i in range(1, 41):
    blob(f"{root}/photos/2025/IMG_{4100 + i}.jpg", rnd.randint(2, 6) * MB + rnd.randint(0, 999_999))
for i in range(1, 25):
    blob(f"{root}/photos/2026/IMG_{5200 + i}.jpg", rnd.randint(2, 6) * MB + rnd.randint(0, 999_999))
for name, gb in [("launch-keynote.mp4", 2.41), ("drone-coast.mp4", 1.87), ("interview-raw.mov", 3.12), ("timelapse.mp4", 0.92)]:
    sparse(f"{root}/videos/{name}", int(gb * 1e9))
for proj in ["atlas-api", "web-shop", "cli-tools"]:
    for j in range(60):
        blob(f"{root}/code/{proj}/src/module_{j:02}.rs", rnd.randint(2_000, 40_000))
    sparse(f"{root}/code/{proj}/target/release/{proj}.exe", rnd.randint(8, 30) * MB)
    for j in range(120):
        blob(f"{root}/code/{proj}/target/debug/deps/lib{proj}_{j:03}.rlib", rnd.randint(50_000, 900_000))
for i in range(1, 13):
    blob(f"{root}/docs/invoices/2026-{i:02}.pdf", rnd.randint(80_000, 400_000))
blob(f"{root}/docs/handbook.pdf", 7 * MB + 123_456)
# Duplicates: a backup folder that copies some photos and the handbook.
for i in [3, 7, 11, 19, 23, 31]:
    src = f"{root}/photos/2025/IMG_{4100 + i}.jpg"
    dst = f"{root}/backup/old-phone/IMG_{4100 + i}.jpg"
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    shutil.copyfile(src, dst)
shutil.copyfile(f"{root}/docs/handbook.pdf", f"{root}/backup/handbook (1).pdf")
shutil.copyfile(f"{root}/docs/handbook.pdf", f"{root}/backup/handbook-final.pdf")
print("ok")
