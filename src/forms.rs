//! A PDF's own form fields (AcroForm): read to show them for filling in, and
//! filled with the values a reviewer typed, as an incremental update on the
//! source's bytes (`fill`), which is what PDFium then opens (`pages::Held`).
//! The source file itself is never changed: the values live in the markups
//! file, by each field's full name, as the PDF writes them (`/V`: a text, an
//! option, or a box's state name; `Off` for a box left clear).
//!
//! Text and choice fields lose their old look when filled, and PDFium draws
//! them anew from the value (and writes that look into exports); `NeedAppearances`
//! asks Revu and Acrobat to do the same. Check boxes and radio buttons keep their
//! own looks: only which one shows (`/AS`) changes.

use lopdf::{Dictionary, Object, ObjectId};
use std::collections::{BTreeMap, HashMap};

/// Values filled in, by field name.
pub type Values = BTreeMap<String, String>;

/// A box's value when clear.
pub const OFF: &str = "Off";

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text { multiline: bool, max_len: Option<usize>, password: bool },
    Check,
    Radio,
    /// A drop-down (`list` false: one shown at a time, `editable`: own text allowed) or a list.
    /// Options as (value written, label shown).
    Choice { options: Vec<(String, String)>, editable: bool, list: bool },
}

/// One field: its full name, kind, the value the file has, and where it shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub value: String,
    pub read_only: bool,
    pub widgets: Vec<Widget>,
}

impl Field {
    /// A password field: never filled in (what's typed would be kept in the
    /// markups file and written into exports).
    pub fn is_password(&self) -> bool {
        matches!(self.kind, Kind::Text { password: true, .. })
    }
}

/// Where a field shows: the source page (from 0), the box in PDF user space
/// ([left, bottom, right, top]), and for a box or button, the state it's on in.
#[derive(Clone, Debug, PartialEq)]
pub struct Widget {
    pub page: usize,
    pub rect: [f32; 4],
    pub on: Option<String>,
    id: Option<ObjectId>,
}

/// The fields the PDF in `bytes` has that can be filled in (signatures and push buttons left out).
pub fn read(bytes: &[u8]) -> anyhow::Result<Vec<Field>> {
    let doc = crate::native::load_light(bytes)?;
    Ok(read_doc(&doc).into_iter().map(|(f, _)| f).collect())
}

/// Each field, with its own object (where `/V` goes) if it has one.
fn read_doc(doc: &lopdf::Document) -> Vec<(Field, Option<ObjectId>)> {
    let Ok(form) = doc.catalog().and_then(|c| c.get_deref(b"AcroForm", doc)).and_then(Object::as_dict) else { return Vec::new() };
    let Ok(fields) = form.get_deref(b"Fields", doc).and_then(Object::as_array) else { return Vec::new() };
    // Each annotation's page.
    let mut page_of: HashMap<ObjectId, usize> = HashMap::new();
    for (i, (_, page_id)) in doc.get_pages().into_iter().enumerate() {
        if let Ok(annots) = doc.get_dictionary(page_id).and_then(|p| p.get_deref(b"Annots", doc)).and_then(Object::as_array) {
            for a in annots {
                if let Object::Reference(id) = a {
                    page_of.insert(*id, i);
                }
            }
        }
    }
    let mut out = Vec::new();
    for f in fields {
        walk(doc, f, &Inherited::default(), &page_of, &mut out, 0);
    }
    out
}

/// What a field takes from the fields above it.
#[derive(Clone, Default)]
struct Inherited {
    name: String,
    ft: Option<Vec<u8>>,
    flags: i64,
    value: Option<Object>,
    opt: Option<Object>,
    max_len: Option<i64>,
}

fn walk(doc: &lopdf::Document, node: &Object, up: &Inherited, page_of: &HashMap<ObjectId, usize>, out: &mut Vec<(Field, Option<ObjectId>)>, depth: usize) {
    if depth > 32 {
        return;
    }
    let (id, dict) = match node {
        Object::Reference(id) => match doc.get_dictionary(*id) {
            Ok(d) => (Some(*id), d),
            Err(_) => return,
        },
        Object::Dictionary(d) => (None, d),
        _ => return,
    };
    let mut here = up.clone();
    if let Ok(t) = dict.get(b"T").and_then(lopdf::decode_text_string) {
        here.name = if up.name.is_empty() { t } else { format!("{}.{t}", up.name) };
    }
    if let Ok(ft) = dict.get_deref(b"FT", doc).and_then(Object::as_name) {
        here.ft = Some(ft.to_vec());
    }
    if let Ok(ff) = dict.get_deref(b"Ff", doc).and_then(Object::as_i64) {
        here.flags = ff;
    }
    if let Ok(v) = dict.get_deref(b"V", doc) {
        here.value = Some(v.clone());
    }
    if let Ok(o) = dict.get_deref(b"Opt", doc) {
        here.opt = Some(o.clone());
    }
    if let Ok(m) = dict.get_deref(b"MaxLen", doc).and_then(Object::as_i64) {
        here.max_len = Some(m);
    }
    let kids: Vec<&Object> = dict.get_deref(b"Kids", doc).and_then(Object::as_array).map(|k| k.iter().collect()).unwrap_or_default();
    let is_field = |k: &Object| match k {
        Object::Reference(id) => doc.get_dictionary(*id).is_ok_and(|d| d.has(b"T")),
        Object::Dictionary(d) => d.has(b"T"),
        _ => false,
    };
    // Kids that are fields of their own: further down.
    if kids.iter().any(|k| is_field(k)) {
        for k in kids.iter().filter(|k| is_field(k)) {
            walk(doc, k, &here, page_of, out, depth + 1);
        }
        return;
    }
    // A field: its widgets are its kids, or itself.
    let widgets: Vec<(Option<ObjectId>, &Dictionary)> = if kids.is_empty() {
        vec![(id, dict)]
    } else {
        kids.iter()
            .filter_map(|k| match k {
                Object::Reference(wid) => doc.get_dictionary(*wid).ok().map(|d| (Some(*wid), d)),
                Object::Dictionary(d) => Some((None, d)),
                _ => None,
            })
            .collect()
    };
    let flags = here.flags;
    let kind = match here.ft.as_deref() {
        Some(b"Tx") => Kind::Text { multiline: flags & (1 << 12) != 0, max_len: here.max_len.filter(|m| *m > 0).map(|m| m as usize), password: flags & (1 << 13) != 0 },
        Some(b"Btn") if flags & (1 << 16) != 0 => return,
        Some(b"Btn") if flags & (1 << 15) != 0 => Kind::Radio,
        Some(b"Btn") => Kind::Check,
        Some(b"Ch") => Kind::Choice { options: options(doc, here.opt.as_ref()), editable: flags & (1 << 18) != 0, list: flags & (1 << 17) == 0 },
        _ => return,
    };
    let value = match &here.value {
        Some(Object::Name(n)) => String::from_utf8_lossy(n).into_owned(),
        Some(Object::Array(a)) => a.first().and_then(|o| lopdf::decode_text_string(o).ok()).unwrap_or_default(),
        Some(o) => lopdf::decode_text_string(o).unwrap_or_default(),
        None if matches!(kind, Kind::Check | Kind::Radio) => OFF.into(),
        None => String::new(),
    };
    let widgets: Vec<Widget> = widgets
        .into_iter()
        .filter_map(|(wid, w)| {
            let page = wid.and_then(|i| page_of.get(&i).copied())?;
            let r: Vec<f32> = w.get_deref(b"Rect", doc).and_then(Object::as_array).ok()?.iter().filter_map(|o| o.as_float().ok()).collect();
            if r.len() != 4 {
                return None;
            }
            let rect = [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])];
            let on = w
                .get_deref(b"AP", doc)
                .and_then(Object::as_dict)
                .and_then(|ap| ap.get_deref(b"N", doc))
                .and_then(Object::as_dict)
                .ok()
                .and_then(|n| n.iter().map(|(k, _)| String::from_utf8_lossy(k).into_owned()).find(|k| k != OFF));
            Some(Widget { page, rect, on, id: wid })
        })
        .collect();
    if widgets.is_empty() || here.name.is_empty() {
        return;
    }
    let field = Field { name: here.name, kind, value, read_only: flags & 1 != 0, widgets };
    // Where its value goes: its own object, or (a lone widget made one with it) that.
    out.push((field, id));
}

/// A choice field's options: each a text, or [value, label].
fn options(doc: &lopdf::Document, opt: Option<&Object>) -> Vec<(String, String)> {
    let Some(Object::Array(a)) = opt else { return Vec::new() };
    a.iter()
        .filter_map(|o| {
            let o = match o {
                Object::Reference(id) => doc.get_object(*id).ok()?,
                o => o,
            };
            match o {
                Object::Array(pair) if pair.len() >= 2 => Some((lopdf::decode_text_string(&pair[0]).ok()?, lopdf::decode_text_string(&pair[1]).ok()?)),
                o => lopdf::decode_text_string(o).ok().map(|s| (s.clone(), s)),
            }
        })
        .collect()
}

/// `bytes` with `values` filled in (fields it hasn't are passed over), as an
/// update appended to them: the bytes before are left as they were.
pub fn fill(bytes: Vec<u8>, values: &Values) -> anyhow::Result<Vec<u8>> {
    if values.is_empty() {
        return Ok(bytes);
    }
    let prev = crate::native::load_light(&bytes)?;
    let fields = read_doc(&prev);
    let mut doc = lopdf::IncrementalDocument::create_from(bytes, prev);
    let mut drawn_anew = false;
    for (field, id) in &fields {
        let Some(v) = values.get(&field.name) else { continue };
        let Some(id) = id else { continue };
        // A password is never written into a file (one saved by an older build included).
        if field.is_password() {
            continue;
        }
        let value = match field.kind {
            Kind::Check | Kind::Radio => Object::Name(v.as_bytes().to_vec()),
            _ => lopdf::text_string(v),
        };
        doc.opt_clone_object_to_new_document(*id)?;
        let d = doc.new_document.get_object_mut(*id)?.as_dict_mut()?;
        d.set("V", value);
        // A choice's picked options by number would say otherwise.
        d.remove(b"I");
        for w in &field.widgets {
            let Some(wid) = w.id else { continue };
            doc.opt_clone_object_to_new_document(wid)?;
            let wd = doc.new_document.get_object_mut(wid)?.as_dict_mut()?;
            match field.kind {
                Kind::Check | Kind::Radio => {
                    let state = if w.on.as_deref() == Some(v.as_str()) { v.as_str() } else { OFF };
                    wd.set("AS", Object::Name(state.as_bytes().to_vec()));
                }
                _ => {
                    wd.remove(b"AP");
                    drawn_anew = true;
                }
            }
        }
    }
    if drawn_anew {
        // Viewers draw the looks taken away anew (PDFium does it either way).
        let root = doc.get_prev_documents().trailer.get(b"Root").and_then(Object::as_reference)?;
        let form = doc.get_prev_documents().get_dictionary(root)?.get(b"AcroForm")?.clone();
        match form {
            Object::Reference(fid) => {
                doc.opt_clone_object_to_new_document(fid)?;
                doc.new_document.get_object_mut(fid)?.as_dict_mut()?.set("NeedAppearances", true);
            }
            Object::Dictionary(mut f) => {
                f.set("NeedAppearances", true);
                doc.opt_clone_object_to_new_document(root)?;
                doc.new_document.get_object_mut(root)?.as_dict_mut()?.set("AcroForm", f);
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

/// `bytes` with no form: each field's widget made a plain annotation that
/// looks as it did (its `/AP`, in the state `/AS` says), as an update appended.
/// Pages copied out of it into another document (`pages::open`) bring no
/// fields along: PDFium's form layer crashes on fields copied in.
pub fn unform(bytes: Vec<u8>) -> anyhow::Result<Vec<u8>> {
    let prev = crate::native::load_light(&bytes)?;
    let mut doc = lopdf::IncrementalDocument::create_from(bytes, prev);
    let pages: Vec<ObjectId> = doc.get_prev_documents().get_pages().into_values().collect();
    let plain = |d: &mut lopdf::Dictionary| {
        d.set("Subtype", Object::Name(b"Stamp".to_vec()));
        for k in [&b"Parent"[..], b"FT", b"Ff", b"T", b"TU", b"TM", b"V", b"DV", b"Kids", b"Opt", b"AA", b"A"] {
            d.remove(k);
        }
    };
    let is_widget = |d: &lopdf::Dictionary| d.get(b"Subtype").and_then(Object::as_name).is_ok_and(|n| n == b"Widget");
    for page in pages {
        let prev = doc.get_prev_documents();
        let Ok(annots) = prev.get_dictionary(page).and_then(|d| d.get_deref(b"Annots", prev)).and_then(Object::as_array).cloned() else { continue };
        let mut inline = false;
        for a in &annots {
            match a {
                Object::Reference(id) => {
                    if !doc.get_prev_documents().get_dictionary(*id).is_ok_and(is_widget) {
                        continue;
                    }
                    doc.opt_clone_object_to_new_document(*id)?;
                    plain(doc.new_document.get_object_mut(*id)?.as_dict_mut()?);
                }
                Object::Dictionary(d) if is_widget(d) => inline = true,
                _ => {}
            }
        }
        if inline {
            let annots = annots.into_iter().map(|a| match a {
                Object::Dictionary(mut d) if is_widget(&d) => {
                    plain(&mut d);
                    Object::Dictionary(d)
                }
                a => a,
            });
            let annots = Object::Array(annots.collect());
            doc.opt_clone_object_to_new_document(page)?;
            doc.new_document.get_object_mut(page)?.as_dict_mut()?.set("Annots", annots);
        }
    }
    let root = doc.get_prev_documents().trailer.get(b"Root").and_then(Object::as_reference)?;
    doc.opt_clone_object_to_new_document(root)?;
    doc.new_document.get_object_mut(root)?.as_dict_mut()?.remove(b"AcroForm");
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

/// A sample form, for tests (here and the worker's).
#[doc(hidden)]
pub mod tests {
    use super::*;
    use lopdf::{dictionary, Document, Stream};

    /// A one-page form: a text field `name`, a check box `agree` (on state `Yes`),
    /// radio buttons `size` (`S`, `L`) under a parent `order`, and a drop-down `color`.
    pub fn sample() -> Vec<u8> {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
        let look = |doc: &mut Document, s: &str| doc.add_object(Stream::new(dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),12.into(),12.into()]}, s.as_bytes().to_vec()));
        let rect = |l: i64, b: i64, r: i64, t: i64| Object::Array(vec![l.into(), b.into(), r.into(), t.into()]);
        let name = doc.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Tx","T"=>Object::string_literal("name"),"Rect"=>rect(20,700,300,720),"DA"=>Object::string_literal("/Helv 12 Tf 0 g"),"F"=>4});
        let (yes, off) = (look(&mut doc, "0 0 12 12 re f"), look(&mut doc, ""));
        let agree = doc.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Btn","T"=>Object::string_literal("agree"),"V"=>Object::Name(b"Off".to_vec()),"AS"=>Object::Name(b"Off".to_vec()),
            "Rect"=>rect(20,660,32,672),"F"=>4,"AP"=>dictionary!{"N"=>dictionary!{"Yes"=>yes,"Off"=>off}}});
        let order = doc.new_object_id();
        let size = doc.new_object_id();
        let mut radios = Vec::new();
        for (state, x) in [("S", 20), ("L", 60)] {
            let (on, off) = (look(&mut doc, "0 0 12 12 re f"), look(&mut doc, ""));
            radios.push(Object::Reference(doc.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Widget","Parent"=>size,"Rect"=>rect(x,620,x+12,632),"F"=>4,"AS"=>Object::Name(b"Off".to_vec()),
                "AP"=>dictionary!{"N"=>Dictionary::from_iter([(state, Object::Reference(on)), ("Off", Object::Reference(off))])}})));
        }
        doc.objects.insert(size, Object::Dictionary(dictionary! {"FT"=>"Btn","Ff"=>1<<15,"T"=>Object::string_literal("size"),"Parent"=>order,"Kids"=>radios.clone()}));
        doc.objects.insert(order, Object::Dictionary(dictionary! {"T"=>Object::string_literal("order"),"Kids"=>vec![Object::Reference(size)]}));
        let color = doc.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Ch","Ff"=>1<<17,"T"=>Object::string_literal("color"),"Rect"=>rect(20,580,200,600),
            "Opt"=>vec![Object::string_literal("Red"), Object::Array(vec![Object::string_literal("G"), Object::string_literal("Green")])],"DA"=>Object::string_literal("/Helv 10 Tf 0 g"),"F"=>4});
        let mut annots = vec![Object::Reference(name), Object::Reference(agree), Object::Reference(color)];
        annots.extend(radios);
        let content = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
        let page = doc.add_object(dictionary! {"Type"=>"Page","Parent"=>pages_id,"MediaBox"=>vec![0.into(),0.into(),612.into(),792.into()],"Contents"=>content,"Annots"=>annots});
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}));
        let form = doc.add_object(dictionary! {"Fields"=>vec![name.into(), agree.into(), order.into(), color.into()],"DR"=>dictionary!{"Font"=>dictionary!{"Helv"=>font}},"DA"=>Object::string_literal("/Helv 0 Tf 0 g")});
        let cat = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages_id,"AcroForm"=>form});
        doc.trailer.set("Root", cat);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn fields_are_read_with_their_kinds_names_and_places() {
        let fields = read(&sample()).unwrap();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["name", "agree", "order.size", "color"]);
        assert!(matches!(fields[0].kind, Kind::Text { multiline: false, .. }));
        assert_eq!(fields[0].widgets[0].rect, [20.0, 700.0, 300.0, 720.0]);
        assert_eq!((fields[1].kind.clone(), fields[1].value.as_str(), fields[1].widgets[0].on.as_deref()), (Kind::Check, "Off", Some("Yes")));
        assert_eq!(fields[2].kind, Kind::Radio);
        assert_eq!(fields[2].widgets.iter().map(|w| w.on.clone().unwrap()).collect::<Vec<_>>(), ["S", "L"]);
        assert_eq!(fields[3].kind, Kind::Choice { options: vec![("Red".into(), "Red".into()), ("G".into(), "Green".into())], editable: false, list: false });
    }

    #[test]
    fn filled_values_read_back_and_the_bytes_before_stay() {
        let src = sample();
        let values: Values = [("name", "Carmen Ruiz"), ("agree", "Yes"), ("order.size", "L"), ("color", "G"), ("missing", "x")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let out = fill(src.clone(), &values).unwrap();
        assert!(out.starts_with(&src), "an update appended");
        let fields = read(&out).unwrap();
        let got: Vec<(&str, &str)> = fields.iter().map(|f| (f.name.as_str(), f.value.as_str())).collect();
        assert_eq!(got, [("name", "Carmen Ruiz"), ("agree", "Yes"), ("order.size", "L"), ("color", "G")]);
        // The right radio button shows on, the other off; the text's old look is gone.
        let doc = lopdf::Document::load_mem(&out).unwrap();
        let states: Vec<Vec<u8>> = fields[2].widgets.iter().map(|w| doc.get_dictionary(w.id.unwrap()).unwrap().get(b"AS").unwrap().as_name().unwrap().to_vec()).collect();
        assert_eq!(states, [b"Off".to_vec(), b"L".to_vec()]);
        let form = doc.catalog().unwrap().get_deref(b"AcroForm", &doc).unwrap().as_dict().unwrap();
        assert!(form.get(b"NeedAppearances").unwrap().as_bool().unwrap());
        // Without a form: no fields, plain annotations in their place, the bytes before kept.
        let plain = unform(out.clone()).unwrap();
        assert!(plain.starts_with(&out) && read(&plain).unwrap().is_empty());
        let doc = lopdf::Document::load_mem(&plain).unwrap();
        let page = doc.get_pages()[&1];
        let kinds: Vec<Vec<u8>> = doc.get_page_annotations(page).unwrap().iter().map(|a| a.get(b"Subtype").unwrap().as_name().unwrap().to_vec()).collect();
        assert_eq!(kinds, vec![b"Stamp".to_vec(); 5]);
        // A password field is left as it is.
        let pw = {
            let mut doc = lopdf::Document::load_mem(&src).unwrap();
            let id = doc.objects.iter().find(|(_, o)| o.as_dict().is_ok_and(|d| d.get(b"T").ok().and_then(|t| t.as_str().ok()) == Some(b"name"))).map(|(id, _)| *id).unwrap();
            doc.get_object_mut(id).unwrap().as_dict_mut().unwrap().set("Ff", 1i64 << 13);
            let mut out = Vec::new();
            doc.save_to(&mut out).unwrap();
            out
        };
        assert!(read(&pw).unwrap()[0].is_password());
        let filled = fill(pw.clone(), &[("name".to_string(), "hunter2".to_string())].into()).unwrap();
        assert_eq!(read(&filled).unwrap()[0].value, "");
        assert!(!filled.windows(7).any(|w| w == b"hunter2"));
        // Non-Latin text survives.
        let out = fill(src, &[("name".to_string(), "Zoë Ł.".to_string())].into()).unwrap();
        assert_eq!(read(&out).unwrap()[0].value, "Zoë Ł.");
    }
}
