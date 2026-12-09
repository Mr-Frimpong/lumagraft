//! Camera log curves and display transfer functions, implemented from the
//! manufacturers' published formulas (see `docs/SOURCES.md`).
//!
//! Convention: `encode` takes scene-linear reflectance (0.18 = 18 % grey) and
//! returns the curve's own signal value. `code_value_domain()` says whether that
//! signal is a 10-bit code value / 1023 (as Sony, ARRI, Canon, Panasonic,
//! Fujifilm and Nikon publish them; black sits at code value 64 to 128) or a
//! full-range signal (RED, Blackmagic, DaVinci Intermediate, ACEScct). The clip
//! decoder uses this to map file levels correctly.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Curve {
    Linear,
    SLog3,
    ArriLogC3, // EI 800
    ArriLogC4,
    CanonLog2,
    CanonLog3,
    VLog,
    Log3G10,
    NLog,
    FLog,
    FLog2,
    BmdFilmGen5,
    AppleLog,
    DavinciIntermediate,
    AcesCct,
    /// Display: pure power 2.4 (BT.1886 with zero black)
    Gamma24,
    /// Display: pure power 2.2
    Gamma22,
    /// Display: IEC 61966-2-1 piecewise sRGB
    Srgb,
}

pub const ALL_CURVES: &[Curve] = &[
    Curve::Linear,
    Curve::SLog3,
    Curve::ArriLogC3,
    Curve::ArriLogC4,
    Curve::CanonLog2,
    Curve::CanonLog3,
    Curve::VLog,
    Curve::Log3G10,
    Curve::NLog,
    Curve::FLog,
    Curve::FLog2,
    Curve::BmdFilmGen5,
    Curve::AppleLog,
    Curve::DavinciIntermediate,
    Curve::AcesCct,
    Curve::Gamma24,
    Curve::Gamma22,
    Curve::Srgb,
];

// ARRI LogC3, SUP 3.x, EI 800, "Linear Scene Exposure Factor"
const LC3_CUT: f64 = 0.010591;
const LC3_A: f64 = 5.555556;
const LC3_B: f64 = 0.052272;
const LC3_C: f64 = 0.247190;
const LC3_D: f64 = 0.385537;
const LC3_E: f64 = 5.367655;
const LC3_F: f64 = 0.092809;

fn logc4_consts() -> (f64, f64, f64, f64, f64) {
    let a = (2f64.powi(18) - 16.0) / 117.45;
    let b = (1023.0 - 95.0) / 1023.0;
    let c = 95.0 / 1023.0;
    let s = (7.0 * std::f64::consts::LN_2 * 2f64.powf(7.0 - 14.0 * c / b)) / (a * b);
    let t = (2f64.powf(14.0 * (-c / b) + 6.0) - 64.0) / a;
    (a, b, c, s, t)
}

// Blackmagic Film Generation 5
const BMD_A: f64 = 0.08692876065491224;
const BMD_B: f64 = 0.005494072432257808;
const BMD_C: f64 = 0.5300133392291939;
const BMD_D: f64 = 8.283605932402494;
const BMD_E: f64 = 0.09246575342465753;
const BMD_LIN_CUT: f64 = 0.005;

// Apple Log (Apple Log Profile White Paper, 2023)
const AL_R0: f64 = -0.05641088;
const AL_RT: f64 = 0.01;
const AL_C: f64 = 47.28711236;
const AL_BETA: f64 = 0.00964052;
const AL_GAMMA: f64 = 0.08550479;
const AL_DELTA: f64 = 0.69336945;

// DaVinci Intermediate
const DI_A: f64 = 0.0075;
const DI_B: f64 = 7.0;
const DI_C: f64 = 0.07329248;
const DI_M: f64 = 10.44426855;
const DI_LIN_CUT: f64 = 0.00262409;
const DI_LOG_CUT: f64 = 0.02740668;

impl Curve {
    pub fn name(&self) -> &'static str {
        match self {
            Curve::Linear => "Linear",
            Curve::SLog3 => "Sony S-Log3",
            Curve::ArriLogC3 => "ARRI LogC3 (EI 800)",
            Curve::ArriLogC4 => "ARRI LogC4",
            Curve::CanonLog2 => "Canon Log 2",
            Curve::CanonLog3 => "Canon Log 3",
            Curve::VLog => "Panasonic V-Log",
            Curve::Log3G10 => "RED Log3G10",
            Curve::NLog => "Nikon N-Log",
            Curve::FLog => "Fujifilm F-Log",
            Curve::FLog2 => "Fujifilm F-Log2",
            Curve::BmdFilmGen5 => "Blackmagic Film Gen 5",
            Curve::AppleLog => "Apple Log",
            Curve::DavinciIntermediate => "DaVinci Intermediate",
            Curve::AcesCct => "ACEScct",
            Curve::Gamma24 => "Gamma 2.4 (Rec.709 / BT.1886)",
            Curve::Gamma22 => "Gamma 2.2",
            Curve::Srgb => "sRGB",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Curve::Linear => "linear",
            Curve::SLog3 => "slog3",
            Curve::ArriLogC3 => "logc3",
            Curve::ArriLogC4 => "logc4",
            Curve::CanonLog2 => "clog2",
            Curve::CanonLog3 => "clog3",
            Curve::VLog => "vlog",
            Curve::Log3G10 => "log3g10",
            Curve::NLog => "nlog",
            Curve::FLog => "flog",
            Curve::FLog2 => "flog2",
            Curve::BmdFilmGen5 => "bmdfilm5",
            Curve::AppleLog => "applelog",
            Curve::DavinciIntermediate => "di",
            Curve::AcesCct => "acescct",
            Curve::Gamma24 => "gamma24",
            Curve::Gamma22 => "gamma22",
            Curve::Srgb => "srgb",
        }
    }

    pub fn from_id(s: &str) -> Option<Curve> {
        ALL_CURVES.iter().copied().find(|c| c.id().eq_ignore_ascii_case(s))
    }

    /// True when the published formula outputs a 10-bit code value / 1023.
    pub fn code_value_domain(&self) -> bool {
        matches!(
            self,
            Curve::SLog3
                | Curve::ArriLogC3
                | Curve::ArriLogC4
                | Curve::CanonLog2
                | Curve::CanonLog3
                | Curve::VLog
                | Curve::NLog
                | Curve::FLog
                | Curve::FLog2
        )
    }

    pub fn is_display(&self) -> bool {
        matches!(self, Curve::Gamma24 | Curve::Gamma22 | Curve::Srgb)
    }

    /// Scene-linear -> encoded signal.
    pub fn encode(&self, x: f64) -> f64 {
        match self {
            Curve::Linear => x,
            Curve::SLog3 => {
                if x >= 0.01125 {
                    (420.0 + ((x + 0.01) / (0.18 + 0.01)).log10() * 261.5) / 1023.0
                } else {
                    (x * (171.2102946929 - 95.0) / 0.01125 + 95.0) / 1023.0
                }
            }
            Curve::ArriLogC3 => {
                if x > LC3_CUT {
                    LC3_C * (LC3_A * x + LC3_B).log10() + LC3_D
                } else {
                    LC3_E * x + LC3_F
                }
            }
            Curve::ArriLogC4 => {
                let (a, b, c, s, t) = logc4_consts();
                if x >= t {
                    ((a * x + 64.0).log2() - 6.0) / 14.0 * b + c
                } else {
                    (x - t) / s
                }
            }
            Curve::CanonLog2 => {
                let x = x / 0.9;
                if x < 0.0 {
                    -0.24136077 * (-x * 87.09937546 + 1.0).log10() + 0.092864125
                } else {
                    0.24136077 * (x * 87.09937546 + 1.0).log10() + 0.092864125
                }
            }
            Curve::CanonLog3 => {
                let x = x / 0.9;
                if x < -0.014 {
                    -0.36726845 * (-x * 14.98325 + 1.0).log10() + 0.12783901
                } else if x <= 0.014 {
                    1.9754798 * x + 0.12512219
                } else {
                    0.36726845 * (x * 14.98325 + 1.0).log10() + 0.12240537
                }
            }
            Curve::VLog => {
                if x < 0.01 {
                    5.6 * x + 0.125
                } else {
                    0.241514 * (x + 0.00873).log10() + 0.598206
                }
            }
            Curve::Log3G10 => {
                let x = x + 0.01;
                if x < 0.0 {
                    x * 15.1927
                } else {
                    0.224282 * (x * 155.975327 + 1.0).log10()
                }
            }
            Curve::NLog => {
                if x < 0.328 {
                    650.0 * (x + 0.0075).cbrt() / 1023.0
                } else {
                    (150.0 * x.ln() + 619.0) / 1023.0
                }
            }
            Curve::FLog => {
                if x >= 0.00089 {
                    0.344676 * (0.555556 * x + 0.009468).log10() + 0.790453
                } else {
                    8.735631 * x + 0.092864
                }
            }
            Curve::FLog2 => {
                if x >= 0.000889 {
                    0.245281 * (5.555556 * x + 0.064829).log10() + 0.384316
                } else {
                    8.799461 * x + 0.092864
                }
            }
            Curve::BmdFilmGen5 => {
                if x < BMD_LIN_CUT {
                    BMD_D * x + BMD_E
                } else {
                    BMD_A * (x + BMD_B).ln() + BMD_C
                }
            }
            Curve::AppleLog => {
                if x >= AL_RT {
                    AL_GAMMA * (x + AL_BETA).log2() + AL_DELTA
                } else if x >= AL_R0 {
                    AL_C * (x - AL_R0).powi(2)
                } else {
                    0.0
                }
            }
            Curve::DavinciIntermediate => {
                if x <= DI_LIN_CUT {
                    x * DI_M
                } else {
                    ((x + DI_A).log2() + DI_B) * DI_C
                }
            }
            Curve::AcesCct => {
                if x <= 0.0078125 {
                    10.5402377416545 * x + 0.0729055341958355
                } else {
                    (x.log2() + 9.72) / 17.52
                }
            }
            Curve::Gamma24 => x.max(0.0).powf(1.0 / 2.4),
            Curve::Gamma22 => x.max(0.0).powf(1.0 / 2.2),
            Curve::Srgb => {
                let x = x.max(0.0);
                if x <= 0.0031308 {
                    12.92 * x
                } else {
                    1.055 * x.powf(1.0 / 2.4) - 0.055
                }
            }
        }
    }

    /// Encoded signal -> scene-linear.
    pub fn decode(&self, y: f64) -> f64 {
        match self {
            Curve::Linear => y,
            Curve::SLog3 => {
                if y >= 171.2102946929 / 1023.0 {
                    10f64.powf((y * 1023.0 - 420.0) / 261.5) * (0.18 + 0.01) - 0.01
                } else {
                    (y * 1023.0 - 95.0) * 0.01125 / (171.2102946929 - 95.0)
                }
            }
            Curve::ArriLogC3 => {
                if y > LC3_E * LC3_CUT + LC3_F {
                    (10f64.powf((y - LC3_D) / LC3_C) - LC3_B) / LC3_A
                } else {
                    (y - LC3_F) / LC3_E
                }
            }
            Curve::ArriLogC4 => {
                let (a, b, c, s, t) = logc4_consts();
                if y >= 0.0 {
                    (2f64.powf(14.0 * (y - c) / b + 6.0) - 64.0) / a
                } else {
                    y * s + t
                }
            }
            Curve::CanonLog2 => {
                let x = if y < 0.092864125 {
                    -(10f64.powf((0.092864125 - y) / 0.24136077) - 1.0) / 87.09937546
                } else {
                    (10f64.powf((y - 0.092864125) / 0.24136077) - 1.0) / 87.09937546
                };
                x * 0.9
            }
            Curve::CanonLog3 => {
                let x = if y < 0.097465473 {
                    -(10f64.powf((0.12783901 - y) / 0.36726845) - 1.0) / 14.98325
                } else if y <= 0.15277891 {
                    (y - 0.12512219) / 1.9754798
                } else {
                    (10f64.powf((y - 0.12240537) / 0.36726845) - 1.0) / 14.98325
                };
                x * 0.9
            }
            Curve::VLog => {
                if y < 0.181 {
                    (y - 0.125) / 5.6
                } else {
                    10f64.powf((y - 0.598206) / 0.241514) - 0.00873
                }
            }
            Curve::Log3G10 => {
                let x = if y < 0.0 { y / 15.1927 } else { (10f64.powf(y / 0.224282) - 1.0) / 155.975327 };
                x - 0.01
            }
            Curve::NLog => {
                if y < 452.0 / 1023.0 {
                    (y * 1023.0 / 650.0).powi(3) - 0.0075
                } else {
                    ((y * 1023.0 - 619.0) / 150.0).exp()
                }
            }
            Curve::FLog => {
                if y >= 0.100537775223865 {
                    (10f64.powf((y - 0.790453) / 0.344676) - 0.009468) / 0.555556
                } else {
                    (y - 0.092864) / 8.735631
                }
            }
            Curve::FLog2 => {
                if y >= 0.100686685370811 {
                    (10f64.powf((y - 0.384316) / 0.245281) - 0.064829) / 5.555556
                } else {
                    (y - 0.092864) / 8.799461
                }
            }
            Curve::BmdFilmGen5 => {
                if y < BMD_D * BMD_LIN_CUT + BMD_E {
                    (y - BMD_E) / BMD_D
                } else {
                    ((y - BMD_C) / BMD_A).exp() - BMD_B
                }
            }
            Curve::AppleLog => {
                let pt = AL_C * (AL_RT - AL_R0).powi(2);
                if y >= pt {
                    2f64.powf((y - AL_DELTA) / AL_GAMMA) - AL_BETA
                } else if y >= 0.0 {
                    (y / AL_C).sqrt() + AL_R0
                } else {
                    AL_R0
                }
            }
            Curve::DavinciIntermediate => {
                if y <= DI_LOG_CUT {
                    y / DI_M
                } else {
                    2f64.powf(y / DI_C - DI_B) - DI_A
                }
            }
            Curve::AcesCct => {
                if y <= 0.155251141552511 {
                    (y - 0.0729055341958355) / 10.5402377416545
                } else {
                    2f64.powf(y * 17.52 - 9.72)
                }
            }
            Curve::Gamma24 => y.max(0.0).powf(2.4),
            Curve::Gamma22 => y.max(0.0).powf(2.2),
            Curve::Srgb => {
                let y = y.max(0.0);
                if y <= 0.04045 {
                    y / 12.92
                } else {
                    ((y + 0.055) / 1.055).powf(2.4)
                }
            }
        }
    }
}

/// 10-bit full-range value -> legal ("video") range value, both normalised by 1023.
pub fn full_to_legal(v: f64) -> f64 {
    (v * 876.0 + 64.0) / 1023.0
}

pub fn legal_to_full(v: f64) -> f64 {
    (v * 1023.0 - 64.0) / 876.0
}
