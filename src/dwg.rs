// Copyright (c) 2026 DraftCraft Engineering Ventures {D.E.V.} and contributors.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A DWG drawing for the importer, read directly through DraftCraft's DWG codec
//! (`draftcraft-dwg`, pinned in `Cargo.toml`): its entities become the same 2D [`Prim`]s the DXF
//! reader makes, with no DXF text in between, and its 3D solids' ACIS comes from the data store.
//!
//! - 2D: the model space's lines, circles, arcs, ellipses, lightweight and old-style 2D and 3D
//!   polylines (bulges as arcs), splines, and block references (MINSERT arrays included) expanded
//!   where they are placed. Text, dimensions, hatches and the like are counted.
//! - Solids (model space): from AutoCAD 2013, a 3DSOLID or BODY entity holds only a GUID; its
//!   shape is binary ACIS in the file's data store (`AcDb:AcDsPrototype_1b`), one record per
//!   entity keyed by its handle. Drawings saved by AutoCAD 2010 and older keep it in the entity,
//!   as SAT text or (2004 to 2010) SAB. A solid whose data can't be read is counted as missing.

use draftcraft_dwg::DwgVersion;
use draftcraft_dwg::datastore::{self, ASM_SCHEMA};
use draftcraft_dwg::file::{DwgFile, EntitySpace, ObjectReader};
use draftcraft_dwg::records::geom::Vec3;
use draftcraft_dwg::records::model::{Drawing as Dwg, Object, ObjectKind, PolylineKind};

use crate::dxf::{Drawing, MAX_DEPTH, MAX_PRIMS, Prim, Xf, acis_start, arc_through, ellipse_through, polyline_prims, units_mm};

/// Read a DWG file's model space as 2D geometry (no solids: see [`dwg_solids`]).
pub fn read(bytes: &[u8]) -> Result<Drawing, String> {
    if !draftcraft_dwg::is_dwg(bytes) {
        return Err("the file is not a DWG drawing".into());
    }
    let d = draftcraft_dwg::read_bytes(bytes).map_err(|e| format!("the drawing can't be read ({e})"))?;
    let mut w = Walker { d: &d, out: Drawing { mm_per_unit: d.header.insunits.map_or(1.0, |u| units_mm(i64::from(u))), ..Default::default() } };
    let model = d.model_space_entities();
    w.entities(&model, &Xf::ID, 0);
    Ok(w.out)
}

/// Read an AutoCAD R11 or R12 DWG (`AC1009`), a format of its own before R13, as 2D geometry.
/// DraftCraft's reader (`draftcraft-io`, `dwg_r12`) turns it into the drawing an R12 DXF of it
/// holds; that drawing, saved as DXF by DraftCraft, is read as any DXF is. These versions name no
/// unit, so the drawing is taken as millimetres. `notes` are DraftCraft's notes on what it left out.
pub fn read_r12(bytes: &[u8]) -> Result<(Drawing, Vec<String>), String> {
    let d = draftcraft_io::read(bytes, "drawing.dwg").map_err(|e| format!("the drawing can't be read ({e})"))?;
    let dxf = draftcraft_io::write(&d, "drawing.dxf").map_err(|e| format!("the drawing can't be read ({e})"))?;
    let mut out = crate::dxf::read(&String::from_utf8_lossy(&dxf));
    out.mm_per_unit = 1.0;
    Ok((out, d.read_notes.clone()))
}

/// Whether a file is an AutoCAD R11 or R12 DWG.
pub fn is_r12(bytes: &[u8]) -> bool {
    bytes.starts_with(b"AC1009")
}

fn v3(v: Vec3) -> [f64; 3] {
    // A zero extrusion (not stored) is +Z.
    if (v.x, v.y, v.z) == (0.0, 0.0, 0.0) { [0.0, 0.0, 1.0] } else { [v.x, v.y, v.z] }
}

struct Walker<'a> {
    d: &'a Dwg,
    out: Drawing,
}

impl Walker<'_> {
    fn left(&mut self, kind: &str) {
        *self.out.left_out.entry(kind.to_string()).or_insert(0) += 1;
    }

    fn push(&mut self, p: Prim) {
        if self.out.prims.len() < MAX_PRIMS {
            self.out.prims.push(p);
        }
    }

    fn entities(&mut self, ents: &[&Object], x: &Xf, depth: usize) {
        for o in ents {
            self.entity(o, x, depth);
        }
    }

    fn entity(&mut self, o: &Object, x: &Xf, depth: usize) {
        if o.entity.as_ref().is_some_and(|e| e.invisible) {
            return;
        }
        match &o.kind {
            ObjectKind::Line(l) => self.push(Prim::Line(x.apply([l.start.x, l.start.y]), x.apply([l.end.x, l.end.y]))),
            ObjectKind::Circle(c) if c.radius > 0.0 => {
                let ocs = x.then(&Xf::ocs(v3(c.extrusion)));
                self.push(arc_through(&ocs, [c.center.x, c.center.y], c.radius, 0.0, 0.0, true));
            }
            ObjectKind::Arc(a) if a.radius > 0.0 => {
                let ocs = x.then(&Xf::ocs(v3(a.extrusion)));
                self.push(arc_through(&ocs, [a.center.x, a.center.y], a.radius, a.start_angle, a.end_angle, false));
            }
            ObjectKind::Ellipse(e) => {
                // An ellipse's points are WCS; only its parameters follow the extrusion's sense.
                let major = [e.major_axis.x, e.major_axis.y];
                if e.axis_ratio > 0.0 && (major[0] != 0.0 || major[1] != 0.0) {
                    let (mut t0, mut t1) = (e.start_param, e.end_param);
                    if v3(e.extrusion)[2] < 0.0 {
                        (t0, t1) = (-t1, -t0);
                    }
                    self.push(ellipse_through(x, [e.center.x, e.center.y], major, e.axis_ratio, t0, t1));
                }
            }
            ObjectKind::LwPolyline(p) => {
                let ocs = x.then(&Xf::ocs(v3(p.extrusion)));
                let pts: Vec<[f64; 2]> = p.points.iter().map(|v| [v.x, v.y]).collect();
                let bulges: Vec<f64> = (0..pts.len()).map(|i| p.bulge(i)).collect();
                for q in polyline_prims(&pts, &bulges, p.is_closed(), &ocs) {
                    self.push(q);
                }
            }
            ObjectKind::Polyline(p) => {
                let three_d = match p.kind {
                    PolylineKind::Polyline2d => false,
                    PolylineKind::Polyline3d => true,
                    _ => return self.left("POLYLINE mesh"),
                };
                let map = if three_d { *x } else { x.then(&Xf::ocs(v3(p.extrusion))) };
                // Spline frame control points (flag 16) are not on the curve.
                let verts: Vec<_> = self.d.polyline_vertices(o).into_iter().filter(|v| v.flags & 16 == 0).collect();
                let pts: Vec<[f64; 2]> = verts.iter().map(|v| [v.point.x, v.point.y]).collect();
                let bulges: Vec<f64> = verts.iter().map(|v| if three_d { 0.0 } else { v.bulge }).collect();
                for q in polyline_prims(&pts, &bulges, p.is_closed(), &map) {
                    self.push(q);
                }
            }
            ObjectKind::Spline(s) => {
                let ctrl: Vec<[f64; 2]> = s.control_points.iter().map(|p| x.apply([p.x, p.y])).collect();
                let fit: Vec<[f64; 2]> = s.fit_points.iter().map(|p| x.apply([p.x, p.y])).collect();
                if ctrl.len() >= 2 || fit.len() >= 2 {
                    let weights = if s.rational { s.weights.clone() } else { Vec::new() };
                    self.push(Prim::Spline { degree: s.degree.clamp(1, 25), knots: s.knots.clone(), ctrl, weights, fit, closed: s.closed });
                }
            }
            ObjectKind::Insert(i) => self.insert(i, x, depth),
            ObjectKind::Circle(_) | ObjectKind::Arc(_) => {}
            ObjectKind::Point(_) | ObjectKind::Vertex(_) | ObjectKind::SeqEnd | ObjectKind::BlockBegin { .. } | ObjectKind::BlockEnd => {}
            _ => match o.type_name.as_str() {
                // Model space's solids are read apart (`dwg_solids`); a block's are not placed by
                // its references yet. Attributes and viewports are not geometry.
                "3DSOLID" | "BODY" if depth > 0 => self.left(&format!("{} in a block", o.type_name)),
                "3DSOLID" | "BODY" | "REGION" | "ATTRIB" | "ATTDEF" | "VIEWPORT" => {}
                kind => self.left(kind),
            },
        }
    }

    fn insert(&mut self, i: &draftcraft_dwg::records::model::Insert, x: &Xf, depth: usize) {
        if depth >= MAX_DEPTH {
            return self.left("INSERT nested too deep");
        }
        let base = match self.d.objects.get(&i.block_header).map(|o| &o.kind) {
            Some(ObjectKind::BlockHeader(b)) => [b.base_point.x, b.base_point.y],
            _ => return self.left("INSERT of a missing block"),
        };
        let ents = self.d.block_entities(i.block_header);
        let s = i.scale;
        let (sx, sy) = if (s.x, s.y, s.z) == (0.0, 0.0, 0.0) { (1.0, 1.0) } else { (s.x, s.y) };
        let (cols, rows, dc, dr) = i.array.map_or((1, 1, 0.0, 0.0), |(c, r, dc, dr)| (usize::from(c.max(1)), usize::from(r.max(1)), dc, dr));
        if cols * rows > 100_000 {
            return self.left("MINSERT too large");
        }
        let ocs = Xf::ocs(v3(i.extrusion));
        let (c, sn) = (i.rotation.cos(), i.rotation.sin());
        for row in 0..rows {
            for col in 0..cols {
                // In the insert's OCS: move by the array offset (in the rotated frame), rotate,
                // scale, and take the block's base point to the origin.
                let off = [col as f64 * dc, row as f64 * dr];
                let ins = [i.insertion.x + c * off[0] - sn * off[1], i.insertion.y + sn * off[0] + c * off[1]];
                let local = Xf { m: [[c * sx, -sn * sy], [sn * sx, c * sy]], t: [0.0, 0.0] };
                let to_base = Xf { m: Xf::ID.m, t: [-base[0], -base[1]] };
                let placed = Xf { m: Xf::ID.m, t: ins }.then(&local).then(&to_base);
                let whole = x.then(&ocs).then(&placed);
                self.entities(&ents, &whole, depth + 1);
            }
        }
    }
}

/// The ACIS of a drawing's solids, and what was left out.
#[derive(Debug, Default)]
pub struct DwgSolids {
    /// One ACIS stream per 3DSOLID or BODY of model space, in handle order.
    pub streams: Vec<Vec<u8>>,
    /// Regions of model space (not solids, left out).
    pub regions: usize,
    /// Solids of model space whose ACIS the file does not hold, or holds in a form not read.
    pub missing: usize,
    /// Why solids are missing, when the file says (a data store that can't be read).
    pub note: Option<String>,
}

/// Most bytes of one solid's ACIS read from its entity, as DraftCraft's reader allows.
const MAX_ACIS_BYTES: usize = 256 << 20;

/// The ACIS streams of a DWG file's model-space 3D solids. A solid whose data can't be read is
/// counted as missing, never an error: only a file that can't be opened at all is one.
///
/// - AutoCAD 2013 and later keep a solid's ACIS (SAB) in the data store, keyed by its handle.
/// - Up to AutoCAD 2010 the entity holds it: SAT text in blocks (R13 to 2010), or from 2004 on
///   SAB up to its end marker, as DraftCraft's DWG reader (`draftcraft-io`, `dwg::entities`)
///   reads them.
pub fn dwg_solids(bytes: &[u8]) -> Result<DwgSolids, String> {
    if !draftcraft_dwg::is_dwg(bytes) {
        return Err("the file is not a DWG drawing".into());
    }
    let file = DwgFile::open(bytes).map_err(|e| format!("the drawing can't be opened ({e})"))?;
    let mut out = DwgSolids::default();
    let mut in_store = Vec::new();
    for o in file.objects() {
        let kind = o.type_name.as_str();
        if !matches!(kind, "3DSOLID" | "BODY" | "REGION") {
            continue;
        }
        let Ok(mut r) = file.read_object(&o) else {
            if kind != "REGION" {
                out.missing += 1;
            }
            continue;
        };
        match r.entity().map(|e| e.space) {
            Some(EntitySpace::Model) => {}
            // In a block: counted where a reference places it (`read`). Paper space is not the
            // model.
            _ => continue,
        }
        if kind == "REGION" {
            out.regions += 1;
        } else if r.version() >= DwgVersion::R2013 {
            in_store.push(o.handle);
        } else {
            match entity_acis(&mut r) {
                Ok(Some(data)) => out.streams.push(data),
                Ok(None) | Err(_) => out.missing += 1,
            }
        }
    }
    if in_store.is_empty() {
        return Ok(out);
    }
    let store = match file.section("AcDb:AcDsPrototype_1b").map(datastore::read) {
        Some(Ok(store)) => store,
        Some(Err(e)) => {
            out.missing += in_store.len();
            out.note = Some(format!("the drawing's solid data can't be read ({e})"));
            return Ok(out);
        }
        None => {
            out.missing += in_store.len();
            return Ok(out);
        }
    };
    for h in in_store {
        match store.records_of(ASM_SCHEMA).find(|r| r.handle == h && !r.data.is_empty()) {
            Some(r) => out.streams.push(acis_start(&r.data).to_vec()),
            None => out.missing += 1,
        }
    }
    Ok(out)
}

/// A modeler entity's own ACIS, up to AutoCAD 2010 (§20.4.39 to 41): a flag for an empty entity,
/// one more flag, the data's form (1 SAT text, 2 SAB), then the data. `None` for an empty entity
/// or a form not known.
fn entity_acis(r: &mut ObjectReader<'_>) -> draftcraft_dwg::records::Result<Option<Vec<u8>>> {
    if r.b()? {
        return Ok(None);
    }
    let _unknown = r.b()?;
    match r.bs()? {
        // SAT, in blocks of a byte count and the bytes, ended by a count of 0; scrambled as the
        // DXF groups are, which the ACIS reader undoes.
        1 => {
            let mut text = Vec::new();
            loop {
                let n = r.bl()?;
                if n == 0 {
                    break;
                }
                let n = r.count(n, 8, "ACIS text byte")?;
                if text.len().saturating_add(n) > MAX_ACIS_BYTES {
                    return Err(draftcraft_dwg::records::Error::format("ACIS text is implausibly long"));
                }
                text.extend(r.bytes(n)?);
            }
            if text.iter().all(u8::is_ascii_whitespace) {
                return Ok(None);
            }
            if text.last() != Some(&b'\n') {
                text.push(b'\n');
            }
            Ok(Some(text))
        }
        // SAB of 2004 to 2010: its bytes up to and including the binary stream's end marker.
        2 => {
            const ENDS: [&[u8]; 2] = [b"\x0e\x03End\x0e\x02of\x0e\x03ASM\x0d\x04data", b"\x0e\x03End\x0e\x02of\x0e\x04ACIS\x0d\x04data"];
            let mut data = Vec::new();
            loop {
                data.extend(r.bytes(1)?);
                if data.last() == Some(&b'a') && ENDS.iter().any(|e| data.ends_with(e)) {
                    return Ok(Some(acis_start(&data).to_vec()));
                }
                if data.len() > MAX_ACIS_BYTES {
                    return Err(draftcraft_dwg::records::Error::format("ACIS data is implausibly long"));
                }
            }
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mi201(name: &str) -> Vec<u8> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("drawing-importer/tests").join(name);
        std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    /// The MI-201 part drawing reads from each DWG version, directly, with the curves of the DXF
    /// AutoCAD saved beside it.
    #[test]
    fn a_dwg_reads_directly_as_the_geometry_of_its_dxf() {
        for v in ["r2000", "r2018"] {
            let from_dwg = read(&mi201(&format!("mi201-{v}.dwg"))).unwrap_or_else(|e| panic!("{v}: {e}"));
            let from_dxf = crate::dxf::read(&String::from_utf8_lossy(&mi201(&format!("mi201-{v}.dxf"))));
            assert!(!from_dwg.prims.is_empty(), "{v}: no geometry");
            assert_eq!(from_dwg.prims.len(), from_dxf.prims.len(), "{v}: curve count");
            assert_eq!(from_dwg.mm_per_unit, from_dxf.mm_per_unit, "{v}: units");
        }
    }

    #[test]
    fn hostile_bytes_are_refused_without_panicking() {
        for b in [&b""[..], b"AC1032", b"AC1032\0\0\0\0\0garbage", &[0u8; 256]] {
            assert!(read(b).is_err());
            assert!(dwg_solids(b).is_err());
        }
    }
}
