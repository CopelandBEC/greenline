//! Stamp and signature image library. Imported images are copied (cleaned up
//! where needed) into `<data dir>/images/<hash>.<ext>`, and markups refer to
//! that file name, so removing an entry from the library never breaks a stamp
//! already placed on a sheet.

use egui::{vec2, Rect, Vec2};
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Longest side kept on import: ~1200 dpi on a 2" seal.
const MAX_PX: u32 = 2400;
/// Scanned paper at or above this level counts as white.
const PAPER: f32 = 235.0;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Use {
    Stamp,
    Signature,
}

impl Use {
    /// Placed width (pt) before the user has picked one.
    fn default_width(self) -> f32 {
        match self {
            Use::Stamp => 126.0,
            Use::Signature => 144.0,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Entry {
    /// Stored file name (see `path`).
    pub image: String,
    pub name: String,
    pub kind: Use,
    /// Width (pt) it is placed at: the size last drawn or resized to.
    pub width: f32,
    /// Width / height.
    pub aspect: f32,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Library {
    pub entries: Vec<Entry>,
    /// The width (pt) each of the team folder's stamps was last placed at, by stored image.
    #[serde(default)]
    pub team_widths: std::collections::HashMap<String, f32>,
}

fn images_dir() -> PathBuf {
    crate::sidecar::dir().join("images")
}

fn library_file() -> PathBuf {
    crate::sidecar::dir().join("stamps.json")
}

/// Path of a stored image. `None` for names that aren't ours: sidecars are
/// plain JSON, so never let one point outside the images folder.
pub fn path(image: &str) -> Option<PathBuf> {
    let ok = image
        .split_once('.')
        .is_some_and(|(h, ext)| !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()) && matches!(ext, "png" | "jpg"));
    ok.then(|| images_dir().join(image))
}

pub fn decode(image: &str) -> anyhow::Result<RgbaImage> {
    let p = path(image).ok_or_else(|| anyhow::anyhow!("bad image name {image:?}"))?;
    Ok(image::open(&p).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?.to_rgba8())
}

impl Library {
    pub fn load() -> Self {
        std::fs::read(library_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(crate::sidecar::dir())?;
        std::fs::write(library_file(), serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    /// Copies `src` into the image store and lists it. Returns the entry's
    /// index and whether a white background was made transparent.
    pub fn import(&mut self, src: &Path, kind: Use) -> anyhow::Result<(usize, bool)> {
        let p = prepare(&std::fs::read(src)?, true)?;
        let image = store(&p)?;
        if let Some(i) = self.entries.iter().position(|e| e.image == image && e.kind == kind) {
            return Ok((i, p.knocked_out));
        }
        let name = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Stamp".into());
        let aspect = p.w as f32 / p.h.max(1) as f32;
        self.entries.push(Entry { image, name, kind, width: kind.default_width(), aspect });
        self.save()?;
        Ok((self.entries.len() - 1, p.knocked_out))
    }
}

/// The team folder's stamps (`team::stamp_files`) as entries, each image taken
/// into the store as an imported one is. What each file made is kept in
/// `<data dir>/team-stamps.json` by its path, size and time, so a file is read
/// again only once it's changed. Files that can't be read are left out, with why.
pub fn team_entries(files: &[PathBuf]) -> (Vec<Entry>, Vec<String>) {
    team_entries_with(files, &crate::sidecar::dir().join("team-stamps.json"))
}

fn team_entries_with(files: &[PathBuf], cache: &Path) -> (Vec<Entry>, Vec<String>) {
    // None there (no team folder, or its drive not connected): what was kept stays for next time.
    if files.is_empty() {
        return Default::default();
    }
    #[derive(Serialize, Deserialize, Default)]
    struct Seen(std::collections::HashMap<String, (u64, i64, Entry)>);
    let was: Seen = std::fs::read(&cache).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut now = Seen::default();
    let (mut out, mut problems) = (Vec::new(), Vec::new());
    for f in files {
        let key = f.to_string_lossy().into_owned();
        let Ok(meta) = std::fs::metadata(f) else { continue };
        let stamp = (meta.len(), meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64));
        let kept = was.0.get(&key).filter(|(len, at, e)| (*len, *at) == stamp && path(&e.image).is_some_and(|p| p.exists()));
        let entry = match kept {
            Some((_, _, e)) => e.clone(),
            None => match std::fs::read(f).map_err(anyhow::Error::from).and_then(|b| prepare(&b, true)).and_then(|p| Ok((store(&p)?, p))) {
                Ok((image, p)) => Entry {
                    image,
                    name: f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Stamp".into()),
                    kind: Use::Stamp,
                    width: Use::Stamp.default_width(),
                    aspect: p.w as f32 / p.h.max(1) as f32,
                },
                Err(e) => {
                    problems.push(format!("{}: {e}", f.display()));
                    continue;
                }
            },
        };
        now.0.insert(key, (stamp.0, stamp.1, entry.clone()));
        out.push(entry);
    }
    if now.0.len() != was.0.len() || now.0.iter().any(|(k, (l, t, e))| was.0.get(k).is_none_or(|(l2, t2, e2)| (l, t, &e.image) != (l2, t2, &e2.image))) {
        let _ = cache.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(cache, serde_json::to_vec(&now).unwrap_or_default()));
    }
    (out, problems)
}

/// Writes a prepared image into the store (once) and returns its stored name.
fn store(p: &Prepared) -> anyhow::Result<String> {
    let image = format!("{:016x}.{}", crate::sidecar::fnv(&p.bytes), p.ext);
    put(&image, &p.bytes)?;
    Ok(image)
}

/// Takes in a stored image under its name `image` from elsewhere (an editable
/// export carries the ones it uses): kept only if `bytes` are what the name
/// says, so a file can't put a different picture under a seal's name.
pub fn keep(image: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let ext = if image.ends_with(".png") { "png" } else { "jpg" };
    if path(image).is_none() || image != format!("{:016x}.{ext}", crate::sidecar::fnv(bytes)) {
        anyhow::bail!("image {image:?} doesn't match its contents");
    }
    put(image, bytes)
}

/// Writes `bytes` into the store as `image` unless it's there already.
fn put(image: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let ext = image.rsplit('.').next().unwrap_or("png");
    let dest = images_dir().join(image);
    if !dest.exists() {
        std::fs::create_dir_all(images_dir())?;
        // Unique per import: several may store the same image at once (threads).
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = dest.with_extension(format!("{ext}.{}-{seq}.tmp", std::process::id()));
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(tmp, &dest)?;
    }
    Ok(())
}

/// A photo or sketch placed as a markup: stored as it is (no background knocked
/// out, size capped like stamps), not added to the stamp list. Returns its
/// stored name, the file's name, and its size in pixels.
pub fn store_picture(src: &Path) -> anyhow::Result<(String, String, Vec2)> {
    let p = prepare(&std::fs::read(src)?, false)?;
    let image = store(&p)?;
    let name = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Image".into());
    Ok((image, name, vec2(p.w as f32, p.h as f32)))
}

/// A picture from the clipboard (RGBA rows), stored like `store_picture`.
/// `full`: kept at its own resolution (a snapshot or cut of a sheet coming
/// back, already capped when taken), not brought down to `MAX_PX`.
pub fn store_pasted(size: [usize; 2], rgba: &[u8], full: bool) -> anyhow::Result<(String, String, Vec2)> {
    let img = RgbaImage::from_raw(size[0] as u32, size[1] as u32, rgba.to_vec()).ok_or_else(|| anyhow::anyhow!("the clipboard's picture is malformed"))?;
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png)?;
    let p = prepare_capped(png.get_ref(), false, if full { u32::MAX } else { MAX_PX })?;
    let image = store(&p)?;
    Ok((image, "Pasted picture".into(), vec2(p.w as f32, p.h as f32)))
}

/// Whether `p` looks like an image Greenline can place (by extension).
pub fn is_picture(p: &Path) -> bool {
    p.extension().is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "png" | "jpg" | "jpeg"))
}

struct Prepared {
    bytes: Vec<u8>,
    ext: &'static str,
    w: u32,
    h: u32,
    knocked_out: bool,
}

/// Decodes an imported file and caps its size. A scan with no transparency gets
/// its paper knocked out so title-block lines show through, like a wet stamp.
/// Untouched files are kept byte for byte; changed ones are re-encoded as PNG.
fn prepare(bytes: &[u8], knock_out: bool) -> anyhow::Result<Prepared> {
    prepare_capped(bytes, knock_out, MAX_PX)
}

fn prepare_capped(bytes: &[u8], knock_out: bool, max_px: u32) -> anyhow::Result<Prepared> {
    let format = image::guess_format(bytes)?;
    let ext = match format {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        _ => anyhow::bail!("only PNG and JPEG images are supported"),
    };
    // Upright as the camera meant it (phone photos are often stored on their side).
    let mut decoder = image::ImageReader::with_format(std::io::Cursor::new(bytes), format).into_decoder()?;
    let orientation = image::ImageDecoder::orientation(&mut decoder).unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut dynamic = image::DynamicImage::from_decoder(decoder)?;
    let mut changed = orientation != image::metadata::Orientation::NoTransforms;
    dynamic.apply_orientation(orientation);
    let mut img = dynamic.to_rgba8();
    if img.width().max(img.height()) > max_px {
        let k = max_px as f32 / img.width().max(img.height()) as f32;
        let (w, h) = (((img.width() as f32 * k).round() as u32).max(1), ((img.height() as f32 * k).round() as u32).max(1));
        img = image::imageops::resize(&img, w, h, image::imageops::FilterType::Lanczos3);
        changed = true;
    }
    let opaque = knock_out && img.pixels().all(|p| p[3] == 255);
    if opaque {
        knock_out_white(&mut img);
        changed = true;
    }
    let (w, h) = img.dimensions();
    if !changed {
        return Ok(Prepared { bytes: bytes.to_vec(), ext, w, h, knocked_out: false });
    }
    let mut out = std::io::Cursor::new(Vec::new());
    if ext == "jpg" && !opaque {
        // A photo shrunk to the cap stays a JPEG: as PNG it would be several times the size.
        let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&rgb)?;
        return Ok(Prepared { bytes: out.into_inner(), ext: "jpg", w, h, knocked_out: false });
    }
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(Prepared { bytes: out.into_inner(), ext: "png", w, h, knocked_out: opaque })
}

/// Turns white paper transparent, un-blending anti-aliased edges from white
/// so ink keeps its color at any opacity.
fn knock_out_white(img: &mut RgbaImage) {
    for p in img.pixels_mut() {
        let lift = |c: u8| (c as f32 * 255.0 / PAPER).min(255.0);
        let (r, g, b) = (lift(p[0]), lift(p[1]), lift(p[2]));
        let a = 1.0 - r.min(g).min(b) / 255.0;
        if a <= 0.0 {
            *p = Rgba([255, 255, 255, 0]);
            continue;
        }
        let un = |c: f32| ((c - 255.0 * (1.0 - a)) / a).clamp(0.0, 255.0).round() as u8;
        *p = Rgba([un(r), un(g), un(b), (a * 255.0).round() as u8]);
    }
}

// ---------------------------------------------------------------------------
// Dates and page sets

/// Date formats offered in the stamp panel (chrono syntax).
pub const DATE_FORMATS: [&str; 4] = ["%m/%d/%Y", "%Y-%m-%d", "%b %-d, %Y", "%-d %B %Y"];

/// Today's local date. Unknown formats (prefs are hand-editable) fall back to
/// the first, since chrono panics on a bad format string.
pub fn today(fmt: &str) -> String {
    let fmt = if DATE_FORMATS.contains(&fmt) { fmt } else { DATE_FORMATS[0] };
    chrono::Local::now().format(fmt).to_string()
}

/// Parses "2-5, 8, 10-" (1-based, inclusive; open end = last page) into
/// 0-based page indices in order, without duplicates.
pub fn parse_pages(s: &str, n: usize) -> Result<Vec<usize>, String> {
    let mut out = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let num = |t: &str, default: usize| -> Result<usize, String> {
            let t = t.trim();
            if t.is_empty() {
                return Ok(default);
            }
            t.parse::<usize>().ok().filter(|&v| (1..=n).contains(&v)).ok_or_else(|| format!("\"{t}\" isn't a page (1–{n})"))
        };
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (num(a, 1)?, num(b, n)?),
            None => {
                let v = num(part, 1)?;
                (v, v)
            }
        };
        if a > b {
            return Err(format!("\"{part}\" runs backwards"));
        }
        for p in a - 1..b {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    if out.is_empty() {
        return Err("no pages given".into());
    }
    Ok(out)
}

/// Offset that keeps markups `b` on a page of size `from` the same distance
/// from that page's nearest corner on a page of size `to`. Title blocks sit at
/// a corner, so a stamp stays in its box across sheets of different sizes.
pub fn corner_offset(b: Rect, from: Vec2, to: Vec2) -> Vec2 {
    let c = b.center();
    vec2(if c.x > from.x / 2.0 { to.x - from.x } else { 0.0 }, if c.y > from.y / 2.0 { to.y - from.y } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn knock_out_keeps_ink_and_clears_paper() {
        let mut img = RgbaImage::from_pixel(4, 1, Rgba([240, 240, 240, 255]));
        img.put_pixel(1, 0, Rgba([0, 0, 0, 255]));
        img.put_pixel(2, 0, Rgba([0, 40, 200, 255]));
        img.put_pixel(3, 0, Rgba([128, 128, 128, 255]));
        knock_out_white(&mut img);
        assert_eq!(img.get_pixel(0, 0)[3], 0, "paper");
        assert_eq!(*img.get_pixel(1, 0), Rgba([0, 0, 0, 255]), "black ink");
        assert_eq!(*img.get_pixel(2, 0), Rgba([0, 43, 217, 255]), "blue ink keeps its hue");
        let edge = img.get_pixel(3, 0);
        assert!(edge[3] > 100 && edge[3] < 140 && edge[0] < 5, "anti-aliased edge becomes part-transparent black: {edge:?}");
    }

    #[test]
    fn prepare_keeps_transparent_png_and_cleans_opaque_jpeg() {
        let mut png = RgbaImage::from_pixel(10, 5, Rgba([0, 0, 0, 0]));
        png.put_pixel(2, 2, Rgba([0, 0, 0, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        png.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let bytes = bytes.into_inner();
        let p = prepare(&bytes, true).unwrap();
        assert_eq!((p.ext, p.w, p.h, p.knocked_out), ("png", 10, 5, false));
        assert_eq!(p.bytes, bytes, "kept byte for byte");

        let jpg = image::RgbImage::from_pixel(3000, 1000, image::Rgb([250, 250, 250]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        jpg.write_to(&mut bytes, image::ImageFormat::Jpeg).unwrap();
        let p = prepare(&bytes.into_inner(), true).unwrap();
        assert_eq!((p.ext, p.w, p.h, p.knocked_out), ("png", 2400, 800, true));
        assert!(prepare(b"GIF89a....", true).is_err());
        // A photo keeps its paper and stays a JPEG, only shrunk to the cap.
        let mut bytes = std::io::Cursor::new(Vec::new());
        jpg.write_to(&mut bytes, image::ImageFormat::Jpeg).unwrap();
        let p = prepare(&bytes.into_inner(), false).unwrap();
        assert_eq!((p.ext, p.w, p.h, p.knocked_out), ("jpg", 2400, 800, false));
        let back = image::load_from_memory(&p.bytes).unwrap().to_rgba8();
        assert_eq!(back.get_pixel(5, 5)[3], 255, "white stays opaque");
    }

    /// A team folder's seals are taken in once, and again only once changed.
    #[test]
    fn team_stamps_are_read_again_only_when_changed() {
        let dir = std::env::temp_dir().join(format!("greenline-test-team-stamps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (seal, bad, cache) = (dir.join("Oregon.png"), dir.join("Broken.png"), dir.join("cache.json"));
        let mut img = RgbaImage::from_pixel(20, 10, Rgba([255, 255, 255, 255]));
        img.put_pixel(3, 3, Rgba([0, 0, 0, 255]));
        img.save(&seal).unwrap();
        std::fs::write(&bad, b"not a picture").unwrap();
        let (got, problems) = team_entries_with(&[seal.clone(), bad.clone()], &cache);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].name.as_str(), got[0].kind, got[0].aspect), ("Oregon", Use::Stamp, 2.0));
        assert!(path(&got[0].image).unwrap().exists());
        assert!(problems[0].contains("Broken.png"), "{problems:?}");
        // Unchanged: from what was kept.
        let (again, _) = team_entries_with(&[seal.clone()], &cache);
        assert_eq!(again[0].image, got[0].image);
        // Changed: read again.
        img.put_pixel(5, 5, Rgba([0, 0, 0, 255]));
        img.save(&seal).unwrap();
        std::fs::File::options().write(true).open(&seal).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
        let (changed, _) = team_entries_with(&[seal], &cache);
        assert_ne!(changed[0].image, got[0].image);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stored_names_stay_in_the_store() {
        assert!(path("0123abcd.png").is_some());
        for bad in ["../x.png", "abc.exe", "/etc/passwd", "ab/cd.png", ".png", "x"] {
            assert!(path(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn page_sets() {
        assert_eq!(parse_pages("2-4, 7", 10), Ok(vec![1, 2, 3, 6]));
        assert_eq!(parse_pages("8-", 10), Ok(vec![7, 8, 9]));
        assert_eq!(parse_pages("3,3,2-3", 10), Ok(vec![2, 1]));
        assert!(parse_pages("0", 10).is_err());
        assert!(parse_pages("11", 10).is_err());
        assert!(parse_pages("5-2", 10).is_err());
        assert!(parse_pages(" , ", 10).is_err());
    }

    #[test]
    fn corner_offset_follows_nearest_corner() {
        let title_block = Rect::from_min_size(pos2(2900.0, 2000.0), vec2(150.0, 150.0));
        let (d, e) = (vec2(3024.0, 2160.0), vec2(2592.0, 1728.0));
        assert_eq!(corner_offset(title_block, d, e), vec2(-432.0, -432.0), "bottom-right stays bottom-right");
        let top_left = Rect::from_min_size(pos2(50.0, 50.0), vec2(100.0, 100.0));
        assert_eq!(corner_offset(top_left, d, e), Vec2::ZERO);
        assert_eq!(corner_offset(title_block, d, d), Vec2::ZERO, "same size: same place");
    }

    #[test]
    fn today_never_panics_on_odd_formats() {
        assert!(!today("%Q nonsense").is_empty());
        for f in DATE_FORMATS {
            assert!(today(f).contains(&chrono::Local::now().format("%Y").to_string()));
        }
    }
}
