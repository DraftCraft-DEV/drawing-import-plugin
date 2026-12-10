//! ACIS files (`.sat` text, `.sab` binary) to STEP and back.
//!
//! - [`to_step`] reads an ACIS file, in any dialect (Spatial's ACIS save formats and Autodesk's
//!   ShapeManager ones, text or binary, scrambled or plain), and writes its solids as one STEP
//!   file in millimetres, one body each.
//! - [`from_step`] writes the solids of a STEP file (AP203/AP214/AP242 B-rep topology, in
//!   millimetres) as SAT text, save format 400, or SAB, save format 700.
//!
//! Both go through STEP, which describes a B-rep the way ACIS does: reading, `cadmpeg-asm`
//! (Apache-2.0) decodes the ACIS records into a neutral B-rep that becomes STEP entities, which
//! solidcore reads into bodies; writing, STEP entities become ACIS records one to one.
//!
//! Ported from DraftCraft's ACIS translator (`crates/solid/src/acis` in DraftCraft-DEV/DraftCraft,
//! MIT OR Apache-2.0). cadmpeg-registry's `sat` codec stays out of the build: this module names
//! only `cadmpeg-asm`, the record decoder.

mod body;
mod knots;
mod model;
mod pcurve;
mod read;
mod write;

pub(crate) use body::SolidError;
use body::{Body, Result};
#[cfg(test)]
use model::scramble;
pub(crate) use read::MAX_DATA;

/// An ACIS file read as STEP.
#[derive(Clone, Debug)]
pub(crate) struct Read {
    /// The solids as one STEP file (AP214), in millimetres, one product and one body each.
    pub step: String,
    /// How many solids it holds.
    pub solids: usize,
    /// How many millimetres one of the file's units is (its header's scale; 1 when it gives none).
    pub mm_per_unit: f64,
}

/// Whether bytes start as binary ACIS does (Spatial's `ACIS BinaryFile`, ShapeManager's
/// `ASM BinaryFile`).
#[cfg(test)]
fn looks_like_sab(bytes: &[u8]) -> bool {
    bytes.starts_with(b"ACIS BinaryFile") || bytes.starts_with(b"ASM BinaryFile")
}

/// The solids of an ACIS file as STEP, in millimetres. `name` names the bodies: `name`, or
/// `name 1`, `name 2` … when there are several.
pub(crate) fn to_step(data: &[u8], name: &str) -> Result<Read> {
    to_step_many(&[data], name)
}

/// The solids of several ACIS streams (a drawing's 3D solids, one stream each) as one STEP file,
/// each scaled by its own header's unit. A stream that can't be read fails the whole read.
pub(crate) fn to_step_many(streams: &[&[u8]], name: &str) -> Result<Read> {
    let mut all: Vec<Body> = Vec::new();
    let mut first_mm = None;
    for data in streams {
        let (bodies, mm) = read::read_with_units(data)?;
        if !(mm.is_finite() && mm > 0.0) {
            return Err(SolidError("the file's unit has no size".into()));
        }
        let scale = [[mm, 0.0, 0.0, 0.0], [0.0, mm, 0.0, 0.0], [0.0, 0.0, mm, 0.0], [0.0, 0.0, 0.0, 1.0]];
        for b in bodies {
            if (mm - 1.0).abs() > 1e-12 {
                b.0.transform(&scale)?;
            }
            all.push(b);
        }
        first_mm.get_or_insert(mm);
    }
    let mm = first_mm.unwrap_or(1.0);
    let mut named: Vec<(String, Body)> = Vec::with_capacity(all.len());
    let many = all.len() > 1;
    for (i, b) in all.into_iter().enumerate() {
        let label = if many { format!("{name} {}", i + 1) } else { name.to_string() };
        named.push((label, b));
    }
    let refs: Vec<(&str, &solidcore_ops::Body)> = named.iter().map(|(n, b)| (n.as_str(), &b.0)).collect();
    let header = solidcore_step::write::product::Header::default();
    let step = solidcore_step::write::product::solidcore_bodies(&refs, &header)
        .map_err(|e| SolidError(format!("the solids can't be written as STEP ({e})")))?;
    Ok(Read { step, solids: named.len(), mm_per_unit: mm })
}

/// The solids of a drawing's entities (one ACIS stream each) as one STEP file. An entity's ACIS
/// is in the drawing's units, whatever its header says, as DraftCraft reads a drawing's solids
/// (`crates/solid/src/acis`, `read`): each body is scaled by `mm_per_unit`, the drawing's
/// millimetres per unit. A stream that can't be read fails the whole read.
pub(crate) fn to_step_in_drawing_units(streams: &[&[u8]], name: &str, mm_per_unit: f64) -> Result<Read> {
    if !(mm_per_unit.is_finite() && mm_per_unit > 0.0) {
        return Err(SolidError("the drawing's unit has no size".into()));
    }
    let mm = mm_per_unit;
    let scale = [[mm, 0.0, 0.0, 0.0], [0.0, mm, 0.0, 0.0], [0.0, 0.0, mm, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let mut named: Vec<(String, Body)> = Vec::new();
    for data in streams {
        let (bodies, _header_mm) = read::read_with_units(data)?;
        for b in bodies {
            if (mm - 1.0).abs() > 1e-12 {
                b.0.transform(&scale)?;
            }
            named.push((String::new(), b));
        }
    }
    let many = named.len() > 1;
    for (i, (label, _)) in named.iter_mut().enumerate() {
        *label = if many { format!("{name} {}", i + 1) } else { name.to_string() };
    }
    let refs: Vec<(&str, &solidcore_ops::Body)> = named.iter().map(|(n, b)| (n.as_str(), &b.0)).collect();
    let header = solidcore_step::write::product::Header::default();
    let step = solidcore_step::write::product::solidcore_bodies(&refs, &header)
        .map_err(|e| SolidError(format!("the solids can't be written as STEP ({e})")))?;
    Ok(Read { step, solids: named.len(), mm_per_unit: mm })
}

/// The solids of STEP text read as the app reads a STEP file, the kernel making the pcurves the
/// file leaves out: each solid as a body, and each solid that could not be read with its reason.
pub(crate) fn step_solids(step: &str) -> Result<(Vec<solidcore_ops::Body>, Vec<String>)> {
    let ex = solidcore_step::p21::parse(step).map_err(|e| SolidError(format!("the STEP text can't be read ({e})")))?;
    let read = solidcore_step::topology::read_solids_with(&ex, &read::file_trims());
    let failures = read.failures.iter().map(|f| f.message.clone()).collect();
    let mut bodies = Vec::with_capacity(read.solids.len());
    for s in &read.solids {
        let (b, _) = solidcore_ops::Body::from_record(&s.brep, false)?;
        bodies.push(b);
    }
    Ok((bodies, failures))
}

/// The solids of a STEP file as one ACIS file: SAB (save format 700) when `binary`, else SAT
/// text (save format 400). Each STEP solid is one ACIS body; the header says one unit is a
/// millimetre.
pub(crate) fn from_step(step: &str, binary: bool) -> Result<Vec<u8>> {
    let ex = solidcore_step::p21::parse(step).map_err(|e| SolidError(format!("the STEP text can't be read ({e})")))?;
    let (records, count) = write::solid_records(&ex)?;
    Ok(if binary { model::sab(&records, count) } else { model::sat(&records, count).into_bytes() })
}

#[cfg(test)]
mod tests;
