#!/usr/bin/env python3
"""site/src から site/dist を作る。    python3 site/build.py"""

import json
import re
import shutil
from pathlib import Path

SITE = Path(__file__).resolve().parent
SRC, DIST = SITE / "src", SITE / "dist"


def render(template: str, strings: dict, index: int) -> str:
    used = set()

    def value(match: re.Match) -> str:
        key = match[1]
        if key.startswith("size:"):
            svg = (SRC / "shots" / f"{key[5:]}.svg").read_text()
            return re.search(r'width="\d+" height="\d+"', svg)[0]
        used.add(key)
        return strings[key][index]

    page = re.sub(r"\{\{([\w:-]+)\}\}", value, template)
    if unused := strings.keys() - used:
        raise SystemExit(f"unused strings: {sorted(unused)}")
    return page


def main() -> None:
    template = (SRC / "template.html").read_text()
    strings = json.loads((SRC / "strings.json").read_text())
    if bad := [k for k, v in strings.items() if len(v) != 2 or not all(v)]:
        raise SystemExit(f"both languages are required: {bad}")
    shutil.rmtree(DIST, ignore_errors=True)
    shutil.copytree(SRC / "static", DIST)
    shutil.copytree(SRC / "shots", DIST / "shots")
    for index, path in enumerate(strings["path"]):
        out = DIST / path.strip("/") / "index.html"
        out.parent.mkdir(exist_ok=True)
        out.write_text(render(template, strings, index))


if __name__ == "__main__":
    main()
