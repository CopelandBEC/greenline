//! Reading a drawing for the command line: page text and vector lines in view
//! points (the coordinates markups use: displayed page, origin top-left, y
//! down, 1 unit = 1 PDF point), region renders, and snapping a rough
//! rectangle to the lines drawn round it.

use crate::render::{find_pdfium, ViewToUser};
use egui::{pos2, Pos2, Rect};
use pdfium_render::prelude::*;
use serde::Serialize;

/// PDFium for this process. It can be bound only once, so the command line
/// and the tests share this one; the app's worker thread binds its own.
pub fn pdfium() -> anyhow::Result<&'static Pdfium> {
    static PDFIUM: std::sync::OnceLock<Result<Pdfium, String>> = std::sync::OnceLock::new();
    PDFIUM
        .get_or_init(|| {
            let lib = find_pdfium().map_err(|e| e.to_string())?;
            crate::pages::bind(&lib).map_err(|e| format!("loading {}: {e}", lib.display()))
        })
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e}"))
}

#[derive(Serialize, Clone, Debug)]
pub struct TextRun {
    pub text: String,
    /// `[x0, y0, x1, y1]` in view points.
    #[serde(rename = "box")]
    pub rect: [f64; 4],
}

/// An error as people read it: PDFium's own names for why a file wouldn't
/// open (`PdfiumLibraryInternalError(FormatError)` and the like, written on
/// one line or, as its own message does, over several) in words.
pub fn plain(e: &str) -> String {
    const WORDS: [(&str, &str); 6] = [
        ("PasswordError", "it needs a password to open, and Greenline can't open those"),
        ("FormatError", "the file is damaged or isn't a PDF"),
        ("FileError", "the file couldn't be read"),
        ("SecurityError", "it's protected in a way Greenline can't open"),
        ("PageError", "a page couldn't be read"),
        ("Unknown", "PDFium couldn't finish; the file may be damaged"),
    ];
    const HEAD: &str = "PdfiumLibraryInternalError(";
    let mut out = String::new();
    let mut rest = e;
    while let Some(at) = rest.find(HEAD) {
        out.push_str(&rest[..at]);
        let after = &rest[at + HEAD.len()..];
        let inner = after.find(')').map(|end| (end, after[..end].trim().trim_end_matches(',').trim()));
        match inner.and_then(|(end, name)| WORDS.iter().find(|(n, _)| *n == name).map(|(_, w)| (end, *w))) {
            Some((end, words)) => {
                out.push_str(words);
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(HEAD);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `[x0, y0, x1, y1]` to the hundredth of a point.
pub fn rect4(r: Rect) -> [f64; 4] {
    let k = |v: f32| (v as f64 * 100.0).round() / 100.0;
    [k(r.min.x), k(r.min.y), k(r.max.x), k(r.max.y)]
}

fn view_rect(m: &ViewToUser, r: &PdfRect) -> Rect {
    let (l, b, rt, t) = (r.left().value, r.bottom().value, r.right().value, r.top().value);
    [pos2(l, b), pos2(rt, b), pos2(rt, t), pos2(l, t)].iter().fold(Rect::NOTHING, |acc, p| {
        let v = m.unmap(*p);
        acc.union(Rect::from_min_max(v, v))
    })
}

/// The page's text as PDFium groups it (runs on one line in one font), each with its box.
pub fn text_runs(page: &PdfPage) -> anyhow::Result<Vec<TextRun>> {
    let m = ViewToUser::for_page(page)?;
    let text = page.text()?;
    let mut out = Vec::new();
    for seg in text.segments().iter() {
        let t = seg.text();
        if t.trim().is_empty() {
            continue;
        }
        out.push(TextRun { text: t.trim().to_string(), rect: rect4(view_rect(&m, &seg.bounds())) });
    }
    Ok(out)
}

/// The page's characters in content order, each with its box in view points
/// (loose: the line's full height), for highlighting text. Spaces PDFium
/// generated between words come too (with a box between theirs), so a
/// highlight runs across them; characters with no box don't.
pub fn chars(page: &PdfPage) -> anyhow::Result<Vec<(char, Rect)>> {
    let m = ViewToUser::for_page(page)?;
    let text = page.text()?;
    let mut out: Vec<(char, Rect)> = Vec::new();
    for c in text.chars().iter() {
        let Some(ch) = c.unicode_char() else { continue };
        if ch == '\r' || ch == '\n' {
            continue;
        }
        let r = c.loose_bounds().map(|b| view_rect(&m, &b)).unwrap_or(Rect::NOTHING);
        if r.is_positive() {
            out.push((ch, r));
        }
    }
    Ok(out)
}

/// The lines of text from character `a` to character `b` (either way round)
/// of `chars` (`chars`), one box each: a new line where the next character
/// isn't level with the last or starts back to its left.
pub fn text_lines(chars: &[(char, Rect)], a: usize, b: usize) -> Vec<Rect> {
    let (lo, hi) = (a.min(b), a.max(b).min(chars.len().saturating_sub(1)));
    let mut out: Vec<Rect> = Vec::new();
    let mut last: Option<Rect> = None;
    // Spaces don't start or end a line's box (an indent stays clear); between words they're inside it anyway.
    for (_, r) in chars.iter().take(hi + 1).skip(lo).filter(|(c, _)| !c.is_whitespace()) {
        let same_line = last.is_some_and(|l| {
            let overlap = l.max.y.min(r.max.y) - l.min.y.max(r.min.y);
            overlap > 0.5 * l.height().min(r.height()) && r.center().x > l.min.x - 0.5 * l.height()
        });
        match out.last_mut() {
            Some(cur) if same_line => *cur = cur.union(*r),
            _ => out.push(*r),
        }
        last = Some(*r);
    }
    out
}

/// The character at `p` or, failing that, the nearest within `tol` view points.
pub fn char_at(chars: &[(char, Rect)], p: Pos2, tol: f32) -> Option<usize> {
    let d = |r: &Rect| r.distance_to_pos(p);
    chars.iter().enumerate().filter(|(_, (_, r))| d(r) <= tol).min_by(|x, y| d(&x.1 .1).total_cmp(&d(&y.1 .1))).map(|(i, _)| i)
}

/// Where `query` appears on the page (case-insensitive): one entry per match,
/// with a box per line it spans, in view points; and whether there were more
/// than the 5000 reported.
pub fn search_page(page: &PdfPage, query: &str) -> anyhow::Result<(Vec<Vec<Rect>>, bool)> {
    if query.trim().is_empty() {
        return Ok((Vec::new(), false));
    }
    let m = ViewToUser::for_page(page)?;
    let text = page.text()?;
    let search = text.search(query, &PdfSearchOptions::new())?;
    let mut out = Vec::new();
    while let Some(segs) = search.find_next() {
        let rects: Vec<Rect> = segs.iter().map(|s| view_rect(&m, &s.bounds())).filter(|r| r.is_positive()).collect();
        if !rects.is_empty() {
            out.push(rects);
        }
        if out.len() >= 5000 {
            return Ok((out, search.find_next().is_some()));
        }
    }
    Ok((out, false))
}

/// Straight line segments drawn on the page (curves skipped), in view points,
/// from paths on the page and inside form XObjects.
pub fn segments(page: &PdfPage) -> anyhow::Result<Vec<[Pos2; 2]>> {
    let m = ViewToUser::for_page(page)?;
    let mut out = Vec::new();
    for obj in page.objects().iter() {
        collect(&obj, &[], &m, &mut out, 0);
    }
    Ok(out)
}

/// `chain` is the matrices of the forms the object sits in, innermost first.
fn collect(obj: &PdfPageObject, chain: &[PdfMatrix], m: &ViewToUser, out: &mut Vec<[Pos2; 2]>, depth: usize) {
    if depth > 12 {
        return;
    }
    let Ok(own) = obj.matrix() else { return };
    let mut chain2 = vec![own];
    chain2.extend_from_slice(chain);
    let to_view = |x: f32, y: f32| {
        let (mut x, mut y) = (PdfPoints::new(x), PdfPoints::new(y));
        for mat in &chain2 {
            (x, y) = mat.apply_to_points(x, y);
        }
        m.unmap(pos2(x.value, y.value))
    };
    if let Some(path) = obj.as_path_object() {
        let segs = path.segments().raw();
        let (mut start, mut cur): (Option<Pos2>, Option<Pos2>) = (None, None);
        let mut bezier = 0;
        for seg in segs.iter() {
            let (x, y) = seg.point();
            let p = to_view(x.value, y.value);
            match seg.segment_type() {
                PdfPathSegmentType::MoveTo => {
                    start = Some(p);
                    cur = Some(p);
                    bezier = 0;
                }
                PdfPathSegmentType::LineTo => {
                    if let Some(c) = cur {
                        out.push([c, p]);
                    }
                    cur = Some(p);
                }
                // Three points per curve: two controls, then the end.
                PdfPathSegmentType::BezierTo => {
                    bezier += 1;
                    if bezier % 3 == 0 {
                        cur = Some(p);
                    }
                }
                PdfPathSegmentType::Unknown => {}
            }
            if seg.is_close() {
                if let (Some(c), Some(s)) = (cur, start) {
                    if (c - s).length() > 1e-3 {
                        out.push([c, s]);
                    }
                    cur = Some(s);
                }
            }
        }
    } else if let Some(form) = obj.as_x_object_form_object() {
        for child in form.iter() {
            collect(&child, &chain2, m, out, depth + 1);
        }
    }
}

/// Whether segment `s` passes through `r`.
pub fn crosses(s: &[Pos2; 2], r: Rect) -> bool {
    if r.contains(s[0]) || r.contains(s[1]) {
        return true;
    }
    let ann = crate::annot::Annot {
        id: 0, page: 0, color: [0; 3], width: 0.0, wrap_w: None, group: None, info: Default::default(), style: Default::default(),
        kind: crate::annot::Kind::Line { a: s[0], b: s[1] },
    };
    ann.touches(r)
}

/// Fits a rough rectangle to the lines drawn round it: each edge moves to the
/// nearest drawn line within `tol` points that runs along it (parallel within
/// about 1°, overlapping at least half its length). Returns the rectangle and
/// which edges (left, top, right, bottom) found a line.
pub fn snap(rough: Rect, segs: &[[Pos2; 2]], tol: f32) -> (Rect, [bool; 4]) {
    let mut r = rough;
    let mut hit = [false; 4];
    let overlap = |a0: f32, a1: f32, b0: f32, b1: f32| (a1.min(b1) - a0.max(b0)).max(0.0);
    // Vertical edges: x = left / right, spanning top..bottom.
    for (i, x) in [(0, rough.min.x), (2, rough.max.x)] {
        let best = segs.iter().filter_map(|s| {
            let d = s[1] - s[0];
            if d.y.abs() < 1.0 || d.x.abs() > d.y.abs() * 0.02 {
                return None;
            }
            let sx = (s[0].x + s[1].x) / 2.0;
            let ov = overlap(s[0].y.min(s[1].y), s[0].y.max(s[1].y), rough.min.y, rough.max.y);
            ((sx - x).abs() <= tol && ov >= 0.5 * rough.height()).then_some(sx)
        }).min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs()));
        if let Some(sx) = best {
            if i == 0 { r.min.x = sx } else { r.max.x = sx }
            hit[i] = true;
        }
    }
    for (i, y) in [(1, rough.min.y), (3, rough.max.y)] {
        let best = segs.iter().filter_map(|s| {
            let d = s[1] - s[0];
            if d.x.abs() < 1.0 || d.y.abs() > d.x.abs() * 0.02 {
                return None;
            }
            let sy = (s[0].y + s[1].y) / 2.0;
            let ov = overlap(s[0].x.min(s[1].x), s[0].x.max(s[1].x), rough.min.x, rough.max.x);
            ((sy - y).abs() <= tol && ov >= 0.5 * rough.width()).then_some(sy)
        }).min_by(|a, b| (a - y).abs().total_cmp(&(b - y).abs()));
        if let Some(sy) = best {
            if i == 1 { r.min.y = sy } else { r.max.y = sy }
            hit[i] = true;
        }
    }
    (r, hit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_moves_edges_to_nearby_lines() {
        let window = Rect::from_min_max(pos2(100.0, 200.0), pos2(154.0, 290.0));
        let mut segs: Vec<[Pos2; 2]> = crate::annot::rect_pts(window).windows(2).map(|w| [w[0], w[1]]).collect();
        segs.push([window.left_bottom(), window.left_top()]);
        // A short tick near the top edge doesn't count; a far line doesn't either.
        segs.push([pos2(120.0, 203.0), pos2(124.0, 203.0)]);
        segs.push([pos2(0.0, 240.0), pos2(400.0, 240.0)]);
        let rough = Rect::from_min_max(pos2(103.0, 196.0), pos2(151.0, 293.0));
        let (r, hit) = snap(rough, &segs, 6.0);
        assert_eq!(hit, [true; 4]);
        assert_eq!(r, window);
        let (r, hit) = snap(Rect::from_min_max(pos2(300.0, 300.0), pos2(350.0, 350.0)), &segs, 6.0);
        assert_eq!(hit, [false; 4]);
        assert_eq!(r.min, pos2(300.0, 300.0));
    }
}

#[cfg(test)]
mod plain_tests {
    #[test]
    fn pdfium_errors_read_as_words() {
        use pdfium_render::prelude::{PdfiumError, PdfiumInternalError};
        for (e, words) in [(PdfiumInternalError::PasswordError, "needs a password"), (PdfiumInternalError::FormatError, "damaged or isn't a PDF"), (PdfiumInternalError::Unknown, "the file may be damaged")] {
            let e = PdfiumError::PdfiumLibraryInternalError(e);
            for said in [e.to_string(), format!("{e:?}"), format!("x.pdf: {e:?}")] {
                let got = super::plain(&said);
                assert!(got.contains(words) && !got.contains("Pdfium"), "{said:?} -> {got:?}");
            }
        }
        assert_eq!(super::plain("PdfiumLibraryInternalError(Elsewhere) and more"), "PdfiumLibraryInternalError(Elsewhere) and more");
    }
}
