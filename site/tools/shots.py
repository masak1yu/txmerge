#!/usr/bin/env python3
"""txmerge を tmux の中で動かし、画面を SVG にする。

    cargo build --release && python3 site/tools/shots.py [txmerge のパス]
"""

import html
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unicodedata
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "site/src/shots"
CELL_W, CELL_H, FONT = 8.4, 18, 14
BACKGROUND, FOREGROUND = "#12161c", "#d5dae1"
FONTS = "ui-monospace,SFMono-Regular,Menlo,Consolas,'DejaVu Sans Mono',monospace"
ANSI = ["#1b2028", "#e06c75", "#7fc99a", "#e5c07b", "#7aa2f7", "#c678dd", "#6cc7d1", "#c8ced8"]
BRIGHT = ["#5c6572", "#ef8a92", "#9adbb1", "#f0d399", "#9dbcff", "#d79bea", "#8fdbe3", "#ffffff"]

SERVER_OLD = """\
use std::net::TcpListener;

const PORT: u16 = 8080;

fn main() -> std::io::Result<()> {
    let addr = ("0.0.0.0", PORT);
    let listener = TcpListener::bind(addr)?;
    println!("listening on {PORT}");

    for stream in listener.incoming() {
        let stream = stream?;
        handle(stream)?;
        // TODO: log errors
    }
    Ok(())
}
"""
SERVER_NEW = """\
use std::net::TcpListener;

const PORT: u16 = 3000;

fn main() -> std::io::Result<()> {
    let addr = ("localhost", PORT);
    let listener = TcpListener::bind(addr)?;
    println!("listening on {PORT}");

    for stream in listener.incoming() {
        let stream = stream?;
        stream.set_nodelay(true)?;
        handle(stream)?;
    }
    Ok(())
}
"""
CONFIG = """\
[server]
host = "{host}"
port = {port}
{extra}
[log]
level = "{level}"
format = "json"
"""


def write(base: Path, files: dict[str, str]) -> None:
    for name, text in files.items():
        path = base / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        # 作り直しても画像が変わらないように、更新日時を固定する
        os.utime(path, (1767225600, 1767225600))


def shots(base: Path):
    """(名前, 桁, 行, 引数, 送るキー)"""
    write(base, {"before/server.rs": SERVER_OLD, "after/server.rs": SERVER_NEW})
    yield "two-way", 116, 21, ["before/server.rs", "after/server.rs"], []

    config = lambda **v: CONFIG.format(**{"host": "0.0.0.0", "port": 8080, "extra": "", "level": "info"} | v)
    write(base, {
        "ours.toml": config(port=3000, extra="workers = 4\n"),
        "base.toml": config(),
        "theirs.toml": config(port=9000, level="debug"),
    })
    args = ["ours.toml", "base.toml", "theirs.toml", "--output", "config.toml"]
    yield "three-way", 116, 16, args, []

    same = "// unchanged\n"
    write(base, {
        "v1/Cargo.toml": 'version = "1.0.0"\n', "v2/Cargo.toml": 'version = "2.0.0"\n',
        "v1/README.md": "# app\n", "v2/README.md": "# app\n\nNow with config files.\n",
        "v1/src/main.rs": SERVER_OLD, "v2/src/main.rs": SERVER_NEW,
        "v1/src/legacy.rs": same * 9, "v2/src/config.rs": same * 14,
        "v1/src/log.rs": same, "v2/src/log.rs": same,
        "v1/tests/api.rs": same * 3, "v2/tests/api.rs": same * 5,
    })
    yield "folders", 116, 14, ["v1", "v2"], ["Down", "Down"]


def capture(tmux: str, binary: str, base: Path, cols: int, rows: int, args, keys) -> list[str]:
    run = lambda *a: subprocess.run([tmux, "-L", "txmerge-shots", "-f", "/dev/null", *a],
                                    check=True, capture_output=True, text=True).stdout
    run("new-session", "-d", "-x", str(cols), "-y", str(rows), "-c", str(base), binary, *args)
    try:
        run("set-option", "status", "off")
        run("resize-window", "-x", str(cols), "-y", str(rows))
        time.sleep(1)
        for key in keys:
            run("send-keys", key)
            time.sleep(0.2)
        return run("capture-pane", "-p", "-e", "-N").split("\n")[:rows]
    finally:
        run("kill-server")


def color(codes: list[int]) -> tuple[str, list[int]]:
    """38 / 48 に続く色を読む"""
    if codes[0] == 2:
        return "#%02x%02x%02x" % tuple(codes[1:4]), codes[4:]
    n = codes[1]
    if n < 16:
        return (ANSI + BRIGHT)[n], codes[2:]
    if n >= 232:
        return "#" + "%02x" % (8 + (n - 232) * 10) * 3, codes[2:]
    level = lambda v: 0 if v == 0 else 55 + v * 40
    n -= 16
    return "#%02x%02x%02x" % (level(n // 36), level(n // 6 % 6), level(n % 6)), codes[2:]


def cells(line: str, state: dict):
    """(桁, 幅, 文字, 前景, 背景, 太字)。色は行をまたいで続く"""
    column = 0
    for escape, char in re.findall(r"\x1b\[([\d;:]*)m|([^\x1b])", line):
        if not char:
            codes = [int(c or 0) for c in re.split("[;:]", escape)]
            while codes:
                code = codes.pop(0)
                if code == 0:
                    state.update(fg=None, bg=None, bold=False)
                elif code in (1, 22):
                    state["bold"] = code == 1
                elif code in (38, 48):
                    state["fg" if code == 38 else "bg"], codes = color(codes)
                elif code in (39, 49):
                    state["fg" if code == 39 else "bg"] = None
                elif 30 <= code <= 37 or 40 <= code <= 47:
                    state["fg" if code < 40 else "bg"] = ANSI[code % 10]
                elif 90 <= code <= 97 or 100 <= code <= 107:
                    state["fg" if code < 100 else "bg"] = BRIGHT[code % 10]
            continue
        width = 2 if unicodedata.east_asian_width(char) in "WF" else 1
        yield column, width, char, state["fg"] or FOREGROUND, state["bg"], state["bold"]
        column += width


# 罫線は線で描く: フォントの字形では、行の間にすき間が空くことがある
LINES = {"│": "ud", "─": "lr", "┌": "rd", "┐": "ld", "└": "ru", "┘": "lu"}


def svg(lines: list[str], cols: int, rows: int) -> str:
    width, height = round(cols * CELL_W), rows * CELL_H
    backs, strokes, texts = [], [], []
    state = {"fg": None, "bg": None, "bold": False}
    n = lambda v: f"{v:.2f}".rstrip("0").rstrip(".")
    for row, line in enumerate(lines):
        y = row * CELL_H
        back = None  # [色, 開始, 終了]
        run = None  # [色, 太字, 開始, 文字]
        found = list(cells(line, state)) + [(cols, 1, "", None, None, False)]
        for column, w, char, fg, bg, bold in found:
            if back and (bg != back[0] or not char):
                backs.append(f'<rect x="{n(back[1] * CELL_W)}" y="{y}" width="{n((back[2] - back[1]) * CELL_W)}" height="{CELL_H}" fill="{back[0]}"/>')
                back = None
            if bg and char:
                back = back or [bg, column, column]
                back[2] = column + w
            box = LINES.get(char)
            plain = char and char != " " and not box and w == 1
            # 続く空白は表示で 1 つに詰められるので、そこで文字列を分ける
            gap = char == " " and run and run[3].endswith(" ")
            if run and (not char or box or gap or w == 2 or (plain and [fg, bold] != run[:2])):
                text = run[3].rstrip()
                weight = ' font-weight="700"' if run[1] else ""
                texts.append(f'<text x="{n(run[2] * CELL_W)}" y="{y + 13}" textLength="{n(len(text) * CELL_W)}" fill="{run[0]}"{weight}>{html.escape(text)}</text>')
                run = None
            if box:
                cx, cy = (column + 0.5) * CELL_W, y + CELL_H / 2
                ends = {"u": (cx, y), "d": (cx, y + CELL_H), "l": (cx - CELL_W / 2, cy), "r": (cx + CELL_W / 2, cy)}
                strokes += [f'<path d="M{n(cx)} {n(cy)}L{n(ends[e][0])} {n(ends[e][1])}" stroke="{fg}"/>' for e in box]
            elif w == 2:
                texts.append(f'<text x="{n(column * CELL_W)}" y="{y + 13}" fill="{fg}">{html.escape(char)}</text>')
            elif run and char:
                run[3] += char
            elif plain:
                run = [fg, bold, column, char]
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}">'
        f'<rect width="{width}" height="{height}" fill="{BACKGROUND}"/>'
        f'<g shape-rendering="crispEdges">{"".join(backs)}</g><g fill="none">{"".join(strokes)}</g>'
        f'<g font-family="{FONTS}" font-size="{FONT}">{"".join(texts)}</g></svg>\n'
    )


def main() -> None:
    tmux = shutil.which("tmux") or sys.exit("tmux is required")
    binary = str(Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / "target/release/txmerge").resolve())
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as base:
        for name, cols, rows, args, keys in shots(Path(base)):
            lines = capture(tmux, binary, Path(base), cols, rows, args, keys)
            (OUT / f"{name}.svg").write_text(svg(lines, cols, rows))
            print(name)


if __name__ == "__main__":
    main()
