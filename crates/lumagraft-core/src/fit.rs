//! Lattice regression: fit a 3D LUT to scattered (input colour -> output colour)
//! samples so that tetrahedral interpolation of the LUT reproduces the samples.
//!
//! Minimises   mean_i w_i |T(x_i) V - y_i|^2  +  lambda * |second differences of V|^2
//! with a preconditioned conjugate gradient solver, coarse to fine, and optional
//! robust re-weighting (Huber) so grain, compression and the odd mismatched pixel
//! do not bend the result. Where there are no samples the smoothness term
//! extends the LUT linearly from the nearest supported region.
//!
//! References: Garcia & Gupta, "Lattice Regression" (NIPS 2009); Lin et al.,
//! "Nonuniform lattice regression for modeling the camera imaging pipeline" (ECCV 2012).

use crate::lut::{tetra_weights, Lut3D};
use crate::math::Vec3;

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// Input colour, normalised to the LUT domain `[0, 1]`.
    pub x: Vec3,
    pub y: Vec3,
    pub w: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct FitOptions {
    pub size: usize,
    /// Smoothness strength (continuous-domain scale; larger = smoother).
    pub smoothness: f64,
    /// Number of robust re-weighting rounds (0 = plain least squares).
    pub robust_rounds: usize,
    /// Pull toward zero slope where there is no data (first-difference penalty).
    pub flatness: f64,
    /// Pull each level's correction toward zero (ridge), so levels stay small where data is thin.
    pub shrink: f64,
    pub max_iterations: usize,
    pub tolerance: f64,
}

impl Default for FitOptions {
    fn default() -> Self {
        FitOptions { size: 33, smoothness: 1e-8, robust_rounds: 2, flatness: 1e-4, shrink: 1e-2, max_iterations: 400, tolerance: 1e-7 }
    }
}

pub struct FitResult {
    pub lut: Lut3D,
    /// Sum of sample weights landing on each lattice node (same indexing as the LUT).
    pub support: Vec<f32>,
    /// Final per-sample robust weights multiplier (1 = fully trusted).
    pub robust_weights: Vec<f32>,
}

/// Dense storage of the data normal matrix: each node couples only to its 27 neighbours.
struct DataMatrix {
    n: usize,
    a: Vec<f64>,      // n^3 * 27
    b: Vec<[f64; 3]>, // rhs
    support: Vec<f32>,
    total_w: f64,
}

#[inline]
fn offset_slot(from: usize, to: usize, n: usize) -> usize {
    let d = to as isize - from as isize;
    let nn = (n * n) as isize;
    let n = n as isize;
    // d = dx + n*dy + n^2*dz with each in -1..=1
    let dz = if d > nn / 2 { 1 } else if d < -nn / 2 { -1 } else { 0 };
    let r = d - dz * nn;
    let dy = if r > n / 2 { 1 } else if r < -n / 2 { -1 } else { 0 };
    let dx = r - dy * n;
    debug_assert!((-1..=1).contains(&dx));
    ((dx + 1) + 3 * (dy + 1) + 9 * (dz + 1)) as usize
}

fn accumulate(samples: &[Sample], rw: &[f32], n: usize) -> DataMatrix {
    let n3 = n * n * n;
    let mut a = vec![0.0; n3 * 27];
    let mut b = vec![[0.0; 3]; n3];
    let mut support = vec![0.0f32; n3];
    let mut total_w = 0.0;
    let m = (n - 1) as f64;
    for (s, r) in samples.iter().zip(rw) {
        let w = s.w * *r as f64;
        if w <= 0.0 || !s.y.iter().all(|v| v.is_finite()) || !s.x.iter().all(|v| v.is_finite()) {
            continue;
        }
        let (idx, t) = tetra_weights([s.x[0] * m, s.x[1] * m, s.x[2] * m], n);
        total_w += w;
        for i in 0..4 {
            let wi = w * t[i];
            if wi == 0.0 {
                continue;
            }
            support[idx[i]] += wi as f32;
            b[idx[i]][0] += wi * s.y[0];
            b[idx[i]][1] += wi * s.y[1];
            b[idx[i]][2] += wi * s.y[2];
            for j in 0..4 {
                a[idx[i] * 27 + offset_slot(idx[i], idx[j], n)] += wi * t[j];
            }
        }
    }
    DataMatrix { n, a, b, support, total_w }
}

fn slot_offsets(n: usize) -> [isize; 27] {
    let mut o = [0isize; 27];
    for dz in -1..=1isize {
        for dy in -1..=1isize {
            for dx in -1..=1isize {
                o[((dx + 1) + 3 * (dy + 1) + 9 * (dz + 1)) as usize] = dx + n as isize * dy + (n * n) as isize * dz;
            }
        }
    }
    o
}

struct Operator<'a> {
    dm: &'a DataMatrix,
    data_scale: f64,
    lambda: f64,
    gamma: f64,
    mu: f64,
    offs: [isize; 27],
}

impl Operator<'_> {
    fn apply(&self, v: &[f64], out: &mut [f64]) {
        let n = self.dm.n;
        let n3 = n * n * n;
        for i in 0..n3 {
            let row = &self.dm.a[i * 27..i * 27 + 27];
            let mut acc = 0.0;
            if self.dm.support[i] > 0.0 {
                for k in 0..27 {
                    let c = row[k];
                    if c != 0.0 {
                        acc += c * v[(i as isize + self.offs[k]) as usize];
                    }
                }
            }
            out[i] = acc * self.data_scale + self.mu * v[i];
        }
        // Smoothness: sum over axes of D2^T D2.
        let strides = [1usize, n, n * n];
        for axis in 0..3 {
            let st = strides[axis];
            for z in 0..n {
                for y in 0..n {
                    for x in 0..n {
                        let c = [x, y, z][axis];
                        let i = x + n * (y + n * z);
                        if self.gamma > 0.0 && c + 1 < n {
                            let d = self.gamma * (v[i + st] - v[i]);
                            out[i + st] += d;
                            out[i] -= d;
                        }
                        if c == 0 || c == n - 1 {
                            continue;
                        }
                        let d = self.lambda * (v[i - st] - 2.0 * v[i] + v[i + st]);
                        out[i - st] += d;
                        out[i] -= 2.0 * d;
                        out[i + st] += d;
                    }
                }
            }
        }
    }

    fn diagonal(&self) -> Vec<f64> {
        let n = self.dm.n;
        let mut d = vec![0.0; n * n * n];
        let axis_diag = |c: usize| -> f64 {
            let mut v = 0.0;
            if c >= 1 && c + 1 <= n - 1 {
                v += 4.0;
            }
            if c >= 2 {
                v += 1.0;
            }
            if c + 2 <= n - 1 {
                v += 1.0;
            }
            v
        };
        let axis_diag1 = |c: usize| -> f64 { (c >= 1) as u8 as f64 + (c + 1 < n) as u8 as f64 };
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    let i = x + n * (y + n * z);
                    d[i] = self.dm.a[i * 27 + 13] * self.data_scale
                        + self.mu
                        + self.lambda * (axis_diag(x) + axis_diag(y) + axis_diag(z))
                        + self.gamma * (axis_diag1(x) + axis_diag1(y) + axis_diag1(z));
                }
            }
        }
        d
    }
}

fn pcg(op: &Operator, b: &[f64], x: &mut [f64], max_iter: usize, tol: f64) -> usize {
    let n = b.len();
    let diag = op.diagonal();
    let mut r = vec![0.0; n];
    let mut ap = vec![0.0; n];
    op.apply(x, &mut ap);
    for i in 0..n {
        r[i] = b[i] - ap[i];
    }
    let mut z: Vec<f64> = r.iter().zip(&diag).map(|(r, d)| r / d).collect();
    let mut p = z.clone();
    let mut rz: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
    let bnorm: f64 = b.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-30);
    for it in 0..max_iter {
        let rnorm: f64 = r.iter().map(|v| v * v).sum::<f64>().sqrt();
        if rnorm / bnorm < tol {
            return it;
        }
        op.apply(&p, &mut ap);
        let pap: f64 = p.iter().zip(&ap).map(|(a, b)| a * b).sum();
        if pap <= 0.0 {
            return it;
        }
        let alpha = rz / pap;
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
        }
        for i in 0..n {
            z[i] = r[i] / diag[i];
        }
        let rz_new: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
        let beta = rz_new / rz;
        rz = rz_new;
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
    }
    max_iter
}

/// Weighted least-squares affine map y = M [x, 1], used as the weak prior.
fn affine_fit(samples: &[Sample]) -> [[f64; 4]; 3] {
    let mut ata = [[0.0f64; 4]; 4];
    let mut atb = [[0.0f64; 3]; 4];
    for s in samples {
        if s.w <= 0.0 || !s.x.iter().chain(s.y.iter()).all(|v| v.is_finite()) {
            continue;
        }
        let v = [s.x[0], s.x[1], s.x[2], 1.0];
        for i in 0..4 {
            for j in 0..4 {
                ata[i][j] += s.w * v[i] * v[j];
            }
            for c in 0..3 {
                atb[i][c] += s.w * v[i] * s.y[c];
            }
        }
    }
    let tr = ata[0][0] + ata[1][1] + ata[2][2] + ata[3][3];
    for i in 0..4 {
        ata[i][i] += 1e-6 * tr.max(1e-12);
    }
    let mut out = [[0.0; 4]; 3];
    for c in 0..3 {
        let rhs: Vec<f64> = (0..4).map(|i| atb[i][c]).collect();
        let sol = solve_dense(ata.iter().map(|r| r.to_vec()).collect(), rhs)
            .unwrap_or_else(|| vec![if c == 0 { 1.0 } else { 0.0 }, if c == 1 { 1.0 } else { 0.0 }, if c == 2 { 1.0 } else { 0.0 }, 0.0]);
        out[c] = [sol[0], sol[1], sol[2], sol[3]];
    }
    out
}

/// Gaussian elimination with partial pivoting.
pub fn solve_dense(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let piv = (col..n).max_by(|&i, &j| a[i][col].abs().partial_cmp(&a[j][col].abs()).unwrap())?;
        if a[piv][col].abs() < 1e-14 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in col + 1..n {
            let f = a[r][col] / a[col][col];
            if f != 0.0 {
                for c in col..n {
                    a[r][c] -= f * a[col][c];
                }
                b[r] -= f * b[col];
            }
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut s = b[i];
        for j in i + 1..n {
            s -= a[i][j] * x[j];
        }
        x[i] = s / a[i][i];
    }
    Some(x)
}

fn level_sizes(size: usize) -> Vec<usize> {
    let mut v = vec![size];
    let mut s = size;
    while s > 3 && (s - 1) % 2 == 0 {
        s = (s - 1) / 2 + 1;
        v.push(s);
    }
    v.reverse();
    v
}

/// One level of the multilevel fit: solve for an increment `D` on an `n`-point
/// lattice so that `current + D` fits the samples. The regularisers act on the
/// increment only, so a fine level changes nothing where it has no data and the
/// coarser levels decide how the look extends to unseen colours
/// (cf. Lee, Wolberg, Shin, "Scattered data interpolation with multilevel B-splines", 1997).
fn solve_level(samples: &[Sample], rw: &[f32], n: usize, current: &Lut3D, opt: &FitOptions) -> (Lut3D, Vec<f32>) {
    let resid: Vec<Sample> = samples
        .iter()
        .map(|s| {
            let c = current.apply(s.x);
            Sample { x: s.x, y: [s.y[0] - c[0], s.y[1] - c[1], s.y[2] - c[2]], w: s.w }
        })
        .collect();
    let dm = accumulate(&resid, rw, n);
    let n3 = n * n * n;
    let h = (n - 1) as f64;
    let op = Operator {
        dm: &dm,
        data_scale: n3 as f64 / dm.total_w.max(1e-30),
        lambda: opt.smoothness * h.powi(4),
        gamma: opt.flatness * h.powi(2),
        mu: opt.shrink,
        offs: slot_offsets(n),
    };
    let mut lut = Lut3D::from_fn(n, |p| current.apply(p));
    let mut b = vec![0.0; n3];
    let mut x = vec![0.0; n3];
    for c in 0..3 {
        for i in 0..n3 {
            b[i] = dm.b[i][c] * op.data_scale;
            x[i] = 0.0;
        }
        pcg(&op, &b, &mut x, opt.max_iterations, opt.tolerance);
        for i in 0..n3 {
            lut.data[i][c] += x[i];
        }
    }
    (lut, dm.support)
}

/// Fit a LUT of `opt.size` to the samples.
pub fn fit_lut(samples: &[Sample], opt: &FitOptions) -> FitResult {
    assert!(opt.size >= 2);
    let aff = affine_fit(samples);
    let prior = Lut3D::from_fn(2, |p| {
        let mut o = [0.0; 3];
        for c in 0..3 {
            o[c] = aff[c][0] * p[0] + aff[c][1] * p[1] + aff[c][2] * p[2] + aff[c][3];
        }
        o
    });
    let mut rw = vec![1.0f32; samples.len()];
    let mut lut = prior;
    let mut support = Vec::new();
    for n in level_sizes(opt.size) {
        let (l, s) = solve_level(samples, &rw, n, &lut, opt);
        lut = l;
        support = s;
    }
    for _ in 0..opt.robust_rounds {
        // Huber weights from the residual magnitude, scale from the median (MAD-like).
        let res: Vec<f64> = samples
            .iter()
            .map(|s| {
                let p = lut.apply(s.x);
                ((p[0] - s.y[0]).powi(2) + (p[1] - s.y[1]).powi(2) + (p[2] - s.y[2]).powi(2)).sqrt()
            })
            .collect();
        let mut sorted: Vec<f64> = res.iter().copied().filter(|v| v.is_finite()).collect();
        if sorted.is_empty() {
            break;
        }
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let med = sorted[sorted.len() / 2];
        // Floor: never distrust a pixel for being within about one 8-bit code value.
        let k = (med * 1.4826 * 2.5).max(0.006);
        for (w, r) in rw.iter_mut().zip(&res) {
            *w = if r.is_finite() { if *r <= k { 1.0 } else { (k / r) as f32 } } else { 0.0 };
        }
        let (l, s) = solve_level(samples, &rw, opt.size, &lut, opt);
        lut = l;
        support = s;
    }
    FitResult { lut, support, robust_weights: rw }
}
