//! Markups carried inside an editable export, so the file opened again (on
//! this machine or another, from wherever it was copied to) gives them back as
//! markups rather than as part of the sheet.
//!
//! The export attaches `greenline-markups.json` (its markups, scales, and each
//! page's turn and size) and each image its stamps use (`greenline-image-<name>`),
//! and names each markup's annotation (native, or a stamp: `native`)
//! `greenline:<token>:<its markup's place in the list>`, the token being the
//! export's own; a markup exported in parts (a callout's extra leaders, in
//! 2.3.0-rc.1's exports) names the others `…:<place>.<part>`. Opened with no markups of its own, the file's
//! markups are read back from those (`read`): an annotation deleted in another
//! app drops its markup, one moved there moves it (to another page too, turned
//! with it), and one copied there (a page duplicated) comes back as a markup of
//! its own; where a markup is, is where its first part is. Wherever Greenline
//! shows the document, those annotations are left out (`strip`), all parts of
//! them: the markups are drawn instead. An export takes them out before
//! writing its own (`remove`).
//!
//! Annotations named for another export's token (pages inserted from one) are
//! left as the PDF annotations they are, as is one whose markup can't come
//! back (its image missing), so nothing carried is ever lost from view.
//! Flattened markups are burned into the sheet, so they aren't carried. An
//! annotation edited in another app (2.3's, which are native: its text,
//! size, points, color, width, fill, ends) comes back edited
//! (`native::revise`, from the file as saved there); a 2.2 stamp resized there
//! comes back as it was exported, where it is now.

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
    /// This export's own, in its annotations' names.
    pub token: String,
    pub annots: Vec<Annot>,
    #[serde(default)]
    pub scales: Vec<Scale>,
    /// Each page as exported, for annotations on a page turned since.
    #[serde(default)]
    pub pages: Vec<PageAt>,
    /// Its markups exported in parts (`native::parts`, from 2.3): a markup's
    /// annotation is its first part. Before, it was all of the markup.
    #[serde(default)]
    pub parts: bool,
    /// The conventions its annotations follow (`native::FORMAT`): 0, 2.3.0-rc.1's
    /// (and 2.2's, whose stamps had none).
    #[serde(default)]
    pub format: u32,
    /// Its markups' replies were written as comment replies (`native::replies`),
    /// to be read back as the file has them now.
    #[serde(default)]
    pub replies: bool,
    /// Where each of `annots` came from, once read (`read`): its markup's place
    /// in the list as exported, which of that markup's annotations it is, and
    /// 0 for the markup or 1… for strokes or highlights added to it there.
    /// What `merge` matches markups by.
    #[serde(skip)]
    pub origins: Vec<[usize; 3]>,
    /// Read with what its annotations say now (`read`), so `annots` has the
    /// edits made to them elsewhere (an export from before 2.3, or one whose
    /// file couldn't be read through, has them as exported).
    #[serde(skip)]
    pub edits_read: bool,
}

/// A page's turn (`/Rotate`, degrees) and size (view points) when exported.
#[derive(Serialize, Deserialize, Default, Debug, Clone, Copy, PartialEq)]
pub struct PageAt {
    pub rotate: u16,
    pub size: [f32; 2],
    /// What it's drawn with (`look`), for a page with scales: with its size,
    /// how its scales find it again (pages can be moved elsewhere).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<u64>,
    /// View to PDF space (`ViewToUser::parts`), for a page with scales or
    /// markups: scales' regions follow the page turned or cropped elsewhere
    /// since, and its annotations are read against what was written for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_user: Option<[f32; 6]>,
}

/// What a page is drawn with, to tell it again: each object's kind, place and
/// clip (inside forms too, as CAD sheets often are), a path's points, an
/// image's stored data, a text's text. 0: drawn with nothing (a blank page).
/// A text's bounds aren't in it: they come from the font PDFium stands in for
/// one the PDF doesn't embed (Helvetica: Arial on Windows, another font
/// elsewhere), so they differ from one computer to the next.
pub fn look(page: &PdfPage) -> u64 {
    look_with(page, false)
}

/// `look` as 2.3.0-rc.2 and earlier wrote it, texts' bounds included: those
/// exports' pages are told by it, on a computer whose fonts are like theirs.
pub(crate) fn legacy_look(page: &PdfPage) -> u64 {
    look_with(page, true)
}

fn look_with(page: &PdfPage, text_bounds: bool) -> u64 {
    let mut bytes = Vec::new();
    for o in page.objects().iter() {
        look_into(&o, &mut bytes, 0, text_bounds);
    }
    if bytes.is_empty() { 0 } else { crate::sidecar::fnv(&bytes).max(1) }
}

fn look_into(o: &PdfPageObject, bytes: &mut Vec<u8>, depth: usize, text_bounds: bool) {
    bytes.push(o.object_type() as u8);
    // How it's placed (a form mirrored keeps its bounds).
    if let Ok(m) = o.matrix() {
        for v in [m.a(), m.b(), m.c(), m.d(), m.e(), m.f()] {
            bytes.extend(((v * 1000.0).round() as i64).to_le_bytes());
        }
    }
    if let Some(q) = o.bounds().ok().filter(|_| text_bounds || o.as_text_object().is_none()) {
        let r = q.to_rect();
        for v in [r.left(), r.bottom(), r.right(), r.top()] {
            bytes.extend(((v.value * 10.0).round() as i32).to_le_bytes());
        }
    }
    if let Some(raw) = o.as_image_object().and_then(|im| im.get_raw_image_data().ok()) {
        bytes.extend(crate::sidecar::fnv(&raw).to_le_bytes());
    }
    if let Some(t) = o.as_text_object() {
        bytes.extend(t.text().as_bytes());
    }
    // What it's clipped to (CAD viewports show parts of one drawing).
    if let Some(clip) = o.get_clip_path() {
        for i in 0..clip.len() {
            let Ok(path) = clip.get(i) else { continue };
            bytes.push(0xC1);
            for j in 0..path.len() {
                if let Ok(seg) = path.get(j) {
                    bytes.push(seg.segment_type() as u8);
                    for v in [seg.x(), seg.y()] {
                        bytes.extend(((v.value * 10.0).round() as i32).to_le_bytes());
                    }
                }
            }
        }
    }
    if let Some(path) = o.as_path_object() {
        let segments = path.segments();
        for seg in segments.iter() {
            bytes.push(seg.segment_type() as u8);
            for v in [seg.x(), seg.y()] {
                bytes.extend(((v.value * 10.0).round() as i32).to_le_bytes());
            }
        }
    }
    if let Some(form) = o.as_x_object_form_object().filter(|_| depth < 8) {
        for inner in form.iter() {
            look_into(&inner, bytes, depth + 1, text_bounds);
        }
    }
}

impl PageAt {
    /// Its size unturned.
    fn upright(&self) -> egui::Vec2 {
        upright(egui::vec2(self.size[0], self.size[1]), self.rotate)
    }
}

fn upright(size: egui::Vec2, rotate: u16) -> egui::Vec2 {
    if rotate % 180 == 90 {
        egui::vec2(size.y, size.x)
    } else {
        size
    }
}

/// A new export's token: no two exports share one.
pub fn token() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{:x}", crate::sidecar::fnv(format!("{now}-{}-{seq}", std::process::id()).as_bytes()))
}

/// The name given to the annotation made from the carried markup at `index`.
pub fn name(token: &str, index: usize) -> String {
    format!("{NAME}{token}:{index}")
}

/// The name given to part `part` of the markup at `index` (`native::parts`):
/// the first is named for the markup, the rest (a callout's extra leaders)
/// for it and their place.
pub fn part_name(token: &str, index: usize, part: usize) -> String {
    match part {
        0 => name(token, index),
        _ => format!("{}.{part}", name(token, index)),
    }
}

/// The place in the list of the markup an annotation named `name` was made
/// from, and which part of it it is, if it's one of `token`'s.
fn index_of(token: &str, name: &str) -> Option<(usize, usize)> {
    let rest = name.strip_prefix(NAME)?.strip_prefix(token)?.strip_prefix(':')?;
    match rest.split_once('.') {
        Some((k, part)) => Some((k.parse().ok()?, part.parse().ok().filter(|&p| p > 0)?)),
        None => Some((rest.parse().ok()?, 0)),
    }
}

/// The place in the list of the markup an annotation named `name` is a reply
/// to (`native::reply_name`), if it's one of `token`'s.
fn reply_of(token: &str, name: &str) -> Option<usize> {
    let rest = name.strip_prefix(NAME)?.strip_prefix(token)?.strip_prefix(':')?;
    let (k, id) = rest.split_once(".r")?;
    u64::from_str_radix(id, 16).ok()?;
    k.parse().ok()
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

/// Takes the annotations standing for markups `doc` carries off its pages (only in
/// the document as opened: the file is left as it is). Nothing to do, and
/// quick, for a document that carries none.
/// `may_have` says which pages (by index) could have annotations at all: the rest aren't read.
pub fn strip(doc: &PdfDocument, theirs: &Theirs<'_>, may_have: &dyn Fn(usize) -> bool) -> anyhow::Result<()> {
    strip_where(doc, may_have, Some(theirs))
}

/// What replies to its markups a document carrying them has (`native::Written::reply_names`),
/// read once from the file's bytes, for each time it's read.
pub type Theirs<'a> = dyn Fn(&str) -> std::sync::Arc<HashMap<String, String>> + 'a;

/// The replies to markups `bytes` has, named by those of `token`.
pub fn replies_in(bytes: &[u8], token: &str) -> HashMap<String, String> {
    crate::native::Written::read(bytes, &format!("{NAME}{token}:")).map(|w| w.reply_names()).unwrap_or_default()
}

/// `strip`, on the pages (by index) `only` says. Replies to its markups'
/// annotations go too: those written for them, and those added elsewhere
/// (Revu's: read from `bytes`, the file `doc` was read from, else saved from it),
/// as they're the markups' threads now.
fn strip_where(doc: &PdfDocument, only: &dyn Fn(usize) -> bool, theirs: Option<&Theirs<'_>>) -> anyhow::Result<()> {
    if !carries(doc) {
        return Ok(());
    }
    let Some(c) = parse(doc) else { return Ok(()) };
    let theirs = if c.parts {
        match theirs {
            Some(t) => t(&c.token),
            None => std::sync::Arc::new(replies_in(&doc.save_to_bytes().map_err(|e| anyhow::anyhow!("{e:?}"))?, &c.token)),
        }
    } else {
        Default::default()
    };
    let markup = |n: &str| index_of(&c.token, n).map(|(k, _)| k);
    let ours = |n: &str| {
        let k = markup(n).or_else(|| reply_of(&c.token, n)).or_else(|| theirs.get(n).and_then(|m| markup(m)));
        k.and_then(|k| c.annots.get(k)).is_some_and(usable)
    };
    // (Page by page, only those asked for: a page read is its whole drawing read.)
    for i in (0..doc.pages().len() as usize).filter(|i| only(*i)) {
        let mut page = doc.pages().get(i as PdfPageIndex)?;
        let ours: Vec<PdfPageAnnotationIndex> = page
            .annotations()
            .iter()
            .enumerate()
            .filter(|(_, a)| a.name().is_some_and(|n| ours(&n)))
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

/// Lets go of what `doc` carries, leaving its annotations as they are.
fn detach(doc: &mut PdfDocument) -> anyhow::Result<()> {
    let a = doc.attachments();
    let ours: Vec<PdfAttachmentIndex> = a.as_range().filter(|&i| a.get(i).is_ok_and(|x| x.name() == MARKUPS || x.name().starts_with(IMAGE))).collect();
    for i in ours.into_iter().rev() {
        doc.attachments_mut().delete_at_index(i)?;
    }
    Ok(())
}

/// `strip` on the pages `from_source` says came from the document itself
/// (annotations on pages inserted from a copy of it have no markups to stand for
/// them), and what it carries let go: for an export about to write its own.
pub fn remove(doc: &mut PdfDocument, from_source: &dyn Fn(usize) -> bool) -> anyhow::Result<()> {
    strip_where(doc, from_source, None)?;
    detach(doc)
}

/// The PDF at `path` without what it carries, its markups' annotations left
/// as the plain PDF annotations they are: for a copy whose pages were arranged, where the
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

/// Which pages of the PDF in `bytes` have any annotations (or may: an `/Annots`
/// that isn't a plain empty list), in page order, read without the drawings
/// (PDFium reads a page's whole drawing to list its annotations); `None` if the
/// file can't be read so.
pub fn annotated_pages(bytes: &[u8]) -> Option<Vec<bool>> {
    let doc = crate::native::load_light(bytes).ok()?;
    let pages = doc.get_pages();
    // Only where each is plainly a page: lopdf takes an untyped node of the tree
    // with one kid for a page (the count agreeing with PDFium's, the pages not).
    if pages.values().any(|&id| !doc.get_dictionary(id).is_ok_and(|d| d.has_type(b"Page"))) {
        return None;
    }
    // (A page that can't be read so, or whose /Annots isn't a list, may have some.)
    let has = |id| match doc.get_dictionary(id) {
        Ok(page) => match page.get(b"Annots") {
            Err(_) => false,
            Ok(a) => match doc.dereference(a) {
                Ok((_, lopdf::Object::Array(a))) => !a.is_empty(),
                Ok((_, lopdf::Object::Null)) => false,
                _ => true,
            },
        },
        Err(_) => true,
    };
    Some(pages.values().map(|&id| has(id)).collect())
}

/// Pages with scales (by their place when exported) and where each is now
/// (`homes`): for `refresh_looks`, once their drawing was changed in place.
pub fn scaled_pages(doc: &PdfDocument) -> Vec<(usize, usize)> {
    let Some(c) = parse(doc) else { return Vec::new() };
    let Some(sv) = survey(doc, &c, None) else { return Vec::new() };
    homes(doc, &c, &sv).into_iter().filter_map(|(p, at)| Some((p, *at.first()?))).collect()
}

/// After the drawing of `pages` (from `scaled_pages`) was changed in place,
/// as a smaller copy recompresses scans: their looks as they are now, so their
/// scales still find them.
pub fn refresh_looks(doc: &mut PdfDocument, pages: &[(usize, usize)]) -> anyhow::Result<()> {
    let Some(mut c) = parse(doc) else { return Ok(()) };
    let mut changed = false;
    for &(p, q) in pages {
        if let (Some(then), Ok(page)) = (c.pages.get_mut(p), doc.pages().get(q as PdfPageIndex)) {
            let now = Some(look(&page));
            changed |= then.look != now;
            then.look = now;
        }
    }
    if !changed {
        return Ok(());
    }
    let a = doc.attachments();
    if let Some(i) = a.as_range().find(|&i| a.get(i).is_ok_and(|x| x.name() == MARKUPS)) {
        doc.attachments_mut().delete_at_index(i)?;
    }
    doc.attachments_mut().create_attachment_from_bytes(MARKUPS, &serde_json::to_vec(&c)?)?;
    Ok(())
}

/// Attaches `c` to `doc` (its markups each already an annotation, named by `name`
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
/// of their annotations as they are now (see the module's note), numbered afresh
/// from 1. Images they use that aren't in the library yet are taken in first.
/// `None` if it carries nothing readable.
pub fn read(doc: &PdfDocument, file: Option<&[u8]>) -> Option<Carried> {
    let mut c = parse(doc)?;
    // What its annotations say now, for edits made to them elsewhere (from 2.3, whose annotations are native).
    let written = file.filter(|_| c.parts).and_then(|bytes| crate::native::Written::read(bytes, &format!("{NAME}{}:", c.token)).ok());
    let images: BTreeSet<String> = c.annots.iter().filter_map(|a| if let Kind::Image { image, .. } = &a.kind { Some(image.clone()) } else { None }).collect();
    for image in images {
        if crate::stamps::path(&image).is_some_and(|p| !p.exists()) {
            if let Some(bytes) = attachment(doc, &format!("{IMAGE}{image}")) {
                let _ = crate::stamps::keep(&image, &bytes);
            }
        }
    }
    let sv = survey(doc, &c, file.and_then(annotated_pages).as_deref())?;
    let center = |r: &PdfRect| egui::pos2((r.left().value + r.right().value) / 2.0, (r.bottom().value + r.top().value) / 2.0);
    let mut out = Vec::new();
    let mut origins = Vec::new();
    // Marks of a count copied in another app on a page that has them already:
    // a mark of their own each (one per placing copied).
    let mut copied: HashMap<(String, u64, usize, usize), u64> = HashMap::new();
    for (k, a) in c.annots.iter().enumerate().filter(|(_, a)| usable(a)) {
        let at = sv.at.get(&k).map(Vec::as_slice).unwrap_or_default();
        for (j, (pi, now)) in at.iter().enumerate() {
            let Some(m) = sv.maps.get(pi) else { continue };
            // Which of its annotations on this page it is (a page copied there has more).
            let nth = at[..j].iter().filter(|(q, _)| q == pi).count();
            let mut b = a.clone();
            // This page as it was when exported (turned as the markup's page
            // was then): edits are read there, where the annotation's keys
            // still describe the markup, and the turn comes after.
            let turned = sv.turned(doc, &c, a.page, *pi);
            let m = match turned {
                Some((d, size)) => m.before(|p| crate::annot::turn_point(p, d, size)),
                None => *m,
            };
            // Its page as it was when exported (cropped as it was then, say):
            // its annotation is read in that frame, where what was written for
            // it describes it, and brought into the page's frame now after.
            let then = c.pages.get(a.page).and_then(|p| p.to_user).map(crate::render::ViewToUser::from_parts).unwrap_or(m);
            // Shown elsewhere now (moved, perhaps to another page): how far
            // its annotation's center is from the center of what it was made from.
            let was = if c.parts {
                let [l, b, r, t] = crate::native::rect(&crate::native::parts(a, c.format)[0], &then, c.format);
                then.unmap(egui::pos2((l + r) / 2.0, (b + t) / 2.0))
            } else {
                a.bounds_as_rc1().center()
            };
            let small = |d: egui::Vec2| if d.length() > 0.01 { d } else { egui::Vec2::ZERO };
            let d = small(then.unmap(center(now)) - was);
            let reframed = small(m.unmap(then.map(was)) - was);
            let mut more = Vec::new();
            // Placed by what its annotation says now (`native::revise`), or else moved along with it.
            let rotate = c.pages.get(a.page).map_or(0, |p| p.rotate);
            let on = crate::native::On { m: &then, rotate, scales: &c.scales, format: c.format };
            let native = written.as_ref().and_then(|w| Some((w.get(*pi, &name(&c.token, k), nth)?, crate::native::exported(a, &on)?)));
            // Locked or unlocked there (the annotation's Locked flag).
            // (No /F at all: no flags, so unlocked.)
            if let Some(d) = written.as_ref().and_then(|w| w.get(*pi, &name(&c.token, k), nth)) {
                b.style.locked = d.get(b"F").ok().and_then(|f| f.as_i64().ok()).is_some_and(|f| f & 128 != 0);
            }
            // Its thread as the file has it now: replies taken back or edited there, and new ones
            // (from an export that didn't write its replies, those it carries, and new ones).
            if let Some(w) = written.as_ref() {
                b.info.replies = crate::native::thread_back(&a.info.replies, &w.replies_to(*pi, &name(&c.token, k), nth), &name(&c.token, k), !c.replies);
            }
            match native {
                Some((now, was)) => {
                    more = crate::native::revise(&mut b, &was, now, &then, d, c.format);
                    // (Strokes or highlights added there are markups of their own, the thread staying with the first.)
                    for x in &mut more {
                        x.info.replies.clear();
                    }
                    // A measurement measured again where its points are now (on its page as exported),
                    // to its scale as exported, in the units it showed.
                    if let Kind::Measure { value, .. } = &b.kind {
                        if let Some(units) = crate::measure::Units::of(value) {
                            crate::measure::relabel(std::slice::from_mut(&mut b), &c.scales, units);
                        }
                    }
                }
                None => b.translate_whole(d),
            }
            if let Some(w) = written.as_ref().filter(|_| c.format == 0) {
                // A callout's other leaders, each an arrow of its own there (format 0): where their tips are now, if they're still there.
                // (A tip still where it was exported wasn't moved there on its own: it went along.)
                if let (Kind::Callout { leaders: was, .. }, Kind::Callout { leaders, .. }) = (&a.kind, &mut b.kind) {
                    let mut kept = Vec::new();
                    for (p, (tip, was)) in leaders.iter().zip(was).enumerate() {
                        let Some(d) = w.part(*pi, &name(&c.token, k), nth, &part_name(&c.token, k, p + 1)) else { continue };
                        kept.push(crate::native::tip(d, &then).filter(|t| (*t - *was).length() * then.scale() > 0.05).unwrap_or(*tip));
                    }
                    *leaders = kept;
                }
            }
            for x in std::iter::once(&mut b).chain(&mut more) {
                x.translate_whole(reframed);
            }
            for x in std::iter::once(&mut b).chain(&mut more) {
                if let Some((d, size)) = turned {
                    x.turn(d, size);
                }
                x.page = *pi;
            }
            if nth > 0 {
                for x in std::iter::once(&mut b).chain(&mut more) {
                    if let Some(cnt) = x.info.count.as_mut() {
                        cnt.mark = *copied.entry((cnt.tool.clone(), cnt.mark, *pi, nth)).or_insert_with(crate::annot::Count::fresh_mark);
                    }
                }
            }
            origins.push([k, j, 0]);
            origins.extend((0..more.len()).map(|m| [k, j, m + 1]));
            out.push(b);
            out.extend(more);
        }
    }
    let homes = homes(doc, &c, &sv);
    let mut scales = Vec::new();
    for s in &c.scales {
        for &pi in homes.get(&s.page).into_iter().flatten() {
            let mut t = s.clone();
            if let Some(r) = t.region {
                // Through PDF space, from the page as it was to the page as it is (turned, cropped).
                let then = c.pages.get(s.page).and_then(|p| p.to_user).map(crate::render::ViewToUser::from_parts);
                let now = doc.pages().get(pi as PdfPageIndex).ok().and_then(|pg| crate::render::ViewToUser::for_page(&pg).ok());
                let (Some(then), Some(now)) = (then, now) else { continue };
                let f = |p| now.unmap(then.map(p));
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
    c.origins = origins;
    c.edits_read = written.is_some();
    Some(c)
}

/// What Greenline last took in from an editable export opened as a document
/// of its own (`Sidecar::synced`): the export's token, and each
/// markup as the file had it then, by where it came from (`Carried::origins`)
/// and under the id it has in the markups file. When the file comes back
/// changed in another app (Revu), `merge` tells those changes from the ones
/// made in Greenline since.
#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq)]
pub struct Synced {
    pub token: String,
    pub annots: Vec<SyncedAnnot>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SyncedAnnot {
    pub origin: [usize; 3],
    pub annot: Annot,
}

impl Synced {
    /// As `c` has its markups, under the ids `ids` (in the same order).
    pub fn of(c: &Carried, ids: impl IntoIterator<Item = u64>) -> Synced {
        let annots = c.origins.iter().zip(&c.annots).zip(ids).map(|((o, a), id)| SyncedAnnot { origin: *o, annot: Annot { id, ..a.clone() } }).collect();
        Synced { token: c.token.clone(), annots }
    }

}

/// What `merge` did.
#[derive(Debug, Default, PartialEq)]
pub struct Merged {
    /// Markups changed in the file and taken in, added there, and deleted there.
    pub taken: usize,
    pub added: usize,
    pub removed: usize,
    /// Replies added, edited or taken back in the file and taken in.
    pub replies: usize,
    /// Markups changed (or deleted) in the file and in Greenline both:
    /// Greenline's kept (by id; a markup deleted in Greenline has none left).
    pub kept: Vec<u64>,
    /// Markups on other pages there than when taken in: pages were put in,
    /// taken out or moved there, so nothing was taken in (the markups made
    /// here since, and the scales, would be left on the wrong sheets).
    pub pages_moved: bool,
}

impl Merged {
    pub fn changed(&self) -> bool {
        self.taken + self.added + self.removed + self.replies > 0
    }
}

/// A markup for telling whether it was changed: what an edit changes, not its
/// id, group (renumbered as read), stamp, thread (merged on its own) or a
/// measurement's value (relabelled to the units shown).
fn body(a: &Annot) -> Annot {
    let mut b = Annot { id: 0, group: None, ..a.clone() };
    b.info.seen = None;
    b.info.replies.clear();
    // (A count's mark copied in another app is made afresh each time it's read.)
    if let Some(c) = b.info.count.as_mut() {
        c.mark = 0;
    }
    if let Kind::Measure { value, typed: None, .. } = &mut b.kind {
        value.clear();
    }
    b
}

/// Whether `a` and `b` are the same markup as far as an edit goes (`body`),
/// numbers within a hundredth: an export read back after another app saved it
/// whole gives an untouched markup's points back that close, not exactly.
fn same(a: &Annot, b: &Annot) -> bool {
    fn close(x: &serde_json::Value, y: &serde_json::Value) -> bool {
        use serde_json::Value::*;
        match (x, y) {
            (Number(p), Number(q)) => (p.as_f64().unwrap_or(f64::NAN) - q.as_f64().unwrap_or(f64::NAN)).abs() < 0.01 || p == q,
            (Array(p), Array(q)) => p.len() == q.len() && p.iter().zip(q).all(|(p, q)| close(p, q)),
            (Object(p), Object(q)) => p.len() == q.len() && p.iter().all(|(k, v)| q.get(k).is_some_and(|w| close(v, w))),
            _ => x == y,
        }
    }
    let (a, b) = (body(a), body(b));
    a == b || matches!((serde_json::to_value(&a), serde_json::to_value(&b)), (Ok(x), Ok(y)) if close(&x, &y))
}

/// `ours`' replies, with what the file did to the thread since `base`: replies
/// added there, and those edited or taken back there that Greenline left as
/// they were. How many it took in.
fn merge_replies(ours: &mut Vec<crate::annot::Reply>, base: &[crate::annot::Reply], theirs: &[crate::annot::Reply]) -> usize {
    let mut n = 0;
    for b in base {
        let Some(at) = ours.iter().position(|o| o.id == b.id && o == b) else { continue };
        match theirs.iter().find(|t| t.id == b.id) {
            None => {
                ours.remove(at);
                n += 1;
            }
            Some(t) if t != b => {
                ours[at] = t.clone();
                n += 1;
            }
            Some(_) => {}
        }
    }
    let new: Vec<_> = theirs.iter().filter(|t| !base.iter().any(|b| b.id == t.id) && !ours.iter().any(|o| o.id == t.id)).cloned().collect();
    n += new.len();
    ours.extend(new);
    if n > 0 {
        ours.sort_by_key(|r| r.at);
    }
    n
}

/// Takes into `ours` (the markups file's markups) what was changed in the
/// editable export `c` since Greenline last took it in (`synced`): a markup
/// changed there and not in Greenline comes in changed, one added there comes
/// in (under a new id from `next_id`), one deleted there and not changed in
/// Greenline goes, and replies follow the file where Greenline left them as
/// they were. Where both changed a markup, Greenline's edit is kept (and named
/// in `Merged::kept`). None if `c` is another export than the one synced.
/// Also what's now synced.
pub fn merge(c: &Carried, ours: &mut Vec<Annot>, synced: &Synced, next_id: &mut u64) -> Option<(Merged, Synced)> {
    // (Without what its annotations say now, it would look as exported: not changes.)
    if c.token != synced.token || c.origins.len() != c.annots.len() || !c.edits_read {
        return None;
    }
    // New ids past every one taken before, deleted here since or not: one
    // left in `synced` must never name another markup.
    let most = ours.iter().map(|a| a.id).chain(synced.annots.iter().map(|s| s.annot.id)).max().unwrap_or(0);
    *next_id = (*next_id).max(most + 1);
    let matched = pair(c, synced);
    // Also a markup edited there and found on another page only (no match, and
    // one from the same markup taken in before left without one).
    let paired: std::collections::HashSet<usize> = matched.iter().flatten().copied().collect();
    let lone = |ti: usize| {
        let o = c.origins[ti];
        synced.annots.iter().enumerate().any(|(bi, s)| !paired.contains(&bi) && s.origin[0] == o[0] && s.origin[2] == o[2] && s.annot.page != c.annots[ti].page)
    };
    if matched.iter().enumerate().any(|(ti, bi)| match bi {
        Some(bi) => synced.annots[*bi].annot.page != c.annots[ti].page,
        None => lone(ti),
    }) {
        return Some((Merged { pages_moved: true, ..Default::default() }, synced.clone()));
    }
    let mut m = Merged::default();
    let mut now = Synced { token: c.token.clone(), annots: Vec::new() };
    let mut groups: HashMap<(u64, usize), u64> = HashMap::new();
    let mut next_group = ours.iter().filter_map(|a| a.group).chain(synced.annots.iter().filter_map(|s| s.annot.group)).max().unwrap_or(0) + 1;
    for (ti, (o, t)) in c.origins.iter().zip(&c.annots).enumerate() {
        let Some(b) = matched[ti].map(|bi| &synced.annots[bi].annot) else {
            // Added there (a copy, or a stroke added to a markup).
            let mut a = t.clone();
            a.id = *next_id;
            *next_id += 1;
            a.group = t.group.map(|g| {
                *groups.entry((g, t.page)).or_insert_with(|| {
                    next_group += 1;
                    next_group - 1
                })
            });
            // (As the file has it, as every entry is: not as stamped here.)
            now.annots.push(SyncedAnnot { origin: *o, annot: Annot { id: a.id, ..t.clone() } });
            crate::annot::Info::stamp(&mut a, "", 0, true);
            ours.push(a);
            m.added += 1;
            continue;
        };
        let theirs_changed = !same(t, b);
        now.annots.push(SyncedAnnot { origin: *o, annot: Annot { id: b.id, ..t.clone() } });
        let Some(mine) = ours.iter_mut().find(|a| a.id == b.id) else {
            // Deleted in Greenline: stays deleted.
            if theirs_changed {
                m.kept.push(b.id);
            }
            continue;
        };
        if theirs_changed {
            if same(mine, b) {
                let mut a = Annot { id: mine.id, group: mine.group, ..t.clone() };
                a.info.replies = std::mem::take(&mut mine.info.replies);
                crate::annot::Info::stamp(&mut a, "", 0, true);
                *mine = a;
                m.taken += 1;
            } else if !same(mine, t) {
                // (Changed the same way in both: nothing to keep over.)
                m.kept.push(mine.id);
            }
        }
        m.replies += merge_replies(&mut mine.info.replies, &b.info.replies, &t.info.replies);
    }
    // Deleted there.
    for (_, s) in synced.annots.iter().enumerate().filter(|(bi, _)| !paired.contains(bi)) {
        let Some(at) = ours.iter().position(|a| a.id == s.annot.id) else { continue };
        if same(&ours[at], &s.annot) && ours[at].info.replies == s.annot.info.replies {
            ours.remove(at);
            m.removed += 1;
        } else {
            m.kept.push(s.annot.id);
        }
    }
    Some((m, now))
}

/// Which of `synced` each of `c`'s markups is (by index), if any. Only one
/// from the same markup as exported and the same part of it (`Carried::origins`,
/// not which of its annotations: a copy made in Revu, on a page before it or
/// in front of it, comes before the original in the file); among those, one
/// as it was first, then one as it was on another page (its sheet moved),
/// then the nearest on the same page.
fn pair(c: &Carried, synced: &Synced) -> Vec<Option<usize>> {
    let key = |o: &[usize; 3]| (o[0], o[2]);
    let mut by: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (bi, s) in synced.annots.iter().enumerate() {
        by.entry(key(&s.origin)).or_default().push(bi);
    }
    let mut cost = Vec::new();
    for (ti, (o, t)) in c.origins.iter().zip(&c.annots).enumerate() {
        for &bi in by.get(&key(o)).into_iter().flatten() {
            let b = &synced.annots[bi].annot;
            let d = if same(t, b) {
                0.0
            } else if same(t, &Annot { page: t.page, ..b.clone() }) {
                // As it was, on another page now (pages put in or taken out there: `Merged::pages_moved`).
                0.5
            } else if t.page != b.page {
                continue;
            } else {
                1.0 + (t.bounds().center() - b.bounds().center()).length()
            };
            cost.push((d, ti, bi));
        }
    }
    cost.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut out = vec![None; c.annots.len()];
    let mut used = vec![false; synced.annots.len()];
    for (_, ti, bi) in cost {
        if out[ti].is_none() && !used[bi] {
            out[ti] = Some(bi);
            used[bi] = true;
        }
    }
    out
}

/// Where the annotations of what a document carries are now, and its pages as they are.
struct Survey {
    /// Each annotation's page and bounds, by its markup's place in the list.
    at: HashMap<usize, Vec<(usize, PdfRect)>>,
    /// View to PDF space of the pages with annotations.
    maps: HashMap<usize, crate::render::ViewToUser>,
    /// Each page's turn (degrees), once read (`Survey::rotation`), and size (view points).
    rotation: std::cell::RefCell<Vec<Option<u16>>>,
    sizes: Vec<egui::Vec2>,
}

/// Where the markups' annotations are. `annotated` (by page, as `annotated_pages`
/// says) leaves pages with none unread, when it counts the pages alike.
fn survey(doc: &PdfDocument, c: &Carried, annotated: Option<&[bool]>) -> Option<Survey> {
    let sizes = crate::render::page_sizes(doc).ok()?;
    let annotated = annotated.filter(|a| a.len() == sizes.len());
    let mut sv = Survey { at: HashMap::new(), maps: HashMap::new(), rotation: std::cell::RefCell::new(vec![None; sizes.len()]), sizes };
    for pi in (0..sv.sizes.len()).filter(|&i| annotated.is_none_or(|a| a[i])) {
        let Ok(page) = doc.pages().get(pi as PdfPageIndex) else { continue };
        let mut found = false;
        for a in page.annotations().iter() {
            // A markup is where its first part is.
            if let (Some((k, 0)), Ok(b)) = (a.name().and_then(|n| index_of(&c.token, &n)), a.bounds()) {
                sv.at.entry(k).or_default().push((pi, b));
                found = true;
            }
        }
        sv.rotation.borrow_mut()[pi] = Some(page.rotation().map_or(0, rotate_degrees));
        if found {
            if let Ok(m) = crate::render::ViewToUser::for_page(&page) {
                sv.maps.insert(pi, m);
            }
        }
    }
    Some(sv)
}

impl Survey {
    /// Page `pi`'s turn (degrees), read from `doc` the first time it's asked for
    /// where the survey didn't read it.
    fn rotation(&self, doc: &PdfDocument, pi: usize) -> Option<u16> {
        let known = *self.rotation.borrow().get(pi)?;
        known.or_else(|| {
            let r = doc.pages().get(pi as PdfPageIndex).ok().map(|p| p.rotation().map_or(0, rotate_degrees))?;
            self.rotation.borrow_mut()[pi] = Some(r);
            Some(r)
        })
    }

    /// How far page `pi` has turned (degrees) since it was exported page `page`, and the size it had then.
    fn turned(&self, doc: &PdfDocument, c: &Carried, page: usize, pi: usize) -> Option<(i32, egui::Vec2)> {
        let then = c.pages.get(page)?;
        let d = (360 + self.rotation(doc, pi)? as i32 - then.rotate as i32) % 360;
        (d != 0).then(|| (d, egui::vec2(then.size[0], then.size[1])))
    }
}

/// Where each exported page with scales is now (a copy of it too), found by
/// its size and what it's drawn with (`look`): where it was, if it's still
/// there, and its copies (pages with its annotations, all of them), without looking
/// at every page of a big set; else wherever it went. A page with another
/// page's annotations isn't it (pages drawn alike, from a template, are told apart
/// by their markups), and a blank page is found only where it was. A page
/// changed in another app (or saved over by one) isn't found, and its scales
/// are let go rather than put on the wrong sheet, unless it's still where it
/// was, the same size, with its own annotations on it (`kept`): something drawn
/// on it there (a mark flattened in Revu) doesn't make it another sheet. (Pages drawn exactly alike
/// with no markups can't be told apart at all.)
fn homes(doc: &PdfDocument, c: &Carried, sv: &Survey) -> HashMap<usize, Vec<usize>> {
    // Which annotations each exported page had, and which each page has now.
    let mut had: HashMap<usize, BTreeSet<usize>> = HashMap::new();
    let mut held: HashMap<usize, BTreeSet<usize>> = HashMap::new();
    for (k, a) in c.annots.iter().enumerate() {
        had.entry(a.page).or_default().insert(k);
        for (pi, _) in sv.at.get(&k).into_iter().flatten() {
            held.entry(*pi).or_default().insert(k);
        }
    }
    let mut copies: HashMap<usize, Vec<usize>> = HashMap::new();
    for (q, ks) in &held {
        if let Some(p) = had.iter().find(|(_, all)| *all == ks).map(|(p, _)| *p) {
            copies.entry(p).or_default().push(*q);
        }
    }
    let mut looks: HashMap<usize, (u64, u64)> = HashMap::new();
    let mut fits = |p: usize, q: usize| -> bool {
        let (Some(then), Some(size), Some(rot)) = (c.pages.get(p), sv.sizes.get(q), sv.rotation(doc, q)) else { return false };
        let Some(want) = then.look else { return false };
        if (upright(*size, rot) - then.upright()).length() > 0.5 {
            return false;
        }
        // No other page's annotations on it (pages drawn alike, a template's, are told apart by their markups).
        let empty = BTreeSet::new();
        if !held.get(&q).unwrap_or(&empty).is_subset(had.get(&p).unwrap_or(&empty)) || want == 0 && p != q {
            return false;
        }
        // As this version tells it, or as an earlier one did (texts' bounds in it).
        let (now, legacy) = *looks.entry(q).or_insert_with(|| doc.pages().get(q as PdfPageIndex).map_or((u64::MAX, u64::MAX), |pg| (look(&pg), legacy_look(&pg))));
        want == now || want == legacy
    };
    let mut out = HashMap::new();
    let pages: BTreeSet<usize> = c.scales.iter().map(|s| s.page).collect();
    // Whether page q has some of exported page p's annotations, and whether any of them are left at all.
    let holds = |p: usize, q: usize| held.get(&q).is_some_and(|on| had.get(&p).is_some_and(|own| !on.is_disjoint(own)));
    let left = |p: usize| had.get(&p).is_some_and(|own| own.iter().any(|k| sv.at.contains_key(k)));
    // Still where it was, the same size, holding its own annotations and no other page's:
    // it, though something has been drawn on it since (a stamp or signature flattened in Revu).
    let kept = |p: usize| {
        let (Some(then), Some(size), Some(rot)) = (c.pages.get(p), sv.sizes.get(p), sv.rotation(doc, p)) else { return false };
        let own = held.get(&p).is_some_and(|on| had.get(&p).is_some_and(|all| on.is_subset(all)));
        then.look.is_some() && own && holds(p, p) && (upright(*size, rot) - then.upright()).length() <= 0.5
    };
    for p in pages {
        let mut to: Vec<usize> = if fits(p, p) && (holds(p, p) || !left(p)) || kept(p) {
            std::iter::once(p).chain(copies.get(&p).into_iter().flatten().copied().filter(|&q| q != p)).filter(|&q| fits(p, q) || q == p && kept(p)).collect()
        } else {
            // Moved, or its annotations were: the pages like it with its annotations, else the one page like it.
            let like: Vec<usize> = (0..sv.sizes.len()).filter(|&q| fits(p, q)).collect();
            let with: Vec<usize> = like.iter().copied().filter(|&q| holds(p, q)).collect();
            if !with.is_empty() {
                with
            } else if like.len() == 1 {
                like
            } else {
                Vec::new()
            }
        };
        to.dedup();
        out.insert(p, to);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annot::{Info, Reply, Style};

    fn rect(id: u64, x: f32) -> Annot {
        Annot { id, page: 0, color: [0, 0, 0], width: 2.0, kind: Kind::Rect { rect: egui::Rect::from_min_size(egui::pos2(x, 10.0), egui::vec2(50.0, 30.0)) }, wrap_w: None, group: None, style: Style::default(), info: Info::default() }
    }

    fn reply(id: u64, text: &str) -> Reply {
        Reply { id, author: "Sean".into(), at: id as i64, text: text.into() }
    }

    fn carried(annots: Vec<Annot>, origins: Vec<[usize; 3]>) -> Carried {
        Carried { token: "t".into(), annots, origins, edits_read: true, ..Default::default() }
    }

    /// Pages are told apart by whether they may have annotations, without their
    /// drawings read: none, an empty list or a null say none; a list (held directly
    /// or by reference) or anything odd says some.
    #[test]
    fn annotated_pages_are_told_without_reading_drawings() {
        use lopdf::{dictionary, Object};
        let mut doc = lopdf::Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let annot = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Square", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()] });
        let list = doc.add_object(vec![Object::Reference(annot)]);
        let empty = doc.add_object(Vec::<Object>::new());
        let annots: Vec<Option<Object>> = vec![
            None,
            Some(Vec::<Object>::new().into()),
            Some(vec![Object::Reference(annot)].into()),
            Some(Object::Reference(list)),
            Some(Object::Reference(empty)),
            Some(Object::Null),
            Some(Object::Integer(3)),
        ];
        let kids: Vec<Object> = annots
            .into_iter()
            .map(|a| {
                let mut page = dictionary! { "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()] };
                if let Some(a) = a {
                    page.set("Annots", a);
                }
                doc.add_object(page).into()
            })
            .collect();
        let n = kids.len() as i64;
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => n }));
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        assert_eq!(annotated_pages(&bytes), Some(vec![false, false, true, true, false, false, true]));
        assert_eq!(annotated_pages(b"not a pdf"), None);
        // A node of the tree without its /Type and with one kid (a page with a
        // comment): lopdf counts the node as the page, so nothing is told.
        let page = match doc.objects.get(&pages_id) {
            Some(Object::Dictionary(d)) => d.get(b"Kids").unwrap().as_array().unwrap()[2].as_reference().unwrap(),
            _ => unreachable!(),
        };
        let node = doc.add_object(dictionary! { "Parent" => pages_id, "Kids" => vec![Object::Reference(page)], "Count" => 1 });
        doc.get_dictionary_mut(page).unwrap().set("Parent", node);
        if let Some(Object::Dictionary(d)) = doc.objects.get_mut(&pages_id) {
            d.get_mut(b"Kids").unwrap().as_array_mut().unwrap()[2] = Object::Reference(node);
        }
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        assert_eq!(annotated_pages(&bytes), None);
    }

    /// Exported with three markups, taken in as ids 1-3; then changed in Revu and in Greenline.
    #[test]
    fn changes_made_elsewhere_come_in_and_greenlines_win_where_both_changed() {
        let first = carried(vec![rect(1, 0.0), rect(2, 100.0), rect(3, 200.0), rect(4, 300.0)], vec![[0, 0, 0], [1, 0, 0], [2, 0, 0], [3, 0, 0]]);
        let synced = Synced::of(&first, [1, 2, 3, 4]);
        let mut ours = first.annots.clone();
        // Greenline: 2 moved, 4 deleted, a new markup 5, a reply on 3.
        ours[1] = rect(2, 110.0);
        ours.remove(3);
        ours.push(rect(5, 500.0));
        ours[2].info.replies.push(reply(7, "mine"));
        // Revu: 1 moved, 2 moved too, 3 deleted... no: 3 kept with a reply, 4 recoloured, a copy of 1 added.
        let mut t1 = rect(9, 20.0);
        t1.info.replies.push(reply(8, "from Revu"));
        let mut t3 = rect(9, 200.0);
        t3.info.replies.push(reply(6, "theirs"));
        let mut t4 = rect(9, 300.0);
        t4.color = [255, 0, 0];
        let back = carried(vec![t1, rect(9, 130.0), t3, t4, rect(9, 40.0)], vec![[0, 0, 0], [1, 0, 0], [2, 0, 0], [3, 0, 0], [0, 1, 0]]);
        let mut next = 6;
        let (m, now) = merge(&back, &mut ours, &synced, &mut next).unwrap();
        let by = |id: u64| ours.iter().find(|a| a.id == id).cloned();
        // 1: moved there, untouched here: taken, with Revu's reply.
        assert_eq!(by(1).unwrap().bounds().min.x, rect(0, 20.0).bounds().min.x);
        assert_eq!(by(1).unwrap().info.replies, vec![reply(8, "from Revu")]);
        // 2: moved in both: Greenline's kept.
        assert_eq!(by(2).unwrap().bounds().min.x, rect(0, 110.0).bounds().min.x);
        // 3: both replies, oldest first.
        assert_eq!(by(3).unwrap().info.replies, vec![reply(6, "theirs"), reply(7, "mine")]);
        // 4: deleted here, recoloured there: stays deleted.
        assert!(by(4).is_none());
        // 5 is Greenline's own; the copy made in Revu comes in as 6.
        assert!(by(5).is_some());
        assert_eq!(by(6).unwrap().bounds().min.x, rect(0, 40.0).bounds().min.x);
        assert_eq!(next, 7);
        assert_eq!(m, Merged { taken: 1, added: 1, removed: 0, replies: 2, kept: vec![2, 4], pages_moved: false });
        // Opened again with nothing changed anywhere: nothing more.
        let before = ours.clone();
        let (again, _) = merge(&back, &mut ours, &now, &mut next).unwrap();
        assert!(!again.changed() && again.kept.is_empty(), "{again:?}");
        assert_eq!(ours, before);
    }

    /// A copy made in Revu on a page before the original's comes first in the
    /// file: the original is still told by what it is, not where it comes.
    #[test]
    fn a_copy_on_an_earlier_page_is_a_new_markup() {
        let mut a = rect(1, 0.0);
        a.page = 1;
        let first = carried(vec![a.clone()], vec![[0, 0, 0]]);
        let synced = Synced::of(&first, [1]);
        let mut ours = vec![a.clone()];
        ours[0].info.comment = "mine".into();
        let mut copy = a.clone();
        copy.page = 0;
        let back = carried(vec![copy, a], vec![[0, 0, 0], [0, 1, 0]]);
        let mut next = 2;
        let (m, now) = merge(&back, &mut ours, &synced, &mut next).unwrap();
        assert_eq!(m, Merged { added: 1, ..Default::default() });
        assert_eq!(ours.iter().map(|a| (a.id, a.page, a.info.comment.as_str())).collect::<Vec<_>>(), vec![(1, 1, "mine"), (2, 0, "")]);
        // Opened again: the same.
        let before = ours.clone();
        let (again, _) = merge(&back, &mut ours, &now, &mut next).unwrap();
        assert_eq!(again, Merged::default());
        assert_eq!(ours, before);
    }

    /// A sheet put in before theirs in Revu: nothing is taken in (nor deleted
    /// and added again), and that's said.
    #[test]
    fn nothing_comes_in_when_pages_shift_there() {
        let first = carried(vec![rect(1, 0.0), rect(2, 100.0)], vec![[0, 0, 0], [1, 0, 0]]);
        let synced = Synced::of(&first, [1, 2]);
        let mut ours = first.annots.clone();
        ours[1].info.comment = "mine".into();
        let mut shifted: Vec<Annot> = first.annots.iter().map(|a| Annot { page: 1, ..a.clone() }).collect();
        shifted[0].color = [255, 0, 0];
        let back = carried(shifted, vec![[0, 0, 0], [1, 0, 0]]);
        let before = ours.clone();
        let (m, now) = merge(&back, &mut ours, &synced, &mut 3).unwrap();
        assert_eq!(m, Merged { pages_moved: true, ..Default::default() });
        assert_eq!(ours, before);
        assert_eq!(now, synced);
        // The same with the one on the moved sheet also edited there.
        let mut both = first.annots.iter().map(|a| Annot { page: 1, color: [9, 9, 9], ..a.clone() }).collect::<Vec<_>>();
        both[0].page = 0;
        both[0].color = [0, 0, 0];
        let synced2 = Synced::of(&carried(vec![rect(1, 0.0), Annot { page: 0, ..rect(2, 100.0) }], vec![[0, 0, 0], [1, 0, 0]]), [1, 2]);
        let back = carried(both, vec![[0, 0, 0], [1, 0, 0]]);
        let (m, _) = merge(&back, &mut ours, &synced2, &mut 3).unwrap();
        assert!(m.pages_moved);
    }


    /// An id of a markup deleted here is never given to another (whose thread
    /// would then pick up replies written there to the one deleted).
    #[test]
    fn ids_taken_before_are_never_reused() {
        let first = carried(vec![rect(1, 0.0), rect(2, 100.0)], vec![[0, 0, 0], [1, 0, 0]]);
        let synced = Synced::of(&first, [1, 2]);
        let mut ours = vec![first.annots[0].clone()];
        let mut t2 = rect(9, 100.0);
        t2.info.replies.push(reply(1, "on the one deleted"));
        let back = carried(vec![rect(9, 0.0), rect(9, 50.0), t2], vec![[0, 0, 0], [0, 1, 0], [1, 0, 0]]);
        // As the markups file gives it: past what it has.
        let mut next = 2;
        let (m, now) = merge(&back, &mut ours, &synced, &mut next).unwrap();
        assert_eq!(m.added, 1);
        assert_eq!(ours.iter().map(|a| a.id).collect::<Vec<_>>(), vec![1, 3]);
        assert!(ours.iter().all(|a| a.info.replies.is_empty()));
        let mut ids: Vec<u64> = now.annots.iter().map(|s| s.annot.id).collect();
        ids.sort();
        assert_eq!(ids, vec![1, 2, 3]);
    }

    /// Read without what its annotations say now: no merge (it would undo what came in before).
    #[test]
    fn no_merge_without_the_files_edits() {
        let first = carried(vec![rect(1, 0.0)], vec![[0, 0, 0]]);
        let synced = Synced::of(&first, [1]);
        let back = Carried { edits_read: false, ..carried(vec![rect(9, 30.0)], vec![[0, 0, 0]]) };
        assert!(merge(&back, &mut first.annots.clone(), &synced, &mut 2).is_none());
    }

    #[test]
    fn markups_deleted_elsewhere_go_unless_changed_here() {
        let first = carried(vec![rect(1, 0.0), rect(2, 100.0)], vec![[0, 0, 0], [1, 0, 0]]);
        let synced = Synced::of(&first, [1, 2]);
        let mut ours = first.annots.clone();
        ours[1].info.comment = "check this".into();
        let back = carried(vec![], vec![]);
        let (m, _) = merge(&back, &mut ours, &synced, &mut 3).unwrap();
        assert_eq!(ours.iter().map(|a| a.id).collect::<Vec<_>>(), vec![2]);
        assert_eq!((m.removed, m.kept), (1, vec![2]));
        // Another export saved over it: left alone.
        let other = Carried { token: "u".into(), ..back };
        assert!(merge(&other, &mut ours, &synced, &mut 3).is_none());
    }

    #[test]
    fn replies_taken_back_or_edited_elsewhere_follow_unless_edited_here() {
        let mut a = rect(1, 0.0);
        a.info.replies = vec![reply(1, "a"), reply(2, "b"), reply(3, "c")];
        let first = carried(vec![a.clone()], vec![[0, 0, 0]]);
        let synced = Synced::of(&first, [1]);
        let mut ours = vec![a.clone()];
        ours[0].info.replies[1].text = "b, edited here".into();
        let mut t = a;
        t.info.replies = vec![reply(1, "a, edited there"), reply(2, "b, edited there")];
        let back = carried(vec![t], vec![[0, 0, 0]]);
        merge(&back, &mut ours, &synced, &mut 2).unwrap();
        assert_eq!(ours[0].info.replies, vec![reply(1, "a, edited there"), reply(2, "b, edited here")]);
    }
}
