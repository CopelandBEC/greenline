//! Markups as native PDF annotations, so an editable export can be edited in
//! Bluebeam Revu (and Acrobat), not only moved: a callout's wording, a
//! line's ends.
//!
//! Each markup's look is still drawn by PDFium from its prims, as a stamp's
//! appearance (`render::emit_prims`), so every viewer shows exactly what
//! Greenline does. Once the file is saved, `finish` turns each of those stamps
//! into the native annotation `describe` says (a FreeText for a note, a Line
//! for an arrow, a Square for a rectangle or cloud, a Circle, a Highlight, a
//! PolyLine or Polygon, Ink for pen), keeping its appearance, and names it
//! for `carry`. The keys
//! describe the look faithfully (color, width, dashes, fill, font and size),
//! since Revu redraws an annotation from them once it's edited. What has no
//! key (a hatch, the symbols along a line, a translucent fill, text set in
//! the middle or at the bottom of a tall box) shows until then, and is drawn
//! plainly after.
//!
//! PDFium can't write the arrays these annotations need (`/CL`, `/L`, `/LE`,
//! `/RD`), nor name an annotation, so `finish` uses lopdf: it appends the
//! changed annotations to the file PDFium wrote, as an incremental update,
//! leaving every byte PDFium wrote as it was (encrypted again if the file is).
//!
//! Revu gives a callout one leader. A callout with more is exported in parts
//! (`parts`): the callout with its first leader, and an arrow for each of the
//! others, grouped with it (`/IRT`, `/RT /Group`) so they move together.

use crate::annot::{Annot, End, Fmt, HAlign, Kind, Style};
use crate::patterns::Comp;
use crate::render::ViewToUser;
use egui::Pos2;
use lopdf::{Dictionary, Object, ObjectId, StringFormat};
use std::path::Path;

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
}

/// The pieces `a` is exported as, each an annotation of its own: `a` itself,
/// but for a callout with extra leaders, which are arrows from its leader's
/// bend after the callout with only its first (Revu's callouts have one).
/// They're written last first, so the callout's box covers its leaders as
/// it does on the canvas.
pub fn parts(a: &Annot) -> Vec<Annot> {
    let Kind::Callout { leaders, .. } = &a.kind else { return vec![a.clone()] };
    if leaders.is_empty() {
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

/// The native annotation `a` (one of `parts`) becomes: its `/Subtype` and the
/// keys that describe it, in the PDF user space `m` maps to, on a page turned
/// `rotate` degrees, its stamp taking `at` ([left, bottom, right, top]).
/// `None`: it stays a stamp.
pub fn describe(a: &Annot, m: &ViewToUser, rotate: u16, at: [f32; 4]) -> Option<Dictionary> {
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
            d.set("DS", string(&format!("font: Helvetica {}pt; text-align:{align}; color:{}", num(s), hex(a.color))));
            d.set("RC", string(&rich_text(text, &a.style, s, a.color)));
            d.set("Q", a.style.align as i64);
            // A callout's box is white unless filled otherwise; text has none
            // unless filled. Revu keeps a fill's opacity apart from the text's,
            // in no standard key (`/CA` would fade the text too), so a
            // translucent fill is left out: drawn until edited, then clear
            // rather than opaque over the drawing.
            if let Some(f) = a.effective_fill().filter(|f| f.alpha == 255) {
                d.set("C", color(f.color));
            }
            let border = if callout { a.width * k } else { 0.0 };
            d.set("BS", border_style(a, border, k));
            d.set("RD", insets(at, m.rect(boxed)));
            if rotate % 360 != 0 {
                d.set("Rotate", rotate as i64);
            }
            if let Kind::Callout { anchor, .. } = &a.kind {
                // A callout whose anchor is in its box has no leader to show: a text box.
                if !boxed.contains(*anchor) {
                    let (start, knee) = a.leader_path()?;
                    d.set("IT", name("FreeTextCallout"));
                    d.set("CL", points(&[*anchor, knee, start].map(|p| m.map(p))));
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
            interior(&mut d, a);
            d.set("BS", border_style(a, a.width * k, k));
            // The shape inside `/Rect` by `/RD`: a border's outer edge, or a
            // cloud's rectangle (its bumps reach out past it).
            let inner = if matches!(a.kind, Kind::Cloud { .. }) {
                d.set("BE", cloudy(*rect));
                *rect
            } else {
                rect.expand(a.width / 2.0)
            };
            d.set("RD", insets(at, m.rect(inner)));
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
                interior(&mut d, a);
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
        _ => return None,
    }
    Some(d)
}

/// A closed shape's fill (`/IC`), when it's opaque: Revu keeps a fill's
/// opacity in no standard key (`/CA` fades the outline too), so a
/// translucent fill is drawn until the shape is edited, then left clear
/// rather than made opaque over the drawing.
fn interior(d: &mut Dictionary, a: &Annot) {
    if let Some(f) = a.effective_fill().filter(|f| f.alpha == 255) {
        d.set("IC", color(f.color));
    }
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
/// `/P`. The changes are appended to the file as it is (an incremental update).
pub fn finish(src: &Path, out: &Path, pages: &[(usize, Vec<Finish>)]) -> anyhow::Result<()> {
    let bytes = std::fs::read(src)?;
    // Only dictionaries are changed, and only they are written again: the
    // drawings' streams (most of a set) are left unread, but for the streams
    // other objects are kept in. (Emptied, lopdf would read them in after.)
    let lighter: lopdf::FilterFunc = |id, o| match o {
        Object::Stream(s) if !s.dict.has_type(b"ObjStm") && !s.dict.has_type(b"XRef") => None,
        _ => Some((id, o.clone())),
    };
    let options = lopdf::LoadOptions { filter: Some(lighter), ..Default::default() };
    let prev = lopdf::Document::load_mem_with_options(&bytes, options).map_err(|e| anyhow::anyhow!("couldn't read the export back: {e}"))?;
    let page_ids = prev.get_pages();
    let mut doc = lopdf::IncrementalDocument::create_from(bytes, prev);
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
                    dict.set(key.clone(), value.clone());
                }
            }
            if let Some(&group) = f.part_of.and_then(|p| ids.get(p)) {
                dict.set("IRT", Object::Reference(group));
                dict.set("RT", name("Group"));
            }
            doc.new_document.set_object(id, dict);
            *entry = Object::Reference(id);
        }
        *annots_in(&mut doc.new_document, holder_id, holder.is_none())? = entries;
    }
    let mut w = std::io::BufWriter::new(std::fs::File::create(out)?);
    doc.save_to(&mut w)?;
    std::io::Write::flush(&mut w)?;
    Ok(())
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

/// `/RD`: how far `inner` sits inside `outer` (both [left, bottom, right, top]),
/// as [left, top, right, bottom].
fn insets(outer: [f32; 4], inner: [f32; 4]) -> Vec<Object> {
    [inner[0] - outer[0], outer[3] - inner[3], outer[2] - inner[2], inner[1] - outer[1]].into_iter().map(|x| real(x.max(0.0))).collect()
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
    use crate::patterns::{builtin_line_types, LinePattern, LineType};
    use egui::{pos2, Rect};
    use std::sync::Arc;

    fn annot(kind: Kind) -> Annot {
        Annot { id: 1, page: 0, color: [0, 88, 220], width: 2.0, kind, wrap_w: None, group: None, style: Style::default() }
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
    fn callouts_with_extra_leaders_come_in_parts() {
        let one = annot(Kind::Callout { anchor: pos2(300.0, 300.0), pos: pos2(10.0, 10.0), box_w: 100.0, text: "A".into(), size: 10.0, leaders: vec![] });
        assert_eq!(parts(&one).len(), 1);
        let mut three = one.clone();
        three.style.end = End::Dot;
        if let Kind::Callout { leaders, .. } = &mut three.kind {
            *leaders = vec![pos2(250.0, 350.0), pos2(200.0, 380.0)];
        }
        let p = parts(&three);
        let (_, knee) = three.leader_path().unwrap();
        assert!(matches!(&p[0].kind, Kind::Callout { leaders, .. } if leaders.is_empty()));
        assert!(matches!(p[1].kind, Kind::Arrow { a, b } if a == knee && b == pos2(250.0, 350.0)));
        assert!(matches!(p[2].kind, Kind::Arrow { b, .. } if b == pos2(200.0, 380.0)));
        assert!(p[1..].iter().all(|a| a.style.end == End::Dot && a.color == three.color && a.width == three.width));
        // Together they draw what the callout does.
        let count = |v: &[Annot]| v.iter().map(|a| a.prims().len()).sum::<usize>();
        assert_eq!(count(&p), three.prims().len());
    }

    #[test]
    fn strings_and_numbers() {
        assert_eq!(insets([0.0, 0.0, 100.0, 50.0], [10.0, 5.0, 90.0, 40.0]).iter().map(|o| o.as_float().unwrap()).collect::<Vec<_>>(), [10.0, 10.0, 10.0, 5.0], "left, top, right, bottom");
        assert_eq!([num(12.0), num(0.4196), num(-0.0001), num(1.5)], ["12", "0.42", "0", "1.5"]);
        assert_eq!(string("Seal"), Object::String(b"Seal".to_vec(), StringFormat::Literal));
        assert_eq!(string("Ø"), Object::String(vec![0xFE, 0xFF, 0x00, 0xD8], StringFormat::Literal));
        let mut style = Style::default();
        style.align = HAlign::Center;
        let rc = rich_text("a\n\nb", &style, 9.0, [255, 0, 0]);
        assert!(rc.contains("text-align:center;color:#FF0000") && rc.ends_with("<p dir=\"ltr\">a</p><p dir=\"ltr\"><br/></p><p dir=\"ltr\">b</p></body>"), "{rc}");
    }
}
