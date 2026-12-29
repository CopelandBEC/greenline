//! The tool chest: markups saved to be placed again in one click (a typical
//! note, a callout with its cloud, a titled detail tag), kept in
//! `<data dir>/tools.json` and listed in the Stamps pane and the command finder.
//! A tool's markups keep where they sit from each other, as "Copy to pages" does.

use crate::annot::{Annot, Kind};
use egui::{pos2, Pos2, Rect, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub name: String,
    /// On page 0, their bounds' top-left at the origin.
    pub markups: Vec<Annot>,
    /// Its own (kept through a rename), naming the count its marks belong to.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// Each placing counted (and numbered, with a sequence) as it's placed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<crate::annot::CountSet>,
}

impl Saved {
    /// Where its markups reach.
    pub fn bounds(&self) -> Rect {
        self.markups.iter().map(|a| a.bounds()).reduce(|a, b| a.union(b)).unwrap_or(Rect::NOTHING)
    }

    /// Its markups moved to `page`, centered on `at` and kept on a sheet of
    /// `sheet` size where they fit.
    pub fn placed(&self, page: usize, at: Pos2, sheet: Vec2) -> Vec<Annot> {
        let d = offset(self.bounds(), at, sheet);
        self.markups
            .iter()
            .cloned()
            .map(|mut a| {
                a.page = page;
                a.translate_whole(d);
                a
            })
            .collect()
    }
}

/// How far to move `bb` to center it on `at`, kept on the sheet where it fits.
pub fn offset(bb: Rect, at: Pos2, sheet: Vec2) -> Vec2 {
    if !bb.is_finite() {
        return Vec2::ZERO;
    }
    let min = at - bb.size() / 2.0;
    let clamp = |v: f32, size: f32, room: f32| if size >= room { 0.0 } else { v.clamp(0.0, room - size) };
    let min = Pos2::new(clamp(min.x, bb.width(), sheet.x), clamp(min.y, bb.height(), sheet.y));
    min - bb.min
}

#[derive(Default, Serialize, Deserialize)]
pub struct Chest {
    #[serde(deserialize_with = "lenient")]
    pub tools: Vec<Saved>,
    /// Why the file couldn't be read in full: saving then keeps a copy of it first.
    #[serde(skip)]
    pub unread: Option<String>,
    /// Where it's kept, if not `file()` (tests).
    #[serde(skip)]
    pub path: Option<PathBuf>,
    /// In a shared set: the pictures its tools use (stored name to the file's
    /// bytes in hex), so other computers have them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub images: BTreeMap<String, String>,
}

/// Tools a later Greenline wrote in a form this one can't read are left out, not the whole chest.
fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Saved>, D::Error> {
    let v: Vec<serde_json::Value> = Deserialize::deserialize(d)?;
    Ok(v.into_iter().filter_map(|x| serde_json::from_value(x).ok()).collect())
}

pub fn file() -> PathBuf {
    crate::sidecar::dir().join("tools.json")
}

impl Chest {
    pub fn load() -> Self {
        Self::load_from(&file())
    }

    pub fn load_from(path: &Path) -> Self {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            // Held by another program, say: saving over it then keeps it first.
            Err(e) => return Chest { unread: Some(format!("{}: {e}", path.display())), ..Chest::default() },
        };
        let all = serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|v| v.get("tools").and_then(|t| t.as_array()).map(|t| t.len()));
        match serde_json::from_slice::<Chest>(&bytes) {
            Ok(mut c) => {
                // Tools from before counts: each its own id now, the same each time
                // it's read until it's saved.
                for i in 0..c.tools.len() {
                    if c.tools[i].id.is_empty() {
                        c.tools[i].id = format!("{:016x}", crate::sidecar::fnv(format!("{}\u{0}{i}", c.tools[i].name).as_bytes()));
                    }
                }
                if all.is_some_and(|n| n > c.tools.len()) {
                    c.unread = Some(format!("{} tool(s) in {} were made by a newer Greenline", all.unwrap_or(0) - c.tools.len(), path.display()));
                }
                c
            }
            Err(e) => Chest { unread: Some(format!("{}: {e}", path.display())), ..Chest::default() },
        }
    }

    pub fn save(&mut self) -> anyhow::Result<()> {
        let path = self.path.clone().unwrap_or_else(file);
        self.save_to(&path)
    }

    /// Writes the chest; one that couldn't all be read is copied aside first
    /// (`tools.json.bak`), once, so nothing it held is lost.
    pub fn save_to(&mut self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if self.unread.is_some() {
            keep_copy(path)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        self.unread = None;
        Ok(())
    }
}

/// The pictures `tools` use, by stored name.
pub fn images_of(tools: &[Saved]) -> BTreeSet<String> {
    tools.iter().flat_map(|t| t.markups.iter()).filter_map(|a| if let Kind::Image { image, .. } = &a.kind { Some(image.clone()) } else { None }).collect()
}

/// Writes `tools` as a set to share (put in the team folder's `Tools/`),
/// with the pictures they use. Returns how many pictures couldn't be read,
/// and why the team folder won't take it all, if it won't.
pub fn write_set(path: &Path, tools: &[Saved]) -> anyhow::Result<(usize, Option<String>)> {
    let mut images = BTreeMap::new();
    let mut missing = 0;
    let mut too_big = None;
    for name in images_of(tools) {
        match crate::stamps::path(&name).and_then(|p| std::fs::read(p).ok()) {
            Some(bytes) => {
                let side = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok()).map_or(0, |(w, h)| w.max(h));
                if side > MAX_PICTURE_SIDE {
                    too_big.get_or_insert(format!("a picture is wider than {MAX_PICTURE_SIDE} pixels"));
                }
                images.insert(name, hex(&bytes));
            }
            None => missing += 1,
        }
    }
    let set = Chest { tools: tools.to_vec(), images, ..Chest::default() };
    let tmp = path.with_extension("json.tmp");
    let written = std::fs::write(&tmp, serde_json::to_vec_pretty(&set)?).and_then(|_| std::fs::rename(&tmp, path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    // As the team folder will read it.
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_SET_BYTES) {
        too_big = Some(format!("it's over {} MB", MAX_SET_BYTES >> 20));
    } else if set.images.len() > MAX_PICTURES {
        too_big = Some(format!("it has more than {MAX_PICTURES} pictures"));
    } else if tools.len() > MAX_TOOLS {
        too_big = Some(format!("only its first {MAX_TOOLS} tools will be listed"));
    } else if let Some(t) = tools.iter().find(|t| !serde_json::to_value(t).is_ok_and(|v| sane_json(&v)) || !sane(t) || tool_cost(t).is_none() || measured(t).is_none()) {
        too_big.get_or_insert(format!("\"{}\" is too large to share", t.name));
    }
    Ok((missing, too_big))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.as_bytes();
    if s.len() % 2 != 0 {
        return None;
    }
    s.chunks(2).map(|c| std::str::from_utf8(c).ok().and_then(|c| u8::from_str_radix(c, 16).ok())).collect()
}

/// Limits on what a team set may hold, so a damaged or hostile file in the
/// shared folder can't stall or crash anyone's Greenline: checked on the
/// file's own JSON, before anything is made of it.
const MAX_SET_BYTES: u64 = 16 << 20;
const MAX_TOOLS: usize = 500;
const MAX_MARKUPS: usize = 200;
/// Points, leaders, dash parts and the like, in any one list.
const MAX_LIST: usize = 2000;
/// Numbers in one tool, all told (a rough measure of the work to draw it).
const MAX_NUMBERS: usize = 50_000;
const MAX_TEXT: usize = 4000;
/// Hatched markups in one tool (each can be many thousands of strokes).
const MAX_HATCHED: usize = 4;
/// The farthest any coordinate or length may reach (points: a sheet is a few thousand).
const MAX_COORD: f64 = 20_000.0;
const MAX_WIDTH: f32 = 200.0;
/// The largest side of a picture a team set may carry, and how many.
const MAX_PICTURE_SIDE: u32 = 4096;
const MAX_PICTURES: usize = 50;

/// Whether a tool as written in someone else's file is safe to read and
/// draw: every number finite and within reach, lists and texts not too long.
pub fn sane_json(v: &serde_json::Value) -> bool {
    fn go(v: &serde_json::Value, numbers: &mut usize) -> bool {
        match v {
            serde_json::Value::Number(n) => {
                *numbers += 1;
                *numbers <= MAX_NUMBERS && n.as_f64().is_some_and(|x| x.is_finite() && x.abs() <= MAX_COORD)
            }
            serde_json::Value::String(s) => s.len() <= MAX_TEXT,
            serde_json::Value::Array(a) => a.len() <= MAX_LIST && a.iter().all(|x| go(x, numbers)),
            serde_json::Value::Object(o) => o.len() <= 64 && o.values().all(|x| go(x, numbers)),
            _ => true,
        }
    }
    let markups = v.get("markups").and_then(|m| m.as_array()).map_or(0, |m| m.len());
    (1..=MAX_MARKUPS).contains(&markups) && go(v, &mut 0)
}

/// Drawing work a tool may take (points, cloud bumps, dashes, hatch strokes,
/// roughly), each and all the team's together.
const MAX_COST: f64 = 300_000.0;
const MAX_TEAM_COST: f64 = 3_000_000.0;
/// Pixels of pictures the team's tools may bring in, all told (256 MB decoded).
const MAX_TEAM_PIXELS: u64 = 64 << 20;
/// Parts of a line type or hatch a team tool may use.
const MAX_PATTERN_LINES: usize = 8;
const MAX_PATTERN_COMPS: usize = 64;
const MAX_HATCH_PARTS: usize = 256;
/// Points around a hatched markup's outline, and a filled one's, in a team tool.
const MAX_FILLED_OUTLINE: usize = 5000;
/// Hatch clipping work (`patterns::clipping_within`: edges filed, looked at and
/// tested, about a nanosecond each) in a tool, and in all the team's, kept or not.
const MAX_CLIPPING: f64 = 50_000_000.0;
const MAX_TEAM_CLIPPING: f64 = 500_000_000.0;
/// Work cutting filled and hatched outlines into triangles for the screen
/// (`annot::triangulate_within`, done in `weigh`), in a tool and in all the team's.
const MAX_FILL_WORK: f64 = 40_000_000.0;
const MAX_TEAM_FILL_WORK: f64 = 200_000_000.0;
/// That work spent weighing the team's tools, kept or not, before the rest are left unread.
const MAX_TEAM_TRIANGLING: f64 = 500_000_000.0;
/// Estimated work spent weighing a team folder's tools, kept or not, before the rest are left unread.
const MAX_TEAM_WEIGHING: f64 = 3.0 * MAX_TEAM_COST;

/// How far a markup's lines run, how many points it has, and the box it
/// takes, roughly, from its points alone (without drawing it).
fn rough(a: &Annot) -> (f64, usize, Rect) {
    let len = |pts: &[Pos2]| pts.windows(2).map(|w| (w[1] - w[0]).length() as f64).sum::<f64>();
    let ring = |r: &Rect| 2.0 * (r.width().abs() + r.height().abs()) as f64;
    let span = |pts: &[Pos2]| pts.iter().fold(Rect::NOTHING, |r, p| r.union(Rect::from_min_max(*p, *p)));
    match &a.kind {
        Kind::Callout { anchor, pos, box_w, text, size, leaders } => {
            let tips = leaders.iter().map(|t| (*t - *pos).length() as f64).sum::<f64>();
            let tall = (text.lines().count().max(1) as f32 + text.len() as f32 * size / box_w.max(1.0)) * size;
            let r = Rect::from_min_size(*pos, egui::vec2(*box_w, tall));
            // Leaders leave from a knee anywhere along the box: each may run its whole size more.
            let slack = (leaders.len() + 1) as f64 * (*box_w as f64 + tall as f64 + 4.0 * *size as f64);
            (ring(&r) + ((*anchor - *pos).length() as f64) + tips + slack, leaders.len() + text.len() + 4, r)
        }
        Kind::Text { pos, box_w, text, size } => {
            let tall = (text.lines().count().max(1) as f32 + text.len() as f32 * size / box_w.max(1.0)) * size;
            let r = Rect::from_min_size(*pos, egui::vec2(*box_w, tall));
            (ring(&r), text.len() + 4, r)
        }
        Kind::Cloud { rect } => (ring(rect) * 2.0, (ring(rect) / 2.0) as usize, *rect),
        Kind::Rect { rect } | Kind::Ellipse { rect } | Kind::Highlight { rect } | Kind::Image { rect, .. } => (ring(rect), 64, *rect),
        Kind::Arrow { a: p, b } | Kind::Line { a: p, b } => ((*b - *p).length() as f64, 8, span(&[*p, *b])),
        Kind::Pen { pts } | Kind::Poly { pts, .. } | Kind::Measure { pts, .. } => (len(pts) * 1.1 + 1.0, pts.len() * 2, span(pts)),
    }
}

/// About how much drawing `a` takes, worked out from its points and look
/// alone (without drawing it); `None` if its line type or hatch is past what
/// a team tool may use.
pub fn cost(a: &Annot) -> Option<f64> {
    // How far its lines run, how many points it has, and the box it takes.
    // A box that's no width (or none at all) isn't one Greenline makes.
    let boxed = matches!(a.kind, Kind::Callout { .. } | Kind::Text { .. });
    if boxed && (!matches!(a.kind, Kind::Callout { box_w, .. } | Kind::Text { box_w, .. } if box_w > 0.0) || a.style.box_h.is_some_and(|h| h < 0.0)) {
        return None;
    }
    let (run, points, area) = rough(a);
    let mut work = points as f64 + run / 4.0;
    if let Some(lt) = &a.style.line {
        if lt.lines.len() > MAX_PATTERN_LINES || lt.lines.iter().any(|l| l.comps.len() > MAX_PATTERN_COMPS) {
            return None;
        }
        let unit = if lt.scale_with_width { a.width.max(0.0) } else { 1.0 } as f64;
        // Paths walked on their own (a callout's leaders): each draws its parts at least once.
        let paths = match &a.kind {
            Kind::Callout { leaders, .. } => leaders.len() + 2,
            _ => 1,
        } as f64;
        for l in &lt.lines {
            // As Bluebeam's files have them: lengths not below zero, offsets near the line.
            let backwards = |c: &crate::patterns::Comp| match c {
                crate::patterns::Comp::Dash(x) | crate::patterns::Comp::Space(x) => *x < 0.0,
                crate::patterns::Comp::Symbol { left, right, stretch, .. } => *left < 0.0 || *right < 0.0 || *stretch <= 0.0,
                crate::patterns::Comp::Dot => false,
            };
            if l.offset.abs() > 100.0 || l.comps.iter().any(backwards) {
                return None;
            }
            let mut period = 0.0;
            let mut each = 0.0;
            for c in &l.comps {
                match c {
                    crate::patterns::Comp::Dash(x) | crate::patterns::Comp::Space(x) => period += x.abs() as f64 * unit,
                    crate::patterns::Comp::Dot => {}
                    crate::patterns::Comp::Symbol { left, right, stretch, paths, .. } => {
                        period += ((left + right) * stretch).abs() as f64 * unit;
                        each += paths.iter().map(|p| p.len().max(1)).sum::<usize>().max(1) as f64;
                    }
                }
            }
            // As `patterns::walk` draws it: plain when too fine, at most 20,000 repeats a path.
            // Offset to the side, each corner moves at most 4 offsets out (mitred), so each segment grows at most 8.
            let run = run + 8.0 * l.offset.abs() as f64 * unit * points.max(64) as f64;
            let repeats = if period < 0.5 * (a.width as f64).max(0.2) { 1.0 } else { (run / period).min(20_000.0 * (points.max(1) as f64)) };
            work += (repeats + paths) * (l.comps.len() as f64 + each);
        }
    }
    if let Some(h) = &a.style.hatch {
        let tile = h.pattern.tile * h.scale.max(0.01);
        // Its strokes near their tile (they may run over its edge a little), as Bluebeam's are.
        let near = |p: &Pos2| p.x.abs() <= 4.0 && p.y.abs() <= 4.0;
        let wild = h.pattern.lines.iter().flatten().any(|p| !near(p)) || h.pattern.dots.iter().any(|(p, d)| !near(p) || d.abs() > 100.0);
        // Tiles of a point or more, not drawn out to a sliver, inside outlines of not too many points:
        // clipping a hatch takes about its strokes times the outline's edges near each.
        let sliver = tile.x.max(tile.y) > 50.0 * tile.x.min(tile.y);
        if wild || !(tile.x >= 1.0 && tile.y >= 1.0) || sliver || h.pattern.lines.len() + h.pattern.dots.len() > MAX_HATCH_PARTS {
            return None;
        }
        let parts = (h.pattern.lines.len() + h.pattern.dots.len()).max(1) as f64;
        // (A cloud's scallops and a stroke's width reach past its points.)
        let area = area.expand(16.0);
        let strokes = (area.width().abs() as f64 / tile.x as f64 + 2.0) * (area.height().abs() as f64 / tile.y as f64 + 2.0) * parts;
        work += strokes;
    }
    (work.is_finite() && work >= 0.0).then_some(work)
}

/// Points a markup's prims hold (a hatch's segments two each).
fn points_in(prims: &[crate::annot::Prim]) -> f64 {
    use crate::annot::Prim;
    prims
        .iter()
        .map(|p| match p {
            Prim::Stroke { pts, .. } | Prim::Fill { pts, .. } => pts.len() as f64,
            Prim::Text { text, .. } => text.len() as f64 / 4.0 + 1.0,
            Prim::Image { .. } => 4.0,
            Prim::Segments { segs, .. } => 2.0 * segs.len() as f64,
        })
        .sum()
}

/// How much drawing a team tool really takes, in points: each markup drawn
/// with its line-type patterns held to what's left of `MAX_COST` (so a
/// file can't make this take long), `None` if any wanted more. Run after
/// `tool_cost` has held back costly hatches, which this doesn't limit.
pub fn measured(t: &Saved) -> Option<f64> {
    weigh(t, MAX_CLIPPING, MAX_FILL_WORK).0.map(|(points, _)| points)
}

/// `measured`, with the work of cutting its fills and hatch tints into
/// triangles (within `MAX_FILL_WORK`), its hatches clipped within `clip` units of work (and at most
/// `MAX_CLIPPING`), its fills within `fill` (and at most `MAX_FILL_WORK`);
/// and the clipping and triangulating work done, kept or not.
pub fn weigh(t: &Saved, clip: f64, fill: f64) -> (Option<(f64, f64)>, f64, f64) {
    let mut fills = 0.0;
    let mut used = 0.0;
    let mut clipped = 0.0;
    let clip = clip.min(MAX_CLIPPING);
    let fill = fill.min(MAX_FILL_WORK);
    for a in &t.markups {
        let ((prims, more), work, cut) = crate::patterns::clipping_within(clip - clipped, || crate::patterns::within(MAX_COST - used, || a.prims()));
        clipped += work;
        if cut {
            return (None, clipped, fills);
        }
        used += points_in(&prims);
        // A fill is cut into triangles on screen.
        // So is a hatch's outline, when zoomed out too far to see its lines (its tint).
        fn filled(p: &crate::annot::Prim) -> Option<&[Pos2]> {
            match p {
            crate::annot::Prim::Fill { pts, .. } => Some(&pts[..]),
            crate::annot::Prim::Segments { tint: Some((pts, _)), .. } => Some(&pts[..]),
            _ => None,
            }
        }
        if more || used > MAX_COST || prims.iter().filter_map(filled).any(|n| n.len() > MAX_FILLED_OUTLINE) {
            return (None, clipped, fills);
        }
        // Cut into triangles here as the screen would (from the outline's first
        // point, as `cached_triangles` does), within what's left of the budget.
        for pts in prims.iter().filter_map(filled) {
            let o = pts.first().copied().unwrap_or(Pos2::ZERO);
            let rel: Vec<Pos2> = pts.iter().map(|p| pos2(p.x - o.x, p.y - o.y)).collect();
            let (tris, work) = crate::annot::triangulate_within(&rel, fill - fills);
            fills += work;
            if tris.is_none() && fills > fill {
                return (None, clipped, fills);
            }
        }
    }
    (Some((used, fills)), clipped, fills)
}

/// About how much drawing a whole tool takes (`cost`), if it may be drawn at all.
pub fn tool_cost(t: &Saved) -> Option<f64> {
    t.markups.iter().map(cost).sum::<Option<f64>>().filter(|c| *c <= MAX_COST)
}

/// What `sane_json` can't tell from numbers alone, once read: line widths and
/// text sizes in range, and not too many hatches.
pub fn sane(t: &Saved) -> bool {
    let ok = |a: &Annot| {
        (0.0..=MAX_WIDTH).contains(&a.width)
            && match &a.kind {
                Kind::Callout { size, .. } | Kind::Text { size, .. } | Kind::Measure { size, .. } => (1.0..=crate::annot::TEXT_SIZE_MAX).contains(size),
                _ => true,
            }
    };
    let hatched = t.markups.iter().filter(|a| a.style.hatch.is_some()).count();
    !t.markups.is_empty() && t.markups.len() <= MAX_MARKUPS && hatched <= MAX_HATCHED && t.markups.iter().all(ok) && t.bounds().is_finite()
}

/// Whether a picture of `w` × `h` may come in, counting it if so.
fn fits(w: u32, h: u32, pixels: &mut u64) -> anyhow::Result<()> {
    if w.max(h) > MAX_PICTURE_SIDE {
        anyhow::bail!("{w}×{h} pixels is too large");
    }
    let n = w as u64 * h as u64;
    if *pixels + n > MAX_TEAM_PIXELS {
        anyhow::bail!("past what the team's pictures may take together");
    }
    *pixels += n;
    Ok(())
}

/// A tool set from the team folder: listed by its file's name, read only.
#[derive(Clone, Debug, PartialEq)]
pub struct TeamSet {
    pub name: String,
    pub tools: Vec<Saved>,
}

/// Reads the team's sets, taking the pictures they carry into the image
/// store (each only if it is what its name says). Returns them, and what couldn't be read.
pub fn team_sets(files: &[PathBuf]) -> (Vec<TeamSet>, Vec<String>) {
    let mut sets = Vec::new();
    let mut problems = Vec::new();
    let mut total = 0.0;
    let mut filling = 0.0;
    let mut weighing = 0.0;
    let mut clipped = 0.0;
    let mut triangled = 0.0;
    let mut pixels: u64 = 0;
    let mut refused: BTreeSet<String> = BTreeSet::new();
    // Pictures counted already: one seal carried by many sets counts once.
    let mut counted: BTreeSet<String> = BTreeSet::new();
    let mut spent = false;
    for f in files {
        if spent {
            break;
        }
        // A plain file of a sensible size (not a pipe, nor something huge left there).
        match std::fs::metadata(f) {
            Ok(m) if m.is_file() && m.len() <= MAX_SET_BYTES => {}
            Ok(_) => {
                problems.push(format!("{}: not a tool set (too large, or not a file)", f.display()));
                continue;
            }
            Err(e) => {
                problems.push(format!("{}: {e}", f.display()));
                continue;
            }
        }
        let mut raw: serde_json::Value = match std::fs::read(f).map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice(&b)?)) {
            Ok(v) => v,
            Err(e) => {
                problems.push(format!("{}: {e}", f.display()));
                continue;
            }
        };
        let images = raw.get("images").and_then(|i| i.as_object()).cloned().unwrap_or_default();
        if images.len() > MAX_PICTURES {
            problems.push(format!("{}: more than {MAX_PICTURES} pictures; none taken", f.display()));
        }
        let many = images.len() > MAX_PICTURES;
        for (name, data) in &images {
            if counted.contains(name) {
                continue;
            }
            let stored = crate::stamps::path(name).filter(|p| p.exists());
            let kept = if many {
                Err(anyhow::anyhow!("too many pictures in the file"))
            } else {
                match stored {
                    // Already in the store under that name (it's named by its contents): only its size to count.
                    Some(p) => image::image_dimensions(&p).map_err(anyhow::Error::from).and_then(|(w, h)| fits(w, h, &mut pixels)),
                    None => data.as_str().and_then(unhex).ok_or_else(|| anyhow::anyhow!("not hex")).and_then(|b| {
                        let (w, h) = image::ImageReader::new(std::io::Cursor::new(&b)).with_guessed_format()?.into_dimensions()?;
                        fits(w, h, &mut pixels)?;
                        crate::stamps::keep(name, &b)
                    }),
                }
            };
            match kept {
                Ok(()) => {
                    counted.insert(name.clone());
                    refused.remove(name);
                }
                Err(e) => {
                    if !many {
                        problems.push(format!("{}: picture {name}: {e}", f.display()));
                    }
                    refused.insert(name.clone());
                }
            }
        }
        // Each tool checked as written, then made again as one's own are saved
        // (no erased areas, nothing flattened or locked, only subject and comment), then checked as made.
        let listed = match raw.get_mut("tools").map(serde_json::Value::take) {
            Some(serde_json::Value::Array(a)) => a,
            _ => Vec::new(),
        };
        if listed.len() > MAX_TOOLS {
            problems.push(format!("{}: only the first {MAX_TOOLS} tools are listed", f.display()));
        }
        let mut tools = Vec::new();
        for v in listed.iter().take(MAX_TOOLS) {
            let name = v.get("name").and_then(|n| n.as_str()).unwrap_or("").chars().take(200).collect::<String>();
            // Weighed before anything of it is drawn (`make` works out its bounds).
            let read = if sane_json(v) { serde_json::from_value::<Saved>(v.clone()).ok() } else { None };
            // Estimated first (hatches, whose drawing isn't held back), then drawn under a limit and counted.
            // At most 4 hatched markups (as `sane` holds), checked before any is clipped.
            let read = read.filter(|t| t.markups.iter().filter(|a| a.style.hatch.is_some()).count() <= MAX_HATCHED);
            let estimate = read.as_ref().and_then(tool_cost);
            if let Some(e) = estimate {
                weighing += e;
            }
            if weighing > MAX_TEAM_WEIGHING || clipped >= MAX_TEAM_CLIPPING || triangled >= MAX_TEAM_TRIANGLING {
                problems.push(format!("{}: the team's tools take too long to read; the rest are left out", f.display()));
                spent = true;
                break;
            }
            let weighed = read.filter(|_| estimate.is_some()).and_then(|t| {
                let (w, work, tri) = weigh(&t, MAX_TEAM_CLIPPING - clipped, MAX_TEAM_TRIANGLING - triangled);
                clipped += work;
                triangled += tri;
                w.map(|c| (t, c))
            });
            let pictured = |t: &Saved| images_of(std::slice::from_ref(t)).iter().all(|i| !refused.contains(i));
            match weighed.filter(|(t, (c, fill))| pictured(t) && total + c <= MAX_TEAM_COST && filling + fill <= MAX_TEAM_FILL_WORK) {
                // Marks a file says its markups were (made again, they'd be numbered back): none.
                Some((t, (c, fill))) => match Some(make(&name, &t.markups.iter().cloned().map(|mut a| { a.info.count = None; a }).collect::<Vec<_>>())).filter(sane).map(|made| counted_as(made, &t, f)) {
                    Some(t) => {
                        total += c;
                        filling += fill;
                        tools.push(t);
                    }
                    None => problems.push(format!("{}: tool \"{name}\" left out (too large to draw)", f.display())),
                },
                None => problems.push(format!("{}: tool \"{name}\" left out (unreadable, too large to draw, or past what the team's tools may take together)", f.display())),
            }
        }
        if !tools.is_empty() {
            let name = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            sets.push((f.clone(), TeamSet { name, tools }));
        }
    }
    // Two sets of one name (in different folders): each with its folder's.
    let names: Vec<String> = sets.iter().map(|(_, s)| s.name.to_lowercase()).collect();
    let sets = sets
        .into_iter()
        .map(|(f, mut s)| {
            if names.iter().filter(|n| **n == s.name.to_lowercase()).count() > 1 {
                if let Some(dir) = f.parent().and_then(|d| d.file_name()) {
                    s.name = format!("{}/{}", dir.to_string_lossy(), s.name);
                }
            }
            s
        })
        .collect();
    (sets, problems)
}

/// Copies the file aside as `tools.json.bak`, or beside an earlier copy
/// (`tools.json.<seconds>.bak`) rather than over it.
pub fn keep_copy(path: &Path) -> anyhow::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let mut bak = path.with_extension("json.bak");
    if bak.exists() {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        bak = path.with_extension(format!("json.{secs}.bak"));
    }
    std::fs::copy(path, bak)?;
    Ok(())
}

/// Whether a markup can go in a tool: not an erased area (clipped to the
/// sheet it was drawn on, it would white out whatever it landed on).
pub fn keeps(a: &Annot) -> bool {
    !a.style.erase
}

/// `src` made into a tool: on page 0 at the origin, ids from 1, groups kept
/// together (renumbered), unlocked, with only their subject and comment.
pub fn make(name: &str, src: &[Annot]) -> Saved {
    let src: Vec<&Annot> = src.iter().filter(|a| keeps(a)).collect();
    let bb = src.iter().map(|a| a.bounds()).reduce(|a, b| a.union(b)).unwrap_or(Rect::NOTHING);
    let d = if bb.is_finite() { -bb.min.to_vec2() } else { Vec2::ZERO };
    let mut groups = HashMap::new();
    let markups = src
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let n = groups.len() as u64 + 1;
            let group = a.group.map(|g| *groups.entry(g).or_insert(n));
            let mut b = Annot { id: i as u64 + 1, page: 0, group, info: a.info.copied(), ..(*a).clone() };
            // Not a mark of the count it was placed for (a tool's count is its
            // setting): its subject and words as its tool had them.
            crate::annot::Count::unnumber(&mut b);
            b.style.locked = false;
            // Placed as markups, to be picked; a break line without its erased area is a line.
            b.style.flat = false;
            b.style.breakline = false;
            // A measurement's value is read again from the scale where it's placed (a typed one is its own).
            if let Kind::Measure { value, typed: None, .. } = &mut b.kind {
                value.clear();
            }
            b.translate_whole(d);
            b
        })
        .collect();
    Saved { name: name.trim().to_string(), markups, ..Default::default() }
}

/// `made` (a team tool made again), counting as `read` said, within reason,
/// under `read`'s id (else one from its file and name, the same each time).
fn counted_as(mut made: Saved, read: &Saved, file: &Path) -> Saved {
    let cap = |s: &str| s.chars().filter(|c| !c.is_control()).take(40).collect::<String>();
    made.id = match cap(&read.id) {
        id if !id.is_empty() => id,
        // By the file's name, not where it is (the team folder sits elsewhere on each computer).
        _ => format!("{:016x}", crate::sidecar::fnv(format!("{}\u{0}{}", file.file_name().unwrap_or_default().to_string_lossy(), made.name).as_bytes())),
    };
    made.count = read.count.as_ref().map(|c| crate::annot::CountSet { prefix: cap(&c.prefix), suffix: cap(&c.suffix), start: c.start.min(999_999), ..c.clone() });
    made
}

/// A new tool id, unlike any in `taken`.
pub fn new_id(name: &str, taken: &[Saved]) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut k = 0u64;
    loop {
        let id = format!("{:016x}", crate::sidecar::fnv(format!("{name}\u{0}{now}\u{0}{k}").as_bytes()));
        if !taken.iter().any(|t| t.id == id) {
            return id;
        }
        k += 1;
    }
}

/// A name to start from: its subject, or the words of a note, or its kind.
pub fn default_name(src: &[Annot]) -> String {
    let src: Vec<&Annot> = src.iter().filter(|a| keeps(a)).collect();
    let Some(&first) = src.first() else { return "Tool".into() };
    let subject = src.iter().map(|a| a.info.subject.trim()).find(|s| !s.is_empty());
    let noted = src.iter().find(|a| !a.text().trim().is_empty());
    let base = if let Some(subject) = subject {
        subject.to_string()
    } else if let Some(a) = noted {
        let line = a.text().trim().lines().next().unwrap_or("").trim();
        let mut s: String = line.chars().take(40).collect();
        if line.chars().count() > 40 {
            s.push('…');
        }
        s
    } else {
        first.revu_subject().to_string()
    };
    if src.len() > 1 {
        format!("{base} + {}", src.len() - 1)
    } else {
        base
    }
}

/// Whether every word of `query` is in `name` (without case).
pub fn matches(name: &str, query: &str) -> bool {
    let name = name.to_lowercase();
    query.split_whitespace().all(|w| name.contains(&w.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annot::Kind;
    use egui::{pos2, vec2};

    fn rect(x: f32, y: f32, group: Option<u64>) -> Annot {
        Annot {
            id: 40,
            page: 3,
            color: [1, 2, 3],
            width: 2.0,
            kind: Kind::Rect { rect: Rect::from_min_size(pos2(x, y), vec2(20.0, 10.0)) },
            wrap_w: None,
            group,
            info: Default::default(),
            style: Default::default(),
        }
    }

    #[test]
    fn a_tool_keeps_its_markups_apart_and_lands_on_the_sheet() {
        let mut a = rect(100.0, 200.0, Some(7));
        a.style.locked = true;
        a.info.subject = "Typical".into();
        a.info.author = "Someone".into();
        let b = rect(150.0, 220.0, Some(7));
        let t = make("  Two boxes ", &[a, b]);
        assert_eq!(t.name, "Two boxes");
        assert_eq!(t.bounds().min, Pos2::ZERO);
        assert_eq!(t.bounds().size(), vec2(74.0, 34.0));
        assert!(t.markups.iter().all(|m| m.page == 0 && !m.style.locked && m.group == Some(1)));
        assert_eq!(t.markups[0].info.subject, "Typical");
        assert!(t.markups[0].info.author.is_empty());
        assert_eq!(default_name(&[rect(0.0, 0.0, None), rect(0.0, 0.0, None)]), "Rectangle + 1");
        // The note's words name it, whichever was drawn first; an erased area is left out.
        let mut note = rect(0.0, 0.0, None);
        note.kind = Kind::Text { pos: Pos2::ZERO, box_w: 80.0, text: "Seal joint\nboth sides".into(), size: 12.0 };
        let mut erased = rect(0.0, 0.0, None);
        erased.style.erase = true;
        assert_eq!(default_name(&[rect(0.0, 0.0, None), note.clone(), erased.clone()]), "Seal joint + 1");
        assert_eq!(make("x", &[note, erased]).markups.len(), 1);
        let mut m = rect(0.0, 0.0, None);
        m.style.flat = true;
        m.kind = Kind::Measure { pts: vec![Pos2::ZERO, pos2(10.0, 0.0)], area: false, name: "Parapet".into(), value: "10'".into(), typed: None, size: 10.0 };
        let made = make("m", &[m]);
        assert!(matches!(&made.markups[0].kind, Kind::Measure { name, value, .. } if name == "Parapet" && value.is_empty()));
        assert!(!made.markups[0].style.flat);

        // Centered where clicked, and pushed back onto the sheet near its edge.
        let p = t.placed(2, pos2(300.0, 300.0), vec2(612.0, 792.0));
        assert!(p.iter().all(|m| m.page == 2));
        let bb = p.iter().map(|m| m.bounds()).reduce(|a, b| a.union(b)).unwrap();
        assert_eq!(bb.center(), pos2(300.0, 300.0));
        assert_eq!(p[1].bounds().min - p[0].bounds().min, vec2(50.0, 20.0));
        let p = t.placed(0, pos2(5.0, 790.0), vec2(612.0, 792.0));
        let bb = p.iter().map(|m| m.bounds()).reduce(|a, b| a.union(b)).unwrap();
        assert_eq!(bb.min.x, 0.0);
        assert_eq!(bb.max.y, 792.0);
    }

    #[test]
    fn a_chest_it_cannot_read_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("greenline-chest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tools.json");
        let mut c = Chest::default();
        c.tools.push(make("One", &[rect(0.0, 0.0, None)]));
        c.save_to(&path).unwrap();
        let first = Chest::load_from(&path).tools;
        assert!(!first[0].id.is_empty() && first == Chest::load_from(&path).tools, "one from before counts: an id, the same each time");
        c.tools[0].id = first[0].id.clone();
        assert_eq!(first, c.tools);

        // One tool from a newer Greenline: the rest still load, and the file is kept before saving.
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        v["tools"].as_array_mut().unwrap().push(serde_json::json!({"name": "Later", "markups": [{"kind": {"Hologram": {}}}]}));
        std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        let mut c = Chest::load_from(&path);
        assert_eq!(c.tools.len(), 1);
        assert!(c.unread.is_some());
        c.save_to(&path).unwrap();
        assert!(std::fs::read_to_string(path.with_extension("json.bak")).unwrap().contains("Hologram"));
        assert!(c.unread.is_none());
        // A later copy goes beside it, not over it.
        std::fs::write(&path, b"[]").unwrap();
        keep_copy(&path).unwrap();
        assert!(std::fs::read_to_string(path.with_extension("json.bak")).unwrap().contains("Hologram"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".bak")).count(), 2);

        // Not JSON at all: nothing loads, and it's kept too.
        std::fs::write(&path, b"{oops").unwrap();
        let c = Chest::load_from(&path);
        assert!(c.tools.is_empty() && c.unread.is_some());
        assert!(matches("Typical sealant note", "SEAL note"));
        assert_eq!(unhex(&hex(&[0, 1, 254, 255])), Some(vec![0, 1, 254, 255]));
        assert_eq!(unhex("abc"), None);

        // A set to share, read back as the team's: named by its file; a missing picture counted.
        let mut t = make("Seal", &[rect(0.0, 0.0, None)]);
        t.id = "seal".into();
        t.count = Some(crate::annot::CountSet { sequence: true, prefix: "S".repeat(100), ..Default::default() });
        t.markups[0].kind = Kind::Image { rect: Rect::from_min_size(Pos2::ZERO, vec2(10.0, 10.0)), image: "00000000deadbeef.png".into(), name: "Seal".into() };
        let set = dir.join("Envelope.json");
        assert_eq!(write_set(&set, &[t.clone(), make("Box", &[rect(0.0, 0.0, None)])]).unwrap(), (1, None));
        let (sets, problems) = team_sets(&[set.clone()]);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].name, "Envelope");
        assert_eq!(sets[0].tools[0].count.as_ref().unwrap().prefix.len(), 40, "a label within reason");
        t.count.as_mut().unwrap().prefix = "S".repeat(40);
        assert_eq!(sets[0].tools[0], t, "its id and count kept");
        assert!(!sets[0].tools[1].id.is_empty(), "one without an id gets one from its file and name");
        // A picture that isn't what its name says is refused, not stored.
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&set).unwrap()).unwrap();
        v["images"] = serde_json::json!({"00000000deadbeef.png": "00ff"});
        std::fs::write(&set, serde_json::to_vec(&v).unwrap()).unwrap();
        let (sets, problems) = team_sets(&[set.clone()]);
        assert_eq!((sets.len(), problems.len()), (1, 2), "the picture, and the tool that uses it: {problems:?}");
        assert_eq!(sets[0].tools.len(), 1);
        // Out of reach: left out, and said.
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&set).unwrap()).unwrap();
        v["images"] = serde_json::json!({});
        v["tools"][1]["markups"][0]["kind"]["Rect"]["rect"]["max"]["x"] = serde_json::json!(1e30);
        std::fs::write(&set, serde_json::to_vec(&v).unwrap()).unwrap();
        let (sets, problems) = team_sets(&[set.clone()]);
        assert_eq!(sets[0].tools.len(), 1);
        assert!(problems[0].contains("\"Box\" left out"), "{problems:?}");
        // Nor a cloud far out (drawn, it would never finish), as a number or past what f32 holds, nor a giant note.
        for (field, value) in [("max", serde_json::json!({"x": 1e30, "y": 5.0})), ("max", serde_json::json!({"x": 1e39, "y": 5.0}))] {
            let mut w = v.clone();
            w["tools"][1]["markups"][0]["kind"] = serde_json::json!({"Cloud": {"rect": {"min": {"x": 0.0, "y": 0.0}, field: value}}});
            std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
            let (sets, problems) = team_sets(&[set.clone()]);
            assert_eq!((sets[0].tools.len(), problems.len()), (1, 1));
        }
        let mut w = v.clone();
        w["tools"][1]["markups"][0]["kind"] = serde_json::json!({"Text": {"pos": {"x": 0.0, "y": 0.0}, "box_w": 100.0, "text": "Big", "size": 20000.0}});
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 1);
        w["tools"][1]["markups"][0]["kind"]["Text"]["size"] = serde_json::json!(12.0);
        w["tools"][1]["markups"][0]["kind"]["Text"]["text"] = serde_json::json!("x".repeat(5000));
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 1);
        w["tools"][1]["markups"][0]["kind"]["Text"]["text"] = serde_json::json!("Fine");
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 2);
        // Hand-made with an erased area: placed without it.
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&set).unwrap()).unwrap();
        v["tools"][1]["markups"][0]["kind"]["Rect"]["rect"]["max"]["x"] = serde_json::json!(20.0);
        v["tools"][1]["markups"][0]["style"] = serde_json::json!({"erase": true});
        v["tools"][0]["markups"][0]["style"] = serde_json::json!({"flat": true});
        std::fs::write(&set, serde_json::to_vec(&v).unwrap()).unwrap();
        let (sets, _) = team_sets(&[set.clone()]);
        assert_eq!(sets[0].tools.len(), 1);
        assert!(!sets[0].tools[0].markups[0].style.flat);
        // Costly to draw, though small to write: a dense hatch, a dotted line type, past the team's budget.
        let mut w = v.clone();
        w["tools"][1]["markups"][0]["kind"] = serde_json::json!({"Rect": {"rect": {"min": {"x": 0.0, "y": 0.0}, "max": {"x": 5000.0, "y": 5000.0}}}});
        w["tools"][1]["markups"][0]["style"] = serde_json::json!({"hatch": {"pattern": {"name": "x", "tile": {"x": 1.0, "y": 1.0}, "line_width": 0.1, "lines": [[{"x": 0.0, "y": 0.0}, {"x": 1.0, "y": 1.0}]], "dots": []}, "scale": 1.0}});
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        let (sets, problems) = team_sets(&[set.clone()]);
        assert_eq!(sets[0].tools.len(), 1, "{problems:?}");
        // An ordinary one is kept: a 600 × 800 area at an 8-point tile.
        w["tools"][1]["markups"][0]["kind"]["Rect"]["rect"]["max"] = serde_json::json!({"x": 600.0, "y": 800.0});
        w["tools"][1]["markups"][0]["style"]["hatch"]["pattern"]["tile"] = serde_json::json!({"x": 8.0, "y": 8.0});
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        let (sets, problems) = team_sets(&[set.clone()]);
        assert_eq!(sets[0].tools.len(), 2, "{problems:?}");
        w["tools"][1]["markups"][0]["style"] = serde_json::json!({"line": {"name": "x", "scale_with_width": false, "lines": [{"offset": 0.0, "comps": [{"Dash": 1.0}, "Dot", "Dot", "Dot"]}]}});
        w["tools"][1]["markups"][0]["kind"] = serde_json::json!({"Line": {"a": {"x": 0.0, "y": 0.0}, "b": {"x": 20000.0, "y": 0.0}}});
        let mut lines = vec![];
        for _ in 0..9 {
            lines.push(serde_json::json!({"offset": 0.0, "comps": [{"Dash": 1.0}]}));
        }
        w["tools"][1]["markups"][0]["style"]["line"]["lines"] = serde_json::json!(lines);
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 1, "too many pattern lines");
        w["tools"][1]["markups"][0]["style"]["line"]["lines"] = serde_json::json!(lines[..2]);
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 2, "two are fine");
        // Each tool within its own budget, but not all of them together.
        let mut w = v.clone();
        w["tools"][1]["markups"][0]["kind"] = serde_json::json!({"Cloud": {"rect": {"min": {"x": 0.0, "y": 0.0}, "max": {"x": 19000.0, "y": 19000.0}}}});
        w["tools"][1]["markups"][0]["style"] = serde_json::json!({});
        let one = w["tools"][1].clone();
        w["tools"] = serde_json::json!(vec![one; 100]);
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        let (sets, problems) = team_sets(&[set.clone()]);
        assert!(!sets.is_empty() && sets[0].tools.len() < 100 && !problems.is_empty(), "{problems:?}");
        assert!(sets[0].tools.iter().map(|t| measured(t).unwrap()).sum::<f64>() <= MAX_TEAM_COST);
        // Tools each refused for the work of filling them: that work still counts for the team.
        let arc = |r: f32| (0..350).map(move |i| {
            let t = (i as f32 / 349.0) * 300f32.to_radians();
            serde_json::json!({"x": 400.0 + r * t.cos(), "y": 400.0 + r * t.sin()})
        });
        let mut pts: Vec<serde_json::Value> = arc(350.0).chain(arc(349.998).collect::<Vec<_>>().into_iter().rev()).collect();
        pts.rotate_left(1);
        let mut w = v.clone();
        w["tools"][1]["markups"][0]["kind"] = serde_json::json!({"Poly": {"pts": pts, "closed": true}});
        w["tools"][1]["markups"][0]["style"] = serde_json::json!({"fill": {"color": [1, 1, 1], "alpha": 100}});
        let one = w["tools"][1].clone();
        w["tools"] = serde_json::json!(vec![one; 200]);
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        let started = std::time::Instant::now();
        let (sets, problems) = team_sets(&[set.clone()]);
        assert!(sets.is_empty() && problems.iter().any(|p| p.contains("take too long")), "{problems:?}");
        assert!(started.elapsed().as_secs_f32() < 5.0, "{:?}", started.elapsed());
        std::fs::write(&set, serde_json::to_vec(&v).unwrap()).unwrap();
        // A negative dash or a far offset: not as a line type file has it.
        let mut w = v.clone();
        w["tools"][1]["markups"][0]["kind"] = serde_json::json!({"Rect": {"rect": {"min": {"x": 0.0, "y": 0.0}, "max": {"x": 20.0, "y": 10.0}}}});
        w["tools"][1]["markups"][0]["style"] = serde_json::json!({"line": {"name": "x", "scale_with_width": false, "lines": [{"offset": 0.0, "comps": [{"Dash": -1.0}, {"Space": 2.0}]}]}});
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 1, "negative dash");
        w["tools"][1]["markups"][0]["style"]["line"]["lines"][0] = serde_json::json!({"offset": 0.0, "comps": [{"Symbol": {"left": -19.0, "right": 0.0, "stretch": 1.0, "fill": false, "paths": []}}, {"Dash": 20.0}]});
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 1, "a symbol taking room backwards");
        w["tools"][1]["markups"][0]["style"]["line"]["lines"][0]["comps"][0]["Symbol"]["left"] = serde_json::json!(1.0);
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 2, "the same symbol the right way round");
        w["tools"][1]["markups"][0]["style"]["line"]["lines"][0] = serde_json::json!({"offset": 5000.0, "comps": [{"Dash": 1.0}]});
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 1, "far offset");
        // Many leaders to the box's corner from a wide box: drawn from their knees, weighed so.
        let mut wide = w.clone();
        let tips: Vec<serde_json::Value> = (0..300).map(|_| serde_json::json!({"x": 0.0, "y": 0.0})).collect();
        wide["tools"][1]["markups"][0]["kind"] = serde_json::json!({"Callout": {"anchor": {"x": 10000.0, "y": 20000.0}, "pos": {"x": 0.0, "y": 0.0}, "box_w": 20000.0, "text": "x", "size": 12.0, "leaders": tips}});
        wide["tools"][1]["markups"][0]["width"] = serde_json::json!(0.2);
        wide["tools"][1]["markups"][0]["style"]["line"]["lines"] = serde_json::json!([{"offset": 0.0, "comps": [{"Dash": 0.3}, {"Space": 0.3}]}]);
        std::fs::write(&set, serde_json::to_vec(&wide).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 1, "a fan of dashed leaders");
        wide["tools"][1]["markups"][0]["kind"]["Callout"]["leaders"] = serde_json::json!([{"x": 50.0, "y": 80.0}]);
        wide["tools"][1]["markups"][0]["kind"]["Callout"]["box_w"] = serde_json::json!(120.0);
        wide["tools"][1]["markups"][0]["kind"]["Callout"]["anchor"] = serde_json::json!({"x": 30.0, "y": 90.0});
        wide["tools"][1]["markups"][0]["style"]["line"]["lines"] = serde_json::json!([{"offset": 0.0, "comps": [{"Dash": 4.0}, {"Space": 2.0}]}]);
        std::fs::write(&set, serde_json::to_vec(&wide).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 2, "an ordinary dashed callout");
        // A tall box the estimate doesn't see, outlined in fine dots: measured as drawn, and left out.
        let mut tall = w.clone();
        tall["tools"][1]["markups"][0]["kind"] = serde_json::json!({"Callout": {"anchor": {"x": 10.0, "y": 10.0}, "pos": {"x": 0.0, "y": 0.0}, "box_w": 1.0, "text": "x", "size": 12.0, "leaders": []}});
        tall["tools"][1]["markups"][0]["width"] = serde_json::json!(0.2);
        tall["tools"][1]["markups"][0]["style"] = serde_json::json!({"box_h": 19000.0, "line": {"name": "x", "scale_with_width": false, "lines": [{"offset": 0.0, "comps": [{"Dash": 1.0}, {"Space": 1.0}, "Dot", "Dot", "Dot"]}, {"offset": 1.0, "comps": [{"Dash": 1.0}, {"Space": 1.0}, "Dot", "Dot", "Dot"]}, {"offset": 2.0, "comps": [{"Dash": 1.0}, {"Space": 1.0}, "Dot", "Dot", "Dot"]}, {"offset": 3.0, "comps": [{"Dash": 1.0}, {"Space": 1.0}, "Dot", "Dot", "Dot"]}]}});
        let t: Saved = serde_json::from_value(tall["tools"][1].clone()).unwrap();
        assert!(tool_cost(&t).is_some(), "cheap by the estimate");
        assert!(measured(&t).is_none(), "costly as drawn");
        std::fs::write(&set, serde_json::to_vec(&tall).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 1, "a tall dotted box");
        // Hatches past what clipping can take quickly, and a fill too big to cut into triangles.
        let hatch = |tile: (f32, f32)| {
            Some(crate::patterns::HatchFill {
                pattern: std::sync::Arc::new(crate::patterns::Hatch { name: "h".into(), tile: vec2(tile.0, tile.1), line_width: 0.1, lines: vec![[pos2(0.0, 0.0), pos2(1.0, 0.0)]], dots: vec![] }),
                scale: 1.0,
            })
        };
        let mut zig = rect(0.0, 0.0, None);
        zig.kind = Kind::Poly { pts: (0..1000).map(|i| pos2((i % 500) as f32 * 40.0, if i % 2 == 0 { 0.0 } else { 300.0 })).collect(), closed: true };
        zig.style.hatch = hatch((20000.0, 0.02));
        assert!(cost(&zig).is_none(), "a sliver of a tile");
        zig.style.hatch = hatch((8.0, 8.0));
        assert!(measured(&Saved { name: "z".into(), markups: vec![zig.clone()], ..Default::default() }).is_none(), "clipping too much: many strokes, many corners");
        let mut area = rect(0.0, 0.0, None);
        area.kind = Kind::Rect { rect: Rect::from_min_size(Pos2::ZERO, vec2(600.0, 800.0)) };
        area.style.hatch = hatch((8.0, 8.0));
        assert!(cost(&area).is_some() && measured(&Saved { name: "a".into(), markups: vec![area.clone()], ..Default::default() }).is_some(), "an ordinary hatched area");
        area.kind = Kind::Rect { rect: Rect::from_min_size(Pos2::ZERO, vec2(2448.0, 1584.0)) };
        assert!(cost(&area).is_some() && measured(&Saved { name: "a".into(), markups: vec![area.clone()], ..Default::default() }).is_some(), "a sheet-size hatched area");
        area.kind = Kind::Cloud { rect: Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0)) };
        assert!(cost(&area).is_some() && measured(&Saved { name: "a".into(), markups: vec![area.clone()], ..Default::default() }).is_some(), "a hatched cloud");
        area.kind = Kind::Cloud { rect: Rect::from_min_size(Pos2::ZERO, vec2(2448.0, 1584.0)) };
        assert!(cost(&area).is_some() && measured(&Saved { name: "a".into(), markups: vec![area.clone()], ..Default::default() }).is_some(), "a sheet-size hatched cloud");
        area.kind = Kind::Poly { pts: (0..300).map(|i| { let t = i as f32 / 300.0 * std::f32::consts::TAU; pos2(300.0 + 250.0 * t.cos(), 300.0 + 200.0 * t.sin()) }).collect(), closed: true };
        assert!(cost(&area).is_some() && measured(&Saved { name: "a".into(), markups: vec![area.clone()], ..Default::default() }).is_some(), "a hatched polygon of 300 corners");
        // Shapes whose clipping is slow for their size: cut short, and in good time.
        let started = std::time::Instant::now();
        let mut flat = rect(0.0, 0.0, None);
        flat.kind = Kind::Poly { pts: (0..1990).map(|i| pos2(i as f32 * 400.0 / 1990.0, (i % 2) as f32)).collect(), closed: true };
        flat.style.hatch = Some(crate::patterns::HatchFill {
            pattern: std::sync::Arc::new(crate::patterns::Hatch { name: "v".into(), tile: vec2(50.0, 1.0), line_width: 0.1, lines: (0..80).map(|k| [pos2(k as f32 / 80.0, 0.0), pos2(k as f32 / 80.0, 1.0)]).collect(), dots: vec![] }),
            scale: 1.0,
        });
        let (_, work, _) = weigh(&Saved { name: "f".into(), markups: vec![flat.clone()], ..Default::default() }, MAX_CLIPPING, MAX_FILL_WORK);
        assert!(work > 0.0 && work <= MAX_CLIPPING, "a flat zigzag: {work}");
        // (Another shape: the first is remembered, which costs nothing to draw again.)
        flat.kind = Kind::Poly { pts: (0..1990).map(|i| pos2(i as f32 * 401.0 / 1990.0, (i % 2) as f32)).collect(), closed: true };
        let (short, work, _) = weigh(&Saved { name: "f".into(), markups: vec![flat.clone()], ..Default::default() }, 1000.0, MAX_FILL_WORK);
        assert!(short.is_none() && work <= 1000.0, "cut short within what was left");
        flat.kind = Kind::Cloud { rect: Rect::from_min_max(pos2(7900.0, 60.0), pos2(0.0, 0.0)) };
        flat.style.hatch = hatch((20.0, 1.0));
        let _ = measured(&Saved { name: "f".into(), markups: vec![flat], ..Default::default() });
        assert!(started.elapsed().as_secs_f32() < 2.0, "{:?}", started.elapsed());
        let mut cloud = rect(0.0, 0.0, None);
        cloud.kind = Kind::Cloud { rect: Rect::from_min_size(Pos2::ZERO, vec2(19000.0, 19000.0)) };
        cloud.style.fill = Some(crate::annot::Fill { color: [1, 1, 1], alpha: 100 });
        assert!(measured(&Saved { name: "c".into(), markups: vec![cloud.clone()], ..Default::default() }).is_none(), "a fill of many thousand points");
        cloud.kind = Kind::Cloud { rect: Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0)) };
        assert!(measured(&Saved { name: "c".into(), markups: vec![cloud.clone()], ..Default::default() }).is_some(), "an ordinary filled cloud");
        // A hatch's outline is cut into triangles as its tint when zoomed out, fill or not.
        cloud.style.fill = None;
        cloud.kind = Kind::Cloud { rect: Rect::from_min_max(pos2(19000.0, 19000.0), Pos2::ZERO) };
        cloud.style.hatch = hatch((400.0, 400.0));
        assert!(measured(&Saved { name: "c".into(), markups: vec![cloud.clone()], ..Default::default() }).is_none(), "a hatch outline of many thousand points");
        cloud.kind = Kind::Cloud { rect: Rect::from_min_size(Pos2::ZERO, vec2(2448.0, 1584.0)) };
        assert!(measured(&Saved { name: "c".into(), markups: vec![cloud.clone()], ..Default::default() }).is_some(), "a hatched sheet-size cloud");
        cloud.style.hatch = None;
        cloud.style.fill = Some(crate::annot::Fill { color: [1, 1, 1], alpha: 100 });
        assert!(measured(&Saved { name: "c".into(), markups: vec![cloud.clone(); 4], ..Default::default() }).is_some(), "filled sheet-size clouds");
        // A thin crescent: few points, but cutting it into triangles takes about their cube.
        let arc = |r: f32| (0..1000).map(move |i| {
            let t = (i as f32 / 999.0) * 300f32.to_radians();
            pos2(400.0 + r * t.cos(), 400.0 + r * t.sin())
        });
        let mut pts: Vec<Pos2> = arc(350.0).chain(arc(349.998).collect::<Vec<_>>().into_iter().rev()).collect();
        pts.rotate_left(1);
        cloud.kind = Kind::Poly { pts, closed: true };
        let started = std::time::Instant::now();
        assert!(measured(&Saved { name: "c".into(), markups: vec![cloud], ..Default::default() }).is_none(), "a crescent");
        assert!(started.elapsed().as_secs_f32() < 1.0, "{:?}", started.elapsed());
        // A box of no width isn't one.
        tall["tools"][1]["markups"][0]["kind"]["Callout"]["box_w"] = serde_json::json!(-20000.0);
        let t: Saved = serde_json::from_value(tall["tools"][1].clone()).unwrap();
        assert!(tool_cost(&t).is_none());
        // A tiny shape whose dashes run far to its side: weighed by the offset path, not its own.
        let mut lines = vec![];
        for k in 0..8 {
            let comps: Vec<serde_json::Value> = (0..32).flat_map(|_| [serde_json::json!({"Dash": 0.05}), serde_json::json!({"Space": 0.05})]).collect();
            lines.push(serde_json::json!({"offset": if k % 2 == 0 { 100.0 } else { -100.0 }, "comps": comps}));
        }
        let mut tiny = w.clone();
        tiny["tools"][1]["markups"][0]["kind"] = serde_json::json!({"Rect": {"rect": {"min": {"x": 0.0, "y": 0.0}, "max": {"x": 0.01, "y": 0.01}}}});
        tiny["tools"][1]["markups"][0]["width"] = serde_json::json!(0.2);
        tiny["tools"][1]["markups"][0]["style"]["line"]["lines"] = serde_json::json!(lines);
        let one = tiny["tools"][1]["markups"][0].clone();
        tiny["tools"][1]["markups"] = serde_json::json!(vec![one; 20]);
        std::fs::write(&set, serde_json::to_vec(&tiny).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 1, "far-offset dashes on tiny shapes");
        for m in tiny["tools"][1]["markups"].as_array_mut().unwrap() {
            for l in m["style"]["line"]["lines"].as_array_mut().unwrap() {
                l["offset"] = serde_json::json!(0.0);
            }
        }
        std::fs::write(&set, serde_json::to_vec(&tiny).unwrap()).unwrap();
        assert_eq!(team_sets(&[set.clone()]).0[0].tools.len(), 2, "the same dashes on the line itself");
        w["tools"][1]["markups"][0]["style"]["line"]["lines"][0] = serde_json::json!({"offset": 2.0, "comps": [{"Dash": 4.0}, {"Space": 2.0}]});
        std::fs::write(&set, serde_json::to_vec(&w).unwrap()).unwrap();
        let (sets, problems) = team_sets(&[set.clone()]);
        assert_eq!(sets[0].tools.len(), 2, "an ordinary dashed line: {problems:?}");
        std::fs::write(&set, serde_json::to_vec(&v).unwrap()).unwrap();
        // Same name in two folders: told apart by folder.
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::copy(&set, dir.join("sub").join("Envelope.json")).unwrap();
        let (sets, _) = team_sets(&[set.clone(), dir.join("sub").join("Envelope.json")]);
        assert_eq!(sets[1].name, "sub/Envelope");
        // A folder named like a set isn't read.
        let (sets, problems) = team_sets(&[dir.join("sub")]);
        assert!(sets.is_empty() && problems.len() == 1);
        assert!(!matches("Typical sealant note", "seal flash"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
