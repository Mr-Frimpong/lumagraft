//! Parametric baseline of a look: a 3x4 affine transform followed by one tone
//! curve per output channel,  B(x)_c = f_c((A [x, 1])_c).
//!
//! Most grades are, to first order, "matrix + curves". Fitting that first and
//! letting the 3D LUT model only what is left over has two benefits: the LUT
//! residual is small and smooth (so smoothing it costs little accuracy), and
//! where the reference has no pixels at all the look falls back to a sensible
//! tone curve instead of a blind linear extension.

use crate::fit::{solve_dense, Sample};
use crate::math::Vec3;

pub const KNOTS: usize = 64;

#[derive(Clone, Debug)]
pub struct Curve1D {
    pub lo: f64,
    pub hi: f64,
    pub v: Vec<f64>,
}

impl Curve1D {
    #[inline]
    fn locate(&self, u: f64) -> (usize, f64) {
        let n = self.v.len();
        let t = (u - self.lo) / (self.hi - self.lo) * (n - 1) as f64;
        let i = (t.floor().max(0.0) as usize).min(n - 2);
        (i, t - i as f64) // t may lie outside [0, 1]: linear extrapolation
    }
    #[inline]
    pub fn eval(&self, u: f64) -> f64 {
        let (i, f) = self.locate(u);
        self.v[i] + (self.v[i + 1] - self.v[i]) * f
    }
    #[inline]
    pub fn slope(&self, u: f64) -> f64 {
        let (i, _) = self.locate(u);
        (self.v[i + 1] - self.v[i]) * (self.v.len() - 1) as f64 / (self.hi - self.lo)
    }

    /// Smoothing fit of y against u on a uniform knot grid.
    fn fit(us: &[f64], ys: &[f64], ws: &[f64], lo: f64, hi: f64, smooth: f64) -> Curve1D {
        let n = KNOTS;
        let mut a = vec![vec![0.0; n]; n];
        let mut b = vec![0.0; n];
        let mut tot = 0.0;
        let proto = Curve1D { lo, hi, v: vec![0.0; n] };
        for ((u, y), w) in us.iter().zip(ys).zip(ws) {
            if *w <= 0.0 {
                continue;
            }
            let (i, f) = proto.locate(*u);
            let f = f.clamp(0.0, 1.0);
            let c = [(i, 1.0 - f), (i + 1, f)];
            for (p, wp) in c {
                b[p] += w * wp * y;
                for (q, wq) in c {
                    a[p][q] += w * wp * wq;
                }
            }
            tot += w;
        }
        let scale = n as f64 / tot.max(1e-30);
        for row in a.iter_mut() {
            for v in row.iter_mut() {
                *v *= scale;
            }
        }
        for v in b.iter_mut() {
            *v *= scale;
        }
        let lam = smooth * ((n - 1) as f64).powi(4);
        for i in 1..n - 1 {
            let st = [(i - 1, 1.0), (i, -2.0), (i + 1, 1.0)];
            for (p, cp) in st {
                for (q, cq) in st {
                    a[p][q] += lam * cp * cq;
                }
            }
        }
        for (i, row) in a.iter_mut().enumerate() {
            row[i] += 1e-9;
        }
        let v = solve_dense(a, b).unwrap_or_else(|| (0..n).map(|i| lo + (hi - lo) * i as f64 / (n - 1) as f64).collect());
        Curve1D { lo, hi, v }
    }
}

#[derive(Clone, Debug)]
pub struct Baseline {
    pub a: [[f64; 4]; 3],
    pub curves: [Curve1D; 3],
}

impl Baseline {
    #[inline]
    pub fn pre(&self, x: Vec3) -> Vec3 {
        let a = &self.a;
        [
            a[0][0] * x[0] + a[0][1] * x[1] + a[0][2] * x[2] + a[0][3],
            a[1][0] * x[0] + a[1][1] * x[1] + a[1][2] * x[2] + a[1][3],
            a[2][0] * x[0] + a[2][1] * x[1] + a[2][2] * x[2] + a[2][3],
        ]
    }

    #[inline]
    pub fn eval(&self, x: Vec3) -> Vec3 {
        let u = self.pre(x);
        [self.curves[0].eval(u[0]), self.curves[1].eval(u[1]), self.curves[2].eval(u[2])]
    }

    pub fn identity() -> Baseline {
        let c = Curve1D { lo: 0.0, hi: 1.0, v: (0..KNOTS).map(|i| i as f64 / (KNOTS - 1) as f64).collect() };
        Baseline { a: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], curves: [c.clone(), c.clone(), c] }
    }

    fn fit_curves(&mut self, samples: &[Sample], ws: &[f64]) {
        for c in 0..3 {
            let us: Vec<f64> = samples.iter().map(|s| self.pre(s.x)[c]).collect();
            let ys: Vec<f64> = samples.iter().map(|s| s.y[c]).collect();
            // Knot range: the affine image of the unit cube, so every LUT input is covered.
            let r = &self.a[c];
            let lo = r[3] + r[0].min(0.0) + r[1].min(0.0) + r[2].min(0.0);
            let hi = r[3] + r[0].max(0.0) + r[1].max(0.0) + r[2].max(0.0);
            let pad = 0.02 * (hi - lo).max(1e-6);
            self.curves[c] = Curve1D::fit(&us, &ys, ws, lo - pad, hi + pad, 3e-7);
        }
    }

    /// Alternate between fitting the curves and Gauss-Newton updates of the matrix.
    pub fn fit(samples: &[Sample]) -> Baseline {
        let ws: Vec<f64> = samples.iter().map(|s| if s.x.iter().chain(s.y.iter()).all(|v| v.is_finite()) { s.w } else { 0.0 }).collect();
        let mut base = Baseline::identity();
        // Start: channel c of the matrix is the plain affine regression of y_c on x,
        // rescaled so its output spans roughly [0, 1].
        base.a = affine(samples, &ws, |s, c| s.y[c], |_, _| 1.0);
        base.fit_curves(samples, &ws);
        let mut best = base.clone();
        let mut best_err = base.error(samples, &ws);
        for _ in 0..6 {
            // Linearise f_c around the current u:  f(u + du) ~ f(u) + f'(u) du
            let cur = base.clone();
            let delta = affine(
                samples,
                &ws,
                |s, c| {
                    let u = cur.pre(s.x)[c];
                    let sl = cur.curves[c].slope(u);
                    if sl.abs() < 1e-3 { 0.0 } else { (s.y[c] - cur.curves[c].eval(u)) / sl }
                },
                |s, c| {
                    let sl = cur.curves[c].slope(cur.pre(s.x)[c]);
                    if sl.abs() < 1e-3 { 0.0 } else { sl * sl }
                },
            );
            for c in 0..3 {
                for k in 0..4 {
                    base.a[c][k] += 0.7 * delta[c][k];
                }
            }
            base.fit_curves(samples, &ws);
            let e = base.error(samples, &ws);
            if e < best_err {
                best_err = e;
                best = base.clone();
            } else {
                break;
            }
        }
        best
    }

    fn error(&self, samples: &[Sample], ws: &[f64]) -> f64 {
        let mut e = 0.0;
        let mut t = 0.0;
        for (s, w) in samples.iter().zip(ws) {
            if *w > 0.0 {
                let p = self.eval(s.x);
                e += w * ((p[0] - s.y[0]).powi(2) + (p[1] - s.y[1]).powi(2) + (p[2] - s.y[2]).powi(2));
                t += w;
            }
        }
        e / t.max(1e-30)
    }
}

/// Weighted affine least squares, one row per output channel.
fn affine(samples: &[Sample], ws: &[f64], target: impl Fn(&Sample, usize) -> f64, extra_w: impl Fn(&Sample, usize) -> f64) -> [[f64; 4]; 3] {
    let mut out = [[0.0; 4]; 3];
    for c in 0..3 {
        let mut ata = vec![vec![0.0; 4]; 4];
        let mut atb = vec![0.0; 4];
        for (s, w0) in samples.iter().zip(ws) {
            let w = w0 * extra_w(s, c);
            if w <= 0.0 {
                continue;
            }
            let v = [s.x[0], s.x[1], s.x[2], 1.0];
            let t = target(s, c);
            for i in 0..4 {
                atb[i] += w * v[i] * t;
                for j in 0..4 {
                    ata[i][j] += w * v[i] * v[j];
                }
            }
        }
        let tr: f64 = (0..4).map(|i| ata[i][i]).sum();
        for i in 0..4 {
            ata[i][i] += 1e-7 * tr.max(1e-12);
        }
        if let Some(sol) = solve_dense(ata, atb) {
            out[c] = [sol[0], sol[1], sol[2], sol[3]];
        }
    }
    out
}
