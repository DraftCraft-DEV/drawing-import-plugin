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

/// The estimate follows SolidCraft's rules on a small design worked by hand.
#[test]
fn the_host_read_estimate_follows_solidcrafts_rules() {
    // Root 32; object: "a" 640 + 1, "bb" 96 + 2; "xyz" 3; [1, 2] grows to 4 slots: 128.
    let v: Value = serde_json::from_str(r#"{"a": "xyz", "bb": [1, 2]}"#).expect("json");
    assert_eq!(host_read_estimate(&v), 32 + 641 + 3 + 98 + 128);
    let five: Value = serde_json::from_str("[1, 2, 3, 4, 5]").expect("json");
    assert_eq!(host_read_estimate(&five), 32 + 8 * 32);
}

/// A drawing too large for SolidCraft to open from a plugin is refused with its size and what
/// to do, not written as a design the host then can't read. A synthetic plate pattern: 200,000
/// separate short lines.
#[test]
fn a_drawing_too_large_for_the_host_is_refused_clearly() {
    let mut ents = String::with_capacity(200_000 * 60);
    for i in 0..200_000u32 {
        let (x, y) = (f64::from(i % 1000) * 3.0, f64::from(i / 1000) * 3.0);
        ents.push_str(&format!("0\nLINE\n10\n{x}\n20\n{y}\n11\n{}\n21\n{y}\n", x + 1.0));
    }
    let text = format!("0\nSECTION\n2\nENTITIES\n{ents}0\nENDSEC\n0\nEOF\n");
    let err = convert(text.as_bytes(), "big.dxf").expect_err("refused");
    assert!(err.contains("200000 curves") && err.contains("more than SolidCraft can open"), "{err}");
    // A tenth of it opens.
    let small: String = ents.split("0\nLINE\n").take(20_001).collect::<Vec<_>>().join("0\nLINE\n");
    let done = convert(format!("0\nSECTION\n2\nENTITIES\n{small}0\nENDSEC\n0\nEOF\n").as_bytes(), "part.dxf").expect("opens");
    assert!(design_of(&done)["features"][0]["sketch"]["curves"].as_array().is_some_and(|c| c.len() == 20_000));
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

// An R12 DWG built here, field by field as the format lays it out: adapted from DraftCraft's own
// test drawing for its R11/R12 reader (DraftCraft-DEV/DraftCraft, `DWG` branch,
// crates/io/src/dwg_r12_tests.rs, MIT OR Apache-2.0, by the same authors).

/// One record with its CRC: the bytes given, then the CRC-16 of them.
fn r12_sealed(mut rec: Vec<u8>) -> Vec<u8> {
    let crc = draftcraft_dwg::crc::crc16(0xC0C1, &rec);
    rec.extend(crc.to_le_bytes());
    rec
}

/// An entity record: type, flags, length, layer, optional-field word, fields, CRC.
fn r12_ent(kind: u8, flags: u8, layer: u16, opts: u16, fields: &[u8]) -> Vec<u8> {
    let len = u16::try_from(8 + fields.len() + 2).unwrap();
    let mut r = vec![kind, flags];
    r.extend(len.to_le_bytes());
    r.extend(layer.to_le_bytes());
    r.extend(opts.to_le_bytes());
    r.extend(fields);
    r12_sealed(r)
}

/// A table record of `size` bytes: flags, the name in 32 bytes, a word, the fields, CRC.
fn r12_table(size: usize, name: &str, fields: &[u8]) -> Vec<u8> {
    let mut r = vec![0u8];
    let mut n = name.as_bytes().to_vec();
    n.resize(32, 0);
    r.extend(n);
    r.extend([0xFF, 0xFF]);
    r.extend(fields);
    r.resize(size - 2, 0);
    r12_sealed(r)
}

fn r12_f(v: f64) -> [u8; 8] {
    v.to_le_bytes()
}

fn r12_cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn r12_text(s: &[u8]) -> Vec<u8> {
    let mut v = u16::try_from(s.len()).unwrap().to_le_bytes().to_vec();
    v.extend(s);
    v
}

/// A drawing: two layers, a block BOLT (a circle in colour BYBLOCK, base 1,2) and, in model
/// space, a line with a handle, an arc, a text, an insert of BOLT turned 90°, a closed polyline
/// with a bulge, a 3DFACE (not read) and a record whose CRC is wrong.
fn r12_drawing() -> Vec<u8> {
    let ltype = r12_table(191, "CONTINUOUS", &r12_cat(&[&[0u8; 48], &[b'A', 0], &r12_f(0.0)]));
    let layer0 = r12_table(41, "0", &r12_cat(&[&7i16.to_le_bytes(), &0i16.to_le_bytes()]));
    let parts = r12_table(41, "PARTS", &r12_cat(&[&1i16.to_le_bytes(), &0i16.to_le_bytes()]));
    let style = r12_table(198, "STANDARD", &r12_cat(&[&r12_f(0.0), &r12_f(1.0), &r12_f(0.0), &[0], &r12_f(0.2), b"txt"]));

    // The block section: BOLT.
    let blocks = r12_cat(&[
        &r12_ent(12, 0x20, 0, 0, &r12_cat(&[&[1, 0x40], &r12_f(1.0), &r12_f(2.0)])),
        &r12_ent(3, 0x01, 0, 0, &r12_cat(&[&[0], &r12_f(0.0), &r12_f(0.0), &r12_f(0.5)])),
        &r12_ent(13, 0, 0, 0, &[]),
    ]);
    let block = r12_table(45, "BOLT", &0x4000_0000u32.to_le_bytes());

    let entities = r12_cat(&[
        &r12_ent(1, 0x24, 1, 0, &r12_cat(&[&[1, 0x2A], &r12_f(0.0), &r12_f(0.0), &r12_f(10.0), &r12_f(0.0)])),
        &r12_ent(8, 0, 0, 0, &r12_cat(&[&r12_f(5.0), &r12_f(5.0), &r12_f(2.0), &r12_f(0.0), &r12_f(std::f64::consts::FRAC_PI_2)])),
        // Width factor, centred on an alignment point.
        &r12_ent(
            7,
            0,
            0,
            0x62,
            &r12_cat(&[&r12_f(1.0), &r12_f(1.0), &r12_f(0.25), &r12_text(b"\xD810"), &r12_f(0.8), &[1], &r12_f(3.0), &r12_f(1.0)]),
        ),
        &r12_ent(14, 0, 0, 0x04, &r12_cat(&[&0u16.to_le_bytes(), &r12_f(20.0), &r12_f(0.0), &r12_f(std::f64::consts::FRAC_PI_2)])),
        &r12_ent(19, 0x80, 0, 0x01, &[1]),
        &r12_ent(20, 0, 0, 0x04, &r12_cat(&[&r12_f(0.0), &r12_f(0.0), &r12_f(1.0)])),
        &r12_ent(20, 0, 0, 0, &r12_cat(&[&r12_f(4.0), &r12_f(0.0)])),
        &r12_ent(20, 0, 0, 0, &r12_cat(&[&r12_f(4.0), &r12_f(3.0)])),
        &r12_ent(17, 0, 0, 0, &0u32.to_le_bytes()),
        &r12_ent(22, 0, 0, 0, &[0; 64]),
        &{
            let mut bad = r12_ent(1, 0x04, 0, 0, &r12_cat(&[&r12_f(0.0), &r12_f(0.0), &r12_f(1.0), &r12_f(1.0)]));
            if let Some(b) = bad.last_mut() {
                *b ^= 0xFF;
            }
            bad
        },
    ]);

    let mut file = b"AC1009".to_vec();
    file.resize(0x600, 0);
    let at = |file: &Vec<u8>| u32::try_from(file.len()).unwrap();
    let put = |file: &mut Vec<u8>, off: usize, v: &[u8]| file[off..off + v.len()].copy_from_slice(v);
    let table = |file: &mut Vec<u8>, desc: usize, size: u16, recs: &[&Vec<u8>]| {
        let from = at(file);
        for r in recs {
            file.extend(r.iter());
        }
        let mut d = size.to_le_bytes().to_vec();
        d.extend(u16::try_from(recs.len()).unwrap().to_le_bytes());
        d.extend([0, 0]);
        d.extend(from.to_le_bytes());
        put(file, desc, &d);
    };
    table(&mut file, 0x4A, 191, &[&ltype]);
    table(&mut file, 0x36, 41, &[&layer0, &parts]);
    table(&mut file, 0x40, 198, &[&style]);
    table(&mut file, 0x2C, 45, &[&block]);
    let start = at(&file);
    file.extend(&entities);
    let end = at(&file);
    let blocks_at = at(&file);
    file.extend(&blocks);
    let size = u32::try_from(blocks.len()).unwrap() | 0x4000_0000;
    let mut put = |off: usize, v: u32| file[off..off + 4].copy_from_slice(&v.to_le_bytes());
    put(0x14, start);
    put(0x18, end);
    put(0x1C, blocks_at);
    put(0x20, size);
    file
}

/// An AutoCAD R12 DWG comes in through DraftCraft's R11/R12 reader: its line, arc, block
/// reference (turned 90°) and bulged polyline, in millimetres; its text and the 3DFACE DraftCraft
/// doesn't read yet are reported.
#[test]
fn an_r12_dwg_comes_in() {
    let done = convert(&r12_drawing(), "old.dwg").expect("R12");
    let report: Value = serde_json::from_str(&done.report).expect("report");
    // Line, arc, the block's circle, and the polyline's arc and two lines.
    assert_eq!(report["summary"], "6 curve(s) and 0 solid(s) from a DWG (AC1009) drawing", "{report}");
    assert_eq!(report["details"]["mm_per_unit"], 1.0);
    let items = report["items"].as_array().expect("items");
    assert!(items.iter().any(|i| i["code"] == "drawing.left_out"), "{report}");
    let d = design_of(&done);
    let sketch = &d["features"][0]["sketch"];
    let pos = |id: &Value| -> [f64; 2] {
        let i = id.as_u64().expect("point") as usize;
        let p = &sketch["points"][i]["pos"];
        [p[0].as_f64().expect("x"), p[1].as_f64().expect("y")]
    };
    let curves = sketch["curves"].as_array().expect("curves");
    // BOLT's circle (0, 0) r 0.5, base (1, 2), placed at (20, 0) turned 90°: at (22, -1).
    let circle = curves.iter().find(|c| c["type"] == "circle").expect("circle");
    let c = pos(&circle["c"]);
    assert!((c[0] - 22.0).abs() < 1e-9 && (c[1] + 1.0).abs() < 1e-9 && circle["r"] == 0.5, "{circle} at {c:?}");
    assert_eq!(curves.iter().filter(|c| c["type"] == "arc").count(), 2, "{sketch}");
    // Damaged or cut short, it is refused or read, never a panic.
    let good = r12_drawing();
    for at in (0..good.len()).step_by(5) {
        let _ = convert(&good[..at], "old.dwg");
        let mut bad = good.clone();
        bad[at] ^= 0x3c;
        let _ = convert(&bad, "old.dwg");
    }
}
