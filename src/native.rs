//! Markups as native PDF annotations, so an editable export can be edited in
//! Bluebeam Revu (and Acrobat), not only moved: a callout's wording, a
//! line's ends.
//!
//! Each markup's look is still drawn by PDFium from its prims, as a stamp's
//! appearance (`render::emit_prims`), so every viewer shows exactly what
//! Greenline does. Once the file is saved, `finish` turns each of those stamps
//! into the native annotation `describe` says (a FreeText for a note, a Line
//! for an arrow, a Square for a rectangle or cloud, a Circle, a Highlight, a
//! PolyLine or Polygon, Ink for pen, a measurement Revu's own with its
//! scale), keeping its appearance, and names it for `carry`. The keys
//! describe the look faithfully (color, width, dashes, fill and its opacity,
//! hatch, font, size and where text sits in its box), since Revu redraws an
//! annotation from them once it's edited. What has no key (the symbols along
//! a line) shows until then, and is drawn plainly after. The keys follow what
//! Revu 21 writes (`FORMAT`): its own for a fill's opacity (`/FillOpacity`),
//! a hatch (`/Pattern`), text set lower in its box (`text-valign` in `/DS`)
//! and a callout's extra leaders (`/CLEx`), and `/RD` in `/Rect`'s order.
//!
//! PDFium can't write the arrays these annotations need (`/CL`, `/L`, `/LE`,
//! `/RD`), nor name an annotation, so `finish` uses lopdf: it appends the
//! changed annotations to the file PDFium wrote, as an incremental update,
//! leaving every byte PDFium wrote as it was (encrypted again if the file is).
//!
//! Opened in Greenline again, what was edited there comes back (`revise`):
//! each key that no longer says what Greenline wrote (`exported`) is taken
//! in, as read from the file (`Written`).
//!
//! 2.3.0-rc.1 (format 0) exported a callout's extra leaders as arrows of
//! their own (`parts`), grouped with it (`/IRT`, `/RT /Group`), and wrote
//! `/RD` in the standard's words' order, which Revu reads otherwise: its
//! files are still read as they were written.

use crate::annot::{Annot, End, Fmt, HAlign, Kind, Style};
use crate::patterns::Comp;
use crate::measure::Scale;
use crate::render::ViewToUser;
use egui::Pos2;
use lopdf::{Dictionary, Object, ObjectId, StringFormat};
use std::collections::HashMap;
use std::path::Path;

/// The conventions an editable export's annotations follow (`Carried::format`):
/// 0, 2.3.0-rc.1's (`/RD` as [left, top, right, bottom], a callout's extra
/// leaders arrows of their own, highlights the PDF's, no fill opacity, hatch
/// or vertical alignment); 1, Revu 21's, as it saves them (`/RD` as
/// [left, bottom, right, top], leaders in `/CLEx`, highlights see-through
/// squares, `/FillOpacity`, `/Pattern`, `text-valign`); 2, as 1 with a text
/// box or callout's `/Rect` as far below its box as above it (`rect`), so
/// its `/RD` reads the same in Revu's order and the standard's.
pub const FORMAT: u32 = 2;

/// What one of an editable export's stamps becomes once the file is saved.
pub struct Finish {
    /// Its `/NM` (`carry::part_name`).
    pub name: String,
    /// The native annotation it becomes (`/Subtype` and the keys to set);
    /// `None`: it stays a stamp (a stamp or signature image).
    pub native: Option<Dictionary>,
    /// Another part of a markup than its first: the place, among its page's
    /// stamps being finished, of the first part, which it's grouped with.
    pub part_of: Option<usize>,
    /// Its thread (`replies`): written after it, each replying to it (`/IRT`).
    pub replies: Vec<Dictionary>,
}

/// The name of reply `id` under the markup annotation named `markup`.
pub fn reply_name(markup: &str, id: u64) -> String {
    format!("{markup}.r{id:x}")
}

/// `a`'s replies as PDF comment replies (Text annotations, `/IRT` and `/Rect`
/// set by `finish`), so Revu and Acrobat show the thread; named for it (`reply_name`).
pub fn replies(a: &Annot, markup: &str) -> Vec<Dictionary> {
    a.info
        .replies
        .iter()
        .map(|r| {
            let mut d = Dictionary::new();
            d.set("Type", name("Annot"));
            d.set("Subtype", name("Text"));
            d.set("NM", string(&reply_name(markup, r.id)));
            d.set("T", string(&r.author));
            d.set("Contents", string(&r.text));
            d.set("CreationDate", string(&pdf_date(r.at)));
            d.set("M", string(&pdf_date(r.at)));
            d.set("Name", name("Comment"));
            // Print, no zoom, no rotate: as Acrobat writes a reply.
            d.set("F", 28);
            d.set("Open", false);
            d.set("RT", name("R"));
            d
        })
        .collect()
}

/// A markup's thread as the file has it now: its replies (`was`) still there,
/// as edited there, and those written there (in Revu, say), by date. `found`:
/// the annotations replying to its annotation, named `markup`.
/// `keep`: `was` wasn't written there (an export before replies were), so all of it stays.
pub fn thread_back(was: &[crate::annot::Reply], found: &[&Dictionary], markup: &str, keep: bool) -> Vec<crate::annot::Reply> {
    let ours = format!("{markup}.r");
    let text = |d: &Dictionary, k: &[u8]| d.get(k).ok().and_then(text_of);
    let mut out: Vec<crate::annot::Reply> = if keep { was.to_vec() } else { Vec::new() };
    let was = if keep { &[][..] } else { was };
    for d in found {
        let contents = text(d, b"Contents").unwrap_or_default().replace("\r\n", "\n").replace('\r', "\n");
        let author = text(d, b"T");
        let mine = text(d, b"NM").and_then(|n| n.strip_prefix(&ours).and_then(|h| u64::from_str_radix(h, 16).ok())).and_then(|id| was.iter().find(|r| r.id == id));
        match mine {
            Some(r) if !out.iter().any(|o| o.id == r.id) => out.push(crate::annot::Reply { text: contents, author: author.unwrap_or_else(|| r.author.clone()), ..r.clone() }),
            _ => {
                let at = text(d, b"CreationDate").or_else(|| text(d, b"M")).and_then(|t| parse_pdf_date(&t)).unwrap_or(0);
                let r = crate::annot::Reply::new(author.as_deref().unwrap_or(""), at, &contents, &out);
                out.push(r);
            }
        }
    }
    out.sort_by_key(|r| r.at);
    out
}

/// The pieces `a` is exported as in `format`, each an annotation of its own:
/// `a` itself, but in format 0 a callout with extra leaders, which were arrows
/// from its leader's bend after the callout with only its first. They're
/// written last first, so the callout's box covers its leaders as it does on
/// the canvas.
pub fn parts(a: &Annot, format: u32) -> Vec<Annot> {
    let Kind::Callout { leaders, .. } = &a.kind else { return vec![a.clone()] };
    if leaders.is_empty() || format >= 1 {
        return vec![a.clone()];
    }
    let Some((_, knee)) = a.leader_path() else { return vec![a.clone()] };
    let mut first = a.clone();
    if let Kind::Callout { leaders, .. } = &mut first.kind {
        leaders.clear();
    }
    let arrow = |tip: Pos2| Annot {
        kind: Kind::Arrow { a: knee, b: tip },
        wrap_w: None,
        style: Style { line: a.style.line.clone(), end: a.style.end, ..Style::default() },
        ..a.clone()
    };
    std::iter::once(first).chain(leaders.iter().map(|&tip| arrow(tip))).collect()
}

/// The page a markup is described on.
#[derive(Clone, Copy)]
pub struct On<'a> {
    /// View points to its PDF user space.
    pub m: &'a ViewToUser,
    /// Its turn (`/Rotate`), degrees.
    pub rotate: u16,
    /// The drawing scales (all pages'): a measurement carries its own.
    pub scales: &'a [Scale],
    /// The conventions the keys follow (`FORMAT`, or an earlier export's).
    pub format: u32,
}

/// The native annotation `a` (one of `parts`) becomes: its `/Subtype` and the
/// keys that describe it, on page `on`, its stamp taking `at` ([left, bottom,
/// right, top]). `None`: it stays a stamp.
pub fn describe(a: &Annot, on: &On, at: [f32; 4]) -> Option<Dictionary> {
    let (m, rotate, format) = (on.m, on.rotate, on.format);
    let k = m.scale();
    let mut d = Dictionary::new();
    match &a.kind {
        Kind::Text { text, size, .. } | Kind::Callout { text, size, .. } => {
            let callout = matches!(a.kind, Kind::Callout { .. });
            let boxed = a.text_box()?;
            d.set("Subtype", name("FreeText"));
            d.set("Subj", string(if callout { "Callout" } else { "Text Box" }));
            let s = size * k;
            let (r, g, b) = unit(a.color);
            d.set("DA", string(&format!("/Helv {} Tf {} {} {} rg {} {} {} RG", num(s), num(r), num(g), num(b), num(r), num(g), num(b))));
            let align = match a.style.align {
                HAlign::Left => "left",
                HAlign::Center => "center",
                HAlign::Right => "right",
            };
            // Where the text sits in a box taller than it, as Revu says it.
            let valign = match a.style.valign {
                crate::annot::VAlign::Middle if format >= 1 => "; text-valign:middle",
                crate::annot::VAlign::Bottom if format >= 1 => "; text-valign:bottom",
                _ => "",
            };
            d.set("DS", string(&format!("font: Helvetica {}pt; text-align:{align}{valign}; color:{}", num(s), hex(a.color))));
            d.set("RC", string(&rich_text(text, &a.style, s, a.color)));
            d.set("Q", a.style.align as i64);
            // A callout's box is white unless filled otherwise; text has none
            // unless filled. Its opacity, apart from the text's, in Revu's key.
            fill(&mut d, "C", a, format);
            let border = if callout { a.width * k } else { 0.0 };
            d.set("BS", border_style(a, border, k));
            d.set("RD", insets(at, m.rect(boxed), format));
            if rotate % 360 != 0 {
                d.set("Rotate", rotate as i64);
            }
            if let Kind::Callout { anchor, leaders, .. } = &a.kind {
                // Its leaders' tips: a callout whose anchor is in its box shows no leader
                // there, but still its others (in format 0, arrows of their own).
                let shown = !boxed.contains(*anchor);
                let tips: Vec<Pos2> = std::iter::once(*anchor).filter(|_| shown).chain(leaders.iter().copied().filter(|_| format >= 1)).collect();
                // None: a text box.
                if let Some((first, rest)) = tips.split_first() {
                    let (start, knee) = a.leader_path()?;
                    d.set("IT", name("FreeTextCallout"));
                    d.set("CL", points(&[*first, knee, start].map(|p| m.map(p))));
                    // Its other leaders, from the same bend, as Revu keeps them: their tips.
                    if !rest.is_empty() {
                        d.set("CLEx", points(&rest.iter().map(|p| m.map(*p)).collect::<Vec<_>>()));
                    }
                    d.set("LE", name(ending(a.style.end)));
                    if filled(a.style.end) {
                        d.set("IC", color(a.color));
                    }
                }
            }
        }
        Kind::Arrow { a: from, b: to } | Kind::Line { a: from, b: to } => {
            let arrow = matches!(a.kind, Kind::Arrow { .. });
            d.set("Subtype", name("Line"));
            d.set("Subj", string(if arrow { "Arrow" } else { "Line" }));
            d.set("L", points(&[m.map(*from), m.map(*to)]));
            let end = if arrow { ending(a.style.end) } else { "None" };
            d.set("LE", vec![name("None"), name(end)]);
            d.set("C", color(a.color));
            if arrow && filled(a.style.end) {
                d.set("IC", color(a.color));
            }
            d.set("BS", border_style(a, a.width * k, k));
        }
        Kind::Rect { rect } | Kind::Ellipse { rect } | Kind::Cloud { rect } => {
            let (subtype, subj) = match a.kind {
                Kind::Rect { .. } => ("Square", "Rectangle"),
                Kind::Ellipse { .. } => ("Circle", "Ellipse"),
                _ => ("Square", "Cloud"),
            };
            d.set("Subtype", name(subtype));
            d.set("Subj", string(subj));
            d.set("C", color(a.color));
            interior(&mut d, a, on);
            d.set("BS", border_style(a, a.width * k, k));
            // The shape inside `/Rect` by `/RD`: a border's outer edge, or a
            // cloud's rectangle (its bumps reach out past it).
            let inner = if matches!(a.kind, Kind::Cloud { .. }) {
                d.set("BE", cloudy(*rect));
                *rect
            } else {
                rect.expand(a.width / 2.0)
            };
            d.set("RD", insets(at, m.rect(inner), format));
        }
        Kind::Highlight { rect } if format >= 1 => {
            // A see-through rectangle with no border, as Revu can move and
            // resize (a PDF highlight it holds to the text under it): drawn
            // there as Greenline draws it, its tint over the drawing.
            d.set("Subtype", name("Square"));
            d.set("Subj", string("Highlight"));
            d.set("C", color(a.color));
            d.set("IC", color(a.color));
            d.set("FillOpacity", real(crate::annot::HIGHLIGHT_ALPHA as f32 / 255.0));
            d.set("BS", border_style(a, 0.0, k));
            d.set("RD", insets(at, m.rect(*rect), format));
        }
        Kind::Highlight { rect } => {
            // Revu draws a highlight as the PDF's own (multiplied, so the
            // drawing shows through), the nearest to Greenline's tint: as a
            // rectangle it would be opaque once edited (no key keeps a fill's
            // opacity apart, and PDFium ignores `/CA` on a drawn look).
            d.set("Subtype", name("Highlight"));
            d.set("Subj", string("Highlight"));
            // Its corners as shown (top left, top right, bottom left, bottom
            // right): viewers take the first edge for the way it runs, which
            // on a turned page isn't the PDF's x.
            d.set("QuadPoints", points(&[rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()].map(|p| m.map(p))));
            d.set("C", color(a.color));
        }
        Kind::Poly { pts, closed } => {
            d.set("Subtype", name(if *closed { "Polygon" } else { "PolyLine" }));
            d.set("Subj", string(if *closed { "Polygon" } else { "Polyline" }));
            d.set("Vertices", points(&pts.iter().map(|p| m.map(*p)).collect::<Vec<_>>()));
            d.set("C", color(a.color));
            if *closed {
                interior(&mut d, a, on);
            } else {
                d.set("LE", vec![name("None"), name("None")]);
            }
            d.set("BS", border_style(a, a.width * k, k));
        }
        Kind::Pen { pts } => {
            d.set("Subtype", name("Ink"));
            d.set("Subj", string("Pen"));
            d.set("InkList", vec![Object::Array(points(&pts.iter().map(|p| m.map(*p)).collect::<Vec<_>>()))]);
            d.set("C", color(a.color));
            d.set("BS", border_style(a, a.width * k, k));
        }
        Kind::Measure { pts, area, value, typed, size, .. } if pts.len() >= 2 => {
            // A length along two points is a dimension line, its ticks butt
            // ends; along more, a dimensioned polyline; an area, a polygon.
            let (subtype, it) = match (*area, pts.len()) {
                (true, _) => ("Polygon", "PolygonDimension"),
                (false, 2) => ("Line", "LineDimension"),
                _ => ("PolyLine", "PolyLineDimension"),
            };
            d.set("Subtype", name(subtype));
            d.set("Subj", string(if typed.is_some() { "Dimension" } else if *area { "Area Measurement" } else { "Length Measurement" }));
            d.set("C", color(a.color));
            d.set("BS", border_style(a, a.width * k, k));
            let user: Vec<Pos2> = pts.iter().map(|p| m.map(*p)).collect();
            match subtype {
                "Line" => {
                    d.set("L", points(&user));
                    d.set("LE", vec![name("Butt"), name("Butt")]);
                    // Its value on the line, as Greenline sets it.
                    d.set("Cap", true);
                    d.set("CP", name("Inline"));
                }
                "PolyLine" => {
                    d.set("Vertices", points(&user));
                    d.set("LE", vec![name("Butt"), name("Butt")]);
                }
                _ => {
                    d.set("Vertices", points(&user));
                    interior(&mut d, a, on);
                }
            }
            d.set("IT", name(it));
            // Its value's text, as Greenline sets it.
            let (r, g, b) = unit(a.color);
            d.set("DA", string(&format!("/Helv {} Tf {} {} {} rg", num(size * k), num(r), num(g), num(b))));
            // Its scale, so Revu measures it again as it's edited (none: a plain line or shape).
            // A dimension written in has none: Revu shows its text as written.
            if let Some(s) = crate::measure::scale_for(on.scales, a.page, pts).filter(|_| typed.is_none()) {
                d.set("Measure", measure(s, k, crate::measure::Units::of(value).unwrap_or_default()));
            }
        }
        _ => return None,
    }
    info(&mut d, a);
    Some(d)
}

/// Who made `a` and when, its subject and comment (`annot::Info`), as Revu and Acrobat
/// read them: `/T` (unset: the export's author), `/CreationDate` and `/M`, `/Subj`
/// (its kind's unless given), `/Contents` (a note's text, else its comment or label).
fn info(d: &mut Dictionary, a: &Annot) {
    if !a.info.author.trim().is_empty() {
        d.set("T", string(a.info.author.trim()));
    }
    if let Some(t) = a.info.created {
        d.set("CreationDate", string(&pdf_date(t)));
    }
    if let Some(t) = a.info.when() {
        d.set("M", string(&pdf_date(t)));
    }
    if !a.info.subject.trim().is_empty() {
        d.set("Subj", string(a.info.subject.trim()));
    }
    d.set("Contents", string(contents(a)));
}

/// Who made `a` and when, its subject and comment, as changed in another app since
/// it was exported (`was`: what `info` wrote). An author or date only where one was
/// written (an export's own `/T` for a markup with none isn't taken for one).
fn revise_info(a: &mut Annot, was: &Dictionary, now: &Dictionary) {
    let text = |d: &Dictionary, key: &[u8]| d.get(key).ok().and_then(text_of);
    let changed = |key: &[u8]| text(was, key) != text(now, key);
    if was.has(b"T") && changed(b"T") {
        a.info.author = text(now, b"T").unwrap_or_default().trim().to_string();
    }
    if was.has(b"M") && changed(b"M") {
        if let Some(t) = text(now, b"M").and_then(|m| parse_pdf_date(&m)) {
            a.info.modified = Some(t);
        }
    }
    if changed(b"Subj") {
        let subj = text(now, b"Subj").unwrap_or_default().trim().to_string();
        a.info.subject = if subj == a.revu_subject() { String::new() } else { subj };
    }
    // A note's `/Contents` is its text (`revise_note`), a measurement's its value.
    if crate::annot::Info::takes_comment(a) && changed(b"Contents") {
        let c = text(now, b"Contents").unwrap_or_default().replace("\r\n", "\n").replace('\r', "\n").trim().to_string();
        a.info.comment = if c == a.label().trim() { String::new() } else { c };
    }
}

/// What an exported markup's `/Contents` says: a note's text, else its comment, else its label.
pub fn contents(a: &Annot) -> &str {
    if crate::annot::Info::takes_comment(a) && !a.info.comment.trim().is_empty() {
        a.info.comment.trim()
    } else {
        a.label().trim()
    }
}

/// A PDF date (`D:YYYYMMDDHHmmSSZ`) for `t` seconds since 1970, UTC.
pub fn pdf_date(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map(|d| d.format("D:%Y%m%d%H%M%SZ").to_string()).unwrap_or_default()
}

/// The time a PDF date (`D:YYYYMMDDHHmmSS` and an offset, parts after the year optional) names.
pub fn parse_pdf_date(s: &str) -> Option<i64> {
    let s = s.trim().strip_prefix("D:").unwrap_or(s.trim());
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() < 4 {
        return None;
    }
    let part = |i: usize, n: usize, default: u32| digits.get(i..i + n).and_then(|p| p.parse::<u32>().ok()).unwrap_or(default);
    let date = chrono::NaiveDate::from_ymd_opt(part(0, 4, 0) as i32, part(4, 2, 1), part(6, 2, 1))?;
    let local = date.and_hms_opt(part(8, 2, 0), part(10, 2, 0), part(12, 2, 0))?;
    // The offset from UTC: Z, or +HH'mm' / -HH'mm'.
    let rest = &s[digits.len()..];
    let offset = match rest.chars().next() {
        Some(c @ ('+' | '-')) => {
            let n: String = rest[1..].chars().filter(|c| c.is_ascii_digit()).collect();
            let (h, m) = (n.get(0..2).and_then(|p| p.parse::<i64>().ok()).unwrap_or(0), n.get(2..4).and_then(|p| p.parse::<i64>().ok()).unwrap_or(0));
            (h * 3600 + m * 60) * if c == '-' { -1 } else { 1 }
        }
        _ => 0,
    };
    Some(local.and_utc().timestamp() - offset)
}

/// A measure dictionary (`/Measure`, `/Subtype /RL`) for scale `s` at `k` PDF
/// points per view point: lengths in feet and inches (' and ") to 1/8" and areas in
/// square feet, or metres and square metres, as Greenline shows them.
pub fn measure(s: &Scale, k: f32, units: crate::measure::Units) -> Dictionary {
    let format = |unit: &str, c: f64, f: &str, d: i64| {
        let mut n = Dictionary::new();
        n.set("Type", name("NumberFormat"));
        n.set("U", string(unit));
        n.set("C", Object::Real(c));
        n.set("F", name(f));
        n.set("D", d);
        Object::Dictionary(n)
    };
    // Real inches per PDF point.
    let per = s.per_pt / k as f64;
    let mut md = Dictionary::new();
    md.set("Type", name("Measure"));
    md.set("Subtype", name("RL"));
    md.set("R", string(&s.label));
    match units {
        crate::measure::Units::Imperial => {
            md.set("X", vec![format("ft", per / 12.0, "D", 100)]);
            // Shown as Greenline shows them (1'-11 1/8"): nothing before either label
            // (`/PS`, a space by default), a dash after the feet (`/SS`), nothing after the inches.
            let around = |o: Object, after: &str| match o {
                Object::Dictionary(mut n) => {
                    n.set("PS", string(""));
                    n.set("SS", string(after));
                    Object::Dictionary(n)
                }
                o => o,
            };
            md.set("D", vec![around(format("'", 1.0, "T", 1), "-"), around(format("\"", 12.0, "F", 8), "")]);
            md.set("A", vec![format("sq ft", 1.0, "D", 100)]);
        }
        crate::measure::Units::Metric => {
            md.set("X", vec![format("m", per * 0.0254, "D", 1000)]);
            md.set("D", vec![format("m", 1.0, "D", 1000)]);
            md.set("A", vec![format("sq m", 1.0, "D", 100)]);
        }
    }
    md
}

/// Page `on`'s viewports (`/VP`) for its scales: the page's own over all of
/// it, then each region's (a viewer takes the last that holds a point), so
/// what's measured there in Revu or Acrobat is measured to Greenline's scale.
/// `page` is the page as shown (view points); `units` as its measurements show.
pub fn viewports(on: &On, page: usize, shown: egui::Rect, units: crate::measure::Units) -> Vec<Dictionary> {
    let k = on.m.scale();
    let mut ours: Vec<&Scale> = on.scales.iter().filter(|s| s.page == page).collect();
    // Biggest first; of two alike, the one `measure::scale_at` takes (the first) last.
    let area = |s: &Scale| s.region.map_or(f32::INFINITY, |r| r.area());
    ours.reverse();
    ours.sort_by(|a, b| area(b).total_cmp(&area(a)));
    ours.into_iter()
        .map(|s| {
            let mut vp = Dictionary::new();
            vp.set("Type", name("Viewport"));
            vp.set("BBox", on.m.rect(s.region.unwrap_or(shown)).into_iter().map(real).collect::<Vec<_>>());
            vp.set("Name", string(&format!("{VIEWPORT}{}", s.label)));
            vp.set("Measure", measure(s, k, units));
            vp
        })
        .collect()
}

/// Greenline's viewports are named this, then their scale (an export of an export replaces them).
const VIEWPORT: &str = "Greenline: ";

/// A closed shape's fill (`/IC`) and its hatch.
fn interior(d: &mut Dictionary, a: &Annot, on: &On) {
    fill(d, "IC", a, on.format);
    if let Some(h) = a.style.hatch.as_ref().filter(|_| on.format >= 1 && a.hatchable()) {
        if let Some(outline) = a.outline() {
            hatch(d, h, a.color, &outline, on.m);
        }
    }
}

/// `a`'s fill in `key` (`/C` for a note, `/IC` for a shape), its opacity
/// apart from the outline's and the text's in Revu's `/FillOpacity` (no
/// standard key keeps them apart: `/CA` fades all of it). Format 0 left a
/// translucent fill out, drawn until edited and clear after.
fn fill(d: &mut Dictionary, key: &str, a: &Annot, format: u32) {
    let Some(f) = a.effective_fill() else { return };
    if f.alpha == 255 {
        d.set(key, color(f.color));
    } else if format >= 1 {
        d.set(key, color(f.color));
        d.set("FillOpacity", real(f.alpha as f32 / 255.0));
    }
}

/// A hatch as Revu keeps one: a tiling pattern (`/Pattern`, a stream `finish`
/// makes an object of its own) drawn in the markup's color, with its name
/// (`/PatternName`) and color (`/PatternColor`). Its tile is the hatch's on
/// the page as shown, from the outline's top left, as Greenline draws it,
/// drawn in the page's own orientation (y up, turned as the page is), so its
/// `/Matrix` only places it: Revu sets the matrix back to none once the markup
/// is edited there, which would mirror a tile drawn y down and flipped there.
fn hatch(d: &mut Dictionary, h: &crate::patterns::HatchFill, c: crate::annot::Rgb, outline: &[Pos2], m: &ViewToUser) {
    let tile = h.pattern.tile * h.scale.max(0.01);
    if !(tile.x > 0.1 && tile.y > 0.1) {
        return;
    }
    let origin = outline.iter().fold(egui::Rect::NOTHING, |r, p| r.union(egui::Rect::from_min_max(*p, *p))).min;
    // A tile's point (view points from its top left) in PDF space from `origin`; the tile there, and pattern space from its corner.
    let o = m.map(origin);
    let pdf = |x: f32, y: f32| m.map(origin + egui::vec2(x, y)) - o;
    let at = [pdf(0.0, 0.0), pdf(tile.x, 0.0), pdf(0.0, tile.y), pdf(tile.x, tile.y)];
    let lo = egui::vec2(at.iter().map(|v| v.x).fold(f32::MAX, f32::min), at.iter().map(|v| v.y).fold(f32::MAX, f32::min));
    let hi = egui::vec2(at.iter().map(|v| v.x).fold(f32::MIN, f32::max), at.iter().map(|v| v.y).fold(f32::MIN, f32::max));
    let step = hi - lo;
    let q = |x: f32, y: f32| pdf(x, y) - lo;
    let per = m.scale();
    let matrix = [1.0, 0.0, 0.0, 1.0, o.x + lo.x, o.y + lo.y];
    let (r, g, b) = unit(c);
    let mut ops = format!("{} {} {} RG {} {} {} rg 1 J 1 j\n", num(r), num(g), num(b), num(r), num(g), num(b));
    // Each element drawn in the tiles around too, as it may run over the tile's edge.
    let around = [-1.0f32, 0.0, 1.0];
    if !h.pattern.lines.is_empty() {
        ops += &format!("{} w\n", num(h.pattern.line_width * per));
        for [p, q2] in &h.pattern.lines {
            for dx in around {
                for dy in around {
                    let at = |p: &Pos2| q((p.x + dx) * tile.x, (p.y + dy) * tile.y);
                    let (a, b) = (at(p), at(q2));
                    ops += &format!("{} {} m {} {} l\n", num(a.x), num(a.y), num(b.x), num(b.y));
                }
            }
        }
        ops += "S\n";
    }
    // Dots grow with the pattern (`patterns::hatch_segments`): round dots of no length.
    for (p, size) in &h.pattern.dots {
        ops += &format!("{} w\n", num(size * h.scale * per));
        for dx in around {
            for dy in around {
                let a = q((p.x + dx) * tile.x, (p.y + dy) * tile.y);
                ops += &format!("{} {} m {} {} l\n", num(a.x), num(a.y), num(a.x), num(a.y));
            }
        }
        ops += "S\n";
    }
    let mut pd = Dictionary::new();
    pd.set("Type", name("Pattern"));
    pd.set("PatternType", 1);
    pd.set("PaintType", 1);
    pd.set("TilingType", 1);
    pd.set("BBox", vec![real(0.0), real(0.0), real(step.x), real(step.y)]);
    pd.set("XStep", real(step.x));
    pd.set("YStep", real(step.y));
    pd.set("Matrix", matrix.into_iter().map(real).collect::<Vec<_>>());
    pd.set("Resources", Dictionary::new());
    d.set("Pattern", Object::Stream(lopdf::Stream::new(pd, ops.into_bytes())));
    d.set("PatternName", string(&h.pattern.name));
    d.set("PatternColor", color(c));
}

/// A cloud's border effect (`/BE`): bumps as big as Greenline's, near enough
/// (Revu and Acrobat know two sizes).
fn cloudy(rect: egui::Rect) -> Dictionary {
    let mut be = Dictionary::new();
    be.set("S", name("C"));
    be.set("I", if crate::annot::cloud_radius(rect) >= 8.0 { 2 } else { 1 });
    be
}

/// Turns the stamps an editable export just made into what `pages` says, in
/// a copy of the PDF at `src` written to `out`: for each `(page, finishes)`,
/// the page's last `finishes.len()` annotations, in order. Each becomes an
/// object of its own (PDFium writes them into the page), with its page in
/// `/P`. Each page in `viewports` gets those (`viewports`), in place of any
/// an earlier export gave it (none: it loses those). The changes are appended to the file as it is
/// (an incremental update).
pub fn finish(src: &Path, out: &Path, pages: &[(usize, Vec<Finish>)], viewports: &[(usize, Vec<Dictionary>)], fenced: &[usize]) -> anyhow::Result<()> {
    let bytes = std::fs::read(src)?;
    let prev = load_light(&bytes).map_err(|e| anyhow::anyhow!("couldn't read the export back: {e}"))?;
    let page_ids = prev.get_pages();
    let mut doc = lopdf::IncrementalDocument::create_from(bytes, prev);
    fence(&mut doc, &page_ids, fenced)?;
    for (pi, finishes) in pages {
        let missing = || anyhow::anyhow!("couldn't find the markups on page {}", pi + 1);
        let page_id = *page_ids.get(&(*pi as u32 + 1)).ok_or_else(missing)?;
        // The page's list of annotations, where it's kept: in the page, or an object of its own.
        let holder = match doc.get_prev_documents().get_dictionary(page_id)?.get(b"Annots") {
            Ok(Object::Reference(id)) => Some(*id),
            Ok(Object::Array(_)) => None,
            _ => return Err(missing()),
        };
        let holder_id = holder.unwrap_or(page_id);
        doc.opt_clone_object_to_new_document(holder_id)?;
        let mut entries = std::mem::take(annots_in(&mut doc.new_document, holder_id, holder.is_none())?);
        let first = entries.len().checked_sub(finishes.len()).ok_or_else(missing)?;
        // Each its own object (new ones for those written into the page), so parts can name the first.
        let ids = entries[first..]
            .iter()
            .map(|e| match e {
                Object::Reference(id) => Ok(*id),
                _ => doc.new_document.try_new_object_id(),
            })
            .collect::<lopdf::Result<Vec<ObjectId>>>()?;
        let mut thread = Vec::new();
        for ((entry, f), &id) in entries[first..].iter_mut().zip(finishes).zip(&ids) {
            let mut dict = match entry {
                Object::Reference(id) => doc.get_prev_documents().get_dictionary(*id)?.clone(),
                Object::Dictionary(d) => d.clone(),
                _ => return Err(missing()),
            };
            if dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Stamp") {
                anyhow::bail!("an export's markup on page {} isn't where it was put", pi + 1);
            }
            dict.set("P", Object::Reference(page_id));
            dict.set("NM", string(&f.name));
            if let Some(native) = &f.native {
                // The stamp's icon name means nothing to another kind.
                dict.remove(b"Name");
                for (key, value) in native {
                    // A stream (a hatch's pattern) is an object of its own.
                    let value = match value {
                        Object::Stream(st) => Object::Reference(doc.new_document.add_object(Object::Stream(st.clone()))),
                        v => v.clone(),
                    };
                    dict.set(key.clone(), value);
                }
            }
            if let Some(&group) = f.part_of.and_then(|p| ids.get(p)) {
                dict.set("IRT", Object::Reference(group));
                dict.set("RT", name("Group"));
            }
            // Its thread, each reply over it, drawn as nothing: a thread is read
            // in the comments list, not as icons over the drawing.
            for r in &f.replies {
                let mut r = r.clone();
                let nothing = doc.new_document.add_object(lopdf::Stream::new(
                    lopdf::dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![Object::Integer(0), Object::Integer(0), Object::Integer(1), Object::Integer(1)] },
                    Vec::new(),
                ));
                r.set("AP", lopdf::dictionary! { "N" => nothing });
                r.set("P", Object::Reference(page_id));
                r.set("IRT", Object::Reference(id));
                if let Ok(at) = dict.get(b"Rect") {
                    r.set("Rect", at.clone());
                }
                thread.push(Object::Reference(doc.new_document.add_object(r)));
            }
            doc.new_document.set_object(id, dict);
            *entry = Object::Reference(id);
        }
        entries.append(&mut thread);
        *annots_in(&mut doc.new_document, holder_id, holder.is_none())? = entries;
    }
    // Each page's viewports: an earlier export's replaced by this one's (none, for a page that's lost its scales).
    for (pi, ours) in viewports {
        let page_id = *page_ids.get(&(*pi as u32 + 1)).ok_or_else(|| anyhow::anyhow!("no page {}", pi + 1))?;
        let prev = doc.get_prev_documents();
        let theirs: Vec<Object> = match prev.get_dictionary(page_id)?.get(b"VP") {
            Ok(Object::Reference(id)) => prev.get_object(*id)?.as_array()?.clone(),
            Ok(Object::Array(v)) => v.clone(),
            _ => Vec::new(),
        };
        let earlier = |o: &Object| {
            let d = match o {
                Object::Reference(id) => prev.get_dictionary(*id).ok(),
                o => o.as_dict().ok(),
            };
            d.and_then(|d| lopdf::decode_text_string(d.get_deref(b"Name", prev).ok()?).ok()).is_some_and(|n| n.starts_with(VIEWPORT))
        };
        if ours.is_empty() && !theirs.iter().any(earlier) {
            continue;
        }
        let mut vp: Vec<Object> = theirs.into_iter().filter(|o| !earlier(o)).collect();
        vp.extend(ours.iter().cloned().map(Object::Dictionary));
        doc.opt_clone_object_to_new_document(page_id)?;
        let page = doc.new_document.get_object_mut(page_id)?.as_dict_mut()?;
        if vp.is_empty() {
            page.remove(b"VP");
        } else {
            page.set("VP", vp);
        }
    }
    let mut w = std::io::BufWriter::new(std::fs::File::create(out)?);
    doc.save_to(&mut w)?;
    std::io::Write::flush(&mut w)?;
    Ok(())
}

/// A flattened export's own second pass: only `fence`, written to `out`.
pub fn fence_file(src: &Path, out: &Path, pages: &[usize]) -> anyhow::Result<()> {
    let bytes = std::fs::read(src)?;
    let prev = load_light(&bytes).map_err(|e| anyhow::anyhow!("couldn't read the export back: {e}"))?;
    let page_ids = prev.get_pages();
    let mut doc = lopdf::IncrementalDocument::create_from(bytes, prev);
    fence(&mut doc, &page_ids, pages)?;
    let mut w = std::io::BufWriter::new(std::fs::File::create(out)?);
    doc.save_to(&mut w)?;
    std::io::Write::flush(&mut w)?;
    Ok(())
}

/// Markups burned into a page (`pages`, from 0) are drawn by the content stream
/// PDFium added after the page's own, so they'd start in whatever state the
/// page's content left. PDFium sets each object's color, line width, caps,
/// joins and font, and undoes a transform left in place, but not the text state
/// (a slide deck's text stretched 130% with `Tz`, which outlives its text
/// object; character and word spacing, leading, rise) nor a dash pattern. A
/// stream between the two sets those back to their defaults, so the markups
/// draw as on screen and in an annotation's appearance. (Wrapping the page's
/// own content in `q` … `Q` instead would undo its transform twice.) Only text
/// state and dashes: a clip the page leaves outside `q` … `Q` still clips them.
/// `pages` must be pages PDFium added objects to (its stream is then the last).
const FRESH: &[u8] = b"\n0 Tc 0 Tw 100 Tz 0 TL 0 Ts [] 0 d\n";

type PageIds = std::collections::BTreeMap<u32, ObjectId>;

fn fence(doc: &mut lopdf::IncrementalDocument, page_ids: &PageIds, pages: &[usize]) -> anyhow::Result<()> {
    for &pi in pages {
        let page_id = *page_ids.get(&(pi as u32 + 1)).ok_or_else(|| anyhow::anyhow!("no page {}", pi + 1))?;
        let prev = doc.get_prev_documents();
        let streams: Vec<Object> = match prev.get_dictionary(page_id)?.get(b"Contents") {
            // An array kept apart; a stream (one, left unread by the light load) is only the markups'.
            Ok(Object::Reference(id)) => match prev.get_object(*id) {
                Ok(Object::Array(v)) => v.clone(),
                _ => continue,
            },
            Ok(Object::Array(v)) => v.clone(),
            // One stream: only the markups', nothing of the page's own to fence off.
            _ => continue,
        };
        let Some((ours, own)) = streams.split_last().filter(|(_, own)| !own.is_empty()) else { continue };
        let reset = doc.new_document.add_object(lopdf::Stream::new(Dictionary::new(), FRESH.to_vec()));
        let mut fenced = own.to_vec();
        fenced.push(Object::Reference(reset));
        fenced.push(ours.clone());
        doc.opt_clone_object_to_new_document(page_id)?;
        doc.new_document.get_object_mut(page_id)?.as_dict_mut()?.set("Contents", fenced);
    }
    Ok(())
}

/// The PDF in `bytes`, its dictionaries only: only they are read or changed
/// here, so the drawings' streams (most of a set) are left unread, but for the
/// streams other objects are kept in. (Emptied, lopdf would read them in after.)
pub(crate) fn load_light(bytes: &[u8]) -> lopdf::Result<lopdf::Document> {
    load_keeping(bytes, &[])
}

/// Streams a light load keeps too, while one that asks for them runs.
/// (lopdf's filter is a plain function, run on rayon's threads.)
static KEPT: std::sync::RwLock<Vec<lopdf::ObjectId>> = std::sync::RwLock::new(Vec::new());

/// `load_light`, keeping the streams `keep` too.
fn load_keeping(bytes: &[u8], keep: &[lopdf::ObjectId]) -> lopdf::Result<lopdf::Document> {
    let lighter: lopdf::FilterFunc = |id, o| match o {
        Object::Stream(s) if !s.dict.has_type(b"ObjStm") && !s.dict.has_type(b"XRef") && !KEPT.read().unwrap_or_else(|e| e.into_inner()).contains(&id) => None,
        _ => Some((id, o.clone())),
    };
    let load = || lopdf::Document::load_mem_with_options(bytes, lopdf::LoadOptions { filter: Some(lighter), ..Default::default() });
    if keep.is_empty() {
        return load();
    }
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    *KEPT.write().unwrap_or_else(|e| e.into_inner()) = keep.to_vec();
    let doc = load();
    KEPT.write().unwrap_or_else(|e| e.into_inner()).clear();
    doc
}

/// What the annotations named `<prefix>…` in a PDF say now, as saved by
/// whatever app last had it: each one's dictionary by its page (from 0) and
/// name, in the order they're on the page (a page copied there has its own).
#[derive(Default)]
pub struct Written(
    HashMap<(usize, String), Vec<(Option<lopdf::ObjectId>, Dictionary)>>,
    /// Replies in each markup's thread, by its annotation.
    HashMap<lopdf::ObjectId, Vec<Dictionary>>,
    /// The names of everything replying to them (review states too), and the
    /// name of the markup annotation whose thread each is in.
    HashMap<String, String>,
);

impl Written {
    pub fn read(bytes: &[u8], prefix: &str) -> anyhow::Result<Written> {
        // Each annotation named so, with its page and object.
        let named = |doc: &lopdf::Document| -> Vec<(usize, Option<lopdf::ObjectId>, String, Dictionary)> {
            let mut out = Vec::new();
            for (i, (_, page_id)) in doc.get_pages().into_iter().enumerate() {
                let Ok(annots) = doc.get_dictionary(page_id).and_then(|p| p.get_deref(b"Annots", doc)).and_then(Object::as_array) else { continue };
                for a in annots {
                    let Ok(d) = (match a {
                        Object::Reference(id) => doc.get_dictionary(*id),
                        o => o.as_dict(),
                    }) else {
                        continue;
                    };
                    let Some(nm) = d.get_deref(b"NM", doc).ok().and_then(|o| lopdf::decode_text_string(o).ok()).filter(|n| n.starts_with(prefix)) else { continue };
                    out.push((i, a.as_reference().ok(), nm, d.clone()));
                }
            }
            out
        };
        let mut doc = load_light(bytes)?;
        let mut found = named(&doc);
        // Rich text kept as a stream (a text stream, as the standard allows), and
        // hatches' patterns: read again with them.
        let streams: Vec<_> = found
            .iter()
            .flat_map(|(.., d)| [b"RC".as_slice(), b"Pattern", b"DS"].map(|k| d.get(k).ok().and_then(|o| o.as_reference().ok())))
            .flatten()
            .filter(|id| doc.get_object(*id).is_err())
            .collect();
        if !streams.is_empty() {
            doc = load_keeping(bytes, &streams)?;
            found = named(&doc);
        }
        let mut out = Written::default();
        // (Markups' annotations, not replies written for them: a reply to one of those is in its markup's thread.)
        let ids: HashMap<lopdf::ObjectId, String> = found.iter().filter(|(_, _, nm, _)| !nm.rsplit(':').next().unwrap_or("").contains(".r")).filter_map(|(_, id, nm, _)| Some(((*id)?, nm.clone()))).collect();
        for (i, id, nm, d) in found {
            out.0.entry((i, nm)).or_default().push((id, resolved(&d, &doc)));
        }
        // Replies to them (Revu's and ours; not a markup's other parts, which are
        // grouped with it), and replies to those, all in the markup's thread.
        let mut replying: Vec<(lopdf::ObjectId, Option<lopdf::ObjectId>, Dictionary)> = Vec::new();
        for (_, page_id) in doc.get_pages() {
            let Ok(annots) = doc.get_dictionary(page_id).and_then(|p| p.get_deref(b"Annots", &doc)).and_then(Object::as_array) else { continue };
            for a in annots {
                let (own, d) = match a {
                    Object::Reference(id) => (Some(*id), doc.get_dictionary(*id)),
                    o => (None, o.as_dict()),
                };
                let Ok(d) = d else { continue };
                let Some(to) = d.get(b"IRT").ok().and_then(|o| o.as_reference().ok()) else { continue };
                if d.get(b"RT").ok().and_then(|o| o.as_name().ok()) == Some(b"Group") {
                    continue;
                }
                replying.push((to, own, resolved(d, &doc)));
            }
        }
        let mut thread_of: HashMap<lopdf::ObjectId, lopdf::ObjectId> = ids.keys().map(|&id| (id, id)).collect();
        let mut placed = vec![false; replying.len()];
        loop {
            let mut more = false;
            for (k, (to, own, _)) in replying.iter().enumerate() {
                if placed[k] {
                    continue;
                }
                if let Some(&root) = thread_of.get(to) {
                    placed[k] = true;
                    more = true;
                    if let Some(own) = own {
                        thread_of.entry(*own).or_insert(root);
                    }
                }
            }
            if !more {
                break;
            }
        }
        for ((to, _, d), placed) in replying.into_iter().zip(placed) {
            // Only those that can be told apart by name (as views take them out by it).
            let Some(nm) = placed.then(|| d.get(b"NM").ok().and_then(text_of)).flatten().filter(|n| !n.is_empty()) else { continue };
            let root = thread_of[&to];
            out.2.insert(nm, ids[&root].clone());
            // A review state (Accepted, a check mark) isn't a reply: it goes with the markup's annotation.
            if d.has(b"State") || d.has(b"StateModel") {
                continue;
            }
            out.1.entry(root).or_default().push(d);
        }
        Ok(out)
    }

    /// The replies to the `nth` annotation named `name` on page `page`, in the file's order.
    pub fn replies_to(&self, page: usize, name: &str, nth: usize) -> Vec<&Dictionary> {
        let id = self.0.get(&(page, name.to_string())).and_then(|v| v.get(nth)).and_then(|(id, _)| *id);
        id.and_then(|id| self.1.get(&id)).map(|v| v.iter().collect()).unwrap_or_default()
    }

    /// The names (`/NM`) of everything replying to one of them, each with the
    /// name of the markup annotation whose thread it's in.
    pub fn reply_names(self) -> HashMap<String, String> {
        self.2
    }

    /// The `nth` annotation named `name` on page `page` (its values all in it, none by reference).
    pub fn get(&self, page: usize, name: &str, nth: usize) -> Option<&Dictionary> {
        self.0.get(&(page, name.to_string()))?.get(nth).map(|(_, d)| d)
    }

    /// The annotation named `name` on page `page` that is part of the `nth`
    /// named `first` there (`parts`): the one whose `/IRT` is it, as a copy's
    /// parts stay together however a page's annotations were ordered since,
    /// else the `nth` of them.
    pub fn part(&self, page: usize, first: &str, nth: usize, name: &str) -> Option<&Dictionary> {
        let parts = self.0.get(&(page, name.to_string()))?;
        let to = self.0.get(&(page, first.to_string())).and_then(|v| v.get(nth)).and_then(|(id, _)| *id);
        let replying = |d: &Dictionary| d.get(b"IRT").ok().and_then(|o| o.as_reference().ok());
        match to {
            Some(to) if parts.iter().any(|(_, d)| replying(d).is_some()) => parts.iter().find(|(_, d)| replying(d) == Some(to)).map(|(_, d)| d),
            _ => parts.get(nth).map(|(_, d)| d),
        }
    }
}

/// What `finish` wrote for markup `a` (its first part, of `parts`), with its
/// `/Rect`: what its annotation said before any other app had it.
pub fn exported(a: &Annot, on: &On) -> Option<Dictionary> {
    let first = parts(a, on.format).swap_remove(0);
    let at = rect(&first, on.m, on.format);
    let mut d = describe(&first, on, at)?;
    d.set("Rect", at.into_iter().map(real).collect::<Vec<_>>());
    Some(d)
}

/// The rectangle (PDF user space: [left, bottom, right, top]) of `a`'s
/// stamp: all it draws, with room for its line's ends.
pub fn stamp_rect(a: &Annot, m: &ViewToUser) -> [f32; 4] {
    rect(a, m, FORMAT)
}

/// The rectangle of `a`'s annotation in an export in `format` (PDF user
/// space: [left, bottom, right, top]). From format 2 a text box or callout's
/// reaches as far below its box as above it: then its `/RD` has its bottom
/// and top alike, and reads the same in Revu's order ([left, bottom, right,
/// top]) and the standard's ([left, top, right, bottom]); left and right
/// are in the same places in both.
pub fn rect(a: &Annot, m: &ViewToUser, format: u32) -> [f32; 4] {
    let mut r = m.rect(bounds(a, format).expand(a.width + 2.0));
    if let Some(b) = a.text_box().filter(|_| format >= 2) {
        let b = m.rect(b);
        let middle = (b[1] + b[3]) / 2.0;
        let half = (middle - r[1]).max(r[3] - middle);
        (r[1], r[3]) = (middle - half, middle + half);
    }
    r
}

/// What `a` draws, as an export in `format` placed its annotation by.
pub fn bounds(a: &Annot, format: u32) -> egui::Rect {
    if format == 0 { a.bounds_as_rc1() } else { a.bounds() }
}


/// An annotation's dictionary with the values it keeps elsewhere (a writer
/// may keep any as objects of their own) put in, all the way down, but for
/// its links to other objects (its page, appearance, popup, the annotation
/// it replies to).
fn resolved(d: &Dictionary, doc: &lopdf::Document) -> Dictionary {
    fn put(o: &Object, doc: &lopdf::Document, depth: usize) -> Object {
        match o {
            Object::Reference(id) if depth < 8 => doc.get_object(*id).map_or(Object::Null, |o| put(o, doc, depth + 1)),
            Object::Array(v) => Object::Array(v.iter().map(|o| put(o, doc, depth + 1)).collect()),
            Object::Dictionary(d) => Object::Dictionary(d.iter().map(|(k, v)| (k.clone(), put(v, doc, depth + 1))).collect()),
            o => o.clone(),
        }
    }
    d.iter()
        .map(|(k, v)| match k.as_slice() {
            b"P" | b"AP" | b"Popup" | b"IRT" | b"Parent" => (k.clone(), v.clone()),
            _ => (k.clone(), put(v, doc, 0)),
        })
        .collect()
}

/// Edits made to a markup's annotation in another app (Revu, Acrobat), taken
/// into `a` (the markup as exported): whatever `now` (its dictionary as saved
/// there) says that differs from `was` (`exported`), in the PDF user space `m`
/// maps to. A key still as Greenline wrote it wasn't edited, so it leaves `a`
/// as it is; one that was is taken as it is now. So what has no key (a hatch,
/// a line type's symbols, a translucent fill, formatting runs Revu kept)
/// stays as Greenline had it, and where a markup is comes from its keys: a
/// callout whose tip was moved keeps its box where it was. Only an annotation
/// moved by its `/Rect` alone (as PDFium moves one), its points left as they
/// were, goes by `moved` (how far its rectangle's center went, view points).
/// Returns any markups it's become more of: pen strokes added to its ink,
/// areas added to its highlight. `format`: the conventions `was` follows.
pub fn revise(a: &mut Annot, was: &Dictionary, now: &Dictionary, m: &ViewToUser, moved: egui::Vec2, format: u32) -> Vec<Annot> {
    let subtype = |d: &Dictionary| d.get(b"Subtype").and_then(Object::as_name).map(<[u8]>::to_vec).ok();
    let (Some(at), Some(at_was)) = (nums(now, "Rect").filter(|r| r.len() == 4), nums(was, "Rect").filter(|r| r.len() == 4)) else {
        a.translate_whole(moved);
        return Vec::new();
    };
    if subtype(was) != subtype(now) {
        a.translate_whole(moved);
        return Vec::new();
    }
    let k = m.scale();
    let view = |v: &[f32]| v.chunks_exact(2).map(|q| m.unmap(egui::pos2(q[0], q[1]))).collect::<Vec<_>>();
    // A rectangle in user space ([left, bottom, right, top]) on the page as shown.
    let view_rect = |r: [f32; 4]| egui::Rect::from_two_pos(m.unmap(egui::pos2(r[0], r[1])), m.unmap(egui::pos2(r[2], r[3])));
    let changed = |key: &str| differs(nums(was, key), nums(now, key), 0.05);
    // `/RD` in the order it was written: format 0's where Greenline wrote it,
    // else as Revu writes it.
    // (A leader left as it was on a callout moved by its rectangle alone went along with it.)
    let center = |d: &Dictionary| nums(d, "Rect").filter(|r| r.len() == 4).map(|r| egui::vec2((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0));
    let shift = match (changed("CL"), center(was), center(now)) {
        (false, Some(c0), Some(c1)) => c1 - c0,
        _ => egui::Vec2::ZERO,
    };
    let rd = Rd { was: format == 0, now: format == 0 && legacy_rd(now, !changed("RD"), shift) };
    let inner_rect = |d: &Dictionary, at: &[f32]| inner_rect(d, at, if std::ptr::eq(d, was) { rd.was } else { rd.now });
    let strokes = |d: &Dictionary| d.get(b"InkList").and_then(Object::as_array).ok().map(|l| l.iter().filter_map(floats).collect::<Vec<_>>());
    let ink_changed = || {
        let (then, now_) = (strokes(was).unwrap_or_default(), strokes(now).unwrap_or_default());
        then.len() != now_.len() || then.iter().zip(&now_).any(|(x, y)| differs(Some(x.clone()), Some(y.clone()), 0.05))
    };
    // Whether it was placed there by its keys (else it goes along with its annotation's `/Rect`).
    let by_points = match a.kind {
        Kind::Arrow { .. } | Kind::Line { .. } => changed("L"),
        // (One kept as a see-through square is placed by its rectangle.)
        Kind::Highlight { .. } if now.has(b"QuadPoints") => changed("QuadPoints"),
        Kind::Poly { .. } => changed("Vertices"),
        Kind::Pen { .. } => ink_changed(),
        Kind::Measure { .. } => changed(if now.has(b"L") { "L" } else { "Vertices" }),
        // A callout's leader (`/CL`) runs from its tip to its box: unchanged
        // while its box went elsewhere the same size, it was moved by
        // `/Rect` alone. (A box resized there leaves its tip where it was.)
        Kind::Callout { .. } => {
            let size = |d: &Dictionary| nums(d, "Rect").filter(|r| r.len() == 4).map(|r| {
                let i = inner_rect(d, &r);
                vec![i[2] - i[0], i[3] - i[1]]
            });
            changed("CL") || differs(extra_tips(was), extra_tips(now), 0.05) || differs(size(was), size(now), 0.05)
        }
        // Placed by its rectangle less `/RD`: as written, it goes along with
        // its annotation (on a page cropped there since, say).
        _ => {
            let inner = |d: &Dictionary| nums(d, "Rect").filter(|r| r.len() == 4).map(|r| inner_rect(d, &r).to_vec());
            differs(inner(was), inner(now), 0.05)
        }
    };
    // Moved whole (only its rectangle changed, keeping its size): it goes along.
    // A rectangle grown or shrunk around keys left alone (a caption restyled,
    // a line widened) moved nothing.
    let size = |d: &Dictionary| nums(d, "Rect").filter(|r| r.len() == 4).map(|r| vec![(r[2] - r[0]).abs(), (r[3] - r[1]).abs()]);
    if !by_points && !differs(size(was), size(now), 0.05) {
        a.translate_whole(moved);
    }
    let mut more = Vec::new();
    let width_was = a.width;

    // Outline: color, width, dashes. (A highlight kept as a square has its tint for a fill.)
    let tinted = matches!(a.kind, Kind::Highlight { .. }) && !now.has(b"QuadPoints");
    let color_key = if tinted { "IC" } else { "C" };
    if !matches!(a.kind, Kind::Text { .. } | Kind::Callout { .. }) && differs(nums(was, color_key), nums(now, color_key), 0.003) {
        if let Some(c) = rgb(now, color_key) {
            a.color = c;
        }
    }
    // (A border without `/W`, or without `/BS` and `/Border`, is a point wide and solid.)
    // The legacy `/Border` ([h v width [dashes]]) where there's no `/BS`.
    let legacy = |d: &Dictionary| -> Option<(f32, Option<Vec<f32>>)> {
        let b = d.get(b"Border").ok()?.as_array().ok()?;
        Some((b.get(2)?.as_float().ok()?, b.get(3).and_then(floats)))
    };
    let width = |d: &Dictionary| match (d.get(b"BS").and_then(Object::as_dict), legacy(d)) {
        (Ok(bs), _) => Some(bs.get(b"W").and_then(Object::as_float).unwrap_or(1.0)),
        (_, Some((w, _))) => Some(w),
        _ => Some(1.0),
    };
    if !matches!(a.kind, Kind::Text { .. } | Kind::Highlight { .. }) {
        if let Some(w) = width(now).filter(|w| width(was).is_none_or(|x| (x - w).abs() > 0.01)) {
            a.width = (w / k).max(0.1);
        }
        let style = |d: &Dictionary| {
            Some(match (d.get(b"BS").and_then(Object::as_dict), legacy(d)) {
                (Ok(bs), _) => {
                    let s = bs.get(b"S").and_then(Object::as_name).map(<[u8]>::to_vec).unwrap_or(b"S".to_vec());
                    // Dashed with no dashes given: the standard's 3 on, 3 off.
                    let dashes = bs.get(b"D").ok().and_then(floats).or_else(|| (s == b"D").then(|| vec![3.0]));
                    (s, dashes)
                }
                (_, Some((_, Some(dashes)))) => (b"D".to_vec(), Some(dashes)),
                _ => (b"S".to_vec(), None),
            })
        };
        if let (Some(then), Some(now_)) = (style(was), style(now)) {
            // (A width changed alone keeps the dashes as long as the file says: a line type
            // of dashes that grows with the width is matched again. One with symbols, which
            // the file can't say, is kept.)
            let plain = |l: &crate::patterns::LineType| l.lines.iter().all(|p| p.comps.iter().all(|c| !matches!(c, Comp::Symbol { .. })));
            let regrown = a.width != width_was && a.style.line.as_deref().is_some_and(|l| l.scale_with_width && plain(l));
            if then.0 != now_.0 || differs(then.1, now_.1.clone(), 0.05) || regrown {
                a.style.line = match (now_.0.as_slice(), now_.1) {
                    (b"D", Some(d)) => Some(std::sync::Arc::new(line_type_like(a, &d.iter().map(|x| x / k).collect::<Vec<_>>()))),
                    _ => None,
                };
            }
        }
    }
    // Inside: its fill and how opaque it is (Revu's `/FillOpacity`; none, opaque).
    let fill_key = if matches!(a.kind, Kind::Text { .. } | Kind::Callout { .. }) { "C" } else { "IC" };
    let opacity = |d: &Dictionary| d.get(b"FillOpacity").and_then(Object::as_float).map_or(1.0, |o| o.clamp(0.0, 1.0));
    let fill_of = |d: &Dictionary| nums(d, fill_key).map(|mut v| {
        v.push(opacity(d));
        v
    });
    if a.fillable() && differs(fill_of(was), fill_of(now), 0.003) {
        a.set_fill(rgb(now, fill_key).map(|color| crate::annot::Fill { color, alpha: (opacity(now) * 255.0).round() as u8 }));
    }
    // A hatch given or changed there: another name, or the pattern drawn
    // otherwise. (One taken away is kept, as Revu leaves out a hatch it
    // doesn't know when the shape is reshaped.)
    let pattern_name = |d: &Dictionary| d.get(b"PatternName").ok().and_then(|o| lopdf::decode_text_string(o).ok());
    let pattern = |d: &Dictionary| d.get(b"Pattern").ok().and_then(|o| o.as_stream().ok()).and_then(|s| hatch_back(s, pattern_name(d).unwrap_or_default(), m));
    if a.hatchable() && pattern_name(now).is_some() {
        let new = pattern(now);
        if pattern_name(was) != pattern_name(now) || !same_hatch(pattern(was).as_ref(), new.as_ref()) {
            if let Some(h) = new {
                a.style.hatch = Some(crate::patterns::HatchFill { pattern: std::sync::Arc::new(h), scale: 1.0 });
            }
        }
    }

    revise_info(a, was, now);
    if matches!(a.kind, Kind::Text { .. } | Kind::Callout { .. }) {
        revise_note(a, was, now, k, view_rect, rd);
        return more;
    }
    match &mut a.kind {
        Kind::Arrow { a: from, b: to } | Kind::Line { a: from, b: to } => {
            if changed("L") {
                if let Some([p, q]) = nums(now, "L").map(|l| view(&l)).and_then(|v| <[Pos2; 2]>::try_from(v).ok()) {
                    (*from, *to) = (p, q);
                }
            }
            // Its ends: a head at either end makes it an arrow (pointing there), none a line.
            // (None: no ends, as the PDF has it without `/LE`.)
            let ends = |d: &Dictionary| Some(d.get(b"LE").and_then(Object::as_array).ok().map_or(vec![b"None".to_vec(); 2], |v| v.iter().map(|o| o.as_name().map(<[u8]>::to_vec).unwrap_or_default()).collect::<Vec<_>>()));
            // (A filled end made hollow there keeps its name and loses its `/IC`.)
            let edited = ends(now) != ends(was) || now.has(b"IC") != was.has(b"IC");
            if let Some(le) = ends(now).filter(|le| le.len() == 2 && edited) {
                let filled = now.get(b"IC").is_ok();
                let (head, flip) = match (le[0].as_slice(), le[1].as_slice()) {
                    (b"None", b"None") => (None, false),
                    (_, b"None") => (Some(end_from(&le[0], filled)), true),
                    (_, e) => (Some(end_from(e, filled)), false),
                };
                if flip {
                    std::mem::swap(from, to);
                }
                let (p, q) = (*from, *to);
                match head {
                    Some(e) => {
                        a.kind = Kind::Arrow { a: p, b: q };
                        a.style.end = e;
                    }
                    None => a.kind = Kind::Line { a: p, b: q },
                }
            }
        }
        Kind::Rect { rect } | Kind::Ellipse { rect } | Kind::Cloud { rect } => {
            let cloudy = |d: &Dictionary| d.get(b"BE").and_then(Object::as_dict).ok().is_some_and(|be| be.get(b"S").and_then(Object::as_name).ok() == Some(b"C"));
            let cloud = cloudy(now);
            let inner = inner_rect(now, &at);
            if differs(Some(inner.to_vec()), Some(inner_rect(was, &at_was).to_vec()), 0.05) || cloud != cloudy(was) || a.width != width_was {
                let r = view_rect(inner);
                *rect = if cloud { r } else { r.shrink(a.width / 2.0) };
            }
            let r = *rect;
            // A rectangle made cloudy there is a cloud, and a cloud made plain a rectangle.
            match (&a.kind, cloud) {
                (Kind::Rect { .. }, true) => a.kind = Kind::Cloud { rect: r },
                (Kind::Cloud { .. }, false) => a.kind = Kind::Rect { rect: r },
                _ => {}
            }
        }
        // Kept as a see-through square: its rectangle less `/RD`.
        Kind::Highlight { rect } if !now.has(b"QuadPoints") => {
            if let Some(inner) = nums(now, "Rect").filter(|r| r.len() == 4).map(|r| inner_rect(now, &r)) {
                let was_inner = nums(was, "Rect").filter(|r| r.len() == 4).map(|r| inner_rect(was, &r).to_vec());
                if differs(was_inner, Some(inner.to_vec()), 0.05) {
                    *rect = view_rect(inner);
                }
            }
        }
        Kind::Highlight { rect } => {
            // Each quadrilateral its own highlight (lines of text highlighted there, say).
            if changed("QuadPoints") {
                if let Some(q) = nums(now, "QuadPoints").filter(|q| q.len() >= 8) {
                    let mut it = q.chunks_exact(8).map(|quad| view(quad).into_iter().fold(egui::Rect::NOTHING, |r, p| r.union(egui::Rect::from_min_max(p, p))));
                    if let Some(first) = it.next() {
                        *rect = first;
                    }
                    more = it.map(|r| Annot { kind: Kind::Highlight { rect: r }, ..a.clone() }).collect();
                }
            }
        }
        Kind::Measure { pts, size, typed, value, .. } => {
            // A dimension written in: its words as rewritten there (`/Contents`).
            if let Some(t) = typed {
                let words = |d: &Dictionary| d.get(b"Contents").ok().and_then(|o| lopdf::decode_text_string(o).ok()).map(|t| t.trim().to_string());
                if let (Some(then), Some(new)) = (words(was), words(now)) {
                    if then != new && !new.is_empty() {
                        *t = new.clone();
                        *value = new;
                    }
                }
            }
            let key = if now.has(b"L") { "L" } else { "Vertices" };
            if changed(key) {
                if let Some(v) = nums(now, key).map(|v| view(&v)).filter(|v| v.len() >= 2) {
                    *pts = v;
                }
            }
            // Its value's size (`/DA`; its color goes with the line's, `/C`).
            if let (Some((s0, _)), Some((s1, _))) = (appearance(was), appearance(now)) {
                if (s0 - s1).abs() > 0.01 {
                    *size = (s1 / k).clamp(crate::annot::TEXT_SIZE_MIN, crate::annot::TEXT_SIZE_MAX);
                }
            }
        }
        Kind::Poly { pts, .. } => {
            if changed("Vertices") {
                if let Some(v) = nums(now, "Vertices").map(|v| view(&v)).filter(|v| v.len() >= 2) {
                    *pts = v;
                }
            }
        }
        Kind::Pen { pts } => {
            if let Some(now_) = strokes(now).filter(|s| !s.is_empty()) {
                if ink_changed() {
                    let mut it = now_.iter().map(|s| view(s)).filter(|v| v.len() >= 2);
                    if let Some(first) = it.next() {
                        *pts = first;
                    }
                    more = it.map(|v| Annot { kind: Kind::Pen { pts: v }, ..a.clone() }).collect();
                }
            }
        }
        _ => {}
    }
    more
}

/// Where a Line's tip (`/L`'s second point) is, on the page as shown.
pub fn tip(d: &Dictionary, m: &ViewToUser) -> Option<Pos2> {
    let l = nums(d, "L").filter(|l| l.len() == 4)?;
    Some(m.unmap(egui::pos2(l[2], l[3])))
}

/// The order `/RD` was written in, in the annotation as exported (`was`) and
/// as it is now: format 0's (`true`) or Revu's.
#[derive(Clone, Copy)]
struct Rd {
    was: bool,
    now: bool,
}

/// `revise` for a note: its words and their formatting, size, color,
/// alignment, box, and a callout's tip and other leaders.
fn revise_note(a: &mut Annot, was: &Dictionary, now: &Dictionary, k: f32, view_rect: impl Fn([f32; 4]) -> egui::Rect, rd: Rd) {
    // A callout with its anchor in its box as exported: its `/CL` is its first other leader, `/CLEx` the rest.
    let hidden = matches!(&a.kind, Kind::Callout { anchor, leaders, .. } if !leaders.is_empty() && a.text_box().is_some_and(|b| b.contains(*anchor)));
    let rich = |d: &Dictionary| d.get(b"RC").ok().and_then(text_of).and_then(|rc| rich_text_back(&rc));
    let (rich_was, rich_now) = (rich(was), rich(now));
    let plain = |d: &Dictionary| d.get(b"Contents").ok().and_then(|o| lopdf::decode_text_string(o).ok()).map(|t| t.replace("\r\n", "\n").replace('\r', "\n"));
    let words = |r: &Option<Rich>, d: &Dictionary| r.as_ref().map(|r| (r.text.clone(), Some(r.fmts.clone()))).or_else(|| Some((plain(d)?, None)));
    // Whether its text flows otherwise now (other words, formatting or size).
    let mut reflowed = false;
    if let (Some((then, then_f)), Some((text, fmts))) = (words(&rich_was, was), words(&rich_now, now)) {
        let same = then.trim_end() == text.trim_end() && (fmts.is_none() || then_f.is_none() || fmts == then_f);
        if !same {
            reflowed = true;
            let n = text.chars().count();
            let fmts = fmts.unwrap_or_else(|| vec![a.style.whole(); n]);
            if let Kind::Text { text: t, .. } | Kind::Callout { text: t, .. } = &mut a.kind {
                *t = text;
            }
            a.style.set_fmts(&fmts);
        }
    }
    // Size and color, from the rich text if it changed them there, else from `/DA`.
    let (da_was, da_now) = (appearance(was), appearance(now));
    let edited = |rc: (Option<f32>, Option<f32>), da: (Option<f32>, Option<f32>), tol: f32| -> Option<f32> {
        match (rc, da) {
            ((x, Some(y)), _) if x.is_none_or(|x| (x - y).abs() > tol) => Some(y),
            (_, (Some(x), Some(y))) if (x - y).abs() > tol => Some(y),
            _ => None,
        }
    };
    let rc_size = (rich_was.as_ref().and_then(|r| r.size), rich_now.as_ref().and_then(|r| r.size));
    if let Some(s) = edited(rc_size, (da_was.map(|d| d.0), da_now.map(|d| d.0)), 0.01) {
        if let Kind::Text { size, .. } | Kind::Callout { size, .. } = &mut a.kind {
            *size = (s / k).clamp(crate::annot::TEXT_SIZE_MIN, crate::annot::TEXT_SIZE_MAX);
            reflowed = true;
        }
    }
    let key = |c: crate::annot::Rgb| u32::from_be_bytes([0, c[0], c[1], c[2]]) as f32;
    let rc_color = (rich_was.as_ref().and_then(|r| r.color).map(key), rich_now.as_ref().and_then(|r| r.color).map(key));
    if let Some(c) = edited(rc_color, (da_was.map(|d| key(d.1)), da_now.map(|d| key(d.1))), 0.5) {
        let b = (c as u32).to_be_bytes();
        a.color = [b[1], b[2], b[3]];
    }
    // Alignment, from the rich text if it changed it there, else from `/Q`.
    let q = |d: &Dictionary| d.get(b"Q").and_then(Object::as_i64).unwrap_or(0) as f32;
    let rc_align = (rich_was.as_ref().and_then(|r| r.align).map(|a| a as u8 as f32), rich_now.as_ref().and_then(|r| r.align).map(|a| a as u8 as f32));
    if let Some(q) = edited(rc_align, (Some(q(was)), Some(q(now))), 0.5) {
        a.style.align = match q as i64 {
            1 => HAlign::Center,
            2 => HAlign::Right,
            _ => HAlign::Left,
        };
    }
    // Its box, inside the annotation's rectangle by `/RD`: as the file has it,
    // if that changed or the text flows otherwise in it now (a box left as it
    // was keeps its size, however the words fill it).
    let inner = |d: &Dictionary| nums(d, "Rect").filter(|r| r.len() == 4).map(|at| inner_rect(d, &at, if std::ptr::eq(d, was) { rd.was } else { rd.now }));
    let moved = |(then, r): &([f32; 4], [f32; 4])| reflowed || differs(Some(then.to_vec()), Some(r.to_vec()), 0.05);
    if let (Some((_, r)), Some(boxed)) = (inner(was).zip(inner(now)).filter(moved), a.text_box()) {
        let r = view_rect(r);
        let tol = 0.05 / k;
        let mut widened = false;
        if let Kind::Text { pos, box_w, .. } | Kind::Callout { pos, box_w, .. } = &mut a.kind {
            if (r.min - boxed.min).length() > tol {
                *pos = r.min;
            }
            if (r.width() - boxed.width()).abs() > tol {
                *box_w = r.width();
                widened = true;
            }
        }
        if widened {
            // A width chosen there, as one chosen here (`widen_for_edit` keeps to it).
            a.wrap_w = Some(r.width());
        }
        // Its height as the file has it, measured against the text as it flows now.
        if widened || (r.height() - boxed.height()).abs() > tol {
            a.style.box_h = None;
            let natural = a.text_box().map_or(0.0, |b| b.height());
            a.style.box_h = (r.height() > natural + tol).then_some(r.height());
        }
    }
    // Where its text sits in a box taller than it (`text-valign` in `/DS`, as Revu writes it).
    let valign = |d: &Dictionary| {
        let ds = d.get(b"DS").ok().and_then(text_of)?;
        let v = ds.split(';').find_map(|p| p.split_once(':').filter(|(k, _)| k.trim() == "text-valign").map(|(_, v)| v.trim().to_ascii_lowercase()));
        Some(match v.as_deref() {
            Some("middle") => crate::annot::VAlign::Middle,
            Some("bottom") => crate::annot::VAlign::Bottom,
            _ => crate::annot::VAlign::Top,
        })
    };
    if let (Some(then), Some(v)) = (valign(was), valign(now)) {
        if then != v {
            a.style.valign = v;
        }
    }
    // A callout's arrowhead (`/LE`, a name; filled with an `/IC`).
    let le = |d: &Dictionary| d.get(b"LE").and_then(Object::as_name).map_or(b"None".to_vec(), <[u8]>::to_vec);
    if matches!(a.kind, Kind::Callout { .. }) && was.has(b"CL") && now.has(b"CL") && (le(was) != le(now) || was.has(b"IC") != now.has(b"IC")) {
        a.style.end = end_from(&le(now), now.has(b"IC"));
    }
    let middle = a.text_box().map(|r| r.center());
    let extra = extra_tips;
    if let Kind::Callout { leaders, .. } = &mut a.kind {
        if differs(extra(was), extra(now), 0.05) {
            let first = leaders.first().copied().filter(|_| hidden);
            *leaders = first.into_iter().chain(extra(now).unwrap_or_default().chunks_exact(2).map(|q| view_rect([q[0], q[1], q[0], q[1]]).min)).collect();
        }
    }
    if let Kind::Callout { anchor, leaders, .. } = &mut a.kind {
        if differs(nums(was, "CL"), nums(now, "CL"), 0.05) {
            match nums(now, "CL").filter(|cl| cl.len() >= 4) {
                Some(cl) if hidden && !leaders.is_empty() => leaders[0] = view_rect([cl[0], cl[1], cl[0], cl[1]]).min,
                Some(cl) => *anchor = view_rect([cl[0], cl[1], cl[0], cl[1]]).min,
                // The leader standing for a covered tip taken away: that leader goes.
                None if hidden && !leaders.is_empty() => {
                    leaders.remove(0);
                }
                // Its leader taken away: a callout pointing into its own box shows none.
                None => *anchor = middle.unwrap_or(*anchor),
            }
        }
    }
    // A covered tip stays covered by its box, wherever that went (else it would show a leader).
    if hidden {
        let boxed = a.text_box();
        if let (Kind::Callout { anchor, .. }, Some(b)) = (&mut a.kind, boxed) {
            if !b.contains(*anchor) {
                *anchor = b.center();
            }
        }
    }
}

/// A text string, or a text stream's text (UTF-16 or UTF-8 with its byte
/// order mark, else taken as UTF-8, as rich text is written).
fn text_of(o: &Object) -> Option<String> {
    let Object::Stream(s) = o else { return lopdf::decode_text_string(o).ok() };
    let bytes = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
    Some(match bytes.as_slice() {
        [0xFE, 0xFF, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        b => String::from_utf8_lossy(b).into_owned(),
    })
}

/// A FreeText's text size and color, from its `/DA` (`/Helv 12 Tf 1 0 0 rg`).
fn appearance(d: &Dictionary) -> Option<(f32, crate::annot::Rgb)> {
    let da = lopdf::decode_text_string(d.get(b"DA").ok()?).ok()?;
    let words: Vec<&str> = da.split_whitespace().collect();
    let at = |op: &str, n: usize| -> Option<Vec<f32>> {
        let i = words.iter().position(|w| *w == op)?;
        words.get(i.checked_sub(n)?..i)?.iter().map(|w| w.parse().ok()).collect()
    };
    let size = at("Tf", 1)?[0];
    let c = match (at("rg", 3), at("g", 1), at("k", 4)) {
        (Some(c), _, _) => [c[0], c[1], c[2]],
        (None, Some(g), _) => [g[0]; 3],
        (None, None, Some(c)) => [(1.0 - c[0]) * (1.0 - c[3]), (1.0 - c[1]) * (1.0 - c[3]), (1.0 - c[2]) * (1.0 - c[3])],
        _ => [0.0; 3],
    };
    Some((size, c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8)))
}

/// `/Rect` ([left, bottom, right, top]) less `/RD`: in `/Rect`'s order, as
/// Revu reads and writes it, or (`legacy`) as 2.3.0-rc.1 wrote it, [left,
/// top, right, bottom], the standard's words' order.
fn inner_rect(d: &Dictionary, at: &[f32], legacy: bool) -> [f32; 4] {
    let rd = nums(d, "RD").filter(|rd| rd.len() == 4).unwrap_or(vec![0.0; 4]);
    if legacy {
        [at[0] + rd[0], at[1] + rd[3], at[2] - rd[2], at[3] - rd[1]]
    } else {
        [at[0] + rd[0], at[1] + rd[1], at[2] - rd[2], at[3] - rd[3]]
    }
}

/// Whether `d`, an annotation from a format 0 export, still has `/RD` as
/// Greenline wrote it (rather than as Revu writes it, once edited there): for
/// a callout, the order that puts its leader's end (`/CL`) at the middle of a
/// side of its box, where Greenline and Revu both start it (format 0's, when
/// both do: then the two boxes are one); for others, `unchanged` (theirs are
/// alike on all sides but for a note whose box is set taller).
///
/// `shift`: how far its rectangle went with its leader left as it was (moved
/// by its rectangle alone, as PDFium moves one), its leader taken along.
fn legacy_rd(d: &Dictionary, unchanged: bool, shift: egui::Vec2) -> bool {
    let (Some(cl), Some(at)) = (nums(d, "CL").filter(|cl| cl.len() >= 6), nums(d, "Rect").filter(|r| r.len() == 4)) else { return unchanged };
    let p = egui::pos2(cl[cl.len() - 2], cl[cl.len() - 1]) + shift;
    // How far the point is from the nearest middle of a side of the box.
    let off = |r: [f32; 4]| {
        let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
        [(r[0], cy), (r[2], cy), (cx, r[1]), (cx, r[3])].into_iter().map(|(x, y)| (p - egui::pos2(x, y)).length()).fold(f32::INFINITY, f32::min)
    };
    off(inner_rect(d, &at, true)) <= off(inner_rect(d, &at, false)) + 0.05
}

/// A callout's other leaders' tips, from the same bend (`/CLEx`; whole
/// leaders in Revu's `/BsiCLAux`, the first `/CL`, when one was bent on its
/// own there), as [x, y, …].
fn extra_tips(d: &Dictionary) -> Option<Vec<f32>> {
    nums(d, "CLEx").or_else(|| {
        let aux = d.get(b"BsiCLAux").ok()?.as_array().ok()?;
        Some(aux.iter().skip(1).filter_map(floats).filter(|v| v.len() >= 2).flat_map(|v| [v[0], v[1]]).collect())
    })
}

/// Whether two hatches read back (`hatch_back`) draw alike: tile, width, lines and dots.
fn same_hatch(a: Option<&crate::patterns::Hatch>, b: Option<&crate::patterns::Hatch>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return a.is_none() && b.is_none() };
    let near = |p: Pos2, q: Pos2| (p - q).length() < 0.002;
    (a.tile - b.tile).length() < 0.05
        && (a.line_width - b.line_width).abs() < 0.01
        && a.lines.len() == b.lines.len()
        && a.lines.iter().zip(&b.lines).all(|([p, q], [r, s])| near(*p, *r) && near(*q, *s))
        && a.dots.len() == b.dots.len()
        && a.dots.iter().zip(&b.dots).all(|((p, d), (q, e))| near(*p, *q) && (d - e).abs() < 0.01)
}

/// A hatch from a tiling pattern (`/Pattern`, as Revu keeps one, or as
/// `hatch` writes it), on the page `m` maps: its tile as shown, its lines,
/// and its dots (small round subpaths). `None` if it draws neither.
fn hatch_back(s: &lopdf::Stream, name: String, m: &ViewToUser) -> Option<crate::patterns::Hatch> {
    let bytes = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
    let content = lopdf::content::Content::decode(&bytes).ok()?;
    let mx = nums(&s.dict, "Matrix").filter(|v| v.len() == 6).unwrap_or(vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let step = |k: &[u8]| s.dict.get(k).and_then(Object::as_float).ok().map(f32::abs).filter(|v| *v > 0.01);
    let (xs, ys) = (step(b"XStep")?, step(b"YStep")?);
    let view = |x: f32, y: f32| m.unmap(egui::pos2(mx[0] * x + mx[2] * y + mx[4], mx[1] * x + mx[3] * y + mx[5]));
    let tile = [view(0.0, 0.0), view(xs, 0.0), view(0.0, ys), view(xs, ys)].into_iter().fold(egui::Rect::NOTHING, |r, p| r.union(egui::Rect::from_min_max(p, p)));
    if !(tile.width() > 0.01 && tile.height() > 0.01) {
        return None;
    }
    // Pattern units to view points, for widths.
    let per = ((tile.width() * tile.height()) / (xs * ys)).sqrt();
    let unit = |x: f32, y: f32| {
        let v = view(x, y);
        egui::pos2((v.x - tile.min.x) / tile.width(), (v.y - tile.min.y) / tile.height())
    };
    let mut h = crate::patterns::Hatch { name, tile: tile.size(), line_width: 0.5, lines: Vec::new(), dots: Vec::new() };
    let mut width = 1.0f32;
    let mut line_width = None;
    // The subpaths being built: their points, whether curved, whether closed.
    let mut paths: Vec<(Vec<(f32, f32)>, bool, bool)> = Vec::new();
    for op in &content.operations {
        let n: Vec<f32> = op.operands.iter().filter_map(|o| o.as_float().ok()).collect();
        match (op.operator.as_str(), n.as_slice()) {
            ("w", [w]) => width = *w,
            ("m", [x, y]) => paths.push((vec![(*x, *y)], false, false)),
            ("l", [x, y]) => {
                if let Some(p) = paths.last_mut() {
                    p.0.push((*x, *y));
                }
            }
            ("c", [.., x, y]) | ("v", [.., x, y]) | ("y", [.., x, y]) => {
                if let Some(p) = paths.last_mut() {
                    p.0.push((*x, *y));
                    p.1 = true;
                }
            }
            ("re", [x, y, w, hh]) => paths.push((vec![(*x, *y), (x + w, *y), (x + w, y + hh), (*x, y + hh)], false, true)),
            ("h", _) => {
                if let Some(p) = paths.last_mut() {
                    p.2 = true;
                }
            }
            (paint @ ("S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n"), _) => {
                let stroked = matches!(paint, "S" | "s" | "B" | "B*" | "b" | "b*");
                let closing = matches!(paint, "s" | "b" | "b*");
                for (pts, curved, closed) in paths.drain(..) {
                    if paint == "n" || pts.is_empty() {
                        continue;
                    }
                    let b = pts.iter().fold(egui::Rect::NOTHING, |r, &(x, y)| r.union(egui::Rect::from_min_max(egui::pos2(x, y), egui::pos2(x, y))));
                    let small = b.width().max(b.height()) <= 0.25 * xs.min(ys);
                    if curved && small || pts.len() == 2 && pts[0] == pts[1] {
                        // A dot (a little circle, or a line of no length with round ends).
                        let d = (b.width().max(b.height()) + if stroked { width } else { 0.0 }) * per;
                        h.dots.push((unit(b.center().x, b.center().y), d.max(0.1)));
                        continue;
                    }
                    if !stroked {
                        continue;
                    }
                    line_width.get_or_insert(width * per);
                    let mut seg: Vec<(f32, f32)> = pts.clone();
                    if closed || closing {
                        seg.push(pts[0]);
                    }
                    for w in seg.windows(2) {
                        h.lines.push([unit(w[0].0, w[0].1), unit(w[1].0, w[1].1)]);
                    }
                }
            }
            _ => {}
        }
    }
    h.line_width = line_width.unwrap_or(0.5).clamp(0.1, 4.0);
    // One tile's: each element brought into the tile (by whole tiles, by its middle),
    // and those drawn into the tiles around it too (as `hatch` writes each) once.
    let into = |p: Pos2| egui::vec2(-(p.x + 1e-3).floor(), -(p.y + 1e-3).floor());
    let near = |p: Pos2, q: Pos2| (p - q).length() < 0.002;
    let mut lines: Vec<[Pos2; 2]> = Vec::new();
    for [p, q] in h.lines.drain(..) {
        let d = into(egui::pos2((p.x + q.x) / 2.0, (p.y + q.y) / 2.0));
        let l = [p + d, q + d];
        if !lines.iter().any(|m| (near(m[0], l[0]) && near(m[1], l[1])) || (near(m[0], l[1]) && near(m[1], l[0]))) {
            lines.push(l);
        }
    }
    let mut dots: Vec<(Pos2, f32)> = Vec::new();
    for (p, size) in h.dots.drain(..) {
        let p = p + into(p);
        if !dots.iter().any(|(q, s)| near(*q, p) && (s - size).abs() < 0.01) {
            dots.push((p, size));
        }
    }
    (h.lines, h.dots) = (lines, dots);
    (!h.lines.is_empty() || !h.dots.is_empty()).then_some(h)
}

/// The end `/LE` names (`filled`: with an `/IC`), as near as Greenline has one.
fn end_from(name: &[u8], filled: bool) -> End {
    match name {
        b"OpenArrow" | b"ROpenArrow" => End::OpenArrow,
        b"Circle" | b"Square" | b"Diamond" if filled => End::Dot,
        b"Circle" | b"Square" | b"Diamond" => End::OpenDot,
        b"Butt" => End::Dash,
        b"Slash" => End::Slash,
        b"None" => End::None,
        _ => End::Arrow,
    }
}

/// The line type whose dashes are nearest `d` (view points, on then off) at
/// `a`'s width: one of Greenline's own if one is close, else one made to match.
fn line_type_like(a: &Annot, d: &[f32]) -> crate::patterns::LineType {
    let mut probe = a.clone();
    for lt in crate::patterns::builtin_line_types() {
        probe.style.line = Some(std::sync::Arc::new(lt.clone()));
        if let Some(x) = dashes(&probe) {
            if x.len() == d.len() && x.iter().zip(d).all(|(p, q)| (p - q).abs() <= 0.15 * p.max(*q) + 0.1) {
                return lt;
            }
        }
    }
    // An odd number of dashes carries on and off into the next round: twice round makes pairs.
    let twice: Vec<f32> = if d.len() % 2 == 1 { d.iter().chain(d).copied().collect() } else { d.to_vec() };
    // (A dash of no length, drawn with round caps, is a dot.)
    let comps = twice.chunks(2).flat_map(|p| [if p[0] > 0.0 { Comp::Dash(p[0]) } else { Comp::Dot }, Comp::Space(p[1])]).collect();
    crate::patterns::LineType { name: "Dashed (Revu)".into(), scale_with_width: false, lines: vec![crate::patterns::LinePattern { offset: 0.0, comps }] }
}

/// A note read back from rich text (`/RC`).
#[derive(Debug, PartialEq)]
struct Rich {
    text: String,
    /// Each character's formatting.
    fmts: Vec<Fmt>,
    /// The text's size (points) and color, when all of it has the same one set.
    size: Option<f32>,
    color: Option<crate::annot::Rgb>,
    /// Its lines' alignment, when they all have the same one set.
    align: Option<HAlign>,
}

/// Rich text (`/RC`) back to a note: paragraphs as lines, `<br/>` as a line
/// break, bold, italic and underline from styles or `<b>`, `<i>`, `<u>`, and
/// a size and color set on all of it. `None` if it isn't rich text.
fn rich_text_back(rc: &str) -> Option<Rich> {
    #[derive(Clone, Copy, Default)]
    struct Set {
        fmt: Fmt,
        size: Option<f32>,
        color: Option<crate::annot::Rgb>,
        align: Option<HAlign>,
    }
    let body = rc.find("<body")?;
    let mut text = String::new();
    let mut sets: Vec<Set> = Vec::new();
    let mut stack: Vec<(String, Set)> = Vec::new();
    let mut set = Set::default();
    // Paragraphs seen, and where the last one's text starts.
    let mut paras = 0;
    let mut para_start = 0;
    let mut i = body;
    let bytes = rc.as_bytes();
    let push = |text: &mut String, sets: &mut Vec<Set>, s: &str, f: Set| {
        for c in s.chars() {
            text.push(c);
            sets.push(f);
        }
    };
    while i < rc.len() {
        if bytes[i] == b'<' {
            let end = i + rc[i..].find('>')?;
            let tag = &rc[i + 1..end];
            i = end + 1;
            if tag.starts_with('?') || tag.starts_with('!') {
                continue;
            }
            let closing = tag.starts_with('/');
            let selfclosing = tag.ends_with('/');
            let tag = tag.trim_start_matches('/').trim_end_matches('/');
            let (name, attrs) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
            let name = name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase();
            if closing {
                if let Some(at) = stack.iter().rposition(|(n, _)| *n == name) {
                    set = stack[at].1;
                    stack.truncate(at);
                }
                if name == "body" {
                    break;
                }
                continue;
            }
            if name == "br" {
                // A paragraph holding only a line break is an empty line, not two.
                let alone = sets.len() == para_start && rc[i..].trim_start().starts_with("</p");
                if !alone {
                    push(&mut text, &mut sets, "\n", set);
                }
                continue;
            }
            if name == "p" || name == "div" {
                if paras > 0 {
                    push(&mut text, &mut sets, "\n", set);
                }
                paras += 1;
                para_start = sets.len();
            }
            if selfclosing {
                continue;
            }
            stack.push((name.clone(), set));
            match name.as_str() {
                "b" | "strong" => set.fmt.bold = true,
                "i" | "em" => set.fmt.italic = true,
                "u" => set.fmt.underline = true,
                _ => {}
            }
            if let Some(style) = attr(attrs, "style") {
                for decl in style.split(';') {
                    let Some((key, value)) = decl.split_once(':') else { continue };
                    let value = value.trim().to_ascii_lowercase();
                    match key.trim().to_ascii_lowercase().as_str() {
                        "font-weight" => set.fmt.bold = value == "bold" || value == "bolder" || value.parse::<u32>().is_ok_and(|w| w >= 600),
                        "font-style" => set.fmt.italic = value == "italic" || value == "oblique",
                        "text-decoration" => set.fmt.underline = value.contains("underline"),
                        "font-size" => set.size = points_in(&value).or(set.size),
                        // `font: italic bold 12pt Helvetica` (Revu writes one): its size, weight and style among its words.
                        "font" => {
                            let words: Vec<&str> = value.split_whitespace().collect();
                            set.size = words.iter().copied().find_map(points_in).or(set.size);
                            set.fmt.bold = words.iter().any(|w| *w == "bold" || *w == "bolder" || w.parse::<u32>().is_ok_and(|n| (600..=1000).contains(&n)));
                            set.fmt.italic = words.iter().any(|w| *w == "italic" || *w == "oblique");
                        }
                        "text-align" => {
                            set.align = match value.as_str() {
                                "center" => Some(HAlign::Center),
                                "right" | "end" => Some(HAlign::Right),
                                "left" | "start" | "justify" => Some(HAlign::Left),
                                _ => set.align,
                            }
                        }
                        "color" => set.color = css_color(&value).or(set.color),
                        _ => {}
                    }
                }
            }
        } else {
            let end = rc[i..].find('<').map_or(rc.len(), |e| i + e);
            let raw = &rc[i..end];
            i = end;
            // Only text inside the body's paragraphs (or bare in it) counts; layout whitespace between them doesn't.
            if raw.trim().is_empty() && (paras == 0 || raw.contains('\n')) {
                continue;
            }
            push(&mut text, &mut sets, &xml_unescape(&raw.replace(['\r', '\n'], " ")), set);
        }
    }
    // A size or color all of the text has (line breaks don't count).
    let ink: Vec<&Set> = text.chars().zip(&sets).filter(|(c, _)| *c != '\n').map(|(_, s)| s).collect();
    let all = |f: &dyn Fn(&Set) -> Option<u32>| ink.first().and_then(|s| f(s)).filter(|v| ink.iter().all(|s| f(s) == Some(*v)));
    let size = all(&|s| s.size.map(f32::to_bits)).map(f32::from_bits);
    let color = all(&|s| s.color.map(|c| u32::from_be_bytes([0, c[0], c[1], c[2]]))).map(|v| {
        let b = v.to_be_bytes();
        [b[1], b[2], b[3]]
    });
    let align = all(&|s| s.align.map(|a| a as u32)).map(|v| match v {
        1 => HAlign::Center,
        2 => HAlign::Right,
        _ => HAlign::Left,
    });
    Some(Rich { text, fmts: sets.iter().map(|s| s.fmt).collect(), size, color, align })
}

/// A CSS size in points (`12pt`, `16px` as 12pt).
fn points_in(v: &str) -> Option<f32> {
    let v = v.trim();
    if let Some(n) = v.strip_suffix("pt") {
        n.trim().parse().ok()
    } else if let Some(n) = v.strip_suffix("px") {
        n.trim().parse::<f32>().ok().map(|x| x * 0.75)
    } else {
        None
    }
}

/// A CSS color: `#rrggbb`, `#rgb` or `rgb(r, g, b)`.
fn css_color(v: &str) -> Option<crate::annot::Rgb> {
    let v = v.trim();
    if let Some(h) = v.strip_prefix('#').filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())) {
        let n = |s: &str| u8::from_str_radix(s, 16).ok();
        return match h.len() {
            6 => Some([n(&h[0..2])?, n(&h[2..4])?, n(&h[4..6])?]),
            3 => Some([n(&h[0..1])? * 17, n(&h[1..2])? * 17, n(&h[2..3])? * 17]),
            _ => None,
        };
    }
    let inner = v.strip_prefix("rgb(")?.strip_suffix(')')?;
    let c: Vec<u8> = inner.split(',').map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    (c.len() == 3).then(|| [c[0], c[1], c[2]])
}

/// A page's list of annotations, in object `id`: the page's own `/Annots`
/// when `in_page`, else the list itself.
fn annots_in(doc: &mut lopdf::Document, id: ObjectId, in_page: bool) -> lopdf::Result<&mut Vec<Object>> {
    let o = doc.get_object_mut(id)?;
    if in_page { o.as_dict_mut()?.get_mut(b"Annots")?.as_array_mut() } else { o.as_array_mut() }
}

/// Whether `end` is filled (with the line's color, `/IC`): a closed head or a dot.
fn filled(end: End) -> bool {
    matches!(end, End::Arrow | End::Dot)
}

/// How Revu draws `end` at a line's tip.
fn ending(end: End) -> &'static str {
    match end {
        End::Arrow => "ClosedArrow",
        End::OpenArrow => "OpenArrow",
        End::Dot | End::OpenDot => "Circle",
        End::Dash => "Butt",
        End::Slash => "Slash",
        End::None => "None",
    }
}

/// A border `width` (PDF points) wide, dashed as `a`'s line type is, at `k` PDF points per view point.
fn border_style(a: &Annot, width: f32, k: f32) -> Dictionary {
    let mut bs = Dictionary::new();
    bs.set("Type", name("Border"));
    bs.set("W", real(width));
    match dashes(a) {
        Some(d) if width > 0.0 => {
            bs.set("S", name("D"));
            bs.set("D", d.into_iter().map(|x| real(x * k)).collect::<Vec<_>>());
        }
        _ => bs.set("S", name("S")),
    }
    bs
}

#[cfg(test)]
pub fn tests_dashes(a: &Annot) -> Option<Vec<f32>> {
    dashes(a)
}

/// The dash array (view points, on then off) closest to `a`'s line type: its
/// dashes and dots on, its spaces and symbols off. `None`: solid (no line
/// type, or one with nothing but symbols).
fn dashes(a: &Annot) -> Option<Vec<f32>> {
    let lt = a.style.line.as_deref().filter(|_| a.takes_line_type())?;
    let unit = if lt.scale_with_width { a.width } else { 1.0 };
    // The line along the path itself, if the type has one.
    let line = lt.lines.iter().find(|l| l.offset.abs() < 1e-3).or(lt.lines.first())?;
    let mut runs: Vec<(bool, f32)> = Vec::new();
    for c in &line.comps {
        let (on, len) = match c {
            Comp::Dash(l) => (true, *l),
            // A dot: a dash as long as the line is wide.
            Comp::Dot => (true, a.width / unit.max(1e-3)),
            Comp::Space(l) => (false, *l),
            Comp::Symbol { left, right, stretch, .. } => (false, (left + right) * stretch),
        };
        match runs.last_mut() {
            Some((o, l)) if *o == on => *l += len,
            _ => runs.push((on, len)),
        }
    }
    // Starting on, and ending off: a space first goes to the end, and an
    // ending dash joins the first.
    if runs.first().is_some_and(|r| !r.0) {
        runs.rotate_left(1);
    }
    if runs.len() > 2 && runs.last().is_some_and(|r| r.0) {
        let (_, l) = runs.pop().unwrap();
        runs[0].1 += l;
    }
    if !runs.iter().any(|r| r.0) || !runs.iter().any(|r| !r.0) || runs.iter().all(|r| r.1 <= 0.0) {
        return None;
    }
    Some(runs.into_iter().map(|(_, l)| l.max(0.0) * unit).collect())
}

/// `/RD`: how far `inner` sits inside `outer` (both [left, bottom, right,
/// top]), in that order as Revu reads it, or in format 0 as [left, top,
/// right, bottom] (which Revu takes upside down: a callout's box drawn at
/// the other end of its rectangle).
fn insets(outer: [f32; 4], inner: [f32; 4], format: u32) -> Vec<Object> {
    let (left, bottom, right, top) = (inner[0] - outer[0], inner[1] - outer[1], outer[2] - inner[2], outer[3] - inner[3]);
    let v = if format >= 1 { [left, bottom, right, top] } else { [left, top, right, bottom] };
    v.into_iter().map(|x| real(x.max(0.0))).collect()
}

/// A note as XHTML rich text (`/RC`), set as Greenline sets it: its lines as
/// paragraphs, its runs of bold, italic and underlined text as spans.
fn rich_text(text: &str, style: &Style, size: f32, c: crate::annot::Rgb) -> String {
    let align = match style.align {
        HAlign::Left => "left",
        HAlign::Center => "center",
        HAlign::Right => "right",
    };
    let mut out = format!(
        "<?xml version=\"1.0\"?><body xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:xfa=\"http://www.xfa.org/schema/xfa-data/1.0/\" xfa:spec=\"2.0.2\" \
         style=\"font-size:{}pt;text-align:{align};color:{};font-weight:normal;font-style:normal;font-family:Helvetica;font-stretch:normal\">",
        num(size),
        hex(c)
    );
    let chars: Vec<char> = text.chars().collect();
    let fmts = style.fmts(chars.len());
    for line in split_lines(&chars) {
        out.push_str("<p dir=\"ltr\">");
        if line.is_empty() {
            out.push_str("<br/>");
        }
        let mut k = line.start;
        while k < line.end {
            let f = fmts[k];
            let e = (k..line.end).find(|&j| fmts[j] != f).unwrap_or(line.end);
            let run: String = chars[k..e].iter().collect();
            if f == Fmt::default() {
                out.push_str(&xml_escape(&run));
            } else {
                out.push_str(&format!("<span style=\"{}\">{}</span>", span_style(f), xml_escape(&run)));
            }
            k = e;
        }
        out.push_str("</p>");
    }
    out.push_str("</body>");
    out
}

/// The ranges of `chars` between line breaks.
fn split_lines(chars: &[char]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, &c) in chars.iter().enumerate() {
        if c == '\n' {
            out.push(start..i);
            start = i + 1;
        }
    }
    out.push(start..chars.len());
    out
}

fn span_style(f: Fmt) -> String {
    let mut s = Vec::new();
    if f.bold {
        s.push("font-weight:bold");
    }
    if f.italic {
        s.push("font-style:italic");
    }
    if f.underline {
        s.push("text-decoration:underline");
    }
    s.join(";")
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// The value of attribute `name` in a tag's `attrs`.
fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attrs;
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let end = after[1..].find(quote)? + 1;
        if key.rsplit(':').next() == Some(name) {
            return Some(&after[1..end]);
        }
        rest = &after[end + 1..];
    }
    None
}

fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..semi];
        let c = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            _ => entity.strip_prefix("#x").or(entity.strip_prefix("#X")).map_or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()), |h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32),
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// An array of numbers, as `f32`s.
fn floats(o: &Object) -> Option<Vec<f32>> {
    o.as_array().ok()?.iter().map(|x| x.as_float().ok()).collect()
}

/// The numbers in array `key` of `d`.
fn nums(d: &Dictionary, key: &str) -> Option<Vec<f32>> {
    floats(d.get(key.as_bytes()).ok()?)
}

/// Whether two arrays of numbers differ (one missing, a length, or a number by more than `tol`).
fn differs(a: Option<Vec<f32>>, b: Option<Vec<f32>>, tol: f32) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.len() != b.len() || a.iter().zip(&b).any(|(x, y)| (x - y).abs() > tol),
        (None, None) => false,
        _ => true,
    }
}

/// An RGB color in array `key` of `d` (a gray, or CMYK, taken as near as RGB has it).
fn rgb(d: &Dictionary, key: &str) -> Option<crate::annot::Rgb> {
    let v = nums(d, key)?;
    let c = match v.as_slice() {
        [g] => [*g; 3],
        [r, g, b] => [*r, *g, *b],
        [c, m, y, k] => [(1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)],
        _ => return None,
    };
    Some(c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8))
}

/// A PDF number, to a thousandth of a point (no float noise in the file).
fn real(x: f32) -> Object {
    Object::Real((x as f64 * 1000.0).round() / 1000.0)
}

fn name(n: &str) -> Object {
    Object::Name(n.as_bytes().to_vec())
}

/// A PDF text string: as it is if ASCII, else UTF-16BE with its byte order mark.
fn string(s: &str) -> Object {
    let bytes = if s.is_ascii() { s.as_bytes().to_vec() } else { [0xFE, 0xFF].into_iter().chain(s.encode_utf16().flat_map(u16::to_be_bytes)).collect() };
    Object::String(bytes, StringFormat::Literal)
}

fn unit(c: crate::annot::Rgb) -> (f32, f32, f32) {
    (c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0)
}

fn color(c: crate::annot::Rgb) -> Vec<Object> {
    let (r, g, b) = unit(c);
    vec![real(r), real(g), real(b)]
}

fn hex(c: crate::annot::Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

fn points(pts: &[Pos2]) -> Vec<Object> {
    pts.iter().flat_map(|p| [real(p.x), real(p.y)]).collect()
}

/// A number for a content or style string: short, with no exponent.
fn num(x: f32) -> String {
    let s = format!("{:.3}", x);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An export written before replies were carries a thread they don't have:
    /// it stays, with replies added there after it.
    #[test]
    fn a_thread_not_written_there_is_kept() {
        let mine = crate::annot::Reply::new("Matt", 10, "Mine", &[]);
        let mut d = Dictionary::new();
        d.set("T", Object::string_literal("Derrick"));
        d.set("Contents", Object::string_literal("Theirs"));
        d.set("CreationDate", Object::string_literal("D:20270101120000Z"));
        let back = thread_back(std::slice::from_ref(&mine), &[&d], "greenline:t:0", true);
        assert_eq!(back.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["Mine", "Theirs"]);
        assert_eq!(thread_back(std::slice::from_ref(&mine), &[&d], "greenline:t:0", false).len(), 1, "written there: taken back");
    }
    use crate::patterns::{builtin_line_types, LinePattern, LineType};
    use egui::{pos2, Rect};
    use std::sync::Arc;

    fn annot(kind: Kind) -> Annot {
        Annot { id: 1, page: 0, color: [0, 88, 220], width: 2.0, kind, wrap_w: None, group: None, info: Default::default(), style: Style::default() }
    }

    /// Who made a markup and when, its subject and comment: written as Revu reads
    /// them, and taken back as changed there (an export's own `/T` for a markup with
    /// no author isn't).
    #[test]
    fn properties_go_out_and_come_back() {
        let m = ViewToUser::from_parts([0.0, 792.0, 1.0, 0.0, 0.0, -1.0]);
        let on = On { m: &m, rotate: 0, scales: &[], format: FORMAT };
        let mut a = annot(Kind::Rect { rect: egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(50.0, 40.0)) });
        let text = |d: &Dictionary, k: &str| d.get(k.as_bytes()).ok().and_then(text_of);
        // None given: its kind's subject and label, no author or dates.
        let d = exported(&a, &on).unwrap();
        assert_eq!((text(&d, "Subj").as_deref(), text(&d, "Contents").as_deref(), d.has(b"T"), d.has(b"M")), (Some("Rectangle"), Some("Rectangle"), false, false));
        a.info.author = "Sean".into();
        a.info.created = Some(1_798_000_000);
        a.info.modified = Some(1_798_003_600);
        a.info.subject = "Flashing".into();
        a.info.comment = "Lap the membrane 6\" min.".into();
        let was = exported(&a, &on).unwrap();
        assert_eq!(text(&was, "T").as_deref(), Some("Sean"));
        assert_eq!(text(&was, "Subj").as_deref(), Some("Flashing"));
        assert_eq!(text(&was, "Contents").as_deref(), Some("Lap the membrane 6\" min."));
        assert_eq!(text(&was, "CreationDate").and_then(|t| parse_pdf_date(&t)), Some(1_798_000_000));
        assert_eq!(text(&was, "M").and_then(|t| parse_pdf_date(&t)), Some(1_798_003_600));
        // Unchanged there: unchanged here.
        let mut b = a.clone();
        revise(&mut b, &was, &was, &m, egui::Vec2::ZERO, FORMAT);
        assert_eq!(b.info, a.info);
        // Changed in Revu: author, date, subject back to its kind's, comment.
        let mut now = was.clone();
        now.set("T", string("Derrick"));
        now.set("M", string("D:20261229093000-05'00'"));
        now.set("Subj", string("Rectangle"));
        now.set("Contents", string("Lap 8\" min."));
        let mut b = a.clone();
        revise(&mut b, &was, &now, &m, egui::Vec2::ZERO, FORMAT);
        assert_eq!((b.info.author.as_str(), b.info.subject.as_str(), b.info.comment.as_str()), ("Derrick", "", "Lap 8\" min."));
        assert_eq!(b.info.modified, parse_pdf_date("D:20261229143000Z"));
        assert_eq!(b.info.created, a.info.created);
        // A markup with no author: the exporter's name in the file isn't taken for one.
        let mut c = annot(Kind::Rect { rect: egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(50.0, 40.0)) });
        let was = exported(&c, &on).unwrap();
        let mut now = was.clone();
        now.set("T", string("Exporter"));
        revise(&mut c, &was, &now, &m, egui::Vec2::ZERO, FORMAT);
        assert!(c.info.author.is_empty());
        // A measurement's `/Contents` is its value: rewritten there, it's no comment.
        let mut d = annot(Kind::Measure { pts: vec![egui::pos2(10.0, 10.0), egui::pos2(110.0, 10.0)], area: false, name: String::new(), value: "8'-4\"".into(), typed: None, size: 10.0 });
        let was = exported(&d, &on).unwrap();
        let mut now = was.clone();
        now.set("Contents", string("8'-0\""));
        revise(&mut d, &was, &now, &m, egui::Vec2::ZERO, FORMAT);
        assert!(d.info.comment.is_empty());
        // Dates as other apps write them.
        assert_eq!(parse_pdf_date("D:2026"), parse_pdf_date("D:20260101000000Z"));
        assert_eq!(parse_pdf_date("D:20261229143000+01'00'"), parse_pdf_date("D:20261229133000Z"));
        assert_eq!(parse_pdf_date("garbage"), None);
        assert_eq!(parse_pdf_date(&pdf_date(1_798_000_000)), Some(1_798_000_000));
    }

    /// A callout copied on its page: each copy's leader is found by its
    /// `/IRT`, whatever order the page's annotations were saved in.
    #[test]
    fn parts_find_their_callout() {
        use lopdf::{dictionary, Document};
        let mut doc = Document::with_version("1.7");
        let pages = doc.new_object_id();
        let page = doc.new_object_id();
        let named = |nm: &str, x: f32| dictionary! { "Type" => "Annot", "Subtype" => "FreeText", "NM" => Object::string_literal(nm), "Rect" => vec![x.into(), 0.into(), (x + 10.0).into(), 10.into()] };
        let first = doc.add_object(named("g:t:0", 0.0));
        let copy = doc.add_object(named("g:t:0", 100.0));
        let mut part = |x: f32, to| {
            let mut d = named("g:t:0.1", x);
            d.set("IRT", Object::Reference(to));
            doc.add_object(d)
        };
        // The copy's leader first.
        let (for_copy, for_first) = (part(100.0, copy), part(0.0, first));
        let annots: Vec<Object> = [first, copy, for_copy, for_first].into_iter().map(Object::Reference).collect();
        doc.objects.insert(page, Object::Dictionary(dictionary! { "Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()], "Annots" => annots }));
        doc.objects.insert(pages, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let w = Written::read(&bytes, "g:t:").unwrap();
        let x = |d: Option<&Dictionary>| nums(d.unwrap(), "Rect").unwrap()[0];
        assert_eq!(x(w.part(0, "g:t:0", 0, "g:t:0.1")), 0.0);
        assert_eq!(x(w.part(0, "g:t:0", 1, "g:t:0.1")), 100.0);
    }

    fn with_line(lt: LineType) -> Annot {
        let mut a = annot(Kind::Rect { rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(50.0, 50.0)) });
        a.style.line = Some(Arc::new(lt));
        a
    }

    #[test]
    fn line_types_become_dash_arrays() {
        let [dashed, dotted, dash_dot]: [LineType; 3] = builtin_line_types().try_into().unwrap();
        assert_eq!(dashes(&with_line(dashed)), Some(vec![12.0, 7.0]));
        assert_eq!(dashes(&with_line(dotted)), Some(vec![2.0, 5.0]), "a dot is as long as the line is wide");
        assert_eq!(dashes(&with_line(dash_dot)), Some(vec![16.0, 5.0, 2.0, 5.0]));
        assert_eq!(dashes(&annot(Kind::Rect { rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(5.0, 5.0)) })), None, "solid");
        let lt = |comps| LineType { name: "t".into(), scale_with_width: false, lines: vec![LinePattern { offset: 0.0, comps }] };
        // A space first goes to the end; a dash last joins the first.
        assert_eq!(dashes(&with_line(lt(vec![Comp::Space(2.0), Comp::Dash(5.0), Comp::Space(1.0), Comp::Dash(3.0)]))), Some(vec![5.0, 1.0, 3.0, 2.0]));
        assert_eq!(dashes(&with_line(lt(vec![Comp::Dash(5.0), Comp::Space(1.0), Comp::Dash(3.0)]))), Some(vec![8.0, 1.0]));
        // Symbols leave gaps; symbols alone draw solid.
        let symbol = Comp::Symbol { left: 2.0, right: 2.0, stretch: 1.0, fill: false, paths: vec![] };
        assert_eq!(dashes(&with_line(lt(vec![Comp::Dash(10.0), symbol.clone()]))), Some(vec![10.0, 4.0]));
        assert_eq!(dashes(&with_line(lt(vec![symbol]))), None);
    }

    #[test]
    fn callouts_with_extra_leaders_came_in_parts() {
        let one = annot(Kind::Callout { anchor: pos2(300.0, 300.0), pos: pos2(10.0, 10.0), box_w: 100.0, text: "A".into(), size: 10.0, leaders: vec![] });
        assert_eq!(parts(&one, 0).len(), 1);
        let mut three = one.clone();
        three.style.end = End::Dot;
        if let Kind::Callout { leaders, .. } = &mut three.kind {
            *leaders = vec![pos2(250.0, 350.0), pos2(200.0, 380.0)];
        }
        assert_eq!(parts(&three, FORMAT).len(), 1, "one callout, its leaders in /CLEx");
        let p = parts(&three, 0);
        let (_, knee) = three.leader_path().unwrap();
        assert!(matches!(&p[0].kind, Kind::Callout { leaders, .. } if leaders.is_empty()));
        assert!(matches!(p[1].kind, Kind::Arrow { a, b } if a == knee && b == pos2(250.0, 350.0)));
        assert!(matches!(p[2].kind, Kind::Arrow { b, .. } if b == pos2(200.0, 380.0)));
        assert!(p[1..].iter().all(|a| a.style.end == End::Dot && a.color == three.color && a.width == three.width));
        // Together they draw what the callout does.
        let count = |v: &[Annot]| v.iter().map(|a| a.prims().len()).sum::<usize>();
        assert_eq!(count(&p), three.prims().len());
    }

    /// A 17 x 11 sheet, as the Revu testers' sample's first.
    fn sheet() -> ViewToUser {
        ViewToUser::from_parts([0.0, 792.0, 1.0, 0.0, 0.0, -1.0])
    }

    fn dict(pairs: &[(&str, Object)]) -> Dictionary {
        pairs.iter().map(|(k, v)| (k.as_bytes().to_vec(), v.clone())).collect()
    }

    fn reals(v: &[f32]) -> Object {
        Object::Array(v.iter().map(|&x| real(x)).collect())
    }

    /// Item 6 of the testers' sample, from 2.3.0-rc.1: Revu read its `/RD`
    /// upside down (the box's handles below it), and once the tip was moved
    /// there wrote it its own way. Both come back where Revu shows the box.
    #[test]
    fn rc1_callouts_read_as_revu_shows_them() {
        let m = sheet();
        let on = On { m: &m, rotate: 0, scales: &[], format: 0 };
        let mut a = annot(Kind::Callout { anchor: pos2(360.0, 410.0), pos: pos2(390.0, 290.0), box_w: 170.0, text: "Remove and replace damaged panel".into(), size: 11.0, leaders: vec![] });
        (a.color, a.width, a.style.end, a.style.align) = ([228, 0, 0], 1.5, End::Dot, HAlign::Right);
        let was = exported(&a, &on).unwrap();
        // Left alone (its box written wider then, by an earlier note padding): as it was.
        let mut wider = was.clone();
        let (r, rd) = (nums(&was, "Rect").unwrap(), nums(&was, "RD").unwrap());
        wider.set("Rect", reals(&[r[0] - 2.0, r[1] - 2.0, r[2] + 2.0, r[3] + 2.0]));
        wider.set("RD", reals(&rd));
        let mut b = a.clone();
        revise(&mut b, &was, &wider, &m, egui::Vec2::ZERO, 0);
        let Kind::Callout { pos, .. } = b.kind else { unreachable!() };
        assert!((pos - pos2(388.0, 288.0)).length() < 0.01, "{pos:?}");
        // As Revu 21 saved it once its tip was moved.
        let mut now = was.clone();
        for (k, v) in [("Rect", reals(&[331.5934, 367.5233, 568.3317, 473.4206])), ("RD", reals(&[61.48834, 63.99728, 5.25, 5.249992])), ("CL", reals(&[342.0934, 378.0233, 375.3317, 449.8456, 393.0817, 449.8456]))] {
            now.set(k, v);
        }
        let mut b = a.clone();
        revise(&mut b, &was, &now, &m, egui::Vec2::ZERO, 0);
        let Kind::Callout { pos, anchor, .. } = b.kind else { unreachable!() };
        assert!((pos - pos2(393.08, 323.83)).length() < 0.01 && (anchor - pos2(342.09, 413.98)).length() < 0.01, "{pos:?} {anchor:?}");
    }

    /// 2.3.0-rc.1's annotations as it placed them: a callout whose box's
    /// insets read alike both ways stays put, and a line's rectangle is as
    /// big as rc.1 made it (its arrowheads were smaller), so one moved by
    /// its rectangle alone goes along.
    #[test]
    fn rc1_annotations_stay_as_written() {
        let m = sheet();
        let on = On { m: &m, rotate: 0, scales: &[], format: 0 };
        let mut a = annot(Kind::Callout { anchor: pos2(300.0, 110.0), pos: pos2(100.0, 100.0), box_w: 100.0, text: "Lap".into(), size: 10.0, leaders: vec![] });
        a.width = 1.0;
        let was = exported(&a, &on).unwrap();
        let mut b = a.clone();
        revise(&mut b, &was, &was, &m, egui::Vec2::ZERO, 0);
        assert!(matches!(b.kind, Kind::Callout { pos, .. } if (pos - pos2(100.0, 100.0)).length() < 0.01), "{:?}", b.kind);

        // Moved 40 down by its rectangle alone (its leader left as it was): all of it goes along.
        let mut a = annot(Kind::Callout { anchor: pos2(300.0, 140.0), pos: pos2(100.0, 100.0), box_w: 100.0, text: "Lap\nand seal".into(), size: 10.0, leaders: vec![] });
        a.style.box_h = Some(60.0);
        let was = exported(&a, &on).unwrap();
        let mut now = was.clone();
        let r = nums(&was, "Rect").unwrap();
        now.set("Rect", reals(&[r[0], r[1] - 40.0, r[2], r[3] - 40.0]));
        let mut b = a.clone();
        revise(&mut b, &was, &now, &m, egui::vec2(0.0, 40.0), 0);
        assert!(matches!(b.kind, Kind::Callout { pos, anchor, .. } if (pos - pos2(100.0, 140.0)).length() < 0.01 && (anchor - pos2(300.0, 180.0)).length() < 0.01), "{:?}", b.kind);

        let line = annot(Kind::Line { a: pos2(100.0, 100.0), b: pos2(200.0, 100.0) });
        let r = nums(&exported(&line, &on).unwrap(), "Rect").unwrap();
        assert_eq!((r[2] - r[0], r[3] - r[1]), (138.0, 38.0));
        let mut now = exported(&line, &on).unwrap();
        now.set("Rect", reals(&[r[0] + 20.0, r[1], r[2] + 20.0, r[3]]));
        let mut b = line.clone();
        revise(&mut b, &exported(&line, &on).unwrap(), &now, &m, egui::vec2(20.0, 0.0), 0);
        assert!(matches!(b.kind, Kind::Line { a, .. } if (a - pos2(120.0, 100.0)).length() < 0.01), "{:?}", b.kind);
    }

    /// A callout's `/RD` reads the same in Revu's order and the standard's:
    /// its rectangle reaches as far below its box as above it, on a turned
    /// page too. Read back untouched it stays; moved by its rectangle alone,
    /// it goes along.
    #[test]
    fn callout_insets_read_alike_both_ways() {
        // Upright, and turned (view across is up the page).
        for m in [sheet(), ViewToUser::from_parts([0.0, 0.0, 0.0, 1.0, 1.0, 0.0])] {
            let on = On { m: &m, rotate: 0, scales: &[], format: FORMAT };
            let a = annot(Kind::Callout { anchor: pos2(400.0, 300.0), pos: pos2(100.0, 100.0), box_w: 120.0, text: "Lap".into(), size: 10.0, leaders: vec![] });
            let was = exported(&a, &on).unwrap();
            let rd = nums(&was, "RD").unwrap();
            assert!((rd[1] - rd[3]).abs() < 0.01 && rd.iter().all(|x| *x >= 0.0), "{rd:?}");
            // The box both orders give is the box drawn.
            let at = nums(&was, "Rect").unwrap();
            let boxed = m.rect(a.text_box().unwrap());
            assert!(inner_rect(&was, &at, true).iter().zip(&boxed).all(|(p, q)| (p - q).abs() < 0.01));
            assert!(inner_rect(&was, &at, false).iter().zip(&boxed).all(|(p, q)| (p - q).abs() < 0.01));
            let mut b = a.clone();
            revise(&mut b, &was, &was, &m, egui::Vec2::ZERO, FORMAT);
            assert_eq!(format!("{:?}", b.kind), format!("{:?}", a.kind));
            let mut now = was.clone();
            let d = m.map(pos2(30.0, 20.0)) - m.map(pos2(0.0, 0.0));
            let (dx, dy) = (d.x, d.y);
            now.set("Rect", reals(&[at[0] + dx, at[1] + dy, at[2] + dx, at[3] + dy]));
            let mut b = a.clone();
            revise(&mut b, &was, &now, &m, egui::vec2(30.0, 20.0), FORMAT);
            assert!(matches!(b.kind, Kind::Callout { pos, anchor, .. } if (pos - pos2(130.0, 120.0)).length() < 0.01 && (anchor - pos2(430.0, 320.0)).length() < 0.01), "{:?}", b.kind);
        }
    }

    /// A callout whose box covers its own tip still shows its other leaders:
    /// the first of them is its `/CL`, and comes back as that leader.
    #[test]
    fn a_covered_tip_leaves_the_other_leaders() {
        let m = sheet();
        let on = On { m: &m, rotate: 0, scales: &[], format: FORMAT };
        let a = annot(Kind::Callout { anchor: pos2(120.0, 110.0), pos: pos2(100.0, 100.0), box_w: 100.0, text: "Lap".into(), size: 10.0, leaders: vec![pos2(300.0, 200.0), pos2(320.0, 260.0)] });
        let was = exported(&a, &on).unwrap();
        assert_eq!(nums(&was, "CL").unwrap()[..2], [300.0, 592.0]);
        assert_eq!(nums(&was, "CLEx").unwrap(), [320.0, 532.0]);
        let mut now = was.clone();
        let mut cl = nums(&was, "CL").unwrap();
        cl[..2].copy_from_slice(&[310.0, 582.0]);
        now.set("CL", reals(&cl));
        let mut b = a.clone();
        revise(&mut b, &was, &now, &m, egui::Vec2::ZERO, FORMAT);
        let Kind::Callout { anchor, leaders, .. } = &b.kind else { unreachable!() };
        assert_eq!((*anchor, leaders.as_slice()), (pos2(120.0, 110.0), [pos2(310.0, 210.0), pos2(320.0, 260.0)].as_slice()));
        // Its box moved off the old tip there: the tip stays under it.
        let mut moved = was.clone();
        let (r, rd) = (nums(&was, "Rect").unwrap(), nums(&was, "RD").unwrap());
        moved.set("Rect", reals(&[r[0] - 120.0, r[1], r[2], r[3]]));
        moved.set("RD", reals(&[rd[0], rd[1], rd[2] + 120.0, rd[3]]));
        let mut b = a.clone();
        revise(&mut b, &was, &moved, &m, egui::Vec2::ZERO, FORMAT);
        let Kind::Callout { anchor, .. } = &b.kind else { unreachable!() };
        assert!(b.text_box().unwrap().contains(*anchor) && b.prims().len() == a.prims().len(), "{:?}", b.kind);
        // Its leaders taken away there: none come back.
        let mut bare = was.clone();
        bare.remove(b"CL");
        bare.remove(b"CLEx");
        let mut b = a.clone();
        revise(&mut b, &was, &bare, &m, egui::Vec2::ZERO, FORMAT);
        assert!(matches!(&b.kind, Kind::Callout { leaders, .. } if leaders.is_empty()), "{:?}", b.kind);
    }

    /// What Revu 21 keeps that 2.3.0-rc.1 didn't write: a fill's opacity, a
    /// hatch, text set lower in its box, a callout's other leaders, and a
    /// highlight it can move. Written, then edited as Revu writes them.
    #[test]
    fn revu_keys_go_both_ways() {
        let m = sheet();
        let on = On { m: &m, rotate: 0, scales: &[], format: FORMAT };
        let r = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), egui::vec2(w, h));
        let edit = |a: &Annot, e: &dyn Fn(&mut Dictionary)| {
            let was = exported(a, &on).unwrap();
            let mut now = was.clone();
            e(&mut now);
            let mut b = a.clone();
            let more = revise(&mut b, &was, &now, &m, egui::Vec2::ZERO, FORMAT);
            assert!(more.is_empty());
            (was, b)
        };

        // A see-through fill, text in the middle of its box.
        let mut note = annot(Kind::Text { pos: pos2(910.0, 365.0), box_w: 200.0, text: "See detail 4/A501".into(), size: 11.0 });
        note.style.fill = Some(crate::annot::Fill { color: [0, 88, 220], alpha: 60 });
        note.style.valign = crate::annot::VAlign::Middle;
        note.style.box_h = Some(70.0);
        let (was, b) = edit(&note, &|d| {
            d.set("FillOpacity", real(0.5));
            let ds = lopdf::decode_text_string(d.get(b"DS").unwrap()).unwrap().replace("middle", "bottom");
            d.set("DS", string(&ds));
        });
        assert_eq!(nums(&was, "C").unwrap(), [0.0, 0.345, 0.863]);
        assert!((was.get(b"FillOpacity").unwrap().as_float().unwrap() - 60.0 / 255.0).abs() < 0.001);
        assert!(lopdf::decode_text_string(was.get(b"DS").unwrap()).unwrap().contains("text-align:left; text-valign:middle;"));
        assert_eq!((b.style.fill.map(|f| (f.color, f.alpha)), b.style.valign), (Some(([0, 88, 220], 128)), crate::annot::VAlign::Bottom));
        let (_, b) = edit(&note, &|d| d.remove(b"FillOpacity").map(|_| ()).unwrap());
        assert_eq!(b.style.fill.map(|f| f.alpha), Some(255), "opaque now");

        // A callout with three leaders: one annotation, the others' tips in /CLEx; one moved there.
        let callout = annot(Kind::Callout { anchor: pos2(970.0, 210.0), pos: pos2(910.0, 70.0), box_w: 150.0, text: "Typ. all anchors".into(), size: 12.0, leaders: vec![pos2(1070.0, 220.0), pos2(1150.0, 190.0)] });
        let (was, b) = edit(&callout, &|d| d.set("CLEx", reals(&[1070.0, 572.0, 1100.0, 500.0])));
        assert_eq!(nums(&was, "CLEx").unwrap(), [1070.0, 572.0, 1150.0, 602.0]);
        let Kind::Callout { leaders, .. } = &b.kind else { unreachable!() };
        assert_eq!(leaders, &[pos2(1070.0, 220.0), pos2(1100.0, 292.0)]);
        // An extra leader taken round to the other side, its rectangle as big as before but elsewhere
        // (its center 20 left, as `carry` passes on): the box stays.
        let was = exported(&callout, &on).unwrap();
        let mut now = was.clone();
        let (at, rd) = (nums(&was, "Rect").unwrap(), nums(&was, "RD").unwrap());
        now.set("Rect", reals(&[at[0] - 20.0, at[1], at[2] - 20.0, at[3]]));
        now.set("RD", reals(&[rd[0] + 20.0, rd[1], rd[2] - 20.0, rd[3]]));
        now.set("CLEx", reals(&[1070.0, 572.0, 890.0, 602.0]));
        let mut b = callout.clone();
        revise(&mut b, &was, &now, &m, egui::vec2(-20.0, 0.0), FORMAT);
        assert!(matches!(&b.kind, Kind::Callout { pos, anchor, leaders, .. } if *pos == pos2(910.0, 70.0) && *anchor == pos2(970.0, 210.0) && leaders[1] == pos2(890.0, 190.0)), "{:?}", b.kind);
        // Revu's own way for a leader bent on its own: whole leaders, the first `/CL`.
        let (_, b) = edit(&callout, &|d| {
            d.remove(b"CLEx");
            d.set("BsiCLAux", vec![reals(&[970.0, 582.0, 900.0, 600.0, 910.0, 600.0]), reals(&[1000.0, 500.0, 900.0, 600.0, 910.0, 600.0])]);
        });
        let Kind::Callout { leaders, .. } = &b.kind else { unreachable!() };
        assert_eq!(leaders, &[pos2(1000.0, 292.0)]);

        // A highlight: a see-through square, moved and recolored there.
        let mut hl = annot(Kind::Highlight { rect: r(480.0, 530.0, 110.0, 30.0) });
        hl.color = [255, 214, 0];
        let (was, b) = edit(&hl, &|d| {
            let rect = nums(d, "Rect").unwrap();
            d.set("Rect", reals(&[rect[0] + 10.0, rect[1] - 20.0, rect[2] + 10.0, rect[3]]));
            d.set("IC", reals(&[0.0, 1.0, 0.0]));
        });
        assert_eq!((was.get(b"Subtype").unwrap().as_name().unwrap(), lopdf::decode_text_string(was.get(b"Subj").unwrap()).unwrap().as_str()), (b"Square".as_slice(), "Highlight"));
        assert!(matches!(b.kind, Kind::Highlight { rect } if (rect.min - pos2(490.0, 530.0)).length() < 0.01 && (rect.height() - 50.0).abs() < 0.01), "{:?}", b.kind);
        assert_eq!(b.color, [0, 255, 0]);

        // A hatch: Greenline's written as a pattern, and one from Revu's library read back.
        let mut rect = annot(Kind::Rect { rect: r(40.0, 530.0, 120.0, 70.0) });
        let diagonal = crate::patterns::builtin_hatches().remove(0);
        rect.style.hatch = Some(crate::patterns::HatchFill { pattern: Arc::new(diagonal.clone()), scale: 2.0 });
        let vertical = lopdf::Stream::new(
            dict(&[("Type", name("Pattern")), ("PatternType", 1.into()), ("PaintType", 1.into()), ("TilingType", 1.into()), ("BBox", reals(&[0.0, 0.0, 18.0, 18.0])), ("XStep", 18.into()), ("YStep", 18.into()), ("Matrix", reals(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]))]),
            b"1 0 0 RG 1 w 4.5 19.00001 m 4.5 -1 l 13.5 19.00001 m 13.5 -1 l S ".to_vec(),
        );
        let (was, b) = edit(&rect, &|d| {
            d.set("Pattern", Object::Stream(vertical.clone()));
            d.set("PatternName", string("Vertical"));
        });
        assert_eq!(lopdf::decode_text_string(was.get(b"PatternName").unwrap()).unwrap(), "Diagonal");
        let ours = hatch_back(was.get(b"Pattern").unwrap().as_stream().unwrap(), "Diagonal".into(), &m).unwrap();
        assert!((ours.tile - diagonal.tile * 2.0).length() < 0.01 && ours.lines.len() == 1 && ours.line_width == diagonal.line_width, "{ours:?}");
        let [p, q] = ours.lines[0];
        assert!((p - pos2(0.0, 1.0)).length() < 0.01 && (q - pos2(1.0, 0.0)).length() < 0.01, "{p:?} {q:?}");
        // Drawn the page's way up, so Revu setting its /Matrix back to none (as it does once the markup is edited) leaves it unmirrored, on a turned page too.
        for turned in [m, ViewToUser::from_parts([0.0, 0.0, 0.0, 1.0, 1.0, 0.0]), ViewToUser::from_parts([800.0, 600.0, 0.0, -1.0, -1.0, 0.0])] {
            let written = exported(&rect, &On { m: &turned, rotate: 0, scales: &[], format: FORMAT }).unwrap();
            let mut pattern = written.get(b"Pattern").unwrap().as_stream().unwrap().clone();
            assert_eq!(nums(&pattern.dict, "Matrix").unwrap()[..4], [1.0, 0.0, 0.0, 1.0]);
            pattern.dict.set("Matrix", reals(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
            let reset = hatch_back(&pattern, "Diagonal".into(), &turned).unwrap();
            assert!((reset.tile - diagonal.tile * 2.0).length() < 0.01 && reset.line_width == diagonal.line_width, "{reset:?}");
            let [p, q] = reset.lines[0];
            assert!((p - pos2(0.0, 1.0)).length() < 0.01 && (q - pos2(1.0, 0.0)).length() < 0.01, "not mirrored: {p:?} {q:?}");
        }
        let h = b.style.hatch.unwrap();
        assert_eq!((h.pattern.name.as_str(), h.pattern.tile, h.pattern.lines.len(), h.pattern.line_width), ("Vertical", egui::vec2(18.0, 18.0), 2, 1.0));
        assert!(h.pattern.lines.iter().all(|[p, q]| (p.x - q.x).abs() < 0.001 && [0.25, 0.75].iter().any(|x| (p.x - x).abs() < 0.001)), "{:?}", h.pattern.lines);
        // A line on the tile's edge, drawn once (as another writer may): kept.
        let edge = lopdf::Stream::new(dict(&[("XStep", 18.into()), ("YStep", 18.into())]), b"1 w 0 0 m 18 0 l S".to_vec());
        let h = hatch_back(&edge, "Edge".into(), &m).unwrap();
        assert!(h.lines.len() == 1 && (h.lines[0][0].y - 0.0).abs() < 0.001, "{:?}", h.lines);
        // Drawn bigger there under the same name: taken in.
        let mut bigger = rect.clone();
        bigger.style.hatch = Some(crate::patterns::HatchFill { pattern: Arc::new(diagonal.clone()), scale: 3.0 });
        let big = exported(&bigger, &on).unwrap();
        let (_, b) = edit(&rect, &|d| d.set("Pattern", big.get(b"Pattern").unwrap().clone()));
        assert!((b.style.hatch.unwrap().pattern.tile - diagonal.tile * 3.0).length() < 0.01);
        // Taken away there (Revu does as it reshapes one it doesn't know): kept.
        let (_, b) = edit(&rect, &|d| {
            d.remove(b"Pattern");
            d.remove(b"PatternName");
        });
        assert!(b.style.hatch.is_some());
    }

    #[test]
    fn viewports_take_scales_as_greenline_does() {
        let m = ViewToUser::from_parts([0.0, 600.0, 1.0, 0.0, 0.0, -1.0]);
        let detail = Rect::from_min_max(pos2(10.0, 10.0), pos2(100.0, 100.0));
        let scales = [Scale::from_ratio(0, Some(detail), 12.0, "A"), Scale::from_ratio(0, None, 48.0, "Page"), Scale::from_ratio(0, Some(detail), 24.0, "B"), Scale::from_ratio(1, None, 96.0, "Other")];
        let on = On { m: &m, rotate: 0, scales: &scales, format: FORMAT };
        let vp = viewports(&on, 0, Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(400.0, 600.0)), crate::measure::Units::Imperial);
        let names: Vec<String> = vp.iter().map(|v| lopdf::decode_text_string(v.get(b"Name").unwrap()).unwrap()).collect();
        // A viewer takes the last that holds a point; Greenline the smallest, the first of two alike.
        assert_eq!(names, ["Greenline: Page", "Greenline: B", "Greenline: A"]);
        assert_eq!(crate::measure::scale_at(&scales, 0, pos2(50.0, 50.0)).unwrap().label, "A");
    }

    #[test]
    fn units_scales_were_set_in() {
        use crate::measure::Units;
        assert_eq!(Units::of_scale("Calibrated: 3.200 m (≈ 1:50)"), Some(Units::Metric));
        assert_eq!(Units::of_scale("Calibrated: 850 mm"), Some(Units::Metric));
        assert_eq!(Units::of_scale("Calibrated: 12'-0\" (≈ 1/4\" = 1'-0\")"), Some(Units::Imperial));
        assert_eq!(Units::of_scale("1:100"), Some(Units::Metric));
        assert_eq!(Units::of_scale("1/4\" = 1'-0\""), None);
    }

    #[test]
    fn dashes_read_back() {
        let a = annot(Kind::Line { a: pos2(0.0, 0.0), b: pos2(50.0, 0.0) });
        assert_eq!(line_type_like(&a, &[12.0, 7.0]).name, "Dashed", "Greenline's own, at its width");
        let odd = line_type_like(&a, &[3.0, 2.0, 1.0]);
        assert_eq!(line_type_like(&a, &[0.0, 3.0]).lines[0].comps, [Comp::Dot, Comp::Space(3.0)], "round dots");
        assert_eq!(odd.lines[0].comps, [Comp::Dash(3.0), Comp::Space(2.0), Comp::Dash(1.0), Comp::Space(3.0), Comp::Dash(2.0), Comp::Space(1.0)], "on and off carry on round");
    }

    #[test]
    fn rich_text_reads_back() {
        let mut style = Style::default();
        let b = Fmt { bold: true, ..Fmt::default() };
        let u = Fmt { underline: true, italic: true, ..Fmt::default() };
        let text = "Seal <all> & \"laps\"\n\nTyp. Ø";
        let n = text.chars().count();
        let mut fmts = vec![Fmt::default(); n];
        fmts[..4].fill(b);
        fmts[n - 4..].fill(u);
        style.set_fmts(&fmts);
        let rc = rich_text(text, &style, 12.0, [0, 0, 0]);
        let back = rich_text_back(&rc).unwrap();
        assert_eq!((back.text.as_str(), &back.fmts, back.size, back.color), (text, &fmts, Some(12.0), Some([0, 0, 0])), "{rc}");
        // As other apps write it.
        let other = "<?xml version=\"1.0\"?><body xmlns=\"http://www.w3.org/1999/xhtml\" style=\"font:Helvetica 12pt\">\n<p>One <b>two</b></p>\n<p style=\"font-weight:700\">Three&#160;&#x34;</p></body>";
        let Rich { text: t, fmts: f, size, color, .. } = rich_text_back(other).unwrap();
        assert_eq!(t, "One two\nThree\u{a0}4");
        assert!(!f[0].bold && f[4].bold && f[8].bold && f.last().unwrap().bold);
        assert_eq!((size, color), (Some(12.0), None), "Revu's `font:` shorthand");
        let mixed = rich_text_back("<body style=\"color:#ff0000\"><p>a <span style=\"color:rgb(0, 0, 255);font-size:9pt\">b</span></p></body>").unwrap();
        assert_eq!((mixed.size, mixed.color), (None, None), "not all of it");
        assert_eq!(rich_text_back("<body><p style=\"color:#0a0\">x</p></body>").unwrap().color, Some([0, 170, 0]));
        assert_eq!(rich_text_back("<body><p style=\"color:#é0\">x</p></body>").unwrap().color, None, "not a color");
        let shorthand = rich_text_back("<body><p style=\"font:italic bold 12pt Helvetica;text-align:right\">x</p></body>").unwrap();
        assert!(shorthand.fmts[0].bold && shorthand.fmts[0].italic && shorthand.align == Some(HAlign::Right), "{shorthand:?}");
        assert_eq!(rich_text_back("plain words"), None);
    }

    #[test]
    fn strings_and_numbers() {
        let rd = |format| insets([0.0, 0.0, 100.0, 50.0], [10.0, 5.0, 90.0, 40.0], format).iter().map(|o| o.as_float().unwrap()).collect::<Vec<_>>();
        assert_eq!(rd(FORMAT), [10.0, 5.0, 10.0, 10.0], "left, bottom, right, top, as Revu reads it");
        assert_eq!(rd(0), [10.0, 10.0, 10.0, 5.0], "left, top, right, bottom, as 2.3.0-rc.1 wrote it");
        assert_eq!([num(12.0), num(0.4196), num(-0.0001), num(1.5)], ["12", "0.42", "0", "1.5"]);
        assert_eq!(string("Seal"), Object::String(b"Seal".to_vec(), StringFormat::Literal));
        assert_eq!(string("Ø"), Object::String(vec![0xFE, 0xFF, 0x00, 0xD8], StringFormat::Literal));
        let mut style = Style::default();
        style.align = HAlign::Center;
        let rc = rich_text("a\n\nb", &style, 9.0, [255, 0, 0]);
        assert!(rc.contains("text-align:center;color:#FF0000") && rc.ends_with("<p dir=\"ltr\">a</p><p dir=\"ltr\"><br/></p><p dir=\"ltr\">b</p></body>"), "{rc}");
    }
}
