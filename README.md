# Crimson ASCII Eye

Interactive 3D spherical Gothic Crimson ASCII Eye that tracks your mouse cursor in real time with spring-damping inertia, pupil constriction, anatomical eyelids, natural slow blinking, and optional audio-reactive glitch pulses.

Available as both a **2K/4K Web / Wallpaper Engine** version (`index.html`) and a **Python desktop app** (`crimson_eye.py`).

![Crimson ASCII Eye Preview](preview.jpg)

---

## Links

- **Wallpaper Engine (Steam Workshop):** [Crimson ASCII Eye [2K/4K]](https://steamcommunity.com/sharedfiles/filedetails/?id=3849944732)
- **Telegram (`larp.archive`):** updates, new interactive ASCII art & drops

---

## Features

- **3D Spherical Raycasted Gaze** — real 3D normal rotation with critically-damped spring physics
- **Reactive Pupil & Eyelids** — dynamic pupil constriction when the cursor approaches, organic blinking & eyelid shadows
- **2K / 4K Ready (up to 64,000 live ASCII symbols)** — GPU-accelerated pre-rendered glyph atlas running smoothly at 60 FPS
- **Full Wallpaper Engine Customization (`project.json`):**
  - `Accent / Iris Color`
  - `ASCII Detail` (`180–400` columns)
  - `Eye Size` (`0.45–1.15`)
  - `Mouse Sensitivity`
  - `Auto Blink`, `Blink Speed`, and `Blink Interval`
  - `Audio Reactive Glitch`
  - `Soft / No-Flicker Mode (Eye-Friendly)` — minimal glyph ramp & zero micro-jitter for sensitive eyes
  - `Subtle Code Backdrop`

---

## Quick Start

### 1. Browser / Wallpaper Engine / Lively Wallpaper (No install)
- **Steam Workshop:** subscribe directly [here](https://steamcommunity.com/sharedfiles/filedetails/?id=3849944732).
- **Local / Browser:** download this repo as ZIP, unpack, and open `index.html` in any browser (`F11` for fullscreen) — or import `index.html` into **Wallpaper Engine** (*Open Wallpaper → Open from File*) / **Lively Wallpaper**.

### 2. Python Interactive Window (60 FPS)
```bash
pip install -r requirements.txt
python crimson_eye.py
```

**Controls (Python):**
- `Mouse` — look around
- `Left Click` — blink & focus glitch pulse
- `Space` — blink
- `G` — glitch pulse
- `Esc` — quit

> On Python versions that have no `pygame` wheels yet, `pip install numpy pygame-ce` works as a drop-in replacement.

---

## Terminal & macOS wallpaper versions (this fork)

Three more ways to run the eye, all driven by the same engine as `crimson_eye.py`.

### Terminal (Python) — `term_eye.py`

Draws the eye right in the terminal with ANSI colors and follows the mouse via xterm mouse tracking. If the terminal sends no mouse events, the eye looks around on its own.

```bash
pip install numpy
python term_eye.py            # [--fps 30] [--idle-fps 12] [--256] [--cell-ratio 0.5]
```

- Redraws only changed cells and uses synchronized output, so it stays smooth in fast terminals (Ghostty, iTerm2, WezTerm, kitty).
- Drops to `--idle-fps` while the terminal window is not focused.
- Controls: mouse — look, click / `Space` — blink, `G` — glitch, `Q` / `Esc` — quit.

### Terminal (Rust) — `term-rs/`

Same terminal frontend, with the engine ported to Rust (frame-identical to the Python engine) and about 5× less CPU.

```bash
cd term-rs
cargo build --release
./target/release/crimson-eye  # same flags as term_eye.py
```

### macOS live wallpaper — `wallpaper-mac/`

A small menu bar app that puts the eye on the desktop of every screen and Space, under the desktop icons, and makes it follow the cursor across the whole desktop. The engine runs on the GPU (WebGL2, `eye.html`) with the original palette from `index.html`.

```bash
./wallpaper-mac/build.sh
open wallpaper-mac/build/CrimsonEye.app
```

- Menu bar icon: frame rate, symbol size, pause, quit.
- Clicks pass through to the desktop; rendering pauses while the desktop is covered, the screen is locked or the display sleeps.
- The menu bar tint comes from the system wallpaper underneath, so set it to black (System Settings → Wallpaper → Colors) for a dark menu bar.
- Requires the Xcode Command Line Tools (`swiftc`), macOS 13+.

---

## License

[MIT](LICENSE)
