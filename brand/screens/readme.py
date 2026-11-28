"""Render README.md the way GitHub does (gh api markdown, GFM) into an HTML page for screenshots.

    python brand/screens/readme.py <light|dark> <out.html>

Uses github-markdown-css for styling and resolves relative images against the repository folder.
<picture> sources follow the theme by forcing the color scheme of the page.
"""
import json
import os
import subprocess
import sys

theme, out = sys.argv[1], sys.argv[2]
root = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
md = open(os.path.join(root, "README.md"), encoding="utf-8").read()
r = subprocess.run(["gh", "api", "markdown", "--input", "-"], input=json.dumps({"text": md, "mode": "markdown"}),
                   capture_output=True, text=True, encoding="utf-8", check=True)
bg = "#0d1117" if theme == "dark" else "#ffffff"
body = r.stdout
if theme == "dark":  # headless Chrome reports a light scheme; pick the dark <picture> source explicitly
    body = body.replace("brand/social/hero-light.png", "brand/social/hero-dark.png")
page = f"""<!doctype html><html><head><meta charset="utf-8">
<base href="file:///{root.replace(os.sep, '/')}/">
<meta name="color-scheme" content="{theme}">
<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/github-markdown-css@5.8.1/github-markdown-{theme}.css">
<style>html,body{{margin:0;background:{bg};color-scheme:{theme}}}.markdown-body{{box-sizing:border-box;max-width:1012px;margin:0 auto;padding:32px 45px}}</style>
</head><body><article class="markdown-body">{body}</article></body></html>"""
open(out, "w", encoding="utf-8").write(page)
print(out)
