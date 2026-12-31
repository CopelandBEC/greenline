//! PDFium worker thread. PDFium is not thread-safe, so one thread owns the
//! library and every document: it renders pages for the viewer and writes
//! flattened exports.

use crate::annot::{Annot, Kind, Prim, Rgb};
use crate::pages::Layout;
use crate::thumbs::{Msg, Thumbnailer};
use egui::{pos2, vec2, Pos2, Rect, Vec2};
use pdfium_render::prelude::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};

/// What a render is for: the whole page, a sharp tile of the view zoomed in, or a thumbnail.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Layer {
    Base,
    Patch,
    Thumb,
}

/// Pages the viewer still wants; queued renders for other pages are dropped.
/// Whole-page renders and tiles are by view (`Req::Render::view`): split
/// screen shows two, maybe of one document.
#[derive(Default)]
pub struct Keep {
    pub base: HashSet<(u64, usize)>,
    /// Thumbnails, of the document `thumbs_generation`.
    pub thumbs: HashSet<usize>,
    pub thumbs_generation: u64,
    /// Of those, the ones the viewer has no thumbnail for yet: a whole-page
    /// render of one is shrunk into its thumbnail.
    pub thumbs_missing: HashSet<usize>,
    /// Sharp tiles over the view (view, page, top-left pixel); others queued are dropped.
    pub tiles: HashSet<(u64, usize, [i32; 2])>,
    /// The search still wanted; page searches for older ones are dropped.
    pub search: u64,
}

pub enum Req {
    /// Open `path`, arranged as `layout` (`pages::open`). With `restore`, the
    /// markups it carries (an editable export's, `carry`) come back with it.
    /// `fields`: values filled into its form fields (`forms`).
    Open { generation: u64, path: PathBuf, layout: Option<Layout>, restore: bool, fields: crate::forms::Values },
    /// The document open as `from` arranged anew (or filled in anew): it's `generation` from now on.
    Relayout { from: u64, generation: u64, path: PathBuf, layout: Option<Layout>, fields: crate::forms::Values },
    /// Keep a copy of a PDF to insert pages from, and read its page sizes.
    Probe { path: PathBuf },
    /// A tab closed: let its document go.
    Close { generation: u64 },
    /// Render the region `origin..origin+size` (pixels) of the page drawn at `scale` px/pt, for view `view`,
    /// with `flat` (the page's flattened markups and erased areas) on the sheet, under the PDF's own
    /// comments as in an export; `flat_key` names that set, and comes back with the render.
    Render { generation: u64, view: u64, page: usize, scale: f32, origin: [i32; 2], size: [usize; 2], layer: Layer, flat: Vec<Annot>, flat_key: u64 },
    Export { src: PathBuf, layout: Option<Layout>, fields: crate::forms::Values, out: PathBuf, annots: Vec<Annot>, mode: ExportMode, author: String, scales: Vec<crate::measure::Scale> },
    /// A page's text, for the scales written on it.
    PageText { generation: u64, page: usize },
    /// A page's characters and their boxes, for highlighting text.
    Chars { generation: u64, page: usize },
    /// A page's drawn lines, for snapping to.
    Segments { generation: u64, page: usize },
    /// Write a new PDF of `pages` blank pages, `size` points each.
    Create { path: PathBuf, size: Vec2, pages: usize },
    /// A picture of the region inside `outline` (view points) of page `page`, at
    /// `scale` px/pt: the sheet with `flat` (its flattened markups and erased
    /// areas) burned in, without the PDF's own comments; outside the outline clear.
    /// `cut`: the area is to be erased once the picture is on the clipboard (Cut content).
    Snapshot { generation: u64, page: usize, outline: Vec<Pos2>, scale: f32, flat: Vec<Annot>, flat_key: u64, cut: bool },
    /// Write a smaller copy of `src` (its pages arranged as `layout`) to `out` (`shrink`).
    Shrink { src: PathBuf, layout: Option<Layout>, fields: crate::forms::Values, out: PathBuf, dpi: f32 },
    /// Find `query` on `pages` in turn, for search `id`. The worker searches one
    /// page per turn and queues the rest behind other work, so renders stay live.
    Search { generation: u64, id: u64, pages: VecDeque<usize>, query: String },
}

pub enum Resp {
    /// Its pages' sizes, and how many the source PDF has.
    /// `form`: its form fields where they show on its pages.
    Opened { generation: u64, pages: Vec<Vec2>, source: usize, carried: Option<crate::carry::Carried>, form: Vec<FormField> },
    /// Arranged anew (`Req::Relayout`): its pages' sizes, and its form fields where they show now.
    Relaid { generation: u64, pages: Vec<Vec2>, form: Vec<FormField> },
    /// Couldn't be arranged anew (the PDF can't be read now): nothing of it is open.
    RelayoutFailed { generation: u64, error: String },
    /// A PDF to insert pages from: the file picked, its stored name and page sizes, or why not.
    Probed(PathBuf, Result<(String, Vec<Vec2>), String>),
    OpenFailed { generation: u64, error: String },
    /// `flat_key`: the flattened markups it has on it (the request's; 0 for none).
    Rendered { generation: u64, view: u64, page: usize, scale: f32, origin: [i32; 2], layer: Layer, image: Arc<egui::ColorImage>, flat_key: u64 },
    RenderFailed { generation: u64, view: u64, page: usize, layer: Layer, error: String },
    /// Output path and the number of characters that had no font.
    Exported(Result<(PathBuf, Exported), String>),
    /// The page's text, and its runs (one line in one font) with their boxes in view points.
    PageText { generation: u64, page: usize, text: String, runs: Vec<(egui::Rect, String)> },
    /// A page's characters with their boxes in view points (`pdf::chars`).
    Chars { generation: u64, page: usize, chars: Arc<Vec<(char, egui::Rect)>> },
    /// A page's drawn line segments in view points (`pdf::segments`).
    Segments { generation: u64, page: usize, segs: Arc<Vec<[Pos2; 2]>> },
    /// A blank PDF written (its path), or why not.
    Created(Result<PathBuf, String>),
    /// A snapshot (`Req::Snapshot`): the picture and its size in points, or why not.
    /// With it, a cut's generation, page and outline (`Req::Snapshot::cut`), so each reply erases its own area.
    Snapshot(Result<(egui::ColorImage, Vec2), String>, Option<(u64, usize, Vec<Pos2>)>),
    /// A smaller copy written (its path and what was done), or why not.
    Shrunk(Result<(PathBuf, Shrunk), String>),
    /// Matches on one page for search `id`: per match, a box per line it spans;
    /// `more` when the page had more than were reported.
    Found { generation: u64, id: u64, page: usize, hits: Vec<Vec<egui::Rect>>, more: bool },
}

/// One place a PDF form field shows on the arranged pages: the field (`forms::Field`,
/// its value the file's own), the page and its box in view points, and for a
/// box or button, the state it's on in.
#[derive(Clone, Debug)]
pub struct FormField {
    pub name: String,
    pub kind: crate::forms::Kind,
    pub value: String,
    pub read_only: bool,
    pub page: usize,
    pub rect: egui::Rect,
    pub on: Option<String>,
}

/// The form fields of `held` (as the file has them) where they show on `doc`,
/// its pages arranged as `layout`. None for a PDF without a form.
fn form_fields(doc: &PdfDocument, held: &crate::pages::Held, layout: Option<&crate::pages::Layout>) -> Vec<FormField> {
    if doc.form().is_none() {
        return Vec::new();
    }
    let Ok(fields) = held.bytes().and_then(|b| crate::forms::read(&b)) else { return Vec::new() };
    // Source page to the arranged pages showing it.
    let mut shown: HashMap<usize, Vec<usize>> = HashMap::new();
    let n = doc.pages().len() as usize;
    for t in 0..n {
        let src = match layout {
            None => Some(t),
            Some(l) => match l.pages.get(t).map(|p| &p.src) {
                Some(crate::pages::Src::Source { page }) => Some(*page),
                Some(_) => None,
                // Pages the source gained since it was arranged come at the end (`Layout::fit`).
                None => Some(l.source + t - l.pages.len()),
            },
        };
        if let Some(s) = src {
            shown.entry(s).or_default().push(t);
        }
    }
    let mut maps: HashMap<usize, Option<ViewToUser>> = HashMap::new();
    let mut out = Vec::new();
    for f in fields {
        for w in &f.widgets {
            for &t in shown.get(&w.page).map(Vec::as_slice).unwrap_or_default() {
                let m = maps.entry(t).or_insert_with(|| doc.pages().get(t as PdfPageIndex).ok().and_then(|p| ViewToUser::for_page(&p).ok()));
                let Some(m) = m else { continue };
                let [l, b, r, tp] = w.rect;
                let rect = egui::Rect::from_two_pos(m.unmap(pos2(l, b)), m.unmap(pos2(r, tp)));
                // Passwords aren't filled in (they'd be kept and exported in the clear).
                out.push(FormField { name: f.name.clone(), kind: f.kind.clone(), value: f.value.clone(), read_only: f.read_only || f.is_password(), page: t, rect, on: w.on.clone() });
            }
        }
    }
    out
}

/// The pages of `form` showing a field `values` fills in: their thumbnails
/// differ from the file's (`thumbs`).
fn filled_pages(form: &[FormField], values: &crate::forms::Values) -> HashSet<usize> {
    form.iter().filter(|f| values.contains_key(&f.name)).map(|f| f.page).collect()
}

pub struct Worker {
    tx: mpsc::Sender<Req>,
    pub rx: mpsc::Receiver<Resp>,
    pub keep: Arc<Mutex<Keep>>,
    /// Thumbnails go here, not to the worker (`thumbs`).
    thumbs: mpsc::Sender<Msg>,
}

impl Worker {
    pub fn spawn(ctx: egui::Context) -> anyhow::Result<Self> {
        let lib = find_pdfium()?;
        let (tx, req_rx) = mpsc::channel();
        let (resp_tx, rx) = mpsc::channel();
        let keep = Arc::new(Mutex::new(Keep::default()));
        let keep2 = keep.clone();
        let (ready_tx, ready_rx) = mpsc::channel();
        let thumbs = Thumbnailer::spawn(resp_tx.clone(), tx.clone(), keep.clone(), ctx.clone());
        let thumbs2 = thumbs.clone();
        std::thread::Builder::new().name("pdfium".into()).spawn(move || {
            let pdfium = match crate::pages::bind(&lib) {
                Ok(p) => {
                    let _ = ready_tx.send(Ok(()));
                    p
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("loading {}: {e}", lib.display())));
                    return;
                }
            };
            run(&pdfium, req_rx, resp_tx, keep2, thumbs2, ctx);
        })?;
        ready_rx.recv()?.map_err(anyhow::Error::msg)?;
        Ok(Self { tx, rx, keep, thumbs })
    }

    pub fn send(&self, req: Req) {
        if let Req::Render { generation, view, page, scale, size, layer: Layer::Thumb, .. } = req {
            let _ = self.thumbs.send(Msg::Want { generation, view, page, scale, size });
            return;
        }
        let _ = self.tx.send(req);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.thumbs.send(Msg::Quit);
    }
}

pub fn find_pdfium() -> anyhow::Result<PathBuf> {
    let name = Pdfium::pdfium_platform_library_name();
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            dirs.push(d.to_path_buf());
            dirs.push(d.join("../../vendor"));
        }
    }
    dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor"));
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/lib"));
    }
    dirs.push(PathBuf::from("/usr/lib"));
    dirs.into_iter()
        .map(|d| d.join(&name))
        .find(|p| p.exists())
        .ok_or_else(|| anyhow::anyhow!("libpdfium.so not found; run scripts/fetch-pdfium.sh"))
}

fn run(
    pdfium: &Pdfium,
    rx: mpsc::Receiver<Req>,
    tx: mpsc::Sender<Resp>,
    keep: Arc<Mutex<Keep>>,
    thumbs_tx: mpsc::Sender<Msg>,
    ctx: egui::Context,
) {
    // One open document per tab, by the generation it was opened as.
    let mut docs: HashMap<u64, PdfDocument> = HashMap::new();
    // Declared after `docs`, so dropped before them: a page must close before its document.
    let mut loaded = Loaded::default();
    let mut thumbs = Thumbs::default();
    // Declared after `docs` too: closed before them.
    let mut flat_pages = FlatPages::default();
    // Each document's source, held open as it was read, to open it again with flattened markups on a page.
    let mut sources: HashMap<u64, (crate::pages::Held, Option<Layout>)> = HashMap::new();
    let mut queue: VecDeque<Req> = VecDeque::new();
    // Thumbnails and a search take turns.
    let mut thumb_turn = false;
    loop {
        if queue.is_empty() {
            match rx.recv() {
                Ok(r) => queue.push_back(r),
                Err(_) => return,
            }
        }
        while let Ok(r) = rx.try_recv() {
            queue.push_back(r);
        }
        let Some(req) = next_request(&mut queue, &keep, &mut thumb_turn) else { continue };
        let resp = match req {
            Req::Open { generation, path, layout, restore, fields } => {
                let source = || pdfium.load_pdf_from_file(&path, None).map(|d| d.pages().len() as usize).map_err(|e| anyhow::anyhow!("{e:?}"));
                let held = crate::pages::Held::open(&path).and_then(|h| h.filled(pdfium, &fields));
                // First, so the stamp images it brings are in the library when its pages are shown without those stamps.
                let carried = match &held {
                    Ok(h) if restore => crate::pages::carried(pdfium, h),
                    _ => None,
                };
                match held.and_then(|h| Ok((crate::pages::open_held(pdfium, &h, layout.as_ref())?, h))).and_then(|(d, h)| Ok((page_sizes(&d)?, d, h))) {
                    // (Nothing to show: PDFium found no pages in what it could read.)
                    Ok((pages, ..)) if pages.is_empty() => Resp::OpenFailed { generation, error: "it has no pages Greenline can read; the file may be damaged".into() },
                    Ok((pages, d, held)) => {
                        // Arranged: the source's own page count, for pages it has gained since.
                        let source = if layout.is_some() { source().unwrap_or(0) } else { pages.len() };
                        // (Its thumbnails: sent before the viewer hears of it, so they find it.)
                        let form = form_fields(&d, &held, layout.as_ref());
                        docs.insert(generation, d);
                        sources.insert(generation, (held, layout.clone()));
                        let _ = thumbs_tx.send(Msg::Doc { generation, path: path.clone(), layout: layout.clone(), sizes: pages.clone(), filled: filled_pages(&form, &fields) });
                        Resp::Opened { generation, pages, source, carried, form }
                    }
                    Err(e) => Resp::OpenFailed { generation, error: crate::pdf::plain(&e.to_string()) },
                }
            }
            Req::Relayout { from, generation, path, layout, fields } => {
                loaded.forget(from);
                thumbs.forget(from);
                flat_pages.forget(from);
                docs.remove(&from);
                // The file it was read from, still: arranged anew, it's the same document.
                let kept = sources.remove(&from).map(|(h, _)| h);
                let _ = thumbs_tx.send(Msg::Close { generation: from });
                let held = kept.map_or_else(|| crate::pages::Held::open(&path), Ok).and_then(|h| h.filled(pdfium, &fields));
                match held.and_then(|h| Ok((crate::pages::open_held(pdfium, &h, layout.as_ref())?, h))).and_then(|(d, h)| Ok((page_sizes(&d)?, d, h))) {
                    Ok((pages, d, held)) => {
                        let form = form_fields(&d, &held, layout.as_ref());
                        docs.insert(generation, d);
                        sources.insert(generation, (held, layout.clone()));
                        let _ = thumbs_tx.send(Msg::Doc { generation, path: path.clone(), layout: layout.clone(), sizes: pages.clone(), filled: filled_pages(&form, &fields) });
                        Resp::Relaid { generation, pages, form }
                    }
                    Err(e) => Resp::RelayoutFailed { generation, error: crate::pdf::plain(&e.to_string()) },
                }
            }
            Req::Probe { path } => {
                let probed = crate::pages::store(&path).and_then(|name| {
                    let d = pdfium.load_pdf_from_file(&crate::pages::dir().join(&name), None).map_err(|e| anyhow::anyhow!("{e:?}"))?;
                    Ok((name, page_sizes(&d)?))
                });
                Resp::Probed(path, probed.map_err(|e| crate::pdf::plain(&e.to_string())))
            }
            Req::Render { generation, view, page, scale, origin, size, layer, flat, flat_key } => {
                let Some(d) = docs.get(&generation) else { continue };
                // A thumbnail made from this page's last whole-page render costs nothing.
                if layer == Layer::Thumb && flat.is_empty() {
                    if let Some(image) = thumbs.get(generation, page, size) {
                        if tx.send(Resp::Rendered { generation, view, page, scale, origin, layer, image, flat_key: 0 }).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                        continue;
                    }
                }
                let rendered = if flat.is_empty() {
                    loaded.get(d, generation, page).and_then(|p| Ok((render_page_region(p, scale, origin, size)?, vec2(p.width().value, p.height().value))))
                } else {
                    let open = || -> anyhow::Result<(PdfDocument, usize)> {
                        let (held, layout) = sources.get(&generation).ok_or_else(|| anyhow::anyhow!("not open"))?;
                        Ok((crate::pages::open_page(pdfium, held, layout.as_ref(), page)?, page))
                    };
                    flat_pages.get(open, (generation, page, flat_key), &flat).and_then(|p| Ok((render_page_region(p, scale, origin, size)?, vec2(p.width().value, p.height().value))))
                };
                match rendered {
                    Ok((image, page_size)) => {
                        let image = Arc::new(image);
                        if tx.send(Resp::Rendered { generation, view, page, scale, origin, layer, image: image.clone(), flat_key }).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                        // With flattened markups on it, it's no thumbnail of the page (those are kept by
                        // the page alone, and draw the markups over themselves).
                        if !flat.is_empty() {
                            continue;
                        }
                        if layer == Layer::Thumb {
                            let _ = thumbs_tx.send(Msg::Made { generation, page, image: image.clone() });
                        }
                        // A thumbnail the sidebar or overview is waiting for, from this
                        // whole-page render (after sending it, so the view isn't kept waiting).
                        let wanted = {
                            let k = keep.lock().unwrap();
                            k.thumbs_generation == generation && k.thumbs_missing.contains(&page)
                        };
                        if layer == Layer::Base && wanted {
                            let (thumb_scale, thumb_size) = thumb_size(page_size);
                            if let Some(thumb) = thumbs.add(generation, page, &image, thumb_size) {
                                let _ = thumbs_tx.send(Msg::Made { generation, page, image: thumb.clone() });
                                if tx.send(Resp::Rendered { generation, view, page, scale: thumb_scale, origin: [0, 0], layer: Layer::Thumb, image: thumb, flat_key: 0 }).is_err() {
                                    return;
                                }
                                ctx.request_repaint();
                            }
                        }
                        continue;
                    }
                    Err(e) => Resp::RenderFailed { generation, view, page, layer, error: crate::pdf::plain(&e.to_string()) },
                }
            }
            Req::PageText { generation, page } => {
                let Some(d) = docs.get(&generation) else { continue };
                let p = loaded.get(d, generation, page).ok();
                let text = p.and_then(|p| p.text().ok().map(|t| t.all())).unwrap_or_default();
                let runs = p
                    .and_then(|p| crate::pdf::text_runs(p).ok())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|r| (egui::Rect::from_min_max(pos2(r.rect[0] as f32, r.rect[1] as f32), pos2(r.rect[2] as f32, r.rect[3] as f32)), r.text))
                    .collect();
                Resp::PageText { generation, page, text, runs }
            }
            Req::Chars { generation, page } => {
                let Some(d) = docs.get(&generation) else { continue };
                let chars = loaded.get(d, generation, page).ok().and_then(|p| crate::pdf::chars(p).ok()).unwrap_or_default();
                Resp::Chars { generation, page, chars: Arc::new(chars) }
            }
            Req::Segments { generation, page } => {
                let Some(d) = docs.get(&generation) else { continue };
                let segs = loaded.get(d, generation, page).ok().and_then(|p| crate::pdf::segments(p).ok()).unwrap_or_default();
                Resp::Segments { generation, page, segs: Arc::new(segs) }
            }
            Req::Search { generation, id, mut pages, query } => {
                let Some(d) = docs.get(&generation) else { continue };
                let Some(page) = pages.pop_front() else { continue };
                // Searching every page goes past the loaded-page cache: load each one just for this.
                let (hits, more) = d.pages().get(page as PdfPageIndex).ok().and_then(|p| crate::pdf::search_page(&p, &query).ok()).unwrap_or_default();
                if !pages.is_empty() {
                    queue.push_back(Req::Search { generation, id, pages, query });
                }
                Resp::Found { generation, id, page, hits, more }
            }
            Req::Close { generation } => {
                // Its pages before the document they belong to.
                let _ = thumbs_tx.send(Msg::Close { generation });
                loaded.forget(generation);
                thumbs.forget(generation);
                flat_pages.forget(generation);
                docs.remove(&generation);
                sources.remove(&generation);
                continue;
            }
            Req::Snapshot { generation, page, outline, scale, flat, flat_key, cut } => {
                let cut = cut.then(|| (generation, page, outline.clone()));
                // (Answered even then, so "Taking the snapshot…" isn't left standing.)
                let Some(d) = docs.get(&generation) else {
                    let _ = tx.send(Resp::Snapshot(Err("the document changed; take it again".into()), cut));
                    ctx.request_repaint();
                    continue;
                };
                // The page as the canvas draws it (the same one, kept, when its renders made it).
                let p = if flat.is_empty() {
                    loaded.get(d, generation, page)
                } else {
                    let open = || -> anyhow::Result<(PdfDocument, usize)> {
                        let (held, layout) = sources.get(&generation).ok_or_else(|| anyhow::anyhow!("not open"))?;
                        Ok((crate::pages::open_page(pdfium, held, layout.as_ref(), page)?, page))
                    };
                    flat_pages.get(open, (generation, page, flat_key), &flat)
                };
                Resp::Snapshot(p.and_then(|p| snapshot(p, &outline, scale)).map_err(|e| e.to_string()), cut)
            }
            Req::Create { path, size, pages } => Resp::Created(create_blank(pdfium, &path, size, pages).map(|_| path).map_err(|e| e.to_string())),
            Req::Shrink { src, layout, fields, out, dpi } => Resp::Shrunk(shrink_with(pdfium, &src, layout.as_ref(), &fields, &out, dpi).map(|r| (out, r)).map_err(|e| e.to_string())),
            Req::Export { src, layout, fields, out, annots, mode, author, scales } => Resp::Exported(
                load_images(&annots)
                    .and_then(|images| export_with(pdfium, &src, layout.as_ref(), &fields, &out, &annots, &images, mode, &author, &scales))
                    .map(|n| (out, n))
                    .map_err(|e| e.to_string()),
            ),
        };
        if tx.send(resp).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

/// Open/Export first, then wanted tiles, then base renders the viewer still
/// wants, then wanted thumbnails and the current search page by page, in turn.
fn next_request(queue: &mut VecDeque<Req>, keep: &Mutex<Keep>, thumb_turn: &mut bool) -> Option<Req> {
    if let Some(i) = queue.iter().position(|r| !matches!(r, Req::Render { .. } | Req::Search { .. })) {
        return queue.remove(i);
    }
    // Drop renders superseded by a newer request for the same page, layer and tile.
    let mut seen = HashSet::new();
    let mut kept = VecDeque::new();
    while let Some(r) = queue.pop_back() {
        if let Req::Render { view, page, layer, origin, .. } = &r {
            if !seen.insert((*view, *page, *layer, *origin)) {
                continue;
            }
        }
        kept.push_front(r);
    }
    *queue = kept;
    let keep = keep.lock().unwrap();
    queue.retain(|r| match r {
        Req::Render { view, page, layer: Layer::Base, .. } => keep.base.contains(&(*view, *page)),
        Req::Render { generation, page, layer: Layer::Thumb, .. } => *generation == keep.thumbs_generation && keep.thumbs.contains(page),
        Req::Render { view, page, layer: Layer::Patch, origin, .. } => keep.tiles.contains(&(*view, *page, *origin)),
        _ => true,
    });
    // Tiles in the order asked for: the viewer asks for the middle of the view first.
    if let Some(i) = queue.iter().position(|r| matches!(r, Req::Render { layer: Layer::Patch, .. })) {
        return queue.remove(i);
    }
    if let Some(i) = queue.iter().position(|r| matches!(r, Req::Render { layer: Layer::Base, .. })) {
        return queue.remove(i);
    }
    // A search goes a page at a time between renders, taking turns with
    // thumbnails, so the view and the overview stay live; stale ones are dropped.
    queue.retain(|r| !matches!(r, Req::Search { id, .. } if *id != keep.search));
    let search = queue.iter().position(|r| matches!(r, Req::Search { .. }));
    let thumb = queue.iter().position(|r| matches!(r, Req::Render { layer: Layer::Thumb, .. }));
    *thumb_turn = !*thumb_turn;
    match (search, thumb) {
        (Some(s), Some(t)) => queue.remove(if *thumb_turn { t } else { s }),
        (Some(i), None) | (None, Some(i)) => queue.remove(i),
        (None, None) => queue.pop_front(),
    }
}

/// The region inside `outline` (view points) of `p` at `scale` px/pt, as the
/// canvas shows it: the page the worker draws (with its flattened markups when
/// there are any, `page_with_flat`) and the PDF's own comments over it, as
/// drawn by another program (a Revu markup is part of what's seen). Pixels
/// outside the outline are clear. Also its size in points.
pub fn snapshot(p: &PdfPage, outline: &[Pos2], scale: f32) -> anyhow::Result<(egui::ColorImage, Vec2)> {
    if outline.len() < 3 {
        anyhow::bail!("a snapshot needs at least three corners");
    }
    let sheet = Rect::from_min_size(Pos2::ZERO, vec2(p.width().value, p.height().value));
    let bounds = outline.iter().fold(Rect::NOTHING, |r, q| r.union(Rect::from_min_max(*q, *q))).intersect(sheet);
    if !bounds.is_positive() {
        anyhow::bail!("the outline is off the sheet");
    }
    // At most 4000 px across.
    let scale = scale.min(4000.0 / bounds.width().max(bounds.height()));
    let origin = [(bounds.min.x * scale).floor() as i32, (bounds.min.y * scale).floor() as i32];
    let size = [((bounds.max.x * scale).ceil() as i32 - origin[0]).max(1) as usize, ((bounds.max.y * scale).ceil() as i32 - origin[1]).max(1) as usize];
    let mut image = render_page_region(p, scale, origin, size)?;
    // Outside the outline: clear (each pixel by its middle, even-odd).
    let pts: Vec<Pos2> = outline.iter().map(|q| pos2(q.x * scale - origin[0] as f32, q.y * scale - origin[1] as f32)).collect();
    for y in 0..size[1] {
        let cy = y as f32 + 0.5;
        // Where the outline crosses this row, left to right.
        let mut xs: Vec<f32> = (0..pts.len())
            .filter_map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                ((a.y <= cy) != (b.y <= cy)).then(|| a.x + (cy - a.y) / (b.y - a.y) * (b.x - a.x))
            })
            .collect();
        xs.sort_by(f32::total_cmp);
        let inside = |x: f32| xs.iter().filter(|&&c| c < x).count() % 2 == 1;
        for x in 0..size[0] {
            if !inside(x as f32 + 0.5) {
                image.pixels[y * size[0] + x] = egui::Color32::TRANSPARENT;
            }
        }
    }
    Ok((image, size_pt(size, scale)))
}

fn size_pt(size: [usize; 2], scale: f32) -> Vec2 {
    vec2(size[0] as f32, size[1] as f32) / scale
}

/// Writes a new PDF of `pages` blank pages of `size` points. It never replaces
/// a file: `path` is created exclusively (failing if anything is there), and
/// removed again if writing fails.
pub fn create_blank(pdfium: &Pdfium, path: &Path, size: Vec2, pages: usize) -> anyhow::Result<()> {
    let mut doc = pdfium.create_new_pdf()?;
    for _ in 0..pages.max(1) {
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(size.x), PdfPoints::new(size.y)))?;
    }
    let bytes = doc.save_to_bytes()?;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists { anyhow::anyhow!("{} already exists", path.display()) } else { anyhow::Error::from(e) }
    })?;
    let written = std::io::Write::write_all(&mut f, &bytes).and_then(|_| f.sync_all());
    if let Err(e) = written {
        drop(f);
        let _ = std::fs::remove_file(path);
        return Err(e.into());
    }
    Ok(())
}

/// Every page's displayed size (after /Rotate and the CropBox) in points, read
/// from the page tree without loading the pages: loading one parses all its
/// content, which for a big drawing set took most of the time to open it.
pub fn page_sizes(doc: &PdfDocument) -> Result<Vec<Vec2>, PdfiumError> {
    Ok(doc.pages().page_sizes()?.iter().map(|r| vec2(r.width().value, r.height().value)).collect())
}

pub fn render_region(doc: &PdfDocument, page: usize, scale: f32, origin: [i32; 2], size: [usize; 2]) -> anyhow::Result<egui::ColorImage> {
    render_page_region(&doc.pages().get(page as PdfPageIndex)?, scale, origin, size)
}

/// Page `page` of `doc` with `flat` (flattened markups and erased areas) on the
/// sheet: `doc` is the document opened again just for this (as the worker opened
/// it, so its hidden layers, form fields and the rest draw just as they do; `page`
/// counted in it), with
/// them added to the page's objects (never written into its content), so the PDF's
/// own comments draw over them as in an export. Everything they take (fonts, images
/// and their masks) is that document's, let go with it; the worker's own copy is
/// never touched. A markup whose picture can't be read is left out (it's missing
/// on the canvas too).
fn page_with_flat<'a>((mut doc, page): (PdfDocument<'a>, usize), flat: &[Annot]) -> anyhow::Result<FlatPage<'a>> {
    let mut fonts = TextFonts::for_doc(&mut doc);
    let mut pictures = HashMap::new();
    for a in flat {
        if let crate::annot::Kind::Image { image, .. } = &a.kind {
            if !pictures.contains_key(image) {
                if let Ok(img) = crate::stamps::decode(image) {
                    pictures.insert(image.clone(), img);
                }
            }
        }
    }
    let mut images = Images { src: &pictures, scaled: HashMap::new(), opaque: HashMap::new() };
    let mut p = doc.pages().get(page as PdfPageIndex)?;
    p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
    let m = ViewToUser::for_page(&p)?;
    for a in flat.iter().filter(|a| !matches!(&a.kind, crate::annot::Kind::Image { image, .. } if !pictures.contains_key(image))) {
        emit_prims(&mut doc, p.objects_mut(), &m, a.prims(), &mut fonts, &mut images)?;
    }
    Ok(FlatPage { page: p, _doc: doc })
}

/// A page with flattened markups on it, and the copy of the document it's in.
struct FlatPage<'a> {
    // Before the document: a page closes before its document.
    page: PdfPage<'a>,
    _doc: PdfDocument<'a>,
}

/// Pages with flattened markups on them (`page_with_flat`), by generation, page and
/// `flat_key`: made once for a set of them and drawn from at any scale or tile,
/// so rendering again adds nothing; a few kept, the oldest closed.
#[derive(Default)]
struct FlatPages<'a> {
    pages: Vec<((u64, usize, u64), FlatPage<'a>)>,
}

const FLAT_PAGES: usize = 3;

impl<'a> FlatPages<'a> {
    /// `open` opens the page's document again, when this set isn't kept.
    fn get(&mut self, open: impl FnOnce() -> anyhow::Result<(PdfDocument<'a>, usize)>, key: (u64, usize, u64), flat: &[Annot]) -> anyhow::Result<&PdfPage<'a>> {
        if let Some(i) = self.pages.iter().position(|(k, _)| *k == key) {
            let e = self.pages.remove(i);
            self.pages.push(e);
        } else {
            // The page's earlier set of them is done with.
            self.pages.retain(|(k, _)| (k.0, k.1) != (key.0, key.1));
            let p = page_with_flat(open()?, flat)?;
            if self.pages.len() >= FLAT_PAGES {
                self.pages.remove(0);
            }
            self.pages.push((key, p));
        }
        Ok(&self.pages.last().unwrap().1.page)
    }

    fn forget(&mut self, generation: u64) {
        self.pages.retain(|(k, _)| k.0 != generation);
    }
}

/// Renders the region `origin..origin+size` (pixels) of `p` drawn at `scale` px/pt.
pub fn render_page_region(p: &PdfPage, scale: f32, origin: [i32; 2], size: [usize; 2]) -> anyhow::Result<egui::ColorImage> {
    let full_w = (p.width().value * scale).round().max(1.0) as Pixels;
    let full_h = (p.height().value * scale).round().max(1.0) as Pixels;
    // PDFium writes RGBA straight away (no swizzle afterwards), onto white.
    let cfg = PdfRenderConfig::new()
        .set_fixed_size(full_w, full_h)
        .set_origin(-origin[0] as Pixels, -origin[1] as Pixels)
        .set_reverse_byte_order(true)
        .render_annotations(true);
    let mut bmp = PdfBitmap::empty(size[0] as Pixels, size[1] as Pixels, PdfBitmapFormat::BGRA)?;
    p.render_into_bitmap_with_config(&mut bmp, &cfg)?;
    Ok(opaque_image(&bmp.as_raw_bytes(), size))
}

/// A rendered page (RGBA rows, maybe padded) as an image. Pages are opaque, so
/// the pixels need no unpremultiplying: each is taken as it is, fully opaque.
fn opaque_image(raw: &[u8], size: [usize; 2]) -> egui::ColorImage {
    let [w, h] = size;
    let stride = raw.len().checked_div(h).unwrap_or(0);
    let mut pixels = Vec::with_capacity(w * h);
    for row in raw.chunks_exact(stride.max(1)).take(h) {
        pixels.extend(row[..w * 4].as_chunks::<4>().0.iter().map(|c| egui::Color32::from_rgba_premultiplied(c[0], c[1], c[2], 255)));
    }
    egui::ColorImage::new(size, pixels)
}

/// Pages loaded lately, kept so the next render of one (a sharper patch after
/// panning, a re-render after zooming) needn't parse its content again or
/// decode its images again: PDFium keeps decoded images with the page.
#[derive(Default)]
struct Loaded<'a> {
    /// Most recently used last.
    pages: Vec<((u64, usize), PdfPage<'a>)>,
}

/// Loaded pages kept: a scanned sheet's decoded image can be large.
const LOADED_PAGES: usize = 4;

impl<'a> Loaded<'a> {
    fn get(&mut self, doc: &PdfDocument<'a>, generation: u64, page: usize) -> anyhow::Result<&PdfPage<'a>> {
        let key = (generation, page);
        if let Some(i) = self.pages.iter().position(|(k, _)| *k == key) {
            let e = self.pages.remove(i);
            self.pages.push(e);
        } else {
            let p = doc.pages().get(page as PdfPageIndex)?;
            if self.pages.len() >= LOADED_PAGES {
                self.pages.remove(0);
            }
            self.pages.push((key, p));
        }
        Ok(&self.pages.last().unwrap().1)
    }

    fn forget(&mut self, generation: u64) {
        self.pages.retain(|((g, _), _)| *g != generation);
    }
}

/// Thumbnail size: physical pixels on the long side.
pub(crate) const THUMB_PX: f32 = 420.0;

/// The scale (px/pt) and pixel size of the thumbnail of a page `s` points in size.
pub fn thumb_size(s: Vec2) -> (f32, [usize; 2]) {
    let scale = THUMB_PX / s.x.max(s.y);
    (scale, [(s.x * scale).round().max(1.0) as usize, (s.y * scale).round().max(1.0) as usize])
}

/// Thumbnails shrunk from whole-page renders, so a page seen in the main view
/// needn't be rendered again for the sidebar or overview.
#[derive(Default)]
struct Thumbs {
    /// Most recently made last.
    made: VecDeque<((u64, usize), Arc<egui::ColorImage>)>,
}

impl Thumbs {
    /// A thumbnail of `size` from a whole-page render, unless the render is smaller.
    fn add(&mut self, generation: u64, page: usize, image: &egui::ColorImage, size: [usize; 2]) -> Option<Arc<egui::ColorImage>> {
        if image.size[0] < size[0] || image.size[1] < size[1] {
            return None;
        }
        let thumb = Arc::new(shrink_image(image, size));
        self.made.retain(|(key, _)| *key != (generation, page));
        if self.made.len() >= 64 {
            self.made.pop_front();
        }
        self.made.push_back(((generation, page), thumb.clone()));
        Some(thumb)
    }

    /// The page's thumbnail if one was made at `size`.
    fn get(&self, generation: u64, page: usize, size: [usize; 2]) -> Option<Arc<egui::ColorImage>> {
        self.made.iter().find(|(k, t)| *k == (generation, page) && t.size == size).map(|(_, t)| t.clone())
    }

    fn forget(&mut self, generation: u64) {
        self.made.retain(|((g, _), _)| *g != generation);
    }
}

/// `image` shrunk to `size`. Each pixel covers a block of the original and is
/// halfway between the block's average and its darkest: a thin dark line keeps
/// showing as a line (a plain average would fade it to nearly white, where a
/// direct small render draws it a pixel wide). One pass over the rows, in order.
fn shrink_image(image: &egui::ColorImage, size: [usize; 2]) -> egui::ColorImage {
    let [sw, sh] = image.size;
    let [w, h] = size;
    debug_assert!(sw >= w && sh >= h, "shrink only");
    let raw = image.as_raw();
    // Source columns where each output column starts (and one past the end).
    let cols: Vec<usize> = (0..=w).map(|x| x * sw / w).collect();
    let mut pixels = Vec::with_capacity(w * h);
    let mut sum = vec![0u32; 3 * w];
    let mut min = vec![255u8; 3 * w];
    for y in 0..h {
        let (y0, y1) = (y * sh / h, (y + 1) * sh / h);
        sum.fill(0);
        min.fill(255);
        for row in raw[y0 * sw * 4..y1 * sw * 4].chunks_exact(sw * 4) {
            for x in 0..w {
                let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
                let (mut mr, mut mg, mut mb) = (255u8, 255u8, 255u8);
                for p in row[cols[x] * 4..cols[x + 1] * 4].as_chunks::<4>().0 {
                    r += p[0] as u32;
                    g += p[1] as u32;
                    b += p[2] as u32;
                    mr = mr.min(p[0]);
                    mg = mg.min(p[1]);
                    mb = mb.min(p[2]);
                }
                let (s, m) = (&mut sum[3 * x..3 * x + 3], &mut min[3 * x..3 * x + 3]);
                s[0] += r;
                s[1] += g;
                s[2] += b;
                m[0] = m[0].min(mr);
                m[1] = m[1].min(mg);
                m[2] = m[2].min(mb);
            }
        }
        for x in 0..w {
            let n = ((y1 - y0) * (cols[x + 1] - cols[x])).max(1) as u32;
            let v = |i: usize| ((sum[3 * x + i] / n + min[3 * x + i] as u32) / 2) as u8;
            pixels.push(egui::Color32::from_rgb(v(0), v(1), v(2)));
        }
    }
    egui::ColorImage::new(size, pixels)
}

// ---------------------------------------------------------------------------
// Flattened export

/// Maps page-local view points (displayed page, y down) to PDF user space,
/// using PDFium's own device<->page transform so /Rotate and CropBox are honoured.
#[derive(Clone, Copy, Debug)]
pub struct ViewToUser {
    o: Pos2,
    u: Vec2,
    v: Vec2,
}

impl ViewToUser {
    pub fn for_page(page: &PdfPage) -> anyhow::Result<Self> {
        let (w, h) = (page.width().value, page.height().value);
        let (wp, hp) = ((w * 10.0).round() as Pixels, (h * 10.0).round() as Pixels);
        let cfg = PdfRenderConfig::new().set_fixed_size(wp, hp);
        let pt = |x: Pixels, y: Pixels| -> anyhow::Result<Pos2> {
            let (px, py) = page.pixels_to_points(x, y, &cfg)?;
            Ok(pos2(px.value, py.value))
        };
        let o = pt(0, 0)?;
        let (vw, vh) = (wp as f32 / 10.0, hp as f32 / 10.0);
        Ok(Self { o, u: (pt(wp, 0)? - o) / vw, v: (pt(0, hp)? - o) / vh })
    }

    pub fn map(&self, p: Pos2) -> Pos2 {
        self.o + self.u * p.x + self.v * p.y
    }

    /// PDF points per view point.
    pub fn scale(&self) -> f32 {
        self.u.length()
    }

    /// The extent in PDF user space of a view rectangle: [left, bottom, right, top].
    pub fn rect(&self, r: Rect) -> [f32; 4] {
        let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].map(|p| self.map(p));
        let (mut lo, mut hi) = (corners[0], corners[0]);
        for c in &corners[1..] {
            lo = lo.min(*c);
            hi = hi.max(*c);
        }
        [lo.x, lo.y, hi.x, hi.y]
    }

    /// This map for view points that `f` (a turn, a shift: affine) takes to
    /// this one's: `map(f(p))`.
    pub fn before(&self, f: impl Fn(Pos2) -> Pos2) -> Self {
        let o = self.map(f(Pos2::ZERO));
        Self { o, u: self.map(f(pos2(1.0, 0.0))) - o, v: self.map(f(pos2(0.0, 1.0))) - o }
    }

    /// Its numbers, to keep (`from_parts` makes it again).
    pub fn parts(&self) -> [f32; 6] {
        [self.o.x, self.o.y, self.u.x, self.u.y, self.v.x, self.v.y]
    }

    pub fn from_parts(p: [f32; 6]) -> Self {
        Self { o: pos2(p[0], p[1]), u: vec2(p[2], p[3]), v: vec2(p[4], p[5]) }
    }

    /// PDF user space back to view points.
    pub fn unmap(&self, q: Pos2) -> Pos2 {
        let d = q - self.o;
        let det = self.u.x * self.v.y - self.u.y * self.v.x;
        pos2((d.x * self.v.y - d.y * self.v.x) / det, (self.u.x * d.y - self.u.y * d.x) / det)
    }
}

fn color(c: Rgb, a: u8) -> PdfColor {
    PdfColor::new(c[0], c[1], c[2], a)
}

fn path_object<'a>(doc: &PdfDocument<'a>, pts: &[Pos2], closed: bool, stroke: Option<(Rgb, f32)>, fill: Option<PdfColor>) -> anyhow::Result<PdfPagePathObject<'a>> {
    let p0 = pts[0];
    let mut obj = PdfPagePathObject::new(
        doc,
        PdfPoints::new(p0.x),
        PdfPoints::new(p0.y),
        stroke.map(|(c, _)| color(c, 255)),
        stroke.map(|(_, w)| PdfPoints::new(w)),
        fill,
    )?;
    for p in &pts[1..] {
        obj.line_to(PdfPoints::new(p.x), PdfPoints::new(p.y))?;
    }
    if closed {
        obj.close_path()?;
    }
    obj.set_line_join(PdfPageObjectLineJoin::Round)?;
    obj.set_line_cap(PdfPageObjectLineCap::Round)?;
    Ok(obj)
}

/// Characters the standard Helvetica (WinAnsiEncoding) can show.
fn win_ansi(c: char) -> bool {
    matches!(c as u32, 0x20..=0x7e | 0xa0..=0xff) || "€‚ƒ„…†‡ˆ‰Š‹ŒŽ‘’“”•–—˜™š›œžŸ".contains(c)
}

/// Normalise symbols common in drawing notes to ones our fonts carry.
fn normalise(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '⌀' | '∅' => 'Ø',
            '−' => '-',
            '\u{a0}' => ' ',
            c => c,
        })
        // Soft hyphens are invisible on screen; PDFium's Helvetica mapping garbles them.
        .filter(|&c| c != '\u{ad}')
        .collect()
}

/// Splits a line into runs that share a font: `None` = built-in Helvetica,
/// `Some(i)` = `fonts::faces()[i]`. Characters no font has become '?'; the
/// second value counts them.
fn font_runs(text: &str) -> (Vec<(Option<usize>, String)>, usize) {
    let mut runs: Vec<(Option<usize>, String)> = Vec::new();
    let mut missing = 0;
    for c in normalise(text).chars() {
        let (key, c) = if win_ansi(c) {
            (None, c)
        } else if let Some(i) = crate::fonts::face_for(c).filter(|_| (c as u32) <= 0xffff) {
            // PDFium's text path only handles the Basic Multilingual Plane.
            (Some(i), c)
        } else {
            missing += 1;
            (None, '?')
        };
        match runs.last_mut() {
            Some((k, s)) if *k == key => s.push(c),
            _ => runs.push((key, c.to_string())),
        }
    }
    (runs, missing)
}

/// How markups are written into the exported PDF.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExportMode {
    /// Burned into the page content: what you see is what everyone gets.
    Flatten,
    /// One annotation per markup, with the identical appearance and the note
    /// text as its comment: native (`native`), so Bluebeam/Acrobat users can
    /// edit a note's text or a line's ends as well as move, reply to or delete
    /// them; stamps and signatures stay stamps.
    Editable,
}

/// Highest resolution an image is embedded at, for its placed size.
const IMAGE_DPI: f32 = 600.0;

/// Library images used by `annots`, decoded. A missing one fails the export
/// rather than sending out a sheet without its seal.
pub fn load_images(annots: &[Annot]) -> anyhow::Result<HashMap<String, image::RgbaImage>> {
    let mut out = HashMap::new();
    for a in annots {
        if let crate::annot::Kind::Image { image, name, .. } = &a.kind {
            if !out.contains_key(image) {
                let img = crate::stamps::decode(image).map_err(|e| anyhow::anyhow!("stamp \"{name}\" on page {}: {e}", a.page + 1))?;
                out.insert(image.clone(), img);
            }
        }
    }
    Ok(out)
}

/// Highest resolution a photo (an image with no transparency) is embedded at:
/// plenty for print, and as a JPEG a fraction of the size.
const PHOTO_DPI: f32 = 300.0;

/// JPEG quality for photos embedded on export.
const PHOTO_QUALITY: u8 = 88;

/// An image ready to embed: a seal or signature with transparency as pixels
/// (kept lossless, with its alpha), or a photo as a JPEG.
enum Embed {
    Pixels(image::DynamicImage),
    Jpeg(Vec<u8>),
}

/// Images for image prims, scaled for their placed size (cached, since a stamp
/// copied to every sheet has the same size on each).
struct Images<'i> {
    src: &'i HashMap<String, image::RgbaImage>,
    scaled: HashMap<(String, u32, u32), Embed>,
    opaque: HashMap<String, bool>,
}

impl Images<'_> {
    fn get(&mut self, name: &str, size_pt: Vec2) -> anyhow::Result<&Embed> {
        let img = self.src.get(name).ok_or_else(|| anyhow::anyhow!("image {name} not loaded"))?;
        let photo = *self.opaque.entry(name.to_string()).or_insert_with(|| img.pixels().all(|p| p[3] == 255));
        let dpi = if photo { PHOTO_DPI } else { IMAGE_DPI };
        let k = (size_pt.x.max(size_pt.y) / 72.0 * dpi / img.width().max(img.height()) as f32).min(1.0);
        let (w, h) = (((img.width() as f32 * k).round() as u32).max(1), ((img.height() as f32 * k).round() as u32).max(1));
        let key = (name.to_string(), w, h);
        if !self.scaled.contains_key(&key) {
            let scaled = if (w, h) == img.dimensions() { img.clone() } else { image::imageops::resize(img, w, h, image::imageops::FilterType::Lanczos3) };
            let embed = if photo {
                let rgb = image::DynamicImage::ImageRgba8(scaled).to_rgb8();
                let mut jpeg = Vec::new();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, PHOTO_QUALITY).encode_image(&rgb)?;
                Embed::Jpeg(jpeg)
            } else {
                Embed::Pixels(image::DynamicImage::ImageRgba8(scaled))
            };
            self.scaled.insert(key.clone(), embed);
        }
        Ok(&self.scaled[&key])
    }
}

/// Fonts for text prims: built-in Helvetica plus system faces embedded on demand.
struct TextFonts {
    /// Helvetica, -Bold, -Oblique, -BoldOblique (indexed bold * 1 + italic * 2).
    helvetica: [PdfFontToken; 4],
    /// By system face and whether its bold / italic version was used.
    embedded: std::collections::HashMap<(usize, bool, bool), PdfFontToken>,
    missing: usize,
}

impl TextFonts {
    /// The standard faces, loaded into `doc`; system faces are loaded as text needs them.
    fn for_doc(doc: &mut PdfDocument) -> Self {
        let f = doc.fonts_mut();
        let helvetica = [f.helvetica(), f.helvetica_bold(), f.helvetica_oblique(), f.helvetica_bold_oblique()];
        TextFonts { helvetica, embedded: Default::default(), missing: 0 }
    }
}

/// Adds `prims` (page view points) to `objects` — a page's content or an
/// annotation's appearance — mapped into PDF user space by `m`.
fn emit_prims<'a>(
    doc: &mut PdfDocument<'a>,
    objects: &mut impl PdfPageObjectsCommon<'a>,
    m: &ViewToUser,
    prims: Vec<Prim>,
    fonts: &mut TextFonts,
    images: &mut Images,
) -> anyhow::Result<()> {
    // Unit vectors for upright text: baseline runs along +u, glyph "up" is -v.
    let (ux, uy) = (m.u.normalized(), (-m.v).normalized());
    let k = m.u.length();
    let mut prims = prims.into_iter().peekable();
    while let Some(prim) = prims.next() {
        match prim {
            Prim::Segments { segs, offset, width, color: c, .. } if !segs.is_empty() => {
                // One path object for the whole hatch: far smaller than one per segment.
                let first = m.map(segs[0][0] + offset);
                let mut obj = PdfPagePathObject::new(doc, PdfPoints::new(first.x), PdfPoints::new(first.y), Some(color(c, 255)), Some(PdfPoints::new(width * k)), None)?;
                for (i, [a, b]) in segs.iter().enumerate() {
                    let (a, b) = (m.map(*a + offset), m.map(*b + offset));
                    if i > 0 {
                        obj.move_to(PdfPoints::new(a.x), PdfPoints::new(a.y))?;
                    }
                    // A dot: a zero-length segment, which round caps draw as a dot.
                    obj.line_to(PdfPoints::new(b.x), PdfPoints::new(b.y))?;
                }
                obj.set_line_cap(PdfPageObjectLineCap::Round)?;
                objects.add_path_object(obj)?;
            }
            Prim::Stroke { pts, closed, width, color: c } if pts.len() >= 2 => {
                // A run of strokes alike (a dashed or patterned line) becomes one path
                // of many subpaths: one object, not hundreds.
                let pts: Vec<Pos2> = pts.iter().map(|p| m.map(*p)).collect();
                let mut obj = path_object(doc, &pts, closed, Some((c, width * k)), None)?;
                while let Some(Prim::Stroke { pts, closed, width: w2, color: c2 }) = prims.peek() {
                    if *w2 != width || *c2 != c || pts.len() < 2 {
                        break;
                    }
                    let first = m.map(pts[0]);
                    obj.move_to(PdfPoints::new(first.x), PdfPoints::new(first.y))?;
                    for p in &pts[1..] {
                        let p = m.map(*p);
                        obj.line_to(PdfPoints::new(p.x), PdfPoints::new(p.y))?;
                    }
                    if *closed {
                        obj.close_path()?;
                    }
                    prims.next();
                }
                objects.add_path_object(obj)?;
            }
            Prim::Fill { pts, color: c, alpha, outline } if pts.len() >= 3 => {
                let pts: Vec<Pos2> = pts.iter().map(|p| m.map(*p)).collect();
                let outline = outline.map(|(oc, w)| (oc, w * k));
                let obj = path_object(doc, &pts, true, outline, Some(color(c, alpha)))?;
                objects.add_path_object(obj)?;
            }
            Prim::Text { origin, text, size, color: c, bold, italic } => {
                let (runs, lost) = font_runs(&text);
                fonts.missing += lost;
                let mut x = 0.0;
                for (key, run) in runs {
                    let f = match key {
                        None => fonts.helvetica[bold as usize + 2 * italic as usize],
                        Some(i) => {
                            // Characters beyond WinAnsi in a bold or italic note: the styled
                            // face of the Helvetica-metric font where the system has one.
                            let styled = (i == 0 && (bold || italic)).then(|| crate::fonts::styled(bold, italic)).flatten().filter(|f| run.chars().all(|c| f.covers(c)));
                            let key = (i, styled.is_some() && bold, styled.is_some() && italic);
                            match fonts.embedded.get(&key) {
                                Some(t) => *t,
                                None => {
                                    let path = styled.map_or(&crate::fonts::faces()[i].path, |f| &f.path);
                                    let t = doc.fonts_mut().load_true_type_from_file(path, true)?;
                                    fonts.embedded.insert(key, t);
                                    t
                                }
                            }
                        }
                    };
                    let o = m.map(origin) + ux * (x * k);
                    x += crate::annot::text_width_b(&run, size, bold);
                    let mut obj = PdfPageTextObject::new(doc, &run, f, PdfPoints::new(size * k))?;
                    obj.set_fill_color(color(c, 255))?;
                    obj.apply_matrix(PdfMatrix::new(ux.x, ux.y, uy.x, uy.y, o.x, o.y))?;
                    objects.add_text_object(obj)?;
                }
            }
            Prim::Image { rect, image } => {
                // Image space is the unit square with the picture's top edge at y = 1.
                let (bl, br, tl) = (m.map(rect.left_bottom()), m.map(rect.right_bottom()), m.map(rect.left_top()));
                let mut obj = match images.get(&image, rect.size() * k)? {
                    Embed::Pixels(img) => PdfPageImageObject::new(doc, img)?,
                    Embed::Jpeg(jpeg) => PdfPageImageObject::new_from_jpeg_reader(doc, std::io::Cursor::new(jpeg.clone()))?,
                };
                obj.apply_matrix(PdfMatrix::new(br.x - bl.x, br.y - bl.y, tl.x - bl.x, tl.y - bl.y, bl.x, bl.y))?;
                objects.add_image_object(obj)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// A flattened copy of `src` with `annots` drawn in, for the command line's renders.
/// (Only to look at: what's erased is covered, not taken out.)
pub fn flatten(pdfium: &Pdfium, src: &Path, layout: Option<&Layout>, out: &Path, annots: &[Annot]) -> anyhow::Result<usize> {
    let images = load_images(annots)?;
    Ok(export_as(pdfium, src, layout, &Default::default(), out, annots, &images, ExportMode::Flatten, "Greenline", &[], false)?.missing)
}

/// What an export has to say for itself.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Exported {
    /// Characters no font had.
    pub missing: usize,
    /// Pages (from 0) made pictures, since what's erased on them couldn't be
    /// taken out any other way (`redact`).
    pub pictures: Vec<usize>,
}

/// Erased areas by page, taken out of what's under them in turns.
type Areas = std::collections::BTreeMap<usize, Vec<Vec<Pos2>>>;

/// The order a flattened export with erased areas is made in: what's erased
/// comes out of the PDF's own content first, then, where a flattened markup lies
/// under an area erased over it, that's burned in and the area taken out again.
/// Each turn: the areas, and how many of the page's markups (in drawing order)
/// are burned in before they're taken out.
fn erasing(annots: &[Annot]) -> Vec<(Vec<Annot>, Areas)> {
    let burned = crate::annot::burned_with_erasure(annots);
    let mut turns: Vec<(Vec<Annot>, Areas)> = Vec::new();
    let mut pages: Vec<usize> = annots.iter().filter(|a| a.style.erase).map(|a| a.page).collect();
    pages.sort();
    pages.dedup();
    for page in pages {
        let sheet: Vec<&Annot> = annots.iter().enumerate().filter(|(i, a)| a.page == page && (a.style.flat || burned.contains(i))).map(|(_, a)| a).collect();
        let (mut turn, mut under) = (0, Vec::new());
        for a in sheet {
            if let (true, Kind::Poly { pts, .. }) = (a.style.erase, &a.kind) {
                let over = Rect::from_points(pts);
                if under.iter().any(|u: &&Annot| !u.style.erase && u.bounds().expand(u.width + 1.0).intersects(over)) {
                    turn += 1;
                    turns.resize_with(turns.len().max(turn + 1), Default::default);
                    turns[turn].0.extend(under.drain(..).cloned());
                }
                turns.resize_with(turns.len().max(turn + 1), Default::default);
                turns[turn].1.entry(page).or_default().push(pts.clone());
            }
            under.push(a);
        }
    }
    turns
}

/// Writes `annots` onto a copy of `src` (its pages arranged as `layout`) and saves it to `out`. Returns how many
/// characters had no font. Annotations already in the PDF are left as they are
/// (PDFium's flatten can resize pages and drop comments).
#[allow(clippy::too_many_arguments)]
pub fn export(
    pdfium: &Pdfium,
    src: &Path,
    layout: Option<&Layout>,
    out: &Path,
    annots: &[Annot],
    images: &HashMap<String, image::RgbaImage>,
    mode: ExportMode,
    author: &str,
    scales: &[crate::measure::Scale],
) -> anyhow::Result<Exported> {
    export_with(pdfium, src, layout, &Default::default(), out, annots, images, mode, author, scales)
}

/// `export`, with `fields` filled into the PDF's own form fields (`forms`): they stay
/// fields, filled, in either mode. What's erased is gone for good from a flattened
/// export (`redact`); an editable one covers it.
#[allow(clippy::too_many_arguments)]
pub fn export_with(
    pdfium: &Pdfium,
    src: &Path,
    layout: Option<&Layout>,
    fields: &crate::forms::Values,
    out: &Path,
    annots: &[Annot],
    images: &HashMap<String, image::RgbaImage>,
    mode: ExportMode,
    author: &str,
    scales: &[crate::measure::Scale],
) -> anyhow::Result<Exported> {
    export_as(pdfium, src, layout, fields, out, annots, images, mode, author, scales, mode == ExportMode::Flatten)
}

/// Files made on the way, removed when this goes.
struct Gone(Vec<PathBuf>);

impl Drop for Gone {
    fn drop(&mut self) {
        for f in &self.0 {
            let _ = std::fs::remove_file(f);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn export_as(
    pdfium: &Pdfium,
    src: &Path,
    layout: Option<&Layout>,
    fields: &crate::forms::Values,
    out: &Path,
    annots: &[Annot],
    images: &HashMap<String, image::RgbaImage>,
    mode: ExportMode,
    author: &str,
    scales: &[crate::measure::Scale],
    take_out: bool,
) -> anyhow::Result<Exported> {
    // Unique per process and export so concurrent exports can't share a temp file.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = || SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = |what: &str| out.with_extension(format!("pdf.{}-{}.{what}", std::process::id(), seq()));
    let turns = if take_out { erasing(annots) } else { Vec::new() };
    // (Declared before the document: removed once it's let go.)
    let mut made = Gone(Vec::new());
    let arranged = part("arranged");
    let (mut doc, arranged) = crate::pages::open_to_write(pdfium, src, layout, fields, &arranged)?;
    made.0.extend(arranged);
    let mut done = Exported::default();
    let mut rest = annots.to_vec();
    for (under, areas) in turns {
        // As PDFium writes it: only what the file holds now, whatever it held before.
        let (whole, less) = (part("whole"), part("less"));
        made.0.extend([whole.clone(), less.clone()]);
        if under.is_empty() {
            doc.save_to_file(&whole)?;
            drop(doc);
        } else {
            done.missing += write_export(doc, layout, &whole, &under, images, mode, author, scales, seq())?;
            // (The first of each: ids needn't be unique.)
            for u in &under {
                if let Some(i) = rest.iter().position(|r| r == u) {
                    rest.remove(i);
                }
            }
        }
        done.pictures.extend(crate::redact::erase(pdfium, &whole, &less, &areas)?);
        doc = pdfium.load_pdf_from_file(&less, None)?;
    }
    done.pictures.sort();
    done.pictures.dedup();
    done.missing += write_export(doc, layout, out, &rest, images, mode, author, scales, seq())?;
    Ok(done)
}

/// `export`'s work on the document opened for it (let go before the arranged copy it was read from is removed).
#[allow(clippy::too_many_arguments)]
fn write_export(mut doc: PdfDocument, layout: Option<&Layout>, out: &Path, annots: &[Annot], images: &HashMap<String, image::RgbaImage>, mode: ExportMode, author: &str, scales: &[crate::measure::Scale], seq: u64) -> anyhow::Result<usize> {
    // Markups an earlier editable export of this file carried are ours to
    // write again (or not), never to keep as well.
    // Pages inserted from a copy of it keep theirs: no markups stand for them.
    let from_source = |t: usize| layout.and_then(|l| l.pages.get(t)).is_none_or(|p| matches!(p.src, crate::pages::Src::Source { .. }));
    crate::carry::remove(&mut doc, &from_source)?;
    // The stamps made on each page, in order, and what each becomes once saved (`native::finish`).
    let mut stamps: Vec<(usize, Vec<crate::native::Finish>)> = Vec::new();
    let n = doc.pages().len();
    // The markups an editable export carries (`carry`), by index into `annots`: those it makes annotations of.
    // Flattened markups and erasures, and what's grouped with an erasure (a break line), go into the sheet.
    let burned = crate::annot::burned_with_erasure(annots);
    let flat = |i: usize| annots[i].style.flat || burned.contains(&i);
    let carried: Vec<usize> = match mode {
        ExportMode::Editable => (0..annots.len()).filter(|&i| !flat(i) && (annots[i].page as PdfPageIndex) < n).collect(),
        ExportMode::Flatten => Vec::new(),
    };
    // Each one's place in that list, which its annotation is named for (ids needn't be unique: proposals').
    let place: HashMap<usize, usize> = carried.iter().enumerate().map(|(k, &i)| (i, k)).collect();
    let token = crate::carry::token();
    let mut fonts = TextFonts::for_doc(&mut doc);
    let mut images = Images { src: images, scaled: HashMap::new(), opaque: HashMap::new() };

    let mut pages: Vec<usize> = annots.iter().map(|a| a.page).collect();
    pages.sort();
    pages.dedup();
    // Pages markups are burned into (`native::fence`).
    let mut burned_into = Vec::new();
    for pi in pages {
        if pi >= n as usize {
            continue;
        }
        let mut page = doc.pages().get(pi as PdfPageIndex)?;
        // Regenerating the content stream after every object is quadratic: once at the end.
        page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        let m = ViewToUser::for_page(&page)?;
        let on = crate::native::On { m: &m, rotate: crate::carry::rotate_degrees(page.rotation()?), scales, format: crate::native::FORMAT };
        // Flattened markups and erased areas are part of the sheet: burned in
        // first, in their order (an editable export too), the rest over them.
        let on_page = annots.iter().enumerate().filter(|(_, a)| a.page == pi);
        let objects_before = page.objects().len();
        for (i, a) in on_page.clone().filter(|(i, _)| flat(*i)).chain(on_page.filter(|(i, _)| !flat(*i))) {
            match mode {
                _ if flat(i) => emit_prims(&mut doc, page.objects_mut(), &m, a.prims(), &mut fonts, &mut images)?,
                ExportMode::Flatten => emit_prims(&mut doc, page.objects_mut(), &m, a.prims(), &mut fonts, &mut images)?,
                ExportMode::Editable => {
                    if stamps.last().is_none_or(|(p, _)| *p != pi) {
                        stamps.push((pi, Vec::new()));
                    }
                    let finishes = &mut stamps.last_mut().unwrap().1;
                    let parts = crate::native::parts(a, crate::native::FORMAT);
                    // Where the first part goes: last, over the rest.
                    let first = finishes.len() + parts.len() - 1;
                    // Each part a stamp drawn from its prims, made native once saved.
                    for (k, part) in parts.iter().enumerate().rev() {
                        let bounds = stamp_bounds(part, &m);
                        let mut stamp = page.annotations_mut().create_stamp_annotation()?;
                        stamp.set_bounds(bounds)?;
                        stamp.set_creator(if a.info.author.trim().is_empty() { author } else { a.info.author.trim() })?;
                        stamp.set_is_printed(true)?;
                        // Revu and Acrobat keep a locked markup where it is too.
                        stamp.set_is_locked(a.style.locked)?;
                        if k == 0 {
                            stamp.set_contents(crate::native::contents(a))?;
                        }
                        emit_prims(&mut doc, stamp.objects_mut(), &m, part.prims(), &mut fonts, &mut images)?;
                        let rect = [bounds.left().value, bounds.bottom().value, bounds.right().value, bounds.top().value];
                        let name = crate::carry::part_name(&token, place[&i], k);
                        let replies = if k == 0 { crate::native::replies(a, &name) } else { Vec::new() };
                        finishes.push(crate::native::Finish { native: crate::native::describe(part, &on, rect), part_of: (k > 0).then_some(first), replies, name });
                    }
                }
            }
        }
        // Only a page given objects gets a stream of PDFium's after its own (a markup
        // that draws nothing adds none, and the reset would land in the page's own).
        if page.objects().len() > objects_before {
            burned_into.push(pi);
        }
        page.regenerate_content()?;
    }
    // Pages with scales measure to them in Revu and Acrobat too (`/VP`), in
    // the units the measurements show; a page that's lost its scales loses them.
    let mut viewports = Vec::new();
    if mode == ExportMode::Editable {
        let units = annots.iter().find_map(|a| if let crate::annot::Kind::Measure { value, .. } = &a.kind { crate::measure::Units::of(value) } else { None });
        let units = units.or_else(|| scales.iter().find_map(|s| crate::measure::Units::of_scale(&s.label))).unwrap_or_default();
        // The document's own pages, and any with scales: a page inserted from another export keeps that one's.
        let scaled: std::collections::HashSet<usize> = scales.iter().map(|s| s.page).collect();
        for pi in (0..n as usize).filter(|&p| from_source(p) || scaled.contains(&p)) {
            if !scaled.contains(&pi) {
                viewports.push((pi, Vec::new()));
                continue;
            }
            let page = doc.pages().get(pi as PdfPageIndex)?;
            let m = ViewToUser::for_page(&page)?;
            let on = crate::native::On { m: &m, rotate: crate::carry::rotate_degrees(page.rotation()?), scales, format: crate::native::FORMAT };
            let shown = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(page.width().value, page.height().value));
            viewports.push((pi, crate::native::viewports(&on, pi, shown, units)));
        }
    }
    // The markups go along, to come back as markups when the file is opened again.
    if mode == ExportMode::Editable && (!carried.is_empty() || !scales.is_empty()) {
        let sizes = page_sizes(&doc)?;
        // Pages with scales are told again by what they're drawn with (as written: flattened markups included).
        let scaled: std::collections::HashSet<usize> = scales.iter().map(|s| s.page).collect();
        // Pages with markups keep their view-to-PDF transform too: what their annotations' keys were written in.
        let marked: std::collections::HashSet<usize> = carried.iter().map(|&i| annots[i].page).collect();
        let pages = (0..n)
            .map(|pi| {
                let page = doc.pages().get(pi)?;
                let scaled = scaled.contains(&(pi as usize));
                let look = scaled.then(|| crate::carry::look(&page));
                let to_user = if scaled || marked.contains(&(pi as usize)) { Some(ViewToUser::for_page(&page)?.parts()) } else { None };
                Ok(crate::carry::PageAt { rotate: crate::carry::rotate_degrees(page.rotation()?), size: [sizes[pi as usize].x, sizes[pi as usize].y], look, to_user })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let c = crate::carry::Carried { token, annots: carried.iter().map(|&i| annots[i].clone()).collect(), scales: scales.to_vec(), pages, parts: true, format: crate::native::FORMAT, replies: true, origins: Vec::new(), edits_read: false };
        crate::carry::attach(&mut doc, &c)?;
    }

    let tmp = out.with_extension(format!("pdf.{}-{seq}.part", std::process::id()));
    // PDFium can't name an annotation or make it native, nor write viewports:
    // an editable export is finished in a second pass (always: an earlier
    // export's viewports may need clearing), written to `named`.
    let named = out.with_extension(format!("pdf.{}-{seq}.named", std::process::id()));
    let saved = doc
        .save_to_file(&tmp)
        .map_err(anyhow::Error::from)
        .and_then(|_| match mode {
            ExportMode::Flatten if burned_into.is_empty() => Ok(&tmp),
            ExportMode::Flatten => crate::native::fence_file(&tmp, &named, &burned_into).map(|_| &named),
            ExportMode::Editable => crate::native::finish(&tmp, &named, &stamps, &viewports, &burned_into).map(|_| &named),
        })
        .and_then(|f| Ok(std::fs::rename(f, out)?));
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::remove_file(&named);
    saved?;
    Ok(fonts.missing)
}

/// The rectangle (PDF user space) an editable export's stamp for `a` takes.
pub fn stamp_bounds(a: &Annot, m: &ViewToUser) -> PdfRect {
    let [l, b, r, t] = crate::native::stamp_rect(a, m);
    PdfRect::new(PdfPoints::new(b), PdfPoints::new(l), PdfPoints::new(t), PdfPoints::new(r))
}

// ---------------------------------------------------------------------------
// Smaller copies

/// Resolution scanned and photo images are brought down to by default.
pub const SHRINK_DPI: f32 = 200.0;

/// JPEG quality for recompressed images.
const SHRINK_QUALITY: u8 = 80;

/// What making a smaller copy did.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Shrunk {
    /// File sizes, in bytes.
    pub before: u64,
    pub after: u64,
    /// Images brought down and recompressed, and those left as they were.
    pub recompressed: usize,
    pub kept: usize,
    /// Pages (from 1) that look noticeably different afterwards: worth a look.
    pub check_pages: Vec<usize>,
}

/// A key for an image's stored data, to tell when pages share one.
fn data_key(raw: &[u8]) -> u64 {
    crate::sidecar::fnv(&raw[..raw.len().min(1 << 16)]) ^ raw.len() as u64
}

/// The new JPEG for an image object, if it's worth replacing: color or gray
/// (not a 1-bit scan, which is stored compactly already), without
/// transparency, big, placed at more than `dpi`, and coming out at least a
/// fifth smaller (all its uses together, when pages share it).
fn recompress(doc: &PdfDocument, obj: &mut PdfPageObject, dpi: f32, uses: &HashMap<u64, usize>) -> Option<(Vec<u8>, PdfMatrix)> {
    let m = obj.matrix().ok()?;
    // Looking at the image as drawn moves it for a moment (pdfium-render's
    // workaround for PDFium's rendered bitmaps), and not always back exactly.
    let plan = recompress_plan(doc, obj, m, dpi, uses);
    if obj.matrix().ok() != Some(m) {
        let _ = obj.reset_matrix(m);
    }
    plan
}

fn recompress_plan(doc: &PdfDocument, obj: &PdfPageObject, m: PdfMatrix, dpi: f32, uses: &HashMap<u64, usize>) -> Option<(Vec<u8>, PdfMatrix)> {
    let im = obj.as_image_object()?;
    let (w, h) = (im.width().ok()? as u32, im.height().ok()? as u32);
    if (w as u64) * (h as u64) < 250_000 || im.bits_per_pixel().ok()? <= 1 {
        return None;
    }
    if im.filters().iter().any(|f| matches!(f.name(), "JBIG2Decode" | "CCITTFaxDecode")) {
        return None;
    }
    let (wpt, hpt) = ((m.a() * m.a() + m.b() * m.b()).sqrt(), (m.c() * m.c() + m.d() * m.d()).sqrt());
    if wpt < 1.0 || hpt < 1.0 {
        return None;
    }
    // The new image is a new object: the old one's graphics state doesn't come
    // with it. A blend mode, opacity or soft mask would be lost, so those stay;
    // so do clipped ones, unless the clip leaves the image whole.
    if obj.has_transparency() || !clip_leaves_whole(obj, m) {
        return None;
    }
    // Pixels per inch as placed; the finer direction is brought down to `dpi`.
    let placed = (w as f32 / (wpt / 72.0)).min(h as f32 / (hpt / 72.0));
    let k = (dpi / placed).min(1.0);
    // Transparency (a soft mask) would be lost in a JPEG: leave those be. A
    // rotated placement shows transparent corners here too, and is left be.
    let probe = im.get_processed_image_with_size(doc, 24, 24).ok()?.to_rgba8();
    if probe.pixels().any(|p| p[3] < 250) {
        return None;
    }
    let raw_data = im.get_raw_image_data().ok()?;
    let raw = im.get_raw_image().ok()?;
    let (nw, nh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
    let img = if k < 0.99 { raw.resize_exact(nw, nh, image::imageops::FilterType::Triangle) } else { raw };
    let rgb = img.to_rgb8();
    let mut jpeg = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, SHRINK_QUALITY);
    if rgb.pixels().all(|p| p[0] == p[1] && p[1] == p[2]) {
        enc.encode_image(&image::DynamicImage::ImageRgb8(rgb).to_luma8()).ok()?;
    } else {
        enc.encode_image(&rgb).ok()?;
    }
    let n = uses.get(&data_key(&raw_data)).copied().unwrap_or(1).max(1);
    (jpeg.len() * n * 5 < raw_data.len() * 4).then_some((jpeg, m))
}

/// Whether an object's clip, if it has one, leaves an image placed by `m`
/// whole: no paths (PDFium drops a rectangle that takes in all it clips), or
/// each a rectangle around the image. One that can't be read counts as cutting.
fn clip_leaves_whole(obj: &PdfPageObject, m: PdfMatrix) -> bool {
    let Some(clip) = obj.get_clip_path() else { return true };
    let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(u, v)| (m.a() * u + m.c() * v + m.e(), m.b() * u + m.d() * v + m.f()));
    let fold = |f: fn(f32, f32) -> f32, i: usize| corners.iter().map(|c| if i == 0 { c.0 } else { c.1 }).reduce(f).unwrap_or(0.0);
    let image = [fold(f32::min, 0), fold(f32::min, 1), fold(f32::max, 0), fold(f32::max, 1)];
    (0..clip.len()).all(|i| {
            let Ok(path) = clip.get(i) else { return false };
            let mut points = Vec::new();
            for j in 0..path.len() {
                match path.get(j) {
                    Ok(seg) if matches!(seg.segment_type(), PdfPathSegmentType::MoveTo | PdfPathSegmentType::LineTo) => points.push((seg.x().value, seg.y().value)),
                    _ => return false,
                }
            }
            rect_around(&points, image)
        })
}

/// Whether a closed outline through `points` is a rectangle (upright, all
/// four corners) taking in `[x0, y0, x1, y1]`, give or take half a point.
fn rect_around(points: &[(f32, f32)], b: [f32; 4]) -> bool {
    const E: f32 = 0.01;
    let near = |p: (f32, f32), q: (f32, f32)| (p.0 - q.0).abs() < E && (p.1 - q.1).abs() < E;
    let mut corners: Vec<(f32, f32)> = Vec::new();
    for &p in points {
        if !corners.last().is_some_and(|&q| near(p, q)) {
            corners.push(p);
        }
    }
    if corners.len() > 1 && near(corners[0], corners[corners.len() - 1]) {
        corners.pop();
    }
    if corners.len() != 4 {
        return false;
    }
    // Each side upright, and no corner twice: around the rectangle once.
    let upright = (0..4).all(|i| {
        let (p, q) = (corners[i], corners[(i + 1) % 4]);
        (p.0 - q.0).abs() < E || (p.1 - q.1).abs() < E
    });
    let distinct = (0..4).all(|i| (i + 1..4).all(|j| !near(corners[i], corners[j])));
    let (x0, x1) = corners.iter().fold((f32::MAX, f32::MIN), |(a, z), p| (a.min(p.0), z.max(p.0)));
    let (y0, y1) = corners.iter().fold((f32::MAX, f32::MIN), |(a, z), p| (a.min(p.1), z.max(p.1)));
    let on_box = corners.iter().all(|p| ((p.0 - x0).abs() < E || (p.0 - x1).abs() < E) && ((p.1 - y0).abs() < E || (p.1 - y1).abs() < E));
    upright && distinct && on_box && x0 <= b[0] + 0.5 && y0 <= b[1] + 0.5 && x1 >= b[2] - 0.5 && y1 >= b[3] - 0.5
}

/// A small render of a page, to compare before and after.
fn page_look(page: &PdfPage) -> Option<egui::ColorImage> {
    let s = vec2(page.width().value, page.height().value);
    let k = 300.0 / s.x.max(s.y).max(1.0);
    render_page_region(page, k, [0, 0], [((s.x * k).round() as usize).max(1), ((s.y * k).round() as usize).max(1)]).ok()
}

/// Whether two looks of a page differ beyond recompression's slight blur.
/// They're compared in blocks of 6x6 pixels, averaged: fine detail sampled
/// from a coarser image can alias differently pixel by pixel, while what
/// matters (something missing, moved or the wrong color) shows in the blocks.
fn looks_different(a: &egui::ColorImage, b: &egui::ColorImage) -> bool {
    if a.size != b.size {
        return true;
    }
    const B: usize = 6;
    let [w, h] = a.size;
    let block = |img: &egui::ColorImage, bx: usize, by: usize| {
        let mut s = [0u32; 3];
        let mut n = 0;
        for y in by * B..((by + 1) * B).min(h) {
            for x in bx * B..((bx + 1) * B).min(w) {
                let p = img.pixels[y * w + x];
                s[0] += p.r() as u32;
                s[1] += p.g() as u32;
                s[2] += p.b() as u32;
                n += 1;
            }
        }
        s.map(|v| v / n.max(1))
    };
    let (mut total, mut big, mut blocks) = (0u64, 0usize, 0usize);
    for by in 0..h.div_ceil(B) {
        for bx in 0..w.div_ceil(B) {
            let (p, q) = (block(a, bx, by), block(b, bx, by));
            let d = (0..3).map(|i| (p[i] as i32 - q[i] as i32).unsigned_abs()).max().unwrap_or(0);
            total += d as u64;
            big += (d > 40) as usize;
            blocks += 1;
        }
    }
    total as f64 / blocks.max(1) as f64 > 4.0 || big * 200 > blocks
}

/// Writes a copy of `src` (its pages arranged as `layout`) to `out` with its big color and gray images brought
/// down to `dpi` and recompressed as JPEGs. Everything else (vector drawing,
/// text, 1-bit scans, annotations) is left as it is; `src` is never changed.
pub fn shrink(pdfium: &Pdfium, src: &Path, layout: Option<&Layout>, out: &Path, dpi: f32) -> anyhow::Result<Shrunk> {
    shrink_with(pdfium, src, layout, &Default::default(), out, dpi)
}

/// `shrink`, with `fields` filled into the PDF's form fields.
pub fn shrink_with(pdfium: &Pdfium, src: &Path, layout: Option<&Layout>, fields: &crate::forms::Values, out: &Path, dpi: f32) -> anyhow::Result<Shrunk> {
    let arranged = out.with_extension(format!("pdf.{}.arranged", std::process::id()));
    let (doc, arranged) = crate::pages::open_to_write(pdfium, src, layout, fields, &arranged)?;
    // With nothing gained, the copy is this file, byte for byte: the original, or its pages arranged.
    let base = arranged.clone().unwrap_or_else(|| src.to_path_buf());
    let r = shrink_doc(pdfium, doc, &base, out, dpi);
    // Arranged, the markups an editable export carries would no longer count
    // its pages: they're let go, and their stamps stay as plain annotations.
    let r = match (&arranged, r) {
        (Some(_), Ok(s)) => crate::carry::detach_file(pdfium, out).and_then(|_| Ok(Shrunk { after: std::fs::metadata(out)?.len(), ..s })),
        (_, r) => r,
    };
    if let Some(a) = arranged {
        let _ = std::fs::remove_file(a);
    }
    r
}

/// `shrink`'s work on the document read from `src`.
fn shrink_doc(pdfium: &Pdfium, mut doc: PdfDocument, src: &Path, out: &Path, dpi: f32) -> anyhow::Result<Shrunk> {
    // Pages an editable export's scales find by what they're drawn with, which recompressing changes.
    let scaled = crate::carry::scaled_pages(&doc);
    let before = std::fs::metadata(src)?.len();
    let n = doc.pages().len();
    // How many times each image's data is used: pages can share one.
    let mut uses: HashMap<u64, usize> = HashMap::new();
    for pi in 0..n {
        let page = doc.pages().get(pi)?;
        for o in page.objects().iter() {
            if let Some(raw) = o.as_image_object().and_then(|im| im.get_raw_image_data().ok()) {
                *uses.entry(data_key(&raw)).or_default() += 1;
            }
        }
    }
    let (mut recompressed, mut kept) = (0, 0);
    let mut looks = Vec::new();
    for pi in 0..n {
        let mut page = doc.pages().get(pi)?;
        page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        let look = page_look(&page);
        let mut plans = Vec::new();
        for (i, mut o) in page.objects().iter().enumerate() {
            if o.as_image_object().is_none() {
                continue;
            }
            match recompress(&doc, &mut o, dpi, &uses) {
                Some(p) => plans.push((i, p)),
                None => kept += 1,
            }
        }
        if plans.is_empty() {
            continue;
        }
        // From the last down, so the indices still to come stay right; each new
        // image goes where the old one was, keeping what's drawn over it on top.
        for (i, (jpeg, m)) in plans.into_iter().rev() {
            let mut img = PdfPageImageObject::new_from_jpeg_reader(&doc, std::io::Cursor::new(jpeg))?;
            img.apply_matrix(m)?;
            page.objects_mut().remove_object_at_index(i as PdfPageObjectIndex)?;
            page.objects_mut().insert_object_at_index(i as PdfPageObjectIndex, PdfPageObject::Image(img))?;
            recompressed += 1;
        }
        page.regenerate_content()?;
        looks.push((pi as usize, look));
    }
    if recompressed > 0 {
        crate::carry::refresh_looks(&mut doc, &scaled)?;
    }
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = out.with_extension(format!("pdf.{}-{seq}.part", std::process::id()));
    let saved = doc.save_to_file(&tmp).map_err(anyhow::Error::from).and_then(|_| {
        // Never bigger: with nothing gained, the copy is the original, byte for byte.
        if recompressed == 0 || std::fs::metadata(&tmp)?.len() >= before {
            std::fs::copy(src, &tmp)?;
            kept += recompressed;
            recompressed = 0;
            looks.clear();
        }
        Ok(std::fs::rename(&tmp, out)?)
    });
    if saved.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    saved?;
    drop(doc);
    // Each changed page, rendered again from the copy, against how it looked.
    let copy = pdfium.load_pdf_from_file(out, None)?;
    let mut check_pages = Vec::new();
    for (pi, look) in looks {
        let after = copy.pages().get(pi as PdfPageIndex).ok().and_then(|p| page_look(&p));
        if look.zip(after).is_none_or(|(a, b)| looks_different(&a, &b)) {
            check_pages.push(pi + 1);
        }
    }
    Ok(Shrunk { before, after: std::fs::metadata(out)?.len(), recompressed, kept, check_pages })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use egui::Rect;

    /// PDFium can be bound only once per process and isn't thread-safe: tests
    /// share one instance and take turns using it.
    pub(crate) static PDFIUM_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub(crate) fn test_pdfium() -> &'static Pdfium {
        crate::pdf::pdfium().unwrap()
    }

    fn annot(page: usize, kind: Kind) -> Annot {
        Annot { id: 0, page, color: [255, 0, 0], width: 2.0, kind, wrap_w: None, group: None, info: Default::default(), style: Default::default() }
    }

    /// A slide deck's text stretched (`Tz`, which outlives its text object) and
    /// spaced, and a transform left in place: markups burned into the page start
    /// afresh all the same, in a flattened export and as flattened markups in an
    /// editable one. (Notes came out stretched past their boxes.)
    #[test]
    fn markups_burned_in_ignore_the_state_the_page_leaves() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-fence-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("deck.pdf");
        {
            use lopdf::{dictionary, Object, Stream};
            let mut doc = lopdf::Document::with_version("1.7");
            let pages_id = doc.new_object_id();
            let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
            let content = b"BT /F1 24 Tf 200 Tz 4 Tc 6 Tw 0 0 1 rg 1 0 0 1 20 260 Tm (A slide) Tj ET 0.5 0 0 0.5 0 0 cm".to_vec();
            let content = doc.add_object(Stream::new(dictionary! {}, content));
            let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 400.into(), 300.into()], "Contents" => content, "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } } });
            doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
            let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
            doc.trailer.set("Root", catalog);
            doc.save(&src).unwrap();
        }
        // A page whose text runs across two streams, and a markup that draws nothing:
        // no stream is added after the page's, so nothing goes between its own two.
        let split = dir.join("split.pdf");
        {
            use lopdf::{dictionary, Object, Stream};
            let mut doc = lopdf::Document::with_version("1.7");
            let pages_id = doc.new_object_id();
            let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
            let one = doc.add_object(Stream::new(dictionary! {}, b"BT /F1 24 Tf 200 Tz 1 0 0 1 20 260 Tm (One) Tj".to_vec()));
            let two = doc.add_object(Stream::new(dictionary! {}, b" (Two) Tj ET".to_vec()));
            let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 400.into(), 300.into()], "Contents" => vec![one.into(), two.into()], "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } } });
            doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
            let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
            doc.trailer.set("Root", catalog);
            doc.save(&split).unwrap();
        }
        let dot = annot(0, Kind::Pen { pts: vec![pos2(50.0, 50.0)] });
        export(pdfium, &split, None, &dir.join("split-out.pdf"), &[dot], &HashMap::new(), ExportMode::Flatten, "Test", &[]).unwrap();
        let lo = lopdf::Document::load(dir.join("split-out.pdf")).unwrap();
        let content = lo.get_page_content(lo.get_pages()[&1]);
        assert!(!content.windows(6).any(|w| w == b"100 Tz"), "the page's own text left as it was");
        // A note in a box 160 points wide, its words wrapped to fit.
        let mut note = annot(0, Kind::Text { pos: pos2(100.0, 120.0), box_w: 160.0, text: "these words should stay inside their box".into(), size: 12.0 });
        note.wrap_w = Some(160.0);
        for (mode, flat) in [(ExportMode::Flatten, false), (ExportMode::Editable, true)] {
            note.style.flat = flat;
            let out = dir.join(format!("out-{flat}.pdf"));
            export(pdfium, &src, None, &out, std::slice::from_ref(&note), &HashMap::new(), mode, "Test", &[]).unwrap();
            let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
            let img = render_region(&doc, 0, 1.0, [0, 0], [400, 300]).unwrap();
            // The note's red ink: there, at its place and size, and inside its box.
            let red: Vec<(usize, usize)> = (0..300).flat_map(|y| (0..400).map(move |x| (x, y))).filter(|&(x, y)| { let c = img.pixels[y * 400 + x]; c.r() > 200 && c.g() < 180 && c.r() - c.g() > 60 && c.b() < 180 }).collect();
            assert!(!red.is_empty(), "{mode:?}: the note is drawn");
            let (x0, x1) = (red.iter().map(|p| p.0).min().unwrap(), red.iter().map(|p| p.0).max().unwrap());
            let (y0, y1) = (red.iter().map(|p| p.1).min().unwrap(), red.iter().map(|p| p.1).max().unwrap());
            assert!(x0 >= 98 && x1 <= 262, "{mode:?}: the text stays in its box, x {x0}..{x1}");
            assert!(y0 >= 118 && y1 <= 200, "{mode:?}: where it was put, y {y0}..{y1}");
            // The slide's own text is as it was: stretched, blue, at the top.
            let blue = (0..40).flat_map(|y| (0..400).map(move |x| (x, y))).filter(|&(x, y)| { let c = img.pixels[y * 400 + x]; c.b() > 150 && c.r() < 100 }).map(|p| p.0).max();
            assert!(blue.is_some_and(|x| x > 200), "{mode:?}: the slide's text keeps its stretch: {blue:?}");
        }
    }

    /// Exports onto pages with every /Rotate value and an offset CropBox, then
    /// re-renders the result and checks the marks land where the viewer drew them.
    #[test]
    fn export_lands_in_view_coordinates() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.pdf");
        let out = dir.join("out.pdf");

        let mut doc = pdfium.create_new_pdf().unwrap();
        let rots = [
            PdfPageRenderRotation::None,
            PdfPageRenderRotation::Degrees90,
            PdfPageRenderRotation::Degrees180,
            PdfPageRenderRotation::Degrees270,
        ];
        for (i, r) in rots.iter().enumerate() {
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0)))
                .unwrap();
            page.set_rotation(*r);
            if i == 3 {
                page.boundaries_mut()
                    .set_crop(PdfRect::new(PdfPoints::new(50.0), PdfPoints::new(30.0), PdfPoints::new(560.0), PdfPoints::new(380.0)))
                    .unwrap();
            }
        }
        doc.save_to_file(&src).unwrap();
        drop(doc);

        let probe = Rect::from_min_max(pos2(40.0, 50.0), pos2(140.0, 110.0));
        let mut annots = Vec::new();
        for p in 0..4 {
            annots.push(annot(p, Kind::Highlight { rect: probe }));
            annots.push(annot(p, Kind::Text { pos: pos2(40.0, 200.0), box_w: 300.0, text: "WWWWWWWWWWWWWWWWWW".into(), size: 14.0 }));
        }
        for mode in [ExportMode::Flatten, ExportMode::Editable] {
        export(pdfium, &src, None, &out, &annots, &HashMap::new(), mode, "test", &[]).unwrap();

        let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
        for p in 0..4 {
            let page = doc.pages().get(p as PdfPageIndex).unwrap();
            let expected = if mode == ExportMode::Editable { 2 } else { 0 };
            assert_eq!(page.annotations().len(), expected, "{mode:?}");
            for a in page.annotations().iter() {
                assert!(a.is_printed(), "editable markups must print");
                assert_eq!(a.creator().as_deref(), Some("test"));
            }
            let (w, h) = (page.width().value.round() as usize, page.height().value.round() as usize);
            let img = render_region(&doc, p, 1.0, [0, 0], [w, h]).unwrap();
            let px = |x: usize, y: usize| img.pixels[y * w + x];
            let c = px(90, 80);
            assert!(c.r() > 200 && c.g() < 230 && c.g() > 100, "{mode:?} page {p}: highlight center {c:?}");
            let outside = px(200, 80);
            assert!(outside.g() > 245, "page {p}: outside highlight {outside:?}");
            // Text runs left-to-right as displayed: ink along the line, little above/below.
            let ink = |x0: usize, x1: usize, y0: usize, y1: usize| {
                (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| px(x, y).g() < 120).count()
            };
            let line = ink(50, 250, 205, 222);
            assert!(line > 300, "{mode:?} page {p}: text ink {line}");
            assert!(ink(50, 250, 230, 280) < 10, "page {p}: ink below text line");
        }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An editable export's notes are native annotations Revu can edit: text
    /// and callouts FreeText (a callout's extra leaders arrows grouped with
    /// it), named for their markups, keyed as they look, and drawn exactly as
    /// the flattened export draws them. Opened again, the file gives back each
    /// callout whole, its parts left out of the page as shown.
    #[test]
    fn editable_export_writes_native_annotations() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-native-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        for r in [PdfPageRenderRotation::None, PdfPageRenderRotation::Degrees90] {
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
            page.set_rotation(r);
        }
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);

        let mut annots = Vec::new();
        for page in 0..2 {
            let mut text = annot(page, Kind::Text { pos: pos2(40.0, 60.0), box_w: 220.0, text: "Seal joints & laps\n<typ.>".into(), size: 12.0 });
            text.style.fill = Some(crate::annot::Fill { color: [255, 240, 160], alpha: 255 });
            text.style.runs = vec![crate::annot::Run { len: 4, fmt: crate::annot::Fmt { bold: true, ..Default::default() } }];
            annots.push(text);
            let mut callout = annot(page, Kind::Callout { anchor: pos2(330.0, 420.0), pos: pos2(60.0, 250.0), box_w: 160.0, text: "Flashing".into(), size: 14.0, leaders: vec![pos2(300.0, 520.0), pos2(200.0, 540.0), pos2(20.0, 270.0)] });
            callout.style.line = Some(std::sync::Arc::new(crate::patterns::builtin_line_types().remove(0)));
            callout.style.end = crate::annot::End::OpenArrow;
            annots.push(callout);
        }
        export(pdfium, &f("src.pdf"), None, &f("editable.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        export(pdfium, &f("src.pdf"), None, &f("flat.pdf"), &annots, &HashMap::new(), ExportMode::Flatten, "test", &[]).unwrap();

        // Drawn as the flattened export draws them.
        let (editable, flat) = (pdfium.load_pdf_from_file(&f("editable.pdf"), None).unwrap(), pdfium.load_pdf_from_file(&f("flat.pdf"), None).unwrap());
        for page in 0..2 {
            let size = if page == 0 { [400, 600] } else { [600, 400] };
            let (a, b) = (render_region(&editable, page, 1.0, [0, 0], size).unwrap(), render_region(&flat, page, 1.0, [0, 0], size).unwrap());
            let inked = b.pixels.iter().filter(|p| p.r() < 200 || p.g() < 200 || p.b() < 200).count();
            let off = a.pixels.iter().zip(&b.pixels).filter(|(x, y)| (0..3).any(|i| (x.to_array()[i] as i32 - y.to_array()[i] as i32).abs() > 64)).count();
            assert!(inked > 2000 && off * 50 < inked, "page {page}: {off} of {inked} inked pixels differ");
        }
        drop((editable, flat));

        let lo = lopdf::Document::load(f("editable.pdf")).unwrap();
        let pages = lo.get_pages();
        let s = |d: &lopdf::Dictionary, k: &str| -> String {
            let o = d.get(k.as_bytes()).unwrap();
            match o {
                lopdf::Object::Name(n) => String::from_utf8_lossy(n).into_owned(),
                _ => lopdf::decode_text_string(o).unwrap(),
            }
        };
        let nums = |d: &lopdf::Dictionary, k: &str| -> Vec<f32> { d.get(k.as_bytes()).unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap()).collect() };
        for page in 0..2 {
            let page_id = pages[&(page as u32 + 1)];
            let refs: Vec<lopdf::ObjectId> = lo.get_dictionary(page_id).unwrap().get(b"Annots").unwrap().as_array().unwrap().iter().map(|o| o.as_reference().expect("an object of its own")).collect();
            let dicts: Vec<&lopdf::Dictionary> = refs.iter().map(|&r| lo.get_dictionary(r).unwrap()).collect();
            // The callout one annotation, its extra leaders in it.
            assert_eq!(dicts.iter().map(|d| s(d, "Subtype")).collect::<Vec<_>>(), ["FreeText", "FreeText"]);
            assert!(dicts.iter().all(|d| d.get(b"AP").is_ok() && d.get(b"P").unwrap().as_reference().unwrap() == page_id));
            // Dated, as Revu's and Acrobat's comment lists show them (pdfium-render's `dates` feature).
            assert!(dicts.iter().all(|d| s(d, "CreationDate").starts_with("D:20")), "a creation date");
            let names: Vec<String> = dicts.iter().map(|d| s(d, "NM")).collect();
            let k = 2 * page;
            let want = [format!(":{k}"), format!(":{}", k + 1)];
            assert!(names.iter().zip(&want).all(|(n, w)| n.ends_with(w.as_str())), "{names:?}");
            let (text, callout) = (dicts[0], dicts[1]);
            assert!(text.get(b"IT").is_err() && s(callout, "IT") == "FreeTextCallout");
            assert_eq!(s(text, "Contents"), "Seal joints & laps\n<typ.>");
            let rc = s(text, "RC");
            assert!(rc.contains("<p dir=\"ltr\"><span style=\"font-weight:bold\">Seal</span> joints &amp; laps</p><p dir=\"ltr\">&lt;typ.&gt;</p>"), "{rc}");
            assert_eq!(s(text, "DA"), "/Helv 12 Tf 1 0 0 rg 1 0 0 RG");
            assert_eq!(nums(text, "C"), [1.0, 0.941, 0.627]);
            assert_eq!(nums(callout, "C"), [1.0, 1.0, 1.0], "a callout's box is white");
            let bs = callout.get(b"BS").unwrap().as_dict().unwrap();
            assert_eq!((s(bs, "S"), bs.get(b"W").unwrap().as_float().unwrap()), ("D".to_string(), 2.0));
            assert_eq!(nums(bs, "D"), [12.0, 7.0], "the dashes of the line type, at its width");
            assert_eq!(text.get(b"BS").unwrap().as_dict().unwrap().get(b"W").unwrap().as_float().unwrap(), 0.0, "text has no border");
            assert_eq!(s(callout, "LE"), "OpenArrow");
            assert_eq!(text.get(b"Rotate").map(|r| r.as_i64().unwrap()).unwrap_or(0), 90 * page as i64);
            // The leader from the tip, through the bend, to the box; the box inside the annotation's rectangle.
            let pdf = pdfium.load_pdf_from_file(&f("src.pdf"), None).unwrap();
            let m = ViewToUser::for_page(&pdf.pages().get(page as PdfPageIndex).unwrap()).unwrap();
            drop(pdf);
            let a = &annots[k + 1];
            let (start, knee) = a.leader_path().unwrap();
            let want: Vec<f32> = [pos2(330.0, 420.0), knee, start].iter().flat_map(|p| { let q = m.map(*p); [q.x, q.y] }).collect();
            assert!(nums(callout, "CL").iter().zip(&want).all(|(x, y)| (x - y).abs() < 0.01), "{:?} vs {want:?}", nums(callout, "CL"));
            // `/RD` in `/Rect`'s order (left, bottom, right, top), as Revu reads it.
            let (rect, rd, inner) = (nums(callout, "Rect"), nums(callout, "RD"), m.rect(a.text_box().unwrap()));
            let got = [rect[0] + rd[0], rect[1] + rd[1], rect[2] - rd[2], rect[3] - rd[3]];
            assert!(got.iter().zip(&inner).all(|(x, y)| (x - y).abs() < 0.01), "{got:?} vs {inner:?}");
            // Its other leaders from the same bend, as Revu keeps them: their tips.
            let want: Vec<f32> = [pos2(300.0, 520.0), pos2(200.0, 540.0), pos2(20.0, 270.0)].iter().flat_map(|p| { let q = m.map(*p); [q.x, q.y] }).collect();
            assert!(nums(callout, "CLEx").iter().zip(&want).all(|(x, y)| (x - y).abs() < 0.01), "{:?}", nums(callout, "CLEx"));
            let _ = (knee, &refs);
        }
        drop(lo);

        // Opened again: each callout whole, and nothing of them drawn twice.
        let c = crate::pages::carried(pdfium, &crate::pages::Held::open(&f("editable.pdf")).unwrap()).expect("carried markups");
        assert_eq!(c.annots.len(), 4);
        assert!(c.annots.iter().zip(&annots).all(|(a, b)| a.kind_name() == b.kind_name() && (a.bounds().center() - b.bounds().center()).length() < 0.01));
        let shown = crate::pages::open(pdfium, &f("editable.pdf"), None).unwrap();
        assert!(shown.pages().iter().all(|p| p.annotations().is_empty()));
    }

    /// Shapes come out as the PDF's own: rectangles and clouds as squares,
    /// ellipses as circles, highlights, polylines, polygons, and pen as ink,
    /// each drawn as before and placed by its keys.
    #[test]
    fn editable_export_writes_native_shapes() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-shapes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        for r in [PdfPageRenderRotation::None, PdfPageRenderRotation::Degrees90] {
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
            page.set_rotation(r);
        }
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        let r = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(pos2(x, y), egui::vec2(w, h));
        let mut annots = Vec::new();
        for page in 0..2 {
            let mut rect = annot(page, Kind::Rect { rect: r(30.0, 30.0, 120.0, 80.0) });
            rect.width = 3.0;
            rect.style.fill = Some(crate::annot::Fill { color: [255, 240, 160], alpha: 255 });
            rect.style.line = Some(std::sync::Arc::new(crate::patterns::builtin_line_types().remove(0)));
            annots.push(rect);
            annots.push(annot(page, Kind::Ellipse { rect: r(200.0, 30.0, 100.0, 60.0) }));
            annots.push(annot(page, Kind::Cloud { rect: r(40.0, 160.0, 160.0, 100.0) }));
            annots.push(annot(page, Kind::Highlight { rect: r(220.0, 160.0, 120.0, 30.0) }));
            annots.push(annot(page, Kind::Poly { pts: vec![pos2(30.0, 320.0), pos2(120.0, 300.0), pos2(160.0, 380.0)], closed: false }));
            let mut polygon = annot(page, Kind::Poly { pts: vec![pos2(200.0, 300.0), pos2(340.0, 320.0), pos2(300.0, 400.0)], closed: true });
            polygon.style.fill = Some(crate::annot::Fill { color: [0, 120, 255], alpha: 100 });
            annots.push(polygon);
            annots.push(annot(page, Kind::Pen { pts: vec![pos2(40.0, 450.0), pos2(80.0, 470.0), pos2(130.0, 440.0), pos2(190.0, 500.0)] }));
        }
        export(pdfium, &f("src.pdf"), None, &f("editable.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        export(pdfium, &f("src.pdf"), None, &f("flat.pdf"), &annots, &HashMap::new(), ExportMode::Flatten, "test", &[]).unwrap();
        let (editable, flat) = (pdfium.load_pdf_from_file(&f("editable.pdf"), None).unwrap(), pdfium.load_pdf_from_file(&f("flat.pdf"), None).unwrap());
        for page in 0..2 {
            let size = if page == 0 { [400, 600] } else { [600, 400] };
            let (a, b) = (render_region(&editable, page, 1.0, [0, 0], size).unwrap(), render_region(&flat, page, 1.0, [0, 0], size).unwrap());
            let inked = b.pixels.iter().filter(|p| p.r() < 200 || p.g() < 200 || p.b() < 200).count();
            let off = a.pixels.iter().zip(&b.pixels).filter(|(x, y)| (0..3).any(|i| (x.to_array()[i] as i32 - y.to_array()[i] as i32).abs() > 64)).count();
            assert!(inked > 2000 && off * 50 < inked, "page {page}: {off} of {inked} inked pixels differ");
        }
        drop((editable, flat));

        let lo = lopdf::Document::load(f("editable.pdf")).unwrap();
        let pages = lo.get_pages();
        let name = |d: &lopdf::Dictionary, k: &str| String::from_utf8_lossy(d.get(k.as_bytes()).unwrap().as_name().unwrap()).into_owned();
        let nums = |o: &lopdf::Object| -> Vec<f32> { o.as_array().unwrap().iter().map(|o| o.as_float().unwrap()).collect() };
        let close = |a: &[f32], b: &[f32]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01);
        for page in 0..2 {
            let page_id = pages[&(page as u32 + 1)];
            let dicts: Vec<&lopdf::Dictionary> = lo.get_dictionary(page_id).unwrap().get(b"Annots").unwrap().as_array().unwrap().iter().map(|o| lo.get_dictionary(o.as_reference().unwrap()).unwrap()).collect();
            assert_eq!(dicts.iter().map(|d| name(d, "Subtype")).collect::<Vec<_>>(), ["Square", "Circle", "Square", "Square", "PolyLine", "Polygon", "Ink"]);
            let pdf = pdfium.load_pdf_from_file(&f("src.pdf"), None).unwrap();
            let m = ViewToUser::for_page(&pdf.pages().get(page as PdfPageIndex).unwrap()).unwrap();
            drop(pdf);
            let on = |pts: &[egui::Pos2]| -> Vec<f32> { pts.iter().flat_map(|p| { let q = m.map(*p); [q.x, q.y] }).collect() };
            let a = &annots[7 * page..7 * page + 7];
            // A square's border inside its rectangle by /RD; a cloud's bumps outside its rectangle.
            let inner = |d: &lopdf::Dictionary| { let (r, rd) = (nums(d.get(b"Rect").unwrap()), nums(d.get(b"RD").unwrap())); [r[0] + rd[0], r[1] + rd[1], r[2] - rd[2], r[3] - rd[3]] };
            let Kind::Rect { rect } = a[0].kind else { unreachable!() };
            assert!(close(&inner(dicts[0]), &m.rect(rect.expand(1.5))), "{:?}", inner(dicts[0]));
            assert_eq!(nums(dicts[0].get(b"IC").unwrap()), [1.0, 0.941, 0.627]);
            let bs = dicts[0].get(b"BS").unwrap().as_dict().unwrap();
            assert_eq!((name(bs, "S"), nums(bs.get(b"D").unwrap())), ("D".into(), vec![18.0, 10.5]), "dashes at its width");
            assert!(dicts[1].get(b"IC").is_err(), "not filled");
            let Kind::Cloud { rect } = a[2].kind else { unreachable!() };
            assert!(close(&inner(dicts[2]), &m.rect(rect)));
            assert_eq!(name(dicts[2].get(b"BE").unwrap().as_dict().unwrap(), "S"), "C");
            // A highlight: a see-through square with no border, as Revu can move it.
            let Kind::Highlight { rect } = a[3].kind else { unreachable!() };
            assert!(close(&inner(dicts[3]), &m.rect(rect)));
            assert_eq!(nums(dicts[3].get(b"IC").unwrap()), nums(dicts[3].get(b"C").unwrap()));
            assert!((dicts[3].get(b"FillOpacity").unwrap().as_float().unwrap() - 90.0 / 255.0).abs() < 0.001);
            assert_eq!(dicts[3].get(b"BS").unwrap().as_dict().unwrap().get(b"W").unwrap().as_float().unwrap(), 0.0);
            let (Kind::Poly { pts: open, .. }, Kind::Poly { pts: closed, .. }, Kind::Pen { pts: ink }) = (&a[4].kind, &a[5].kind, &a[6].kind) else { unreachable!() };
            assert!(close(&nums(dicts[4].get(b"Vertices").unwrap()), &on(open)));
            assert!(close(&nums(dicts[5].get(b"Vertices").unwrap()), &on(closed)));
            assert_eq!(nums(dicts[5].get(b"IC").unwrap()), [0.0, 0.471, 1.0], "a translucent fill, its opacity apart");
            assert!((dicts[5].get(b"FillOpacity").unwrap().as_float().unwrap() - 100.0 / 255.0).abs() < 0.001);
            assert!(close(&nums(&dicts[6].get(b"InkList").unwrap().as_array().unwrap()[0]), &on(ink)));
        }
        drop(lo);
        let c = crate::pages::carried(pdfium, &crate::pages::Held::open(&f("editable.pdf")).unwrap()).expect("carried markups");
        assert!(c.annots.len() == annots.len() && c.annots.iter().zip(&annots).all(|(a, b)| a.kind_name() == b.kind_name() && (a.bounds().center() - b.bounds().center()).length() < 0.01));
    }

    /// A callout's words cut short there, its box left as it was, its rich
    /// text saved as a stream (as the standard allows): the words and their
    /// formatting come back, the box keeps its height.
    #[test]
    fn shortened_rich_text_stream_comes_back() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-revu-rcstream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        let long = "Remove and replace the damaged panel, then seal every joint along the head of the opening";
        let annots = vec![annot(0, Kind::Callout { anchor: pos2(330.0, 420.0), pos: pos2(60.0, 250.0), box_w: 120.0, text: long.into(), size: 12.0, leaders: vec![] })];
        let height = annots[0].text_box().unwrap().height();
        export(pdfium, &f("src.pdf"), None, &f("editable.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        let mut lo = lopdf::Document::load(f("editable.pdf")).unwrap();
        let page = lo.get_pages()[&1];
        let id = lo.get_dictionary(page).unwrap().get(b"Annots").unwrap().as_array().unwrap()[0].as_reference().unwrap();
        let rc = "<?xml version=\"1.0\"?><body xmlns=\"http://www.w3.org/1999/xhtml\"><p><b>Replace</b> panel</p></body>";
        let mut stream = lopdf::Stream::new(lopdf::dictionary! {}, rc.as_bytes().to_vec());
        stream.compress().unwrap();
        let rc = lo.add_object(stream);
        let d = lo.get_object_mut(id).unwrap().as_dict_mut().unwrap();
        d.set("RC", lopdf::Object::Reference(rc));
        d.set("Contents", lopdf::Object::string_literal("Replace panel"));
        lo.save(f("shortened.pdf")).unwrap();

        let back = crate::pages::carried(pdfium, &crate::pages::Held::open(&f("shortened.pdf")).unwrap()).expect("carried markups").annots;
        let Kind::Callout { text, .. } = &back[0].kind else { panic!() };
        assert_eq!(text, "Replace panel");
        assert!(back[0].style.fmts(text.chars().count())[0].bold && !back[0].style.fmts(text.chars().count())[8].bold);
        assert!((back[0].text_box().unwrap().height() - height).abs() < 0.05, "{:?} vs {height}", back[0].text_box());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Edits read back on a page cropped elsewhere since (the same size,
    /// the drawing 50 points further right and up): read where they were
    /// made, then shown where the drawing is now.
    #[test]
    fn edits_on_a_recropped_page_come_back() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-revu-recrop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        let mut annots = vec![
            annot(0, Kind::Callout { anchor: pos2(330.0, 420.0), pos: pos2(60.0, 250.0), box_w: 160.0, text: "Tip moved".into(), size: 14.0, leaders: vec![] }),
            annot(0, Kind::Callout { anchor: pos2(330.0, 120.0), pos: pos2(60.0, 50.0), box_w: 160.0, text: "Moved whole".into(), size: 14.0, leaders: vec![pos2(300.0, 180.0)] }),
            annot(0, Kind::Rect { rect: egui::Rect::from_min_size(pos2(250.0, 450.0), egui::vec2(100.0, 60.0)) }),
        ];
        // Who made them and when, and a shape's subject and comment.
        for a in &mut annots {
            a.info.author = "Matt".into();
            a.info.created = Some(1_798_000_000);
        }
        annots[2].info.subject = "Flashing".into();
        annots[2].info.comment = "Lap the membrane".into();
        export(pdfium, &f("src.pdf"), None, &f("editable.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        let m = {
            let pdf = pdfium.load_pdf_from_file(&f("src.pdf"), None).unwrap();
            ViewToUser::for_page(&pdf.pages().get(0).unwrap()).unwrap()
        };
        let mut lo = lopdf::Document::load(f("editable.pdf")).unwrap();
        let page = lo.get_pages()[&1];
        let real = |v: &[f32]| -> lopdf::Object { v.iter().map(|&x| lopdf::Object::Real(x as f64)).collect::<Vec<_>>().into() };
        let nums = |d: &lopdf::Dictionary, k: &[u8]| -> Vec<f32> { d.get(k).unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap()).collect() };
        let annot_ids: Vec<(String, lopdf::ObjectId)> = lo.get_dictionary(page).unwrap().get(b"Annots").unwrap().as_array().unwrap().iter().map(|o| {
            let id = o.as_reference().unwrap();
            (lopdf::decode_text_string(lo.get_dictionary(id).unwrap().get(b"NM").unwrap()).unwrap(), id)
        }).collect();
        let mut edit = |suffix: &str, e: &dyn Fn(&mut lopdf::Dictionary)| {
            let id = annot_ids.iter().find(|(n, _)| n.ends_with(suffix)).unwrap().1;
            e(lo.get_object_mut(id).unwrap().as_dict_mut().unwrap());
        };
        // The first callout's tip moved, its box left where it was.
        edit(":0", &|d| {
            let mut cl = nums(d, b"CL");
            let tip = m.map(pos2(350.0, 500.0));
            cl[..2].copy_from_slice(&[tip.x, tip.y]);
            d.set("CL", real(&cl));
        });
        // The second moved 20 points right by its rectangle alone.
        edit(":1", &|d| {
            let r = nums(d, b"Rect");
            d.set("Rect", real(&[r[0] + 20.0, r[1], r[2] + 20.0, r[3]]));
        });
        // Dashed, with the standard's dashes; and taken over by Derrick, with another comment.
        let text = |d: &lopdf::Dictionary, k: &[u8]| lopdf::decode_text_string(d.get(k).unwrap()).unwrap();
        edit(":2", &|d| {
            assert_eq!((text(d, b"T"), text(d, b"Subj"), text(d, b"Contents")), ("Matt".into(), "Flashing".into(), "Lap the membrane".into()));
            d.set("BS", lopdf::dictionary! { "S" => "D", "W" => 2 });
            d.set("T", lopdf::Object::string_literal("Derrick"));
            d.set("Contents", lopdf::Object::string_literal("Lap 8 in."));
        });
        let page = lo.get_object_mut(page).unwrap().as_dict_mut().unwrap();
        page.set("MediaBox", real(&[0.0, 0.0, 500.0, 700.0]));
        page.set("CropBox", real(&[50.0, 50.0, 450.0, 650.0]));
        lo.save(f("recropped.pdf")).unwrap();

        let back = crate::pages::carried(pdfium, &crate::pages::Held::open(&f("recropped.pdf")).unwrap()).expect("carried markups").annots;
        let shift = egui::vec2(-50.0, 50.0);
        let near = |a: egui::Pos2, b: egui::Pos2| (a - b).length() < 0.05;
        let Kind::Callout { anchor, pos, .. } = &back[0].kind else { panic!() };
        assert!(near(*anchor, pos2(350.0, 500.0) + shift) && near(*pos, pos2(60.0, 250.0) + shift), "{:?}", back[0].kind);
        let Kind::Callout { anchor, pos, leaders, .. } = &back[1].kind else { panic!() };
        let moved = shift + egui::vec2(20.0, 0.0);
        assert!(near(*anchor, pos2(330.0, 120.0) + moved) && near(*pos, pos2(60.0, 50.0) + moved) && near(leaders[0], pos2(300.0, 180.0) + moved), "{:?}", back[1].kind);
        let Kind::Rect { rect } = &back[2].kind else { panic!() };
        assert!(near(rect.min, pos2(250.0, 450.0) + shift), "{rect:?}");
        assert!(back[2].style.line.is_some(), "dashed");
        assert_eq!((back[2].info.author.as_str(), back[2].info.subject.as_str(), back[2].info.comment.as_str()), ("Derrick", "Flashing", "Lap 8 in."));
        assert_eq!((back[0].info.author.as_str(), back[0].info.created), ("Matt", Some(1_798_000_000)), "left alone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A markup's replies go out as comment replies to its annotation, and come
    /// back as the file has them: edited, taken back, or new ones added in Revu.
    /// Views leave them all out, and an export over it writes the thread once.
    #[test]
    fn replies_go_out_as_comment_replies_and_come_back() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-replies-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        let mut a = annot(0, Kind::Rect { rect: egui::Rect::from_min_size(pos2(50.0, 50.0), egui::vec2(100.0, 60.0)) });
        let r1 = crate::annot::Reply::new("Matt", 1_798_000_000, "Lap it 4 in.", &[]);
        let r2 = crate::annot::Reply::new("Sean", 1_798_000_100, "Or 6?", std::slice::from_ref(&r1));
        a.info.replies = vec![r1.clone(), r2.clone()];
        let b = annot(0, Kind::Rect { rect: egui::Rect::from_min_size(pos2(200.0, 300.0), egui::vec2(50.0, 50.0)) });
        let (back_a, b_) = (a.clone(), b.clone());
        export(pdfium, &f("src.pdf"), None, &f("editable.pdf"), &[a, b], &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();

        let mut lo = lopdf::Document::load(f("editable.pdf")).unwrap();
        let page = lo.get_pages()[&1];
        let text = |d: &lopdf::Dictionary, k: &[u8]| d.get(k).ok().map(|o| lopdf::decode_text_string(o).unwrap());
        let annots: Vec<lopdf::ObjectId> = lo.get_dictionary(page).unwrap().get(b"Annots").unwrap().as_array().unwrap().iter().map(|o| o.as_reference().unwrap()).collect();
        let named = |n: &str| *annots.iter().find(|id| text(lo.get_dictionary(**id).unwrap(), b"NM").is_some_and(|m| m.ends_with(n))).unwrap();
        let (markup, first, second) = (named(":0"), named(&format!(".r{:x}", r1.id)), named(&format!(".r{:x}", r2.id)));
        {
            let d = lo.get_dictionary(first).unwrap();
            assert_eq!(d.get(b"IRT").unwrap().as_reference().unwrap(), markup);
            assert_eq!(d.get(b"Subtype").unwrap().as_name().unwrap(), b"Text");
            assert_eq!((text(d, b"T").unwrap(), text(d, b"Contents").unwrap()), ("Matt".into(), "Lap it 4 in.".into()));
        }
        assert_eq!(annots.len(), 4, "two markups and two replies");
        // Other viewers draw the markups alone, no note icons over the drawing.
        let pixels = |p: &std::path::Path| {
            let pdf = pdfium.load_pdf_from_file(p, None).unwrap();
            let cfg = PdfRenderConfig::new().set_fixed_size(200, 300).render_annotations(true);
            pdf.pages().get(0).unwrap().render_with_config(&cfg).unwrap().as_raw_bytes().to_vec()
        };
        let mut bare = back_a.clone();
        bare.info.replies.clear();
        export(pdfium, &f("src.pdf"), None, &f("bare.pdf"), &[bare, b_.clone()], &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        assert!(pixels(&f("editable.pdf")) == pixels(&f("bare.pdf")), "replies drawn");
        // In Revu: the first reply edited, the second taken back, and one added.
        lo.get_object_mut(first).unwrap().as_dict_mut().unwrap().set("Contents", lopdf::Object::string_literal("Lap it 8 in."));
        let mut d = lopdf::Dictionary::new();
        d.set("Type", lopdf::Object::Name(b"Annot".to_vec()));
        d.set("Subtype", lopdf::Object::Name(b"Text".to_vec()));
        d.set("IRT", markup);
        d.set("P", page);
        d.set("Rect", vec![lopdf::Object::Integer(0), 0.into(), 20.into(), 20.into()]);
        d.set("T", lopdf::Object::string_literal("Derrick"));
        d.set("Contents", lopdf::Object::string_literal("Agreed, 8."));
        d.set("NM", lopdf::Object::string_literal("b0c1-revu"));
        d.set("CreationDate", lopdf::Object::string_literal("D:20270101120000Z"));
        let revu = lo.add_object(d.clone());
        // And a reply to Matt's, which Revu threads the same way.
        d.set("IRT", first);
        d.set("T", lopdf::Object::string_literal("Sean"));
        d.set("Contents", lopdf::Object::string_literal("Done,\rlapped."));
        d.set("NM", lopdf::Object::string_literal("b0c2-revu"));
        d.set("CreationDate", lopdf::Object::string_literal("D:20270102120000Z"));
        let revu2 = lo.add_object(d.clone());
        // And Derrick's check mark on the markup: a review state, not a reply.
        d.set("IRT", markup);
        d.set("State", lopdf::Object::string_literal("Accepted"));
        d.set("StateModel", lopdf::Object::string_literal("Review"));
        d.set("NM", lopdf::Object::string_literal("b0c3-revu"));
        let state = lo.add_object(d);
        let kept: Vec<lopdf::Object> = annots.iter().filter(|id| **id != second).map(|id| lopdf::Object::Reference(*id)).chain([lopdf::Object::Reference(revu2), lopdf::Object::Reference(revu), lopdf::Object::Reference(state)]).collect();
        lo.get_object_mut(page).unwrap().as_dict_mut().unwrap().set("Annots", kept);
        lo.save(f("revu.pdf")).unwrap();

        let held = crate::pages::Held::open(&f("revu.pdf")).unwrap();
        let back = crate::pages::carried(pdfium, &held).expect("carried markups").annots;
        let thread: Vec<(&str, &str)> = back[0].info.replies.iter().map(|r| (r.author.as_str(), r.text.as_str())).collect();
        assert_eq!(thread, [("Matt", "Lap it 8 in."), ("Derrick", "Agreed, 8."), ("Sean", "Done,\nlapped.")]);
        assert_eq!(back[0].info.replies[0].id, r1.id, "the same reply");
        assert!(back[1].info.replies.is_empty());
        // Views show none of them: markups and their threads are drawn by the app.
        let view = crate::pages::open_held(pdfium, &held, None).unwrap();
        assert_eq!(view.pages().get(0).unwrap().annotations().len(), 0);
        drop(view);
        // Exported again, the thread is written once, Derrick's reply as ours now.
        export(pdfium, &f("revu.pdf"), None, &f("again.pdf"), &back, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        let lo = lopdf::Document::load(f("again.pdf")).unwrap();
        let page = lo.get_pages()[&1];
        let subs: Vec<String> = lo.get_dictionary(page).unwrap().get(b"Annots").unwrap().as_array().unwrap().iter().map(|o| String::from_utf8_lossy(lo.get_dictionary(o.as_reference().unwrap()).unwrap().get(b"Subtype").unwrap().as_name().unwrap()).into_owned()).collect();
        assert_eq!(subs.iter().filter(|s| *s == "Text").count(), 3, "{subs:?}");
        assert_eq!(subs.len(), 5, "{subs:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An export opened in Greenline (its markups taken in), then edited in
    /// "Revu" and in Greenline both, and opened again: Revu's edit to a markup
    /// left alone in Greenline comes in, the rest is told apart from the
    /// numbers Revu writes back whole (`carry::merge`).
    #[test]
    fn revu_edits_merge_into_markups_taken_before() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-revu-merge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        let r = |x: f32, y: f32| egui::Rect::from_min_size(pos2(x, y), egui::vec2(100.0, 60.0));
        let annots = vec![annot(0, Kind::Rect { rect: r(20.0, 20.0) }), annot(0, Kind::Cloud { rect: r(20.0, 200.0) }), annot(0, Kind::Text { pos: pos2(40.0, 400.0), box_w: 200.0, text: "Seal joints".into(), size: 12.0 })];
        export(pdfium, &f("src.pdf"), None, &f("editable.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        let carried = |p: &Path| crate::pages::carried(pdfium, &crate::pages::Held::open(p).unwrap()).expect("carried markups");
        let first = carried(&f("editable.pdf"));
        let synced = crate::carry::Synced::of(&first, first.annots.iter().map(|a| a.id));
        let mut ours = first.annots.clone();
        // Greenline: the cloud's comment.
        ours[1].info.comment = "Check".into();
        // "Revu": the rectangle recoloured (it was red), saved whole.
        let mut lo = lopdf::Document::load(f("editable.pdf")).unwrap();
        let page = lo.get_pages()[&1];
        let ids: Vec<lopdf::ObjectId> = lo.get_dictionary(page).unwrap().get(b"Annots").unwrap().as_array().unwrap().iter().map(|o| o.as_reference().unwrap()).collect();
        let rect = ids.into_iter().find(|id| lopdf::decode_text_string(lo.get_dictionary(*id).unwrap().get(b"NM").unwrap()).unwrap().ends_with(":0")).unwrap();
        lo.get_object_mut(rect).unwrap().as_dict_mut().unwrap().set("C", vec![lopdf::Object::Real(0.0), lopdf::Object::Real(1.0), lopdf::Object::Real(0.0)]);
        lo.save(f("editable.pdf")).unwrap();
        let back = carried(&f("editable.pdf"));
        let mut next = 10;
        let (m, now) = crate::carry::merge(&back, &mut ours, &synced, &mut next).unwrap();
        assert_eq!(m, crate::carry::Merged { taken: 1, ..Default::default() });
        assert_eq!(ours[0].color, [0, 255, 0]);
        assert_eq!(ours[1].info.comment, "Check");
        // Opened again unchanged: nothing.
        let (again, _) = crate::carry::merge(&back, &mut ours, &now, &mut next).unwrap();
        assert_eq!(again, crate::carry::Merged::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Markups whose annotations were edited in Revu come back edited: words,
    /// formatting, size, color, box, a callout's tip and leaders, a line's
    /// points and ends, a shape's rectangle, fill, width, dashes and clouding,
    /// a polygon's points, ink's strokes. Those left alone come back exactly.
    #[test]
    fn edits_made_in_revu_come_back() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-revu-edits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        for r in [PdfPageRenderRotation::None, PdfPageRenderRotation::Degrees90] {
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
            page.set_rotation(r);
        }
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        let r = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(pos2(x, y), egui::vec2(w, h));
        let mut annots = Vec::new();
        let mut text = annot(0, Kind::Text { pos: pos2(40.0, 60.0), box_w: 220.0, text: "Seal joints".into(), size: 12.0 });
        text.style.runs = vec![crate::annot::Run { len: 4, fmt: crate::annot::Fmt { bold: true, ..Default::default() } }];
        annots.push(text);
        annots.push(annot(0, Kind::Callout { anchor: pos2(330.0, 420.0), pos: pos2(60.0, 250.0), box_w: 160.0, text: "Flashing".into(), size: 14.0, leaders: vec![pos2(300.0, 520.0), pos2(200.0, 540.0)] }));
        annots.push(annot(0, Kind::Arrow { a: pos2(20.0, 20.0), b: pos2(120.0, 40.0) }));
        annots.push(annot(0, Kind::Line { a: pos2(20.0, 120.0), b: pos2(120.0, 140.0) }));
        let mut rect = annot(0, Kind::Rect { rect: r(250.0, 30.0, 100.0, 60.0) });
        rect.style.hatch = Some(crate::patterns::HatchFill { pattern: std::sync::Arc::new(crate::patterns::builtin_hatches().remove(0)), scale: 1.0 });
        annots.push(rect);
        annots.push(annot(0, Kind::Cloud { rect: r(250.0, 120.0, 100.0, 60.0) }));
        annots.push(annot(0, Kind::Ellipse { rect: r(250.0, 200.0, 100.0, 60.0) }));
        annots.push(annot(0, Kind::Highlight { rect: r(30.0, 330.0, 100.0, 20.0) }));
        let mut polygon = annot(0, Kind::Poly { pts: vec![pos2(30.0, 400.0), pos2(90.0, 380.0), pos2(80.0, 450.0)], closed: true });
        polygon.style.fill = Some(crate::annot::Fill { color: [0, 0, 255], alpha: 90 });
        annots.push(polygon);
        annots.push(annot(0, Kind::Poly { pts: vec![pos2(120.0, 400.0), pos2(180.0, 380.0), pos2(170.0, 450.0)], closed: false }));
        annots.push(annot(0, Kind::Pen { pts: vec![pos2(30.0, 500.0), pos2(60.0, 520.0), pos2(90.0, 505.0)] }));
        annots.push(annot(1, Kind::Text { pos: pos2(40.0, 60.0), box_w: 220.0, text: "Turned".into(), size: 12.0 }));
        annots.push(annot(1, Kind::Rect { rect: r(300.0, 200.0, 80.0, 50.0) }));
        annots.push(annot(1, Kind::Callout { anchor: pos2(330.0, 420.0), pos: pos2(60.0, 250.0), box_w: 160.0, text: "Moved whole".into(), size: 14.0, leaders: vec![pos2(300.0, 520.0)] }));
        annots.push(annot(1, Kind::Arrow { a: pos2(20.0, 20.0), b: pos2(120.0, 40.0) }));
        annots.push(annot(1, Kind::Callout { anchor: pos2(330.0, 120.0), pos: pos2(60.0, 450.0), box_w: 160.0, text: "Widened".into(), size: 14.0, leaders: vec![] }));
        let mut dashed = annot(1, Kind::Line { a: pos2(20.0, 560.0), b: pos2(200.0, 560.0) });
        dashed.style.line = Some(std::sync::Arc::new(crate::patterns::builtin_line_types().remove(0)));
        annots.push(dashed);
        export(pdfium, &f("src.pdf"), None, &f("editable.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        let carried = |p: &Path| crate::pages::carried(pdfium, &crate::pages::Held::open(p).unwrap()).expect("carried markups").annots;

        // Left alone: exactly as they were.
        let same = |a: &Annot, b: &Annot| {
            fn close(x: &serde_json::Value, y: &serde_json::Value) -> bool {
                use serde_json::Value::*;
                match (x, y) {
                    (Number(p), Number(q)) => (p.as_f64().unwrap() - q.as_f64().unwrap()).abs() < 0.01,
                    (Array(p), Array(q)) => p.len() == q.len() && p.iter().zip(q).all(|(p, q)| close(p, q)),
                    (Object(p), Object(q)) => p.len() == q.len() && p.iter().all(|(k, v)| q.get(k).is_some_and(|w| close(v, w))),
                    _ => x == y,
                }
            }
            let v = |a: &Annot| serde_json::to_value(Annot { id: 0, group: None, ..a.clone() }).unwrap();
            close(&v(a), &v(b))
        };
        let back = carried(&f("editable.pdf"));
        assert_eq!(back.len(), annots.len());
        for (a, b) in back.iter().zip(&annots) {
            assert!(same(a, b), "{a:?}\nvs\n{b:?}");
        }

        // Edited in "Revu": saved whole, as it saves a file.
        let ms: Vec<ViewToUser> = {
            let pdf = pdfium.load_pdf_from_file(&f("src.pdf"), None).unwrap();
            (0..2).map(|i| ViewToUser::for_page(&pdf.pages().get(i).unwrap()).unwrap()).collect()
        };
        let mut lo = lopdf::Document::load(f("editable.pdf")).unwrap();
        let pages = lo.get_pages();
        let ids = |lo: &lopdf::Document, page: usize| -> Vec<(String, lopdf::ObjectId)> {
            lo.get_dictionary(pages[&(page as u32 + 1)]).unwrap().get(b"Annots").unwrap().as_array().unwrap().iter().map(|o| {
                let id = o.as_reference().unwrap();
                (lopdf::decode_text_string(lo.get_dictionary(id).unwrap().get(b"NM").unwrap()).unwrap(), id)
            }).collect()
        };
        let find = |lo: &lopdf::Document, page: usize, suffix: &str| ids(lo, page).into_iter().find(|(n, _)| n.ends_with(suffix)).unwrap().1;
        let real = |v: &[f32]| -> lopdf::Object { v.iter().map(|&x| lopdf::Object::Real(x as f64)).collect::<Vec<_>>().into() };
        let text_str = |s: &str| lopdf::Object::string_literal(s);
        let user = |page: usize, pts: &[egui::Pos2]| -> Vec<f32> { pts.iter().flat_map(|p| { let q = ms[page].map(*p); [q.x, q.y] }).collect() };
        let green = lo.add_object(real(&[0.0, 1.0, 0.0]));
        let mut edit = |page: usize, suffix: &str, e: &dyn Fn(&mut lopdf::Dictionary)| {
            let id = find(&lo, page, suffix);
            e(lo.get_object_mut(id).unwrap().as_dict_mut().unwrap());
        };
        edit(0, ":0", &|d| {
            d.set("RC", text_str("<?xml version=\"1.0\"?><body xmlns=\"http://www.w3.org/1999/xhtml\" style=\"font-size:16pt\"><p>Seal <span style=\"font-style:italic\">all</span> joints</p><p><br/></p><p>typ. &amp; <b>laps</b></p></body>"));
            d.set("Contents", text_str("Seal all joints\r\rtyp. & laps"));
            d.set("DA", text_str("/Helv 16 Tf 0 0 1 rg"));
            d.set("Rect", real(&[40.0, 400.0, 300.0, 560.0]));
            d.set("RD", real(&[0.0, 0.0, 0.0, 0.0]));
            d.set("Q", 1);
        });
        // The callout's tip moved alone (its rectangle grown to hold it, its box where it was), its head now a hollow dot,
        // its first other leader taken away and its second moved.
        edit(0, ":1", &|d| {
            d.set("CL", real(&user(0, &[pos2(350.0, 500.0), pos2(300.0, 400.0), pos2(220.0, 300.0)])));
            let get = |k: &[u8]| -> Vec<f32> { d.get(k).unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap()).collect() };
            let (r, rd) = (get(b"Rect"), get(b"RD"));
            d.set("Rect", real(&[r[0], r[1] - 80.0, r[2] + 20.0, r[3]]));
            d.set("RD", real(&[rd[0], rd[1] + 80.0, rd[2] + 20.0, rd[3]]));
            d.set("LE", lopdf::Object::Name(b"Circle".to_vec()));
            d.remove(b"IC");
            d.set("CLEx", real(&user(0, &[pos2(10.0, 590.0)])));
        });
        edit(0, ":2", &|d| {
            d.set("L", real(&user(0, &[pos2(100.0, 500.0), pos2(10.0, 590.0)])));
            d.set("LE", vec![lopdf::Object::Name(b"ClosedArrow".to_vec()), lopdf::Object::Name(b"None".to_vec())]);
        });
        edit(0, ":3", &|d| d.set("LE", vec![lopdf::Object::Name(b"None".to_vec()), lopdf::Object::Name(b"OpenArrow".to_vec())]));
        edit(0, ":4", &|d| {
            // Kept as an object of its own, as some writers do.
            d.set("IC", lopdf::Object::Reference(green));
            d.set("C", real(&[0.0, 0.0, 0.0]));
            d.get_mut(b"BS").unwrap().as_dict_mut().unwrap().set("W", 4.0);
        });
        edit(0, ":5", &|d| { d.remove(b"BE"); });
        edit(0, ":6", &|d| { d.set("Rect", real(&ms[0].rect(r(200.0, 200.0, 150.0, 80.0)))); d.set("RD", real(&[0.0, 0.0, 0.0, 0.0])); });
        edit(0, ":7", &|d| { d.set("Rect", real(&ms[0].rect(r(30.0, 300.0, 200.0, 25.0)))); d.set("RD", real(&[0.0, 0.0, 0.0, 0.0])); });
        edit(0, ":8", &|d| { d.set("Vertices", real(&user(0, &[pos2(30.0, 400.0), pos2(100.0, 380.0), pos2(80.0, 460.0), pos2(20.0, 450.0)]))); d.set("IC", real(&[1.0, 0.0, 0.0])); });
        // Dashed there, its width reset to the default (no `/W`: a point).
        edit(0, ":9", &|d| { let bs = d.get_mut(b"BS").unwrap().as_dict_mut().unwrap(); bs.set("S", lopdf::Object::Name(b"D".to_vec())); bs.set("D", real(&[3.0, 3.0])); bs.remove(b"W"); });
        edit(0, ":10", &|d| d.set("InkList", vec![real(&user(0, &[pos2(30.0, 500.0), pos2(70.0, 530.0)])), real(&user(0, &[pos2(100.0, 500.0), pos2(120.0, 520.0), pos2(140.0, 500.0)]))]));
        edit(1, ":11", &|d| {
            d.set("DA", text_str("/Helv 12 Tf 0 1 1 0 k"));
            d.set("Rect", real(&ms[1].rect(r(50.0, 60.0, 200.0, 80.0))));
            d.set("RD", real(&[0.0, 0.0, 0.0, 0.0]));
        });
        // Moved by its rectangle alone, as PDFium moves an annotation: all of it goes along.
        edit(1, ":13", &|d| {
            let r: Vec<f32> = d.get(b"Rect").unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap()).collect();
            let q = ms[1].map(pos2(30.0, 0.0)) - ms[1].map(pos2(0.0, 0.0));
            d.set("Rect", real(&[r[0] + q.x, r[1] + q.y, r[2] + q.x, r[3] + q.y]));
        });
        // Its ends taken away (no `/LE`: none).
        edit(1, ":14", &|d| { d.remove(b"LE"); });
        // Its box widened away from its leader (its rectangle with it), its color set in the rich text alone.
        edit(1, ":15", &|d| {
            // Its rectangle grown 80 to the right as shown (along y in user space, on this turned page); `/RD` as it was.
            let mut r: Vec<f32> = d.get(b"Rect").unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap()).collect();
            let q = ms[1].map(pos2(80.0, 0.0)) - ms[1].map(pos2(0.0, 0.0));
            if q.y < 0.0 { r[1] += q.y } else { r[3] += q.y }
            d.set("Rect", real(&r));
            let rc = lopdf::decode_text_string(d.get(b"RC").unwrap()).unwrap().replace("color:#FF0000", "color:#0000FF");
            d.set("RC", text_str(&rc));
        });
        // Its border taken away: a point wide and solid.
        edit(1, ":12", &|d| { d.remove(b"BS"); });
        // Its border given the old way, dashed.
        edit(0, ":5", &|d| { d.remove(b"BS"); d.set("Border", vec![0.0.into(), 0.0.into(), 4.0.into(), real(&[3.0, 3.0])]); });
        // Twice as wide, its dashes as the file had them.
        edit(1, ":16", &|d| d.get_mut(b"BS").unwrap().as_dict_mut().unwrap().set("W", 4.0));
        lo.save(f("revu.pdf")).unwrap();

        let back = carried(&f("revu.pdf"));
        assert_eq!(back.len(), annots.len() + 1, "ink with two strokes is two pen markups");
        let Kind::Text { pos, box_w, text, size } = &back[0].kind else { panic!() };
        assert_eq!((text.as_str(), *size), ("Seal all joints\n\ntyp. & laps", 16.0));
        assert!((*pos - pos2(40.0, 40.0)).length() < 0.01 && (box_w - 260.0).abs() < 0.01 && back[0].style.box_h.is_some_and(|h| (h - 160.0).abs() < 0.01), "{pos:?} {box_w} {:?}", back[0].style.box_h);
        let fmts = back[0].style.fmts(text.chars().count());
        assert!(fmts[5].italic && !fmts[0].italic && !fmts[0].bold && fmts[text.len() - 1].bold, "{:?}", back[0].style);
        assert_eq!((back[0].color, back[0].style.align), ([0, 0, 255], crate::annot::HAlign::Center));
        let Kind::Callout { anchor, leaders, pos, .. } = &back[1].kind else { panic!() };
        assert!((*anchor - pos2(350.0, 500.0)).length() < 0.01, "{anchor:?}");
        assert!((*pos - pos2(60.0, 250.0)).length() < 0.01, "its box stays put: {pos:?}");
        assert_eq!(back[1].style.end, crate::annot::End::OpenDot);
        assert!(leaders.len() == 1 && (leaders[0] - pos2(10.0, 590.0)).length() < 0.01, "{leaders:?}");
        assert!(matches!(back[2].kind, Kind::Arrow { a, b } if (a - pos2(10.0, 590.0)).length() < 0.01 && (b - pos2(100.0, 500.0)).length() < 0.01), "turned round: {:?}", back[2].kind);
        assert_eq!(back[2].style.end, crate::annot::End::Arrow);
        assert!(matches!(back[3].kind, Kind::Arrow { .. }) && back[3].style.end == crate::annot::End::OpenArrow);
        assert_eq!((back[4].color, back[4].width, back[4].style.fill.map(|f| (f.color, f.alpha))), ([0, 0, 0], 4.0, Some(([0, 255, 0], 255))));
        assert!(back[4].style.hatch.is_some(), "its hatch as written");
        assert!(matches!(back[4].kind, Kind::Rect { rect } if (rect.min - pos2(251.0, 31.0)).length() < 0.01 && (rect.width() - 98.0).abs() < 0.01), "inside its border, now thicker: {:?}", back[4].kind);
        assert!(matches!(back[5].kind, Kind::Rect { .. }), "made plain");
        assert!(back[5].width == 4.0 && back[5].style.line.is_some(), "a dashed /Border: {:?}", back[5]);
        assert!(matches!(back[6].kind, Kind::Ellipse { rect } if (rect.min - pos2(201.0, 201.0)).length() < 0.01 && (rect.max - pos2(349.0, 279.0)).length() < 0.01), "{:?}", back[6].kind);
        assert!(matches!(back[7].kind, Kind::Highlight { rect } if (rect.min - pos2(30.0, 300.0)).length() < 0.01 && (rect.width() - 200.0).abs() < 0.01));
        assert!(matches!(&back[8].kind, Kind::Poly { pts, closed: true } if pts.len() == 4));
        assert_eq!(back[8].style.fill.map(|f| (f.color, f.alpha)), Some(([255, 0, 0], 90)), "recolored there, as see-through as it was");
        assert!(back[9].style.line.as_ref().is_some_and(|l| l.lines[0].comps.len() == 2), "{:?}", back[9].style.line);
        assert_eq!(back[9].width, 1.0, "the default width");
        assert!(matches!(&back[10].kind, Kind::Pen { pts } if pts.len() == 2) && matches!(&back[11].kind, Kind::Pen { pts } if pts.len() == 3 && back[11].page == 0), "the stroke added follows");
        let Kind::Text { pos, box_w, .. } = &back[12].kind else { panic!() };
        assert!((*pos - pos2(50.0, 60.0)).length() < 0.01 && (box_w - 200.0).abs() < 0.01, "on a turned page: {pos:?} {box_w}");
        assert_eq!(back[12].color, [255, 0, 0], "CMYK red");
        assert_eq!(back[12].wrap_w, Some(200.0), "the width chosen there, kept while editing");
        assert!(back[13].width == 1.0 && back[13].style.line.is_none(), "{:?}", back[13]);
        let mut whole = annots[13].clone();
        whole.translate_whole(egui::vec2(30.0, 0.0));
        assert!(same(&back[14], &whole), "{:?}", back[14].kind);
        assert!(matches!(back[15].kind, Kind::Line { .. }), "an arrow without ends is a line");
        let Kind::Callout { anchor, pos, box_w, .. } = &back[16].kind else { panic!() };
        assert!((*anchor - pos2(330.0, 120.0)).length() < 0.01 && (*pos - pos2(60.0, 450.0)).length() < 0.01 && (box_w - 240.0).abs() < 0.01, "widened, its tip left: {:?}", back[16].kind);
        assert_eq!(back[16].color, [0, 0, 255], "the rich text's color");
        assert_eq!(back[17].width, 4.0);
        let probe = |a: &Annot| crate::native::tests_dashes(a);
        assert_eq!(probe(&back[17]), Some(vec![12.0, 7.0]), "dashes as long as the file says");
    }

    /// Measurements come out as Revu's (dimension lines, polylines and
    /// polygons with their scale), pages with scales measure to them there
    /// (`/VP`, replaced on an export of an export), and a measurement
    /// lengthened there comes back measured again.
    #[test]
    fn editable_export_writes_revu_measurements() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-measure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        for _ in 0..2 {
            doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        }
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        let region = egui::Rect::from_min_max(pos2(200.0, 300.0), pos2(380.0, 580.0));
        let scales = vec![crate::measure::Scale::from_ratio(0, None, 48.0, "1/4\" = 1'-0\""), crate::measure::Scale::from_ratio(0, Some(region), 12.0, "1\" = 1'-0\"")];
        let measure = |pts: Vec<egui::Pos2>, area: bool| annot(0, Kind::Measure { pts, area, name: String::new(), value: String::new(), typed: None, size: 10.0 });
        let mut annots = vec![
            measure(vec![pos2(40.0, 40.0), pos2(184.0, 40.0)], false),
            measure(vec![pos2(40.0, 100.0), pos2(112.0, 100.0), pos2(112.0, 172.0)], false),
            measure(vec![pos2(40.0, 200.0), pos2(112.0, 200.0), pos2(112.0, 272.0), pos2(40.0, 272.0)], true),
            measure(vec![pos2(220.0, 400.0), pos2(292.0, 400.0)], false),
            annot(1, Kind::Rect { rect: egui::Rect::from_min_max(pos2(10.0, 10.0), pos2(50.0, 50.0)) }),
            // A dimension written in: as written, with no scale of its own.
            annot(0, Kind::Measure { pts: vec![pos2(40.0, 500.0), pos2(150.0, 500.0)], area: false, name: String::new(), value: String::new(), typed: Some("3'-0\" NTS".into()), size: 10.0 }),
        ];
        crate::measure::relabel(&mut annots, &scales, crate::measure::Units::Imperial);
        let values: Vec<String> = annots[..4].iter().map(|a| if let Kind::Measure { value, .. } = &a.kind { value.clone() } else { unreachable!() }).collect();
        assert_eq!(values, ["8'-0\"", "8'-0\"", "16.00 sf", "1'-0\""]);
        export(pdfium, &f("src.pdf"), None, &f("editable.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        export(pdfium, &f("src.pdf"), None, &f("flat.pdf"), &annots, &HashMap::new(), ExportMode::Flatten, "test", &scales).unwrap();
        let (editable, flat) = (pdfium.load_pdf_from_file(&f("editable.pdf"), None).unwrap(), pdfium.load_pdf_from_file(&f("flat.pdf"), None).unwrap());
        let (a, b) = (render_region(&editable, 0, 1.0, [0, 0], [400, 600]).unwrap(), render_region(&flat, 0, 1.0, [0, 0], [400, 600]).unwrap());
        let inked = b.pixels.iter().filter(|p| p.r() < 200 || p.g() < 200 || p.b() < 200).count();
        let off = a.pixels.iter().zip(&b.pixels).filter(|(x, y)| (0..3).any(|i| (x.to_array()[i] as i32 - y.to_array()[i] as i32).abs() > 64)).count();
        assert!(inked > 1000 && off * 50 < inked, "{off} of {inked} inked pixels differ");
        drop((editable, flat));

        let name = |d: &lopdf::Dictionary, k: &str| String::from_utf8_lossy(d.get(k.as_bytes()).unwrap().as_name().unwrap()).into_owned();
        let text = |d: &lopdf::Dictionary, k: &str| lopdf::decode_text_string(d.get(k.as_bytes()).unwrap()).unwrap();
        let num = |d: &lopdf::Dictionary, k: &str| d.get(k.as_bytes()).unwrap().as_float().unwrap();
        let viewports = |lo: &lopdf::Document| -> Vec<(String, Vec<f32>)> {
            let page = lo.get_dictionary(lo.get_pages()[&1]).unwrap();
            page.get(b"VP").unwrap().as_array().unwrap().iter().map(|v| { let v = v.as_dict().unwrap(); (text(v, "Name"), v.get(b"BBox").unwrap().as_array().unwrap().iter().map(|x| x.as_float().unwrap()).collect()) }).collect()
        };
        let lo = lopdf::Document::load(f("editable.pdf")).unwrap();
        let page = lo.get_dictionary(lo.get_pages()[&1]).unwrap();
        let dicts: Vec<&lopdf::Dictionary> = page.get(b"Annots").unwrap().as_array().unwrap().iter().map(|o| lo.get_dictionary(o.as_reference().unwrap()).unwrap()).collect();
        assert_eq!(text(dicts[4], "Contents"), "3'-0\" NTS");
        assert_eq!(text(dicts[4], "Subj"), "Dimension");
        assert!(dicts[4].get(b"Measure").is_err(), "a dimension written in isn't measured");
        let dicts = &dicts[..4];
        assert_eq!(dicts.iter().map(|d| (name(d, "Subtype"), name(d, "IT"))).collect::<Vec<_>>(), [("Line".into(), "LineDimension".into()), ("PolyLine".into(), "PolyLineDimension".into()), ("Polygon".into(), "PolygonDimension".into()), ("Line".into(), "LineDimension".into())]);
        assert_eq!(text(dicts[0], "Contents"), "8'-0\"");
        assert_eq!(text(dicts[0], "DA"), "/Helv 10 Tf 1 0 0 rg", "its value's size and color");
        for d in &dicts[..2] {
            assert_eq!(d.get(b"LE").unwrap().as_array().unwrap().iter().map(|o| o.as_name().unwrap().to_vec()).collect::<Vec<_>>(), [b"Butt".to_vec(), b"Butt".to_vec()], "ticks at both ends");
        }
        let md = dicts[0].get(b"Measure").unwrap().as_dict().unwrap();
        assert_eq!((name(md, "Subtype"), text(md, "R")), ("RL".into(), "1/4\" = 1'-0\"".into()));
        let x = md.get(b"X").unwrap().as_array().unwrap()[0].as_dict().unwrap();
        assert_eq!(text(x, "U"), "ft");
        // 144 points along: 8 feet at 1/4" = 1'-0".
        assert!((num(x, "C") * 144.0 - 8.0).abs() < 1e-4, "{}", num(x, "C"));
        let d = md.get(b"D").unwrap().as_array().unwrap();
        assert_eq!(d.iter().map(|n| text(n.as_dict().unwrap(), "U")).collect::<Vec<_>>(), ["'", "\""]);
        // Read as ISO 32000 says (`/PS` before the label, `/SS` after): 1'-11 1/8".
        assert_eq!(d.iter().map(|n| (text(n.as_dict().unwrap(), "PS"), text(n.as_dict().unwrap(), "SS"))).collect::<Vec<_>>(), [("".to_string(), "-".to_string()), ("".to_string(), "".to_string())]);
        assert_eq!(text(md.get(b"A").unwrap().as_array().unwrap()[0].as_dict().unwrap(), "U"), "sq ft");
        // The detail measures at its own scale.
        let detail = dicts[3].get(b"Measure").unwrap().as_dict().unwrap();
        assert_eq!(text(detail, "R"), "1\" = 1'-0\"");
        // The page's scale over all of it, then the detail's over its region.
        let vp = viewports(&lo);
        assert_eq!(vp.iter().map(|v| v.0.as_str()).collect::<Vec<_>>(), ["Greenline: 1/4\" = 1'-0\"", "Greenline: 1\" = 1'-0\""]);
        assert_eq!(vp[0].1, [0.0, 0.0, 400.0, 600.0]);
        assert_eq!(vp[1].1, [200.0, 20.0, 380.0, 300.0]);
        assert!(lo.get_dictionary(lo.get_pages()[&2]).unwrap().get(b"VP").is_err(), "no scale, no viewport");
        drop(lo);

        // Exported again from the export: its viewports replaced, not added to.
        let back = crate::pages::carried(pdfium, &crate::pages::Held::open(&f("editable.pdf")).unwrap()).unwrap();
        export(pdfium, &f("editable.pdf"), None, &f("again.pdf"), &back.annots, &HashMap::new(), ExportMode::Editable, "test", &back.scales).unwrap();
        assert_eq!(viewports(&lopdf::Document::load(f("again.pdf")).unwrap()).len(), 2);
        // A scale taken off goes from the viewports too, and the last takes them all.
        export(pdfium, &f("editable.pdf"), None, &f("fewer.pdf"), &back.annots, &HashMap::new(), ExportMode::Editable, "test", &back.scales[..1]).unwrap();
        assert_eq!(viewports(&lopdf::Document::load(f("fewer.pdf")).unwrap()).len(), 1);
        export(pdfium, &f("editable.pdf"), None, &f("none.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        let lo = lopdf::Document::load(f("none.pdf")).unwrap();
        assert!(lo.get_dictionary(lo.get_pages()[&1]).unwrap().get(b"VP").is_err());

        // Lengthened in Revu: measured again, in the units it showed.
        let mut lo = lopdf::Document::load(f("editable.pdf")).unwrap();
        let id = lo.get_dictionary(lo.get_pages()[&1]).unwrap().get(b"Annots").unwrap().as_array().unwrap()[0].as_reference().unwrap();
        let d = lo.get_object_mut(id).unwrap().as_dict_mut().unwrap();
        d.set("L", vec![40.0.into(), 560.0.into(), 328.0.into(), 560.0.into()]);
        d.set("DA", lopdf::Object::string_literal("/Helv 14 Tf 1 0 0 rg"));
        // The next one's caption made bigger, its rectangle grown on one side to hold it: it stays where it is.
        let id = lo.get_dictionary(lo.get_pages()[&1]).unwrap().get(b"Annots").unwrap().as_array().unwrap()[1].as_reference().unwrap();
        let d = lo.get_object_mut(id).unwrap().as_dict_mut().unwrap();
        let r: Vec<f32> = d.get(b"Rect").unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap()).collect();
        d.set("Rect", vec![r[0].into(), r[1].into(), (r[2] + 20.0).into(), (r[3] + 30.0).into()]);
        d.set("DA", lopdf::Object::string_literal("/Helv 16 Tf 1 0 0 rg"));
        lo.save(f("revu.pdf")).unwrap();
        let back = crate::pages::carried(pdfium, &crate::pages::Held::open(&f("revu.pdf")).unwrap()).unwrap();
        assert!(matches!(&back.annots[0].kind, Kind::Measure { pts, value, size, .. } if value == "16'-0\"" && *size == 14.0 && (pts[1] - pos2(328.0, 40.0)).length() < 0.01), "{:?}", back.annots[0].kind);
        let Kind::Measure { pts: was, .. } = &annots[1].kind else { unreachable!() };
        assert!(matches!(&back.annots[1].kind, Kind::Measure { pts, value, size, .. } if value == "8'-0\"" && *size == 16.0 && pts.iter().zip(was).all(|(p, q)| (*p - *q).length() < 0.01)), "{:?}", back.annots[1].kind);
    }

    /// A 2.2 export (each markup one stamp, a callout's extra leaders and
    /// all) still gives its markups back where their stamps were moved to.
    #[test]
    fn stamps_from_before_parts_still_come_back() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-2-2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let callout = annot(0, Kind::Callout { anchor: pos2(330.0, 420.0), pos: pos2(60.0, 250.0), box_w: 160.0, text: "Flashing".into(), size: 14.0, leaders: vec![pos2(380.0, 580.0)] });
        // Written as 2.2 wrote it.
        let mut doc = pdfium.create_new_pdf().unwrap();
        let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        let m = ViewToUser::for_page(&page).unwrap();
        let mut stamp = page.annotations_mut().create_stamp_annotation().unwrap();
        // Its rectangle as 2.2 placed it (its arrowheads smaller then).
        let [l, bt, r, t] = m.rect(callout.bounds_as_rc1().expand(callout.width + 2.0));
        stamp.set_bounds(PdfRect::new(PdfPoints::new(bt), PdfPoints::new(l), PdfPoints::new(t), PdfPoints::new(r))).unwrap();
        let mut fonts = TextFonts::for_doc(&mut doc);
        let empty = HashMap::new();
        let mut images = Images { src: &empty, scaled: HashMap::new(), opaque: HashMap::new() };
        emit_prims(&mut doc, stamp.objects_mut(), &m, callout.prims(), &mut fonts, &mut images).unwrap();
        drop(page);
        let mut json = serde_json::to_value(crate::carry::Carried { token: "old".into(), annots: vec![callout.clone()], scales: vec![], pages: vec![], parts: false, format: 0, replies: false, origins: Vec::new(), edits_read: false }).unwrap();
        json.as_object_mut().unwrap().remove("parts");
        doc.attachments_mut().create_attachment_from_bytes(crate::carry::MARKUPS, &serde_json::to_vec(&json).unwrap()).unwrap();
        doc.save_to_file(&f("old.part")).unwrap();
        drop(doc);
        crate::native::finish(&f("old.part"), &f("old.pdf"), &[(0, vec![crate::native::Finish { name: crate::carry::name("old", 0), native: None, part_of: None, replies: Vec::new() }])], &[], &[]).unwrap();
        // Moved 20 points right in another app.
        let doc = pdfium.load_pdf_from_file(&f("old.pdf"), None).unwrap();
        {
            let mut page = doc.pages().get(0).unwrap();
            let mut a = page.annotations_mut().get(0).unwrap();
            let b = a.bounds().unwrap();
            a.set_bounds(PdfRect::new(b.bottom(), b.left() + PdfPoints::new(20.0), b.top(), b.right() + PdfPoints::new(20.0))).unwrap();
        }
        doc.save_to_file(&f("old_moved.pdf")).unwrap();
        drop(doc);
        let c = crate::pages::carried(pdfium, &crate::pages::Held::open(&f("old_moved.pdf")).unwrap()).expect("carried markups");
        let Kind::Callout { anchor, leaders, .. } = &c.annots[0].kind else { panic!() };
        assert!((*anchor - pos2(350.0, 420.0)).length() < 0.01 && (leaders[0] - pos2(400.0, 580.0)).length() < 0.01, "{anchor:?} {leaders:?}");
    }

    /// A drawing set locked against changes (encrypted, with no password to
    /// open it) still exports editably: the native annotations are appended
    /// encrypted as the rest of it is.
    #[test]
    fn editable_export_of_an_encrypted_set() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-locked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        // Something drawn on the sheet, so a flattened export has the page's content to follow.
        page.objects_mut().create_path_object_rect(PdfRect::new_from_values(500.0, 20.0, 580.0, 100.0), None, None, Some(PdfColor::new(0, 0, 255, 255))).unwrap();
        drop(page);
        doc.save_to_file(&f("plain.pdf")).unwrap();
        drop(doc);
        let mut lo = lopdf::Document::load(f("plain.pdf")).unwrap();
        let filter: std::sync::Arc<dyn lopdf::encryption::crypt_filters::CryptFilter> = std::sync::Arc::new(lopdf::encryption::crypt_filters::Aes128CryptFilter);
        let version = lopdf::EncryptionVersion::V4 {
            document: &lo,
            encrypt_metadata: true,
            crypt_filters: std::collections::BTreeMap::from([(b"StdCF".to_vec(), filter)]),
            stream_filter: b"StdCF".to_vec(),
            string_filter: b"StdCF".to_vec(),
            owner_password: "owner",
            user_password: "",
            permissions: lopdf::Permissions::PRINTABLE,
        };
        let state = lopdf::EncryptionState::try_from(version).unwrap();
        lo.encrypt(&state).unwrap();
        lo.save(f("locked.pdf")).unwrap();

        let annots = vec![annot(0, Kind::Callout { anchor: pos2(330.0, 420.0), pos: pos2(60.0, 250.0), box_w: 160.0, text: "Résumé of laps".into(), size: 14.0, leaders: vec![pos2(380.0, 580.0)] })];
        export(pdfium, &f("locked.pdf"), None, &f("out.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        assert!(lopdf::Document::load(f("out.pdf")).unwrap().was_encrypted(), "still locked");
        let doc = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let got: Vec<(PdfPageAnnotationType, Option<String>)> = page.annotations().iter().map(|a| (a.annotation_type(), a.contents())).collect();
        assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), [PdfPageAnnotationType::FreeText], "its extra leader in it");
        assert_eq!(got[0].1.as_deref(), Some("Résumé of laps"));
        drop(page);
        drop(doc);
        let c = crate::pages::carried(pdfium, &crate::pages::Held::open(&f("out.pdf")).unwrap()).expect("carried markups");
        assert_eq!(c.annots.len(), 1);
        // Its annotations read back through the lock, for edits made elsewhere.
        let w = crate::native::Written::read(&std::fs::read(f("out.pdf")).unwrap(), &format!("greenline:{}:", c.token)).unwrap();
        assert!(w.get(0, &crate::carry::name(&c.token, 0), 0).is_some_and(|d| lopdf::decode_text_string(d.get(b"Contents").unwrap()).unwrap() == "Résumé of laps"));
        // Flattened: still locked, and the sheet and the markup (after the stream that
        // sets the text state back, `native::fence`, encrypted with the rest) both draw.
        let mut boxed = annot(0, Kind::Rect { rect: Rect::from_min_max(pos2(200.0, 200.0), pos2(300.0, 300.0)) });
        boxed.style.fill = Some(crate::annot::Fill { color: [255, 0, 0], alpha: 255 });
        export(pdfium, &f("locked.pdf"), None, &f("flat.pdf"), &[boxed], &HashMap::new(), ExportMode::Flatten, "test", &[]).unwrap();
        assert!(lopdf::Document::load(f("flat.pdf")).unwrap().was_encrypted(), "still locked");
        let doc = pdfium.load_pdf_from_file(&f("flat.pdf"), None).unwrap();
        let img = render_region(&doc, 0, 1.0, [0, 0], [400, 600]).unwrap();
        assert_eq!(img.pixels[250 * 400 + 250], egui::Color32::from_rgb(255, 0, 0), "the markup");
        assert_eq!(img.pixels[60 * 400 + 60], egui::Color32::from_rgb(0, 0, 255), "the sheet");
        let lo = lopdf::Document::load(f("flat.pdf")).unwrap();
        let page = lo.get_pages()[&1];
        assert_eq!(lo.get_page_contents(page).len(), 3, "the sheet's, the reset, the markup's");
        let content = lo.get_page_content(page);
        assert!(content.windows(6).any(|w| w == b"100 Tz"), "the reset reads back through the lock");
    }

    /// Extracting pages (the app's page menu): an editable export of an
    /// arrangement of just those pages, whose markups and scales come back.
    #[test]
    fn extracted_pages_carry_their_markups_and_scales() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-extract-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        for h in [600.0, 700.0, 800.0] {
            doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(h))).unwrap();
        }
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        // Pages 3 then 2, the 3rd turned.
        let all = crate::pages::Layout::identity(3);
        let mut third = all.pages[2].clone();
        third.rotate = 90;
        let l = crate::pages::Layout { source: 3, pages: vec![third, all.pages[1].clone()] };
        let rect = Rect::from_min_max(pos2(40.0, 50.0), pos2(140.0, 110.0));
        let annots = [annot(0, Kind::Rect { rect }), annot(1, Kind::Rect { rect: rect.translate(vec2(0.0, 100.0)) })];
        let scales = vec![crate::measure::Scale::from_ratio(1, None, 48.0, "1/4\" = 1'-0\"")];
        export(pdfium, &f("src.pdf"), Some(&l), &f("out.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        let doc = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        let sizes = page_sizes(&doc).unwrap();
        assert_eq!(sizes, [vec2(800.0, 400.0), vec2(400.0, 700.0)], "just those pages, in that order, turned as shown");
        drop(doc);
        let c = crate::pages::carried(pdfium, &crate::pages::Held::open(&f("out.pdf")).unwrap()).expect("carried markups");
        assert_eq!(c.annots.iter().map(|a| a.page).collect::<Vec<_>>(), [0, 1]);
        assert!(c.annots.iter().zip(&annots).all(|(a, b)| (a.bounds().center() - b.bounds().center()).length() < 0.01));
        assert_eq!(c.scales, scales);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Pages left out of an export (an extract, or pages deleted) take their
    /// form fields, values and all, and their bookmarks with them: PDFium left them in.
    #[test]
    fn pages_left_out_take_their_fields_and_bookmarks_along() {
        use lopdf::{dictionary, Object};
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-prune-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = lopdf::Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let (mut kids, mut fields, mut marks) = (Vec::new(), Vec::new(), Vec::new());
        let outlines = doc.new_object_id();
        for (i, (name, value)) in [("Owner", "secret-a"), ("Sheet", "kept-b")].into_iter().enumerate() {
            let page = doc.new_object_id();
            let field = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal(name), "V" => Object::string_literal(value), "Rect" => vec![50.into(), 50.into(), 200.into(), 70.into()], "P" => page });
            doc.objects.insert(page, Object::Dictionary(dictionary! { "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()], "Annots" => vec![field.into()] }));
            kids.push(Object::Reference(page));
            fields.push(Object::Reference(field));
            // The first by a named destination (as Word and CAD exports write them), the second directly.
            let dest = if i == 0 { Object::string_literal("sheet-1") } else { Object::Array(vec![page.into(), "Fit".into()]) };
            marks.push(doc.add_object(dictionary! { "Title" => Object::string_literal(format!("Sheet {}", i + 1)), "Parent" => outlines, "Dest" => dest }));
        }
        let first_page = kids[0].as_reference().unwrap();
        let names = dictionary! { "Dests" => dictionary! { "Names" => vec![Object::string_literal("sheet-1"), dictionary! { "D" => vec![first_page.into(), "Fit".into()] }.into()] } };
        doc.get_dictionary_mut(marks[0]).unwrap().set("Next", marks[1]);
        doc.get_dictionary_mut(marks[1]).unwrap().set("Prev", marks[0]);
        doc.objects.insert(outlines, Object::Dictionary(dictionary! { "Type" => "Outlines", "First" => marks[0], "Last" => marks[1], "Count" => 2 }));
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids.clone(), "Count" => 2 }));
        // A field with a widget on each page, its /Kids an array of its own: it stays, with the second page's widget.
        let job = doc.new_object_id();
        let widgets: Vec<Object> = kids.iter().map(|p| doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Widget", "Parent" => job, "Rect" => vec![50.into(), 100.into(), 200.into(), 120.into()], "P" => p.clone() }).into()).collect();
        for (p, w) in kids.iter().zip(&widgets) {
            let page = doc.get_dictionary_mut(p.as_reference().unwrap()).unwrap();
            let mut annots = page.get(b"Annots").unwrap().as_array().unwrap().clone();
            annots.push(w.clone());
            page.set("Annots", annots);
        }
        let job_kids = doc.add_object(Object::Array(widgets));
        doc.objects.insert(job, Object::Dictionary(dictionary! { "FT" => "Tx", "T" => Object::string_literal("Job"), "V" => Object::string_literal("job-value"), "Kids" => job_kids }));
        fields.push(job.into());
        // The first field in the calculation order too.
        let co = vec![fields[0].clone(), fields[1].clone()];
        let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id, "Outlines" => outlines, "Names" => names, "AcroForm" => dictionary! { "Fields" => fields, "CO" => co } });
        doc.trailer.set("Root", root);
        let id = Object::String(b"greenline-prune-test".to_vec(), lopdf::StringFormat::Hexadecimal);
        doc.trailer.set("ID", vec![id.clone(), id]);
        doc.save(f("form.pdf")).unwrap();
        // And locked (an owner password, as issued sets often are).
        let mut lo = lopdf::Document::load(f("form.pdf")).unwrap();
        let filter: std::sync::Arc<dyn lopdf::encryption::crypt_filters::CryptFilter> = std::sync::Arc::new(lopdf::encryption::crypt_filters::Aes128CryptFilter);
        let version = lopdf::EncryptionVersion::V4 {
            document: &lo,
            encrypt_metadata: true,
            crypt_filters: std::collections::BTreeMap::from([(b"StdCF".to_vec(), filter)]),
            stream_filter: b"StdCF".to_vec(),
            string_filter: b"StdCF".to_vec(),
            owner_password: "owner",
            user_password: "",
            permissions: lopdf::Permissions::PRINTABLE,
        };
        let state = lopdf::EncryptionState::try_from(version).unwrap();
        lo.encrypt(&state).unwrap();
        lo.save(f("locked.pdf")).unwrap();

        // Just the second page.
        let l = crate::pages::Layout { source: 2, pages: vec![crate::pages::Layout::identity(2).pages[1].clone()] };
        for (src, locked) in [("form.pdf", false), ("locked.pdf", true)] {
        export(pdfium, &f(src), Some(&l), &f("out.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        let bytes = std::fs::read(f("out.pdf")).unwrap();
        let out = lopdf::Document::load_mem(&bytes).unwrap();
        assert_eq!(out.was_encrypted(), locked, "locked as it was");
        let mut texts = Vec::new();
        for o in out.objects.values() {
            if let Ok(d) = o.as_dict() {
                for (_, v) in d.iter() {
                    if let Ok(t) = lopdf::decode_text_string(v) {
                        texts.push(t);
                    }
                }
            }
        }
        assert!(!texts.iter().any(|t| t == "secret-a" || t == "Owner" || t == "Sheet 1"), "nothing of the page left out: {texts:?}");
        assert!(texts.iter().any(|t| t == "kept-b") && texts.iter().any(|t| t == "Sheet 2"), "the page kept keeps its field and bookmark: {texts:?}");
        let fields = crate::forms::read(&bytes).unwrap();
        let mut names: Vec<&str> = fields.iter().map(|x| x.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["Job", "Sheet"], "a field with a widget on a kept page stays");
        assert!(fields.iter().any(|x| x.name == "Job" && x.value == "job-value" && x.widgets.len() == 1));
        assert_eq!(pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap().pages().len(), 1, "PDFium reads it");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An editable export opened again gives its markups back: from the file
    /// alone (`carry`), where its stamps are now (moved, deleted, turned with
    /// their page or copied with it in another app), numbered afresh, with
    /// those stamps left out of the page as shown. Stamps from another export
    /// (a page inserted from it) are left alone. Exporting it again writes its
    /// markups once; a flattened export, and a smaller copy with its pages
    /// arranged, carry none.
    #[test]
    fn locked_markups_export_locked_and_come_back_as_left_there() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        let rect = Rect::from_min_max(pos2(40.0, 50.0), pos2(140.0, 110.0));
        let mut annots = vec![annot(0, Kind::Rect { rect }), annot(0, Kind::Rect { rect: rect.translate(vec2(0.0, 200.0)) })];
        annots[0].style.locked = true;
        export(pdfium, &f("src.pdf"), None, &f("out.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        let flags = |p: &Path| -> Vec<i64> {
            let d = lopdf::Document::load(p).unwrap();
            let page = d.get_pages()[&1];
            let list = d.get_dictionary(page).unwrap().get_deref(b"Annots", &d).unwrap().as_array().unwrap().clone();
            list.iter().map(|o| d.dereference(o).unwrap().1.as_dict().unwrap().get(b"F").and_then(|f| f.as_i64()).unwrap_or(0)).collect()
        };
        let f0 = flags(&f("out.pdf"));
        assert_eq!(f0.iter().map(|f| f & 128 != 0).collect::<Vec<_>>(), [true, false], "{f0:?}");
        let carried = |p: &Path| crate::pages::carried(pdfium, &crate::pages::Held::open(p).unwrap()).expect("carried");
        assert_eq!(carried(&f("out.pdf")).annots.iter().map(|a| a.style.locked).collect::<Vec<_>>(), [true, false]);
        // Unlocked there, and the other locked: as left.
        let doc = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        {
            let page = doc.pages().get(0).unwrap();
            let list = page.annotations();
            list.get(0).unwrap().set_is_locked(false).unwrap();
            list.get(1).unwrap().set_is_locked(true).unwrap();
        }
        doc.save_to_file(&f("swapped.pdf")).unwrap();
        drop(doc);
        assert_eq!(carried(&f("swapped.pdf")).annots.iter().map(|a| a.style.locked).collect::<Vec<_>>(), [false, true]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn editable_export_carries_its_markups() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-carry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        let mut doc = pdfium.create_new_pdf().unwrap();
        for r in [PdfPageRenderRotation::None, PdfPageRenderRotation::Degrees90] {
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
            page.set_rotation(r);
        }
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        let carried = |p: &Path| crate::pages::carried(pdfium, &crate::pages::Held::open(p).unwrap());
        let named = |doc: &PdfDocument, page: usize| -> Vec<String> { doc.pages().get(page as PdfPageIndex).unwrap().annotations().iter().filter_map(|a| a.name()).collect() };
        let near = |a: &Annot, b: &Annot| (a.bounds().center() - b.bounds().center()).length() < 0.01 && (a.bounds().size() - b.bounds().size()).length() < 0.01;

        let rect = Rect::from_min_max(pos2(40.0, 50.0), pos2(140.0, 110.0));
        let mut annots = vec![
            annot(0, Kind::Highlight { rect }),
            annot(0, Kind::Text { pos: pos2(40.0, 200.0), box_w: 300.0, text: "Check flashing".into(), size: 14.0 }),
            annot(1, Kind::Rect { rect }),
            annot(1, Kind::Rect { rect: rect.translate(vec2(0.0, 200.0)) }),
        ];
        // Ids needn't be unique (proposals'), and a flattened one is burned in, not carried.
        annots[1].id = 7;
        annots[2].id = 7;
        annots[3].style.flat = true;
        // A callout whose arrow points well away from its box: turned, the box stays upright and the tip follows the page.
        annots.push(annot(0, Kind::Callout { anchor: pos2(300.0, 500.0), pos: pos2(60.0, 300.0), box_w: 200.0, text: "Sealant".into(), size: 12.0, leaders: vec![] }));
        let region = Rect::from_min_max(pos2(10.0, 20.0), pos2(200.0, 100.0));
        let scales = vec![crate::measure::Scale::from_ratio(1, Some(region), 48.0, "1/4\" = 1'-0\""), crate::measure::Scale::from_ratio(0, None, 96.0, "1/8\" = 1'-0\"")];
        export(pdfium, &f("src.pdf"), None, &f("out.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        let c = carried(&f("out.pdf")).expect("carried markups");
        let carried_annots: Vec<&Annot> = annots.iter().filter(|a| !a.style.flat).collect();
        assert_eq!(c.annots.iter().map(|a| (a.id, a.page)).collect::<Vec<_>>(), [(1, 0), (2, 0), (3, 1), (4, 0)], "numbered afresh");
        assert!(c.annots.iter().zip(&carried_annots).all(|(a, b)| near(a, b)));
        assert_eq!(c.scales, scales);
        // As shown: the stamps are left out (the markups are drawn instead).
        let shown = crate::pages::open(pdfium, &f("out.pdf"), None).unwrap();
        assert_eq!((named(&shown, 0).len(), named(&shown, 1).len()), (0, 0));
        drop(shown);

        // Elsewhere: the first stamp moved, the second deleted, page 2 turned and then copied to the end.
        let doc = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        let names = named(&doc, 0);
        assert!(names.len() == 3 && names[0].starts_with("greenline:") && names[0].ends_with(":0") && names[1].ends_with(":1"), "{names:?}");
        {
            let mut page = doc.pages().get(0).unwrap();
            let annots = page.annotations_mut();
            let mut first = annots.get(0).unwrap();
            let b = first.bounds().unwrap();
            first.set_bounds(PdfRect::new(b.bottom(), b.left() + PdfPoints::new(20.0), b.top(), b.right() + PdfPoints::new(20.0))).unwrap();
            let second = annots.get(1).unwrap();
            annots.delete_annotation(second).unwrap();
        }
        doc.pages().get(1).unwrap().set_rotation(PdfPageRenderRotation::Degrees180);
        doc.save_to_file(&f("moved.pdf")).unwrap();
        drop(doc);
        // The callout's page turned, nothing moved.
        let doc = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        doc.pages().get(0).unwrap().set_rotation(PdfPageRenderRotation::Degrees90);
        doc.save_to_file(&f("turned.pdf")).unwrap();
        drop(doc);
        let c = carried(&f("turned.pdf")).unwrap();
        let mut callout = annots[4].clone();
        callout.turn(90, vec2(400.0, 600.0));
        let (Kind::Callout { anchor: got, pos: got_pos, .. }, Kind::Callout { anchor: want, pos: want_pos, .. }) = (&c.annots[3].kind, &callout.kind) else { panic!() };
        assert!((*got - *want).length() < 0.01 && (*got_pos - *want_pos).length() < 0.01, "callout turned in place: {got:?} vs {want:?}");
        let doc = pdfium.load_pdf_from_file(&f("moved.pdf"), None).unwrap();
        drop(doc);
        let mut doc = pdfium.load_pdf_from_file(&f("moved.pdf"), None).unwrap();
        let again = pdfium.load_pdf_from_file(&f("moved.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&again, 1, 2).unwrap();
        drop(again);
        doc.save_to_file(&f("moved2.pdf")).unwrap();
        drop(doc);
        let c = carried(&f("moved2.pdf")).unwrap();
        assert_eq!(c.annots.iter().map(|a| (a.id, a.page)).collect::<Vec<_>>(), [(1, 0), (2, 1), (3, 2), (4, 0)], "the deleted one gone, the copied one twice");
        let d = c.annots[0].bounds().center() - annots[0].bounds().center();
        assert!((d - vec2(20.0, 0.0)).length() < 0.01, "moved with its stamp: {d:?}");
        let mut turned = annots[2].clone();
        turned.turn(90, vec2(600.0, 400.0));
        assert!(near(&c.annots[1], &turned) && near(&c.annots[2], &turned), "turned with its page: {:?} vs {:?}", c.annots[1].kind, turned.kind);
        // Scales stay with their page, its region turned with it, and its copy (found by its stamps) has them too.
        let f90 = |p| crate::annot::turn_point(p, 90, vec2(600.0, 400.0));
        let region90 = Rect::from_two_pos(f90(region.min), f90(region.max));
        assert_eq!(c.scales.iter().map(|s| (s.page, s.region)).collect::<Vec<_>>(), [(1, Some(region90)), (2, Some(region90)), (0, None)]);

        // A blank sketch page copied elsewhere: it keeps its scale, but its copy can't be told from a blank page a stamp was moved to.
        let mut doc = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        let again = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&again, 0, 2).unwrap();
        drop(again);
        doc.save_to_file(&f("sketch.pdf")).unwrap();
        drop(doc);
        let c = carried(&f("sketch.pdf")).unwrap();
        assert_eq!(c.scales.iter().map(|s| s.page).collect::<Vec<_>>(), [1, 0]);

        // A page inserted from another export: its stamp is left as it is, and stays through an export.
        let b_annots = vec![annot(0, Kind::Rect { rect: rect.translate(vec2(100.0, 300.0)) })];
        export(pdfium, &f("src.pdf"), None, &f("b.pdf"), &b_annots, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        let mut doc = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        let b = pdfium.load_pdf_from_file(&f("b.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&b, 0, 2).unwrap();
        drop(b);
        doc.save_to_file(&f("mixed.pdf")).unwrap();
        drop(doc);
        assert_eq!(carried(&f("mixed.pdf")).unwrap().annots.len(), 4, "its own only");
        let shown = crate::pages::open(pdfium, &f("mixed.pdf"), None).unwrap();
        assert_eq!((named(&shown, 0).len(), named(&shown, 2).len()), (0, 1), "the other export's stamp is shown");
        drop(shown);
        export(pdfium, &f("mixed.pdf"), None, &f("again.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        let doc = pdfium.load_pdf_from_file(&f("again.pdf"), None).unwrap();
        assert_eq!((named(&doc, 0).len(), named(&doc, 1).len(), named(&doc, 2).len()), (3, 1, 1), "its markups once, the other's stamp kept");
        assert_eq!(doc.attachments().iter().filter(|a| a.name() == crate::carry::MARKUPS).count(), 1);
        drop(doc);

        export(pdfium, &f("out.pdf"), None, &f("flat.pdf"), &annots, &HashMap::new(), ExportMode::Flatten, "test", &[]).unwrap();
        let doc = pdfium.load_pdf_from_file(&f("flat.pdf"), None).unwrap();
        assert!(!crate::carry::carries(&doc) && named(&doc, 0).is_empty(), "a flattened export carries nothing");
        drop(doc);
        // A page inserted from a copy of the same export keeps its stamps: no markups stand for them.
        let mut doc = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        let copy = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&copy, 1, 2).unwrap();
        drop(copy);
        let mut l = crate::pages::Layout::identity(2);
        l.pages.push(crate::pages::PageRef { id: 1 << 40, src: crate::pages::Src::File { file: "x.pdf".into(), name: "out.pdf".into(), page: 1 }, rotate: 0 });
        write_export(doc, Some(&l), &f("inserted.pdf"), &annots, &HashMap::new(), ExportMode::Editable, "test", &[], 99).unwrap();
        let doc = pdfium.load_pdf_from_file(&f("inserted.pdf"), None).unwrap();
        assert_eq!((named(&doc, 0).len(), named(&doc, 1).len(), named(&doc, 2).len()), (3, 1, 1), "the inserted page's stamp kept");
        drop(doc);

        // A smaller copy as it is carries them on; with its pages swapped, it lets them go and keeps the stamps.
        shrink(pdfium, &f("out.pdf"), None, &f("small.pdf"), SHRINK_DPI).unwrap();
        assert_eq!(carried(&f("small.pdf")).unwrap().annots.len(), 4);
        let swapped = crate::pages::move_pages(&crate::pages::Layout::identity(2), &[1], 0);
        shrink(pdfium, &f("out.pdf"), Some(&swapped), &f("small2.pdf"), SHRINK_DPI).unwrap();
        let doc = pdfium.load_pdf_from_file(&f("small2.pdf"), None).unwrap();
        assert!(!crate::carry::carries(&doc));
        assert_eq!((named(&doc, 0).len(), named(&doc, 1).len()), (1, 3));
        drop(doc);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A stamp moved to another page of another size comes back where it's
    /// shown there; scales find their page again when pages are swapped in
    /// another app, though no stamp is on them.
    #[test]
    fn an_editable_export_fixes_a_break_line_in_the_page_with_what_it_hides() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-breakline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut doc = pdfium.create_new_pdf().unwrap();
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        doc.save_to_file(&dir.join("src.pdf")).unwrap();
        drop(doc);
        let (line, hidden) = crate::annot::breakline(pos2(50.0, 300.0), pos2(350.0, 300.0), pos2(200.0, 500.0), vec2(400.0, 600.0)).unwrap();
        let mut annots = vec![annot(0, Kind::Poly { pts: line, closed: false }), annot(0, Kind::Poly { pts: hidden, closed: true }), annot(0, Kind::Rect { rect: Rect::from_min_max(pos2(40.0, 50.0), pos2(140.0, 110.0)) })];
        // A note grouped with the break line (its erasure under part of it) stays a note.
        annots.push(annot(0, Kind::Text { pos: pos2(60.0, 280.0), box_w: 200.0, text: "Continues".into(), size: 12.0 }));
        (annots[0].group, annots[1].group, annots[3].group) = (Some(1), Some(1), Some(1));
        (annots[1].style.flat, annots[1].style.erase, annots[0].style.breakline) = (true, true, true);
        for (i, a) in annots.iter_mut().enumerate() {
            a.id = i as u64 + 1;
        }
        assert_eq!(crate::annot::burned_with_erasure(&annots), [0].into());
        let out = dir.join("out.pdf");
        export(pdfium, &dir.join("src.pdf"), None, &out, &annots, &HashMap::new(), ExportMode::Editable, "test", &[]).unwrap();
        // Only the rectangle stays a markup; the line is drawn into the page.
        let c = crate::pages::carried(pdfium, &crate::pages::Held::open(&out).unwrap()).expect("carried markups");
        assert_eq!(c.annots.iter().map(|a| a.kind_name()).collect::<Vec<_>>(), ["Rectangle", "Text"]);
        let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        assert_eq!(page.annotations().len(), 2);
        let img = render_page_region(&page, 1.0, [0, 0], [400, 600]).unwrap();
        assert!((40..360).any(|x| (290..310).any(|y| img.pixels[y * 400 + x].g() < 100)), "the line is in the page");
        drop(page);
        drop(doc);
        // Flattened, the note is drawn over the erasure, as on screen.
        let flat_out = dir.join("flat.pdf");
        export(pdfium, &dir.join("src.pdf"), None, &flat_out, &annots, &HashMap::new(), ExportMode::Flatten, "test", &[]).unwrap();
        let doc = pdfium.load_pdf_from_file(&flat_out, None).unwrap();
        let img = render_page_region(&doc.pages().get(0).unwrap(), 1.0, [0, 0], [400, 600]).unwrap();
        assert!((60..160).any(|x| (282..298).any(|y| img.pixels[y * 400 + x].g() < 100)), "the note shows");
        drop(doc);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A sheet's text drawn in a font the PDF doesn't embed takes the bounds of
    /// the font each computer stands in for it, so a sheet is told again by its
    /// texts and their places, not their bounds; an export that kept them (2.3.0-rc.2
    /// and earlier) is still told by them.
    #[test]
    fn scaled_sheets_are_told_again_whatever_the_fonts() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        // The same title at two sizes: the same text at the same place, bounds as another font's would differ.
        let looks: Vec<(u64, u64)> = [12.0, 13.0]
            .into_iter()
            .map(|size| {
                let mut doc = pdfium.create_new_pdf().unwrap();
                let font = doc.fonts_mut().helvetica();
                let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
                page.objects_mut().create_text_object(PdfPoints::new(50.0), PdfPoints::new(100.0), "A-101 WALL SECTION", font, PdfPoints::new(size)).unwrap();
                (crate::carry::look(&page), crate::carry::legacy_look(&page))
            })
            .collect();
        assert_eq!(looks[0].0, looks[1].0, "told by its text and place");
        assert_ne!(looks[0].1, looks[1].1, "as earlier exports told it, the bounds counted");

        // An earlier export's page, told by its look with the bounds: its scales still come back.
        let mut doc = pdfium.create_new_pdf().unwrap();
        let font = doc.fonts_mut().helvetica();
        let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        page.objects_mut().create_text_object(PdfPoints::new(50.0), PdfPoints::new(100.0), "A-101 WALL SECTION", font, PdfPoints::new(12.0)).unwrap();
        drop(page);
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        let scales = vec![crate::measure::Scale::from_ratio(0, None, 48.0, "1/4")];
        export(pdfium, &f("src.pdf"), None, &f("out.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        let carried = |p: &Path| crate::pages::carried(pdfium, &crate::pages::Held::open(p).unwrap()).unwrap();
        assert_eq!(carried(&f("out.pdf")).scales, scales);
        let mut doc = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        let a = doc.attachments();
        let i = a.as_range().find(|&i| a.get(i).unwrap().name() == crate::carry::MARKUPS).unwrap();
        let mut c: crate::carry::Carried = serde_json::from_slice(&a.get(i).unwrap().save_to_bytes().unwrap()).unwrap();
        let legacy = crate::carry::legacy_look(&doc.pages().get(0).unwrap());
        assert_ne!(c.pages[0].look, Some(legacy));
        c.pages[0].look = Some(legacy);
        doc.attachments_mut().delete_at_index(i).unwrap();
        doc.attachments_mut().create_attachment_from_bytes(crate::carry::MARKUPS, &serde_json::to_vec(&c).unwrap()).unwrap();
        doc.save_to_file(&f("legacy.pdf")).unwrap();
        drop(doc);
        assert_eq!(carried(&f("legacy.pdf")).scales, scales, "found by the look written then");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn carried_markups_find_their_pages() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test-carry2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        // Two pages of different heights, drawn with one and two lines.
        let mut doc = pdfium.create_new_pdf().unwrap();
        for (h, lines) in [(600.0, 1), (800.0, 2)] {
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(h))).unwrap();
            page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
            for k in 0..lines {
                let y = 100.0 + 50.0 * k as f32;
                let obj = path_object(&doc, &[pos2(50.0, y), pos2(350.0, y)], false, Some(([0, 0, 0], 1.0)), None).unwrap();
                page.objects_mut().add_path_object(obj).unwrap();
            }
            page.regenerate_content().unwrap();
        }
        doc.save_to_file(&f("src.pdf")).unwrap();
        drop(doc);
        let carried = |p: &Path| crate::pages::carried(pdfium, &crate::pages::Held::open(p).unwrap()).unwrap();
        let rect = Rect::from_min_max(pos2(40.0, 50.0), pos2(140.0, 110.0));
        let scales = vec![crate::measure::Scale::from_ratio(0, None, 48.0, "a"), crate::measure::Scale::from_ratio(1, None, 96.0, "b")];
        export(pdfium, &f("src.pdf"), None, &f("out.pdf"), &[annot(0, Kind::Rect { rect })], &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        assert_eq!(carried(&f("out.pdf")).scales, scales, "found where they were");
        export(pdfium, &f("src.pdf"), None, &f("scaled.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        assert_eq!(carried(&f("scaled.pdf")).scales, scales, "carried without markups too");

        // A mark flattened onto the first page in another app (a stamp or signature in Revu):
        // the page is where it was, the same size, still with its markup, so its scale stays.
        let flatten_onto = |from: &str, to: &str| {
            let doc = pdfium.load_pdf_from_file(&f(from), None).unwrap();
            let mut page = doc.pages().get(0).unwrap();
            let mark = path_object(&doc, &[pos2(200.0, 500.0), pos2(300.0, 550.0)], false, Some(([200, 0, 0], 2.0)), None).unwrap();
            page.objects_mut().add_path_object(mark).unwrap();
            drop(page);
            doc.save_to_file(&f(to)).unwrap();
        };
        flatten_onto("out.pdf", "flattened.pdf");
        let c = carried(&f("flattened.pdf"));
        assert_eq!(c.annots.len(), 1, "its markup still there");
        assert_eq!(c.scales, scales, "a mark flattened on a page keeps its scale");
        // With no markup of its own to tell it by, a page drawn on since isn't told for sure: its scale goes.
        flatten_onto("scaled.pdf", "flattened_bare.pdf");
        assert_eq!(carried(&f("flattened_bare.pdf")).scales, [scales[1].clone()]);

        // The stamp moved to the taller page, at the same place in PDF space.
        let doc = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        let (name, bounds) = {
            let mut page = doc.pages().get(0).unwrap();
            let annots = page.annotations_mut();
            let a = annots.get(0).unwrap();
            let got = (a.name().unwrap(), a.bounds().unwrap());
            annots.delete_annotation(a).unwrap();
            got
        };
        doc.pages().get(1).unwrap().annotations_mut().create_stamp_annotation().unwrap().set_bounds(bounds).unwrap();
        doc.save_to_file(&f("moved.part")).unwrap();
        drop(doc);
        crate::native::finish(&f("moved.part"), &f("moved.pdf"), &[(1, vec![crate::native::Finish { name, native: None, part_of: None, replies: Vec::new() }])], &[], &[]).unwrap();
        let c = carried(&f("moved.pdf"));
        assert_eq!(c.annots.len(), 1);
        let shown = pos2((bounds.left().value + bounds.right().value) / 2.0, 800.0 - (bounds.bottom().value + bounds.top().value) / 2.0);
        assert_eq!(c.annots[0].page, 1);
        assert!((c.annots[0].bounds().center() - shown).length() < 0.01, "{:?} vs {shown:?}", c.annots[0].bounds().center());
        // A stamp moving takes no scale along; the page it went to, now with another page's stamp, isn't told for sure: none rather than a guess.
        assert_eq!(c.scales, [scales[0].clone()]);

        // The pages swapped (the first copied to the end, then deleted).
        let mut doc = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        let again = pdfium.load_pdf_from_file(&f("out.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&again, 0, 2).unwrap();
        drop(again);
        doc.pages().get(0).unwrap().delete().unwrap();
        doc.save_to_file(&f("swapped.pdf")).unwrap();
        drop(doc);
        let c = carried(&f("swapped.pdf"));
        assert_eq!(c.scales.iter().map(|s| (s.page, s.label.as_str())).collect::<Vec<_>>(), [(1, "a"), (0, "b")]);

        // Same-size scans (one image each), swapped: their scales go with them.
        let scans = f("scans.pdf");
        let mut doc = pdfium.create_new_pdf().unwrap();
        for shade in [40u8, 200] {
            let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(40, 30, image::Rgb([shade, shade, shade])));
            let mut obj = PdfPageImageObject::new(&doc, &img).unwrap();
            obj.apply_matrix(PdfMatrix::new(400.0, 0.0, 0.0, 300.0, 0.0, 0.0)).unwrap();
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(300.0))).unwrap();
            page.objects_mut().add_image_object(obj).unwrap();
        }
        doc.save_to_file(&scans).unwrap();
        drop(doc);
        export(pdfium, &scans, None, &f("scans_out.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        assert_eq!(carried(&f("scans_out.pdf")).scales, scales);
        let mut doc = pdfium.load_pdf_from_file(&f("scans_out.pdf"), None).unwrap();
        let again = pdfium.load_pdf_from_file(&f("scans_out.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&again, 0, 2).unwrap();
        drop(again);
        doc.pages().get(0).unwrap().delete().unwrap();
        doc.save_to_file(&f("scans_swapped.pdf")).unwrap();
        drop(doc);
        let c = carried(&f("scans_swapped.pdf"));
        assert_eq!(c.scales.iter().map(|s| (s.page, s.label.as_str())).collect::<Vec<_>>(), [(1, "a"), (0, "b")]);

        // Sheets drawn as one compound path each (the same frame, a line inside at another height), swapped.
        let mut doc = pdfium.create_new_pdf().unwrap();
        for y in [100.0, 200.0] {
            let black = Some(PdfColor::new(0, 0, 0, 255));
            let mut path = PdfPagePathObject::new(&doc, PdfPoints::new(1.0), PdfPoints::new(1.0), black, Some(PdfPoints::new(1.0)), None).unwrap();
            for (x, yy) in [(399.0, 1.0), (399.0, 299.0), (1.0, 299.0)] {
                path.line_to(PdfPoints::new(x), PdfPoints::new(yy)).unwrap();
            }
            path.close_path().unwrap();
            path.move_to(PdfPoints::new(50.0), PdfPoints::new(y)).unwrap();
            path.line_to(PdfPoints::new(350.0), PdfPoints::new(y)).unwrap();
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(300.0))).unwrap();
            page.objects_mut().add_path_object(path).unwrap();
        }
        doc.save_to_file(&f("paths.pdf")).unwrap();
        drop(doc);
        export(pdfium, &f("paths.pdf"), None, &f("paths_out.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        let mut doc = pdfium.load_pdf_from_file(&f("paths_out.pdf"), None).unwrap();
        let again = pdfium.load_pdf_from_file(&f("paths_out.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&again, 0, 2).unwrap();
        drop(again);
        doc.pages().get(0).unwrap().delete().unwrap();
        doc.save_to_file(&f("paths_swapped.pdf")).unwrap();
        drop(doc);
        let c = carried(&f("paths_swapped.pdf"));
        assert_eq!(c.scales.iter().map(|s| (s.page, s.label.as_str())).collect::<Vec<_>>(), [(1, "a"), (0, "b")]);

        // Two blank sketch pages, a stamp moved from one to the other: no scale goes along.
        let mut doc = pdfium.create_new_pdf().unwrap();
        for _ in 0..2 {
            doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        }
        doc.save_to_file(&f("blank.pdf")).unwrap();
        drop(doc);
        let sketches = [annot(0, Kind::Rect { rect }), annot(1, Kind::Rect { rect: rect.translate(vec2(0.0, 200.0)) })];
        export(pdfium, &f("blank.pdf"), None, &f("blank_out.pdf"), &sketches, &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        let doc = pdfium.load_pdf_from_file(&f("blank_out.pdf"), None).unwrap();
        let (name, bounds) = {
            let mut page = doc.pages().get(0).unwrap();
            let annots = page.annotations_mut();
            let a = annots.get(0).unwrap();
            let got = (a.name().unwrap(), a.bounds().unwrap());
            annots.delete_annotation(a).unwrap();
            got
        };
        doc.pages().get(1).unwrap().annotations_mut().create_stamp_annotation().unwrap().set_bounds(bounds).unwrap();
        doc.save_to_file(&f("blank_moved.part")).unwrap();
        drop(doc);
        crate::native::finish(&f("blank_moved.part"), &f("blank_moved.pdf"), &[(1, vec![crate::native::Finish { name, native: None, part_of: None, replies: Vec::new() }])], &[], &[]).unwrap();
        let c = carried(&f("blank_moved.pdf"));
        assert_eq!(c.annots.iter().map(|a| a.page).collect::<Vec<_>>(), [1, 1]);
        // The first keeps its scale; the second, now with the first's stamp too, can't be told for sure: none rather than a guess.
        assert_eq!(c.scales, [scales[0].clone()]);

        // A smaller copy recompresses a scan: its scale still finds it.
        let mut doc = pdfium.create_new_pdf().unwrap();
        let noise = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(1200, 900, |x, y| {
            let v = (crate::sidecar::fnv(&(x * 7919 + y).to_le_bytes()) & 0xff) as u8;
            image::Rgb([v, v / 2, 255 - v])
        }));
        let mut obj = PdfPageImageObject::new(&doc, &noise).unwrap();
        obj.apply_matrix(PdfMatrix::new(400.0, 0.0, 0.0, 300.0, 0.0, 0.0)).unwrap();
        let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(300.0))).unwrap();
        page.objects_mut().add_image_object(obj).unwrap();
        drop(page);
        doc.save_to_file(&f("photo.pdf")).unwrap();
        drop(doc);
        let one = [scales[0].clone()];
        export(pdfium, &f("photo.pdf"), None, &f("photo_out.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &one).unwrap();
        let shrunk = shrink(pdfium, &f("photo_out.pdf"), None, &f("photo_small.pdf"), 72.0).unwrap();
        assert_eq!(shrunk.recompressed, 1);
        assert_eq!(carried(&f("photo_small.pdf")).scales, one);

        // A blank page's only stamp moved to another blank page: the scale stays where it was.
        let lone = [annot(0, Kind::Rect { rect })];
        let first = [scales[0].clone()];
        export(pdfium, &f("blank.pdf"), None, &f("lone.pdf"), &lone, &HashMap::new(), ExportMode::Editable, "test", &first).unwrap();
        let doc = pdfium.load_pdf_from_file(&f("lone.pdf"), None).unwrap();
        let (name, bounds) = {
            let mut page = doc.pages().get(0).unwrap();
            let annots = page.annotations_mut();
            let a = annots.get(0).unwrap();
            let got = (a.name().unwrap(), a.bounds().unwrap());
            annots.delete_annotation(a).unwrap();
            got
        };
        doc.pages().get(1).unwrap().annotations_mut().create_stamp_annotation().unwrap().set_bounds(bounds).unwrap();
        doc.save_to_file(&f("lone_moved.part")).unwrap();
        drop(doc);
        crate::native::finish(&f("lone_moved.part"), &f("lone_moved.pdf"), &[(1, vec![crate::native::Finish { name, native: None, part_of: None, replies: Vec::new() }])], &[], &[]).unwrap();
        assert_eq!(carried(&f("lone_moved.pdf")).scales, first);

        // Scans swapped elsewhere, then a smaller copy made: their scales still find them.
        let mut doc = pdfium.create_new_pdf().unwrap();
        for seed in [1u32, 2] {
            let noise = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(1200, 900, |x, y| {
                let v = (crate::sidecar::fnv(&(x * 7919 + y * seed).to_le_bytes()) & 0xff) as u8;
                image::Rgb([v, v / 2, 255 - v])
            }));
            let mut obj = PdfPageImageObject::new(&doc, &noise).unwrap();
            obj.apply_matrix(PdfMatrix::new(400.0, 0.0, 0.0, 300.0, 0.0, 0.0)).unwrap();
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(300.0))).unwrap();
            page.objects_mut().add_image_object(obj).unwrap();
        }
        doc.save_to_file(&f("photos.pdf")).unwrap();
        drop(doc);
        export(pdfium, &f("photos.pdf"), None, &f("photos_out.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        let mut doc = pdfium.load_pdf_from_file(&f("photos_out.pdf"), None).unwrap();
        let again = pdfium.load_pdf_from_file(&f("photos_out.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&again, 0, 2).unwrap();
        drop(again);
        doc.pages().get(0).unwrap().delete().unwrap();
        doc.save_to_file(&f("photos_swapped.pdf")).unwrap();
        drop(doc);
        assert_eq!(shrink(pdfium, &f("photos_swapped.pdf"), None, &f("photos_small.pdf"), 72.0).unwrap().recompressed, 2);
        let c = carried(&f("photos_small.pdf"));
        assert_eq!(c.scales.iter().map(|s| (s.page, s.label.as_str())).collect::<Vec<_>>(), [(1, "a"), (0, "b")]);

        // A blank page with a scale deleted elsewhere: the drawing that takes its place doesn't take its scale.
        let mut doc = pdfium.create_new_pdf().unwrap();
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        let line = path_object(&doc, &[pos2(50.0, 100.0), pos2(350.0, 100.0)], false, Some(([0, 0, 0], 1.0)), None).unwrap();
        page.objects_mut().add_path_object(line).unwrap();
        drop(page);
        doc.save_to_file(&f("sketch_then_drawing.pdf")).unwrap();
        drop(doc);
        export(pdfium, &f("sketch_then_drawing.pdf"), None, &f("std_out.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &first).unwrap();
        let doc = pdfium.load_pdf_from_file(&f("std_out.pdf"), None).unwrap();
        doc.pages().get(0).unwrap().delete().unwrap();
        doc.save_to_file(&f("std_deleted.pdf")).unwrap();
        drop(doc);
        assert!(carried(&f("std_deleted.pdf")).scales.is_empty());

        // Two pages from one template (drawn alike), each with its own sketch and scale, swapped: each scale goes with its sketch.
        let mut doc = pdfium.create_new_pdf().unwrap();
        for _ in 0..2 {
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
            let grid = path_object(&doc, &[pos2(10.0, 10.0), pos2(390.0, 10.0), pos2(390.0, 590.0), pos2(10.0, 590.0)], true, Some(([0, 0, 0], 1.0)), None).unwrap();
            page.objects_mut().add_path_object(grid).unwrap();
        }
        doc.save_to_file(&f("template.pdf")).unwrap();
        drop(doc);
        let sketches = [annot(0, Kind::Rect { rect }), annot(1, Kind::Rect { rect: rect.translate(vec2(0.0, 200.0)) })];
        export(pdfium, &f("template.pdf"), None, &f("template_out.pdf"), &sketches, &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        let mut doc = pdfium.load_pdf_from_file(&f("template_out.pdf"), None).unwrap();
        let again = pdfium.load_pdf_from_file(&f("template_out.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&again, 0, 2).unwrap();
        drop(again);
        doc.pages().get(0).unwrap().delete().unwrap();
        doc.save_to_file(&f("template_swapped.pdf")).unwrap();
        drop(doc);
        let c = carried(&f("template_swapped.pdf"));
        let mut got: Vec<(usize, &str)> = c.scales.iter().map(|s| (s.page, s.label.as_str())).collect();
        got.sort();
        assert_eq!(got, [(0, "b"), (1, "a")]);

        // Template pages again, only the first marked and scaled, swapped: its scale goes with it alone.
        export(pdfium, &f("template.pdf"), None, &f("template1.pdf"), &sketches[..1], &HashMap::new(), ExportMode::Editable, "test", &first).unwrap();
        let mut doc = pdfium.load_pdf_from_file(&f("template1.pdf"), None).unwrap();
        let again = pdfium.load_pdf_from_file(&f("template1.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&again, 0, 2).unwrap();
        drop(again);
        doc.pages().get(0).unwrap().delete().unwrap();
        doc.save_to_file(&f("template1_swapped.pdf")).unwrap();
        drop(doc);
        assert_eq!(carried(&f("template1_swapped.pdf")).scales.iter().map(|s| s.page).collect::<Vec<_>>(), [1]);

        // A page's crop moved elsewhere (the same size): a region's scale moves with the drawing.
        let region = Rect::from_min_max(pos2(100.0, 200.0), pos2(200.0, 300.0));
        let regional = [crate::measure::Scale::from_ratio(0, Some(region), 48.0, "detail")];
        export(pdfium, &f("src.pdf"), None, &f("crop_out.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &regional).unwrap();
        let doc = pdfium.load_pdf_from_file(&f("crop_out.pdf"), None).unwrap();
        {
            let mut page = doc.pages().get(0).unwrap();
            page.boundaries_mut().set_media(PdfRect::new(PdfPoints::new(0.0), PdfPoints::new(0.0), PdfPoints::new(700.0), PdfPoints::new(500.0))).unwrap();
            page.boundaries_mut().set_crop(PdfRect::new(PdfPoints::new(50.0), PdfPoints::new(50.0), PdfPoints::new(650.0), PdfPoints::new(450.0))).unwrap();
        }
        doc.save_to_file(&f("crop_moved.pdf")).unwrap();
        drop(doc);
        let c = carried(&f("crop_moved.pdf"));
        assert_eq!(c.scales.len(), 1);
        let got = c.scales[0].region.unwrap();
        assert!((got.min - pos2(50.0, 250.0)).length() < 0.01 && (got.size() - region.size()).length() < 0.01, "{got:?}");

        // One drawing shown through other clips on each sheet (CAD viewports), swapped: told by their clips.
        let mut doc = pdfium.create_new_pdf().unwrap();
        for x in [0.0, 200.0] {
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(300.0))).unwrap();
            for y in [50.0, 150.0, 250.0] {
                let obj = path_object(&doc, &[pos2(10.0, y), pos2(390.0, y)], false, Some(([0, 0, 0], 1.0)), None).unwrap();
                page.objects_mut().add_path_object(obj).unwrap();
            }
            page.apply_matrix_with_clip(PdfMatrix::IDENTITY, PdfRect::new(PdfPoints::new(0.0), PdfPoints::new(x), PdfPoints::new(300.0), PdfPoints::new(x + 200.0))).unwrap();
        }
        doc.save_to_file(&f("clips.pdf")).unwrap();
        drop(doc);
        export(pdfium, &f("clips.pdf"), None, &f("clips_out.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        let mut doc = pdfium.load_pdf_from_file(&f("clips_out.pdf"), None).unwrap();
        let again = pdfium.load_pdf_from_file(&f("clips_out.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&again, 0, 2).unwrap();
        drop(again);
        doc.pages().get(0).unwrap().delete().unwrap();
        doc.save_to_file(&f("clips_swapped.pdf")).unwrap();
        drop(doc);
        let c = carried(&f("clips_swapped.pdf"));
        assert_eq!(c.scales.iter().map(|s| (s.page, s.label.as_str())).collect::<Vec<_>>(), [(1, "a"), (0, "b")]);

        // CAD sheets drawn inside a form each, the same size, swapped: told by what's inside.
        let mut drawn = pdfium.create_new_pdf().unwrap();
        for y in [100.0, 200.0] {
            let mut page = drawn.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(300.0))).unwrap();
            page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
            for x in [50.0, 150.0] {
                let obj = path_object(&drawn, &[pos2(x, y), pos2(x + 20.0, y)], false, Some(([0, 0, 0], 1.0)), None).unwrap();
                page.objects_mut().add_path_object(obj).unwrap();
            }
            // A frame, so each form spans the same box.
            let frame = path_object(&drawn, &[pos2(1.0, 1.0), pos2(399.0, 1.0), pos2(399.0, 299.0), pos2(1.0, 299.0)], true, Some(([0, 0, 0], 1.0)), None).unwrap();
            page.objects_mut().add_path_object(frame).unwrap();
            page.regenerate_content().unwrap();
        }
        let sheets: Vec<PdfPage> = drawn.pages().iter().collect();
        let mut forms = pdfium.create_new_pdf().unwrap();
        for from in &sheets {
            let form = from.objects().copy_into_x_object_form_object(&mut forms).unwrap();
            let mut page = forms.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(300.0))).unwrap();
            page.objects_mut().add_object(form).unwrap();
        }
        forms.save_to_file(&f("forms.pdf")).unwrap();
        drop(forms);
        drop(sheets);
        drop(drawn);
        export(pdfium, &f("forms.pdf"), None, &f("forms_out.pdf"), &[], &HashMap::new(), ExportMode::Editable, "test", &scales).unwrap();
        assert_eq!(carried(&f("forms_out.pdf")).scales, scales);
        let mut doc = pdfium.load_pdf_from_file(&f("forms_out.pdf"), None).unwrap();
        let again = pdfium.load_pdf_from_file(&f("forms_out.pdf"), None).unwrap();
        doc.pages_mut().copy_page_from_document(&again, 0, 2).unwrap();
        drop(again);
        doc.pages().get(0).unwrap().delete().unwrap();
        doc.save_to_file(&f("forms_swapped.pdf")).unwrap();
        drop(doc);
        let c = carried(&f("forms_swapped.pdf"));
        assert_eq!(c.scales.iter().map(|s| (s.page, s.label.as_str())).collect::<Vec<_>>(), [(1, "a"), (0, "b")]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Stamps land in place on rotated pages, keep their transparency (the
    /// highlight shows through), stay upright, and the file stays small.
    #[test]
    fn export_images_with_alpha_and_orientation() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test3-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        let mut doc = pdfium.create_new_pdf().unwrap();
        for r in [PdfPageRenderRotation::None, PdfPageRenderRotation::Degrees90] {
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
            page.set_rotation(r);
        }
        doc.save_to_file(&src).unwrap();
        drop(doc);

        // 200x100 px: top half opaque blue, bottom half transparent.
        let img = image::RgbaImage::from_fn(200, 100, |_, y| if y < 50 { image::Rgba([0, 0, 255, 255]) } else { image::Rgba([0, 0, 0, 0]) });
        let images = HashMap::from([("ab.png".to_string(), img)]);
        let rect = Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 200.0));
        let mut annots = Vec::new();
        for p in 0..2 {
            annots.push(annot(p, Kind::Highlight { rect }));
            annots.push(annot(p, Kind::Image { rect, image: "ab.png".into(), name: "Seal".into() }));
        }
        for mode in [ExportMode::Flatten, ExportMode::Editable] {
            export(pdfium, &src, None, &out, &annots, &images, mode, "test", &[]).unwrap();
            let size = std::fs::metadata(&out).unwrap().len();
            assert!(size < 40_000, "{mode:?}: image stored uncompressed? {size} bytes");
            let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
            for p in 0..2 {
                let page = doc.pages().get(p as PdfPageIndex).unwrap();
                if mode == ExportMode::Editable {
                    let contents: Vec<_> = page.annotations().iter().filter_map(|a| a.contents()).collect();
                    assert!(contents.iter().any(|c| c == "Seal"), "{contents:?}");
                }
                let (w, h) = (page.width().value.round() as usize, page.height().value.round() as usize);
                let img = render_region(&doc, p, 1.0, [0, 0], [w, h]).unwrap();
                let px = |x: usize, y: usize| img.pixels[y * w + x];
                let top = px(200, 125);
                assert!(top.b() > 200 && top.r() < 60 && top.g() < 60, "{mode:?} page {p}: opaque top half {top:?}");
                let bottom = px(200, 175);
                assert!(bottom.r() > 200 && bottom.g() < 230 && bottom.b() < 230, "{mode:?} page {p}: highlight shows through {bottom:?}");
                assert!(px(200, 250).g() > 245, "{mode:?} page {p}: nothing outside");
            }
        }
        let missing = annot(0, Kind::Image { rect, image: "ab.png".into(), name: "Seal".into() });
        assert!(export(pdfium, &src, None, &out, &[missing], &HashMap::new(), ExportMode::Flatten, "test", &[]).is_err(), "missing image must fail");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A photo (no transparency) is embedded as a JPEG at up to 300 dpi: a
    /// fraction of the size, the right way up and in the right colors.
    #[test]
    fn export_photos_compactly() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test9-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        let mut doc = pdfium.create_new_pdf().unwrap();
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(612.0), PdfPoints::new(792.0))).unwrap();
        doc.save_to_file(&src).unwrap();
        drop(doc);
        // A 3000x2000 photo: blue sky over green grass, a little grain.
        let mut seed = 7u32;
        let photo = image::RgbaImage::from_fn(3000, 2000, |_, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = (seed >> 28) as u8;
            if y < 1000 { image::Rgba([60 + n, 120 + n, 230, 255]) } else { image::Rgba([40 + n, 160 + n, 50, 255]) }
        });
        let images = HashMap::from([("photo.jpg".to_string(), photo)]);
        let rect = Rect::from_min_max(pos2(50.0, 100.0), pos2(350.0, 300.0));
        let a = annot(0, Kind::Image { rect, image: "photo.jpg".into(), name: "Site photo".into() });
        export(pdfium, &src, None, &out, &[a], &images, ExportMode::Flatten, "test", &[]).unwrap();
        let size = std::fs::metadata(&out).unwrap().len();
        assert!(size < 400_000, "a photo stored as pixels? {size} bytes");
        let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let obj = page.objects().iter().find_map(|o| o.as_image_object().map(|i| (i.width().unwrap(), i.filters().iter().map(|f| f.name().to_string()).collect::<Vec<_>>()))).unwrap();
        assert_eq!(obj.0, 1250, "300 dpi over its 300 points");
        assert!(obj.1.iter().any(|f| f == "DCTDecode"), "{:?}", obj.1);
        let img = render_region(&doc, 0, 1.0, [0, 0], [612, 792]).unwrap();
        let px = |x: usize, y: usize| img.pixels[y * 612 + x];
        assert!(px(200, 150).b() > 200 && px(200, 150).g() < 160, "sky at the top: {:?}", px(200, 150));
        assert!(px(200, 260).g() > 140 && px(200, 260).b() < 90, "grass below: {:?}", px(200, 260));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A smaller copy brings a big scan down to 200 dpi as a JPEG, keeps what's
    /// drawn over it on top, and leaves small and transparent images alone.
    #[test]
    fn smaller_copies_recompress_big_scans() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test10-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("scan.pdf"), dir.join("scan_smaller.pdf"));
        let mut doc = pdfium.create_new_pdf().unwrap();
        let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(612.0), PdfPoints::new(792.0))).unwrap();
        // A 400 dpi gray "scan" over most of the page.
        let mut seed = 3u32;
        let scan = image::RgbaImage::from_fn(2400, 3000, |x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let v = 200 + ((x / 40 + y / 40) % 2) as u8 * 40 + (seed >> 29) as u8;
            image::Rgba([v, v, v, 255])
        });
        let mut obj = PdfPageImageObject::new(&doc, &image::DynamicImage::ImageRgba8(scan)).unwrap();
        obj.apply_matrix(PdfMatrix::new(432.0, 0.0, 0.0, 540.0, 90.0, 126.0)).unwrap();
        page.objects_mut().add_image_object(obj).unwrap();
        // A small logo, and a transparent seal: both left as they are.
        let logo = image::RgbaImage::from_pixel(100, 100, image::Rgba([200, 0, 0, 255]));
        let mut obj = PdfPageImageObject::new(&doc, &image::DynamicImage::ImageRgba8(logo)).unwrap();
        obj.apply_matrix(PdfMatrix::new(36.0, 0.0, 0.0, 36.0, 20.0, 740.0)).unwrap();
        page.objects_mut().add_image_object(obj).unwrap();
        let seal = image::RgbaImage::from_fn(800, 800, |x, _| image::Rgba([0, 0, 200, if x < 400 { 255 } else { 0 }]));
        let mut obj = PdfPageImageObject::new(&doc, &image::DynamicImage::ImageRgba8(seal)).unwrap();
        obj.apply_matrix(PdfMatrix::new(144.0, 0.0, 0.0, 144.0, 400.0, 20.0)).unwrap();
        page.objects_mut().add_image_object(obj).unwrap();
        // A red line drawn over the scan.
        page.objects_mut().create_path_object_line(PdfPoints::new(100.0), PdfPoints::new(400.0), PdfPoints::new(500.0), PdfPoints::new(400.0), PdfColor::new(255, 0, 0, 255), PdfPoints::new(4.0)).unwrap();
        drop(page);
        doc.save_to_file(&src).unwrap();
        drop(doc);

        let r = shrink(pdfium, &src, None, &out, SHRINK_DPI).unwrap();
        assert_eq!((r.recompressed, r.kept), (1, 2), "{r:?}");
        assert!(r.after * 4 < r.before, "{r:?}");
        assert!(r.check_pages.is_empty(), "{r:?}");
        let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let widths: Vec<u32> = page.objects().iter().filter_map(|o| o.as_image_object().map(|i| i.width().unwrap() as u32)).collect();
        assert!(widths.contains(&1200) && widths.contains(&100) && widths.contains(&800), "{widths:?}");
        let img = render_region(&doc, 0, 1.0, [0, 0], [612, 792]).unwrap();
        let px = |x: usize, y: usize| img.pixels[y * 612 + x];
        assert!(px(300, 392).r() > 200 && px(300, 392).g() < 80, "the line stays on top of the scan: {:?}", px(300, 392));
        assert!(px(300, 300).r() > 180 && px(300, 300).r() == px(300, 300).b(), "the scan, gray: {:?}", px(300, 300));
        // Nothing worth doing: an honest report, and still a copy.
        let again = dir.join("again.pdf");
        let r = shrink(pdfium, &out, None, &again, SHRINK_DPI).unwrap();
        assert_eq!(r.recompressed, 0);
        assert_eq!(std::fs::read(&again).unwrap(), std::fs::read(&out).unwrap(), "never bigger: the original as it was");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Images whose look depends on more than their pixels and placement are
    /// left as they are: a clip that cuts them, or a blend mode. A clip that
    /// only takes in the whole image (CAD's viewports) doesn't stop it.
    #[test]
    fn smaller_copies_keep_clipped_and_blended_images() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test11-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("clipped.pdf"), dir.join("clipped_smaller.pdf"));
        // A 400 dpi gray scan, stored as a fine JPEG (one of its own on each page).
        let scan = |mut seed: u32| {
            let img = image::GrayImage::from_fn(2400, 3000, |x, y| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                image::Luma([200 + ((x / 40 + y / 40) % 2) as u8 * 40 + (seed >> 29) as u8])
            });
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95).encode_image(&img).unwrap();
            jpeg
        };
        // Three pages showing one: clipped to a box around it, clipped short, multiplied.
        let place = "q 432 0 0 540 90 126 cm /Im0 Do Q";
        let contents = [format!("q 80 116 452 560 re W n {place} Q"), format!("q 90 126 200 200 re W n {place} Q"), format!("q /GS0 gs {place} Q")];
        let mut objs: Vec<Vec<u8>> = vec![b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(), b"<< /Type /Pages /Kids [3 0 R 5 0 R 7 0 R] /Count 3 >>".to_vec()];
        for (i, c) in contents.iter().enumerate() {
            objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Im0 {} 0 R >> /ExtGState << /GS0 12 0 R >> >> /Contents {} 0 R >>", 9 + i, 4 + 2 * i).into_bytes());
            objs.push([format!("<< /Length {} >>\nstream\n", c.len()).into_bytes(), c.clone().into_bytes(), b"\nendstream".to_vec()].concat());
        }
        for seed in 1..=3 {
            let jpeg = scan(seed);
            objs.push([format!("<< /Type /XObject /Subtype /Image /Width 2400 /Height 3000 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n", jpeg.len()).into_bytes(), jpeg, b"\nendstream".to_vec()].concat());
        }
        objs.push(b"<< /Type /ExtGState /BM /Multiply >>".to_vec());
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend(format!("{} 0 obj\n", i + 1).into_bytes());
            pdf.extend(o);
            pdf.extend(b"\nendobj\n");
        }
        let xref = pdf.len();
        pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).into_bytes());
        for o in offsets {
            pdf.extend(format!("{o:010} 00000 n \n").into_bytes());
        }
        pdf.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).into_bytes());
        std::fs::write(&src, pdf).unwrap();

        let r = shrink(pdfium, &src, None, &out, SHRINK_DPI).unwrap();
        assert_eq!((r.recompressed, r.kept), (1, 2), "{r:?}");
        assert!(r.check_pages.is_empty(), "{r:?}");
        let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
        let widths: Vec<u32> = doc.pages().iter().map(|p| p.objects().iter().find_map(|o| o.as_image_object().map(|i| i.width().unwrap() as u32)).unwrap()).collect();
        assert_eq!(widths, [1200, 2400, 2400]);
        // The clip short still cuts: white beyond it.
        let img = render_region(&doc, 1, 1.0, [0, 0], [612, 792]).unwrap();
        assert_eq!(img.pixels[(792 - 500) * 612 + 400], egui::Color32::WHITE);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rectangles_around_images() {
        let b = [10.0, 10.0, 20.0, 20.0];
        let sq = [(0.0, 0.0), (30.0, 0.0), (30.0, 30.0), (0.0, 30.0)];
        assert!(rect_around(&sq, b));
        assert!(rect_around(&[sq[0], sq[1], sq[2], sq[3], sq[0]], b), "closed back to the start");
        assert!(!rect_around(&sq, [10.0, 10.0, 40.0, 20.0]), "cuts it");
        assert!(!rect_around(&[sq[0], sq[2], sq[1], sq[3]], b), "a bow tie");
        assert!(!rect_around(&[sq[0], sq[1], sq[0], sq[3]], b), "folded back on itself");
        assert!(!rect_around(&[(0.0, 0.0), (30.0, 0.0), (30.0, 30.0)], b), "a triangle");
        assert!(!rect_around(&[(15.0, 0.0), (30.0, 15.0), (15.0, 30.0), (0.0, 15.0)], b), "a diamond");
    }

    /// An L-shaped area exports filled inside the L only, with its value text,
    /// and a length with its ticks: measurements go through prims like any markup.
    #[test]
    fn export_measurements() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test4-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        let mut doc = pdfium.create_new_pdf().unwrap();
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        doc.save_to_file(&src).unwrap();
        drop(doc);
        let l = vec![pos2(50.0, 50.0), pos2(350.0, 50.0), pos2(350.0, 150.0), pos2(150.0, 150.0), pos2(150.0, 350.0), pos2(50.0, 350.0)];
        let mut annots = vec![
            annot(0, Kind::Measure { pts: l, area: true, name: "Roof A".into(), value: String::new(), typed: None, size: 10.0 }),
            annot(0, Kind::Measure { pts: vec![pos2(50.0, 500.0), pos2(350.0, 500.0)], area: false, name: String::new(), value: String::new(), typed: None, size: 10.0 }),
        ];
        let scales = vec![crate::measure::Scale::from_ratio(0, None, 48.0, "1/4\" = 1'-0\"")];
        crate::measure::relabel(&mut annots, &scales, crate::measure::Units::Imperial);
        export(pdfium, &src, None, &out, &annots, &HashMap::new(), ExportMode::Flatten, "test", &[]).unwrap();
        let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let text = page.text().unwrap().all();
        assert!(text.contains("Roof A: 154.32 sf") && text.contains("16'-8\""), "{text:?}");
        let img = render_region(&doc, 0, 1.0, [0, 0], [400, 600]).unwrap();
        let px = |x: usize, y: usize| img.pixels[y * 400 + x];
        assert!(px(300, 100).g() < 245, "inside the L's arm is tinted: {:?}", px(300, 100));
        assert!(px(300, 300).r() > 250 && px(300, 300).g() > 250, "the notch stays white: {:?}", px(300, 300));
        assert!(px(50, 492).g() < 200, "end tick: {:?}", px(50, 492));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A filled cloud exports its fill out into the scallops; an open polyline has none.
    #[test]
    fn export_fills_and_polylines() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test5-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        let mut doc = pdfium.create_new_pdf().unwrap();
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        doc.save_to_file(&src).unwrap();
        drop(doc);
        let mut cloud = annot(0, Kind::Cloud { rect: egui::Rect::from_min_max(pos2(50.0, 50.0), pos2(350.0, 250.0)) });
        cloud.style.fill = Some(crate::annot::Fill { color: [0, 0, 255], alpha: 255 });
        let poly = annot(0, Kind::Poly { pts: vec![pos2(50.0, 400.0), pos2(350.0, 400.0), pos2(200.0, 550.0)], closed: false });
        let mut hatched = annot(0, Kind::Rect { rect: egui::Rect::from_min_max(pos2(20.0, 280.0), pos2(380.0, 380.0)) });
        hatched.style.hatch = Some(crate::patterns::HatchFill { pattern: std::sync::Arc::new(crate::patterns::builtin_hatches()[2].clone()), scale: 1.0 });
        export(pdfium, &src, None, &out, &[cloud, poly, hatched], &HashMap::new(), ExportMode::Flatten, "test", &[]).unwrap();
        let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
        let img = render_region(&doc, 0, 1.0, [0, 0], [400, 600]).unwrap();
        let px = |x: usize, y: usize| img.pixels[y * 400 + x];
        assert!(px(200, 150).b() > 200 && px(200, 150).r() < 50, "inside is blue: {:?}", px(200, 150));
        assert!(px(200, 410).r() > 250 && px(200, 410).b() > 250, "an open polyline isn't filled: {:?}", px(200, 410));
        assert!(px(200, 400).g() < 200, "its first segment is drawn: {:?}", px(200, 400));
        // Horizontal hatch lines every 8 points from the top of the rectangle: dark at 284, light at 288.
        assert!(px(200, 284).g() < 200 && px(200, 288).g() > 230, "{:?} {:?}", px(200, 284), px(200, 288));
        let page = doc.pages().get(0).unwrap();
        assert!(page.objects().len() < 20, "the hatch is one path, not hundreds: {}", page.objects().len());
        drop(page);
        drop(doc);
        // A long dotted line: one path object too, and quick.
        let mut dotted = annot(0, Kind::Poly { pts: (0..400).map(|i| pos2(10.0 + (i % 20) as f32 * 19.0, 10.0 + (i / 20) as f32 * 29.0)).collect(), closed: false });
        dotted.style.line = Some(std::sync::Arc::new(crate::patterns::builtin_line_types()[1].clone()));
        assert!(dotted.prims().len() > 2000, "{}", dotted.prims().len());
        let t = std::time::Instant::now();
        export(pdfium, &src, None, &out, &[dotted], &HashMap::new(), ExportMode::Flatten, "test", &[]).unwrap();
        assert!(t.elapsed().as_secs_f32() < 2.0, "{:?}", t.elapsed());
        let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
        assert!(doc.pages().get(0).unwrap().objects().len() < 5);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Sizes read from the page tree match the loaded pages', /Rotate and CropBox included.
    #[test]
    fn page_sizes_match_loaded_pages() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test8-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.pdf");
        let mut doc = pdfium.create_new_pdf().unwrap();
        for (i, r) in [PdfPageRenderRotation::None, PdfPageRenderRotation::Degrees90, PdfPageRenderRotation::Degrees270].into_iter().enumerate() {
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0 + i as f32), PdfPoints::new(600.0))).unwrap();
            page.set_rotation(r);
            if i == 2 {
                page.boundaries_mut().set_crop(PdfRect::new(PdfPoints::new(50.0), PdfPoints::new(30.0), PdfPoints::new(560.0), PdfPoints::new(380.0))).unwrap();
            }
        }
        doc.save_to_file(&src).unwrap();
        drop(doc);
        let doc = pdfium.load_pdf_from_file(&src, None).unwrap();
        let loaded: Vec<Vec2> = doc.pages().iter().map(|p| vec2(p.width().value, p.height().value)).collect();
        assert_eq!(page_sizes(&doc).unwrap(), loaded);
        assert_eq!(loaded[1], vec2(600.0, 401.0), "rotated a quarter turn: width and height swap");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Rendered rows (padded or not) become opaque pixels as they were; a
    /// thumbnail shrunk from a render averages what it covers.
    #[test]
    fn rendered_pixels_and_shrunk_thumbnails() {
        // 2x2 pixels in rows padded to 12 bytes.
        let raw = [10, 20, 30, 0, 40, 50, 60, 128, 9, 9, 9, 9, 70, 80, 90, 255, 1, 2, 3, 4, 9, 9, 9, 9];
        let img = opaque_image(&raw, [2, 2]);
        assert_eq!(img.pixels, [egui::Color32::from_rgb(10, 20, 30), egui::Color32::from_rgb(40, 50, 60), egui::Color32::from_rgb(70, 80, 90), egui::Color32::from_rgb(1, 2, 3)]);
        // A one-pixel line on white shrinks to a clear gray line, not to nothing;
        // black and white stripes to a dark gray; a white page stays white.
        let line = egui::ColorImage::new([80, 80], (0..80 * 80).map(|i| if i % 80 == 33 { egui::Color32::BLACK } else { egui::Color32::WHITE }).collect());
        let t = shrink_image(&line, [8, 8]);
        assert!(t.pixels[3].r() < 140 && t.pixels[2].r() == 255 && t.pixels[4].r() == 255, "{:?}", &t.pixels[..8]);
        let stripes = egui::ColorImage::new([64, 64], (0..64 * 64).map(|i| if i % 2 == 0 { egui::Color32::BLACK } else { egui::Color32::WHITE }).collect());
        let t = shrink_image(&stripes, [8, 8]);
        assert!(t.pixels.iter().all(|c| (55..=70).contains(&c.r())), "{:?}", t.pixels[0]);
        let white = shrink_image(&egui::ColorImage::filled([300, 200], egui::Color32::WHITE), [42, 28]);
        assert!(white.pixels.iter().all(|c| *c == egui::Color32::WHITE) && white.size == [42, 28]);
        assert_eq!(thumb_size(vec2(2592.0, 1728.0)).1, [420, 280]);
    }

    /// A snapshot is the sheet with its flattened markups (erasing included) and
    /// the PDF's own comments (a Revu markup is part of what's seen), clear outside
    /// its outline, and never touches the document shown.
    #[test]
    fn snapshots_take_the_sheet_its_flattened_markups_and_its_comments() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let mk = |kind: Kind, style: crate::annot::Style| Annot { id: 1, page: 0, color: [0, 0, 0], width: 2.0, kind, wrap_w: None, group: None, info: Default::default(), style };
        let filled = |r: Rect| {
            let mut a = mk(Kind::Rect { rect: r }, crate::annot::Style { flat: true, ..Default::default() });
            a.style.fill = Some(crate::annot::Fill { color: [0, 0, 0], alpha: 255 });
            a
        };
        // Another program's comment on the right half: a filled black box drawn in an annotation.
        let bytes = {
            let mut doc = pdfium.create_new_pdf().unwrap();
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(200.0), PdfPoints::new(100.0))).unwrap();
            let m = ViewToUser::for_page(&page).unwrap();
            let comment = filled(Rect::from_min_max(pos2(120.0, 20.0), pos2(180.0, 80.0)));
            let mut stamp = page.annotations_mut().create_stamp_annotation().unwrap();
            stamp.set_bounds(stamp_bounds(&comment, &m)).unwrap();
            let mut fonts = TextFonts::for_doc(&mut doc);
            let empty = HashMap::new();
            let mut images = Images { src: &empty, scaled: HashMap::new(), opaque: HashMap::new() };
            emit_prims(&mut doc, stamp.objects_mut(), &m, comment.prims(), &mut fonts, &mut images).unwrap();
            drop(page);
            doc.save_to_bytes().unwrap()
        };
        let doc = pdfium.load_pdf_from_byte_slice(&bytes, None).unwrap();
        // A filled black box on the left, flattened; half of it erased.
        let boxed = filled(Rect::from_min_max(pos2(10.0, 10.0), pos2(90.0, 90.0)));
        let erase = mk(Kind::Poly { pts: crate::annot::rect_pts(Rect::from_min_max(pos2(50.0, 0.0), pos2(100.0, 100.0))), closed: true }, crate::annot::Style { flat: true, erase: true, ..Default::default() });
        // Drawn on the document opened again, as the worker does.
        let again = pdfium.load_pdf_from_byte_slice(&bytes, None).unwrap();
        let flat = page_with_flat((again, 0), &[boxed, erase]).unwrap();
        // A triangle over the left half of the page.
        let outline = [pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(0.0, 100.0)];
        let (img, size) = snapshot(&flat.page, &outline, 1.0).unwrap();
        assert_eq!(img.size, [100, 100]);
        assert!((size - vec2(100.0, 100.0)).length() < 0.01);
        let px = |x: usize, y: usize| img.pixels[y * 100 + x];
        assert_eq!(px(20, 20), egui::Color32::BLACK, "the flattened box");
        assert_eq!(px(60, 20), egui::Color32::WHITE, "erased");
        assert_eq!(px(5, 5).a(), 255, "inside the outline");
        assert_eq!(px(90, 90), egui::Color32::TRANSPARENT, "outside the outline");
        // The comment is in a snapshot of its half, with flattened markups on the page or without.
        let right = [pos2(100.0, 0.0), pos2(200.0, 0.0), pos2(200.0, 100.0), pos2(100.0, 100.0)];
        let page = doc.pages().get(0).unwrap();
        for p in [&flat.page, &page] {
            let (img, _) = snapshot(p, &right, 1.0).unwrap();
            assert_eq!(img.pixels[50 * 100 + 50], egui::Color32::BLACK, "the comment");
            assert_eq!(img.pixels[50 * 100 + 5], egui::Color32::WHITE, "the sheet beside it");
        }
        // The document itself has nothing added.
        assert_eq!(page.objects().len(), 0);
    }

    /// A search takes turns with thumbnails, behind base renders; a stale one is dropped.
    #[test]
    fn searches_share_the_worker() {
        let keep = Mutex::new(Keep { base: HashSet::from([(1, 0)]), thumbs: HashSet::from([1, 2]), thumbs_generation: 1, search: 7, ..Default::default() });
        let thumb = |page| Req::Render { generation: 1, view: 0, page, scale: 0.1, origin: [0, 0], size: [10, 10], layer: Layer::Thumb, flat: Vec::new(), flat_key: 0 };
        let search = |id| Req::Search { generation: 1, id, pages: VecDeque::from([0, 1, 2]), query: "x".into() };
        let mut q = VecDeque::from([search(6), thumb(1), thumb(2), search(7), Req::Render { generation: 1, view: 1, page: 0, scale: 1.0, origin: [0, 0], size: [10, 10], layer: Layer::Base, flat: Vec::new(), flat_key: 0 }]);
        let mut turn = false;
        let mut order = Vec::new();
        while let Some(r) = next_request(&mut q, &keep, &mut turn) {
            order.push(match r {
                Req::Render { layer: Layer::Base, .. } => "base".to_string(),
                Req::Render { page, .. } => format!("thumb{page}"),
                Req::Search { id, .. } => format!("search{id}"),
                _ => "?".into(),
            });
        }
        assert_eq!(order, ["base", "thumb1", "search7", "thumb2"]);
    }

    /// Bold and italic notes export in Helvetica-Bold / -Oblique.
    #[test]
    fn export_bold_and_italic_fonts() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test6-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        let mut doc = pdfium.create_new_pdf().unwrap();
        doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        doc.save_to_file(&src).unwrap();
        drop(doc);
        let mut b = annot(0, Kind::Text { pos: pos2(40.0, 40.0), box_w: 300.0, text: "Bold note".into(), size: 14.0 });
        b.style.bold = true;
        let mut i = annot(0, Kind::Text { pos: pos2(40.0, 140.0), box_w: 300.0, text: "Italic note".into(), size: 14.0 });
        i.style.italic = true;
        export(pdfium, &src, None, &out, &[b, i], &HashMap::new(), ExportMode::Flatten, "test", &[]).unwrap();
        let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let fonts: Vec<String> = page.objects().iter().filter_map(|o| o.as_text_object().map(|t| t.font().name())).collect();
        assert!(fonts.iter().any(|f| f.contains("Bold")) && fonts.iter().any(|f| f.contains("Oblique")), "{fonts:?}");
        drop(page);
        drop(doc);
        // One word bold: that word in Helvetica-Bold, the rest plain.
        let mut w = annot(0, Kind::Text { pos: pos2(40.0, 40.0), box_w: 300.0, text: "Seal the sill".into(), size: 14.0 });
        let mut f = vec![crate::annot::Fmt::default(); 13];
        f[5..8].iter_mut().for_each(|x| x.bold = true);
        w.style.set_fmts(&f);
        export(pdfium, &src, None, &out, &[w], &HashMap::new(), ExportMode::Flatten, "test", &[]).unwrap();
        let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let runs: Vec<(String, String)> = page.objects().iter().filter_map(|o| o.as_text_object().map(|t| (t.text(), t.font().name()))).collect();
        assert!(runs.iter().any(|(t, f)| t.trim() == "the" && f.contains("Bold")), "{runs:?}");
        assert!(runs.iter().any(|(t, f)| t.contains("Seal") && !f.contains("Bold")), "{runs:?}");
        assert!(page.text().unwrap().all().contains("Seal the sill"), "reads as one line: {:?}", page.text().unwrap().all());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A new blank document has the pages asked for, at the size asked for.
    #[test]
    fn creates_blank_documents() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test7-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("blank.pdf");
        create_blank(pdfium, &path, vec2(1224.0, 792.0), 3).unwrap();
        let doc = pdfium.load_pdf_from_file(&path, None).unwrap();
        assert_eq!(doc.pages().len(), 3);
        let p = doc.pages().get(2).unwrap();
        assert_eq!((p.width().value, p.height().value), (1224.0, 792.0));
        assert!(std::fs::read_dir(&dir).unwrap().count() == 1, "no temporary file left");
        assert!(create_blank(pdfium, &path, vec2(612.0, 792.0), 1).unwrap_err().to_string().contains("already exists"), "never replaces a file");
        assert_eq!(pdfium.load_pdf_from_file(&path, None).unwrap().pages().len(), 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Search finds text case-insensitively and reports its box in view points.
    #[test]
    fn search_finds_text_in_view_coordinates() {
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let mut doc = pdfium.create_new_pdf().unwrap();
        let font = doc.fonts_mut().helvetica();
        let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(400.0), PdfPoints::new(600.0))).unwrap();
        // Baseline 100 points up from the bottom: 500 down in view points.
        page.objects_mut().create_text_object(PdfPoints::new(50.0), PdfPoints::new(100.0), "Check the SILL flashing; sill pan", font, PdfPoints::new(12.0)).unwrap();
        let (hits, more) = crate::pdf::search_page(&page, "sill").unwrap();
        assert!(!more);
        assert_eq!(hits.len(), 2);
        let r = hits[0][0];
        assert!(r.min.y > 485.0 && r.max.y < 502.0 && r.min.x > 50.0, "{r:?}");
        assert!(crate::pdf::search_page(&page, "  ").unwrap().0.is_empty());
        // Its characters, for highlighting text: in order, on that line.
        let chars = crate::pdf::chars(&page).unwrap();
        let text: String = chars.iter().map(|c| c.0).collect();
        assert_eq!(text, "Check the SILL flashing; sill pan");
        assert!(chars.iter().all(|(_, r)| r.min.y > 480.0 && r.max.y < 505.0), "{chars:?}");
        assert!(chars.windows(2).all(|w| w[1].1.min.x >= w[0].1.min.x));
        assert_eq!(crate::pdf::text_lines(&chars, 0, chars.len() - 1).len(), 1);
    }

    /// Page with an inherited MediaBox and a visible, non-printing annotation:
    /// export must keep the page size and leave the annotation visible.
    #[test]
    fn export_preserves_inherited_boxes_and_visible_annotations() {
        let stream = b"1 0 0 rg 0 0 100 50 re f";
        let objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 1000 1400] >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Resources << >> /Annots [4 0 R] >>".to_vec(),
            b"<< /Type /Annot /Subtype /Square /Rect [40 50 140 100] /F 0 /AP << /N 5 0 R >> >>".to_vec(),
            [format!("<< /Type /XObject /Subtype /Form /BBox [0 0 100 50] /Resources << >> /Length {} >>\nstream\n", stream.len()).as_bytes(), stream, b"\nendstream"].concat(),
        ];
        let mut data = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(data.len());
            data.extend(format!("{} 0 obj\n", i + 1).as_bytes());
            data.extend(o);
            data.extend(b"\nendobj\n");
        }
        let xref = data.len();
        data.extend(b"xref\n0 6\n0000000000 65535 f \n");
        for o in offsets {
            data.extend(format!("{o:010} 00000 n \n").as_bytes());
        }
        data.extend(format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF").as_bytes());

        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let dir = std::env::temp_dir().join(format!("greenline-test2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        std::fs::write(&src, &data).unwrap();
        let note = annot(0, Kind::Text { pos: pos2(300.0, 300.0), box_w: 400.0, text: "Δ ≥ 5\u{a0}mm, ⌀ 25 ☐ ok".into(), size: 20.0 });
        assert_eq!(export(pdfium, &src, None, &out, &[note], &HashMap::new(), ExportMode::Flatten, "test", &[]).unwrap().missing, 0);

        let doc = pdfium.load_pdf_from_file(&out, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        assert_eq!((page.width().value, page.height().value), (1000.0, 1400.0));
        assert_eq!(page.annotations().len(), 1);
        let text = page.text().unwrap().all();
        assert!(["Δ", "≥", "5 mm", "Ø", "☐", "ok"].iter().all(|t| text.contains(t)), "{text:?}");
        let img = render_region(&doc, 0, 1.0, [0, 0], [1000, 1400]).unwrap();
        // Square appearance: user (40..140, 50..100) => view y = 1400 - user y.
        let c = img.pixels[1325 * 1000 + 90];
        assert!(c.r() > 200 && c.g() < 50, "existing annotation missing: {c:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The canvas's renders with flattened markups on the sheet: an erased area
    /// whites out the sheet but not the PDF's own comment over it, as in an
    /// export; a layer switched off stays hidden and a form field stays drawn;
    /// and nothing stays on the page after.
    #[test]
    fn renders_put_erasures_under_the_pdfs_own_comments() {
        // A black block of sheet (view 0..300 x 0..200) with a red square comment over part of it (view 40..140 x 50..100),
        // a green block on a layer that's off (view 600..700 x 1300..1400) and a blue form field (view 800..900 x 50..100).
        let content = b"0 0 0 rg 0 1200 300 200 re f /OC /oc1 BDC 0 1 0 rg 600 0 100 100 re f EMC";
        let ap = b"1 0 0 rg 0 0 100 50 re f";
        let field = b"0 0 1 rg 0 0 100 50 re f";
        let form = |body: &[u8]| [format!("<< /Type /XObject /Subtype /Form /BBox [0 0 100 50] /Resources << >> /Length {} >>\nstream\n", body.len()).as_bytes(), body, b"\nendstream"].concat();
        let objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [7 0 R] /D << /OFF [7 0 R] >> >> /AcroForm << /Fields [8 0 R] >> >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 1000 1400] >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Resources << /Properties << /oc1 7 0 R >> >> /Contents 6 0 R /Annots [4 0 R 8 0 R] >>".to_vec(),
            b"<< /Type /Annot /Subtype /Square /Rect [40 1300 140 1350] /F 4 /AP << /N 5 0 R >> >>".to_vec(),
            form(ap),
            [format!("<< /Length {} >>\nstream\n", content.len()).as_bytes(), content, b"\nendstream"].concat(),
            b"<< /Type /OCG /Name (Hidden) >>".to_vec(),
            b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (field) /V (Filled) /Rect [800 1300 900 1350] /P 3 0 R /F 4 /AP << /N 9 0 R >> >>".to_vec(),
            form(field),
        ];
        let mut data = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(data.len());
            data.extend(format!("{} 0 obj\n", i + 1).as_bytes());
            data.extend(o);
            data.extend(b"\nendobj\n");
        }
        let xref = data.len();
        data.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offsets {
            data.extend(format!("{o:010} 00000 n \n").as_bytes());
        }
        data.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF", objs.len() + 1).as_bytes());

        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let load = || pdfium.load_pdf_from_byte_slice(&data, None).map_err(|e| anyhow::anyhow!("{e:?}"));
        let open = || load().map(|d| (d, 0));
        let doc = load().unwrap();
        let page = doc.pages().get(0).unwrap();
        let mut erase = annot(0, Kind::Poly { pts: vec![pos2(0.0, 0.0), pos2(300.0, 0.0), pos2(300.0, 200.0), pos2(0.0, 200.0)], closed: true });
        erase.style.flat = true;
        erase.style.erase = true;
        let at = |img: &egui::ColorImage, x: usize, y: usize| img.pixels[y * 1000 + x];
        let objects = page.objects().len();
        let plain = render_page_region(&page, 1.0, [0, 0], [1000, 1400]).unwrap();
        assert_eq!(at(&plain, 200, 150), egui::Color32::BLACK, "the sheet");
        assert!(at(&plain, 90, 75).r() > 200 && at(&plain, 90, 75).g() < 50, "the comment");
        assert_eq!(at(&plain, 650, 1350), egui::Color32::WHITE, "the hidden layer");
        let blue = |c: egui::Color32| c.b() > 200 && c.r() < 50 && c.g() < 50;
        assert!(blue(at(&plain, 850, 75)), "the form field: {:?}", at(&plain, 850, 75));
        let mut flat_pages = FlatPages::default();
        // A picture that can't be read is left out; the rest still drawn.
        let gone = annot(0, Kind::Image { rect: Rect::from_min_size(pos2(500.0, 500.0), vec2(50.0, 50.0)), image: "no-such-picture.png".into(), name: "Gone".into() });
        let flat = [erase.clone(), Annot { info: Default::default(), style: erase.style.clone(), ..gone }];
        for _ in 0..2 {
            // Made once for this set, drawn from again: nothing more added.
            let p = flat_pages.get(open, (1, 0, 7), &flat).unwrap();
            assert_eq!(p.objects().len(), objects + 1);
            let img = render_page_region(p, 1.0, [0, 0], [1000, 1400]).unwrap();
            assert_eq!(at(&img, 200, 150), egui::Color32::WHITE, "erased");
            let c = at(&img, 90, 75);
            assert!(c.r() > 200 && c.g() < 50, "the comment stays over the erasure: {c:?}");
            assert_eq!(at(&img, 650, 1350), egui::Color32::WHITE, "the hidden layer stays hidden");
            assert!(blue(at(&img, 850, 75)), "the form field stays: {:?}", at(&img, 850, 75));
        }
        assert_eq!(flat_pages.pages.len(), 1);
        // Another set for the page: the old one closed.
        flat_pages.get(open, (1, 0, 9), &[]).unwrap();
        assert_eq!(flat_pages.pages.len(), 1);
        drop(flat_pages);
        assert_eq!(page.objects().len(), objects, "the document's own page untouched");
        let after = render_page_region(&page, 1.0, [0, 0], [1000, 1400]).unwrap();
        assert_eq!(at(&after, 200, 150), egui::Color32::BLACK);
        assert_eq!(doc.pages().len(), 1);
    }
}

#[cfg(test)]
mod sample {
    use super::tests::{test_pdfium, PDFIUM_TESTS};
    use super::*;

    /// An editable export of every kind of markup, each labelled on the sheet
    /// with what to try, for checking in Bluebeam Revu and Acrobat (neither
    /// runs on Linux): GREENLINE_REVU_SAMPLE=/path/out.pdf cargo test revu_sample -- --ignored
    #[test]
    #[ignore]
    fn revu_sample() {
        use crate::annot::{End, Fill, Fmt, HAlign, Run};
        use egui::Rect;
        let out = PathBuf::from(std::env::var("GREENLINE_REVU_SAMPLE").expect("GREENLINE_REVU_SAMPLE=/path/out.pdf"));
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let blank = out.with_extension("blank.pdf");
        let mut doc = pdfium.create_new_pdf().unwrap();
        // 17 x 11 in, the second sheet turned (/Rotate 90) as scanned sets often are.
        for r in [PdfPageRenderRotation::None, PdfPageRenderRotation::Degrees90] {
            let size = if r == PdfPageRenderRotation::None { (1224.0, 792.0) } else { (792.0, 1224.0) };
            let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::new_custom(PdfPoints::new(size.0), PdfPoints::new(size.1))).unwrap();
            page.set_rotation(r);
        }
        doc.save_to_file(&blank).unwrap();
        drop(doc);

        let (green, red, blue, black) = (crate::annot::COLORS[0].0, crate::annot::COLORS[1].0, crate::annot::COLORS[2].0, crate::annot::COLORS[3].0);
        let mut annots: Vec<Annot> = Vec::new();
        let mut next = 1;
        let mut add = |annots: &mut Vec<Annot>, page: usize, color, kind| {
            annots.push(Annot { id: next, page, color, width: 1.5, kind, wrap_w: None, group: None, info: Default::default(), style: Default::default() });
            next += 1;
            annots.len() - 1
        };
        // A label on the sheet (flattened): what to do with the markup below it.
        // Kept to one short action each: the file itself shows what Revu did,
        // so testers are asked only what it can't (how it looked, what moved).
        let label = |annots: &mut Vec<Annot>, add: &mut dyn FnMut(&mut Vec<Annot>, usize, crate::annot::Rgb, Kind) -> usize, page: usize, at: Pos2, text: &str| {
            let i = add(annots, page, black, Kind::Text { pos: at, box_w: 260.0, text: text.into(), size: 7.0 });
            annots[i].style.flat = true;
            annots[i].fit_box_w();
        };
        let r = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), egui::vec2(w, h));
        let m = |pts: Vec<Pos2>, area: bool| Kind::Measure { pts, area, name: String::new(), value: String::new(), typed: None, size: 9.0 };
        let (x0, y0) = (40.0, 40.0);
        let col = |c: usize| x0 + c as f32 * 290.0;
        let (y1, y2) = (y0 + 230.0, y0 + 450.0);
        let (y3, y4) = (y2 + 40.0, y2 + 150.0);
        // Both sheets at 1/4" = 1'-0", with a detail on sheet 1 (item 11) at 1" = 1'-0".
        let detail = r(col(3), y4 + 30.0, 200.0, 90.0);
        let scales = vec![
            crate::measure::Scale::from_ratio(0, None, 48.0, "1/4\" = 1'-0\""),
            crate::measure::Scale::from_ratio(0, Some(detail), 12.0, "1\" = 1'-0\""),
            crate::measure::Scale::from_ratio(1, None, 48.0, "1/4\" = 1'-0\""),
        ];

        // Sheet 1: every kind of markup, each its own annotation.
        let page = 0;
        label(&mut annots, &mut add, page, pos2(x0, y0 - 20.0), "Greenline 2.3 test, sheet 1 of 2. In Revu, do what each note says, then save normally (don't flatten) and send the file back. If anything looks wrong, put a note next to it.");

        label(&mut annots, &mut add, page, pos2(col(0), y0 + 10.0), "1. Change the words, the size and the color.");
        add(&mut annots, page, green, Kind::Text { pos: pos2(col(0), y0 + 30.0), box_w: 220.0, text: "Ø6\" sleeve ±1/4\" at 45° — typ.".into(), size: 12.0 });

        label(&mut annots, &mut add, page, pos2(col(1), y0 + 10.0), "2. Edit the second line. Do the see-through fill, bold word and centering stay?");
        let i = add(&mut annots, page, blue, Kind::Text { pos: pos2(col(1), y0 + 30.0), box_w: 220.0, text: "NOTE: field verify\nall dimensions".into(), size: 11.0 });
        annots[i].style.fill = Some(Fill { color: [0, 88, 220], alpha: 60 });
        annots[i].style.runs = vec![Run { len: 5, fmt: Fmt { bold: true, ..Default::default() } }];
        annots[i].style.align = HAlign::Center;
        annots[i].style.valign = crate::annot::VAlign::Middle;
        annots[i].style.box_h = Some(70.0);

        label(&mut annots, &mut add, page, pos2(col(2), y0 + 10.0), "3. Edit the words without moving anything. Then move the box, then the tip.");
        add(&mut annots, page, green, Kind::Callout { anchor: pos2(col(2) + 250.0, y0 + 140.0), pos: pos2(col(2), y0 + 30.0), box_w: 170.0, text: "Sealant joint at transition".into(), size: 12.0, leaders: vec![] });

        label(&mut annots, &mut add, page, pos2(col(3), y0 + 10.0), "4. One callout, three tips. Move the box, then each tip.");
        add(&mut annots, page, blue, Kind::Callout { anchor: pos2(col(3) + 60.0, y0 + 170.0), pos: pos2(col(3), y0 + 30.0), box_w: 150.0, text: "Typ. all anchors".into(), size: 12.0, leaders: vec![pos2(col(3) + 160.0, y0 + 180.0), pos2(col(3) + 240.0, y0 + 150.0)] });

        label(&mut annots, &mut add, page, pos2(col(0), y1), "5. Edit the words. Do the dashes, fill, dot and underline stay?");
        let i = add(&mut annots, page, red, Kind::Callout { anchor: pos2(col(0) + 240.0, y1 + 140.0), pos: pos2(col(0), y1 + 20.0), box_w: 170.0, text: "Remove and replace damaged panel".into(), size: 11.0, leaders: vec![] });
        annots[i].style.line = Some(std::sync::Arc::new(crate::patterns::builtin_line_types().remove(0)));
        annots[i].style.end = End::Dot;
        annots[i].style.fill = Some(Fill { color: [255, 240, 160], alpha: 255 });
        annots[i].style.align = HAlign::Right;
        annots[i].style.runs = vec![Run { len: 7, fmt: Fmt::default() }, Run { len: 3, fmt: Fmt { underline: true, ..Default::default() } }];

        label(&mut annots, &mut add, page, pos2(col(1), y1), "6. Drag each end. Does the arrowhead keep its shape?");
        add(&mut annots, page, blue, Kind::Arrow { a: pos2(col(1), y1 + 40.0), b: pos2(col(1) + 220.0, y1 + 90.0) });
        add(&mut annots, page, black, Kind::Line { a: pos2(col(1), y1 + 140.0), b: pos2(col(1) + 220.0, y1 + 140.0) });

        // What Revu writes for its own pen (why Greenline's showed as a stamp)
        // and its arrowheads at other widths (`annot::head_side` assumes they scale).
        label(&mut annots, &mut add, page, pos2(col(2), y1), "7. In this box, with Revu's own tools: a pen stroke, and two arrows, 0.5 pt and 4 pt wide.");
        let i = add(&mut annots, page, [160, 160, 160], Kind::Rect { rect: r(col(2), y1 + 25.0, 260.0, 150.0) });
        annots[i].width = 0.5;
        annots[i].style.flat = true;

        // Whether another app reads a callout's insets as Revu does (alike both ways since format 2).
        label(&mut annots, &mut add, page, pos2(col(3), y1), "8. Only if you have Acrobat: edit these words there and save, then open the file in Revu. Is the box still around the words?");
        add(&mut annots, page, green, Kind::Callout { anchor: pos2(col(3) + 240.0, y1 + 150.0), pos: pos2(col(3), y1 + 30.0), box_w: 150.0, text: "Edit me in Acrobat".into(), size: 12.0, leaders: vec![] });

        label(&mut annots, &mut add, page, pos2(col(0), y2), "9. Move, resize and recolor each shape. Make the rectangle cloudy. Reshape the hatched one: does the hatch stay? Edit the pen: does it act like yours from item 7?");
        add(&mut annots, page, red, Kind::Cloud { rect: r(col(0), y3, 120.0, 70.0) });
        let i = add(&mut annots, page, green, Kind::Rect { rect: r(col(0) + 150.0, y3, 100.0, 70.0) });
        annots[i].style.fill = Some(Fill { color: [232, 240, 222], alpha: 255 });
        add(&mut annots, page, blue, Kind::Ellipse { rect: r(col(1) + 20.0, y3, 100.0, 70.0) });
        add(&mut annots, page, [255, 214, 0], Kind::Highlight { rect: r(col(1) + 150.0, y3, 110.0, 30.0) });
        add(&mut annots, page, black, Kind::Poly { pts: vec![pos2(col(2), y3 + 70.0), pos2(col(2) + 60.0, y3), pos2(col(2) + 120.0, y3 + 70.0)], closed: false });
        let i = add(&mut annots, page, green, Kind::Poly { pts: vec![pos2(col(2) + 150.0, y3 + 70.0), pos2(col(2) + 200.0, y3), pos2(col(2) + 260.0, y3 + 40.0)], closed: true });
        annots[i].style.hatch = Some(crate::patterns::HatchFill { pattern: std::sync::Arc::new(crate::patterns::builtin_hatches().remove(0)), scale: 1.0 });
        add(&mut annots, page, red, Kind::Pen { pts: (0..30).map(|k| pos2(col(3) + k as f32 * 8.0, y3 + 30.0 + (k as f32 * 0.6).sin() * 20.0)).collect() });

        label(&mut annots, &mut add, page, pos2(col(0), y4), "10. Drag an end of each measurement: does it measure again? Then measure something new: does Revu use this sheet's 1/4\" = 1'-0\"?");
        add(&mut annots, page, blue, m(vec![pos2(col(0), y4 + 40.0), pos2(col(0) + 240.0, y4 + 40.0)], false));
        add(&mut annots, page, blue, m(vec![pos2(col(1), y4 + 30.0), pos2(col(1) + 120.0, y4 + 30.0), pos2(col(1) + 120.0, y4 + 100.0)], false));
        add(&mut annots, page, green, m(vec![pos2(col(2), y4 + 30.0), pos2(col(2) + 144.0, y4 + 30.0), pos2(col(2) + 144.0, y4 + 102.0), pos2(col(2), y4 + 102.0)], true));
        label(&mut annots, &mut add, page, pos2(col(3), y4), "11. A detail at 1\" = 1'-0\". Drag the measurement's end: is it measured at 1\" = 1'-0\"?");
        add(&mut annots, page, black, Kind::Rect { rect: detail });
        add(&mut annots, page, blue, m(vec![pos2(col(3) + 20.0, y4 + 60.0), pos2(col(3) + 92.0, y4 + 60.0)], false));

        label(&mut annots, &mut add, page, pos2(col(0), y4 + 120.0), "Your Revu version: ____________");

        // Sheet 2, turned inside the PDF: the turn is what's tested, so a few markups do.
        let page = 1;
        label(&mut annots, &mut add, page, pos2(x0, y0 - 20.0), "Sheet 2 of 2. This sheet is turned inside the PDF, as scanned sets often are, but should look just like sheet 1. Edit the words of the note and the callout, move each markup, and drag the measurement's end.");
        add(&mut annots, page, green, Kind::Text { pos: pos2(col(0), y0 + 30.0), box_w: 200.0, text: "Verify sill flashing extends past the jamb".into(), size: 12.0 });
        add(&mut annots, page, blue, Kind::Callout { anchor: pos2(col(1) + 60.0, y0 + 170.0), pos: pos2(col(1), y0 + 30.0), box_w: 150.0, text: "Typ. all anchors".into(), size: 12.0, leaders: vec![pos2(col(1) + 200.0, y0 + 160.0)] });
        add(&mut annots, page, red, Kind::Cloud { rect: r(col(2), y0 + 30.0, 160.0, 90.0) });
        add(&mut annots, page, blue, m(vec![pos2(col(0), y0 + 230.0), pos2(col(0) + 240.0, y0 + 230.0)], false));
        crate::measure::relabel(&mut annots, &scales, crate::measure::Units::Imperial);
        export(pdfium, &blank, None, &out, &annots, &HashMap::new(), ExportMode::Editable, "Greenline", &scales).unwrap();
        let _ = std::fs::remove_file(&blank);
        eprintln!("wrote {}", out.display());
    }

    /// GREENLINE_SAMPLE=/path/to.pdf cargo test --release -- --ignored --nocapture
    #[test]
    #[ignore]
    fn export_real_document() {
        let src = PathBuf::from(std::env::var("GREENLINE_SAMPLE").unwrap());
        let out = src.with_file_name("sample_markup.pdf");
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let mk = |page, kind| Annot { id: 0, page, color: [228, 0, 0], width: 2.0, kind, wrap_w: None, group: None, info: Default::default(), style: Default::default() };
        let annots = vec![
            mk(0, Kind::Callout { anchor: pos2(600.0, 500.0), pos: pos2(800.0, 300.0), box_w: 192.0, text: "Confirm drain locations vs. structural — typ. all roof areas".into(), size: 12.0, leaders: vec![pos2(300.0, 620.0)] }),
            mk(0, Kind::Cloud { rect: egui::Rect::from_min_max(pos2(500.0, 420.0), pos2(700.0, 560.0)) }),
            mk(3, Kind::Highlight { rect: egui::Rect::from_min_max(pos2(100.0, 100.0), pos2(400.0, 160.0)) }),
        ];
        for (mode, out) in [(ExportMode::Flatten, out.clone()), (ExportMode::Editable, src.with_file_name("sample_markup_editable.pdf"))] {
            let t = std::time::Instant::now();
            export(pdfium, &src, None, &out, &annots, &HashMap::new(), mode, "test", &[]).unwrap();
            eprintln!("{mode:?}: exported {} in {:?}", out.display(), t.elapsed());
        }
    }
}

#[cfg(test)]
mod bench {
    use super::tests::{test_pdfium, PDFIUM_TESTS};
    use super::*;
    use std::time::Instant;

    /// Rendering a 1900x1000 view at 4 px/pt as one region against tiles of a few sizes.
    #[test]
    #[ignore]
    fn bench_tiles() {
        let src = PathBuf::from(std::env::var("GREENLINE_SAMPLE").unwrap());
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let doc = test_pdfium().load_pdf_from_file(&src, None).unwrap();
        for pi in [0usize, 10] {
            let p = doc.pages().get(pi as PdfPageIndex).unwrap();
            let scale = 4.0;
            let view = [3000i32, 2000, 1900, 1000];
            let t = Instant::now();
            render_page_region(&p, scale, [view[0], view[1]], [view[2] as usize, view[3] as usize]).unwrap();
            eprintln!("page {pi}: one region {:?}", t.elapsed());
            for ts in [256i32, 512, 768, 1024] {
                let t = Instant::now();
                let mut n = 0;
                for ty in view[1] / ts..=(view[1] + view[3]) / ts {
                    for tx in view[0] / ts..=(view[0] + view[2]) / ts {
                        render_page_region(&p, scale, [tx * ts, ty * ts], [ts as usize, ts as usize]).unwrap();
                        n += 1;
                    }
                }
                eprintln!("  {ts}px tiles: {n} in {:?}", t.elapsed());
            }
        }
    }

    /// GREENLINE_SAMPLE=/path/to.pdf cargo test --release bench_ -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_worker_steps() {
        let src = PathBuf::from(std::env::var("GREENLINE_SAMPLE").unwrap());
        let _guard = PDFIUM_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdfium = test_pdfium();
        let t = Instant::now();
        let doc = pdfium.load_pdf_from_file(&src, None).unwrap();
        eprintln!("load: {:?}", t.elapsed());
        let t = Instant::now();
        let a: Vec<Vec2> = doc.pages().iter().map(|p| vec2(p.width().value, p.height().value)).collect();
        eprintln!("sizes by loading every page ({}): {:?}", a.len(), t.elapsed());
        let t = Instant::now();
        let b: Vec<Vec2> = doc.pages().page_sizes().unwrap().iter().map(|r| vec2(r.width().value, r.height().value)).collect();
        eprintln!("sizes by index: {:?} same={}", t.elapsed(), a == b);
        for pi in [0usize, 5, 10] {
            let t = Instant::now();
            let p = doc.pages().get(pi as PdfPageIndex).unwrap();
            let load = t.elapsed();
            let s = vec2(p.width().value, p.height().value);
            let scale = 4096.0 / s.x.max(s.y);
            let size = [(s.x * scale).round() as usize, (s.y * scale).round() as usize];
            let cfg = PdfRenderConfig::new().set_fixed_size(size[0] as Pixels, size[1] as Pixels).render_annotations(true);
            let mut bmp = PdfBitmap::empty(size[0] as Pixels, size[1] as Pixels, PdfBitmapFormat::BGRA).unwrap();
            let t = Instant::now();
            p.render_into_bitmap_with_config(&mut bmp, &cfg).unwrap();
            let r1 = t.elapsed();
            let t = Instant::now();
            p.render_into_bitmap_with_config(&mut bmp, &cfg).unwrap();
            let r2 = t.elapsed();
            let t = Instant::now();
            let rgba = bmp.as_rgba_bytes();
            let img = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            let conv = t.elapsed();
            drop(img);
            drop(p);
            let t = Instant::now();
            let image = render_region(&doc, pi, scale, [0, 0], size).unwrap();
            let full = t.elapsed();
            let t = Instant::now();
            let _ = shrink_image(&image, thumb_size(s).1);
            eprintln!("  thumbnail shrunk from it: {:?}", t.elapsed());
            eprintln!("page {pi} {size:?}: load {load:?}, render {r1:?}, again on loaded page {r2:?}, convert {conv:?}; render_region {full:?}");
            let p = doc.pages().get(pi as PdfPageIndex).unwrap();
            for px in [512.0f32, 1024.0, 1448.0, 2048.0, 2896.0, 4096.0] {
                let scale = px / s.x.max(s.y);
                let size = [(s.x * scale).round() as usize, (s.y * scale).round() as usize];
                let cfg = PdfRenderConfig::new().set_fixed_size(size[0] as Pixels, size[1] as Pixels).render_annotations(true);
                let mut bmp = PdfBitmap::empty(size[0] as Pixels, size[1] as Pixels, PdfBitmapFormat::BGRA).unwrap();
                let t = Instant::now();
                p.render_into_bitmap_with_config(&mut bmp, &cfg).unwrap();
                eprintln!("   {px}px: {:?}", t.elapsed());
            }
        }
    }
}

#[cfg(test)]
mod open_bench {
    use super::*;
    use std::time::{Duration, Instant};

    /// Opening a document the way the app does, through the worker: the first
    /// page's whole-page render for a fitted view, and every page's thumbnail
    /// (the overview), timed from the open. Opened twice: the second time is a
    /// re-open. Binds PDFium itself, so run it on its own (and with a data
    /// folder of its own for a first open):
    /// XDG_DATA_HOME=$(mktemp -d) GREENLINE_SAMPLE=/path.pdf cargo test --release --lib bench_open -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_open() {
        let src = PathBuf::from(std::env::var("GREENLINE_SAMPLE").unwrap());
        let w = Worker::spawn(egui::Context::default()).unwrap();
        for (round, generation) in [("first open", 1u64), ("re-open", 2)] {
            let t = Instant::now();
            w.send(Req::Open { generation, path: src.clone(), layout: None, restore: false, fields: Default::default() });
            let pages = loop {
                match w.rx.recv().unwrap() {
                    Resp::Opened { pages, .. } => break pages,
                    Resp::OpenFailed { error, .. } => panic!("{error}"),
                    _ => {}
                }
            };
            let opened = t.elapsed();
            let n = pages.len();
            {
                let mut k = w.keep.lock().unwrap();
                k.base = [(generation, 0)].into_iter().collect();
                k.thumbs = (0..n).collect();
                k.thumbs_missing = (0..n).collect();
                k.thumbs_generation = generation;
            }
            let s = pages[0];
            let need = 1100.0 / s.x.max(s.y);
            let scale = 2f32.powf((need.log2() * 2.0).ceil() / 2.0);
            let size = [(s.x * scale).round() as usize, (s.y * scale).round() as usize];
            w.send(Req::Render { generation, view: generation, page: 0, scale, origin: [0, 0], size, layer: Layer::Base, flat: Vec::new(), flat_key: 0 });
            for (i, &p) in pages.iter().enumerate() {
                let (scale, size) = thumb_size(p);
                w.send(Req::Render { generation, view: generation, page: i, scale, origin: [0, 0], size, layer: Layer::Thumb, flat: Vec::new(), flat_key: 0 });
            }
            let (mut base, mut thumbs, mut at) = (None, HashSet::new(), Vec::new());
            while base.is_none() || thumbs.len() < n {
                match w.rx.recv_timeout(Duration::from_secs(60)).unwrap() {
                    Resp::Rendered { layer: Layer::Base, .. } => base = Some(t.elapsed()),
                    Resp::Rendered { layer: Layer::Thumb, page, .. } => {
                        if thumbs.insert(page) {
                            at.push(t.elapsed());
                        }
                        if std::env::var_os("GREENLINE_BENCH_PAGES").is_some() {
                            eprintln!("  thumbnail {page} at {:?}", t.elapsed());
                        }
                    }
                    Resp::RenderFailed { error, .. } => panic!("{error}"),
                    _ => {}
                }
            }
            eprintln!(
                "{round}: {n} pages; opened {opened:?}, first page sharp {:?}, first thumbnail {:?}, 8 thumbnails {:?}, all thumbnails {:?}",
                base.unwrap(),
                at[0],
                at[n.min(8) - 1],
                at[n - 1]
            );
            w.send(Req::Close { generation });
        }
    }
}

