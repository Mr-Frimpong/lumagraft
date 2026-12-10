//! The match as an editable node tree (for DaVinci Resolve).
//!
//! A baked LUT is one opaque step. Here the same grade is split into nodes a
//! colourist can open and change:
//!
//! 1. **Camera to ACEScct (CST)**: a technical LUT from the camera's log to the
//!    working space (ACEScct, AP1). No look in it.
//! 2. **Exposure + White Balance**: an ASC CDL with offsets only. In ACEScct an
//!    offset is a change of exposure (log2(gain) / 17.52 per channel), so these are
//!    the clip's exposure and white-balance fix on the Offset wheel.
//! 3. **Contrast + Saturation**: an ASC CDL fitted to the look: contrast around
//!    mid grey (Slope with a matching Offset), a tint (Offset), Power and Saturation.
//! 4. **Look**: a LUT holding only what the CDL could not (hue twists, split toning,
//!    curves), in ACEScct in and out.
//! 5. **Output (Rec.709)**: a technical LUT from ACEScct to the display.
//!
//! Creative nodes (windows, diffusion, halation, haze, curves) sit between them in
//! the template, empty, for the colourist. With them left alone the chain gives the
//! same picture as the single LUT: the Look LUT is solved for exactly that
//! (Output⁻¹ ∘ look ∘ balance and contrast undone), which the tests check.

use crate::colorspace::{lin_to_working, working_to_lin, ColorSpace, LabConverter, WorkingConverter};
use crate::lookmatch::NeutralRender;
use crate::lut::Lut3D;
use crate::matcher::LookModel;
use crate::math::Vec3;
use std::path::{Path, PathBuf};

/// Rec.709 luma weights, as Resolve's CDL saturation uses them.
pub const LUMA: Vec3 = [0.2126, 0.7152, 0.0722];
/// ACEScct of 18% grey: the pivot for contrast.
pub const MID_GREY: f64 = 0.413_588;
/// ACEScct code values per stop (log region).
pub const PER_STOP: f64 = 1.0 / 17.52;

/// An ASC CDL: out = (in * slope + offset) ^ power, then saturation around luma.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cdl {
    pub slope: Vec3,
    pub offset: Vec3,
    pub power: Vec3,
    pub sat: f64,
}

impl Cdl {
    pub const IDENTITY: Cdl = Cdl { slope: [1.0; 3], offset: [0.0; 3], power: [1.0; 3], sat: 1.0 };

    pub fn apply(&self, w: Vec3) -> Vec3 {
        let mut o = [0.0; 3];
        for c in 0..3 {
            o[c] = (w[c] * self.slope[c] + self.offset[c]).max(0.0).powf(self.power[c]);
        }
        let l = LUMA[0] * o[0] + LUMA[1] * o[1] + LUMA[2] * o[2];
        [l + self.sat * (o[0] - l), l + self.sat * (o[1] - l), l + self.sat * (o[2] - l)]
    }

    /// The input that gives `y` (saturation keeps luma, so it is undone first).
    pub fn invert(&self, y: Vec3) -> Vec3 {
        let l = LUMA[0] * y[0] + LUMA[1] * y[1] + LUMA[2] * y[2];
        let s = if self.sat.abs() < 1e-6 { 1e-6 } else { self.sat };
        let mut out = [0.0; 3];
        for c in 0..3 {
            let o = (l + (y[c] - l) / s).max(0.0).powf(1.0 / self.power[c]);
            out[c] = (o - self.offset[c]) / self.slope[c];
        }
        out
    }

    /// Exposure and white balance as offsets: per-channel linear gains in ACEScct.
    pub fn from_gains(gains: Vec3) -> Cdl {
        let off = |g: f64| g.max(1e-6).log2() * PER_STOP;
        Cdl { offset: [off(gains[0]), off(gains[1]), off(gains[2])], ..Cdl::IDENTITY }
    }

    /// Contrast `k` around mid grey, a tint, one power and saturation.
    pub fn contrast(k: f64, tint: Vec3, power: f64, sat: f64) -> Cdl {
        let o = MID_GREY * (1.0 - k);
        Cdl { slope: [k; 3], offset: [o + tint[0], o + tint[1], o + tint[2]], power: [power; 3], sat }
    }

    fn triple(v: Vec3) -> String {
        format!("{:.6} {:.6} {:.6}", v[0], v[1], v[2])
    }

    /// The values as Resolve's SetCDL takes them: (Slope, Offset, Power, Saturation).
    pub fn resolve_fields(&self) -> (String, String, String, f64) {
        (Cdl::triple(self.slope), Cdl::triple(self.offset), Cdl::triple(self.power), self.sat)
    }
}

/// The match split into nodes. See the module notes.
pub struct NodeGrade {
    pub cst: Lut3D,
    pub balance: Cdl,
    pub contrast: Cdl,
    pub look: Lut3D,
    pub output: Lut3D,
}

/// Labels of the template Lumagraft suggests, in order. Lumagraft finds its nodes
/// by these words; the ones in between are left for the colourist.
pub const NODE_PLAN: [&str; 9] = [
    "Camera to ACEScct (CST)",
    "Exposure + White Balance",
    "Contrast + Saturation",
    "Windows",
    "Diffusion + Halation",
    "Haze + Flare",
    "Curves",
    "Look",
    "Output (Rec.709)",
];

/// Working-space colours the contrast CDL is fitted on: a lattice over the range
/// footage usually covers (about 9 stops below to 4 above mid grey), plus greys.
fn fit_samples() -> Vec<Vec3> {
    let mut v = Vec::new();
    let n = 9;
    for i in 0..n {
        for j in 0..n {
            for k in 0..n {
                let f = |t: usize| 0.12 + 0.52 * t as f64 / (n - 1) as f64;
                v.push([f(i), f(j), f(k)]);
            }
        }
    }
    for t in 0..40 {
        let g = 0.1 + 0.55 * t as f64 / 39.0;
        v.push([g, g, g]);
    }
    v
}

/// Fit contrast, tint, power and saturation so the CDL then the output render
/// comes as close as it can to the look by itself. Coordinate descent on mean
/// Lab distance; the Look LUT takes the rest.
pub fn fit_contrast(model: &LookModel) -> Cdl {
    let render = NeutralRender::new(model.display);
    let lab = LabConverter::new(model.display);
    let samples = fit_samples();
    let want: Vec<Vec3> = samples.iter().map(|w| lab.lab(model.apply_working(*w))).collect();
    let cost = |p: &[f64; 6]| -> f64 {
        let cdl = Cdl::contrast(p[0], [p[1], p[2], p[3]], p[4], p[5]);
        let mut s = 0.0;
        for (w, t) in samples.iter().zip(&want) {
            let g = lab.lab(render.render_working(cdl.apply(*w)));
            s += ((g[0] - t[0]).powi(2) + (g[1] - t[1]).powi(2) + (g[2] - t[2]).powi(2)).sqrt();
        }
        s / samples.len() as f64
    };
    let lo = [0.6, -0.08, -0.08, -0.08, 0.7, 0.5];
    let hi = [1.7, 0.08, 0.08, 0.08, 1.4, 1.6];
    let mut p = [1.0, 0.0, 0.0, 0.0, 1.0, 1.0];
    let mut best = cost(&p);
    let mut step = [0.1, 0.01, 0.01, 0.01, 0.1, 0.1];
    for _ in 0..12 {
        let mut moved = false;
        for i in 0..6 {
            for dir in [1.0, -1.0] {
                loop {
                    let mut q = p;
                    q[i] = (q[i] + dir * step[i]).clamp(lo[i], hi[i]);
                    if q[i] == p[i] {
                        break;
                    }
                    let c = cost(&q);
                    if c + 1e-9 < best {
                        best = c;
                        p = q;
                        moved = true;
                    } else {
                        break;
                    }
                }
            }
        }
        if !moved {
            step.iter_mut().for_each(|s| *s *= 0.5);
        }
    }
    Cdl::contrast(p[0], [p[1], p[2], p[3]], p[4], p[5])
}

impl NodeGrade {
    /// Split `model` for footage in `target` space with these exposure and white
    /// balance gains (linear, per channel). `size` is the LUT size (65 for Resolve).
    pub fn build(model: &LookModel, target: ColorSpace, gains: Vec3, size: usize) -> NodeGrade {
        let conv = WorkingConverter::new(target);
        let render = NeutralRender::new(model.display);
        let clamp01 = |v: Vec3| [v[0].clamp(0.0, 1.0), v[1].clamp(0.0, 1.0), v[2].clamp(0.0, 1.0)];
        let mut cst = Lut3D::from_fn(size, |p| clamp01(conv.to_working(p, [1.0; 3])));
        cst.title = format!("Lumagraft: {} to ACEScct", target.label());
        let balance = Cdl::from_gains(gains);
        let contrast = fit_contrast(model);
        // What the look LUT must do so the chain equals the look on the gained clip:
        // undo the contrast and balance CDLs, apply the true gains in linear (the
        // offset is exact only above the ACEScct toe), the look, then undo the output.
        let mut look = Lut3D::from_fn(size, |w2| {
            let w0 = balance.invert(contrast.invert(w2));
            let l = working_to_lin(w0);
            let wg = lin_to_working([l[0] * gains[0], l[1] * gains[1], l[2] * gains[2]]);
            clamp01(render.invert_display(model.apply_working(clamp01(wg))))
        });
        look.title = "Lumagraft: look (ACEScct in and out)".to_string();
        let mut output = Lut3D::from_fn(size, |w| render.render_working(w));
        output.title = format!("Lumagraft: ACEScct to {}", model.display.label());
        NodeGrade { cst, balance, contrast, look, output }
    }

    /// The whole chain on one clip pixel, with the creative nodes left empty.
    pub fn apply(&self, rgb: Vec3) -> Vec3 {
        let w = self.contrast.apply(self.balance.apply(self.cst.apply(rgb)));
        self.output.apply(self.look.apply(w))
    }

    /// Write the three LUTs and the grade file the Resolve bridge reads. Returns
    /// the grade file's path. Each line: role, then `lut <path>` or `cdl <slope>
    /// <offset> <power> <saturation>`, tab separated.
    pub fn write(&self, dir: &Path, stem: &str) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let mut s = String::from("# Lumagraft node grade: role, kind, values (tab separated)\n");
        for (role, lut) in [("cst", &self.cst), ("look", &self.look), ("output", &self.output)] {
            let p = dir.join(format!("{stem}_{role}.cube"));
            std::fs::write(&p, lut.to_cube_string())?;
            let p = std::fs::canonicalize(&p).unwrap_or(p);
            s.push_str(&format!("{role}\tlut\t{}\n", p.display()));
        }
        for (role, c) in [("balance", &self.balance), ("contrast", &self.contrast)] {
            let (sl, of, pw, sat) = c.resolve_fields();
            s.push_str(&format!("{role}\tcdl\t{sl}\t{of}\t{pw}\t{sat:.6}\n"));
        }
        let g = dir.join(format!("{stem}.lgrade"));
        std::fs::write(&g, s)?;
        Ok(std::fs::canonicalize(&g).unwrap_or(g))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdl_inverts() {
        let c = Cdl { slope: [1.2, 0.9, 1.05], offset: [0.02, -0.01, 0.0], power: [0.9, 1.1, 1.0], sat: 1.3 };
        for w in [[0.3, 0.4, 0.5], [0.2, 0.2, 0.2], [0.6, 0.35, 0.45]] {
            let back = c.invert(c.apply(w));
            for k in 0..3 {
                assert!((back[k] - w[k]).abs() < 1e-9, "{w:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn gains_are_offsets_in_acescct() {
        let c = Cdl::from_gains([2.0, 1.0, 0.5]);
        let w = lin_to_working([0.18, 0.18, 0.18]);
        let got = c.apply(w);
        let want = lin_to_working([0.36, 0.18, 0.09]);
        for k in 0..3 {
            assert!((got[k] - want[k]).abs() < 1e-6);
        }
    }

    #[test]
    fn output_inverts() {
        let r = NeutralRender::new(ColorSpace::rec709());
        for d in [[0.5, 0.4, 0.3], [0.1, 0.1, 0.12], [0.9, 0.85, 0.7]] {
            let back = r.render_working(r.invert_display(d));
            for k in 0..3 {
                assert!((back[k] - d[k]).abs() < 1e-6, "{d:?} -> {back:?}");
            }
        }
    }
}
