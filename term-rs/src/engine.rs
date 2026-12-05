//! Port of `CrimsonEyeEngine` from crimson_eye.py.
//!
//! Same formulas as the numpy version, evaluated per cell in f32 (numpy works in
//! float32 there too). Everything that does not depend on time, gaze or lids is
//! precomputed once per grid size.

/// Sharp ink-etching density ramp (same as `RAMP_INK` in crimson_eye.py).
pub const RAMP: &[u8] = b" .,:;!/|\\~+-=?*#%@MW&8$";

/// x-extent (in eye units) the eye needs to fit horizontally, incl. lids and lashes.
const EYE_HALF_WIDTH: f32 = 1.6;
const R_SPHERE: f32 = 1.18;
const IRIS_OUTER: f32 = 0.34;
const TEX_SIZE: usize = 512;

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0 + 1e-8)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn hash_noise(x: f32, y: f32, seed: f64) -> f32 {
    let s1 = seed as f32;
    let s2 = (seed * 1.6) as f32;
    let s3 = (seed * 2.1) as f32;
    let s4 = (seed * 0.7) as f32;
    let n = (x * 2.3 + y * 3.1 + s1).sin() * 0.45
        + (x * 5.7 - y * 4.9 + s2).cos() * 0.30
        + (x * 13.1 + y * 11.7 - s3).sin() * 0.15
        + (x * 27.3 - y * 23.9 + s4).cos() * 0.10;
    0.5 + 0.5 * n
}

#[inline]
fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

/// Procedural gothic xerox iris & skin texture (`_build_procedural_tex`).
pub struct Texture {
    size: usize,
    data: Vec<[f32; 3]>,
}

impl Texture {
    pub fn build() -> Self {
        let size = TEX_SIZE;
        let mut data = Vec::with_capacity(size * size);
        let step = 1.0 / (size - 1) as f64;
        for iy in 0..size {
            let v = (iy as f64 * step) as f32;
            for ix in 0..size {
                let u = (ix as f64 * step) as f32;
                let du = u - 0.5;
                let dv = v - 0.5;
                let rad = (du * du + dv * dv).sqrt();
                let ang = dv.atan2(du);

                let n1 = hash_noise(u * 6.5, v * 6.5, 1.3);
                let n2 = hash_noise(u * 14.0, v * 14.0, 3.7);
                let n3 = hash_noise(u * 29.0, v * 29.0, 7.1);
                let fbm = 0.52 * n1 + 0.32 * n2 + 0.16 * n3;

                let rays = 0.48 * (ang * 8.0 + n1 * 1.4).sin().abs().powf(3.0)
                    + 0.36 * (ang * 15.0 - rad * 18.0).cos().abs().powf(4.0)
                    + 0.28 * (ang * 27.0 + (rad * 22.0).sin() * 1.8).sin().abs().powf(2.0);
                let iris_patch = clamp01(
                    0.28 + 0.52 * fbm + 0.42 * rays
                        - 0.38 * (-((rad - 0.17) * (rad - 0.17)) / 0.008).exp(),
                );
                let iris = [
                    clamp01(0.42 + 0.58 * iris_patch),
                    clamp01((iris_patch - 0.24) * 1.05),
                    clamp01((iris_patch - 0.22) * 1.08),
                ];

                let cheek = (-((u - 0.26).powi(2) / 0.08 + (v - 0.78).powi(2) / 0.06)).exp() * 0.42;
                let brow = (-((u - 0.72).powi(2) / 0.10 + (v - 0.22).powi(2) / 0.05)).exp() * 0.24;
                let skin_v = clamp01(fbm * 0.88 + cheek + brow - 0.16);
                let skin = [
                    clamp01(skin_v * 1.12),
                    clamp01((skin_v - 0.28) * 1.25),
                    clamp01((skin_v - 0.26) * 1.25),
                ];

                let k = smoothstep(0.38, 0.30, rad);
                data.push([
                    iris[0] * k + skin[0] * (1.0 - k),
                    iris[1] * k + skin[1] * (1.0 - k),
                    iris[2] * k + skin[2] * (1.0 - k),
                ]);
            }
        }
        Texture { size, data }
    }

    /// Nearest lookup for normalized UV, truncating like numpy's `astype(int32)`.
    #[inline]
    fn sample(&self, u: f32, v: f32) -> [f32; 3] {
        let m = (self.size - 1) as f32;
        let hi = self.size as i32 - 1;
        let ix = ((u * m) as i32).clamp(0, hi) as usize;
        let iy = ((v * m) as i32).clamp(0, hi) as usize;
        self.data[iy * self.size + ix]
    }
}

/// Per-cell values that do not change between frames.
#[derive(Clone, Copy)]
struct Cell {
    ax: f32,
    ay: f32,
    nx: f32,
    ny: f32,
    nz: f32,
    grain: f32,
    tilt_x: f32,
    tilt_y: f32,
    arch: f32,
    skin_u: f32,
    skin_n: f32,
    lash_u: f32,
    lash_l: f32,
}

/// Small deterministic PRNG (splitmix64) for grain and glitch tears.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// Uniform integer in [lo, hi).
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next_u64() % (hi - lo) as u64) as i64
    }
}

pub struct Frame {
    pub chars: Vec<u8>,
    pub colors: Vec<[u8; 3]>,
}

pub struct Physics {
    pub yaw: f64,
    pub pitch: f64,
    pub pupil_scale: f64,
    pub lid_open: f64,
    pub threat: f64,
}

pub struct Engine {
    pub cols: usize,
    pub rows: usize,
    cells: Vec<Cell>,
    rgb: Vec<[f32; 3]>,
    row_tmp: Vec<[f32; 3]>,
    frame: Frame,
    yaw: f64,
    pitch: f64,
    vyaw: f64,
    vpitch: f64,
    pupil_scale: f64,
}

impl Engine {
    /// `cell_ratio` is terminal cell width / height (~0.5).
    pub fn new(cols: usize, rows: usize, cell_ratio: f32, with_grain: bool) -> Self {
        let aspect = cols as f32 * cell_ratio / rows as f32;
        let zoom = (EYE_HALF_WIDTH / aspect).max(1.0);
        let mut rng = Rng::new(666);
        let lin = |i: usize, n: usize| -> f32 {
            if n == 1 { -1.0 } else { (-1.0 + 2.0 * i as f64 / (n - 1) as f64) as f32 }
        };

        let mut cells = Vec::with_capacity(cols * rows);
        for r in 0..rows {
            let gy = lin(r, rows);
            for c in 0..cols {
                let gx = lin(c, cols);
                let ax = gx * aspect * zoom;
                let ay = gy * zoom;
                let r2 = ax * ax + ay * ay;
                let nz = (R_SPHERE * R_SPHERE - r2).max(0.0).sqrt() / R_SPHERE;
                let tilt_x = ax * 0.97 + ay * 0.20;
                let tilt_y = -ax * 0.20 + ay * 0.97;
                let grain = if with_grain { -0.06 + 0.12 * rng.next_f32() } else { 0.0 };
                cells.push(Cell {
                    ax,
                    ay,
                    nx: ax / R_SPHERE,
                    ny: ay / R_SPHERE,
                    nz,
                    grain,
                    tilt_x,
                    tilt_y,
                    arch: clamp01(1.0 - (tilt_x / 1.46).powi(2)).powf(0.70),
                    skin_u: 0.5 + ax * 0.34,
                    skin_n: hash_noise(ax * 7.0, ay * 8.0, 2.4),
                    lash_u: (tilt_x * 24.0 + (tilt_y * 15.0).sin() * 2.1).sin()
                        + 0.6 * (tilt_x * 43.0 - tilt_y * 10.0).cos(),
                    lash_l: (tilt_x * 20.0 - (tilt_y * 13.0).cos() * 1.8).sin()
                        + 0.55 * (tilt_x * 39.0 + tilt_y * 9.0).cos(),
                });
            }
        }

        let n = cols * rows;
        Engine {
            cols,
            rows,
            cells,
            rgb: vec![[0.0; 3]; n],
            row_tmp: vec![[0.0; 3]; cols],
            frame: Frame { chars: vec![b' '; n], colors: vec![[0; 3]; n] },
            yaw: 0.0,
            pitch: 0.0,
            vyaw: 0.0,
            vpitch: 0.0,
            pupil_scale: 1.0,
        }
    }

    /// Spring-damped gaze toward the normalized cursor (`step_physics`).
    pub fn step_physics(
        &mut self,
        dt: f64,
        target_mx: f64,
        target_my: f64,
        t: f64,
        click: f64,
        blink: f64,
    ) -> Physics {
        let sacc_x = 0.014 * (t * 7.3).sin() + 0.008 * (t * 17.1).cos();
        let sacc_y = 0.010 * (t * 6.1).cos() + 0.006 * (t * 14.9).sin();
        let des_yaw = (target_mx * 0.56 + sacc_x).clamp(-0.62, 0.62);
        let des_pitch = (target_my * 0.44 + sacc_y).clamp(-0.46, 0.46);

        let (stiffness, damping) = (78.0, 14.5);
        self.vyaw += ((des_yaw - self.yaw) * stiffness - self.vyaw * damping) * dt;
        self.vpitch += ((des_pitch - self.pitch) * stiffness - self.vpitch * damping) * dt;
        self.yaw += self.vyaw * dt;
        self.pitch += self.vpitch * dt;

        let proximity = (1.0 - target_mx.hypot(target_my) / 0.85).clamp(0.0, 1.0);
        let threat = (proximity * 0.85 + click * 0.9).clamp(0.0, 1.2);
        let des_pupil = 1.12 - 0.46 * proximity - 0.25 * click;
        self.pupil_scale += (des_pupil - self.pupil_scale) * (dt * 11.0).min(1.0);
        let base_open = 0.72 - 0.14 * click - 0.06 * proximity;
        let lid_open = (base_open * (1.0 - blink)).clamp(0.02, 0.88);

        Physics { yaw: self.yaw, pitch: self.pitch, pupil_scale: self.pupil_scale, lid_open, threat }
    }

    /// Renders the eye into chars + colors (`render_frame`).
    pub fn render(&mut self, tex: &Texture, t: f64, p: &Physics, glitch: f64) -> &Frame {
        let yaw = p.yaw as f32;
        let pitch = p.pitch as f32;
        let lid_open = p.lid_open as f32;
        let threat = p.threat as f32;
        let cy = (-p.yaw).cos() as f32;
        let sy = (-p.yaw).sin() as f32;
        let cp = p.pitch.cos() as f32;
        let sp = p.pitch.sin() as f32;
        let pupil_r = (0.135 * p.pupil_scale) as f32;
        let warp_k = ((1.0 / p.pupil_scale.max(0.48) - 1.0) * 0.52) as f32;
        let gaze_lid_shift = pitch * 0.32;
        let skin_shift = (0.72 - lid_open) * 0.22;
        let threat_iris = 1.0 + 0.45 * threat;
        let threat_skin = 1.0 + 0.25 * threat;
        let s1x = 0.18 - yaw * 0.45;
        let s1y = 0.16 - pitch * 0.45;
        let s2x = -0.24 - yaw * 0.35;
        let s2y = -0.12 - pitch * 0.35;

        for (cell, out) in self.cells.iter().zip(self.rgb.iter_mut()) {
            // --- lids first: outside them only skin is visible, skip the eyeball math
            let upper_y = -lid_open * 0.92 * cell.arch + gaze_lid_shift * 0.62;
            let lower_y = lid_open * 0.80 * cell.arch + gaze_lid_shift * 0.34;
            let ty = cell.tilt_y;
            let tx_abs = cell.tilt_x.abs();
            let inside_lids = ty > upper_y && ty < lower_y && tx_abs < 1.46;

            let mut px = if inside_lids {
                eyeball(cell, tex, cy, sy, cp, sp, pupil_r, warp_k, threat_iris, s1x, s1y, s2x, s2y, upper_y, lower_y)
            } else {
                let mid = (upper_y + lower_y) * 0.5;
                let sign = if ty > mid { 1.0 } else if ty < mid { -1.0 } else { 0.0 };
                let skin_v = 0.5 + cell.ay * 0.45 + skin_shift * sign;
                let sr = tex.sample(cell.skin_u, skin_v);
                let lum = clamp01(0.35 * sr[0] + 0.50 * sr[1] + 0.35 * cell.skin_n);
                if lum > 0.62 {
                    [0.92, 0.88, 0.90]
                } else if lum > 0.22 {
                    [(lum * 1.15 * threat_skin).clamp(0.30, 0.85), lum * 0.16, lum * 0.18]
                } else {
                    [0.03, 0.02, 0.02]
                }
            };

            // heavy black ink lashes + lid rims
            let lash_mask_u = ty <= upper_y + 0.05
                && ty > upper_y - 0.40
                && tx_abs < 1.42
                && cell.lash_u > 0.28 + (upper_y - ty) * 1.9;
            let lash_mask_l = ty >= lower_y - 0.04
                && ty < lower_y + 0.32
                && tx_abs < 1.40
                && cell.lash_l > 0.38 + (ty - lower_y) * 2.2;
            let lid_rim = (ty - upper_y).abs() < 0.048 || (ty - lower_y).abs() < 0.036;
            if (lash_mask_u || lash_mask_l || lid_rim) && tx_abs < 1.46 {
                px = [0.02, 0.01, 0.01];
            }
            *out = px;
        }

        if glitch > 0.05 {
            self.glitch(t, glitch as f32);
        }

        let last = (RAMP.len() - 1) as f32;
        for ((cell, px), (ch, col)) in self
            .cells
            .iter()
            .zip(self.rgb.iter())
            .zip(self.frame.chars.iter_mut().zip(self.frame.colors.iter_mut()))
        {
            let density = clamp01(px[0].max(px[1]).max(px[2]) + cell.grain * 0.6);
            if density > 0.10 {
                let idx = ((density * last) as usize).min(RAMP.len() - 1);
                *ch = RAMP[idx];
                *col = [
                    (px[0] * 255.0).clamp(0.0, 255.0) as u8,
                    (px[1] * 255.0).clamp(0.0, 255.0) as u8,
                    (px[2] * 255.0).clamp(0.0, 255.0) as u8,
                ];
            } else {
                *ch = b' ';
                *col = [0, 0, 0];
            }
        }
        &self.frame
    }

    /// Horizontal ink-scratch tears + red channel offset.
    fn glitch(&mut self, t: f64, glitch: f32) {
        let (cols, rows) = (self.cols, self.rows);
        if rows < 7 {
            return;
        }
        let mut rng = Rng::new((t * 48.0) as u64);
        let tears = (6.0 + glitch * 16.0) as usize;
        for _ in 0..tears {
            let rr = rng.range(3, rows as i64 - 3) as usize;
            let sh = rng.range(-16, 17);
            let row = &mut self.rgb[rr * cols..(rr + 1) * cols];
            self.row_tmp.copy_from_slice(row);
            for (i, px) in row.iter_mut().enumerate() {
                let src = (i as i64 - sh).rem_euclid(cols as i64) as usize;
                *px = self.row_tmp[src];
            }
            if rr % 3 == 0 {
                for px in row.iter_mut() {
                    px[0] = clamp01(px[0] + 0.50 * glitch);
                }
            }
        }
        for r in 0..rows {
            let row = &mut self.rgb[r * cols..(r + 1) * cols];
            self.row_tmp.copy_from_slice(row);
            for (i, px) in row.iter_mut().enumerate() {
                px[0] = self.row_tmp[(i + cols - 3) % cols][0];
            }
        }
    }
}

/// Eyeball color for one cell inside the lids: sphere rotation, iris, sclera,
/// catchlights and lid shadow.
#[allow(clippy::too_many_arguments)]
#[inline]
fn eyeball(
    cell: &Cell,
    tex: &Texture,
    cy: f32,
    sy: f32,
    cp: f32,
    sp: f32,
    pupil_r: f32,
    warp_k: f32,
    threat_iris: f32,
    s1x: f32,
    s1y: f32,
    s2x: f32,
    s2y: f32,
    upper_y: f32,
    lower_y: f32,
) -> [f32; 3] {
    let x1 = cell.nx * cy + cell.nz * sy;
    let z1 = -cell.nx * sy + cell.nz * cy;
    let y2 = cell.ny * cp - z1 * sp;
    let z2 = cell.ny * sp + z1 * cp;

    let proj = 0.54 / (z2 + 0.50).max(0.35);
    let u_iris = 0.50 + x1 * proj;
    let v_iris = 0.50 + y2 * proj;
    let du = u_iris - 0.50;
    let dv = v_iris - 0.50;
    let rad = (du * du + dv * dv).sqrt();
    let ang = dv.atan2(du);

    let mut eye = if rad >= IRIS_OUTER {
        // sclera: chalk white + crimson capillaries + ink splatter
        let veins = (ang * 14.0 + (rad * 22.0).sin() * 2.2).sin().abs().powi(9)
            * smoothstep(IRIS_OUTER, IRIS_OUTER + 0.20, rad);
        let splatter = hash_noise(u_iris * 22.0, v_iris * 22.0, 3.1);
        let scratch = (v_iris * 95.0 + (u_iris * 12.0).cos()).sin().abs() > 0.96 && splatter > 0.62;
        if splatter > 0.87 || scratch {
            [0.02, 0.02, 0.02]
        } else {
            let shade = (0.95 - (rad - IRIS_OUTER) * 1.15 - 0.18 * (1.0 - cell.nz)).clamp(0.22, 1.0);
            [
                clamp01(shade + veins * 0.40),
                clamp01(shade * (1.0 - veins * 0.88)),
                clamp01(shade * (1.0 - veins * 0.90)),
            ]
        }
    } else if rad < pupil_r {
        [0.01, 0.01, 0.01]
    } else {
        // shattered-glass iris with muscular pupil warp
        let warp_zone = smoothstep(IRIS_OUTER, 0.06, rad);
        let rad_w = rad * (1.0 + warp_zone * warp_k);
        let (sa, ca) = ang.sin_cos();
        let ref_rgb = tex.sample(0.50 + ca * rad_w, 0.50 + sa * rad_w);
        let ref_lum = 0.30 * ref_rgb[0] + 0.59 * ref_rgb[1] + 0.11 * ref_rgb[2];

        let shard_rays = (ang * 7.0 + 0.35).sin().abs().powi(10) * 0.85
            + (ang * 13.0 - 0.8).cos().abs().powi(14) * 0.70
            + (ang * 23.0 + rad * 18.0).sin().abs().powi(6) * 0.45;
        let d = rad - (IRIS_OUTER - 0.055);
        let rim_fracture = (-(d * d) / 0.0022).exp() * (0.45 + 0.85 * hash_noise(ang * 4.5, rad * 20.0, 1.7));
        let white_base = if ref_lum > 0.42 { 0.88 } else { 0.0 };
        let iris_white = clamp01(white_base + shard_rays * 0.72 + rim_fracture * 0.78);
        let fibers = 0.42 + 0.58 * (ang * 28.0 + (rad * 25.0).sin() * 1.6).sin().abs();
        let crim = clamp01((0.52 + 0.55 * ref_rgb[0] + 0.38 * fibers) * threat_iris);

        let mut ir = [
            clamp01((crim * 0.95).max(iris_white)),
            clamp01(iris_white * 0.95 + crim * 0.12),
            clamp01(iris_white * 0.96 + crim * 0.14),
        ];
        if rad >= IRIS_OUTER - 0.032 {
            // dark limbal ring (the part of it outside the iris is sclera, as in the original)
            ir = [ir[0] * 0.22, ir[1] * 0.06, ir[2] * 0.06];
        }
        ir
    };

    // wet cornea catchlights
    let spec1 = (-((cell.ax + s1x).powi(2) + (cell.ay + s1y).powi(2)) / 0.0055).exp();
    let spec2 = 0.85 * (-((cell.ax + s2x).powi(2) + (cell.ay + s2y).powi(2)) / 0.0025).exp();
    let glint = clamp01(spec1 + spec2) * 0.98;
    for ch in eye.iter_mut() {
        *ch = clamp01(*ch + glint);
    }

    // curved lid shadow
    let ls = smoothstep(0.0, 0.14, cell.tilt_y - upper_y) * smoothstep(0.0, 0.06, lower_y - cell.tilt_y);
    [eye[0] * (0.28 + 0.72 * ls), eye[1] * (0.16 + 0.84 * ls), eye[2] * (0.16 + 0.84 * ls)]
}
