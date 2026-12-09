//! Checks the from-the-white-paper implementations against an independent
//! implementation (colour-science 0.4.x) and against the papers' own key values.

use lumagraft_core::gamut::*;
use lumagraft_core::lab::*;
use lumagraft_core::transfer::*;
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/reference.json")).unwrap()
}
fn arr(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()
}
fn v3(v: &Value) -> [f64; 3] {
    let a = arr(v);
    [a[0], a[1], a[2]]
}

#[test]
fn curves_match_independent_implementation() {
    let fx = fixture();
    let xs = arr(&fx["x"]);
    for (id, vals) in fx["curves"].as_object().unwrap() {
        let c = Curve::from_id(id).unwrap_or_else(|| panic!("unknown curve {id}"));
        for (x, want) in xs.iter().zip(arr(vals)) {
            let got = c.encode(*x);
            assert!((got - want).abs() < 2e-6, "{id} encode({x}) = {got}, reference {want}");
        }
    }
}

#[test]
fn curves_round_trip() {
    for c in ALL_CURVES {
        let lo = if c.is_display() { 0.0 } else { -0.004 };
        // Apple Log's published curve is flat below its black offset, so it only
        // round-trips from there up.
        let lo = if *c == Curve::AppleLog { -0.004f64.max(-0.05) } else { lo };
        let hi = if c.is_display() { 1.0 } else { 30.0 };
        for i in 0..=2000 {
            let x = lo + (hi - lo) * (i as f64 / 2000.0).powi(3);
            let back = c.decode(c.encode(x));
            assert!((back - x).abs() < 1e-6 * (1.0 + x.abs()), "{} round trip {x} -> {back}", c.name());
        }
    }
}

#[test]
fn curves_are_monotonic_and_continuous() {
    for c in ALL_CURVES {
        let mut prev = c.encode(-0.004);
        for i in 1..=200000 {
            let x = -0.004 + 1.004 * i as f64 / 200000.0;
            let y = c.encode(x);
            // Fujifilm's published F-Log constants leave a 1e-4 step (0.1 of a 10-bit
            // code value) where the linear toe meets the log segment. We keep the
            // published numbers rather than "fixing" them, so allow that much.
            let slack = if matches!(c, Curve::FLog | Curve::FLog2) { 1.5e-4 } else { 1e-12 };
            assert!(y >= prev - slack, "{} not monotonic at {x}", c.name());
            // Pure power display curves have infinite slope at zero, so only the
            // camera curves are checked for jumps.
            assert!(c.is_display() || y - prev < 2e-3, "{} jumps at {x}: {prev} -> {y}", c.name());
            prev = y;
        }
    }
}

/// 18 % grey code values as stated in each manufacturer's document (10-bit).
#[test]
fn published_mid_grey_values() {
    let cv = |c: Curve| c.encode(0.18) * 1023.0;
    assert!((cv(Curve::SLog3) - 420.0).abs() < 0.01, "S-Log3 grey is CV 420");
    assert!((cv(Curve::VLog) - 433.0).abs() < 0.5, "V-Log grey is CV 433");
    assert!((cv(Curve::NLog) - 372.0).abs() < 1.0, "N-Log grey is CV 372 (approx. 36 %)");
    assert!((Curve::ArriLogC3.encode(0.18) - 0.391).abs() < 0.001, "LogC3 EI800 grey is 0.391");
    assert!((Curve::ArriLogC4.encode(0.18) - 0.2784).abs() < 0.0005, "LogC4 grey is about 0.278");
    assert!((Curve::Log3G10.encode(0.18) - 1.0 / 3.0).abs() < 0.001, "Log3G10 grey is 1/3");
    assert!((Curve::DavinciIntermediate.encode(0.18) - 0.336043).abs() < 1e-5, "DI grey is 0.336043");
    assert!((Curve::BmdFilmGen5.encode(0.18) - 0.3835616).abs() < 1e-5, "BMD Film Gen 5 grey is 0.38356");
    assert!((Curve::AcesCct.encode(0.18) - 0.4135884).abs() < 1e-6);
    // Black (0 reflectance)
    assert!((Curve::SLog3.encode(0.0) * 1023.0 - 95.0).abs() < 1e-9);
    assert!((Curve::VLog.encode(0.0) - 0.125).abs() < 1e-12);
    assert!((Curve::CanonLog2.encode(0.0) * 1023.0 - 95.0).abs() < 1e-4, "Canon Log 2 black is CV 95");
    assert!((Curve::CanonLog3.encode(0.0) * 1023.0 - 128.0).abs() < 1e-4, "Canon Log 3 black is CV 128");
    assert!((Curve::ArriLogC4.encode(0.0) - 95.0 / 1023.0).abs() < 1e-4);
}

#[test]
fn gamut_matrices_match_reference() {
    let fx = fixture();
    let all = [
        REC709, REC2020, P3_D65, ACES_AP0, ACES_AP1, S_GAMUT3, S_GAMUT3_CINE, ARRI_WIDE_GAMUT3, ARRI_WIDE_GAMUT4,
        RED_WIDE_GAMUT, CANON_CINEMA_GAMUT, V_GAMUT, BMD_WIDE_GAMUT_GEN5, DAVINCI_WIDE_GAMUT,
    ];
    for g in all {
        let entry = &fx["gamuts"][g.name];
        assert!(!entry.is_null(), "no reference for {}", g.name);
        let m = g.to_xyz();
        for (kind, tol) in [("derived", 1e-9), ("published", 2e-3)] {
            let r = entry[kind].as_array().unwrap();
            for i in 0..3 {
                let row = arr(&r[i]);
                for j in 0..3 {
                    assert!(
                        (m.0[i][j] - row[j]).abs() < tol,
                        "{} [{i}][{j}] = {} vs {kind} {}",
                        g.name,
                        m.0[i][j],
                        row[j]
                    );
                }
            }
        }
    }
}

#[test]
fn gamut_conversion_round_trips_and_preserves_white() {
    let m = rgb_to_rgb(&S_GAMUT3_CINE, &ACES_AP1);
    let w = m.mul_vec([1.0, 1.0, 1.0]);
    for c in w {
        assert!((c - 1.0).abs() < 1e-9, "white must map to white, got {w:?}");
    }
    let back = rgb_to_rgb(&ACES_AP1, &S_GAMUT3_CINE).mul(&m);
    for i in 0..3 {
        for j in 0..3 {
            let want = if i == j { 1.0 } else { 0.0 };
            assert!((back.0[i][j] - want).abs() < 1e-9);
        }
    }
}

#[test]
fn de2000_matches_reference() {
    let fx = fixture();
    let d = &fx["de2000"];
    let l1 = d["lab1"].as_array().unwrap();
    let l2 = d["lab2"].as_array().unwrap();
    let want = arr(&d["de"]);
    for i in 0..want.len() {
        let got = delta_e_2000(v3(&l1[i]), v3(&l2[i]));
        assert!((got - want[i]).abs() < 1e-6, "pair {i}: {got} vs {}", want[i]);
    }
    // Sharma et al. published pair 1: 2.0425
    assert!((delta_e_2000([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485]) - 2.0425).abs() < 1e-4);
}

#[test]
fn lab_matches_reference() {
    let fx = fixture();
    let xs = fx["xyz_to_lab"]["xyz"].as_array().unwrap();
    let ls = fx["xyz_to_lab"]["lab"].as_array().unwrap();
    for (x, l) in xs.iter().zip(ls) {
        let got = xyz_to_lab(v3(x), D65);
        let want = v3(l);
        for k in 0..3 {
            assert!((got[k] - want[k]).abs() < 1e-6, "{got:?} vs {want:?}");
        }
    }
}
