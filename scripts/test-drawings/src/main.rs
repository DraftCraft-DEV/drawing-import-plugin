// Copyright (c) 2026 DraftCraft Engineering Ventures {D.E.V.} and contributors.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Writes `drawing-importer/tests/plate-and-box-r<year>.dwg`: the test drawing `plate-and-box.dxf`
//! (which the importer's tests write themselves) saved by DraftCraft's DWG writer as AutoCAD 2000,
//! 2004 and 2010 save it, its box solid as SAT text in the entity.

use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../drawing-importer/tests");
    let dxf = std::fs::read(dir.join("plate-and-box.dxf"))?;
    let drawing = draftcraft_io::read(&dxf, "plate-and-box.dxf")?;
    for (year, version) in [("2000", draftcraft_io::Version::R2000), ("2004", draftcraft_io::Version::R2004), ("2010", draftcraft_io::Version::R2010)]
    {
        let options = draftcraft_io::SaveOptions { version: Some(version), binary: false };
        let dwg = draftcraft_io::write_with(&drawing, "plate-and-box.dwg", &options)?;
        let path = dir.join(format!("plate-and-box-r{year}.dwg"));
        std::fs::write(&path, dwg)?;
        println!("{}", path.display());
    }
    Ok(())
}
