//! Filling in a PDF's own form, through the app's worker, in a process of its
//! own (the worker binds PDFium, which can be bound only once per process).

use egui::{vec2, Color32};
use greenline::forms::Kind;
use greenline::pages::{Layout, PageRef, Src};
use greenline::render::{Layer, Req, Resp, Worker};
use std::time::Duration;

fn next(w: &Worker) -> Resp {
    loop {
        match w.rx.recv_timeout(Duration::from_secs(20)).expect("the worker answers") {
            // Thumbnails made meanwhile aren't what's asked about.
            Resp::Rendered { layer: Layer::Thumb, .. } => continue,
            r => return r,
        }
    }
}

/// Dark pixels inside `r` (view points) of a page rendered at 1 point a pixel.
fn ink(image: &egui::ColorImage, r: egui::Rect) -> usize {
    let mut n = 0;
    for y in r.min.y.max(0.0) as usize..(r.max.y as usize).min(image.size[1]) {
        for x in r.min.x.max(0.0) as usize..(r.max.x as usize).min(image.size[0]) {
            let c = image.pixels[y * image.size[0] + x];
            if (c.r() as u32 + c.g() as u32 + c.b() as u32) < 300 {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn form_fields_are_found_filled_in_and_kept_on_pages_moved() {
    let dir = std::env::temp_dir().join(format!("greenline-form-worker-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("XDG_DATA_HOME", dir.join("data"));
    std::env::set_var("APPDATA", dir.join("data"));
    std::env::set_var("GREENLINE_THUMB_HELPERS", "0");
    let pdf = dir.join("form.pdf");
    std::fs::write(&pdf, greenline::forms::tests::sample()).unwrap();
    let w = Worker::spawn(egui::Context::default()).unwrap();

    // As it is: its fields, where they show in view points (y down).
    w.send(Req::Open { generation: 1, path: pdf.clone(), layout: None, restore: false, fields: Default::default() });
    let Resp::Opened { generation: 1, pages, form, .. } = next(&w) else { panic!("opened") };
    assert_eq!(pages, [vec2(612.0, 792.0)]);
    let name = form.iter().find(|f| f.name == "name").expect("the text field");
    assert!(matches!(name.kind, Kind::Text { .. }));
    assert_eq!((name.page, name.rect), (0, egui::Rect::from_min_max(egui::pos2(20.0, 72.0), egui::pos2(300.0, 92.0))));
    assert_eq!(form.iter().filter(|f| f.name == "order.size").count(), 2, "a place per radio button");
    let (field, boxed) = (name.rect, form.iter().find(|f| f.name == "agree").unwrap().rect);
    let render = |generation: u64, page: usize| {
        w.keep.lock().unwrap().base.insert((7, page));
        w.send(Req::Render { generation, view: 7, page, scale: 1.0, origin: [0, 0], size: [612, 792], layer: Layer::Base, flat: Vec::new(), flat_key: 0 });
        let Resp::Rendered { image, .. } = next(&w) else { panic!("rendered") };
        image
    };
    let blank = render(1, 0);
    assert_eq!((ink(&blank, field), ink(&blank, boxed)), (0, 0));
    // The sidebar's thumbnail of a page, and the field's place on it.
    let (thumb_scale, thumb_px) = greenline::render::thumb_size(vec2(612.0, 792.0));
    let on_thumb = |r: egui::Rect| egui::Rect::from_min_max((r.min.to_vec2() * thumb_scale).to_pos2(), (r.max.to_vec2() * thumb_scale).to_pos2());
    let thumb = |generation: u64, page: usize| {
        {
            let mut k = w.keep.lock().unwrap();
            k.thumbs = [page].into_iter().collect();
            k.thumbs_generation = generation;
        }
        w.send(Req::Render { generation, view: 7, page, scale: thumb_scale, origin: [0, 0], size: thumb_px, layer: Layer::Thumb, flat: Vec::new(), flat_key: 0 });
        loop {
            match w.rx.recv_timeout(Duration::from_secs(20)).expect("the thumbnail") {
                Resp::Rendered { layer: Layer::Thumb, generation: g, page: p, image, .. } if (g, p) == (generation, page) => return image,
                _ => continue,
            }
        }
    };
    // (Kept on disk, under the page: a filled-in page mustn't find it.)
    assert_eq!(ink(&thumb(1, 0), on_thumb(field)), 0);

    // Filled in, and its only page twice over: the second is copied into the
    // arrangement, away from the form, and still shows them.
    let values: greenline::forms::Values = [("name", "Carmen Ruiz"), ("agree", "Yes")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let twice = Layout { source: 1, pages: vec![PageRef { id: 0, src: Src::Source { page: 0 }, rotate: 0 }, PageRef { id: 9, src: Src::Source { page: 0 }, rotate: 0 }] };
    w.send(Req::Relayout { from: 1, generation: 2, path: pdf.clone(), layout: Some(twice.clone()), fields: values.clone() });
    let Resp::Relaid { generation: 2, pages, form } = next(&w) else { panic!("relaid") };
    assert_eq!(pages.len(), 2);
    assert_eq!(form.iter().filter(|f| f.name == "name").map(|f| f.page).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(form.iter().find(|f| f.name == "name").unwrap().value, "", "the file's own value: what's typed is the app's");
    for page in [0, 1] {
        let image = render(2, page);
        assert!(ink(&image, field) > 30, "page {page}: the name shows");
        // (PDFium draws its own check mark: small at a pixel a point.)
        assert!(ink(&image, boxed) > 4, "page {page}: the box is ticked");
        assert!(image.pixels.iter().all(|c| *c != Color32::TRANSPARENT));
        assert!(ink(&thumb(2, page), on_thumb(field)) > 0, "page {page}: the name shows in its thumbnail");
    }

    // Exported, the values are the file's own (the page twice over too).
    let out = dir.join("filled.pdf");
    w.send(Req::Export { src: pdf.clone(), layout: Some(twice), fields: values.clone(), out: out.clone(), annots: Vec::new(), mode: greenline::render::ExportMode::Editable, author: "test".into(), scales: Vec::new() });
    assert!(matches!(next(&w), Resp::Exported(Ok(_))));
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !["form.pdf", "filled.pdf", "data"].contains(&n.as_str())).collect();
    assert!(left.is_empty(), "working copies are removed: {left:?}");
    w.send(Req::Export { src: pdf.clone(), layout: None, fields: values, out: out.clone(), annots: Vec::new(), mode: greenline::render::ExportMode::Flatten, author: "test".into(), scales: Vec::new() });
    assert!(matches!(next(&w), Resp::Exported(Ok(_))));
    let got = greenline::forms::read(&std::fs::read(&out).unwrap()).unwrap();
    let v = |n: &str| got.iter().find(|f| f.name == n).unwrap().value.clone();
    assert_eq!((v("name"), v("agree"), v("color")), ("Carmen Ruiz".to_string(), "Yes".to_string(), String::new()));
    std::fs::remove_dir_all(&dir).ok();
}
