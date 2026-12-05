"""
term_eye.py - renders the Crimson ASCII Eye directly in the terminal.

Uses CrimsonEyeEngine from crimson_eye.py, draws with ANSI colors and follows
the mouse via xterm SGR mouse tracking. If the terminal sends no mouse events,
the eye wanders on its own.

Run:      .venv/bin/python term_eye.py [--fps 30] [--idle-fps 12] [--256] [--cell-ratio 0.5]
Controls: mouse - look | click / Space - blink | g - glitch | q / Esc - quit
"""

from __future__ import annotations

import argparse
import math
import os
import re
import select
import shutil
import sys
import termios
import time
import tty

import numpy as np

from crimson_eye import CrimsonEyeEngine

MIN_COLS, MIN_ROWS = 40, 14
# x-extent (in eye units) the eye needs to fit horizontally, incl. lids and lashes
EYE_HALF_WIDTH = 1.6

SGR_MOUSE = re.compile(rb"\x1b\[<(\d+);(\d+);(\d+)([Mm])")
MOUSE_PARTIAL = re.compile(rb"\x1b\[(<[\d;]*)?$")
FOCUS_EVENT = re.compile(rb"\x1b\[([IO])")  # focus reporting: ESC[I = focus in, ESC[O = focus out

ENTER = "\x1b[?1049h\x1b[?25l\x1b[?1003h\x1b[?1006h\x1b[?1004h"
LEAVE = "\x1b[?1004l\x1b[?1003l\x1b[?1006l\x1b[0m\x1b[?25h\x1b[?1049l"

# Own near-black background (same as the pygame window), independent of the terminal theme
BG_TRUECOLOR = "\x1b[48;2;3;3;4m"
BG_256 = "\x1b[48;5;16m"


def fit_geometry(eng: CrimsonEyeEngine, cell_ratio: float) -> None:
    """Recompute the engine's sphere geometry for real terminal cell proportions."""
    aspect = eng.cols * cell_ratio / eng.rows
    zoom = max(1.0, EYE_HALF_WIDTH / aspect)
    eng.aspect = aspect
    eng.ax = (eng.gx * aspect * zoom).astype(np.float32)
    eng.ay = (eng.gy * zoom).astype(np.float32)
    r2 = eng.ax * eng.ax + eng.ay * eng.ay
    rs = eng.r_sphere
    eng.on_sphere = r2 < rs * rs
    eng.nz = np.sqrt(np.maximum(0.0, rs * rs - r2)) / rs
    eng.nx = eng.ax / rs
    eng.ny = eng.ay / rs


def _rgb_to_256(colors: np.ndarray) -> np.ndarray:
    """Map RGB uint8 to the xterm 6x6x6 color cube index."""
    q = (colors.astype(np.uint16) * 5 + 127) // 255
    return (16 + 36 * q[..., 0] + 6 * q[..., 1] + q[..., 2]).astype(np.int32)


SYNC_BEGIN = "\x1b[?2026h"  # synchronized output: terminal shows the frame atomically
SYNC_END = "\x1b[?2026l"


class FrameWriter:
    """Builds ANSI output that redraws only the cells changed since the previous frame."""

    def __init__(self, truecolor: bool):
        self.truecolor = truecolor
        self.bg = BG_TRUECOLOR if truecolor else BG_256
        self._fg_cache: dict[int, str] = {}
        self.reset()

    def reset(self) -> None:
        self.prev_chars: np.ndarray | None = None
        self.prev_keys: np.ndarray | None = None

    def _keys(self, colors: np.ndarray) -> np.ndarray:
        if self.truecolor:
            q = (colors & 0xF0).astype(np.int32)
            return (q[..., 0] << 16) | (q[..., 1] << 8) | q[..., 2]
        return _rgb_to_256(colors)

    def _fg(self, k: int) -> str:
        s = self._fg_cache.get(k)
        if s is None:
            if self.truecolor:
                s = f"\x1b[38;2;{k >> 16};{(k >> 8) & 255};{k & 255}m"
            else:
                s = f"\x1b[38;5;{k}m"
            self._fg_cache[k] = s
        return s

    def frame(self, chars: np.ndarray, colors: np.ndarray) -> str:
        keys = self._keys(colors)
        if self.prev_chars is None or self.prev_chars.shape != chars.shape:
            changed = np.ones(chars.shape, dtype=bool)
        else:
            # a blank cell only matters if its char changed; its color is invisible
            changed = (chars != self.prev_chars) | ((keys != self.prev_keys) & (chars != " "))
        self.prev_chars, self.prev_keys = chars, keys

        out = [SYNC_BEGIN, self.bg]
        prev_k = -1
        for r in np.flatnonzero(changed.any(axis=1)).tolist():
            cols = np.flatnonzero(changed[r]).tolist()
            row_chars = chars[r]
            row_keys = keys[r]
            cursor = -2
            for c in cols:
                if c != cursor:
                    out.append(f"\x1b[{r + 1};{c + 1}H")
                ch = row_chars[c]
                if ch != " ":
                    k = int(row_keys[c])
                    if k != prev_k:
                        out.append(self._fg(k))
                        prev_k = k
                out.append(ch)
                cursor = c + 1
        out.append(SYNC_END)
        return "".join(out)


def detect_truecolor() -> bool:
    ct = os.environ.get("COLORTERM", "").lower()
    return ct in ("truecolor", "24bit")


def make_engine(cell_ratio: float) -> CrimsonEyeEngine:
    size = shutil.get_terminal_size((100, 32))
    cols, rows = max(MIN_COLS, size.columns), max(MIN_ROWS, size.lines)
    eng = CrimsonEyeEngine(cols=cols, rows=rows)
    fit_geometry(eng, cell_ratio)
    return eng


def run(fps: float, idle_fps: float, truecolor: bool, cell_ratio: float) -> None:
    fd = sys.stdin.fileno()
    old_attrs = termios.tcgetattr(fd)
    out = sys.stdout
    try:
        tty.setcbreak(fd)
        bg = BG_TRUECOLOR if truecolor else BG_256
        out.write(ENTER + bg + "\x1b[2J")
        out.flush()

        eng = make_engine(cell_ratio)
        writer = FrameWriter(truecolor)
        frame_dt = 1.0 / fps
        idle_dt = 1.0 / min(fps, idle_fps)  # used while the terminal window is not focused
        focused = True
        t0 = time.perf_counter()
        next_frame = t0
        last = t0
        mx = my = 0.0
        last_mouse = -1e9
        next_blink = 3.2
        blink_t = -1.0
        click_pulse = glitch_pulse = 0.0
        pending = b""

        while True:
            now = time.perf_counter()
            dt = min(0.05, now - last)
            last = now
            t = now - t0

            # Resize: rebuild engine at the new grid size
            size = shutil.get_terminal_size()
            if (max(MIN_COLS, size.columns), max(MIN_ROWS, size.lines)) != (eng.cols, eng.rows):
                eng = make_engine(cell_ratio)
                writer.reset()
                out.write(bg + "\x1b[2J")

            # Input
            while select.select([fd], [], [], 0)[0]:
                chunk = os.read(fd, 4096)
                if not chunk:
                    return
                pending += chunk
            if pending:
                for m in SGR_MOUSE.finditer(pending):
                    b, x, y, kind = int(m[1]), int(m[2]), int(m[3]), m[4]
                    mx = (x - 0.5) / eng.cols * 2.0 - 1.0
                    my = (y - 0.5) / eng.rows * 2.0 - 1.0
                    last_mouse = t
                    if kind == b"M" and not (b & 32) and (b & 3) == 0:
                        blink_t, click_pulse, glitch_pulse = 0.0, 1.0, 0.85
                rest = SGR_MOUSE.sub(b"", pending)
                for m in FOCUS_EVENT.finditer(rest):
                    focused = m[1] == b"I"
                rest = FOCUS_EVENT.sub(b"", rest)
                # keep a mouse sequence split across reads for the next frame
                tail = MOUSE_PARTIAL.search(rest)
                pending = tail[0] if tail else b""
                if tail:
                    rest = rest[: tail.start()]
                if rest == b"\x1b" or b"q" in rest or b"Q" in rest:
                    return
                if b" " in rest:
                    blink_t = 0.0
                if b"g" in rest or b"G" in rest:
                    glitch_pulse = 1.0

            # No mouse for a while -> the eye looks around by itself
            if t - last_mouse > 3.0:
                mx = 0.75 * math.sin(t * 0.43) * math.cos(t * 0.17)
                my = 0.55 * math.sin(t * 0.31 + 1.3)

            if t > next_blink and blink_t < 0:
                blink_t = 0.0
                next_blink = t + 3.4 + (math.sin(t * 2.1) + 1.0) * 1.3
            manual_blink = 0.0
            if blink_t >= 0:
                blink_t += dt
                if blink_t < 0.24:
                    manual_blink = math.sin((blink_t / 0.24) * math.pi)
                else:
                    blink_t = -1.0

            click_pulse = max(0.0, click_pulse - dt * 2.2)
            glitch_pulse = max(0.0, glitch_pulse - dt * 3.5)

            yaw, pitch, p_sc, lid, threat = eng.step_physics(dt, mx, my, t, click_pulse, manual_blink)
            chars, colors = eng.render_frame(t, yaw, pitch, p_sc, lid, threat, glitch=glitch_pulse)
            out.write(writer.frame(chars, colors))
            out.flush()

            # Fixed frame pacing: input is buffered by the tty, no need to wake up on it
            next_frame += frame_dt if focused else idle_dt
            spare = next_frame - time.perf_counter()
            if spare > 0:
                time.sleep(spare)
            else:
                next_frame = time.perf_counter()
    except KeyboardInterrupt:
        pass
    finally:
        out.write(LEAVE)
        out.flush()
        termios.tcsetattr(fd, termios.TCSADRAIN, old_attrs)


def main() -> None:
    ap = argparse.ArgumentParser(description="Crimson ASCII Eye in the terminal")
    ap.add_argument("--fps", type=float, default=30.0)
    ap.add_argument("--idle-fps", type=float, default=12.0, help="fps while the window is not focused")
    ap.add_argument("--256", dest="force256", action="store_true", help="force 256-color mode")
    ap.add_argument("--truecolor", action="store_true", help="force 24-bit color")
    ap.add_argument("--cell-ratio", type=float, default=0.5, help="cell width / height (default 0.5)")
    args = ap.parse_args()

    if not sys.stdin.isatty() or not sys.stdout.isatty():
        sys.exit("term_eye.py needs an interactive terminal")
    truecolor = args.truecolor or (detect_truecolor() and not args.force256)
    run(max(1.0, args.fps), max(1.0, args.idle_fps), truecolor, args.cell_ratio)


if __name__ == "__main__":
    main()
