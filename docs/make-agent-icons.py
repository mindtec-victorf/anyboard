#!/usr/bin/env python3

import json
import re
import urllib.request
from pathlib import Path

VERSION = "16.35.0"
CDN = f"https://cdn.jsdelivr.net/npm/simple-icons@{VERSION}"
OUT = Path(__file__).resolve().parents[1] / "page" / "agent-icons.json"
# kind -> (simple-icons slug or None, title); the agent name's first word picks the kind
KINDS = {"claude": ("claude", "Claude"), "gemini": ("googlegemini", "Gemini"), "copilot": ("githubcopilot", "GitHub Copilot"),
         "cursor": ("cursor", "Cursor"), "openai": (None, "OpenAI Codex")}


def get(url):
    with urllib.request.urlopen(url, timeout=30) as r:
        return r.read().decode("utf-8")


def main():
    data = {i["slug"]: i for i in json.loads(get(f"{CDN}/data/simple-icons.json")) if "slug" in i}
    icons = {}
    for kind, (slug, title) in KINDS.items():
        if slug is None:
            icons[kind] = {"title": title, "hex": None, "path": None}
            continue
        svg = get(f"{CDN}/icons/{slug}.svg")
        icons[kind] = {"title": title, "hex": data[slug]["hex"], "path": re.search(r'<path d="([^"]+)"', svg).group(1)}
    OUT.write_text(json.dumps(icons, indent=1) + "\n", encoding="utf-8")
    print("written", OUT.name, sorted(icons))


if __name__ == "__main__":
    main()
