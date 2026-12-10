// Copyright (c) 2026 DraftCraft Engineering Ventures {D.E.V.} and contributors.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A drawing's 2D curves as a SolidCraft sketch on the XY plane, in millimetres.
//!
//! Ends that meet within [`JOIN_MM`] share one sketch point, so a drawn outline is a closed
//! profile that Extrude, Revolve and the other sketch features take. Lines, circles, arcs, full
//! ellipses and B-splines stay what they are (a B-spline with its own knots and weights); an
//! elliptical arc becomes the rational quadratic B-spline it is, exactly.

use serde_json::{Value, json};

use crate::dxf::Prim;

/// Ends closer than this (mm) are one point.
pub const JOIN_MM: f64 = 1e-4;

/// The sketch, and what became of the curves.
pub struct Built {
    pub sketch: Value,
    pub curves: usize,
    /// Curves with no length or size, left out.
    pub degenerate: usize,
}

struct Points {
    list: Vec<[f64; 2]>,
    /// Indices of `list` sorted along x, for joining ends.
    grid: std::collections::HashMap<(i64, i64), Vec<usize>>,
}

impl Points {
    fn key(p: [f64; 2]) -> (i64, i64) {
        ((p[0] / (JOIN_MM * 4.0)).floor() as i64, (p[1] / (JOIN_MM * 4.0)).floor() as i64)
    }

    /// The point at `p`: an existing one within [`JOIN_MM`], else a new one. Index 0 is the origin.
    fn at(&mut self, p: [f64; 2]) -> usize {
        let (kx, ky) = Self::key(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(v) = self.grid.get(&(kx + dx, ky + dy)) {
                    for &i in v {
                        let q = self.list[i];
                        if (q[0] - p[0]).hypot(q[1] - p[1]) <= JOIN_MM {
                            return i;
                        }
                    }
                }
            }
        }
        self.fresh(p)
    }

    /// A new point that is not joined (a centre, a control point).
    fn fresh(&mut self, p: [f64; 2]) -> usize {
        self.list.push(p);
        let i = self.list.len() - 1;
        self.grid.entry(Self::key(p)).or_default().push(i);
        i
    }
}

fn finite(p: &[f64; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

/// Build the sketch from curves in drawing units, `mm` millimetres each.
pub fn build(prims: &[Prim], mm: f64) -> Built {
    let s = |p: [f64; 2]| [p[0] * mm, p[1] * mm];
    // Point 0 is the sketch's fixed origin, as every SolidCraft sketch has it; drawing points are
    // not joined to it.
    let mut pts = Points { list: vec![[0.0, 0.0]], grid: Default::default() };
    let mut curves: Vec<Value> = Vec::new();
    let mut degenerate = 0;
    let mut ids = (0usize, 0usize, 0usize, 0usize, 0usize); // line, arc, circle, ellipse, spline
    for p in prims {
        match p {
            Prim::Line(a, b) => {
                let (a, b) = (s(*a), s(*b));
                if !finite(&a) || !finite(&b) || (a[0] - b[0]).hypot(a[1] - b[1]) <= JOIN_MM {
                    degenerate += 1;
                    continue;
                }
                let (ia, ib) = (pts.at(a), pts.at(b));
                ids.0 += 1;
                curves.push(json!({"id": format!("l{}", ids.0), "type": "line", "a": ia, "b": ib, "construction": false}));
            }
            Prim::Circle { c, r } => {
                let (c, r) = (s(*c), r * mm);
                if !finite(&c) || !(r.is_finite() && r > JOIN_MM) {
                    degenerate += 1;
                    continue;
                }
                let ic = pts.fresh(c);
                ids.2 += 1;
                curves.push(json!({"id": format!("c{}", ids.2), "type": "circle", "c": ic, "r": r, "construction": false}));
            }
            Prim::Arc { c, r, a0, a1 } => {
                let (c, r) = (s(*c), r * mm);
                if !finite(&c) || !(r.is_finite() && r > JOIN_MM) || !a0.is_finite() || !a1.is_finite() {
                    degenerate += 1;
                    continue;
                }
                let pa = [c[0] + r * a0.cos(), c[1] + r * a0.sin()];
                let pb = [c[0] + r * a1.cos(), c[1] + r * a1.sin()];
                if (pa[0] - pb[0]).hypot(pa[1] - pb[1]) <= JOIN_MM {
                    // A whole turn drawn as an arc is a circle.
                    let ic = pts.fresh(c);
                    ids.2 += 1;
                    curves.push(json!({"id": format!("c{}", ids.2), "type": "circle", "c": ic, "r": r, "construction": false}));
                    continue;
                }
                let ic = pts.fresh(c);
                let (ia, ib) = (pts.at(pa), pts.at(pb));
                ids.1 += 1;
                curves.push(json!({"id": format!("a{}", ids.1), "type": "arc", "c": ic, "a": ia, "b": ib, "construction": false}));
            }
            Prim::Ellipse { c, major, ratio, t0, t1 } => {
                let c = s(*c);
                let major = s(*major);
                let len = major[0].hypot(major[1]);
                if !finite(&c) || !(len.is_finite() && len > JOIN_MM) || !(ratio.is_finite() && *ratio > 0.0) {
                    degenerate += 1;
                    continue;
                }
                let span = (t1 - t0).rem_euclid(std::f64::consts::TAU);
                let full = span < 1e-9 || (std::f64::consts::TAU - span) < 1e-9;
                if full {
                    let ic = pts.fresh(c);
                    let im = pts.fresh([c[0] + major[0], c[1] + major[1]]);
                    ids.3 += 1;
                    curves.push(json!({"id": format!("e{}", ids.3), "type": "ellipse", "c": ic, "m": im, "r": len * ratio, "construction": false}));
                    continue;
                }
                // An elliptical arc, exactly: a rational quadratic B-spline of at most a quarter
                // turn of parameter per span (an ellipse is a circle under an affine map, which
                // keeps a circular arc's control points and weights). Ends joined like any curve.
                let minor = [-major[1] * ratio, major[0] * ratio];
                let at =
                    |t: f64, k: f64| [c[0] + (major[0] * t.cos() + minor[0] * t.sin()) * k, c[1] + (major[1] * t.cos() + minor[1] * t.sin()) * k];
                let spans = (span / std::f64::consts::FRAC_PI_2).ceil().clamp(1.0, 4.0) as usize;
                let step = span / spans as f64;
                let w = (step / 2.0).cos();
                let mut idx = vec![pts.at(at(*t0, 1.0))];
                let mut weights = vec![1.0];
                let mut knots = vec![0.0; 3];
                for k in 0..spans {
                    let a = t0 + step * k as f64;
                    idx.push(pts.fresh([c[0] + (at(a + step / 2.0, 1.0)[0] - c[0]) / w, c[1] + (at(a + step / 2.0, 1.0)[1] - c[1]) / w]));
                    let end = at(a + step, 1.0);
                    idx.push(if k + 1 == spans { pts.at(end) } else { pts.fresh(end) });
                    weights.extend([w, 1.0]);
                    let knot = (k + 1) as f64;
                    knots.extend(if k + 1 == spans { [knot; 3].to_vec() } else { [knot; 2].to_vec() });
                }
                ids.4 += 1;
                curves.push(json!({
                    "id": format!("s{}", ids.4), "type": "spline", "pts": idx, "control": true, "degree": 2,
                    "nurbs": {"knots": knots, "weights": weights}, "construction": false,
                }));
            }
            Prim::Spline { degree, knots, ctrl, weights, fit, closed: _ } => {
                let ctrl: Vec<[f64; 2]> = ctrl.iter().map(|p| s(*p)).collect();
                let fit: Vec<[f64; 2]> = fit.iter().map(|p| s(*p)).collect();
                let d = (*degree).clamp(1, 7) as usize;
                if ctrl.len() > d && ctrl.iter().all(finite) {
                    let n = ctrl.len();
                    let mut idx = Vec::with_capacity(n);
                    for (k, p) in ctrl.iter().enumerate() {
                        idx.push(if k == 0 || k == n - 1 { pts.at(*p) } else { pts.fresh(*p) });
                    }
                    let mut spline = json!({"type": "spline", "pts": idx, "control": true, "degree": d});
                    let knots_ok = knots.len() == n + d + 1 && knots.windows(2).all(|w| w[1] >= w[0]);
                    let weights_ok = weights.is_empty() || (weights.len() == n && weights.iter().all(|w| *w > 0.0));
                    if knots_ok && weights_ok {
                        let nurbs = if weights.is_empty() || weights.iter().all(|w| (*w - 1.0).abs() < 1e-12) {
                            json!({"knots": knots})
                        } else {
                            json!({"knots": knots, "weights": weights})
                        };
                        spline["nurbs"] = nurbs;
                    }
                    ids.4 += 1;
                    spline["id"] = json!(format!("s{}", ids.4));
                    spline["construction"] = json!(false);
                    curves.push(spline);
                } else if fit.len() >= 2 && fit.iter().all(finite) {
                    let n = fit.len();
                    let mut idx = Vec::with_capacity(n);
                    for (k, p) in fit.iter().enumerate() {
                        idx.push(if k == 0 || k == n - 1 { pts.at(*p) } else { pts.fresh(*p) });
                    }
                    ids.4 += 1;
                    curves.push(json!({"id": format!("s{}", ids.4), "type": "spline", "pts": idx, "degree": 3, "construction": false}));
                } else {
                    degenerate += 1;
                }
            }
        }
    }
    let points: Vec<Value> = pts
        .list
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i == 0 { json!({"id": "origin", "pos": [0.0, 0.0], "fixed": true}) } else { json!({"id": format!("p{i}"), "pos": p, "fixed": false}) }
        })
        .collect();
    let count = curves.len();
    let sketch = json!({
        "points": points,
        "curves": curves,
        "constraints": [],
        "counters": {"p": pts.list.len() - 1, "l": ids.0, "a": ids.1, "c": ids.2, "e": ids.3, "s": ids.4, "k": 0},
    });
    Built { sketch, curves: count, degenerate }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touching_ends_share_a_point_so_a_square_is_closed() {
        let sq = [
            Prim::Line([0.0, 0.0], [10.0, 0.0]),
            Prim::Line([10.0, 0.0], [10.0, 10.0]),
            Prim::Line([10.0, 10.0], [0.0, 10.00005 / 1.0]),
            Prim::Line([0.0, 10.0], [0.0, 0.00003]),
        ];
        let b = build(&sq, 1.0);
        assert_eq!(b.curves, 4);
        // Origin plus four corners.
        assert_eq!(b.sketch["points"].as_array().map(Vec::len), Some(5), "{}", b.sketch);
    }

    #[test]
    fn units_scale_to_millimetres() {
        let b = build(&[Prim::Circle { c: [1.0, 0.0], r: 1.0 }], 25.4);
        assert_eq!(b.sketch["curves"][0]["r"], 25.4);
        assert_eq!(b.sketch["points"][1]["pos"][0], 25.4);
    }

    /// The NURBS curve of a sketch spline at `u`, by de Boor's algorithm on homogeneous points.
    fn nurbs_at(sketch: &Value, spline: &Value, u: f64) -> [f64; 2] {
        let pos = |i: &Value| {
            let i = i.as_u64().expect("index") as usize;
            let p = &sketch["points"][i]["pos"];
            [p[0].as_f64().expect("x"), p[1].as_f64().expect("y")]
        };
        let ctrl: Vec<[f64; 2]> = spline["pts"].as_array().expect("pts").iter().map(pos).collect();
        let num = |k: &str| -> Vec<f64> { spline["nurbs"][k].as_array().expect(k).iter().map(|v| v.as_f64().expect("number")).collect() };
        let (knots, w) = (num("knots"), num("weights"));
        let p = 2;
        let n = ctrl.len();
        let k = (p..n).rev().find(|&k| knots[k] <= u).unwrap_or(p);
        let mut d: Vec<[f64; 3]> = (0..=p)
            .map(|j| {
                let i = k - p + j;
                [ctrl[i][0] * w[i], ctrl[i][1] * w[i], w[i]]
            })
            .collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = k - p + j;
                let a = (u - knots[i]) / (knots[i + p + 1 - r] - knots[i]);
                d[j] = [0, 1, 2].map(|c| (1.0 - a) * d[j - 1][c] + a * d[j][c]);
            }
        }
        [d[p][0] / d[p][2], d[p][1] / d[p][2]]
    }

    /// An elliptical arc is a rational quadratic spline exactly on the ellipse, from end to end,
    /// for arcs under a quarter turn, over several, and turned the other way round.
    #[test]
    fn an_elliptical_arc_is_an_exact_rational_spline() {
        for (major, ratio, t0, t1) in [([2.0, 0.0], 0.5, 0.0, 1.0), ([3.0, 4.0], 0.3, -2.5, 2.0), ([0.0, 5.0], 0.8, 1.0, 6.0)] {
            let b = build(&[Prim::Ellipse { c: [1.0, -1.0], major, ratio, t0, t1 }], 1.0);
            assert_eq!(b.curves, 1);
            let spline = &b.sketch["curves"][0];
            assert_eq!(spline["type"], "spline");
            assert_eq!(spline["degree"], 2);
            let last = spline["nurbs"]["knots"].as_array().and_then(|k| k.last()).and_then(Value::as_f64).expect("knots");
            let a = major[0].hypot(major[1]);
            let (ux, uy) = (major[0] / a, major[1] / a);
            for step in 0..=40 {
                let p = nurbs_at(&b.sketch, spline, last * f64::from(step) / 40.0);
                let (dx, dy) = (p[0] - 1.0, p[1] + 1.0);
                // In the ellipse's own axes: (x / a)² + (y / b)² = 1.
                let (x, y) = (dx * ux + dy * uy, -dx * uy + dy * ux);
                let on = (x / a).powi(2) + (y / (a * ratio)).powi(2);
                assert!((on - 1.0).abs() < 1e-12, "{major:?} {t0}..{t1} step {step}: {on}");
            }
            // The ends are where the arc starts and ends.
            let end = |t: f64| [1.0 + major[0] * t.cos() - major[1] * ratio * t.sin(), -1.0 + major[1] * t.cos() + major[0] * ratio * t.sin()];
            for (u, t) in [(0.0, t0), (last, t1)] {
                let (p, q) = (nurbs_at(&b.sketch, spline, u), end(t));
                assert!((p[0] - q[0]).hypot(p[1] - q[1]) < 1e-12, "{p:?} != {q:?}");
            }
        }
    }

    #[test]
    fn degenerate_curves_are_left_out() {
        let b = build(&[Prim::Line([1.0, 1.0], [1.0, 1.0]), Prim::Circle { c: [0.0, 0.0], r: 0.0 }, Prim::Line([f64::NAN, 0.0], [1.0, 0.0])], 1.0);
        assert_eq!((b.curves, b.degenerate), (0, 3));
    }
}
