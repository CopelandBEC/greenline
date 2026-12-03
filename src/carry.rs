//! Markups carried inside an editable export, so the file opened again (on
//! this machine or another, from wherever it was copied to) gives them back as
//! markups rather than as part of the sheet.
//!
//! The export attaches `greenline-markups.json` (its markups and scales) and
//! each image its stamps use (`greenline-image-<name>`), and names each stamp
//! annotation `greenline:<its markup's place in the carried list>`. Opened with no markups of its own, the
//! file's markups are read back from those (`read`): a stamp deleted in another
//! app drops its markup, and one moved there moves it. Wherever Greenline shows
//! the document, those stamps are left out (`strip`): the markups are drawn
//! instead. An export takes them out before writing its own (`remove`).
//! Flattened markups are burned into the sheet, so they aren't carried.

use crate::annot::{Annot, Kind};
use crate::measure::Scale;
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

/// The attached markups.
pub const MARKUPS: &str = "greenline-markups.json";
/// Attached stamp images, by stored name after this.
const IMAGE: &str = "greenline-image-";
/// Stamp annotations made from markups are named this and the markup's place in the carried list.
const NAME: &str = "greenline:";

/// What an editable export carries.
#[derive(Serialize, Deserialize, Default, Debug, Clone)]
pub struct Carried {
    pub annots: Vec<Annot>,
    #[serde(default)]
    pub scales: Vec<Scale>,
}

/// The name given to the stamp annotation made from the carried markup at `index`.
pub fn name(index: usize) -> String {
    format!("{NAME}{index}")
}

fn index_of(name: &str) -> Option<usize> {
    name.strip_prefix(NAME)?.parse().ok()
}

/// Our attachments in `doc`, by index.
fn attachments(doc: &PdfDocument) -> Vec<(PdfAttachmentIndex, String)> {
    let a = doc.attachments();
    a.as_range().filter_map(|i| Some((i, a.get(i).ok()?.name()))).filter(|(_, n)| n == MARKUPS || n.starts_with(IMAGE)).collect()
}

fn attachment(doc: &PdfDocument, name: &str) -> Option<Vec<u8>> {
    doc.attachments().iter().find(|a| a.name() == name)?.save_to_bytes().ok()
}

/// Whether `doc` carries markups.
pub fn carries(doc: &PdfDocument) -> bool {
    doc.attachments().iter().any(|a| a.name() == MARKUPS)
}

/// Takes the stamps made from carried markups off `doc`'s pages (only in the
/// document as opened: the file is left as it is). Nothing to do, and quick,
/// for a document that carries none.
pub fn strip(doc: &PdfDocument) -> anyhow::Result<()> {
    if !carries(doc) {
        return Ok(());
    }
    for mut page in doc.pages().iter() {
        let ours: Vec<PdfPageAnnotationIndex> = page.annotations().iter().enumerate().filter(|(_, a)| a.name().and_then(|n| index_of(&n)).is_some()).map(|(i, _)| i as PdfPageAnnotationIndex).collect();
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

/// `strip`, and the carried markups let go too: for an export about to write its own.
pub fn remove(doc: &mut PdfDocument) -> anyhow::Result<()> {
    strip(doc)?;
    for (i, _) in attachments(doc).into_iter().rev() {
        doc.attachments_mut().delete_at_index(i)?;
    }
    Ok(())
}

/// Attaches `annots` (each already a stamp named by `name` for its place here) and `scales` to
/// `doc`, with the images they use.
pub fn attach(doc: &mut PdfDocument, annots: &[Annot], scales: &[Scale]) -> anyhow::Result<()> {
    let c = Carried { annots: annots.to_vec(), scales: scales.to_vec() };
    doc.attachments_mut().create_attachment_from_bytes(MARKUPS, &serde_json::to_vec(&c)?)?;
    let images: BTreeSet<&str> = annots.iter().filter_map(|a| if let Kind::Image { image, .. } = &a.kind { Some(image.as_str()) } else { None }).collect();
    // Drawn already, so one that can't be read again now only won't come back with the markups elsewhere.
    for (image, bytes) in images.into_iter().filter_map(|i| Some((i, std::fs::read(crate::stamps::path(i)?).ok()?))) {
        doc.attachments_mut().create_attachment_from_bytes(&format!("{IMAGE}{image}"), &bytes)?;
    }
    Ok(())
}

/// The markups `doc` carries (opened as it is, not `strip`ped), where their
/// stamps are now: a markup whose stamp is gone is left out, and one whose
/// stamp was moved (to another page too) goes with it. Images its stamps use
/// that aren't in the library yet are taken in. `None` if it carries none.
pub fn read(doc: &PdfDocument) -> Option<Carried> {
    let mut c: Carried = serde_json::from_slice(&attachment(doc, MARKUPS)?).ok()?;
    // Each stamp's page and bounds, by its markup's place in the list.
    let mut at: HashMap<usize, (usize, PdfRect)> = HashMap::new();
    let mut maps: HashMap<usize, crate::render::ViewToUser> = HashMap::new();
    for (pi, page) in doc.pages().iter().enumerate() {
        let mut found = false;
        for a in page.annotations().iter() {
            if let (Some(k), Ok(b)) = (a.name().and_then(|n| index_of(&n)), a.bounds()) {
                at.insert(k, (pi, b));
                found = true;
            }
        }
        if found {
            if let Ok(m) = crate::render::ViewToUser::for_page(&page) {
                maps.insert(pi, m);
            }
        }
    }
    let center = |r: &PdfRect| egui::pos2((r.left().value + r.right().value) / 2.0, (r.bottom().value + r.top().value) / 2.0);
    let mut k = 0;
    c.annots.retain_mut(|a| {
        k += 1;
        let Some((pi, now)) = at.get(&(k - 1)) else { return false };
        let Some(m) = maps.get(pi) else { return false };
        let was = crate::render::stamp_bounds(a, m);
        let d = m.unmap(center(now)) - m.unmap(center(&was));
        if d.length() > 0.01 {
            a.translate_whole(d);
        }
        a.page = *pi;
        true
    });
    let images: BTreeSet<String> = c.annots.iter().filter_map(|a| if let Kind::Image { image, .. } = &a.kind { Some(image.clone()) } else { None }).collect();
    for image in images {
        if crate::stamps::path(&image).is_some_and(|p| !p.exists()) {
            if let Some(bytes) = attachment(doc, &format!("{IMAGE}{image}")) {
                let _ = crate::stamps::keep(&image, &bytes);
            }
        }
    }
    Some(c)
}
