//! The app's PDFium worker end to end, in a process of its own (PDFium can be
//! bound only once per process, and the worker binds it): opening, whole-page
//! renders, thumbnails shrunk from them, and tiles.

use egui::vec2;
use greenline::render::{Layer, Req, Resp, Worker};
use std::time::{Duration, Instant};

fn next(w: &Worker) -> Resp {
    w.rx.recv_timeout(Duration::from_secs(20)).expect("the worker answers")
}

#[test]
fn worker_opens_renders_and_reuses_renders_for_thumbnails() {
    let dir = std::env::temp_dir().join(format!("greenline-worker-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = dir.join("blank.pdf");
    // Thumbnails kept on disk go to a throwaway data folder (this process's own).
    std::env::set_var("XDG_DATA_HOME", dir.join("data"));
    std::env::set_var("APPDATA", dir.join("data"));
    // Thumbnail helpers: this build's command line (newer Cargo keeps test programs away from it).
    std::env::set_var("GREENLINE_CLI", env!("CARGO_BIN_EXE_greenline-cli"));
    let w = Worker::spawn(egui::Context::default()).unwrap();

    w.send(Req::Create { path: pdf.clone(), size: vec2(1224.0, 792.0), pages: 3 });
    assert!(matches!(next(&w), Resp::Created(Ok(_))));
    w.send(Req::Open { generation: 1, path: pdf.clone(), layout: None, restore: false, fields: Default::default() });
    let Resp::Opened { generation: 1, pages, source: 3, .. } = next(&w) else { panic!("opened") };
    assert_eq!(pages, vec![vec2(1224.0, 792.0); 3]);

    // A whole-page render of a page whose thumbnail is wanted and missing: the
    // render, then its thumbnail shrunk from it.
    {
        let mut keep = w.keep.lock().unwrap();
        keep.base.insert((7, 0));
        keep.thumbs.insert(0);
        keep.thumbs_missing.insert(0);
        keep.thumbs_generation = 1;
    }
    w.send(Req::Render { generation: 1, view: 7, page: 0, scale: 1.0, origin: [0, 0], size: [1224, 792], layer: Layer::Base, flat: Vec::new(), flat_key: 0 });
    let Resp::Rendered { layer: Layer::Base, image, .. } = next(&w) else { panic!("base") };
    assert_eq!(image.size, [1224, 792]);
    assert!(image.pixels.iter().all(|c| *c == egui::Color32::WHITE), "a blank page renders white and opaque");
    let (scale, size) = greenline::render::thumb_size(vec2(1224.0, 792.0));
    let Resp::Rendered { layer: Layer::Thumb, image, scale: s, .. } = next(&w) else { panic!("thumbnail") };
    assert_eq!((image.size, s), (size, scale));

    // Asked for again (the sidebar dropped it, say): answered from the one
    // made, kept on disk.
    let t = Instant::now();
    w.send(Req::Render { generation: 1, view: 7, page: 0, scale, origin: [0, 0], size, layer: Layer::Thumb, flat: Vec::new(), flat_key: 0 });
    let Resp::Rendered { layer: Layer::Thumb, image, .. } = next(&w) else { panic!("thumbnail again") };
    assert_eq!(image.size, size);
    assert!(t.elapsed() < Duration::from_secs(1));
    let kept = || std::fs::read_dir(dir.join("data/greenline/thumbs")).map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "png")).count()).unwrap_or(0);
    assert_eq!(kept(), 1);

    // Another page's thumbnail, not rendered whole: made by a helper process
    // (or the worker, without one) and kept too. Every page of the document
    // shown is made meanwhile.
    w.keep.lock().unwrap().thumbs.insert(2);
    w.send(Req::Render { generation: 1, view: 7, page: 2, scale, origin: [0, 0], size, layer: Layer::Thumb, flat: Vec::new(), flat_key: 0 });
    let Resp::Rendered { layer: Layer::Thumb, page: 2, image, .. } = next(&w) else { panic!("page 3's thumbnail") };
    assert_eq!(image.size, size);
    let t = Instant::now();
    while kept() < 3 && t.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(kept(), 3, "every page kept");

    // Tiles come in the order asked for; tiles no longer wanted are dropped.
    w.keep.lock().unwrap().tiles = [(7, 1, [0, 0]), (7, 1, [512, 0])].into_iter().collect();
    for origin in [[512, 0], [0, 0], [1024, 0]] {
        w.send(Req::Render { generation: 1, view: 7, page: 1, scale: 2.0, origin, size: [512, 512], layer: Layer::Patch, flat: Vec::new(), flat_key: 0 });
    }
    let mut got = Vec::new();
    while let Ok(r) = w.rx.recv_timeout(Duration::from_millis(1500)) {
        if let Resp::Rendered { layer: Layer::Patch, origin, image, .. } = r {
            assert_eq!(image.size, [512, 512]);
            got.push(origin);
        }
    }
    assert_eq!(got, [[512, 0], [0, 0]]);

    // Arranged anew (a blank page first, the last page deleted): a new generation.
    let l = greenline::pages::Layout::identity(3);
    let l = greenline::pages::insert_pages(&greenline::pages::delete_pages(&l, &[2]), 0, vec![greenline::pages::Src::Blank { width: 100.0, height: 50.0 }]);
    w.send(Req::Relayout { from: 1, generation: 2, path: pdf.clone(), layout: Some(l), fields: Default::default() });
    let Resp::Relaid { generation: 2, pages, .. } = next(&w) else { panic!("relaid") };
    assert_eq!(pages, [vec2(100.0, 50.0), vec2(1224.0, 792.0), vec2(1224.0, 792.0)]);
    w.keep.lock().unwrap().base.insert((7, 0));
    w.send(Req::Render { generation: 1, view: 7, page: 0, scale: 1.0, origin: [0, 0], size: [10, 10], layer: Layer::Base, flat: Vec::new(), flat_key: 0 });
    w.send(Req::Render { generation: 2, view: 7, page: 0, scale: 1.0, origin: [0, 0], size: [100, 50], layer: Layer::Base, flat: Vec::new(), flat_key: 0 });
    let Resp::Rendered { generation: 2, image, .. } = next(&w) else { panic!("the old generation's render is dropped") };
    assert_eq!(image.size, [100, 50]);

    // An editable export opened with nothing saved for it: its markups come
    // back, and its page shows without the stamps (the app draws the markups).
    let out = dir.join("editable.pdf");
    let rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(300.0, 200.0));
    let annot = greenline::annot::Annot { id: 1, page: 0, color: [255, 0, 0], width: 2.0, kind: greenline::annot::Kind::Highlight { rect }, wrap_w: None, group: None, info: Default::default(), style: Default::default() };
    w.send(Req::Export { src: pdf.clone(), layout: None, fields: Default::default(), out: out.clone(), annots: vec![annot], mode: greenline::render::ExportMode::Editable, author: "test".into(), scales: Vec::new() });
    assert!(matches!(next(&w), Resp::Exported(Ok(_))));
    w.send(Req::Open { generation: 3, path: out.clone(), layout: None, restore: true, fields: Default::default() });
    let Resp::Opened { generation: 3, carried: Some(c), .. } = next(&w) else { panic!("opened with its markups") };
    assert_eq!(c.annots.len(), 1);
    w.keep.lock().unwrap().base.insert((7, 0));
    w.send(Req::Render { generation: 3, view: 7, page: 0, scale: 1.0, origin: [0, 0], size: [1224, 792], layer: Layer::Base, flat: Vec::new(), flat_key: 0 });
    let Resp::Rendered { generation: 3, image, .. } = next(&w) else { panic!("the export's page") };
    assert!(image.pixels.iter().all(|c| *c == egui::Color32::WHITE), "the stamp is left out");

    w.send(Req::Close { generation: 2 });
    w.send(Req::Close { generation: 3 });

    // Files that won't open say why in words: one that isn't a PDF, and one with no pages.
    let junk = dir.join("junk.pdf");
    std::fs::write(&junk, b"%PDF-1.7\nnot really").unwrap();
    w.send(Req::Open { generation: 4, path: junk, layout: None, restore: false, fields: Default::default() });
    let Resp::OpenFailed { generation: 4, error } = next(&w) else { panic!("not opened") };
    assert!(error.contains("damaged or isn't a PDF"), "{error}");
    let empty = dir.join("empty.pdf");
    {
        use lopdf::{dictionary, Document, Object};
        let mut doc = Document::with_version("1.7");
        let pages = doc.add_object(dictionary! { "Type" => "Pages", "Kids" => Vec::<Object>::new(), "Count" => 0 });
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", catalog);
        doc.save(&empty).unwrap();
    }
    w.send(Req::Open { generation: 5, path: empty, layout: None, restore: false, fields: Default::default() });
    let Resp::OpenFailed { generation: 5, error } = next(&w) else { panic!("not opened") };
    assert!(error.contains("no pages"), "{error}");
    // A page listed that isn't in the file.
    let broken = dir.join("broken.pdf");
    {
        use lopdf::{dictionary, Document};
        let mut doc = Document::with_version("1.7");
        let pages = doc.new_object_id();
        let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()] });
        doc.objects.insert(pages, lopdf::Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into(), (99, 0).into()], "Count" => 2 }));
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", catalog);
        doc.save(&broken).unwrap();
    }
    w.send(Req::Open { generation: 6, path: broken, layout: None, restore: false, fields: Default::default() });
    match next(&w) {
        Resp::OpenFailed { generation: 6, error } => assert!(!error.contains("Pdfium"), "{error}"),
        Resp::Opened { generation: 6, .. } => {}
        _ => panic!("answered"),
    }
    std::fs::remove_dir_all(&dir).ok();
}
