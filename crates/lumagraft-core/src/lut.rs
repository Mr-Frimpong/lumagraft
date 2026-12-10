//! 3D LUTs: tetrahedral interpolation and the Adobe/Resolve `.cube` format.

use crate::math::Vec3;
use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
pub struct Lut3D {
    pub size: usize,
    /// Indexed `r + size * (g + size * b)` (red fastest, as in `.cube`).
    pub data: Vec<Vec3>,
    pub domain_min: Vec3,
    pub domain_max: Vec3,
    pub title: String,
}

/// The four lattice nodes and barycentric weights of the tetrahedron containing `p`
/// (`p` in lattice units, already clamped to `[0, size-1]`).
#[inline]
pub fn tetra_weights(p: Vec3, size: usize) -> ([usize; 4], [f64; 4]) {
    let m = (size - 1) as f64;
    let cl = |v: f64| if v.is_nan() { 0.0 } else { v.clamp(0.0, m) };
    let (x, y, z) = (cl(p[0]), cl(p[1]), cl(p[2]));
    let ix = (x.floor() as usize).min(size - 2);
    let iy = (y.floor() as usize).min(size - 2);
    let iz = (z.floor() as usize).min(size - 2);
    let (fx, fy, fz) = (x - ix as f64, y - iy as f64, z - iz as f64);
    let base = ix + size * (iy + size * iz);
    let (dx, dy, dz) = (1usize, size, size * size);
    let c000 = base;
    let c111 = base + dx + dy + dz;
    // Six tetrahedra sharing the main diagonal c000 -> c111.
    let (a, b, w) = if fx > fy {
        if fy > fz {
            (base + dx, base + dx + dy, [1.0 - fx, fx - fy, fy - fz, fz])
        } else if fx > fz {
            (base + dx, base + dx + dz, [1.0 - fx, fx - fz, fz - fy, fy])
        } else {
            (base + dz, base + dx + dz, [1.0 - fz, fz - fx, fx - fy, fy])
        }
    } else if fz > fy {
        (base + dz, base + dy + dz, [1.0 - fz, fz - fy, fy - fx, fx])
    } else if fz > fx {
        (base + dy, base + dy + dz, [1.0 - fy, fy - fz, fz - fx, fx])
    } else {
        (base + dy, base + dx + dy, [1.0 - fy, fy - fx, fx - fz, fz])
    };
    ([c000, a, b, c111], w)
}

impl Lut3D {
    pub fn identity(size: usize) -> Self {
        Self::from_fn(size, |p| p)
    }

    /// Build by evaluating `f` at every lattice point (input in `[0, 1]`).
    pub fn from_fn(size: usize, f: impl Fn(Vec3) -> Vec3) -> Self {
        let m = (size - 1) as f64;
        let mut data = Vec::with_capacity(size * size * size);
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    data.push(f([r as f64 / m, g as f64 / m, b as f64 / m]));
                }
            }
        }
        Lut3D { size, data, domain_min: [0.0; 3], domain_max: [1.0; 3], title: String::new() }
    }

    /// Like [`from_fn`](Self::from_fn), but the lattice values are fitted so the
    /// *interpolated* LUT follows `f` between the nodes too, not only on them.
    /// Least squares over a lattice twice as fine, solved by a few rounds of
    /// back-projection. Worth it for coarse LUTs (CapCut's 33 points): it
    /// roughly halves the error from interpolation in sharp parts of a look.
    pub fn fit_from_fn(size: usize, f: impl Fn(Vec3) -> Vec3, rounds: usize) -> Self {
        let mut lut = Self::from_fn(size, &f);
        let fine = 2 * size - 1;
        let m = (fine - 1) as f64;
        let mut want = Vec::with_capacity(fine * fine * fine);
        for b in 0..fine {
            for g in 0..fine {
                for r in 0..fine {
                    want.push(f([r as f64 / m, g as f64 / m, b as f64 / m]));
                }
            }
        }
        let idx = |r: usize, g: usize, b: usize| (b * size + g) * size + r;
        for _ in 0..rounds {
            let mut acc = vec![[0.0f64; 3]; lut.data.len()];
            let mut wsum = vec![0.0f64; lut.data.len()];
            for b in 0..fine {
                for g in 0..fine {
                    for r in 0..fine {
                        let w0 = want[(b * fine + g) * fine + r];
                        let got = lut.apply([r as f64 / m, g as f64 / m, b as f64 / m]);
                        let res = [w0[0] - got[0], w0[1] - got[1], w0[2] - got[2]];
                        // Fine point -> its coarse cell corners (fine index / 2, with halves).
                        let split = |i: usize| -> [(usize, f64); 2] { if i % 2 == 0 { [(i / 2, 1.0), (i / 2, 0.0)] } else { [(i / 2, 0.5), (i / 2 + 1, 0.5)] } };
                        for (rr, wr) in split(r) {
                            for (gg, wg) in split(g) {
                                for (bb, wb) in split(b) {
                                    let w = wr * wg * wb;
                                    if w == 0.0 {
                                        continue;
                                    }
                                    let k = idx(rr, gg, bb);
                                    for c in 0..3 {
                                        acc[k][c] += w * res[c];
                                    }
                                    wsum[k] += w * w;
                                }
                            }
                        }
                    }
                }
            }
            for k in 0..lut.data.len() {
                if wsum[k] > 0.0 {
                    for c in 0..3 {
                        // Each point's residual is shared out by weight; scale by
                        // the total squared weight (a Kaczmarz-like step, damped).
                        lut.data[k][c] += 0.5 * acc[k][c] / (wsum[k] * 4.0).max(1.0);
                    }
                }
            }
        }
        lut
    }

    #[inline]
    pub fn apply(&self, rgb: Vec3) -> Vec3 {
        let m = (self.size - 1) as f64;
        let p = [
            (rgb[0] - self.domain_min[0]) / (self.domain_max[0] - self.domain_min[0]) * m,
            (rgb[1] - self.domain_min[1]) / (self.domain_max[1] - self.domain_min[1]) * m,
            (rgb[2] - self.domain_min[2]) / (self.domain_max[2] - self.domain_min[2]) * m,
        ];
        let (idx, w) = tetra_weights(p, self.size);
        let mut out = [0.0; 3];
        for k in 0..4 {
            let v = &self.data[idx[k]];
            out[0] += w[k] * v[0];
            out[1] += w[k] * v[1];
            out[2] += w[k] * v[2];
        }
        out
    }

    pub fn to_cube_string(&self) -> String {
        let mut s = String::with_capacity(self.data.len() * 30 + 200);
        if !self.title.is_empty() {
            let _ = writeln!(s, "TITLE \"{}\"", self.title.replace('"', "'"));
        }
        let _ = writeln!(s, "LUT_3D_SIZE {}", self.size);
        if self.domain_min != [0.0; 3] || self.domain_max != [1.0; 3] {
            let _ = writeln!(s, "DOMAIN_MIN {} {} {}", self.domain_min[0], self.domain_min[1], self.domain_min[2]);
            let _ = writeln!(s, "DOMAIN_MAX {} {} {}", self.domain_max[0], self.domain_max[1], self.domain_max[2]);
        }
        for v in &self.data {
            let _ = writeln!(s, "{:.6} {:.6} {:.6}", v[0], v[1], v[2]);
        }
        s
    }

    pub fn parse_cube(text: &str) -> Result<Lut3D, String> {
        let mut size = 0usize;
        let mut title = String::new();
        let mut dmin = [0.0; 3];
        let mut dmax = [1.0; 3];
        let mut data = Vec::new();
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let upper = line.to_ascii_uppercase();
            let nums = |rest: &str| -> Result<Vec<f64>, String> {
                rest.split_whitespace()
                    .map(|t| t.parse::<f64>().map_err(|_| format!("line {}: bad number '{}'", n + 1, t)))
                    .collect()
            };
            if upper.starts_with("TITLE") {
                title = line[5..].trim().trim_matches('"').to_string();
            } else if upper.starts_with("LUT_3D_SIZE") {
                size = line[11..].trim().parse().map_err(|_| format!("line {}: bad LUT_3D_SIZE", n + 1))?;
                if !(2..=256).contains(&size) {
                    return Err(format!("unsupported LUT size {size}"));
                }
            } else if upper.starts_with("LUT_1D_SIZE") {
                return Err("1D LUTs are not supported".into());
            } else if upper.starts_with("DOMAIN_MIN") {
                let v = nums(&line[10..])?;
                if v.len() != 3 {
                    return Err("DOMAIN_MIN needs three values".into());
                }
                dmin = [v[0], v[1], v[2]];
            } else if upper.starts_with("DOMAIN_MAX") {
                let v = nums(&line[10..])?;
                if v.len() != 3 {
                    return Err("DOMAIN_MAX needs three values".into());
                }
                dmax = [v[0], v[1], v[2]];
            } else if upper.starts_with("LUT_3D_INPUT_RANGE") {
                let v = nums(&line[18..])?;
                if v.len() == 2 {
                    dmin = [v[0]; 3];
                    dmax = [v[1]; 3];
                }
            } else if line.chars().next().map_or(false, |c| c.is_ascii_digit() || c == '-' || c == '.' || c == '+') {
                let v = nums(line)?;
                if v.len() != 3 {
                    return Err(format!("line {}: expected three values", n + 1));
                }
                data.push([v[0], v[1], v[2]]);
            }
            // Unknown keywords are ignored, as most readers do.
        }
        if size == 0 {
            return Err("missing LUT_3D_SIZE".into());
        }
        if data.len() != size * size * size {
            return Err(format!("expected {} entries, found {}", size * size * size, data.len()));
        }
        Ok(Lut3D { size, data, domain_min: dmin, domain_max: dmax, title })
    }
}
