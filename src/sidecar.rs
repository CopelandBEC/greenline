//! Autosaved markups, kept outside the PDF's folder (often a shared drive) in
//! ~/.local/share/greenline/<hash of the PDF path>.json.

use crate::annot::Annot;
use crate::measure::{Scale, Units};
use crate::pages::Layout;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, OnceLock};

#[derive(Serialize, Deserialize)]
pub struct Sidecar {
    pub pdf: PathBuf,
    pub annots: Vec<Annot>,
    /// Drawing scales set on its pages (files from before 1.5 have none).
    #[serde(default)]
    pub scales: Vec<Scale>,
    /// Proposed markups already taken in (`<batch>/<proposed id>:<markup id>`),
    /// so an accept retried after a half-finished one can't add them twice
    /// and the rest of their groups still join them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted: Vec<String>,
    /// The pages as arranged (moved, deleted, added); none for the PDF's own order.
    /// Markups and scales count pages in this order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<Layout>,
    /// Values typed into the PDF's own form fields, by full field name
    /// (the PDF itself is never changed: they're filled in as it's opened).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fields: crate::forms::Values,
    /// For an editable export opened as a document: what was last taken in
    /// from it (`carry::merge`), saved with the markups so the two never disagree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced: Option<crate::carry::Synced>,
}

/// ~/.local/share/greenline on Linux, %APPDATA%\\Greenline on Windows.
/// The first call moves the folder over from the app's old name (Redline);
/// if that fails (e.g. an old copy still has it open) the old folder is used.
pub fn dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        #[cfg(windows)]
        let (base, name, old) = (PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()), "Greenline", "Redline");
        #[cfg(not(windows))]
        let (base, name, old) = (
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")),
            "greenline",
            "redline",
        );
        let (dir, old) = (base.join(name), base.join(old));
        if !dir.exists() && old.is_dir() && std::fs::rename(&old, &dir).is_err() {
            return old;
        }
        dir
    })
    .clone()
}

/// FNV-1a: stable across Rust versions, unlike DefaultHasher.
pub fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn file_for(pdf: &Path) -> PathBuf {
    let h = fnv(pdf.as_os_str().as_encoded_bytes());
    let stem = pdf.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    dir().join(format!("{stem}-{h:016x}.json"))
}

pub fn load(pdf: &Path) -> anyhow::Result<Option<Sidecar>> {
    let f = file_for(pdf);
    if !f.exists() {
        return Ok(None);
    }
    load_file(&f).map(Some)
}

pub fn load_file(f: &Path) -> anyhow::Result<Sidecar> {
    Ok(serde_json::from_slice(&std::fs::read(f)?)?)
}

/// A tool's saved look: a markup made with it (`tool`, as the app names its
/// tools), whose color, width, fill, lines, ends, hatch and text settings new
/// ones take; its place and words aside.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct ToolDefault {
    pub tool: String,
    pub look: Annot,
}

/// Reads the saved defaults, skipping any this version can't (saved by a newer one).
fn lenient_defaults<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<ToolDefault>, D::Error> {
    let v: Vec<serde_json::Value> = Deserialize::deserialize(d)?;
    Ok(v.into_iter().filter_map(|x| serde_json::from_value(x).ok()).collect())
}

fn lenient_keys<'de, D: serde::Deserializer<'de>>(d: D) -> Result<std::collections::BTreeMap<String, String>, D::Error> {
    let v: serde_json::Value = Deserialize::deserialize(d)?;
    let known: Vec<String> = crate::quickbar::Action::ALL.into_iter().map(crate::keys::id).collect();
    Ok(v.as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
                .filter(|(k, v)| known.contains(k) && (v.is_empty() || crate::keys::Chord::parse(v).is_some_and(|c| crate::keys::kept(c).is_none())))
                .collect()
        })
        .unwrap_or_default())
}

/// Window preferences that persist across launches.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Prefs {
    pub show_sidebar: bool,
    pub show_markups: bool,
    pub show_stamps: bool,
    /// Name put on editable-export comments; empty = the account name.
    pub author: String,
    /// chrono format for the stamp panel's date.
    pub date_format: String,
    /// Light, dark, or follow the system.
    pub theme: egui::ThemePreference,
    /// How measurements read: feet-inches or metric.
    pub units: Units,
    /// Shared folder of Bluebeam line type (.blx) and hatch (.bhx) files, e.g. a firm's standards.
    pub pattern_dir: Option<PathBuf>,
    /// The tool panel's buttons, in order (picked in "Customize tool panel…").
    #[serde(deserialize_with = "crate::quickbar::lenient")]
    pub toolbar: Vec<crate::quickbar::Action>,
    /// The buttons on the tool panel a line comes before (`None`: wherever the kind of button changes).
    #[serde(default, deserialize_with = "crate::quickbar::lenient_some", skip_serializing_if = "Option::is_none")]
    pub toolbar_lines: Option<Vec<crate::quickbar::Action>>,
    /// The tool panel follows the team folder's (`panel.json`) while it's there, until changed.
    #[serde(default)]
    pub toolbar_team: bool,
    /// Whether the tool panel shows (off by default). Unset in prefs from before 2.3,
    /// whose bar showed whenever it had buttons: `App::new` keeps that.
    pub tool_panel: Option<bool>,
    /// Where the tool panel sits.
    pub tool_dock: crate::quickbar::Dock,
    /// Names beside the panel's icons.
    pub tool_names: bool,
    /// Where the floating panel was left (screen points, its top left).
    pub tool_float: Option<[f32; 2]>,
    /// Shared folder of document templates (PDFs a new document can start from).
    pub template_dir: Option<PathBuf>,
    /// The team folder (`team`): patterns, templates, stamps and words a firm shares.
    pub team_dir: Option<PathBuf>,
    /// Each tool's look as set from a markup (Set as default), kept from one launch to the next.
    #[serde(deserialize_with = "lenient_defaults")]
    pub tool_defaults: Vec<ToolDefault>,
    /// Keys changed in Settings (`keys`): a command's name (as `keys::id`
    /// writes it) to its key ("" for none). Read leniently: a key it can't read
    /// leaves that command as it comes.
    #[serde(deserialize_with = "lenient_keys")]
    pub keys: std::collections::BTreeMap<String, String>,
    /// Misspelled words underlined while typing a note.
    pub spellcheck: bool,
    /// Measuring and line tools catch the drawing's line ends and the
    /// markups' corners near the pointer (F8).
    pub snap: bool,
    /// Colors picked with the color menu's custom picker, latest first.
    pub recent_colors: Vec<[u8; 3]>,
    /// Whether split screen's two sides scroll together.
    pub split_sync: SplitSync,
    /// The properties popover kept open as a pane at the side.
    pub props_pinned: bool,
    /// How the markup list is sorted, and the details its rows show.
    #[serde(deserialize_with = "crate::filter::lenient_sort")]
    pub list_sort: crate::filter::Sort,
    pub list_cols: crate::filter::Columns,
    /// The wheel zooms, and scrolls with Ctrl (as in Revu); off: the other way round.
    pub wheel_zooms: bool,
    /// How far a turn of the wheel scrolls or zooms (1: the standard amount).
    pub wheel_speed: f32,
    /// How a document is shown when it opens.
    pub open_zoom: OpenZoom,
}

/// How a document is shown when it opens.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum OpenZoom {
    #[default]
    FitWidth,
    FitPage,
    ActualSize,
}

impl OpenZoom {
    pub const ALL: [OpenZoom; 3] = [OpenZoom::FitWidth, OpenZoom::FitPage, OpenZoom::ActualSize];
    pub fn name(self) -> &'static str {
        match self {
            OpenZoom::FitWidth => "Fit width",
            OpenZoom::FitPage => "Fit page",
            OpenZoom::ActualSize => "Actual size",
        }
    }
}

/// The wheel speed's range in Settings (`Prefs::wheel_speed`).
pub const WHEEL_SPEEDS: std::ops::RangeInclusive<f32> = 0.25..=3.0;

/// How split screen's two sides follow each other.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum SplitSync {
    /// Each side moves on its own.
    #[default]
    Off,
    /// Going to another page on one side goes to that page number on the other.
    Page,
    /// The same page, place and zoom on both sides (comparing two issues of a set).
    View,
}

impl SplitSync {
    pub const ALL: [SplitSync; 3] = [SplitSync::Off, SplitSync::Page, SplitSync::View];
    pub fn name(self) -> &'static str {
        match self {
            SplitSync::Off => "Off",
            SplitSync::Page => "Same page",
            SplitSync::View => "Same view",
        }
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            show_sidebar: true,
            show_markups: false,
            show_stamps: false,
            author: String::new(),
            date_format: "%m/%d/%Y".into(),
            theme: egui::ThemePreference::System,
            units: Units::Imperial,
            pattern_dir: None,
            toolbar: Vec::new(),
            toolbar_lines: None,
            toolbar_team: false,
            tool_panel: None,
            tool_dock: crate::quickbar::Dock::Left,
            tool_names: false,
            tool_float: None,
            recent_colors: Vec::new(),
            spellcheck: true,
            snap: true,
            template_dir: None,
            team_dir: None,
            tool_defaults: Vec::new(),
            keys: Default::default(),
            split_sync: SplitSync::Off,
            props_pinned: false,
            list_sort: Default::default(),
            list_cols: Default::default(),
            wheel_zooms: false,
            wheel_speed: 1.0,
            open_zoom: OpenZoom::FitWidth,
        }
    }
}

pub fn load_prefs() -> Prefs {
    let p: Prefs = std::fs::read(dir().join("prefs.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    p.settled()
}

impl Prefs {
    /// Prefs from before 2.3 showed "My toolbar" as a row under the toolbar whenever it
    /// had buttons: those keep it there, as the tool panel docked at the top.
    pub fn settled(mut self) -> Self {
        if self.tool_panel.is_none() {
            let on = !self.toolbar.is_empty();
            self.tool_panel = Some(on);
            if on {
                self.tool_dock = crate::quickbar::Dock::Top;
            }
        }
        self
    }
}

pub fn save_prefs(p: &Prefs) {
    let _ = std::fs::create_dir_all(dir());
    if let Ok(b) = serde_json::to_vec(p) {
        let _ = std::fs::write(dir().join("prefs.json"), b);
    }
}

/// Exclusive per-document lock so two windows can't overwrite each other's
/// markups. `Ok(None)` means another Greenline process holds it. Released when
/// the returned file is dropped or the process exits.
pub fn lock(pdf: &Path) -> anyhow::Result<Option<std::fs::File>> {
    std::fs::create_dir_all(dir())?;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(file_for(pdf).with_extension("lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

/// What's saved for a PDF that isn't there (moved, renamed or deleted since), in
/// words ("12 markups, 1 scale"), and when it was last saved. None if there's
/// nothing in it anyone would miss.
pub fn leftover(pdf: &Path) -> Option<(String, Option<std::time::SystemTime>)> {
    let some = |n: usize, one: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {one}s")),
    };
    let unread = || Some("saved work that can't be read".to_string());
    let mut parts: Vec<Option<String>> = match load(pdf) {
        Ok(None) => Vec::new(),
        Ok(Some(s)) => vec![
            some(s.annots.len(), "markup"),
            some(s.scales.len(), "scale"),
            s.pages.is_some().then(|| "page changes".to_string()),
            some(s.fields.len(), "form entry").map(|f| f.replace("entrys", "entries")),
        ],
        Err(_) => vec![unread()],
    };
    parts.push(match crate::proposals::load(pdf) {
        Ok(p) => some(p.count(), "proposed markup"),
        Err(_) => unread(),
    });
    let mut parts: Vec<String> = parts.into_iter().flatten().collect();
    parts.dedup();
    let when = [file_for(pdf), crate::proposals::file_for(pdf)].iter().filter_map(|f| crate::proposals::modified(f)).max();
    (!parts.is_empty()).then(|| (parts.join(", "), when))
}

/// A path claimed for a new document: its markups lock, and whatever was saved
/// for an earlier PDF there set aside (renamed, never deleted), so the new one
/// starts with none of it. Put back if the document isn't made (`Drop`).
pub struct Claim {
    /// (Where each file was, where it is now.)
    moved: Vec<(PathBuf, PathBuf)>,
    lock: Option<std::fs::File>,
}

impl Claim {
    /// `Ok(None)`: another window has that path open.
    pub fn take(pdf: &Path) -> anyhow::Result<Option<Self>> {
        let Some(l) = lock(pdf)? else { return Ok(None) };
        let mut claim = Self { moved: Vec::new(), lock: Some(l) };
        let at = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        for from in [file_for(pdf), crate::proposals::file_for(pdf)] {
            if !from.try_exists()? {
                continue;
            }
            // Never over one set aside earlier.
            let name = |n: u32| from.with_extension(if n == 1 { format!("json.before-new-{at}") } else { format!("json.before-new-{at}-{n}") });
            let to = (1..).map(name).find(|t| !t.exists()).unwrap();
            // (What's moved already goes back if this fails: `claim` is dropped.)
            std::fs::rename(&from, &to)?;
            claim.moved.push((from, to));
        }
        Ok(Some(claim))
    }

    /// The document is made: what was set aside stays there. Its lock, to open it with.
    pub fn made(mut self) -> Option<std::fs::File> {
        self.moved.clear();
        self.lock.take()
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        // (The lock, still held here, goes after.)
        for (from, to) in self.moved.drain(..) {
            if !from.exists() {
                let _ = std::fs::rename(to, from);
            }
        }
    }
}

/// Writes the markups file `f` for `pdf`.
#[allow(clippy::too_many_arguments)]
pub fn save_file(f: &Path, pdf: &Path, annots: &[Annot], scales: &[Scale], accepted: &[String], pages: Option<&Layout>, fields: &crate::forms::Values, synced: Option<&crate::carry::Synced>) -> anyhow::Result<()> {
    let s = Sidecar { pdf: pdf.to_path_buf(), annots: annots.to_vec(), scales: scales.to_vec(), accepted: accepted.to_vec(), pages: pages.cloned(), fields: fields.clone(), synced: synced.cloned() };
    write(f, &s)
}

fn write(f: &Path, s: &Sidecar) -> anyhow::Result<()> {
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    // Unique per write, so two can never share a temporary file.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = f.with_extension(format!("json.{}-{seq}.tmp", std::process::id()));
    let written = serde_json::to_vec(s).map_err(anyhow::Error::from).and_then(|b| Ok(std::fs::write(&tmp, b)?)).and_then(|_| Ok(std::fs::rename(&tmp, f)?));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// What the saver is asked to do.
enum Job {
    /// Write `file`; the result goes to `Saver::done` with `seq`.
    Later { file: PathBuf, sidecar: Sidecar, seq: u64 },
    /// Write `file` and answer straight away.
    Now { file: PathBuf, sidecar: Sidecar, reply: mpsc::Sender<Result<(), String>> },
    /// Answer once everything asked before is written.
    Flush(mpsc::Sender<()>),
}

/// Writes markups files on a thread of its own, in the order asked, so
/// autosaving never holds up the window (serialising and writing a big set's
/// markups, or a virus scanner looking at the file, can take a while).
pub struct Saver {
    tx: mpsc::Sender<Job>,
    /// Background saves done: the file, the number they were asked with, and how it went.
    pub done: mpsc::Receiver<(PathBuf, u64, Result<(), String>)>,
}

impl Saver {
    /// `wake` is called when a background save finishes (to repaint the window).
    pub fn spawn(wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        let (done_tx, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("autosave".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    let mut jobs: Vec<Job> = vec![first];
                    jobs.extend(rx.try_iter());
                    for (i, job) in jobs.iter().enumerate() {
                        match job {
                            Job::Later { file, sidecar, seq } => {
                                // A newer write of the same file already waiting makes this one moot.
                                let superseded = jobs[i + 1..].iter().any(|j| matches!(j, Job::Later { file: f, .. } | Job::Now { file: f, .. } if f == file));
                                let result = if superseded { Ok(()) } else { write(file, sidecar).map_err(|e| e.to_string()) };
                                if done_tx.send((file.clone(), *seq, result)).is_err() {
                                    return;
                                }
                                wake();
                            }
                            Job::Now { file, sidecar, reply } => {
                                let _ = reply.send(write(file, sidecar).map_err(|e| e.to_string()));
                            }
                            Job::Flush(reply) => {
                                let _ = reply.send(());
                            }
                        }
                    }
                }
            })
            .expect("autosave thread");
        Self { tx, done }
    }

    /// Writes in the background; the outcome arrives on `done` with `seq`.
    pub fn save_later(&self, file: PathBuf, sidecar: Sidecar, seq: u64) {
        let _ = self.tx.send(Job::Later { file, sidecar, seq });
    }

    /// Writes after any background saves still waiting, and returns how it went.
    pub fn save_now(&self, file: PathBuf, sidecar: Sidecar) -> anyhow::Result<()> {
        let (reply, rx) = mpsc::channel();
        self.tx.send(Job::Now { file, sidecar, reply }).map_err(|_| anyhow::anyhow!("autosave stopped"))?;
        rx.recv().map_err(|_| anyhow::anyhow!("autosave stopped"))?.map_err(anyhow::Error::msg)
    }

    /// Waits until every save asked for so far is written (before writing a file some other way).
    pub fn flush(&self) {
        let (reply, rx) = mpsc::channel();
        if self.tx.send(Job::Flush(reply)).is_ok() {
            let _ = rx.recv();
        }
    }
}
