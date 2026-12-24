"""Makes every picture in the README by running the real program.

The release build runs in an emulated terminal with no network and an empty cache, is sent
the keys below, and what it draws is painted here. Nothing is typed over or touched up.

Run:  cargo build --release
      uv run --no-project --with pyte --with pillow python docs/record.py
"""

import fcntl
import os
import pty
import select
import signal
import struct
import sys
import tempfile
import termios
import time
from concurrent.futures import ProcessPoolExecutor
from functools import lru_cache
from pathlib import Path

import pyte
from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
PROGRAM = HERE.parent / "target/release/tieout"
OUT = HERE / "images"
COLS, ROWS, W, H, STRIP = 140, 40, 9, 18, 44
INK, ACCENT, GROUND = (247, 245, 233), (221, 99, 16), (16, 16, 16)
NAMED = {
    "<right>": "\x1b[C", "<left>": "\x1b[D", "<up>": "\x1b[A", "<down>": "\x1b[B",
    "<enter>": "\r", "<esc>": "\x1b", "<back>": "\x7f",
}  # fmt: skip

# Name, ticker, and the keys pressed before the picture is taken. A number is a wait in seconds.
STILLS = [
    ("value", "KO", []),
    ("trace", "KO", ["1", 0.3, "<enter>"]),
    ("forecast", "KO", ["2"]),
    ("lbo", "DAL", ["5", 1.0, "6"]),
    ("tables", "DAL", ["5", 1.0, "6", 0.3, "g"]),
    ("peers", "KO", ["5", 1.0] + ["\t"] * 6 + ["<down>"] * 7),
    ("cases", "DAL", ["5", 1.0, "4", 0.3, "v"]),
    ("range", "KO", ["5", 1.0, "8"]),
    ("risk", "KO", ["0", 0.5]),
    ("hindcast", "KO", ["H", 1.0]),
]

# The key shown, what is said about it, and what is sent, with waits. The demo starts on Coca-Cola.
DEMO = [
    ("tieout KO", "Coca-Cola, valued from its own SEC filings", [2.8]),
    ("→", "Nudge long-run growth: the value, the bars and the grid all follow", ["<down>", 0.25, "<down>", 0.25, "<down>", 0.7] + ["<right>", 0.35] * 5 + [1.0]),
    ("u", "Undo", ["u", 0.2] * 5 + [0.6]),
    ("1  ⏎", "Any figure traces back to the filing it came from", ["1", 1.3, "<enter>", 2.6, "<esc>", 0.2]),
    ("2", "A linked forecast: income statement, cash flow, balance sheet", ["2", 2.2]),
    ("5", "Six peers, on the company's own fiscal year", ["5", 2.6]),
    ("6", "A leveraged buyout, with the debt solved year by year", ["6", 2.4]),
    ("g", "The return across price, debt and year of sale: 150 more runs of the model", ["g", 3.0, "<esc>", 0.2]),
    ("8", "Every method against today's price", ["8", 2.4]),
    ("v", "Four cases, from how much the company's own growth and margins have varied", ["v", 3.0, "<esc>", 0.2]),
    ("9", "What it could borrow, and what a downturn would do", ["9", 2.2]),
    ("0", "20,000 futures of the whole model, redrawn on every key", ["0", 1.6] + ["<right>", 0.4] * 4 + [1.0]),
    ("H", "The same forecast rebuilt as of each past annual report, against what happened", ["H", 2.8]),
    ("x", "Export to Excel, every formula live", ["x", 2.2]),
    ("/", "Banks have a model of their own", ["/", 0.4, "J", 0.15, "P", 0.15, "M", 0.5, "<enter>", 3.0]),
]


class Terminal:
    def __init__(self, ticker, home, cwd):
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.chdir(cwd)
            size = {"COLUMNS": str(COLS), "LINES": str(ROWS)}
            env = {"PATH": os.environ["PATH"], "TERM": "xterm-256color", "COLORTERM": "truecolor", "LANG": "en_US.UTF-8", "TIEOUT_HOME": home, "HOME": home, **size}
            os.execve(PROGRAM, [str(PROGRAM), ticker, "--offline"], env)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
        os.kill(self.pid, signal.SIGWINCH)
        self.screen = pyte.Screen(COLS, ROWS)
        self.stream = pyte.ByteStream(self.screen)

    def wait(self, seconds):
        end = time.monotonic() + seconds
        while (left := end - time.monotonic()) > 0:
            if select.select([self.fd], [], [], left)[0]:
                try:
                    data = os.read(self.fd, 1 << 16)
                except OSError:
                    data = b""
                if not data:
                    raise SystemExit("the program stopped early")
                self.stream.feed(data)

    def press(self, key):
        os.write(self.fd, NAMED.get(key, key).encode())

    def picture(self):
        """What is on the screen, as text and colours only."""
        s = self.screen
        return tuple(tuple((c.data, c.fg, c.bg, c.bold, c.underscore, c.reverse) for c in (s.buffer[y][x] for x in range(COLS))) for y in range(ROWS))

    def close(self):
        os.kill(self.pid, signal.SIGKILL)
        os.waitpid(self.pid, 0)


@lru_cache
def font(size, bold=False):
    return ImageFont.truetype("/System/Library/Fonts/Menlo.ttc", size, index=int(bold))


def color(name, default):
    return tuple(int(name[i : i + 2], 16) for i in (0, 2, 4)) if len(name) == 6 and name != "default" else default


@lru_cache(maxsize=None)
def cell(data, fg, bg, bold, line, reverse):
    fg, bg = color(fg, INK), color(bg, GROUND)
    if reverse:
        fg, bg = bg, fg
    im = Image.new("RGB", (W, H), bg)
    g = ImageDraw.Draw(im)
    half = H // 2
    if box := {"█": (0, 0, W, H), "▀": (0, 0, W, half), "▄": (0, half, W, H)}.get(data):
        g.rectangle([box[0], box[1], box[2] - 1, box[3] - 1], fill=fg)
    elif data == "▒":
        g.rectangle([0, 3, W, H - 4], fill=tuple((a * 45 + b * 55) // 100 for a, b in zip(fg, bg)))
    elif data == "─":
        g.line([0, half, W, half], fill=fg)
    elif data == "│":
        g.line([W // 2, 0, W // 2, H], fill=fg)
    elif data.strip():
        g.text((0, 0), data, font=font(15, bold), fill=fg)
    if line:
        g.line([0, H - 2, W, H - 2], fill=fg)
    return im


def paint(picture, caption=None):
    im = Image.new("RGB", (COLS * W, ROWS * H + (STRIP if caption else 0)), GROUND)
    for y, row in enumerate(picture):
        for x, c in enumerate(row):
            im.paste(cell(*c), (x * W, y * H))
    if caption:
        key, text = caption
        g, top = ImageDraw.Draw(im), ROWS * H
        g.rectangle([0, top, im.width, im.height], fill=INK)
        wide = g.textlength(key, font=font(18, True))
        g.rectangle([12, top + 8, 32 + wide, top + STRIP - 9], fill=ACCENT)
        g.text((22, top + 11), key, font=font(18, True), fill=GROUND)
        g.text((50 + wide, top + 11), text, font=font(18), fill=GROUND)
    return im


def shared_palette(film):
    """Every colour used, and steps between each text colour and what it stands on for smooth edges."""
    pairs = {(INK, GROUND): 10**9, (GROUND, ACCENT): 10**9}
    for (picture, _), _ in film:
        for row in picture:
            for _, fg, bg, _, _, reverse in row:
                pair = (color(fg, INK), color(bg, GROUND))[:: -1 if reverse else 1]
                pairs[pair] = pairs.get(pair, 0) + 1
    colors = {}
    for a, b in sorted(pairs, key=pairs.get, reverse=True):
        for step in (0, 4, 2, 1, 3):
            colors.setdefault(tuple(round(x + (y - x) * step / 4) for x, y in zip(a, b)))
    flat = [x for c in list(colors)[:256] for x in c]
    palette = Image.new("P", (1, 1))
    palette.putpalette(flat + flat[:3] * (256 - len(flat) // 3))
    return palette


def still(name, ticker, keys):
    with tempfile.TemporaryDirectory(prefix="tieout-", dir="/tmp") as home:
        t = Terminal(ticker, home, home)
        t.wait(1.5)
        for k in keys:
            t.wait(k) if isinstance(k, float) else t.press(k)
        t.wait(1.2)
        paint(t.picture()).save(OUT / f"{name}.png", optimize=True)
        t.close()
    return name


def demo(tick=0.08):
    """Films in real time, then joins the frames that did not change."""
    film = []
    with tempfile.TemporaryDirectory(prefix="tieout-", dir="/tmp") as home:
        t = Terminal("KO", home, home)
        for key, text, steps in DEMO:
            for step in steps:
                if not isinstance(step, float):
                    t.press(step)
                    continue
                for _ in range(max(1, round(step / tick))):
                    t.wait(tick)
                    shot = (t.picture(), (key, text))
                    if film and film[-1][0] == shot:
                        film[-1][1] += tick
                    else:
                        film.append([shot, tick])
        t.close()
    while not any(c[0].strip() for row in film[0][0][0] for c in row):
        film.pop(0)
    frames = [paint(*shot) for shot, _ in film]
    palette = shared_palette(film)
    frames = [f.quantize(palette=palette, dither=Image.Dither.NONE) for f in frames]
    path = OUT / "demo.gif"
    frames[0].save(path, save_all=True, append_images=frames[1:], duration=[round(d * 1000) for _, d in film], loop=0, disposal=1, optimize=False)
    return f"demo: {len(frames)} frames, {sum(d for _, d in film):.0f} s, {path.stat().st_size / 1e6:.1f} MB"


if __name__ == "__main__":
    if not PROGRAM.exists():
        sys.exit("build the program first: cargo build --release")
    OUT.mkdir(exist_ok=True)
    with ProcessPoolExecutor(4) as pool:
        film = pool.submit(demo)
        for done in [pool.submit(still, *s) for s in STILLS]:
            print(done.result())
        print(film.result())
