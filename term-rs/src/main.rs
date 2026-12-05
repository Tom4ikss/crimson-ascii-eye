//! Crimson ASCII Eye rendered directly in the terminal.
//!
//! Rust port of crimson_eye.py (engine) + term_eye.py (terminal frontend).
//!
//! Usage:    crimson-eye [--fps 30] [--idle-fps 12] [--256] [--truecolor] [--cell-ratio 0.5]
//! Controls: mouse - look | click / Space - blink | g - glitch | q / Esc / Ctrl-C - quit

mod engine;

use std::io::{self, IsTerminal, Write};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{
    self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture, Event,
    KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use crossterm::{cursor, execute, terminal};

use engine::{Engine, Texture};

const MIN_COLS: usize = 40;
const MIN_ROWS: usize = 14;

const SYNC_BEGIN: &[u8] = b"\x1b[?2026h"; // synchronized output: frame is shown atomically
const SYNC_END: &[u8] = b"\x1b[?2026l";
// own near-black background (same as the pygame window), independent of the terminal theme
const BG_TRUECOLOR: &[u8] = b"\x1b[48;2;3;3;4m";
const BG_256: &[u8] = b"\x1b[48;5;16m";

struct Opts {
    fps: f64,
    idle_fps: f64,
    truecolor: bool,
    cell_ratio: f32,
}

fn usage() -> ! {
    eprintln!("usage: crimson-eye [--fps N] [--idle-fps N] [--256] [--truecolor] [--cell-ratio R]");
    std::process::exit(2);
}

fn parse_args() -> Opts {
    let ct = std::env::var("COLORTERM").unwrap_or_default().to_lowercase();
    let mut o = Opts {
        fps: 30.0,
        idle_fps: 12.0,
        truecolor: ct == "truecolor" || ct == "24bit",
        cell_ratio: 0.5,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut num = |name: &str| -> f64 {
            args.next()
                .and_then(|v| v.parse().ok())
                .unwrap_or_else(|| {
                    eprintln!("{name} needs a number");
                    usage()
                })
        };
        match a.as_str() {
            "--fps" => o.fps = num("--fps").max(1.0),
            "--idle-fps" => o.idle_fps = num("--idle-fps").max(1.0),
            "--cell-ratio" => o.cell_ratio = num("--cell-ratio") as f32,
            "--256" => o.truecolor = false,
            "--truecolor" => o.truecolor = true,
            "--dump" => dump(&mut args),
            "-h" | "--help" => usage(),
            _ => {
                eprintln!("unknown argument: {a}");
                usage()
            }
        }
    }
    o
}

/// Hidden test mode: `--dump COLS ROWS STEPS MX MY` writes one grain-free frame
/// (chars, then RGB) to stdout so it can be compared with the Python engine.
fn dump(args: &mut impl Iterator<Item = String>) -> ! {
    let mut next = || args.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or_else(|| usage());
    let (cols, rows, steps, mx, my) = (next() as usize, next() as usize, next() as usize, next(), next());
    let tex = Texture::build();
    let mut eng = Engine::new(cols, rows, 0.5, false);
    let mut p = eng.step_physics(1.0 / 30.0, mx, my, 0.0, 0.0, 0.0);
    for i in 1..steps {
        p = eng.step_physics(1.0 / 30.0, mx, my, i as f64 / 30.0, 0.0, 0.0);
    }
    let f = eng.render(&tex, steps as f64 / 30.0, &p, 0.0);
    let mut out = io::stdout().lock();
    out.write_all(&f.chars).unwrap();
    for c in &f.colors {
        out.write_all(c).unwrap();
    }
    std::process::exit(0);
}

fn push_num(buf: &mut Vec<u8>, mut n: usize) {
    let mut tmp = [0u8; 20];
    let mut i = tmp.len();
    loop {
        i -= 1;
        tmp[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    buf.extend_from_slice(&tmp[i..]);
}

/// Builds ANSI output that redraws only the cells changed since the previous frame.
struct FrameWriter {
    truecolor: bool,
    fg: Vec<Vec<u8>>,
    prev_chars: Vec<u8>,
    prev_keys: Vec<u16>,
    keys: Vec<u16>,
    valid: bool,
    buf: Vec<u8>,
}

impl FrameWriter {
    fn new(truecolor: bool) -> Self {
        // precomputed foreground escapes: 16 levels per channel for truecolor, xterm cube for 256
        let fg = if truecolor {
            (0..4096u16)
                .map(|k| {
                    let (r, g, b) = ((k >> 8) << 4, ((k >> 4) & 15) << 4, (k & 15) << 4);
                    format!("\x1b[38;2;{r};{g};{b}m").into_bytes()
                })
                .collect()
        } else {
            (0..256u16).map(|k| format!("\x1b[38;5;{k}m").into_bytes()).collect()
        };
        FrameWriter { truecolor, fg, prev_chars: Vec::new(), prev_keys: Vec::new(), keys: Vec::new(), valid: false, buf: Vec::new() }
    }

    fn bg(&self) -> &'static [u8] {
        if self.truecolor { BG_TRUECOLOR } else { BG_256 }
    }

    fn reset(&mut self) {
        self.valid = false;
    }

    fn key(&self, c: [u8; 3]) -> u16 {
        if self.truecolor {
            ((c[0] as u16 >> 4) << 8) | ((c[1] as u16 >> 4) << 4) | (c[2] as u16 >> 4)
        } else {
            let q = |v: u8| (v as u16 * 5 + 127) / 255;
            16 + 36 * q(c[0]) + 6 * q(c[1]) + q(c[2])
        }
    }

    fn frame(&mut self, cols: usize, chars: &[u8], colors: &[[u8; 3]]) -> &[u8] {
        let mut keys = std::mem::take(&mut self.keys);
        keys.clear();
        keys.extend(colors.iter().map(|&c| self.key(c)));
        let full = !self.valid || self.prev_chars.len() != chars.len();

        let buf = &mut self.buf;
        buf.clear();
        buf.extend_from_slice(SYNC_BEGIN);
        buf.extend_from_slice(if self.truecolor { BG_TRUECOLOR } else { BG_256 });
        let mut prev_k = u16::MAX;
        for (r, (row_chars, row_keys)) in chars.chunks(cols).zip(keys.chunks(cols)).enumerate() {
            let mut cursor = usize::MAX;
            for (c, (&ch, &k)) in row_chars.iter().zip(row_keys).enumerate() {
                let i = r * cols + c;
                let changed = full
                    || ch != self.prev_chars[i]
                    || (ch != b' ' && k != self.prev_keys[i]);
                if !changed {
                    continue;
                }
                if c != cursor {
                    buf.extend_from_slice(b"\x1b[");
                    push_num(buf, r + 1);
                    buf.push(b';');
                    push_num(buf, c + 1);
                    buf.push(b'H');
                }
                if ch != b' ' && k != prev_k {
                    buf.extend_from_slice(&self.fg[k as usize]);
                    prev_k = k;
                }
                buf.push(ch);
                cursor = c + 1;
            }
        }
        buf.extend_from_slice(SYNC_END);

        self.prev_chars.clear();
        self.prev_chars.extend_from_slice(chars);
        std::mem::swap(&mut self.prev_keys, &mut keys);
        self.keys = keys;
        self.valid = true;
        &self.buf
    }
}

/// Restores the terminal on drop, including on panic unwinding.
struct TermGuard;

impl TermGuard {
    fn enter(bg: &[u8]) -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let guard = TermGuard;
        let mut out = io::stdout();
        execute!(out, terminal::EnterAlternateScreen, cursor::Hide, EnableMouseCapture, EnableFocusChange)?;
        out.write_all(bg)?;
        out.write_all(b"\x1b[2J")?;
        out.flush()?;
        Ok(guard)
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        let mut out = io::stdout();
        let _ = out.write_all(b"\x1b[0m");
        let _ = execute!(out, DisableFocusChange, DisableMouseCapture, cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

fn term_size() -> (usize, usize) {
    let (c, r) = terminal::size().unwrap_or((100, 32));
    ((c as usize).max(MIN_COLS), (r as usize).max(MIN_ROWS))
}

fn run(o: &Opts) -> io::Result<()> {
    let mut writer = FrameWriter::new(o.truecolor);
    let _guard = TermGuard::enter(writer.bg())?;
    let mut out = io::stdout().lock();

    let tex = Texture::build();
    let (cols, rows) = term_size();
    let mut eng = Engine::new(cols, rows, o.cell_ratio, true);

    let frame_dt = Duration::from_secs_f64(1.0 / o.fps);
    let idle_dt = Duration::from_secs_f64(1.0 / o.fps.min(o.idle_fps));
    let t0 = Instant::now();
    let mut last = t0;
    let mut next_frame = t0;
    let mut focused = true;
    let (mut mx, mut my) = (0.0f64, 0.0f64);
    let mut last_mouse = f64::NEG_INFINITY;
    let mut next_blink = 3.2;
    let mut blink_t = -1.0f64;
    let (mut click_pulse, mut glitch_pulse) = (0.0f64, 0.0f64);

    loop {
        let now = Instant::now();
        let dt = (now - last).as_secs_f64().min(0.05);
        last = now;
        let t = (now - t0).as_secs_f64();

        // input: drain everything queued since the last frame
        let mut resized = false;
        while event::poll(Duration::ZERO)? {
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => match k.code {
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => return Ok(()),
                    KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => return Ok(()),
                    KeyCode::Char(' ') => blink_t = 0.0,
                    KeyCode::Char('g') | KeyCode::Char('G') => glitch_pulse = 1.0,
                    _ => {}
                },
                Event::Mouse(m) => {
                    mx = (m.column as f64 + 0.5) / eng.cols as f64 * 2.0 - 1.0;
                    my = (m.row as f64 + 0.5) / eng.rows as f64 * 2.0 - 1.0;
                    last_mouse = t;
                    if m.kind == MouseEventKind::Down(MouseButton::Left) {
                        blink_t = 0.0;
                        click_pulse = 1.0;
                        glitch_pulse = 0.85;
                    }
                }
                Event::FocusGained => focused = true,
                Event::FocusLost => focused = false,
                Event::Resize(..) => resized = true,
                _ => {}
            }
        }
        if resized {
            let (cols, rows) = term_size();
            if (cols, rows) != (eng.cols, eng.rows) {
                eng = Engine::new(cols, rows, o.cell_ratio, true);
                writer.reset();
                out.write_all(writer.bg())?;
                out.write_all(b"\x1b[2J")?;
            }
        }

        // no mouse for a while -> the eye looks around by itself
        if t - last_mouse > 3.0 {
            mx = 0.75 * (t * 0.43).sin() * (t * 0.17).cos();
            my = 0.55 * (t * 0.31 + 1.3).sin();
        }

        if t > next_blink && blink_t < 0.0 {
            blink_t = 0.0;
            next_blink = t + 3.4 + ((t * 2.1).sin() + 1.0) * 1.3;
        }
        let mut manual_blink = 0.0;
        if blink_t >= 0.0 {
            blink_t += dt;
            if blink_t < 0.24 {
                manual_blink = (blink_t / 0.24 * std::f64::consts::PI).sin();
            } else {
                blink_t = -1.0;
            }
        }
        click_pulse = (click_pulse - dt * 2.2).max(0.0);
        glitch_pulse = (glitch_pulse - dt * 3.5).max(0.0);

        let p = eng.step_physics(dt, mx, my, t, click_pulse, manual_blink);
        let cols = eng.cols;
        let f = eng.render(&tex, t, &p, glitch_pulse);
        out.write_all(writer.frame(cols, &f.chars, &f.colors))?;
        out.flush()?;

        // fixed frame pacing; input waits in the tty buffer until the next frame
        next_frame += if focused { frame_dt } else { idle_dt };
        let now = Instant::now();
        if next_frame > now {
            thread::sleep(next_frame - now);
        } else {
            next_frame = now;
        }
    }
}

fn main() {
    let o = parse_args();
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!("crimson-eye needs an interactive terminal");
        std::process::exit(1);
    }
    if let Err(e) = run(&o) {
        eprintln!("crimson-eye: {e}");
        std::process::exit(1);
    }
}
