//! Markups and scales as JSON ops: what an agent writes for `greenline-cli
//! apply` and `render --ops`. Coordinates are view points on the page as
//! displayed (origin top-left, y down, 72 per paper inch); pages count from 1.
//! A batch is checked whole: one bad op and nothing is proposed.

use crate::annot::{self, Annot, Fill, Kind, Rgb, Style, COLORS, MORE_COLORS};
use crate::measure::{self, Scale, Units};
use egui::{pos2, Pos2, Rect, Vec2};
use serde_json::{Map, Value};

/// The op reference `greenline-cli guide` prints.
pub const REFERENCE: &str = r##"Ops are a JSON array (or {"ops": [...]}) of objects, each with "op" and "page" (1-based).
Points are [x, y] and rectangles [x0, y0, x1, y1] in page points: origin at the
top-left of the page as displayed, y down, 72 points per paper inch (the same
coordinates `text`, `paths`, `snap` and `render` report).

Common fields: "color" (green, red, blue, black, orange, yellow, dark green, teal, cyan, navy,
purple, magenta, pink, dark red, brown, gray, light gray, white or "#rrggbb"; default green,
highlight yellow), "width" (line width in points, default 2),
"size" (text size in points, default 12; 10 for measurement labels),
"group" (any string: ops on one page with the same group select and move together),
"bold", "italic", "underline" (true: the whole note of a callout or text box; or a list of
words or phrases in the note, ["NOT", "air barrier"], for just those, wherever they appear),
"fill" (a color as for "color": fills a cloud, rect, ellipse, polygon, area, callout or
text box) with "opacity" (0 to 100, default 50),
"line" (a line type: dashed, dotted, dash-dot, or a name from the pattern library; for
shapes, lines, arrows, polylines and callouts),
"hatch" (a hatch: diagonal, crosshatch, horizontal, or a name from the pattern library; for
clouds, rects, ellipses, polygons and areas) with "hatch_scale" (default 1).
`greenline-cli patterns` lists the library's line types and hatches; where two libraries
share a name, write "library/name" (built-ins are "built-in/dashed").

  {"op": "cloud",     "page": 4, "rect": [x0, y0, x1, y1]}
  {"op": "rect",      "page": 4, "rect": [...]}
  {"op": "ellipse",   "page": 4, "rect": [...]}                     the ellipse in the box (a circle in a square)
  {"op": "highlight", "page": 4, "rect": [...]}
  {"op": "arrow",     "page": 4, "from": [x, y], "to": [x, y]}       arrowhead at "to"
  {"op": "line",      "page": 4, "from": [x, y], "to": [x, y]}
  {"op": "polyline",  "page": 4, "points": [[x, y], [x, y], ...]}
  {"op": "polygon",   "page": 4, "points": [[x, y], [x, y], [x, y], ...]}   closed; mustn't cross itself
  {"op": "callout",   "page": 4, "target": [x, y], "at": [x, y], "text": "...",
                      "targets": [[x, y], ...], "box_width": 200}
        leader arrow to "target" (and to each of "targets"); "at" is the note box's
        top-left; the box wraps at "box_width" (default 16 x size) and shrinks to fit
  {"op": "text",      "page": 4, "at": [x, y], "text": "...", "box_width": 200}
        callouts and text boxes also take "box_height" (a box that tall, at "box_width",
        kept that size; "fit": true sizes the text to the biggest that fits it),
        "align" (left, center, right) and "valign" (top, middle, bottom: the text in a
        box taller than it)
        callouts and arrows take "end": how the leaders or the arrow end at the tip
        (arrow, the default; open_arrow, dot, open_dot, dash, slash or none)
  {"op": "length",    "page": 4, "points": [[x, y], [x, y], ...], "name": "Sill"}
  {"op": "area",      "page": 4, "rect": [...] | "points": [[x, y], ...], "name": "W1"}
        measurements: the value (12'-6", 15.00 sf) comes from the page's scale and is
        drawn after "name"
  {"op": "dimension", "page": 4, "from": [x, y], "to": [x, y], "text": "12'-0\""}
        a dimension line whose value is written in, for drawings not to scale: drawn as
        "text" says, whatever the page's scale, and left out of takeoffs
  {"op": "erase",     "page": 4, "rect": [...] | "points": [[x, y], ...]}
        hides that part of the sheet under paper white (the PDF itself is untouched);
        markups stay over it. Takes only "group"
  {"op": "breakline", "page": 4, "from": [x, y], "to": [x, y], "side": [x, y]}
        a break line from "from" to "to" (with the Z in its middle), and the drawing on
        "side"'s side of it erased as far out as "side"; the two are grouped. Takes
        "color", "width" and "group"
  {"op": "scale",     "page": 4, "preset": "1/4\" = 1'-0\""}
  {"op": "scale",     "page": 4, "ratio": 48, "label": "1/4\" = 1'-0\""}
  {"op": "scale",     "page": 4, "calibrate": {"from": [x, y], "to": [x, y], "length": "12'-6\""}}
        a drawing scale for measurements on that page; add "region": [x0, y0, x1, y1]
        for a detail drawn at its own scale. "ratio" is real length per paper length
        (48 for 1/4" = 1'-0", 50 for 1:50). Lengths: 12'-6", 12' 6 1/2", 150", 3.2 m, 3200 mm.
"##;

/// The pattern library (built-ins, the user's own, the shared folder in prefs), read once.
pub fn library() -> &'static crate::patterns::Library {
    static LIB: std::sync::OnceLock<crate::patterns::Library> = std::sync::OnceLock::new();
    LIB.get_or_init(|| {
        let prefs = crate::sidecar::load_prefs();
        crate::patterns::Library::load(&crate::team::pattern_dirs(prefs.team_dir.as_deref(), prefs.pattern_dir.as_deref()))
    })
}

/// The pattern `want` names among (library, name, pattern) entries: by name, or
/// "library/name" where names repeat (built-ins are in "built-in").
fn pick<'a, T>(entries: impl Iterator<Item = (&'a str, &'a str, &'a T)>, want: &str, what: &str) -> Result<&'a T, String> {
    let want = want.trim();
    let all: Vec<(&str, &str, &T)> = entries.map(|(s, n, p)| (if s.is_empty() { "built-in" } else { s }, n.trim(), p)).collect();
    let by_name: Vec<_> = all.iter().filter(|(_, n, _)| n.eq_ignore_ascii_case(want)).collect();
    let found: Vec<_> = if by_name.is_empty() {
        all.iter().filter(|(s, n, _)| format!("{s}/{n}").eq_ignore_ascii_case(want)).collect()
    } else {
        by_name
    };
    match found[..] {
        [one] => Ok(one.2),
        [] => Err(format!("no {what} \"{want}\": see `greenline-cli patterns`")),
        _ => Err(format!(
            "{} {} are called \"{want}\": name one as {}",
            found.len(),
            if what == "hatch" { "hatches" } else { "line types" },
            found.iter().map(|(s, n, _)| format!("\"{s}/{n}\"")).collect::<Vec<_>>().join(" or ")
        )),
    }
}

/// What a batch of ops adds.
#[derive(Debug, Default, Clone)]
pub struct Batch {
    pub annots: Vec<Annot>,
    pub scales: Vec<Scale>,
}

/// Parses `ops` (an array, or an object with "ops") against the document's
/// page sizes (view points). Markup ids count up from `first_id`; groups from `first_group`.
pub fn parse(ops: &Value, pages: &[Vec2], first_id: u64, first_group: u64) -> Result<Batch, String> {
    let list = match ops {
        Value::Array(a) => a,
        Value::Object(o) => o.get("ops").and_then(Value::as_array).ok_or("expected a JSON array of ops, or {\"ops\": [...]}")?,
        _ => return Err("expected a JSON array of ops".into()),
    };
    if list.is_empty() {
        return Err("no ops".into());
    }
    let mut batch = Batch::default();
    let mut groups: Vec<(usize, String, u64)> = Vec::new();
    for (i, op) in list.iter().enumerate() {
        let o = op.as_object().ok_or_else(|| format!("op {}: not an object", i + 1))?;
        let name = o.get("op").and_then(Value::as_str).unwrap_or("?").to_string();
        let ctx = |e: String| format!("op {} ({name}): {e}", i + 1);
        let f = Fields { o, pages };
        let page = f.page().map_err(ctx)?;
        if name == "scale" {
            let sc = f.scale(page).map_err(ctx)?;
            if batch.scales.iter().any(|s| s.page == sc.page && s.region == sc.region) {
                let what = if sc.region.is_some() { "that region" } else { "the page" };
                return Err(ctx(format!("{what} already has a scale earlier in this batch")));
            }
            batch.scales.push(sc);
            continue;
        }
        let kind = f.kind(&name, page).map_err(ctx)?;
        // An erasure is paper white, and a break line is drawn plain.
        let plain: &[&str] = match name.as_str() {
            "erase" => &["color", "width", "fill", "opacity", "line", "hatch", "hatch_scale"],
            "breakline" => &["fill", "opacity", "line", "hatch", "hatch_scale"],
            _ => &[],
        };
        if let Some(k) = plain.iter().find(|k| o.get(**k).is_some_and(|v| !v.is_null())) {
            return Err(ctx(format!("\"{k}\" isn't for {}", if name == "erase" { "an erasure" } else { "a break line" })));
        }
        let default_color = if name == "highlight" { COLORS[5].0 } else { COLORS[0].0 };
        let color = f.color(default_color).map_err(ctx)?;
        let width = f.num_or("width", 2.0).map_err(ctx)?;
        if !(0.25..=12.0).contains(&width) {
            return Err(ctx("\"width\" must be 0.25 to 12 points".into()));
        }
        let group = match o.get("group") {
            // A break line and its erased area always move together.
            None | Some(Value::Null) if name == "breakline" => {
                let next = first_group + groups.len() as u64;
                groups.push((page, format!("\0breakline {i}"), next));
                Some(next)
            }
            None | Some(Value::Null) => None,
            Some(g) => {
                let key = g.as_str().map(str::to_string).unwrap_or_else(|| g.to_string());
                let next = first_group + groups.len() as u64;
                Some(match groups.iter().find(|(p, k, _)| *p == page && *k == key) {
                    Some((_, _, id)) => *id,
                    None => {
                        groups.push((page, key, next));
                        next
                    }
                })
            }
        };
        let mut a = Annot { id: first_id + batch.annots.len() as u64, page, color, width, kind, wrap_w: None, group, info: Default::default(), style: Default::default() };
        let is_note = matches!(a.kind, Kind::Callout { .. } | Kind::Text { .. });
        let chars: Vec<char> = a.text().chars().collect();
        let mut fmts = vec![annot::Fmt::default(); chars.len()];
        for (which, key) in ["bold", "italic", "underline"].into_iter().enumerate() {
            let words = match o.get(key) {
                None | Some(Value::Null) | Some(Value::Bool(false)) => continue,
                Some(_) if !is_note => return Err(ctx("\"bold\", \"italic\" and \"underline\" are for callouts and text boxes".into())),
                Some(Value::Bool(true)) => {
                    fmts.iter_mut().for_each(|f| f.set(which, true));
                    if chars.is_empty() {
                        a.style.set_fmts(&[annot::Fmt { bold: which == 0, italic: which == 1, underline: which == 2 }]);
                    }
                    continue;
                }
                Some(Value::Array(w)) => w,
                Some(_) => return Err(ctx(format!("\"{key}\" must be true, false or a list of words in the note"))),
            };
            // Just these words (each place they appear).
            for w in words {
                let w: Vec<char> = w.as_str().filter(|w| !w.is_empty()).ok_or(ctx(format!("\"{key}\" words must be text")))?.chars().collect();
                let at: Vec<usize> = (0..chars.len().saturating_sub(w.len() - 1)).filter(|&i| chars[i..i + w.len()] == w[..]).collect();
                if at.is_empty() {
                    return Err(ctx(format!("\"{key}\": \"{}\" isn't in the note", w.iter().collect::<String>())));
                }
                for i in at {
                    fmts[i..i + w.len()].iter_mut().for_each(|f| f.set(which, true));
                }
            }
        }
        if !chars.is_empty() {
            a.style.set_fmts(&fmts);
        }
        a.style.fill = f.fill().map_err(ctx)?;
        if a.style.fill.is_some() && !a.fillable() {
            return Err(ctx("\"fill\" is for clouds, rects, polygons, areas, callouts and text boxes".into()));
        }
        if let Some(name) = f.o.get("line").filter(|v| !v.is_null()) {
            let name = name.as_str().ok_or(ctx("\"line\" must be a line type's name".into()))?;
            if !a.takes_line_type() {
                return Err(ctx("\"line\" is for clouds, rects, lines, arrows, pens, polylines, polygons and callouts".into()));
            }
            let lib = library();
            let lt = pick(lib.line_types.iter().map(|(s, l)| (s.as_str(), l.name.as_str(), l)), name, "line type").map_err(ctx)?;
            a.style.line = Some(lt.clone());
        }
        if let Some(name) = f.o.get("hatch").filter(|v| !v.is_null()) {
            let name = name.as_str().ok_or(ctx("\"hatch\" must be a hatch's name".into()))?;
            if !a.hatchable() {
                return Err(ctx("\"hatch\" is for clouds, rects, polygons and areas".into()));
            }
            let scale = f.num_or("hatch_scale", 1.0).map_err(ctx)?;
            if !(0.1..=20.0).contains(&scale) {
                return Err(ctx("\"hatch_scale\" must be 0.1 to 20".into()));
            }
            let lib = library();
            let h = pick(lib.hatches.iter().map(|(s, h)| (s.as_str(), h.name.as_str(), h)), name, "hatch").map_err(ctx)?;
            a.style.hatch = Some(crate::patterns::HatchFill { pattern: h.clone(), scale });
        } else if f.o.contains_key("hatch_scale") {
            return Err(ctx("\"hatch_scale\" goes with \"hatch\"".into()));
        }
        // How a callout's leaders and an arrow end.
        if let Some(v) = f.o.get("end").filter(|v| !v.is_null()) {
            if !a.takes_end() {
                return Err(ctx("\"end\" is for callouts and arrows".into()));
            }
            a.style.end = serde_json::from_value(v.clone()).map_err(|_| ctx("\"end\" must be arrow, open_arrow, dot, open_dot, dash, slash or none".into()))?;
        }
        // A note's box and alignment.
        let note_keys = ["box_height", "fit", "align", "valign"];
        if !is_note {
            if let Some(k) = note_keys.iter().find(|k| f.o.contains_key(**k)) {
                return Err(ctx(format!("\"{k}\" is for callouts and text boxes")));
            }
        }
        if let Some(v) = f.o.get("align").filter(|v| !v.is_null()) {
            a.style.align = serde_json::from_value(v.clone()).map_err(|_| ctx("\"align\" must be left, center or right".into()))?;
        }
        if let Some(v) = f.o.get("valign").filter(|v| !v.is_null()) {
            a.style.valign = serde_json::from_value(v.clone()).map_err(|_| ctx("\"valign\" must be top, middle or bottom".into()))?;
        }
        if let Some(h) = f.num("box_height").map_err(ctx)? {
            let size = a.text_size().unwrap_or(12.0);
            let least = 2.0 * annot::pad(size) + annot::line_h(size);
            if h < least {
                return Err(ctx(format!("\"box_height\" must be at least {least} points (a line of text at this size)")));
            }
            a.style.box_h = Some(h);
        }
        if let Kind::Callout { box_w, .. } | Kind::Text { box_w, .. } = a.kind {
            a.wrap_w = Some(box_w);
            a.fit_box_w();
        }
        match f.o.get("fit") {
            None | Some(Value::Null) | Some(Value::Bool(false)) => {}
            Some(Value::Bool(true)) => {
                a.fit_text_to_box();
            }
            Some(_) => return Err(ctx("\"fit\" must be true or false".into())),
        }
        match name.as_str() {
            "erase" => a.style = Style { erase: true, flat: true, ..Style::default() },
            "breakline" => {
                // The erased area first, then the line over it, as the app adds them.
                let (_, hidden) = f.breakline(page).map_err(ctx)?;
                let erase = Annot { kind: Kind::Poly { pts: hidden, closed: true }, info: Default::default(), style: Style { erase: true, flat: true, ..Style::default() }, ..a.clone() };
                a.id += 1;
                a.style.breakline = true;
                batch.annots.push(erase);
            }
            _ => {}
        }
        batch.annots.push(a);
    }
    Ok(batch)
}

/// Relabels `batch`'s measurements against `existing` scales plus its own.
pub fn relabel(batch: &mut Batch, existing: &[Scale], units: Units) {
    let scales = merged_scales(existing, &batch.scales);
    measure::relabel(&mut batch.annots, &scales, units);
}

/// `existing` with `new` replacing any scale for the same page and region.
pub fn merged_scales(existing: &[Scale], new: &[Scale]) -> Vec<Scale> {
    let mut out = existing.to_vec();
    for n in new {
        out.retain(|s| !(s.page == n.page && s.region == n.region));
        out.push(n.clone());
    }
    out
}

struct Fields<'a> {
    o: &'a Map<String, Value>,
    pages: &'a [Vec2],
}

impl Fields<'_> {
    fn page(&self) -> Result<usize, String> {
        let n = self.o.get("page").and_then(Value::as_u64).ok_or("needs \"page\" (1-based)")? as usize;
        if n == 0 || n > self.pages.len() {
            return Err(format!("page {n} out of range: the document has {} pages", self.pages.len()));
        }
        Ok(n - 1)
    }

    fn num(&self, key: &str) -> Result<Option<f32>, String> {
        match self.o.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_f64().filter(|v| v.is_finite()).map(|v| Some(v as f32)).ok_or(format!("\"{key}\" must be a number")),
        }
    }

    fn num_or(&self, key: &str, default: f32) -> Result<f32, String> {
        Ok(self.num(key)?.unwrap_or(default))
    }

    fn text(&self, key: &str) -> Result<String, String> {
        let t = self.o.get(key).and_then(Value::as_str).ok_or(format!("needs \"{key}\" (text)"))?;
        if t.trim().is_empty() {
            return Err(format!("\"{key}\" is empty"));
        }
        Ok(t.trim_end().to_string())
    }

    fn opt_text(&self, key: &str) -> String {
        self.o.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
    }

    fn point_of(v: &Value, key: &str, page: Vec2) -> Result<Pos2, String> {
        let a = v.as_array().filter(|a| a.len() == 2).ok_or(format!("\"{key}\" must be [x, y]"))?;
        let (x, y) = (a[0].as_f64().filter(|v| v.is_finite()), a[1].as_f64().filter(|v| v.is_finite()));
        let (Some(x), Some(y)) = (x, y) else { return Err(format!("\"{key}\" must be [x, y] numbers")) };
        let p = pos2(x as f32, y as f32);
        // A little slack for points placed on the page edge.
        if !Rect::from_min_size(Pos2::ZERO, page).expand(1.0).contains(p) {
            return Err(format!("\"{key}\" [{x}, {y}] is off the page ({} x {} points)", page.x, page.y));
        }
        Ok(p)
    }

    fn point(&self, key: &str, page: usize) -> Result<Pos2, String> {
        Self::point_of(self.o.get(key).ok_or(format!("needs \"{key}\": [x, y]"))?, key, self.pages[page])
    }

    fn points(&self, key: &str, page: usize, min: usize) -> Result<Vec<Pos2>, String> {
        let a = self.o.get(key).and_then(Value::as_array).ok_or(format!("needs \"{key}\": [[x, y], ...]"))?;
        if a.len() < min {
            return Err(format!("\"{key}\" needs at least {min} points"));
        }
        a.iter().map(|v| Self::point_of(v, key, self.pages[page])).collect()
    }

    fn rect(&self, key: &str, page: usize) -> Result<Rect, String> {
        let a = self.o.get(key).and_then(Value::as_array).filter(|a| a.len() == 4).ok_or(format!("needs \"{key}\": [x0, y0, x1, y1]"))?;
        let v: Vec<f64> = a.iter().filter_map(|v| v.as_f64().filter(|v| v.is_finite())).collect();
        if v.len() != 4 {
            return Err(format!("\"{key}\" must be four numbers"));
        }
        let (p, q) = (pos2(v[0] as f32, v[1] as f32), pos2(v[2] as f32, v[3] as f32));
        let bounds = Rect::from_min_size(Pos2::ZERO, self.pages[page]).expand(1.0);
        if !bounds.contains(p) || !bounds.contains(q) {
            return Err(format!("\"{key}\" is off the page ({} x {} points)", self.pages[page].x, self.pages[page].y));
        }
        let r = Rect::from_two_pos(p, q);
        if r.width() < 1.0 || r.height() < 1.0 {
            return Err(format!("\"{key}\" is empty"));
        }
        Ok(r)
    }

    fn color(&self, default: Rgb) -> Result<Rgb, String> {
        Ok(self.color_of("color")?.unwrap_or(default))
    }

    /// A color name, "white" or "#rrggbb" under `key`, if given.
    fn color_of(&self, key: &str) -> Result<Option<Rgb>, String> {
        let Some(v) = self.o.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
        let s = v.as_str().ok_or(format!("\"{key}\" must be a name or \"#rrggbb\""))?.trim();
        if let Some(hex) = s.strip_prefix('#') {
            let n = u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6).ok_or(format!("\"{key}\" hex must be #rrggbb"))?;
            return Ok(Some([(n >> 16) as u8, (n >> 8) as u8, n as u8]));
        }
        if key == "fill" && s.eq_ignore_ascii_case("white") {
            return Ok(Some(annot::WHITE));
        }
        let named = || COLORS.iter().chain(MORE_COLORS.iter());
        // "dark green", "dark-green" and "darkgreen" alike.
        let norm = |n: &str| n.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        named().find(|(_, name)| norm(name) == norm(s)).map(|(c, _)| Some(*c)).ok_or_else(|| {
            let names: Vec<String> = named().map(|(_, n)| n.to_lowercase()).collect();
            format!("unknown color \"{s}\": use {} or #rrggbb", names.join(", "))
        })
    }

    fn fill(&self) -> Result<Option<Fill>, String> {
        let opacity = self.num_or("opacity", 50.0)?;
        if !(0.0..=100.0).contains(&opacity) {
            return Err("\"opacity\" must be 0 to 100".into());
        }
        match self.color_of("fill")? {
            Some(color) => Ok(Some(Fill { color, alpha: (opacity * 2.55).round() as u8 })),
            None if self.o.contains_key("opacity") => Err("\"opacity\" goes with \"fill\"".into()),
            None => Ok(None),
        }
    }

    fn size(&self, default: f32) -> Result<f32, String> {
        let s = self.num_or("size", default)?;
        if !(annot::TEXT_SIZE_MIN..=annot::TEXT_SIZE_MAX).contains(&s) {
            return Err(format!("\"size\" must be {} to {} points", annot::TEXT_SIZE_MIN, annot::TEXT_SIZE_MAX));
        }
        Ok(s)
    }

    fn box_w(&self, size: f32) -> Result<f32, String> {
        let w = self.num_or("box_width", annot::default_box_w(size))?;
        if w < 4.0 * size || w > 2000.0 {
            return Err(format!("\"box_width\" must be at least {} points (4 x size)", 4.0 * size));
        }
        Ok(w)
    }

    fn kind(&self, name: &str, page: usize) -> Result<Kind, String> {
        Ok(match name {
            "cloud" => Kind::Cloud { rect: self.rect("rect", page)? },
            "rect" => Kind::Rect { rect: self.rect("rect", page)? },
            "ellipse" => Kind::Ellipse { rect: self.rect("rect", page)? },
            "highlight" => Kind::Highlight { rect: self.rect("rect", page)? },
            "arrow" => Kind::Arrow { a: self.point("from", page)?, b: self.point("to", page)? },
            "line" => Kind::Line { a: self.point("from", page)?, b: self.point("to", page)? },
            "polyline" => Kind::Poly { pts: self.points("points", page, 2)?, closed: false },
            "polygon" => {
                let pts = self.points("points", page, 3)?;
                if measure::area_pt2(&pts) < 1.0 {
                    return Err("the polygon is empty".into());
                }
                if measure::not_simple(&pts) {
                    return Err("the polygon's outline crosses or touches itself".into());
                }
                Kind::Poly { pts, closed: true }
            }
            "callout" => {
                let size = self.size(12.0)?;
                let leaders = match self.o.get("targets") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(_) => self.points("targets", page, 1)?,
                };
                Kind::Callout { anchor: self.point("target", page)?, pos: self.point("at", page)?, box_w: self.box_w(size)?, text: self.text("text")?, size, leaders }
            }
            "text" => {
                let size = self.size(12.0)?;
                Kind::Text { pos: self.point("at", page)?, box_w: self.box_w(size)?, text: self.text("text")?, size }
            }
            "length" => Kind::Measure { pts: self.points("points", page, 2)?, area: false, name: self.opt_text("name"), value: String::new(), typed: None, size: self.size(10.0)? },
            "area" => {
                let pts = if self.o.contains_key("rect") { annot::rect_pts(self.rect("rect", page)?) } else { self.points("points", page, 3)? };
                if measure::area_pt2(&pts) < 1.0 {
                    return Err("the area is empty".into());
                }
                Kind::Measure { pts, area: true, name: self.opt_text("name"), value: String::new(), typed: None, size: self.size(10.0)? }
            }
            "dimension" => {
                let (a, b) = (self.point("from", page)?, self.point("to", page)?);
                if (b - a).length() < 3.0 {
                    return Err("the dimension line is too short (under 3 points)".into());
                }
                Kind::Measure { pts: vec![a, b], area: false, name: String::new(), value: String::new(), typed: Some(self.text("text")?.trim().to_string()), size: self.size(10.0)? }
            }
            "erase" => {
                let pts = if self.o.contains_key("rect") { annot::rect_pts(self.rect("rect", page)?) } else { self.points("points", page, 3)? };
                if measure::area_pt2(&pts) < 1.0 {
                    return Err("the area to erase is empty".into());
                }
                if measure::not_simple(&pts) {
                    return Err("the outline crosses or touches itself".into());
                }
                Kind::Poly { pts, closed: true }
            }
            "breakline" => Kind::Poly { pts: self.breakline(page)?.0, closed: false },
            "" | "?" => return Err("needs \"op\"".into()),
            other => return Err(format!("unknown op \"{other}\": cloud, rect, ellipse, highlight, arrow, line, polyline, polygon, callout, text, length, area, dimension, erase, breakline or scale")),
        })
    }

    /// A break line's points and the outline it erases (`annot::breakline`).
    fn breakline(&self, page: usize) -> Result<(Vec<Pos2>, Vec<Pos2>), String> {
        let (a, b, side) = (self.point("from", page)?, self.point("to", page)?, self.point("side", page)?);
        annot::breakline(a, b, side, self.pages[page]).ok_or_else(|| {
            if (b - a).length() < 4.0 { "the break line is too short (under 4 points)" } else { "\"side\" must be off the line, on the side to hide" }.to_string()
        })
    }

    fn scale(&self, page: usize) -> Result<Scale, String> {
        let region = if self.o.contains_key("region") { Some(self.rect("region", page)?) } else { None };
        let label = self.opt_text("label");
        if let Some(p) = self.o.get("preset").and_then(Value::as_str) {
            let norm = |s: &str| s.replace([' ', '-'], "").replace(['″', '”'], "\"").replace(['′', '’'], "'").to_lowercase();
            let (l, r) = measure::PRESETS.iter().find(|(l, _)| norm(l) == norm(p)).ok_or_else(|| {
                format!("unknown preset \"{p}\": use one of {} or give \"ratio\"", measure::PRESETS.iter().map(|(l, _)| *l).collect::<Vec<_>>().join(", "))
            })?;
            return Ok(Scale::from_ratio(page, region, *r, if label.is_empty() { l } else { &label }));
        }
        if let Some(r) = self.num("ratio")? {
            if !(r > 0.0 && r <= 100_000.0) {
                return Err("\"ratio\" must be positive (real length per paper length)".into());
            }
            let label = if label.is_empty() { format!("1:{}", trim(r as f64)) } else { label };
            return Ok(Scale::from_ratio(page, region, r as f64, &label));
        }
        if let Some(c) = self.o.get("calibrate").and_then(Value::as_object) {
            let sub = Fields { o: c, pages: self.pages };
            let (a, b) = (sub.point("from", page)?, sub.point("to", page)?);
            let len = (b - a).length() as f64;
            if len < 5.0 {
                return Err("the calibration line is too short (under 5 points)".into());
            }
            let text = sub.text("length")?;
            let real = measure::parse_length(&text, Units::Imperial).ok_or(format!("can't read the length \"{text}\": try 12'-6\", 150\", 3.2 m"))?;
            let label = if label.is_empty() { format!("Calibrated: {}", measure::fmt_len(real, Units::Imperial)) } else { label };
            return Ok(Scale { page, region, per_pt: real / len, label });
        }
        Err("a scale needs \"preset\", \"ratio\" or \"calibrate\"".into())
    }
}

fn trim(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A labeled grid every `step` points for `render --grid`, so a model reading
/// the image can tell where things are.
pub fn grid(page: usize, size: Vec2, step: f32) -> Vec<Annot> {
    let mut out = Vec::new();
    let c: Rgb = [0, 150, 255];
    let mk = |kind| Annot { id: 0, page, color: c, width: 0.3, kind, wrap_w: None, group: None, info: Default::default(), style: Default::default() };
    let mut x = step;
    while x < size.x {
        out.push(mk(Kind::Line { a: pos2(x, 0.0), b: pos2(x, size.y) }));
        out.push(mk(Kind::Text { pos: pos2(x + 1.0, 1.0), box_w: 40.0, text: format!("{x}"), size: 6.0 }));
        x += step;
    }
    let mut y = step;
    while y < size.y {
        out.push(mk(Kind::Line { a: pos2(0.0, y), b: pos2(size.x, y) }));
        out.push(mk(Kind::Text { pos: pos2(1.0, y + 1.0), box_w: 40.0, text: format!("{y}"), size: 6.0 }));
        y += step;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;
    use serde_json::json;

    fn pages() -> Vec<Vec2> {
        vec![vec2(792.0, 612.0), vec2(1224.0, 792.0)]
    }

    #[test]
    fn formats_whole_notes_or_just_some_words() {
        let pages = [egui::vec2(612.0, 792.0)];
        let ops = serde_json::json!([
            {"op": "text", "page": 1, "at": [50, 50], "text": "Do NOT seal the air barrier", "bold": ["NOT"], "underline": ["air barrier"]},
            {"op": "text", "page": 1, "at": [50, 150], "text": "All of it", "italic": true},
        ]);
        let b = parse(&ops, &pages, 1, 1).unwrap();
        let f = b.annots[0].style.fmts(27);
        assert!(f[3..6].iter().all(|x| x.bold) && !f[2].bold && !f[6].bold);
        assert!(f[16..27].iter().all(|x| x.underline) && !f[15].underline);
        assert!(b.annots[1].style.italic && b.annots[1].style.runs.is_empty());
        let bad = serde_json::json!([{"op": "text", "page": 1, "at": [50, 50], "text": "Seal it", "bold": ["sill"]}]);
        assert!(parse(&bad, &pages, 1, 1).unwrap_err().contains("isn't in the note"));
        let bad = serde_json::json!([{"op": "cloud", "page": 1, "rect": [0, 0, 10, 10], "bold": true}]);
        assert!(parse(&bad, &pages, 1, 1).unwrap_err().contains("callouts and text boxes"));
    }

    #[test]
    fn parses_a_takeoff_batch() {
        let ops = json!([
            {"op": "scale", "page": 2, "preset": "1/4\" = 1'-0\""},
            {"op": "area", "page": 2, "rect": [100, 100, 154, 190], "name": "W1", "group": "w1"},
            {"op": "callout", "page": 2, "target": [154, 100], "at": [200, 50], "text": "W1 3'-0\" x 5'-0\"", "group": "w1", "color": "red"},
            {"op": "length", "page": 1, "points": [[10, 10], [82, 10]]},
            {"op": "cloud", "page": 1, "rect": [300, 300, 200, 250], "color": "#112233"}
        ]);
        let mut b = parse(&ops, &pages(), 100, 7).unwrap();
        assert_eq!(b.scales.len(), 1);
        assert_eq!(b.annots.len(), 4);
        assert_eq!(b.annots[0].id, 100);
        assert_eq!((b.annots[0].group, b.annots[1].group), (Some(7), Some(7)));
        assert_eq!(b.annots[1].color, COLORS[1].0);
        assert_eq!(b.annots[3].color, [0x11, 0x22, 0x33]);
        assert_eq!(b.annots[0].page, 1, "pages count from 1");
        relabel(&mut b, &[], Units::Imperial);
        assert_eq!(b.annots[0].label(), "W1: 15.00 sf");
        assert_eq!(b.annots[2].label(), "no scale", "page 1 has none");
    }

    #[test]
    fn scales_by_ratio_and_calibration() {
        let ops = json!([
            {"op": "scale", "page": 1, "ratio": 50},
            {"op": "scale", "page": 1, "region": [0, 0, 300, 300], "calibrate": {"from": [10, 10], "to": [82, 10], "length": "4'"}}
        ]);
        let b = parse(&ops, &pages(), 1, 1).unwrap();
        assert_eq!(b.scales[0].label, "1:50");
        assert!((b.scales[0].ratio() - 50.0).abs() < 1e-9);
        assert!((b.scales[1].ratio() - 48.0).abs() < 1e-6, "{:?}", b.scales[1]);
        assert!(b.scales[1].region.is_some());
    }

    #[test]
    fn polygons_and_fills() {
        let ops = json!([
            {"op": "polygon", "page": 1, "points": [[10, 10], [100, 10], [50, 90]], "fill": "red", "opacity": 20},
            {"op": "polyline", "page": 1, "points": [[10, 10], [100, 10]]},
            {"op": "callout", "page": 1, "target": [10, 10], "at": [100, 100], "text": "x", "fill": "#ffff00"},
        ]);
        let b = parse(&ops, &pages(), 1, 1).unwrap();
        assert!(matches!(b.annots[0].kind, Kind::Poly { closed: true, .. }));
        assert_eq!(b.annots[0].style.fill, Some(Fill { color: COLORS[1].0, alpha: 51 }));
        assert!(matches!(b.annots[1].kind, Kind::Poly { closed: false, .. }));
        assert_eq!(b.annots[2].style.fill, Some(Fill { color: [255, 255, 0], alpha: 128 }));
        let bad = |ops: Value| parse(&ops, &pages(), 1, 1).unwrap_err();
        assert!(bad(json!([{"op": "line", "page": 1, "from": [0, 0], "to": [9, 9], "fill": "red"}])).contains("\"fill\" is for"));
        assert!(bad(json!([{"op": "polygon", "page": 1, "points": [[0, 0], [100, 100], [100, 0], [0, 40]]}])).contains("crosses"));
        assert!(bad(json!([{"op": "rect", "page": 1, "rect": [0, 0, 9, 9], "opacity": 20}])).contains("goes with"));
    }

    #[test]
    fn dimensions_erasures_break_lines_and_more_colors() {
        let ops = json!([
            {"op": "scale", "page": 1, "ratio": 48},
            {"op": "dimension", "page": 1, "from": [10, 10], "to": [82, 10], "text": "12'-0\"", "color": "dark green"},
            {"op": "erase", "page": 1, "rect": [100, 100, 200, 150]},
            {"op": "breakline", "page": 1, "from": [100, 300], "to": [400, 300], "side": [250, 200], "color": "Navy", "width": 1},
            {"op": "breakline", "page": 1, "from": [100, 500], "to": [400, 500], "side": [250, 450], "group": "w1"},
            {"op": "cloud", "page": 1, "rect": [100, 480, 200, 520], "group": "w1", "color": "light-gray"}
        ]);
        let mut b = parse(&ops, &pages(), 10, 3).unwrap();
        relabel(&mut b, &[], Units::Imperial);
        let a = &b.annots;
        assert_eq!(a.len(), 7, "each break line adds its erasure too");
        assert_eq!(a.iter().map(|x| x.id).collect::<Vec<_>>(), (10..17).collect::<Vec<_>>());
        // Written in: reads as written whatever the scale, and isn't a takeoff.
        assert_eq!(a[0].label(), "12'-0\"");
        assert_eq!(a[0].color, [0x44, 0x69, 0x04]);
        assert!(!measure::takeoff(&a[0]) && measure::measured(&a[0], &b.scales).is_none());
        assert!(a[1].style.erase && a[1].style.flat && a[1].group.is_none());
        // Erasure then line, grouped, the line plain and marked as a break line.
        assert!(a[2].style.erase && a[2].style.flat && !a[2].style.breakline);
        assert!(a[3].style.breakline && !a[3].style.erase && !a[3].style.flat);
        assert!(matches!(&a[3].kind, Kind::Poly { pts, closed: false } if pts.len() == 6));
        assert_eq!(a[3].color, [20, 40, 120]);
        assert!(a[2].group.is_some() && a[2].group == a[3].group);
        // Given a group, the break line keeps it: here with the cloud.
        assert!(a[4].group.is_some() && a[4].group == a[5].group && a[5].group == a[6].group && a[4].group != a[2].group);
        assert_eq!(a[6].color, [190, 190, 190]);
        let bad = |ops: Value| parse(&ops, &pages(), 1, 1).unwrap_err();
        assert!(bad(json!([{"op": "dimension", "page": 1, "from": [10, 10], "to": [82, 10]}])).contains("needs \"text\""));
        assert!(bad(json!([{"op": "erase", "page": 1, "rect": [0, 0, 10, 10], "color": "red"}])).contains("isn't for an erasure"));
        assert!(bad(json!([{"op": "breakline", "page": 1, "from": [0, 0], "to": [90, 0], "side": [45, 0]}])).contains("\"side\" must be off"));
        assert!(bad(json!([{"op": "breakline", "page": 1, "from": [0, 9], "to": [90, 9], "side": [45, 40], "line": "dashed"}])).contains("isn't for a break line"));
    }

    #[test]
    fn repeated_pattern_names_need_their_library() {
        let a = 1;
        let b = 2;
        let c = 3;
        let entries = [("", "Dashed", &a), ("Firm", "Dashed", &b), ("Firm", "Batt", &c)];
        assert_eq!(*pick(entries.iter().copied(), "batt", "hatch").unwrap(), 3);
        assert_eq!(*pick(entries.iter().copied(), "firm/dashed", "line type").unwrap(), 2);
        assert_eq!(*pick(entries.iter().copied(), "built-in/Dashed", "line type").unwrap(), 1);
        let e = pick(entries.iter().copied(), "Dashed", "line type").unwrap_err();
        assert!(e.contains("\"built-in/Dashed\" or \"Firm/Dashed\""), "{e}");
        assert!(pick(entries.iter().copied(), "Nope", "hatch").unwrap_err().contains("no hatch"));
    }

    #[test]
    fn rejects_bad_ops_with_their_number() {
        let bad = |ops: Value| parse(&ops, &pages(), 1, 1).unwrap_err();
        assert!(bad(json!([{"op": "cloud", "page": 3, "rect": [0, 0, 10, 10]}])).contains("out of range"));
        assert!(bad(json!([{"op": "cloud", "page": 1, "rect": [0, 0, 10, 10]}, {"op": "cloud", "page": 1, "rect": [0, 0, 900, 10]}])).starts_with("op 2 (cloud): "));
        assert!(bad(json!([{"op": "callout", "page": 1, "target": [5, 5], "at": [50, 50], "text": " "}])).contains("empty"));
        assert!(bad(json!([{"op": "circle", "page": 1}])).contains("unknown op"));
        assert!(bad(json!([{"op": "rect", "page": 1, "rect": [0, 0, 10, 10], "align": "center"}])).contains("for callouts and text boxes"));
        assert!(bad(json!([{"op": "rect", "page": 1, "rect": [0, 0, 10, 10], "end": "dot"}])).contains("for callouts and arrows"));
        assert!(bad(json!([{"op": "arrow", "page": 1, "from": [0, 0], "to": [9, 9], "end": "blob"}])).contains("open_dot"));
        assert!(bad(json!([{"op": "text", "page": 1, "at": [0, 0], "text": "x", "align": "middle"}])).contains("left, center or right"));
        assert!(bad(json!([{"op": "text", "page": 1, "at": [0, 0], "text": "x", "box_height": 2}])).contains("at least"));
        assert!(bad(json!([{"op": "rect", "page": 1, "rect": [0, 0, 10, 10], "color": "chartreuse"}])).contains("unknown color"));
        assert!(bad(json!([{"op": "scale", "page": 1, "preset": "1/5\" = 1'"}])).contains("unknown preset"));
        assert!(bad(json!([])).contains("no ops"));
        assert!(bad(json!([{"op": "scale", "page": 1, "ratio": 48}, {"op": "scale", "page": 1, "ratio": 96}])).contains("already has a scale"));
        // Later scales win when merging, wherever they come from.
        let s = |r: f64| Scale::from_ratio(0, None, r, "x");
        let m = merged_scales(&[s(12.0)], &[s(48.0), s(96.0)]);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].ratio(), 96.0);
    }
}
