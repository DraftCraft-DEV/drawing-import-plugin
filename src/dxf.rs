// Copyright (c) 2026 DraftCraft Engineering Ventures {D.E.V.} and contributors.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An ASCII DXF drawing read for its geometry: the 2D curves of model space (blocks expanded) as
//! [`Prim`]s in the drawing's XY plane, and the ACIS of its 3D solids.
//!
//! - 2D: LINE, CIRCLE, ARC, ELLIPSE, LWPOLYLINE, POLYLINE (2D and 3D; bulges become arcs),
//!   SPLINE, and INSERT (and MINSERT arrays) of BLOCKs. A curve whose extrusion direction is not
//!   +Z is placed by AutoCAD's arbitrary axis rule (a mirrored arc, with extrusion −Z, comes in
//!   mirrored). Everything is flattened onto XY.
//! - Solids: a 3DSOLID or BODY whose ACIS is SAT text in its own groups 1 and 3 (AutoCAD 2010
//!   and older), or SAB in the ACDSDATA section keyed by its handle (AutoCAD 2013 and later).
//!
//! What a sketch can't hold (text, dimensions, hatches, regions, meshes, images) is counted.

use std::collections::BTreeMap;

/// A 2D curve, in drawing units.
#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    Line([f64; 2], [f64; 2]),
    Circle {
        c: [f64; 2],
        r: f64,
    },
    /// Counter-clockwise from `a0` to `a1`, radians.
    Arc {
        c: [f64; 2],
        r: f64,
        a0: f64,
        a1: f64,
    },
    /// `major` is the vector from the centre to the end of the major axis; `t0`..`t1` the
    /// parameter range (a full ellipse is 0..2π).
    Ellipse {
        c: [f64; 2],
        major: [f64; 2],
        ratio: f64,
        t0: f64,
        t1: f64,
    },
    /// A B-spline by control points (knots and weights as the file gives them), or, when it has
    /// none, a spline through `fit` points.
    Spline {
        degree: u32,
        knots: Vec<f64>,
        ctrl: Vec<[f64; 2]>,
        weights: Vec<f64>,
        fit: Vec<[f64; 2]>,
        closed: bool,
    },
}

/// What a drawing holds for the importer.
#[derive(Debug, Default)]
pub struct Drawing {
    pub prims: Vec<Prim>,
    /// Millimetres per drawing unit ($INSUNITS; a drawing that names none is taken as mm).
    pub mm_per_unit: f64,
    /// One ACIS stream per 3DSOLID or BODY.
    pub solids: Vec<Vec<u8>>,
    /// Solids whose ACIS the file does not hold.
    pub solids_missing: usize,
    /// Entities left out, by type.
    pub left_out: BTreeMap<String, usize>,
}

/// The most entities, blocks deep, one drawing may expand to.
pub(crate) const MAX_PRIMS: usize = 500_000;
pub(crate) const MAX_DEPTH: usize = 16;

/// The DXF's group pairs (code, value). LF, CR LF and lone CR all end lines.
fn pairs(text: &str) -> Vec<(i32, &str)> {
    let lines: Vec<&str> = text.lines().flat_map(|l| l.split('\r')).collect();
    let mut out = Vec::with_capacity(lines.len() / 2);
    let mut i = 0;
    while i + 1 < lines.len() {
        match lines[i].trim().parse::<i32>() {
            Ok(code) => {
                out.push((code, lines[i + 1].trim_end()));
                i += 2;
            }
            Err(_) => i += 1,
        }
    }
    out
}

/// One entity: its type and groups.
#[derive(Clone, Debug)]
struct Ent<'a> {
    kind: &'a str,
    groups: Vec<(i32, &'a str)>,
}

impl<'a> Ent<'a> {
    fn f(&self, code: i32) -> Option<f64> {
        self.groups.iter().find(|(c, _)| *c == code).and_then(|(_, v)| v.trim().parse().ok()).filter(|x: &f64| x.is_finite())
    }
    fn fd(&self, code: i32, d: f64) -> f64 {
        self.f(code).unwrap_or(d)
    }
    fn i(&self, code: i32) -> Option<i64> {
        self.groups.iter().find(|(c, _)| *c == code).and_then(|(_, v)| v.trim().parse().ok())
    }
    fn s(&self, code: i32) -> Option<&'a str> {
        self.groups.iter().find(|(c, _)| *c == code).map(|(_, v)| v.trim())
    }
    fn all(&self, code: i32) -> Vec<f64> {
        self.groups.iter().filter(|(c, _)| *c == code).filter_map(|(_, v)| v.trim().parse().ok()).filter(|x: &f64| x.is_finite()).collect()
    }
    fn extrusion(&self) -> [f64; 3] {
        [self.fd(210, 0.0), self.fd(220, 0.0), self.fd(230, 1.0)]
    }
}

/// The entities of a list of pairs, from `0 <kind>` to the next `0`.
fn entities<'a>(p: &[(i32, &'a str)]) -> Vec<Ent<'a>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < p.len() {
        if p[i].0 == 0 {
            let kind = p[i].1.trim();
            let mut j = i + 1;
            while j < p.len() && p[j].0 != 0 {
                j += 1;
            }
            out.push(Ent { kind, groups: p[i + 1..j].to_vec() });
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// AutoCAD's arbitrary axis rule: the X and Y axes of the plane with normal `n`.
fn ocs_axes(n: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    let n = if len > 1e-12 { [n[0] / len, n[1] / len, n[2] / len] } else { [0.0, 0.0, 1.0] };
    let w = if n[0].abs() < 1.0 / 64.0 && n[1].abs() < 1.0 / 64.0 { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let ax = norm(cross(w, n));
    let ay = norm(cross(n, ax));
    (ax, ay)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm(a: [f64; 3]) -> [f64; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if l > 1e-12 { [a[0] / l, a[1] / l, a[2] / l] } else { [1.0, 0.0, 0.0] }
}

/// A 2D affine map: `x' = m·x + t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xf {
    pub(crate) m: [[f64; 2]; 2],
    pub(crate) t: [f64; 2],
}

impl Xf {
    pub(crate) const ID: Xf = Xf { m: [[1.0, 0.0], [0.0, 1.0]], t: [0.0, 0.0] };

    pub(crate) fn apply(&self, p: [f64; 2]) -> [f64; 2] {
        [self.m[0][0] * p[0] + self.m[0][1] * p[1] + self.t[0], self.m[1][0] * p[0] + self.m[1][1] * p[1] + self.t[1]]
    }
    fn vec(&self, v: [f64; 2]) -> [f64; 2] {
        [self.m[0][0] * v[0] + self.m[0][1] * v[1], self.m[1][0] * v[0] + self.m[1][1] * v[1]]
    }
    /// `self` after `inner`.
    pub(crate) fn then(&self, inner: &Xf) -> Xf {
        let a = self.m;
        let b = inner.m;
        let m = [
            [a[0][0] * b[0][0] + a[0][1] * b[1][0], a[0][0] * b[0][1] + a[0][1] * b[1][1]],
            [a[1][0] * b[0][0] + a[1][1] * b[1][0], a[1][0] * b[0][1] + a[1][1] * b[1][1]],
        ];
        Xf { m, t: self.apply(inner.t) }
    }
    fn det(&self) -> f64 {
        self.m[0][0] * self.m[1][1] - self.m[0][1] * self.m[1][0]
    }
    /// The map from an entity's OCS (normal `n`) to WCS XY.
    pub(crate) fn ocs(n: [f64; 3]) -> Xf {
        let (ax, ay) = ocs_axes(n);
        Xf { m: [[ax[0], ay[0]], [ax[1], ay[1]]], t: [0.0, 0.0] }
    }
    /// Uniform scale of the map, when it has one (a circle stays a circle).
    fn uniform(&self) -> Option<f64> {
        let c0 = (self.m[0][0].powi(2) + self.m[1][0].powi(2)).sqrt();
        let c1 = (self.m[0][1].powi(2) + self.m[1][1].powi(2)).sqrt();
        let dot = self.m[0][0] * self.m[0][1] + self.m[1][0] * self.m[1][1];
        ((c0 - c1).abs() <= 1e-9 * c0.max(c1) && dot.abs() <= 1e-9 * c0 * c1 && c0 > 0.0).then_some(c0)
    }
}

/// A circular arc (or circle) through a map: an arc stays an arc under a uniform map (mirrored
/// when the map mirrors), else it becomes an elliptical arc.
pub(crate) fn arc_through(x: &Xf, c: [f64; 2], r: f64, a0: f64, a1: f64, full: bool) -> Prim {
    let cc = x.apply(c);
    if let Some(s) = x.uniform() {
        if full {
            return Prim::Circle { c: cc, r: r * s };
        }
        let p0 = x.vec([a0.cos(), a0.sin()]);
        let p1 = x.vec([a1.cos(), a1.sin()]);
        let (b0, b1) = (p0[1].atan2(p0[0]), p1[1].atan2(p1[0]));
        return if x.det() < 0.0 { Prim::Arc { c: cc, r: r * s, a0: b1, a1: b0 } } else { Prim::Arc { c: cc, r: r * s, a0: b0, a1: b1 } };
    }
    ellipse_through(x, c, [r, 0.0], 1.0, if full { 0.0 } else { a0 }, if full { std::f64::consts::TAU } else { a1 })
}

/// An elliptical arc through a map, as an ellipse with the mapped conjugate axes put back into
/// principal form.
pub(crate) fn ellipse_through(x: &Xf, c: [f64; 2], major: [f64; 2], ratio: f64, t0: f64, t1: f64) -> Prim {
    let minor = [-major[1] * ratio, major[0] * ratio];
    let (u, v) = (x.vec(major), x.vec(minor));
    // Points are c + u cos t + v sin t; rotate the parameter so the axes are perpendicular.
    let uu = u[0] * u[0] + u[1] * u[1];
    let vv = v[0] * v[0] + v[1] * v[1];
    let uv = u[0] * v[0] + u[1] * v[1];
    let s = 0.5 * (2.0 * uv).atan2(uu - vv);
    let a = [u[0] * s.cos() + v[0] * s.sin(), u[1] * s.cos() + v[1] * s.sin()];
    let b = [-u[0] * s.sin() + v[0] * s.cos(), -u[1] * s.sin() + v[1] * s.cos()];
    let (la, lb) = ((a[0] * a[0] + a[1] * a[1]).sqrt(), (b[0] * b[0] + b[1] * b[1]).sqrt());
    let (maj, min, shift, flip) = if la >= lb { (a, lb, s, false) } else { (b, la, s + std::f64::consts::FRAC_PI_2, true) };
    let lmaj = la.max(lb);
    let ratio = if lmaj > 0.0 { min / lmaj } else { 1.0 };
    // The new parameter t' = t − shift; a mirrored map runs the other way round.
    let mirrored = (maj[0] * (if flip { -a[1] } else { b[1] }) - maj[1] * (if flip { -a[0] } else { b[0] })) < 0.0;
    let (mut n0, mut n1) = (t0 - shift, t1 - shift);
    if mirrored {
        (n0, n1) = (-n1, -n0);
    }
    Prim::Ellipse { c: x.apply(c), major: maj, ratio, t0: n0, t1: n1 }
}

struct Reader<'a> {
    blocks: BTreeMap<String, (Vec<Ent<'a>>, [f64; 2])>,
    out: Drawing,
}

impl<'a> Reader<'a> {
    fn left(&mut self, kind: &str) {
        *self.out.left_out.entry(kind.to_string()).or_insert(0) += 1;
    }

    fn push(&mut self, p: Prim) {
        if self.out.prims.len() < MAX_PRIMS {
            self.out.prims.push(p);
        }
    }

    fn entities(&mut self, ents: &[Ent<'a>], x: &Xf, depth: usize) {
        let mut i = 0;
        while i < ents.len() {
            let e = &ents[i];
            // A POLYLINE's VERTEX entities follow it, up to SEQEND.
            if e.kind == "POLYLINE" {
                let mut j = i + 1;
                let mut verts = Vec::new();
                while j < ents.len() && ents[j].kind == "VERTEX" {
                    verts.push(&ents[j]);
                    j += 1;
                }
                self.polyline_old(e, &verts, x);
                i = if j < ents.len() && ents[j].kind == "SEQEND" { j + 1 } else { j };
                continue;
            }
            self.entity(e, x, depth);
            i += 1;
        }
    }

    fn entity(&mut self, e: &Ent<'a>, x: &Xf, depth: usize) {
        if e.i(60).is_some_and(|v| v != 0) {
            return; // invisible
        }
        let ocs = x.then(&Xf::ocs(e.extrusion()));
        match e.kind {
            "LINE" => {
                let p = x.apply([e.fd(10, 0.0), e.fd(20, 0.0)]);
                let q = x.apply([e.fd(11, 0.0), e.fd(21, 0.0)]);
                self.push(Prim::Line(p, q));
            }
            "CIRCLE" => {
                let r = e.fd(40, 0.0);
                if r > 0.0 {
                    let p = arc_through(&ocs, [e.fd(10, 0.0), e.fd(20, 0.0)], r, 0.0, 0.0, true);
                    self.push(p);
                }
            }
            "ARC" => {
                let r = e.fd(40, 0.0);
                if r > 0.0 {
                    let (a0, a1) = (e.fd(50, 0.0).to_radians(), e.fd(51, 0.0).to_radians());
                    let p = arc_through(&ocs, [e.fd(10, 0.0), e.fd(20, 0.0)], r, a0, a1, false);
                    self.push(p);
                }
            }
            "ELLIPSE" => {
                // An ELLIPSE's points are WCS; only its parameters follow the extrusion's sense.
                let major = [e.fd(11, 0.0), e.fd(21, 0.0)];
                let ratio = e.fd(40, 1.0);
                if ratio > 0.0 && (major[0] != 0.0 || major[1] != 0.0) {
                    let (mut t0, mut t1) = (e.fd(41, 0.0), e.fd(42, std::f64::consts::TAU));
                    if e.extrusion()[2] < 0.0 {
                        // Seen from below the minor axis points the other way: t runs backwards.
                        (t0, t1) = (-t1, -t0);
                    }
                    let p = ellipse_through(x, [e.fd(10, 0.0), e.fd(20, 0.0)], major, ratio, t0, t1);
                    self.push(p);
                }
            }
            "LWPOLYLINE" => {
                let xs = e.all(10);
                let ys = e.all(20);
                let n = xs.len().min(ys.len());
                // Bulges belong to the vertex before them: walk the groups in order.
                let mut bulges = vec![0.0; n];
                let mut k: isize = -1;
                for (c, v) in &e.groups {
                    if *c == 10 {
                        k += 1;
                    } else if *c == 42 && k >= 0 && (k as usize) < n {
                        bulges[k as usize] = v.trim().parse().unwrap_or(0.0);
                    }
                }
                let pts: Vec<[f64; 2]> = (0..n).map(|i| [xs[i], ys[i]]).collect();
                let closed = e.i(70).is_some_and(|f| f & 1 != 0);
                self.polyline(&pts, &bulges, closed, &ocs);
            }
            "SPLINE" => {
                let flags = e.i(70).unwrap_or(0);
                let degree = e.i(71).unwrap_or(3).clamp(1, 25) as u32;
                let knots = e.all(40);
                let weights = e.all(41);
                let pt = |cx: i32, cy: i32| -> Vec<[f64; 2]> {
                    let xs = e.all(cx);
                    let ys = e.all(cy);
                    xs.iter().zip(&ys).map(|(a, b)| x.apply([*a, *b])).collect()
                };
                let ctrl = pt(10, 20);
                let fit = pt(11, 21);
                if ctrl.len() >= 2 || fit.len() >= 2 {
                    self.push(Prim::Spline { degree, knots, ctrl, weights, fit, closed: flags & 1 != 0 });
                }
            }
            "INSERT" => self.insert(e, x, depth),
            "POINT" | "ATTDEF" | "ATTRIB" | "SEQEND" | "VIEWPORT" => {}
            // Model space's solids are read apart (`read`); a block's are not placed by its
            // references yet.
            "3DSOLID" | "BODY" if depth > 0 => self.left(&format!("{} in a block", e.kind)),
            "3DSOLID" | "BODY" | "REGION" => {}
            kind => self.left(kind),
        }
    }

    /// A polyline's straight and bulged segments.
    fn polyline(&mut self, pts: &[[f64; 2]], bulges: &[f64], closed: bool, x: &Xf) {
        for p in polyline_prims(pts, bulges, closed, x) {
            self.push(p);
        }
    }

    fn polyline_old(&mut self, e: &Ent<'a>, verts: &[&Ent<'a>], x: &Xf) {
        let flags = e.i(70).unwrap_or(0);
        // Polyface and polygon meshes are not drawing curves.
        if flags & (16 | 64) != 0 {
            self.left("POLYLINE mesh");
            return;
        }
        let three_d = flags & 8 != 0;
        let map = if three_d { *x } else { x.then(&Xf::ocs(e.extrusion())) };
        let mut pts = Vec::new();
        let mut bulges = Vec::new();
        for v in verts {
            // Spline frame control points (flag 16) are not on the curve.
            if v.i(70).is_some_and(|f| f & 16 != 0) {
                continue;
            }
            pts.push([v.fd(10, 0.0), v.fd(20, 0.0)]);
            bulges.push(if three_d { 0.0 } else { v.fd(42, 0.0) });
        }
        self.polyline(&pts, &bulges, flags & 1 != 0, &map);
    }

    fn insert(&mut self, e: &Ent<'a>, x: &Xf, depth: usize) {
        if depth >= MAX_DEPTH {
            self.left("INSERT nested too deep");
            return;
        }
        let Some(name) = e.s(2) else { return };
        let Some((ents, base)) = self.blocks.get(name).cloned() else {
            self.left("INSERT of a missing block");
            return;
        };
        let (sx, sy) = (e.fd(41, 1.0), e.fd(42, 1.0));
        let rot = e.fd(50, 0.0).to_radians();
        let (cols, rows) = (e.i(70).unwrap_or(1).clamp(1, 10_000), e.i(71).unwrap_or(1).clamp(1, 10_000));
        let (dc, dr) = (e.fd(44, 0.0), e.fd(45, 0.0));
        if cols * rows > 100_000 {
            self.left("MINSERT too large");
            return;
        }
        let ocs = Xf::ocs(e.extrusion());
        let (c, s) = (rot.cos(), rot.sin());
        for row in 0..rows {
            for col in 0..cols {
                // In the insert's OCS: move by the array offset (in the rotated frame), rotate,
                // scale, and take the block's base point to the origin.
                let off = [col as f64 * dc, row as f64 * dr];
                let ins = [e.fd(10, 0.0) + c * off[0] - s * off[1], e.fd(20, 0.0) + s * off[0] + c * off[1]];
                let local = Xf { m: [[c * sx, -s * sy], [s * sx, c * sy]], t: [0.0, 0.0] };
                let to_base = Xf { m: Xf::ID.m, t: [-base[0], -base[1]] };
                let placed = Xf { m: Xf::ID.m, t: ins }.then(&local).then(&to_base);
                let whole = x.then(&ocs).then(&placed);
                self.entities(&ents, &whole, depth + 1);
            }
        }
    }
}

/// A polyline's straight and bulged segments (a bulge is tan(θ/4) of the arc to the next vertex).
pub(crate) fn polyline_prims(pts: &[[f64; 2]], bulges: &[f64], closed: bool, x: &Xf) -> Vec<Prim> {
    let mut out = Vec::new();
    let n = pts.len();
    if n < 2 {
        return out;
    }
    let segs = if closed { n } else { n - 1 };
    for i in 0..segs {
        let (p, q) = (pts[i], pts[(i + 1) % n]);
        let b = bulges.get(i).copied().unwrap_or(0.0);
        if b.abs() < 1e-12 || (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-12 {
            if (p[0] - q[0]).hypot(p[1] - q[1]) >= 1e-12 {
                out.push(Prim::Line(x.apply(p), x.apply(q)));
            }
            continue;
        }
        // Bulge = tan(θ/4); positive turns counter-clockwise from p to q.
        let theta = 4.0 * b.atan();
        let chord = (q[0] - p[0]).hypot(q[1] - p[1]);
        let r = chord / (2.0 * (theta / 2.0).sin().abs());
        let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
        let left = [-(q[1] - p[1]) / chord, (q[0] - p[0]) / chord];
        // The centre is on the left of p→q for a counter-clockwise turn under a half turn,
        // on the right past it; a half turn puts it on the chord.
        let d = (chord / 2.0) / (theta / 2.0).tan();
        let c = [mid[0] + left[0] * d, mid[1] + left[1] * d];
        let (ap, aq) = ((p[1] - c[1]).atan2(p[0] - c[0]), (q[1] - c[1]).atan2(q[0] - c[0]));
        let (a0, a1) = if b > 0.0 { (ap, aq) } else { (aq, ap) };
        let arc = arc_through(x, c, r, a0, a1, false);
        out.push(arc);
    }
    out
}

pub(crate) fn units_mm(insunits: i64) -> f64 {
    match insunits {
        1 => 25.4,
        2 => 304.8,
        3 => 1_609_344.0,
        5 => 10.0,
        6 => 1000.0,
        7 => 1_000_000.0,
        8 => 25.4e-6,
        9 => 25.4e-3,
        10 => 914.4,
        11 => 1e-7,
        12 => 1e-6,
        13 => 1e-3,
        14 => 100.0,
        15 => 10_000.0,
        16 => 100_000.0,
        _ => 1.0,
    }
}

fn hex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| s.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok())).collect()
}

/// The data from its ACIS header on (a data store record may carry bytes before it).
pub fn acis_start(data: &[u8]) -> &[u8] {
    [&b"ACIS BinaryFile"[..], b"ASM BinaryFile"].iter().filter_map(|m| data.windows(m.len()).position(|w| w == *m)).min().map_or(data, |i| &data[i..])
}

/// Most groups read from a binary DXF: a 64 MiB file holds fewer.
const MAX_BINARY_GROUPS: usize = 16_000_000;

/// Read a binary DXF drawing: its groups, read by DraftCraft's DXF reader (`draftcraft-dxf`,
/// R13 and later's 2-byte codes and the older 1-byte ones), go through the same reading as an
/// ASCII DXF's.
pub fn read_binary(bytes: &[u8]) -> Result<Drawing, String> {
    let tags = draftcraft_dxf::parse_with_limit(bytes, MAX_BINARY_GROUPS).map_err(|e| format!("the binary DXF can't be read ({e})"))?;
    // A value is one line in ASCII DXF; binary DXF text could hold a line break.
    let values: Vec<(i32, String)> = tags.iter().map(|t| (t.code, t.str().replace(['\r', '\n'], " "))).collect();
    Ok(read_pairs(values.iter().map(|(c, v)| (*c, v.as_str())).collect()))
}

/// Read an ASCII DXF drawing.
pub fn read(text: &str) -> Drawing {
    read_pairs(pairs(text))
}

/// Read a drawing from its DXF groups (code, value).
fn read_pairs(p: Vec<(i32, &str)>) -> Drawing {
    // Split into sections.
    let mut sections: BTreeMap<&str, Vec<(i32, &str)>> = BTreeMap::new();
    let mut i = 0;
    while i < p.len() {
        if p[i].0 == 0 && p[i].1.trim() == "SECTION" {
            let name = p.get(i + 1).filter(|(c, _)| *c == 2).map_or("", |(_, v)| v.trim());
            let mut j = i + 2;
            while j < p.len() && !(p[j].0 == 0 && p[j].1.trim() == "ENDSEC") {
                j += 1;
            }
            sections.entry(name).or_default().extend_from_slice(&p[(i + 2).min(j)..j]);
            i = j + 1;
        } else {
            i += 1;
        }
    }
    let mut out = Drawing { mm_per_unit: 1.0, ..Default::default() };
    if let Some(h) = sections.get("HEADER")
        && let Some(k) = h.iter().position(|(c, v)| *c == 9 && v.trim() == "$INSUNITS")
        && let Some(u) = h.get(k + 1).and_then(|(_, v)| v.trim().parse::<i64>().ok())
    {
        out.mm_per_unit = units_mm(u);
    }
    // Blocks: entities between BLOCK and ENDBLK, with the block's base point.
    let mut blocks = BTreeMap::new();
    if let Some(b) = sections.get("BLOCKS") {
        let ents = entities(b);
        let mut k = 0;
        while k < ents.len() {
            if ents[k].kind == "BLOCK" {
                let name = ents[k].s(2).unwrap_or("").to_string();
                let base = [ents[k].fd(10, 0.0), ents[k].fd(20, 0.0)];
                let mut j = k + 1;
                while j < ents.len() && ents[j].kind != "ENDBLK" {
                    j += 1;
                }
                // Model and paper space blocks are not referenced by inserts.
                if !name.is_empty() {
                    blocks.insert(name, (ents[k + 1..j].to_vec(), base));
                }
                k = j + 1;
            } else {
                k += 1;
            }
        }
    }
    let model: Vec<Ent> = sections.get("ENTITIES").map(|e| entities(e)).unwrap_or_default();
    // Paper space entities (group 67 = 1) are not the model.
    let model: Vec<Ent> = model.into_iter().filter(|e| e.i(67) != Some(1)).collect();
    // Solids.
    let mut store: Vec<(String, Vec<u8>)> = Vec::new();
    if let Some(ds) = sections.get("ACDSDATA") {
        for e in entities(ds).iter().filter(|e| e.kind == "ACDSRECORD") {
            let Some(h) = e.s(320) else { continue };
            let mut data = Vec::new();
            let mut ok = true;
            for (_, v) in e.groups.iter().filter(|(c, _)| *c == 310) {
                match hex(v) {
                    Some(b) => data.extend(b),
                    None => ok = false,
                }
            }
            if ok && !data.is_empty() {
                store.push((h.to_ascii_uppercase(), data));
            }
        }
    }
    for e in model.iter().filter(|e| matches!(e.kind, "3DSOLID" | "BODY")) {
        let mut sat = String::new();
        for (c, v) in &e.groups {
            match c {
                1 => {
                    if !sat.is_empty() {
                        sat.push('\n');
                    }
                    sat.push_str(v);
                }
                3 => sat.push_str(v),
                _ => {}
            }
        }
        let in_store = e.s(290) == Some("1");
        let handle = e.s(5).unwrap_or("").to_ascii_uppercase();
        if !sat.trim().is_empty() && !in_store {
            sat.push('\n');
            out.solids.push(sat.into_bytes());
        } else if let Some((_, d)) = store.iter().find(|(h, _)| *h == handle) {
            out.solids.push(acis_start(d).to_vec());
        } else {
            out.solids_missing += 1;
        }
    }
    let regions = model.iter().filter(|e| e.kind == "REGION").count();
    if regions > 0 {
        out.left_out.insert("REGION".into(), regions);
    }
    let mut r = Reader { blocks, out };
    r.entities(&model, &Xf::ID, 0);
    r.out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, PI};

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn dxf(entities: &str) -> String {
        format!("0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n")
    }

    #[test]
    fn lines_circles_and_arcs_come_in_as_drawn() {
        let d =
            read(&dxf("0\nLINE\n8\n0\n10\n0\n20\n0\n11\n10\n21\n0\n0\nCIRCLE\n10\n5\n20\n5\n40\n2\n0\nARC\n10\n0\n20\n0\n40\n3\n50\n0\n51\n90\n"));
        assert_eq!(d.prims.len(), 3);
        assert_eq!(d.prims[0], Prim::Line([0.0, 0.0], [10.0, 0.0]));
        assert_eq!(d.prims[1], Prim::Circle { c: [5.0, 5.0], r: 2.0 });
        match &d.prims[2] {
            Prim::Arc { c, r, a0, a1 } => assert!(close(c[0], 0.0) && close(*r, 3.0) && close(*a0, 0.0) && close(*a1, FRAC_PI_2), "{:?}", d.prims[2]),
            p => panic!("{p:?}"),
        }
    }

    #[test]
    fn a_mirrored_arc_comes_in_mirrored() {
        // Extrusion −Z: OCS X is −X, so the arc 0°..90° about (2, 0) is about (−2, 0) from 90° to 180°.
        let d = read(&dxf("0\nARC\n10\n2\n20\n0\n40\n1\n50\n0\n51\n90\n230\n-1\n"));
        match &d.prims[0] {
            Prim::Arc { c, r, a0, a1 } => {
                assert!(close(c[0], -2.0) && close(c[1], 0.0) && close(*r, 1.0), "{:?}", d.prims[0]);
                assert!(close(*a0, FRAC_PI_2) && close(*a1, PI), "{a0} {a1}");
            }
            p => panic!("{p:?}"),
        }
    }

    #[test]
    fn a_bulged_polyline_is_lines_and_arcs() {
        // A 10 × 10 slot end: (0,0) → (10,0) bulge 1 (half circle ccw) → (10,10) → (0,10) closed.
        let d = read(&dxf("0\nLWPOLYLINE\n90\n4\n70\n1\n10\n0\n20\n0\n10\n10\n20\n0\n42\n1\n10\n10\n20\n10\n10\n0\n20\n10\n"));
        assert_eq!(d.prims.len(), 4, "{:?}", d.prims);
        match &d.prims[1] {
            Prim::Arc { c, r, .. } => assert!(close(c[0], 10.0) && close(c[1], 5.0) && close(*r, 5.0), "{:?}", d.prims[1]),
            p => panic!("{p:?}"),
        }
    }

    #[test]
    fn blocks_are_expanded_placed_turned_and_scaled() {
        let text = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n1\n0\nENDSEC\n\
                    0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n1\n20\n0\n0\nLINE\n10\n1\n20\n0\n11\n2\n21\n0\n0\nENDBLK\n0\nENDSEC\n\
                    0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\nB\n10\n100\n20\n0\n41\n2\n42\n2\n50\n90\n0\nENDSEC\n0\nEOF\n";
        let d = read(text);
        assert!(close(d.mm_per_unit, 25.4));
        match &d.prims[0] {
            Prim::Line(p, q) => assert!(close(p[0], 100.0) && close(p[1], 0.0) && close(q[0], 100.0) && close(q[1], 2.0), "{p:?} {q:?}"),
            p => panic!("{p:?}"),
        }
    }

    #[test]
    fn solids_come_from_the_data_store_or_their_own_groups() {
        let text = "0\nSECTION\n2\nENTITIES\n0\n3DSOLID\n5\nA1\n290\n1\n0\n3DSOLID\n5\nA2\n1\nline\n3\n more\n0\nENDSEC\n\
                    0\nSECTION\n2\nACDSDATA\n0\nACDSRECORD\n320\na1\n310\n0041534D2042696E61727946696C6534\n0\nENDSEC\n0\nEOF\n";
        let d = read(text);
        assert_eq!(d.solids, vec![b"ASM BinaryFile4".to_vec(), b"line more\n".to_vec()]);
    }

    #[test]
    fn text_and_dimensions_are_counted_not_drawn() {
        let d = read(&dxf("0\nTEXT\n1\nhi\n0\nDIMENSION\n0\nMTEXT\n"));
        assert!(d.prims.is_empty());
        assert_eq!(d.left_out.values().sum::<usize>(), 3);
    }

    #[test]
    fn hostile_text_never_panics() {
        for t in [
            "",
            "0",
            "0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n42\n1e400\n10\nx\n",
            "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nA\n0\nINSERT\n2\nA\n0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nINSERT\n2\nA\n0\nENDSEC\n",
        ] {
            let _ = read(t);
        }
    }
}
