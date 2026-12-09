// Copyright (c) 2026 DraftCraft Engineering Ventures {D.E.V.} and contributors.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A DWG drawing for the importer, read directly through DraftCraft's DWG codec
//! (`draftcraft-dwg`, pinned in `Cargo.toml`): its entities become the same 2D [`Prim`]s the DXF
//! reader makes, with no DXF text in between, and its 3D solids' ACIS comes from the data store.
//!
//! - 2D: the model space's lines, circles, arcs, ellipses, lightweight and old-style 2D and 3D
//!   polylines (bulges as arcs), splines, and block references (MINSERT arrays included) expanded
//!   where they are placed. Text, dimensions, hatches and the like are counted.
//! - Solids: from AutoCAD 2013, a 3DSOLID or BODY entity holds only a GUID; its shape is binary
//!   ACIS in the file's data store (`AcDb:AcDsPrototype_1b`), one record per entity keyed by its
//!   handle. Drawings saved by AutoCAD 2010 and older keep it in the entity; those solids are
//!   counted as missing, with a note to save the drawing as AutoCAD 2013 or later.

use draftcraft_dwg::datastore::{self, ASM_SCHEMA};
use draftcraft_dwg::file::DwgFile;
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
                // Solids are read from the data store; attributes and viewports are not geometry.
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
    /// One ACIS stream per 3DSOLID or BODY, in handle order.
    pub streams: Vec<Vec<u8>>,
    /// Regions in the drawing (not solids, left out).
    pub regions: usize,
    /// Solids whose ACIS the file does not hold where this reader looks.
    pub missing: usize,
}

/// The ACIS streams of a DWG file's 3D solids.
pub fn dwg_solids(bytes: &[u8]) -> Result<DwgSolids, String> {
    if !draftcraft_dwg::is_dwg(bytes) {
        return Err("the file is not a DWG drawing".into());
    }
    let file = DwgFile::open(bytes).map_err(|e| format!("the drawing can't be opened ({e})"))?;
    let mut solid_handles = Vec::new();
    let mut out = DwgSolids::default();
    for o in file.objects() {
        match o.type_name.as_str() {
            "3DSOLID" | "BODY" => solid_handles.push(o.handle),
            "REGION" => out.regions += 1,
            _ => {}
        }
    }
    if solid_handles.is_empty() {
        return Ok(out);
    }
    let store = match file.section("AcDb:AcDsPrototype_1b") {
        Some(section) => datastore::read(section).map_err(|e| format!("the drawing's solid data can't be read ({e})"))?,
        None => {
            return Err(format!(
                "the drawing's {} solid(s) are stored as AutoCAD 2010 and older store them; save the drawing as AutoCAD 2013 or later and open it again",
                solid_handles.len()
            ));
        }
    };
    for h in solid_handles {
        match store.records_of(ASM_SCHEMA).find(|r| r.handle == h && !r.data.is_empty()) {
            Some(r) => out.streams.push(acis_start(&r.data).to_vec()),
            None => out.missing += 1,
        }
    }
    Ok(out)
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
