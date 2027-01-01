//! What's erased, taken out for good: a flattened export's erased areas have
//! nothing left under them, not text, lines, fills or picture pixels.
//!
//! `erase` rewrites the content of each page with an erased area, going
//! through everything it draws (forms, patterns, soft masks and all) and
//! leaving out what's inside: glyphs (the text after them placed afresh), lines cut where they cross the outline, fills
//! and clips with the area cut out of them, pictures with those pixels blank.
//! Anything the area doesn't touch is copied byte for byte. PDFium then checks
//! the result: nothing drawn or readable inside, nothing changed outside. A
//! page that can't be done cleanly becomes a picture of itself; if even that
//! fails, so does the export. The white over the area is drawn afterwards, as
//! any markup is.

use crate::render::ViewToUser;
use egui::Pos2;
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use pdfium_render::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

type P = [f64; 2];

// ---------------------------------------------------------------------------
// Geometry

/// A PDF matrix: `[x y 1]` times it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct M([f64; 6]);

const ID: M = M([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

impl M {
    fn at(&self, p: P) -> P {
        let m = &self.0;
        [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]
    }
    /// This, then `n`.
    fn then(&self, n: &M) -> M {
        let (a, b) = (&self.0, &n.0);
        M([
            a[0] * b[0] + a[1] * b[2],
            a[0] * b[1] + a[1] * b[3],
            a[2] * b[0] + a[3] * b[2],
            a[2] * b[1] + a[3] * b[3],
            a[4] * b[0] + a[5] * b[2] + b[4],
            a[4] * b[1] + a[5] * b[3] + b[5],
        ])
    }
    fn inverse(&self) -> Option<M> {
        let m = &self.0;
        let det = m[0] * m[3] - m[1] * m[2];
        if !(det.abs() > 1e-14 && det.is_finite()) {
            return None;
        }
        Some(M([m[3] / det, -m[1] / det, -m[2] / det, m[0] / det, (m[2] * m[5] - m[3] * m[4]) / det, (m[1] * m[4] - m[0] * m[5]) / det]))
    }
    /// The most it stretches a length.
    fn stretch(&self) -> f64 {
        let m = &self.0;
        m[0].hypot(m[1]).max(m[2].hypot(m[3]))
    }
}

type Box4 = [f64; 4];

fn box_of(pts: impl IntoIterator<Item = P>) -> Box4 {
    pts.into_iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
}

fn meet(a: &Box4, b: &Box4, by: f64) -> bool {
    a[0] <= b[2] + by && b[0] <= a[2] + by && a[1] <= b[3] + by && b[1] <= a[3] + by
}

fn corners(b: Box4) -> [P; 4] {
    [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]
}

/// A convex piece of an erased area, in PDF page space.
#[derive(Clone, Debug)]
struct Hull {
    pts: Vec<P>,
    /// Outward normals and offsets: inside where `n·p <= c` for all.
    planes: Vec<[f64; 3]>,
    bb: Box4,
}

/// Erased areas reach this much past their outlines, so what's right on one goes.
const EPS: f64 = 0.01;

impl Hull {
    /// From a convex outline, either way round.
    fn new(mut pts: Vec<P>) -> Option<Hull> {
        pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
        while pts.len() > 1 && (pts[0][0] - pts[pts.len() - 1][0]).abs() < 1e-9 && (pts[0][1] - pts[pts.len() - 1][1]).abs() < 1e-9 {
            pts.pop();
        }
        if pts.len() < 3 {
            return None;
        }
        if area(&pts) < 0.0 {
            pts.reverse();
        }
        let planes: Vec<[f64; 3]> = (0..pts.len())
            .filter_map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let l = dx.hypot(dy);
                (l > 1e-9).then(|| {
                    let n = [dy / l, -dx / l];
                    [n[0], n[1], n[0] * a[0] + n[1] * a[1] + EPS]
                })
            })
            .collect();
        let bb = box_of(pts.iter().copied());
        (planes.len() >= 3).then_some(Hull { bb: [bb[0] - EPS, bb[1] - EPS, bb[2] + EPS, bb[3] + EPS], pts, planes })
    }

    /// How far `p` is outside (negative: inside), about.
    fn off(&self, p: P) -> f64 {
        self.planes.iter().map(|n| n[0] * p[0] + n[1] * p[1] - n[2]).fold(f64::MIN, f64::max)
    }
}

fn area(p: &[P]) -> f64 {
    (0..p.len()).map(|i| p[i][0] * p[(i + 1) % p.len()][1] - p[(i + 1) % p.len()][0] * p[i][1]).sum::<f64>() / 2.0
}

fn convex(p: &[P]) -> bool {
    let n = p.len();
    let mut turn = 0.0f64;
    let (mut pos, mut neg) = (false, false);
    for i in 0..n {
        let (a, b, c) = (p[i], p[(i + 1) % n], p[(i + 2) % n]);
        let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
        let x = u[0] * v[1] - u[1] * v[0];
        pos |= x > 1e-9;
        neg |= x < -1e-9;
        turn += x.atan2(u[0] * v[0] + u[1] * v[1]);
    }
    // (Once round: a star turns the same way all along, but twice.)
    !(pos && neg) && turn.abs() < 7.0
}

/// An outline, any shape (filled as PDFium fills it, by winding), as convex pieces,
/// and whether its sides nowhere cross.
fn hulls(p: &[P]) -> (Vec<Hull>, bool) {
    if p.len() < 3 || p.iter().flatten().any(|v| !v.is_finite()) {
        return (Vec::new(), false);
    }
    if convex(p) {
        return (Hull::new(p.to_vec()).into_iter().collect(), true);
    }
    let mut simple = true;
    let n = p.len();
    let edge = |i: usize| (p[i], p[(i + 1) % n]);
    let mut ys: Vec<f64> = p.iter().map(|q| q[1]).collect();
    for i in 0..n {
        for j in i + 1..n {
            let ((a, b), (c, d)) = (edge(i), edge(j));
            let (r, s) = ([b[0] - a[0], b[1] - a[1]], [d[0] - c[0], d[1] - c[1]]);
            let det = r[0] * s[1] - r[1] * s[0];
            if det.abs() < 1e-12 {
                // (Side by side: apart, unless on one line.)
                let on = (c[0] - a[0]) * r[1] - (c[1] - a[1]) * r[0];
                simple &= on.abs() > 1e-6 || j == i + 1 || (i == 0 && j == n - 1) || !meet(&box_of([a, b]), &box_of([c, d]), 1e-6);
                continue;
            }
            let t = ((c[0] - a[0]) * s[1] - (c[1] - a[1]) * s[0]) / det;
            let u = ((c[0] - a[0]) * r[1] - (c[1] - a[1]) * r[0]) / det;
            if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                ys.push(a[1] + t * r[1]);
                simple &= j == i + 1 || (i == 0 && j == n - 1);
            }
        }
    }
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let mut out = Vec::new();
    for w in ys.windows(2) {
        let (y0, y1) = (w[0], w[1]);
        let mid = (y0 + y1) / 2.0;
        let x_at = |i: usize, y: f64| {
            let (a, b) = edge(i);
            a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
        };
        let mut cross: Vec<(usize, i32)> = (0..n)
            .filter_map(|i| {
                let (a, b) = edge(i);
                if (a[1] <= mid) == (b[1] <= mid) {
                    None
                } else {
                    Some((i, if b[1] > a[1] { 1 } else { -1 }))
                }
            })
            .collect();
        cross.sort_by(|a, b| x_at(a.0, mid).total_cmp(&x_at(b.0, mid)));
        let mut wind = 0;
        let mut from = None;
        for (i, d) in cross {
            let was = wind;
            wind += d;
            if was == 0 {
                from = Some(i);
            } else if wind == 0 {
                if let Some(l) = from.take() {
                    out.extend(Hull::new(vec![[x_at(l, y0), y0], [x_at(i, y0), y0], [x_at(i, y1), y1], [x_at(l, y1), y1]]));
                }
            }
        }
    }
    (out, simple)
}

/// Everything erased on one page.
struct Zone {
    hulls: Vec<Hull>,
    /// The outlines as they are, if none crosses itself; and whether they're clear of each other.
    whole: Option<Vec<Vec<P>>>,
    apart: bool,
    bb: Box4,
}

impl Zone {
    fn new(outlines: &[Vec<P>]) -> Zone {
        let mut whole = Vec::new();
        let (mut simple, mut apart) = (true, true);
        let mut all: Vec<Hull> = Vec::new();
        for p in outlines {
            let (h, one) = hulls(p);
            if h.is_empty() {
                continue;
            }
            simple &= one;
            apart &= !whole.iter().any(|w: &Vec<P>| meet(&box_of(w.iter().copied()), &box_of(p.iter().copied()), 0.01));
            let mut p = p.clone();
            if area(&p) < 0.0 {
                p.reverse();
            }
            whole.push(p);
            all.extend(h);
        }
        let hulls = all;
        let bb = box_of(hulls.iter().flat_map(|h| [[h.bb[0], h.bb[1]], [h.bb[2], h.bb[3]]]));
        Zone { hulls, whole: Some(whole).filter(|_| simple), apart, bb }
    }
    fn off(&self, p: P) -> f64 {
        let mut off = f64::MAX;
        for h in &self.hulls {
            // (As far as its box is, at least.)
            let far = (h.bb[0] - p[0]).max(p[0] - h.bb[2]).max(h.bb[1] - p[1]).max(p[1] - h.bb[3]);
            if far.max(0.0) < off || (far <= 0.0 && off <= 0.0) {
                off = off.min(h.off(p));
            }
        }
        off
    }
    /// Whether `p` and all `by` round it is inside, whichever pieces it's in.
    fn deep(&self, p: P, by: f64) -> bool {
        let off = self.off(p);
        off <= -by
            || off <= 0.0
                && (0..12).map(|i| (i as f64 * std::f64::consts::TAU / 12.0).sin_cos()).all(|(s, c)| self.off([p[0] + by * c, p[1] + by * s]) <= 0.0)
    }
    /// The pixels, row by row, of a picture `[w, h]` under `ctm` that are all in the zone
    /// (one partly outside is seen there), whichever of its pieces they're in.
    fn blank(&self, [w, h]: [usize; 2], ctm: &M) -> Vec<Vec<std::ops::Range<usize>>> {
        // Each row is looked at along this many lines.
        const LINES: usize = 4;
        let to = |x: f64, y: f64| ctm.at([x / w as f64, 1.0 - y / h as f64]);
        let step = [ctm.0[0] / w as f64, ctm.0[1] / w as f64];
        // Which rows a piece can be in.
        let rows: Vec<[f64; 2]> = self
            .hulls
            .iter()
            .map(|hull| {
                let Some(inv) = ctm.inverse() else { return [0.0, h as f64] };
                let v = |p: &P| (1.0 - inv.at(*p)[1]) * h as f64;
                hull.pts.iter().map(v).fold([f64::MAX, f64::MIN], |a, y| [a[0].min(y), a[1].max(y)])
            })
            .collect();
        let mut runs: Vec<[f64; 2]> = Vec::new();
        (0..h)
            .map(|j| {
                let mut row: Vec<std::ops::Range<usize>> = Vec::new();
                for l in 0..LINES {
                    let y = j as f64 + (l as f64 + 0.5) / LINES as f64;
                    let p = to(0.0, y);
                    runs.clear();
                    for (hull, at) in self.hulls.iter().zip(&rows) {
                        if y < at[0] - 0.1 || y > at[1] + 0.1 {
                            continue;
                        }
                        let (mut a, mut b) = (0.0f64, w as f64);
                        for n in &hull.planes {
                            let d = n[0] * p[0] + n[1] * p[1] - n[2];
                            let k = n[0] * step[0] + n[1] * step[1];
                            if k.abs() < 1e-12 {
                                if d > 0.0 {
                                    b = -1.0;
                                }
                            } else if k > 0.0 {
                                b = b.min(-d / k);
                            } else {
                                a = a.max(-d / k);
                            }
                        }
                        if a < b {
                            runs.push([a, b]);
                        }
                    }
                    runs.sort_by(|a, b| a[0].total_cmp(&b[0]));
                    let mut line: Vec<std::ops::Range<usize>> = Vec::new();
                    let mut add = |[a, b]: [f64; 2]| {
                        let (a, b) = ((a - 0.02).ceil().max(0.0) as usize, (b + 0.02).floor().max(0.0) as usize);
                        if a < b.min(w) {
                            line.push(a..b.min(w));
                        }
                    };
                    let mut on: Option<[f64; 2]> = None;
                    for r in &runs {
                        match &mut on {
                            Some(o) if r[0] <= o[1] + 0.02 => o[1] = o[1].max(r[1]),
                            _ => on.replace(*r).into_iter().for_each(&mut add),
                        }
                    }
                    on.into_iter().for_each(&mut add);
                    row = if l == 0 { line } else { both(&row, &line) };
                    if row.is_empty() {
                        break;
                    }
                }
                row
            })
            .collect()
    }

    /// Whether any of a convex outline may be inside.
    fn meets(&self, q: &[P]) -> bool {
        let b = box_of(q.iter().copied());
        meet(&b, &self.bb, 0.0) && self.hulls.iter().any(|h| meet(&b, &h.bb, 0.0) && !h.planes.iter().any(|n| q.iter().all(|p| n[0] * p[0] + n[1] * p[1] > n[2])))
    }
    /// About how much of a parallelogram (its corners in order) is inside.
    fn share(&self, q: &[P; 4]) -> f64 {
        const N: usize = 6;
        let mut k = 0;
        for i in 0..N {
            for j in 0..N {
                let (u, v) = ((i as f64 + 0.5) / N as f64, (j as f64 + 0.5) / N as f64);
                let p = [q[0][0] + (q[1][0] - q[0][0]) * u + (q[3][0] - q[0][0]) * v, q[0][1] + (q[1][1] - q[0][1]) * u + (q[3][1] - q[0][1]) * v];
                k += (self.off(p) <= 0.0) as usize;
            }
        }
        k as f64 / (N * N) as f64
    }
}

/// `poly` (in the space `m` takes to the page's) on one side of a plane.
fn half(poly: &[P], m: &M, n: &[f64; 3], inside: bool) -> Vec<P> {
    let d = |p: P| {
        let q = m.at(p);
        let d = n[0] * q[0] + n[1] * q[1] - n[2];
        if inside { -d } else { d }
    };
    let mut out = Vec::with_capacity(poly.len() + 4);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (da, db) = (d(a), d(b));
        if da >= 0.0 {
            out.push(a);
        }
        if (da > 0.0 && db < 0.0) || (da < 0.0 && db > 0.0) {
            let t = da / (da - db);
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    // (Nothing but points on the line itself: nothing.)
    if out.len() < 3 || out.iter().all(|p| d(*p) < 1e-9) { Vec::new() } else { out }
}

/// The ends of an outline that's no wider than a line, on the page.
fn flat(poly: &[P], m: &M) -> Option<[P; 2]> {
    let on: Vec<P> = poly.iter().map(|p| m.at(*p)).collect();
    let far = |from: P| (0..on.len()).max_by(|i, j| (on[*i][0] - from[0]).hypot(on[*i][1] - from[1]).total_cmp(&(on[*j][0] - from[0]).hypot(on[*j][1] - from[1])));
    let a = far(*on.first()?)?;
    let b = far(on[a])?;
    let (dx, dy) = (on[b][0] - on[a][0], on[b][1] - on[a][1]);
    let len = dx.hypot(dy);
    (len > 0.0 && on.iter().all(|p| ((p[0] - on[a][0]) * dy - (p[1] - on[a][1]) * dx).abs() <= 1e-4 * len)).then(|| [poly[a], poly[b]])
}

/// A box as thin as a line, cut across whichever way the zone's edge slants: its pieces are
/// boxes too, or they'd be drawn fainter. `None`: it isn't one.
fn cut_bar(poly: &[P], m: &M, zone: &Zone) -> Option<Vec<Vec<P>>> {
    let &[a, b, c, d] = poly else { return None };
    let [a, b, c, d] = [a, b, c, d].map(|p| m.at(p));
    let square = |p: P, q: P| (p[0] - q[0]).abs() < 1e-6 || (p[1] - q[1]).abs() < 1e-6;
    let long = |p: P, q: P| (p[0] - q[0]).hypot(p[1] - q[1]);
    if !(square(a, b) && square(b, c) && square(c, d) && square(d, a)) || long(a, b).min(long(b, c)) >= 1.5 {
        return None;
    }
    // Along its two long sides (and between them): what's clear of the zone on all.
    let sides = if long(a, b) >= long(b, c) { [poly[0], poly[1], poly[3], poly[2]] } else { [poly[1], poly[2], poly[0], poly[3]] };
    let on = |p: P, q: P, t: f64| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
    let mut left: Vec<[f64; 2]> = vec![[0.0, 1.0]];
    for t in [0.0, 0.5, 1.0] {
        let (p, q) = (on(sides[0], sides[2], t), on(sides[1], sides[3], t));
        let l = long(p, q);
        let clear: Vec<[f64; 2]> = cut_line(&[p, q], false, true, m, zone).iter().map(|r| [long(p, r.0[0]) / l, long(p, r.0[r.0.len() - 1]) / l]).collect();
        left = left.iter().flat_map(|a| clear.iter().map(|b| [a[0].max(b[0]), a[1].min(b[1])])).filter(|r| r[1] - r[0] > 1e-9).collect();
    }
    if left.len() == 1 && left[0] == [0.0, 1.0] {
        return Some(vec![poly.to_vec()]);
    }
    Some(left.iter().map(|r| vec![on(sides[0], sides[1], r[0]), on(sides[0], sides[1], r[1]), on(sides[2], sides[3], r[1]), on(sides[2], sides[3], r[0])]).collect())
}

/// `poly` with the zone as holes in it, wound the other way, to be filled on its own:
/// one shape still, with no seams. Only where all of the zone that meets it is well inside.
fn holed(poly: &[P], m: &M, zone: &Zone) -> Option<Vec<Vec<P>>> {
    let (whole, inv) = (zone.whole.as_ref().filter(|_| zone.apart)?, m.inverse()?);
    let on: Vec<P> = poly.iter().map(|p| m.at(*p)).collect();
    if !convex(&on) {
        return None;
    }
    let (hull, b) = (Hull::new(on.clone())?, box_of(on.iter().copied()));
    let mut out = vec![poly.to_vec()];
    for w in whole.iter().filter(|w| meet(&box_of(w.iter().copied()), &b, 0.0)) {
        if w.iter().any(|p| hull.off(*p) > -0.01) {
            return None;
        }
        let mut hole: Vec<P> = w.iter().map(|p| inv.at(*p)).collect();
        if (area(&hole) > 0.0) == (area(poly) > 0.0) {
            hole.reverse();
        }
        out.push(hole);
    }
    (out.len() > 1).then_some(out)
}

/// A closed outline without what's in the zone: pieces that wind as it did
/// (filled together, either rule, they look like it with the zone cut out).
fn cut_fill(poly: Vec<P>, m: &M, zone: &Zone) -> Vec<Vec<P>> {
    // One with nothing between its sides is drawn as a line, and cut as one (a box still a box: they're drawn bolder).
    if let Some([a, b]) = flat(&poly, m) {
        let pieces = cut_line(&[a, b], false, true, m, zone);
        return if pieces.len() == 1 && pieces[0].0 == [a, b] { vec![poly] } else { pieces.into_iter().map(|p| if poly.len() == 4 { vec![p.0[0], p.0[1], p.0[1], p.0[0]] } else { p.0 }).collect() };
    }
    // (Each piece with where it is on the page.)
    let placed = |poly: Vec<P>| {
        let b = box_of(poly.iter().map(|p| m.at(*p)));
        (poly, b)
    };
    let mut left = vec![placed(poly)];
    let mut next = Vec::new();
    for h in &zone.hulls {
        if !left.iter().any(|(_, b)| meet(b, &h.bb, 0.0)) {
            continue;
        }
        for (poly, b) in left.drain(..) {
            let beside = |n: &[f64; 3]| {
                poly.iter().all(|p| {
                    let p = m.at(*p);
                    n[0] * p[0] + n[1] * p[1] >= n[2]
                })
            };
            if !meet(&b, &h.bb, 0.0) || h.planes.iter().any(beside) {
                next.push((poly, b));
                continue;
            }
            let mut rest = poly;
            for n in &h.planes {
                let out = half(&rest, m, n, false);
                if !out.is_empty() {
                    next.push(placed(out));
                }
                rest = half(&rest, m, n, true);
                if rest.is_empty() {
                    break;
                }
            }
        }
        std::mem::swap(&mut left, &mut next);
        if left.is_empty() {
            break;
        }
    }
    left.into_iter().map(|p| p.0).collect()
}

/// A line's pieces outside the zone, each with how far along it starts. A
/// closed one cut anywhere comes back as open pieces, joined across its start
/// if `join` (dashes start afresh there).
fn cut_line(pts: &[P], closed: bool, join: bool, m: &M, zone: &Zone) -> Vec<(Vec<P>, f64, bool)> {
    let mut line = pts.to_vec();
    if closed {
        line.push(pts[0]);
    }
    let mut out: Vec<(Vec<P>, f64, bool)> = Vec::new();
    let mut run: Vec<P> = Vec::new();
    let (mut start, mut far, mut cut) = (0.0, 0.0, false);
    if line.len() == 1 {
        return if zone.off(m.at(line[0])) <= 0.0 { Vec::new() } else { vec![(line, 0.0, closed)] };
    }
    for w in line.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (pa, pb) = (m.at(a), m.at(b));
        let len = (b[0] - a[0]).hypot(b[1] - a[1]);
        // The stretches of it inside.
        let mut gone: Vec<(f64, f64)> = Vec::new();
        for h in &zone.hulls {
            let (mut t0, mut t1) = (0.0f64, 1.0f64);
            for n in &h.planes {
                let (da, db) = (n[0] * pa[0] + n[1] * pa[1] - n[2], n[0] * pb[0] + n[1] * pb[1] - n[2]);
                if da > 0.0 && db > 0.0 {
                    t1 = -1.0;
                    break;
                }
                if da > 0.0 {
                    t0 = t0.max(da / (da - db));
                } else if db > 0.0 {
                    t1 = t1.min(da / (da - db));
                }
            }
            if t0 <= t1 {
                gone.push((t0, t1));
            }
        }
        gone.sort_by(|a, b| a.0.total_cmp(&b.0));
        let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        let mut t = 0.0;
        for (t0, t1) in gone.into_iter().chain([(2.0, 2.0)]) {
            if t0 > t {
                if run.is_empty() {
                    run.push(at(t));
                    start = far + t * len;
                }
                run.push(at(t0.min(1.0)));
            }
            if t0 <= 1.0 {
                cut = true;
                if run.len() > 1 {
                    out.push((std::mem::take(&mut run), start, false));
                }
                run.clear();
                t = t.max(t1);
            }
            if t >= 1.0 {
                break;
            }
        }
        far += len;
    }
    if run.len() > 1 {
        out.push((run, start, false));
    }
    if closed && !cut {
        return vec![(pts.to_vec(), 0.0, true)];
    }
    if closed && out.len() > 1 && out[0].1 == 0.0 && out.last().is_some_and(|l| l.0.last() == Some(&pts[0])) {
        if join {
            let first = out.remove(0);
            if let Some(l) = out.last_mut() {
                l.0.extend_from_slice(&first.0[1..]);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Reading content

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Name(Vec<u8>),
    Str(Vec<u8>),
    Arr(Vec<Tok>),
    Dict(Vec<(Vec<u8>, Tok)>),
    Word(Vec<u8>),
}

impl Tok {
    fn num(&self) -> Option<f64> {
        if let Tok::Num(n) = self { Some(*n) } else { None }
    }
}

fn space(c: u8) -> bool {
    matches!(c, 0 | 9 | 10 | 12 | 13 | 32)
}
fn delim(c: u8) -> bool {
    matches!(c, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}
fn hex(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

impl Lexer<'_> {
    fn skip(&mut self) {
        while let Some(&c) = self.s.get(self.i) {
            if c == b'%' {
                while self.s.get(self.i).is_some_and(|c| *c != 10 && *c != 13) {
                    self.i += 1;
                }
            } else if space(c) {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn next(&mut self, depth: usize) -> Option<Tok> {
        self.skip();
        let c = *self.s.get(self.i)?;
        let at = |i: usize| self.s.get(i).copied();
        Some(match c {
            b'/' => {
                self.i += 1;
                let mut n = Vec::new();
                while let Some(c) = self.s.get(self.i).copied().filter(|c| !space(*c) && !delim(*c)) {
                    let esc = (c == b'#').then(|| Some(hex(*self.s.get(self.i + 1)?)? * 16 + hex(*self.s.get(self.i + 2)?)?)).flatten();
                    n.push(esc.unwrap_or(c));
                    self.i += if esc.is_some() { 3 } else { 1 };
                }
                Tok::Name(n)
            }
            b'(' => self.string(),
            b'<' if at(self.i + 1) == Some(b'<') => {
                self.i += 2;
                let mut d = Vec::new();
                loop {
                    if depth >= 32 {
                        break;
                    }
                    self.skip();
                    if self.s.get(self.i).is_none() {
                        break;
                    }
                    if self.s[self.i] == b'>' {
                        self.i += if self.s.get(self.i + 1) == Some(&b'>') { 2 } else { 1 };
                        break;
                    }
                    let Some(Tok::Name(k)) = self.next(depth + 1) else { continue };
                    self.skip();
                    if self.s.get(self.i) == Some(&b'>') && self.s.get(self.i + 1) == Some(&b'>') {
                        continue;
                    }
                    let Some(v) = self.next(depth + 1) else { break };
                    d.push((k, v));
                }
                Tok::Dict(d)
            }
            b'<' => {
                self.i += 1;
                let mut v = Vec::new();
                let mut hi = None;
                while let Some(&c) = self.s.get(self.i) {
                    self.i += 1;
                    if c == b'>' {
                        break;
                    }
                    if let Some(d) = hex(c) {
                        match hi.take() {
                            Some(h) => v.push(h * 16 + d),
                            None => hi = Some(d),
                        }
                    }
                }
                v.extend(hi.map(|h| h * 16));
                Tok::Str(v)
            }
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                loop {
                    if depth >= 32 {
                        break;
                    }
                    self.skip();
                    match self.s.get(self.i) {
                        None => break,
                        Some(b']') => {
                            self.i += 1;
                            break;
                        }
                        _ => a.extend(self.next(depth + 1)),
                    }
                }
                Tok::Arr(a)
            }
            c if delim(c) => {
                self.i += 1;
                Tok::Word(vec![c])
            }
            _ => {
                let from = self.i;
                while self.s.get(self.i).is_some_and(|c| !space(*c) && !delim(*c)) {
                    self.i += 1;
                }
                let w = &self.s[from..self.i];
                match number(w) {
                    Some(n) => Tok::Num(n),
                    None => Tok::Word(w.to_vec()),
                }
            }
        })
    }

    fn string(&mut self) -> Tok {
        self.i += 1;
        let (mut v, mut deep) = (Vec::new(), 1);
        while let Some(&c) = self.s.get(self.i) {
            self.i += 1;
            match c {
                b'(' => {
                    deep += 1;
                    v.push(c);
                }
                b')' => {
                    deep -= 1;
                    if deep == 0 {
                        break;
                    }
                    v.push(c);
                }
                b'\\' => {
                    let Some(&e) = self.s.get(self.i) else { break };
                    self.i += 1;
                    match e {
                        b'n' => v.push(10),
                        b'r' => v.push(13),
                        b't' => v.push(9),
                        b'b' => v.push(8),
                        b'f' => v.push(12),
                        b'0'..=b'7' => {
                            let mut n = (e - b'0') as u32;
                            for _ in 0..2 {
                                match self.s.get(self.i) {
                                    Some(d @ b'0'..=b'7') => {
                                        n = n * 8 + (d - b'0') as u32;
                                        self.i += 1;
                                    }
                                    _ => break,
                                }
                            }
                            v.push(n as u8);
                        }
                        13 => {
                            if self.s.get(self.i) == Some(&10) {
                                self.i += 1;
                            }
                        }
                        10 => {}
                        e => v.push(e),
                    }
                }
                c => v.push(c),
            }
        }
        Tok::Str(v)
    }
}

fn number(w: &[u8]) -> Option<f64> {
    let first = *w.first()?;
    if !(first.is_ascii_digit() || matches!(first, b'+' | b'-' | b'.')) || !w.iter().any(u8::is_ascii_digit) {
        return None;
    }
    let s = std::str::from_utf8(w).ok()?;
    s.parse().ok().or_else(|| {
        // Written badly (`--5`, `1.2.3`, `5-3`): as much as makes a number.
        let neg = s.starts_with('-');
        let s = s.trim_start_matches(['-', '+']);
        let mut dot = false;
        let end = s.find(|c: char| if c == '.' { std::mem::replace(&mut dot, true) } else { !c.is_ascii_digit() }).unwrap_or(s.len());
        s[..end].parse::<f64>().ok().map(|v| if neg { -v } else { v })
    })
}

/// One operation: its operator, operands, and where it's written.
struct Op {
    name: Vec<u8>,
    args: Vec<Tok>,
    at: std::ops::Range<usize>,
    /// An inline image's data.
    data: Option<std::ops::Range<usize>>,
}

/// A stream's operations, in turn.
struct Ops<'a>(Lexer<'a>);

impl Iterator for Ops<'_> {
    type Item = Op;
    fn next(&mut self) -> Option<Op> {
        let l = &mut self.0;
        l.skip();
        let from = l.i;
        let mut args = Vec::new();
        loop {
            let t = l.next(0)?;
            let Tok::Word(name) = t else {
                args.push(t);
                continue;
            };
            if matches!(name.as_slice(), b"true" | b"false" | b"null") {
                args.push(Tok::Word(name));
                continue;
            }
            if name != b"BI" {
                return Some(Op { name, args, at: from..l.i, data: None });
            }
            // An inline image: its keys, then its data up to an EI on its own.
            let mut d = Vec::new();
            loop {
                match l.next(0)? {
                    Tok::Name(k) => d.push((k, l.next(0)?)),
                    Tok::Word(w) if w == b"ID" => break,
                    _ => {}
                }
            }
            let start = (l.i + 1).min(l.s.len());
            // Unfiltered, its length is known; otherwise the first EI that content follows.
            let mut i = start + raw_length(&d).unwrap_or(0);
            let end = loop {
                let at = i + l.s.get(i..)?.windows(2).position(|w| w == b"EI")?;
                let clear = |c: Option<&u8>| c.is_none_or(|c| space(*c));
                let text = l.s[at + 2..].iter().take(12).all(|c| (32..127).contains(c) || matches!(c, 9 | 10 | 13));
                if (at == start || space(l.s[at - 1]) || raw_length(&d).is_some()) && clear(l.s.get(at + 2)) && text {
                    break at;
                }
                i = at + 2;
            };
            l.i = end + 2;
            return Some(Op { name, args: vec![Tok::Dict(d)], at: from..l.i, data: Some(start..end) });
        }
    }
}

/// The operations `content` holds that name something, as far as it can be read, however broken.
pub(crate) fn operations(content: &[u8]) -> Vec<lopdf::content::Operation> {
    let object = |t: Tok| match t {
        Tok::Name(n) => Object::Name(n),
        Tok::Num(n) => Object::Real(n),
        _ => Object::Null,
    };
    Ops(Lexer { s: content, i: 0 })
        .filter(|o| matches!(o.name.as_slice(), b"Do" | b"scn" | b"SCN" | b"gs" | b"Tf"))
        .map(|o| lopdf::content::Operation::new(&String::from_utf8_lossy(&o.name), o.args.into_iter().map(object).collect()))
        .collect()
}

fn inline_key<'a>(d: &'a [(Vec<u8>, Tok)], long: &str, short: &str) -> Option<&'a Tok> {
    d.iter().find(|(k, _)| k == long.as_bytes() || k == short.as_bytes()).map(|(_, v)| v)
}

fn raw_length(d: &[(Vec<u8>, Tok)]) -> Option<usize> {
    if inline_key(d, "Filter", "F").is_some() {
        return None;
    }
    let n = |l, s| inline_key(d, l, s).and_then(Tok::num).filter(|v| (0.0..1e6).contains(v)).map(|v| v as usize);
    let (w, h) = (n("Width", "W")?, n("Height", "H")?);
    let mask = inline_key(d, "ImageMask", "IM") == Some(&Tok::Word(b"true".to_vec()));
    let bits = if mask { 1 } else { n("BitsPerComponent", "BPC")? };
    let parts = match inline_key(d, "ColorSpace", "CS") {
        None if mask => 1,
        Some(Tok::Name(c)) => match c.as_slice() {
            b"G" | b"DeviceGray" => 1,
            b"RGB" | b"DeviceRGB" => 3,
            b"CMYK" | b"DeviceCMYK" => 4,
            _ => return None,
        },
        Some(Tok::Arr(_)) => 1,
        _ => return None,
    };
    Some((w * bits * parts).div_ceil(8) * h)
}

// ---------------------------------------------------------------------------
// Fonts: how far each character moves along

struct Font {
    /// By code (simple fonts, one byte) or CID (composite, two bytes); `None`: not known.
    widths: HashMap<u32, f64>,
    default: Option<f64>,
    wide: bool,
    /// What its characters can't be told apart or placed by.
    unknown: bool,
    /// PDFium takes its widths as whole thousandths.
    whole: bool,
    /// The box its characters are in, in ems: from the baseline.
    ink: [f64; 2],
    /// Its characters are drawings of the PDF's own (Type 3).
    drawn: bool,
    /// Type 3 characters' own boxes, where they say: left, bottom, right, top, in ems.
    boxes: HashMap<u32, Box4>,
}

impl Font {
    fn width(&self, code: u32) -> Option<f64> {
        self.widths.get(&code).copied().or(self.default)
    }
}

include!("redact_widths.rs");

fn name_of(d: &Dictionary, k: &[u8], doc: &Document) -> Vec<u8> {
    d.get_deref(k, doc).ok().and_then(|n| n.as_name().ok()).unwrap_or_default().to_vec()
}

fn nums(o: Option<&Object>, doc: &Document) -> Vec<f64> {
    let Some(Object::Array(a)) = o.and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) else { return Vec::new() };
    a.iter().map(|v| doc.dereference(v).ok().and_then(|(_, v)| v.as_float_f64().ok()).unwrap_or(0.0)).collect()
}

fn font(d: &Dictionary, doc: &Document) -> Font {
    let mut f = Font { widths: HashMap::new(), default: None, wide: false, unknown: false, whole: true, ink: [0.0, 0.7], drawn: false, boxes: HashMap::new() };
    let sub = name_of(d, b"Subtype", doc);
    if sub == b"Type0" {
        f.wide = true;
        f.unknown = name_of(d, b"Encoding", doc) != b"Identity-H";
        let kid = d.get_deref(b"DescendantFonts", doc).ok().and_then(|a| a.as_array().ok()).and_then(|a| a.first()).and_then(|k| doc.dereference(k).ok()).and_then(|(_, k)| k.as_dict().ok());
        let Some(kid) = kid else {
            f.unknown = true;
            return f;
        };
        f.default = Some(kid.get_deref(b"DW", doc).ok().and_then(|v| v.as_float_f64().ok()).unwrap_or(1000.0) / 1000.0);
        if let Some(w) = kid.get_deref(b"W", doc).ok().and_then(|w| w.as_array().ok()) {
            let at = |i: usize| w.get(i).and_then(|v| doc.dereference(v).ok()).map(|(_, v)| v);
            let num = |i: usize| at(i).and_then(|v| v.as_float_f64().ok());
            let mut i = 0;
            while let Some(first) = num(i) {
                if let Some(Object::Array(_)) = at(i + 1) {
                    for (k, v) in nums(w.get(i + 1), doc).into_iter().enumerate() {
                        f.widths.insert(first as u32 + k as u32, v / 1000.0);
                    }
                    i += 2;
                } else {
                    let (Some(last), Some(v)) = (num(i + 1), num(i + 2)) else { break };
                    for c in first as u32..=(last as u32).min(65535) {
                        f.widths.insert(c, v / 1000.0);
                    }
                    i += 3;
                }
            }
        }
        return f;
    }
    let mut k = 0.001;
    if sub == b"Type3" {
        let m = nums(d.get(b"FontMatrix").ok(), doc);
        let bb = nums(d.get(b"FontBBox").ok(), doc);
        if m.len() == 6 {
            k = m[0];
            let whole = bb.len() == 4 && (bb[3] - bb[1]).abs() > 1e-9;
            if whole {
                let (a, b) = (bb[1] * m[3], bb[3] * m[3]);
                f.ink = [a.min(b), a.max(b)];
            }
            let procs = d.get_deref(b"CharProcs", doc).ok().and_then(|p| p.as_dict().ok());
            let named = d.get_deref(b"Encoding", doc).ok().and_then(|e| e.as_dict().ok()).and_then(|e| e.get_deref(b"Differences", doc).ok()).and_then(|v| v.as_array().ok());
            let mut at = 0u32;
            for v in named.into_iter().flatten() {
                let Object::Name(n) = v else {
                    at = v.as_i64().unwrap_or(0).max(0) as u32;
                    continue;
                };
                let glyph = procs.and_then(|p| p.get_deref(n, doc).ok()).and_then(|g| g.as_stream().ok()).and_then(|g| g.get_plain_content_with_limit(16 << 20).ok());
                let says = glyph.as_deref().and_then(|g| Ops(Lexer { s: g, i: 0 }).take(8).find(|o| o.name == b"d1")).map(|o| o.args.iter().filter_map(Tok::num).collect::<Vec<_>>());
                if let Some([_, _, x0, y0, x1, y1]) = says.as_deref() {
                    let b = box_of([[x0 * m[0], y0 * m[3]], [x1 * m[0], y1 * m[3]]]);
                    if b[2] > b[0] && b[3] > b[1] {
                        f.boxes.insert(at, b);
                    }
                } else if !whole && glyph.is_some() {
                    // How big it is isn't said anywhere.
                    f.unknown = true;
                }
                at += 1;
            }
        }
        (f.whole, f.drawn) = (false, true);
        // (Turned glyphs: where they are can't be told from their widths.)
        f.unknown |= m.len() != 6 || m[1] != 0.0 || m[2] != 0.0;
        f.default = Some(0.0);
    }
    let widths = nums(d.get(b"Widths").ok(), doc);
    if !widths.is_empty() {
        let first = d.get_deref(b"FirstChar", doc).ok().and_then(|v| v.as_i64().ok()).unwrap_or(0).max(0) as u32;
        for (i, w) in widths.iter().enumerate() {
            f.widths.insert(first + i as u32, w * k);
        }
        let missing = d.get_deref(b"FontDescriptor", doc).ok().and_then(|v| v.as_dict().ok()).and_then(|v| v.get_deref(b"MissingWidth", doc).ok()).and_then(|v| v.as_float_f64().ok()).unwrap_or(0.0);
        f.default = Some(missing * k);
        return f;
    }
    if sub == b"Type3" {
        return f;
    }
    // One of the standard fonts, its widths left unsaid.
    let base = String::from_utf8_lossy(&name_of(d, b"BaseFont", doc)).to_lowercase();
    let (bold, italic) = (base.contains("bold"), base.contains("italic") || base.contains("oblique"));
    let table = if base.contains("courier") {
        f.default = Some(0.6);
        return f;
    } else if base.contains("helvetica") || base.contains("arial") {
        if bold { &HELVETICA_BOLD } else { &HELVETICA }
    } else if base.contains("times") {
        match (bold, italic) {
            (false, false) => &TIMES,
            (true, false) => &TIMES_BOLD,
            (false, true) => &TIMES_ITALIC,
            (true, true) => &TIMES_BOLD_ITALIC,
        }
    } else {
        f.unknown = true;
        return f;
    };
    let enc = d.get_deref(b"Encoding", doc).ok();
    let base_enc = match enc {
        Some(Object::Name(n)) => n.clone(),
        Some(Object::Dictionary(e)) => name_of(e, b"BaseEncoding", doc),
        _ => Vec::new(),
    };
    let win = base_enc == b"WinAnsiEncoding";
    for c in 32..if win { 256u32 } else { 127 } {
        f.widths.insert(c, table[c as usize - 32] as f64 / 1000.0);
    }
    if !win && base_enc.is_empty() {
        // The standard encoding's curly quotes.
        for (c, q) in [(39, 0x92u32), (96, 0x91)] {
            f.widths.insert(c, table[q as usize - 32] as f64 / 1000.0);
        }
    }
    if let Some(Object::Dictionary(e)) = enc {
        // Characters named otherwise: not told.
        let mut at = 0u32;
        for v in e.get_deref(b"Differences", doc).ok().and_then(|v| v.as_array().ok()).into_iter().flatten() {
            match v {
                Object::Name(n) => {
                    if n.len() == 1 && n[0].is_ascii_alphabetic() {
                        f.widths.insert(at, table[n[0] as usize - 32] as f64 / 1000.0);
                    } else if n == b"space" {
                        f.widths.insert(at, table[0] as f64 / 1000.0);
                    } else {
                        f.widths.remove(&at);
                    }
                    at += 1;
                }
                v => at = v.as_i64().unwrap_or(0).max(0) as u32,
            }
        }
    }
    f
}

// ---------------------------------------------------------------------------
// Resources

/// Where names are looked up: a stream's own resources, then its page's (as PDFium does).
#[derive(Clone, Default)]
struct Res {
    own: Dictionary,
    page: Dictionary,
}

/// `d`'s kinds of resource, each written in.
fn spread(d: &Dictionary, doc: &Document) -> Dictionary {
    let mut out = Dictionary::new();
    for (k, v) in d.iter() {
        let v = match doc.dereference(v) {
            Ok((_, v @ Object::Dictionary(_))) => v.clone(),
            _ => v.clone(),
        };
        out.set(k.clone(), v);
    }
    out
}

impl Res {
    fn get<'a>(&'a self, kind: &str, name: &[u8]) -> Option<&'a Object> {
        [&self.own, &self.page].into_iter().find_map(|d| d.get(kind.as_bytes()).ok()?.as_dict().ok()?.get(name).ok())
    }
}

/// Every name in a stream's operations (one that isn't a resource's only keeps more).
fn names_in(content: &[u8]) -> HashSet<Vec<u8>> {
    fn add(t: Tok, out: &mut HashSet<Vec<u8>>) {
        match t {
            Tok::Name(n) => {
                out.insert(n);
            }
            Tok::Arr(a) => a.into_iter().for_each(|t| add(t, out)),
            Tok::Dict(d) => d.into_iter().for_each(|(_, t)| add(t, out)),
            _ => {}
        }
    }
    let mut out = HashSet::new();
    for op in Ops(Lexer { s: content, i: 0 }) {
        op.args.into_iter().for_each(|t| add(t, &mut out));
    }
    out
}

// ---------------------------------------------------------------------------
// Going through what a page draws

/// Why a page can't be done: it's made a picture.
type Undone = String;

/// A pattern set: its name, the color it's used with, and which of those set it is.
type Ink = (Vec<u8>, Vec<Tok>, usize);

#[derive(Clone)]
struct State {
    ctm: M,
    /// What's drawn stays in here, on the page (about: at least what shows).
    clip: Box4,
    width: f64,
    cap: i64,
    join: i64,
    miter: f64,
    dash: (Vec<f64>, f64),
    /// The color operations lines and fills were last given, to say again.
    line_color: Vec<Vec<u8>>,
    /// The pattern set for fills.
    fill_pattern: Option<Ink>,
    /// The same for lines.
    line_pattern: Option<Ink>,
    alphas: [f64; 2],
    font: Option<std::rc::Rc<Font>>,
    size: f64,
    char_space: f64,
    word_space: f64,
    stretch: f64,
    leading: f64,
    rise: f64,
    render: i64,
}

impl State {
    fn new(ctm: M) -> State {
        State {
            ctm,
            clip: [f64::MIN, f64::MIN, f64::MAX, f64::MAX],
            width: 1.0,
            cap: 0,
            join: 0,
            miter: 10.0,
            dash: (Vec::new(), 0.0),
            line_color: Vec::new(),
            fill_pattern: None,
            line_pattern: None,
            alphas: [1.0; 2],
            font: None,
            size: 0.0,
            char_space: 0.0,
            word_space: 0.0,
            stretch: 1.0,
            leading: 0.0,
            rise: 0.0,
            render: 0,
        }
    }
}

#[derive(Clone, Copy)]
enum Seg {
    Line(P),
    Curve(P, P, P),
}

#[derive(Clone)]
struct Sub {
    start: P,
    segs: Vec<Seg>,
    closed: bool,
}

impl Sub {
    fn points(&self) -> impl Iterator<Item = P> + '_ {
        std::iter::once(self.start).chain(self.segs.iter().flat_map(|s| match s {
            Seg::Line(p) => vec![*p],
            Seg::Curve(a, b, c) => vec![*a, *b, *c],
        }))
    }
    /// As straight lines, close enough on the page (`m`) not to show.
    fn straight(&self, m: &M) -> Vec<P> {
        let mut out = vec![self.start];
        for s in &self.segs {
            let from = out[out.len() - 1];
            match *s {
                Seg::Line(p) => out.push(p),
                Seg::Curve(a, b, c) => {
                    let [p0, p1, p2, p3] = [from, a, b, c].map(|p| m.at(p));
                    let bend = |a: P, b: P, c: P| (a[0] - 2.0 * b[0] + c[0]).hypot(a[1] - 2.0 * b[1] + c[1]);
                    let n = (0.75 * bend(p0, p1, p2).max(bend(p1, p2, p3)) / 0.005).sqrt().ceil().clamp(1.0, 256.0) as usize;
                    for i in 1..=n {
                        let t = i as f64 / n as f64;
                        let u = 1.0 - t;
                        let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                        out.push(if i == n { c } else { [0, 1].map(|x| k[0] * from[x] + k[1] * a[x] + k[2] * b[x] + k[3] * c[x]) });
                    }
                }
            }
        }
        out
    }
}

/// Pixels of a picture, as PDFium shows it: RGB.
struct Pixels {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
}

/// Reads a picture (on its own, its masks left off), however it's stored.
type Reader<'a> = &'a dyn Fn(&Document, &Stream) -> anyhow::Result<Pixels>;

struct Walk<'a> {
    doc: &'a mut Document,
    zone: &'a Zone,
    /// Characters whose ink is mostly in the zone, by the middle of it.
    inked: &'a [P],
    read: Reader<'a>,
    fonts: HashMap<ObjectId, std::rc::Rc<Font>>,
    /// Forms gone through, by where they were drawn: what stands for each now (`None`: itself).
    forms: HashMap<(ObjectId, [u64; 6]), Option<ObjectId>>,
    fresh: usize,
    ops: usize,
    /// Boxes on the page partly outside, whose whole glyph went.
    lost: Vec<[P; 4]>,
    /// Boxes partly inside, whose glyph stayed (it's mostly seen outside).
    kept: Vec<[P; 4]>,
    /// How far lines beside the zone may reach into it, and cut ones out of it.
    bleed: f64,
    /// The last picture gone through has dots too big for `bleed`: to be drawn with the zone clipped out.
    coarse: bool,
    /// How far text placed afresh may be from where PDFium showed it.
    drift: f64,
}

/// A page with more operations than this in what it draws is made a picture.
const MAX_OPS: usize = 40_000_000;
const MAX_CONTENT: usize = 512 << 20;
/// How much of a glyph's body the zone takes for it to go.
const GLYPH_SHARE: f64 = 0.3;

fn write_num(out: &mut Vec<u8>, v: f64) {
    use std::io::Write;
    let from = out.len();
    let _ = write!(out, "{v:.6}");
    while out.last() == Some(&b'0') {
        out.pop();
    }
    if out.last() == Some(&b'.') {
        out.pop();
    }
    if &out[from..] == b"-0" {
        out.truncate(from);
        out.push(b'0');
    }
    out.push(b' ');
}

fn write_point(out: &mut Vec<u8>, p: P, op: &[u8]) {
    write_num(out, p[0]);
    write_num(out, p[1]);
    out.extend_from_slice(op);
    out.push(b'\n');
}

fn write_hex(out: &mut Vec<u8>, s: &[u8]) {
    out.push(b'<');
    for b in s {
        out.extend_from_slice(format!("{b:02X}").as_bytes());
    }
    out.push(b'>');
}

fn write_name(out: &mut Vec<u8>, n: &[u8]) {
    out.push(b'/');
    for &c in n {
        if space(c) || delim(c) || c == b'#' || !(33..127).contains(&c) {
            out.extend_from_slice(format!("#{c:02X}").as_bytes());
        } else {
            out.push(c);
        }
    }
    out.push(b' ');
}

fn write_tok(out: &mut Vec<u8>, t: &Tok) {
    match t {
        Tok::Num(n) => write_num(out, *n),
        Tok::Name(n) => write_name(out, n),
        Tok::Str(s) => write_hex(out, s),
        Tok::Arr(a) => {
            out.push(b'[');
            a.iter().for_each(|t| write_tok(out, t));
            out.extend_from_slice(b"] ");
        }
        Tok::Dict(d) => {
            out.extend_from_slice(b"<<");
            for (k, v) in d {
                write_name(out, k);
                write_tok(out, v);
            }
            out.extend_from_slice(b">> ");
        }
        Tok::Word(w) => {
            out.extend_from_slice(w);
            out.push(b' ');
        }
    }
}

fn write_poly(out: &mut Vec<u8>, p: &[P], closed: bool) {
    for (i, q) in p.iter().enumerate() {
        write_point(out, *q, if i == 0 { b"m" } else { b"l" });
    }
    if closed {
        out.extend_from_slice(b"h\n");
    }
}

fn write_sub(out: &mut Vec<u8>, s: &Sub) {
    write_point(out, s.start, b"m");
    for g in &s.segs {
        match g {
            Seg::Line(p) => write_point(out, *p, b"l"),
            Seg::Curve(a, b, c) => {
                for p in [a, b] {
                    write_num(out, p[0]);
                    write_num(out, p[1]);
                }
                write_point(out, *c, b"c");
            }
        }
    }
    if s.closed {
        out.extend_from_slice(b"h\n");
    }
}

/// Keys that say in words what's drawn.
const WORDS: [&[u8]; 3] = [b"ActualText", b"Alt", b"E"];

/// What going through a stream made of it: its new content, if the zone took
/// anything out, and the resources it needs.
struct Redone {
    content: Vec<u8>,
    res: Dictionary,
}

/// Where `q` was, to go back to if nothing's drawn by its `Q`.
struct Level {
    state: State,
    out: usize,
    drew: bool,
    cut: bool,
    marks: i64,
    text: bool,
}

/// Text being placed.
struct Text {
    on: bool,
    tm: M,
    line: M,
    /// Placing operations since the last text shown, not written yet.
    wait: Vec<u8>,
    /// Some of this text object's went: the rest is placed where it goes, not from there.
    afresh: bool,
    /// The leading the content written so far has set.
    leading: f64,
    lost: bool,
    /// How far PDFium, which drops the fractions of widths, has fallen behind where text is.
    drift: f64,
}

impl Walk<'_> {
    fn fresh(&mut self, kind: &str, res: &mut Res, to: Object) -> Vec<u8> {
        loop {
            self.fresh += 1;
            let n = format!("Gl{}", self.fresh).into_bytes();
            if res.get(kind, &n).is_some() {
                continue;
            }
            if res.own.get(kind.as_bytes()).ok().and_then(|d| d.as_dict().ok()).is_none() {
                res.own.set(kind, Dictionary::new());
            }
            if let Some(Object::Dictionary(d)) = res.own.get_mut(kind.as_bytes()).ok() {
                d.set(n.clone(), to);
            }
            return n;
        }
    }

    fn font(&mut self, o: &Object) -> Option<std::rc::Rc<Font>> {
        if let Object::Reference(r) = o {
            if let Some(f) = self.fonts.get(r) {
                return Some(f.clone());
            }
            let f = std::rc::Rc::new(font(self.doc.get_dictionary(*r).ok()?, self.doc));
            self.fonts.insert(*r, f.clone());
            return Some(f);
        }
        Some(std::rc::Rc::new(font(o.as_dict().ok()?, self.doc)))
    }

    /// Goes through `content`, drawn with `res` under `ctm`. `None`: nothing of it is in the zone.
    fn content(&mut self, content: &[u8], res: &mut Res, ctm: M, depth: usize) -> Result<Option<Redone>, Undone> {
        if depth > 24 {
            return Err("drawn too deep".into());
        }
        if content.len() > MAX_CONTENT {
            return Err("too much drawn".into());
        }
        let mut out: Vec<u8> = Vec::with_capacity(content.len() + content.len() / 8);
        let mut st = State::new(ctm);
        let mut stack: Vec<Level> = Vec::new();
        let (mut subs, mut path_from): (Vec<Sub>, Option<usize>) = (Vec::new(), None);
        let mut cur: P = [0.0; 2];
        let mut clip: Option<bool> = None;
        let mut path_raw: Vec<std::ops::Range<usize>> = Vec::new();
        let mut text = Text { on: false, tm: ID, line: ID, wait: Vec::new(), afresh: false, leading: 0.0, lost: false, drift: 0.0 };
        let mut touched = false;
        let (mut drew, mut cut) = (false, false);
        let mut marks = 0i64;
        // Patterns set, where that's written, and whether anything written is filled with them:
        // one that isn't any more goes, or it would keep the pattern (and any picture in it).
        let mut sets: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
        macro_rules! filled {
            () => {
                if let Some(s) = st.fill_pattern.as_ref().and_then(|p| sets.get_mut(p.2)) {
                    s.1 = true;
                }
            };
        }
        macro_rules! lined {
            () => {
                if let Some(s) = st.line_pattern.as_ref().and_then(|p| sets.get_mut(p.2)) {
                    s.1 = true;
                }
            };
        }
        let mut ops = Ops(Lexer { s: content, i: 0 });
        while let Some(op) = ops.next() {
            self.ops += 1;
            if self.ops > MAX_OPS {
                return Err("too much drawn".into());
            }
            let raw = &content[op.at.clone()];
            let n: Vec<f64> = op.args.iter().filter_map(Tok::num).collect();
            // (Of too many operands, PDFium takes the last.)
            let nums = |k: usize| -> Option<&[f64]> { n.len().checked_sub(k).map(|i| &n[i..]) };
            let pt = |v: &[f64], i: usize| -> P { [v[i], v[i + 1]] };
            let name = match op.args.last() {
                Some(Tok::Name(n)) => Some(n.clone()),
                _ => None,
            };
            macro_rules! copy {
                () => {{
                    out.extend_from_slice(raw);
                    out.push(b'\n');
                }};
            }
            match op.name.as_slice() {
                // Paths: kept until they're painted.
                b"m" | b"l" | b"c" | b"v" | b"y" | b"h" | b"re" => {
                    path_from.get_or_insert(out.len());
                    path_raw.push(op.at.clone());
                    match op.name.as_slice() {
                        b"m" => {
                            if let Some(v) = nums(2) {
                                cur = pt(v, 0);
                                subs.push(Sub { start: cur, segs: Vec::new(), closed: false });
                            }
                        }
                        b"re" => {
                            if let Some(v) = nums(4) {
                                let (x, y, w, h) = (v[0], v[1], v[2], v[3]);
                                cur = [x, y];
                                subs.push(Sub { start: cur, segs: vec![Seg::Line([x + w, y]), Seg::Line([x + w, y + h]), Seg::Line([x, y + h])], closed: true });
                            }
                        }
                        b"h" => {
                            if let Some(s) = subs.last_mut() {
                                s.closed = true;
                                cur = s.start;
                            }
                        }
                        o => {
                            let seg = match o {
                                b"l" => nums(2).map(|v| Seg::Line(pt(v, 0))),
                                b"c" => nums(6).map(|v| Seg::Curve(pt(v, 0), pt(v, 2), pt(v, 4))),
                                b"v" => nums(4).map(|v| Seg::Curve(cur, pt(v, 0), pt(v, 2))),
                                _ => nums(4).map(|v| Seg::Curve(pt(v, 0), pt(v, 2), pt(v, 2))),
                            };
                            if let Some(seg) = seg {
                                // (Going on after a close starts anew from there.)
                                if subs.last().is_none_or(|s| s.closed) {
                                    subs.push(Sub { start: cur, segs: Vec::new(), closed: false });
                                }
                                cur = match seg {
                                    Seg::Line(p) | Seg::Curve(_, _, p) => p,
                                };
                                if let Some(s) = subs.last_mut() {
                                    s.segs.push(seg);
                                }
                            }
                        }
                    }
                }
                b"W" | b"W*" => {
                    path_raw.push(op.at.clone());
                    clip = Some(op.name == b"W*");
                }
                b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                    let o = op.name.as_slice();
                    let line = matches!(o, b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*");
                    let fill = matches!(o, b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*");
                    let even = matches!(o, b"f*" | b"B*" | b"b*");
                    let mut path = std::mem::take(&mut subs);
                    let raws = std::mem::take(&mut path_raw);
                    path_from = None;
                    if matches!(o, b"s" | b"b" | b"b*") {
                        if let Some(s) = path.last_mut() {
                            s.closed = true;
                        }
                    }
                    let clip = clip.take();
                    if clip.is_some() {
                        let (a, b) = (st.clip, over(&path, &st));
                        st.clip = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
                    }
                    let half_w = if line { (st.width * st.ctm.stretch() / 2.0).max(0.05) } else { 0.0 };
                    let near = |s: &Sub, by: f64| meet(&box_of(s.points().map(|p| st.ctm.at(p))), &self.zone.bb, by);
                    let reach = if line && st.join == 0 { half_w * st.miter.clamp(1.0, 4.0) } else { half_w };
                    if !path.iter().any(|s| near(s, reach)) {
                        // (What it's filled with may reach into the zone all the same, and be all in the file.)
                        let pattern = match st.fill_pattern.as_ref().filter(|_| fill) {
                            Some(p) => self.pattern((&p.0, &p.1), over(&path, &st), false, res, ctm, depth)?,
                            None => None,
                        };
                        if line {
                            self.drawn_with(st.line_pattern.as_ref(), false, res, ctm, depth)?;
                            lined!();
                        }
                        if let Some(p) = pattern {
                            if line || clip.is_some() {
                                return Err("a shape filled with a picture, and more".into());
                            }
                            self.set_pattern(&mut out, p, res);
                            for r in raws {
                                out.extend_from_slice(&content[r]);
                                out.push(b' ');
                            }
                            copy!();
                            out.extend_from_slice(b"Q\n");
                            (drew, touched) = (true, true);
                            continue;
                        }
                        for r in raws {
                            out.extend_from_slice(&content[r]);
                            out.push(b' ');
                        }
                        copy!();
                        if fill {
                            filled!();
                        }
                        drew |= line || fill || clip.is_some();
                        continue;
                    }
                    let was = out.len();
                    let mut went = false;
                    if line {
                        self.drawn_with(st.line_pattern.as_ref(), true, res, ctm, depth)?;
                    }
                    if fill {
                        let mut as_is = true;
                        let inside = path.iter().any(|s| near(s, 0.0));
                        let pattern = match &st.fill_pattern {
                            Some(p) => self.pattern((&p.0, &p.1), over(&path, &st), inside, res, ctm, depth)?,
                            None => None,
                        };
                        let mut body = Vec::new();
                        let mut thin = Vec::new();
                        // A lone box is drawn on whole dots, never fainter (tables' lines often are such,
                        // and backgrounds side by side): so are its pieces, each on its own.
                        let lone = path.len() == 1 && path[0].segs.len() <= 4 && {
                            let b = box_of(path[0].points().map(|p| st.ctm.at(p)));
                            st.alphas[1] >= 1.0 || (b[2] - b[0]).min(b[3] - b[1]) < 1.5
                        };
                        for s in &path {
                            if !near(s, 0.0) {
                                write_sub(&mut body, s);
                                continue;
                            }
                            let poly = s.straight(&st.ctm);
                            if path.len() == 1 {
                                if let Some(shape) = holed(&poly, &st.ctm, self.zone) {
                                    as_is = false;
                                    shape.iter().for_each(|p| write_poly(&mut body, p, true));
                                    continue;
                                }
                            }
                            let pieces = if lone { cut_bar(&poly, &st.ctm, self.zone) } else { None };
                            let pieces = pieces.unwrap_or_else(|| cut_fill(poly.clone(), &st.ctm, self.zone));
                            if pieces.len() == 1 && pieces[0] == poly {
                                write_sub(&mut body, s);
                            } else {
                                as_is = false;
                                for p in pieces {
                                    if lone || p.len() == 2 || (p.len() == 4 && p[0] == p[3] && p[1] == p[2]) {
                                        thin.push(p);
                                    } else {
                                        write_poly(&mut body, &p, true);
                                    }
                                }
                            }
                        }
                        went |= !as_is || pattern.is_some();
                        let end: &[u8] = if even { b"f*\n" } else { b"f\n" };
                        if !body.is_empty() {
                            body.extend_from_slice(end);
                        }
                        // (Each on its own, or PDFium draws them fainter.)
                        for p in &thin {
                            write_poly(&mut body, p, true);
                            body.extend_from_slice(end);
                        }
                        if !body.is_empty() {
                            if pattern.is_none() {
                                filled!();
                            }
                            let own = pattern.is_some();
                            if let Some(p) = pattern {
                                self.set_pattern(&mut out, p, res);
                            }
                            out.extend_from_slice(&body);
                            if own {
                                out.extend_from_slice(b"Q\n");
                            }
                            drew = true;
                        }
                    }
                    if line {
                        lined!();
                        went |= self.line(&mut out, &st, &path, res, half_w, reach);
                        drew |= out.len() > was;
                    }
                    if let Some(even) = clip {
                        // A clip's outline shows nothing itself, but would tell what was there.
                        // (A plain box stays, unless it's all inside: nothing's left to clip.)
                        let plain = |s: &Sub| s.closed && s.segs.len() == 3 && {
                            let p = s.straight(&st.ctm);
                            (0..4).all(|i| (p[i][0] - p[(i + 1) % 4][0]).abs() < 1e-6 || (p[i][1] - p[(i + 1) % 4][1]).abs() < 1e-6)
                        };
                        let mut body = Vec::new();
                        for s in &path {
                            let poly = s.straight(&st.ctm);
                            let pieces = cut_fill(poly.clone(), &st.ctm, self.zone);
                            if (pieces.len() == 1 && pieces[0] == poly) || (path.len() == 1 && plain(s) && !pieces.is_empty()) {
                                write_sub(&mut body, s);
                            } else {
                                went = true;
                                pieces.iter().for_each(|p| write_poly(&mut body, p, true));
                            }
                        }
                        if body.is_empty() {
                            body.extend_from_slice(b"0 0 0 0 re ");
                        }
                        out.extend_from_slice(&body);
                        out.extend_from_slice(if even { b"W* n\n" } else { b"W n\n" });
                        drew = true;
                    }
                    if went {
                        touched = true;
                        cut = true;
                    } else {
                        if fill {
                            filled!();
                        }
                        // Beside it only: as it was.
                        out.truncate(was);
                        for r in raws {
                            out.extend_from_slice(&content[r]);
                            out.push(b' ');
                        }
                        copy!();
                        drew = true;
                    }
                }
                b"sh" => {
                    if !meet(&st.clip, &self.zone.bb, 1.0) {
                        copy!();
                        drew = true;
                        continue;
                    }
                    if name.as_ref().and_then(|n| res.get("Shading", n)).is_some_and(|s| self.mesh(s, &st.ctm)) {
                        return Err("a shading drawn point by point".into());
                    }
                    // Shading fills the clip: the zone clipped out of it.
                    if !self.clip_out(&mut out, &st.ctm) {
                        continue;
                    }
                    copy!();
                    out.extend_from_slice(b"Q\n");
                    (drew, touched) = (true, true);
                }
                // Text.
                b"BT" => {
                    text = Text { on: true, tm: ID, line: ID, wait: Vec::new(), afresh: false, leading: st.leading, lost: false, drift: 0.0 };
                    copy!();
                }
                b"ET" => {
                    if !text.afresh {
                        out.append(&mut text.wait);
                    } else if text.leading != st.leading {
                        write_num(&mut out, st.leading);
                        out.extend_from_slice(b"TL\n");
                    }
                    text.on = false;
                    text.afresh = false;
                    text.wait.clear();
                    text.leading = st.leading;
                    copy!();
                }
                b"Td" | b"TD" | b"Tm" | b"T*" | b"TL" => {
                    match op.name.as_slice() {
                        b"TL" => st.leading = nums(1).map_or(st.leading, |v| v[0]),
                        b"Tm" => {
                            if let Some(v) = nums(6) {
                                text.line = M([v[0], v[1], v[2], v[3], v[4], v[5]]);
                                text.tm = text.line;
                                (text.lost, text.drift) = (false, 0.0);
                            }
                        }
                        o => {
                            let by = if o == b"T*" { [0.0, -st.leading] } else { nums(2).map_or([0.0; 2], |v| pt(v, 0)) };
                            if o == b"TD" {
                                st.leading = -by[1];
                            }
                            text.line = M([1.0, 0.0, 0.0, 1.0, by[0], by[1]]).then(&text.line);
                            text.tm = text.line;
                            (text.lost, text.drift) = (false, 0.0);
                        }
                    }
                    if !text.on {
                        copy!();
                    } else if !text.afresh {
                        text.wait.extend_from_slice(raw);
                        text.wait.push(b'\n');
                    }
                }
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    // (0, fill; 1, line; 2, both; 3, none; 4 to 7 the same, clipping too.)
                    let (filled, lined) = (matches!(st.render & 3, 0 | 2), matches!(st.render & 3, 1 | 2));
                    self.drawn_with(st.fill_pattern.as_ref().filter(|_| filled), false, res, ctm, depth)?;
                    self.drawn_with(st.line_pattern.as_ref().filter(|_| lined), false, res, ctm, depth)?;
                    let went = self.show(&op, raw, &mut out, &mut st, &mut text)?;
                    if went.1 {
                        self.drawn_with(st.fill_pattern.as_ref().filter(|_| filled), true, res, ctm, depth)?;
                        self.drawn_with(st.line_pattern.as_ref().filter(|_| lined), true, res, ctm, depth)?;
                    }
                    touched |= went.1;
                    cut |= went.1;
                    drew |= went.0;
                    if went.0 {
                        filled!();
                        lined!();
                    }
                }
                b"Tf" => {
                    if let (Some(Tok::Name(f)), Some(v)) = (op.args.iter().rev().find(|t| matches!(t, Tok::Name(_))), nums(1)) {
                        st.size = v[0];
                        st.font = res.get("Font", f).cloned().and_then(|o| self.font(&o));
                    }
                    copy!();
                }
                b"Tc" | b"Tw" | b"Tz" | b"Ts" | b"Tr" => {
                    if let Some(v) = nums(1) {
                        match op.name.as_slice() {
                            b"Tc" => st.char_space = v[0],
                            b"Tw" => st.word_space = v[0],
                            b"Tz" => st.stretch = v[0] / 100.0,
                            b"Ts" => st.rise = v[0],
                            _ => st.render = v[0] as i64,
                        }
                    }
                    copy!();
                }
                // Graphics state.
                b"q" => {
                    stack.push(Level { state: st.clone(), out: out.len(), drew, cut, marks, text: text.on });
                    (drew, cut) = (false, false);
                    copy!();
                }
                b"Q" => {
                    let Some(l) = stack.pop() else {
                        copy!();
                        continue;
                    };
                    st = l.state;
                    // Nothing left of what it held: nor of where it was.
                    if cut && !drew && marks == l.marks && !text.on && !l.text {
                        out.truncate(l.out);
                        for s in sets.iter_mut().filter(|s| s.0.start >= l.out) {
                            s.0 = 0..0;
                        }
                    } else {
                        copy!();
                    }
                    drew |= l.drew;
                    cut |= l.cut;
                }
                b"cm" => {
                    if let Some(v) = nums(6) {
                        st.ctm = M([v[0], v[1], v[2], v[3], v[4], v[5]]).then(&st.ctm);
                    }
                    copy!();
                }
                b"w" => {
                    st.width = nums(1).map_or(st.width, |v| v[0].abs());
                    copy!();
                }
                b"J" => {
                    st.cap = nums(1).map_or(st.cap, |v| v[0] as i64);
                    copy!();
                }
                b"j" => {
                    st.join = nums(1).map_or(st.join, |v| v[0] as i64);
                    copy!();
                }
                b"M" => {
                    st.miter = nums(1).map_or(st.miter, |v| v[0]);
                    copy!();
                }
                b"d" => {
                    if let [.., Tok::Arr(a), Tok::Num(p)] = op.args.as_slice() {
                        st.dash = (a.iter().filter_map(Tok::num).collect(), *p);
                    }
                    copy!();
                }
                b"gs" => {
                    let mut raw = raw.to_vec();
                    if let Some(g) = name.as_ref().and_then(|n| res.get("ExtGState", n)).cloned() {
                        if let Some(new) = self.gs(&g, &mut st, res, depth)? {
                            let n = self.fresh("ExtGState", res, new);
                            raw.clear();
                            write_name(&mut raw, &n);
                            raw.extend_from_slice(b"gs");
                            touched = true;
                        }
                    }
                    out.extend_from_slice(&raw);
                    out.push(b'\n');
                }
                b"CS" | b"SC" | b"SCN" | b"G" | b"RG" | b"K" => {
                    if op.name != b"SC" && op.name != b"SCN" {
                        st.line_color.clear();
                    } else if st.line_color.len() > 1 {
                        st.line_color.truncate(1);
                    }
                    let mut low = raw[..raw.len() - op.name.len()].to_vec();
                    low.extend(op.name.iter().map(u8::to_ascii_lowercase));
                    st.line_color.push(low);
                    st.line_pattern = name.filter(|_| op.name == b"SCN").map(|n| (n, op.args[..op.args.len() - 1].to_vec(), sets.len()));
                    let from = out.len();
                    copy!();
                    if st.line_pattern.is_some() {
                        sets.push((from..out.len(), false));
                    }
                }
                b"cs" | b"sc" | b"scn" | b"g" | b"rg" | b"k" => {
                    st.fill_pattern = name.filter(|_| op.name == b"scn").map(|n| (n, op.args[..op.args.len() - 1].to_vec(), sets.len()));
                    let from = out.len();
                    copy!();
                    if st.fill_pattern.is_some() {
                        sets.push((from..out.len(), false));
                    }
                }
                // Marked content: its words may say what was taken out.
                b"BDC" | b"DP" => {
                    marks += (op.name == b"BDC") as i64;
                    let mut args = op.args.clone();
                    let props = match args.last_mut() {
                        Some(Tok::Dict(d)) => {
                            let had = d.len();
                            d.retain(|(k, _)| !WORDS.contains(&k.as_slice()));
                            d.len() != had
                        }
                        Some(Tok::Name(n)) if op.args.len() > 1 => {
                            let d = res.get("Properties", n).and_then(|p| self.doc.dereference(p).ok()).and_then(|(_, p)| p.as_dict().ok()).filter(|d| WORDS.iter().any(|k| d.has(k))).cloned();
                            if let Some(mut d) = d {
                                for k in WORDS {
                                    d.remove(k);
                                }
                                let id = self.doc.add_object(d);
                                *n = self.fresh("Properties", res, Object::Reference(id));
                                true
                            } else {
                                false
                            }
                        }
                        _ => false,
                    };
                    if props {
                        args.iter().for_each(|a| write_tok(&mut out, a));
                        out.extend_from_slice(&op.name);
                        out.push(b'\n');
                    } else {
                        copy!();
                    }
                }
                b"BMC" => {
                    marks += 1;
                    copy!();
                }
                b"EMC" => {
                    marks -= 1;
                    copy!();
                }
                b"Do" => {
                    let Some(Object::Reference(id)) = name.as_ref().and_then(|n| res.get("XObject", n)).cloned() else {
                        copy!();
                        continue;
                    };
                    let stencil = |s: &Stream| matches!(s.dict.get_deref(b"ImageMask", self.doc), Ok(Object::Boolean(true)));
                    if self.doc.get_object(id).ok().and_then(|o| o.as_stream().ok()).is_some_and(|s| name_of(&s.dict, b"Subtype", self.doc) != b"Image" || stencil(s)) {
                        // (A stencil's or a form's color may be this.)
                        self.drawn_with(st.fill_pattern.as_ref(), true, res, ctm, depth)?;
                        self.drawn_with(st.line_pattern.as_ref(), true, res, ctm, depth)?;
                        filled!();
                        lined!();
                    }
                    let sub = self.doc.get_object(id).ok().and_then(|o| o.as_stream().ok()).map(|s| name_of(&s.dict, b"Subtype", self.doc)).unwrap_or_default();
                    let new = if sub == b"Image" {
                        self.picture(id, &st.ctm)?
                    } else {
                        self.form(id, &st.ctm, &res.page, depth)?.map(Some)
                    };
                    let coarse = std::mem::take(&mut self.coarse) && sub == b"Image" && !matches!(new, Some(None));
                    if coarse {
                        if !self.clip_out(&mut out, &st.ctm) {
                            continue;
                        }
                        touched = true;
                    }
                    match new {
                        None => {
                            copy!();
                            drew = true;
                        }
                        Some(new) => {
                            touched = true;
                            cut = true;
                            if let Some(new) = new {
                                let n = self.fresh("XObject", res, Object::Reference(new));
                                write_name(&mut out, &n);
                                out.extend_from_slice(b"Do\n");
                                drew = true;
                            }
                        }
                    }
                    if coarse {
                        out.extend_from_slice(b"Q\n");
                    }
                }
                b"BI" => {
                    self.drawn_with(st.fill_pattern.as_ref(), true, res, ctm, depth)?;
                    filled!();
                    let quad = corners([0.0, 0.0, 1.0, 1.0]).map(|p| st.ctm.at(p));
                    if !self.zone.meets(&quad) {
                        copy!();
                        drew = true;
                        continue;
                    }
                    touched = true;
                    cut = true;
                    let (Some(Tok::Dict(d)), Some(data)) = (op.args.first(), op.data.clone()) else { continue };
                    let s = inline(d, &content[data], res).ok_or("an inline picture couldn't be read")?;
                    let id = self.doc.add_object(s);
                    if let Some(new) = self.picture(id, &st.ctm)?.unwrap_or(Some(id)) {
                        let coarse = std::mem::take(&mut self.coarse);
                        if coarse && !self.clip_out(&mut out, &st.ctm) {
                            continue;
                        }
                        let n = self.fresh("XObject", res, Object::Reference(new));
                        write_name(&mut out, &n);
                        out.extend_from_slice(b"Do\n");
                        if coarse {
                            out.extend_from_slice(b"Q\n");
                        }
                        drew = true;
                    }
                }
                _ => copy!(),
            }
        }
        if ops.0.i < content.len() {
            return Err("an inline picture that doesn't end".into());
        }
        if !touched {
            return Ok(None);
        }
        for (at, _) in sets.iter().filter(|s| !s.1) {
            out[at.clone()].fill(b' ');
        }
        Ok(Some(Redone { res: self.resources(&out, res), content: out }))
    }

    /// The resources rewritten content uses, and no more: names nothing says
    /// would keep what was taken out.
    fn resources(&self, content: &[u8], res: &Res) -> Dictionary {
        let mut used = names_in(content);
        // Forms without resources of their own draw with these.
        let mut seen = HashSet::new();
        let mut todo: Vec<ObjectId> = Vec::new();
        let look = |used: &HashSet<Vec<u8>>, todo: &mut Vec<ObjectId>, seen: &mut HashSet<ObjectId>| {
            for d in [&res.own, &res.page] {
                for (n, o) in d.get(b"XObject").ok().and_then(|x| x.as_dict().ok()).into_iter().flat_map(|x| x.iter()) {
                    if let (true, Object::Reference(r)) = (used.contains(n), o) {
                        if seen.insert(*r) {
                            todo.push(*r);
                        }
                    }
                }
                for (n, o) in d.get(b"Font").ok().and_then(|x| x.as_dict().ok()).into_iter().flat_map(|x| x.iter()) {
                    let f = if used.contains(n) { self.doc.dereference(o).ok().and_then(|(_, f)| f.as_dict().ok()) } else { None };
                    let Some(f) = f.filter(|f| !f.has(b"Resources")) else { continue };
                    for (_, g) in f.get_deref(b"CharProcs", self.doc).ok().and_then(|c| c.as_dict().ok()).into_iter().flat_map(|c| c.iter()) {
                        if let Some(r) = g.as_reference().ok().filter(|r| seen.insert(*r)) {
                            todo.push(r);
                        }
                    }
                }
            }
        };
        look(&used, &mut todo, &mut seen);
        while let Some(id) = todo.pop() {
            let Some(s) = self.doc.get_object(id).ok().and_then(|o| o.as_stream().ok()) else { continue };
            if name_of(&s.dict, b"Subtype", self.doc) == b"Image" || s.dict.has(b"Resources") {
                continue;
            }
            if let Ok(c) = s.get_plain_content_with_limit(MAX_CONTENT) {
                used.extend(names_in(&c));
                look(&used, &mut todo, &mut seen);
            }
        }
        let mut out = Dictionary::new();
        for d in [&res.page, &res.own] {
            for (kind, v) in d.iter() {
                let Object::Dictionary(v) = v else {
                    out.set(kind.clone(), v.clone());
                    continue;
                };
                let mut keep = match out.get(kind) {
                    Ok(Object::Dictionary(k)) => k.clone(),
                    _ => Dictionary::new(),
                };
                // (Default color spaces are used without being said.)
                for (n, o) in v.iter().filter(|(n, _)| used.contains(*n) || n.starts_with(b"Default")) {
                    keep.set(n.clone(), o.clone());
                }
                out.set(kind.clone(), keep);
            }
        }
        out
    }

    /// Writes `q` and sets a pattern made again (the color space is as it was).
    fn set_pattern(&mut self, out: &mut Vec<u8>, (id, colors): (ObjectId, Vec<Tok>), res: &mut Res) {
        let n = self.fresh("Pattern", res, Object::Reference(id));
        out.extend_from_slice(b"q ");
        colors.iter().for_each(|c| write_tok(out, c));
        write_name(out, &n);
        out.extend_from_slice(b"scn\n");
    }

    /// A line drawn along `path`, without what's in the zone. Whether anything went.
    fn line(&mut self, out: &mut Vec<u8>, st: &State, path: &[Sub], res: &mut Res, half_w: f64, reach: f64) -> bool {
        let solid = !st.dash.0.iter().any(|d| *d > 0.0);
        // A wide line is cut as the shape it makes, so its edges stay where they were.
        let wide = half_w > 0.6 && solid && st.line_pattern.is_none() && st.ctm.inverse().is_some();
        let mut whole = Vec::new();
        let mut shapes: Vec<Vec<P>> = Vec::new();
        let mut went = false;
        for s in path {
            let on = box_of(s.points().map(|p| st.ctm.at(p)));
            if !meet(&on, &self.zone.bb, reach) {
                write_sub(&mut whole, s);
                continue;
            }
            let pts = s.straight(&st.ctm);
            if wide {
                let shape = outline(&pts, s.closed, st);
                let mut pieces = Vec::new();
                let mut same = true;
                for p in shape {
                    let c = cut_fill(p.clone(), &st.ctm, self.zone);
                    same &= c.len() == 1 && c[0] == p;
                    pieces.extend(c);
                }
                if same {
                    write_sub(&mut whole, s);
                    continue;
                }
                went = true;
                shapes.append(&mut pieces);
                continue;
            }
            let pieces = cut_line(&pts, s.closed, solid, &st.ctm, self.zone);
            self.bleed = self.bleed.max(half_w);
            let len: f64 = pts.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum();
            let left: f64 = pieces.iter().flat_map(|p| p.0.windows(2)).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum();
            if pieces.len() == 1 && pieces[0].2 == s.closed && pieces[0].0.len() == pts.len() && (len - left).abs() <= len * 1e-9 {
                write_sub(&mut whole, s);
                continue;
            }
            went = true;
            for (p, from, _) in pieces {
                if !solid {
                    // Its dashes fall where they did.
                    write_dash(out, &st.dash.0, st.dash.1 + from);
                }
                write_poly(out, &p, false);
                out.extend_from_slice(b"S\n");
            }
            if !solid {
                write_dash(out, &st.dash.0, st.dash.1);
            }
        }
        if !whole.is_empty() {
            out.extend_from_slice(&whole);
            out.extend_from_slice(b"S\n");
        }
        if !shapes.is_empty() {
            // Filled, in the line's color and as see-through as it.
            out.extend_from_slice(b"q ");
            if (st.alphas[0] - st.alphas[1]).abs() > 1e-6 {
                let n = self.fresh("ExtGState", res, Object::Dictionary(dictionary! { "ca" => st.alphas[0] as f32 }));
                write_name(out, &n);
                out.extend_from_slice(b"gs ");
            }
            if st.line_color.is_empty() {
                out.extend_from_slice(b"0 g ");
            }
            for c in &st.line_color {
                out.extend_from_slice(c);
                out.push(b' ');
            }
            shapes.iter().for_each(|p| write_poly(out, p, true));
            out.extend_from_slice(b"f Q\n");
        }
        went
    }

    /// Text shown: whether any was written, and whether any went.
    fn show(&mut self, op: &Op, raw: &[u8], out: &mut Vec<u8>, st: &mut State, text: &mut Text) -> Result<(bool, bool), Undone> {
        let quote = matches!(op.name.as_slice(), b"'" | b"\"");
        if quote {
            if let (b"\"", [.., Tok::Num(w), Tok::Num(c), _]) = (op.name.as_slice(), op.args.as_slice()) {
                (st.word_space, st.char_space) = (*w, *c);
            }
            text.line = M([1.0, 0.0, 0.0, 1.0, 0.0, -st.leading]).then(&text.line);
            text.tm = text.line;
            (text.lost, text.drift) = (false, 0.0);
        }
        let items: Vec<&Tok> = match op.args.last() {
            Some(Tok::Arr(a)) => a.iter().collect(),
            Some(t @ Tok::Str(_)) => vec![t],
            _ => Vec::new(),
        };
        let bytes: usize = items.iter().map(|t| if let Tok::Str(s) = t { s.len() } else { 0 }).sum();
        // Text goes from here along its baseline: where a glyph's box, in ems, is on the page.
        let place = |st: &State, tm: &M, b: Box4| {
            let m = M([st.size * st.stretch, 0.0, 0.0, st.size, 0.0, st.rise]).then(tm).then(&st.ctm);
            corners(b).map(|p| m.at(p))
        };
        let known = st.font.clone().filter(|f| !f.unknown);
        let codes = |s: &[u8], wide: bool| -> Vec<(u32, usize)> {
            if wide {
                s.chunks(2).map(|c| (c.iter().fold(0, |a, b| a << 8 | *b as u32), c.len())).collect()
            } else {
                s.iter().map(|b| (*b as u32, 1)).collect()
            }
        };
        let sure = known.as_ref().filter(|f| items.iter().all(|t| if let Tok::Str(s) = t { codes(s, f.wide).iter().all(|(c, _)| f.width(*c).is_some()) } else { true }));
        let Some(f) = sure.cloned().filter(|_| !text.lost) else {
            // Where its characters are can't be told: fine if none can be near.
            if bytes > 0 && st.size != 0.0 {
                let kern: f64 = items.iter().filter_map(|t| t.num()).map(|v| v.abs() / 1000.0).sum();
                let space = (st.char_space.abs() + st.word_space.abs()) / st.size.abs();
                let far = bytes as f64 * (2.0 + space) + kern;
                if text.lost || self.zone.meets(&place(st, &text.tm, [-far, -far, far, far])) {
                    return Err("text in a font whose characters can't be placed".into());
                }
            }
            text.lost = true;
            self.put(op, raw, None, out, st, text);
            return Ok((bytes > 0, false));
        };
        // The runs that stay: where each starts, and its strings and spacing.
        let mut runs: Vec<(M, Vec<Tok>)> = Vec::new();
        let mut far = 0.0f64;
        let mut open = false;
        let mut went = false;
        let (from, behind) = (text.tm, text.drift);
        let part = |w: f64| if f.whole { w - (w * 1000.0).trunc() / 1000.0 } else { 0.0 };
        let along = |tm: &mut M, x: f64| *tm = M([1.0, 0.0, 0.0, 1.0, x, 0.0]).then(tm);
        for t in &items {
            match t {
                Tok::Num(v) => {
                    along(&mut text.tm, -v / 1000.0 * st.size * st.stretch);
                    if open {
                        if let Some(r) = runs.last_mut() {
                            r.1.push(Tok::Num(*v));
                        }
                    }
                }
                Tok::Str(s) => {
                    let mut i = 0;
                    for (code, n) in codes(s, f.wide) {
                        let w = f.width(code).unwrap_or(0.0);
                        let here = text.tm;
                        // (Chinese, Japanese and Korean characters fill their square.)
                        let tall = if f.wide && w >= 0.95 { [-0.12, 0.88] } else { f.ink };
                        let b = if w < 0.0 { [w, tall[0], 0.0, tall[1]] } else { [0.0, tall[0], w.max(0.05), tall[1]] };
                        // All its ink, tails and slants too.
                        let mut ink = [b[0] - 0.2, b[1] - 0.3, b[2] + 0.2, b[3] + 0.3];
                        let mut b = b;
                        if let Some(own) = f.boxes.get(&code) {
                            // (Room for what strays a little out of it.)
                            let by = 0.1 * (own[2] - own[0]).max(own[3] - own[1]);
                            b = *own;
                            ink = [b[0] - by, b[1] - by, b[2] + by, b[3] + by];
                        }
                        let ink = place(st, &here, ink);
                        let mut stays = true;
                        if self.zone.meets(&ink) {
                            let body = place(st, &here, b);
                            let share = self.zone.share(&body);
                            // (What there is of it may be all in the zone though its box isn't: a dot, a dash.)
                            let column = Hull::new(place(st, &here, [b[0], b[1] - 0.3, b[2], b[3] + 0.3]).to_vec());
                            stays = share < GLYPH_SHARE && !column.is_some_and(|b| self.inked.iter().any(|p| b.off(*p) <= 0.0));
                            let size = box_of(body);
                            let big = (size[2] - size[0]).max(size[3] - size[1]);
                            if share > 0.0 && f.drawn && big > 30.0 {
                                // (Not a letter, for all that's known: a drawing, which the font would keep.)
                                return Err("a drawing in a font".into());
                            }
                            if share > 0.02 && share < 0.98 && big > 48.0 {
                                // (Whole or gone is for letters of a usual size.)
                                return Err("big letters partly in there".into());
                            }
                            if stays {
                                self.kept.push(ink);
                            } else {
                                self.lost.push(ink);
                            }
                        }
                        if stays {
                            if !open {
                                runs.push((here, Vec::new()));
                                far = far.max(text.drift.abs());
                                open = true;
                            }
                            if let Some(r) = runs.last_mut() {
                                match r.1.last_mut() {
                                    Some(Tok::Str(v)) => v.extend_from_slice(&s[i..i + n]),
                                    _ => r.1.push(Tok::Str(s[i..i + n].to_vec())),
                                }
                            }
                        } else {
                            open = false;
                            went = true;
                        }
                        i += n;
                        let word = if code == 32 && n == 1 { st.word_space } else { 0.0 };
                        along(&mut text.tm, (w * st.size + st.char_space + word) * st.stretch);
                        text.drift += part(w) * st.size * st.stretch;
                    }
                }
                _ => {}
            }
        }
        let scale = from.then(&st.ctm).stretch();
        if !went {
            if text.afresh {
                self.drift = self.drift.max(behind.abs() * scale);
            }
            self.put(op, raw, Some(from), out, st, text);
            return Ok((bytes > 0, false));
        }
        if st.render >= 4 {
            return Err("text used as a clip".into());
        }
        if !text.on {
            return Err("text outside a text object".into());
        }
        self.drift = self.drift.max(far * scale);
        text.wait.clear();
        text.afresh = true;
        if op.name == b"\"" {
            write_spacing(out, st);
        }
        for (m, run) in &runs {
            write_place(out, m);
            write_tok(out, &Tok::Arr(run.clone()));
            out.extend_from_slice(b"TJ\n");
        }
        Ok((!runs.is_empty(), true))
    }

    /// Writes text that stays, placed as it was or (some before it gone) at `at`.
    fn put(&mut self, op: &Op, raw: &[u8], at: Option<M>, out: &mut Vec<u8>, st: &State, text: &mut Text) {
        if !text.afresh {
            out.append(&mut text.wait);
            text.leading = st.leading;
            out.extend_from_slice(raw);
            out.push(b'\n');
            return;
        }
        if op.name == b"\"" {
            write_spacing(out, st);
        }
        write_place(out, &at.unwrap_or(text.tm));
        if let Some(t) = op.args.last() {
            write_tok(out, t);
        }
        out.extend_from_slice(if op.name == b"TJ" { b"TJ\n" } else { b"Tj\n" });
    }

    /// A graphics state set: what of it matters here, and one to use in its
    /// place if its soft mask draws in the zone.
    fn gs(&mut self, g: &Object, st: &mut State, res: &Res, depth: usize) -> Result<Option<Object>, Undone> {
        let Some(d) = self.doc.dereference(g).ok().and_then(|(_, g)| g.as_dict().ok()).cloned() else { return Ok(None) };
        let num = |k: &[u8]| d.get_deref(k, self.doc).ok().and_then(|v| v.as_float_f64().ok());
        st.width = num(b"LW").unwrap_or(st.width);
        st.cap = num(b"LC").map_or(st.cap, |v| v as i64);
        st.join = num(b"LJ").map_or(st.join, |v| v as i64);
        st.miter = num(b"ML").unwrap_or(st.miter);
        st.alphas = [num(b"CA").unwrap_or(st.alphas[0]), num(b"ca").unwrap_or(st.alphas[1])];
        if let Some(a) = d.get_deref(b"D", self.doc).ok().and_then(|a| a.as_array().ok()) {
            st.dash = (nums(a.first(), self.doc), a.get(1).and_then(|p| p.as_float_f64().ok()).unwrap_or(0.0));
        }
        if d.has(b"Font") {
            // (Programs don't agree on this one.)
            st.font = None;
        }
        let Some(mut mask) = d.get_deref(b"SMask", self.doc).ok().and_then(|m| m.as_dict().ok()).cloned() else { return Ok(None) };
        let Some(id) = mask.get(b"G").ok().and_then(|g| g.as_reference().ok()) else { return Ok(None) };
        Ok(self.form(id, &st.ctm, &res.page, depth)?.map(|new| {
            mask.set("G", Object::Reference(new));
            let mut d = d.clone();
            d.set("SMask", mask);
            Object::Reference(self.doc.add_object(d))
        }))
    }

    /// A form drawn under `ctm`: one to draw in its place, if the zone takes any of it.
    fn form(&mut self, id: ObjectId, ctm: &M, page: &Dictionary, depth: usize) -> Result<Option<ObjectId>, Undone> {
        let key = (id, ctm.0.map(f64::to_bits));
        if let Some(done) = self.forms.get(&key) {
            return Ok(*done);
        }
        let Some(s) = self.doc.get_object(id).ok().and_then(|o| o.as_stream().ok()).cloned() else { return Ok(None) };
        let m = nums(s.dict.get(b"Matrix").ok(), self.doc);
        let m = if let [a, b, c, d, e, f] = m[..] { M([a, b, c, d, e, f]) } else { ID };
        let new = self.stream(&s, m.then(ctm), page, depth)?;
        self.forms.insert(key, new);
        Ok(new)
    }

    /// A stream of content (a form, a pattern) drawn under `ctm`, made again if the zone takes any of it.
    fn stream(&mut self, s: &Stream, ctm: M, page: &Dictionary, depth: usize) -> Result<Option<ObjectId>, Undone> {
        let content = s.get_plain_content_with_limit(MAX_CONTENT).map_err(|e| format!("a form couldn't be read: {e}"))?;
        let own = s.dict.get_deref(b"Resources", self.doc).ok().and_then(|r| r.as_dict().ok()).map(|r| spread(r, self.doc));
        let mut res = Res { own: own.unwrap_or_default(), page: page.clone() };
        let Some(new) = self.content(&content, &mut res, ctm, depth + 1)? else { return Ok(None) };
        let mut dict = s.dict.clone();
        for k in [&b"Filter"[..], b"DecodeParms", b"PieceInfo", b"Metadata", b"Ref", b"OPI", b"LastModified"] {
            dict.remove(k);
        }
        dict.set("Resources", new.res);
        let mut st = Stream::new(dict, new.content);
        let _ = st.compress();
        Ok(Some(self.doc.add_object(st)))
    }

    /// A pattern (its name, and the color it's used with) drawn over `on` (page space): what sets
    /// the one to use instead, if any of what it shows is in the zone. `near`: what it fills is.
    fn pattern(&mut self, (name, colors): (&[u8], &[Tok]), on: Box4, near: bool, res: &Res, base: M, depth: usize) -> Result<Option<(ObjectId, Vec<Tok>)>, Undone> {
        let Some(p) = res.get("Pattern", name).cloned() else { return Ok(None) };
        let Ok((id, p)) = self.doc.dereference(&p) else { return Ok(None) };
        let place = |d: &Dictionary| {
            let m = nums(d.get(b"Matrix").ok(), self.doc);
            if let [a, b, c, d, e, f] = m[..] { M([a, b, c, d, e, f]) } else { ID }.then(&base)
        };
        if let Ok(d) = p.as_dict() {
            if near && d.get(b"Shading").is_ok_and(|s| self.mesh(s, &place(d))) {
                return Err("a shading drawn point by point".into());
            }
            return Ok(None);
        }
        let Ok(s) = p.as_stream().cloned() else { return Ok(None) };
        let content = s.get_plain_content_with_limit(MAX_CONTENT).map_err(|e| format!("a pattern couldn't be read: {e}"))?;
        let lines = !Ops(Lexer { s: &content, i: 0 }).any(|o| matches!(o.name.as_slice(), b"Do" | b"BI" | b"Tj" | b"TJ" | b"'" | b"\"" | b"sh"));
        let m = place(&s.dict);
        let bb = nums(s.dict.get(b"BBox").ok(), self.doc);
        let step = |k: &[u8]| s.dict.get_deref(k, self.doc).ok().and_then(|v| v.as_float_f64().ok()).map(f64::abs).filter(|v| *v > 1e-6);
        let (Some(inv), &[x0, y0, x1, y1], Some(xs), Some(ys)) = (m.inverse(), &bb[..], step(b"XStep"), step(b"YStep")) else { return Err("a pattern couldn't be placed".into()) };
        let on = box_of(corners(on).map(|p| inv.at(p)));
        // The tiles that show.
        let tiles = |lo: f64, hi: f64, a: f64, b: f64, step: f64| ((a - hi) / step + 1e-3).ceil() as i64..=((b - lo) / step - 1e-3).floor() as i64;
        let (tx, ty) = (tiles(x0.min(x1), x0.max(x1), on[0], on[2], xs), tiles(y0.min(y1), y0.max(y1), on[1], on[3], ys));
        let count = |r: &std::ops::RangeInclusive<i64>| (r.end().saturating_sub(*r.start())).saturating_add(1).max(0);
        match (count(&tx), count(&ty)) {
            (0, _) | (_, 0) => Ok(None),
            (1, 1) => {
                let by = M([1.0, 0.0, 0.0, 1.0, *tx.start() as f64 * xs, *ty.start() as f64 * ys]).then(&m);
                let key = (id.unwrap_or_default(), by.0.map(f64::to_bits));
                let new = match self.forms.get(&key).filter(|_| id.is_some()) {
                    Some(done) => *done,
                    None => {
                        let new = self.stream(&s, by, &res.page, depth)?;
                        self.forms.insert(key, new);
                        new
                    }
                };
                Ok(new.map(|n| (n, colors.to_vec())))
            }
            _ if !near => Ok(None),
            // Over and over (or a hatch): what's inside is there outside too.
            (a, b) if a.saturating_mul(b) > 8 => Ok(None),
            _ if lines && (xs * m.0[0].hypot(m.0[1]) < 36.0 && ys * m.0[2].hypot(m.0[3]) < 36.0) => Ok(None),
            _ => Err("a pattern shown a few times".into()),
        }
    }

    /// Whether what a line or text is drawn with has anything in the zone. (Such a page becomes a picture.)
    fn drawn_with(&mut self, p: Option<&Ink>, near: bool, res: &Res, base: M, depth: usize) -> Result<(), Undone> {
        let Some(p) = p else { return Ok(()) };
        if self.pattern((&p.0, &p.1), self.zone.bb, near, res, base, depth)?.is_some() {
            return Err("lines or text drawn with a picture".into());
        }
        Ok(())
    }

    /// Whether a shading holds colors point by point (as a picture does) and reaches into the zone.
    fn mesh(&self, s: &Object, m: &M) -> bool {
        let Ok((_, s)) = self.doc.dereference(s) else { return false };
        let d = match s {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &s.dict,
            _ => return false,
        };
        let (on, m) = match d.get_deref(b"ShadingType", self.doc).ok().and_then(|t| t.as_i64().ok()) {
            Some(4..=7) => (nums(d.get(b"Decode").ok(), self.doc), *m),
            Some(1) => {
                let own = nums(d.get(b"Matrix").ok(), self.doc);
                let own = if let [a, b, c, d, e, f] = own[..] { M([a, b, c, d, e, f]) } else { ID };
                let on = nums(d.get(b"Domain").ok(), self.doc);
                (if on.len() == 4 { on } else { vec![0.0, 1.0, 0.0, 1.0] }, own.then(m))
            }
            _ => return false,
        };
        let [x0, x1, y0, y1, ..] = on[..] else { return true };
        self.zone.meets(&corners([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]).map(|p| m.at(p)))
    }

    /// A picture drawn under `ctm`. `None`: clear of the zone; else the one to draw instead, if any's left.
    fn picture(&mut self, id: ObjectId, ctm: &M) -> Result<Option<Option<ObjectId>>, Undone> {
        let quad = corners([0.0, 0.0, 1.0, 1.0]).map(|p| ctm.at(p));
        if !self.zone.meets(&quad) {
            return Ok(None);
        }
        let Some(s) = self.doc.get_object(id).ok().and_then(|o| o.as_stream().ok()).cloned() else { return Ok(None) };
        let mut size = [0usize; 2];
        for (v, k) in size.iter_mut().zip([&b"Width"[..], b"Height"]) {
            *v = s.dict.get_deref(k, self.doc).ok().and_then(|v| v.as_i64().ok()).filter(|v| (1..100_000).contains(v)).ok_or("a picture without a size")? as usize;
        }
        let pitch = |[w, h]: [usize; 2]| (ctm.0[0].hypot(ctm.0[1]) / w as f64).max(ctm.0[2].hypot(ctm.0[3]) / h as f64);
        let some = |g: &[Vec<std::ops::Range<usize>>]| g.iter().any(|r| !r.is_empty());
        let gone = self.zone.blank(size, ctm);
        if gone.iter().flatten().map(|r| r.len()).sum::<usize>() == size[0] * size[1] {
            return Ok(Some(None));
        }
        let mut finest = pitch(size);
        // Its masks, each with its own dots: a shape may be all in there, over a plain color.
        let mut masks = Vec::new();
        for k in [&b"SMask"[..], b"Mask"] {
            let Some(m) = s.dict.get_deref(k, self.doc).ok().and_then(|m| m.as_stream().ok()).cloned() else { continue };
            let at = |n: &[u8]| m.dict.get_deref(n, self.doc).ok().and_then(|v| v.as_i64().ok()).filter(|v| (1..100_000).contains(v)).map(|v| v as usize);
            let (Some(w), Some(h)) = (at(b"Width"), at(b"Height")) else { return Err("a mask without a size".into()) };
            finest = finest.min(pitch([w, h]));
            let gone = self.zone.blank([w, h], ctm);
            if some(&gone) {
                masks.push((k, m, gone));
            }
        }
        if finest > 2.0 {
            // Dots so big that one partly inside would show well into the zone.
            self.coarse = true;
        } else {
            // (Smoothed, a picture's dots run into the next.)
            self.bleed = self.bleed.max(3.0 * finest);
        }
        if !some(&gone) && masks.is_empty() {
            return Ok(None);
        }
        if matches!(s.dict.get_deref(b"Mask", self.doc), Ok(Object::Array(_))) || s.dict.get_deref(b"SMaskInData", self.doc).is_ok_and(|v| v.as_i64().ok() != Some(0)) {
            return Err("a picture see-through by color".into());
        }
        let mut new = if some(&gone) {
            let mut new = self.blanked(&s, &gone, false)?;
            for k in [&b"SMask"[..], b"Mask"] {
                if let Ok(m) = s.dict.get(k) {
                    new.dict.set(k, m.clone());
                }
            }
            new
        } else {
            s.clone()
        };
        for (k, m, gone) in masks {
            if m.dict.has(b"Matte") {
                return Err("a picture blended with its mask".into());
            }
            let m = self.blanked(&m, &gone, k == b"SMask")?;
            let id = self.doc.add_object(m);
            new.dict.set(k, Object::Reference(id));
        }
        for k in [&b"OC"[..], b"Intent", b"Interpolate", b"StructParent"] {
            if let Ok(v) = s.dict.get(k) {
                new.dict.set(k, v.clone());
            }
        }
        Ok(Some(Some(self.doc.add_object(new))))
    }

    /// Writes `q` and a clip that leaves the zone out. (Not where nothing's drawn anyway.)
    fn clip_out(&self, out: &mut Vec<u8>, ctm: &M) -> bool {
        let Some(inv) = ctm.inverse() else { return false };
        out.extend_from_slice(b"q\n");
        let b = self.zone.bb;
        let pieces: Vec<&Vec<P>> = match &self.zone.whole {
            Some(w) => w.iter().collect(),
            None => self.zone.hulls.iter().map(|h| &h.pts).collect(),
        };
        for pts in pieces {
            let big = [b[0] - 30000.0, b[1] - 30000.0, b[2] + 30000.0, b[3] + 30000.0];
            write_poly(out, &corners(big).map(|p| inv.at(p)), true);
            write_poly(out, &pts.iter().map(|p| inv.at(*p)).collect::<Vec<_>>(), true);
            out.extend_from_slice(b"W* n\n");
        }
        true
    }

    /// A picture stored afresh with pixels blank: white, or black in a soft mask (nothing shows).
    fn blanked(&self, s: &Stream, gone: &[Vec<std::ops::Range<usize>>], soft: bool) -> Result<Stream, Undone> {
        let mut px = (self.read)(self.doc, s).map_err(|e| format!("a picture couldn't be read: {e}"))?;
        if px.h != gone.len() {
            return Err("a picture of another size than it says".into());
        }
        for (y, row) in gone.iter().enumerate() {
            for r in row {
                px.rgb[3 * (y * px.w + r.start)..3 * (y * px.w + r.end)].fill(if soft { 0 } else { 255 });
            }
        }
        let is_mask = matches!(s.dict.get_deref(b"ImageMask", self.doc), Ok(Object::Boolean(true)));
        let photo = s.filters().is_ok_and(|f| f.iter().any(|f| matches!(*f, b"DCTDecode" | b"DCT" | b"JPXDecode")));
        Ok(store(&px, is_mask, soft, photo))
    }
}

/// What two lists of ranges, each in order, have in common.
fn both(a: &[std::ops::Range<usize>], b: &[std::ops::Range<usize>]) -> Vec<std::ops::Range<usize>> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        let r = x.start.max(y.start)..x.end.min(y.end);
        if r.start < r.end {
            out.push(r);
        }
        if x.end < y.end {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// Where a path is on the page.
fn over(path: &[Sub], st: &State) -> Box4 {
    box_of(path.iter().flat_map(|s| s.points()).map(|p| st.ctm.at(p)))
}

fn write_spacing(out: &mut Vec<u8>, st: &State) {
    write_num(out, st.word_space);
    out.extend_from_slice(b"Tw ");
    write_num(out, st.char_space);
    out.extend_from_slice(b"Tc\n");
}

fn write_place(out: &mut Vec<u8>, m: &M) {
    m.0.iter().for_each(|v| write_num(out, *v));
    out.extend_from_slice(b"Tm\n");
}

fn write_dash(out: &mut Vec<u8>, d: &[f64], phase: f64) {
    out.push(b'[');
    d.iter().for_each(|v| write_num(out, *v));
    out.extend_from_slice(b"] ");
    // (An odd list goes round twice before it repeats.)
    let all = d.iter().sum::<f64>() * if d.len() % 2 == 1 { 2.0 } else { 1.0 };
    write_num(out, if all > 0.0 && phase >= 0.0 { phase % all } else { phase });
    out.extend_from_slice(b"d\n");
}

/// The shape a wide line makes, as outlines that all wind one way (filled together they join up).
fn outline(pts: &[P], closed: bool, st: &State) -> Vec<Vec<P>> {
    let h = st.width / 2.0;
    let mut line: Vec<P> = Vec::new();
    for p in pts {
        if line.last().is_none_or(|l: &P| (l[0] - p[0]).hypot(l[1] - p[1]) > 1e-9) {
            line.push(*p);
        }
    }
    if closed && line.len() > 1 && (line[0][0] - line[line.len() - 1][0]).hypot(line[0][1] - line[line.len() - 1][1]) > 1e-9 {
        line.push(line[0]);
    }
    let round = |c: P| -> Vec<P> {
        (0..32).map(|i| (i as f64 * std::f64::consts::TAU / 32.0).sin_cos()).map(|(s, k)| [c[0] + h * k, c[1] + h * s]).collect()
    };
    if line.len() < 2 {
        // A dot, where its ends make one.
        return match (st.cap, line.first()) {
            (1, Some(p)) => vec![round(*p)],
            (2, Some(p)) => vec![corners([p[0] - h, p[1] - h, p[0] + h, p[1] + h]).to_vec()],
            _ => Vec::new(),
        };
    }
    let closed = closed && line.len() > 2;
    let n = line.len() - 1;
    let dir: Vec<P> = line.windows(2).map(|w| ((w[1][0] - w[0][0]), (w[1][1] - w[0][1]))).map(|(x, y)| [x / x.hypot(y), y / x.hypot(y)]).collect();
    let mut out = Vec::new();
    for i in 0..n {
        let (mut a, mut b, u) = (line[i], line[i + 1], dir[i]);
        if st.cap == 2 && !closed {
            if i == 0 {
                a = [a[0] - u[0] * h, a[1] - u[1] * h];
            }
            if i == n - 1 {
                b = [b[0] + u[0] * h, b[1] + u[1] * h];
            }
        }
        let v = [-u[1] * h, u[0] * h];
        out.push(vec![[a[0] - v[0], a[1] - v[1]], [b[0] - v[0], b[1] - v[1]], [b[0] + v[0], b[1] + v[1]], [a[0] + v[0], a[1] + v[1]]]);
    }
    if st.cap == 1 && !closed {
        out.push(round(line[0]));
        out.push(round(line[n]));
    }
    // Corners.
    for i in if closed { 0 } else { 1 }..n {
        let (p, u, v) = (line[i], dir[(i + n - 1) % n], dir[i]);
        let turn = u[0] * v[1] - u[1] * v[0];
        let along = u[0] * v[0] + u[1] * v[1];
        if turn.abs() < 1e-6 && along > 0.0 {
            continue;
        }
        if st.join == 1 {
            out.push(round(p));
            continue;
        }
        // The outer side: right of a left turn.
        let s = if turn > 0.0 { h } else { -h };
        let (a, b) = ([p[0] + u[1] * s, p[1] - u[0] * s], [p[0] + v[1] * s, p[1] - v[0] * s]);
        let mut c = vec![p, a];
        let half = ((1.0 - along) / 2.0).max(0.0).sqrt();
        let sharp = ((1.0 + along) / 2.0).max(0.0).sqrt();
        // (The miter's length over the width: 1 / sin of half the angle between them.)
        if st.join == 0 && sharp > 1e-6 && 1.0 / sharp <= st.miter {
            let t = h * half / sharp;
            c.push([a[0] + u[0] * t, a[1] + u[1] * t]);
        }
        c.push(b);
        if area(&c) < 0.0 {
            c.reverse();
        }
        out.push(c);
    }
    out
}

/// An inline image as a picture of its own.
fn inline(d: &[(Vec<u8>, Tok)], data: &[u8], res: &Res) -> Option<Stream> {
    fn object(t: &Tok) -> Object {
        match t {
            Tok::Num(n) if n.fract() == 0.0 => Object::Integer(*n as i64),
            Tok::Num(n) => Object::Real(*n),
            Tok::Name(n) => Object::Name(match n.as_slice() {
                b"G" => b"DeviceGray".to_vec(),
                b"RGB" => b"DeviceRGB".to_vec(),
                b"CMYK" => b"DeviceCMYK".to_vec(),
                b"I" => b"Indexed".to_vec(),
                b"AHx" => b"ASCIIHexDecode".to_vec(),
                b"A85" => b"ASCII85Decode".to_vec(),
                b"LZW" => b"LZWDecode".to_vec(),
                b"Fl" => b"FlateDecode".to_vec(),
                b"RL" => b"RunLengthDecode".to_vec(),
                b"CCF" => b"CCITTFaxDecode".to_vec(),
                b"DCT" => b"DCTDecode".to_vec(),
                n => n.to_vec(),
            }),
            Tok::Str(s) => Object::String(s.clone(), lopdf::StringFormat::Hexadecimal),
            Tok::Arr(a) => Object::Array(a.iter().map(object).collect()),
            Tok::Dict(d) => Object::Dictionary(d.iter().map(|(k, v)| (k.clone(), object(v))).collect()),
            Tok::Word(w) => match w.as_slice() {
                b"true" => Object::Boolean(true),
                b"false" => Object::Boolean(false),
                _ => Object::Null,
            },
        }
    }
    let mut out = Dictionary::new();
    out.set("Type", Object::Name(b"XObject".to_vec()));
    out.set("Subtype", Object::Name(b"Image".to_vec()));
    for (k, v) in d {
        let key: &[u8] = match k.as_slice() {
            b"BPC" => b"BitsPerComponent",
            b"CS" => b"ColorSpace",
            b"D" => b"Decode",
            b"DP" => b"DecodeParms",
            b"F" => b"Filter",
            b"H" => b"Height",
            b"IM" => b"ImageMask",
            b"I" => b"Interpolate",
            b"W" => b"Width",
            k => k,
        };
        let named = if let (b"ColorSpace", Tok::Name(n)) = (key, v) { res.get("ColorSpace", n).cloned() } else { None };
        out.set(key, named.unwrap_or_else(|| object(v)));
    }
    out.get(b"Width").ok()?;
    out.get(b"Height").ok()?;
    Some(Stream::new(out, data.to_vec()))
}

// ---------------------------------------------------------------------------
// Pictures

/// Pixels as a picture: a stencil, gray for a soft mask, few colors by number,
/// a photo as a JPEG, or as they are.
fn store(px: &Pixels, stencil: bool, soft: bool, photo: bool) -> Stream {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"XObject".to_vec()));
    d.set("Subtype", Object::Name(b"Image".to_vec()));
    d.set("Width", px.w as i64);
    d.set("Height", px.h as i64);
    let packed = |bits: usize, of: &mut dyn FnMut(&[u8]) -> u8| -> Vec<u8> {
        let row = (px.w * bits).div_ceil(8);
        let mut out = vec![0u8; row * px.h];
        for (y, line) in px.rgb.chunks_exact(3 * px.w).enumerate() {
            for (x, p) in line.chunks_exact(3).enumerate() {
                let at = x * bits;
                out[y * row + at / 8] |= of(p) << (8 - bits - at % 8);
            }
        }
        out
    };
    let data;
    if stencil {
        d.set("ImageMask", true);
        d.set("BitsPerComponent", 1);
        // (Drawn black where it paints: 0 paints.)
        data = packed(1, &mut |p| (p[0] >= 128) as u8);
    } else if soft {
        d.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
        d.set("BitsPerComponent", 8);
        data = packed(8, &mut |p| p[1]);
    } else {
        let mut colors: HashMap<[u8; 3], u8> = HashMap::new();
        let mut table: Vec<u8> = Vec::new();
        let few = !photo && {
            let mut last = None;
            px.rgb.chunks_exact(3).all(|p| {
                let p = [p[0], p[1], p[2]];
                if last == Some(p) || colors.contains_key(&p) {
                    last = Some(p);
                    return true;
                }
                if colors.len() == 256 {
                    return false;
                }
                colors.insert(p, colors.len() as u8);
                table.extend_from_slice(&p);
                true
            })
        };
        if few {
            let bits = match colors.len() {
                0..=2 => 1,
                3..=4 => 2,
                5..=16 => 4,
                _ => 8,
            };
            d.set("ColorSpace", vec![Object::Name(b"Indexed".to_vec()), Object::Name(b"DeviceRGB".to_vec()), Object::Integer(colors.len().max(1) as i64 - 1), Object::String(table, lopdf::StringFormat::Hexadecimal)]);
            d.set("BitsPerComponent", bits as i64);
            data = packed(bits, &mut |p| colors[&[p[0], p[1], p[2]]]);
        } else {
            d.set("BitsPerComponent", 8);
            let gray = px.rgb.chunks_exact(3).all(|p| p[0] == p[1] && p[1] == p[2]);
            let mut jpeg = Vec::new();
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 92);
            let (w, h) = (px.w as u32, px.h as u32);
            let done = if gray {
                let g: Vec<u8> = px.rgb.chunks_exact(3).map(|p| p[0]).collect();
                enc.encode(&g, w, h, image::ExtendedColorType::L8)
            } else {
                enc.encode(&px.rgb, w, h, image::ExtendedColorType::Rgb8)
            };
            d.set("ColorSpace", Object::Name(if gray && done.is_ok() { b"DeviceGray".to_vec() } else { b"DeviceRGB".to_vec() }));
            if done.is_ok() {
                d.set("Filter", Object::Name(b"DCTDecode".to_vec()));
                return Stream::new(d, jpeg);
            }
            data = px.rgb.clone();
        }
    }
    let mut s = Stream::new(d, data);
    let _ = s.compress();
    s
}

/// A picture as PDFium shows it pixel for pixel, its masks left off: drawn
/// alone, at its own size, in a document of its own.
fn read_picture(pdfium: &Pdfium, doc: &Document, s: &Stream) -> anyhow::Result<Pixels> {
    let size = |k: &[u8]| -> anyhow::Result<usize> { Ok(s.dict.get_deref(k, doc)?.as_i64()?.clamp(1, 100_000) as usize) };
    let (w, h) = (size(b"Width")?, size(b"Height")?);
    anyhow::ensure!(w * h <= 400_000_000, "too big");
    let mut one = Document::with_version("1.7");
    let mut s = s.clone();
    for k in [&b"SMask"[..], b"Mask", b"OC", b"Alternates", b"OPI", b"Metadata", b"StructParent", b"Interpolate", b"SMaskInData"] {
        s.dict.remove(k);
    }
    // What it refers to (color spaces, decoding tables) comes along.
    let mut ids: HashMap<ObjectId, ObjectId> = HashMap::new();
    fn bring(o: &mut Object, doc: &Document, one: &mut Document, ids: &mut HashMap<ObjectId, ObjectId>, depth: usize) {
        match o {
            Object::Reference(r) => {
                let new = match ids.get(r) {
                    Some(n) => *n,
                    None => {
                        let n = one.new_object_id();
                        ids.insert(*r, n);
                        let mut v = doc.get_object(*r).cloned().unwrap_or(Object::Null);
                        if depth < 16 {
                            bring(&mut v, doc, one, ids, depth + 1);
                        }
                        one.objects.insert(n, v);
                        n
                    }
                };
                *r = new;
            }
            Object::Array(a) => a.iter_mut().for_each(|o| bring(o, doc, one, ids, depth)),
            Object::Dictionary(d) => d.iter_mut().for_each(|(_, o)| bring(o, doc, one, ids, depth)),
            Object::Stream(s) => s.dict.iter_mut().for_each(|(_, o)| bring(o, doc, one, ids, depth)),
            _ => {}
        }
    }
    let mut o = Object::Stream(s);
    bring(&mut o, doc, &mut one, &mut ids, 0);
    let im = one.add_object(o);
    let content = one.add_object(Stream::new(Dictionary::new(), format!("0 g {w} 0 0 {h} 0 0 cm /I Do").into_bytes()));
    let mut pages = Dictionary::new();
    let tree = one.new_object_id();
    let page = one.add_object(dictionary! {
        "Type" => "Page", "Parent" => tree, "Contents" => content,
        "MediaBox" => vec![0.into(), 0.into(), (w as i64).into(), (h as i64).into()],
        "Resources" => dictionary! { "XObject" => dictionary! { "I" => im } },
    });
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Count", 1);
    pages.set("Kids", vec![Object::Reference(page)]);
    one.objects.insert(tree, Object::Dictionary(pages));
    let root = one.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    one.trailer.set("Root", root);
    let mut bytes = Vec::new();
    one.save_to(&mut bytes)?;
    drop(one);
    let pdf = pdfium.load_pdf_from_byte_vec(bytes, None)?;
    let p = pdf.pages().get(0)?;
    anyhow::ensure!(p.objects().iter().any(|o| o.as_image_object().is_some_and(|i| i.width().is_ok_and(|x| x as usize == w))), "PDFium doesn't show it");
    let mut rgb = Vec::with_capacity(3 * w * h);
    render_rows(&p, [w, h], |row| rgb.extend_from_slice(row))?;
    Ok(Pixels { w, h, rgb })
}

/// A page drawn `size` pixels big without its annotations, row by row (RGB).
fn render_rows(p: &PdfPage, size: [usize; 2], mut row: impl FnMut(&[u8])) -> anyhow::Result<()> {
    let band = (8_000_000 / size[0]).clamp(1, size[1]);
    let mut line = vec![0u8; 3 * size[0]];
    for from in (0..size[1]).step_by(band) {
        let img = render_region(p, size, [0, from], [size[0], band.min(size[1] - from)])?;
        for r in img.chunks_exact(size[0]) {
            for (o, c) in line.chunks_exact_mut(3).zip(r) {
                o.copy_from_slice(c);
            }
            row(&line);
        }
    }
    Ok(())
}

/// Part of a page drawn `full` pixels big, without its annotations.
fn render_region(p: &PdfPage, full: [usize; 2], at: [usize; 2], size: [usize; 2]) -> anyhow::Result<Vec<[u8; 3]>> {
    // Drawn by matrix, the one way form fields can be left out too.
    let (sx, sy) = (full[0] as f64 / p.width().value as f64, full[1] as f64 / p.height().value as f64);
    let cfg = PdfRenderConfig::new()
        .set_reverse_byte_order(true)
        .render_annotations(false)
        .reset_matrix(PdfMatrix::new(sx as f32, 0.0, 0.0, sy as f32, -(at[0] as f32), -(at[1] as f32)))?
        .clear_before_rendering(false)
        .clip(0, 0, size[0] as i32, size[1] as i32);
    // (White to start with here: PDFium would only clear as much as the page's own size.)
    let mut raw = vec![255u8; 4 * size[0] * size[1]];
    let mut bmp = PdfBitmap::from_bytes(size[0] as i32, size[1] as i32, PdfBitmapFormat::BGRA, &mut raw)?;
    p.render_into_bitmap_with_config(&mut bmp, &cfg)?;
    drop(bmp);
    let stride = raw.len() / size[1];
    Ok(raw.chunks_exact(stride).flat_map(|r| r[..4 * size[0]].chunks_exact(4).map(|c| [c[0], c[1], c[2]])).collect())
}

// ---------------------------------------------------------------------------
// The whole file

/// How PDFium's check of a page is let off: what the walk knows it left or took.
#[derive(Default)]
struct Report {
    lost: Vec<[P; 4]>,
    kept: Vec<[P; 4]>,
    bleed: f64,
    drift: f64,
}

/// A page's content as one, and its resources.
fn page_parts(doc: &Document, page: ObjectId) -> Result<(Vec<u8>, Dictionary), Undone> {
    let mut content = Vec::new();
    for c in doc.get_page_contents(page) {
        let s = doc.get_object(c).ok().and_then(|o| o.as_stream().ok()).ok_or("its content is missing")?;
        content.extend(s.get_plain_content_with_limit(MAX_CONTENT).map_err(|e| format!("its content couldn't be read: {e}"))?);
        content.push(b'\n');
    }
    let mut at = Some(page);
    let mut res = Dictionary::new();
    for _ in 0..64 {
        let Some(d) = at.and_then(|id| doc.get_dictionary(id).ok()) else { break };
        if let Some(r) = d.get_deref(b"Resources", doc).ok().and_then(|r| r.as_dict().ok()) {
            res = spread(r, doc);
            break;
        }
        at = d.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
    }
    Ok((content, res))
}

fn set_page(doc: &mut Document, page: ObjectId, content: Vec<u8>, res: Dictionary) -> anyhow::Result<()> {
    let mut s = Stream::new(Dictionary::new(), content);
    let _ = s.compress();
    let id = doc.add_object(s);
    let d = doc.get_dictionary_mut(page)?;
    d.set("Contents", Object::Reference(id));
    d.set("Resources", res);
    Ok(())
}

/// A page's content rewritten without what's in `zone`.
fn redo_page(doc: &mut Document, page: ObjectId, zone: &Zone, inked: &[P], read: Reader) -> Result<Report, Undone> {
    let (content, res) = page_parts(doc, page)?;
    let mut w = Walk { doc, zone, inked, read, fonts: HashMap::new(), forms: HashMap::new(), fresh: 0, ops: 0, lost: Vec::new(), kept: Vec::new(), bleed: 0.0, coarse: false, drift: 0.0 };
    let mut res = Res { page: res.clone(), own: res };
    let done = w.content(&content, &mut res, ID, 0)?;
    let report = Report { lost: std::mem::take(&mut w.lost), kept: std::mem::take(&mut w.kept), bleed: w.bleed, drift: w.drift };
    if let Some(r) = done {
        set_page(doc, page, r.content, r.res).map_err(|e| e.to_string())?;
    }
    Ok(report)
}

/// What else on an erased page tells what was there: its thumbnail, editors'
/// own copies, links (and anything not shown) over the zone, and its tags' words.
fn tidy(doc: &mut Document, page: ObjectId, zone: &Zone) {
    let list = doc.get_dictionary(page).ok().and_then(|d| d.get_deref(b"Annots", doc).ok()).and_then(|a| a.as_array().ok()).cloned();
    if let Some(list) = list {
        let (left, gone): (Vec<Object>, Vec<Object>) = list.into_iter().partition(|a| {
                let Some(d) = doc.dereference(a).ok().and_then(|(_, a)| a.as_dict().ok()) else { return true };
                let hidden = d.get_deref(b"F", doc).ok().and_then(|f| f.as_i64().ok()).unwrap_or(0) & 0b10_0010 != 0;
                if name_of(d, b"Subtype", doc) != b"Link" && !hidden {
                    return true;
                }
                let r = nums(d.get(b"Rect").ok(), doc);
                let [x0, y0, x1, y1] = r[..] else { return true };
                zone.share(&corners([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])) < 0.15
        });
        if !gone.is_empty() {
            if let Ok(d) = doc.get_dictionary_mut(page) {
                d.set("Annots", left);
            }
        }
        // Emptied, should anything else name them (tags do); a form field keeps what it is, not what it held.
        for id in gone.iter().filter_map(|a| a.as_reference().ok()) {
            let mut at = Some(id);
            for _ in 0..32 {
                let Some(d) = at.and_then(|id| doc.get_dictionary_mut(id).ok()) else { break };
                if at == Some(id) && !matches!(d.get(b"Subtype").ok().and_then(|s| s.as_name().ok()), Some(b"Widget")) {
                    *d = Dictionary::new();
                    break;
                }
                for k in [&b"V"[..], b"DV", b"RV", b"AP", b"MK", b"TU", b"Contents", b"RC", b"Opt", b"A", b"AA"] {
                    d.remove(k);
                }
                // (Its field too, if it's all there is of it.)
                let up = d.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
                at = up.filter(|p| doc.get_dictionary(*p).ok().and_then(|d| d.get_deref(b"Kids", doc).ok()).and_then(|k| k.as_array().ok()).is_some_and(|k| k.iter().all(|k| gone.contains(k) || k.as_reference().ok() == at)));
            }
        }
    }
    if let Ok(d) = doc.get_dictionary_mut(page) {
        for k in [&b"Thumb"[..], b"PieceInfo", b"Metadata"] {
            d.remove(k);
        }
    }
    // Tags: those on the page, those under them that don't say where they are, and those above.
    const TAG_WORDS: [&[u8]; 5] = [b"Alt", b"ActualText", b"E", b"T", b"A"];
    let on = |d: &Dictionary| d.get(b"Pg").ok().and_then(|p| p.as_reference().ok()) == Some(page);
    // What's right under one: written in it, or (by whichever way) an object of its own.
    fn kids(doc: &Document, d: &Dictionary) -> Vec<(Option<ObjectId>, Dictionary)> {
        let Some((_, k)) = d.get(b"K").ok().and_then(|k| doc.dereference(k).ok()) else { return Vec::new() };
        let of = |o: &Object| doc.dereference(o).ok().and_then(|(id, k)| Some((id, k.as_dict().ok()?.clone())));
        match k {
            Object::Array(a) => a.iter().filter_map(of).collect(),
            _ => d.get(b"K").ok().and_then(of).into_iter().collect(),
        }
    }
    let mut todo: Vec<ObjectId> = Vec::new();
    let mut under: Vec<ObjectId> = Vec::new();
    for (id, o) in &doc.objects {
        let Object::Dictionary(d) = o else { continue };
        if !d.has(b"S") || !d.has(b"K") && !on(d) {
            continue;
        }
        if on(d) {
            under.push(*id);
        }
        // (An element written into this one counts as it.)
        let mut in_it = kids(doc, d);
        let mut here = on(d);
        for _ in 0..32 {
            here |= in_it.iter().any(|k| (k.0.is_none() || !k.1.has(b"S")) && on(&k.1));
            in_it = in_it.iter().filter(|k| k.0.is_none() && k.1.has(b"S")).flat_map(|k| kids(doc, &k.1)).collect();
            if here || in_it.is_empty() {
                break;
            }
        }
        if here {
            todo.push(*id);
        }
    }
    let mut seen: HashSet<ObjectId> = under.iter().copied().collect();
    while let Some(id) = under.pop() {
        todo.push(id);
        let Ok(d) = doc.get_dictionary(id) else { continue };
        for (k, d) in kids(doc, d) {
            if let Some(k) = k.filter(|k| d.has(b"S") && !d.has(b"Pg") && seen.insert(*k)) {
                under.push(k);
            }
        }
    }
    fn hush(d: &mut Dictionary, depth: usize) {
        TAG_WORDS.iter().for_each(|k| drop(d.remove(k)));
        let below: Vec<&mut Object> = match d.get_mut(b"K") {
            Ok(Object::Array(a)) => a.iter_mut().collect(),
            Ok(k) => vec![k],
            _ => Vec::new(),
        };
        for k in below.into_iter().filter_map(|k| k.as_dict_mut().ok()).filter(|k| k.has(b"S")) {
            if depth < 32 {
                hush(k, depth + 1);
            }
        }
    }
    let mut seen = HashSet::new();
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        // (Its kids may be a list of their own.)
        let list = doc.get_dictionary(id).ok().and_then(|d| d.get(b"K").ok()).and_then(|k| k.as_reference().ok());
        if let Some(Object::Array(a)) = list.and_then(|l| doc.objects.get_mut(&l)) {
            a.iter_mut().filter_map(|k| k.as_dict_mut().ok()).filter(|k| k.has(b"S")).for_each(|k| hush(k, 0));
        }
        let Ok(d) = doc.get_dictionary_mut(id) else { continue };
        hush(d, 0);
        todo.extend(d.get(b"P").ok().and_then(|p| p.as_reference().ok()));
    }
}

/// The middles of the characters whose ink is mostly in the zone.
fn inked(page: &PdfPage, zone: &Zone) -> anyhow::Result<Vec<P>> {
    let text = page.text()?;
    let mut out = Vec::new();
    for c in text.chars().iter() {
        let Ok(b) = c.tight_bounds() else { continue };
        let [l, r, t, u] = [b.left(), b.right(), b.top(), b.bottom()].map(|v| v.value as f64);
        if r - l > 0.05 && t - u > 0.05 && meet(&[l, u, r, t], &zone.bb, 0.0) && zone.share(&corners([l, u, r, t])) > 0.6 {
            out.push([(l + r) / 2.0, (t + u) / 2.0]);
        }
    }
    Ok(out)
}

fn apart(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).any(|(x, y)| x.abs_diff(y) > 56)
}

/// Whether `c` is at dot `i` of a picture, or lies between what's right round it:
/// PDFium puts characters and edges on whole dots, so what's written afresh can come out one over
/// (text more: `Walk::drift`).
fn beside(v: &[[u8; 3]], size: [usize; 2], i: usize, c: [u8; 3], by: usize, soft: bool) -> bool {
    let (x, y) = (i % size[0], i / size[0]);
    let (mut lo, mut hi) = ([255u8; 3], [0u8; 3]);
    for y in y.saturating_sub(by)..(y + by + 1).min(size[1]) {
        for q in &v[y * size[0] + x.saturating_sub(by)..y * size[0] + (x + by + 1).min(size[0])] {
            for k in 0..3 {
                (lo[k], hi[k]) = (lo[k].min(q[k]), hi[k].max(q[k]));
            }
        }
    }
    // (A line there may be drawn fainter or darker, more so if it's a `soft` picture of one now.)
    let by = if (0..3).any(|k| hi[k] - lo[k] > 40) { if soft { 170 } else { 100 } } else { 56 };
    (0..3).all(|k| c[k] as i32 >= lo[k] as i32 - by && c[k] as i32 <= hi[k] as i32 + by)
}

/// Whether a page came out right: nothing drawn or readable in the zone, and
/// nothing else changed. A page made a `picture` is looked at as big as that is.
/// Both as PDFium shows them, without annotations.
fn check(before: &PdfPage, after: &PdfPage, m: &ViewToUser, zone: &Zone, r: &Report, picture: Option<f64>) -> anyhow::Result<Result<(), Undone>> {
    let (w, h) = (after.width().value as f64, after.height().value as f64);
    let user = |x: f64, y: f64| -> P {
        let q = m.map(Pos2::new(x as f32, y as f32));
        [q.x as f64, q.y as f64]
    };
    let quads = |v: &[[P; 4]]| -> Vec<Hull> { v.iter().filter_map(|q| Hull::new(q.to_vec())).collect() };
    let (lost, kept) = (quads(&r.lost), quads(&r.kept));
    let within = |v: &[Hull], p: P, by: f64| v.iter().any(|q| p[0] >= q.bb[0] - by && p[0] <= q.bb[2] + by && p[1] >= q.bb[1] - by && p[1] <= q.bb[3] + by && q.off(p) <= by);
    let unit = m.scale() as f64;
    // Text that can still be read there, shown or not.
    for (c, b) in crate::pdf::chars(after)? {
        if c.is_whitespace() || c.is_control() {
            continue;
        }
        let q = user(b.center().x as f64, b.center().y as f64);
        let all = [b.left_top(), b.right_top(), b.right_bottom(), b.left_bottom()].map(|p| user(p.x as f64, p.y as f64));
        if zone.deep(q, 0.5) && (zone.share(&all) > 0.6 || !within(&kept, q, 1.0)) {
            return Ok(Err("text is left".into()));
        }
    }
    // And by where its ink is.
    if !inked(after, zone)?.is_empty() {
        return Ok(Err("a character is left".into()));
    }
    // The zone in view points.
    let view = box_of(corners(zone.bb).map(|p| {
        let q = m.unmap(Pos2::new(p[0] as f32, p[1] as f32));
        [q.x as f64, q.y as f64]
    }));
    // The whole page, then the zone close up.
    let far = (2400.0 / w.max(h)).min(2.0);
    let near = [(view[0] - 12.0).max(0.0), (view[1] - 12.0).max(0.0), (view[2] + 12.0).min(w), (view[3] + 12.0).min(h)];
    let close = (2400.0 / (near[2] - near[0]).max(near[3] - near[1]).max(1.0)).min(6.0);
    let mut parts = vec![(far, [0.0, 0.0, w, h]), (close, near)];
    if let Some(k) = picture {
        let band = (6e6 / (k * k * w)).max(8.0);
        // (Each running on a little into the next, to see what's beside a dot.)
        parts = (0..(h / band).ceil() as usize).map(|i| (k, [0.0, (i as f64 * band - 8.0 / k).max(0.0), w, ((i + 1) as f64 * band + 8.0 / k).min(h)])).collect();
    }
    let (mut changed, mut shown) = (0, 0);
    for (k, part) in parts {
        if part[2] <= part[0] || part[3] <= part[1] {
            continue;
        }
        let full = [((w * k).round() as usize).max(1), ((h * k).round() as usize).max(1)];
        let at = [(part[0] * k) as usize, (part[1] * k) as usize];
        let size = [(((part[2] * k).ceil() as usize).min(full[0])).saturating_sub(at[0]).max(1), (((part[3] * k).ceil() as usize).min(full[1])).saturating_sub(at[1]).max(1)];
        let (a, b) = (render_region(before, full, at, size)?, render_region(after, full, at, size)?);
        let px = unit / k;
        let bleed = r.bleed;
        let over = if picture.is_some() { 2 } else { 1 } + (r.drift.min(1.5) / px).ceil() as usize;
        let mut left = 0;
        if picture.is_none() {
            (changed, shown) = (0, 0);
        }
        // Which of these dots are all in the zone.
        let to = |x: usize, y: usize| user((at[0] + x) as f64 * w / full[0] as f64, (at[1] + y) as f64 * h / full[1] as f64);
        let (bl, br, tl) = (to(0, size[1]), to(size[0], size[1]), to(0, 0));
        let inside = zone.blank(size, &M([br[0] - bl[0], br[1] - bl[1], tl[0] - bl[0], tl[1] - bl[1], bl[0], bl[1]]));
        for (i, (&pa, &pb)) in a.iter().zip(&b).enumerate() {
            // (A picture's dots, blanked one by one, run into the next a little where it's drawn.)
            let white = pb.iter().all(|c| *c > if picture.is_some() { 215 } else { 235 });
            let apart = apart(pa, pb) && !(beside(&b, size, i, pa, over, picture.is_some()) && beside(&a, size, i, pb, over, picture.is_some()));
            if white && !apart {
                continue;
            }
            let p = user((at[0] as f64 + (i % size[0]) as f64 + 0.5) * w / full[0] as f64, (at[1] as f64 + (i / size[0]) as f64 + 0.5) * h / full[1] as f64);
            if inside[i / size[0]].iter().any(|r| r.contains(&(i % size[0]))) {
                if !white && zone.deep(p, bleed + 2.0 * px) && !within(&kept, p, px) {
                    // (Edges are put on whole dots: one or two may stray in, not far.)
                    left += if zone.deep(p, bleed + 4.0 * px) { 8 } else { 1 };
                    if left > 16 {
                        return Ok(Err("something is still drawn".into()));
                    }
                }
                continue;
            }
            if !apart {
                continue;
            }
            let off = zone.off(p);
            let row = i / size[0];
            if picture.is_some() && (row < 4 && at[1] > 0 || row + 4 >= size[1] && at[1] + size[1] < full[1]) {
                continue;
            }
            // (A picture may end a dot short of the page's edge.)
            let edge = picture.is_some() && (i % size[0] < 2 || i % size[0] + 2 >= size[0] || (at[1] + i / size[0]) < 2 || at[1] + i / size[0] + 2 >= full[1]);
            if !edge && off > bleed + (if picture.is_some() { 4.0 } else { 2.0 }) * px && !within(&lost, p, px) {
                changed += 1;
            }
        }
        // (On a page drawn full, more edges meet and come out a shade off. A picture is what was
        // seen already, a little softer.)
        shown += a.iter().filter(|c| c.iter().any(|c| *c < 236)).count();
        if changed > 24 + shown / if picture.is_some() { 500 } else { 5000 } {
            return Ok(Err(format!("{changed} dots outside it changed")));
        }
    }
    Ok(Ok(()))
}

/// Whether a page drawn `size` big is missing something it shows drawn `small`:
/// PDFium leaves things out of some pages drawn big.
fn missing(small: &[[u8; 3]], of: [usize; 2], big: &[u8], size: [usize; 2]) -> bool {
    const B: usize = 12;
    let luma = |c: &[u8]| (c[0] as i32 * 3 + c[1] as i32 * 6 + c[2] as i32) / 10;
    let span = |v: &mut dyn Iterator<Item = i32>| v.fold((255, 0), |(a, b), v| (v.min(a), v.max(b)));
    let mut gone = 0;
    for y in (0..of[1]).step_by(B) {
        for x in (0..of[0]).step_by(B) {
            let (x1, y1) = ((x + B).min(of[0]), (y + B).min(of[1]));
            let (lo, hi) = span(&mut (y..y1).flat_map(|y| small[y * of[0] + x..y * of[0] + x1].iter().map(|c| luma(c))));
            if hi - lo < 100 {
                continue;
            }
            let to = |v: usize, i: usize| (v * size[i] / of[i]).min(size[i]);
            let (bx, by) = (to(x.saturating_sub(2), 0)..to(x1 + 2, 0), to(y.saturating_sub(2), 1)..to(y1 + 2, 1));
            let (lo, hi) = span(&mut by.flat_map(|y| big[3 * (y * size[0] + bx.start)..3 * (y * size[0] + bx.end)].chunks_exact(3).map(luma)));
            gone += (hi - lo < 12) as usize;
        }
    }
    gone > 4
}

/// The page as a picture, blank in the zone, its content and resources let go: how many dots a point.
fn make_picture(doc: &mut Document, page: ObjectId, look: &PdfPage, m: &ViewToUser, zone: &Zone) -> anyhow::Result<f64> {
    let (w, h) = (look.width().value as f64, look.height().value as f64);
    // 300 dpi, or as fine as a big sheet allows.
    let mut k = (300.0 / 72.0f64).min((90e6 / (w * h)).sqrt());
    let far = (2400.0 / w.max(h)).min(2.0);
    let of = |k: f64| [((w * k).round() as usize).max(1), ((h * k).round() as usize).max(1)];
    let small = render_region(look, of(far), [0, 0], of(far))?;
    let (size, mut rgb) = loop {
        let size = of(k);
        let mut rgb = Vec::with_capacity(3 * size[0] * size[1]);
        render_rows(look, size, |r| rgb.extend_from_slice(r))?;
        if k <= far || !missing(&small, of(far), &rgb, size) {
            break (size, rgb);
        }
        k = (k / 1.5).max(far);
    };
    let at = |x: f64, y: f64| {
        let q = m.map(Pos2::new((x * w) as f32, (y * h) as f32));
        [q.x as f64, q.y as f64]
    };
    let (bl, br, tl) = (at(0.0, 1.0), at(1.0, 1.0), at(0.0, 0.0));
    let place = M([br[0] - bl[0], br[1] - bl[1], tl[0] - bl[0], tl[1] - bl[1], bl[0], bl[1]]);
    let gone = zone.blank(size, &place);
    // (With the dots partly inside: drawn again, a dot may land one over.)
    for (y, row) in gone.iter().enumerate() {
        for y in y.saturating_sub(1)..(y + 2).min(size[1]) {
            for r in row {
                rgb[3 * (y * size[0] + r.start.saturating_sub(1))..3 * (y * size[0] + (r.end + 1).min(size[0]))].fill(255);
            }
        }
    }
    let id = doc.add_object(store(&Pixels { w: size[0], h: size[1], rgb }, false, false, false));
    let mut c = b"q ".to_vec();
    place.0.iter().for_each(|v| write_num(&mut c, *v));
    c.extend_from_slice(b"cm /Page Do Q");
    set_page(doc, page, c, dictionary! { "XObject" => dictionary! { "Page" => id } })?;
    Ok(k)
}

/// Writes `src` (a file PDFium wrote) to `out` with the areas erased on its
/// pages (outlines in view points, by page) taken out for good. The pages that
/// had to be made pictures. What it writes still holds the old content further
/// back in the file: it's for PDFium to read and write again, which lets that go.
pub fn erase(pdfium: &Pdfium, src: &Path, out: &Path, areas: &BTreeMap<usize, Vec<Vec<Pos2>>>) -> anyhow::Result<Vec<usize>> {
    let bytes = std::fs::read(src)?;
    let mut doc = Document::load_mem(&bytes).map_err(|e| anyhow::anyhow!("couldn't take out what's erased: {e}"))?;
    anyhow::ensure!(!doc.is_encrypted(), "couldn't take out what's erased: the PDF is locked");
    let was = pdfium.load_pdf_from_file(src, None)?;
    let last = doc.objects.keys().map(|k| k.0).max().unwrap_or(0);
    let ids = doc.get_pages();
    let old: HashMap<ObjectId, Object> = doc.objects.iter().filter(|(_, o)| !matches!(o, Object::Stream(_))).map(|(k, v)| (*k, v.clone())).collect();
    let read = |d: &Document, s: &Stream| read_picture(pdfium, d, s);
    struct Job {
        page: usize,
        id: ObjectId,
        m: ViewToUser,
        zone: Zone,
        report: Report,
        /// Made a picture (or to be): how many dots a point.
        picture: Option<f64>,
    }
    // What the pages to be changed draw with.
    let used: HashSet<ObjectId> = areas.keys().filter_map(|p| ids.get(&(*p as u32 + 1))).flat_map(|id| crate::pages::page_names(&doc, *id)).collect();
    let mut jobs = Vec::new();
    // Each page as it was, loaded once (a dense sheet takes a good part of a second to read).
    let mut looks = Vec::new();
    for (&page, outlines) in areas {
        let Some(&id) = ids.get(&(page as u32 + 1)) else { continue };
        let look = was.pages().get(page as PdfPageIndex)?;
        let m = ViewToUser::for_page(&look)?;
        let user: Vec<Vec<P>> = outlines.iter().map(|o| o.iter().map(|p| m.map(*p)).map(|p| [p.x as f64, p.y as f64]).collect()).collect();
        let zone = Zone::new(&user);
        if zone.hulls.is_empty() {
            continue;
        }
        let (report, picture) = match redo_page(&mut doc, id, &zone, &inked(&look, &zone)?, &read) {
            Ok(r) => (r, None),
            Err(why) => {
                eprintln!("greenline: page {} is exported as a picture: {why}", page + 1);
                (Report::default(), Some(0.0))
            }
        };
        tidy(&mut doc, id, &zone);
        jobs.push(Job { page, id, m, zone, report, picture });
        looks.push(look);
    }
    if jobs.is_empty() {
        std::fs::copy(src, out)?;
        return Ok(Vec::new());
    }
    for (j, look) in jobs.iter_mut().zip(&looks).filter(|(j, _)| j.picture.is_some()) {
        j.picture = Some(make_picture(&mut doc, j.id, look, &j.m, &j.zone)?);
    }
    // Editors' own copies of the whole document, and pictures of its pages.
    if let Ok(c) = doc.catalog_mut() {
        c.remove(b"PieceInfo");
        if let Some(x) = c.get(b"Metadata").ok().and_then(|m| m.as_reference().ok()) {
            let thumbs = doc.get_object(x).ok().and_then(|o| o.as_stream().ok()).and_then(|s| s.get_plain_content_with_limit(64 << 20).ok()).is_none_or(|c| c.windows(10).any(|w| w == b"Thumbnails"));
            if thumbs {
                doc.catalog_mut()?.remove(b"Metadata");
            }
        }
    }
    let look = |b: &[u8], p: &[usize]| crate::pages::looks(pdfium, b, p);
    crate::pages::let_go(&mut doc, &look, Some(&used))?;
    let write = |doc: &Document| -> anyhow::Result<()> {
        let prev = crate::native::load_light(&bytes)?;
        let mut inc = lopdf::IncrementalDocument::create_from(bytes.clone(), prev);
        for (id, o) in &doc.objects {
            let same = match (o, old.get(id)) {
                (Object::Stream(_), None) => id.0 <= last,
                (o, Some(w)) => o == w,
                _ => false,
            };
            if !same {
                inc.new_document.set_object(*id, o.clone());
            }
        }
        inc.new_document.max_id = inc.new_document.max_id.max(doc.max_id);
        let mut w = std::io::BufWriter::new(std::fs::File::create(out)?);
        inc.save_to(&mut w)?;
        std::io::Write::flush(&mut w)?;
        Ok(())
    };
    write(&doc)?;
    let now = pdfium.load_pdf_from_file(out, None)?;
    let mut redo = false;
    for (j, b) in jobs.iter_mut().zip(&looks) {
        let a = now.pages().get(j.page as PdfPageIndex)?;
        if let Err(why) = check(b, &a, &j.m, &j.zone, &j.report, j.picture)? {
            anyhow::ensure!(j.picture.is_none(), "couldn't take out what's erased on page {}: {why}", j.page + 1);
            eprintln!("greenline: page {} is exported as a picture: {why}", j.page + 1);
            j.picture = Some(make_picture(&mut doc, j.id, b, &j.m, &j.zone)?);
            redo = true;
            j.report = Report::default();
        }
    }
    if redo {
        drop(now);
        crate::pages::let_go(&mut doc, &look, Some(&used))?;
        write(&doc)?;
        let now = pdfium.load_pdf_from_file(out, None)?;
        for (j, b) in jobs.iter().zip(&looks).filter(|(j, _)| j.picture.is_some()) {
            let a = now.pages().get(j.page as PdfPageIndex)?;
            if let Err(why) = check(b, &a, &j.m, &j.zone, &j.report, j.picture)? {
                anyhow::bail!("couldn't take out what's erased on page {}: {why}", j.page + 1);
            }
        }
    }
    Ok(jobs.iter().filter(|j| j.picture.is_some()).map(|j| j.page).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annot::{Annot, Kind, Style};
    use crate::render::{ExportMode, Exported};
    use egui::pos2;

    fn note(page: usize, kind: Kind) -> Annot {
        Annot { id: 1, page, group: None, wrap_w: None, kind, color: [200, 0, 0], width: 1.5, style: Style::default(), info: Default::default() }
    }

    fn erased(pts: &[(f32, f32)]) -> Annot {
        let mut a = note(0, Kind::Poly { pts: pts.iter().map(|p| pos2(p.0, p.1)).collect(), closed: true });
        a.style = Style { erase: true, flat: true, ..Style::default() };
        a
    }

    fn boxed(x0: f32, y0: f32, x1: f32, y1: f32) -> Annot {
        erased(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
    }

    /// A PDF with a page (400 x 400) for each content, all with the same resources.
    fn made(contents: &[&str], res: impl FnOnce(&mut Document) -> Dictionary, page: impl Fn(&mut Document, &mut Dictionary)) -> Vec<u8> {
        let mut doc = Document::with_version("1.7");
        let tree = doc.new_object_id();
        let mut r = res(&mut doc);
        if !r.has(b"Font") {
            r.set("Font", dictionary! { "F" => dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" } });
        }
        let r = doc.add_object(r);
        let kids: Vec<Object> = contents
            .iter()
            .map(|c| {
                let c = doc.add_object(Stream::new(Dictionary::new(), c.as_bytes().to_vec()));
                let mut p = dictionary! { "Type" => "Page", "Parent" => tree, "MediaBox" => vec![0.into(), 0.into(), 400.into(), 400.into()], "Contents" => c, "Resources" => r };
                page(&mut doc, &mut p);
                doc.add_object(p).into()
            })
            .collect();
        doc.objects.insert(tree, Object::Dictionary(dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids }));
        let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
        doc.trailer.set("Root", root);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    struct Out {
        done: Exported,
        bytes: Vec<u8>,
        /// Every stream in the file, as it reads, and the rest of its objects.
        all: Vec<u8>,
        text: Vec<String>,
        looks: Vec<egui::ColorImage>,
        was: Vec<egui::ColorImage>,
    }

    impl Out {
        fn holds(&self, what: &str) -> bool {
            self.all.windows(what.len()).any(|w| w == what.as_bytes())
        }
        /// The page at a point (view), two dots a point.
        fn at(&self, page: usize, x: f32, y: f32) -> egui::Color32 {
            self.looks[page][((x * 2.0) as usize, (y * 2.0) as usize)]
        }
        /// Nothing changed but in these boxes (view).
        fn same_but(&self, page: usize, boxes: &[[f32; 4]]) {
            let (a, b) = (&self.was[page], &self.looks[page]);
            for y in 0..a.size[1] {
                for x in 0..a.size[0] {
                    let (vx, vy) = (x as f32 / 2.0 + 0.25, y as f32 / 2.0 + 0.25);
                    let d = (0..3).map(|i| a[(x, y)].to_array()[i].abs_diff(b[(x, y)].to_array()[i])).max().unwrap();
                    assert!(d < 60 || boxes.iter().any(|b| vx > b[0] - 1.0 && vx < b[2] + 1.0 && vy > b[1] - 1.0 && vy < b[3] + 1.0), "page {page} changed at {vx}, {vy}: {:?} {:?}", a[(x, y)], b[(x, y)]);
                }
            }
        }
    }

    fn exported(name: &str, pdf: Vec<u8>, annots: &[Annot], mode: ExportMode) -> Out {
        let _guard = crate::render::tests::PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = crate::render::tests::test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-redact-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        std::fs::write(&src, &pdf).unwrap();
        let done = crate::render::export(pdfium, &src, None, &out, annots, &HashMap::new(), mode, "Test", &[]).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "nothing left on the way");
        let bytes = std::fs::read(&out).unwrap();
        // (Every revision's objects: an old one would be found by its header.)
        let doc = Document::load_mem(&bytes).unwrap();
        let mut all = Vec::new();
        for (id, o) in &doc.objects {
            all.extend_from_slice(format!("\n{id:?} {o:?}\n").as_bytes());
            if let Object::Stream(s) = o {
                all.extend(s.get_plain_content().unwrap_or_default());
            }
        }
        let headers = bytes.windows(5).filter(|w| w == b" obj\n" || w == b" obj\r" || w == b" obj<").count();
        assert!(headers <= doc.objects.len() + 8, "{headers} objects written, {} in use", doc.objects.len());
        let pages: Vec<usize> = (0..doc.get_pages().len()).collect();
        let look = |b: &[u8]| -> Vec<egui::ColorImage> {
            let d = pdfium.load_pdf_from_byte_slice(b, None).unwrap();
            pages.iter().map(|p| crate::render::render_page_region(&d.pages().get(*p as i32).unwrap(), 2.0, [0, 0], [800, 800]).unwrap()).collect()
        };
        let d = pdfium.load_pdf_from_byte_slice(&bytes, None).unwrap();
        let text = pages.iter().map(|p| d.pages().get(*p as i32).unwrap().text().unwrap().all()).collect();
        let r = Out { done, all, text, looks: look(&bytes), was: look(&pdf), bytes: bytes.clone() };
        drop(d);
        let _ = std::fs::remove_dir_all(&dir);
        r
    }

    fn plain(_: &mut Document) -> Dictionary {
        Dictionary::new()
    }

    #[test]
    fn text_under_an_erased_area_is_gone() {
        // (Lines' baselines at view y 100, 150, 200, 250, 300.)
        let c = "BT /F 20 Tf 50 300 Td (Keep this line) Tj 0 -50 Td (Before SECRETWORD after) Tj 0 -50 Td (Below it) Tj ET \
                 BT /F 20 Tf 25 TL 50 175 Td [(Kern) -500 (ed HIDDEN) -200 (KEPT)] TJ T* (Next) ' ET \
                 /Span <</ActualText (SECRETWORD)>> BDC BT 3 Tr /F 12 Tf 120 240 Td (INVISIBLE) Tj ET EMC";
        let pdf = made(&[c], plain, |_, _| ());
        // SECRETWORD: from 50 + "Before " to " after"; HIDDEN likewise.
        let annots = [boxed(113.0, 130.0, 260.0, 165.0), boxed(129.0, 205.0, 208.0, 231.0)];
        let o = exported("text", pdf.clone(), &annots, ExportMode::Flatten);
        assert!(o.done.pictures.is_empty(), "{:?}", o.done);
        for gone in ["SECRET", "WORD", "HIDDEN", "INVIS", "53454352"] {
            assert!(!o.text[0].contains(gone) && !o.holds(gone), "{gone}: {}", o.text[0]);
        }
        for kept in ["Keep this line", "Before", "after", "Below it", "Kern", "KEPT", "Next"] {
            assert!(o.text[0].contains(kept), "{kept}: {}", o.text[0]);
        }
        o.same_but(0, &[[113.0, 130.0, 260.0, 165.0], [129.0, 205.0, 208.0, 231.0]]);
        // An editable export covers it, as before.
        let o = exported("text-editable", pdf, &annots, ExportMode::Editable);
        assert!(o.holds("SECRETWORD"));
    }

    #[test]
    fn lines_and_fills_are_cut_at_the_outline() {
        let c = "1 0 0 RG 2 w 20 200 m 380 200 l S \
                 0 0 1 RG 1 w [12 5 3] 4 d 20 190 m 200 230 l 380 190 l S [] 0 d \
                 0 0.5 0 rg 120 120 80 160 re 140 140 40 120 re f* \
                 10 w 0.5 G 60 60 280 280 re S \
                 0 G 1 w 210 210 m 220 260 260 260 270 210 c b \
                 q 0.01 0 0 0.01 0 0 cm 100 w 17777 18888 m 18999 19111 l S Q \
                 5 w 1 J 100.5 100 m 100.5 390 l S";
        // A slanted area, and an L.
        let annots = [erased(&[(100.0, 150.0), (240.0, 130.0), (260.0, 230.0), (130.0, 250.0)]), erased(&[(20.0, 20.0), (90.0, 20.0), (90.0, 50.0), (50.0, 50.0), (50.0, 90.0), (20.0, 90.0)])];
        let o = exported("lines", made(&[c], plain, |_, _| ()), &annots, ExportMode::Flatten);
        assert!(o.done.pictures.is_empty(), "{:?}", o.done);
        for gone in ["17777", "18999", "19111"] {
            assert!(!o.holds(gone), "{gone}");
        }
        // Both ends of each still there, and the white in between.
        assert!(o.at(0, 30.0, 200.0).r() > 200 && o.at(0, 30.0, 200.0).g() < 90, "{:?}", o.at(0, 30.0, 200.0));
        assert_eq!(o.at(0, 180.0, 190.0), egui::Color32::WHITE);
        let zone = Zone::new(&annots.iter().map(|a| if let Kind::Poly { pts, .. } = &a.kind { pts.iter().map(|p| [p.x as f64, p.y as f64]).collect() } else { Vec::new() }).collect::<Vec<_>>());
        let (a, b) = (&o.was[0], &o.looks[0]);
        for y in 0..800 {
            for x in 0..800 {
                let off = zone.off([x as f64 / 2.0 + 0.25, y as f64 / 2.0 + 0.25]);
                let d = (0..3).map(|i| a[(x, y)].to_array()[i].abs_diff(b[(x, y)].to_array()[i])).max().unwrap();
                assert!(off < 1.0 || d < 60, "changed at {x}, {y} ({off})");
                assert!(off > -1.0 || b[(x, y)] == egui::Color32::WHITE, "left at {x}, {y}");
            }
        }
    }

    /// A gray picture 100 dots a side whose middle rows spell something out, drawn at (100, 100) 200 across.
    fn picture(doc: &mut Document) -> ObjectId {
        let px: Vec<u8> = (0..100 * 100).map(|i| if (4000..6000).contains(&i) { b"TOPSECRET!"[i % 10] } else { 90 }).collect();
        doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 100, "Height" => 100, "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray" }, px))
    }

    #[test]
    fn picture_pixels_go_wherever_the_picture_is_drawn_from() {
        let res = |doc: &mut Document| {
            let im = picture(doc);
            let fm = doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 1.into(), 1.into()], "Resources" => dictionary! { "XObject" => dictionary! { "Im" => im } } }, b"/Im Do".to_vec()));
            let pat = doc.add_object(Stream::new(dictionary! { "Type" => "Pattern", "PatternType" => 1, "PaintType" => 1, "TilingType" => 1, "BBox" => vec![0.into(), 0.into(), 200.into(), 200.into()], "XStep" => 200, "YStep" => 200, "Matrix" => vec![1.into(), 0.into(), 0.into(), 1.into(), 100.into(), 100.into()], "Resources" => dictionary! { "XObject" => dictionary! { "Im" => im } } }, b"200 0 0 200 0 0 cm /Im Do".to_vec()));
            dictionary! { "XObject" => dictionary! { "Im" => im, "Fm" => fm }, "Pattern" => dictionary! { "P" => pat } }
        };
        let place = "q 200 0 0 200 100 100 cm";
        let all: [String; 4] = [format!("{place} /Im Do Q"), format!("{place} /Fm Do Q"), "/Pattern cs /P scn 100 100 200 200 re f".into(), "BT /F 12 Tf 20 20 Td (Another page) Tj ET".into()];
        for c in &all[..3] {
            // The page beside it names the picture too (resources in common), but doesn't draw it.
            let o = exported("picture", made(&[c, &all[3]], res, |_, _| ()), &[boxed(90.0, 175.0, 310.0, 225.0)], ExportMode::Flatten);
            assert!(o.done.pictures.is_empty(), "{c}: {:?}", o.done);
            assert!(!o.holds("TOPSECRET"), "{c}");
            assert_eq!(o.at(0, 200.0, 200.0), egui::Color32::WHITE);
            assert!(o.at(0, 200.0, 130.0).r().abs_diff(90) < 4, "{c}: the rest stays: {:?}", o.at(0, 200.0, 130.0));
            o.same_but(0, &[[90.0, 175.0, 310.0, 225.0]]);
            o.same_but(1, &[]);
        }
        // Drawn on that page as well, it stays there.
        let o = exported("picture-both", made(&[&all[0], &all[0]], res, |_, _| ()), &[boxed(90.0, 175.0, 310.0, 225.0)], ExportMode::Flatten);
        assert!(o.holds("TOPSECRET"));
        o.same_but(1, &[]);
        // Whole, it goes.
        let o = exported("picture-whole", made(&[&all[0]], res, |_, _| ()), &[boxed(90.0, 90.0, 310.0, 310.0)], ExportMode::Flatten);
        assert!(!o.holds("TOPSECRET") && !o.holds("Image"));
        // Written into the page, likewise.
        let hexed: String = (0..64).map(|i| if (24..40).contains(&i) { "53" } else { "5A" }).collect();
        let c = format!("q 200 0 0 200 100 100 cm BI /W 8 /H 8 /BPC 8 /CS /G /F /AHx ID {hexed}> EI Q");
        let o = exported("picture-inline", made(&[&c], plain, |_, _| ()), &[boxed(90.0, 175.0, 310.0, 225.0)], ExportMode::Flatten);
        assert!(o.done.pictures.is_empty() && !o.holds("5353"), "{:?}", o.done);
        assert!(o.at(0, 200.0, 130.0).r().abs_diff(0x5A) < 4);
    }

    #[test]
    fn shapes_in_masks_shadings_and_fonts_go() {
        let res = |doc: &mut Document| {
            // Two plain dots, what's seen being in their mask: a sheet with a square in the middle.
            let mask: Vec<u8> = (0..80 * 80).map(|i| if (30..50).contains(&(i % 80)) && (30..50).contains(&(i / 80)) { 254 } else { 0 }).collect();
            let mask = doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 80, "Height" => 80, "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray" }, mask));
            let im = doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 2, "Height" => 1, "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray", "SMask" => mask }, vec![0, 0]));
            let shade = dictionary! { "ShadingType" => 2, "ColorSpace" => "DeviceGray", "Coords" => vec![0.into(), 0.into(), 400.into(), 0.into()], "Extend" => vec![true.into(), true.into()], "Function" => dictionary! { "FunctionType" => 2, "Domain" => vec![0.into(), 1.into()], "C0" => vec![Object::Real(0.2)], "C1" => vec![Object::Real(0.4)], "N" => 1 } };
            // Characters far smaller than their font's size, which only they say.
            let glyph = doc.add_object(Stream::new(dictionary! {}, b"25 0 0 0 20 27 d1 0 0 20 27 re f".to_vec()));
            let font = dictionary! {
                "Type" => "Font", "Subtype" => "Type3", "FontBBox" => vec![0.into(), 0.into(), 0.into(), 0.into()], "FontMatrix" => vec![Object::Real(0.004), 0.into(), 0.into(), Object::Real(0.004), 0.into(), 0.into()],
                "CharProcs" => dictionary! { "a" => glyph }, "Encoding" => dictionary! { "Type" => "Encoding", "Differences" => vec![97.into(), "a".into()] }, "FirstChar" => 97, "LastChar" => 97, "Widths" => vec![25.into()]
            };
            dictionary! { "XObject" => dictionary! { "Im" => im }, "Shading" => dictionary! { "S" => shade }, "Font" => dictionary! { "T" => font } }
        };
        // The square, the shading and the characters' second half are at (200, 200).
        for (c, there) in [("q 200 0 0 200 100 100 cm /Im Do Q", None), ("/S sh", Some([350.0, 300.0])), ("BT /T 100 Tf 150 195 Td (aaaaaaaa) Tj ET", Some([154.0, 200.0]))] {
            let o = exported("inside", made(&[c], res, |_, _| ()), &[boxed(170.0, 170.0, 330.0, 230.0)], ExportMode::Flatten);
            assert!(o.done.pictures.is_empty(), "{c}: {:?}", o.done);
            assert!(!o.all.windows(20).any(|w| w == [254; 20]), "{c}: the shape is still in its mask");
            assert!(!o.holds("aaaa"), "{c}: the characters are still there");
            if let Some([x, y]) = there {
                assert!(o.at(0, x, y).r() < 120, "{c}: the rest stays: {:?}", o.at(0, x, y));
            }
            o.same_but(0, &[[165.0, 165.0, 335.0, 235.0]]);
        }
    }

    /// A box (150, 150, 250, 250) with ragged sides: many pieces, none as tall as a dot.
    fn ragged() -> Annot {
        let mut pts: Vec<(f32, f32)> = (0..=200).map(|i| (150.0 - 4.0 * (i % 2) as f32, 150.0 + 0.5 * i as f32)).collect();
        pts.extend((0..=200).rev().map(|i| (250.0 + 4.0 * (i % 2) as f32, 150.13 + 0.499 * i as f32)));
        erased(&pts)
    }

    /// A 400 x 400 gray picture, a page's size, with a square (180..220) of 7s in it.
    fn seven(doc: &mut Document) -> ObjectId {
        let px: Vec<u8> = (0..400 * 400).map(|i| if (180..220).contains(&(i % 400)) && (180..220).contains(&(i / 400)) { 7 } else { 200 }).collect();
        doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 400, "Height" => 400, "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray" }, px))
    }

    #[test]
    fn a_ragged_outline_hides_all_of_a_picture() {
        let res = |doc: &mut Document| dictionary! { "XObject" => dictionary! { "Im" => seven(doc) }, "Font" => dictionary! { "Odd" => dictionary! { "Type" => "Font", "Subtype" => "TrueType", "BaseFont" => "NoSuchFont" } } };
        // As it is, then made a picture (for a font whose characters can't be placed).
        for (c, picture) in [("q 400 0 0 400 0 0 cm /Im Do Q", false), ("q 400 0 0 400 0 0 cm /Im Do Q BT /Odd 12 Tf 190 200 Td (x) Tj ET", true)] {
            let o = exported("ragged", made(&[c], res, |_, _| ()), &[ragged()], ExportMode::Flatten);
            assert_eq!(!o.done.pictures.is_empty(), picture, "{:?}", o.done);
            assert!(!o.all.windows(6).any(|w| w.iter().all(|b| *b < 60 && *b > 0 && *b == w[0])), "dots of it are left");
            assert!(o.at(0, 200.0, 200.0).r() > 250 && o.at(0, 100.0, 100.0).r() < 210);
        }
    }

    #[test]
    fn patterns_keep_nothing_of_it() {
        let res = |doc: &mut Document| {
            let im = seven(doc);
            let mut tile = |c: &[u8]| {
                doc.add_object(Stream::new(
                    dictionary! {
                        "Type" => "Pattern", "PatternType" => 1, "PaintType" => 1, "TilingType" => 1, "XStep" => 400, "YStep" => 400,
                        "BBox" => vec![0.into(), 0.into(), 400.into(), 400.into()], "Resources" => dictionary! { "XObject" => dictionary! { "Im" => im } }
                    },
                    c.to_vec(),
                ))
            };
            dictionary! { "Pattern" => dictionary! { "Lines" => tile(b"0 g 2 w 181.125 201.375 m 219 201.375 l S"), "Picture" => tile(b"q 400 0 0 400 0 0 cm /Im Do Q") } }
        };
        for c in [
            "/Pattern cs /Lines scn 0 0 400 400 re f",
            "/Pattern cs /Picture scn 0 0 400 400 re f",
            // (Filled clear of the area, the pattern still has all of it.)
            "/Pattern cs /Picture scn 10 10 50 50 re f",
            "/Pattern CS /Picture SCN 90 w 0 200 m 400 200 l S",
            "/Pattern cs /Picture scn BT /F 40 Tf 160 190 Td (WWWW) Tj ET",
        ] {
            let o = exported("pattern", made(&[c], res, |_, _| ()), &[boxed(150.0, 150.0, 250.0, 250.0)], ExportMode::Flatten);
            assert!(!o.holds("181.125") && !o.all.windows(20).any(|w| w == [7; 20]), "{c}: it's in the pattern still");
        }
    }

    #[test]
    fn tags_and_hidden_fields_keep_nothing_of_it() {
        let res = |doc: &mut Document| {
            let form = doc.add_object(Stream::new(
                dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 400.into(), 400.into()] },
                b"/P <</MCID 0>> BDC BT /F 12 Tf 170 200 Td (FORMWORD) Tj ET EMC".to_vec(),
            ));
            dictionary! { "XObject" => dictionary! { "Fm" => form } }
        };
        let mut doc = Document::load_mem(&made(&["/Fm Do"], res, |_, _| ())).unwrap();
        let page = doc.get_pages()[&1];
        let form = doc.objects.iter().find(|(_, o)| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").is_ok_and(|t| *t == Object::Name(b"Form".to_vec())))).map(|(id, _)| *id).unwrap();
        // One names the form, one its place by an object of its own, one is under it and says nothing.
        let root = doc.new_object_id();
        let place = doc.add_object(dictionary! { "Type" => "MCR", "Pg" => page, "Stm" => form, "MCID" => 0 });
        let list = doc.add_object(vec![Object::Reference(place)]);
        let first = doc.new_object_id();
        let under = doc.add_object(dictionary! { "S" => "Span", "P" => first, "ActualText" => Object::string_literal("TAGWORD1") });
        doc.set_object(first, dictionary! { "S" => "P", "P" => root, "Pg" => page, "K" => under, "Alt" => Object::string_literal("TAGWORD2") });
        let second = doc.add_object(dictionary! { "S" => "P", "P" => root, "K" => list, "ActualText" => Object::string_literal("TAGWORD3") });
        doc.set_object(root, dictionary! { "Type" => "StructTreeRoot", "K" => vec![first.into(), second.into()] });
        let field = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal("f"), "V" => Object::string_literal("FIELDWORD"), "F" => 2, "Rect" => vec![170.into(), 190.into(), 230.into(), 210.into()] });
        doc.get_dictionary_mut(page).unwrap().set("Annots", vec![Object::Reference(field)]);
        let c = doc.catalog_mut().unwrap();
        c.set("StructTreeRoot", root);
        c.set("AcroForm", dictionary! { "Fields" => vec![Object::Reference(field)] });
        let mut pdf = Vec::new();
        doc.save_to(&mut pdf).unwrap();
        let o = exported("tags", pdf, &[boxed(150.0, 150.0, 250.0, 250.0)], ExportMode::Flatten);
        for w in ["FORMWORD", "TAGWORD", "FIELDWORD"] {
            assert!(!o.holds(w) && !o.bytes.windows(w.len()).any(|b| b == w.as_bytes()), "{w} is left");
        }
    }

    #[test]
    fn a_big_letter_is_cut_at_the_edge() {
        let c = "BT /F 300 Tf 60 90 Td (H) Tj ET";
        let o = exported("letter", made(&[c], plain, |_, _| ()), &[boxed(80.0, 80.0, 140.0, 140.0)], ExportMode::Flatten);
        assert_eq!(o.done.pictures, [0]);
        assert!(o.at(0, 110.0, 250.0).r() < 60, "the rest of it stays");
    }

    #[test]
    fn thin_boxes_and_dashes_look_as_they_did() {
        // A table's line drawn as a box a tenth of a point tall, one with no height at all, and a dashed box.
        let c = "0 g 50 200 300 0.1 re f 50 210 300 0 re f [5 3] 0 d 0.8 w 60 150 280.5 100.3 re S";
        let o = exported("thin", made(&[c], plain, |_, _| ()), &[boxed(150.0, 140.0, 220.0, 260.0)], ExportMode::Flatten);
        assert!(o.done.pictures.is_empty(), "{:?}", o.done);
        o.same_but(0, &[[148.0, 138.0, 222.0, 262.0]]);
    }

    #[test]
    fn what_cant_be_taken_out_makes_the_page_a_picture() {
        // A font that says nothing of its widths or characters.
        let res = |_: &mut Document| dictionary! { "Font" => dictionary! { "F" => dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Mystery" } } };
        let c = "BT /F 20 Tf 50 200 Td (Some SECRETWORD here) Tj ET 1 0 0 rg 300 300 50 50 re f";
        let o = exported("fallback", made(&[c, c], res, |_, _| ()), &[boxed(100.0, 180.0, 200.0, 210.0)], ExportMode::Flatten);
        assert_eq!(o.done.pictures, [0]);
        assert_eq!(o.text[0].trim(), "");
        assert!(o.text[1].contains("SECRETWORD"), "the other page is as it was");
        assert_eq!(o.at(0, 150.0, 192.0), egui::Color32::WHITE);
        assert!(o.at(0, 320.0, 80.0).r() > 250 && o.at(0, 320.0, 80.0).g() < 5, "{:?}", o.at(0, 320.0, 80.0));
        o.same_but(1, &[]);
    }

    #[test]
    fn a_flattened_markup_erased_later_goes_and_one_made_after_stays() {
        let c = "BT /F 20 Tf 50 200 Td (Some SECRETWORD here) Tj ET";
        let text = |s: &str, y: f32| {
            let mut a = note(0, Kind::Callout { anchor: pos2(330.0, y), pos: pos2(110.0, y), box_w: 160.0, text: s.into(), size: 12.0, leaders: vec![] });
            a.style.flat = true;
            a
        };
        let annots = [text("EARLIER", 185.0), boxed(100.0, 170.0, 300.0, 230.0), text("LATER", 190.0)];
        let o = exported("order", made(&[c], plain, |_, _| ()), &annots, ExportMode::Flatten);
        assert!(o.done.pictures.is_empty(), "{:?}", o.done);
        assert!(o.text[0].contains("LATER") && !o.text[0].contains("EARLIER") && !o.text[0].contains("SECRET"), "{}", o.text[0]);
        assert!(!o.holds("EARLIER") && !o.holds("SECRET"));
    }

    #[test]
    fn links_thumbnails_tags_and_page_turns() {
        let c = "/P <</MCID 0>> BDC BT /F 20 Tf 50 200 Td (SECRETWORD) Tj ET EMC 0 0 1 rg 300 300 50 50 re f";
        let pdf = made(&[c], plain, |doc, p| {
            let link = |doc: &mut Document, y: i64, to: &str| Object::from(doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![50.into(), y.into(), 150.into(), (y + 20).into()], "A" => dictionary! { "S" => "URI", "URI" => Object::string_literal(to) } }));
            let links = vec![link(doc, 198, "http://secret.example"), link(doc, 20, "http://open.example")];
            p.set("Annots", links);
            let t = doc.add_object(Stream::new(dictionary! { "Width" => 1, "Height" => 1, "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray" }, b"THUMBNAIL".to_vec()));
            p.set("Thumb", t);
            p.set("Rotate", 90);
        });
        // Turned a quarter: (x, y) in the PDF is at (y, x) in view.
        let o = exported("rest", pdf, &[boxed(190.0, 40.0, 225.0, 200.0)], ExportMode::Flatten);
        assert!(o.done.pictures.is_empty(), "{:?}", o.done);
        for gone in ["SECRETWORD", "secret.example", "THUMBNAIL"] {
            assert!(!o.holds(gone), "{gone}");
        }
        assert!(o.holds("open.example"));
        o.same_but(0, &[[190.0, 40.0, 225.0, 200.0]]);
    }

    #[test]
    fn pages_of_any_size_are_drawn_to_fit() {
        for (w, h) in [(300.88, 200.27), (300.2, 200.9), (300.0, 200.0)] {
            let pdf = made(&["0 0 0 rg 290 0 5 200 re f 0 190 300 5 re f"], plain, |_, p| p.set("MediaBox", vec![0.into(), 0.into(), Object::Real(w), Object::Real(h)]));
            let doc = crate::pdf::pdfium().unwrap().load_pdf_from_byte_slice(&pdf, None).unwrap();
            let p = doc.pages().get(0).unwrap();
            let k = 10.0;
            let full = [(w * k).round() as usize, (h * k).round() as usize];
            let v = render_region(&p, full, [0, 0], full).unwrap();
            let x = (0..full[0]).find(|x| v[full[0] * (full[1] / 2) + x][0] < 128).unwrap();
            let y = (0..full[1]).find(|y| v[full[0] * y + 50][0] < 128).unwrap();
            println!("{w} {h}: {x} {y} want 2900 {}", (h - 195.0) * k);
            assert!(x.abs_diff(2900) <= 1 && (y as f64 - (h - 195.0) * k).abs() <= 1.0);
        }
    }

    #[test]
    fn outlines_in_pieces() {
        let sq = |x: f64, y: f64, s: f64| vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]];
        let zone = Zone::new(&[sq(10.0, 10.0, 10.0)]);
        let size = |v: &[Vec<P>]| v.iter().map(|p| area(p)).sum::<f64>();
        assert!((size(&cut_fill(sq(0.0, 0.0, 30.0), &ID, &zone)) - 800.0).abs() < 1.0);
        assert!(cut_fill(sq(12.0, 12.0, 5.0), &ID, &zone).is_empty());
        assert_eq!(cut_fill(sq(21.0, 12.0, 5.0), &ID, &zone), [sq(21.0, 12.0, 5.0)]);
        // A star (crossing itself) is whole inside.
        let star: Vec<P> = (0..5).map(|i| (i as f64 * 4.0 * std::f64::consts::PI / 5.0).sin_cos()).map(|(s, c)| [100.0 * s, 100.0 * c]).collect();
        let z = Zone::new(&[star]);
        assert!(z.off([0.0, 0.0]) < 0.0 && z.off([0.0, 90.0]) < 0.0 && z.off([60.0, 60.0]) > 0.0);
        // A closed line cut on one side is one piece, joined where it started.
        let cut = cut_line(&sq(0.0, 0.0, 30.0), true, true, &ID, &Zone::new(&[sq(25.0, 10.0, 10.0)]));
        assert_eq!((cut.len(), cut[0].0.len()), (1, 6));
        assert!((cut[0].1 - 50.0).abs() < 0.1, "starts past the gap: {}", cut[0].1);
    }

    #[test]
    fn content_reads_as_pdfium_reads_it() {
        let c = b"q % a comment (\n1 0 0 1 5 --6 cm/F1 .5 Tf[(a\\)\\101)-3<4142>]TJ BI /W 2 /H 1 /BPC 8 /CS /G ID EI EI Q";
        let ops: Vec<Op> = Ops(Lexer { s: c, i: 0 }).collect();
        let names: Vec<String> = ops.iter().map(|o| String::from_utf8_lossy(&o.name).into_owned()).collect();
        assert_eq!(names, ["q", "cm", "Tf", "TJ", "BI", "Q"]);
        assert_eq!(ops[1].args[5], Tok::Num(-6.0));
        assert_eq!(ops[3].args[0], Tok::Arr(vec![Tok::Str(b"a)A".to_vec()), Tok::Num(-3.0), Tok::Str(b"AB".to_vec())]));
        assert_eq!(&c[ops[4].data.clone().unwrap()], b"EI ");
    }
}
