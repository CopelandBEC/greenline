//! The tool chest: markups saved to be placed again in one click (a typical
//! note, a callout with its cloud, a titled detail tag), kept in
//! `<data dir>/tools.json` and listed in the Stamps pane and the command finder.
//! A tool's markups keep where they sit from each other, as "Copy to pages" does.

use crate::annot::{Annot, Kind};
use egui::{Pos2, Rect, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub name: String,
    /// On page 0, their bounds' top-left at the origin.
    pub markups: Vec<Annot>,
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
/// with the pictures they use. Returns how many pictures couldn't be read.
pub fn write_set(path: &Path, tools: &[Saved]) -> anyhow::Result<usize> {
    let mut images = BTreeMap::new();
    let mut missing = 0;
    for name in images_of(tools) {
        match crate::stamps::path(&name).and_then(|p| std::fs::read(p).ok()) {
            Some(bytes) => {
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
    Ok(missing)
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

/// The largest team set file read, and the most markups in one of its tools.
const MAX_SET_BYTES: u64 = 64 << 20;
const MAX_MARKUPS: usize = 2000;
/// The farthest any coordinate or length in a team tool may reach (points: a sheet is a few thousand).
const MAX_COORD: f64 = 20_000.0;
/// The largest side of a picture a team set may carry.
const MAX_PICTURE_SIDE: u32 = 6000;

/// Whether a tool from someone else's file is safe to draw: every number in
/// it finite and within reach, line widths and text sizes not vanishingly
/// small, and not too many markups.
pub fn sane(t: &Saved) -> bool {
    fn within(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Number(n) => n.as_f64().is_some_and(|x| x.is_finite() && x.abs() <= MAX_COORD),
            serde_json::Value::Array(a) => a.iter().all(within),
            serde_json::Value::Object(o) => o.values().all(within),
            _ => true,
        }
    }
    let small = |a: &Annot| {
        a.width < 0.0
            || match &a.kind {
                Kind::Callout { size, .. } | Kind::Text { size, .. } | Kind::Measure { size, .. } => *size < 1.0,
                _ => false,
            }
    };
    !t.markups.is_empty() && t.markups.len() <= MAX_MARKUPS && !t.markups.iter().any(small) && serde_json::to_value(&t.markups).is_ok_and(|v| within(&v))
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
    for f in files {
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
        let c = Chest::load_from(f);
        if let Some(why) = &c.unread {
            problems.push(why.clone());
        }
        for (name, data) in &c.images {
            // Already in the store under that name (it's named by its contents): nothing to do.
            if crate::stamps::path(name).is_some_and(|p| p.exists()) {
                continue;
            }
            let kept = unhex(data).ok_or_else(|| anyhow::anyhow!("not hex")).and_then(|b| {
                let (w, h) = image::ImageReader::new(std::io::Cursor::new(&b)).with_guessed_format()?.into_dimensions()?;
                if w.max(h) > MAX_PICTURE_SIDE {
                    anyhow::bail!("{w}×{h} pixels is too large");
                }
                crate::stamps::keep(name, &b)
            });
            if let Err(e) = kept {
                problems.push(format!("{}: picture {name}: {e}", f.display()));
            }
        }
        // As one's own are saved: no erased areas, nothing flattened or locked, only subject and comment.
        let mut tools = Vec::new();
        for t in &c.tools {
            let t = make(&t.name, &t.markups);
            if sane(&t) {
                tools.push(t);
            } else {
                problems.push(format!("{}: tool \"{}\" left out (empty, or out of reach)", f.display(), t.name));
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
    Saved { name: name.trim().to_string(), markups }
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
        assert_eq!(Chest::load_from(&path).tools, c.tools);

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
        t.markups[0].kind = Kind::Image { rect: Rect::from_min_size(Pos2::ZERO, vec2(10.0, 10.0)), image: "00000000deadbeef.png".into(), name: "Seal".into() };
        let set = dir.join("Envelope.json");
        assert_eq!(write_set(&set, &[t.clone(), make("Box", &[rect(0.0, 0.0, None)])]).unwrap(), 1);
        let (sets, problems) = team_sets(&[set.clone()]);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].name, "Envelope");
        assert_eq!(sets[0].tools[0], t);
        // A picture that isn't what its name says is refused, not stored.
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&set).unwrap()).unwrap();
        v["images"] = serde_json::json!({"00000000deadbeef.png": "00ff"});
        std::fs::write(&set, serde_json::to_vec(&v).unwrap()).unwrap();
        let (sets, problems) = team_sets(&[set.clone()]);
        assert_eq!((sets.len(), problems.len()), (1, 1));
        // Out of reach: left out, and said.
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&set).unwrap()).unwrap();
        v["images"] = serde_json::json!({});
        v["tools"][1]["markups"][0]["kind"]["Rect"]["rect"]["max"]["x"] = serde_json::json!(1e30);
        std::fs::write(&set, serde_json::to_vec(&v).unwrap()).unwrap();
        let (sets, problems) = team_sets(&[set.clone()]);
        assert_eq!(sets[0].tools.len(), 1);
        assert!(problems[0].contains("\"Box\" left out"), "{problems:?}");
        // Hand-made with an erased area: placed without it.
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&set).unwrap()).unwrap();
        v["tools"][1]["markups"][0]["kind"]["Rect"]["rect"]["max"]["x"] = serde_json::json!(20.0);
        v["tools"][1]["markups"][0]["style"] = serde_json::json!({"erase": true});
        v["tools"][0]["markups"][0]["style"] = serde_json::json!({"flat": true});
        std::fs::write(&set, serde_json::to_vec(&v).unwrap()).unwrap();
        let (sets, _) = team_sets(&[set.clone()]);
        assert_eq!(sets[0].tools.len(), 1);
        assert!(!sets[0].tools[0].markups[0].style.flat);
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
