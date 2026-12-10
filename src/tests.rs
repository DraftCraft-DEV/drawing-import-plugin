// Copyright (c) 2026 DraftCraft Engineering Ventures {D.E.V.} and contributors.
// SPDX-License-Identifier: MIT OR Apache-2.0

use serde_json::Value;
use solidcore_ops as ops;

use super::*;

fn test_file(name: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("drawing-importer/tests").join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn design_of(done: &Converted) -> Value {
    serde_json::from_str(&done.design).expect("design JSON")
}

/// A DXF 2010 drawing: a 100 × 60 plate outline with a 10 mm hole, and a 3DSOLID box (SAT 400 in
/// its own groups, scrambled as AutoCAD keeps it).
fn plate_dxf(with_solid: bool) -> String {
    let mut ents = String::from(
        "0\nLWPOLYLINE\n8\n0\n90\n4\n70\n1\n10\n0\n20\n0\n10\n100\n20\n0\n10\n100\n20\n60\n10\n0\n20\n60\n\
         0\nCIRCLE\n8\n0\n10\n50\n20\n30\n40\n5\n0\nTEXT\n8\n0\n1\nPL1\n",
    );
    if with_solid {
        let b = ops::make_box([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]).expect("box");
        let step =
            solidcore_step::write::product::solidcore_bodies(&[("box", &b)], &solidcore_step::write::product::Header::default()).expect("STEP");
        let sat = String::from_utf8(acis::from_step(&step, false).expect("SAT")).expect("text");
        let scrambled: String = sat.chars().map(|c| if ('!'..='~').contains(&c) { char::from(159 - c as u8) } else { c }).collect();
        ents.push_str("0\n3DSOLID\n5\nB1\n8\n0\n70\n1\n");
        for line in scrambled.lines() {
            ents.push_str(&format!("1\n{line}\n"));
        }
    }
    format!("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{ents}0\nENDSEC\n0\nEOF\n")
}

#[test]
fn a_dxf_becomes_a_closed_sketch_and_its_solids() {
    let done = convert(plate_dxf(true).as_bytes(), "/jobs/Plate PL1.dxf").expect("convert");
    let d = design_of(&done);
    assert_eq!(d["name"], "Plate PL1");
    let f = d["features"].as_array().expect("features");
    assert_eq!(f.len(), 2, "{d}");
    assert_eq!(f[0]["type"], "sketch");
    assert_eq!(f[0]["plane"]["name"], "XY");
    let sketch = &f[0]["sketch"];
    // Four lines and a circle; the four corners are shared (origin + 4 + the circle's centre).
    assert_eq!(sketch["curves"].as_array().map(Vec::len), Some(5), "{sketch}");
    assert_eq!(sketch["points"].as_array().map(Vec::len), Some(6), "{sketch}");
    assert_eq!(f[1]["type"], "import");
    assert!(f[1]["step"].as_str().is_some_and(|s| s.contains("MANIFOLD_SOLID_BREP")));
    let report: Value = serde_json::from_str(&done.report).expect("report");
    assert_eq!(report["summary"], "5 curve(s) and 1 solid(s) from a DXF drawing");
    assert!(report["items"].as_array().expect("items").iter().any(|i| i["code"] == "drawing.left_out"), "the TEXT is counted");
}

#[test]
fn a_2d_drawing_alone_is_one_sketch() {
    let done = convert(plate_dxf(false).as_bytes(), "plate.dxf").expect("convert");
    let d = design_of(&done);
    assert_eq!(d["features"].as_array().map(Vec::len), Some(1));
    assert_eq!(d["next_id"], 2);
}

#[test]
fn a_dwg_comes_in_with_the_curves_of_its_dxf() {
    for v in ["r2000", "r2018"] {
        let dwg = convert(&test_file(&format!("mi201-{v}.dwg")), "mi201.dwg").unwrap_or_else(|e| panic!("{v}: {e}"));
        let dxf = convert(&test_file(&format!("mi201-{v}.dxf")), "mi201.dxf").unwrap_or_else(|e| panic!("{v}: {e}"));
        let curves = |c: &Converted| design_of(c)["features"][0]["sketch"]["curves"].as_array().map(Vec::len);
        assert!(curves(&dwg).is_some_and(|n| n > 0), "{v}");
        assert_eq!(curves(&dwg), curves(&dxf), "{v}");
        let report: Value = serde_json::from_str(&dwg.report).expect("report");
        assert!(report["summary"].as_str().is_some_and(|s| s.contains("DWG (AC10")), "{report}");
    }
}

/// A DWG saved for AutoCAD 2000, 2004 or 2010 keeps its solids' SAT in the entity: the box of
/// the plate drawing comes in as a solid, with the plate's curves, as from its DXF.
#[test]
fn a_dwg_before_2013_brings_its_solids() {
    let from_dxf = convert(plate_dxf(true).as_bytes(), "plate.dxf").expect("DXF");
    for (year, code) in [("2000", "AC1015"), ("2004", "AC1018"), ("2010", "AC1024")] {
        let done = convert(&test_file(&format!("plate-and-box-r{year}.dwg")), "plate.dwg").unwrap_or_else(|e| panic!("{year}: {e}"));
        let report: Value = serde_json::from_str(&done.report).expect("report");
        assert_eq!(report["summary"], format!("5 curve(s) and 1 solid(s) from a DWG ({code}) drawing"), "{year}: {report}");
        let d = design_of(&done);
        let f = d["features"].as_array().expect("features");
        assert_eq!(f.len(), 2, "{year}: {d}");
        assert_eq!(f[0]["sketch"]["curves"], design_of(&from_dxf)["features"][0]["sketch"]["curves"], "{year}");
        let step = f[1]["step"].as_str().expect("STEP");
        let (bodies, failures) = acis::step_solids(step).expect("solids");
        assert!(failures.is_empty(), "{year}: {failures:?}");
        let volume: f64 = bodies.iter().map(|b| b.volume(1e-7).unwrap_or(0.0)).sum();
        assert!((volume - 6000.0).abs() < 1e-6, "{year}: volume {volume}");
    }
}

/// A damaged DWG of each form (2000 uncompressed, 2010 compressed) is read or refused, never a
/// panic, whatever byte is damaged: the solids' reading included.
#[test]
fn a_damaged_dwg_with_solids_never_panics() {
    for year in ["2000", "2010"] {
        let good = test_file(&format!("plate-and-box-r{year}.dwg"));
        let step = (good.len() / 97).max(1);
        for at in (0..good.len()).step_by(step) {
            let mut bad = good.clone();
            bad[at] ^= 0x5a;
            let _ = convert(&bad, "plate.dwg");
            let _ = convert(&good[..at], "plate.dwg");
        }
    }
}

/// A solid inside a block is not placed by its references yet: it is counted, not dropped
/// silently.
#[test]
fn a_solid_in_a_block_is_counted_as_left_out() {
    let text = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n0\n20\n0\n0\n3DSOLID\n5\nA1\n1\nx\n0\nLINE\n10\n0\n20\n0\n11\n1\n21\n0\n0\nENDBLK\n0\nENDSEC\n\
                0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\nB\n10\n0\n20\n0\n0\nENDSEC\n0\nEOF\n";
    let done = convert(text.as_bytes(), "x.dxf").expect("convert");
    let report: Value = serde_json::from_str(&done.report).expect("report");
    assert_eq!(report["details"]["left_out"]["3DSOLID in a block"], 1, "{report}");
}

/// A drawing in inches: its solids are in inches, as its 2D is, and both come in at their size
/// in millimetres. The box is 10 × 20 × 30 drawing units.
#[test]
fn solids_follow_the_drawings_unit() {
    for (insunits, mm) in [("4", 1.0), ("1", 25.4), ("5", 10.0)] {
        let text = plate_dxf(true).replace("$INSUNITS\n70\n4\n", &format!("$INSUNITS\n70\n{insunits}\n"));
        let done = convert(text.as_bytes(), "plate.dxf").expect("convert");
        let d = design_of(&done);
        let step = d["features"][1]["step"].as_str().expect("STEP");
        let (bodies, failures) = acis::step_solids(step).expect("solids");
        assert!(failures.is_empty(), "{insunits}: {failures:?}");
        let volume: f64 = bodies.iter().map(|b| b.volume(1e-7).unwrap_or(0.0)).sum();
        let want = 6000.0 * mm * mm * mm;
        assert!((volume - want).abs() <= 1e-6 * want, "{insunits}: volume {volume}, want {want}");
        // The plate's 100-unit edge is as long in the sketch.
        let points = d["features"][0]["sketch"]["points"].as_array().expect("points");
        assert!(points.iter().any(|p| (p["pos"][0].as_f64().unwrap_or(0.0) - 100.0 * mm).abs() < 1e-9), "{insunits}");
    }
}

/// A binary DXF (here the plate drawing, written as binary by DraftCraft's DXF writer) comes in
/// as its ASCII DXF does, solids included, whatever its file is named.
#[test]
fn a_binary_dxf_comes_in_as_its_ascii_dxf() {
    let ascii = plate_dxf(true);
    let binary = plate_binary_dxf();
    assert!(binary.starts_with(b"AutoCAD Binary DXF"));
    let want = design_of(&convert(ascii.as_bytes(), "plate.dxf").expect("ASCII"));
    for name in ["plate.dxf", "plate.dwg"] {
        let done = convert(&binary, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let report: Value = serde_json::from_str(&done.report).expect("report");
        assert_eq!(report["summary"], "5 curve(s) and 1 solid(s) from a binary DXF drawing", "{name}");
        let got = design_of(&done);
        assert_eq!(got["features"][0]["sketch"], want["features"][0]["sketch"], "{name}");
        assert_eq!(got["features"][1]["step"], want["features"][1]["step"], "{name}");
    }
    // Damaged or cut short, it is refused or read, never a panic.
    for at in (0..binary.len()).step_by(7) {
        let _ = convert(&binary[..at], "plate.dxf");
        let mut bad = binary.clone();
        bad[at] ^= 0xa5;
        let _ = convert(&bad, "plate.dxf");
    }
}

#[test]
fn not_a_drawing_is_refused_with_the_reason() {
    assert!(convert(b"hello", "x.dxf").unwrap_err().contains("not a DWG or DXF"));
    assert!(convert(b"AutoCAD Binary DXF\r\n\x1a\0", "x.dxf").unwrap_err().contains("binary DXF"));
    assert!(convert(b"AutoCAD Binary DXF\r\n\x1a\0\x00\x00garbage", "x.dxf").is_err());
    let empty = "0\nSECTION\n2\nENTITIES\n0\nTEXT\n1\nhi\n0\nENDSEC\n0\nEOF\n";
    assert!(convert(empty.as_bytes(), "x.dxf").unwrap_err().contains("no 2D geometry"));
}

#[test]
fn hostile_input_is_an_error_not_a_panic() {
    for b in [&b""[..], b"AC1032", b"AC1015\0\0\0\0\0\0\0\0\0\0\0\0", b"0\nSECTION\n2\nENTITIES\n0\nARC\n40\nNaN\n0\nENDSEC\n"] {
        let _ = convert(b, "x.dwg");
    }
}

/// Writes the package's own test case files (`drawing-importer/tests`): run with `--ignored` after
/// changing the drawing they are made from.
#[test]
#[ignore]
fn write_case_files() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("drawing-importer/tests");
    std::fs::write(dir.join("plate-and-box.dxf"), plate_dxf(true)).expect("write");
    std::fs::write(dir.join("plate-and-box-binary.dxf"), plate_binary_dxf()).expect("write");
}

/// The plate drawing as binary DXF, written by DraftCraft's DXF writer.
fn plate_binary_dxf() -> Vec<u8> {
    draftcraft_dxf::write_binary(&draftcraft_dxf::parse_ascii(&plate_dxf(true)).expect("parse"), true)
}

#[test]
fn the_case_file_is_what_the_tests_make() {
    assert_eq!(String::from_utf8_lossy(&test_file("plate-and-box.dxf")), plate_dxf(true), "run `cargo test -- --ignored write_case_files`");
    assert!(test_file("plate-and-box-binary.dxf") == plate_binary_dxf(), "run `cargo test -- --ignored write_case_files`");
}
