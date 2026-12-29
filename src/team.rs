//! The team folder (Help (F1) ▸ Settings): one shared folder, on a synced
//! drive say, that everyone at a firm points Greenline at, for what they share:
//!
//! - `Patterns/`: Bluebeam line type (.blx) and hatch (.bhx) files (subfolders too),
//! - `Templates/`: PDFs a new document can start from (subfolders as groups),
//! - `Stamps/`: PNG or JPEG seals, listed in the Stamps pane under Team,
//! - `words.txt`: words the spell check takes, one a line,
//! - `staff.txt`: who can be tagged in a reply (`@`), one a line: `Name <email>`,
//!   `Name, email` or just a name,
//! - `Tools/`: tool sets shared from the Stamps pane,
//! - `panel.json`: the team's tool panel (its buttons and lines, as the tool
//!   panel's Share… writes it), taken by whoever turns the panel on with no
//!   buttons yet or picks it, and followed until they change their own.
//!
//! Names are matched without regard to case. Nothing in it is ever written by
//! Greenline: it's read as it is, and a stamp placed from it is copied into
//! one's own image store, as an imported one is.

use std::path::{Path, PathBuf};

/// The folders and files read from a team folder.
pub const PATTERNS: &str = "Patterns";
pub const TEMPLATES: &str = "Templates";
pub const STAMPS: &str = "Stamps";
pub const WORDS: &str = "words.txt";
pub const STAFF: &str = "staff.txt";
pub const TOOLS: &str = "Tools";
pub const PANEL: &str = "panel.json";

/// The team's tool panel (`panel.json`), if it has one: `Err` says why it can't be read.
pub fn panel(team: Option<&Path>) -> Option<Result<crate::quickbar::Panel, String>> {
    let path = child(team?, PANEL)?;
    let read = || -> Result<crate::quickbar::Panel, String> {
        let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err("not a plain file".into());
        }
        let len = meta.len();
        // A panel is a few hundred bytes: anything much bigger isn't one.
        if len > 256 * 1024 {
            return Err("too big to be a tool panel".into());
        }
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let mut p: crate::quickbar::Panel = serde_json::from_slice(&bytes).map_err(|e| e.to_string().chars().take(200).collect::<String>())?;
        // Lines only before buttons it has (as Customize keeps them).
        let buttons = p.buttons.clone();
        if let Some(l) = p.lines.as_mut() {
            l.retain(|a| buttons.contains(a));
        }
        if p.buttons.is_empty() {
            return Err("it has no buttons this version knows".into());
        }
        Ok(p)
    };
    Some(read().map_err(|e| format!("{PANEL}: {e}")))
}

/// Someone on the staff list, to tag in a reply and write to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Person {
    pub name: String,
    pub email: String,
}

/// The team's staff list (`staff.txt`), in its order; `#` starts a comment line.
pub fn staff(team: Option<&Path>) -> Vec<Person> {
    let Some(b) = team.and_then(|t| child(t, STAFF)).and_then(|f| std::fs::read(f).ok()) else { return Vec::new() };
    let mut out: Vec<Person> = Vec::new();
    for l in text(&b).lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (name, email) = match l.split_once('<') {
            Some((n, e)) => (n.trim().trim_end_matches(',').trim(), e.trim_end_matches('>').trim()),
            None => match l.rsplit_once([',', '\t']).filter(|(_, e)| e.contains('@')) {
                Some((n, e)) => (n.trim(), e.trim()),
                None if l.contains('@') && !l.contains(' ') => ("", l),
                None => (l, ""),
            },
        };
        // An address alone: named for the part before the @.
        let name = if name.is_empty() { email.split('@').next().unwrap_or("") } else { name };
        if !name.is_empty() && !out.iter().any(|p| p.name.eq_ignore_ascii_case(name)) {
            out.push(Person { name: name.to_string(), email: email.to_string() });
        }
    }
    out
}

/// `dir`'s entry named `name`, whatever its case (`Stamps`, `stamps`), if it has one.
/// Spelt as it is on disk (so the same folder is named the same way on Windows too).
pub fn child(dir: &Path, name: &str) -> Option<PathBuf> {
    let found: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))).collect();
    // Two that differ only in case (on Linux): the one spelt as asked, else the first.
    found.iter().find(|p| p.file_name().is_some_and(|n| n == name)).or(found.first()).cloned()
}

/// Where line types and hatches are read from besides one's own: the team
/// folder's, then a library folder chosen before there was a team folder.
pub fn pattern_dirs(team: Option<&Path>, older: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = team.and_then(|t| child(t, PATTERNS)).into_iter().collect();
    out.extend(older.map(Path::to_path_buf).filter(|p| !out.contains(p)));
    out
}

/// Where templates are read from besides one's own (as `pattern_dirs`).
pub fn template_dirs(team: Option<&Path>, older: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = team.and_then(|t| child(t, TEMPLATES)).into_iter().collect();
    out.extend(older.map(Path::to_path_buf).filter(|p| !out.contains(p)));
    out
}

/// The team's words for the spell check.
pub fn words(team: Option<&Path>) -> Vec<String> {
    team.and_then(|t| child(t, WORDS))
        .and_then(|f| std::fs::read(f).ok())
        .map(|b| text(&b).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect())
        .unwrap_or_default()
}

/// A hand-edited text file as text: UTF-8 (a byte order mark dropped), UTF-16
/// with its mark (as Notepad can save it), else Windows-1252's letters as they read in Latin-1,
/// except its curly quotes and dashes.
fn text(b: &[u8]) -> String {
    match b {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        [0xFE, 0xFF, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        _ => match std::str::from_utf8(b) {
            Ok(s) => s.to_string(),
            Err(_) => b
                .iter()
                .map(|&c| match c {
                    0x91 | 0x92 => '\'',
                    0x93 | 0x94 => '"',
                    0x96 | 0x97 => '-',
                    c => c as char,
                })
                .collect(),
        },
    }
}

/// The team's stamp images (PNG, JPEG), by name; two levels down at most.
pub fn stamp_files(team: Option<&Path>) -> Vec<PathBuf> {
    let Some(dir) = team.and_then(|t| child(t, STAMPS)) else { return Vec::new() };
    let mut out = Vec::new();
    walk(&dir, 0, &mut out);
    out.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    out
}

/// The team's tool sets (`.json`, as Share… writes them), by name; two levels down at most.
pub fn tool_files(team: Option<&Path>) -> Vec<PathBuf> {
    let Some(dir) = team.and_then(|t| child(t, TOOLS)) else { return Vec::new() };
    let mut out = Vec::new();
    walk_ext(&dir, 0, &["json"], &mut out);
    out.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    walk_ext(dir, depth, &["png", "jpg", "jpeg"], out)
}

fn walk_ext(dir: &Path, depth: usize, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for p in rd.flatten().map(|e| e.path()) {
        if p.is_dir() {
            if depth < 1 {
                walk_ext(&p, depth + 1, exts, out);
            }
        } else if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
            // (A Mac's ._ files beside each picture on a shared drive, and the like.)
        } else if p.extension().is_some_and(|e| exts.contains(&e.to_string_lossy().to_lowercase().as_str())) {
            out.push(p);
        }
    }
}

/// What a team folder has, for Settings: line type and hatch files,
/// templates, stamps, and whether it has words.
pub fn summary(team: &Path) -> String {
    let count = |sub: &str, exts: &[&str]| -> usize {
        fn go(d: &Path, depth: usize, exts: &[&str]) -> usize {
            let Ok(rd) = std::fs::read_dir(d) else { return 0 };
            rd.flatten()
                .map(|e| e.path())
                .map(|p| {
                    if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                        0
                    } else if p.is_dir() {
                        if depth < 1 { go(&p, depth + 1, exts) } else { 0 }
                    } else {
                        usize::from(p.extension().is_some_and(|e| exts.contains(&e.to_string_lossy().to_lowercase().as_str())))
                    }
                })
                .sum()
        }
        child(team, sub).map_or(0, |d| go(&d, 0, exts))
    };
    if !team.is_dir() {
        return "Can't be read (is the drive connected?)".into();
    }
    let n = |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
    let words = words(Some(team)).len();
    let staff = staff(Some(team)).len();
    let panel = if panel(Some(team)).is_some_and(|p| p.is_ok()) { ", a tool panel" } else { "" };
    // (Counted as they're listed.)
    let templates = template_dirs(Some(team), None);
    format!(
        "{}, {}, {}, {}, {}, {} on the staff list{panel}",
        n(count(PATTERNS, &["blx", "bhx"]), "pattern file", "pattern files"),
        n(crate::templates::list(&templates).len(), "template", "templates"),
        n(stamp_files(Some(team)).len(), "stamp", "stamps"),
        n(tool_files(Some(team)).len(), "tool set", "tool sets"),
        n(words, "word", "words"),
        staff,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_team_folder_is_read_whatever_the_case_of_its_names() {
        let dir = std::env::temp_dir().join(format!("greenline-test-team-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("patterns/Hatches")).unwrap();
        std::fs::create_dir_all(dir.join("TEMPLATES")).unwrap();
        std::fs::create_dir_all(dir.join("Stamps/Washington")).unwrap();
        std::fs::write(dir.join("patterns/Hatches/Brick.bhx"), "").unwrap();
        std::fs::write(dir.join("TEMPLATES/Sketch.pdf"), "").unwrap();
        std::fs::write(dir.join("Stamps/Oregon seal.png"), "").unwrap();
        std::fs::write(dir.join("Stamps/Washington/Seal.JPG"), "").unwrap();
        std::fs::write(dir.join("Stamps/notes.txt"), "").unwrap();
        std::fs::write(dir.join("Words.txt"), b"\xEF\xBB\xBF# trade words\r\nCopelandBEC\r\n\r\nWRB\r\n").unwrap();
        std::fs::write(dir.join("Stamps/._Oregon seal.png"), "").unwrap();
        let older = PathBuf::from("/elsewhere");
        assert_eq!(pattern_dirs(Some(&dir), Some(&older)), [dir.join("patterns"), older.clone()]);
        assert_eq!(template_dirs(Some(&dir), None), [dir.join("TEMPLATES")]);
        assert_eq!(template_dirs(None, Some(&older)), [older]);
        assert_eq!(words(Some(&dir)), ["CopelandBEC", "WRB"]);
        let stamps: Vec<String> = stamp_files(Some(&dir)).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(stamps, ["Oregon seal.png", "Seal.JPG"]);
        assert_eq!(summary(&dir), "1 pattern file, 1 template, 2 stamps, 0 tool sets, 2 words, 0 on the staff list");
        std::fs::write(dir.join("Staff.txt"), "# CopelandBEC\nDerrick Jones <derrick@example.com>\nSean Smith, sean@example.com\nEdward\nmatt@example.com\nderrick jones\n").unwrap();
        let people: Vec<(&str, &str)> = vec![("Derrick Jones", "derrick@example.com"), ("Sean Smith", "sean@example.com"), ("Edward", ""), ("matt", "matt@example.com")];
        assert_eq!(staff(Some(&dir)).iter().map(|p| (p.name.as_str(), p.email.as_str())).collect::<Vec<_>>(), people);
        assert!(stamp_files(None).is_empty());
        // Saved as Windows-1252, curly apostrophe and all; or as UTF-16.
        assert_eq!(text(b"Owner\x92s rep"), "Owner's rep");
        assert_eq!(text(b"\xFF\xFEW\0R\0B\0"), "WRB");
        // The team's tool panel.
        assert!(panel(Some(&dir)).is_none());
        std::fs::write(dir.join("Panel.JSON"), r#"{"buttons":["select","pen","undo"],"lines":["undo"]}"#).unwrap();
        let p = panel(Some(&dir)).unwrap().unwrap();
        assert_eq!(p.buttons.len(), 3);
        assert!(summary(&dir).ends_with("on the staff list, a tool panel"), "{}", summary(&dir));
        std::fs::write(dir.join("Panel.JSON"), r#"{"buttons":["select","pen"],"lines":["undo","pen",null]}"#).unwrap();
        assert_eq!(panel(Some(&dir)).unwrap().unwrap().lines, Some(vec![crate::quickbar::Action::Pen]), "lines only before its buttons");
        std::fs::write(dir.join("Panel.JSON"), r#"{"buttons":["select"],"lines":null}"#).unwrap();
        assert_eq!(panel(Some(&dir)).unwrap().unwrap().lines, None);
        std::fs::write(dir.join("Panel.JSON"), r#"{"buttons":["teleport"]}"#).unwrap();
        assert!(panel(Some(&dir)).unwrap().is_err(), "nothing this version knows");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
