// Copyright (c) 2026 DraftCraft Engineering Ventures {D.E.V.} and contributors.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The drawing importer: opens an AutoCAD drawing (`.dwg`, `.dxf`) as a new design.
//!
//! - The 2D drawing (model space, blocks expanded) becomes one sketch on the XY plane, in
//!   millimetres, its touching ends joined so outlines are closed profiles to extrude.
//! - The 3D solids become one Import feature, their ACIS restated as STEP text the way SolidCraft
//!   keeps every imported B-rep, so the design reopens without the drawing.
//!
//! DWG goes through DraftCraft's DWG codec (`dwg`); DXF is read here (`dxf`); the ACIS
//! translator (`acis`) is the one the ACIS plugins share.

// Never crash on a hostile file: no panicking calls outside tests.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

// The WIT is a copy of the host's (see NOTICE).
#[cfg(target_arch = "wasm32")]
mod guest {
    wit_bindgen::generate!({ path: "wit", world: "importer-plugin" });

    use craft::plugin::types::{FieldFailure, PluginError};
    use craft::plugin::{design, source};
    use exports::craft::plugin::importer::Guest;

    use crate::{MAX_FILE_BYTES, convert};

    struct Importer;

    impl Guest for Importer {
        fn import_file(_entry: String, file: source::FileInfo, _options: String) -> Result<String, PluginError> {
            if file.size > MAX_FILE_BYTES as u64 {
                return Err(invalid("file", "the file is larger than 64 MiB"));
            }
            // The path "" is the file being opened.
            let mut bytes = Vec::new();
            while (bytes.len() as u64) < file.size {
                let chunk = source::read("", bytes.len() as u64, 1 << 20)?;
                if chunk.is_empty() {
                    break;
                }
                bytes.extend_from_slice(&chunk);
            }
            let done = convert(&bytes, &file.name).map_err(|e| invalid("file", e))?;
            for chunk in done.design.as_bytes().chunks(1 << 20) {
                design::write(chunk)?;
            }
            Ok(done.report)
        }
    }

    fn invalid(field: &str, reason: impl ToString) -> PluginError {
        PluginError::InvalidInput(FieldFailure { field: field.into(), reason: reason.to_string() })
    }

    export!(Importer);
}

// Shared with the ACIS plugins, whose writer only the tests use here.
#[path = "../shared/acis/mod.rs"]
#[allow(dead_code, unused_imports, clippy::type_complexity)]
pub(crate) mod acis;
pub mod dwg;
pub mod dxf;
pub mod sketch;

use serde_json::json;

/// The largest file the importer reads. The host gives an importer 128 MiB of memory by default.
pub const MAX_FILE_BYTES: usize = 64 << 20;

/// The design file the host opens, and the report it shows.
#[derive(Debug)]
pub struct Converted {
    /// The design as SolidCraft's JSON design format.
    pub design: String,
    /// What was read: `summary`, `items` (notes) and `details`.
    pub report: String,
}

fn item(severity: &str, title: &str, subject: &str, message: String, code: &str) -> serde_json::Value {
    json!({"severity": severity, "title": title, "subject": subject, "message": message, "code": code})
}

/// Reads a DWG or DXF drawing into a design: a sketch of its 2D geometry and an Import feature of
/// its 3D solids, each when the drawing has any.
pub fn convert(bytes: &[u8], file_name: &str) -> Result<Converted, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err("the file is larger than 64 MiB".into());
    }
    let base = std::path::Path::new(file_name).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = std::path::Path::new(&base).file_stem().map(|s| s.to_string_lossy().trim().to_string()).unwrap_or_default();
    let name: String = if stem.is_empty() { "Drawing".to_string() } else { stem.chars().take(200).collect() };
    let mut items = Vec::new();

    let (drawing, kind, solids, mut solids_missing) = if dwg::is_r12(bytes) {
        // R11 and R12 have no solids.
        let (d, notes) = dwg::read_r12(bytes)?;
        if !notes.is_empty() {
            items.push(item("info", "Not read", "entities", notes.join(" "), "drawing.left_out"));
        }
        (d, "DWG (AC1009)".to_string(), Vec::new(), 0)
    } else if draftcraft_dwg::is_dwg(bytes) {
        let version = draftcraft_dwg::version(bytes).unwrap_or_default();
        let mut d = dwg::read(bytes)?;
        // The 2D comes in whatever becomes of the solids.
        let s = dwg::dwg_solids(bytes).unwrap_or_else(|e| dwg::DwgSolids { note: Some(e), ..Default::default() });
        if s.regions > 0 {
            d.left_out.insert("REGION".into(), s.regions);
        }
        if let Some(note) = &s.note {
            items.push(item("warning", "Solids not read", "solids", format!("The drawing's 3D solids could not be read: {note}"), "drawing.solids"));
        }
        (d, format!("DWG ({version})"), s.streams, s.missing)
    } else if draftcraft_dxf::is_binary(bytes) {
        // Whatever the file is named: programs save binary DXF as `.dwg` too.
        let d = dxf::read_binary(bytes)?;
        let (solids, missing) = (d.solids.clone(), d.solids_missing);
        (d, "binary DXF".to_string(), solids, missing)
    } else {
        let text = String::from_utf8_lossy(bytes);
        if !text.contains("SECTION") {
            return Err("the file is not a DWG or DXF drawing".into());
        }
        let d = dxf::read(&text);
        let (solids, missing) = (d.solids.clone(), d.solids_missing);
        (d, "DXF".to_string(), solids, missing)
    };

    let mut features = Vec::new();
    let mut next = 1;
    let built = sketch::build(&drawing.prims, drawing.mm_per_unit);
    if built.curves > 0 {
        features.push(json!({
            "id": next, "name": format!("{name} drawing"), "suppressed": false, "type": "sketch",
            "plane": {"type": "origin", "name": "XY"}, "sketch": built.sketch,
        }));
        next += 1;
    }
    let mut solid_count = 0;
    if !solids.is_empty() {
        let streams: Vec<&[u8]> = solids.iter().map(Vec::as_slice).collect();
        // The solids are in the drawing's units, as the sketch is.
        match acis::to_step_in_drawing_units(&streams, &name, drawing.mm_per_unit) {
            Ok(read) => {
                solid_count = read.solids;
                features.push(json!({
                    "id": next, "name": name, "suppressed": false, "type": "import",
                    "file": base, "step": read.step,
                }));
                next += 1;
            }
            Err(e) => {
                // The 2D still comes in; the solids are reported.
                solids_missing += solids.len();
                items.push(item(
                    "warning",
                    "Solids not read",
                    "solids",
                    format!("The drawing's 3D solids could not be read: {}", e.0),
                    "drawing.solids",
                ));
            }
        }
    }
    if features.is_empty() {
        return Err("the drawing has no 2D geometry or 3D solids to import".into());
    }
    if (drawing.mm_per_unit - 1.0).abs() > 1e-12 && (built.curves > 0 || solid_count > 0) {
        items.push(item(
            "info",
            "Scaled to millimetres",
            "units",
            format!("The drawing's unit is {} mm; its geometry was scaled to millimetres.", fmt(drawing.mm_per_unit)),
            "drawing.units",
        ));
    }
    if solids_missing > 0 {
        items.push(item(
            "warning",
            "Solids left out",
            "solids",
            format!("{solids_missing} 3D solid(s) have no shape this importer reads."),
            "drawing.solids_missing",
        ));
    }
    let left: usize = drawing.left_out.values().sum();
    if left > 0 {
        let list: Vec<String> = drawing.left_out.iter().map(|(k, n)| format!("{n} {k}")).collect();
        items.push(item("info", "Not drawing geometry", "entities", format!("Left out: {}.", list.join(", ")), "drawing.left_out"));
    }
    let design = json!({
        "format": "solidcraft/57", "name": name, "units": "mm", "params": [],
        "features": features,
        "next_id": next, "next_component_color_index": 0,
    });
    // SolidCraft reads a design written in an older format than its own (every release moves
    // it) as an untyped JSON tree within a memory estimate; past it the design can't open, with
    // an error that names neither the drawing nor its size. Refuse such a drawing here instead.
    let cost = host_read_estimate(&design);
    if cost > HOST_READ_BUDGET {
        return Err(format!(
            "the drawing has {} curves, more than SolidCraft can open from a plugin (its design needs about {} MiB to read, over SolidCraft's {} MiB); split the drawing, or save the part you need as its own drawing",
            built.curves,
            cost >> 20,
            HOST_READ_BUDGET >> 20
        ));
    }
    let report = json!({
        "summary": format!("{} curve(s) and {} solid(s) from a {kind} drawing", built.curves, solid_count),
        "items": items,
        "details": {
            "curves": built.curves, "solids": solid_count, "mm_per_unit": drawing.mm_per_unit,
            "left_out": drawing.left_out, "degenerate": built.degenerate,
        },
    });
    Ok(Converted { design: design.to_string(), report: report.to_string() })
}

/// SolidCraft's memory estimate for reading a design as an untyped JSON tree, which it uses for a
/// design in an older format than its own (`MAX_VALUE_MEMORY_BYTES` in solidcraft's
/// `crates/doc/src/json_budget.rs`).
pub const HOST_READ_BUDGET: usize = 256 << 20;

/// What SolidCraft charges against [`HOST_READ_BUDGET`] to read `v`, by its own rules
/// (`json_budget.rs`): 32 bytes for the root value, an object's first key 640 bytes and each
/// further key 96, plus the key's length; a string its length; an array 32 bytes per slot of the
/// capacity it grows to (4, then doubling). Numbers, booleans and nulls cost nothing more.
pub fn host_read_estimate(v: &serde_json::Value) -> usize {
    fn walk(v: &serde_json::Value) -> usize {
        match v {
            serde_json::Value::String(s) => s.len(),
            serde_json::Value::Array(a) => {
                let mut cap = 0usize;
                while cap < a.len() {
                    cap = if cap == 0 { 4 } else { cap.saturating_mul(2) };
                }
                a.iter().fold(cap.saturating_mul(32), |n, x| n.saturating_add(walk(x)))
            }
            serde_json::Value::Object(m) => m
                .iter()
                .enumerate()
                .fold(0usize, |n, (i, (k, x))| n.saturating_add(if i == 0 { 640 } else { 96 }).saturating_add(k.len()).saturating_add(walk(x))),
            _ => 0,
        }
    }
    walk(v).saturating_add(32)
}

/// A number as short text: up to six decimals, without trailing zeros.
fn fmt(x: f64) -> String {
    let s = format!("{x:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests;
