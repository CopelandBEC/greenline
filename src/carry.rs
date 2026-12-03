//! Markups carried inside an editable export, so the file opened again (on
//! this machine or another, from wherever it was copied to) gives them back as
//! markups rather than as part of the sheet.
//!
//! The export attaches `greenline-markups.json` (its markups, scales, and each
//! page's turn and size) and each image its stamps use (`greenline-image-<name>`),
//! and names each stamp annotation `greenline:<token>:<its markup's place in
//! the list>`, the token being the export's own. Opened with no markups of its
//! own, the file's markups are read back from those (`read`): a stamp deleted
//! in another app drops its markup, one moved there moves it (to another page
//! too, turned with it), and one copied there (a page duplicated) comes back
//! as a markup of its own. Wherever Greenline shows the document, those stamps
//! are left out (`strip`): the markups are drawn instead. An export takes them
//! out before writing its own (`remove`).
//!
//! Stamps named for another export's token (pages inserted from one) are left
//! as the PDF annotations they are, as is a stamp whose markup can't come back
//! (its image missing), so nothing carried is ever lost from view. Flattened
//! markups are burned into the sheet, so they aren't carried. A stamp resized
//! in another app comes back at the size it was exported at.

use crate::annot::{Annot, Kind};
use crate::measure::Scale;
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

/// The attached markups.
pub const MARKUPS: &str = "greenline-markups.json";
/// Attached stamp images, by stored name after this.
const IMAGE: &str = "greenline-image-";
/// Stamp annotations made from markups are named this, the export's token, and the markup's place in the list.
const NAME: &str = "greenline:";

/// What an editable export carries.
#[derive(Serialize, Deserialize, Default, Debug, Clone)]
pub struct Carried {
    /// This export's own, in its stamps' names.
    pub token: String,
    pub annots: Vec<Annot>,
    #[serde(default)]
    pub scales: Vec<Scale>,
    /// Each page as exported, for stamps on a page turned since.
    #[serde(default)]
    pub pages: Vec<PageAt>,
    /// Each markup's stamp as exported (PDF user space: left, bottom, right, top),
    /// to tell how far it was moved since.
    #[serde(default)]
    pub rects: Vec<[f32; 4]>,
}

/// A page's turn (`/Rotate`, degrees) and size (view points) when exported.
#[derive(Serialize, Deserialize, Default, Debug, Clone, Copy, PartialEq)]
pub struct PageAt {
    pub rotate: u16,
    pub size: [f32; 2],
}

/// A new export's token: no two exports share one.
pub fn token() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{:x}", crate::sidecar::fnv(format!("{now}-{}-{seq}", std::process::id()).as_bytes()))
}

/// The name given to the stamp made from the carried markup at `index`.
pub fn name(token: &str, index: usize) -> String {
    format!("{NAME}{token}:{index}")
}

/// The place in the list of the markup a stamp named `name` was made from, if it's one of `token`'s.
fn index_of(token: &str, name: &str) -> Option<usize> {
    name.strip_prefix(NAME)?.strip_prefix(token)?.strip_prefix(':')?.parse().ok()
}

/// Whether `a` can be drawn here: a stamp image must be in the library.
fn usable(a: &Annot) -> bool {
    match &a.kind {
        Kind::Image { image, .. } => crate::stamps::path(image).is_some_and(|p| p.exists()),
        _ => true,
    }
}

pub fn rotate_degrees(r: PdfPageRenderRotation) -> u16 {
    match r {
        PdfPageRenderRotation::None => 0,
        PdfPageRenderRotation::Degrees90 => 90,
        PdfPageRenderRotation::Degrees180 => 180,
        PdfPageRenderRotation::Degrees270 => 270,
    }
}

fn attachment(doc: &PdfDocument, name: &str) -> Option<Vec<u8>> {
    doc.attachments().iter().find(|a| a.name() == name)?.save_to_bytes().ok()
}

/// What `doc` carries, if it carries anything readable.
fn parse(doc: &PdfDocument) -> Option<Carried> {
    serde_json::from_slice(&attachment(doc, MARKUPS)?).ok()
}

/// Whether `doc` carries markups.
pub fn carries(doc: &PdfDocument) -> bool {
    doc.attachments().iter().any(|a| a.name() == MARKUPS)
}

/// Takes the stamps standing for markups `doc` carries off its pages (only in
/// the document as opened: the file is left as it is). Nothing to do, and
/// quick, for a document that carries none.
pub fn strip(doc: &PdfDocument) -> anyhow::Result<()> {
    strip_where(doc, &|_| true)
}

/// `strip`, on the pages (by index) `only` says.
fn strip_where(doc: &PdfDocument, only: &dyn Fn(usize) -> bool) -> anyhow::Result<()> {
    if !carries(doc) {
        return Ok(());
    }
    let Some(c) = parse(doc) else { return Ok(()) };
    for (_, mut page) in doc.pages().iter().enumerate().filter(|(i, _)| only(*i)) {
        let ours: Vec<PdfPageAnnotationIndex> = page
            .annotations()
            .iter()
            .enumerate()
            .filter(|(_, a)| a.name().and_then(|n| index_of(&c.token, &n)).and_then(|k| c.annots.get(k)).is_some_and(usable))
            .map(|(i, _)| i as PdfPageAnnotationIndex)
            .collect();
        if ours.is_empty() {
            continue;
        }
        // Annotations aren't page content: nothing to regenerate.
        page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        let annots = page.annotations_mut();
        for i in ours.into_iter().rev() {
            let a = annots.get(i)?;
            annots.delete_annotation(a)?;
        }
    }
    Ok(())
}

/// Lets go of what `doc` carries, leaving its stamps as they are.
fn detach(doc: &mut PdfDocument) -> anyhow::Result<()> {
    let a = doc.attachments();
    let ours: Vec<PdfAttachmentIndex> = a.as_range().filter(|&i| a.get(i).is_ok_and(|x| x.name() == MARKUPS || x.name().starts_with(IMAGE))).collect();
    for i in ours.into_iter().rev() {
        doc.attachments_mut().delete_at_index(i)?;
    }
    Ok(())
}

/// `strip` on the pages `from_source` says came from the document itself
/// (stamps on pages inserted from a copy of it have no markups to stand for
/// them), and what it carries let go: for an export about to write its own.
pub fn remove(doc: &mut PdfDocument, from_source: &dyn Fn(usize) -> bool) -> anyhow::Result<()> {
    strip_where(doc, from_source)?;
    detach(doc)
}

/// The PDF at `path` without what it carries, its stamps left as the plain
/// annotations they are: for a copy whose pages were arranged, where the
/// markups' pages and scales would no longer line up.
pub fn detach_file(pdfium: &Pdfium, path: &Path) -> anyhow::Result<()> {
    let mut doc = pdfium.load_pdf_from_file(path, None).map_err(|e| anyhow::anyhow!("{}: {e:?}", path.display()))?;
    if !carries(&doc) {
        return Ok(());
    }
    detach(&mut doc)?;
    let tmp = path.with_extension(format!("pdf.{}.detached", std::process::id()));
    let saved = doc.save_to_file(&tmp).map_err(anyhow::Error::from);
    drop(doc);
    let done = saved.and_then(|_| Ok(std::fs::rename(&tmp, path)?));
    let _ = std::fs::remove_file(&tmp);
    done
}

/// Attaches `c` to `doc` (its markups each already a stamp, named by `name`
/// for its place in the list), with the images its markups use.
pub fn attach(doc: &mut PdfDocument, c: &Carried) -> anyhow::Result<()> {
    doc.attachments_mut().create_attachment_from_bytes(MARKUPS, &serde_json::to_vec(c)?)?;
    let images: BTreeSet<&str> = c.annots.iter().filter_map(|a| if let Kind::Image { image, .. } = &a.kind { Some(image.as_str()) } else { None }).collect();
    // Drawn already, so one that can't be read again now only won't come back with the markups elsewhere.
    for (image, bytes) in images.into_iter().filter_map(|i| Some((i, std::fs::read(crate::stamps::path(i)?).ok()?))) {
        doc.attachments_mut().create_attachment_from_bytes(&format!("{IMAGE}{image}"), &bytes)?;
    }
    Ok(())
}

/// The markups `doc` carries (opened as it is, not `strip`ped), one for each
/// of their stamps as they are now (see the module's note), numbered afresh
/// from 1. Images they use that aren't in the library yet are taken in first.
/// `None` if it carries nothing readable.
pub fn read(doc: &PdfDocument) -> Option<Carried> {
    let mut c = parse(doc)?;
    let images: BTreeSet<String> = c.annots.iter().filter_map(|a| if let Kind::Image { image, .. } = &a.kind { Some(image.clone()) } else { None }).collect();
    for image in images {
        if crate::stamps::path(&image).is_some_and(|p| !p.exists()) {
            if let Some(bytes) = attachment(doc, &format!("{IMAGE}{image}")) {
                let _ = crate::stamps::keep(&image, &bytes);
            }
        }
    }
    // Each stamp's page and bounds, by its markup's place in the list; and each such page now.
    let mut at: HashMap<usize, Vec<(usize, PdfRect)>> = HashMap::new();
    let mut maps: HashMap<usize, crate::render::ViewToUser> = HashMap::new();
    let mut rotation: HashMap<usize, u16> = HashMap::new();
    for (pi, page) in doc.pages().iter().enumerate() {
        let mut found = false;
        for a in page.annotations().iter() {
            if let (Some(k), Ok(b)) = (a.name().and_then(|n| index_of(&c.token, &n)), a.bounds()) {
                at.entry(k).or_default().push((pi, b));
                found = true;
            }
        }
        if let Ok(r) = page.rotation() {
            rotation.insert(pi, rotate_degrees(r));
        }
        if found {
            if let Ok(m) = crate::render::ViewToUser::for_page(&page) {
                maps.insert(pi, m);
            }
        }
    }
    let center = |r: &PdfRect| egui::pos2((r.left().value + r.right().value) / 2.0, (r.bottom().value + r.top().value) / 2.0);
    // How far each page has turned since (degrees), and the size it had.
    let turned = |page: usize, pi: usize| -> Option<(i32, egui::Vec2)> {
        let then = c.pages.get(page)?;
        let d = (360 + *rotation.get(&pi)? as i32 - then.rotate as i32) % 360;
        (d != 0).then(|| (d, egui::vec2(then.size[0], then.size[1])))
    };
    let mut out = Vec::new();
    // Where each exported page's stamps are now (a page copied elsewhere: more than one).
    let mut went: HashMap<usize, BTreeSet<usize>> = HashMap::new();
    for (k, a) in c.annots.iter().enumerate() {
        for (pi, stamp) in at.get(&k).into_iter().flatten() {
            went.entry(a.page).or_default().insert(*pi);
            let Some(m) = maps.get(pi).filter(|_| usable(a)) else { continue };
            let mut b = a.clone();
            // Its page turned since: turned with it, about the page as it was.
            if let Some((d, size)) = turned(a.page, *pi) {
                b.turn(d, size);
            }
            // Moved since: by as far as its stamp was (a page's turn doesn't move a stamp in user space).
            let was = c.rects.get(k).map_or_else(|| crate::render::stamp_bounds(&b, m), |r| PdfRect::new(PdfPoints::new(r[1]), PdfPoints::new(r[0]), PdfPoints::new(r[3]), PdfPoints::new(r[2])));
            let d = m.unmap(center(stamp)) - m.unmap(center(&was));
            if d.length() > 0.01 {
                b.translate_whole(d);
            }
            b.page = *pi;
            out.push(b);
        }
    }
    // Scales go where their page's stamps went. A page with no stamps can be
    // told only while no page has gone elsewhere; otherwise its scale is let go
    // rather than put on the wrong sheet.
    let n = doc.pages().len() as usize;
    let unmoved = n == c.pages.len() && went.iter().all(|(p, to)| to.len() == 1 && to.contains(p));
    let mut scales = Vec::new();
    for s in &c.scales {
        let to: Vec<usize> = match went.get(&s.page) {
            Some(to) => to.iter().copied().collect(),
            None if unmoved && s.page < n => vec![s.page],
            None => Vec::new(),
        };
        for pi in to {
            let mut t = s.clone();
            if let (Some((d, size)), Some(r)) = (turned(s.page, pi), t.region) {
                let f = |p| crate::annot::turn_point(p, d, size);
                t.region = Some(egui::Rect::from_two_pos(f(r.min), f(r.max)));
            }
            t.page = pi;
            scales.push(t);
        }
    }
    c.scales = scales;
    // Ids afresh (an export's needn't be unique: proposals' are their own), and
    // groups by page (a duplicated page's markups are a group of their own).
    let mut groups: HashMap<(u64, usize), u64> = HashMap::new();
    let n = out.len() as u64;
    for (i, a) in out.iter_mut().enumerate() {
        a.id = i as u64 + 1;
        if let Some(g) = a.group {
            let next = n + 1 + groups.len() as u64;
            a.group = Some(*groups.entry((g, a.page)).or_insert(next));
        }
    }
    c.annots = out;
    Some(c)
}
