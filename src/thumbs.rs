//! Thumbnails kept on disk, and made in helper processes beside the app.
//!
//! The sidebar's and overview's thumbnails (`render::Layer::Thumb`) don't go
//! to the PDFium worker thread: a thread of their own looks each one up in
//! `<data dir>/thumbs/` first, so a document opened before shows its pages at
//! once, and has the rest made by a few `greenline-cli thumbs-helper`
//! processes side by side (PDFium can be bound only once per process and is
//! single-threaded, so more renders at once take more processes). A helper
//! writes the thumbnail into the cache and says so. Once the pages asked for
//! are done, the helpers go on through the rest of the document shown, so the
//! overview and the next open find them all. Without helpers (no greenline-cli
//! beside the app, or it won't start) thumbnails go to the worker as before,
//! and what it makes is kept on disk too.
//!
//! A thumbnail is filed under where its page comes from (`page_key`): the
//! source PDF (its path, size, modified time and last bytes, where a saved
//! PDF's cross-reference lands) and page, or an inserted PDF's stored copy
//! (named by its content) and page. Blank pages aren't kept. A changed file or
//! another arrangement of its pages so never finds a stale picture.

use crate::pages::{Layout, PageRef, Src};
use crate::render::{Keep, Layer, Req, Resp};
use egui::Vec2;
use image::ImageEncoder;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Goes into every key: a change to how thumbnails are made starts afresh.
const VERSION: u32 = 2;

/// The cache is trimmed to three quarters of this, oldest used first, when it grows past it.
const CAP: u64 = 160 << 20;

/// Thumbnails stored between checks of the cache's size.
const TRIM_EVERY: usize = 400;

pub fn dir() -> PathBuf {
    crate::sidecar::dir().join("thumbs")
}

/// Identifies the file at `path` as it is now: its path, size, modified time
/// and last 16 KiB (a PDF saved again, even in place, ends differently).
pub fn file_id(path: &Path) -> Option<u64> {
    let mut f = std::fs::File::open(path).ok()?;
    let meta = f.metadata().ok()?;
    let len = meta.len();
    let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    let tail = len.min(16 << 10);
    f.seek(SeekFrom::Start(len - tail)).ok()?;
    let mut b = Vec::with_capacity(tail as usize + 256);
    b.extend_from_slice(path.as_os_str().as_encoded_bytes());
    b.push(0);
    b.extend_from_slice(&len.to_le_bytes());
    b.extend_from_slice(&modified.to_le_bytes());
    f.take(tail).read_to_end(&mut b).ok()?;
    Some(crate::sidecar::fnv(&b))
}

/// Page `page` of the document arranged as `layout` (`pages::open`: pages past
/// the arrangement are source pages gained since), as far as its look goes:
/// without its id, or the name a PDF it was inserted from had.
fn page_ref(layout: Option<&Layout>, page: usize) -> PageRef {
    let source = |page| PageRef { id: 0, src: Src::Source { page }, rotate: 0 };
    let mut r = match layout {
        None => source(page),
        Some(l) => match l.pages.get(page) {
            Some(p) => PageRef { id: 0, ..p.clone() },
            None => source(l.source + (page - l.pages.len())),
        },
    };
    if let Src::File { name, .. } = &mut r.src {
        name.clear();
    }
    r
}

/// The key page `page` of the source PDF `file` (`file_id`), arranged as
/// `layout`, is kept under; none for a blank page. Everything the arrangement
/// says of the page goes into it (whatever it may come to say: a turn, say),
/// and for a source page the source's identity; an inserted PDF's stored copy
/// is named by its content already.
pub fn page_key(file: u64, layout: Option<&Layout>, page: usize) -> Option<u64> {
    let r = page_ref(layout, page);
    let mut b = format!("greenline thumbnail {VERSION} {} ", crate::render::THUMB_PX).into_bytes();
    match r.src {
        Src::Source { .. } => b.extend_from_slice(&file.to_le_bytes()),
        Src::File { .. } => {}
        Src::Blank { .. } => return None,
    }
    b.extend(serde_json::to_vec(&r).ok()?);
    Some(crate::sidecar::fnv(&b))
}

/// The file a thumbnail is kept in, in the cache folder `dir`.
pub fn file_for(dir: &Path, key: u64) -> PathBuf {
    dir.join(format!("{key:016x}.png"))
}

/// The thumbnail kept at `path`, if it's there, readable and `size` pixels.
/// It's marked used, to be kept longest.
pub fn load(path: &Path, size: [usize; 2]) -> Option<egui::ColorImage> {
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?.into_rgb8();
    if [img.width() as usize, img.height() as usize] != size {
        return None;
    }
    if let Ok(f) = std::fs::File::options().write(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
    Some(egui::ColorImage::from_rgb(size, img.as_raw()))
}

/// Keeps `image` at `path`: a PNG quickly compressed, written whole or not at all.
pub fn store(path: &Path, image: &egui::ColorImage) -> anyhow::Result<()> {
    let rgb: Vec<u8> = image.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new_with_quality(&mut png, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Adaptive).write_image(
        &rgb,
        image.size[0] as u32,
        image.size[1] as u32,
        image::ExtendedColorType::Rgb8,
    )?;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, &png).and_then(|_| std::fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

/// Brings the cache folder `dir` down to three quarters of `cap` bytes when
/// it's over, dropping the thumbnails used longest ago, and clears away
/// half-written files left by a process that stopped.
pub fn trim(dir: &Path, cap: u64) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let now = SystemTime::now();
    let mut files = Vec::new();
    let mut total = 0;
    for e in rd.flatten() {
        let Ok(m) = e.metadata() else { continue };
        if !m.is_file() {
            continue;
        }
        let used = m.modified().unwrap_or(UNIX_EPOCH);
        let path = e.path();
        if path.extension().is_some_and(|x| x == "tmp") {
            if now.duration_since(used).is_ok_and(|d| d > Duration::from_secs(3600)) {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        total += m.len();
        files.push((used, m.len(), path));
    }
    if total <= cap {
        return;
    }
    files.sort();
    for (_, len, path) in files {
        if total <= cap / 4 * 3 {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

// ---------------------------------------------------------------------------
// Helper processes

/// What a helper is asked, a line of JSON each on its standard input.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Job {
    /// Open the PDF at `path`, arranged as `layout` (`pages::open`).
    Open { path: PathBuf, layout: Option<Layout> },
    /// Make page `page`'s thumbnail and keep it at `out` (`store`).
    Render { page: usize, out: PathBuf },
    /// Let the document go.
    Close,
}

/// A helper's answer to `Job::Render`, a line of JSON on its standard output.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Done {
    pub page: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A helper's work (`greenline-cli thumbs-helper`): jobs from `input`, answers
/// to `output`, until `input` ends (the app has gone).
pub fn serve(input: impl BufRead, mut output: impl Write) -> anyhow::Result<()> {
    let pdfium = crate::pdf::pdfium()?;
    let mut doc: Result<(pdfium_render::prelude::PdfDocument, Vec<Vec2>), String> = Err("no document open".into());
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Job>(&line)? {
            Job::Open { path, layout } => {
                // The last one let go first.
                drop(std::mem::replace(&mut doc, Err("no document open".into())));
                doc = crate::pages::open(pdfium, &path, layout.as_ref())
                    .and_then(|d| Ok((crate::render::page_sizes(&d)?, d)))
                    .map(|(s, d)| (d, s))
                    .map_err(|e| e.to_string());
            }
            Job::Close => doc = Err("no document open".into()),
            Job::Render { page, out } => {
                let made = match &doc {
                    Err(e) => Err(e.clone()),
                    Ok((d, sizes)) => match sizes.get(page) {
                        None => Err(format!("no page {}", page + 1)),
                        Some(&s) => {
                            let (scale, size) = crate::render::thumb_size(s);
                            crate::render::render_region(d, page, scale, [0, 0], size).and_then(|img| store(&out, &img)).map_err(|e| e.to_string())
                        }
                    },
                };
                writeln!(output, "{}", serde_json::to_string(&Done { page, error: made.err() })?)?;
                output.flush()?;
            }
        }
    }
    Ok(())
}

/// greenline-cli, which the helpers run as: beside the app (or, for a test
/// program, a folder up). None when helpers are turned off (GREENLINE_THUMB_HELPERS=0).
fn helper_exe() -> Option<PathBuf> {
    if std::env::var_os("GREENLINE_THUMB_HELPERS").is_some_and(|v| v == "0") {
        return None;
    }
    // Named outright (tests: Cargo's build of it isn't beside their own program).
    if let Some(p) = std::env::var_os("GREENLINE_CLI").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let name = if cfg!(windows) { "greenline-cli.exe" } else { "greenline-cli" };
    let dir = exe.parent()?;
    [Some(dir.join(name)), dir.parent().map(|d| d.join(name))].into_iter().flatten().find(|p| p.is_file())
}

/// Helpers to run: the cores but one for the worker, at most four.
fn helper_count() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get()).saturating_sub(1).clamp(1, 4)
}

struct Helper {
    child: Child,
    stdin: ChildStdin,
    /// The document it has open, by generation.
    doc: Option<u64>,
    /// The page it's making (generation, page).
    job: Option<(u64, usize)>,
}

impl Helper {
    fn send(&mut self, job: &Job) -> bool {
        let line = serde_json::to_string(job).unwrap_or_default();
        writeln!(self.stdin, "{line}").and_then(|_| self.stdin.flush()).is_ok()
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------------------
// The app's side

pub enum Msg {
    /// A document the worker opened (or arranged anew) as `generation`, and its
    /// pages' sizes. `filled`: pages showing form fields filled in (`forms`),
    /// which only the worker's document has: neither kept nor made by helpers.
    Doc { generation: u64, path: PathBuf, layout: Option<Layout>, sizes: Vec<Vec2>, filled: std::collections::HashSet<usize> },
    Close { generation: u64 },
    /// A thumbnail the viewer asks for (`Req::Render` of `Layer::Thumb`).
    Want { generation: u64, view: u64, page: usize, scale: f32, size: [usize; 2] },
    /// A thumbnail the worker made and sent the viewer: to keep.
    Made { generation: u64, page: usize, image: Arc<egui::ColorImage> },
    /// A helper's answer.
    Done { helper: u64, done: Done },
    /// A helper stopped.
    Gone { helper: u64 },
    Quit,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    /// Not looked for yet.
    Unknown,
    /// Not in the cache.
    Missing,
    /// Being made by a helper.
    Busy,
    /// In the cache.
    Kept,
    /// Not kept (a blank page), or a helper couldn't make it: the worker makes it if wanted.
    Worker,
}

struct Doc {
    path: PathBuf,
    layout: Option<Layout>,
    /// `file_id` of the source; none if it can't be read (nothing is kept then).
    file: Option<u64>,
    /// Pages with form fields filled in: the worker's to make, each time.
    filled: std::collections::HashSet<usize>,
    state: Vec<State>,
}

impl Doc {
    fn key(&self, page: usize) -> Option<u64> {
        if self.filled.contains(&page) {
            return None;
        }
        page_key(self.file?, self.layout.as_ref(), page)
    }
}

struct Want {
    generation: u64,
    view: u64,
    page: usize,
    scale: f32,
    size: [usize; 2],
}

/// The thumbnail thread: answers `Msg::Want` from the cache, has helpers make
/// what's missing, and hands to the worker (`worker`) what they can't.
pub struct Thumbnailer {
    rx: mpsc::Receiver<Msg>,
    me: mpsc::Sender<Msg>,
    resp: mpsc::Sender<Resp>,
    worker: mpsc::Sender<Req>,
    keep: Arc<Mutex<Keep>>,
    ctx: egui::Context,
    dir: PathBuf,
    docs: HashMap<u64, Doc>,
    wants: Vec<Want>,
    helpers: HashMap<u64, Helper>,
    /// None once helpers can't be had.
    exe: Option<PathBuf>,
    spawned: usize,
    stored: usize,
}

impl Thumbnailer {
    /// Starts the thread; its messages go to the returned sender.
    pub fn spawn(resp: mpsc::Sender<Resp>, worker: mpsc::Sender<Req>, keep: Arc<Mutex<Keep>>, ctx: egui::Context) -> mpsc::Sender<Msg> {
        let (me, rx) = mpsc::channel();
        let t = Thumbnailer {
            rx,
            me: me.clone(),
            resp,
            worker,
            keep,
            ctx,
            dir: dir(),
            docs: HashMap::new(),
            wants: Vec::new(),
            helpers: HashMap::new(),
            exe: helper_exe(),
            spawned: 0,
            stored: 0,
        };
        let _ = std::thread::Builder::new().name("thumbnails".into()).spawn(move || t.run());
        me
    }

    fn run(mut self) {
        trim(&self.dir, CAP);
        loop {
            let Ok(m) = self.rx.recv() else { return };
            if !self.take(m) {
                return;
            }
            while let Ok(m) = self.rx.try_recv() {
                if !self.take(m) {
                    return;
                }
            }
            self.step();
        }
    }

    /// Takes in a message; false to stop.
    fn take(&mut self, m: Msg) -> bool {
        match m {
            Msg::Doc { generation, path, layout, sizes, filled } => {
                let file = file_id(&path);
                let state = vec![State::Unknown; sizes.len()];
                self.docs.insert(generation, Doc { path, layout, file, filled, state });
            }
            Msg::Close { generation } => {
                self.docs.remove(&generation);
                self.wants.retain(|w| w.generation != generation);
            }
            Msg::Want { generation, view, page, scale, size } => {
                self.wants.retain(|w| (w.generation, w.page) != (generation, page));
                self.wants.push(Want { generation, view, page, scale, size });
            }
            Msg::Made { generation, page, image } => {
                // The viewer has it from the worker.
                self.wants.retain(|w| (w.generation, w.page) != (generation, page));
                if let Some(d) = self.docs.get_mut(&generation) {
                    if let (Some(key), Some(st)) = (d.key(page), d.state.get(page).copied()) {
                        if st != State::Kept && st != State::Busy && store(&file_for(&self.dir, key), &image).is_ok() {
                            d.state[page] = State::Kept;
                            self.note_stored();
                        }
                    }
                }
            }
            Msg::Done { helper, done } => {
                let job = self.helpers.get_mut(&helper).and_then(|h| h.job.take());
                if let Some((generation, page)) = job.filter(|j| j.1 == done.page) {
                    if let Some(st) = self.docs.get_mut(&generation).and_then(|d| d.state.get_mut(page)) {
                        *st = if done.error.is_none() { State::Kept } else { State::Worker };
                    }
                    if done.error.is_none() {
                        self.note_stored();
                    }
                }
            }
            Msg::Gone { helper } => {
                if let Some(h) = self.helpers.remove(&helper) {
                    // The page it was on may be what stopped it: the worker's to make, if wanted.
                    if let Some((generation, page)) = h.job {
                        if let Some(st) = self.docs.get_mut(&generation).and_then(|d| d.state.get_mut(page)) {
                            *st = State::Worker;
                        }
                    }
                }
            }
            Msg::Quit => return false,
        }
        true
    }

    fn note_stored(&mut self) {
        self.stored += 1;
        if self.stored.is_multiple_of(TRIM_EVERY) {
            trim(&self.dir, CAP);
        }
    }

    /// Answers what's wanted from the cache, hands the worker what helpers
    /// can't make, and sets idle helpers going.
    fn step(&mut self) {
        let (shown, wanted) = {
            let k = self.keep.lock().unwrap();
            let wanted: Vec<bool> = self.wants.iter().map(|w| w.generation == k.thumbs_generation && k.thumbs.contains(&w.page)).collect();
            (k.thumbs_generation, wanted)
        };
        let mut it = wanted.into_iter();
        self.wants.retain(|_| it.next().unwrap_or(false));
        let mut wants = std::mem::take(&mut self.wants);
        wants.retain(|w| {
            // Not heard of yet: the worker is still opening it (pages just moved or turned). Kept for then.
            let Some(d) = self.docs.get_mut(&w.generation) else { return true };
            let (key, st) = (d.key(w.page), d.state.get(w.page).copied().unwrap_or(State::Worker));
            match (key, st) {
                (_, State::Busy) | (_, State::Missing) => true,
                (Some(key), State::Unknown | State::Kept) => match load(&file_for(&self.dir, key), w.size) {
                    Some(image) => {
                        d.state[w.page] = State::Kept;
                        let _ = self.resp.send(Resp::Rendered { generation: w.generation, view: w.view, page: w.page, scale: w.scale, origin: [0, 0], layer: Layer::Thumb, image: Arc::new(image), flat_key: 0 });
                        self.ctx.request_repaint();
                        false
                    }
                    None => {
                        // Made but not as wanted (another size): the worker's.
                        d.state[w.page] = if st == State::Kept { State::Worker } else { State::Missing };
                        true
                    }
                },
                _ => true,
            }
        });
        // To the worker: what helpers can't make.
        self.wants = wants;
        let no_helpers = !self.enough_helpers();
        let mut wants = std::mem::take(&mut self.wants);
        wants.retain(|w| {
            let Some(d) = self.docs.get(&w.generation) else { return true };
            let st = d.state.get(w.page).copied().unwrap_or(State::Worker);
            if st == State::Worker || st == State::Unknown || (st == State::Missing && no_helpers) {
                let _ = self.worker.send(Req::Render { generation: w.generation, view: w.view, page: w.page, scale: w.scale, origin: [0, 0], size: w.size, layer: Layer::Thumb, flat: Vec::new(), flat_key: 0 });
                return false;
            }
            true
        });
        self.wants = wants;
        // Idle helpers: the pages wanted first, in the order asked for, then the rest of the document shown.
        let idle: Vec<u64> = self.helpers.iter().filter(|(_, h)| h.job.is_none()).map(|(id, _)| *id).collect();
        for id in idle {
            let next = self.wants.iter().find(|w| self.docs.get(&w.generation).and_then(|d| d.state.get(w.page)) == Some(&State::Missing)).map(|w| (w.generation, w.page));
            let next = next.or_else(|| self.next_unmade(shown).map(|p| (shown, p)));
            let Some((generation, page)) = next else { break };
            self.give(id, generation, page);
        }
        // Nothing more to make: helpers let their documents go.
        if self.helpers.values().all(|h| h.job.is_none()) {
            for h in self.helpers.values_mut() {
                if h.doc.take().is_some() {
                    h.send(&Job::Close);
                }
            }
        }
    }

    /// Starts helpers if there's work for them and not enough running; false
    /// if there are none to be had.
    fn enough_helpers(&mut self) -> bool {
        let work = self.wants.iter().any(|w| self.docs.get(&w.generation).and_then(|d| d.state.get(w.page)) == Some(&State::Missing));
        let n = helper_count();
        // A helper that stops is replaced, a few times over.
        while work && self.helpers.len() < n && self.spawned < 3 * n {
            let Some(exe) = self.exe.clone() else { break };
            self.spawned += 1;
            match self.start(&exe) {
                Some(h) => {
                    self.helpers.insert(self.spawned as u64, h);
                }
                None => {
                    self.exe = None;
                }
            }
        }
        !self.helpers.is_empty()
    }

    fn start(&self, exe: &Path) -> Option<Helper> {
        let mut cmd = Command::new(exe);
        cmd.arg("thumbs-helper").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            // A console program: no window flashing up.
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().ok()?;
        let (stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
        let (id, tx) = (self.spawned as u64, self.me.clone());
        std::thread::Builder::new()
            .name("thumbnail helper".into())
            .spawn(move || {
                for line in std::io::BufReader::new(stdout).lines() {
                    let Some(done) = line.ok().and_then(|l| serde_json::from_str::<Done>(&l).ok()) else { break };
                    if tx.send(Msg::Done { helper: id, done }).is_err() {
                        return;
                    }
                }
                let _ = tx.send(Msg::Gone { helper: id });
            })
            .ok()?;
        Some(Helper { child, stdin, doc: None, job: None })
    }

    /// A page of document `generation` not looked for or made yet.
    fn next_unmade(&mut self, generation: u64) -> Option<usize> {
        let d = self.docs.get_mut(&generation)?;
        for page in 0..d.state.len() {
            match d.state[page] {
                State::Missing => return Some(page),
                State::Unknown => match d.key(page) {
                    Some(key) if file_for(&self.dir, key).is_file() => d.state[page] = State::Kept,
                    Some(_) => {
                        d.state[page] = State::Missing;
                        return Some(page);
                    }
                    None => d.state[page] = State::Worker,
                },
                _ => {}
            }
        }
        None
    }

    /// Has helper `id` make page `page` of document `generation`.
    fn give(&mut self, id: u64, generation: u64, page: usize) {
        let (Some(d), Some(h)) = (self.docs.get_mut(&generation), self.helpers.get_mut(&id)) else { return };
        let Some(key) = d.key(page) else { return };
        let mut ok = true;
        if h.doc != Some(generation) {
            ok = h.send(&Job::Open { path: d.path.clone(), layout: d.layout.clone() });
            h.doc = Some(generation);
        }
        ok = ok && h.send(&Job::Render { page, out: file_for(&self.dir, key) });
        if ok {
            h.job = Some((generation, page));
            d.state[page] = State::Busy;
        } else {
            // Its reader says it's gone soon enough; meanwhile it gets no more.
            h.job = Some((u64::MAX, usize::MAX));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::{insert_pages, move_pages, Layout};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("greenline-thumbs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn keys_follow_where_pages_come_from() {
        let l = Layout::identity(3);
        // The source's own order, with or without a layout, is the same pages.
        for p in 0..3 {
            assert_eq!(page_key(7, None, p), page_key(7, Some(&l), p));
        }
        assert_ne!(page_key(7, None, 0), page_key(7, None, 1));
        // Another file (or the same one changed) shares none.
        assert_ne!(page_key(7, None, 0), page_key(8, None, 0));
        // Moved: a page keeps its key wherever it goes.
        let moved = move_pages(&l, &[2], 0);
        assert_eq!(page_key(7, Some(&moved), 0), page_key(7, None, 2));
        assert_eq!(page_key(7, Some(&moved), 1), page_key(7, None, 0));
        // Inserted from another PDF: by its stored copy and page, whatever the source.
        let ins = insert_pages(&l, 1, vec![Src::File { file: "abc.pdf".into(), name: "x.pdf".into(), page: 4 }, Src::Blank { width: 10.0, height: 10.0 }]);
        assert_eq!(page_key(7, Some(&ins), 1), page_key(9, Some(&ins), 1));
        assert_ne!(page_key(7, Some(&ins), 1), page_key(7, None, 4));
        assert_eq!(page_key(7, Some(&ins), 2), None, "blank pages aren't kept");
        assert_eq!(page_key(7, Some(&ins), 3), page_key(7, None, 1));
        // Pages the source gained since it was arranged come after.
        assert_eq!(page_key(7, Some(&l), 4), page_key(7, None, 4));
        // A page's id, or the name of the PDF it was inserted from, doesn't change its look.
        let mut other = ins.clone();
        other.pages[1].id = 99;
        if let Src::File { name, .. } = &mut other.pages[1].src {
            *name = "renamed.pdf".into();
        }
        assert_eq!(page_key(7, Some(&other), 1), page_key(7, Some(&ins), 1));
        // A turned page is another look; turned back round, the same again.
        let turned = crate::pages::rotate_pages(&l, &[1], 90);
        assert_ne!(page_key(7, Some(&turned), 1), page_key(7, None, 1));
        assert_eq!(page_key(7, Some(&turned), 0), page_key(7, None, 0));
        assert_eq!(page_key(7, Some(&crate::pages::rotate_pages(&turned, &[1], 270)), 1), page_key(7, None, 1));
    }

    #[test]
    fn file_identity_changes_with_the_file() {
        let d = tmp("id");
        let f = d.join("a.pdf");
        std::fs::write(&f, b"%PDF-1.7 one").unwrap();
        let a = file_id(&f).unwrap();
        assert_eq!(file_id(&f), Some(a), "stable");
        // Same size and modified time, other content at the end.
        let t = std::fs::metadata(&f).unwrap().modified().unwrap();
        std::fs::write(&f, b"%PDF-1.7 two").unwrap();
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(t).unwrap();
        assert_ne!(file_id(&f), Some(a));
        // Same content elsewhere: another file.
        let g = d.join("b.pdf");
        std::fs::copy(&f, &g).unwrap();
        assert_ne!(file_id(&g), file_id(&f));
        assert_eq!(file_id(&d.join("missing.pdf")), None);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn stores_loads_and_trims() {
        let d = tmp("store");
        let img = egui::ColorImage::new([30, 20], (0..600).map(|i| egui::Color32::from_rgb(i as u8, 255 - i as u8, 9)).collect());
        let f = file_for(&d, 0xabc);
        store(&f, &img).unwrap();
        let back = load(&f, [30, 20]).unwrap();
        assert_eq!(back.pixels, img.pixels);
        assert!(load(&f, [20, 30]).is_none(), "another size is a miss");
        assert!(load(&file_for(&d, 1), [30, 20]).is_none());
        // Trimmed: the ones used longest ago go first.
        let len = std::fs::metadata(&f).unwrap().len();
        for k in 1..=4u64 {
            let p = file_for(&d, k);
            store(&p, &img).unwrap();
            let t = SystemTime::now() - Duration::from_secs(1000 - k);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        let stale = d.join("x.png.1.tmp");
        std::fs::write(&stale, b"half").unwrap();
        std::fs::File::options().write(true).open(&stale).unwrap().set_modified(SystemTime::now() - Duration::from_secs(7200)).unwrap();
        trim(&d, len * 4);
        assert!(!stale.exists());
        assert!(f.exists(), "just used");
        assert!(!file_for(&d, 1).exists() && !file_for(&d, 2).exists());
        assert!(file_for(&d, 3).exists() && file_for(&d, 4).exists());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn helper_jobs_read_as_written() {
        let l = Layout::identity(2);
        for job in [Job::Open { path: "/a b.pdf".into(), layout: Some(l) }, Job::Open { path: "c.pdf".into(), layout: None }, Job::Render { page: 3, out: "/t/x.png".into() }, Job::Close] {
            let line = serde_json::to_string(&job).unwrap();
            assert!(!line.contains('\n'));
            assert_eq!(serde_json::from_str::<Job>(&line).unwrap(), job);
        }
        assert_eq!(serde_json::to_string(&Done { page: 2, error: None }).unwrap(), r#"{"page":2}"#);
        assert_eq!(serde_json::from_str::<Done>(r#"{"page":2,"error":"no"}"#).unwrap(), Done { page: 2, error: Some("no".into()) });
    }

    /// A helper's loop in this process: a blank PDF's thumbnails made and kept,
    /// and each job answered in turn, errors included.
    #[test]
    fn helper_serves_jobs() {
        let d = tmp("serve");
        let pdf = d.join("blank.pdf");
        {
            let _turn = crate::render::tests::PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
            crate::render::create_blank(crate::render::tests::test_pdfium(), &pdf, egui::vec2(1224.0, 792.0), 2).unwrap();
        }
        let jobs = [
            Job::Render { page: 0, out: d.join("none.png") },
            Job::Open { path: pdf.clone(), layout: None },
            Job::Render { page: 1, out: d.join("1.png") },
            Job::Render { page: 5, out: d.join("5.png") },
            Job::Close,
        ];
        let input: String = jobs.iter().map(|j| serde_json::to_string(j).unwrap() + "\n").collect();
        let mut out = Vec::new();
        {
            let _turn = crate::render::tests::PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
            serve(input.as_bytes(), &mut out).unwrap();
        }
        let done: Vec<Done> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(done.len(), 3);
        assert!(done[0].error.is_some(), "nothing open yet");
        assert_eq!(done[1], Done { page: 1, error: None });
        assert!(done[2].error.is_some(), "no such page");
        let (_, size) = crate::render::thumb_size(egui::vec2(1224.0, 792.0));
        let img = load(&d.join("1.png"), size).unwrap();
        assert!(img.pixels.iter().all(|c| *c == egui::Color32::WHITE));
        std::fs::remove_dir_all(&d).ok();
    }
}
