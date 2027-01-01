//! Pages moved, deleted or added (blank, or taken from another PDF) without
//! touching the source PDF: the markups file keeps the arrangement as a list
//! of where each page comes from, and the viewer, the export and the command
//! line all open the document through `open`, which arranges a copy of the
//! source in memory. Markups and scales count pages in that arrangement.

use egui::{vec2, Vec2};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Where an arranged page comes from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "from", rename_all = "lowercase")]
pub enum Src {
    /// A page of the source PDF (from 0).
    Source { page: usize },
    /// A blank page of this size (points).
    Blank { width: f32, height: f32 },
    /// A page of another PDF, kept in `<data dir>/pages/` by content (`file`);
    /// `name` is its file name when it was inserted.
    File { file: String, name: String, page: usize },
}

/// One page of the arrangement. `id` tells two pages from the same place apart
/// (two blank pages), so markups follow their page from one arrangement to the next.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PageRef {
    pub id: u64,
    #[serde(flatten)]
    pub src: Src,
    /// Turned clockwise by this many degrees (0, 90, 180 or 270) from how its
    /// source shows it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotate: u16,
}

fn is_zero(v: &u16) -> bool {
    *v == 0
}

/// The pages of a document in their order.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Layout {
    /// Pages the source PDF had when arranged: pages it gains later (a reissued
    /// set) are added at the end.
    pub source: usize,
    pub pages: Vec<PageRef>,
}

/// Letter, for a page whose source is gone.
const MISSING: Vec2 = vec2(612.0, 792.0);

/// Ids for added pages start here, clear of the source pages' (their index).
const ADDED_IDS: u64 = 1 << 32;

impl Layout {
    /// The source's `n` pages in their own order.
    pub fn identity(n: usize) -> Self {
        Self { source: n, pages: (0..n).map(|i| PageRef { id: i as u64, src: Src::Source { page: i }, rotate: 0 }).collect() }
    }

    /// Whether this is just the source's pages in their own order.
    pub fn is_identity(&self) -> bool {
        self.pages.len() == self.source && self.pages.iter().enumerate().all(|(i, p)| p.src == Src::Source { page: i } && p.rotate == 0)
    }

    /// An id no page here has, nor any page added before (deleted since, or
    /// undone): ids go up with the clock, so a proposal made for a page that's
    /// gone can't pass for one made for a page added in its place.
    pub fn next_id(&self) -> u64 {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64);
        self.pages.iter().map(|p| p.id + 1).max().unwrap_or(0).max(ADDED_IDS + now)
    }

    /// Adds pages the source has gained since it was arranged (`n` pages now)
    /// at the end. True if any were.
    pub fn fit(&mut self, n: usize) -> bool {
        if n <= self.source {
            return false;
        }
        for (id, page) in (self.next_id()..).zip(self.source..n) {
            self.pages.push(PageRef { id, src: Src::Source { page }, rotate: 0 });
        }
        self.source = n;
        true
    }
}

/// Identifies an arrangement, so a proposal made for one isn't accepted into
/// another (0: the source's own order).
pub fn fingerprint(layout: Option<&Layout>) -> u64 {
    match layout {
        None => 0,
        Some(l) if l.is_identity() => 0,
        Some(l) => crate::sidecar::fnv(&serde_json::to_vec(&l.pages).unwrap_or_default()).max(1),
    }
}

/// Where each page of `old` is in `new` (`None`: deleted).
pub fn remap(old: &[PageRef], new: &[PageRef]) -> Vec<Option<usize>> {
    let mut at: HashMap<u64, Vec<(usize, &Src)>> = HashMap::new();
    for (i, p) in new.iter().enumerate() {
        at.entry(p.id).or_default().push((i, &p.src));
    }
    old.iter().map(|p| at.get(&p.id).and_then(|v| v.iter().find(|(_, s)| **s == p.src)).map(|(i, _)| *i)).collect()
}

/// `v` with the items at `moved` (indices, any order) taken out and put, in
/// their order, before the item that was at `before` (`len` for the end).
pub fn moved<T: Clone>(v: &[T], moved: &[usize], before: usize) -> Vec<T> {
    let set: HashSet<usize> = moved.iter().copied().filter(|&i| i < v.len()).collect();
    let mut taken: Vec<usize> = set.iter().copied().collect();
    taken.sort_unstable();
    let mut out = Vec::with_capacity(v.len());
    let mut put = false;
    for (i, p) in v.iter().enumerate() {
        if i == before {
            out.extend(taken.iter().map(|&k| v[k].clone()));
            put = true;
        }
        if !set.contains(&i) {
            out.push(p.clone());
        }
    }
    if !put {
        out.extend(taken.iter().map(|&k| v[k].clone()));
    }
    out
}

/// `v` without the items at `gone`.
pub fn without<T: Clone>(v: &[T], gone: &[usize]) -> Vec<T> {
    let set: HashSet<usize> = gone.iter().copied().collect();
    v.iter().enumerate().filter(|(i, _)| !set.contains(i)).map(|(_, p)| p.clone()).collect()
}

/// `layout` with the pages at `moved` put before the page at `before` (`moved`).
pub fn move_pages(layout: &Layout, moved_: &[usize], before: usize) -> Layout {
    Layout { source: layout.source, pages: moved(&layout.pages, moved_, before) }
}

/// `layout` with the pages at `turned` turned clockwise by `degrees` (a multiple of 90) more.
pub fn rotate_pages(layout: &Layout, turned: &[usize], degrees: i32) -> Layout {
    let mut l = layout.clone();
    for &i in turned {
        if let Some(p) = l.pages.get_mut(i) {
            p.rotate = (p.rotate as i32 + degrees).rem_euclid(360) as u16;
        }
    }
    l
}

/// `layout` without the pages at `gone`.
pub fn delete_pages(layout: &Layout, gone: &[usize]) -> Layout {
    Layout { source: layout.source, pages: without(&layout.pages, gone) }
}

/// `layout` with pages from `srcs` put before the page at `at` (`len` for the end).
pub fn insert_pages(layout: &Layout, at: usize, srcs: Vec<Src>) -> Layout {
    let mut id = layout.next_id();
    let new: Vec<PageRef> = srcs
        .into_iter()
        .map(|src| {
            id += 1;
            PageRef { id: id - 1, src, rotate: 0 }
        })
        .collect();
    let mut pages = layout.pages.clone();
    let at = at.min(pages.len());
    pages.splice(at..at, new);
    Layout { source: layout.source, pages }
}

/// Pages of a 1-based range list ("1-3, 7", or "all"/empty for every page)
/// in a document of `n` pages, from 0, in the order given.
pub fn parse_range(s: &str, n: usize) -> Result<Vec<usize>, String> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("all") {
        return Ok((0..n).collect());
    }
    let num = |t: &str| -> Result<usize, String> {
        let v: usize = t.trim().parse().map_err(|_| format!("\"{}\" isn't a page number", t.trim()))?;
        if v == 0 || v > n {
            return Err(format!("page {v} isn't there: the file has {n} pages"));
        }
        Ok(v - 1)
    };
    let mut out = Vec::new();
    for part in s.split(',').filter(|p| !p.trim().is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                let (a, b) = (num(a)?, num(b)?);
                if a <= b {
                    out.extend(a..=b);
                } else {
                    out.extend((b..=a).rev());
                }
            }
            None => out.push(num(part)?),
        }
    }
    Ok(out)
}

/// Pages (from 0) as a 1-based range list `parse_range` reads back
/// ("1-3, 7"), in page order.
pub fn range_text(pages: &[usize]) -> String {
    let mut v = pages.to_vec();
    v.sort_unstable();
    v.dedup();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < v.len() {
        let mut j = i;
        while j + 1 < v.len() && v[j + 1] == v[j] + 1 {
            j += 1;
        }
        out.push(if j == i { format!("{}", v[i] + 1) } else { format!("{}-{}", v[i] + 1, v[j] + 1) });
        i = j + 1;
    }
    out.join(", ")
}

/// Where PDFs pages were inserted from are kept.
pub fn dir() -> PathBuf {
    crate::sidecar::dir().join("pages")
}

/// Keeps a copy of the PDF at `path` for inserting its pages (by content, so
/// the same file is kept once); its stored name.
pub fn store(path: &Path) -> anyhow::Result<String> {
    let bytes = std::fs::read(path)?;
    let name = format!("{:016x}.pdf", crate::sidecar::fnv(&bytes));
    let f = dir().join(&name);
    if !f.exists() {
        std::fs::create_dir_all(dir())?;
        let tmp = f.with_extension(format!("pdf.{}.tmp", std::process::id()));
        std::fs::write(&tmp, &bytes).and_then(|_| std::fs::rename(&tmp, &f)).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })?;
    }
    Ok(name)
}

/// The source PDF arranged as `layout` (as it is, without one). Pages that
/// stay in their order are left where they are and the rest copied in, so
/// arranging is quick however big the set.
pub fn open<'a>(pdfium: &'a Pdfium, src: &Path, layout: Option<&Layout>) -> anyhow::Result<PdfDocument<'a>> {
    open_held(pdfium, &Held::open(src)?, layout)
}

/// `open`, read through `src` held open.
pub fn open_held<'a>(pdfium: &'a Pdfium, src: &Held, layout: Option<&Layout>) -> anyhow::Result<PdfDocument<'a>> {
    open_in(pdfium, src, layout, &dir())
}

/// A source PDF held open. Documents read through it (`open_held`, `open_page`)
/// read the file that was opened, even once another is put in its place, so a
/// document opened again later is the same one.
#[derive(Clone)]
pub struct Held {
    file: std::sync::Arc<std::fs::File>,
    path: PathBuf,
    /// The file with form fields filled in (`forms::fill`), read instead of it.
    filled: Option<std::sync::Arc<Vec<u8>>>,
    /// Replies to the markups it carries (`carry::replies_in`), once read.
    theirs: std::sync::Arc<std::sync::OnceLock<std::sync::Arc<std::collections::HashMap<String, String>>>>,
    /// Which pages have any annotations, in the file's page order (`None`: couldn't
    /// tell), once read: markups' annotations are looked for only there, as PDFium
    /// reads a page's whole drawing to show its annotations.
    annotated: std::sync::Arc<std::sync::OnceLock<Option<Vec<bool>>>>,
}

impl Held {
    pub fn open(path: &Path) -> anyhow::Result<Held> {
        let file = std::fs::File::open(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        Ok(Held { file: std::sync::Arc::new(file), path: path.to_path_buf(), filled: None, theirs: Default::default(), annotated: Default::default() })
    }

    /// The held file as it is, every byte.
    pub fn bytes(&self) -> anyhow::Result<Vec<u8>> {
        use std::io::Read;
        let len = self.file.metadata()?.len();
        let mut out = Vec::with_capacity(len as usize);
        At { file: self.file.clone(), pos: 0, len }.read_to_end(&mut out)?;
        Ok(out)
    }

    /// The same file read with `values` filled into its form fields (none: as it is).
    pub fn filled(&self, pdfium: &Pdfium, values: &crate::forms::Values) -> anyhow::Result<Held> {
        let filled = if values.is_empty() { None } else { Some(std::sync::Arc::new(filled(pdfium, self.bytes()?, values)?)) };
        Ok(Held { filled, theirs: Default::default(), annotated: Default::default(), ..self.clone() })
    }

    /// The document as Greenline shows it: stamps standing for markups it
    /// carries (`carry`) left out, as the markups are drawn instead.
    fn load<'a>(&self, pdfium: &'a Pdfium) -> anyhow::Result<PdfDocument<'a>> {
        let doc = self.load_whole(pdfium)?;
        let n = doc.pages().len() as usize;
        crate::carry::strip(&doc, &|token| self.theirs(token), &|i| self.may_annotate(i, n))?;
        Ok(doc)
    }

    /// Whether page `i` of the `n` PDFium found may have annotations: unless the file,
    /// read without its drawings, says it has none (its pages counted alike).
    fn may_annotate(&self, i: usize, n: usize) -> bool {
        let pages = self.annotated.get_or_init(|| {
            let bytes = match &self.filled {
                Some(b) => Ok(b.to_vec()),
                None => self.bytes(),
            };
            crate::carry::annotated_pages(&bytes.ok()?)
        });
        pages.as_ref().is_none_or(|p| p.len() != n || p[i])
    }

    /// The replies to the markups it carries, read from the file once.
    fn theirs(&self, token: &str) -> std::sync::Arc<std::collections::HashMap<String, String>> {
        self.theirs
            .get_or_init(|| {
                let bytes = match &self.filled {
                    Some(b) => Ok(b.to_vec()),
                    None => self.bytes(),
                };
                std::sync::Arc::new(bytes.map(|b| crate::carry::replies_in(&b, token)).unwrap_or_default())
            })
            .clone()
    }

    /// `load`, its form taken out (`forms::unform`): to copy pages from.
    fn load_unformed<'a>(&self, pdfium: &'a Pdfium) -> anyhow::Result<PdfDocument<'a>> {
        let bytes = match &self.filled {
            Some(b) => b.to_vec(),
            None => self.bytes()?,
        };
        let doc = pdfium.load_pdf_from_byte_vec(crate::forms::unform(bytes)?, None).map_err(|e| anyhow::anyhow!("{}: {e:?}", self.path.display()))?;
        // (Its widgets made stamps: pages with form fields have annotations still.)
        let n = doc.pages().len() as usize;
        crate::carry::strip(&doc, &|token| self.theirs(token), &|i| self.may_annotate(i, n))?;
        Ok(doc)
    }

    /// The document as the file has it.
    fn load_whole<'a>(&self, pdfium: &'a Pdfium) -> anyhow::Result<PdfDocument<'a>> {
        if let Some(b) = &self.filled {
            return pdfium.load_pdf_from_reader(std::io::Cursor::new(Shared(b.clone())), None).map_err(|e| anyhow::anyhow!("{}: {e:?}", self.path.display()));
        }
        let len = self.file.metadata()?.len();
        pdfium.load_pdf_from_reader(At { file: self.file.clone(), pos: 0, len }, None).map_err(|e| anyhow::anyhow!("{}: {e:?}", self.path.display()))
    }
}

/// `bytes` with `values` in its form fields, their looks drawn by PDFium and
/// written in, so a page copied out of the document (`arrange_in`), away from
/// its form, still shows them, as do readers that don't draw fields themselves.
fn filled(pdfium: &Pdfium, bytes: Vec<u8>, values: &crate::forms::Values) -> anyhow::Result<Vec<u8>> {
    let fields = crate::forms::read(&bytes)?;
    let bytes = crate::forms::fill(bytes, values)?;
    let doc = pdfium.load_pdf_from_byte_slice(&bytes, None).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    // PDFium makes a field's look as it draws it: a tiny drawing of each page
    // with a field filled in does.
    let pages: BTreeSet<usize> = fields.iter().filter(|f| values.contains_key(&f.name)).flat_map(|f| f.widgets.iter().map(|w| w.page)).collect();
    for p in pages {
        let page = doc.pages().get(p as PdfPageIndex)?;
        page.render_with_config(&PdfRenderConfig::new().set_fixed_size(4, 4).render_annotations(true).render_form_data(true))?;
    }
    let baked = doc.save_to_bytes().map_err(|e| anyhow::anyhow!("{e:?}"))?;
    drop(doc);
    Ok(baked)
}

/// Bytes shared with the `Held` they're from.
struct Shared(std::sync::Arc<Vec<u8>>);

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// A reader of a held file with a place of its own (readers of one file don't move each other's).
struct At {
    file: std::sync::Arc<std::fs::File>,
    pos: u64,
    len: u64,
}

impl std::io::Read for At {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(&*self.file, buf, self.pos)?;
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(&*self.file, buf, self.pos)?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl std::io::Seek for At {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        let pos = match to {
            std::io::SeekFrom::Start(p) => Some(p),
            std::io::SeekFrom::End(d) => self.len.checked_add_signed(d),
            std::io::SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        self.pos = pos.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek before the start"))?;
        Ok(self.pos)
    }
}

/// The markups the held file carries (`carry::read`), if any.
pub fn carried(pdfium: &Pdfium, src: &Held) -> Option<crate::carry::Carried> {
    let doc = src.load_whole(pdfium).ok()?;
    if !crate::carry::carries(&doc) {
        return None;
    }
    // The file itself too, for what its annotations say now (edited elsewhere).
    let mut bytes = Vec::new();
    let len = src.file.metadata().ok()?.len();
    let file = std::io::Read::read_to_end(&mut At { file: src.file.clone(), pos: 0, len }, &mut bytes).ok().map(|_| bytes);
    crate::carry::read(&doc, file.as_deref())
}

/// `open`, with inserted PDFs kept in `files`.
fn open_in<'a>(pdfium: &'a Pdfium, src: &Held, layout: Option<&Layout>, files_dir: &Path) -> anyhow::Result<PdfDocument<'a>> {
    let doc = arrange_in(pdfium, src, layout, files_dir)?;
    if let Some(l) = layout {
        turn_pages(&doc, l)?;
    }
    Ok(doc)
}

/// The page's rotation (PDFium's), `degrees` clockwise more.
fn turned(r: PdfPageRenderRotation, degrees: u16) -> PdfPageRenderRotation {
    let now = match r {
        PdfPageRenderRotation::None => 0,
        PdfPageRenderRotation::Degrees90 => 90,
        PdfPageRenderRotation::Degrees180 => 180,
        PdfPageRenderRotation::Degrees270 => 270,
    };
    match (now + degrees as u32) % 360 {
        90 => PdfPageRenderRotation::Degrees90,
        180 => PdfPageRenderRotation::Degrees180,
        270 => PdfPageRenderRotation::Degrees270,
        _ => PdfPageRenderRotation::None,
    }
}

/// `open`, for drawing just page `page` of the arrangement: only that page turned
/// as the layout says (turning every turned page costs time on a big set).
pub fn open_page<'a>(pdfium: &'a Pdfium, src: &Held, layout: Option<&Layout>, page: usize) -> anyhow::Result<PdfDocument<'a>> {
    open_page_in(pdfium, src, layout, page, &dir())
}

fn open_page_in<'a>(pdfium: &'a Pdfium, src: &Held, layout: Option<&Layout>, page: usize, files_dir: &Path) -> anyhow::Result<PdfDocument<'a>> {
    let doc = arrange_in(pdfium, src, layout, files_dir)?;
    if let Some(l) = layout {
        turn_pages_where(&doc, l, |t| t == page)?;
    }
    Ok(doc)
}

/// Turns the arranged pages of `doc` as `layout` says (counted as arranged).
fn turn_pages(doc: &PdfDocument, layout: &Layout) -> anyhow::Result<()> {
    turn_pages_where(doc, layout, |_| true)
}

fn turn_pages_where(doc: &PdfDocument, layout: &Layout, only: impl Fn(usize) -> bool) -> anyhow::Result<()> {
    for (t, p) in layout.pages.iter().enumerate().filter(|(t, p)| p.rotate % 360 != 0 && only(*t)) {
        if let Ok(mut page) = doc.pages().get(t as PdfPageIndex) {
            let r = turned(page.rotation()?, p.rotate);
            page.set_rotation(r);
        }
    }
    Ok(())
}

fn arrange_in<'a>(pdfium: &'a Pdfium, src: &Held, layout: Option<&Layout>, files_dir: &Path) -> anyhow::Result<PdfDocument<'a>> {
    let load = || src.load(pdfium);
    let doc = load()?;
    let Some(layout) = layout else { return Ok(doc) };
    let n = doc.pages().len() as usize;
    let mut layout = layout.clone();
    layout.fit(n);
    if layout.is_identity() {
        return Ok(doc);
    }
    // Source pages left where they are: the longest run of them already in order.
    let mut seen = HashSet::new();
    let order: Vec<(usize, usize)> = layout
        .pages
        .iter()
        .enumerate()
        .filter_map(|(t, p)| match p.src {
            Src::Source { page } if page < n && seen.insert(page) => Some((t, page)),
            _ => None,
        })
        .collect();
    let stay: HashSet<usize> = increasing(&order.iter().map(|o| o.1).collect::<Vec<_>>()).into_iter().map(|k| order[k].0).collect();
    let kept: HashSet<usize> = stay.iter().filter_map(|&t| match layout.pages[t].src {
        Src::Source { page } => Some(page),
        _ => None,
    }).collect();
    let has_form = doc.form().is_some();
    let mut doc = doc;
    for i in (0..n).rev() {
        if !kept.contains(&i) {
            doc.pages().get(i as PdfPageIndex)?.delete()?;
        }
    }
    let mut again: Option<PdfDocument> = None;
    let mut files: HashMap<String, Option<PdfDocument>> = HashMap::new();
    for (t, p) in layout.pages.iter().enumerate() {
        if stay.contains(&t) {
            continue;
        }
        let at = t as PdfPageIndex;
        let blank = |doc: &mut PdfDocument, s: Vec2| doc.pages_mut().create_page_at_index(PdfPagePaperSize::new_custom(PdfPoints::new(s.x), PdfPoints::new(s.y)), at).map(|_| ());
        match &p.src {
            Src::Source { page } if *page < n => {
                if again.is_none() {
                    // Pages with form fields come over without them (PDFium crashes on fields copied in).
                    again = Some(if has_form { src.load_unformed(pdfium)? } else { load()? });
                }
                let from = again.as_ref().unwrap();
                doc.pages_mut().copy_page_from_document(from, *page as PdfPageIndex, at)?;
            }
            Src::Source { .. } => blank(&mut doc, MISSING)?,
            Src::Blank { width, height } => blank(&mut doc, vec2(*width, *height))?,
            Src::File { file, page, .. } => {
                let from = files.entry(file.clone()).or_insert_with(|| {
                    let path = files_dir.join(file);
                    let d = pdfium.load_pdf_from_file(&path, None).ok()?;
                    if d.form().is_none() {
                        return Some(d);
                    }
                    drop(d);
                    let bytes = crate::forms::unform(std::fs::read(&path).ok()?).ok()?;
                    pdfium.load_pdf_from_byte_vec(bytes, None).ok()
                });
                match from {
                    Some(f) if (*page as PdfPageIndex) < f.pages().len() => doc.pages_mut().copy_page_from_document(f, *page as PdfPageIndex, at)?,
                    // Its stored copy is gone: a blank page keeps the rest in place.
                    _ => blank(&mut doc, MISSING)?,
                }
            }
        }
    }
    Ok(doc)
}

/// PDFium's own functions, for arranging a file to write (`arrange_file`):
/// the wrapper has no way to move a page.
static RAW: std::sync::OnceLock<Box<dyn PdfiumLibraryBindings>> = std::sync::OnceLock::new();

/// Binds PDFium at `lib` for this process (it can be only once): the wrapper,
/// and PDFium's functions as they are for `arrange_file`.
pub fn bind(lib: &Path) -> Result<Pdfium, PdfiumError> {
    let raw = Pdfium::bind_to_library(lib)?;
    let bindings = Pdfium::bind_to_library(lib)?;
    let _ = RAW.set(raw);
    Ok(Pdfium::new(bindings))
}

/// The source PDF arranged as `layout`, for writing out (an export, a smaller
/// copy): pages are moved, not copied as `open` does, so the PDF's own links
/// and bookmarks to them still lead there. Arranged, it's read from a file
/// written at `tmp`, returned for removing once the document is let go.
/// Markups it carries stay as they are (`carry`): an export takes them out itself.
/// With `values`, its form fields filled in (read from a filled copy written beside `tmp`).
pub fn open_to_write<'a>(pdfium: &'a Pdfium, src: &Path, layout: Option<&Layout>, values: &crate::forms::Values, tmp: &Path) -> anyhow::Result<(PdfDocument<'a>, Option<PathBuf>)> {
    if !values.is_empty() {
        let filled = tmp.with_extension("filled");
        std::fs::write(&filled, self::filled(pdfium, std::fs::read(src)?, values)?)?;
        let opened = open_to_write(pdfium, &filled, layout, &Default::default(), tmp);
        return match opened {
            // Arranged into a copy of its own: the filled one has done its work.
            Ok((doc, Some(arranged))) => {
                let _ = std::fs::remove_file(&filled);
                Ok((doc, Some(arranged)))
            }
            // Read from the filled copy: it goes once the document is let go.
            Ok((doc, None)) => Ok((doc, Some(filled))),
            Err(e) => {
                let _ = std::fs::remove_file(&filled);
                Err(e)
            }
        };
    }
    match layout.filter(|l| fingerprint(Some(l)) != 0) {
        None => Ok((Held::open(src)?.load_whole(pdfium)?, None)),
        Some(l) => {
            arrange_file(pdfium, src, l, tmp, &dir()).inspect_err(|_| {
                let _ = std::fs::remove_file(tmp);
            })?;
            let doc = pdfium.load_pdf_from_file(tmp, None).map_err(|e| anyhow::anyhow!("{e:?}"))?;
            Ok((doc, Some(tmp.to_path_buf())))
        }
    }
}

/// Files removed when this goes.
struct Gone<'a>(&'a mut Vec<PathBuf>);

impl Drop for Gone<'_> {
    fn drop(&mut self) {
        for f in self.0.iter() {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// A document opened through PDFium's own functions, closed when dropped.
struct RawDoc<'a>(&'a dyn PdfiumLibraryBindings, FPDF_DOCUMENT);

impl Drop for RawDoc<'_> {
    fn drop(&mut self) {
        unsafe { self.0.FPDF_CloseDocument(self.1) }
    }
}

fn raw_open<'a>(b: &'a dyn PdfiumLibraryBindings, path: &Path) -> Option<RawDoc<'a>> {
    let doc = unsafe { b.FPDF_LoadDocument(path.to_str()?, None) };
    (!doc.is_null()).then(|| RawDoc(b, doc))
}

/// Where PDFium writes a document: a file.
#[repr(C)]
struct Sink {
    // First, so PDFium's pointer to it is a pointer to the whole.
    write: FPDF_FILEWRITE,
    out: std::io::BufWriter<std::fs::File>,
    failed: bool,
}

unsafe extern "C" fn write_block(this: *mut FPDF_FILEWRITE, data: *const std::ffi::c_void, size: std::ffi::c_ulong) -> std::ffi::c_int {
    use std::io::Write;
    // SAFETY: `this` is the `write` field at the start of a live `Sink` (see `arrange_file`),
    // and PDFium hands over `size` bytes at `data`.
    let sink = unsafe { &mut *(this as *mut Sink) };
    let bytes = if size == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) } };
    match sink.out.write_all(bytes) {
        Ok(()) => 1,
        Err(_) => {
            sink.failed = true;
            0
        }
    }
}

/// Writes the source arranged as `layout` to `out`: pages added at the end,
/// then all moved into place at once and the rest deleted (inserted PDFs in `files_dir`).
fn arrange_file(pdfium: &Pdfium, src: &Path, layout: &Layout, out: &Path, files_dir: &Path) -> anyhow::Result<()> {
    use std::ffi::{c_int, c_ulong};
    let b: &dyn PdfiumLibraryBindings = RAW.get().map(|b| b.as_ref()).ok_or_else(|| anyhow::anyhow!("PDFium isn't loaded"))?;
    let doc = raw_open(b, src).ok_or_else(|| anyhow::anyhow!("{}: couldn't read it", src.display()))?;
    let n = unsafe { b.FPDF_GetPageCount(doc.1) }.max(0) as usize;
    let mut layout = layout.clone();
    layout.fit(n);
    // Each page's index in the document once everything is added at the end.
    let mut order: Vec<Option<c_int>> = vec![None; layout.pages.len()];
    let mut count = n;
    let mut used = HashSet::new();
    let failed = || anyhow::anyhow!("couldn't arrange the pages");
    // Pages from another document (or the source again), by document in order
    // first asked for: imported together, so resources they share (fonts,
    // images) come in once. (PDFium drops links among imported pages either way.)
    // By document (`None`: the source): the arranged position and page of each.
    type Wanted<'k> = Vec<(Option<&'k str>, Vec<(usize, usize)>)>;
    let mut wanted: Wanted = Vec::new();
    for (t, p) in layout.pages.iter().enumerate() {
        let (key, page) = match &p.src {
            Src::Source { page } if *page < n && used.insert(*page) => {
                order[t] = Some(*page as c_int);
                continue;
            }
            Src::Source { page } if *page < n => (None, *page),
            Src::File { file, page, .. } => (Some(file.as_str()), *page),
            _ => continue,
        };
        match wanted.iter_mut().find(|w| w.0 == key) {
            Some(w) => w.1.push((t, page)),
            None => wanted.push((key, vec![(t, page)])),
        }
    }
    // Copies of documents with a form, without it (`forms::unform`), removed when done.
    let mut unformed: Vec<PathBuf> = Vec::new();
    let _gone = Gone(&mut unformed);
    for (k, (key, pages)) in wanted.iter().enumerate() {
        let path = match key {
            None => src.to_path_buf(),
            Some(file) => files_dir.join(file),
        };
        let Some(mut from) = raw_open(b, &path) else { continue };
        // Pages with form fields come over without them: PDFium crashes on fields copied in.
        if unsafe { b.FPDF_GetFormType(from.1) } > 0 {
            drop(from);
            let copy = out.with_extension(format!("unformed{k}"));
            std::fs::write(&copy, crate::forms::unform(std::fs::read(&path)?)?)?;
            _gone.0.push(copy.clone());
            let Some(f) = raw_open(b, &copy) else { continue };
            from = f;
        }
        let there = unsafe { b.FPDF_GetPageCount(from.1) }.max(0) as usize;
        // Pages it lacks are made blank below.
        let pages: Vec<(usize, usize)> = pages.iter().copied().filter(|(_, pg)| *pg < there).collect();
        if pages.is_empty() {
            continue;
        }
        let idx: Vec<c_int> = pages.iter().map(|(_, pg)| *pg as c_int).collect();
        if !b.is_true(unsafe { b.FPDF_ImportPagesByIndex(doc.1, from.1, idx.as_ptr(), idx.len() as c_ulong, count as c_int) }) {
            return Err(failed());
        }
        for (t, _) in pages {
            order[t] = Some(count as c_int);
            count += 1;
        }
    }
    // Blank pages, and blanks for pages whose source is gone.
    for (t, p) in layout.pages.iter().enumerate() {
        if order[t].is_some() {
            continue;
        }
        let s = match &p.src {
            Src::Blank { width, height } => vec2(*width, *height),
            _ => MISSING,
        };
        let page = unsafe { b.FPDFPage_New(doc.1, count as c_int, s.x as f64, s.y as f64) };
        if page.is_null() {
            return Err(failed());
        }
        unsafe { b.FPDF_ClosePage(page) };
        order[t] = Some(count as c_int);
        count += 1;
    }
    let order: Vec<c_int> = order.into_iter().flatten().collect();
    if !order.is_empty() && !b.is_true(unsafe { b.FPDF_MovePages(doc.1, order.as_ptr(), order.len() as c_ulong, 0) }) {
        return Err(failed());
    }
    for i in (order.len()..count).rev() {
        unsafe { b.FPDFPage_Delete(doc.1, i as c_int) };
    }
    // Pages turned: their /Rotate turned on.
    for (t, p) in layout.pages.iter().enumerate().filter(|(_, p)| p.rotate % 360 != 0) {
        let page = unsafe { b.FPDF_LoadPage(doc.1, t as c_int) };
        if page.is_null() {
            return Err(failed());
        }
        let now = unsafe { b.FPDFPage_GetRotation(page) }.max(0);
        unsafe { b.FPDFPage_SetRotation(page, (now + (p.rotate / 90) as c_int) % 4) };
        unsafe { b.FPDF_ClosePage(page) };
    }
    let mut sink = Box::new(Sink { write: FPDF_FILEWRITE { version: 1, WriteBlock: Some(write_block) }, out: std::io::BufWriter::new(std::fs::File::create(out)?), failed: false });
    let saved = b.is_true(unsafe { b.FPDF_SaveAsCopy(doc.1, &mut sink.write, 0) });
    let flushed = std::io::Write::flush(&mut sink.out);
    if !saved || sink.failed {
        anyhow::bail!("couldn't write {}", out.display());
    }
    flushed?;
    drop(sink);
    // Pages of the source left out: their form fields and bookmarks go too,
    // which PDFium leaves behind (a field's value would still be in the file).
    let kept: HashSet<usize> = layout.pages.iter().filter_map(|p| match p.src {
        Src::Source { page } => Some(page),
        _ => None,
    }).collect();
    if (0..n).any(|p| !kept.contains(&p)) {
        // (If it can't be, nothing's written: what was left out would still be in the file.)
        let pruned = prune_dropped(&std::fs::read(out)?, &|b, p| looks(pdfium, b, p)).map_err(|e| anyhow::anyhow!("couldn't take the left-out pages' content out of the file: {e}"))?;
        if let Some(pruned) = pruned {
            std::fs::write(out, pruned)?;
        }
    }
    Ok(())
}

/// What a structure element's `/K` holds, as a list (`/K` may be one kid, an
/// array, or an array kept as an object of its own).
fn struct_kids(doc: &lopdf::Document, d: &lopdf::Dictionary) -> Vec<lopdf::Object> {
    use lopdf::Object;
    match d.get(b"K") {
        Ok(Object::Reference(r)) => match doc.get_object(*r) {
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![Object::Reference(*r)],
        },
        Ok(Object::Array(a)) => a.clone(),
        Ok(o) => vec![o.clone()],
        Err(_) => Vec::new(),
    }
}

/// Whether a dictionary in a structure tree is marked content or an object
/// reference (`/Type /MCR` or `/OBJR`), not an element.
fn content_ref(d: &lopdf::Dictionary) -> bool {
    matches!(d.get(b"Type").ok().and_then(|t| t.as_name().ok()), Some(b"MCR" | b"OBJR"))
}

/// Structure elements written straight into their parent's `/K` made objects of
/// their own (the same tree), so they can be told apart and changed by id.
fn struct_indirect(doc: &mut lopdf::Document, id: lopdf::ObjectId, seen: &mut HashSet<lopdf::ObjectId>, depth: usize) -> bool {
    use lopdf::Object;
    let Ok(d) = doc.get_dictionary(id) else { return false };
    let (k, held) = match d.get(b"K") {
        // An array of its own: changed where it is.
        Ok(Object::Reference(r)) => match doc.get_object(*r) {
            Ok(Object::Array(a)) => (a.clone(), Some(*r)),
            _ => (vec![Object::Reference(*r)], None),
        },
        Ok(Object::Array(a)) => (a.clone(), None),
        Ok(o) => (vec![o.clone()], None),
        Err(_) => return false,
    };
    let single = !matches!(doc.get_dictionary(id).ok().and_then(|d| d.get(b"K").ok()), Some(Object::Array(_))) && held.is_none();
    let mut changed = false;
    let mut kids = Vec::with_capacity(k.len());
    for kid in k {
        match kid {
            Object::Dictionary(e) if !content_ref(&e) && e.get(b"S").is_ok() => {
                changed = true;
                kids.push(Object::Reference(doc.add_object(Object::Dictionary(e))));
            }
            o => kids.push(o),
        }
    }
    if changed {
        match held {
            Some(r) => {
                doc.objects.insert(r, Object::Array(kids.clone()));
            }
            None => {
                let v = if single && kids.len() == 1 { kids[0].clone() } else { Object::Array(kids.clone()) };
                if let Ok(d) = doc.get_dictionary_mut(id) {
                    d.set("K", v);
                }
            }
        }
    }
    for kid in kids {
        if let Object::Reference(r) = kid {
            let element = doc.get_dictionary(r).is_ok_and(|d| !content_ref(d));
            if element && depth < 256 && seen.insert(r) {
                changed |= struct_indirect(doc, r, seen, depth + 1);
            }
        }
    }
    changed
}

/// Whether the structure element `id` (or the tree's root) and what's under it
/// lie on pages kept and on pages left out (any page an element or its marked
/// content names by `/Pg`, its own or the nearest above it, that `pages` doesn't
/// have): `(kept, left out)`. Those on left-out pages alone go into `wiped`, and
/// the objects (annotations, form XObjects) that marked content and object
/// references on left-out pages point at into `held`.
fn struct_pages(doc: &lopdf::Document, id: lopdf::ObjectId, pg: Option<lopdf::ObjectId>, pages: &HashSet<lopdf::ObjectId>, seen: &mut HashSet<lopdf::ObjectId>, wiped: &mut Vec<lopdf::ObjectId>, held: &mut Vec<lopdf::ObjectId>, unplaced: &mut Vec<lopdf::ObjectId>, depth: usize) -> (bool, bool) {
    use lopdf::Object;
    let Ok(d) = doc.get_dictionary(id) else { return (false, false) };
    let pg = d.get(b"Pg").ok().and_then(|o| o.as_reference().ok()).or(pg);
    let on = |pg: Option<lopdf::ObjectId>| pg.map_or((false, false), |p| (pages.contains(&p), !pages.contains(&p)));
    let mut at = (false, false);
    let mut add = |(k, l): (bool, bool)| at = (at.0 | k, at.1 | l);
    // Elements under it marking no content and naming no page: on its pages.
    let mut empty = Vec::new();
    // Marked content or an object (a link, a field) on its own page, or the element's.
    let content = |m: &lopdf::Dictionary, held: &mut Vec<lopdf::ObjectId>| {
        let where_ = on(m.get(b"Pg").ok().and_then(|o| o.as_reference().ok()).or(pg));
        if where_ == (false, true) {
            held.extend([&b"Obj"[..], b"Stm"].iter().filter_map(|k| m.get(k).ok().and_then(|o| o.as_reference().ok())));
        }
        where_
    };
    for k in struct_kids(doc, d) {
        match k {
            // Marked content on the element's page.
            Object::Integer(_) => add(on(pg)),
            Object::Dictionary(m) => add(content(&m, held)),
            Object::Reference(r) => match doc.get_dictionary(r) {
                Ok(m) if content_ref(m) => add(content(m, held)),
                Ok(_) if depth < 256 && seen.insert(r) => {
                    let mut under = Vec::new();
                    match struct_pages(doc, r, pg, pages, seen, wiped, held, &mut under, depth + 1) {
                        // With the empty ones under it.
                        (false, false) => empty.extend(std::iter::once(r).chain(under)),
                        a => add(a),
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    // (An element marking no content is on its own page, if it names one.)
    if !at.0 && !at.1 && d.get(b"Pg").is_ok() {
        at = on(pg);
    }
    match at {
        (false, true) => {
            wiped.push(id);
            wiped.extend(empty);
        }
        // Placed by the element above.
        (false, false) => unplaced.extend(empty),
        _ => {}
    }
    at
}

/// Every object reachable from `from`: up through `/Parent` (resources a page
/// takes from the page tree count), but not down a page tree node's `/Kids`
/// (to the other pages).
fn reachable(doc: &lopdf::Document, from: impl IntoIterator<Item = lopdf::ObjectId>) -> HashSet<lopdf::ObjectId> {
    use lopdf::Object;
    let mut seen: HashSet<lopdf::ObjectId> = HashSet::new();
    let mut stack: Vec<lopdf::ObjectId> = from.into_iter().collect();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Ok(o) = doc.get_object(id) else { continue };
        let mut todo = vec![o];
        while let Some(o) = todo.pop() {
            match o {
                Object::Reference(r) => stack.push(*r),
                Object::Array(a) => todo.extend(a.iter()),
                Object::Dictionary(d) => {
                    let node = matches!(d.get(b"Type").ok().and_then(|t| t.as_name().ok()), Some(b"Pages"));
                    todo.extend(d.iter().filter(|(k, _)| !(node && k.as_slice() == b"Kids")).map(|(_, v)| v));
                }
                Object::Stream(s) => todo.extend(s.dict.iter().map(|(_, v)| v)),
                _ => {}
            }
        }
    }
    seen
}

/// A resource dictionary: an object of its own, or written into the page or
/// form (by its id) that holds it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum ResAt {
    Obj(lopdf::ObjectId),
    In(lopdf::ObjectId),
}

/// What pages draw, gone through to find the pictures and forms they don't.
#[derive(Default)]
struct Drawn {
    /// Every picture, form and pattern drawn, by whichever name.
    ids: HashSet<lopdf::ObjectId>,
    /// Streams gone through (forms, patterns, glyphs, appearances), with the
    /// page resources they were drawn under, in the order they were met.
    streams: HashSet<(lopdf::ObjectId, Option<ResAt>, Option<ResAt>)>,
    met: Vec<(lopdf::ObjectId, Option<ResAt>, Option<ResAt>)>,
    /// Content operations and bytes read, for this page.
    ops: usize,
    bytes: usize,
    /// Something on this page couldn't be read through, or it went on too long.
    gave_up: bool,
}

const DRAWN_OPS: usize = 20_000_000;
const DRAWN_BYTES: usize = 256 << 20;

fn res_dict(doc: &lopdf::Document, at: ResAt) -> Option<&lopdf::Dictionary> {
    match at {
        ResAt::Obj(id) => doc.get_dictionary(id).ok(),
        ResAt::In(id) => {
            let holder = match doc.get_object(id).ok()? {
                lopdf::Object::Stream(s) => &s.dict,
                lopdf::Object::Dictionary(d) => d,
                _ => return None,
            };
            holder.get(b"Resources").ok()?.as_dict().ok()
        }
    }
}

/// The resources `holder` (object `id`) names, else `fallback`.
fn res_of(holder: &lopdf::Dictionary, id: lopdf::ObjectId, fallback: Option<ResAt>) -> Option<ResAt> {
    match holder.get(b"Resources") {
        Ok(lopdf::Object::Reference(r)) => Some(ResAt::Obj(*r)),
        Ok(lopdf::Object::Dictionary(_)) => Some(ResAt::In(id)),
        _ => fallback,
    }
}

fn deref_dict<'a>(doc: &'a lopdf::Document, o: &'a lopdf::Object) -> Option<&'a lopdf::Dictionary> {
    match o {
        lopdf::Object::Reference(r) => match doc.get_object(*r).ok()? {
            lopdf::Object::Dictionary(d) => Some(d),
            lopdf::Object::Stream(s) => Some(&s.dict),
            _ => None,
        },
        lopdf::Object::Dictionary(d) => Some(d),
        _ => None,
    }
}

/// A resource dictionary's sub-dictionary (`/XObject`, `/Pattern`, …).
fn res_sub<'a>(doc: &'a lopdf::Document, res: &'a lopdf::Dictionary, kind: &[u8]) -> Option<&'a lopdf::Dictionary> {
    deref_dict(doc, res.get(kind).ok()?)
}

/// Goes through `content` drawn with `res` (and the page's `page` resources,
/// which PDFium falls back on): the pictures and forms it draws, the patterns
/// it fills with, the soft masks it sets, and what its Type 3 fonts' glyphs draw.
fn draw_through(doc: &lopdf::Document, content: Option<Vec<u8>>, res: Option<ResAt>, page: Option<ResAt>, drawn: &mut Drawn, depth: usize) {
    // (Strictly: a stream read only part way could hide what the rest draws.)
    let ops = content.filter(|c| {
        drawn.bytes += c.len();
        drawn.bytes <= DRAWN_BYTES
    });
    let Some(content) = ops.filter(|_| depth < 32) else {
        drawn.gave_up = true;
        return;
    };
    let ops = match lopdf::content::Content::decode_strict(&content) {
        Ok(c) => c.operations,
        // As far as it reads, then: what it names is drawn, though maybe not all that is.
        Err(_) => {
            drawn.gave_up = true;
            crate::redact::operations(&content)
        }
    };
    drawn.ops += ops.len();
    if drawn.ops > DRAWN_OPS {
        drawn.gave_up = true;
        return;
    }
    let dicts: Vec<ResAt> = res.into_iter().chain(page.filter(|p| Some(*p) != res)).collect();
    // (Each name once: a page may set one thousands of times.)
    let mut said: HashSet<(&[u8], &[u8])> = HashSet::new();
    for op in &ops {
        let kind: &[u8] = match op.operator.as_str() {
            "Do" => b"XObject",
            "scn" | "SCN" => b"Pattern",
            "gs" => b"ExtGState",
            "Tf" => b"Font",
            _ => continue,
        };
        // (PDFium takes the last operand; a font's is before its size.)
        let last = if kind == b"Font" { op.operands.iter().rev().find(|o| matches!(o, lopdf::Object::Name(_))) } else { op.operands.last() };
        let name = match last {
            Some(lopdf::Object::Name(n)) => n.as_slice(),
            // (Not a name: can't say what PDFium makes of it.)
            Some(_) if kind == b"XObject" => {
                drawn.gave_up = true;
                return;
            }
            _ => continue,
        };
        if dicts.is_empty() && kind == b"XObject" {
            // Drawing from nothing known: can't say what it used.
            drawn.gave_up = true;
            return;
        }
        if !said.insert((kind, name)) {
            continue;
        }
        // (Its own, or the page's where it has none, as PDFium looks them up.)
        let found = dicts.iter().find_map(|&r| Some((r, res_dict(doc, r).and_then(|d| res_sub(doc, d, kind)).and_then(|x| x.get(name).ok())?)));
        if let Some((r, v)) = found {
            match kind {
                b"Font" => font_through(doc, v, r, page, drawn, depth + 1),
                b"ExtGState" => {
                    let Some(gs) = deref_dict(doc, v) else { continue };
                    if let Some(id) = gs.get(b"SMask").ok().and_then(|m| deref_dict(doc, m)).and_then(|m| m.get(b"G").ok()).and_then(|g| g.as_reference().ok()) {
                        stream_through(doc, id, Some(r), page, drawn, depth + 1);
                    }
                    if let Some(f) = gs.get(b"Font").ok().and_then(|f| doc.dereference(f).ok()).and_then(|(_, f)| f.as_array().ok()).and_then(|f| f.first()) {
                        font_through(doc, f, r, page, drawn, depth + 1);
                    }
                }
                _ => {
                    if let Ok(id) = v.as_reference() {
                        stream_through(doc, id, Some(r), page, drawn, depth + 1);
                    }
                }
            }
        }
    }
}

/// What a Type 3 font's glyphs draw, used or not (it only keeps more).
fn font_through(doc: &lopdf::Document, f: &lopdf::Object, r: ResAt, page: Option<ResAt>, drawn: &mut Drawn, depth: usize) {
    let Some(font) = deref_dict(doc, f) else { return };
    if font.get(b"Subtype").ok().and_then(|t| t.as_name().ok()) != Some(b"Type3") {
        return;
    }
    // A font of its own names its resources by itself; one written in can't be told apart, so neither can its glyphs'.
    let own = match (f.as_reference().ok(), font.get(b"Resources")) {
        (_, Ok(lopdf::Object::Reference(fr))) => Some(ResAt::Obj(*fr)),
        (Some(id), Ok(lopdf::Object::Dictionary(_))) => Some(ResAt::In(id)),
        (None, Ok(lopdf::Object::Dictionary(_))) => {
            drawn.gave_up = true;
            return;
        }
        // (None: drawn with the page's, as PDFium does, and the dictionary it's in.)
        _ => Some(r),
    };
    let Some(procs) = font.get(b"CharProcs").ok().and_then(|p| deref_dict(doc, p)) else { return };
    for id in procs.iter().filter_map(|(_, g)| g.as_reference().ok()) {
        stream_through(doc, id, own, page, drawn, depth);
    }
}

/// A form, pattern, glyph or appearance stream `id`, if it has content,
/// gone through with its own resources, else `fallback`.
fn stream_through(doc: &lopdf::Document, id: lopdf::ObjectId, fallback: Option<ResAt>, page: Option<ResAt>, drawn: &mut Drawn, depth: usize) {
    let Ok(s) = doc.get_object(id).and_then(|o| o.as_stream()) else { return };
    drawn.ids.insert(id);
    // (Images have no content of their own, only masks.)
    if s.dict.get(b"Subtype").ok().and_then(|t| t.as_name().ok()) == Some(b"Image") {
        drawn.ids.extend([&b"SMask"[..], b"Mask"].iter().filter_map(|k| s.dict.get(k).ok()?.as_reference().ok()));
        return;
    }
    let res = res_of(&s.dict, id, fallback);
    // (One with resources of its own, a title block on every sheet, is read once,
    // whichever page draws it: the page's matter only to what it doesn't name itself.)
    let under = if res_of(&s.dict, id, None).is_some() { None } else { page };
    if !drawn.streams.insert((id, res, under)) {
        return;
    }
    drawn.met.push((id, res, under));
    draw_through(doc, s.get_plain_content_with_limit(DRAWN_BYTES).ok(), res, page, drawn, depth);
}

/// What `pages` draw (through their content, the forms it draws, the patterns,
/// soft masks and Type 3 glyphs it uses, and their annotations' appearances),
/// and the pages that couldn't be read through.
fn drawn_on(doc: &lopdf::Document, pages: &HashSet<lopdf::ObjectId>) -> (HashSet<lopdf::ObjectId>, Vec<lopdf::ObjectId>) {
    let mut drawn = Drawn::default();
    let mut unread = Vec::new();
    let mut ids: Vec<lopdf::ObjectId> = pages.iter().copied().collect();
    ids.sort();
    for &page in &ids {
        (drawn.ops, drawn.bytes) = (0, 0);
        // Resources as the page has them, or takes them from the page tree.
        let mut res = None;
        let mut at = Some(page);
        let mut hops = 0;
        while let Some(id) = at.filter(|_| hops < 64) {
            let Ok(d) = doc.get_dictionary(id) else { break };
            if let Some(r) = res_of(d, id, None) {
                res = Some(r);
                break;
            }
            at = d.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
            hops += 1;
        }
        let Ok(d) = doc.get_dictionary(page) else { continue };
        let contents: Vec<lopdf::ObjectId> = match d.get(b"Contents") {
            Ok(lopdf::Object::Reference(r)) => match doc.get_object(*r) {
                Ok(lopdf::Object::Array(a)) => a.iter().filter_map(|o| o.as_reference().ok()).collect(),
                _ => vec![*r],
            },
            Ok(lopdf::Object::Array(a)) => a.iter().filter_map(|o| o.as_reference().ok()).collect(),
            _ => Vec::new(),
        };
        // The page's streams read as one (an operation may run on from one to the next).
        let mut content = Some(Vec::new());
        for c in contents {
            let part = doc.get_object(c).ok().and_then(|o| o.as_stream().ok()).and_then(|s| s.get_plain_content_with_limit(DRAWN_BYTES).ok());
            content = content.zip(part).map(|(mut a, b)| {
                a.extend_from_slice(&b);
                a.push(b'\n');
                a
            });
        }
        draw_through(doc, content, res, res, &mut drawn, 0);
        // Its annotations' appearances (each state's).
        let annots = match d.get(b"Annots") {
            Ok(lopdf::Object::Reference(r)) => doc.get_object(*r).and_then(|o| o.as_array()).cloned().unwrap_or_default(),
            Ok(lopdf::Object::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let mut looks = Vec::new();
        for a in &annots {
            let Some(ad) = deref_dict(doc, a) else { continue };
            let Some(ap) = ad.get(b"AP").ok().and_then(|ap| deref_dict(doc, ap)) else { continue };
            for (_, v) in ap.iter() {
                match v {
                    lopdf::Object::Reference(r) => match doc.get_object(*r) {
                        Ok(lopdf::Object::Stream(_)) => looks.push(*r),
                        Ok(lopdf::Object::Dictionary(states)) => looks.extend(states.iter().filter_map(|(_, s)| s.as_reference().ok())),
                        _ => {}
                    },
                    lopdf::Object::Dictionary(states) => looks.extend(states.iter().filter_map(|(_, s)| s.as_reference().ok())),
                    _ => {}
                }
            }
        }
        for l in looks {
            stream_through(doc, l, None, res, &mut drawn, 1);
        }
        if std::mem::take(&mut drawn.gave_up) {
            unread.push(page);
            // What it met on the way is met again from other pages (which may not get through it either).
            for m in std::mem::take(&mut drawn.met) {
                drawn.streams.remove(&m);
            }
        }
        drawn.met.clear();
    }
    (drawn.ids, unread)
}

/// Every object a page could draw with: what its resources (and those above it
/// in the page tree) and its annotations' looks lead to.
pub(crate) fn page_names(doc: &lopdf::Document, page: lopdf::ObjectId) -> HashSet<lopdf::ObjectId> {
    use lopdf::Object;
    let mut seen = HashSet::new();
    let mut todo: Vec<&Object> = Vec::new();
    let mut at = Some(page);
    for _ in 0..64 {
        let Some(d) = at.and_then(|id| doc.get_dictionary(id).ok()) else { break };
        todo.extend(d.get(b"Resources").ok());
        at = d.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
    }
    let annots = doc.get_dictionary(page).ok().and_then(|d| d.get_deref(b"Annots", doc).ok()).and_then(|a| a.as_array().ok());
    todo.extend(annots.into_iter().flatten().filter_map(|a| deref_dict(doc, a)?.get(b"AP").ok()));
    while let Some(o) = todo.pop() {
        match o {
            Object::Reference(r) => {
                if seen.insert(*r) {
                    todo.extend(doc.get_object(*r).ok());
                }
            }
            Object::Array(a) => todo.extend(a),
            Object::Dictionary(d) if !matches!(d.get(b"Type").ok().and_then(|t| t.as_name().ok()), Some(b"Page" | b"Pages")) => todo.extend(d.iter().map(|(_, v)| v)),
            Object::Stream(s) => todo.extend(s.dict.iter().map(|(_, v)| v)),
            _ => {}
        }
    }
    seen
}

/// The pictures, forms and patterns resources or tags name, anywhere in the file.
fn named(doc: &lopdf::Document) -> HashSet<lopdf::ObjectId> {
    use lopdf::Object;
    fn look(o: &Object, doc: &lopdf::Document, out: &mut HashSet<lopdf::ObjectId>) {
        let d = match o {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &s.dict,
            Object::Array(a) => return a.iter().for_each(|o| look(o, doc, out)),
            _ => return,
        };
        for k in [&b"XObject"[..], b"Pattern"] {
            out.extend(res_sub(doc, d, k).into_iter().flat_map(|x| x.iter()).filter_map(|(_, v)| v.as_reference().ok()));
        }
        // (Tags name a form their content is in, and a picture that's one.)
        for r in [&b"Stm"[..], b"Obj"].iter().filter_map(|k| d.get(k).ok()?.as_reference().ok()) {
            let drawing = |s: &lopdf::Stream| matches!(s.dict.get(b"Subtype").ok().and_then(|t| t.as_name().ok()), Some(b"Form" | b"Image"));
            if doc.get_object(r).ok().and_then(|o| o.as_stream().ok()).is_some_and(drawing) {
                out.insert(r);
            }
        }
        d.iter().for_each(|(_, v)| look(v, doc, out));
    }
    let mut out = HashSet::new();
    doc.objects.values().for_each(|o| look(o, doc, &mut out));
    out
}

/// Lets go of the pictures, forms and patterns no page draws, though something
/// still names them (resources pages share, say): emptied, so whatever names them holds nothing. `look` draws pages (by place)
/// of a PDF: where a page can't be read through, what it might draw is let
/// go only if the page looks the same without. `among`: only of these, what pages
/// just changed used (so a page that has nothing to do with them needn't be read).
pub(crate) fn let_go(doc: &mut lopdf::Document, look: Look, among: Option<&HashSet<lopdf::ObjectId>>) -> anyhow::Result<bool> {
    use lopdf::{Object, ObjectId};
    let pages = doc.get_pages();
    let held = reachable(doc, doc.trailer.iter().filter_map(|(_, v)| v.as_reference().ok()).chain(pages.values().copied()));
    let mut gone: Vec<ObjectId> = named(doc).into_iter().filter(|id| held.contains(id) && among.is_none_or(|a| a.contains(id))).filter(|id| doc.get_object(*id).and_then(|o| o.as_stream()).is_ok()).collect();
    if gone.is_empty() {
        return Ok(false);
    }
    let some: HashSet<ObjectId> = gone.iter().copied().collect();
    let (drawn, unread) = drawn_on(doc, &pages.values().copied().filter(|p| page_names(doc, *p).iter().any(|id| some.contains(id))).collect());
    gone.retain(|id| !drawn.contains(id));
    gone.sort();
    if gone.is_empty() {
        return Ok(false);
    }
    if !unread.is_empty() {
        let at: Vec<usize> = pages.iter().filter(|(_, id)| unread.contains(id)).map(|(n, _)| *n as usize - 1).collect();
        let seen = |doc: &mut lopdf::Document| -> anyhow::Result<Vec<u64>> {
            let mut bytes = Vec::new();
            doc.save_to(&mut bytes)?;
            look(&bytes, &at)
        };
        let before = seen(doc)?;
        // All of them at once, or those that may go found by halves.
        let mut todo = vec![std::mem::take(&mut gone)];
        let mut rounds = 0;
        while let Some(some) = todo.pop() {
            rounds += 1;
            anyhow::ensure!(rounds <= 200, "couldn't tell what its pages draw");
            let was: Vec<Object> = some.iter().filter_map(|id| doc.objects.insert(*id, Object::Null)).collect();
            if seen(doc)? == before {
                gone.extend(some);
                continue;
            }
            for (id, o) in some.iter().zip(was) {
                doc.objects.insert(*id, o);
            }
            if some.len() > 1 {
                let (a, b) = some.split_at(some.len() / 2);
                todo.extend([a.to_vec(), b.to_vec()]);
            }
        }
    }
    for id in &gone {
        doc.objects.insert(*id, Object::Null);
    }
    // Nor are they named.
    let gone: HashSet<ObjectId> = gone.into_iter().collect();
    fn unname(o: &mut Object, gone: &HashSet<ObjectId>) {
        let d = match o {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &mut s.dict,
            Object::Array(a) => return a.iter_mut().for_each(|o| unname(o, gone)),
            _ => return,
        };
        let dead: Vec<Vec<u8>> = d.iter().filter(|(k, v)| !matches!(k.as_slice(), b"Stm" | b"Obj") && v.as_reference().is_ok_and(|r| gone.contains(&r))).map(|(k, _)| k.clone()).collect();
        for k in dead {
            d.remove(&k);
        }
        d.iter_mut().for_each(|(_, v)| unname(v, gone));
    }
    if !gone.is_empty() {
        doc.objects.values_mut().for_each(|o| unname(o, &gone));
    }
    Ok(!gone.is_empty())
}

/// Draws pages (by place) of a PDF, annotations and all, to see whether they've changed: a hash of each.
pub(crate) type Look<'a> = &'a dyn Fn(&[u8], &[usize]) -> anyhow::Result<Vec<u64>>;

/// `Look`, by PDFium.
pub(crate) fn looks(pdfium: &Pdfium, bytes: &[u8], pages: &[usize]) -> anyhow::Result<Vec<u64>> {
    let doc = pdfium.load_pdf_from_byte_slice(bytes, None)?;
    let mut out = Vec::new();
    for &p in pages {
        let page = doc.pages().get(p as PdfPageIndex)?;
        let s = vec2(page.width().value, page.height().value);
        let k = (2400.0 / s.x.max(s.y)).min(2.0);
        let look = crate::render::render_page_region(&page, k, [0, 0], [((s.x * k).round() as usize).max(1), ((s.y * k).round() as usize).max(1)])?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&(look.size, &look.pixels), &mut h);
        out.push(std::hash::Hasher::finish(&h));
    }
    Ok(out)
}

/// `bytes` without the form fields that have no widget on its pages and
/// the bookmarks to pages it no longer has (a bookmark with some left under it
/// keeps its title, its destination dropped), every object they held let go.
/// Fields left out are taken out of the calculation order (`/CO`) too, and
/// emptied, so nothing else can keep their values. Encrypted, it's encrypted
/// again as it was. `None` if there's nothing to take out.
fn prune_dropped(bytes: &[u8], look: Look) -> anyhow::Result<Option<Vec<u8>>> {
    use lopdf::{Dictionary, Object, ObjectId};
    let mut doc = lopdf::Document::load_mem(bytes)?;
    if doc.is_encrypted() {
        anyhow::bail!("it's locked in a way that can't be read here");
    }
    let lock = doc.encryption_state.clone();
    let pages: HashSet<ObjectId> = doc.get_pages().into_values().collect();
    let mut on_pages: HashSet<ObjectId> = HashSet::new();
    for &p in &pages {
        let Ok(page) = doc.get_dictionary(p) else { continue };
        let annots = match page.get(b"Annots") {
            Ok(Object::Reference(r)) => doc.get_object(*r).and_then(Object::as_array).cloned().unwrap_or_default(),
            Ok(Object::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        on_pages.extend(annots.iter().filter_map(|o| o.as_reference().ok()));
    }
    let mut changed = false;

    // Fields: kept if a widget of theirs (themselves, or among their kids) is on a page.
    fn keep_field(doc: &mut lopdf::Document, id: ObjectId, on: &HashSet<ObjectId>, changed: &mut bool, seen: &mut HashSet<ObjectId>, dropped: &mut Vec<ObjectId>, depth: usize) -> bool {
        if on.contains(&id) {
            return true;
        }
        if !seen.insert(id) {
            return false;
        }
        // (`/Kids` may be an array of its own elsewhere.)
        let kids: Vec<ObjectId> = doc.get_dictionary(id).ok().and_then(|d| d.get(b"Kids").ok()).and_then(|k| doc.dereference(k).ok()).and_then(|(_, k)| k.as_array().ok()).map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect()).unwrap_or_default();
        if kids.is_empty() || depth > 32 {
            dropped.push(id);
            return false;
        }
        let left: Vec<ObjectId> = kids.iter().copied().filter(|&k| keep_field(doc, k, on, changed, seen, dropped, depth + 1)).collect();
        if left.is_empty() {
            dropped.push(id);
        }
        if left.len() != kids.len() {
            *changed = true;
            if let Ok(d) = doc.get_dictionary_mut(id) {
                d.set("Kids", left.iter().map(|&k| Object::Reference(k)).collect::<Vec<_>>());
            }
        }
        !left.is_empty()
    }
    let root = doc.trailer.get(b"Root").and_then(Object::as_reference)?;
    let form = match doc.get_dictionary(root)?.get(b"AcroForm") {
        Ok(Object::Reference(r)) => Some((Some(*r), doc.get_dictionary(*r)?.clone())),
        Ok(Object::Dictionary(d)) => Some((None, d.clone())),
        _ => None,
    };
    if let Some((at, mut form)) = form {
        let fields: Vec<ObjectId> = form.get(b"Fields").ok().and_then(|f| match f {
            Object::Reference(r) => doc.get_object(*r).ok().and_then(|o| o.as_array().ok()).cloned(),
            Object::Array(a) => Some(a.clone()),
            _ => None,
        }).unwrap_or_default().iter().filter_map(|o| o.as_reference().ok()).collect();
        let (mut seen, mut dropped) = (HashSet::new(), Vec::new());
        let left: Vec<ObjectId> = fields.iter().copied().filter(|&f| keep_field(&mut doc, f, &on_pages, &mut changed, &mut seen, &mut dropped, 0)).collect();
        if left.len() != fields.len() || !dropped.is_empty() {
            changed = true;
            form.set("Fields", left.iter().map(|&k| Object::Reference(k)).collect::<Vec<_>>());
            // Out of the calculation order, and emptied: nothing that still points at one keeps its value.
            let gone: HashSet<ObjectId> = dropped.iter().copied().collect();
            let co = match form.get(b"CO") {
                Ok(Object::Reference(r)) => doc.get_object(*r).ok().and_then(|o| o.as_array().ok()).cloned(),
                Ok(Object::Array(a)) => Some(a.clone()),
                _ => None,
            };
            if let Some(co) = co {
                form.set("CO", co.into_iter().filter(|o| o.as_reference().map_or(true, |r| !gone.contains(&r))).collect::<Vec<_>>());
            }
            for id in &gone {
                doc.objects.insert(*id, Object::Null);
            }
            // An XFA form's own copy of the data (hybrid forms) would keep them: the form goes by its fields alone.
            form.remove(b"XFA");
            match at {
                Some(r) => {
                    doc.objects.insert(r, Object::Dictionary(form));
                }
                None => {
                    doc.get_dictionary_mut(root)?.set("AcroForm", Object::Dictionary(form));
                }
            }
        }
    }

    // Named destinations: what each name says (an array, or a dictionary with
    // its array in /D), from the catalog's /Dests and its /Names tree.
    let mut named: HashMap<Vec<u8>, Object> = HashMap::new();
    {
        let cat = doc.get_dictionary(root)?.clone();
        let deref = |o: &Object| -> Option<Object> {
            match o {
                Object::Reference(r) => doc.get_object(*r).ok().cloned(),
                o => Some(o.clone()),
            }
        };
        if let Some(Object::Dictionary(d)) = cat.get(b"Dests").ok().and_then(deref) {
            for (k, v) in d.iter() {
                if let Some(v) = deref(v) {
                    named.insert(k.clone(), v);
                }
            }
        }
        let tree = cat.get(b"Names").ok().and_then(deref).and_then(|n| n.as_dict().ok().and_then(|n| n.get(b"Dests").ok()).and_then(deref));
        let mut stack: Vec<Object> = tree.into_iter().collect();
        let mut seen = HashSet::new();
        while let Some(node) = stack.pop().filter(|_| seen.len() < 100_000) {
            let Ok(node) = node.as_dict() else { continue };
            if let Some(names) = node.get(b"Names").ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok()) {
                for pair in names.chunks(2) {
                    if let [Object::String(k, _), v] = pair {
                        named.insert(k.clone(), deref(v).unwrap_or(Object::Null));
                    }
                }
            }
            if let Some(kids) = node.get(b"Kids").ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok()) {
                for k in kids {
                    if let Object::Reference(r) = k {
                        if seen.insert(*r) {
                            stack.extend(doc.get_object(*r).ok().cloned());
                        }
                    }
                }
            }
        }
    }
    // Tagged PDFs: the structure elements of left-out pages stay in the tree
    // (taking them out could break the tags of the pages kept), but the words
    // they hold of their own (alternate text, replacement text, expansion,
    // title) are taken out of those that belong to left-out pages alone.
    // Their attributes go too (a table's summary, user properties). Annotations
    // and form XObjects they point at on left-out pages are emptied, unless a
    // kept page still uses them.
    let tree = match doc.get_dictionary(root)?.get(b"StructTreeRoot") {
        Ok(Object::Reference(r)) => Some(*r),
        // (Written into the catalog: made an object of its own.)
        Ok(Object::Dictionary(d)) => {
            let d = d.clone();
            let r = doc.add_object(Object::Dictionary(d));
            doc.get_dictionary_mut(root)?.set("StructTreeRoot", Object::Reference(r));
            changed = true;
            Some(r)
        }
        _ => None,
    };
    if let Some(tree) = tree {
        changed |= struct_indirect(&mut doc, tree, &mut HashSet::from([tree]), 0);
        let mut seen = HashSet::from([tree]);
        let (mut wiped, mut held) = (Vec::new(), Vec::new());
        struct_pages(&doc, tree, None, &pages, &mut seen, &mut wiped, &mut held, &mut Vec::new(), 0);
        for id in wiped.into_iter().filter(|&id| id != tree) {
            if let Ok(d) = doc.get_dictionary_mut(id) {
                for k in [&b"Alt"[..], b"ActualText", b"E", b"T", b"A"] {
                    changed |= d.remove(k).is_some();
                }
            }
        }
        if !held.is_empty() {
            let used = reachable(&doc, pages.iter().copied());
            for id in held.into_iter().filter(|id| !used.contains(id) && !on_pages.contains(id)) {
                if doc.objects.insert(id, Object::Null).is_some_and(|o| !matches!(o, Object::Null)) {
                    changed = true;
                }
            }
        }
    }

    // Bookmarks: those pointing at a page that's gone are taken out.
    let dead = |doc: &lopdf::Document, d: &Dictionary| -> bool {
        let dest = d.get(b"Dest").ok().or_else(|| {
            let a = d.get(b"A").ok()?;
            let a = match a {
                Object::Reference(r) => doc.get_dictionary(*r).ok()?,
                Object::Dictionary(a) => a,
                _ => return None,
            };
            (a.get(b"S").ok()?.as_name().ok()? == b"GoTo").then(|| a.get(b"D").ok()).flatten()
        });
        let dest = match dest {
            Some(Object::Reference(r)) => doc.get_object(*r).ok(),
            o => o,
        };
        // A name (or string) for a destination elsewhere: what it names.
        let dest = match dest {
            Some(Object::Name(n)) | Some(Object::String(n, _)) => named.get(n),
            o => o,
        };
        let dest = match dest {
            Some(Object::Dictionary(d)) => d.get(b"D").ok().and_then(|o| match o {
                Object::Reference(r) => doc.get_object(*r).ok(),
                o => Some(o),
            }),
            o => o,
        };
        match dest.and_then(|o| o.as_array().ok()).and_then(|a| a.first()) {
            Some(Object::Reference(p)) => !pages.contains(p),
            _ => false,
        }
    };
    // The items under `parent` that stay, linked afresh; how many are open under it.
    fn relink(doc: &mut lopdf::Document, parent: ObjectId, dead: &dyn Fn(&lopdf::Document, &Dictionary) -> bool, changed: &mut bool, seen: &mut HashSet<ObjectId>, depth: usize) -> i64 {
        let mut items = Vec::new();
        let mut at = doc.get_dictionary(parent).ok().and_then(|d| d.get(b"First").ok()).and_then(|o| o.as_reference().ok());
        while let Some(id) = at.filter(|id| seen.insert(*id)) {
            items.push(id);
            at = doc.get_dictionary(id).ok().and_then(|d| d.get(b"Next").ok()).and_then(|o| o.as_reference().ok());
        }
        let mut kept = Vec::new();
        let mut open = 0i64;
        for id in items {
            let under = if depth < 32 { relink(doc, id, dead, changed, seen, depth + 1) } else { 0 };
            let Ok(d) = doc.get_dictionary(id) else { continue };
            let has_kids = d.get(b"First").is_ok();
            if dead(doc, d) {
                *changed = true;
                if !has_kids {
                    continue;
                }
                // Its title kept for what's under it.
                let d = doc.get_dictionary_mut(id).unwrap();
                d.remove(b"Dest");
                d.remove(b"A");
            }
            kept.push((id, under));
        }
        for (i, (id, _)) in kept.iter().enumerate() {
            let d = doc.get_dictionary_mut(*id).unwrap();
            d.set("Parent", Object::Reference(parent));
            match i.checked_sub(1) {
                Some(j) => d.set("Prev", Object::Reference(kept[j].0)),
                None => {
                    d.remove(b"Prev");
                }
            }
            match kept.get(i + 1) {
                Some(n) => d.set("Next", Object::Reference(n.0)),
                None => {
                    d.remove(b"Next");
                }
            }
            open += 1;
            let shown = d.get(b"Count").ok().and_then(|c| c.as_i64().ok()).is_some_and(|c| c > 0);
            if shown {
                open += kept[i].1;
            }
        }
        if let Ok(p) = doc.get_dictionary_mut(parent) {
            match (kept.first(), kept.last()) {
                (Some(f), Some(l)) => {
                    p.set("First", Object::Reference(f.0));
                    p.set("Last", Object::Reference(l.0));
                }
                _ => {
                    p.remove(b"First");
                    p.remove(b"Last");
                }
            }
        }
        open
    }
    let outlines = doc.get_dictionary(root)?.get(b"Outlines").ok().and_then(|o| o.as_reference().ok());
    if let Some(top) = outlines {
        let mut moved = false;
        let mut seen = HashSet::from([top]);
        let open = relink(&mut doc, top, &dead, &mut moved, &mut seen, 0);
        if moved {
            changed = true;
            // Each item's own count: how many are open under it (negative when closed).
            fn recount(doc: &mut lopdf::Document, id: ObjectId, seen: &mut HashSet<ObjectId>, depth: usize) -> i64 {
                let mut kids = Vec::new();
                let mut at = doc.get_dictionary(id).ok().and_then(|d| d.get(b"First").ok()).and_then(|o| o.as_reference().ok());
                while let Some(k) = at.filter(|k| seen.insert(*k)) {
                    kids.push(k);
                    at = doc.get_dictionary(k).ok().and_then(|d| d.get(b"Next").ok()).and_then(|o| o.as_reference().ok());
                }
                let mut visible = 0;
                for k in kids {
                    visible += 1;
                    let under = if depth < 32 { recount(doc, k, seen, depth + 1) } else { 0 };
                    let open = doc.get_dictionary(k).ok().and_then(|d| d.get(b"Count").ok()).and_then(|c| c.as_i64().ok()).is_some_and(|c| c > 0);
                    if let Ok(d) = doc.get_dictionary_mut(k) {
                        if under == 0 && d.get(b"First").is_err() {
                            d.remove(b"Count");
                        } else {
                            d.set("Count", if open { under } else { -under.abs().max(1) });
                        }
                    }
                    if open {
                        visible += under;
                    }
                }
                visible
            }
            let _ = open;
            let total = recount(&mut doc, top, &mut HashSet::from([top]), 0);
            if let Ok(d) = doc.get_dictionary_mut(top) {
                if total > 0 { d.set("Count", total) } else { d.remove(b"Count"); }
            }
        }
    }
    // Pictures and drawings (XObjects) named in resources the kept pages share
    // with left-out ones, but drawn by none of the kept pages: named no longer,
    // so they go with the left-out pages.
    changed |= let_go(&mut doc, look, None)?;
    if !changed {
        return Ok(None);
    }
    doc.prune_objects();
    if let Some(lock) = lock {
        doc.encrypt(&lock)?;
    }
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(Some(out))
}

/// Indices into `v` of a longest strictly increasing subsequence.
fn increasing(v: &[usize]) -> Vec<usize> {
    // tails[k]: index of the smallest last value of a run of length k+1.
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; v.len()];
    for i in 0..v.len() {
        let k = tails.partition_point(|&t| v[t] < v[i]);
        prev[i] = k.checked_sub(1).map(|k| tails[k]);
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut out = Vec::with_capacity(tails.len());
    let mut cur = tails.last().copied();
    while let Some(i) = cur {
        out.push(i);
        cur = prev[i];
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {

    /// Pictures and drawings the kept pages share resources with left-out ones
    /// for, but don't draw, go; what they draw (themselves, through forms, or in
    /// an annotation's look) stays, and nothing goes where some content can't be read.
    #[test]
    fn left_out_pages_pictures_go_from_shared_resources() {
        use lopdf::{dictionary, Document, Object, Stream};
        let same = |_: &[u8], _: &[usize]| -> anyhow::Result<Vec<u64>> { panic!("all read through") };
        let make = |content: &[u8], noted: bool| {
            let mut doc = Document::with_version("1.7");
            let pages_id = doc.new_object_id();
            let image = |doc: &mut Document| doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 1, "Height" => 1, "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray" }, vec![0]));
            let (im1, im2, im3, im4) = (image(&mut doc), image(&mut doc), image(&mut doc), image(&mut doc));
            let fm1 = doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 1.into(), 1.into()], "Resources" => dictionary! { "XObject" => dictionary! { "Im3" => im3 } } }, b"/Im3 Do".to_vec()));
            let fm2 = doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 1.into(), 1.into()] }, b"".to_vec()));
            let res = doc.add_object(dictionary! { "XObject" => dictionary! { "Im1" => im1, "Im2" => im2, "Fm1" => fm1, "Fm2" => fm2, "Im4" => im4 } });
            let content = doc.add_object(Stream::new(dictionary! {}, content.to_vec()));
            let mut page = dictionary! { "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()], "Contents" => content, "Resources" => res };
            if noted {
                // A note whose look draws Im4 from the shared resources' picture.
                let look = doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 1.into(), 1.into()], "Resources" => res }, b"/Im4 Do".to_vec()));
                let note = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Square", "AP" => dictionary! { "N" => look } });
                page.set("Annots", vec![note.into()]);
            }
            let page = doc.add_object(page);
            doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
            let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
            doc.trailer.set("Root", catalog);
            let mut bytes = Vec::new();
            doc.save_to(&mut bytes).unwrap();
            (bytes, res, [im1, im2, im3, im4, fm1, fm2])
        };
        let names = |bytes: &[u8], res| -> Vec<String> {
            let doc = Document::load_mem(bytes).unwrap();
            let mut n: Vec<String> = doc.get_dictionary(res).unwrap().get(b"XObject").unwrap().as_dict().unwrap().iter().map(|(k, _)| String::from_utf8_lossy(k).into_owned()).collect();
            n.sort();
            n
        };
        let (bytes, res, [_, im2, ..]) = make(b"q /Im1 Do Q q /Fm1 Do Q", true);
        let out = prune_dropped(&bytes, &same).unwrap().expect("changed");
        assert_eq!(names(&out, res), ["Fm1", "Im1", "Im4"]);
        assert!(Document::load_mem(&out).unwrap().get_object(im2).is_err(), "the picture itself is gone");
        // Without the note, its picture goes too.
        let (bytes, res, _) = make(b"q /Im1 Do Q q /Fm1 Do Q", false);
        assert_eq!(names(&prune_dropped(&bytes, &same).unwrap().unwrap(), res), ["Fm1", "Im1"]);
        // Content that can't be read to its end: what the page looks the same without goes.
        let (bytes, res, [im1, ..]) = make(b"q /Im1 Do Q ) ] <zz", false);
        let look = |b: &[u8], p: &[usize]| {
            assert_eq!(p, [0]);
            let there = Document::load_mem(b).unwrap().get_object(im1).is_ok_and(|o| o.as_stream().is_ok());
            Ok(vec![there as u64])
        };
        assert_eq!(names(&prune_dropped(&bytes, &look).unwrap().unwrap(), res), ["Im1"]);
        // A left-out page's picture goes though a form drawn here has one of that name.
        let (bytes, res, _) = make(b"/Fm1 Do", false);
        let mut doc = Document::load_mem(&bytes).unwrap();
        let im2 = doc.get_dictionary(res).unwrap().get(b"XObject").unwrap().as_dict().unwrap().get(b"Im2").unwrap().clone();
        // (And from a list that's an object of its own.)
        let list = doc.get_dictionary(res).unwrap().get(b"XObject").unwrap().as_dict().unwrap().clone();
        let list = doc.add_object(Object::Dictionary(lopdf::Dictionary::from_iter(list.iter().map(|(k, v)| (k.clone(), v.clone())).chain([(b"Im3".to_vec(), im2.clone())]))));
        doc.get_dictionary_mut(res).unwrap().set("XObject", list);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let out = Document::load_mem(&prune_dropped(&bytes, &same).unwrap().unwrap()).unwrap();
        assert!(out.get_object(im2.as_reference().unwrap()).is_err() && out.get_dictionary(list).unwrap().iter().count() == 1);
        // A stray operand before the name: the name drawn is the last.
        let (bytes, res, _) = make(b"/Zz /Im2 Do", false);
        assert_eq!(names(&prune_dropped(&bytes, &same).unwrap().unwrap(), res), ["Im2"]);
        // A form with resources of its own but no pictures in them draws the page's (as PDFium does).
        let (bytes, res, [.., fm2]) = make(b"/Fm2 Do", false);
        let mut doc = Document::load_mem(&bytes).unwrap();
        if let Ok(Object::Stream(f)) = doc.get_object_mut(fm2) {
            f.dict.set("Resources", dictionary! {});
            f.set_plain_content(b"/Im2 Do".to_vec());
        }
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        assert_eq!(names(&prune_dropped(&bytes, &same).unwrap().unwrap(), res), ["Fm2", "Im2"]);
        // Content with an empty filter list is read as it is.
        let (bytes, res, _) = make(b"/Im1 Do", false);
        let mut doc = Document::load_mem(&bytes).unwrap();
        let content = doc.get_dictionary(doc.get_pages()[&1]).unwrap().get(b"Contents").unwrap().as_reference().unwrap();
        if let Ok(Object::Stream(c)) = doc.get_object_mut(content) {
            c.dict.set("Filter", Vec::<Object>::new());
        }
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        assert_eq!(names(&prune_dropped(&bytes, &same).unwrap().unwrap(), res), ["Im1"]);
    }

    /// A tagged PDF's structure elements on left-out pages alone lose the words
    /// they hold of their own; those on pages kept, or on both, keep them.
    #[test]
    fn left_out_pages_tags_lose_their_words() {
        use lopdf::{dictionary, Document, Object, Stream};
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let content = doc.add_object(Stream::new(dictionary! {}, b"/TB Do".to_vec()));
        let note = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Text", "Contents" => Object::string_literal("kept note") });
        let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()], "Contents" => content, "Annots" => vec![note.into()] });
        // The left-out page's link and a form XObject of its text, still named by its tags.
        let link = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Link", "Contents" => Object::string_literal("secret link") });
        let form = doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form" }, b"BT (secret words) Tj ET".to_vec()));
        // A title block the kept page draws from the resources it takes from the page tree,
        // also named by the left-out page's tags: it stays.
        let shared = doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form" }, b"BT (title block) Tj ET".to_vec()));
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1, "Resources" => dictionary! { "XObject" => dictionary! { "TB" => shared } } }));
        // A page that's gone: named, but no longer in the file's pages.
        let gone: lopdf::ObjectId = (999, 0);
        let words = |alt: &str| dictionary! { "S" => "Figure", "Alt" => Object::string_literal(alt), "ActualText" => Object::string_literal(alt), "E" => Object::string_literal(alt), "T" => Object::string_literal(alt) };
        let mut kept = words("kept"); kept.set("Pg", page); kept.set("K", 0);
        let kept = doc.add_object(kept);
        let mut left = words("secret"); left.set("Pg", gone); left.set("K", 1);
        let left = doc.add_object(left);
        // Marked content on both pages.
        let mut both = words("both");
        both.set("K", vec![Object::Dictionary(dictionary! { "Type" => "MCR", "Pg" => page, "MCID" => 2 }), Object::Dictionary(dictionary! { "Type" => "MCR", "Pg" => gone, "MCID" => 3 })]);
        let both = doc.add_object(both);
        // Under a section on the left-out page, its page by inheritance.
        let mut inner = words("inner secret"); inner.set("K", 4);
        inner.set("A", dictionary! { "O" => "Table", "Summary" => Object::string_literal("secret summary") });
        let inner = doc.add_object(inner);
        // Under one with no content either.
        let deep = doc.add_object(words("deep secret"));
        let mut empty = words("empty secret"); empty.set("K", vec![deep.into()]);
        let empty = doc.add_object(empty);
        let mut section = words("section secret"); section.set("Pg", gone);
        // One written straight into it, with the link and the form under it.
        let mut direct = words("direct secret");
        direct.set("K", vec![Object::Dictionary(dictionary! { "Type" => "OBJR", "Obj" => link }), Object::Dictionary(dictionary! { "Type" => "MCR", "MCID" => 0, "Stm" => form })]);
        let mut titled = words("title block"); titled.set("K", dictionary! { "Type" => "MCR", "MCID" => 0, "Stm" => shared });
        let titled = doc.add_object(titled);
        section.set("K", vec![inner.into(), empty.into(), Object::Dictionary(direct), titled.into()]);
        let section = doc.add_object(section);
        // The kept page's note.
        let mut noted = words("noted"); noted.set("K", dictionary! { "Type" => "OBJR", "Pg" => page, "Obj" => note });
        let noted = doc.add_object(noted);
        let kids = doc.add_object(vec![kept.into(), left.into(), both.into(), section.into(), noted.into()]);
        let top = doc.add_object(dictionary! { "S" => "Document", "K" => kids });
        let tree = doc.add_object(dictionary! { "Type" => "StructTreeRoot", "K" => top });
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id, "StructTreeRoot" => tree, "MarkInfo" => dictionary! { "Marked" => true } });
        doc.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let out = Document::load_mem(&prune_dropped(&bytes, &|_, _| panic!("all read through")).unwrap().expect("changed")).unwrap();
        let alt = |id| out.get_dictionary(id).unwrap().get(b"Alt").ok().map(|o| String::from_utf8_lossy(o.as_str().unwrap()).into_owned());
        assert_eq!(alt(kept).as_deref(), Some("kept"));
        assert_eq!(alt(both).as_deref(), Some("both"));
        assert_eq!(alt(noted).as_deref(), Some("noted"));
        let direct = match out.get_dictionary(section).unwrap().get(b"K").unwrap() {
            Object::Array(k) => k[2].as_reference().expect("made an object of its own"),
            k => panic!("{k:?}"),
        };
        assert!(out.get_dictionary(inner).unwrap().get(b"A").is_err(), "its summary");
        // The left-out page's link and text gone; the kept page's note kept.
        assert!(matches!(out.get_object(link), Ok(Object::Null) | Err(_)));
        assert!(matches!(out.get_object(form), Ok(Object::Null) | Err(_)));
        assert!(out.get_dictionary(note).unwrap().get(b"Contents").is_ok());
        assert!(out.get_object(shared).unwrap().as_stream().is_ok(), "the kept page's title block");
        for id in [left, section, inner, empty, deep, direct] {
            let d = out.get_dictionary(id).unwrap();
            for k in [&b"Alt"[..], b"ActualText", b"E", b"T"] {
                assert!(d.get(k).is_err(), "{id:?} keeps {}", String::from_utf8_lossy(k));
            }
            // The tree keeps its shape.
            assert!(d.get(b"S").is_ok() && (id == deep || d.get(b"K").is_ok()));
        }
        assert!(out.get_dictionary(top).unwrap().get(b"K").is_ok());
    }
    use super::*;

    fn sources(l: &Layout) -> Vec<String> {
        l.pages
            .iter()
            .map(|p| match &p.src {
                Src::Source { page } => page.to_string(),
                Src::Blank { .. } => "b".into(),
                Src::File { page, .. } => format!("f{page}"),
            })
            .collect()
    }

    #[test]
    fn moves_deletes_and_inserts() {
        let l = Layout::identity(5);
        assert_eq!(sources(&move_pages(&l, &[3, 1], 0)), ["1", "3", "0", "2", "4"]);
        assert_eq!(sources(&move_pages(&l, &[0], 5)), ["1", "2", "3", "4", "0"]);
        assert_eq!(sources(&move_pages(&l, &[0, 1], 3)), ["2", "0", "1", "3", "4"]);
        assert_eq!(sources(&delete_pages(&l, &[0, 4])), ["1", "2", "3"]);
        let l2 = insert_pages(&l, 2, vec![Src::Blank { width: 10.0, height: 20.0 }, Src::Blank { width: 10.0, height: 20.0 }]);
        assert_eq!(sources(&l2), ["0", "1", "b", "b", "2", "3", "4"]);
        assert_ne!(l2.pages[2].id, l2.pages[3].id, "two blank pages are told apart");
        let m = remap(&l2.pages, &move_pages(&l2, &[3], 0).pages);
        assert_eq!(m, [Some(1), Some(2), Some(3), Some(0), Some(4), Some(5), Some(6)]);
        assert_eq!(remap(&l.pages, &delete_pages(&l, &[1]).pages), [Some(0), None, Some(1), Some(2), Some(3)]);
        assert!(move_pages(&l, &[2], 2).is_identity());
        assert_eq!(fingerprint(Some(&l)), 0);
        assert_ne!(fingerprint(Some(&l2)), 0);
    }

    #[test]
    fn a_reissued_set_gains_its_new_pages_at_the_end() {
        let mut l = delete_pages(&Layout::identity(3), &[0]);
        assert!(l.fit(4));
        assert_eq!(sources(&l), ["1", "2", "3"]);
        assert!(!l.fit(4));
    }

    /// A PDF of pages of these sizes, each with its number written on it.
    fn numbered(pdfium: &Pdfium, path: &Path, sizes: &[(f32, f32)], tag: &str) {
        let mut doc = pdfium.create_new_pdf().unwrap();
        let font = doc.fonts_mut().helvetica();
        for (i, (w, h)) in sizes.iter().enumerate() {
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(*w), PdfPoints::new(*h))).unwrap();
            let mut t = PdfPageTextObject::new(&doc, format!("{tag}{}", i + 1), font, PdfPoints::new(12.0)).unwrap();
            t.translate(PdfPoints::new(10.0), PdfPoints::new(10.0)).unwrap();
            page.objects_mut().add_text_object(t).unwrap();
        }
        doc.save_to_file(path).unwrap();
    }

    #[test]
    fn open_arranges_a_copy_of_the_source() {
        let _turn = crate::render::tests::PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = crate::render::tests::test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-pages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("set.pdf");
        numbered(pdfium, &src, &[(100.0, 200.0), (300.0, 400.0), (500.0, 600.0), (700.0, 800.0)], "S");
        numbered(pdfium, &dir.join("other.pdf"), &[(110.0, 120.0), (130.0, 140.0)], "O");
        let before = std::fs::read(&src).unwrap();

        // Page 4 first, a blank, page 1, the other file's page 2, page 2 (page 3 deleted).
        let base = Layout::identity(4);
        let l = move_pages(&delete_pages(&base, &[2]), &[2], 0);
        let l = insert_pages(&l, 1, vec![Src::Blank { width: 50.0, height: 60.0 }]);
        let l = insert_pages(&l, 3, vec![Src::File { file: "other.pdf".into(), name: "other.pdf".into(), page: 1 }]);
        let doc = open_in(pdfium, &Held::open(&src).unwrap(), Some(&l), &dir).unwrap();
        let sizes: Vec<(f32, f32)> = doc.pages().iter().map(|p| (p.width().value, p.height().value)).collect();
        assert_eq!(sizes, [(700.0, 800.0), (50.0, 60.0), (100.0, 200.0), (130.0, 140.0), (300.0, 400.0)]);
        let text: Vec<String> = doc.pages().iter().map(|p| p.text().unwrap().all().trim().to_string()).collect();
        assert_eq!(text, ["S4", "", "S1", "O2", "S2"]);
        drop(doc);
        assert_eq!(std::fs::read(&src).unwrap(), before, "the source PDF is never changed");

        // A stored copy gone, or a source page the PDF no longer has: blank pages keep the rest in place.
        let l = insert_pages(&Layout::identity(4), 0, vec![Src::File { file: "gone.pdf".into(), name: "gone.pdf".into(), page: 0 }]);
        let l = Layout { source: 4, pages: [l.pages, vec![PageRef { id: 99, src: Src::Source { page: 9 }, rotate: 0 }]].concat() };
        let doc = open_in(pdfium, &Held::open(&src).unwrap(), Some(&l), &dir).unwrap();
        assert_eq!(doc.pages().len(), 6);
        assert_eq!(doc.pages().get(0).unwrap().width().value, 612.0);
        assert_eq!(doc.pages().get(1).unwrap().width().value, 100.0);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Three pages, the first with a link to the third.
    fn linked(path: &Path) {
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [6 0 R] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] >>",
            "<< /Type /Annot /Subtype /Link /Rect [0 0 50 50] /Dest [5 0 R /Fit] >>",
        ];
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = pdf.len();
        pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
        for o in offsets {
            pdf.extend(format!("{o:010} 00000 n \n").bytes());
        }
        pdf.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).bytes());
        std::fs::write(path, pdf).unwrap();
    }

    #[test]
    fn written_out_moved_pages_keep_their_links() {
        let _turn = crate::render::tests::PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = crate::render::tests::test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("linked.pdf");
        linked(&src);
        let dest = |doc: &PdfDocument, page: PdfPageIndex| -> PdfPageIndex {
            let p = doc.pages().get(page).unwrap();
            let a = p.annotations().iter().next().expect("the link");
            a.as_link_annotation().unwrap().link().unwrap().destination().unwrap().page_index().unwrap()
        };
        assert_eq!(dest(&pdfium.load_pdf_from_file(&src, None).unwrap(), 0), 2);

        // Page 3 first, then 1 and a blank (page 2 deleted): the link still leads to page 3, now first.
        let l = insert_pages(&move_pages(&delete_pages(&Layout::identity(3), &[1]), &[1], 0), 2, vec![Src::Blank { width: 10.0, height: 20.0 }]);
        let (doc, tmp) = open_to_write(pdfium, &src, Some(&l), &Default::default(), &dir.join("arranged.pdf")).unwrap();
        let sizes: Vec<f32> = doc.pages().iter().map(|p| p.width().value).collect();
        assert_eq!(sizes, [300.0, 100.0, 10.0]);
        assert_eq!(dest(&doc, 1), 0);
        drop(doc);
        assert!(tmp.is_some());

        // Another PDF inserted whole (here, the same one): the set's own links still hold. (PDFium's
        // import drops links among the pages it brings in, however many come in one import.)
        let srcs = (0..3).map(|page| Src::File { file: "linked.pdf".into(), name: "linked.pdf".into(), page }).collect();
        let l = insert_pages(&Layout::identity(3), 3, srcs);
        arrange_file(pdfium, &src, &l, &dir.join("inserted.pdf"), &dir).unwrap();
        let doc = pdfium.load_pdf_from_file(&dir.join("inserted.pdf"), None).unwrap();
        assert_eq!(doc.pages().len(), 6);
        assert_eq!(dest(&doc, 0), 2);
        drop(doc);

        // In the PDF's own order: the PDF itself, nothing written.
        let (doc, tmp) = open_to_write(pdfium, &src, Some(&Layout::identity(3)), &Default::default(), &dir.join("same.pdf")).unwrap();
        assert_eq!(doc.pages().len(), 3);
        assert!(tmp.is_none() && !dir.join("same.pdf").exists());
        drop(doc);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_held_source_reads_the_file_opened_even_once_replaced() {
        let _turn = crate::render::tests::PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = crate::render::tests::test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (src, other) = (dir.join("set.pdf"), dir.join("other.pdf"));
        numbered(pdfium, &src, &[(100.0, 200.0)], "A");
        let held = Held::open(&src).unwrap();
        // Another version put in its place (as a save by another program does).
        numbered(pdfium, &other, &[(300.0, 400.0), (300.0, 400.0)], "B");
        if let Err(e) = std::fs::rename(&other, &src) {
            // Older Windows won't put a file in place of one held open: nothing to tell apart then.
            assert!(cfg!(windows), "{e}");
            return;
        }
        let sizes = |doc: &PdfDocument| doc.pages().iter().map(|p| (p.width().value, p.height().value)).collect::<Vec<_>>();
        // Opened again, twice at once: still the one first opened.
        let (a, b) = (open_held(pdfium, &held, None).unwrap(), open_page(pdfium, &held, None, 0).unwrap());
        assert_eq!(sizes(&a), [(100.0, 200.0)]);
        assert_eq!(sizes(&b), [(100.0, 200.0)]);
        assert_eq!(a.pages().get(0).unwrap().text().unwrap().all(), b.pages().get(0).unwrap().text().unwrap().all());
        drop((a, b));
        assert_eq!(sizes(&open(pdfium, &src, None).unwrap()), [(300.0, 400.0), (300.0, 400.0)]);
        drop(held);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn turned_pages_open_and_write_out_turned() {
        let _turn = crate::render::tests::PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = crate::render::tests::test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-turn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("set.pdf");
        numbered(pdfium, &src, &[(100.0, 200.0), (300.0, 400.0)], "S");
        let l = rotate_pages(&Layout::identity(2), &[1], 90);
        assert!(!l.is_identity());
        assert_ne!(fingerprint(Some(&l)), 0);
        // Turned back round, it's the source's own again.
        assert!(rotate_pages(&rotate_pages(&l, &[1], -90), &[0], 360).is_identity());
        let sizes = |doc: &PdfDocument| doc.pages().iter().map(|p| (p.width().value, p.height().value)).collect::<Vec<_>>();
        let doc = open_in(pdfium, &Held::open(&src).unwrap(), Some(&l), &dir).unwrap();
        assert_eq!(sizes(&doc), [(100.0, 200.0), (400.0, 300.0)]);
        drop(doc);
        // Opened for drawing one page: that one turned, no other.
        assert_eq!(sizes(&open_page_in(pdfium, &Held::open(&src).unwrap(), Some(&l), 1, &dir).unwrap()), [(100.0, 200.0), (400.0, 300.0)]);
        assert_eq!(sizes(&open_page_in(pdfium, &Held::open(&src).unwrap(), Some(&l), 0, &dir).unwrap()), [(100.0, 200.0), (300.0, 400.0)]);
        // Moved and turned, and written out: the same.
        let l = move_pages(&rotate_pages(&Layout::identity(2), &[0], 180), &[1], 0);
        let l = rotate_pages(&l, &[0], -90);
        let (doc, tmp) = open_to_write(pdfium, &src, Some(&l), &Default::default(), &dir.join("out.pdf")).unwrap();
        assert_eq!(sizes(&doc), [(400.0, 300.0), (100.0, 200.0)]);
        assert_eq!(doc.pages().get(1).unwrap().rotation().unwrap(), PdfPageRenderRotation::Degrees180);
        drop(doc);
        assert!(tmp.is_some());
        let doc = open_in(pdfium, &Held::open(&src).unwrap(), Some(&l), &dir).unwrap();
        assert_eq!(sizes(&doc), [(400.0, 300.0), (100.0, 200.0)]);
        drop(doc);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("", 3).unwrap(), [0, 1, 2]);
        assert_eq!(parse_range("All", 2).unwrap(), [0, 1]);
        assert_eq!(parse_range("1-2, 5", 5).unwrap(), [0, 1, 4]);
        assert_eq!(parse_range("3-1", 3).unwrap(), [2, 1, 0]);
        assert!(parse_range("4", 3).is_err());
        assert!(parse_range("x", 3).is_err());
        assert_eq!(range_text(&[6, 0, 1, 2, 2]), "1-3, 7");
        assert_eq!(parse_range(&range_text(&[4, 9, 3, 0]), 10).unwrap(), [0, 3, 4, 9]);
        assert_eq!(range_text(&[]), "");
    }

    #[test]
    fn longest_increasing_run() {
        assert_eq!(increasing(&[0, 1, 2]), [0, 1, 2]);
        let v = [3, 0, 1, 4, 2];
        let r = increasing(&v);
        assert_eq!(r.len(), 3);
        assert!(r.windows(2).all(|w| v[w[0]] < v[w[1]]));
        assert!(increasing(&[]).is_empty());
    }
}
