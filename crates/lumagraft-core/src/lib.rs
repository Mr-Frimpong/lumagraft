//! Lumagraft core: colour science, grade estimation and export.
//! Everything here runs offline; there are no network calls anywhere in the crate.

pub mod baseline;
pub mod colorspace;
pub mod fit;
pub mod gamut;
pub mod lab;
pub mod lut;
pub mod matcher;
pub mod math;
pub mod synth;
pub mod transfer;
