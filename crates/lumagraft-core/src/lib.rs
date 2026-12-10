//! Lumagraft core: colour science, grade estimation and export.
//! Everything here runs offline; there are no network calls anywhere in the crate.

pub mod accuracy;
pub mod baseline;
pub mod colorspace;
pub mod editors;
pub mod export;
pub mod fit;
pub mod gamut;
pub mod lab;
pub mod lookmatch;
pub mod lut;
pub mod matcher;
pub mod media;
pub mod math;
pub mod nodes;
pub mod normalize;
pub mod session;
pub mod shotmatch;
pub mod styles;
pub mod synth;
pub mod transfer;
