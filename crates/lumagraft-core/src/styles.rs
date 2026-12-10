//! Built-in starting looks, for when there is no reference picture.
//!
//! Lumagraft's own looks, defined here from scratch as plain parameters (tone,
//! saturation, split toning, hue shift). Each becomes an ordinary `LookModel` by
//! the same exact (paired) fit used for a reference clip, so everything else
//! works the same: the exposure fix, look strength, every editor's export and the
//! Resolve node tree.

use crate::colorspace::{ColorSpace, SignalRange, WorkingConverter};
use crate::transfer::Curve;
use crate::fit::FitOptions;
use crate::gamut::{rgb_to_rgb, ACES_AP1, REC709};
use crate::matcher::{fit_paired_opts, LookModel};
use crate::math::{Mat3, Vec3};
use crate::synth::{scene_ap1, scene_image, Scene};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub id: &'static str,
    pub name: &'static str,
    pub blurb: &'static str,
    /// Contrast around mid grey (1 = a plain rendering).
    contrast: f64,
    /// Display level of mid grey before the shoulder.
    pivot: f64,
    saturation: f64,
    /// Black level lift (faded blacks).
    lift: f64,
    /// Multipliers in the shadows and the highlights.
    shadows: Vec3,
    highlights: Vec3,
    /// Hue rotation of saturated colours, radians.
    hue: f64,
    /// Extra saturation change of greens and cyans (foliage), 1 = none.
    greens: f64,
}

pub const STYLES: [Style; 8] = [
    Style { id: "clean", name: "Clean Creator", blurb: "Natural skin, gentle contrast, a touch of warmth.", contrast: 1.18, pivot: 0.20, saturation: 1.04, lift: 0.0, shadows: [0.99, 1.0, 1.02], highlights: [1.03, 1.0, 0.97], hue: 0.0, greens: 0.88 },
    Style { id: "warm-print", name: "Warm Print", blurb: "Dense, warm film-print feel with soft highlights.", contrast: 1.30, pivot: 0.19, saturation: 0.95, lift: 0.012, shadows: [0.94, 1.0, 1.05], highlights: [1.07, 1.0, 0.88], hue: -0.04, greens: 0.82 },
    Style { id: "teal-amber", name: "Teal & Amber", blurb: "Cool shadows, warm skin and highlights.", contrast: 1.28, pivot: 0.19, saturation: 0.95, lift: 0.0, shadows: [0.86, 1.02, 1.13], highlights: [1.09, 1.0, 0.86], hue: -0.06, greens: 0.80 },
    Style { id: "soft-muted", name: "Soft Muted", blurb: "Low contrast, lifted blacks, quiet colour.", contrast: 1.04, pivot: 0.21, saturation: 0.78, lift: 0.04, shadows: [0.97, 1.02, 1.0], highlights: [1.04, 1.01, 0.95], hue: 0.03, greens: 0.85 },
    Style { id: "golden-hour", name: "Golden Hour", blurb: "Warm all over, rich oranges, sunlit.", contrast: 1.20, pivot: 0.21, saturation: 1.08, lift: 0.0, shadows: [1.03, 1.0, 0.94], highlights: [1.10, 1.02, 0.84], hue: 0.0, greens: 0.92 },
    Style { id: "moody-cool", name: "Moody Cool", blurb: "Darker, cooler, restrained colour.", contrast: 1.36, pivot: 0.16, saturation: 0.82, lift: 0.0, shadows: [0.90, 1.0, 1.10], highlights: [0.98, 1.0, 1.03], hue: 0.0, greens: 0.80 },
    Style { id: "vivid-slide", name: "Vivid Slide", blurb: "Punchy contrast and saturated, clean colour.", contrast: 1.40, pivot: 0.20, saturation: 1.20, lift: 0.0, shadows: [0.96, 1.0, 1.04], highlights: [1.04, 1.02, 0.94], hue: 0.04, greens: 1.0 },
    Style { id: "mono", name: "Black & White", blurb: "Rich black and white with deep shadows.", contrast: 1.38, pivot: 0.20, saturation: 0.0, lift: 0.0, shadows: [1.0, 1.0, 1.0], highlights: [1.0, 1.0, 1.0], hue: 0.0, greens: 1.0 },
];

pub fn style(id: &str) -> Option<Style> {
    STYLES.iter().copied().find(|s| s.id == id)
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Style {
    /// Scene-linear AP1 -> Rec.709 gamma 2.4 display signal.
    pub fn apply(&self, lin_ap1: Vec3) -> Vec3 {
        let lum = |c: Vec3| 0.2722 * c[0] + 0.6741 * c[1] + 0.0537 * c[2];
        let mut c = [lin_ap1[0].max(0.0), lin_ap1[1].max(0.0), lin_ap1[2].max(0.0)];
        let y = lum(c).max(1e-9);
        // Saturation, eased off in the highlights so bright colours do not clip.
        let s = self.saturation * (1.0 - 0.3 * smoothstep(0.6, 6.0, y));
        for k in 0..3 {
            c[k] = (y + (c[k] - y) * s).max(0.0);
        }
        // Greens and cyans on their own (foliage is the usual distraction).
        if self.greens != 1.0 {
            let y2 = lum(c);
            let green = ((c[1] - c[0].max(c[2])) / y2.max(1e-6)).clamp(0.0, 1.0);
            let k = 1.0 + (self.greens - 1.0) * smoothstep(0.0, 0.4, green);
            for ch in 0..3 {
                c[ch] = (y2 + (c[ch] - y2) * k).max(0.0);
            }
        }
        let shadow = 1.0 - smoothstep(0.02, 0.25, y);
        let high = smoothstep(0.18, 1.2, y);
        for k in 0..3 {
            c[k] *= 1.0 + (self.shadows[k] - 1.0) * shadow + (self.highlights[k] - 1.0) * high;
        }
        if self.hue != 0.0 {
            let y2 = lum(c);
            let (u, v) = (c[0] - y2, c[2] - y2);
            let chroma = (u * u + v * v).sqrt() / y2.max(1e-6);
            let ang = self.hue * smoothstep(0.0, 0.8, chroma);
            let (sn, cs) = ang.sin_cos();
            let (u2, v2) = (u * cs - v * sn, u * sn + v * cs);
            let (r, b) = (y2 + u2, y2 + v2);
            let g = (y2 - 0.2722 * r - 0.0537 * b) / 0.6741;
            c = [r.max(0.0), g.max(0.0), b.max(0.0)];
        }
        let tone = |x: f64| {
            let v = self.pivot * (x.max(0.0) / 0.18).powf(self.contrast);
            let v = v / (1.0 + v.powf(1.6)).powf(1.0 / 1.6);
            self.lift + (1.0 - self.lift) * v
        };
        let to709: Mat3 = rgb_to_rgb(&ACES_AP1, &REC709);
        let d = to709.mul_vec([tone(c[0]), tone(c[1]), tone(c[2])]);
        let soft = |v: f64| {
            let v = v.max(0.0);
            if v < 0.8 {
                v
            } else {
                0.8 + 0.2 * (1.0 - (-(v - 0.8) / 0.2).exp())
            }
        };
        [Curve::Gamma24.encode(soft(d[0]).min(1.0)), Curve::Gamma24.encode(soft(d[1]).min(1.0)), Curve::Gamma24.encode(soft(d[2]).min(1.0))]
    }

    /// Pixels to match from, as if this were a reference clip with its ungraded
    /// version: (ungraded camera signal, its space, graded display signal).
    pub fn reference_pair(&self) -> (Vec<Vec3>, ColorSpace, Vec<Vec3>) {
        let space = ColorSpace { curve: Curve::AcesCct, gamut: ACES_AP1, range: SignalRange::Full };
        let conv = WorkingConverter::new(space);
        let mut lin = scene_ap1(Scene::General, 60_000, 0x5747);
        lin.extend(scene_ap1(Scene::WarmInterior, 20_000, 0x5748));
        lin.extend(scene_ap1(Scene::DayExterior, 20_000, 0x5749));
        let src: Vec<Vec3> = lin.iter().map(|l| conv.from_linear_ap1(*l)).collect();
        let graded: Vec<Vec3> = lin.iter().map(|l| self.apply(*l)).collect();
        (src, space, graded)
    }

    /// The look as a model, fitted like a reference with its ungraded clip.
    pub fn model(&self, display: ColorSpace, size: usize) -> LookModel {
        let (src, space, graded) = self.reference_pair();
        fit_paired_opts(&src, space, &graded, display, &FitOptions { size, ..FitOptions::default() }, true).0
    }

    /// A small preview of the look on a built-in test picture (display signal).
    pub fn swatch(&self, w: usize, h: usize) -> Vec<Vec3> {
        scene_image(Scene::General, w, h, 11).iter().map(|l| self.apply(*l)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matcher::compare_display;

    #[test]
    fn every_style_is_reproduced_exactly() {
        let display = ColorSpace::rec709();
        let tspace = ColorSpace::from_preset("slog3-sgamut3cine", SignalRange::Legal).unwrap();
        let tconv = WorkingConverter::new(tspace);
        let lin = scene_ap1(Scene::General, 20_000, 77);
        let tgt: Vec<Vec3> = lin.iter().map(|l| tconv.from_linear_ap1(*l)).collect();
        for s in STYLES {
            let m = s.model(display, 33);
            let got: Vec<Vec3> = tgt.iter().map(|p| m.apply_clip(&tconv, *p, [1.0; 3])).collect();
            let want: Vec<Vec3> = lin.iter().map(|l| s.apply(*l)).collect();
            let st = compare_display(&got, &want, display);
            assert!(st.mean < 1.0 && st.p99 < 2.0, "{}: mean {:.2} p99 {:.2}", s.name, st.mean, st.p99);
        }
    }
}
