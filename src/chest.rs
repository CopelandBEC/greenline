//! The tool chest: markups saved to be placed again in one click (a typical
//! note, a callout with its cloud, a titled detail tag), kept in
//! `<data dir>/tools.json` and listed in the Stamps pane and the command finder.
//! A tool's markups keep where they sit from each other, as "Copy to pages" does.

use crate::annot::{Annot, Kind};
use egui::{Pos2, Rect, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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
        let Ok(bytes) = std::fs::read(path) else { return Self::default() };
        let all = serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|v| v.get("tools").and_then(|t| t.as_array()).map(|t| t.len()));
        match serde_json::from_slice::<Chest>(&bytes) {
            Ok(mut c) => {
                if all.is_some_and(|n| n > c.tools.len()) {
                    c.unread = Some(format!("{} tool(s) in {} were made by a newer Greenline", all.unwrap_or(0) - c.tools.len(), path.display()));
                }
                c
            }
            Err(e) => Chest { tools: Vec::new(), unread: Some(format!("{}: {e}", path.display())), path: None },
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
        if self.unread.is_some() && path.exists() {
            std::fs::copy(path, path.with_extension("json.bak"))?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        self.unread = None;
        Ok(())
    }
}

/// `src` made into a tool: on page 0 at the origin, ids from 1, groups kept
/// together (renumbered), unlocked, with only their subject and comment.
pub fn make(name: &str, src: &[Annot]) -> Saved {
    let bb = src.iter().map(|a| a.bounds()).reduce(|a, b| a.union(b)).unwrap_or(Rect::NOTHING);
    let d = if bb.is_finite() { -bb.min.to_vec2() } else { Vec2::ZERO };
    let mut groups = HashMap::new();
    let markups = src
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let n = groups.len() as u64 + 1;
            let group = a.group.map(|g| *groups.entry(g).or_insert(n));
            let mut b = Annot { id: i as u64 + 1, page: 0, group, info: a.info.copied(), ..a.clone() };
            b.style.locked = false;
            // A measurement's value is read again from the scale where it's placed.
            if let Kind::Measure { name, value, .. } = &mut b.kind {
                name.clear();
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
    let Some(a) = src.first() else { return "Tool".into() };
    let subject = a.info.subject.trim();
    let base = if !subject.is_empty() {
        subject.to_string()
    } else if !a.text().trim().is_empty() {
        let line = a.text().trim().lines().next().unwrap_or("").trim();
        let mut s: String = line.chars().take(40).collect();
        if line.chars().count() > 40 {
            s.push('…');
        }
        s
    } else {
        a.revu_subject().to_string()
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

        // Not JSON at all: nothing loads, and it's kept too.
        std::fs::write(&path, b"{oops").unwrap();
        let c = Chest::load_from(&path);
        assert!(c.tools.is_empty() && c.unread.is_some());
        assert!(matches("Typical sealant note", "SEAL note"));
        assert!(!matches("Typical sealant note", "seal flash"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
