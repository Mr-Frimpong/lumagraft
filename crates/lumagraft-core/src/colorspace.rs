//! A clip's colour encoding: transfer curve + gamut + signal range, and the
//! conversions between it and Lumagraft's scene-referred working space.
//!
//! Working space: ACES AP1 primaries, ACEScct encoding. The look is always
//! estimated and stored here, separate from any camera's own conversion, so the
//! same look can be re-targeted to a different camera without re-fitting.

use crate::gamut::{self, Gamut};
use crate::math::{Mat3, Vec3};
use crate::transfer::{full_to_legal, legal_to_full, Curve};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalRange {
    /// Decoded RGB value equals code value / 1023.
    Full,
    /// Decoded RGB was expanded from video levels: value = (code - 64) / 876.
    Legal,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorSpace {
    pub curve: Curve,
    pub gamut: Gamut,
    pub range: SignalRange,
}

pub const WORKING_GAMUT: Gamut = gamut::ACES_AP1;
pub const WORKING_CURVE: Curve = Curve::AcesCct;

/// A named camera/display preset shown in the UI and accepted by the CLI.
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub maker: &'static str,
    pub curve: Curve,
    pub gamut: Gamut,
}

pub const PRESETS: &[Preset] = &[
    Preset { id: "slog3-sgamut3cine", label: "S-Log3 / S-Gamut3.Cine", maker: "Sony", curve: Curve::SLog3, gamut: gamut::S_GAMUT3_CINE },
    Preset { id: "slog3-sgamut3", label: "S-Log3 / S-Gamut3", maker: "Sony", curve: Curve::SLog3, gamut: gamut::S_GAMUT3 },
    Preset { id: "clog2-cinema", label: "Canon Log 2 / Cinema Gamut", maker: "Canon", curve: Curve::CanonLog2, gamut: gamut::CANON_CINEMA_GAMUT },
    Preset { id: "clog3-cinema", label: "Canon Log 3 / Cinema Gamut", maker: "Canon", curve: Curve::CanonLog3, gamut: gamut::CANON_CINEMA_GAMUT },
    Preset { id: "clog3-rec2020", label: "Canon Log 3 / BT.2020", maker: "Canon", curve: Curve::CanonLog3, gamut: gamut::REC2020 },
    Preset { id: "nlog", label: "N-Log / BT.2020", maker: "Nikon", curve: Curve::NLog, gamut: gamut::REC2020 },
    Preset { id: "vlog-vgamut", label: "V-Log / V-Gamut", maker: "Panasonic", curve: Curve::VLog, gamut: gamut::V_GAMUT },
    Preset { id: "logc3-awg3", label: "LogC3 (EI 800) / ARRI Wide Gamut 3", maker: "ARRI", curve: Curve::ArriLogC3, gamut: gamut::ARRI_WIDE_GAMUT3 },
    Preset { id: "logc4-awg4", label: "LogC4 / ARRI Wide Gamut 4", maker: "ARRI", curve: Curve::ArriLogC4, gamut: gamut::ARRI_WIDE_GAMUT4 },
    Preset { id: "log3g10-rwg", label: "Log3G10 / REDWideGamutRGB", maker: "RED", curve: Curve::Log3G10, gamut: gamut::RED_WIDE_GAMUT },
    Preset { id: "bmdfilm5-wg", label: "Blackmagic Film Gen 5 / Wide Gamut", maker: "Blackmagic", curve: Curve::BmdFilmGen5, gamut: gamut::BMD_WIDE_GAMUT_GEN5 },
    Preset { id: "flog-fgamut", label: "F-Log / F-Gamut", maker: "Fujifilm", curve: Curve::FLog, gamut: gamut::REC2020 },
    Preset { id: "flog2-fgamut", label: "F-Log2 / F-Gamut", maker: "Fujifilm", curve: Curve::FLog2, gamut: gamut::REC2020 },
    Preset { id: "applelog", label: "Apple Log / BT.2020", maker: "Apple", curve: Curve::AppleLog, gamut: gamut::REC2020 },
    Preset { id: "di-dwg", label: "DaVinci Intermediate / Wide Gamut", maker: "DaVinci", curve: Curve::DavinciIntermediate, gamut: gamut::DAVINCI_WIDE_GAMUT },
    Preset { id: "acescct", label: "ACEScct / AP1", maker: "ACES", curve: Curve::AcesCct, gamut: gamut::ACES_AP1 },
    Preset { id: "rec709", label: "Rec.709 / Gamma 2.4", maker: "Display", curve: Curve::Gamma24, gamut: gamut::REC709 },
    Preset { id: "rec709-g22", label: "Rec.709 / Gamma 2.2", maker: "Display", curve: Curve::Gamma22, gamut: gamut::REC709 },
    Preset { id: "srgb", label: "sRGB", maker: "Display", curve: Curve::Srgb, gamut: gamut::REC709 },
    Preset { id: "p3d65", label: "P3-D65 / Gamma 2.4", maker: "Display", curve: Curve::Gamma24, gamut: gamut::P3_D65 },
];

pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id.eq_ignore_ascii_case(id))
}

impl ColorSpace {
    pub fn new(curve: Curve, gamut: Gamut, range: SignalRange) -> Self {
        ColorSpace { curve, gamut, range }
    }

    pub fn from_preset(id: &str, range: SignalRange) -> Option<Self> {
        preset(id).map(|p| ColorSpace { curve: p.curve, gamut: p.gamut, range })
    }

    pub fn rec709() -> Self {
        ColorSpace { curve: Curve::Gamma24, gamut: gamut::REC709, range: SignalRange::Full }
    }

    pub fn label(&self) -> String {
        format!("{} / {}", self.curve.name(), self.gamut.name)
    }

    #[inline]
    fn signal_to_curve(&self, v: f64) -> f64 {
        if self.curve.code_value_domain() && self.range == SignalRange::Legal {
            full_to_legal(v)
        } else {
            v
        }
    }

    #[inline]
    fn curve_to_signal(&self, v: f64) -> f64 {
        if self.curve.code_value_domain() && self.range == SignalRange::Legal {
            legal_to_full(v)
        } else {
            v
        }
    }

    /// Decoded RGB signal -> linear RGB in this space's own gamut.
    pub fn to_linear(&self, rgb: Vec3) -> Vec3 {
        [
            self.curve.decode(self.signal_to_curve(rgb[0])),
            self.curve.decode(self.signal_to_curve(rgb[1])),
            self.curve.decode(self.signal_to_curve(rgb[2])),
        ]
    }

    pub fn from_linear(&self, lin: Vec3) -> Vec3 {
        [
            self.curve_to_signal(self.curve.encode(lin[0])),
            self.curve_to_signal(self.curve.encode(lin[1])),
            self.curve_to_signal(self.curve.encode(lin[2])),
        ]
    }
}

/// Precomputed converter between a clip space and the working space.
#[derive(Clone, Debug)]
pub struct WorkingConverter {
    pub space: ColorSpace,
    to_ap1: Mat3,
    from_ap1: Mat3,
}

impl WorkingConverter {
    pub fn new(space: ColorSpace) -> Self {
        WorkingConverter {
            space,
            to_ap1: gamut::rgb_to_rgb(&space.gamut, &WORKING_GAMUT),
            from_ap1: gamut::rgb_to_rgb(&WORKING_GAMUT, &space.gamut),
        }
    }

    /// Clip signal -> scene-linear AP1.
    pub fn to_linear_ap1(&self, rgb: Vec3) -> Vec3 {
        self.to_ap1.mul_vec(self.space.to_linear(rgb))
    }

    pub fn from_linear_ap1(&self, lin: Vec3) -> Vec3 {
        self.space.from_linear(self.from_ap1.mul_vec(lin))
    }

    /// Clip signal -> working (ACEScct AP1), with optional per-channel linear gains.
    pub fn to_working(&self, rgb: Vec3, gains: Vec3) -> Vec3 {
        let l = self.to_linear_ap1(rgb);
        lin_to_working([l[0] * gains[0], l[1] * gains[1], l[2] * gains[2]])
    }
}

pub fn lin_to_working(l: Vec3) -> Vec3 {
    [WORKING_CURVE.encode(l[0]), WORKING_CURVE.encode(l[1]), WORKING_CURVE.encode(l[2])]
}

pub fn working_to_lin(w: Vec3) -> Vec3 {
    [WORKING_CURVE.decode(w[0]), WORKING_CURVE.decode(w[1]), WORKING_CURVE.decode(w[2])]
}

/// Display-encoded RGB -> CIE Lab (D65), for measuring colour differences.
pub fn display_to_lab(space: &ColorSpace, rgb: Vec3) -> Vec3 {
    let lin = space.to_linear([rgb[0].clamp(0.0, 1.0), rgb[1].clamp(0.0, 1.0), rgb[2].clamp(0.0, 1.0)]);
    let xyz = space.gamut.to_xyz().mul_vec(lin);
    crate::lab::xyz_to_lab(xyz, space.gamut.white)
}

/// Faster variant when converting many pixels of the same display space.
pub struct LabConverter {
    space: ColorSpace,
    m: Mat3,
}

impl LabConverter {
    pub fn new(space: ColorSpace) -> Self {
        LabConverter { space, m: space.gamut.to_xyz() }
    }
    pub fn lab(&self, rgb: Vec3) -> Vec3 {
        let lin = self.space.to_linear([rgb[0].clamp(0.0, 1.0), rgb[1].clamp(0.0, 1.0), rgb[2].clamp(0.0, 1.0)]);
        crate::lab::xyz_to_lab(self.m.mul_vec(lin), self.space.gamut.white)
    }
}
