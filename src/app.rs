use crate::annot::{self, Annot, Fill, Kind, Prim, Rgb, Style, COLORS, WHITE};
use crate::carry;
use crate::patterns::{self, Hatch, HatchFill, LineType};
use std::sync::Arc;
use crate::measure::{self, Scale, Units};
use crate::pages::{Layout, Src};
use crate::proposals::{self, Proposals};
use crate::quickbar::{Action, Dock};
use crate::forms;
use crate::render::{ExportMode, FormField, Layer, Req, Resp, Worker};
use crate::sidecar::{self, OpenZoom, SplitSync};
use crate::stamps;
use egui::emath::GuiRounding;
use egui::{
    pos2, vec2, Align2, Color32, CursorIcon, FontFamily, FontId, Key, Painter, PointerButton, Pos2, Rect, Sense, Shape, Stroke,
    TextureHandle, TextureOptions, Ui, Vec2,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc;

const GAP: f32 = 12.0;
const MAX_BASE_PX: f32 = 4096.0;
const HIT_PX: f32 = 7.0;
/// The longest prefix or suffix of a count's labels.
const MAX_COUNT_AFFIX: usize = 40;
/// Selection outlines, handles and marquee.
const SEL: Color32 = Color32::from_rgb(0, 150, 255);
/// Outline round agents' proposed markups until they're accepted.
const PROPOSED: Color32 = Color32::from_rgb(235, 120, 0);
/// Search matches.
const FOUND: Color32 = Color32::from_rgb(255, 190, 0);
/// Thumbnails kept at most.
const MAX_THUMBS: usize = 400;
const SCROLL_SPEED: f32 = 1.8;
/// The least share of split screen either pane is given.
const SPLIT_MIN: f32 = 0.15;
/// How far either side of the line between split screen's panes it can be taken to drag.
const SPLIT_GRIP: f32 = 4.0;
/// Scroll acceleration: after SCROLL_ACCEL_DELAY s of continuous scrolling in one
/// direction, speed ramps up by SCROLL_ACCEL_RATE x/s to at most SCROLL_ACCEL_MAX x.
const SCROLL_ACCEL_DELAY: f64 = 0.35;
const SCROLL_ACCEL_RATE: f64 = 4.0;
const SCROLL_ACCEL_MAX: f64 = 8.0;
/// A pause longer than this (or reversing direction) resets acceleration.
const SCROLL_STREAK_GAP: f64 = 0.25;

/// The Notify window: from when what's new is taken.
struct NotifyPop {
    /// The markups file of the document it was opened for: closed when another's shown.
    file: PathBuf,
    since: Since,
    /// When Notify last went out for this document.
    last: Option<i64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Since {
    LastSent,
    Today,
    Week,
    Ever,
}

/// The team folder as read in the background (`App::reload_team`).
struct TeamLoad {
    stamps: Vec<stamps::Entry>,
    problems: Vec<String>,
    words: Vec<String>,
    summary: String,
    templates: Option<PathBuf>,
    staff: Vec<crate::team::Person>,
    tools: Vec<crate::chest::TeamSet>,
    panel: Option<Result<crate::quickbar::Panel, String>>,
}

/// A file dialog to show. Dialogs run on their own thread so the window keeps
/// answering the compositor (Wayland flags a blocked one as not responding).
enum Pick {
    Open,
    /// Save-as for an export of this source PDF.
    Export(ExportMode, PathBuf),
    Images(stamps::Use),
    /// Bluebeam line type / hatch files to import.
    Patterns,
    /// Where to save a new blank document: page size (points) and count.
    NewDoc(Vec2, usize),
    /// Where to save a new document copied from this template.
    NewFrom(PathBuf),
    /// The team folder (`team`).
    TeamDir,
    /// Where to save one's tools as a set to share.
    ShareTools,
    /// Where to save one's tool panel to share (as the team folder's `panel.json`).
    SharePanel,
    /// A PDF to keep as a template of one's own.
    AddTemplate,
    /// A photo or sketch to place as a markup.
    Picture,
    /// A PDF to insert pages from.
    InsertPages(Anchor),
    /// Save-as for these pages of this source PDF, on their own: their
    /// indices then and the pages themselves, found again when it's answered.
    Extract(PathBuf, Vec<usize>, Vec<crate::pages::PageRef>),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tool {
    Select,
    Callout,
    Text,
    Cloud,
    Rect,
    /// Ellipse (Shift: circle).
    Ellipse,
    Highlight,
    Arrow,
    Line,
    Pen,
    /// Click out the corners; double-click or Enter to finish (or drag one segment).
    Polyline,
    /// Click out the corners; close on the first or double-click (or drag a rectangle).
    Polygon,
    /// Length measurement: click its points, double-click or Enter to finish (or drag one segment).
    Length,
    /// Area measurement: click its corners, close on the first or double-click (or drag a rectangle).
    Area,
    /// A dimension line whose value is typed in (drawings not to scale): drag, or click its two ends.
    Dimension,
    /// Draw a line along a known dimension to calibrate the scale (from the scale window).
    Calibrate,
    /// Drag a box round a detail that has its own scale (from the scale window).
    ScaleRegion,
    /// Erase part of the sheet (not the markups on it): drag a box, or click out an outline.
    Erase,
    /// Copy part of the sheet to the clipboard as a picture: drag a box, or click out an outline.
    Snapshot,
    /// Cut content: a snapshot of the area, then the area erased.
    Cut,
    /// Cut a drawing short: draw the break line (drag, or click its two ends), then click on
    /// the side to hide, as far out as it goes. The sheet there is erased, the line grouped with it.
    Breakline,
}

/// Polygon shares N with Polyline, Dimension D with Length and Break line L with Line, taken with Shift.
const TOOLS: [(Tool, &str, Key); 16] = [
    (Tool::Select, "Select", Key::V),
    (Tool::Callout, "Callout", Key::C),
    (Tool::Text, "Text", Key::T),
    (Tool::Cloud, "Cloud", Key::K),
    (Tool::Rect, "Rect", Key::R),
    (Tool::Ellipse, "Ellipse", Key::B),
    (Tool::Highlight, "Highlight", Key::H),
    (Tool::Arrow, "Arrow", Key::A),
    (Tool::Line, "Line", Key::L),
    (Tool::Pen, "Pen", Key::P),
    (Tool::Polyline, "Polyline", Key::N),
    (Tool::Polygon, "Polygon", Key::N),
    (Tool::Length, "Length", Key::D),
    (Tool::Area, "Area", Key::E),
    (Tool::Dimension, "Dimension", Key::D),
    (Tool::Breakline, "Break line", Key::L),
];

/// The tool that makes markups like `a` (none for stamps and pictures).
fn tool_for(a: &Annot) -> Option<Tool> {
    // A break line's line and its erased area (made with the Break line tool), and erasures.
    if a.style.breakline {
        return Some(Tool::Breakline);
    }
    if a.style.erase {
        return None;
    }
    Some(match &a.kind {
        Kind::Callout { .. } => Tool::Callout,
        Kind::Text { .. } => Tool::Text,
        Kind::Cloud { .. } => Tool::Cloud,
        Kind::Rect { .. } => Tool::Rect,
        Kind::Ellipse { .. } => Tool::Ellipse,
        Kind::Highlight { .. } => Tool::Highlight,
        Kind::Arrow { .. } => Tool::Arrow,
        Kind::Line { .. } => Tool::Line,
        Kind::Pen { .. } => Tool::Pen,
        Kind::Poly { closed: true, .. } => Tool::Polygon,
        Kind::Poly { closed: false, .. } => Tool::Polyline,
        Kind::Measure { typed: Some(_), .. } => Tool::Dimension,
        Kind::Measure { area: true, .. } => Tool::Area,
        Kind::Measure { .. } => Tool::Length,
        Kind::Image { .. } => return None,
    })
}

/// A tool's name as saved (`ToolDefault::tool`).
fn tool_key(t: Tool) -> String {
    format!("{t:?}")
}

/// The tool saved under `name`, if this version has it.
fn tool_named(name: &str) -> Option<Tool> {
    TOOLS.iter().map(|(t, ..)| *t).find(|t| tool_key(*t) == name)
}

/// What a tool's markups are called, in the plural ("rectangles").
fn tool_label(t: Tool) -> String {
    match t {
        Tool::Rect => "rectangles".into(),
        Tool::Text => "text boxes".into(),
        Tool::Pen => "pen marks".into(),
        Tool::Length => "lengths".into(),
        Tool::Area => "areas".into(),
        Tool::Dimension => "dimensions".into(),
        t => format!("{}s", TOOLS.iter().find(|(x, ..)| *x == t).map_or("markup", |(_, l, _)| *l).to_lowercase()),
    }
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// The tools on a key another tool has too, taken with Shift.
fn shifted(t: Tool) -> bool {
    matches!(t, Tool::Polygon | Tool::Dimension | Tool::Breakline)
}

/// Resolution snapshots are taken at.
const SNAPSHOT_DPI: f32 = 200.0;

/// A fingerprint of an RGBA picture's opaque pixels, to know a snapshot again
/// when it comes back from the clipboard (see-through ones may not come back the same).
fn pixel_print(rgba: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for px in rgba.chunks_exact(4).filter(|p| p[3] == 255) {
        for &b in &px[..3] {
            h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    h
}

const COLOR_KEYS: [Key; 6] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6];
const TEXT_SIZES: [f32; 12] = [4.0, 6.0, 8.0, 10.0, 12.0, 14.0, 18.0, 24.0, 32.0, 40.0, 54.0, 72.0];
/// Color of placed dates.
const DATE_COLOR: Rgb = COLORS[3].0;

struct PageTex {
    tex: TextureHandle,
    scale: f32,
    origin: [i32; 2],
    size: [usize; 2],
    /// The page's flattened markups drawn into it (`App::flat_key`; 0: none),
    /// or `STALE`.
    flat: u64,
}

/// A `PageTex::flat` that's never a `flat_key` (0 or odd): what it shows has
/// changed (form fields filled in anew), so it's rendered again.
const STALE: u64 = 2;

/// A text or list field of the PDF's form being filled in on the sheet:
/// which (index into `App::form`) and what's typed so far.
struct FieldEdit {
    at: usize,
    text: String,
    focus: bool,
}

/// A tile of a page rendered at its own scale: the page, the tile's top-left
/// (pixels at that scale) and the scale's bits.
type TileKey = (usize, [i32; 2], u32);
/// Seconds without a movement after which a touchpad gesture whose End never
/// came counts as over.
const GESTURE_QUIET: f32 = 1.0;
/// A turn of the wheel, when it zooms (`App::wheel_turn`): whether it zooms (once its
/// first movement has decided), its last event, the keys it was decided by, and whether
/// it's a touchpad gesture (from its start to its end).
#[derive(Clone, Copy)]
struct WheelTurn {
    zoom: Option<bool>,
    at: std::time::Instant,
    keys: egui::Modifiers,
    gesture: bool,
}

/// Takes Ctrl (Cmd) off a wheel event's keys, so egui scrolls with it.
fn strip_ctrl(m: &mut egui::Modifiers) {
    m.command = false;
    m.ctrl = false;
    m.mac_cmd = false;
}

/// The properties popover (Alt+Enter): the markups it shows, and what's typed
/// in its fields until it's put on them (`App::commit_info`).
#[derive(Default)]
struct InfoPop {
    ids: Vec<u64>,
    subject: String,
    comment: String,
    author: String,
    /// The fields typed in since they were loaded: subject, comment, author.
    edited: [bool; 3],
    /// Those the markups differed in when loaded (left blank: not put on them blank).
    several: [bool; 3],
    /// The document (render generation) the markups are in: ids are per document.
    generation: u64,
}

/// Split screen scrolling together: what the last frame's sync left. A change of `key`
/// (which side is active, the documents or page tab shown, the active side's size) is a
/// new start, not a move to follow; `views` and `pages` (each side's top page) tell
/// which side moved since.
#[derive(Clone, Copy, PartialEq)]
struct SyncSeen {
    key: (bool, u64, Option<u64>, u64, Vec2),
    views: [(f32, Vec2); 2],
    pages: [usize; 2],
}

/// Tile size, in physical pixels.
const TILE_PX: i32 = 512;

/// Tiles kept at most (about 1 MB each).
const MAX_TILES: usize = 160;

#[derive(Clone, Copy, Debug)]
enum Handle {
    /// Rect corner; holds the fixed opposite corner.
    Corner(Pos2),
    /// A note box's side or corner: `x` -1 its left edge, 1 its right, 0
    /// neither; `y` -1 its top, 1 its bottom, 0 neither. The other sides stay put.
    Box { x: i8, y: i8 },
    Anchor,
    /// Tip of a callout's extra leader, by index in its `leaders`.
    Leader(usize),
    /// A measurement's point, by index.
    Vertex(usize),
    A,
    B,
}

enum Drag {
    None,
    Pan,
    Create { page: usize, start: Pos2, cur: Pos2 },
    Pen { page: usize, pts: Vec<Pos2> },
    /// Moves the selected markups on `page` together.
    /// `start`: where it began (Shift keeps the move straight from there); `last`: where the markups were last moved to.
    Move { page: usize, ids: Vec<u64>, start: Pos2, last: Pos2, before: Vec<Annot>, moved: bool },
    Handle { id: u64, handle: Handle, before: Vec<Annot> },
    /// Rubber-band selection, added on release: dragged to the right, what
    /// it wholly takes in; to the left, whatever it crosses (`crossing`).
    Marquee { page: usize, start: Pos2, cur: Pos2 },
    /// Alt+drag on empty space with Select: a freehand loop that adds what it
    /// wholly takes in.
    Lasso { page: usize, pts: Vec<Pos2> },
    /// Sizing a stamp being placed (see `App::placing`).
    Place { page: usize, start: Pos2, cur: Pos2 },
    /// Swallow the rest of a gesture (e.g. the click that committed a text edit).
    Ignore,
}

/// What the next click on a page puts down, picked in the stamp panel.
#[derive(Clone)]
enum Place {
    Image { image: String, name: String, aspect: f32, width: f32 },
    /// The panel's date text.
    Date,
    /// A tool from the chest: its markups, centered where clicked.
    Tool(crate::chest::Saved),
}

/// A line in the command finder: an action, or a saved tool to place.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Act(Action),
    Tool(ToolRef),
}

/// A saved tool: one's own (in the chest), or set `.0`'s tool `.1` from the team folder.
#[derive(Clone, Copy, PartialEq, Debug)]
enum ToolRef {
    Own(usize),
    Team(usize, usize),
}

/// What a right-click on a saved tool asked for.
enum ToolRow {
    None,
    Up,
    Down,
    Remove,
}

/// A box dragged leftwards catches what it touches; rightwards, only what it
/// wholly takes in (as in CAD and Revu).
fn crossing(start: Pos2, cur: Pos2) -> bool {
    cur.x < start.x
}

/// Whether the box from `start` to `cur` catches `a`.
fn boxed(a: &Annot, start: Pos2, cur: Pos2) -> bool {
    let r = Rect::from_two_pos(start, cur);
    if crossing(start, cur) { a.touches(r) } else { a.enclosed(r) }
}

/// Whether the lasso through `pts` takes in all of `a`.
fn lassoed(a: &Annot, pts: &[Pos2]) -> bool {
    a.lassoed(pts)
}

/// Selection modifiers for a click or drag.
#[derive(Clone, Copy, Default)]
struct Mods {
    /// Ctrl or Shift: add to / toggle the selection.
    add: bool,
    /// Alt: just the markup under the pointer, not the rest of its group.
    single: bool,
    /// Ctrl (Cmd) without Shift: with one callout selected, clicking empty
    /// space adds a leader there.
    ctrl: bool,
    /// Shift: keep a line, a measurement's next point or a move straight: across, up and down, or at 45°.
    shift: bool,
}

/// Long jobs greenline-cli does for the app, in a process of its own.
#[derive(Clone, Copy, Debug)]
enum CliJob {
    Export,
    Shrink,
}

/// A greenline-cli job's answer: its JSON, or what it said went wrong.
type CliDone = (CliJob, Result<serde_json::Value, String>);

/// greenline-cli beside this program (it's installed with it), if it's there.
fn cli_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe.with_file_name(if cfg!(windows) { "greenline-cli.exe" } else { "greenline-cli" });
    p.is_file().then_some(p)
}

/// A library image decoded for a texture (or why not), by stored name.
type Decoded = (String, Result<egui::ColorImage, String>);

/// A stored image (stored name, file name, pixels) or why not, where it was dropped, and the placing epoch it began in.
/// The stored image, where it goes, its epoch, and whether it keeps its size exactly (a snapshot pasted back).
type PictureDone = (Result<(String, String, Vec2), String>, Option<(usize, Pos2)>, u64, bool);

/// A document in a background tab: everything that belongs to it, parked while
/// another tab is shown, with its view. The worker keeps the PDF open under
/// `generation`. (`App::swap_doc` and `App::swap_view` trade these fields with
/// the shown document's.)
#[derive(Default)]
struct Parked {
    path: Option<PathBuf>,
    generation: u64,
    pages: Vec<Vec2>,
    page_y: Vec<f32>,
    doc_w: f32,
    doc_h: f32,
    props: Proposals,
    props_path: Option<PathBuf>,
    markups_file: Option<PathBuf>,
    accepted: Vec<String>,
    synced: Option<carry::Synced>,
    props_mtime: Option<std::time::SystemTime>,
    overview_cursor: usize,
    annots: Vec<Annot>,
    scales: Vec<Scale>,
    layout: Option<Layout>,
    fields: crate::forms::Values,
    form: Vec<FormField>,
    scale_found: HashMap<usize, Vec<(String, f64)>>,
    scale_found_at: HashMap<usize, Vec<(String, f64, Rect)>>,
    scale_asked: HashSet<usize>,
    find: Find,
    find_from: usize,
    next_id: u64,
    undo: Vec<Step>,
    redo: Vec<Step>,
    dirty: bool,
    selected: Vec<u64>,
    lock: Option<std::fs::File>,
    read_only: bool,
    read_only_why: String,
    failed: HashSet<usize>,
    thumbs: HashMap<usize, PageTex>,
    req_thumb: HashSet<usize>,
    /// Where it was looking, and its pages as rendered then (kept for the most
    /// recently parked tabs only, see `TEX_TABS`, so switching back is instant).
    view: View,
    /// When it was parked, for keeping textures for the latest few.
    parked_seq: u64,
}

/// One view of a document: where it looks, and what's rendered for it. The
/// shown view's fields live in `App`; split screen's other pane and parked
/// tabs keep theirs here.
struct View {
    /// Tells this view's renders from another's (both panes may show one document).
    id: u64,
    zoom: f32,
    offset: Vec2,
    canvas: Rect,
    fit_pending: bool,
    last_view_change: f64,
    view_key: (f32, Vec2),
    scroll_streak: (f64, f64, f32),
    base: HashMap<usize, PageTex>,
    patch: HashMap<TileKey, PageTex>,
    req_base: HashMap<usize, f32>,
    req_patch: HashMap<TileKey, f32>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            id: 0,
            zoom: 1.0,
            offset: Vec2::ZERO,
            canvas: Rect::NOTHING,
            fit_pending: false,
            last_view_change: 0.0,
            view_key: (0.0, Vec2::ZERO),
            scroll_streak: (0.0, 0.0, 0.0),
            base: HashMap::new(),
            patch: HashMap::new(),
            req_base: HashMap::new(),
            req_patch: HashMap::new(),
        }
    }
}

/// Split screen's other pane: the shown document at a place of its own, or
/// another tab's document (whose view is then in its `Parked`).
struct Pane {
    /// `None`: the shown document. `Some`: the generation of the tab it shows.
    doc: Option<u64>,
    /// Its view of the shown document (unused while it shows another tab).
    view: View,
    /// A page to bring into view when it's next drawn (after fitting a new view).
    page: Option<usize>,
}

/// A finished export (or one that failed), shown in the window's corner.
struct Notice {
    title: String,
    body: String,
    /// The file written, to open or show in its folder.
    file: Option<PathBuf>,
    ok: bool,
    /// When it goes: NaN until first shown; failures stay until closed.
    until: f64,
}

/// Where pages are to be inserted: before or after this page (found again by
/// itself, so pages moved meanwhile don't put them elsewhere).
#[derive(Clone)]
struct Anchor {
    page: crate::pages::PageRef,
    after: bool,
}

/// Pages dragged in the sidebar or overview, and where they'd go if dropped
/// now (before that page; the page count for the end).
struct PageDrag {
    pages: Vec<usize>,
    to: Option<usize>,
}

/// A change asked for from a page's menu, made once the thumbnails are drawn
/// (they're drawn from the page list it changes).
enum PageOp {
    /// Open the page in a tab of its own / in split view.
    Tab(usize),
    Split(usize),
    Blank(usize, bool),
    FromFile(usize, bool),
    Delete(Vec<usize>),
    /// Copies of the pages, with their markups, after the last of them.
    Duplicate(Vec<usize>),
    /// Turn the pages clockwise by this many degrees (90, 180, -90).
    Rotate(Vec<usize>, i32),
    /// Open the Rotate pages window with these pages filled in.
    RotateMany(Vec<usize>),
    /// Save the pages as a PDF of their own, with their markups.
    Extract(Vec<usize>),
}

/// The window for picking which pages of another PDF to insert.
struct InsertWin {
    /// The document they go into.
    doc: PathBuf,
    anchor: Anchor,
    /// Its stored copy (`pages::store`), file name and page sizes.
    file: String,
    name: String,
    sizes: Vec<Vec2>,
    range: String,
    error: Option<String>,
}

/// The Rotate pages window: which pages, which way, and whether only the
/// odd or even ones of them.
struct RotateWin {
    /// The document it was opened on (it closes if another is shown).
    doc: Option<PathBuf>,
    /// The pages' arrangement and count then: it closes if they change, as
    /// its page numbers would name other sheets.
    layout: (Option<crate::pages::Layout>, usize),
    /// Put the typing cursor in the range (on opening, and after an error).
    focus: bool,
    range: String,
    degrees: i32,
    /// None: all of them; Some(true): odd page numbers; Some(false): even.
    odd: Option<bool>,
    error: Option<String>,
}

/// An undo step: the markups and scales before a change, and the pages'
/// arrangement and sizes when it rearranged them.
/// Markups, scales, the arrangement if it changed, and the form values if they did.
type Step = (Vec<Annot>, Vec<Scale>, Option<PageStep>, Option<crate::forms::Values>);

/// What an undo step that rearranged pages puts back: the arrangement and page
/// sizes, and the proposed markups and scales the change took out of the
/// proposals (on pages it deleted), to go back in.
struct PageStep {
    layout: Layout,
    sizes: Vec<Vec2>,
    proposals: Vec<proposals::Proposal>,
}

/// Where page `p` goes, by `map` (old index to new, `None`: deleted), with the
/// arrangement then `len` pages long. Markups on pages past the end (a PDF
/// that has lost pages) stay past it, so they never land on a page put there.
fn moved_to(map: &[Option<usize>], len: usize, p: usize) -> Option<usize> {
    if p < map.len() { map[p] } else { Some(len + (p - map.len())) }
}

/// Background tabs that keep their rendered pages.
const TEX_TABS: usize = 2;

/// What the shown views want rendered this frame: what the worker should
/// keep (`render::Keep`) and the requests to send.
#[derive(Default)]
struct Wanted {
    base: HashSet<(u64, usize)>,
    tiles: HashSet<(u64, usize, [i32; 2])>,
    thumbs: HashSet<usize>,
    thumbs_missing: HashSet<usize>,
    thumbs_generation: u64,
    reqs: Vec<Req>,
}

/// A place in the tab strip; the shown tab's state is in `App`. A document
/// may have several tabs, each its own view of it: its state is with the one
/// shown, or else with one of them (`parked`), the others holding only their
/// view (`view_of`).
#[derive(Default)]
struct Tab {
    parked: Option<Box<Parked>>,
    /// Another tab's document (by generation), seen from a place of its own.
    view_of: Option<(u64, View)>,
}

/// Moves `m`'s entries to new keys (`None`: dropped).
fn follow<K: Eq + std::hash::Hash, V>(m: &mut HashMap<K, V>, to: impl Fn(&K) -> Option<K>) {
    *m = std::mem::take(m).into_iter().filter_map(|(k, v)| to(&k).map(|k| (k, v))).collect();
}

/// Where each page sits in the scroll of pages, the widest page, and the total height.
fn layout(pages: &[Vec2]) -> (Vec<f32>, f32, f32) {
    let mut y = GAP;
    let mut ys = Vec::with_capacity(pages.len());
    let mut w = 0.0f32;
    for s in pages {
        ys.push(y);
        y += s.y + GAP;
        w = w.max(s.x);
    }
    (ys, w, y)
}

/// Page sizes offered for a new document: name and portrait size in points.
const PAGE_SIZES: [(&str, Vec2); 9] = [
    ("Letter  8.5 × 11 in", Vec2::new(612.0, 792.0)),
    ("Legal  8.5 × 14 in", Vec2::new(612.0, 1008.0)),
    ("Tabloid  11 × 17 in", Vec2::new(792.0, 1224.0)),
    ("ARCH C  18 × 24 in", Vec2::new(1296.0, 1728.0)),
    ("ARCH D  24 × 36 in", Vec2::new(1728.0, 2592.0)),
    ("ARCH E  36 × 48 in", Vec2::new(2592.0, 3456.0)),
    ("A4  210 × 297 mm", Vec2::new(595.3, 841.9)),
    ("A3  297 × 420 mm", Vec2::new(841.9, 1190.6)),
    ("A1  594 × 841 mm", Vec2::new(1683.8, 2383.9)),
];

/// A new document waiting on what to do with the work saved for a PDF that was
/// at its path before and isn't there now (`App::leftover_window`).
struct Leftover {
    /// What was being made (`Pick::NewDoc` or `Pick::NewFrom`).
    pick: Pick,
    path: PathBuf,
    /// What's saved, in words, and when it last was.
    what: String,
    when: Option<i64>,
}

/// The New document window's choices.
struct NewDoc {
    size: usize,
    landscape: bool,
    pages: usize,
    /// From a template rather than blank.
    from_template: bool,
    /// The templates to pick from (read when the window opens), and the one picked.
    templates: Vec<crate::templates::Template>,
    template: Option<PathBuf>,
    /// The folders `templates` was read from (read again when they change).
    scanned: Option<Vec<PathBuf>>,
    /// Templates being read, on a thread of their own (a shared folder on a
    /// network drive can take seconds to list, which mustn't hold the window).
    scanning: Option<std::sync::mpsc::Receiver<Vec<crate::templates::Template>>>,
}

impl Default for NewDoc {
    fn default() -> Self {
        Self { size: 0, landscape: false, pages: 1, from_template: false, templates: Vec::new(), template: None, scanned: None, scanning: None }
    }
}

/// The find bar (Ctrl+F) and its results.
#[derive(Default)]
struct Find {
    open: bool,
    query: String,
    /// Search the results belong to; bumped on every new query.
    id: u64,
    /// Matches in page order: page and a box per line of the match.
    hits: Vec<(usize, Vec<Rect>)>,
    /// Pages still to report for the current search.
    pending: usize,
    /// A page had more matches than were reported.
    more: bool,
    /// Index into `hits` of the match shown.
    cur: Option<usize>,
    focus: bool,
}

/// The scale window (U) and what it is in the middle of.
#[derive(Default)]
struct ScaleWin {
    open: bool,
    /// Region the next scale is for, drawn with `Tool::ScaleRegion`; otherwise the whole page.
    target: Option<(usize, Rect)>,
    /// Calibration line awaiting its real length.
    calib: Option<(usize, Pos2, Pos2)>,
    calib_text: String,
    /// Scales written on each page, from its text.
    found: HashMap<usize, Vec<(String, f64)>>,
    /// The same, each with where it's written, for checking regions.
    found_at: HashMap<usize, Vec<(String, f64, Rect)>>,
    asked: HashSet<usize>,
}

pub struct App {
    worker: Option<Worker>,
    status: String,
    status_until: f64,

    path: Option<PathBuf>,
    generation: u64,
    pages: Vec<Vec2>,
    page_y: Vec<f32>,
    doc_w: f32,
    doc_h: f32,

    zoom: f32,
    offset: Vec2,
    canvas: Rect,
    fit_pending: bool,
    /// When the zoom last changed: tiles wait for it to settle (panning doesn't make them wait).
    last_view_change: f64,
    /// (streak start time, last scroll time, direction) for scroll acceleration.
    scroll_streak: (f64, f64, f32),
    view_key: (f32, Vec2),

    base: HashMap<usize, PageTex>,
    /// Sharp tiles over the view when zoomed in past the whole-page render.
    patch: HashMap<TileKey, PageTex>,
    req_base: HashMap<usize, f32>,
    /// Tiles asked for, at the scale asked for.
    req_patch: HashMap<TileKey, f32>,
    thumbs: HashMap<usize, PageTex>,
    req_thumb: HashSet<usize>,
    /// Thumbnails drawn this frame (sidebar or overview); requested after layout.
    thumbs_wanted: Vec<usize>,
    show_sidebar: bool,
    show_markups: bool,
    show_stamps: bool,
    /// Review panel (Y): agents' proposals. Takes the right side over from markups/stamps.
    show_review: bool,
    /// Proposals for this PDF as last read, and the file's time then.
    props: Proposals,
    /// The proposals file for this PDF (beside its markups file).
    props_path: Option<PathBuf>,
    /// This PDF's markups file.
    markups_file: Option<PathBuf>,
    /// Proposed markups already accepted, saved with the markups (`Sidecar::accepted`).
    accepted: Vec<String>,
    /// What was last taken in from this document, an editable export, saved
    /// with its markups (`Sidecar::synced`, `carry::merge`).
    synced: Option<carry::Synced>,
    /// Documents being opened (by generation) whose editable-export markups
    /// are wanted back: whether they have markups of their own already, to
    /// merge into (`sync_carried`).
    syncing: HashMap<u64, bool>,
    props_mtime: Option<std::time::SystemTime>,
    props_checked: f64,
    /// Proposal row under the pointer: batch id and markup id (outlined on the sheet).
    props_hover: Option<(String, u64)>,
    overview: bool,
    overview_tile: f32,
    overview_cursor: usize,
    prefs: sidecar::Prefs,
    prefs_dirty: bool,
    overview_cols: usize,
    /// Scroll the overview to the cursor on the next frame.
    overview_scroll: bool,
    /// Page the sidebar last scrolled to, so it follows the view without fighting the user.
    sidebar_synced: Option<usize>,

    annots: Vec<Annot>,
    /// Drawing scales on this document's pages.
    scales: Vec<Scale>,
    /// Its pages as arranged (moved, deleted, added); none for the PDF's own order.
    layout: Option<Layout>,
    /// Values typed into the PDF's own form fields (`Sidecar::fields`).
    fields: crate::forms::Values,
    /// A line to add to the next export's report (break lines fixed in the page).
    export_note: Option<String>,
    /// The PDF's form fields where they sit on the arranged pages (from the worker).
    form: Vec<FormField>,
    /// The text or list field being filled in: its name and widget (index into `form`).
    field_edit: Option<FieldEdit>,
    /// Pages picked in the overview (Ctrl/Shift+click), to move or delete together.
    page_sel: BTreeSet<usize>,
    /// Pages being dragged to a new place in the sidebar or overview.
    page_drag: Option<PageDrag>,
    /// A page menu's choice, made after the thumbnails are drawn.
    page_op: Option<PageOp>,
    /// A PDF being read to insert pages from: the document, where they go, and the PDF.
    inserting: Option<(PathBuf, Anchor, PathBuf)>,
    /// The window for choosing which of its pages to insert.
    insert_win: Option<InsertWin>,
    rotate_win: Option<RotateWin>,
    /// Measurement (or calibration line) being clicked out: its page and points so far.
    building: Option<(usize, Vec<Pos2>)>,
    scale_win: ScaleWin,
    find: Find,
    /// The New document window, while open.
    new_doc: Option<NewDoc>,
    /// Asking about markups left from an earlier PDF at the name chosen for a new one.
    leftover: Option<Leftover>,
    /// A blank PDF being written: its path and the markups lock held for it.
    creating: Option<(PathBuf, sidecar::Claim)>,
    /// A template being copied for a new document (from a team drive it can take
    /// a while): how it went, where to (as chosen, and as opened), and that path's
    /// markups lock.
    copying: Option<(std::sync::mpsc::Receiver<std::io::Result<()>>, PathBuf, PathBuf, sidecar::Claim, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    /// Images being stored for placing: (stored name, file name, pixels) or an error, the drop target, the document then.
    pictures: (mpsc::Sender<PictureDone>, mpsc::Receiver<PictureDone>),
    /// Images waiting to be placed after the one being placed now.
    queued_pictures: std::collections::VecDeque<Place>,
    /// Bumped when placing is cancelled, so images still being stored are let go.
    picture_epoch: u64,
    /// Images dropped on a sheet still being stored.
    pictures_in_flight: usize,
    /// Open documents in tab order; `tabs[cur_tab]` is the one shown (its state is in `self`).
    tabs: Vec<Tab>,
    cur_tab: usize,
    /// The window title needs updating (tab switched or closed).
    title_dirty: bool,
    /// The latest document generation handed out.
    last_generation: u64,
    /// When to next try saving background tabs whose save failed.
    parked_retry_at: f64,
    /// Scroll the tab strip to the shown tab on the next frame.
    tab_scroll: bool,
    /// Page in view when the search started: the first match shown is at or after it.
    find_from: usize,
    /// Shift held over the canvas (squares a measurement's next point).
    shift: bool,
    next_id: u64,
    /// Markups and scales before each change (scale changes relabel measurements, so they undo with them).
    undo: Vec<Step>,
    redo: Vec<Step>,
    dirty: bool,

    tool: Tool,
    /// Color chosen per tool (absent: the first of `COLORS`).
    tool_color: HashMap<Tool, Rgb>,
    /// Fill color chosen per tool, or none.
    /// Absent: the markup's own default (callouts white, areas a tint, others none).
    tool_fill: HashMap<Tool, Option<Rgb>>,
    /// Opacity of new fills, 0..=255.
    fill_alpha: u8,
    /// The opacity slider's value during a drag (percent), applied on release.
    fill_pending: Option<f32>,
    /// The hatch scale being dragged, applied on release.
    hatch_scale_pending: Option<f32>,
    /// Line type per tool (absent or `None`: solid).
    tool_line: HashMap<Tool, Arc<LineType>>,
    /// Callout and arrow ends chosen per tool (arrowheads otherwise).
    tool_end: HashMap<Tool, annot::End>,
    /// Hatch per tool (absent: none).
    tool_hatch: HashMap<Tool, HatchFill>,
    /// Bold, italic, underline for new notes.
    text_format: [bool; 3],
    /// Alignment for new notes: across, and up and down.
    text_align: (annot::HAlign, annot::VAlign),
    /// The characters selected in the note being typed (the cursor, when equal).
    edit_sel: Option<std::ops::Range<usize>>,
    /// Formatting for what's typed next at the cursor (B / I / U with nothing selected).
    typing: Option<annot::Fmt>,
    /// Line types and hatches to pick from.
    patterns: patterns::Library,
    /// The library being read in the background.
    patterns_rx: Option<mpsc::Receiver<patterns::Library>>,
    /// The team folder's stamps (`team`), listed under Team; not saved in one's own library.
    team_stamps: Vec<stamps::Entry>,
    /// The team folder's tool sets (`Tools/`), read only.
    team_tools: Vec<crate::chest::TeamSet>,
    /// The team folder's tool panel (`panel.json`), if it has one.
    team_panel: Option<crate::quickbar::Panel>,
    /// The team folder being read in the background.
    team_rx: Option<mpsc::Receiver<TeamLoad>>,
    /// What the team folder had when last read, for Settings.
    team_summary: String,
    /// Its Templates folder, as found then.
    team_templates: Option<PathBuf>,
    /// Its staff list, who can be tagged in a reply.
    staff: Vec<crate::team::Person>,
    /// The Notify window, when open.
    notify: Option<NotifyPop>,
    /// The reply box drawn last (`thread_ui`), by id.
    reply_box: Option<egui::Id>,
    /// Width, text size, format and alignment, and fill opacity in use before a
    /// tool with a saved look took over (`enter_tool_look`), given back after it.
    general: Option<(f32, f32, [bool; 3], (annot::HAlign, annot::VAlign), u8)>,
    /// The image decoder thread's queue (started when first needed).
    decoder: Option<mpsc::Sender<String>>,
    /// Images decoded for textures, by stored name.
    decoding: (mpsc::Sender<Decoded>, mpsc::Receiver<Decoded>),
    /// Wakes the window when background work finishes (none in tests).
    repaint: Option<egui::Context>,
    /// Answers from greenline-cli jobs (`run_cli`).
    cli_done: (mpsc::Sender<CliDone>, mpsc::Receiver<CliDone>),
    width: f32,
    text_size: f32,
    /// Selected markup ids; the last one is the lead whose color/size the toolbar shows.
    selected: Vec<u64>,
    drag: Drag,
    editing: Option<u64>,
    edit_needs_focus: bool,
    goto: Option<String>,
    show_help: bool,
    /// The help guide's page, and what's searched for there.
    help_page: crate::help::Page,
    help_query: String,
    /// The window for picking the tool panel's buttons.
    customize_bar: bool,
    /// The tool panel's grip is being dragged (to dock it or float it elsewhere).
    tool_drag: bool,
    /// The command finder (Ctrl+K), while open.
    palette: Option<Palette>,
    /// A paste asked for from a menu (in place?, where): the clipboard comes as an event.
    paste_req: Option<(bool, Option<Pos2>)>,
    /// The frame `paste_req` was asked in: eframe answers two frames later (or not at all: an
    /// empty clipboard), and an ask not answered a frame after that is dropped.
    paste_asked: u64,
    /// Pages' characters and their boxes (document generation, page), for highlighting text.
    page_chars: HashMap<(u64, usize), Arc<Vec<(char, Rect)>>>,
    /// Pages whose characters are on their way (`Req::Chars`).
    chars_asked: HashSet<(u64, usize)>,
    /// Pages' drawn line segments (`Req::Segments`), for snapping; and those on their way.
    page_segs: HashMap<(u64, usize), Arc<Vec<[Pos2; 2]>>>,
    segs_asked: HashSet<(u64, usize)>,
    /// A highlight being dragged along text: the character it started on.
    text_hl: Option<usize>,
    /// The dimension whose value is being typed, and the text so far.
    dim_edit: Option<(u64, String)>,
    /// The properties popover, when it's open (or pinned: `Prefs::props_pinned`).
    info_pop: Option<InfoPop>,
    /// Replies being written, not yet posted, by document (generation) and markup:
    /// kept while the selection, the popover or the file's state change.
    reply_drafts: HashMap<(u64, u64), String>,
    /// What's typed in the markup list's filter box (`filter::Filter`).
    list_filter: String,
    /// A properties field had the keyboard this frame: its Enter, Esc and Alt+Enter
    /// are its own, not the drawing's (the pinned pane is drawn before `shortcuts`).
    info_keys: bool,
    /// Match format: the look picked up, given to each markup clicked (Esc ends).
    matching: Option<Annot>,
    /// The color menu's custom picker, before it's used.
    custom_color: Color32,
    notice: Option<Notice>,
    /// Markups copied (Ctrl+C), with the text put on the clipboard for them.
    clip: Option<(String, Vec<Annot>)>,
    /// Pastes of them made beside where they were, each a step further on.
    clip_steps: u32,
    /// The markups on the clipboard were cut: their first paste moves them (they
    /// keep who made them, when, and their replies).
    clip_cut: HashSet<u64>,
    /// What pastes moved each of them to (the markups file, and every id made):
    /// while any is still there, or they went into another document (which
    /// can't be looked in from here), pasting again copies; once they're all
    /// undone or deleted, it moves again.
    cut_pasted: HashMap<u64, (Option<PathBuf>, Vec<u64>)>,
    /// A tab dragged down onto a split-screen pane (its index, where dropped).
    tab_to_pane: Option<(usize, Pos2)>,
    /// The last snapshot copied (its pixel size) and its size in points: a
    /// picture that size pasted back comes in at that size.
    grab: Option<([usize; 2], Vec2, u64)>,
    /// A cut whose picture is on the clipboard, erased once the drag or edit under way is over.
    cut_ready: Option<(u64, usize, Vec<Pos2>)>,
    /// The clipboard snapshots go on (made when first needed).
    clipboard: Option<arboard::Clipboard>,
    /// Since V last came up: a plain V press seen, and text pasted. Ctrl+V's
    /// press comes as a paste event (text on the clipboard) or nothing at all
    /// (a picture alone): so V coming up after neither reads a picture.
    v_key: (bool, bool),

    library: stamps::Library,
    /// Library images as textures, by stored name; `tex_failed` ones won't load.
    textures: HashMap<String, TextureHandle>,
    tex_failed: HashSet<String>,
    placing: Option<Place>,
    /// Markup list rows as last laid out: by markup id, the note and width they
    /// were laid out for, and their height.
    list_heights: HashMap<u64, ((u64, &'static str), f32), foldhash::fast::FixedState>,
    /// Pointer over the canvas, for the placement preview.
    hover: Option<Pos2>,
    date_text: String,
    copy_all: bool,
    copy_pages: String,
    /// Library entry being renamed, and the name so far.
    renaming: Option<(usize, String)>,
    /// Markups saved to place again (the tool chest).
    chest: crate::chest::Chest,
    /// Tool in the chest being renamed, and the name so far.
    renaming_tool: Option<(usize, String)>,
    /// One's own tool (by id) whose count settings are open.
    count_tool: Option<String>,
    /// A command whose new key is being pressed (Settings ▸ Keyboard shortcuts).
    capturing: Option<Action>,
    keys_query: String,
    /// Whether Settings' keys were shown last frame (a key is pressed for one only while they are).
    keys_shown: bool,
    /// Keys whose press a changed key or a key being given took: their release is dropped too
    /// (V's, say, would paste a picture).
    swallowed: HashSet<Key>,
    /// Keys standing in for a command's own (`remap_keys`), whose releases come up as its own's.
    stood: Vec<(Key, Key)>,
    /// `i.modifiers` were set by a stand-in this frame, to be put back.
    stood_in: bool,

    /// Screen text scale correction so Liberation Sans matches Helvetica widths,
    /// and its baseline offset as a fraction of the font size.
    text_k: Option<(f32, f32)>,

    /// Writes markups files off the UI thread.
    saver: sidecar::Saver,
    /// Tabs parked so far (`Parked::parked_seq`).
    parked_seq: u64,
    /// The shown view's id (`View::id`), and the last handed out.
    view_id: u64,
    next_view_id: u64,
    /// Split screen's other pane, when the screen is split.
    other: Option<Pane>,
    /// Whether the shown (active) pane is the left one.
    active_left: bool,
    /// Split screen: the left pane's share of the width.
    split: f32,
    /// The pane (`true`: the left) the wheel was last turned over, while its
    /// smoothed scroll plays out; `None` elsewhere, or once it has.
    wheel_on: Option<bool>,
    /// A turn of the wheel is easing out (wherever it was turned): only the pane it was
    /// turned over zooms with it, while a zoom with no wheel (a pinch) goes where it is.
    wheel_turning: bool,
    /// Where the panes take the wheel this frame, and the pointer as raw input last
    /// placed it: wheel events there are adjusted to `Prefs::wheel_zooms` and `wheel_speed`
    /// before egui reads them (`adjust_wheel`).
    pane_rects: Vec<Rect>,
    pointer_at: Option<Pos2>,
    /// The wheel zooming (`Prefs::wheel_zooms`): whether the turn under way zooms, and when
    /// its last event came. A turn's events (a touchpad's sideways and upright parts too)
    /// all do as its first did, as egui eases each turn out under its latest event's keys;
    /// other keys held start another turn.
    wheel_turn: Option<WheelTurn>,
    /// Split screen scrolling together (`Prefs::split_sync`): the views as left by the last
    /// frame's sync (keyed by which side is active and the documents shown), to tell which
    /// side moved.
    sync_seen: Option<SyncSeen>,
    /// Painting the other pane (with its state swapped in): no gestures or previews.
    inactive: bool,
    /// Saves asked for so far, and by markups file the number of its latest: only that one's outcome counts.
    save_seq: u64,
    save_seqs: HashMap<PathBuf, u64>,
    lock: Option<std::fs::File>,
    read_only: bool,
    /// Shown while `read_only`: why markups aren't being autosaved.
    read_only_why: String,
    now: f64,
    save_retry_at: f64,
    /// When and on what the last arrow-key nudge happened, so a run of them is one undo step.
    last_nudge: (f64, Vec<u64>),
    failed: HashSet<usize>,
    /// Dialog asked for this frame; opened at the end of `ui()`, which has the window handle.
    ask: Option<Pick>,
    /// The open dialog's answer (no paths if cancelled).
    dialog: Option<mpsc::Receiver<(Pick, Vec<PathBuf>)>>,
}

/// How near an edge of the window the tool panel's grip must be let go to dock there.
const DOCK_REACH: f32 = 64.0;

/// The command finder: what's typed, and the row picked.
#[derive(Default)]
struct Palette {
    query: String,
    pick: usize,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, path: Option<PathBuf>) -> Self {
        install_fonts(&cc.egui_ctx);
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let prefs = sidecar::load_prefs();
        crate::theme::install(&cc.egui_ctx, prefs.theme);
        crate::system::attach(&cc.egui_ctx, prefs.theme == egui::ThemePreference::System);
        let (worker, status) = match Worker::spawn(cc.egui_ctx.clone()) {
            Ok(w) => (Some(w), String::from("Ctrl+O to open a PDF (or drop one here)")),
            Err(e) => (None, format!("PDFium failed to load: {e}")),
        };
        if prefs.spellcheck {
            crate::spell::warm();
        }
        let mut app = Self::with(worker, status, prefs);
        let ctx = cc.egui_ctx.clone();
        app.saver = sidecar::Saver::spawn(move || ctx.request_repaint());
        app.repaint = Some(cc.egui_ctx.clone());
        app.library = stamps::Library::load();
        app.chest = crate::chest::Chest::load();
        if let Some(why) = app.chest.unread.clone() {
            app.toast(format!("Some saved tools couldn't be read ({why}); the file is kept as tools.json.bak when tools are next saved"));
        }
        app.reload_team();
        if let Some(p) = path {
            app.open(p);
        }
        app
    }

    fn with(worker: Option<Worker>, status: String, prefs: sidecar::Prefs) -> Self {
        let mut app = Self {
            worker,
            status,
            status_until: f64::INFINITY,
            path: None,
            generation: 0,
            pages: Vec::new(),
            page_y: Vec::new(),
            doc_w: 0.0,
            doc_h: 0.0,
            zoom: 1.0,
            offset: Vec2::ZERO,
            canvas: Rect::NOTHING,
            fit_pending: false,
            last_view_change: 0.0,
            scroll_streak: (0.0, f64::NEG_INFINITY, 0.0),
            view_key: (0.0, Vec2::ZERO),
            base: HashMap::new(),
            patch: HashMap::new(),
            req_base: HashMap::new(),
            req_patch: HashMap::new(),
            thumbs: HashMap::new(),
            req_thumb: HashSet::new(),
            thumbs_wanted: Vec::new(),
            show_sidebar: prefs.show_sidebar,
            show_markups: prefs.show_markups && !prefs.show_stamps,
            show_stamps: prefs.show_stamps,
            show_review: false,
            props: Proposals::default(),
            props_path: None,
            markups_file: None,
            accepted: Vec::new(),
            synced: None,
            syncing: HashMap::new(),
            props_mtime: None,
            props_checked: f64::NEG_INFINITY,
            props_hover: None,
            overview: false,
            overview_tile: 240.0,
            overview_cursor: 0,
            date_text: stamps::today(&prefs.date_format),
            prefs,
            prefs_dirty: false,
            overview_cols: 1,
            overview_scroll: false,
            sidebar_synced: None,
            annots: Vec::new(),
            scales: Vec::new(),
            layout: None,
            fields: Default::default(),
            export_note: None,
            form: Vec::new(),
            field_edit: None,
            page_sel: BTreeSet::new(),
            page_drag: None,
            page_op: None,
            inserting: None,
            insert_win: None,
            rotate_win: None,
            building: None,
            scale_win: ScaleWin::default(),
            find: Find::default(),
            new_doc: None,
            leftover: None,
            creating: None,
            copying: None,
            pictures: mpsc::channel(),
            queued_pictures: Default::default(),
            picture_epoch: 0,
            pictures_in_flight: 0,
            tabs: vec![Tab::default()],
            cur_tab: 0,
            title_dirty: false,
            last_generation: 0,
            parked_retry_at: 0.0,
            tab_scroll: false,
            find_from: 0,
            shift: false,
            next_id: 1,
            undo: Vec::new(),
            redo: Vec::new(),
            dirty: false,
            tool: Tool::Callout,
            tool_color: HashMap::from([(Tool::Highlight, COLORS[5].0)]),
            tool_fill: HashMap::new(),
            fill_alpha: 128,
            fill_pending: None,
            hatch_scale_pending: None,
            tool_line: HashMap::new(),
            tool_end: HashMap::new(),
            tool_hatch: HashMap::new(),
            text_format: [false; 3],
            text_align: Default::default(),
            edit_sel: None,
            typing: None,
            patterns: patterns::Library::builtins(),
            patterns_rx: None,
            team_stamps: Vec::new(),
            team_tools: Vec::new(),
            team_panel: None,
            team_rx: None,
            team_summary: String::new(),
            team_templates: None,
            staff: Vec::new(),
            notify: None,
            reply_box: None,
            general: None,
            decoder: None,
            decoding: mpsc::channel(),
            repaint: None,
            cli_done: mpsc::channel(),
            width: 2.0,
            text_size: 12.0,
            selected: Vec::new(),
            drag: Drag::None,
            editing: None,
            edit_needs_focus: false,
            goto: None,
            show_help: false,
            help_page: Default::default(),
            help_query: String::new(),
            customize_bar: false,
            tool_drag: false,
            palette: None,
            paste_req: None,
            paste_asked: 0,
            page_chars: HashMap::new(),
            chars_asked: HashSet::new(),
            page_segs: HashMap::new(),
            segs_asked: HashSet::new(),
            text_hl: None,
            dim_edit: None,
            info_pop: None,
            reply_drafts: HashMap::new(),
            list_filter: String::new(),
            info_keys: false,
            matching: None,
            custom_color: Color32::from_rgb(0x6B, 0x9A, 0x1E),
            notice: None,
            clip: None,
            clip_steps: 0,
            clip_cut: HashSet::new(),
            cut_pasted: HashMap::new(),
            tab_to_pane: None,
            grab: None,
            cut_ready: None,
            clipboard: None,
            v_key: (false, false),
            library: stamps::Library::default(),
            textures: HashMap::new(),
            tex_failed: HashSet::new(),
            placing: None,
            list_heights: HashMap::default(),
            hover: None,
            copy_all: true,
            copy_pages: String::new(),
            renaming: None,
            chest: crate::chest::Chest::default(),
            renaming_tool: None,
            count_tool: None,
            capturing: None,
            keys_query: String::new(),
            keys_shown: false,
            swallowed: HashSet::new(),
            stood: Vec::new(),
            stood_in: false,
            text_k: None,
            saver: sidecar::Saver::spawn(|| {}),
            parked_seq: 0,
            view_id: 1,
            next_view_id: 1,
            other: None,
            active_left: true,
            split: 0.5,
            wheel_on: None,
            wheel_turning: false,
            pane_rects: Vec::new(),
            pointer_at: None,
            wheel_turn: None,
            sync_seen: None,
            inactive: false,
            save_seq: 0,
            save_seqs: HashMap::new(),
            lock: None,
            read_only: false,
            read_only_why: String::new(),
            now: 0.0,
            save_retry_at: 0.0,
            last_nudge: (f64::NEG_INFINITY, Vec::new()),
            failed: HashSet::new(),
            ask: None,
            dialog: None,
        };
        for d in app.prefs.tool_defaults.clone() {
            if let Some(t) = tool_named(&d.tool) {
                app.take_default(t, &d.look);
            }
        }
        // The tool it starts with, as set.
        app.enter_tool_look(app.tool);
        app
    }

    // -----------------------------------------------------------------------
    // Document

    /// Moves the shown document's state out of `self`, leaving it empty.
    fn park(&mut self) -> Box<Parked> {
        // A move or resize under way already changed the markups: finish it, so it's saved and undoable.
        if matches!(self.drag, Drag::Move { .. } | Drag::Handle { .. }) {
            self.end_drag();
        }
        self.commit_edit();
        self.info_pop = None;
        self.save_sidecar();
        let mut p = Box::<Parked>::default();
        self.swap_doc(&mut p);
        self.swap_view(&mut p.view);
        self.parked_seq += 1;
        p.parked_seq = self.parked_seq;
        // Scale suggestions asked for but not back yet are asked again when it's shown.
        let found = &p.scale_found;
        p.scale_asked.retain(|pg| found.contains_key(pg));
        // Renders and thumbnails on their way are dropped (they're for a view no longer shown): ask again when shown.
        p.view.req_base.clear();
        p.view.req_patch.clear();
        p.req_thumb.clear();
        // What's left is a fresh, empty document and view.
        self.next_id = 1;
        self.view_id = self.new_view_id();
        self.drop_view_state();
        p
    }

    /// Makes a parked document the shown one.
    fn unpark(&mut self, mut p: Box<Parked>) {
        self.drop_view_state();
        self.swap_doc(&mut p);
        self.swap_view(&mut p.view);
        // Find results are for this document's search; let the worker know which one is
        // wanted, and pick up a search that was cut short by the switch.
        if let Some(w) = &self.worker {
            w.keep.lock().unwrap().search = self.find.id;
        }
        if self.find.open && self.find.pending > 0 {
            self.start_search();
        }
    }

    fn new_view_id(&mut self) -> u64 {
        self.next_view_id += 1;
        self.next_view_id
    }

    /// Trades the shown document (markups, selection, undo, lock...) for `p`'s.
    fn swap_doc(&mut self, p: &mut Parked) {
        use std::mem::swap;
        swap(&mut self.path, &mut p.path);
        swap(&mut self.generation, &mut p.generation);
        swap(&mut self.pages, &mut p.pages);
        swap(&mut self.page_y, &mut p.page_y);
        swap(&mut self.doc_w, &mut p.doc_w);
        swap(&mut self.doc_h, &mut p.doc_h);
        swap(&mut self.props, &mut p.props);
        swap(&mut self.props_path, &mut p.props_path);
        swap(&mut self.markups_file, &mut p.markups_file);
        swap(&mut self.accepted, &mut p.accepted);
        swap(&mut self.synced, &mut p.synced);
        swap(&mut self.props_mtime, &mut p.props_mtime);
        swap(&mut self.overview_cursor, &mut p.overview_cursor);
        swap(&mut self.annots, &mut p.annots);
        swap(&mut self.scales, &mut p.scales);
        swap(&mut self.layout, &mut p.layout);
        swap(&mut self.fields, &mut p.fields);
        swap(&mut self.form, &mut p.form);
        swap(&mut self.scale_win.found, &mut p.scale_found);
        swap(&mut self.scale_win.found_at, &mut p.scale_found_at);
        swap(&mut self.scale_win.asked, &mut p.scale_asked);
        swap(&mut self.find, &mut p.find);
        swap(&mut self.find_from, &mut p.find_from);
        swap(&mut self.next_id, &mut p.next_id);
        swap(&mut self.undo, &mut p.undo);
        swap(&mut self.redo, &mut p.redo);
        swap(&mut self.dirty, &mut p.dirty);
        swap(&mut self.selected, &mut p.selected);
        swap(&mut self.lock, &mut p.lock);
        swap(&mut self.read_only, &mut p.read_only);
        swap(&mut self.read_only_why, &mut p.read_only_why);
        swap(&mut self.failed, &mut p.failed);
        swap(&mut self.thumbs, &mut p.thumbs);
        swap(&mut self.req_thumb, &mut p.req_thumb);
    }

    /// Trades the shown view (zoom, place, rendered pages) for `v`.
    fn swap_view(&mut self, v: &mut View) {
        use std::mem::swap;
        swap(&mut self.view_id, &mut v.id);
        swap(&mut self.zoom, &mut v.zoom);
        swap(&mut self.offset, &mut v.offset);
        swap(&mut self.canvas, &mut v.canvas);
        swap(&mut self.fit_pending, &mut v.fit_pending);
        swap(&mut self.last_view_change, &mut v.last_view_change);
        swap(&mut self.view_key, &mut v.view_key);
        swap(&mut self.scroll_streak, &mut v.scroll_streak);
        swap(&mut self.base, &mut v.base);
        swap(&mut self.patch, &mut v.patch);
        swap(&mut self.req_base, &mut v.req_base);
        swap(&mut self.req_patch, &mut v.req_patch);
    }

    /// Clears what's tied to the shown document's view: rendered pages, gestures in progress.
    fn drop_view_state(&mut self) {
        self.base.clear();
        self.patch.clear();
        self.req_base.clear();
        self.req_patch.clear();
        self.thumbs.clear();
        self.req_thumb.clear();
        self.thumbs_wanted.clear();
        self.overview = false;
        self.page_sel.clear();
        self.page_drag = None;
        self.page_op = None;
        self.sidebar_synced = None;
        self.editing = None;
        self.drag = Drag::None;
        self.placing = None;
        // Images on their way to being placed belong to the document they were dropped on.
        self.queued_pictures.clear();
        self.picture_epoch += 1;
        self.building = None;
        self.scale_win.target = None;
        self.scale_win.calib = None;
        self.props_hover = None;
        self.props_checked = f64::NEG_INFINITY;
        self.last_nudge = (0.0, Vec::new());
        self.fit_pending = false;
        self.save_retry_at = 0.0;
        // A toolbar drag (opacity, hatch scale) mustn't land on the next tab's selection.
        self.fill_pending = None;
        self.hatch_scale_pending = None;
    }

    /// Lets go of rendered pages kept for background tabs beyond the latest
    /// `TEX_TABS` (not the one split screen's other pane shows).
    fn trim_parked_tex(&mut self) {
        // Other views of documents not shown render again when they're shown.
        let current = self.generation;
        for (_, v) in self.tabs.iter_mut().filter_map(|t| t.view_of.as_mut()).filter(|v| v.0 != current) {
            v.base.clear();
            v.patch.clear();
        }
        let shown = self.other.as_ref().and_then(|p| p.doc);
        let has = |p: &Parked| !p.view.base.is_empty() || !p.view.patch.is_empty() || !p.thumbs.is_empty();
        let mut seqs: Vec<u64> = self.tabs.iter().filter_map(|t| t.parked.as_deref()).filter(|p| has(p) && Some(p.generation) != shown).map(|p| p.parked_seq).collect();
        seqs.sort_unstable_by(|a, b| b.cmp(a));
        let Some(&oldest_kept) = seqs.get(TEX_TABS.saturating_sub(1)) else { return };
        for p in self.tabs.iter_mut().filter_map(|t| t.parked.as_mut()) {
            if p.parked_seq < oldest_kept && Some(p.generation) != shown {
                p.view.base.clear();
                p.view.patch.clear();
                p.thumbs.clear();
            }
        }
    }

    /// The document tab `i` shows, by generation (`None` for an empty tab).
    fn tab_doc(&self, i: usize) -> Option<u64> {
        if i == self.cur_tab {
            return self.path.as_ref().map(|_| self.generation);
        }
        let t = self.tabs.get(i)?;
        t.parked.as_ref().map(|p| p.generation).or(t.view_of.as_ref().map(|v| v.0))
    }

    /// Whether tabs `i` and `k` show one document. (Of a document's tabs, one
    /// holds it and the others are views of it, so one of the two is a view.)
    fn same_doc(&self, i: usize, k: usize) -> bool {
        let view = |t: usize| self.tabs.get(t).is_some_and(|t| t.view_of.is_some());
        i != k && (view(i) || view(k)) && self.tab_doc(i).is_some() && self.tab_doc(i) == self.tab_doc(k)
    }

    /// A background document's state, by generation.
    fn parked_doc(&self, g: u64) -> Option<&Parked> {
        self.tabs.iter().filter_map(|t| t.parked.as_deref()).find(|p| p.generation == g)
    }

    /// Opens page `page` of the shown document in a tab of its own, beside
    /// this one: another view of it, sharing its markups.
    fn open_page_in_tab(&mut self, page: usize) {
        if self.path.is_none() || page >= self.pages.len() {
            return;
        }
        let id = self.new_view_id();
        let view = View { id, zoom: self.zoom, offset: self.offset, canvas: self.canvas, ..Default::default() };
        self.tabs.insert(self.cur_tab + 1, Tab { parked: None, view_of: Some((self.generation, view)) });
        self.trade_view(self.cur_tab + 1);
        self.goto_page(page);
    }

    /// Shows tab `i`, another view of the shown document: the two trade
    /// views, this one keeping only its view.
    fn trade_view(&mut self, i: usize) {
        if matches!(self.drag, Drag::Move { .. } | Drag::Handle { .. }) {
            self.end_drag();
        }
        self.commit_edit();
        let Some((g, mut v)) = self.tabs[i].view_of.take() else { return };
        self.swap_view(&mut v);
        // Renders on their way for the view left are dropped: asked for again when it's shown.
        v.req_base.clear();
        v.req_patch.clear();
        self.tabs[self.cur_tab].view_of = Some((g, v));
        self.cur_tab = i;
        self.drag = Drag::None;
        self.building = None;
        self.overview = false;
        self.sidebar_synced = None;
        self.set_title();
    }

    /// Tab `i` (another view of a background document) takes that document's
    /// state from the tab holding it, which keeps only its view.
    fn take_doc_for(&mut self, i: usize) {
        let Some(g) = self.tabs[i].view_of.as_ref().map(|v| v.0) else { return };
        let Some(k) = self.tabs.iter().position(|t| t.parked.as_ref().is_some_and(|p| p.generation == g)) else { return };
        let (Some(mut p), Some((_, mut v))) = (self.tabs[k].parked.take(), self.tabs[i].view_of.take()) else { return };
        std::mem::swap(&mut p.view, &mut v);
        v.req_base.clear();
        v.req_patch.clear();
        self.tabs[k].view_of = Some((g, v));
        self.tabs[i].parked = Some(p);
    }

    /// Shows tab `i` (in the active pane; if the other pane shows it, that pane becomes the active one).
    fn switch_tab(&mut self, i: usize) {
        if i == self.cur_tab || i >= self.tabs.len() {
            return;
        }
        // Another view of a document.
        if let Some(g) = self.tabs[i].view_of.as_ref().map(|v| v.0) {
            // In the other pane: that pane becomes the active one, then takes this tab's view.
            if self.other.as_ref().is_some_and(|p| p.doc == Some(g)) {
                self.activate_other();
            }
            if g == self.generation && self.path.is_some() {
                self.trade_view(i);
                return;
            }
            self.take_doc_for(i);
        }
        let g = self.tabs[i].parked.as_ref().map(|p| p.generation);
        if g.is_some() && self.other.as_ref().is_some_and(|p| p.doc == g) {
            self.activate_other();
            return;
        }
        let mut parked = self.park();
        self.leaving_shown_doc(&mut parked);
        self.tabs[self.cur_tab].parked = Some(parked);
        self.trim_parked_tex();
        self.cur_tab = i;
        if let Some(p) = self.tabs[i].parked.take() {
            self.unpark(p);
        }
        self.set_title();
    }

    /// Closes tab `i`, letting its document go. The shown one is saved first,
    /// and stays open if that fails.
    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        // Its document has another tab: only this view goes.
        if self.tab_doc(i).is_some() {
            if let Some(k) = (0..self.tabs.len()).find(|&k| self.same_doc(i, k)) {
                if i == self.cur_tab {
                    // The other tab is shown instead, this one left holding only its view.
                    self.trade_view(k);
                } else if let Some(mut p) = self.tabs[i].parked.take() {
                    // It holds the document's state: hand that on, the other tab keeping its
                    // own view (split screen's other pane, if it showed this tab, shows that).
                    if let Some((_, v)) = self.tabs[k].view_of.take() {
                        p.view = v;
                    }
                    self.tabs[k].parked = Some(p);
                }
                self.tabs.remove(i);
                if i < self.cur_tab {
                    self.cur_tab -= 1;
                }
                self.set_title();
                return;
            }
        }
        // A background save still on its way may yet fail: know before letting a document go.
        self.settle_saves();
        if i == self.cur_tab {
            if matches!(self.drag, Drag::Move { .. } | Drag::Handle { .. }) {
                self.end_drag();
            }
            self.commit_edit();
            self.save_sidecar();
            if self.dirty && !self.read_only {
                self.toast("Autosave failed; keeping this tab open so markups aren't lost".into());
                return;
            }
            let p = self.park();
            // Parking saves again: if that failed, keep it.
            if p.dirty && !p.read_only {
                self.unpark(p);
                self.toast("Autosave failed; keeping this tab open so markups aren't lost".into());
                return;
            }
            if let Some(w) = &self.worker {
                w.send(Req::Close { generation: p.generation });
            }
            drop(p);
            self.tabs.remove(i);
            // Split screen on another document: that one takes over, in its pane.
            let beside = self.other.as_ref().and_then(|o| o.doc).and_then(|g| self.tabs.iter().position(|t| t.parked.as_ref().is_some_and(|p| p.generation == g)));
            if self.tabs.is_empty() {
                self.tabs.push(Tab::default());
                self.cur_tab = 0;
                self.last_generation += 1;
                self.generation = self.last_generation;
                self.status = String::from("Ctrl+O to open a PDF (or drop one here)");
                self.status_until = f64::INFINITY;
            } else {
                self.cur_tab = beside.unwrap_or(i.min(self.tabs.len() - 1));
                self.take_doc_for(self.cur_tab);
                if let Some(p) = self.tabs[self.cur_tab].parked.take() {
                    self.unpark(p);
                }
                if beside.is_some() {
                    self.active_left = !self.active_left;
                }
            }
            self.reset_other_view();
            self.set_title();
        } else {
            // Parked: it was saved when parked; a failed save is retried once more here.
            let tab = self.tabs.remove(i);
            if i < self.cur_tab {
                self.cur_tab -= 1;
            }
            // Shown in split screen's other pane: that pane shows this document again.
            let g = tab.parked.as_ref().map(|p| p.generation);
            if g.is_some() && self.other.as_ref().is_some_and(|o| o.doc == g) && !tab.parked.as_ref().is_some_and(|p| p.dirty && !p.read_only) {
                self.reset_other_view();
            }
            if let (Some(p), Some(w)) = (tab.parked, &self.worker) {
                if p.dirty && !p.read_only {
                    // Bring it back to save it properly, then close it as the shown tab.
                    self.tabs.insert(i, Tab { parked: Some(p), view_of: None });
                    if i <= self.cur_tab {
                        self.cur_tab += 1;
                    }
                    self.switch_tab(i);
                    self.close_tab(i);
                    return;
                }
                w.send(Req::Close { generation: p.generation });
            }
        }
    }

    /// Split screen's other pane back to a second view of the shown document,
    /// where the shown view is (its document closed, say).
    fn reset_other_view(&mut self) {
        let shown = self.other.as_ref().and_then(|o| o.doc);
        self.forget_requests(shown);
        let id = self.new_view_id();
        let (zoom, offset) = (self.zoom, self.offset);
        if let Some(o) = self.other.as_mut() {
            o.doc = None;
            o.view = View { id, zoom, offset, fit_pending: true, ..Default::default() };
        }
    }

    /// A background tab's document no longer shown in the other pane: renders it
    /// asked for won't come (the worker drops them), so forget them, to be asked
    /// for again when it's shown.
    fn forget_requests(&mut self, doc: Option<u64>) {
        let Some(g) = doc else { return };
        if let Some(p) = self.tabs.iter_mut().filter_map(|t| t.parked.as_mut()).find(|p| p.generation == g) {
            p.view.req_base.clear();
            p.view.req_patch.clear();
            p.req_thumb.clear();
        }
    }

    /// The window title follows the shown tab (set on the next frame, which has the context).
    fn set_title(&mut self) {
        self.title_dirty = true;
        self.tab_scroll = true;
    }

    /// Background tabs whose save failed when parked: tried again every few seconds,
    /// and the failure kept in the status line until it goes through.
    fn save_parked(&mut self, now: f64) {
        if now < self.parked_retry_at {
            return;
        }
        let mut failed = None;
        for p in self.tabs.iter_mut().filter_map(|t| t.parked.as_mut()).filter(|p| p.dirty && !p.read_only) {
            let (Some(pdf), Some(f)) = (&p.path, &p.markups_file) else {
                p.dirty = false;
                continue;
            };
            self.saver.flush();
            match sidecar::save_file(f, pdf, &p.annots, &p.scales, &p.accepted, p.layout.as_ref(), &p.fields, p.synced.as_ref()) {
                Ok(()) => p.dirty = false,
                Err(e) => failed = Some(format!("AUTOSAVE FAILED for {}: {e}", pdf.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())),
            }
        }
        if let Some(msg) = failed {
            self.status = msg;
            self.status_until = f64::INFINITY;
            self.parked_retry_at = now + 5.0;
        }
    }

    /// A tab's label: its file name.
    fn tab_name(&self, i: usize) -> String {
        let path = if i == self.cur_tab || self.same_doc(i, self.cur_tab) {
            self.path.as_ref()
        } else if let Some(p) = self.tabs.get(i).and_then(|t| t.parked.as_ref()) {
            p.path.as_ref()
        } else {
            self.tab_doc(i).and_then(|g| self.parked_doc(g)).and_then(|p| p.path.as_ref())
        };
        path.and_then(|p| p.file_name()).map_or_else(|| "New tab".into(), |f| f.to_string_lossy().into_owned())
    }

    /// Moves tab `from` to index `to` (counted after it's taken out); the shown tab stays shown.
    fn move_tab(&mut self, from: usize, to: usize) {
        let n = self.tabs.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        let cur = self.cur_tab;
        self.cur_tab = if cur == from {
            to
        } else if from < cur && cur <= to {
            cur - 1
        } else if to <= cur && cur < from {
            cur + 1
        } else {
            cur
        };
        self.tab_scroll = true;
    }

    /// The page tab `i` is on, when its document has other tabs too (to tell them apart).
    fn tab_page(&self, i: usize) -> Option<usize> {
        let g = self.tab_doc(i)?;
        if !(0..self.tabs.len()).any(|k| self.same_doc(i, k)) {
            return None;
        }
        if i == self.cur_tab {
            return Some(self.current_page());
        }
        let t = &self.tabs[i];
        let v = t.view_of.as_ref().map(|v| &v.1).or(t.parked.as_ref().map(|p| &p.view))?;
        let page_y = if g == self.generation && self.path.is_some() { &self.page_y } else { &self.parked_doc(g)?.page_y };
        Some(page_in_middle(page_y, v.offset, v.canvas, v.zoom))
    }

    /// The tab strip, shown once two or more documents are open. Tabs drag to reorder.
    fn tab_strip(&mut self, ui: &mut Ui) {
        let mut switch = None;
        let mut close = None;
        let mut reorder = None;
        egui::ScrollArea::horizontal().id_salt("tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                // Each tab's extent (label and ×), and the tab being dragged or just dropped.
                let mut spans = Vec::with_capacity(self.tabs.len());
                let mut dragging = None;
                let mut dropped = None;
                for i in 0..self.tabs.len() {
                    let mut name = self.tab_name(i);
                    let mut short: String = if name.chars().count() > 28 { format!("{}…", name.chars().take(27).collect::<String>()) } else { name.clone() };
                    // Two tabs on one document: told apart by page.
                    if let Some(p) = self.tab_page(i) {
                        short += &format!(" · p {}", p + 1);
                        name += &format!(", page {}", p + 1);
                    }
                    let doc = self.tabs[i].parked.as_deref().or_else(|| if self.same_doc(i, self.cur_tab) { None } else { self.tab_doc(i).and_then(|g| self.parked_doc(g)) });
                    let unsaved = i != self.cur_tab && doc.is_some_and(|p| p.dirty && !p.read_only);
                    if unsaved {
                        short.insert_str(0, "● ");
                    }
                    // The one split screen's other pane shows.
                    let beside = self.other.as_ref().and_then(|o| o.doc).is_some_and(|g| self.tabs[i].parked.as_ref().is_some_and(|p| p.generation == g));
                    if beside {
                        short.insert_str(0, "⬌ ");
                    }
                    let on = i == self.cur_tab;
                    let tip = if unsaved {
                        format!("{name} — not saved yet (retrying)")
                    } else if beside {
                        format!("{name} — in the other pane")
                    } else {
                        name.clone()
                    };
                    let r = ui.add(egui::Button::selectable(on, short).sense(Sense::click_and_drag())).on_hover_text(tip);
                    if on && std::mem::take(&mut self.tab_scroll) {
                        r.scroll_to_me(None);
                    }
                    if r.clicked() {
                        switch = Some(i);
                    }
                    if r.middle_clicked() {
                        close = Some(i);
                    }
                    if r.dragged_by(PointerButton::Primary) {
                        dragging = Some(i);
                    }
                    if r.drag_stopped_by(PointerButton::Primary) {
                        dropped = Some(i);
                    }
                    let x = ui.add(egui::Button::new(egui::RichText::new("×").weak()).frame(false)).on_hover_text("Close (Ctrl+W)");
                    if x.clicked() {
                        close = Some(i);
                    }
                    spans.push(r.rect.union(x.rect));
                    ui.add_space(6.0);
                }
                // Where a dragged tab would land: before the first tab whose middle is right of the pointer.
                let Some(from) = dragging.or(dropped) else { return };
                let Some(p) = ui.input(|i| i.pointer.interact_pos()) else { return };
                // Dragged down onto a pane of the split screen: shown there.
                if p.y > ui.clip_rect().bottom() + 8.0 && self.other.is_some() {
                    if dropped.is_some() {
                        self.tab_to_pane = Some((from, p));
                    } else {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                    return;
                }
                let slot = spans.iter().filter(|s| s.center().x < p.x).count();
                // Counted with the dragged tab taken out.
                let to = if slot > from { slot - 1 } else { slot };
                if dropped.is_some() {
                    reorder = Some((from, to));
                    return;
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                if to != from {
                    let x = match spans.get(slot) {
                        Some(s) => s.left() - 3.0,
                        None => spans[spans.len() - 1].right() + 3.0,
                    };
                    // Kept inside the strip: before the first tab, 3 px left of it would be clipped away.
                    let clip = ui.clip_rect();
                    let x = x.clamp(clip.left() + 1.0, clip.right() - 1.0);
                    let y = spans[from].y_range();
                    ui.painter().vline(x, y, Stroke::new(2.0, ui.visuals().selection.stroke.color));
                }
                // Near either end of a strip too long to show whole: scroll it along.
                let clip = ui.clip_rect();
                let edge = 24.0;
                let step = if p.x < clip.left() + edge {
                    8.0
                } else if p.x > clip.right() - edge {
                    -8.0
                } else {
                    0.0
                };
                if step != 0.0 {
                    ui.scroll_with_delta(vec2(step, 0.0));
                    ui.ctx().request_repaint();
                }
            });
        });
        if let Some(i) = close {
            self.close_tab(i);
        } else if let Some((from, to)) = reorder {
            self.move_tab(from, to);
        } else if let Some(i) = switch {
            self.switch_tab(i);
        }
    }

    fn open(&mut self, path: PathBuf) {
        self.open_with(path, None);
    }

    /// Opens `path`, with its markups lock already held when `lock` is given.
    fn open_with(&mut self, path: PathBuf, lock: Option<std::fs::File>) {
        // A new document still being copied from its template: opened once it's there.
        if lock.is_none() && self.copying.as_ref().is_some_and(|c| dunce::canonicalize(&path).unwrap_or_else(|_| path.clone()) == c.2) {
            return self.toast("That document is still being copied from its template: it opens when it's ready".into());
        }
        if self.worker.is_none() {
            return;
        }
        let path = dunce::canonicalize(&path).unwrap_or(path);
        // Already open: show its tab.
        if self.path.as_ref() == Some(&path) {
            return;
        }
        if let Some(i) = self.tabs.iter().position(|t| t.parked.as_ref().is_some_and(|p| p.path.as_ref() == Some(&path))) {
            self.switch_tab(i);
            return;
        }
        self.tab_scroll = true;
        // Open beside what's shown, in a new tab.
        if self.path.is_some() {
            let mut parked = self.park();
            self.leaving_shown_doc(&mut parked);
            self.tabs[self.cur_tab].parked = Some(parked);
            self.trim_parked_tex();
            self.tabs.insert(self.cur_tab + 1, Tab::default());
            self.cur_tab += 1;
        }
        self.commit_edit();
        self.save_sidecar();
        if self.dirty && !self.read_only {
            self.toast("Autosave failed; not switching documents so markups aren't lost".into());
            return;
        }
        // Unique across tabs: the worker keeps each tab's document under its generation.
        self.last_generation += 1;
        self.generation = self.last_generation;
        self.pages.clear();
        self.base.clear();
        self.patch.clear();
        self.req_base.clear();
        self.req_patch.clear();
        self.thumbs.clear();
        self.req_thumb.clear();
        self.thumbs_wanted.clear();
        self.overview = false;
        self.page_sel.clear();
        self.page_drag = None;
        self.sidebar_synced = None;
        self.failed.clear();
        self.undo.clear();
        self.redo.clear();
        self.selected.clear();
        self.info_pop = None;
        self.editing = None;
        self.drag = Drag::None;
        self.placing = None;
        self.queued_pictures.clear();
        self.picture_epoch += 1;
        self.annots = Vec::new();
        self.scales = Vec::new();
        self.layout = None;
        self.fields = Default::default();
        self.form = Vec::new();
        self.field_edit = None;
        self.accepted = Vec::new();
        self.building = None;
        self.find.hits.clear();
        self.find.cur = None;
        self.find.pending = 0;
        self.scale_win = ScaleWin { open: self.scale_win.open, ..Default::default() };
        self.next_id = 1;
        self.lock = None;
        self.read_only = false;
        let mut why = None;
        match lock.map_or_else(|| sidecar::lock(&path), |l| Ok(Some(l))) {
            Ok(Some(l)) => self.lock = Some(l),
            Ok(None) => why = Some("open in another Greenline window".to_string()),
            Err(e) => why = Some(format!("could not lock markups file ({e})")),
        }
        // No markups of its own yet: an editable export brings back those it
        // carries. With markups of its own taken from it before, what was changed
        // in it since (in Revu, say) comes in (`carry::merge`).
        let restore;
        let mut merge = false;
        self.synced = None;
        match sidecar::load(&path) {
            Ok(Some(s)) => {
                self.next_id = first_free_id(&s.annots, &s.accepted);
                self.annots = s.annots;
                adopt(&mut self.annots);
                self.scales = s.scales;
                self.accepted = s.accepted;
                self.layout = s.pages;
                self.fields = s.fields;
                self.synced = s.synced;
                // New ids past those it took in before, deleted here since or not.
                if let Some(sy) = &self.synced {
                    self.next_id = self.next_id.max(sy.annots.iter().map(|a| a.annot.id).max().unwrap_or(0) + 1);
                }
                // (Not once its pages are arranged: the file's pages are counted as they are.)
                restore = self.synced.is_some() && self.layout.is_none();
                merge = restore;
            }
            Ok(None) => restore = true,
            // Never autosave over a markups file we couldn't read (but an editable
            // export's own markups are shown, read-only, as its stamps aren't drawn).
            Err(e) => {
                why = Some(format!("saved markups unreadable ({e})"));
                restore = true;
            }
        }
        self.read_only = why.is_some();
        self.read_only_why = why.unwrap_or_default();
        if restore {
            self.syncing.insert(self.generation, merge);
        }
        // Its pages arranged as its markups were saved for.
        let w = self.worker.as_ref().unwrap();
        w.send(Req::Open { generation: self.generation, path: path.clone(), layout: self.layout.clone(), fields: self.fields.clone(), restore });
        self.props = Proposals::default();
        self.props_path = Some(proposals::file_for(&path));
        self.markups_file = Some(sidecar::file_for(&path));
        self.props_mtime = None;
        self.props_checked = f64::NEG_INFINITY;
        self.props_hover = None;
        self.path = Some(path);
        self.status = "Opening…".into();
    }

    fn on_opened(&mut self, ctx: &egui::Context, pages: Vec<Vec2>, source: usize, carried: Option<carry::Carried>) {
        let sync = self.syncing.remove(&self.generation);
        // Pages a reissued set has gained since it was arranged were added at the end.
        if let Some(l) = &mut self.layout {
            if l.fit(source) && !self.read_only {
                self.dirty = true;
            }
        }
        // An editable export's markups, back as markups and saved as this file's own
        // (shown, not saved, when another window has it: their stamps aren't drawn).
        let mut merged = None;
        if let Some(c) = carried {
            let (dirty, note) = sync_carried(c, sync, &mut self.annots, &mut self.scales, &mut self.next_id, &self.accepted, &mut self.synced, self.prefs.units);
            self.dirty |= dirty && !self.read_only;
            merged = note;
        }
        (self.page_y, self.doc_w, self.doc_h) = layout(&pages);
        self.pages = pages;
        self.fit_pending = true;
        if self.find.open {
            self.start_search();
        }
        let name = self.file_name();
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{name} — Greenline")));
        let n = self.annots.len();
        if self.read_only {
            self.toast(format!("{name}: {} pages", self.pages.len()));
            return;
        }
        let said = if n > 0 { format!("{name}: {} pages, restored {n} markup{}", self.pages.len(), if n == 1 { "" } else { "s" }) } else { format!("{name}: {} pages", self.pages.len()) };
        let said = match merged {
            Some(note) => format!("{name}: {note}"),
            None => said,
        };
        let fields = self.form.iter().filter(|f| !f.read_only).map(|f| &f.name).collect::<HashSet<_>>().len();
        if fields > 0 {
            // Clicks fill it in (a drawing tool would put a markup there).
            self.set_tool(Tool::Select);
        }
        self.toast(if fields > 0 { format!("{said} · a form: click a field to fill it in") } else { said });
    }

    fn file_name(&self) -> String {
        self.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn export(&mut self, mode: ExportMode, ask: bool) {
        self.commit_edit();
        let Some(src) = &self.path else { return };
        if ask {
            self.ask = Some(Pick::Export(mode, src.clone()));
        } else {
            self.export_to(mode, default_export(src, mode));
        }
    }

    /// Whether `out` may be written: not the original PDF, nor one open in another tab (says why not).
    fn may_write(&mut self, out: &std::path::Path) -> bool {
        let Some(src) = &self.path else { return false };
        // Compare real paths so a symlinked folder can't alias the original.
        let real_out = out.parent().and_then(|d| dunce::canonicalize(d).ok()).zip(out.file_name()).map(|(d, f)| d.join(f)).unwrap_or_else(|| out.to_path_buf());
        if real_out == *src || dunce::canonicalize(out).is_ok_and(|o| o == *src) {
            self.toast("Refusing to overwrite the original PDF".into());
            return false;
        }
        let open_elsewhere = self.tabs.iter().filter_map(|t| t.parked.as_ref()).filter_map(|p| p.path.as_ref()).any(|p| *p == real_out || dunce::canonicalize(out).is_ok_and(|o| o == *p));
        if open_elsewhere {
            self.toast("That PDF is open in another tab: write it under another name".into());
            return false;
        }
        true
    }

    /// Asks where to save the pages (as shown) as a PDF of their own.
    fn extract(&mut self, pages: &[usize]) {
        self.commit_edit();
        let Some(src) = self.path.clone() else { return };
        let mut pages: Vec<usize> = pages.iter().copied().filter(|&p| p < self.pages.len()).collect();
        pages.sort_unstable();
        pages.dedup();
        if !pages.is_empty() {
            let now = self.layout_now();
            let refs = pages.iter().filter_map(|&p| now.pages.get(p).cloned()).collect();
            self.ask = Some(Pick::Extract(src, pages, refs));
        }
    }

    /// Writes the pages (as shown: in this order, turned as they are, filled
    /// in) to `out` on their own, as an editable export of them: their
    /// markups and scales come along, as annotations Revu can edit and that
    /// Greenline takes back in. The original is untouched.
    fn extract_to(&mut self, pages: &[usize], out: PathBuf) {
        if !self.may_write(&out) {
            return;
        }
        self.stamp_markups();
        let (Some(w), Some(src)) = (&self.worker, &self.path) else { return };
        let (layout, annots, scales) = extracted(&self.layout_now(), &self.annots, &self.scales, pages);
        if layout.pages.is_empty() {
            return;
        }
        let annots: Vec<Annot> = annots.into_iter().filter(|a| a.text_size().is_none() || !text_of(a).trim().is_empty()).collect();
        let author = self.author();
        let lines = crate::annot::burned_with_erasure(&annots).len();
        self.export_note = (lines > 0).then(|| format!("{} fixed in the page (moving one in another program would leave the drawing hidden where it was)", if lines == 1 { "The break line is".to_string() } else { format!("{lines} break lines are") }));
        w.send(Req::Export { src: src.clone(), layout: Some(layout), fields: self.fields.clone(), out, annots, mode: ExportMode::Editable, author, scales });
        self.status = "Extracting pages…".into();
        self.status_until = f64::INFINITY;
    }

    /// Writes `<name>_smaller.pdf` beside the original: its big scans and photos
    /// brought down and recompressed, its pages in the order shown (markups
    /// aren't part of it; export them as usual).
    fn smaller_copy(&mut self) {
        let Some(src) = self.path.clone() else { return };
        let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
        let out = src.with_file_name(format!("{stem}_smaller.pdf"));
        if !self.may_write(&out) {
            return;
        }
        // A big scanned set takes a while: in a process of its own if we can.
        let dpi = crate::render::SHRINK_DPI;
        // The command line reads the page order from the markups file: saved first, or the worker does it.
        if self.markups_saved() && self.run_cli(CliJob::Shrink, vec!["shrink".into(), src.clone().into(), "--out".into(), out.clone().into(), "--dpi".into(), dpi.to_string().into()]) {
            self.status = "Making a smaller copy… (carry on meanwhile)".into();
            self.status_until = f64::INFINITY;
        } else if let Some(w) = &self.worker {
            w.send(Req::Shrink { src, layout: self.layout.clone(), fields: self.fields.clone(), out, dpi });
            self.status = "Making a smaller copy…".into();
            self.status_until = f64::INFINITY;
        }
    }

    /// Saves the markups now (even if they look saved: a background save may
    /// have failed unreported), and says whether their file is up to date.
    fn markups_saved(&mut self) -> bool {
        if self.read_only || self.markups_file.is_none() {
            return false;
        }
        self.dirty = true;
        self.save_sidecar();
        !self.dirty
    }

    /// Runs greenline-cli (beside this program) with `args` on a thread of its
    /// own, its answer coming back through `cli_done`. False if it isn't there.
    fn run_cli(&mut self, job: CliJob, args: Vec<std::ffi::OsString>) -> bool {
        let Some(cli) = cli_path() else { return false };
        let (tx, ctx) = (self.cli_done.0.clone(), self.repaint.clone());
        std::thread::spawn(move || {
            let mut cmd = std::process::Command::new(cli);
            cmd.args(args).stdin(std::process::Stdio::null());
            #[cfg(windows)]
            {
                // A console program: no window flashing up.
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            let result = match cmd.output() {
                Ok(o) if o.status.success() => serde_json::from_slice::<serde_json::Value>(&o.stdout).map_err(|e| e.to_string()),
                Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().trim_start_matches("error: ").to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send((job, result));
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
        true
    }

    /// Answers from greenline-cli jobs.
    fn poll_cli(&mut self) {
        while let Ok((job, result)) = self.cli_done.1.try_recv() {
            match (job, result) {
                (CliJob::Export, Ok(v)) => {
                    let file = PathBuf::from(v["file"].as_str().unwrap_or_default());
                    let pictures = v["pages_as_pictures"].as_array().map(|a| a.iter().filter_map(|p| p.as_u64()?.checked_sub(1)).map(|p| p as usize).collect()).unwrap_or_default();
                    self.exported(Ok((file, crate::render::Exported { missing: v["characters_without_font"].as_u64().unwrap_or(0) as usize, pictures })));
                }
                (CliJob::Export, Err(e)) => self.exported(Err(e)),
                (CliJob::Shrink, Ok(v)) => {
                    let n = |k: &str| v[k].as_u64().unwrap_or(0);
                    let check_pages = v["check_pages"].as_array().map(|a| a.iter().filter_map(|p| p.as_u64().map(|p| p as usize)).collect()).unwrap_or_default();
                    let r = crate::render::Shrunk { before: n("bytes_before"), after: n("bytes_after"), recompressed: n("images_recompressed") as usize, kept: n("images_kept") as usize, check_pages };
                    self.shrunk(Ok((PathBuf::from(v["file"].as_str().unwrap_or_default()), r)));
                }
                (CliJob::Shrink, Err(e)) => self.shrunk(Err(e)),
            }
        }
    }

    /// Shows how an export went in the corner, and clears "Exporting…" from the status line.
    fn notify(&mut self, title: &str, body: String, file: Option<PathBuf>, ok: bool) {
        let until = if ok { f64::NAN } else { f64::INFINITY };
        self.notice = Some(Notice { title: title.into(), body, file, ok, until });
        self.status_until = 0.0;
    }

    fn exported(&mut self, r: Result<(PathBuf, crate::render::Exported), String>) {
        match r {
            Ok((p, crate::render::Exported { missing, pictures })) => {
                let mut body = file_and_folder(&p);
                if missing > 0 {
                    body += &format!("\n{missing} character(s) had no font and became '?'");
                }
                if !pictures.is_empty() {
                    let list = pictures.iter().map(|p| (p + 1).to_string()).collect::<Vec<_>>().join(", ");
                    let (s, are) = if pictures.len() == 1 { ("", "is a picture") } else { ("s", "are pictures") };
                    body += &format!("\nPage{s} {list} {are} now (its text can't be selected): the only way to take what's erased there out for good");
                }
                if let Some(note) = self.export_note.take() {
                    body += &format!("\n{note}");
                }
                self.notify("Export complete", body, Some(p), true);
            }
            Err(e) => self.notify("Export failed", e, None, false),
        }
    }

    fn shrunk(&mut self, r: Result<(PathBuf, crate::render::Shrunk), String>) {
        let (p, r) = match r {
            Ok(x) => x,
            Err(e) => return self.notify("Smaller copy failed", e, None, false),
        };
        let mb = |b: u64| b as f64 / 1_048_576.0;
        let check = if r.check_pages.is_empty() {
            String::new()
        } else {
            format!("; check page{} {}", if r.check_pages.len() == 1 { "" } else { "s" }, r.check_pages.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", "))
        };
        let body = if r.recompressed == 0 {
            format!("{}\nNothing to make smaller: no big scans or photos", file_and_folder(&p))
        } else {
            format!("{}\n{:.1} MB → {:.1} MB ({} images){check}", file_and_folder(&p), mb(r.before), mb(r.after), r.recompressed)
        };
        self.notify("Smaller copy made", body, Some(p), true);
    }

    fn export_to(&mut self, mode: ExportMode, out: PathBuf) {
        if !self.may_write(&out) {
            return;
        }
        let Some(src) = self.path.clone() else { return };
        // Break lines go into the sheet with what they hide (`annot::burned_with_erasure`): say so.
        let lines = crate::annot::burned_with_erasure(&self.annots).len();
        self.export_note = (mode == ExportMode::Editable && lines > 0)
            .then(|| format!("{} fixed in the page (moving one in another program would leave the drawing hidden where it was)", if lines == 1 { "The break line is".to_string() } else { format!("{lines} break lines are") }));
        let author = self.author();
        // In a process of its own, so the sheets keep rendering meanwhile; it reads the
        // markups from their file, so they're saved first.
        if self.markups_saved() {
            let units = if self.prefs.units == Units::Metric { "metric" } else { "imperial" };
            let mut args: Vec<std::ffi::OsString> = vec!["export".into(), src.into(), "--out".into(), out.clone().into(), "--author".into(), author.clone().into(), "--units".into(), units.into()];
            if mode == ExportMode::Editable {
                args.push("--editable".into());
            }
            if self.run_cli(CliJob::Export, args) {
                self.status = "Exporting… (carry on meanwhile)".into();
                self.status_until = f64::INFINITY;
                return;
            }
        }
        let (Some(w), Some(src)) = (&self.worker, &self.path) else { return };
        let annots: Vec<Annot> = self.annots.iter().filter(|a| a.text_size().is_none() || !text_of(a).trim().is_empty()).cloned().collect();
        w.send(Req::Export { src: src.clone(), layout: self.layout.clone(), fields: self.fields.clone(), out, annots, mode, author, scales: self.scales.clone() });
        self.status = "Exporting…".into();
        self.status_until = f64::INFINITY;
    }

    /// Opens the dialog asked for this frame, unless one is already up.
    fn show_dialog(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(pick) = self.ask.take() else { return };
        if self.dialog.is_some() {
            return;
        }
        let d = rfd::FileDialog::new().set_parent(frame);
        let d = match &pick {
            Pick::Open => d.add_filter("PDF", &["pdf"]),
            Pick::Export(mode, src) => {
                let name = default_export(src, *mode).file_name().unwrap().to_string_lossy().into_owned();
                let d = d.add_filter("PDF", &["pdf"]).set_file_name(name);
                match src.parent() {
                    Some(dir) => d.set_directory(dir),
                    None => d,
                }
            }
            Pick::Images(_) => d.add_filter("PNG or JPEG image", &["png", "jpg", "jpeg"]),
            Pick::Patterns => d.add_filter("Bluebeam line types and hatches", &["blx", "bhx"]),
            Pick::Picture => d.add_filter("PNG or JPEG image", &["png", "jpg", "jpeg"]),
            Pick::NewDoc(..) | Pick::NewFrom(_) => {
                let d = d.add_filter("PDF", &["pdf"]).set_file_name("Untitled.pdf");
                match self.path.as_ref().and_then(|p| p.parent()) {
                    Some(dir) => d.set_directory(dir),
                    None => d,
                }
            }
            Pick::TeamDir => d,
            Pick::ShareTools => d.add_filter("Greenline tool set", &["json"]).set_file_name("Tools.json"),
            Pick::SharePanel => d.add_filter("Greenline tool panel", &["json"]).set_file_name(crate::team::PANEL),
            Pick::InsertPages(_) | Pick::AddTemplate => d.add_filter("PDF", &["pdf"]),
            Pick::Extract(src, pages, _) => {
                let d = d.add_filter("PDF", &["pdf"]).set_file_name(extract_name(src, pages).file_name().unwrap().to_string_lossy());
                match src.parent() {
                    Some(dir) => d.set_directory(dir),
                    None => d,
                }
            }
        };
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let paths = match pick {
                Pick::Open => d.pick_file().into_iter().collect(),
                Pick::Export(..) | Pick::Extract(..) => d.save_file().into_iter().collect(),
                Pick::Images(_) | Pick::Patterns => d.pick_files().unwrap_or_default(),
                Pick::Picture => d.pick_file().into_iter().collect(),
                Pick::NewDoc(..) | Pick::NewFrom(_) => d.save_file().into_iter().collect(),
                Pick::TeamDir => d.pick_folder().into_iter().collect(),
                Pick::ShareTools | Pick::SharePanel => d.save_file().into_iter().collect(),
                Pick::InsertPages(_) => d.pick_file().into_iter().collect(),
                Pick::AddTemplate => d.pick_files().unwrap_or_default(),
            };
            tx.send((pick, paths)).ok();
            ctx.request_repaint();
        });
        self.dialog = Some(rx);
    }

    fn poll_dialog(&mut self) {
        let Some(rx) = &self.dialog else { return };
        let (pick, paths) = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => (Pick::Open, Vec::new()),
        };
        self.dialog = None;
        self.picked(pick, paths);
    }

    /// Does what a file dialog was opened for, with what was chosen in it (nothing if it was cancelled).
    fn picked(&mut self, pick: Pick, paths: Vec<PathBuf>) {
        match pick {
            Pick::Open => {
                if let Some(p) = paths.into_iter().next() {
                    self.open(p);
                }
            }
            // Only if the same PDF is still open.
            Pick::Export(mode, src) => {
                if let Some(out) = paths.into_iter().next().filter(|_| self.path.as_ref() == Some(&src)) {
                    self.export_to(mode, out);
                }
            }
            Pick::Extract(src, _, refs) => {
                if let Some(out) = paths.into_iter().next().filter(|_| self.path.as_ref() == Some(&src)) {
                    // Where those pages are now (moved, or some deleted, while the dialog was up).
                    let now = self.layout_now();
                    let found: Option<Vec<usize>> = refs.iter().map(|r| now.pages.iter().position(|p| p.id == r.id && p.src == r.src)).collect();
                    match found {
                        Some(mut pages) => {
                            pages.sort_unstable();
                            pages.dedup();
                            self.extract_to(&pages, out);
                        }
                        None => self.toast("The pages changed while choosing where to save: extract them again".into()),
                    }
                }
            }
            Pick::Images(kind) => {
                if !paths.is_empty() {
                    self.import_images(kind, paths);
                }
            }
            Pick::Patterns => {
                if !paths.is_empty() {
                    match patterns::import(&paths) {
                        Ok(n) => {
                            self.reload_patterns();
                            self.toast(format!("Imported {n} line types and hatches into your library"));
                        }
                        Err(e) => self.toast(format!("Import failed: {e}")),
                    }
                }
            }
            Pick::NewDoc(..) | Pick::NewFrom(_) => {
                // (One asked about before gives way to this one.)
                self.leftover = None;
                let Some((path, real)) = paths.into_iter().next().and_then(|c| self.new_target(c)) else { return };
                match sidecar::leftover(&real) {
                    Some((what, when)) => {
                        let when = when.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
                        self.leftover = Some(Leftover { pick, path, what, when });
                    }
                    None => self.create_new(pick, path, real),
                }
            }
            Pick::SharePanel => {
                if let Some(path) = paths.into_iter().next() {
                    // Named .json, or the team folder won't read it; a name the dialog didn't ask about isn't written over.
                    let json = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
                    let path = if json {
                        path
                    } else {
                        let mut name = path.into_os_string();
                        name.push(".json");
                        PathBuf::from(name)
                    };
                    if !json && path.exists() {
                        self.toast(format!("{} is there already: choose another name", path.display()));
                        return;
                    }
                    let (buttons, lines) = self.panel_bar();
                    let panel = crate::quickbar::Panel { buttons, lines };
                    let written = serde_json::to_vec_pretty(&panel).map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string()));
                    match written {
                        Ok(()) => {
                            self.toast(format!("Saved the tool panel as {}: put it in the team folder as {} for everyone", path.display(), crate::team::PANEL));
                            self.reload_team();
                        }
                        Err(e) => self.toast(format!("Couldn't save the tool panel: {e}")),
                    }
                }
            }
            Pick::ShareTools => {
                if let Some(path) = paths.into_iter().next() {
                    // Named .json, or the team folder won't read it; a name the dialog didn't ask about isn't written over.
                    let json = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
                    let path = if json {
                        path
                    } else {
                        let mut name = path.into_os_string();
                        name.push(".json");
                        PathBuf::from(name)
                    };
                    if !json && path.exists() {
                        self.toast(format!("{} is there already: choose another name", path.display()));
                        return;
                    }
                    match crate::chest::write_set(&path, &self.chest.tools) {
                        Ok((missing, too_big)) => {
                            let n = self.chest.tools.len();
                            let mut lost = if missing > 0 { format!(" ({missing} picture(s) they use couldn't be read and were left out)") } else { String::new() };
                            if let Some(why) = too_big {
                                lost.push_str(&format!(". The team folder won't take all of it: {why}"));
                            }
                            self.toast(format!("Saved {n} tool{} to {}{lost}. Put it in the team folder's Tools folder to share it", if n == 1 { "" } else { "s" }, path.display()));
                        }
                        Err(e) => self.toast(format!("Could not save the tools: {e}")),
                    }
                }
            }
            Pick::TeamDir => {
                if let Some(dir) = paths.into_iter().next() {
                    self.prefs.team_dir = Some(dir);
                    self.prefs_dirty = true;
                    self.reload_team();
                }
            }
            Pick::AddTemplate => {
                let own = crate::templates::own_dir();
                let (mut n, mut renamed, mut failed) = (0, Vec::new(), Vec::new());
                for p in paths {
                    match crate::templates::add(&p, &own) {
                        Ok(to) => {
                            n += 1;
                            if to.file_name() != p.file_name() {
                                renamed.push(to.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
                            }
                        }
                        Err(e) => failed.push(format!("{} ({e})", p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())),
                    }
                }
                let mut said = format!("Added {n} template{} (kept in {})", if n == 1 { "" } else { "s" }, own.display());
                if !renamed.is_empty() {
                    said += &format!(" · another of the same name was there, so it's “{}”", renamed.join("”, “"));
                }
                if !failed.is_empty() {
                    said += &format!(" · couldn't add {}", failed.join(", "));
                }
                self.toast(said);
                if let Some(nd) = &mut self.new_doc {
                    nd.scanned = None;
                }
            }
            Pick::Picture => {
                if let Some(p) = paths.into_iter().next() {
                    self.place_picture(&p, None);
                }
            }
            Pick::InsertPages(anchor) => {
                // One at a time: a second couldn't be told from the first when read.
                if let (Some(file), Some(doc), Some(w), None) = (paths.into_iter().next(), self.path.clone(), &self.worker, &self.inserting) {
                    w.send(Req::Probe { path: file.clone() });
                    self.inserting = Some((doc, anchor, file));
                    self.status = "Reading the PDF…".into();
                    self.status_until = f64::INFINITY;
                }
            }
        }
    }

    /// The file a new document is saved as, from the name chosen: with `.pdf`,
    /// and never an open PDF or a file already there. (Markups saved for a PDF
    /// that's gone from there are asked about next: `leftover_window`.)
    fn new_target(&mut self, chosen: PathBuf) -> Option<(PathBuf, PathBuf)> {
        // A tab closed just now may still be saving its markups there.
        self.saver.flush();
        // The dialog may leave off the extension; a name it didn't confirm mustn't replace a file.
        let has_ext = chosen.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        let path = if has_ext { chosen } else { chosen.with_extension("pdf") };
        let real = path.parent().and_then(|d| dunce::canonicalize(d).ok()).zip(path.file_name()).map(|(d, f)| d.join(f)).unwrap_or_else(|| path.clone());
        if self.path.as_ref().is_some_and(|p| *p == real || dunce::canonicalize(&path).is_ok_and(|o| o == *p)) {
            self.toast("Refusing to overwrite the open PDF: choose another name".into());
            None
        } else if self.tabs.iter().any(|t| t.parked.as_ref().is_some_and(|p| p.path.as_ref() == Some(&real))) {
            // (Its file may be gone from the folder; its tab still saves markups for it.)
            self.toast(format!("{} is open in another tab: close it first, or choose another name", name_in_folder(&path)));
            None
        } else if path.symlink_metadata().is_ok() {
            // New makes a new file: never one over a document.
            self.toast(format!("There's already a {}, and New never replaces a file: choose another name", name_in_folder(&path)));
            None
        } else {
            Some((path, real))
        }
    }

    /// Makes the new document asked for by `pick` at `path`, its name settled.
    fn create_new(&mut self, pick: Pick, path: PathBuf, real: PathBuf) {
        match pick {
            Pick::NewDoc(size, pages) => self.create_blank(path, real, size, pages),
            Pick::NewFrom(template) => self.create_from(path, real, &template),
            _ => {}
        }
    }

    /// The name chosen for a new document had a PDF before, gone since, whose
    /// markups are still saved: start without them (set aside, never deleted:
    /// `sidecar::Claim`), or choose another name.
    fn leftover_window(&mut self, ctx: &egui::Context) {
        let Some(l) = &self.leftover else { return };
        let saved = l.when.and_then(|t| {
            use chrono::TimeZone;
            chrono::Local.timestamp_opt(t, 0).single().map(|d| format!(", last saved {}", d.format(&self.prefs.date_format)))
        });
        let (mut open, mut fresh, mut other, mut cancel) = (true, false, false, false);
        egui::Window::new("Markups from an earlier file").open(&mut open).resizable(false).collapsible(false).anchor(Align2::CENTER_TOP, vec2(0.0, 80.0)).show(ctx, |ui| {
            ui.set_max_width(440.0);
            ui.label(format!("You worked on a {} before. The PDF isn't there now, but Greenline still has what was saved with it: {}{}.", name_in_folder(&l.path), l.what, saved.unwrap_or_default()));
            ui.add_space(4.0);
            ui.weak("Start fresh moves that aside in Greenline's data folder without deleting it. If the old PDF may come back, choose another name, so its markups are still there for it.").on_hover_text(sidecar::dir().display().to_string());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                fresh = ui.button("Start fresh").on_hover_text("Enter").clicked();
                other = ui.button("Choose another name…").on_hover_text("Leaves the earlier file's markups as they are").clicked();
                cancel = ui.button("Cancel").on_hover_text("Esc").clicked();
            });
        });
        if fresh {
            self.start_fresh();
        } else if other {
            self.ask = self.leftover.take().map(|l| l.pick);
        } else if !open || cancel {
            self.leftover = None;
        }
    }

    fn start_fresh(&mut self) {
        let Some(l) = self.leftover.take() else { return };
        // (Looked at again: the PDF may be back, or open in a tab, since it was asked.)
        if let Some((path, real)) = self.new_target(l.path) {
            self.create_new(l.pick, path, real);
        }
    }

    /// A new document that's a copy of `template` (the template itself never changes), opened.
    fn create_from(&mut self, path: PathBuf, real: PathBuf, template: &std::path::Path) {
        // One on its way is let go (its lock too, so the same name can be asked for again).
        self.drop_making();
        let claim = match sidecar::Claim::take(&real) {
            Ok(Some(c)) => c,
            Ok(None) => return self.toast("That path is open in another Greenline window: choose another name".into()),
            Err(e) => return self.toast(format!("Could not ready that path's markups: {e}")),
        };
        // Copied on a thread, the window kept going; opened once it's there
        // (`poll_copying`). One asked for since takes its place (a copy stuck on a
        // drive that's gone needn't hold up the next).
        let (tx, rx) = std::sync::mpsc::channel();
        let dropped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (from, to, gone) = (template.to_path_buf(), path.clone(), dropped.clone());
        let started = std::thread::Builder::new().name("template".into()).spawn(move || {
            let _ = tx.send(copy_new(&from, &to, &gone));
        });
        match started {
            Ok(_) => {
                self.copying = Some((rx, path, real, claim, dropped));
                self.toast("Copying the template…".into());
                // Said until it's done.
                self.status_until = f64::INFINITY;
            }
            Err(e) => self.toast(format!("Could not create the document: {e}")),
        }
    }

    /// Lets go of a template copy still on its way. What its name had saved goes
    /// back (`sidecar::Claim`), unless the document is there already, which mustn't get it.
    fn drop_making(&mut self) {
        let Some((rx, path, _, claim, dropped)) = self.copying.take() else { return };
        dropped.store(true, std::sync::atomic::Ordering::Relaxed);
        // (Said to be done, or there and not said yet.)
        let made = match rx.try_recv() {
            Ok(r) => r.is_ok(),
            Err(_) => path.exists(),
        };
        if made {
            claim.made();
        }
    }

    /// Closing: a new document made but not yet opened keeps its clean start.
    fn settle_new(&mut self) {
        self.drop_making();
        if let Some((real, claim)) = self.creating.take() {
            if real.exists() {
                claim.made();
            }
        }
    }

    /// The template copied for a new document: opened, or what went wrong said.
    fn poll_copying(&mut self, ctx: &egui::Context) {
        let Some((rx, ..)) = &self.copying else { return };
        let done = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(std::io::Error::other("the copy stopped")),
        };
        let (_, path, _, claim, _) = self.copying.take().unwrap();
        match done {
            Ok(()) => {
                self.status_until = 0.0;
                self.open_with(path, claim.made());
            }
            Err(e) => self.toast(format!("Could not create the document: {e}")),
        }
    }

    /// Writes a new blank PDF at `path` (`real`: its canonical form; nothing is
    /// there yet). The path's markups are claimed first, their lock held until it opens.
    fn create_blank(&mut self, path: PathBuf, real: PathBuf, size: Vec2, pages: usize) {
        if self.creating.is_some() || self.worker.is_none() {
            return;
        }
        let claim = match sidecar::Claim::take(&real) {
            Ok(Some(c)) => c,
            Ok(None) => return self.toast("That path is open in another Greenline window: choose another name".into()),
            Err(e) => return self.toast(format!("Could not ready that path's markups: {e}")),
        };
        self.creating = Some((real, claim));
        if let Some(w) = &self.worker {
            w.send(Req::Create { path, size, pages });
        }
    }

    /// Stores a photo or sketch and places it: at `at` (screen) when dropped on
    /// a sheet, otherwise with the next click (or drag to size).
    /// The image is decoded and stored off the UI thread (a big photo takes a moment).
    fn place_picture(&mut self, src: &std::path::Path, at: Option<Pos2>) {
        // Where it was dropped, fixed now: the view may move before it's ready.
        // Only on the pane's own sheets: a page reaching past it (zoomed in, split) isn't hit.
        let target = at.filter(|s| !self.overview && self.canvas.contains(*s)).and_then(|s| self.page_at(s).map(|pg| (pg, self.screen_to_page(pg, s))));
        // Placing starts in Select now; changing tool or Esc before it's ready cancels it.
        if self.tool != Tool::Select {
            self.set_tool(Tool::Select);
        }
        let (tx, src) = (self.pictures.0.clone(), src.to_path_buf());
        let epoch = self.picture_epoch;
        self.pictures_in_flight += 1;
        std::thread::spawn(move || {
            tx.send((stamps::store_picture(&src).map_err(|e| e.to_string()), target, epoch, false)).ok();
        });
        self.toast("Adding the image…".into());
    }

    /// An image stored by `place_picture`: placed where it was dropped, or
    /// ready to place with the next click.
    fn picture_ready(&mut self, stored: Result<(String, String, Vec2), String>, target: Option<(usize, Pos2)>, epoch: u64, exact: bool) {
        // Cancelled since (Esc, another tool, another document): let it go.
        if epoch != self.picture_epoch || self.pages.is_empty() {
            return;
        }
        let (image, name, px) = match stored {
            Ok(r) => r,
            Err(e) => return self.toast(format!("Could not add the image: {e}")),
        };
        let aspect = px.x / px.y.max(1.0);
        // As if at 150 dpi, but within 60% of the page either way (a snapshot: its own size, its scale).
        let page = target.map_or(self.current_page(), |t| t.0).min(self.pages.len() - 1);
        let ps = self.pages[page];
        let width = if exact { (px.x / 150.0 * 72.0).max(1.0) } else { (px.x / 150.0 * 72.0).max(24.0).min(ps.x * 0.6).min(ps.y * 0.6 * aspect) };
        let place = Place::Image { image, name, aspect, width };
        // Several without a spot (dropped on the overview): placed one after another.
        if target.is_none() && self.placing.is_some() {
            self.queued_pictures.push_back(place);
            return;
        }
        self.start_placing(place);
        if let Some((page, p)) = target {
            // Centered on the drop, kept on the sheet.
            let half = vec2(width, width / aspect) / 2.0;
            let p = pos2(p.x.clamp(half.x, (ps.x - half.x).max(half.x)), p.y.clamp(half.y, (ps.y - half.y).max(half.y)));
            self.place(page, p, p);
        }
    }

    /// Rereads the pattern library (built-ins, own, shared folder).
    /// Rereads the pattern library on a thread of its own (the shared folder may
    /// be on a slow network drive); the pickers show it when it's in.
    fn reload_patterns(&mut self) {
        let (tx, rx) = mpsc::channel();
        let (team, older) = (self.prefs.team_dir.clone(), self.prefs.pattern_dir.clone());
        let ctx = self.repaint.clone();
        std::thread::spawn(move || {
            let dirs = crate::team::pattern_dirs(team.as_deref(), older.as_deref());
            let _ = tx.send(patterns::Library::load(&dirs));
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
        self.patterns_rx = Some(rx);
    }

    /// Reads the team folder again (`team`): its patterns, stamps and words, on
    /// threads of their own (it may be on a slow network drive).
    fn reload_team(&mut self) {
        self.reload_patterns();
        let (tx, rx) = mpsc::channel();
        let dir = self.prefs.team_dir.clone();
        let ctx = self.repaint.clone();
        std::thread::spawn(move || {
            let words = crate::team::words(dir.as_deref());
            let (stamps, problems) = stamps::team_entries(&crate::team::stamp_files(dir.as_deref()));
            let summary = dir.as_deref().map(crate::team::summary).unwrap_or_default();
            let templates = dir.as_deref().and_then(|d| crate::team::child(d, crate::team::TEMPLATES));
            let staff = crate::team::staff(dir.as_deref());
            let (tools, tool_problems) = crate::chest::team_sets(&crate::team::tool_files(dir.as_deref()));
            let panel = crate::team::panel(dir.as_deref());
            let mut problems = problems;
            problems.extend(tool_problems);
            let _ = tx.send(TeamLoad { stamps, problems, words, summary, templates, staff, tools, panel });
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
        self.team_rx = Some(rx);
    }

    /// The team folder read by `reload_team`, once it's in.
    fn poll_team(&mut self) {
        let Some(t) = self.team_rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.team_rx = None;
        self.team_stamps = t.stamps;
        // Placed at the width last drawn or resized to, as one's own are.
        for e in &mut self.team_stamps {
            if let Some(&w) = self.library.team_widths.get(&e.image) {
                e.width = w;
            }
        }
        crate::spell::set_team_words(t.words);
        self.team_summary = t.summary;
        self.team_templates = t.templates;
        self.staff = t.staff;
        self.team_tools = t.tools;
        let mut problems = t.problems;
        self.team_panel = match t.panel {
            Some(Ok(p)) => Some(p),
            Some(Err(e)) => {
                problems.push(e);
                None
            }
            None => None,
        };
        // Followed: the copy kept for when the team folder can't be read is its latest.
        if self.prefs.toolbar_team && self.team_panel.is_some() {
            self.use_team_panel();
        }
        if let Some(p) = problems.first() {
            let more = problems.len() - 1;
            self.toast(format!("Couldn't read from the team folder: {p}{}", if more > 0 { format!(" (and {more} more)") } else { String::new() }));
        }
    }

    /// A pattern library read by `reload_patterns`, once it's in.
    fn poll_patterns(&mut self) {
        let Some(lib) = self.patterns_rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.patterns_rx = None;
        self.patterns = lib;
        let n = self.patterns.line_types.len() + self.patterns.hatches.len();
        if let Some(p) = self.patterns.problems.first() {
            let more = self.patterns.problems.len() - 1;
            self.toast(format!("{n} patterns; couldn't read {p}{}", if more > 0 { format!(" (and {more} more)") } else { String::new() }));
        }
    }

    /// Markups made or changed since they were last saved: their author and dates
    /// (`annot::Info`), as they're saved.
    fn stamp_markups(&mut self) {
        if self.read_only {
            return;
        }
        let author = self.author();
        let now = chrono::Utc::now().timestamp();
        let mut any = false;
        for a in &mut self.annots {
            any |= crate::annot::Info::stamp(a, &author, now, false);
        }
        self.dirty |= any;
        // Fields shown untouched show the author and dates just given.
        if any && self.info_pop.as_ref().is_some_and(|p| p.edited == [false; 3]) {
            self.reload_info();
        }
    }

    /// A date (and time) on this computer's clock, in the stamp panel's date format.
    fn local_date(&self, t: i64) -> String {
        use chrono::TimeZone;
        chrono::Local.timestamp_opt(t, 0).single().map(|d| format!("{} {}", d.format(&self.prefs.date_format), d.format("%H:%M"))).unwrap_or_default()
    }

    /// Alt+Enter: the properties popover opens on the selection, or closes (a
    /// pinned pane is unpinned).
    fn toggle_info(&mut self) {
        if self.prefs.props_pinned {
            self.set_props_pinned(false);
            self.close_info();
        } else if self.info_pop.is_some() {
            self.close_info();
        } else {
            self.open_info();
        }
    }

    fn open_info(&mut self) {
        if self.selected.is_empty() && !self.prefs.props_pinned {
            self.toast("Select a markup to see its properties".into());
            return;
        }
        self.commit_info();
        self.info_pop = Some(self.load_info());
    }

    /// The popover's fields as the markups have them now (after an undo, say).
    fn reload_info(&mut self) {
        if self.info_pop.is_some() {
            self.info_pop = Some(self.load_info());
        }
    }

    /// Puts what was typed on the markups, and closes the popover.
    fn close_info(&mut self) {
        self.commit_info();
        self.info_pop = None;
    }

    fn set_props_pinned(&mut self, on: bool) {
        self.prefs.props_pinned = on;
        self.prefs_dirty = true;
        if on && self.info_pop.is_none() {
            self.info_pop = Some(self.load_info());
        }
    }

    /// The fields as the selection has them (one shared value, else blank).
    fn load_info(&self) -> InfoPop {
        let picked: Vec<&Annot> = self.selected.iter().filter_map(|&id| self.find(id)).collect();
        let same = |f: &dyn Fn(&Annot) -> &str| -> (String, bool) {
            match picked.split_first() {
                Some((a, rest)) if rest.iter().all(|b| f(b) == f(a)) => (f(a).to_string(), false),
                _ => (String::new(), picked.len() > 1),
            }
        };
        let (subject, s) = same(&|a| a.info.subject.as_str());
        let (comment, c) = same(&|a| a.info.comment.as_str());
        let (author, w) = same(&|a| a.info.author.as_str());
        InfoPop { ids: picked.iter().map(|a| a.id).collect(), subject, comment, author, edited: [false; 3], several: [s, c, w], generation: self.generation }
    }

    /// What was typed in the popover, put on the markups it showed (not locked
    /// ones) as one undo step.
    fn commit_info(&mut self) {
        let Some(pop) = self.info_pop.as_mut() else { return };
        if pop.edited == [false; 3] {
            return;
        }
        let mut edited = std::mem::take(&mut pop.edited);
        // Another document's markups have the same ids: what was typed for those isn't for these.
        if pop.generation != self.generation {
            return;
        }
        // A field the markups differed in, left blank, keeps what each has.
        for (k, v) in [pop.subject.trim(), pop.comment.trim(), pop.author.trim()].into_iter().enumerate() {
            edited[k] &= !(pop.several[k] && v.is_empty());
        }
        let (ids, subject, comment, author) = (pop.ids.clone(), pop.subject.trim().to_string(), pop.comment.trim_end().to_string(), pop.author.trim().to_string());
        let mut new = Vec::new();
        for (i, a) in self.annots.iter().enumerate().filter(|(_, a)| ids.contains(&a.id) && !a.style.locked) {
            let mut b = a.clone();
            if edited[0] {
                b.info.subject = subject.clone();
            }
            if edited[1] && annot::Info::takes_comment(&b) {
                b.info.comment = comment.clone();
            }
            if edited[2] {
                b.info.author = author.clone();
            }
            if b != *a {
                new.push((i, b));
            }
        }
        if new.is_empty() {
            return;
        }
        self.snapshot();
        for (i, b) in new {
            self.annots[i] = b;
        }
        self.changed();
    }

    /// The popover beside the selection (unless pinned as a pane).
    fn info_popover(&mut self, ctx: &egui::Context) {
        // It follows the selection: what was typed goes on the markups it was typed for.
        let shown: Vec<u64> = self.selected.iter().copied().filter(|&id| self.find(id).is_some()).collect();
        if self.info_pop.as_ref().is_some_and(|p| p.ids != shown || p.generation != self.generation) {
            self.commit_info();
            if shown.is_empty() && !self.prefs.props_pinned {
                self.info_pop = None;
            } else {
                self.info_pop = Some(self.load_info());
            }
        }
        if self.prefs.props_pinned && self.info_pop.is_none() {
            self.info_pop = Some(self.load_info());
        }
        if self.overview && !self.prefs.props_pinned {
            self.close_info();
        }
        if self.info_pop.is_none() || self.prefs.props_pinned || self.overview {
            return;
        }
        // Beside the selection on screen, kept in the window.
        let mut around = Rect::NOTHING;
        for a in self.selected.iter().filter_map(|&id| self.find(id)).filter(|a| a.page < self.pages.len()) {
            let b = a.bounds();
            around = around.union(Rect::from_two_pos(self.page_to_screen(a.page, b.min), self.page_to_screen(a.page, b.max)));
        }
        let screen = ctx.content_rect();
        let w = 270.0;
        let x = if around.max.x + 12.0 + w <= screen.max.x { around.max.x + 12.0 } else { (around.min.x - 12.0 - w).max(screen.min.x + 4.0) };
        let y = around.min.y.clamp(screen.min.y + 40.0, (screen.max.y - 240.0).max(screen.min.y + 40.0));
        egui::Area::new(egui::Id::unique("greenline-properties"))
            .fixed_pos(pos2(x, y))
            .order(egui::Order::Foreground)
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(w);
                    // A long thread scrolls within the window.
                    egui::ScrollArea::vertical().id_salt("greenline-properties-scroll").max_height((screen.height() - 56.0).max(160.0)).min_scrolled_height((screen.height() - 56.0).max(160.0)).auto_shrink([true, true]).show(ui, |ui| self.info_ui(ui));
                });
            });
    }

    /// The properties: what the markups are, their subject, comment and author
    /// (typed in, put on them as the field is left), dates, and lock.
    fn info_ui(&mut self, ui: &mut Ui) {
        let picked: Vec<Annot> = self.selected.iter().filter_map(|&id| self.find(id)).cloned().collect();
        ui.horizontal(|ui| {
            let title = match &picked[..] {
                [] => "Properties".to_string(),
                [a] => a.kind_name().to_string(),
                many => format!("{} markups", many.len()),
            };
            ui.strong(title);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let pinned = self.prefs.props_pinned;
                if !pinned && ui.small_button("✖").on_hover_text("Close (Esc)").clicked() {
                    self.close_info();
                }
                let tip = if pinned { "Back to a popover beside the selection" } else { "Keep open as a pane at the side" };
                if ui.selectable_label(pinned, "Pin").on_hover_text(tip).clicked() {
                    self.set_props_pinned(!pinned);
                }
            });
        });
        if picked.is_empty() {
            ui.weak("Select a markup to see its properties.");
            return;
        }
        let Some(mut pop) = self.info_pop.take() else { return };
        let locked = picked.iter().all(|a| a.style.locked);
        let comments = picked.iter().all(annot::Info::takes_comment);
        let (mut leave, mut keys) = (false, false);
        ui.add_enabled_ui(!locked, |ui| {
            egui::Grid::new("greenline-properties-grid").num_columns(2).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
                let several = |f: &dyn Fn(&Annot) -> String| picked.iter().any(|b| f(b) != f(&picked[0]));
                ui.label("Subject");
                let hint = if several(&|a| annot::Info::subject_of(a).to_string()) { "Several".to_string() } else { annot::Info::subject_of(&picked[0]).to_string() };
                let r = ui.add(egui::TextEdit::singleline(&mut pop.subject).hint_text(hint).desired_width(f32::INFINITY));
                pop.edited[0] |= r.changed();
                leave |= r.lost_focus();
                keys |= r.has_focus() || r.lost_focus();
                ui.end_row();
                if comments {
                    ui.label("Comment");
                    let hint = if several(&|a| a.info.comment.clone()) { "Several" } else { "" };
                    let r = ui.add(egui::TextEdit::multiline(&mut pop.comment).hint_text(hint).desired_rows(3).desired_width(f32::INFINITY));
                    pop.edited[1] |= r.changed();
                    leave |= r.lost_focus();
                    keys |= r.has_focus() || r.lost_focus();
                    ui.end_row();
                }
                ui.label("Author");
                // Not yet saved: who it will be put down to.
                let hint = if several(&|a| a.info.author.clone()) { "Several".to_string() } else if picked[0].info.author.is_empty() && picked[0].info.seen.is_none() { self.author() } else { String::new() };
                let r = ui.add(egui::TextEdit::singleline(&mut pop.author).hint_text(hint).desired_width(f32::INFINITY));
                pop.edited[2] |= r.changed();
                leave |= r.lost_focus();
                keys |= r.has_focus() || r.lost_focus();
                ui.end_row();
            });
        });
        if !comments {
            match &picked[..] {
                [a] if a.text_size().is_some() => ui.weak("A note's text is its comment: Enter edits it."),
                [a] if matches!(a.kind, Kind::Measure { .. }) => ui.weak(format!("Its comment is its value: {}", a.label())),
                _ => ui.weak("Notes and measurements keep their own text as their comment."),
            };
        }
        self.info_keys |= keys;
        if let [a] = &picked[..] {
            match a.info.created {
                Some(t) => ui.weak(format!("Made {}", self.local_date(t))),
                None if a.info.seen.is_none() => ui.weak("Not yet saved"),
                None => ui.weak("Made before markups were dated"),
            };
            if let Some(t) = a.info.modified {
                ui.weak(format!("Changed {}", self.local_date(t)));
            }
        }
        if locked {
            ui.weak("Locked: unlock it to change these.");
        }
        let restore = self.info_pop.is_none();
        if restore {
            self.info_pop = Some(pop);
        }
        if leave {
            self.commit_info();
        }
        // Ticked when all are locked; ticking a partly locked selection locks the rest.
        let mut lock = locked;
        if ui.checkbox(&mut lock, format!("Locked{}", self.keyed("Ctrl+L"))).on_hover_text("A locked markup can be selected but not moved, changed or deleted").changed() {
            self.commit_info();
            self.toggle_lock();
        }
        if let [a] = &picked[..] {
            self.thread_ui(ui, a);
        }
    }

    /// A markup's replies, oldest first, and a box to add one (on a locked markup
    /// too: a reply doesn't change it). Your own can be taken back.
    fn thread_ui(&mut self, ui: &mut Ui, a: &Annot) {
        ui.separator();
        let me = self.author();
        let mut remove = None;
        ui.strong(if a.info.replies.is_empty() { "Replies".to_string() } else { format!("Replies ({})", a.info.replies.len()) });
        egui::ScrollArea::vertical().id_salt(("greenline-replies", self.generation, a.id)).max_height(220.0).auto_shrink([false, true]).stick_to_bottom(true).show(ui, |ui| {
            for r in &a.info.replies {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(if r.author.trim().is_empty() { "Someone" } else { r.author.trim() }).strong());
                    ui.weak(self.local_date(r.at));
                    if r.author.trim() == me.trim() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✖").on_hover_text("Take back this reply").clicked() {
                                remove = Some(r.id);
                            }
                        });
                    }
                });
                ui.add(egui::Label::new(&r.text).wrap());
                ui.add_space(4.0);
            }
        });
        let key = (self.generation, a.id);
        let mut draft = self.reply_drafts.remove(&key).unwrap_or_default();
        // An @ being typed: names from the team's staff list to pick (click, or Enter for the first).
        let edit_id = ui.make_persistent_id(("greenline-reply", key));
        self.reply_box = Some(edit_id);
        let cursor = egui::TextEdit::load_state(ui.ctx(), edit_id).and_then(|s| s.cursor.char_range()).map(|c| c.primary.index.0);
        let typing_tag = cursor.filter(|_| ui.memory(|m| m.has_focus(edit_id))).and_then(|c| crate::notify::typing_tag(&draft, c).map(|t| (c, t)));
        let offered: Vec<crate::team::Person> = typing_tag.as_ref().map(|(_, (_, so_far))| crate::notify::completions(so_far, &self.staff).into_iter().cloned().collect()).unwrap_or_default();
        let mut pick = None;
        // Enter alone takes the first, unless a whole name's typed already (then it's a new line).
        let whole = typing_tag.as_ref().is_some_and(|(_, (_, so_far))| self.staff.iter().any(|p| p.name.eq_ignore_ascii_case(so_far)));
        if !offered.is_empty() && !whole && ui.input_mut(|i| take_plain_enter(&mut i.events)) {
            pick = Some(offered[0].clone());
        }
        let before = draft.clone();
        let r = ui.add(egui::TextEdit::multiline(&mut draft).id(edit_id).hint_text(if self.staff.is_empty() { "Reply… (Ctrl+Enter)" } else { "Reply… (@ tags someone; Ctrl+Enter)" }).desired_rows(2).desired_width(f32::INFINITY));
        if !offered.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for (k, p) in offered.iter().enumerate() {
                    let b = ui.add(egui::Button::new(format!("@{}", p.name)).small().selected(k == 0));
                    if b.on_hover_text(if p.email.is_empty() { "On the team's staff list".to_string() } else { p.email.clone() }).clicked() {
                        pick = Some(p.clone());
                    }
                }
            });
        }
        // (Not if the text changed under it this frame: where the @ was is known only as it was.)
        if let (Some(p), Some((cursor, (at, _))), true) = (pick, typing_tag, draft == before) {
            let after = crate::notify::complete(&mut draft, at, cursor, &p.name);
            if let Some(mut s) = egui::TextEdit::load_state(ui.ctx(), edit_id) {
                s.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(after))));
                s.store(ui.ctx(), edit_id);
            }
            r.request_focus();
        }
        let typing = r.has_focus();
        self.info_keys |= typing || r.lost_focus();
        let send = typing && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Enter));
        let empty = draft.trim().is_empty();
        let clicked = ui.add_enabled(!empty, egui::Button::new("Reply")).clicked();
        if (send || clicked) && !empty {
            self.add_reply(a.id, draft.trim());
            draft.clear();
            if send {
                r.request_focus();
            }
        }
        if !draft.is_empty() {
            self.reply_drafts.insert(key, draft);
        }
        if let Some(id) = remove {
            self.snapshot();
            if let Some(m) = self.annots.iter_mut().find(|m| m.id == a.id) {
                m.info.replies.retain(|r| r.id != id);
            }
            self.changed();
        }
    }

    /// A reply on markup `id`, by you, now: one undo step.
    fn add_reply(&mut self, id: u64, text: &str) {
        let (me, now) = (self.author(), chrono::Utc::now().timestamp());
        self.snapshot();
        if let Some(m) = self.annots.iter_mut().find(|m| m.id == id) {
            let r = annot::Reply::new(&me, now, text, &m.info.replies);
            m.info.replies.push(r);
        }
        self.changed();
    }

    /// "By … · date" for a markup, as far as it's known.
    fn made_by(&self, a: &Annot) -> Option<String> {
        let by = a.info.author.trim();
        let when = a.info.when().map(|t| self.local_date(t));
        let subject = a.info.subject.trim();
        let mut parts = Vec::new();
        if !subject.is_empty() {
            parts.push(subject.to_string());
        }
        match (by.is_empty(), when) {
            (false, Some(w)) => parts.push(format!("{by}, {}{w}", if a.info.modified.is_some() { "changed " } else { "" })),
            (false, None) => parts.push(by.to_string()),
            (true, Some(w)) => parts.push(w),
            (true, None) => {}
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// The name put on markups: the one in Settings, else the account's.
    fn author(&self) -> String {
        let a = self.prefs.author.trim();
        if a.is_empty() { default_author() } else { a.to_string() }
    }

    /// The shown document's markups as they are now, to write to `markups_file`.
    fn sidecar_now(&self) -> Option<(PathBuf, sidecar::Sidecar)> {
        let (Some(p), Some(f)) = (&self.path, &self.markups_file) else { return None };
        Some((f.clone(), sidecar::Sidecar { pdf: p.clone(), annots: self.annots.clone(), scales: self.scales.clone(), accepted: self.accepted.clone(), pages: self.layout.clone(), fields: self.fields.clone(), synced: self.synced.clone() }))
    }

    /// Autosave: hands the markups to the saver thread and carries on. A failure
    /// comes back through `poll_saves`, which marks them unsaved again.
    fn autosave(&mut self) {
        if !self.dirty || self.read_only {
            return;
        }
        self.stamp_markups();
        let Some((f, s)) = self.sidecar_now() else {
            self.dirty = false;
            return;
        };
        self.save_seq += 1;
        self.save_seqs.insert(f.clone(), self.save_seq);
        self.saver.save_later(f, s, self.save_seq);
        self.dirty = false;
    }

    /// Background saves that finished: the latest of a file's failing leaves its
    /// markups unsaved (the shown document's, or a background tab's), to be retried.
    fn poll_saves(&mut self) {
        while let Ok((file, seq, result)) = self.saver.done.try_recv() {
            // Overtaken by a later save of the same file (each file counts its own:
            // other documents' saves in between mustn't hide this one's failure).
            if self.save_seqs.get(&file) != Some(&seq) {
                continue;
            }
            let Err(e) = result else { continue };
            if Some(&file) == self.markups_file.as_ref() {
                self.dirty = true;
                self.status = format!("AUTOSAVE FAILED: {e}");
                self.status_until = f64::INFINITY;
                self.save_retry_at = self.now + 5.0;
            } else if let Some(p) = self.tabs.iter_mut().filter_map(|t| t.parked.as_mut()).find(|p| p.markups_file.as_ref() == Some(&file)) {
                // A background tab's (split screen's panes swapped, or the tab switched, as it
                // saved): unsaved again, retried with the other background tabs.
                p.dirty = true;
            }
        }
    }

    /// Waits for background saves and takes in how they went, so `dirty` (here and
    /// in background tabs) is true for anything whose save failed. Before closing
    /// a document or quitting, which go on only when it's saved.
    fn settle_saves(&mut self) {
        self.saver.flush();
        self.poll_saves();
    }

    /// Saves now, waiting for it (before switching or closing a document, accepting
    /// proposals or quitting, which go on only if it worked: `dirty` says).
    fn save_sidecar(&mut self) {
        if !self.dirty || self.read_only {
            return;
        }
        self.stamp_markups();
        let Some((f, s)) = self.sidecar_now() else {
            self.dirty = false;
            return;
        };
        // Any background save still to report is overtaken by this one.
        self.save_seq += 1;
        self.save_seqs.insert(f.clone(), self.save_seq);
        match self.saver.save_now(f, s) {
            Ok(()) => self.dirty = false,
            Err(e) => {
                // Stays dirty; retried on the next change or document switch.
                self.status = format!("AUTOSAVE FAILED: {e}");
                self.status_until = f64::INFINITY;
                self.save_retry_at = self.now + 5.0;
            }
        }
    }

    fn toast(&mut self, s: String) {
        self.status = s;
        self.status_until = f64::NAN; // set to now+4s on next frame
    }

    fn poll_worker(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.worker else { return };
        let msgs: Vec<Resp> = w.rx.try_iter().collect();
        for m in msgs {
            if let Resp::OpenFailed { generation, .. } = &m {
                self.syncing.remove(generation);
            }
            match m {
                Resp::Opened { generation, pages, source, carried, form } if generation == self.generation => {
                    self.form = form;
                    self.on_opened(ctx, pages, source, carried)
                }
                // A document that finished loading after its tab went to the background.
                Resp::Opened { generation, pages, source, carried, form } => {
                    let mut parked_note = None;
                    if let Some(p) = self.tabs.iter_mut().filter_map(|t| t.parked.as_mut()).find(|p| p.generation == generation) {
                        p.form = form;
                        if let Some(l) = &mut p.layout {
                            p.dirty |= l.fit(source) && !p.read_only;
                        }
                        if let Some(c) = carried {
                            let (dirty, note) = sync_carried(c, self.syncing.remove(&generation), &mut p.annots, &mut p.scales, &mut p.next_id, &p.accepted, &mut p.synced, self.prefs.units);
                            p.dirty |= dirty && !p.read_only;
                            if let Some(note) = note {
                                let name = p.path.as_ref().and_then(|f| f.file_name()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                                parked_note = Some(format!("{name}: {note}"));
                            }
                        }
                        (p.page_y, p.doc_w, p.doc_h) = layout(&pages);
                        p.pages = pages;
                        p.view.fit_pending = true;
                    }
                    if let Some(note) = parked_note {
                        self.toast(note);
                    }
                }
                Resp::OpenFailed { generation, error } if generation != self.generation => {
                    if let Some(p) = self.tabs.iter_mut().filter_map(|t| t.parked.as_mut()).find(|p| p.generation == generation) {
                        let name = p.path.as_ref().and_then(|f| f.file_name()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                        p.path = None;
                        self.toast(format!("Could not open {name}: {error}"));
                    }
                }
                Resp::OpenFailed { generation, error } if generation == self.generation => {
                    self.status = format!("Could not open: {error}");
                    self.path = None;
                }
                Resp::Rendered { generation, view, page, scale, origin, layer, image, flat_key } => self.route_render(ctx, generation, view, page, scale, origin, layer, image, flat_key),
                Resp::RenderFailed { generation, view, page, layer, error } => {
                    if generation == self.generation && view == self.view_id {
                        self.render_failed(page, layer, error);
                    } else {
                        self.with_other(|app| {
                            if generation == app.generation && view == app.view_id {
                                app.render_failed(page, layer, error);
                            }
                        });
                    }
                }
                Resp::Relaid { generation, pages, form } if generation == self.generation => {
                    self.form = form;
                    self.relaid(pages)
                }
                Resp::Relaid { generation, form, .. } => {
                    if let Some(p) = self.tabs.iter_mut().filter_map(|t| t.parked.as_mut()).find(|p| p.generation == generation) {
                        p.form = form;
                    }
                }
                Resp::RelayoutFailed { generation, error } => self.relayout_failed(generation, error),
                Resp::Probed(file, r) => self.probed(file, r),
                Resp::Exported(r) => self.exported(r),
                Resp::Created(Ok(path)) => {
                    let lock = self.creating.take().and_then(|c| c.1.made());
                    self.open_with(path, lock);
                }
                Resp::Shrunk(r) => self.shrunk(r),
                Resp::Snapshot(r, cut) => self.snapshot_taken(r, cut),
                Resp::Created(Err(e)) => {
                    self.creating = None;
                    self.toast(format!("Could not create the document: {e}"));
                }
                Resp::Found { generation, id, page, hits, more } if generation == self.generation && id == self.find.id => {
                    self.find.more |= more;
                    self.on_found(page, hits);
                }
                Resp::Chars { generation, page, chars } => self.took_chars(generation, page, chars),
                Resp::Segments { generation, page, segs } => {
                    if self.page_segs.len() > 16 {
                        self.page_segs.clear();
                    }
                    self.segs_asked.remove(&(generation, page));
                    self.page_segs.insert((generation, page), segs);
                }
                Resp::PageText { generation, page, text, runs } if generation == self.generation => {
                    self.scale_win.found.insert(page, measure::find_scales(&text));
                    self.scale_win.found_at.insert(page, measure::find_scales_at(&runs));
                }
                _ => {}
            }
        }
    }

    /// A render arrived: into the textures of the view it's for, the shown one
    /// or split screen's other pane (thumbnails go by document). One for a view
    /// no longer shown is dropped.
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn route_render(&mut self, ctx: &egui::Context, generation: u64, view: u64, page: usize, scale: f32, origin: [i32; 2], layer: Layer, image: Arc<egui::ColorImage>, flat: u64) {
        if generation == self.generation && (view == self.view_id || layer == Layer::Thumb) {
            self.take_render(ctx, page, scale, origin, layer, image, flat);
        } else {
            self.with_other(|app| {
                if generation == app.generation && (view == app.view_id || layer == Layer::Thumb) {
                    app.take_render(ctx, page, scale, origin, layer, image, flat);
                }
            });
        }
    }

    /// A render for the shown view arrived: into its textures.
    #[allow(clippy::too_many_arguments)]
    fn take_render(&mut self, ctx: &egui::Context, page: usize, scale: f32, origin: [i32; 2], layer: Layer, image: Arc<egui::ColorImage>, flat: u64) {
        let size = image.size;
        let opts = TextureOptions::LINEAR;
        let tex = ctx.load_texture(format!("p{page}{layer:?}"), image, opts);
        let t = PageTex { tex, scale, origin, size, flat };
        match layer {
            Layer::Patch => {
                let key = (page, origin, scale.to_bits());
                if self.req_patch.get(&key) == Some(&scale) {
                    self.req_patch.remove(&key);
                }
                self.patch.insert(key, t);
            }
            Layer::Base => {
                self.req_base.remove(&page);
                self.base.insert(page, t);
            }
            Layer::Thumb => {
                self.req_thumb.remove(&page);
                self.thumbs.insert(page, t);
            }
        }
    }

    /// Page `page`'s flattened markups and erased areas, in drawing order, each
    /// with its proposal's id if it's proposed. With `proposed`, those of the
    /// proposals for the pages as they are come after the accepted ones, where
    /// accepting them would put them: the sheet as it's shown while reviewing.
    fn flat_iter(&self, page: usize, proposed: bool) -> impl Iterator<Item = (&Annot, Option<&str>)> {
        let accepted = self.annots.iter().filter(move |a| a.page == page && a.style.flat).map(|a| (a, None));
        let batches = self.props.batches.iter().filter(move |b| proposed && self.proposed_now(b));
        accepted.chain(batches.flat_map(move |b| b.annots.iter().filter(move |a| a.page == page && a.style.flat).map(move |a| (a, Some(b.id.as_str())))))
    }

    /// Page `page`'s flattened markups and erased areas, in drawing order (`flat_iter`).
    fn flat_on(&self, page: usize, proposed: bool) -> Vec<Annot> {
        self.flat_iter(page, proposed).map(|(a, _)| a.clone()).collect()
    }

    /// Names the flattened markups on page `page` as they are now (0: none), so a
    /// render with them drawn in is known from one with others, or none.
    fn flat_key(&self, page: usize, proposed: bool) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut any = false;
        for (a, batch) in self.flat_iter(page, proposed) {
            any = true;
            (batch, a.id, a.fingerprint()).hash(&mut h);
        }
        if any { h.finish() | 1 } else { 0 }
    }

    /// Whether what's shown of page `page` (its whole-page render and the tiles
    /// over it) has its flattened markups as they are now drawn in.
    fn flat_rendered(&self, page: usize) -> bool {
        let key = self.flat_key(page, true);
        self.base.get(&page).is_some_and(|t| t.flat == key) && self.patch.iter().filter(|(k, _)| k.0 == page).all(|(_, t)| t.flat == key)
    }

    fn render_failed(&mut self, page: usize, layer: Layer, error: String) {
        match layer {
            Layer::Patch => self.req_patch.retain(|k, _| k.0 != page),
            Layer::Base => {
                self.req_base.remove(&page);
            }
            Layer::Thumb => {
                self.req_thumb.remove(&page);
            }
        }
        self.failed.insert(page);
        self.toast(format!("Page {} failed to render: {error}", page + 1));
    }

    // -----------------------------------------------------------------------
    // View geometry

    fn page_doc_rect(&self, i: usize) -> Rect {
        let s = self.pages[i];
        Rect::from_min_size(pos2((self.doc_w - s.x) / 2.0, self.page_y[i]), s)
    }

    fn to_screen(&self, doc: Pos2) -> Pos2 {
        self.canvas.min + (doc.to_vec2() - self.offset) * self.zoom
    }

    fn to_doc(&self, screen: Pos2) -> Pos2 {
        (self.offset + (screen - self.canvas.min) / self.zoom).to_pos2()
    }

    fn page_to_screen(&self, page: usize, p: Pos2) -> Pos2 {
        self.to_screen(self.page_doc_rect(page).min + p.to_vec2())
    }

    fn screen_to_page(&self, page: usize, s: Pos2) -> Pos2 {
        (self.to_doc(s) - self.page_doc_rect(page).min).to_pos2()
    }

    fn page_at(&self, screen: Pos2) -> Option<usize> {
        let d = self.to_doc(screen);
        (0..self.pages.len()).find(|&i| self.page_doc_rect(i).contains(d))
    }

    /// The page whose markup (or the selected one's handle) is under `screen`,
    /// even off the sheet (a note running past its edge, a markup dragged off
    /// it); else the page under `screen`, if any.
    fn markup_page_at(&self, screen: Pos2) -> Option<usize> {
        let direct = self.page_at(screen);
        if self.tool == Tool::Select && self.placing.is_none() {
            for i in direct.into_iter().chain(self.visible_pages()) {
                let p = self.screen_to_page(i, screen);
                if self.hit_handle(i, p).is_some() || self.hit(i, p).is_some() {
                    return Some(i);
                }
            }
        }
        direct
    }

    fn visible_pages(&self) -> Vec<usize> {
        let top = self.offset.y;
        let bottom = top + self.canvas.height() / self.zoom;
        (0..self.pages.len()).filter(|&i| self.page_y[i] < bottom && self.page_y[i] + self.pages[i].y > top).collect()
    }

    fn current_page(&self) -> usize {
        page_in_middle(&self.page_y, self.offset, self.canvas, self.zoom)
    }

    fn zoom_at(&mut self, factor: f32, screen: Pos2) {
        self.set_zoom(self.zoom * factor, screen);
    }

    /// Sets the zoom, keeping the document point under `screen` where it is.
    fn set_zoom(&mut self, zoom: f32, screen: Pos2) {
        let before = self.to_doc(screen);
        self.zoom = zoom.clamp(0.02, 40.0);
        self.offset = before.to_vec2() - (screen - self.canvas.min) / self.zoom;
    }

    /// The wheel turned over the drawing (a pane, with no popup or window over it there),
    /// as Settings has it, before egui reads it: scaled by `Prefs::wheel_speed`, and with
    /// `Prefs::wheel_zooms` Ctrl taken off (so egui scrolls; Shift still scrolls sideways)
    /// or put on (so egui zooms) a mostly upright turn of the wheel alone. egui keeps the
    /// turn's choice of zoom or scroll while it eases out, whatever keys go down meanwhile.
    fn adjust_wheel(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let (zooms, speed) = (self.prefs.wheel_zooms, self.prefs.wheel_speed.clamp(*sidecar::WHEEL_SPEEDS.start(), *sidecar::WHEEL_SPEEDS.end()));
        // Where a wheel notch came after a gesture whose End was lost: egui is told it ended.
        let mut ends = Vec::new();
        for (k, e) in raw.events.iter_mut().enumerate() {
            match e {
                egui::Event::PointerMoved(p) => self.pointer_at = Some(*p),
                egui::Event::PointerGone => {
                    self.pointer_at = None;
                    // A touchpad gesture goes on off the window: kept, so a wheel notch soon
                    // after an End that never came still ends it in egui.
                    self.wheel_turn = self.wheel_turn.filter(|t| t.gesture);
                }
                egui::Event::MouseWheel { delta, modifiers, phase, unit, .. } => {
                    // A touchpad gesture's start and end, wherever the pointer is (egui may keep a
                    // gesture's starting keys, for 150 ms of quiet at most in 0.37: it starts clean,
                    // its keys kept here, and every movement is given them).
                    if zooms {
                        match phase {
                            egui::TouchPhase::Start => {
                                self.wheel_turn = Some(WheelTurn { zoom: None, at: std::time::Instant::now(), keys: *modifiers, gesture: true });
                                strip_ctrl(modifiers);
                                continue;
                            }
                            egui::TouchPhase::End | egui::TouchPhase::Cancel => {
                                self.wheel_turn = None;
                                strip_ctrl(modifiers);
                                continue;
                            }
                            egui::TouchPhase::Move => {}
                        }
                        // A gesture quiet for a second is over, though its End never came
                        // (some devices send none): what comes next decides afresh. Its
                        // movements keep it going, over the drawing or not.
                        if let Some(t) = self.wheel_turn.as_mut().filter(|t| t.gesture) {
                            let now = std::time::Instant::now();
                            if now.duration_since(t.at).as_secs_f32() >= GESTURE_QUIET {
                                self.wheel_turn = None;
                            } else if *unit == egui::MouseWheelUnit::Point {
                                t.at = now;
                            }
                        }
                        // A wheel's notches are never part of a touchpad gesture (its End missed).
                        if *unit != egui::MouseWheelUnit::Point && self.wheel_turn.is_some_and(|t| t.gesture) {
                            self.wheel_turn = None;
                            ends.push(k);
                        }
                    }
                    let Some(p) = self.pointer_at else { continue };
                    let on_drawing = self.pane_rects.iter().any(|r| r.contains(p)) && ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background);
                    if !on_drawing {
                        // Off the drawing a gesture still keeps its keys (egui does), other turns end.
                        if self.wheel_turn.is_some_and(|t| !t.gesture) {
                            self.wheel_turn = None;
                        }
                        // (Not over the overview, whose Ctrl+wheel sizes its pages.)
                        if zooms && !self.overview && self.wheel_turn.is_some_and(|t| t.gesture) {
                            strip_ctrl(modifiers);
                        }
                        continue;
                    }
                    *delta *= speed;
                    if !zooms {
                        continue;
                    }
                    // A turn decides once, from its first movement and the keys held then (or at
                    // the start of a touchpad gesture): Ctrl, Shift or Alt, or mostly sideways,
                    // scrolls; anything else zooms. A gesture keeps its choice until it ends;
                    // other turns until a pause or other keys.
                    let now = std::time::Instant::now();
                    let held = *modifiers;
                    let turn = self.wheel_turn.filter(|t| t.gesture || (t.keys == held && now.duration_since(t.at).as_secs_f32() < 0.3));
                    let keys = turn.map_or(held, |t| if t.gesture && t.zoom.is_none() { t.keys | held } else { t.keys });
                    let zoom = turn.and_then(|t| t.zoom).unwrap_or_else(|| !(keys.command || keys.ctrl || keys.shift || keys.alt) && delta.y.abs() >= delta.x.abs());
                    self.wheel_turn = Some(WheelTurn { zoom: Some(zoom), at: now, keys, gesture: turn.is_some_and(|t| t.gesture) });
                    if zoom {
                        // egui zooms by both parts together: the sideways one would zoom too.
                        delta.x = 0.0;
                        modifiers.command = true;
                        modifiers.ctrl = !cfg!(target_os = "macos");
                        modifiers.mac_cmd = cfg!(target_os = "macos");
                    } else {
                        strip_ctrl(modifiers);
                    }
                }
                _ => {}
            }
        }
        for k in ends.into_iter().rev() {
            raw.events.insert(k, egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: Vec2::ZERO, modifiers: egui::Modifiers::NONE, phase: egui::TouchPhase::End, source: egui::MouseWheelSource::Unknown });
        }
    }

    /// What each frame starts from: only the panes drawn this frame take the wheel
    /// (`adjust_wheel`), not the overview drawn over them.
    fn new_frame(&mut self) {
        self.info_keys = false;
        self.pane_rects.clear();
    }

    /// A new view of a document: fitted as Settings says (`Prefs::open_zoom`).
    fn fit_on_open(&mut self) {
        match self.prefs.open_zoom {
            OpenZoom::FitWidth => self.fit_width(),
            OpenZoom::FitPage => self.fit_page(),
            OpenZoom::ActualSize if !self.pages.is_empty() => {
                let i = self.current_page();
                self.zoom = 1.0;
                self.offset.x = self.page_doc_rect(i).min.x - 12.0;
                self.goto_page(i);
            }
            OpenZoom::ActualSize => {}
        }
    }

    fn fit_width(&mut self) {
        if self.pages.is_empty() {
            return;
        }
        let i = self.current_page();
        let r = self.page_doc_rect(i);
        self.zoom = (self.canvas.width() - 24.0) / r.width();
        self.offset.x = r.min.x - 12.0 / self.zoom;
        self.offset.y = r.min.y - GAP / 2.0;
    }

    fn fit_page(&mut self) {
        if self.pages.is_empty() {
            return;
        }
        let i = self.current_page();
        self.show_page(i);
    }

    fn show_page(&mut self, i: usize) {
        let r = self.page_doc_rect(i);
        self.zoom = ((self.canvas.width() - 24.0) / r.width()).min((self.canvas.height() - 24.0) / r.height());
        let view = self.canvas.size() / self.zoom;
        self.offset = r.center().to_vec2() - view / 2.0;
    }

    /// Zooms so `r` (view points on `page`) fills the canvas with a margin, up to 800%.
    fn zoom_to(&mut self, page: usize, r: Rect) {
        let r = r.translate(self.page_doc_rect(page).min.to_vec2());
        let margin = 60.0;
        let z = ((self.canvas.width() - margin) / r.width().max(1.0)).min((self.canvas.height() - margin) / r.height().max(1.0));
        self.zoom = z.clamp(0.02, 8.0);
        self.offset = r.center().to_vec2() - self.canvas.size() / (2.0 * self.zoom);
    }

    /// Fits the view to the selected markups (on the lead's page).
    fn zoom_to_selection(&mut self) {
        let Some(page) = self.lead().map(|a| a.page) else {
            self.toast("Select markups to zoom to (Z)".into());
            return;
        };
        let r = self.annots.iter().filter(|a| a.page == page && self.selected.contains(&a.id)).fold(Rect::NOTHING, |r, a| r.union(a.bounds()));
        self.zoom_to(page, r);
    }

    /// Centers the current match, zooming in only if its text would be too small to read.
    fn show_hit(&mut self) {
        let Some((page, rects)) = self.find.cur.and_then(|i| self.find.hits.get(i)).cloned() else { return };
        let r = rects.iter().fold(Rect::NOTHING, |a, b| a.union(*b));
        let readable = 14.0 / r.height().max(1.0);
        if self.zoom < readable {
            self.zoom = readable.min(8.0);
        }
        let c = self.page_doc_rect(page).min + r.center().to_vec2();
        self.offset = c.to_vec2() - self.canvas.size() / (2.0 * self.zoom);
    }

    /// Brings box `r` on `page` into view if it's off the canvas, the zoom kept.
    fn goto_rect(&mut self, page: usize, r: Rect) {
        let d = r.translate(self.page_doc_rect(page).min.to_vec2());
        let seen = Rect::from_min_size(self.offset.to_pos2(), self.canvas.size() / self.zoom);
        if !seen.contains_rect(d) {
            self.offset = d.center().to_vec2() - self.canvas.size() / (2.0 * self.zoom);
        }
    }

    /// One page's matches for the current search.
    fn on_found(&mut self, page: usize, hits: Vec<Vec<Rect>>) {
        self.find.pending = self.find.pending.saturating_sub(1);
        let at = self.find.hits.partition_point(|(p, _)| *p < page);
        let n = hits.len();
        self.find.hits.splice(at..at, hits.into_iter().map(|h| (page, h)));
        // Keep the shown match the same one as earlier pages arrive.
        if let Some(c) = &mut self.find.cur {
            if *c >= at {
                *c += n;
            }
        }
        // Show the first match at or after the page in view as soon as it comes in
        // (pages are searched from there on, wrapping round).
        if self.find.cur.is_none() && n > 0 && page >= self.find_from {
            self.find.cur = Some(at);
            self.show_hit();
        }
        if self.find.pending == 0 && self.find.cur.is_none() && !self.find.hits.is_empty() {
            self.find.cur = Some(0);
            self.show_hit();
        }
    }

    fn step_hit(&mut self, dir: i32) {
        let n = self.find.hits.len();
        if n == 0 {
            return;
        }
        self.find.cur = Some(match self.find.cur {
            Some(c) => (c as i32 + dir).rem_euclid(n as i32) as usize,
            None => 0,
        });
        self.show_hit();
    }

    /// Starts searching every page for the find bar's text, from the page in view.
    fn start_search(&mut self) {
        self.find.id += 1;
        self.find.hits.clear();
        self.find.cur = None;
        self.find.pending = 0;
        self.find.more = false;
        let q = self.find.query.trim().to_string();
        let Some(w) = &self.worker else { return };
        w.keep.lock().unwrap().search = self.find.id;
        if q.chars().count() < 2 || self.pages.is_empty() {
            return;
        }
        let n = self.pages.len();
        self.find_from = self.current_page();
        self.find.pending = n;
        let pages = (0..n).map(|k| (self.find_from + k) % n).collect();
        w.send(Req::Search { generation: self.generation, id: self.find.id, pages, query: q });
    }

    /// Opens the Notify window for the shown document.
    fn open_notify(&mut self) {
        let Some(f) = &self.markups_file else {
            self.toast("Open a PDF first".into());
            return;
        };
        let last = crate::notify::last_sent(f);
        self.notify = Some(NotifyPop { file: f.clone(), since: if last.is_some() { Since::LastSent } else { Since::Week }, last });
    }

    /// Notify: what's new in the document's threads since then, for those tagged
    /// in it, as an email (the mail app opens with it) or copied for Slack.
    fn notify_window(&mut self, ctx: &egui::Context) {
        let (Some(pop), Some(path), Some(f)) = (&mut self.notify, self.path.clone(), self.markups_file.clone()) else {
            self.notify = None;
            return;
        };
        if pop.file != f {
            self.notify = None;
            return;
        }
        let now = chrono::Utc::now().timestamp();
        let today = {
            use chrono::{Local, TimeZone};
            let d = Local::now().date_naive().and_hms_opt(0, 0, 0).unwrap();
            Local.from_local_datetime(&d).earliest().map_or(now - 86_400, |t| t.timestamp())
        };
        let since = match pop.since {
            Since::LastSent => pop.last.unwrap_or(0),
            Since::Today => today,
            Since::Week => now - 7 * 86_400,
            Since::Ever => 0,
        };
        let fmt = self.prefs.date_format.clone();
        let date = move |t: i64| {
            use chrono::TimeZone;
            chrono::Local.timestamp_opt(t, 0).single().map(|d| format!("{} {}", d.format(&fmt), d.format("%H:%M"))).unwrap_or_default()
        };
        let s = crate::notify::summary(&path, &self.annots, since, &self.staff, &date);
        let (mut open, mut close, mut send, mut copy) = (true, false, false, false);
        let last = pop.last;
        let mut choice = pop.since;
        egui::Window::new("Notify").open(&mut open).collapsible(false).resizable(true).default_width(460.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("What's new since");
                egui::ComboBox::from_id_salt("greenline-notify-since")
                    .selected_text(match choice {
                        Since::LastSent => format!("last sent ({})", last.map(&date).unwrap_or_default()),
                        Since::Today => "today".into(),
                        Since::Week => "a week ago".into(),
                        Since::Ever => "the start".into(),
                    })
                    .show_ui(ui, |ui| {
                        if let Some(t) = last {
                            ui.selectable_value(&mut choice, Since::LastSent, format!("last sent ({})", date(t)));
                        }
                        ui.selectable_value(&mut choice, Since::Today, "today");
                        ui.selectable_value(&mut choice, Since::Week, "a week ago");
                        ui.selectable_value(&mut choice, Since::Ever, "the start");
                    });
            });
            if s.count == 0 {
                ui.weak("No new replies or comments since then.");
            } else {
                let to: Vec<String> = s.to.iter().map(|p| if p.email.is_empty() { p.name.clone() } else { format!("{} <{}>", p.name, p.email) }).collect();
                ui.label(if to.is_empty() { "No one's tagged (@Name) in them: the email goes to no one yet.".to_string() } else { format!("To: {}", to.join(", ")) });
                let mut body = s.body.clone();
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut body).interactive(false).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
                });
            }
            ui.horizontal(|ui| {
                send = ui.add_enabled(s.count > 0, egui::Button::new("Email…")).on_hover_text("Opens your mail app with it, to those tagged").clicked();
                copy = ui.add_enabled(s.count > 0, egui::Button::new("Copy")).on_hover_text("For Slack or anywhere else").clicked();
                close = ui.button("Close").clicked();
            });
            ui.weak("Greenline sends nothing itself. Either way counts as sent, so next time starts from now. Comments count when their markup is new; replies when they are.");
        });
        pop.since = choice;
        if send || copy {
            // On the clipboard either way: a mail link holds only so much.
            ctx.copy_text(format!("{}\n\n{}", s.subject, s.body));
            let mut failed = None;
            if send {
                // (Sent as far as Greenline can tell: a system with no mail app may say nothing.)
                let (link, cut) = crate::notify::mailto(&s);
                if let Err(e) = open_url(&link) {
                    failed = Some(format!("Couldn't open your mail app ({e}); it's on the clipboard instead"));
                } else if cut {
                    self.toast("Opened in your mail app, shortened: the whole of it is on the clipboard".into());
                }
            } else {
                self.toast(format!("Copied {} {}", s.count, if s.count == 1 { "reply" } else { "replies and comments" }));
            }
            match failed {
                // Not counted as sent.
                Some(m) => self.toast(m),
                None => {
                    if let Err(e) = crate::notify::sent(&f, now) {
                        self.toast(format!("Couldn't note that it was sent: {e}"));
                    }
                }
            }
            close = true;
        }
        if close || !open {
            self.notify = None;
        }
    }

    /// The New document window: page size, orientation and count, then where to save it.
    fn new_doc_window(&mut self, ctx: &egui::Context) {
        let Some(nd) = &mut self.new_doc else { return };
        // (The team's Templates folder as found when the team folder was read: no drive read while drawing.)
        let mut dirs: Vec<PathBuf> = self.team_templates.iter().cloned().collect();
        dirs.extend(self.prefs.template_dir.clone().filter(|d| !dirs.contains(d)));
        dirs.push(crate::templates::own_dir());
        if nd.from_template && nd.scanned.as_ref() != Some(&dirs) {
            let (tx, rx) = std::sync::mpsc::channel();
            let (scan, repaint) = (dirs.clone(), ctx.clone());
            let _ = std::thread::Builder::new().name("templates".into()).spawn(move || {
                let _ = tx.send(crate::templates::list(&scan));
                repaint.request_repaint();
            });
            nd.scanning = Some(rx);
            nd.scanned = Some(dirs);
        }
        if let Some(rx) = &nd.scanning {
            match rx.try_recv() {
                Ok(t) => {
                    // A template picked that's no longer there can't be made from.
                    if nd.template.as_ref().is_some_and(|p| !t.iter().any(|t| &t.path == p)) {
                        nd.template = None;
                    }
                    nd.templates = t;
                    nd.scanning = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => nd.scanning = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let scanning = nd.scanning.is_some();
        let mut open = true;
        let mut create = None;
        let mut create_from = None;
        let mut cancel = false;
        let mut choose_dir = false;
        let mut add = false;
        egui::Window::new("New document").open(&mut open).resizable(false).collapsible(false).anchor(Align2::CENTER_TOP, vec2(0.0, 80.0)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut nd.from_template, false, "Blank");
                ui.selectable_value(&mut nd.from_template, true, "From a template");
            });
            ui.separator();
            if nd.from_template {
                if scanning && nd.templates.is_empty() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.weak("Looking for templates…");
                    });
                } else if nd.templates.is_empty() {
                    ui.weak("No templates yet. Choose the team folder (its Templates folder holds the firm's PDFs), or add PDFs of your own.");
                } else {
                    if scanning {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.weak("Looking again…");
                        });
                    }
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        let mut group = None;
                        for t in &nd.templates {
                            if group != Some(&t.group) {
                                group = Some(&t.group);
                                if !t.group.is_empty() {
                                    ui.add_space(4.0);
                                    ui.strong(&t.group);
                                }
                            }
                            let on = nd.template.as_ref() == Some(&t.path);
                            if ui.selectable_label(on, &t.name).on_hover_text(t.path.display().to_string()).clicked() {
                                nd.template = Some(t.path.clone());
                            }
                        }
                    });
                }
                ui.horizontal(|ui| {
                    choose_dir = ui.button("Team folder…").on_hover_text("The firm's shared folder: its Templates folder's PDFs show here (also in Help (F1) ▸ Settings)").clicked();
                    add = ui.button("Add a PDF…").on_hover_text("Keep a PDF of your own as a template").clicked();
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(nd.template.is_some(), egui::Button::new("Create…")).on_hover_text("Choose where to save the copy; the template stays as it is").clicked() {
                        create_from = nd.template.clone();
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
                return;
            }
            egui::Grid::new("newdoc").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("Page size");
                egui::ComboBox::from_id_salt("newsize").width(180.0).selected_text(PAGE_SIZES[nd.size].0).show_ui(ui, |ui| {
                    for (i, (name, _)) in PAGE_SIZES.iter().enumerate() {
                        ui.selectable_value(&mut nd.size, i, *name);
                    }
                });
                ui.end_row();
                ui.label("Orientation");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut nd.landscape, false, "Portrait");
                    ui.selectable_value(&mut nd.landscape, true, "Landscape");
                });
                ui.end_row();
                ui.label("Pages");
                ui.add(egui::DragValue::new(&mut nd.pages).range(1..=200));
                ui.end_row();
            });
            ui.weak("Then drop in images (or Insert image) and mark up as usual.");
            ui.horizontal(|ui| {
                if ui.button("Create…").on_hover_text("Choose where to save it").clicked() {
                    let s = PAGE_SIZES[nd.size].1;
                    create = Some((if nd.landscape { vec2(s.y, s.x) } else { s }, nd.pages));
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if let Some((size, pages)) = create {
            self.ask = Some(Pick::NewDoc(size, pages));
            self.new_doc = None;
        } else if let Some(t) = create_from {
            self.ask = Some(Pick::NewFrom(t));
            self.new_doc = None;
        } else if !open || cancel {
            self.new_doc = None;
        } else if choose_dir {
            self.ask = Some(Pick::TeamDir);
        } else if add {
            self.ask = Some(Pick::AddTemplate);
        }
    }

    /// The find bar, top right of the drawing: text, match count, previous/next.
    fn find_bar(&mut self, ctx: &egui::Context) {
        if !self.find.open || self.pages.is_empty() || self.overview {
            return;
        }
        let mut close = false;
        egui::Area::new(egui::Id::unique("greenline-find"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(self.canvas.max.x - 360.0, self.canvas.min.y + 8.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let edit = ui.add(egui::TextEdit::singleline(&mut self.find.query).hint_text("Find in document").desired_width(170.0));
                        if self.find.focus {
                            edit.request_focus();
                            self.find.focus = false;
                        }
                        if edit.changed() {
                            self.start_search();
                        }
                        let (enter, shift, esc) = ui.input(|i| (i.key_pressed(Key::Enter), i.modifiers.shift, i.key_pressed(Key::Escape)));
                        if edit.lost_focus() && enter {
                            self.step_hit(if shift { -1 } else { 1 });
                            edit.request_focus();
                        }
                        // F3 while typing (the shortcut handler sees it otherwise).
                        if edit.has_focus() && ui.input(|i| i.key_pressed(Key::F3)) {
                            self.step_hit(if shift { -1 } else { 1 });
                        }
                        if esc && (edit.has_focus() || edit.lost_focus()) {
                            close = true;
                        }
                        let count = match (self.find.hits.len(), self.find.cur) {
                            _ if self.find.query.trim().chars().count() < 2 => String::new(),
                            (0, _) if self.find.pending > 0 => "…".into(),
                            (0, _) => "No matches".into(),
                            (n, Some(c)) => format!("{} of {n}{}", c + 1, if self.find.pending > 0 || self.find.more { "+" } else { "" }),
                            (n, None) => format!("{n}"),
                        };
                        ui.add_sized([72.0, 18.0], egui::Label::new(egui::RichText::new(count).weak()));
                        let any = !self.find.hits.is_empty();
                        if ui.add_enabled(any, egui::Button::new("⏶")).on_hover_text("Previous (Shift+Enter, Shift+F3)").clicked() {
                            self.step_hit(-1);
                        }
                        if ui.add_enabled(any, egui::Button::new("⏷")).on_hover_text("Next (Enter, F3)").clicked() {
                            self.step_hit(1);
                        }
                        if ui.button("×").on_hover_text("Close (Esc)").clicked() {
                            close = true;
                        }
                    });
                });
            });
        if close {
            self.close_find();
        }
    }

    fn close_find(&mut self) {
        self.find.open = false;
        self.find.hits.clear();
        self.find.cur = None;
        self.find.pending = 0;
        self.find.id += 1;
        if let Some(w) = &self.worker {
            w.keep.lock().unwrap().search = self.find.id;
        }
    }

    fn goto_page(&mut self, i: usize) {
        if i < self.pages.len() {
            self.offset.y = self.page_y[i] - GAP / 2.0;
            let r = self.page_doc_rect(i);
            if r.width() * self.zoom < self.canvas.width() {
                self.offset.x = r.center().x - self.canvas.width() / (2.0 * self.zoom);
            }
        }
    }

    fn clamp_offset(&mut self) {
        let view = self.canvas.size() / self.zoom;
        let clamp = |o: f32, doc: f32, view: f32| {
            if doc <= view { (doc - view) / 2.0 } else { o.clamp(-view * 0.5, doc - view * 0.5) }
        };
        self.offset.x = clamp(self.offset.x, self.doc_w, view.x);
        self.offset.y = self.offset.y.clamp(-view.y * 0.5, (self.doc_h - view.y * 0.5).max(0.0));
    }

    // -----------------------------------------------------------------------
    // Rendering requests

    /// Asks the worker for what the shown view (and split screen's other pane)
    /// needs: first telling it what's still wanted, so it drops the rest, then
    /// sending what's missing.
    fn request_all_renders(&mut self, ctx: &egui::Context, now: f64) {
        if self.worker.is_none() {
            return;
        }
        let mut wanted = Wanted { thumbs_generation: self.generation, ..Default::default() };
        self.request_renders(ctx, now, &mut wanted, true);
        self.with_other(|app| app.request_renders(ctx, now, &mut wanted, false));
        let Some(w) = &self.worker else { return };
        {
            let mut keep = w.keep.lock().unwrap();
            keep.base = wanted.base;
            keep.tiles = wanted.tiles;
            keep.thumbs = wanted.thumbs;
            keep.thumbs_missing = wanted.thumbs_missing;
            keep.thumbs_generation = wanted.thumbs_generation;
        }
        for r in wanted.reqs {
            w.send(r);
        }
    }

    /// What the shown view needs rendered, into `wanted`; with `thumbs`, the
    /// sidebar's or overview's thumbnails too.
    fn request_renders(&mut self, ctx: &egui::Context, now: f64, wanted: &mut Wanted, thumbs: bool) {
        if self.pages.is_empty() {
            return;
        }
        let ppp = ctx.pixels_per_point();
        let need = self.zoom * ppp;
        let vis = self.visible_pages();
        let cur = self.current_page();
        let mut want: Vec<usize> = vis.clone();
        for i in [vis.first().copied().unwrap_or(cur).checked_sub(1), vis.last().map(|v| v + 1)].into_iter().flatten() {
            if i < self.pages.len() {
                want.push(i);
            }
        }
        want.sort_by_key(|&i| (i as i64 - cur as i64).abs());
        if self.overview && !self.inactive {
            want.clear();
        }
        wanted.base.extend(want.iter().map(|&i| (self.view_id, i)));
        if thumbs {
            let mut thumbs_wanted = std::mem::take(&mut self.thumbs_wanted);
            // Pages in view not rendered yet first: their thumbnails stand in
            // meanwhile, and ones kept on disk (`thumbs`) come at once.
            let stand_in: Vec<usize> = want.iter().copied().filter(|i| !self.base.contains_key(i) && !thumbs_wanted.contains(i)).collect();
            thumbs_wanted.splice(0..0, stand_in);
            thumbs_wanted.retain(|&i| i < self.pages.len());
            wanted.thumbs.extend(thumbs_wanted.iter().copied());
            wanted.thumbs_missing.extend(thumbs_wanted.iter().copied().filter(|i| !self.thumbs.contains_key(i)));
            self.req_thumb.retain(|k| thumbs_wanted.contains(k));
            for &i in &thumbs_wanted {
                if self.thumbs.get(&i).is_some_and(|t| t.flat != STALE) || self.req_thumb.contains(&i) || self.failed.contains(&i) {
                    continue;
                }
                let (scale, size) = crate::render::thumb_size(self.pages[i]);
                wanted.reqs.push(Req::Render { generation: self.generation, view: self.view_id, page: i, scale, origin: [0, 0], size, layer: Layer::Thumb, flat: Vec::new(), flat_key: 0 });
                self.req_thumb.insert(i);
            }
            if self.thumbs.len() > MAX_THUMBS {
                self.thumbs.retain(|k, _| thumbs_wanted.contains(k));
            }
        }
        let keep_tex: HashSet<usize> = want.iter().flat_map(|&i| i.saturating_sub(2)..=i + 2).collect();
        if !self.overview {
            self.base.retain(|k, _| keep_tex.contains(k));
        }
        // The worker drops requests for pages that left `keep`; forget them so they are re-sent.
        self.req_base.retain(|k, _| want.contains(k));

        // While zooming, a page already rendered keeps that render (scaled) until
        // zooming pauses: each half-octave passed would otherwise queue a whole-page
        // render, stale before it's done, ahead of the one wanted at the end.
        let zooming = now - self.last_view_change < 0.12;
        for &i in &want {
            if zooming && self.base.contains_key(&i) {
                continue;
            }
            let s = self.pages[i];
            let cap = MAX_BASE_PX / s.x.max(s.y);
            // Half-octave steps: at most 1.41x the pixels needed across (2x in all),
            // where whole octaves rendered up to 4x as many as the screen shows.
            let bucket = 2f32.powf((need.log2() * 2.0).ceil() / 2.0).max(0.125);
            let scale = bucket.min(cap);
            if self.failed.contains(&i) {
                continue;
            }
            let flat_key = self.flat_key(i, true);
            // A render without the flattened markups there are now is redone (and shown till then).
            let have = self.base.get(&i).filter(|t| t.flat == flat_key).map(|t| t.scale);
            if have != Some(scale) && self.req_base.get(&i) != Some(&scale) {
                let size = [(s.x * scale).round().max(1.0) as usize, (s.y * scale).round().max(1.0) as usize];
                wanted.reqs.push(Req::Render { generation: self.generation, view: self.view_id, page: i, scale, origin: [0, 0], size, layer: Layer::Base, flat: self.flat_on(i, true), flat_key });
                self.req_base.insert(i, scale);
            }
        }

        self.request_tiles(ctx, now, need, &vis, wanted);
    }

    /// Split screen on or off. The other pane starts as a second view of the
    /// shown document, where this one is; pick a tab while it's active to show
    /// another document there.
    fn toggle_split(&mut self) {
        if let Some(pane) = self.other.take() {
            self.forget_requests(pane.doc);
            self.active_left = true;
            return;
        }
        let view = View { id: self.new_view_id(), zoom: self.zoom, offset: self.offset, canvas: self.canvas, ..Default::default() };
        self.other = Some(Pane { doc: None, view, page: None });
        self.active_left = true;
    }

    /// Shows page `page` of the shown document in split screen's other pane,
    /// splitting the screen if need be (the active pane stays as it is).
    fn open_page_in_split(&mut self, page: usize) {
        if self.path.is_none() || page >= self.pages.len() {
            return;
        }
        match self.other.as_ref().map(|o| o.doc) {
            None => self.toggle_split(),
            Some(Some(_)) => self.reset_other_view(),
            Some(None) => {}
        }
        // The overview covers both panes: back to the sheets, to see it.
        self.overview = false;
        if let Some(o) = self.other.as_mut() {
            o.page = Some(page);
        }
    }

    /// Makes split screen's other pane the active one: keys, tools and the
    /// sidebar go to it. A gesture under way in this one is finished first.
    fn activate_other(&mut self) {
        let Some(mut pane) = self.other.take() else { return };
        if matches!(self.drag, Drag::Move { .. } | Drag::Handle { .. }) {
            self.end_drag();
        }
        self.commit_edit();
        self.drag = Drag::None;
        self.building = None;
        // Pages picked or dragged belong to the pane being left (maybe another document).
        self.page_sel.clear();
        self.page_drag = None;
        self.page_op = None;
        let tab = pane.doc.and_then(|g| self.tabs.iter().position(|t| t.parked.as_ref().is_some_and(|p| p.generation == g)));
        match tab.and_then(|k| self.tabs[k].parked.take().map(|p| (k, p))) {
            Some((k, mut p)) => {
                // Another document: the two trade places, this one into its tab.
                self.autosave();
                self.swap_doc(&mut p);
                self.swap_view(&mut p.view);
                pane.doc = Some(p.generation);
                // What was under way belongs to the document left: a calibration line, images
                // being placed, a run of nudges, a toolbar drag, the typing format.
                self.scale_win.target = None;
                self.scale_win.calib = None;
                self.queued_pictures.clear();
                self.picture_epoch += 1;
                self.last_nudge = (0.0, Vec::new());
                self.fill_pending = None;
                self.hatch_scale_pending = None;
                self.props_hover = None;
                self.props_checked = f64::NEG_INFINITY;
                self.edit_sel = None;
                self.typing = None;
                // Scale suggestions asked for but not back are asked again when it's shown.
                let found = &p.scale_found;
                p.scale_asked.retain(|pg| found.contains_key(pg));
                // Its thumbnails on their way are dropped (the sidebar shows the other
                // document now): asked for again when it's the active one.
                p.req_thumb.clear();
                self.tabs[self.cur_tab].parked = Some(p);
                self.cur_tab = k;
                self.set_title();
                if let Some(w) = &self.worker {
                    w.keep.lock().unwrap().search = self.find.id;
                }
                // A search cut short when this one was last left: carry on.
                if self.find.open && self.find.pending > 0 {
                    self.start_search();
                }
            }
            None => {
                pane.doc = None;
                self.swap_view(&mut pane.view);
            }
        }
        self.other = Some(pane);
        self.active_left = !self.active_left;
        self.sidebar_synced = None;
    }

    /// Split screen: makes the pane under `pos` the active one, for something
    /// dropped there (an image is placed on that pane's document).
    fn activate_pane_at(&mut self, pos: Pos2) {
        // Its view (with the place it was last drawn) is with its document when that's another.
        let other = self.with_other(|o| o.canvas).is_some_and(|r| r.contains(pos));
        if other && !self.canvas.contains(pos) && !self.overview {
            self.activate_other();
        }
    }

    /// Split screen's two panes, side by side (or the one view), in `ui`.
    fn panes(&mut self, ui: &mut Ui, now: f64) {
        let ctx = ui.ctx().clone();
        let full = ui.max_rect();
        // A turn of the wheel scrolls the pane it was turned over, until its smoothed scroll
        // has played out, wherever the pointer goes meanwhile (on to the other pane, say).
        // Zooming with the wheel (Ctrl, or the wheel alone when it zooms) eases out the same way.
        let (wheel, scrolling) = ui.input(|i| (i.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { .. })), i.smooth_scroll_delta != Vec2::ZERO || i.zoom_delta() != 1.0));
        if wheel || !scrolling {
            self.wheel_on = None;
        }
        self.wheel_turning = wheel || (self.wheel_turning && scrolling);
        self.pane_rects.clear();
        // Split screen: each pane's document named over it, and a button to swap them.
        let mid = self.split_x(full);
        let full = if self.other.is_some() {
            let bar = Rect::from_min_max(full.min, pos2(full.max.x, full.min.y + 22.0));
            self.split_bar(ui, bar, mid);
            Rect::from_min_max(pos2(full.min.x, bar.max.y), full.max)
        } else {
            full
        };
        // Split screen: the active pane and the other, each with an id by its side.
        let (left, right) = if self.other.is_some() {
            (Rect::from_min_max(full.min, pos2(mid - 1.0, full.max.y)), Some(Rect::from_min_max(pos2(mid + 1.0, full.min.y), full.max)))
        } else {
            (full, None)
        };
        // A tab dropped on a pane: that pane shows it.
        if let Some((i, at)) = self.tab_to_pane.take() {
            if let Some(right) = right {
                let other_rect = if self.active_left { right } else { left };
                self.drop_tab_on_pane(i, other_rect.contains(at));
            }
        }
        let pane_id = |left: bool| egui::Id::unique(("greenline-pane", left));
        // Where each pane takes the pointer: not on the divider's grip between them.
        let grip = |r: Rect| if right.is_none() { r } else if r.max.x <= mid { r.with_max_x(mid - SPLIT_GRIP) } else { r.with_min_x(mid + SPLIT_GRIP) };
        // A press in the other pane makes it the active one. Scrolling or zooming over it
        // moves its view and leaves it as it is (passing over it on the way to the sidebar,
        // say, changes nothing).
        if let Some(right) = right {
            let other_rect = if self.active_left { right } else { left };
            let r = ui.interact(grip(other_rect), pane_id(!self.active_left), Sense::click_and_drag());
            self.pane_rects.push(grip(other_rect));
            if wheel && r.hovered() {
                self.wheel_on = Some(!self.active_left);
            }
            if r.is_pointer_button_down_on() && matches!(self.drag, Drag::None | Drag::Ignore) {
                self.activate_other();
            } else {
                let (scroll, zoom, hover, now) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.pointer.hover_pos(), i.time));
                if zoom != 1.0 && r.hovered() && (!self.wheel_turning || self.wheel_on == Some(!self.active_left)) {
                    if let Some(h) = hover {
                        self.with_other(|o| o.zoom_at(zoom, h));
                    }
                } else if scroll != Vec2::ZERO && self.wheel_on == Some(!self.active_left) {
                    self.with_other(|o| o.scroll_by(scroll, now));
                }
            }
        }
        let rect = if self.active_left { left } else { right.unwrap_or(full) };
        if rect != self.canvas {
            self.canvas = rect;
        }
        // A new document fitted: not a move for the other side to follow.
        let fitted = self.fit_pending && !self.pages.is_empty() && rect.width() > 50.0;
        if fitted {
            self.fit_pending = false;
            self.fit_on_open();
        }
        let resp = ui.interact(grip(rect), pane_id(self.active_left), Sense::click_and_drag());
        self.pane_rects.push(grip(rect));
        if wheel && resp.hovered() {
            self.wheel_on = Some(self.active_left);
        }
        self.shortcuts(&ctx);
        self.canvas_input(ui, &resp);
        self.markup_menu(&resp);
        self.clamp_offset();
        self.sync_split(fitted);
        if self.zoom != self.view_key.0 {
            self.last_view_change = now;
        }
        self.view_key = (self.zoom, self.offset);
        self.paint(ui);
        if self.pages.is_empty() {
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, &self.status, FontId::proportional(18.0), ui.visuals().text_color());
            // Where to start, for someone new.
            let more = "Ctrl+N a new document   ·   Ctrl+K find any command   ·   F1 help   ·   Panels ⏷ ▸ Tool panel for buttons";
            ui.painter().text(rect.center() + vec2(0.0, 32.0), Align2::CENTER_CENTER, more, FontId::proportional(13.0), ui.visuals().weak_text_color());
        }
        if let Some(right) = right {
            let other_rect = if self.active_left { right } else { left };
            self.paint_other(ui, other_rect, now);
            // The active pane outlined, so it's clear where keys and tools go.
            let accent = crate::theme::accent(ui.visuals());
            ui.painter().rect_stroke(rect.shrink(1.0), 0.0, Stroke::new(2.0, accent), egui::StrokeKind::Inside);
            self.split_divider(ui, full, mid);
        }
        // Over the pages too: the bars and panes sit a little above the canvas.
        crate::theme::canvas_inset(ui.painter(), full, ui.visuals());
    }

    /// Where split screen divides `full` (the left pane's share, `split`, kept
    /// between 15% and 85% so neither pane goes).
    fn split_x(&self, full: Rect) -> f32 {
        (full.min.x + full.width() * self.split.clamp(SPLIT_MIN, 1.0 - SPLIT_MIN)).round()
    }

    /// The line between split screen's panes: dragged, it gives one more room;
    /// double-clicked, they're even again.
    fn split_divider(&mut self, ui: &mut Ui, full: Rect, mid: f32) {
        let grip = Rect::from_x_y_ranges(mid - SPLIT_GRIP..=mid + SPLIT_GRIP, full.y_range());
        let r = ui.interact(grip, egui::Id::unique("greenline-split-divider"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal).on_hover_text("Drag to give one side more room · double-click to split evenly");
        if r.double_clicked() {
            self.split = 0.5;
        } else if r.dragged() {
            if let Some(p) = r.interact_pointer_pos() {
                self.split = ((p.x - full.min.x) / full.width().max(1.0)).clamp(SPLIT_MIN, 1.0 - SPLIT_MIN);
            }
        }
        let color = if r.hovered() || r.dragged() { crate::theme::accent(ui.visuals()) } else { ui.visuals().widgets.noninteractive.bg_stroke.color };
        ui.painter().line_segment([pos2(mid, full.min.y), pos2(mid, full.max.y)], Stroke::new(if r.hovered() || r.dragged() { 3.0 } else { 2.0 }, color));
    }

    /// The strip over a split screen: each pane's document by its left edge,
    /// and ⇄ between them to swap the two sides.
    fn split_bar(&mut self, ui: &mut Ui, bar: Rect, mid: f32) {
        let mine = self.file_name();
        let other = self.with_other(|a| a.file_name()).unwrap_or_default();
        let (left_name, right_name) = if self.active_left { (mine, other) } else { (other, mine) };
        ui.painter_at(bar).rect_filled(bar, 0.0, ui.visuals().panel_fill);
        let accent = crate::theme::accent(ui.visuals());
        let weak = ui.visuals().weak_text_color();
        let font = FontId::proportional(12.5);
        let halves = [(bar.min.x + 8.0, mid - 22.0, left_name, self.active_left), (mid + 26.0, bar.max.x - 4.0, right_name, !self.active_left)];
        for (x0, x1, name, active) in halves {
            let p = ui.painter_at(Rect::from_x_y_ranges(x0..=x1, bar.y_range()));
            p.text(pos2(x0, bar.center().y), Align2::LEFT_CENTER, name, font.clone(), if active { accent } else { weak });
        }
        // Right-click: whether the two sides scroll together.
        let menu = ui.interact(bar, egui::Id::unique("greenline-split-bar"), Sense::click());
        let hint = format!("Right-click: scroll the two sides together (now: {})", self.prefs.split_sync.name());
        menu.on_hover_text(hint).context_menu(|ui| self.sync_menu(ui));
        let b = Rect::from_center_size(pos2(mid, bar.center().y), vec2(36.0, 20.0));
        let r = ui.put(b, egui::Button::new("⇄").small()).on_hover_text("Swap the two sides (or drag a tab onto a side to show it there)");
        if r.clicked() {
            self.active_left = !self.active_left;
            // Each document keeps the room it was given.
            self.split = 1.0 - self.split;
        }
    }

    /// Off / Same page / Same view, for split screen's two sides.
    fn sync_menu(&mut self, ui: &mut Ui) {
        ui.label(egui::RichText::new("Scroll the two sides together").weak());
        for m in SplitSync::ALL {
            if ui.radio(self.prefs.split_sync == m, m.name()).clicked() {
                self.set_split_sync(m);
                ui.close();
            }
        }
    }

    fn set_split_sync(&mut self, m: SplitSync) {
        self.prefs.split_sync = m;
        self.prefs_dirty = true;
        self.sync_seen = None;
        self.status = match m {
            SplitSync::Off => "Split screen: each side scrolls on its own".into(),
            SplitSync::Page => "Split screen: both sides go to the same page".into(),
            SplitSync::View => "Split screen: both sides show the same page, place and zoom".into(),
        };
    }

    /// Where this view looks, from its page: the page at the top (`top_page`), the view's
    /// corner from that page's corner (document points), and the zoom.
    fn view_anchor(&self) -> Option<(usize, Vec2, f32)> {
        if self.pages.is_empty() {
            return None;
        }
        let i = self.top_page();
        Some((i, self.offset - self.page_doc_rect(i).min.to_vec2(), self.zoom))
    }

    /// The page at the top of the view: the one `goto_page` brings there (the
    /// page in the middle can be the next, with short landscape sheets), read a
    /// quarter of the way down so a nudge either way doesn't change it.
    fn top_page(&self) -> usize {
        // No further down than halfway into a page, for pages short beside the view.
        let quarter = self.canvas.height() / self.zoom / 4.0;
        let n = self.pages.len().min(self.page_y.len());
        (0..n).find(|&i| self.page_y[i] + self.pages[i].y > self.offset.y + quarter.min(self.pages[i].y / 2.0).max(GAP)).unwrap_or(n.saturating_sub(1))
    }

    /// Brings this view to `anchor` (from the other side): to the same page,
    /// or with `view` to the same place on it at the same zoom.
    fn follow_anchor(&mut self, (i, d, zoom): (usize, Vec2, f32), view: bool) {
        if self.pages.is_empty() {
            return;
        }
        // Fewer pages here: as far as it goes.
        let i = i.min(self.pages.len() - 1);
        if view {
            self.zoom = zoom;
            self.offset = self.page_doc_rect(i).min.to_vec2() + d;
            self.clamp_offset();
        } else if self.top_page() != i {
            self.goto_page(i);
            self.clamp_offset();
        }
    }

    /// Split screen scrolling together: whichever side moved since the last
    /// frame leads, and the other follows (`Prefs::split_sync`). Nothing moves
    /// when a side is made active, shows another document or page tab, or is
    /// resized, or when `fitted` (this side fitted to a document just opened):
    /// only scrolling and zooming lead, or turning it on (the active side
    /// leads). Same page follows only a side whose own top page changed.
    fn sync_split(&mut self, fitted: bool) {
        let mode = self.prefs.split_sync;
        // The overview (over both sides) leaves where they were as they were.
        if self.overview {
            return;
        }
        if mode == SplitSync::Off || self.other.is_none() {
            self.sync_seen = None;
            return;
        }
        let key = (self.active_left, self.generation, self.other.as_ref().and_then(|o| o.doc), self.view_id, self.canvas.size());
        let Some((theirs, their_page)) = self.with_other(|a| ((a.zoom, a.offset), a.top_page())) else { return };
        let (mine, my_page) = ((self.zoom, self.offset), self.top_page());
        let view = mode == SplitSync::View;
        // Which side leads: `Some(true)` the other.
        let lead = match self.sync_seen {
            None => Some(false),
            Some(seen) if seen.key != key => None,
            Some(seen) => {
                let moved = |now: (f32, Vec2), page: usize, k: usize| if view { now != seen.views[k] } else { page != seen.pages[k] };
                if moved(mine, my_page, 0) && !fitted {
                    Some(false)
                } else if mine == seen.views[0] && moved(theirs, their_page, 1) {
                    Some(true)
                } else {
                    None
                }
            }
        };
        if let Some(other_leads) = lead {
            let anchor = if other_leads { self.with_other(|a| a.view_anchor()).flatten() } else { self.view_anchor() };
            if let Some(anchor) = anchor {
                if other_leads {
                    self.follow_anchor(anchor, view);
                } else {
                    self.with_other(|a| a.follow_anchor(anchor, view));
                }
            }
        }
        let (theirs, their_page) = self.with_other(|a| ((a.zoom, a.offset), a.top_page())).unwrap_or((theirs, their_page));
        self.sync_seen = Some(SyncSeen { key, views: [(self.zoom, self.offset), theirs], pages: [self.top_page(), their_page] });
    }

    /// The other side's view changed without anyone scrolling it (fitted, sent
    /// to a page, kept in bounds as it's resized): not a move for this side to follow.
    fn sync_absorb_other(&mut self, now: (f32, Vec2), page: usize) {
        if let Some(seen) = self.sync_seen.as_mut() {
            seen.views[1] = now;
            seen.pages[1] = page;
        }
    }

    /// A tab dropped on a side of split screen (`on_other`: the side not active) shows there.
    /// One already showing on the other side trades places with it.
    fn drop_tab_on_pane(&mut self, i: usize, on_other: bool) {
        if i >= self.tabs.len() {
            return;
        }
        // The tab whose document the other side shows (not another view of it, a page tab:
        // that one goes where its document is, taking that side's view as switching to it does).
        let shown_here = i == self.cur_tab;
        let shown_there = self.tabs[i].parked.as_ref().is_some_and(|p| self.other.as_ref().is_some_and(|o| o.doc == Some(p.generation)));
        if shown_here || shown_there {
            if shown_here == on_other {
                self.active_left = !self.active_left;
            }
            return;
        }
        if on_other {
            self.activate_other();
        }
        self.switch_tab(i);
    }

    /// Draws split screen's other pane into `r`, and keeps its view in bounds.
    fn paint_other(&mut self, ui: &mut Ui, r: Rect, now: f64) {
        let page = self.other.as_mut().and_then(|o| o.page.take());
        self.with_other(|app| {
            app.inactive = true;
            app.canvas = r;
            if app.fit_pending && !app.pages.is_empty() && r.width() > 50.0 {
                app.fit_pending = false;
                app.fit_on_open();
            }
            if let Some(i) = page {
                app.goto_page(i);
            }
            app.clamp_offset();
            if app.zoom != app.view_key.0 {
                app.last_view_change = now;
            }
            app.view_key = (app.zoom, app.offset);
            app.paint(ui);
            app.inactive = false;
        });
        if let Some((v, p)) = self.with_other(|a| ((a.zoom, a.offset), a.top_page())) {
            self.sync_absorb_other(v, p);
        }
    }

    /// The document now shown is being left for another tab: with the screen
    /// split on one document, the other pane keeps showing it, where it was.
    fn leaving_shown_doc(&mut self, parked: &mut Parked) {
        if let Some(pane) = self.other.as_mut().filter(|p| p.doc.is_none()) {
            std::mem::swap(&mut parked.view, &mut pane.view);
            pane.doc = Some(parked.generation);
        }
    }

    /// Runs `f` with split screen's other pane swapped in as the shown one (its
    /// view, and its document if another tab's), then swaps back. Nothing if
    /// the screen isn't split.
    fn with_other<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        let mut pane = self.other.take()?;
        // The overview is the active pane's; the other keeps its sheets meanwhile.
        let overview = std::mem::replace(&mut self.overview, false);
        let tab = pane.doc.and_then(|g| self.tabs.iter().position(|t| t.parked.as_ref().is_some_and(|p| p.generation == g)));
        let r = match tab.and_then(|k| self.tabs[k].parked.take().map(|p| (k, p))) {
            Some((k, mut p)) => {
                self.swap_doc(&mut p);
                self.swap_view(&mut p.view);
                let r = f(self);
                self.swap_view(&mut p.view);
                self.swap_doc(&mut p);
                self.tabs[k].parked = Some(p);
                r
            }
            None => {
                // Its tab has gone: it shows the shown document.
                pane.doc = None;
                self.swap_view(&mut pane.view);
                let r = f(self);
                self.swap_view(&mut pane.view);
                r
            }
        };
        self.other = Some(pane);
        self.overview = overview;
        Some(r)
    }

    /// Sharp tiles over the view (and a ring round it) where the whole-page
    /// render is coarser than the screen, nearest the middle first. Panning
    /// keeps the tiles already made and asks only for new ones as they come
    /// into view; a new zoom waits until zooming pauses, the old tiles shown
    /// until the new ones cover the view.
    fn request_tiles(&mut self, ctx: &egui::Context, now: f64, need: f32, vis: &[usize], out: &mut Wanted) {
        let bits = need.to_bits();
        let zooming = now - self.last_view_change < 0.12;
        let wanted = self.wanted_tiles(need, vis);
        let keys: HashSet<TileKey> = wanted.iter().map(|t| t.0).collect();
        out.tiles.extend(keys.iter().map(|k| (self.view_id, k.0, k.1)));
        // Forget requests the worker will drop, so they're asked for again if wanted later.
        self.req_patch.retain(|k, _| keys.contains(k));
        // Tiles at another scale stay only while those at this one don't yet cover the view.
        let covered = wanted.iter().filter(|t| t.3).all(|t| self.patch.contains_key(&t.0));
        let shown: HashSet<usize> = vis.iter().copied().collect();
        self.patch.retain(|k, _| if k.2 == bits { keys.contains(k) } else { !covered && shown.contains(&k.0) });
        if self.patch.len() > MAX_TILES {
            let mut old: Vec<TileKey> = self.patch.keys().filter(|k| k.2 != bits || !keys.contains(k)).copied().collect();
            old.truncate(self.patch.len() - MAX_TILES);
            for k in old {
                self.patch.remove(&k);
            }
        }
        if zooming {
            ctx.request_repaint_after(std::time::Duration::from_millis(130));
            return;
        }
        for (key, size, _, _) in wanted {
            let flat_key = self.flat_key(key.0, true);
            if self.patch.get(&key).is_none_or(|t| t.flat != flat_key) && !self.req_patch.contains_key(&key) {
                out.reqs.push(Req::Render { generation: self.generation, view: self.view_id, page: key.0, scale: need, origin: key.1, size, layer: Layer::Patch, flat: self.flat_on(key.0, true), flat_key });
                self.req_patch.insert(key, need);
            }
        }
    }

    /// Tiles to show the view at `need` px/pt on pages `vis`, nearest the middle
    /// first: each one's key, pixel size, distance from the view's middle, and
    /// whether it's in view (the rest are a ring round it, for panning into).
    /// None where a page's whole-page render is already sharp enough.
    fn wanted_tiles(&self, need: f32, vis: &[usize]) -> Vec<(TileKey, [usize; 2], f32, bool)> {
        let bits = need.to_bits();
        let view = Rect::from_min_size(self.offset.to_pos2(), self.canvas.size() / self.zoom);
        let ring = TILE_PX as f32 / need;
        let mut wanted: Vec<(TileKey, [usize; 2], f32, bool)> = Vec::new();
        if self.overview {
            return wanted;
        }
        for &i in vis {
            let base_scale = self.base.get(&i).map(|t| t.scale).unwrap_or(0.0);
            if base_scale >= need * 0.98 || self.failed.contains(&i) {
                continue;
            }
            let pr = self.page_doc_rect(i);
            let local = view.expand(ring).intersect(pr).translate(-pr.min.to_vec2());
            if local.width() <= 0.0 || local.height() <= 0.0 {
                continue;
            }
            let full = [(pr.width() * need).round() as i32, (pr.height() * need).round() as i32];
            let t = TILE_PX as f32;
            let (x0, y0) = ((local.min.x * need / t).floor() as i32, (local.min.y * need / t).floor() as i32);
            let (x1, y1) = ((local.max.x * need / t).ceil() as i32, (local.max.y * need / t).ceil() as i32);
            for ty in y0.max(0)..y1 {
                for tx in x0.max(0)..x1 {
                    let origin = [tx * TILE_PX, ty * TILE_PX];
                    let size = [(full[0] - origin[0]).min(TILE_PX), (full[1] - origin[1]).min(TILE_PX)];
                    if size[0] <= 0 || size[1] <= 0 {
                        continue;
                    }
                    let doc = Rect::from_min_size(pr.min + vec2(origin[0] as f32, origin[1] as f32) / need, vec2(size[0] as f32, size[1] as f32) / need);
                    let dist = (doc.center() - view.center()).length();
                    wanted.push(((i, origin, bits), [size[0] as usize, size[1] as usize], dist, doc.intersects(view)));
                }
            }
        }
        wanted.sort_by(|a, b| a.2.total_cmp(&b.2));
        wanted
    }

    // -----------------------------------------------------------------------
    // Annotation editing

    /// The value form field `f` shows: typed here, or the file's own.
    fn field_value(&self, f: &FormField) -> String {
        self.fields.get(&f.name).cloned().unwrap_or_else(|| f.value.clone())
    }

    /// The form field that can be filled in under `p` on `page` (the smallest, if they overlap).
    fn field_at(&self, page: usize, p: Pos2) -> Option<usize> {
        let area = |r: Rect| r.width() * r.height();
        (0..self.form.len()).filter(|&i| self.form[i].page == page && !self.form[i].read_only && self.form[i].rect.contains(p)).min_by(|&a, &b| area(self.form[a].rect).total_cmp(&area(self.form[b].rect)))
    }

    /// Form field `i` clicked: a box ticks or clears, a button is chosen, text
    /// and lists open to be filled in.
    fn use_field(&mut self, i: usize) {
        let Some(f) = self.form.get(i).cloned() else { return };
        match &f.kind {
            forms::Kind::Check => {
                let on = f.on.clone().unwrap_or_else(|| "Yes".into());
                let v = if self.field_value(&f) == on { forms::OFF.to_string() } else { on };
                self.set_field(&f.name, v);
            }
            forms::Kind::Radio => {
                if let Some(on) = f.on.clone() {
                    self.set_field(&f.name, on);
                }
            }
            forms::Kind::Text { .. } | forms::Kind::Choice { .. } => {
                if self.read_only {
                    self.toast(format!("Not filled in: {}", self.read_only_why));
                    return;
                }
                self.field_edit = Some(FieldEdit { at: i, text: self.field_value(&f), focus: true });
            }
        }
    }

    /// Keeps what's typed into the form field being filled in.
    fn commit_field_edit(&mut self) {
        let Some(e) = self.field_edit.take() else { return };
        if let Some(name) = self.form.get(e.at).map(|f| f.name.clone()) {
            self.set_field(&name, e.text);
        }
    }

    /// Gives form field `name` value `v` (one undo step) and shows the pages with it.
    fn set_field(&mut self, name: &str, v: String) {
        // Properties typed in go on their markups first (the refill makes a new generation).
        self.commit_info();
        if self.read_only {
            self.toast(format!("Not filled in: {}", self.read_only_why));
            return;
        }
        let Some(own) = self.form.iter().find(|f| f.name == name && !f.read_only).map(|f| f.value.clone()) else { return };
        if self.fields.get(name).unwrap_or(&own) == &v {
            return;
        }
        self.undo.push((self.annots.clone(), self.scales.clone(), None, Some(self.fields.clone())));
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        // The file's own value needs no keeping.
        if v == own {
            self.fields.remove(name);
        } else {
            self.fields.insert(name.to_string(), v);
        }
        self.changed();
        self.refill();
    }

    /// Opens the document again with the form values as they are now (a new
    /// generation, as for pages arranged anew); the pages showing fields are
    /// rendered again, shown as they were until then.
    fn refill(&mut self) {
        if self.path.is_none() || self.pages.is_empty() {
            return;
        }
        let (layout, sizes) = (self.layout_now(), self.pages.clone());
        let taken = self.set_layout(layout, sizes);
        self.put_back_proposals(taken);
        let pages: HashSet<usize> = self.form.iter().map(|f| f.page).collect();
        for (p, t) in self.base.iter_mut() {
            if pages.contains(p) {
                t.flat = STALE;
            }
        }
        // Thumbnails too: shown until their pages' new ones come.
        for (p, t) in self.thumbs.iter_mut() {
            if pages.contains(p) {
                t.flat = STALE;
            }
        }
        for (k, t) in self.patch.iter_mut() {
            if pages.contains(&k.0) {
                t.flat = STALE;
            }
        }
        if let Some(o) = self.other.as_mut().filter(|o| o.doc.is_none()) {
            for (p, t) in o.view.base.iter_mut() {
                if pages.contains(p) {
                    t.flat = STALE;
                }
            }
            for (k, t) in o.view.patch.iter_mut() {
                if pages.contains(&k.0) {
                    t.flat = STALE;
                }
            }
        }
    }

    /// The text or list field being filled in, over its place on the sheet.
    /// Enter, Tab or a click elsewhere keeps what's typed (Tab goes on to the
    /// next field); Esc leaves it as it was.
    fn field_editor(&mut self, ctx: &egui::Context) {
        let Some(e) = self.field_edit.as_mut() else { return };
        let Some(f) = self.form.get(e.at).cloned() else {
            self.field_edit = None;
            return;
        };
        let focus = std::mem::take(&mut e.focus);
        let mut text = e.text.clone();
        let at = e.at;
        let r = Rect::from_two_pos(self.page_to_screen(f.page, f.rect.min), self.page_to_screen(f.page, f.rect.max));
        let single = !matches!(f.kind, forms::Kind::Text { multiline: true, .. });
        let fs = if single { (r.height() * 0.6).clamp(10.0, 16.0) } else { 13.0 };
        let accent = SEL;
        // Some(true): keep it; Some(false): as it was. And whether to go on to the next.
        let mut done: Option<bool> = None;
        let mut next = false;
        let area = egui::Area::new(egui::Id::unique("greenline-field"))
            .fixed_pos(r.left_top())
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::NONE.fill(ui.visuals().extreme_bg_color).stroke(Stroke::new(1.5, accent)).corner_radius(2.0).inner_margin(egui::Margin::symmetric(3, 2)).show(ui, |ui| {
                    let w = (r.width() - 6.0).max(80.0);
                    ui.set_min_width(w);
                    ui.set_max_width(w.max(160.0));
                    let edit = |ui: &mut Ui, text: &mut String, max_len: Option<usize>, password: bool, multiline: bool| {
                        let te = if multiline { egui::TextEdit::multiline(text).desired_rows(((r.height() / 18.0) as usize).clamp(2, 8)) } else { egui::TextEdit::singleline(text) };
                        te.id(egui::Id::unique(("greenline-field", at)))
                            .desired_width(w)
                            .password(password)
                            .char_limit(max_len.unwrap_or(usize::MAX))
                            .font(FontId::proportional(fs))
                            .frame(egui::Frame::NONE)
                            .show(ui)
                            .response
                    };
                    match &f.kind {
                        forms::Kind::Text { multiline, max_len, password } => {
                            let resp = edit(ui, &mut text, *max_len, *password, *multiline);
                            if focus {
                                resp.request_focus();
                            }
                            if resp.lost_focus() {
                                let (tab, esc) = ui.input(|i| (i.key_pressed(Key::Tab), i.key_pressed(Key::Escape)));
                                done = Some(!esc);
                                next = tab && !esc;
                            }
                        }
                        forms::Kind::Choice { options, editable, .. } => {
                            if *editable {
                                let resp = edit(ui, &mut text, None, false, false);
                                if focus {
                                    resp.request_focus();
                                }
                                if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Tab)) {
                                    done = Some(true);
                                    next = ui.input(|i| i.key_pressed(Key::Tab));
                                }
                                ui.separator();
                            }
                            egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                                for (value, label) in options {
                                    let label = if label.is_empty() { value } else { label };
                                    if ui.selectable_label(text == *value, label.as_str()).clicked() {
                                        text = value.clone();
                                        done = Some(true);
                                    }
                                }
                            });
                        }
                        _ => done = Some(false),
                    }
                });
            });
        if done.is_none() {
            // Esc on a list (nothing has the keyboard), or a click elsewhere.
            let (esc, pressed, at_pointer) = ctx.input(|i| (i.key_pressed(Key::Escape), i.pointer.any_pressed(), i.pointer.interact_pos()));
            if esc {
                done = Some(false);
            } else if pressed && at_pointer.is_some_and(|p| !area.response.rect.contains(p)) {
                done = Some(true);
            }
        }
        match done {
            None => {
                if let Some(e) = self.field_edit.as_mut() {
                    e.text = text;
                }
            }
            Some(keep) => {
                self.field_edit = None;
                if keep {
                    self.set_field(&f.name, text);
                }
                if next {
                    // The next field in the file's order that takes typing.
                    let n = self.form.len();
                    let typed = |g: &FormField| !g.read_only && matches!(g.kind, forms::Kind::Text { .. } | forms::Kind::Choice { .. });
                    if let Some(j) = (1..n).map(|k| (at + k) % n).find(|&j| typed(&self.form[j]) && self.form[j].name != f.name) {
                        let g = self.form[j].clone();
                        self.goto_rect(g.page, g.rect);
                        self.field_edit = Some(FieldEdit { at: j, text: self.field_value(&g), focus: true });
                    }
                }
            }
        }
    }

    fn snapshot(&mut self) {
        self.undo.push((self.annots.clone(), self.scales.clone(), None, None));
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn changed(&mut self) {
        self.dirty = true;
    }

    fn color(&self) -> Rgb {
        *self.tool_color.get(&self.tool).unwrap_or(&COLORS[0].0)
    }

    /// The fill chosen for the current tool, if one was (`Some(None)`: none).
    fn tool_fill(&self) -> Option<Option<Fill>> {
        self.tool_fill.get(&self.tool).map(|c| c.map(|color| Fill { color, alpha: self.fill_alpha }))
    }

    /// Gives a new markup the current tool's look.
    fn apply_style(&self, a: &mut Annot) {
        if let Some(f) = self.tool_fill().filter(|_| a.fillable()) {
            a.set_fill(f);
        }
        if a.takes_line_type() {
            a.style.line = self.tool_line.get(&self.tool).cloned();
        }
        if a.hatchable() {
            a.style.hatch = self.tool_hatch.get(&self.tool).cloned();
        }
        if a.takes_end() {
            a.style.end = self.tool_end.get(&self.tool).copied().unwrap_or_default();
        }
        if a.text_size().is_some() && !matches!(a.kind, Kind::Measure { .. }) {
            [a.style.bold, a.style.italic, a.style.underline] = self.text_format;
            (a.style.align, a.style.valign) = self.text_align;
        }
    }

    /// The bold / italic / underline the toolbar shows: the note being typed or
    /// the lead selected one, else what new notes get.
    fn shown_format(&self) -> [bool; 3] {
        if let Some(a) = self.editing.and_then(|id| self.find(id)) {
            let fmts = a.style.fmts(text_of(a).chars().count());
            return match self.edit_sel.clone() {
                // Words selected: what all of them have.
                Some(r) if r.start < r.end && r.end <= fmts.len() => [0, 1, 2].map(|w| fmts[r.clone()].iter().all(|f| f.get(w))),
                // Otherwise what typing would give.
                r => {
                    let at = r.map_or(fmts.len(), |r| r.start);
                    let f = self.typing.unwrap_or_else(|| if at > 0 { fmts.get(at - 1).copied().unwrap_or(a.style.whole()) } else { fmts.first().copied().unwrap_or(a.style.whole()) });
                    [f.bold, f.italic, f.underline]
                }
            };
        }
        let note = self.selected.iter().rev().copied().find(|&id| self.find(id).is_some_and(|a| matches!(a.kind, Kind::Callout { .. } | Kind::Text { .. })));
        match note.and_then(|id| self.find(id)) {
            Some(a) => [a.style.bold, a.style.italic, a.style.underline],
            None => self.text_format,
        }
    }

    /// Turns bold (0), italic (1) or underline (2) on or off for new notes and the
    /// selected or edited ones, as the toolbar shows it.
    fn toggle_format(&mut self, which: usize) {
        let on = !self.shown_format()[which];
        if let Some(id) = self.editing {
            // While typing: the words selected, or else what's typed next. The
            // edit (begun with its own undo step) takes the change with it.
            let sel = self.edit_sel.clone();
            let typing = self.typing;
            if let Some(a) = self.find_mut(id) {
                let mut fmts = a.style.fmts(text_of(a).chars().count());
                match sel {
                    Some(r) if r.start < r.end && r.end <= fmts.len() => {
                        fmts[r].iter_mut().for_each(|f| f.set(which, on));
                        a.style.set_fmts(&fmts);
                        self.changed();
                    }
                    r => {
                        let at = r.map_or(fmts.len(), |r| r.start);
                        let mut f = typing.unwrap_or_else(|| if at > 0 { fmts[at - 1] } else { fmts.first().copied().unwrap_or(a.style.whole()) });
                        f.set(which, on);
                        if fmts.is_empty() {
                            // Nothing typed yet: the note's own flags.
                            a.style.set_fmts(&[f]);
                        }
                        self.typing = Some(f);
                    }
                }
            }
            // A click on B / I / U mustn't end the typing.
            self.edit_needs_focus = true;
            return;
        }
        self.text_format[which] = on;
        let ids = self.selected.clone();
        let notes = |a: &Annot| ids.contains(&a.id) && !a.style.locked && matches!(a.kind, Kind::Callout { .. } | Kind::Text { .. });
        if self.annots.iter().any(notes) {
            self.snapshot();
            for a in self.annots.iter_mut().filter(|a| notes(a)) {
                // The whole note, keeping each word's other formatting.
                let mut fmts = a.style.fmts(a.text().chars().count());
                if fmts.is_empty() {
                    let mut f = a.style.whole();
                    f.set(which, on);
                    a.style.set_fmts(&[f]);
                } else {
                    fmts.iter_mut().for_each(|f| f.set(which, on));
                    a.style.set_fmts(&fmts);
                }
                // Bold text is wider: refit the box from the width it wraps at.
                if which == 0 {
                    a.widen_for_edit();
                    a.fit_box_w();
                }
            }
            self.changed();
        }
    }

    fn set_line_type(&mut self, lt: Option<Arc<LineType>>) {
        if self.tool != Tool::Select {
            match &lt {
                Some(l) => self.tool_line.insert(self.tool, l.clone()),
                None => self.tool_line.remove(&self.tool),
            };
        }
        if self.annots.iter().any(|a| self.selected.contains(&a.id) && a.takes_line_type()) {
            self.edit_selected(|a| {
                if a.takes_line_type() {
                    a.style.line = lt.clone();
                }
            });
        }
    }

    /// A callout's or arrow's end: the selected ones', and the tool's for new ones.
    fn set_end(&mut self, end: annot::End) {
        if self.tool != Tool::Select {
            self.tool_end.insert(self.tool, end);
        }
        if self.annots.iter().any(|a| self.selected.contains(&a.id) && a.takes_end()) {
            self.edit_selected(|a| {
                if a.takes_end() {
                    a.style.end = end;
                }
            });
        }
    }

    /// The end the toolbar shows, and whether to show it at all: for a
    /// selected callout or arrow, or while drawing one.
    fn shown_end(&self) -> Option<annot::End> {
        match self.selected.iter().rev().filter_map(|&id| self.find(id)).find(|a| a.takes_end()) {
            Some(a) => Some(a.style.end),
            None if matches!(self.tool, Tool::Callout | Tool::Arrow) => Some(self.tool_end.get(&self.tool).copied().unwrap_or_default()),
            None => None,
        }
    }

    /// The end button beside the line type: a sample of the end; opens the list.
    fn end_button(&mut self, ui: &mut Ui) {
        let Some(shown) = self.shown_end() else { return };
        let ink = ui.visuals().strong_text_color();
        let (rect, resp) = ui.allocate_exact_size(vec2(34.0, 18.0), Sense::click());
        paint_end_sample(ui.painter(), rect.shrink2(vec2(4.0, 0.0)), shown, ink);
        if resp.hovered() {
            ui.painter().rect_stroke(rect, 3.0, Stroke::new(1.0, ui.visuals().widgets.hovered.bg_stroke.color), egui::StrokeKind::Inside);
        }
        let resp = resp.on_hover_text(format!("Arrow end: {}", shown.name()));
        egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            for end in annot::End::ALL {
                let picked = ui
                    .horizontal(|ui| {
                        let (r, sample) = ui.allocate_exact_size(vec2(60.0, 18.0), Sense::click());
                        paint_end_sample(ui.painter(), r.shrink2(vec2(4.0, 0.0)), end, ink);
                        sample_hover(ui, &sample);
                        ui.selectable_label(end == shown, end.name()).clicked() || sample.clicked()
                    })
                    .inner;
                if picked {
                    self.set_end(end);
                    ui.close();
                }
            }
        });
    }

    /// The line type the toolbar shows: the lead selected markup's, else the tool's.
    fn shown_line_type(&self) -> Option<Arc<LineType>> {
        match self.selected.iter().rev().filter_map(|&id| self.find(id)).find(|a| a.takes_line_type()) {
            Some(a) => a.style.line.clone(),
            None => self.tool_line.get(&self.tool).cloned(),
        }
    }

    fn set_hatch(&mut self, h: Option<HatchFill>) {
        if self.tool != Tool::Select {
            match &h {
                Some(h) => self.tool_hatch.insert(self.tool, h.clone()),
                None => self.tool_hatch.remove(&self.tool),
            };
        }
        if self.annots.iter().any(|a| self.selected.contains(&a.id) && a.hatchable()) {
            self.edit_selected(|a| {
                if a.hatchable() {
                    a.style.hatch = h.clone();
                }
            });
        }
    }

    fn shown_hatch(&self) -> Option<HatchFill> {
        match self.selected.iter().rev().filter_map(|&id| self.find(id)).find(|a| a.hatchable()) {
            Some(a) => a.style.hatch.clone(),
            None => self.tool_hatch.get(&self.tool).cloned(),
        }
    }

    /// A markup drawn with the current tool, for previews.
    fn sketch(&self, page: usize, color: Rgb, kind: Kind) -> Annot {
        let mut a = Annot { id: 0, page, color, width: self.width, kind, wrap_w: None, group: None, info: Default::default(), style: Style::default() };
        self.apply_style(&mut a);
        a
    }

    fn add(&mut self, page: usize, kind: Kind) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let mut a = Annot { id, page, color: self.color(), width: self.width, kind, wrap_w: None, group: None, info: Default::default(), style: Style::default() };
        self.apply_style(&mut a);
        self.annots.push(a);
        self.changed();
        id
    }

    fn find(&self, id: u64) -> Option<&Annot> {
        self.annots.iter().find(|a| a.id == id)
    }

    fn find_mut(&mut self, id: u64) -> Option<&mut Annot> {
        self.annots.iter_mut().find(|a| a.id == id)
    }

    fn start_edit(&mut self, id: u64) {
        if self.is_locked(id) {
            self.selected = vec![id];
            self.say_locked();
            return;
        }
        // A new note gets room to type in; one with text keeps its box as it is
        // (clicking into it mustn't make it jump wider), and wraps in it.
        if let Some(a) = self.find_mut(id).filter(|a| a.text().is_empty()) {
            a.widen_for_edit();
        }
        self.edit_sel = None;
        self.typing = None;
        self.editing = Some(id);
        self.edit_needs_focus = true;
        self.selected = vec![id];
    }

    /// Ends any typing under way: a note, a dimension's value, a form field.
    /// (Called before the document is saved, parked or closed, and before undo.)
    fn commit_edit(&mut self) {
        self.commit_info();
        self.commit_dim_edit();
        self.commit_field_edit();
        if let Some(id) = self.editing.take() {
            if self.find(id).is_some_and(|a| text_of(a).trim().is_empty()) {
                self.annots.retain(|a| a.id != id);
                self.selected.retain(|&s| s != id);
            } else if let Some(a) = self.find_mut(id) {
                a.fit_box_w();
            }
            self.changed();
        }
    }

    fn hit(&self, page: usize, p: Pos2) -> Option<u64> {
        let tol = HIT_PX / self.zoom;
        // The box round a markup first: only the few near the pointer are measured.
        // Flattened ones are part of the sheet: picked from the markup list only.
        let mut hits = self.annots.iter().rev().filter(|a| a.page == page && !a.style.flat && a.bounds().expand(tol).contains(p) && a.distance(p) <= tol);
        // Prefer a selected one, then topmost.
        hits.clone().find(|a| self.selected.contains(&a.id)).or_else(|| hits.next()).map(|a| a.id)
    }

    /// The selected markup when exactly one is selected (handles, text editing).
    fn sole(&self) -> Option<&Annot> {
        match self.selected[..] {
            [id] => self.find(id),
            _ => None,
        }
    }

    /// The most recently selected markup that still exists.
    fn lead(&self) -> Option<&Annot> {
        self.selected.iter().rev().find_map(|&id| self.find(id))
    }

    fn lead_text_size(&self) -> Option<f32> {
        self.selected.iter().rev().filter_map(|&id| self.find(id)).find_map(label_size)
    }

    fn toggle_selected(&mut self, id: u64) {
        if self.selected.contains(&id) {
            self.selected.retain(|&s| s != id);
        } else {
            self.selected.push(id);
        }
    }

    /// `id` plus, unless `single`, the rest of its group on its page.
    fn with_group(&self, id: u64, single: bool) -> Vec<u64> {
        match self.find(id) {
            Some(a) if !single && a.group.is_some() => {
                // A break line's erased area comes with it (the one flattened thing grouped with a markup).
                self.annots.iter().filter(|b| b.page == a.page && b.group == a.group && (b.style.flat == a.style.flat || (b.style.erase && !a.style.flat))).map(|b| b.id).collect()
            }
            Some(_) => vec![id],
            None => vec![],
        }
    }

    /// A page's characters, in: kept (a few pages' worth), and no longer on their way.
    fn took_chars(&mut self, generation: u64, page: usize, chars: Arc<Vec<(char, Rect)>>) {
        if self.page_chars.len() > 64 {
            self.page_chars.clear();
        }
        self.chars_asked.remove(&(generation, page));
        self.page_chars.insert((generation, page), chars);
    }

    /// Whether to ask for a page's characters: not kept, nor on their way (then marked so).
    fn ask_chars(&mut self, key: (u64, usize)) -> bool {
        !self.page_chars.contains_key(&key) && self.chars_asked.insert(key)
    }

    /// Every markup on `page` to select, with what's grouped with it (a break
    /// line's erased area, which can't be picked on its own).
    fn all_on(&self, page: usize) -> Vec<u64> {
        let mut out = Vec::new();
        for a in self.annots.iter().filter(|a| a.page == page && !a.style.flat) {
            for id in self.with_group(a.id, false) {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
        out
    }

    fn select_more(&mut self, ids: Vec<u64>) {
        for id in ids {
            if !self.selected.contains(&id) {
                self.selected.push(id);
            }
        }
    }

    /// A group id no markup has, and none a proposal batch has reserved for
    /// the rest of a group it's partly accepted.
    fn next_group(&self) -> u64 {
        let reserved = self.props.batches.iter().flat_map(|b| b.accepted_groups.values().copied());
        self.annots.iter().filter_map(|a| a.group).chain(reserved).max().unwrap_or(0) + 1
    }

    /// Groups the selection, one group per page it spans.
    fn group_selected(&mut self) {
        let mut pages: Vec<usize> = self.annots.iter().filter(|a| self.selected.contains(&a.id)).map(|a| a.page).collect();
        pages.sort();
        pages.dedup();
        pages.retain(|&p| self.annots.iter().filter(|a| a.page == p && self.selected.contains(&a.id)).count() > 1);
        if pages.is_empty() {
            self.toast("Select two or more markups to group".into());
            return;
        }
        self.snapshot();
        for (g, p) in (self.next_group()..).zip(pages) {
            for a in self.annots.iter_mut().filter(|a| a.page == p && self.selected.contains(&a.id)) {
                a.group = Some(g);
            }
        }
        self.changed();
        self.toast("Grouped: click any part to select the set, Alt+click for one piece".into());
    }

    fn ungroup_selected(&mut self) {
        if self.annots.iter().any(|a| self.selected.contains(&a.id) && a.group.is_some()) {
            // (Locked ones too: grouping doesn't change a markup.)
            self.snapshot();
            let sel = self.selected.clone();
            for a in self.annots.iter_mut().filter(|a| sel.contains(&a.id)) {
                a.group = None;
            }
            self.changed();
            self.toast("Ungrouped".into());
        }
    }

    fn handles(a: &Annot) -> Vec<(Handle, Pos2)> {
        match &a.kind {
            Kind::Cloud { rect } | Kind::Rect { rect } | Kind::Ellipse { rect } | Kind::Highlight { rect } | Kind::Image { rect, .. } => {
                let c = annot::rect_pts(*rect);
                (0..4).map(|i| (Handle::Corner(c[(i + 2) % 4]), c[i])).collect()
            },
            Kind::Callout { anchor, leaders, .. } => {
                let r = a.text_box().unwrap();
                let mut hs = vec![(Handle::Anchor, *anchor)];
                hs.extend(Self::box_handles(r));
                hs.extend(leaders.iter().enumerate().map(|(i, tip)| (Handle::Leader(i), *tip)));
                hs
            }
            Kind::Text { .. } => {
                Self::box_handles(a.text_box().unwrap())
            }
            Kind::Arrow { a: p, b } | Kind::Line { a: p, b } => vec![(Handle::A, *p), (Handle::B, *b)],
            Kind::Pen { .. } => vec![],
            Kind::Poly { pts, .. } | Kind::Measure { pts, .. } => pts.iter().enumerate().map(|(i, p)| (Handle::Vertex(i), *p)).collect(),
        }
    }

    /// A note box's eight handles: its sides' middles and its corners, the
    /// right, bottom and bottom-right first (picked first where a small box's overlap).
    fn box_handles(r: Rect) -> Vec<(Handle, Pos2)> {
        [(1, 0), (0, 1), (1, 1), (-1, 0), (0, -1), (-1, -1), (1, -1), (-1, 1)]
            .into_iter()
            .map(|(x, y): (i8, i8)| {
                let at = |k: i8, lo: f32, mid: f32, hi: f32| match k {
                    -1 => lo,
                    0 => mid,
                    _ => hi,
                };
                (Handle::Box { x, y }, pos2(at(x, r.min.x, r.center().x, r.max.x), at(y, r.min.y, r.center().y, r.max.y)))
            })
            .collect()
    }

    fn hit_handle(&self, page: usize, p: Pos2) -> Option<(u64, Handle)> {
        let a = self.sole()?;
        if a.page != page || a.style.locked {
            return None;
        }
        let tol = HIT_PX / self.zoom;
        // The nearest (handles of a small box overlap); the first listed on a tie.
        Self::handles(a).into_iter().map(|(h, hp)| (h, (hp - p).length())).filter(|(_, d)| *d <= tol).min_by(|x, y| x.1.total_cmp(&y.1)).map(|(h, _)| (a.id, h))
    }

    fn apply_handle(a: &mut Annot, h: Handle, p: Pos2) {
        if let (Some(r), Some(size), Handle::Box { x, y }) = (a.text_box(), a.text_size(), h) {
            Self::apply_box_handle(a, r, size, x, y, p);
            return;
        }
        match (&mut a.kind, h) {
            (Kind::Cloud { rect } | Kind::Rect { rect } | Kind::Ellipse { rect } | Kind::Highlight { rect }, Handle::Corner(opposite)) => {
                *rect = Rect::from_two_pos(opposite, p);
            }
            (Kind::Image { rect, .. }, Handle::Corner(opposite)) => {
                *rect = annot::aspect_rect(opposite, p, rect.width() / rect.height().max(0.01));
            }
            (Kind::Callout { anchor, .. }, Handle::Anchor) => *anchor = p,
            (Kind::Callout { leaders, .. }, Handle::Leader(i)) => {
                if let Some(tip) = leaders.get_mut(i) {
                    *tip = p;
                }
            }
            (Kind::Arrow { a, .. } | Kind::Line { a, .. }, Handle::A) => *a = p,
            (Kind::Arrow { b, .. } | Kind::Line { b, .. }, Handle::B) => *b = p,
            (Kind::Poly { pts, .. } | Kind::Measure { pts, .. }, Handle::Vertex(i)) => {
                if let Some(v) = pts.get_mut(i) {
                    *v = p;
                }
            }
            _ => {}
        }
    }

    /// Drags side `x`, `y` (as in `Handle::Box`) of note `a`'s box `r` to `p`;
    /// the sides across from it stay where they are. A height set by hand is
    /// kept (no shrinking to the text); a box is at least four letters wide,
    /// and its top comes down no further than its text needs.
    fn apply_box_handle(a: &mut Annot, r: Rect, size: f32, x: i8, y: i8, p: Pos2) {
        let min_w = 4.0 * size;
        if x != 0 {
            let (left, w) = if x < 0 {
                let left = p.x.min(r.max.x - min_w);
                (left, r.max.x - left)
            } else {
                (r.min.x, (p.x - r.min.x).max(min_w))
            };
            if let Kind::Callout { pos, box_w, .. } | Kind::Text { pos, box_w, .. } = &mut a.kind {
                pos.x = left;
                *box_w = w;
            }
            a.wrap_w = Some(w);
        }
        if y != 0 {
            let line = 2.0 * annot::pad(size) + annot::line_h(size);
            let h = if y < 0 {
                // As tall as its text at the width it has now, at least.
                let mut bare = a.clone();
                bare.style.box_h = None;
                let need = bare.text_box().map_or(line, |b| b.height());
                let top = p.y.min(r.max.y - need);
                if let Kind::Callout { pos, .. } | Kind::Text { pos, .. } = &mut a.kind {
                    pos.y = top;
                }
                r.max.y - top
            } else {
                (p.y - r.min.y).max(line)
            };
            a.style.box_h = Some(h);
            a.wrap_w = a.text_box().map(|r| r.width());
        }
    }

    fn delete_selected(&mut self) {
        let free = self.free_selected();
        if free.is_empty() {
            self.say_locked();
            return;
        }
        self.snapshot();
        self.annots.retain(|a| !free.contains(&a.id));
        let kept = self.selected.len() - free.len();
        self.selected.retain(|id| !free.contains(id));
        self.changed();
        if kept > 0 {
            self.toast(format!("{kept} locked markup{} kept · Ctrl+L unlocks", if kept == 1 { "" } else { "s" }));
        }
    }

    /// Match format: picks up the lead selected markup's look, to give to the
    /// markups clicked next (or boxed by a drag) until Esc. Again: ends it.
    fn start_matching(&mut self) {
        if self.matching.take().is_some() {
            self.toast("Match format ended".into());
            return;
        }
        let Some(a) = self.lead().cloned() else {
            self.toast("Select the markup whose look to copy, then Match format (Q)".into());
            return;
        };
        self.commit_edit();
        self.set_tool(Tool::Select);
        self.toast(format!("Match format: click markups to give them this {}'s look · Esc ends", a.kind_name().to_lowercase()));
        self.selected = vec![a.id];
        self.matching = Some(a);
    }

    /// Gives the markups `ids` the look picked up for Match format, as far as
    /// each takes it (a line gets no fill, a shape no text size), as one undo step.
    fn give_format(&mut self, ids: &[u64]) {
        let Some(src) = self.matching.clone() else { return };
        let ids: Vec<u64> = ids.iter().copied().filter(|&id| id != src.id && self.find(id).is_some_and(|a| !a.style.erase && !a.style.locked)).collect();
        if ids.is_empty() {
            return;
        }
        self.snapshot();
        for a in self.annots.iter_mut().filter(|a| ids.contains(&a.id)) {
            match_format(&src, a);
        }
        self.selected = ids;
        self.changed();
    }

    /// Turns or mirrors the selection about its middle (on each page it's on,
    /// separately), as one undo step.
    fn turn_selected(&mut self, how: Turn) {
        if self.selected.is_empty() {
            return;
        }
        let mut mids: HashMap<usize, Rect> = HashMap::new();
        for a in self.annots.iter().filter(|a| self.selected.contains(&a.id)) {
            let r = mids.entry(a.page).or_insert(Rect::NOTHING);
            *r = r.union(a.turn_extent());
        }
        self.edit_selected(|a| {
            let c = mids[&a.page].center();
            match how {
                Turn::Clockwise => a.rotate_about(c, true),
                Turn::Counterclockwise => a.rotate_about(c, false),
                Turn::FlipHorizontal => a.mirror_about(c, true),
                Turn::FlipVertical => a.mirror_about(c, false),
            }
        });
    }

    /// Applies `f` to every selected markup as one undo step.
    /// (Locked markups are left as they are.)
    /// Nothing changed (it's locked, or already so): no undo step.
    fn edit_selected(&mut self, mut f: impl FnMut(&mut Annot)) {
        let ids = self.free_selected();
        let mut new = Vec::new();
        for (i, a) in self.annots.iter().enumerate().filter(|(_, a)| ids.contains(&a.id)) {
            let mut b = a.clone();
            f(&mut b);
            if b != *a {
                new.push((i, b));
            }
        }
        if new.is_empty() {
            self.say_locked();
            return;
        }
        self.snapshot();
        for (i, b) in new {
            self.annots[i] = b;
        }
        self.changed();
    }

    /// The selected markups that aren't locked.
    fn free_selected(&self) -> Vec<u64> {
        self.selected.iter().copied().filter(|&id| !self.is_locked(id)).collect()
    }

    fn is_locked(&self, id: u64) -> bool {
        self.find(id).is_some_and(|a| a.style.locked)
    }

    /// Why nothing changed, when what's selected is locked.
    fn say_locked(&mut self) {
        if self.selected.iter().any(|&id| self.is_locked(id)) {
            self.toast("Locked · Ctrl+L unlocks".into());
        }
    }

    /// Locks the selection, or unlocks it when all of it is locked already,
    /// as one undo step.
    fn toggle_lock(&mut self) {
        self.commit_edit();
        if self.selected.is_empty() {
            self.toast("Select markups to lock or unlock".into());
            return;
        }
        let lock = !self.free_selected().is_empty();
        self.snapshot();
        let sel = self.selected.clone();
        // A break line and its erased area lock together, however either was picked.
        let pairs: Vec<u64> = self.annots.iter().filter(|a| sel.contains(&a.id) && (a.style.breakline || a.style.erase)).filter_map(|a| a.group).collect();
        let breakline = |a: &Annot| (a.style.breakline || a.style.erase) && a.group.is_some_and(|g| pairs.contains(&g));
        for a in self.annots.iter_mut().filter(|a| sel.contains(&a.id) || breakline(a)) {
            a.style.locked = lock;
        }
        self.changed();
        let n = sel.len();
        let s = if n == 1 { "" } else { "s" };
        self.toast(if lock { format!("Locked {n} markup{s} · Ctrl+L unlocks") } else { format!("Unlocked {n} markup{s}") });
    }

    fn undo(&mut self) {
        self.commit_edit();
        if let Some(step) = self.undo.pop() {
            let back = self.restore(step);
            self.redo.push(back);
        }
        self.reload_info();
    }

    fn redo(&mut self) {
        self.commit_edit();
        if let Some(step) = self.redo.pop() {
            let back = self.restore(step);
            self.undo.push(back);
        }
        self.reload_info();
    }

    /// Puts back the markups, scales (and arrangement) of an undo or redo step;
    /// the step that takes them back again.
    fn restore(&mut self, (annots, scales, pages, fields): Step) -> Step {
        // A gesture under way holds pages by their number: cancel it before they change.
        if pages.is_some() {
            if !matches!(self.drag, Drag::None | Drag::Ignore) {
                if let Drag::Move { before, .. } | Drag::Handle { before, .. } = std::mem::replace(&mut self.drag, Drag::Ignore) {
                    self.annots = before;
                }
            }
            self.page_drag = None;
        }
        let annots = std::mem::replace(&mut self.annots, annots);
        let scales = std::mem::replace(&mut self.scales, scales);
        self.selected.clear();
        self.changed();
        let pages = pages.map(|step| {
            let (layout, sizes) = (self.layout_now(), self.pages.clone());
            let taken = self.set_layout(step.layout, step.sizes);
            self.put_back_proposals(step.proposals);
            PageStep { layout, sizes, proposals: taken }
        });
        let fields = fields.map(|f| {
            let old = std::mem::replace(&mut self.fields, f);
            self.refill();
            old
        });
        (annots, scales, pages, fields)
    }

    fn set_tool(&mut self, t: Tool) {
        self.commit_edit();
        self.finish_measure();
        // Still open (an area that crosses itself): it belongs to the old tool.
        if self.building.take().is_some() {
            let what = if self.tool == Tool::Polygon { "polygon" } else { "area" };
            self.toast(format!("Unfinished {what} dropped: its outline crossed itself"));
        }
        self.placing = None;
        self.matching = None;
        self.commit_dim_edit();
        self.queued_pictures.clear();
        self.picture_epoch += 1;
        let was = self.tool;
        self.tool = t;
        if t != Tool::Select {
            self.selected.clear();
        }
        if t != was {
            self.enter_tool_look(t);
        }
    }

    /// Back to Select, keeping the selection (as a click on a markup with a drawing
    /// tool does): the tool left gives its saved look back.
    fn to_select(&mut self) {
        if self.tool != Tool::Select {
            self.tool = Tool::Select;
            self.enter_tool_look(Tool::Select);
        }
    }

    /// The width, text and fill opacity in use for `t`: its saved look's, if it
    /// has one, else those in use before a tool with one took over (`general`).
    fn enter_tool_look(&mut self, t: Tool) {
        if let Some(g) = self.general.take() {
            (self.width, self.text_size, self.text_format, self.text_align, self.fill_alpha) = g;
        }
        let Some(d) = self.prefs.tool_defaults.iter().find(|d| tool_named(&d.tool) == Some(t)) else { return };
        self.general = Some((self.width, self.text_size, self.text_format, self.text_align, self.fill_alpha));
        if !matches!(d.look.kind, Kind::Highlight { .. }) {
            self.width = d.look.width;
        }
        match &d.look.kind {
            Kind::Callout { size, .. } | Kind::Text { size, .. } => {
                self.text_size = *size;
                self.text_format = [d.look.style.bold, d.look.style.italic, d.look.style.underline];
                self.text_align = (d.look.style.align, d.look.style.valign);
            }
            Kind::Measure { size, .. } => self.text_size = *size,
            _ => {}
        }
        if let Some(f) = d.look.style.fill.filter(|f| f.alpha > 0) {
            self.fill_alpha = f.alpha;
        }
    }

    /// Takes in `look` as tool `t`'s color, fill, line type, ends and hatch.
    fn take_default(&mut self, t: Tool, look: &Annot) {
        self.tool_color.insert(t, look.color);
        if look.fillable() {
            match look.style.fill {
                // (No fill where the kind has one of its own: a callout's box, an area's tint.)
                Some(f) if f.alpha == 0 => self.tool_fill.insert(t, None),
                Some(f) => self.tool_fill.insert(t, Some(f.color)),
                None => self.tool_fill.remove(&t),
            };
        }
        if look.takes_line_type() {
            match &look.style.line {
                Some(l) => self.tool_line.insert(t, l.clone()),
                None => self.tool_line.remove(&t),
            };
        }
        if look.hatchable() {
            match &look.style.hatch {
                Some(h) => self.tool_hatch.insert(t, h.clone()),
                None => self.tool_hatch.remove(&t),
            };
        }
        if look.takes_end() {
            self.tool_end.insert(t, look.style.end);
        }
    }

    /// Save as tool: the selected markups on the lead one's page, kept in the
    /// chest to place again; its name is then typed in the Stamps pane.
    fn save_tool(&mut self) {
        self.commit_edit();
        let Some(page) = self.lead().map(|a| a.page) else {
            self.toast("Select the markups to save as a tool first".into());
            return;
        };
        let chosen: Vec<&Annot> = self.annots.iter().filter(|a| self.selected.contains(&a.id)).collect();
        let elsewhere = chosen.iter().filter(|a| a.page != page).count();
        let erased = chosen.iter().filter(|a| a.page == page && !crate::chest::keeps(a)).count();
        let src: Vec<Annot> = chosen.into_iter().filter(|a| a.page == page && crate::chest::keeps(a)).cloned().collect();
        if src.is_empty() {
            self.toast("An erased area can't be a tool: it was cut to fit its own sheet".into());
            return;
        }
        let name = crate::chest::default_name(&src);
        let mut tool = crate::chest::make(&name, &src);
        tool.id = crate::chest::new_id(&name, &self.chest.tools);
        self.chest.tools.push(tool);
        let i = self.chest.tools.len() - 1;
        if let Err(e) = self.chest.save() {
            self.chest.tools.pop();
            self.toast(format!("Could not save the tool: {e}"));
            return;
        }
        // Where its name is typed: the Stamps pane, over the review and markup panes.
        self.show_review = false;
        self.show_markups = false;
        self.show_stamps = true;
        self.renaming_tool = Some((i, name));
        let mut left = String::new();
        if elsewhere > 0 {
            left.push_str(&format!(" {elsewhere} on other pages left out."));
        }
        if erased > 0 {
            left.push_str(&format!(" Erased areas left out ({erased})."));
        }
        self.toast(format!("Saved as a tool ({} markup{}): type its name, Enter. Click it in the Stamps pane or find it with Ctrl+K to place it.{left}", src.len(), if src.len() == 1 { "" } else { "s" }));
    }

    fn save_chest(&mut self) {
        if let Err(e) = self.chest.save() {
            self.toast(format!("Could not save the tools: {e}"));
        }
    }

    /// Set as default: new markups of the lead selected one's kind look like it,
    /// from now on (kept in prefs).
    fn set_default(&mut self) {
        if self.selected.is_empty() {
            self.toast("Select a markup to take its look from".into());
            return;
        }
        let Some((a, t)) = self.default_source() else {
            self.toast("That markup has no tool of its own to set".into());
            return;
        };
        // Its look alone: not its words, thread, group, lock, place in a flattened sheet, or shape.
        let mut look = a.clone();
        look.id = 0;
        look.page = 0;
        look.group = None;
        look.info = Default::default();
        look.style.locked = false;
        look.style.flat = false;
        look.style.runs.clear();
        match &mut look.kind {
            Kind::Callout { text, leaders, .. } => {
                text.clear();
                leaders.clear();
            }
            Kind::Text { text, .. } => text.clear(),
            Kind::Pen { pts } | Kind::Poly { pts, .. } => pts.truncate(3),
            Kind::Measure { pts, name, value, typed, .. } => {
                pts.truncate(3);
                name.clear();
                value.clear();
                if let Some(t) = typed {
                    t.clear();
                }
            }
            _ => {}
        }
        let name = tool_key(t);
        self.prefs.tool_defaults.retain(|d| d.tool != name);
        self.prefs.tool_defaults.push(sidecar::ToolDefault { tool: name, look: look.clone() });
        self.prefs_dirty = true;
        self.take_default(t, &look);
        // In use now if it's the tool in hand.
        if self.tool == t {
            self.enter_tool_look(t);
        }
        self.toast(format!("New {} will look like this one", tool_label(t)));
    }

    /// Forgets the saved look of the lead selected markup's tool.
    fn forget_default(&mut self) {
        let Some((_, t)) = self.default_source() else { return };
        let name = tool_key(t);
        self.prefs.tool_defaults.retain(|d| d.tool != name);
        self.prefs_dirty = true;
        // In hand: what was in use before it comes back now.
        if self.tool == t {
            self.enter_tool_look(t);
        }
        self.toast(format!("{} no longer have a saved look: their color, fill, line, ends and hatch stay as they are until Greenline restarts", capitalized(&tool_label(t))));
    }

    /// Whether the lead selected markup's tool has a saved look.
    fn has_default(&self) -> bool {
        self.default_source().is_some_and(|(_, t)| self.prefs.tool_defaults.iter().any(|d| d.tool == tool_key(t)))
    }

    /// The selected markup Set as default takes its look from, and its tool: the
    /// lead, else the last selected one that has a tool (a break line, not its erased area).
    fn default_source(&self) -> Option<(Annot, Tool)> {
        self.selected.iter().rev().filter_map(|&id| self.find(id)).find_map(|a| tool_for(a).map(|t| (a.clone(), t)))
    }

    fn set_color(&mut self, idx: usize) {
        self.set_rgb(COLORS[idx].0);
    }

    /// The color for the tool and the selected markups.
    fn set_rgb(&mut self, c: Rgb) {
        self.tool_color.insert(self.tool, c);
        self.edit_selected(|a| a.color = c);
    }

    /// Fill for the tool and the selected markups that take one: a color
    /// index (`COLORS`, then white) or none.
    fn set_fill(&mut self, idx: Option<usize>) {
        self.set_fill_rgb(idx.map(fill_color));
    }

    fn set_fill_rgb(&mut self, c: Option<Rgb>) {
        // With Select it's an edit of the selection, not a default for what's placed next.
        if self.tool != Tool::Select {
            self.tool_fill.insert(self.tool, c);
        }
        let alpha = self.fill_alpha;
        // A recolored fill keeps its opacity.
        self.edit_fills(|a| {
            let keep = a.effective_fill().map_or(alpha, |f| f.alpha);
            a.set_fill(c.map(|color| Fill { color, alpha: keep }));
        });
    }

    fn set_fill_alpha(&mut self, alpha: u8) {
        // Never fully clear: that's what None is for, and it would leave nothing to adjust.
        let alpha = alpha.max(MIN_FILL_ALPHA);
        self.fill_alpha = alpha;
        // A callout's or area's default fill becomes a chosen one, so new ones get this opacity.
        if self.tool != Tool::Select && !self.tool_fill.contains_key(&self.tool) {
            if let Some(f) = self.shown_fill() {
                self.tool_fill.insert(self.tool, Some(f.color));
            }
        }
        self.edit_fills(|a| {
            if let Some(f) = a.effective_fill() {
                a.set_fill(Some(Fill { alpha, ..f }));
            }
        });
    }

    /// Applies `f` to each selected markup that takes a fill, as one undo step.
    fn edit_fills(&mut self, mut f: impl FnMut(&mut Annot)) {
        if self.annots.iter().any(|a| self.selected.contains(&a.id) && a.fillable()) {
            self.edit_selected(|a| {
                if a.fillable() {
                    f(a);
                }
            });
        }
    }

    /// The fill the toolbar shows: the lead selected markup's, else what the
    /// current tool will draw.
    fn shown_fill(&self) -> Option<Fill> {
        match self.selected.iter().rev().filter_map(|&id| self.find(id)).find(|a| a.fillable()) {
            Some(a) => a.effective_fill(),
            None => match self.tool_fill() {
                Some(f) => f,
                None => match self.tool {
                    Tool::Callout => Some(Fill { color: WHITE, alpha: 255 }),
                    Tool::Area => Some(Fill { color: self.color(), alpha: annot::AREA_TINT }),
                    _ => None,
                },
            },
        }
    }

    fn set_width(&mut self, w: f32) {
        self.width = w.clamp(0.5, 12.0);
        let w = self.width;
        self.edit_selected(|a| a.width = w);
    }

    fn step_text_size(&mut self, dir: i32) {
        let cur = self.lead_text_size().unwrap_or(self.text_size);
        // To the next preset size up or down (from one in between, the nearest that way).
        let next = if dir > 0 { TEXT_SIZES.iter().copied().find(|&s| s > cur) } else { TEXT_SIZES.iter().rev().copied().find(|&s| s < cur) };
        self.set_text_size(next.unwrap_or(cur));
    }

    fn set_text_size(&mut self, s: f32) {
        let s = s.clamp(annot::TEXT_SIZE_MIN, annot::TEXT_SIZE_MAX);
        self.text_size = s;
        if self.lead_text_size().is_some() {
            self.edit_selected(|a| {
                if let Kind::Callout { size, .. } | Kind::Text { size, .. } | Kind::Measure { size, .. } = &mut a.kind {
                    *size = s;
                }
            });
        }
    }

    /// Adds copies of `src`, moved by `d` (and onto `page`, if given), and
    /// selects them; copies of a group form a new group. One undo step.
    fn add_copies(&mut self, src: Vec<Annot>, page: Option<usize>, d: Vec2) {
        self.add_copies_as(src, page, d, false);
    }

    /// Whether pasting `a` (from the clipboard) moves it: it was cut (not a locked
    /// one left behind), and its thread isn't here already (pasted before, or the cut
    /// undone); one without replies moves unless what it was pasted as is still
    /// here (a paste undone moves it again).
    fn cut_moves(&self, a: &Annot) -> bool {
        if !self.clip_cut.contains(&a.id) {
            return false;
        }
        if a.info.replies.is_empty() {
            return match self.cut_pasted.get(&a.id) {
                None => true,
                // (Nor once the cut is undone, the markup itself back.)
                Some((file, ids)) => *file == self.markups_file && !self.annots.iter().any(|x| x.id == a.id || ids.contains(&x.id)),
            };
        }
        // Here already if any markup holds one of its replies (pasted before, replied to since).
        !self.annots.iter().any(|x| x.info.replies.iter().any(|r| a.info.replies.iter().any(|q| q.id == r.id)))
    }

    /// `cut`: the clipboard's markups, those that were cut moved by this paste
    /// (keeping their properties and replies), the rest copies.
    fn add_copies_as(&mut self, src: Vec<Annot>, page: Option<usize>, d: Vec2, cut: bool) {
        let moved: Vec<bool> = src.iter().map(|a| cut && self.cut_moves(a)).collect();
        if src.is_empty() {
            return;
        }
        self.snapshot();
        self.selected.clear();
        let mut groups = HashMap::new();
        let mut next_group = self.next_group();
        let last = self.pages.len().saturating_sub(1);
        let mut fresh_marks = Vec::new();
        // Marks here now, with the markups holding them.
        let here: HashSet<(String, u64, u64)> = self.annots.iter().filter_map(|a| a.info.count.as_ref().map(|c| (c.tool.clone(), c.mark, a.id))).collect();
        for (a, moved) in src.into_iter().zip(moved) {
            let a_id = a.id;
            let id = self.next_id;
            self.next_id += 1;
            if moved {
                // (Moved only with no record, or one of this document's.)
                self.cut_pasted.entry(a_id).or_insert_with(|| (self.markups_file.clone(), Vec::new())).1.push(id);
            }
            let group = a.group.map(|g| {
                *groups.entry(g).or_insert_with(|| {
                    next_group += 1;
                    next_group - 1
                })
            });
            // A copy is to be placed: it starts unlocked, and is new (made now, by whoever pastes it).
            let info = if moved { a.info.clone() } else { a.info.copied() };
            let mut b = Annot { id, group, info, ..a };
            b.style.locked = false;
            if moved {
                // As it was, under its new id.
                annot::Info::stamp(&mut b, "", 0, true);
            }
            // Into another document: onto a page it has.
            b.page = page.unwrap_or(b.page).min(last);
            b.translate_whole(d);
            // A copy of a mark is a mark of its own (numbered as it was until
            // renumbered); one moved by a cut stays the mark it was, so a part of
            // one cut and pasted back stays part of it, unless the markup cut is
            // itself still here (back after an undo).
            let fresh = !moved || b.info.count.as_ref().is_some_and(|c| here.contains(&(c.tool.clone(), c.mark, a_id)));
            if fresh {
                fresh_marks.push(self.annots.len());
            }
            self.annots.push(b);
            self.selected.push(id);
        }
        let start = fresh_marks.first().copied().unwrap_or(self.annots.len());
        let copies: Vec<&mut Annot> = self.annots[start..].iter_mut().enumerate().filter(|(k, _)| fresh_marks.contains(&(start + k))).map(|(_, a)| a).collect();
        annot::Count::refresh_marks(copies);
        self.changed();
    }

    /// Ctrl+C / Ctrl+X: the selected markups, to paste here or in another tab,
    /// and their text (notes' words, else what they are) for other programs.
    fn copy_selection(&mut self, ctx: &egui::Context, cut: bool) {
        let mut copies: Vec<Annot> = self.annots.iter().filter(|a| self.selected.contains(&a.id)).cloned().collect();
        if copies.is_empty() {
            return;
        }
        copies.sort_by_key(page_order);
        let text = copies.iter().map(|a| a.label().trim().to_string()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
        ctx.copy_text(text.clone());
        // A cut waiting to be erased: its picture is no longer on the clipboard.
        let note = Self::dropped_note(self.drop_parked_cut());
        let n = copies.len();
        self.clip = Some((text, copies));
        self.clip_steps = 0;
        self.clip_cut.clear();
        self.cut_pasted.clear();
        if cut {
            let before: HashSet<u64> = self.annots.iter().map(|a| a.id).collect();
            self.delete_selected();
            // Those it took away (not locked ones, which stay) are moved by their paste.
            let after: HashSet<u64> = self.annots.iter().map(|a| a.id).collect();
            self.clip_cut = before.difference(&after).copied().collect();
            // Locked ones were copied but stay (and delete_selected has said so).
            if !self.selected.is_empty() {
                self.status.push_str(note);
                return;
            }
        }
        self.toast(format!("{} {n} markup{} (Ctrl+V to paste where the pointer is, Ctrl+Shift+V in place){note}", if cut { "Cut" } else { "Copied" }, if n == 1 { "" } else { "s" }));
    }

    /// Ctrl+V with a picture on the clipboard (a snapshot, or from another
    /// program): placed as an image where the pointer is. A snapshot comes in
    /// at its own size; anything else as if at 150 dpi.
    fn paste_picture(&mut self, at: Option<Pos2>) {
        if let Some(p) = at {
            self.activate_pane_at(p);
        }
        let target = at.filter(|s| self.canvas.contains(*s)).and_then(|s| self.page_at(s).map(|pg| (pg, self.screen_to_page(pg, s))));
        // Placing happens in Select; switched to first, as switching cancels what's on its way.
        if self.tool != Tool::Select {
            self.set_tool(Tool::Select);
        }
        let (tx, grab, epoch) = (self.pictures.0.clone(), self.grab, self.picture_epoch);
        self.pictures_in_flight += 1;
        std::thread::spawn(move || {
            let got = arboard::Clipboard::new().and_then(|mut c| c.get_image()).map_err(|e| match e {
                arboard::Error::ContentNotAvailable => "nothing to paste: copy markups, text or a picture first".to_string(),
                e => e.to_string(),
            });
            let mut exact = false;
            let stored = got.and_then(|img| {
                let size = [img.width, img.height];
                // A snapshot pasted back: the size it was taken at (as pixels at 150 dpi), kept exactly,
                // and at the resolution it was taken at (moved line work stays legible).
                // Known by its pixels, not only its size: another picture the same size isn't it.
                let ours = grab.filter(|g| g.0 == size && g.2 == pixel_print(&img.bytes));
                exact = ours.is_some();
                let (image, name, px) = stamps::store_pasted(size, &img.bytes, exact).map_err(|e| e.to_string())?;
                let px = ours.map_or(px, |g| g.1 / 72.0 * 150.0);
                Ok((image, name, px))
            });
            tx.send((stored, target, epoch, exact)).ok();
        });
    }

    /// Ctrl+Shift+V: markups copied here go back where they were on their page,
    /// onto the page under the pointer (else the one in view); copied from
    /// several pages, each onto its own. Text from elsewhere pastes as with Ctrl+V.
    fn paste_in_place(&mut self, text: String, at: Option<Pos2>) {
        if !self.clip.as_ref().is_some_and(|c| c.0 == text) {
            return self.paste(text, at);
        }
        self.commit_edit();
        if let Some(p) = at {
            self.activate_pane_at(p);
        }
        let Some((_, copies)) = self.clip.clone() else { return };
        let one_page = copies.iter().all(|a| a.page == copies[0].page);
        let page = at.filter(|p| self.canvas.contains(*p)).and_then(|p| self.page_at(p)).unwrap_or_else(|| self.current_page());
        self.add_copies_as(copies, one_page.then_some(page), Vec2::ZERO, true);
        let n = self.selected.len();
        self.toast(format!("Pasted {n} markup{} in place", if n == 1 { "" } else { "s" }));
    }

    /// Ctrl+V: markups copied here go where the pointer is (top left at it),
    /// or just beside where they were; text from elsewhere becomes a note.
    fn paste(&mut self, text: String, at: Option<Pos2>) {
        self.commit_edit();
        // Split screen: into the pane the pointer is over, whichever is active.
        if let Some(p) = at {
            self.activate_pane_at(p);
        }
        let target = at.filter(|p| self.canvas.contains(*p)).and_then(|p| self.page_at(p).map(|page| (page, self.screen_to_page(page, p))));
        // What's on the clipboard is still what was copied here: the markups.
        if let Some((_, copies)) = self.clip.as_ref().filter(|c| c.0 == text) {
            let copies = copies.clone();
            let one_page = copies.iter().all(|a| a.page == copies[0].page);
            let bb = copies.iter().map(|a| a.bounds()).reduce(|a, b| a.union(b)).unwrap_or(Rect::NOTHING);
            match target {
                Some((page, p)) if one_page => self.add_copies_as(copies, Some(page), p - bb.min, true),
                _ => {
                    // Each paste a step further on, so they don't stack (the copies
                    // themselves stay where they were, for pasting in place).
                    self.clip_steps += 1;
                    let d = vec2(12.0, 12.0) / self.zoom.max(0.1) * self.clip_steps as f32;
                    self.add_copies_as(copies, None, d, true);
                }
            }
            return;
        }
        let text = text.trim_end().to_string();
        if text.trim().is_empty() {
            return;
        }
        // Text from another program: a note, its first line where the pointer is (else mid-view).
        let (page, p) = target.unwrap_or_else(|| {
            let page = self.current_page();
            (page, self.screen_to_page(page, self.canvas.center()))
        });
        let size = self.text_size;
        let box_w = annot::default_box_w(size);
        let bounds = Rect::from_min_size(Pos2::ZERO, self.pages[page]);
        let at = p - vec2(annot::pad(size), annot::pad(size) + annot::line_h(size) / 2.0);
        let pos = pos2(at.x.clamp(0.0, (bounds.max.x - box_w).max(0.0)), at.y.clamp(0.0, bounds.max.y.max(0.0)));
        self.snapshot();
        let id = self.add(page, Kind::Text { pos, box_w, text, size });
        if let Some(a) = self.find_mut(id) {
            a.fit_box_w();
        }
        self.set_tool(Tool::Select);
        self.selected = vec![id];
        self.changed();
    }

    /// What arranging moves: the selected markups on the lead one's page, a
    /// group as one, with their bounds.
    fn arrange_units(&self) -> Vec<(Vec<u64>, Rect)> {
        let Some(page) = self.lead().map(|a| a.page) else { return Vec::new() };
        let mut units: Vec<(Option<u64>, Vec<u64>, Rect)> = Vec::new();
        for a in self.annots.iter().filter(|a| a.page == page && self.selected.contains(&a.id)) {
            // A callout lines up by its box: its arrows point where they point.
            let r = if matches!(a.kind, Kind::Callout { .. }) { a.text_box().unwrap_or_else(|| a.bounds()) } else { a.bounds() };
            match units.iter_mut().find(|u| u.0.is_some() && u.0 == a.group) {
                Some(u) => {
                    u.1.push(a.id);
                    u.2 = u.2.union(r);
                }
                None => units.push((a.group, vec![a.id], r)),
            }
        }
        units.into_iter().map(|(_, ids, r)| (ids, r)).collect()
    }

    /// Lines the selected markups up: several with each other (left edges to
    /// the leftmost, say), one (or one group) with its page; or centers the
    /// whole selection on its page. One undo step.
    fn arrange_markups(&mut self, how: Arrange) {
        let mut units = self.arrange_units();
        let Some(page) = self.lead().map(|a| a.page).filter(|&p| p < self.pages.len()) else { return };
        let sheet = Rect::from_min_size(Pos2::ZERO, self.pages[page]);
        if how == Arrange::PageCenter {
            let all = units.iter().fold(Rect::NOTHING, |r, u| r.union(u.1));
            units = vec![(units.into_iter().flat_map(|u| u.0).collect(), all)];
        }
        if units.iter().all(|u| u.0.is_empty()) {
            return;
        }
        // Anything locked (a group with a locked piece, say) stays where it is,
        // and the rest line up with it; centering on the page moves all or nothing.
        let fixed = |u: &(Vec<u64>, Rect)| u.0.iter().any(|&id| self.is_locked(id));
        let held = units.iter().filter(|u| fixed(u)).fold(Rect::NOTHING, |r, u| r.union(u.1));
        if units.iter().all(fixed) || how == Arrange::PageCenter && held != Rect::NOTHING {
            self.say_locked();
            return;
        }
        let to = if held != Rect::NOTHING {
            held
        } else if units.len() == 1 {
            sheet
        } else {
            units.iter().fold(Rect::NOTHING, |r, u| r.union(u.1))
        };
        units.retain(|u| !fixed(u));
        self.snapshot();
        for (ids, b) in units {
            let d = match how {
                Arrange::Left => vec2(to.min.x - b.min.x, 0.0),
                Arrange::Center => vec2(to.center().x - b.center().x, 0.0),
                Arrange::Right => vec2(to.max.x - b.max.x, 0.0),
                Arrange::Top => vec2(0.0, to.min.y - b.min.y),
                Arrange::Middle => vec2(0.0, to.center().y - b.center().y),
                Arrange::Bottom => vec2(0.0, to.max.y - b.max.y),
                Arrange::PageCenter => to.center() - b.center(),
            };
            for a in self.annots.iter_mut().filter(|a| ids.contains(&a.id)) {
                // Lining up moves a callout's box, its arrow tips staying on what
                // they point at; centering on the page moves the whole of it.
                if how == Arrange::PageCenter {
                    a.translate_whole(d);
                } else {
                    a.translate(d);
                }
            }
        }
        self.changed();
    }

    /// Right-click on a markup: it's selected (unless it already is) and a menu
    /// of what can be done with the selection opens. Right-dragging still pans.
    fn markup_menu(&mut self, resp: &egui::Response) {
        if resp.secondary_clicked() {
            // Where the menu opened, for pasting there.
            if let Some(p) = resp.interact_pointer_pos() {
                resp.ctx.memory_mut(|m| m.data.insert_temp(egui::Id::unique("greenline-menu-at"), p));
            }
        }
        if resp.secondary_clicked() && self.tool == Tool::Select && self.editing.is_none() {
            let hit = resp.interact_pointer_pos().and_then(|s| self.markup_page_at(s).and_then(|pg| self.hit(pg, self.screen_to_page(pg, s))));
            match hit {
                Some(id) if !self.selected.contains(&id) => self.selected = self.with_group(id, false),
                Some(_) => {}
                None => self.selected.clear(),
            }
        }
        egui::Popup::context_menu(resp).show(|ui| {
            let ctx = ui.ctx().clone();
            // On the sheet with nothing picked: paste, select, and the way to every command.
            if self.selected.is_empty() {
                if self.tool != Tool::Select || self.pages.is_empty() {
                    ui.close();
                    return;
                }
                let at = ui.ctx().memory(|m| m.data.get_temp::<Pos2>(egui::Id::unique("greenline-menu-at")));
                if ui.add(egui::Button::new("Paste").shortcut_text("Ctrl+V")).on_hover_text("Markups copied (here, or in another tab), or text from another program as a note").clicked() {
                    self.paste_req = Some((false, at));
                    self.paste_asked = ui.ctx().cumulative_frame_nr();
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    ui.close();
                }
                if ui.add(egui::Button::new("Paste in place").shortcut_text("Ctrl+Shift+V")).on_hover_text("The markups copied, where they were copied from").clicked() {
                    self.paste_req = Some((true, at));
                    self.paste_asked = ui.ctx().cumulative_frame_nr();
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    ui.close();
                }
                if ui.add(egui::Button::new("Select all on this page").shortcut_text("Ctrl+A")).clicked() {
                    // The page clicked on, not the one in the middle of the view.
                    let page = at.and_then(|p| self.page_at(p)).unwrap_or_else(|| self.current_page());
                    self.selected = self.all_on(page);
                    ui.close();
                }
                ui.separator();
                if ui.add(egui::Button::new("Find a command…").shortcut_text(self.live("Ctrl+K"))).clicked() {
                    self.palette = Some(Palette::default());
                    ui.close();
                }
                return;
            }
            if ui.add(egui::Button::new("Cut").shortcut_text("Ctrl+X")).clicked() {
                self.copy_selection(&ctx, true);
                ui.close();
            }
            if ui.add(egui::Button::new("Copy").shortcut_text("Ctrl+C")).clicked() {
                self.copy_selection(&ctx, false);
                ui.close();
            }
            if ui.add(egui::Button::new("Delete").shortcut_text(self.live("Del"))).clicked() {
                self.delete_selected();
                ui.close();
            }
            ui.separator();
            self.stack_buttons(ui);
            ui.separator();
            ui.menu_button("Align", |ui| self.align_buttons(ui));
            ui.menu_button("Rotate and flip", |ui| self.turn_buttons(ui));
            if ui.add(egui::Button::new("Match format").shortcut_text(self.live("Q"))).on_hover_text("Then click other markups to give them this one's look").clicked() {
                self.start_matching();
                ui.close();
            }
            ui.separator();
            let (flat, live) = self.selected.iter().filter_map(|&id| self.find(id)).fold((0, 0), |(f, l), a| if a.style.flat { (f + 1, l) } else { (f, l + 1) });
            if live > 0 && ui.button("Flatten").on_hover_text("Make it part of the sheet: drawn under the other markups, no longer picked on the sheet, erasable, and in snapshots (the PDF itself is still untouched)").clicked() {
                self.set_flat(true);
                ui.close();
            }
            if flat > 0 && ui.button("Unflatten").on_hover_text("A markup again, over the sheet").clicked() {
                self.set_flat(false);
                ui.close();
            }
            if self.selected.len() > 1 && ui.add(egui::Button::new("Group").shortcut_text(self.live("Ctrl+G"))).clicked() {
                self.group_selected();
                ui.close();
            }
            if self.selected.iter().filter_map(|&id| self.find(id)).any(|a| a.group.is_some()) && ui.add(egui::Button::new("Ungroup").shortcut_text(self.live("Ctrl+Shift+G"))).clicked() {
                self.ungroup_selected();
                ui.close();
            }
            if ui.add(egui::Button::new("Properties").shortcut_text(self.live("Alt+Enter"))).on_hover_text("Subject, comment, author and dates").clicked() {
                self.open_info();
                ui.close();
            }
            if let Some((_, t)) = self.default_source() {
                if ui.button("Set as default").on_hover_text(format!("New {} look like this one: color, width, fill, line, ends, hatch and text (kept after a restart)", tool_label(t))).clicked() {
                    self.set_default();
                    ui.close();
                }
                if self.has_default() && ui.button("Forget default").on_hover_text(format!("New {} go back to your usual width, text size, format, alignment and fill opacity; color, fill, line, ends and hatch stay as they are until Greenline restarts", tool_label(t))).clicked() {
                    self.forget_default();
                    ui.close();
                }
            }
            if ui.button("Save as tool").on_hover_text("Keep these markups in the Stamps pane, to place again in one click (also in Ctrl+K)").clicked() {
                self.save_tool();
                ui.close();
            }
            if self.annots.iter().any(|a| self.selected.contains(&a.id) && a.info.count.is_some()) && ui.button("Renumber").on_hover_text("Number these marks' counts again in reading order, page by page").clicked() {
                self.renumber();
                ui.close();
            }
            let lock = if self.free_selected().is_empty() { "Unlock" } else { "Lock" };
            if ui.add(egui::Button::new(lock).shortcut_text(self.live("Ctrl+L"))).on_hover_text("A locked markup can be selected but not moved, changed or deleted").clicked() {
                self.toggle_lock();
                ui.close();
            }
            // How to add to what's selected: done on the sheet, so said here.
            match self.sole().map(|a| &a.kind) {
                Some(Kind::Callout { .. }) => {
                    ui.weak("Ctrl+click the sheet: another leader");
                }
                Some(Kind::Poly { .. } | Kind::Measure { .. }) => {
                    ui.weak("Ctrl+click: add a corner (on a corner: take it away)");
                }
                _ => {}
            }
        });
    }

    /// Flattens the selected markups into the sheet, or makes them markups again
    /// (erased areas stay as they are). One undo step.
    fn set_flat(&mut self, flat: bool) {
        let free = self.free_selected();
        let n = free.iter().filter_map(|&id| self.find(id)).filter(|a| a.style.flat != flat && !a.style.erase).count();
        if n == 0 {
            self.say_locked();
            return;
        }
        self.edit_selected(|a| {
            if !a.style.erase {
                a.style.flat = flat;
            }
        });
        if flat {
            // Part of the sheet now: not picked there.
            self.selected.clear();
            self.toast(format!("Flattened {n} markup{} into the sheet · Ctrl+Z to undo", if n == 1 { "" } else { "s" }));
        }
    }

    /// Align and center on the page: for the Arrange and right-click menus.
    fn align_buttons(&mut self, ui: &mut Ui) {
        let several = self.arrange_units().len() > 1;
        ui.weak(if several { "Line the selected up with each other:" } else { "Line it up with the page:" });
        for (how, name) in [(Arrange::Left, "Align left"), (Arrange::Center, "Align center"), (Arrange::Right, "Align right"), (Arrange::Top, "Align top"), (Arrange::Middle, "Align middle"), (Arrange::Bottom, "Align bottom")] {
            if ui.button(name).clicked() {
                self.arrange_markups(how);
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Center on page").on_hover_text("The selection as a whole, in the middle of its page").clicked() {
            self.arrange_markups(Arrange::PageCenter);
            ui.close();
        }
    }

    /// Rotate and flip: for the Arrange and right-click menus.
    fn turn_buttons(&mut self, ui: &mut Ui) {
        for (how, name, keys) in [
            (Turn::Clockwise, "Rotate 90° clockwise", "Ctrl+R"),
            (Turn::Counterclockwise, "Rotate 90° counterclockwise", "Ctrl+Shift+R"),
            (Turn::FlipHorizontal, "Flip horizontal", "Ctrl+Shift+H"),
            (Turn::FlipVertical, "Flip vertical", "Ctrl+Shift+J"),
        ] {
            if ui.add(egui::Button::new(name).shortcut_text(self.live(keys))).on_hover_text("About the middle of the selection; text and images stay upright").clicked() {
                self.turn_selected(how);
                ui.close();
            }
        }
    }

    /// Bring to front, forward, backward, send to back: for the Arrange and right-click menus.
    fn stack_buttons(&mut self, ui: &mut Ui) {
        for (how, name, keys) in [
            (Stack::Front, "Bring to front", "Ctrl+Shift+]"),
            (Stack::Forward, "Bring forward", "Ctrl+]"),
            (Stack::Backward, "Send backward", "Ctrl+["),
            (Stack::Back, "Send to back", "Ctrl+Shift+["),
        ] {
            if ui.add(egui::Button::new(name).shortcut_text(self.live(keys))).clicked() {
                self.restack(how);
                ui.close();
            }
        }
    }

    /// Moves the selected markups up or down the stack (later ones are drawn
    /// over earlier ones, and picked first). A step goes past the next
    /// markup on the same page that overlaps it, so it shows. One undo step.
    fn restack(&mut self, how: Stack) {
        if self.selected.is_empty() {
            return;
        }
        let before = self.annots.iter().map(|a| a.id).collect::<Vec<_>>();
        let sel = |a: &Annot| self.selected.contains(&a.id);
        let mut order: Vec<Annot> = std::mem::take(&mut self.annots);
        match how {
            Stack::Front | Stack::Back => {
                let (picked, rest): (Vec<Annot>, Vec<Annot>) = order.into_iter().partition(sel);
                order = if how == Stack::Front { rest.into_iter().chain(picked).collect() } else { picked.into_iter().chain(rest).collect() };
            }
            Stack::Forward => {
                for i in (0..order.len()).rev() {
                    if !sel(&order[i]) {
                        continue;
                    }
                    let b = order[i].bounds();
                    let page = order[i].page;
                    if let Some(j) = (i + 1..order.len()).find(|&j| !sel(&order[j]) && order[j].page == page && order[j].bounds().intersects(b)) {
                        let a = order.remove(i);
                        order.insert(j, a);
                    }
                }
            }
            Stack::Backward => {
                for i in 0..order.len() {
                    if !sel(&order[i]) {
                        continue;
                    }
                    let b = order[i].bounds();
                    let page = order[i].page;
                    if let Some(j) = (0..i).rev().find(|&j| !sel(&order[j]) && order[j].page == page && order[j].bounds().intersects(b)) {
                        let a = order.remove(i);
                        order.insert(j, a);
                    }
                }
            }
        }
        self.annots = order;
        if self.annots.iter().map(|a| a.id).ne(before.iter().copied()) {
            // Undo goes back to the old order.
            let mut old = self.annots.clone();
            old.sort_by_key(|a| before.iter().position(|&id| id == a.id));
            let now = std::mem::replace(&mut self.annots, old);
            self.snapshot();
            self.annots = now;
            self.changed();
        }
    }

    /// The alignment the toolbar shows: the lead selected note's, else new notes'.
    fn shown_align(&self) -> (annot::HAlign, annot::VAlign) {
        self.selected.iter().rev().filter_map(|&id| self.find(id)).find(|a| a.text_box().is_some()).map_or(self.text_align, |a| (a.style.align, a.style.valign))
    }

    /// Aligns the selected notes' text (and new notes'): across, or up and down.
    fn set_align(&mut self, h: Option<annot::HAlign>, v: Option<annot::VAlign>) {
        if let Some(h) = h {
            self.text_align.0 = h;
        }
        if let Some(v) = v {
            self.text_align.1 = v;
        }
        if self.selected.iter().filter_map(|&id| self.find(id)).any(|a| a.text_box().is_some()) {
            self.edit_selected(|a| {
                if a.text_box().is_some() {
                    a.style.align = h.unwrap_or(a.style.align);
                    a.style.valign = v.unwrap_or(a.style.valign);
                }
            });
        }
        if self.editing.is_some() {
            self.edit_needs_focus = true;
        }
    }

    /// Fit box to text (Alt+Z): the selected notes' boxes drawn tight around their text.
    fn fit_box_to_text(&mut self) {
        self.commit_edit();
        if !self.selected.iter().filter_map(|&id| self.find(id)).any(|a| a.text_box().is_some()) {
            self.toast("Select a note or callout to fit its box to its text".into());
            return;
        }
        self.edit_selected(|a| {
            a.fit_box_to_text();
        });
    }

    /// Sizes the selected notes' text to fill their boxes' width.
    fn fit_text_to_box(&mut self) {
        let notes = self.selected.iter().filter_map(|&id| self.find(id)).filter(|a| a.text_box().is_some() && !text_of(a).trim().is_empty()).count();
        if notes == 0 {
            self.toast("Select a note or callout with text to fit its text to its box".into());
            return;
        }
        self.edit_selected(|a| {
            a.fit_text_to_box();
        });
        if let Some(size) = self.lead_text_size() {
            self.text_size = size;
        }
        // The note being typed: what's typed so far is fitted, and it stays being typed.
        if self.editing.is_some() {
            self.edit_needs_focus = true;
        }
    }

    // -----------------------------------------------------------------------
    // Input

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // A changed key standing in for a command's own key brings that key's
        // modifiers for its own reading only: egui keeps them between frames.
        let held = ctx.input(|i| i.modifiers);
        // An ask for the clipboard not answered by now won't be (nothing on it): a picture
        // pasted with Ctrl+V isn't taken for its answer. (Its answer comes two frames on.)
        if self.paste_req.is_some() && ctx.cumulative_frame_nr() > self.paste_asked + 2 {
            self.paste_req = None;
        }
        self.read_shortcuts(ctx);
        if std::mem::take(&mut self.stood_in) {
            ctx.input_mut(|i| i.modifiers = held);
        }
    }

    fn read_shortcuts(&mut self, ctx: &egui::Context) {
        // Tabs answer even while typing (switching commits the note being typed).
        let n = self.tabs.len();
        let take = |k: Key, m: egui::Modifiers| ctx.input_mut(|i| i.consume_key(m, k));
        let (cmd, cmd_shift) = (egui::Modifiers::COMMAND, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT);
        if take(Key::W, cmd) && (self.path.is_some() || n > 1) {
            self.close_tab(self.cur_tab);
        }
        if n > 1 {
            // Shift first: Ctrl+Tab would also match Ctrl+Shift+Tab.
            if take(Key::Tab, cmd_shift) || take(Key::PageUp, cmd) {
                self.switch_tab((self.cur_tab + n - 1) % n);
            } else if take(Key::Tab, cmd) || take(Key::PageDown, cmd) {
                self.switch_tab((self.cur_tab + 1) % n);
            }
        }
        // Text copied while a cut waits puts something else on the clipboard:
        // that cut stays where it was. (Markups copied say so themselves.)
        let markups_copy = !ctx.egui_wants_keyboard_input() && !self.overview && !self.pages.is_empty() && !self.selected.is_empty();
        if self.cut_ready.is_some() && !markups_copy && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy | egui::Event::Cut))) {
            self.drop_parked_cut();
            self.toast("The cut stays where it was: something else was copied before it was done".into());
        }
        // While the Rotate pages window is up, bare keys are its own (so a
        // Backspace meant for its range can't delete the pages it names):
        // Enter turns them, Escape closes it and nothing else.
        // (A form field being typed in keeps its own Escape.)
        // The question about an earlier file's markups takes them the same way.
        if self.leftover.is_some() {
            if self.info_keys {
                return;
            }
            if self.field_edit.is_none() && take(Key::Escape, egui::Modifiers::NONE) {
                self.leftover = None;
            } else if !ctx.egui_wants_keyboard_input() && take(Key::Enter, egui::Modifiers::NONE) {
                self.start_fresh();
            }
            return;
        }
        if self.rotate_win.is_some() {
            if self.info_keys {
                return;
            }
            if self.field_edit.is_none() && take(Key::Escape, egui::Modifiers::NONE) {
                self.rotate_win = None;
            } else if !ctx.egui_wants_keyboard_input() && take(Key::Enter, egui::Modifiers::NONE) {
                self.apply_rotate_win();
            }
            return;
        }
        if ctx.egui_wants_keyboard_input() || self.info_keys {
            return;
        }
        self.remap_keys(ctx);
        // Read with the key's own modifiers, so a quick Ctrl+K isn't taken for K.
        if take(Key::K, cmd) {
            self.palette = if self.palette.is_some() { None } else { Some(Palette::default()) };
            return;
        }
        if take(Key::T, cmd_shift) {
            let on = !self.tool_panel_on();
            self.set_tool_panel(on);
            return;
        }
        if self.goto.is_some() {
            self.goto_keys(ctx);
            return;
        }
        // Copy, cut and paste come as events of their own (not key presses).
        if !self.overview && !self.pages.is_empty() {
            let (events, at) = ctx.input(|i| (i.events.clone(), i.pointer.hover_pos()));
            for e in events {
                match e {
                    egui::Event::Copy => self.copy_selection(ctx, false),
                    egui::Event::Cut => self.copy_selection(ctx, true),
                    // Ctrl+Shift+V comes as its key alone (egui-winit 0.37 takes only a bare Ctrl+V for
                    // a paste): the clipboard asked for, answered after this frame by its text
                    // (`Paste`, in place) or a picture alone (`PasteImage`). Its release does nothing.
                    // (Asked once while held: a picture isn't placed again for each repeat.)
                    egui::Event::Key { key: Key::V, pressed: true, repeat: false, modifiers, .. } if modifiers.command && modifiers.shift && !modifiers.alt => {
                        self.paste_req = Some((true, None));
                        self.paste_asked = ctx.cumulative_frame_nr();
                        self.v_key.0 = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    }
                    egui::Event::Key { key: Key::V, pressed: true, .. } => self.v_key.0 = true,
                    // Shift+Insert (Windows) pastes text too: what it pasted isn't a Ctrl+V's.
                    egui::Event::Key { key: Key::Insert, pressed: false, .. } => self.v_key = (false, false),
                    // Ctrl+V with a picture alone on the clipboard: no paste event, only its key coming up
                    // (whichever of Ctrl and V comes up first).
                    egui::Event::Key { key: Key::V, pressed: false, .. } => {
                        if std::mem::take(&mut self.v_key) == (false, false) {
                            self.paste_picture(at);
                        }
                    }
                    // A picture alone, asked for (Ctrl+Shift+V, the right-click menu). One that comes
                    // unasked is a Ctrl+V's, placed as its key comes up (read again there, exactly).
                    egui::Event::PasteImage(_) => {
                        if let Some((_, menu_at)) = self.paste_req.take() {
                            self.paste_picture(menu_at.or(at));
                        }
                    }
                    // Ctrl+Shift+V: in place, where they were copied from.
                    egui::Event::Paste(text) => {
                        // Asked for from the right-click menu or by Ctrl+Shift+V: in place or not, where it was opened.
                        let (in_place, at) = match self.paste_req.take() {
                            Some((in_place, menu_at)) => (in_place, menu_at.or(at)),
                            None => {
                                // A Ctrl+V's: its key coming up places no picture.
                                self.v_key.1 = true;
                                (ctx.input(|i| i.modifiers.shift), at)
                            }
                        };
                        if in_place {
                            self.paste_in_place(text, at);
                        } else {
                            self.paste(text, at);
                        }
                    }
                    _ => {}
                }
            }
        }
        let (cmd, shift) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift));
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        if cmd {
            if pressed(Key::O) {
                self.ask = Some(Pick::Open);
            }
            if pressed(Key::N) {
                self.new_doc.get_or_insert_with(NewDoc::default);
            }

            if pressed(Key::E) {
                let alt = ctx.input(|i| i.modifiers.alt);
                self.export(if alt { ExportMode::Editable } else { ExportMode::Flatten }, shift);
            }
            if pressed(Key::Z) {
                if shift { self.redo() } else { self.undo() }
            }
            if pressed(Key::Y) {
                self.redo();
            }
            if pressed(Key::G) {
                if shift { self.ungroup_selected() } else { self.group_selected() }
            }
            if pressed(Key::L) {
                self.toggle_lock();
            }
            // Ctrl+] / Ctrl+[: forward / backward; with Shift, to the front / back.
            let (fwd, back) = (pressed(Key::CloseBracket) || pressed(Key::CloseCurlyBracket), pressed(Key::OpenBracket) || pressed(Key::OpenCurlyBracket));
            if fwd || back {
                self.restack(match (fwd, shift) {
                    (true, true) => Stack::Front,
                    (true, false) => Stack::Forward,
                    (false, false) => Stack::Backward,
                    (false, true) => Stack::Back,
                });
            }
            if pressed(Key::R) {
                self.turn_selected(if shift { Turn::Counterclockwise } else { Turn::Clockwise });
            }
            if pressed(Key::H) && shift {
                self.turn_selected(Turn::FlipHorizontal);
            }
            if pressed(Key::J) && shift {
                self.turn_selected(Turn::FlipVertical);
            }
            if pressed(Key::D) {
                self.duplicate_selected();
            }

            if pressed(Key::A) && self.overview {
                self.page_sel = (0..self.pages.len()).collect();
            }
            if pressed(Key::A) && !self.pages.is_empty() && !self.overview {
                let page = self.current_page();
                self.set_tool(Tool::Select);
                self.selected = self.all_on(page);
            }
            if pressed(Key::Num0) {
                self.fit_width();
            }
            for (i, k) in [Key::B, Key::I, Key::U].into_iter().enumerate() {
                if pressed(k) {
                    self.toggle_format(i);
                }
            }
            if pressed(Key::F) && !self.pages.is_empty() {
                // Reopened with its old text: search again (closing dropped the results).
                if !self.find.open && !self.find.query.trim().is_empty() {
                    self.find.open = true;
                    self.start_search();
                }
                self.find.open = true;
                self.find.focus = true;
            }
            return;
        }
        if pressed(Key::F3) && !self.find.hits.is_empty() {
            self.step_hit(if shift { -1 } else { 1 });
        }
        if pressed(Key::O) && !self.pages.is_empty() {
            self.toggle_overview();
            return;
        }
        if self.overview {
            self.overview_keys(ctx);
            return;
        }
        // Shift+S: snapshot; S alone: the page thumbnails.
        if pressed(Key::S) && shift && !self.pages.is_empty() {
            self.set_tool(Tool::Snapshot);
        } else if pressed(Key::S) {
            self.show_sidebar = !self.show_sidebar;
        }
        if pressed(Key::Backslash) && !self.pages.is_empty() {
            self.toggle_split();
        }
        if pressed(Key::M) {
            self.toggle_right_panel(false);
        }
        // Shift+I: insert an image; I alone: the stamps panel.
        if pressed(Key::I) && shift && !self.pages.is_empty() {
            self.ask = Some(Pick::Picture);
        } else if pressed(Key::I) {
            self.toggle_right_panel(true);
        }
        if pressed(Key::Y) {
            self.show_review = !self.show_review;
        }
        if pressed(Key::U) {
            self.scale_win.open = !self.scale_win.open;
        }
        // (Snap can be turned off mid-measurement, when a catch is in the way.)
        if pressed(Key::F8) {
            self.toggle_snap();
        }
        // A measurement being clicked out: Enter finishes, Esc drops it, Backspace takes back a point.
        if self.building.is_some() {
            if pressed(Key::Enter) {
                self.finish_measure();
            } else if pressed(Key::Escape) {
                self.building = None;
                let what = if self.outlining() {
                    "Outline"
                } else if self.tool == Tool::Breakline {
                    "Break line"
                } else {
                    "Measurement"
                };
                self.toast(format!("{what} cancelled"));
            } else if pressed(Key::Backspace) || pressed(Key::Delete) {
                if let Some((_, pts)) = &mut self.building {
                    pts.pop();
                    if pts.is_empty() {
                        self.building = None;
                    }
                }
            }
            return;
        }
        for (t, _, k) in TOOLS {
            let twin = TOOLS.iter().any(|(o, _, ok)| *ok == k && *o != t);
            if pressed(k) && (!twin || shift == shifted(t)) && !(k == Key::E && shift) {
                self.set_tool(t);
            }
        }
        // Shift+E: erase part of the sheet (E alone measures an area).
        if pressed(Key::E) && shift {
            self.set_tool(Tool::Erase);
        }
        // Shift+X: cut part of the sheet, to paste elsewhere.
        if pressed(Key::X) && shift && !self.pages.is_empty() {
            self.set_tool(Tool::Cut);
        }
        if pressed(Key::Escape) {
            self.escape();
        }
        for (i, k) in COLOR_KEYS.iter().enumerate() {
            if pressed(*k) {
                self.set_color(i);
            }
        }
        if pressed(Key::OpenBracket) {
            if shift { self.step_text_size(-1) } else { self.set_width(self.width - 0.5) }
        }
        if pressed(Key::CloseBracket) {
            if shift { self.step_text_size(1) } else { self.set_width(self.width + 0.5) }
        }
        if pressed(Key::Delete) || pressed(Key::Backspace) {
            self.delete_selected();
        }
        if pressed(Key::Enter) && ctx.input(|i| i.modifiers.alt) {
            self.toggle_info();
        } else if pressed(Key::Enter) {
            if let Some(id) = self.sole().filter(|a| a.text_size().is_some()).map(|a| a.id) {
                if !self.is_locked(id) {
                    self.snapshot();
                }
                self.start_edit(id);
            } else if let Some(id) = self.sole().filter(|a| matches!(a.kind, Kind::Measure { typed: Some(_), .. })).map(|a| a.id) {
                self.start_dim_edit(id);
            }
        }
        if pressed(Key::Q) {
            self.start_matching();
        }
        if pressed(Key::W) {
            self.fit_width();
        }
        // Alt+Z: fit the selected notes' boxes to their text; Z alone: zoom to the selection.
        if pressed(Key::Z) && ctx.input(|i| i.modifiers.alt) {
            self.fit_box_to_text();
        } else if pressed(Key::Z) {
            self.zoom_to_selection();
        }
        if pressed(Key::F) {
            self.fit_page();
        }
        if pressed(Key::G) {
            self.goto = Some(String::new());
        }
        if pressed(Key::F1) || pressed(Key::Questionmark) {
            self.show_help = !self.show_help;
        }
        let center = self.canvas.center();
        if pressed(Key::Plus) || pressed(Key::Equals) {
            self.zoom_at(1.25, center);
        }
        if pressed(Key::Minus) {
            self.zoom_at(0.8, center);
        }
        // With a selection the arrows nudge it (1 screen pixel, Shift 10); otherwise they navigate.
        let nudging = !self.selected.is_empty();
        if nudging && matches!(self.drag, Drag::None) {
            let dirs = [(Key::ArrowLeft, vec2(-1.0, 0.0)), (Key::ArrowRight, vec2(1.0, 0.0)), (Key::ArrowUp, vec2(0.0, -1.0)), (Key::ArrowDown, vec2(0.0, 1.0))];
            let d = dirs.iter().filter(|(k, _)| pressed(*k)).fold(Vec2::ZERO, |s, (_, v)| s + *v);
            if d != Vec2::ZERO {
                let px = if shift { 10.0 } else { 1.0 };
                self.nudge(d * px / self.zoom, ctx.input(|i| i.time));
            }
        }
        let n = self.pages.len();
        if n > 0 {
            let cur = self.current_page();
            if pressed(Key::PageDown) || (!nudging && pressed(Key::ArrowRight)) {
                self.goto_page((cur + 1).min(n - 1));
            }
            if pressed(Key::PageUp) || (!nudging && pressed(Key::ArrowLeft)) {
                self.goto_page(cur.saturating_sub(1));
            }
            if pressed(Key::Home) {
                self.goto_page(0);
            }
            if pressed(Key::End) {
                self.goto_page(n - 1);
            }
        }
        let step = 60.0 / self.zoom;
        if !nudging && pressed(Key::ArrowDown) {
            self.offset.y += step;
        }
        if !nudging && pressed(Key::ArrowUp) {
            self.offset.y -= step;
        }
    }

    /// Esc: cancels a gesture, then closes the find bar, drops a placement or a
    /// scale tool, clears the selection, and finally returns to Select.
    fn escape(&mut self) {
        if self.field_edit.take().is_some() {
            return;
        }
        // Pages being dragged stay where they are.
        if self.page_drag.take().is_some() {
            return;
        }
        // Cancel any gesture in progress (the rest of it is swallowed until release).
        let mut cancelled = false;
        if let Drag::Move { before, .. } | Drag::Handle { before, .. } = std::mem::replace(&mut self.drag, Drag::Ignore) {
            self.annots = before;
            cancelled = true;
        }
        // Then an open properties popover closes (a pinned one stays).
        if !cancelled && self.info_pop.is_some() && !self.prefs.props_pinned {
            self.close_info();
            return;
        }
        if !cancelled && self.matching.take().is_some() {
            self.toast("Match format ended".into());
        } else if self.find.open && !cancelled && self.placing.is_none() {
            // An open find bar goes first: its highlights are what's on top.
            self.close_find();
        } else if matches!(&self.placing, Some(Place::Tool(t)) if t.count.is_some()) {
            self.placing = None;
            self.toast("Counting ended".into());
        } else if self.placing.take().is_some() {
            self.picture_epoch += 1;
            let more = std::mem::take(&mut self.queued_pictures).len();
            self.toast(if more > 0 { format!("Placing cancelled (and {more} more)") } else { "Placing cancelled".into() });
        } else if matches!(self.tool, Tool::Calibrate | Tool::ScaleRegion) {
            self.set_tool(Tool::Select);
        } else if !self.selected.is_empty() {
            self.selected.clear()
        } else {
            self.set_tool(Tool::Select)
        }
    }

    /// Moves the selection by `d` page points. Nudges of the same selection
    /// less than a second apart (a held key) share one undo step.
    fn nudge(&mut self, d: Vec2, now: f64) {
        let free = self.free_selected();
        if free.is_empty() {
            self.say_locked();
            return;
        }
        if now - self.last_nudge.0 > 1.0 || self.last_nudge.1 != self.selected {
            self.snapshot();
        }
        self.last_nudge = (now, self.selected.clone());
        for a in self.annots.iter_mut().filter(|a| free.contains(&a.id)) {
            a.translate(d);
        }
        self.changed();
    }

    /// Scrolls the view by a wheel's `scroll` (smoothed), faster as the turning goes on.
    fn scroll_by(&mut self, scroll: Vec2, now: f64) {
        let dir = if scroll.y.abs() >= scroll.x.abs() { scroll.y.signum() * 2.0 } else { scroll.x.signum() };
        let (start, last, last_dir) = self.scroll_streak;
        let start = if now - last > SCROLL_STREAK_GAP || dir != last_dir { now } else { start };
        self.scroll_streak = (start, now, dir);
        let boost = (1.0 + (now - start - SCROLL_ACCEL_DELAY).max(0.0) * SCROLL_ACCEL_RATE).min(SCROLL_ACCEL_MAX) as f32;
        self.offset -= scroll * SCROLL_SPEED * boost / self.zoom;
    }

    fn canvas_input(&mut self, ui: &Ui, resp: &egui::Response) {
        let ctx = ui.ctx().clone();
        let (hover, scroll, zoom_delta, space, press_origin, latest) = ctx.input(|i| {
            (i.pointer.hover_pos(), i.smooth_scroll_delta, i.zoom_delta(), i.key_down(Key::Space), i.pointer.press_origin(), i.pointer.latest_pos())
        });
        let mods = ctx.input(|i| Mods {
            add: i.modifiers.command || i.modifiers.shift,
            single: i.modifiers.alt,
            ctrl: i.modifiers.command && !i.modifiers.shift,
            shift: i.modifiers.shift,
        });
        self.shift = mods.shift;
        self.hover = hover.filter(|_| resp.hovered());
        self.ask_segments();
        // The highlighter follows text: the page under it has its characters read.
        if self.tool == Tool::Highlight {
            if let Some(pg) = self.hover.and_then(|h| self.page_at(h)) {
                let key = (self.generation, pg);
                if self.ask_chars(key) {
                    if let Some(w) = &self.worker {
                        w.send(Req::Chars { generation: self.generation, page: pg });
                    }
                }
            }
        }

        // A zoom by the wheel turned over this pane, or a pinch.
        if resp.hovered() && zoom_delta != 1.0 && (!self.wheel_turning || self.wheel_on == Some(self.active_left)) {
            if let Some(h) = hover {
                self.zoom_at(zoom_delta, h);
            }
        } else if scroll != Vec2::ZERO && self.wheel_on == Some(self.active_left) {
            // Scrolled where the wheel was turned over this pane (not the sidebar's
            // scroll still easing out as the pointer crosses it).
            self.scroll_by(scroll, ui.input(|i| i.time));
        }

        if resp.dragged_by(PointerButton::Middle) || resp.dragged_by(PointerButton::Secondary) {
            self.offset -= resp.drag_delta() / self.zoom;
            return;
        }

        if self.pages.is_empty() {
            return;
        }

        // Clicking the drawing takes keyboard focus back from toolbar widgets
        // (a focused DragValue/ComboBox would otherwise swallow the shortcuts).
        if resp.is_pointer_button_down_on() && self.editing.is_none() {
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }

        // Primary button.
        if resp.drag_started_by(PointerButton::Primary) {
            let start = press_origin.unwrap_or_default();
            self.begin_drag(start, space, mods);
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = latest {
                self.update_drag(p, resp.drag_delta());
            }
        }
        if resp.drag_stopped_by(PointerButton::Primary) {
            if let Some(p) = latest {
                self.update_drag(p, resp.drag_delta());
            }
            self.end_drag();
        }
        if resp.clicked_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                self.click(p, resp.double_clicked(), mods);
            }
        }

        // Cursor.
        if space || matches!(self.drag, Drag::Pan) {
            ctx.set_cursor_icon(if matches!(self.drag, Drag::Pan) { CursorIcon::Grabbing } else { CursorIcon::Grab });
        } else if resp.hovered() && self.placing.is_some() {
            ctx.set_cursor_icon(CursorIcon::Crosshair);
        } else if resp.hovered() && self.matching.is_some() {
            ctx.set_cursor_icon(CursorIcon::Copy);
        } else if resp.hovered() {
            let icon = match self.tool {
                Tool::Select => {
                    let over = hover.and_then(|h| self.markup_page_at(h).map(|pg| (pg, self.screen_to_page(pg, h))));
                    let handle = over.and_then(|(pg, p)| self.hit_handle(pg, p)).map(|(_, h)| h);
                    match over {
                        // A note's sides and corners show which way they size it.
                        Some(_) if handle.is_some() => match handle.unwrap() {
                            Handle::Box { y: 0, .. } => CursorIcon::ResizeHorizontal,
                            Handle::Box { x: 0, .. } => CursorIcon::ResizeVertical,
                            Handle::Box { x, y } if x == y => CursorIcon::ResizeNwSe,
                            Handle::Box { .. } => CursorIcon::ResizeNeSw,
                            _ => CursorIcon::Crosshair,
                        },
                        Some((pg, p)) if self.hit(pg, p).is_some() => CursorIcon::Move,
                        Some((pg, p)) if !mods.ctrl && self.field_at(pg, p).is_some() => {
                            if let Some(f) = self.field_at(pg, p).map(|i| &self.form[i]) {
                                let r = Rect::from_two_pos(self.page_to_screen(pg, f.rect.min), self.page_to_screen(pg, f.rect.max));
                                ui.painter().rect_stroke(r.expand(1.0), 2.0, Stroke::new(1.5, SEL), egui::StrokeKind::Outside);
                            }
                            CursorIcon::PointingHand
                        }
                        // Ctrl+click on empty space drops a leader on the selected callout.
                        Some((pg, _)) if mods.ctrl && (self.sole_callout(pg).is_some() || self.sole_outline(pg).is_some()) => CursorIcon::Crosshair,
                        _ => CursorIcon::Default,
                    }
                }
                Tool::Text => CursorIcon::Text,
                // Over text the highlighter follows it.
                Tool::Highlight
                    if hover.and_then(|h| self.page_at(h).map(|pg| (pg, self.screen_to_page(pg, h)))).is_some_and(|(pg, p)| {
                        self.page_chars.get(&(self.generation, pg)).is_some_and(|c| crate::pdf::char_at(c, p, 1.0 / self.zoom).is_some())
                    }) && !mods.single =>
                {
                    CursorIcon::Text
                }
                _ => CursorIcon::Crosshair,
            };
            ctx.set_cursor_icon(icon);
        }
    }

    fn begin_drag(&mut self, start: Pos2, space: bool, mods: Mods) {
        if self.editing.is_some() {
            self.commit_edit();
            self.drag = Drag::Ignore;
            return;
        }
        let Some(page) = self.markup_page_at(start) else {
            self.drag = Drag::Pan;
            return;
        };
        if space {
            self.drag = Drag::Pan;
            return;
        }
        let p = self.screen_to_page(page, start);
        if self.placing.is_some() {
            self.drag = Drag::Place { page, start: p, cur: p };
            return;
        }
        if self.matching.is_some() {
            self.drag = Drag::Marquee { page, start: p, cur: p };
            return;
        }
        self.drag = match self.tool {
            Tool::Select => {
                if let Some((id, handle)) = self.hit_handle(page, p) {
                    Drag::Handle { id, handle, before: self.annots.clone() }
                } else if let Some(id) = self.hit(page, p) {
                    if !self.selected.contains(&id) {
                        if !mods.add {
                            self.selected.clear();
                        }
                        self.select_more(self.with_group(id, mods.single));
                    } else if mods.single {
                        // Alt-drag one piece out of a selected group.
                        self.selected = vec![id];
                    }
                    // Markups selected on other pages stay put.
                    // (Locked ones too: they're not moved, but stay picked.)
                    let ids = self.annots.iter().filter(|a| a.page == page && self.selected.contains(&a.id) && !self.is_locked(a.id)).map(|a| a.id).collect();
                    Drag::Move { page, ids, start: p, last: p, before: self.annots.clone(), moved: false }
                } else {
                    if !mods.add {
                        self.selected.clear();
                    }
                    if mods.single {
                        Drag::Lasso { page, pts: vec![p] }
                    } else {
                        Drag::Marquee { page, start: p, cur: p }
                    }
                }
            }
            Tool::Pen => Drag::Pen { page, pts: vec![p] },
            _ => {
                // A highlight started on text follows the text (Alt: a plain box).
                self.text_hl = None;
                if self.tool == Tool::Highlight && !mods.single {
                    if let Some(chars) = self.page_chars.get(&(self.generation, page)) {
                        self.text_hl = crate::pdf::char_at(chars, p, 1.0 / self.zoom);
                    }
                }
                let p = if mods.shift { p } else { self.snap(page, p).0 };
                Drag::Create { page, start: p, cur: p }
            }
        };
    }

    /// The lines of text a highlight dragged from its start character to `cur` covers.
    fn text_hl_lines(&self, page: usize, cur: Pos2) -> Option<Vec<Rect>> {
        let start = self.text_hl?;
        let chars = self.page_chars.get(&(self.generation, page))?;
        let end = crate::pdf::char_at(chars, cur, f32::INFINITY)?;
        Some(crate::pdf::text_lines(chars, start, end))
    }

    /// A highlight along text: one per line, grouped, as one undo step.
    fn add_text_highlight(&mut self, page: usize, lines: Vec<Rect>) {
        if lines.is_empty() {
            return;
        }
        self.snapshot();
        let group = (lines.len() > 1).then(|| self.next_group());
        let mut ids = Vec::new();
        for r in lines {
            let id = self.add(page, Kind::Highlight { rect: r });
            if let Some(a) = self.find_mut(id) {
                a.group = group;
            }
            ids.push(id);
        }
        self.changed();
    }

    fn update_drag(&mut self, screen: Pos2, delta: Vec2) {
        let page = match &self.drag {
            Drag::Create { page, .. } | Drag::Pen { page, .. } | Drag::Move { page, .. } | Drag::Marquee { page, .. } | Drag::Lasso { page, .. } | Drag::Place { page, .. } => {
                Some(*page)
            }
            Drag::Handle { id, .. } => self.find(*id).map(|a| a.page),
            _ => None,
        };
        let p = page.map(|pg| self.screen_to_page(pg, screen)).unwrap_or_default();
        let snapped = page.map(|pg| self.snap(pg, p).0).unwrap_or(p);
        // A point dragged by its handle snaps too (Shift: kept straight instead).
        let p = match self.snap_handle() {
            Some((pg, id)) if !self.shift => self.snap_near(pg, p, Some(id)).0,
            _ => p,
        };
        let min_step = 1.0 / self.zoom;
        match &mut self.drag {
            Drag::Pan => self.offset -= delta / self.zoom,
            // (Kept straight with Shift instead of snapped.)
            Drag::Create { cur, .. } => *cur = if self.shift { p } else { snapped },
            Drag::Marquee { cur, .. } | Drag::Place { cur, .. } => *cur = p,
            Drag::Pen { pts, .. } => {
                if pts.last().is_none_or(|l| (*l - p).length() >= min_step) {
                    pts.push(p);
                }
            }
            // A few pixels apart is close enough for a loop, and keeps testing it cheap.
            Drag::Lasso { pts, .. } => {
                if pts.last().is_none_or(|l| (*l - p).length() >= 4.0 * min_step) {
                    pts.push(p);
                }
            }
            Drag::Move { ids, start, last, moved, .. } => {
                let to = if self.shift { straight(*start, p) } else { p };
                let d = to - *last;
                *last = to;
                if !ids.is_empty() {
                    *moved = true;
                }
                for a in self.annots.iter_mut().filter(|a| ids.contains(&a.id)) {
                    a.translate(d);
                }
            }
            Drag::Handle { id, handle, .. } => {
                let (id, h) = (*id, *handle);
                let shift = self.shift;
                let size = page.and_then(|pg| self.pages.get(pg).copied()).unwrap_or(Vec2::splat(f32::INFINITY));
                if let Some(a) = self.annots.iter_mut().find(|a| a.id == id) {
                    // Shift: a line's end kept straight from its other end; a rectangle square.
                    let p = match (&a.kind, h) {
                        (Kind::Arrow { b, .. } | Kind::Line { b, .. }, Handle::A) if shift => straight(*b, p),
                        (Kind::Arrow { a, .. } | Kind::Line { a, .. }, Handle::B) if shift => straight(*a, p),
                        (Kind::Rect { .. } | Kind::Ellipse { .. } | Kind::Cloud { .. } | Kind::Highlight { .. }, Handle::Corner(fixed)) if shift => square_on(size, fixed, p),
                        _ => p,
                    };
                    Self::apply_handle(a, h, p);
                }
            }
            Drag::None | Drag::Ignore => {}
        }
    }

    fn end_drag(&mut self) {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Create { page, start, cur } => self.create(page, start, cur, true),
            Drag::Pen { page, pts } => {
                if pts.len() >= 2 {
                    self.snapshot();
                    let pts = annot::simplify(&pts, 0.6 / self.zoom);
                    self.add(page, Kind::Pen { pts });
                }
            }
            Drag::Move { ids, before, moved, last, start, .. } => {
                // A drag on what's all locked moved nothing: say why.
                if ids.is_empty() && last != start {
                    self.say_locked();
                }
                if moved {
                    self.undo.push((before, self.scales.clone(), None, None));
                    self.redo.clear();
                    self.changed();
                }
            }
            Drag::Handle { id, before, .. } => {
                // A press on a handle that moved nothing (a double-click) is no undo step.
                let same = |a: Option<&Annot>, b: Option<&Annot>| a.map(serde_json::to_value).transpose().ok() == b.map(serde_json::to_value).transpose().ok();
                if same(self.find(id), before.iter().find(|a| a.id == id)) {
                    return;
                }
                // A polygon's outline mustn't end up crossing itself.
                if self.find(id).is_some_and(|a| matches!(&a.kind, Kind::Poly { pts, closed: true } if measure::not_simple(pts))) {
                    self.annots = before;
                    self.toast("That would make the polygon's outline cross itself".into());
                    return;
                }
                self.undo.push((before, self.scales.clone(), None, None));
                self.redo.clear();
                self.changed();
                // The next placement of this stamp uses the size just chosen.
                if let Some(Kind::Image { rect, image, .. }) = self.find(id).map(|a| a.kind.clone()) {
                    self.remember_width(&image, rect.width());
                }
            }
            Drag::Marquee { page, start, cur } => {
                let hits: Vec<u64> = self.annots.iter().filter(|a| a.page == page && !a.style.flat && boxed(a, start, cur)).map(|a| a.id).collect();
                if self.matching.is_some() {
                    self.give_format(&hits);
                    return;
                }
                for id in hits {
                    self.select_more(self.with_group(id, false));
                }
            }
            Drag::Lasso { page, pts } => {
                for id in self.annots.iter().filter(|a| a.page == page && !a.style.flat && lassoed(a, &pts)).map(|a| a.id).collect::<Vec<_>>() {
                    self.select_more(self.with_group(id, false));
                }
            }
            Drag::Place { page, start, cur } => self.place(page, start, cur),
            _ => {}
        }
    }

    fn click(&mut self, screen: Pos2, double: bool, mods: Mods) {
        let was_editing = self.editing.is_some();
        if was_editing {
            self.commit_edit();
        }
        let Some(page) = self.markup_page_at(screen) else {
            if !was_editing && !mods.add {
                self.selected.clear();
            }
            return;
        };
        let p = self.screen_to_page(page, screen);
        if self.placing.is_some() {
            if !was_editing {
                self.place(page, p, p);
            }
            return;
        }
        if matches!(self.tool, Tool::Length | Tool::Area | Tool::Dimension | Tool::Calibrate | Tool::Polyline | Tool::Polygon | Tool::Erase | Tool::Snapshot | Tool::Cut | Tool::Breakline) && !was_editing {
            // (Shift keeps it straight instead.)
            let p = if mods.shift { p } else { self.snap(page, p).0 };
            self.measure_point(page, p, double, mods.shift);
            return;
        }
        if self.tool == Tool::ScaleRegion {
            self.toast("Drag a box round the detail that has its own scale · Esc cancels".into());
            return;
        }
        // Ctrl+click on empty space with one callout selected adds a leader.
        // This beats the other tool actions, so it works on the click that
        // ends typing and right after placing a callout with C.
        if mods.ctrl && self.hit(page, p).is_none() && self.sole_callout(page).is_some() {
            self.add_leader_at(page, p);
            return;
        }
        // The same with one polyline, polygon or measurement selected adds a
        // corner on its nearest side (Ctrl+click a corner takes it away).
        if mods.ctrl && self.sole_outline(page).is_some_and(|id| self.hit(page, p).is_none_or(|h| h == id)) {
            self.add_vertex_at(page, p);
            return;
        }
        // The click that ends typing is otherwise swallowed.
        if was_editing {
            return;
        }
        if self.matching.is_some() {
            if let Some(id) = self.hit(page, p) {
                let ids = self.with_group(id, mods.single);
                self.give_format(&ids);
            }
            return;
        }
        match self.tool {
            Tool::Select if mods.add => {
                if let Some(id) = self.hit(page, p) {
                    let ids = self.with_group(id, mods.single);
                    if self.selected.contains(&id) {
                        self.selected.retain(|s| !ids.contains(s));
                    } else {
                        self.select_more(ids);
                    }
                }
            }
            Tool::Select if self.hit(page, p).is_none() && self.field_at(page, p).is_some() => {
                self.selected.clear();
                if let Some(i) = self.field_at(page, p) {
                    self.use_field(i);
                }
            }
            Tool::Select => {
                let hit = self.hit(page, p);
                self.selected = hit.map(|id| self.with_group(id, mods.single)).unwrap_or_default();
                // Double-click edits the text under the pointer, even inside a group.
                if let Some(id) = hit.filter(|&id| double && self.find(id).is_some_and(|a| a.text_size().is_some())) {
                    if !self.is_locked(id) {
                        self.snapshot();
                    }
                    self.start_edit(id);
                } else if let Some(id) = hit.filter(|&id| double && self.find(id).is_some_and(|a| matches!(a.kind, Kind::Measure { typed: Some(_), .. }))) {
                    self.start_dim_edit(id);
                }
            }
            Tool::Callout | Tool::Text => self.create(page, p, p, false),
            _ => {
                // Clicking an existing markup with a drawing tool selects it for quick edits.
                if let Some(id) = self.hit(page, p) {
                    self.to_select();
                    self.selected = self.with_group(id, mods.single);
                }
            }
        }
    }

    /// The selected callout when it is the only thing selected on `page`.
    fn sole_callout(&self, page: usize) -> Option<u64> {
        self.sole().filter(|a| a.page == page && !a.style.locked && matches!(&a.kind, Kind::Callout { .. })).map(|a| a.id)
    }

    /// The selected markup when it's one polyline, polygon or measurement on `page`.
    fn sole_outline(&self, page: usize) -> Option<u64> {
        self.sole().filter(|a| a.page == page && !a.style.locked && matches!(&a.kind, Kind::Poly { .. } | Kind::Measure { .. })).map(|a| a.id)
    }

    /// Ctrl+click with one polyline, polygon or measurement selected: a corner
    /// at `p`, put into its side nearest `p`; on one of its corners, that
    /// corner taken away (while it keeps enough to be what it is).
    fn add_vertex_at(&mut self, page: usize, p: Pos2) {
        let Some(id) = self.sole_outline(page) else { return };
        let tol = HIT_PX / self.zoom;
        let Some(a) = self.find(id) else { return };
        let (pts, closed) = match &a.kind {
            Kind::Poly { pts, closed } => (pts.clone(), *closed),
            Kind::Measure { pts, area, .. } => (pts.clone(), *area),
            _ => return,
        };
        let least = if closed { 3 } else { 2 };
        let corner = pts.iter().position(|q| (*q - p).length() <= tol);
        let mut new = pts.clone();
        match corner {
            Some(_) if pts.len() <= least => {
                self.toast(format!("A {} needs at least {least} corners", if closed { "closed shape" } else { "line" }));
                return;
            }
            Some(i) => {
                new.remove(i);
            }
            None => {
                let n = pts.len();
                let sides = if closed { n } else { n.saturating_sub(1) };
                let Some(i) = (0..sides).min_by(|&i, &j| {
                    let d = |k: usize| annot::seg_dist(pts[k], pts[(k + 1) % n], p);
                    d(i).total_cmp(&d(j))
                }) else {
                    return;
                };
                new.insert(i + 1, p);
            }
        }
        // As with dragging a corner: a closed outline mustn't cross itself.
        if closed && measure::not_simple(&new) {
            self.toast("That would make the outline cross itself".into());
            return;
        }
        self.snapshot();
        if let Some(a) = self.find_mut(id) {
            match &mut a.kind {
                Kind::Poly { pts, .. } | Kind::Measure { pts, .. } => *pts = new,
                _ => {}
            }
        }
        self.set_tool(Tool::Select);
        self.changed();
        if corner.is_none() {
            self.toast("Corner added — drag it into place · Ctrl+click a corner to take it away".into());
        }
    }

    /// Ctrl+click on empty space with one callout selected: a new leader whose
    /// arrowhead sits at `tip` and whose tail meets the first leader's bend.
    /// Switches to Select so its tip can be dragged straight away.
    fn add_leader_at(&mut self, page: usize, tip: Pos2) {
        let Some(id) = self.sole_callout(page) else { return };
        self.snapshot();
        if let Some(a) = self.find_mut(id) {
            if let Kind::Callout { leaders, .. } = &mut a.kind {
                leaders.push(tip);
            }
        }
        self.set_tool(Tool::Select);
        self.changed();
        self.toast("Leader added — Ctrl+click again for another · drag its tip to adjust".into());
    }

    fn create(&mut self, page: usize, start: Pos2, end: Pos2, dragged: bool) {
        if self.tool == Tool::Highlight && self.text_hl.is_some() {
            let lines = self.text_hl_lines(page, end);
            self.text_hl = None;
            if let Some(lines) = lines {
                self.add_text_highlight(page, lines);
                return;
            }
        }
        let bounds = Rect::from_min_size(Pos2::ZERO, self.pages[page]);
        // Kept straight, a line stopped at the page's edge stays straight: cut short along itself.
        let straightened = matches!(self.tool, Tool::Line | Tool::Arrow | Tool::Length | Tool::Dimension | Tool::Calibrate | Tool::Polyline | Tool::Breakline) && self.building.is_none();
        let end = if self.shift && straightened {
            straight_on(self.pages[page], start, end)
        } else if self.shift && squares(self.tool) && self.building.is_none() {
            square_on(self.pages[page], start, end)
        } else {
            bounds.clamp(end)
        };
        if matches!(self.tool, Tool::Length | Tool::Area | Tool::Dimension | Tool::Calibrate | Tool::ScaleRegion | Tool::Polyline | Tool::Polygon | Tool::Erase | Tool::Snapshot | Tool::Cut | Tool::Breakline) {
            self.create_measure(page, start, end);
            return;
        }
        let rect = Rect::from_two_pos(start, end);
        let size = self.text_size;
        let tiny = rect.width() < 3.0 / self.zoom.min(1.0) && rect.height() < 3.0 / self.zoom.min(1.0);
        let kind = match self.tool {
            Tool::Callout => {
                let box_w = annot::default_box_w(size);
                let h = annot::box_rect(Pos2::ZERO, box_w, "", size).height();
                let target = if dragged && (end - start).length() * self.zoom > 12.0 {
                    end
                } else {
                    // Quick note: up and to the right, flipped inward near page edges.
                    let off = 50.0 / self.zoom.max(0.05);
                    let dx = if start.x + off + box_w <= bounds.max.x { off } else { -off };
                    let dy = if start.y - off - h / 2.0 >= 0.0 { -off } else { off };
                    start + vec2(dx, dy)
                };
                let x = if target.x >= start.x { target.x } else { target.x - box_w };
                let pos = pos2(
                    x.clamp(0.0, (bounds.max.x - box_w).max(0.0)),
                    (target.y - h / 2.0).clamp(0.0, (bounds.max.y - h).max(0.0)),
                );
                Kind::Callout { anchor: start, pos, box_w, text: String::new(), size, leaders: Vec::new() }
            }
            Tool::Text => {
                let drawn = dragged && rect.width() > 4.0 * size;
                let box_w = if drawn { rect.width() } else { annot::default_box_w(size) };
                // A drawn box is where it was drawn; a click puts the first line's
                // text where it was clicked (the box's padding round it).
                let at = if drawn { rect.min } else { start - vec2(annot::pad(size), annot::pad(size) + annot::line_h(size) / 2.0) };
                let h = annot::box_rect(Pos2::ZERO, box_w, "", size).height();
                let x = at.x.clamp(0.0, (bounds.max.x - box_w).max(0.0));
                let y = at.y.clamp(0.0, (bounds.max.y - h).max(0.0));
                Kind::Text { pos: pos2(x, y), box_w, text: String::new(), size }
            }
            _ if tiny => return,
            Tool::Cloud => Kind::Cloud { rect },
            Tool::Rect => Kind::Rect { rect },
            Tool::Ellipse => Kind::Ellipse { rect },
            Tool::Highlight => Kind::Highlight { rect },
            Tool::Arrow => Kind::Arrow { a: start, b: end },
            Tool::Line => Kind::Line { a: start, b: end },
            Tool::Select | Tool::Pen | Tool::Length | Tool::Area | Tool::Dimension | Tool::Calibrate | Tool::ScaleRegion | Tool::Polyline | Tool::Polygon | Tool::Erase | Tool::Snapshot | Tool::Cut | Tool::Breakline => return,
        };
        self.snapshot();
        let is_text = matches!(kind, Kind::Callout { .. } | Kind::Text { .. });
        let explicit_w = match &kind {
            Kind::Text { box_w, .. } if dragged && rect.width() > 4.0 * size => Some(*box_w),
            _ => None,
        };
        let id = self.add(page, kind);
        if let Some(a) = self.find_mut(id) {
            a.wrap_w = explicit_w;
            // A box drawn taller than a line keeps the height drawn.
            if explicit_w.is_some() && rect.height() > 2.0 * annot::pad(size) + annot::line_h(size) {
                a.style.box_h = Some(rect.height());
            }
        }
        if is_text {
            self.start_edit(id);
        }
    }

    // -----------------------------------------------------------------------
    // Measuring

    fn toggle_snap(&mut self) {
        self.prefs.snap = !self.prefs.snap;
        self.prefs_dirty = true;
        self.toast(if self.prefs.snap { "Snap on: measurements and lines catch line ends and corners · F8 turns it off" } else { "Snap off · F8 turns it on" }.into());
    }

    /// Whether the tool in hand snaps its points (F8 turns snapping off).
    fn snapping(&self) -> bool {
        // (A break line's third click picks the side to hide: as clicked.)
        let siding = self.tool == Tool::Breakline && self.building.as_ref().is_some_and(|(_, pts)| pts.len() >= 2);
        self.prefs.snap && !siding && self.placing.is_none() && self.matching.is_none() && matches!(self.tool, Tool::Length | Tool::Area | Tool::Dimension | Tool::Calibrate | Tool::Polyline | Tool::Polygon | Tool::Line | Tool::Arrow | Tool::Breakline)
    }

    /// `p` on `page`, caught by what's near it (within the pick distance on
    /// screen) when the tool snaps: a corner or end of a markup or of a line
    /// drawn on the sheet, else a point along a drawn line. Also whether it was.
    fn snap(&self, page: usize, p: Pos2) -> (Pos2, bool) {
        if !self.snapping() {
            return (p, false);
        }
        self.snap_near(page, p, None)
    }

    /// Has the drawing's lines read where snapping will want them.
    fn ask_segments(&mut self) {
        // Snapping tools: the page under the pointer. With Select, a sole selected
        // markup's page, for its points dragged by a handle.
        let page = if self.snapping() {
            self.hover.and_then(|h| self.page_at(h))
        } else if self.prefs.snap && self.tool == Tool::Select {
            self.sole().filter(|a| !a.style.locked && Self::handles(a).iter().any(|(h, _)| Self::snaps(*h))).map(|a| a.page)
        } else {
            None
        };
        let Some(pg) = page else { return };
        let key = (self.generation, pg);
        if !self.page_segs.contains_key(&key) && self.segs_asked.insert(key) {
            if let Some(w) = &self.worker {
                w.send(Req::Segments { generation: self.generation, page: pg });
            }
        }
    }

    /// Whether a point dragged by handle `h` snaps: a line's or arrow's end, a
    /// measurement's or outline's point (not a callout's tip, placed as clicked).
    fn snaps(h: Handle) -> bool {
        matches!(h, Handle::A | Handle::B | Handle::Vertex(_))
    }

    /// The markup (page and id) whose point is being dragged by its handle, when
    /// that point snaps (F8).
    fn snap_handle(&self) -> Option<(usize, u64)> {
        let Drag::Handle { id, handle, .. } = &self.drag else { return None };
        if !self.prefs.snap || !Self::snaps(*handle) {
            return None;
        }
        self.find(*id).map(|a| (a.page, a.id))
    }

    /// `snap`, whatever the tool, leaving out markup `skip`'s own points (the
    /// one being reshaped: its point under the pointer would catch itself).
    fn snap_near(&self, page: usize, p: Pos2, skip: Option<u64>) -> (Pos2, bool) {
        let tol = HIT_PX / self.zoom;
        // Back on an outline's first point, where a click closes it: there.
        let building = self.building.as_ref().filter(|(pg, _)| *pg == page).map(|(_, pts)| &pts[..]).unwrap_or(&[]);
        if self.closes_on(building, p) {
            return (building[0], true);
        }
        let segs = self.page_segs.get(&(self.generation, page));
        let mut best: Option<(f32, Pos2)> = None;
        let mut consider = |q: Pos2| {
            let d = (q - p).length();
            if d <= tol && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, q));
            }
        };
        // Erased areas (and their place in the stack): what's under them doesn't catch.
        let erased: Vec<(usize, &[Pos2])> = self.annots.iter().enumerate().filter(|(_, a)| a.page == page && a.style.erase).filter_map(|(i, a)| match &a.kind {
            Kind::Poly { pts, .. } => Some((i, &pts[..])),
            _ => None,
        }).collect();
        let shown_over = |q: Pos2, from: usize| !erased.iter().any(|(i, e)| *i >= from && annot::inside(e, q));
        let shown = |q: Pos2| shown_over(q, 0);
        for (i, a) in self.annots.iter().enumerate().filter(|(_, a)| a.page == page && !a.style.erase && Some(a.id) != skip) {
            for q in a.snap_points() {
                // A flattened markup goes into the sheet, under erasures made after it.
                if !a.style.flat || shown_over(q, i) {
                    consider(q);
                }
            }
        }
        // A length's points already clicked out: the one it runs from (so a double-click
        // lands where its first click caught), and earlier ones clear of it (so one
        // beside it isn't caught finishing there). Outlines catch only their first
        // point, closing them: another would touch the outline itself.
        if self.tool == Tool::Length {
            if let Some(&last) = building.last() {
                for &q in building.iter().filter(|q| **q == last || (**q - last).length() > 2.0 * tol) {
                    consider(q);
                }
            }
        }
        // Only the drawn lines near the pointer count (a quick test on each first),
        // and not where they're erased.
        let near_p = |s: &[Pos2; 2]| s[0].x.min(s[1].x) - tol <= p.x && p.x <= s[0].x.max(s[1].x) + tol && s[0].y.min(s[1].y) - tol <= p.y && p.y <= s[0].y.max(s[1].y) + tol;
        for s in segs.iter().flat_map(|v| v.iter()).filter(|s| near_p(s)) {
            for q in [s[0], s[1]] {
                if shown(q) {
                    consider(q);
                }
            }
        }
        let sheet = Rect::from_min_size(Pos2::ZERO, self.pages.get(page).copied().unwrap_or(Vec2::INFINITY));
        if let Some((_, q)) = best {
            return (sheet.clamp(q), true);
        }
        // Along a line: the nearest point on it, from closer in.
        let near = tol * 0.6;
        let mut on: Option<(f32, Pos2)> = None;
        for s in segs.iter().flat_map(|v| v.iter()).filter(|s| near_p(s)) {
            let q = annot::nearest_on(s[0], s[1], p);
            let d = (q - p).length();
            if d <= near && on.is_none_or(|(b, _)| d < b) && shown(q) {
                on = Some((d, q));
            }
        }
        on.map_or((p, false), |(_, q)| (sheet.clamp(q), true))
    }

    /// A click with a measuring tool: starts a measurement, adds a point, or
    /// finishes it (double-click, the area's first point again, or a
    /// calibration line's second point).
    fn measure_point(&mut self, page: usize, p: Pos2, double: bool, shift: bool) {
        let p = Rect::from_min_size(Pos2::ZERO, self.pages[page]).clamp(p);
        let tol = HIT_PX / self.zoom;
        let (area, calibrating) = (matches!(self.tool, Tool::Area | Tool::Polygon | Tool::Erase | Tool::Snapshot | Tool::Cut), matches!(self.tool, Tool::Calibrate | Tool::Dimension));
        let Some((pg, pts)) = &mut self.building else {
            self.building = Some((page, vec![p]));
            if self.tool == Tool::Dimension {
                self.toast("Click the dimension's other end · Shift keeps it straight · Esc drops it".into());
            } else if self.tool == Tool::Breakline {
                self.toast("Click the break line's other end · Shift keeps it straight · Esc drops it".into());
            } else if !calibrating {
                let finish = if area { "click the first point or double-click to close" } else { "double-click or Enter to finish" };
                self.toast(format!("Click the next point · {finish} · Shift squares it · Backspace takes one back · Esc drops it"));
            }
            return;
        };
        if *pg != page {
            let other = *pg + 1;
            let what = if matches!(self.tool, Tool::Polyline | Tool::Polygon) { "outline" } else { "measurement" };
            self.toast(format!("Finish the {what} on page {other} first (Enter), or Esc to drop it"));
            return;
        }
        let last = *pts.last().unwrap();
        // A break line's side is anywhere off it: no straightening, no double-click to finish.
        if self.tool == Tool::Breakline {
            if pts.len() == 1 {
                let p = if shift { straight_on(self.pages[page], last, p) } else { p };
                if (p - last).length() * self.zoom >= 3.0 {
                    pts.push(p);
                    self.toast("Now click on the side to hide, as far out as it should go · Esc drops it".into());
                }
            } else {
                let (a, b) = (pts[0], pts[1]);
                self.building = None;
                self.add_breakline(page, a, b, p);
            }
            return;
        }
        let p = if shift { straight_on(self.pages[page], last, p) } else { p };
        // egui counts any two clicks within 0.3 s as a double-click, wherever they
        // land: clicking corners out quickly would finish the line and start
        // another. Only a second click on the point just placed finishes it.
        let double = double && (p - last).length() <= tol;
        // Back on the first point: an area or polygon closes, and so does a
        // polyline, which becomes a polygon.
        let closes = (area || self.tool == Tool::Polyline) && pts.len() >= 3 && (pts[0] - p).length() <= tol;
        if closes && self.tool == Tool::Polyline {
            let (page, pts) = self.building.take().unwrap();
            if measure::not_simple(&pts) {
                self.building = Some((page, pts));
                self.toast("The outline crosses itself: Backspace to take back a point, or Esc to drop it".into());
            } else {
                self.add_poly(page, pts, true);
            }
            return;
        }
        // The second click of a double-click lands on the first.
        if !closes && (p - last).length() > 2.0 / self.zoom {
            pts.push(p);
        }
        if double || closes || (calibrating && pts.len() >= 2) {
            self.finish_measure();
        }
    }

    /// Ends the measurement being clicked out, adding it if it has enough
    /// points; a calibration line goes to the scale window instead.
    fn finish_measure(&mut self) {
        let Some((page, pts)) = self.building.take() else { return };
        match self.tool {
            Tool::Calibrate if pts.len() >= 2 => self.set_calibration(page, pts[0], pts[pts.len() - 1]),
            Tool::Length if pts.len() >= 2 => self.add_measure(page, pts, false),
            Tool::Dimension if pts.len() >= 2 => self.add_dimension(page, pts[0], pts[pts.len() - 1]),
            Tool::Area if pts.len() >= 3 && measure::crosses_itself(&pts) => {
                // Keep it going, so Backspace can take back the point that crossed.
                self.building = Some((page, pts));
                self.toast("The outline crosses itself: Backspace to take back a point, or Esc to drop it".into());
            }
            Tool::Area if pts.len() >= 3 => self.add_measure(page, pts, true),
            Tool::Area => self.toast("An area needs at least three points".into()),
            Tool::Polyline if pts.len() >= 2 => self.add_poly(page, pts, false),
            Tool::Polygon if pts.len() >= 3 && measure::not_simple(&pts) => {
                self.building = Some((page, pts));
                self.toast("The outline crosses itself: Backspace to take back a point, or Esc to drop it".into());
            }
            Tool::Polygon if pts.len() >= 3 => self.add_poly(page, pts, true),
            Tool::Polygon => self.toast("A polygon needs at least three points".into()),
            Tool::Erase | Tool::Snapshot | Tool::Cut if pts.len() >= 3 && measure::not_simple(&pts) => {
                self.building = Some((page, pts));
                self.toast("The outline crosses itself: Backspace to take back a point, or Esc to drop it".into());
            }
            Tool::Erase if pts.len() >= 3 => self.add_erase(page, pts),
            Tool::Snapshot if pts.len() >= 3 => self.take_snapshot(page, pts, false),
            Tool::Cut if pts.len() >= 3 => self.take_snapshot(page, pts, true),
            Tool::Erase | Tool::Snapshot | Tool::Cut => self.toast("An outline needs at least three points".into()),
            _ => {}
        }
    }

    /// A drag with a measuring tool: one segment, a rectangle, a calibration
    /// line or a scale region. While clicking out a measurement, its end is the next point.
    fn create_measure(&mut self, page: usize, start: Pos2, end: Pos2) {
        if self.building.is_some() {
            self.measure_point(page, end, false, self.shift);
            return;
        }
        if (end - start).length() * self.zoom < 3.0 {
            if self.tool != Tool::ScaleRegion {
                self.measure_point(page, start, false, false);
            }
            return;
        }
        let squared = if self.shift { straight_on(self.pages[page], start, end) } else { end };
        match self.tool {
            Tool::Length => self.add_measure(page, vec![start, squared], false),
            Tool::Dimension => self.add_dimension(page, start, squared),
            Tool::Area => {
                let r = Rect::from_two_pos(start, end);
                if r.width().min(r.height()) * self.zoom >= 3.0 {
                    self.add_measure(page, annot::rect_pts(r), true);
                }
            }
            Tool::Polyline => self.add_poly(page, vec![start, squared], false),
            Tool::Polygon => {
                let r = Rect::from_two_pos(start, end);
                if r.width().min(r.height()) * self.zoom >= 3.0 {
                    self.add_poly(page, annot::rect_pts(r), true);
                }
            }
            Tool::Erase | Tool::Snapshot | Tool::Cut => {
                let r = Rect::from_two_pos(start, end);
                if r.width().min(r.height()) * self.zoom >= 3.0 {
                    match self.tool {
                        Tool::Erase => self.add_erase(page, annot::rect_pts(r)),
                        t => self.take_snapshot(page, annot::rect_pts(r), t == Tool::Cut),
                    }
                }
            }
            Tool::Calibrate => self.set_calibration(page, start, squared),
            // Drawn: the side to hide comes next.
            Tool::Breakline => {
                self.building = Some((page, vec![start, squared]));
                self.toast("Now click on the side to hide, as far out as it should go · Esc drops it".into());
            }
            Tool::ScaleRegion => {
                // A calibration line drawn before belongs to the whole page it's on, not this region.
                self.scale_win.calib = None;
                self.scale_win.target = Some((page, Rect::from_two_pos(start, end)));
                self.scale_win.open = true;
                self.to_select();
                self.toast("Region drawn: now choose or calibrate its scale in the scale window".into());
            }
            _ => {}
        }
    }

    /// Whether a click at `p` would close the outline being clicked out `pts`:
    /// back on its first point, for an area, polygon or polyline of three points or more.
    fn closes_on(&self, pts: &[Pos2], p: Pos2) -> bool {
        matches!(self.tool, Tool::Area | Tool::Polygon | Tool::Polyline | Tool::Erase | Tool::Snapshot | Tool::Cut) && pts.len() >= 3 && (pts[0] - p).length() <= HIT_PX / self.zoom
    }

    /// Whether the tool clicks out a polyline or polygon (rather than a measurement).
    fn outlining(&self) -> bool {
        matches!(self.tool, Tool::Polyline | Tool::Polygon | Tool::Erase | Tool::Snapshot | Tool::Cut)
    }

    /// Erases the part of page `page` inside `pts`: paper white over the sheet
    /// and its flattened markups, under the rest (a flattened markup of its own).
    fn add_erase(&mut self, page: usize, pts: Vec<Pos2>) {
        self.snapshot();
        let id = self.add(page, Kind::Poly { pts, closed: true });
        if let Some(a) = self.find_mut(id) {
            a.style = Style { erase: true, flat: true, ..Style::default() };
        }
        self.selected.clear();
        self.toast("Erased from the sheet (markups stay) · Ctrl+Z to undo".into());
    }

    /// Asks for a picture of the part of page `page` inside `pts` (the sheet
    /// and its flattened markups), for the clipboard; `cut`: and once it's
    /// there, erases that part (Cut content).
    fn take_snapshot(&mut self, page: usize, pts: Vec<Pos2>, cut: bool) {
        let Some(w) = &self.worker else { return };
        // The sheet as accepted: proposed erasures aren't part of it yet.
        let (flat, flat_key) = (self.flat_on(page, false), self.flat_key(page, false));
        w.send(Req::Snapshot { generation: self.generation, page, outline: pts, scale: SNAPSHOT_DPI / 72.0, flat, flat_key, cut });
        self.toast(if cut { "Cutting…" } else { "Taking the snapshot…" }.into());
    }

    /// A snapshot came back: onto the clipboard, and kept to know it when pasted.
    fn snapshot_taken(&mut self, r: Result<(egui::ColorImage, Vec2), String>, cut: Option<(u64, usize, Vec<Pos2>)>) {
        // A cut erases its area only once its own picture is safely on the
        // clipboard, and only on the sheets it was taken from.
        match r {
            Ok((image, size)) => {
                let copied = self.copy_picture(&image).map(|()| (image.size, size, pixel_print(image.as_raw())));
                self.snapshot_copied(copied, cut);
            }
            Err(e) => self.toast(format!("Couldn't {}: {e}", if cut.is_some() { "cut (nothing erased)" } else { "take the snapshot" })),
        }
    }

    /// The snapshot is on the clipboard (its size in pixels and points, and
    /// its print), or why not; a cut's area is erased only if it is.
    fn snapshot_copied(&mut self, copied: Result<([usize; 2], Vec2, u64), String>, cut: Option<(u64, usize, Vec<Pos2>)>) {
        match copied {
            Ok(grab) => {
                self.grab = Some(grab);
                match cut {
                    Some((generation, page, pts)) if generation == self.generation && page < self.pages.len() => {
                        if self.mid_edit() {
                            // Not in the middle of something: erased once it's done.
                            let note = Self::dropped_note(self.drop_parked_cut());
                            self.cut_ready = Some((generation, page, pts));
                            self.toast(format!("Cut copied · erased once you finish what you're doing{note}"));
                        } else {
                            let note = Self::dropped_note(self.drop_parked_cut());
                            self.finish_cut(page, pts);
                            self.status.push_str(note);
                        }
                    }
                    Some(_) => {
                        let note = Self::dropped_note(self.drop_parked_cut());
                        self.toast(format!("Copied, but not erased: the document changed meanwhile · Ctrl+V pastes it{note}"));
                    }
                    None => {
                        let note = Self::dropped_note(self.drop_parked_cut());
                        self.toast(format!("Snapshot copied · Ctrl+V pastes it on a sheet, or in another program{note}"));
                    }
                }
            }
            Err(e) => self.toast(format!("Couldn't put the {} on the clipboard: {e}", if cut.is_some() { "cut (nothing erased)" } else { "snapshot" })),
        }
    }

    /// Whether a drag, an outline being clicked out or a note being typed is under way.
    fn mid_edit(&self) -> bool {
        // (Drag::Ignore is what Esc leaves: nothing under way.)
        !matches!(self.drag, Drag::None | Drag::Pan | Drag::Ignore) || self.building.is_some() || self.editing.is_some() || self.dim_edit.is_some() || self.field_edit.is_some()
    }

    /// A newer picture is on the clipboard: a parked cut's area stays (its
    /// own picture is gone).
    fn drop_parked_cut(&mut self) -> bool {
        self.cut_ready.take().is_some()
    }

    /// What to add to the next message when a parked cut was dropped.
    fn dropped_note(dropped: bool) -> &'static str {
        if dropped {
            " · the cut before it stays where it was (its picture is no longer on the clipboard)"
        } else {
            ""
        }
    }

    /// Erases a cut's area (its picture is on the clipboard): one undo step.
    fn finish_cut(&mut self, page: usize, pts: Vec<Pos2>) {
        self.add_erase(page, pts);
        self.toast("Cut to the clipboard (markups stay) · Ctrl+V pastes it where it should go · Ctrl+Z puts it back".into());
    }

    /// A cut that came back mid-drag or mid-edit, erased once that's over
    /// (if the sheets are still the ones it was taken from).
    fn settle_cut(&mut self) {
        if self.mid_edit() {
            return;
        }
        if let Some((generation, page, pts)) = self.cut_ready.take() {
            if generation == self.generation && page < self.pages.len() {
                self.finish_cut(page, pts);
            } else {
                self.toast("Copied, but not erased: the document changed meanwhile · Ctrl+V pastes it".into());
            }
        }
    }

    /// Puts `image` on the clipboard, saying why not (egui's own copy keeps
    /// that to its log). Another program can hold the clipboard for a moment
    /// (on Windows, a clipboard manager or a remote session): tried again
    /// a few times before giving up.
    fn copy_picture(&mut self, image: &egui::ColorImage) -> Result<(), String> {
        let data = || arboard::ImageData { width: image.width(), height: image.height(), bytes: std::borrow::Cow::Borrowed(image.as_raw()) };
        let mut last = String::new();
        for attempt in 0..5 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            if self.clipboard.is_none() {
                match arboard::Clipboard::new() {
                    Ok(c) => self.clipboard = Some(c),
                    Err(e) => {
                        last = e.to_string();
                        continue;
                    }
                }
            }
            match self.clipboard.as_mut().map(|c| c.set_image(data())) {
                Some(Ok(())) => return Ok(()),
                // The picture itself couldn't be made: no use trying again.
                Some(Err(e @ arboard::Error::ConversionFailure)) => return Err(e.to_string()),
                Some(Err(e)) => last = e.to_string(),
                None => {}
            }
        }
        Err(last)
    }

    /// A break line from `a` to `b`, erasing the sheet on `side`'s side as far out as `side`
    /// (and the flattened markups there; other markups stay): the line and the erased area
    /// are grouped, so they move, turn and delete together. One undo step.
    fn add_breakline(&mut self, page: usize, a: Pos2, b: Pos2, side: Pos2) {
        let Some((line, hidden)) = annot::breakline(a, b, side, self.pages[page]) else {
            self.toast("Click a little way off the break line, on the side to hide".into());
            return;
        };
        self.snapshot();
        let group = self.next_group();
        let erase = self.add(page, Kind::Poly { pts: hidden, closed: true });
        let id = self.add(page, Kind::Poly { pts: line, closed: false });
        for (i, x) in [(erase, true), (id, false)] {
            if let Some(m) = self.find_mut(i) {
                m.group = Some(group);
                if x {
                    m.style = Style { erase: true, flat: true, ..Style::default() };
                } else {
                    // A break line is drawn plain, whatever line type or ends are in use.
                    m.style.line = None;
                    m.style.breakline = true;
                }
            }
        }
        self.selected = vec![id, erase];
        self.toast("Break line drawn: the drawing past it is hidden · drag the line to move both · Ctrl+Z to undo".into());
    }

    fn add_poly(&mut self, page: usize, pts: Vec<Pos2>, closed: bool) {
        self.snapshot();
        self.add(page, Kind::Poly { pts, closed });
    }

    /// A dimension line from `a` to `b` whose value is typed in: placed, then
    /// its value edited.
    fn add_dimension(&mut self, page: usize, a: Pos2, b: Pos2) {
        if (b - a).length() * self.zoom < 3.0 {
            return;
        }
        self.snapshot();
        let id = self.add(page, Kind::Measure { pts: vec![a, b], area: false, name: String::new(), value: String::new(), typed: Some(String::new()), size: self.text_size });
        self.start_dim_edit(id);
    }

    /// Starts typing a dimension's value.
    fn start_dim_edit(&mut self, id: u64) {
        if self.is_locked(id) {
            self.selected = vec![id];
            self.say_locked();
            return;
        }
        let Some(Kind::Measure { typed: Some(t), .. }) = self.find(id).map(|a| &a.kind) else { return };
        self.dim_edit = Some((id, t.clone()));
        self.selected = vec![id];
    }

    /// Ends typing a dimension's value: an empty new one is dropped.
    fn commit_dim_edit(&mut self) {
        let Some((id, text)) = self.dim_edit.take() else { return };
        let text = text.trim().to_string();
        let Some(a) = self.find(id) else { return };
        let Kind::Measure { typed: Some(old), .. } = &a.kind else { return };
        if text.is_empty() && old.is_empty() {
            self.annots.retain(|a| a.id != id);
            self.selected.retain(|&s| s != id);
            self.changed();
            return;
        }
        if text.is_empty() || &text == old {
            return;
        }
        if !old.is_empty() {
            self.snapshot();
        }
        if let Some(Kind::Measure { typed, .. }) = self.find_mut(id).map(|a| &mut a.kind) {
            *typed = Some(text);
        }
        measure::relabel(&mut self.annots, &self.scales, self.prefs.units);
        self.changed();
    }

    /// The box a dimension's value is typed in, over where it's drawn.
    fn dim_editor(&mut self, ctx: &egui::Context) {
        let Some((id, mut text)) = self.dim_edit.clone() else { return };
        let Some(a) = self.find(id) else {
            self.dim_edit = None;
            return;
        };
        let Kind::Measure { pts, size, .. } = &a.kind else { return };
        let mid = pts[0] + (pts[pts.len() - 1] - pts[0]) * 0.5;
        let fs = (size * self.zoom).max(9.0);
        let at = self.page_to_screen(a.page, mid);
        let w = (fs * 8.0).max(90.0);
        let out = egui::Area::new(egui::Id::unique("greenline-dim-edit"))
            .fixed_pos(at - vec2(w / 2.0, fs * 0.9))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(2)).show(ui, |ui| {
                    egui::TextEdit::singleline(&mut text)
                        .id(egui::Id::unique(("greenline-dim-edit", id)))
                        .hint_text("e.g. 12'-6\"")
                        .desired_width(w)
                        .font(FontId::new(fs.min(28.0), helv()))
                        .show(ui)
                        .response
                })
                .inner
            })
            .inner;
        if !out.has_focus() && !out.lost_focus() {
            out.request_focus();
        }
        if let Some(e) = self.dim_edit.as_mut() {
            e.1 = text;
        }
        if out.lost_focus() || ctx.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::Enter)) {
            self.commit_dim_edit();
        }
    }

    fn add_measure(&mut self, page: usize, pts: Vec<Pos2>, area: bool) {
        self.snapshot();
        let id = self.add(page, Kind::Measure { pts, area, name: String::new(), value: String::new(), typed: None, size: self.text_size });
        measure::relabel(&mut self.annots, &self.scales, self.prefs.units);
        let Some(a) = self.find(id) else { return };
        let msg = if let Kind::Measure { pts, .. } = &a.kind {
            match measure::scale_for(&self.scales, page, pts) {
                Some(_) => format!("{}: {}", a.kind_name(), a.label()),
                None => format!("No scale on page {} yet: press U to set one", page + 1),
            }
        } else {
            String::new()
        };
        self.toast(msg);
    }

    fn set_calibration(&mut self, page: usize, a: Pos2, b: Pos2) {
        self.to_select();
        if (b - a).length() * self.zoom < 10.0 {
            self.toast("Calibration line too short: zoom in and drag along a longer dimension".into());
            return;
        }
        if let Some((rp, _)) = self.scale_win.target.filter(|(rp, _)| *rp != page) {
            self.toast(format!("The new region is on page {}: calibrate along a dimension there, or go back to the whole page", rp + 1));
            return;
        }
        self.scale_win.calib = Some((page, a, b));
        self.scale_win.calib_text.clear();
        self.scale_win.open = true;
        self.toast("Type the line's real length in the scale window".into());
    }

    /// The page the scale window is working on.
    fn scale_page(&self) -> usize {
        self.scale_win.calib.map(|c| c.0).or(self.scale_win.target.map(|t| t.0)).unwrap_or_else(|| self.current_page())
    }

    /// Sets `page`'s scale (or the scale window's target region's), replacing the one it had.
    fn apply_scale(&mut self, page: usize, per_pt: f64, label: String) {
        if !(per_pt.is_finite() && per_pt > 0.0) {
            self.toast("That scale can't be used".into());
            return;
        }
        let region = self.scale_win.target.filter(|(p, _)| *p == page).map(|(_, r)| r);
        self.snapshot();
        self.scales.retain(|s| !(s.page == page && s.region == region));
        self.scales.push(Scale { page, region, per_pt, label: label.clone() });
        self.scale_win.target = None;
        self.scale_win.calib = None;
        self.scale_win.calib_text.clear();
        self.changed();
        let what = if region.is_some() { format!("Page {} region", page + 1) } else { format!("Page {}", page + 1) };
        self.toast(format!("{what} scale: {label} · check it against a dimension on the sheet"));
    }

    fn scale_window(&mut self, ctx: &egui::Context) {
        if !self.scale_win.open || self.pages.is_empty() {
            return;
        }
        let page = self.scale_page().min(self.pages.len() - 1);
        if let Some(w) = &self.worker {
            if self.scale_win.asked.insert(page) {
                w.send(Req::PageText { generation: self.generation, page });
            }
        }
        let units = self.prefs.units;
        let target = self.scale_win.target.filter(|(p, _)| *p == page).map(|(_, r)| r);
        let mut open = true;
        let mut apply: Option<(f64, String)> = None;
        let mut remove = None;
        let mut show = None;
        let mut fix: Option<(usize, f64, String)> = None;
        let mut copy_all = false;
        egui::Window::new("Scale").open(&mut open).resizable(false).default_pos(self.canvas.right_top() + vec2(-330.0, 20.0)).show(ctx, |ui| {
            ui.set_max_width(300.0);
            let current = if target.is_some() { None } else { self.scales.iter().find(|s| s.page == page && s.region.is_none()).cloned() };
            ui.label(egui::RichText::new(format!("Page {}{}", page + 1, if target.is_some() { " · new region" } else { "" })).strong());
            ui.label(match (&current, target) {
                (_, Some(_)) => "Set this region's scale:".to_string(),
                (Some(s), None) => format!("Scale: {}", s.label),
                (None, None) => "No scale yet: measurements read \"no scale\"".to_string(),
            });
            ui.horizontal(|ui| {
                ui.label("Drawing scale");
                egui::ComboBox::from_id_salt("scale-preset").selected_text("Choose…").height(420.0).show_ui(ui, |ui| {
                    for (label, ratio) in measure::PRESETS {
                        if ui.selectable_label(false, *label).clicked() {
                            apply = Some((Scale::from_ratio(page, None, *ratio, label).per_pt, label.to_string()));
                        }
                    }
                });
            });
            let found_at = self.scale_win.found_at.get(&page).cloned().unwrap_or_default();
            // A new region: the scales written inside it first (a detail's title says its scale).
            let inside = target.map(|r| measure::written_in(&found_at, r)).unwrap_or_default();
            if !inside.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Written inside it:");
                    for (label, ratio) in &inside {
                        if ui.button(egui::RichText::new(label).strong()).on_hover_text("Written inside this region. Use it for the region").clicked() {
                            apply = Some((Scale::from_ratio(page, None, *ratio, label).per_pt, label.clone()));
                        }
                    }
                });
            }
            let found = self.scale_win.found.get(&page).cloned().unwrap_or_default();
            if !found.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label("On this sheet:");
                    for (label, ratio) in &found {
                        if ui.button(label).on_hover_text("Written on the sheet. Use it for this page (or the region)").clicked() {
                            apply = Some((Scale::from_ratio(page, None, *ratio, label).per_pt, label.clone()));
                        }
                    }
                });
            }
            ui.separator();
            match self.scale_win.calib {
                Some((cp, a, b)) if cp == page => {
                    let len = (b - a).length() as f64;
                    ui.label(format!("Calibration line: {} on paper", measure::fmt_len(len / 72.0, Units::Imperial)));
                    ui.horizontal(|ui| {
                        ui.label("Its real length");
                        let hint = if units == Units::Metric { "3.2 m" } else { "12'-6\"" };
                        let r = ui.add(egui::TextEdit::singleline(&mut self.scale_win.calib_text).hint_text(hint).desired_width(90.0));
                        if !r.has_focus() && self.scale_win.calib_text.is_empty() {
                            r.request_focus();
                        }
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if ui.button("Apply").clicked() || enter {
                            match measure::parse_length(&self.scale_win.calib_text, units) {
                                Some(real) => {
                                    let per_pt = real / len;
                                    let near = measure::PRESETS.iter().find(|(_, r)| (r / (per_pt * 72.0) - 1.0).abs() < 0.015).map(|(l, _)| format!(" (≈ {l})")).unwrap_or_default();
                                    apply = Some((per_pt, format!("Calibrated: {}{near}", measure::fmt_len(real, units))));
                                }
                                None => self.toast("Couldn't read that length: try 12'-6\", 150\", 3.2 m or 3200 mm".into()),
                            }
                        }
                    });
                    if ui.small_button("Cancel calibration").clicked() {
                        self.scale_win.calib = None;
                    }
                }
                _ => {
                    if ui.button("Calibrate…").on_hover_text("Drag along a dimension you know, then type its real length").clicked() {
                        self.set_tool(Tool::Calibrate);
                        self.toast("Drag along a dimension you know (or click its two ends) · Esc cancels".into());
                    }
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Add region…").on_hover_text("For a detail drawn at its own scale: drag a box round it, then set its scale").clicked() {
                    self.set_tool(Tool::ScaleRegion);
                    self.toast("Drag a box round the detail that has its own scale · Esc cancels".into());
                }
                if target.is_some() && ui.button("Back to whole page").clicked() {
                    self.scale_win.target = None;
                }
            });
            let regions: Vec<(usize, Scale)> = self.scales.iter().enumerate().filter(|(_, s)| s.page == page && s.region.is_some()).map(|(i, s)| (i, s.clone())).collect();
            for (n, (i, s)) in regions.iter().enumerate() {
                let r = s.region.unwrap_or(Rect::NOTHING);
                ui.horizontal(|ui| {
                    ui.label(format!("Region {}: {}", n + 1, s.label));
                    if ui.small_button("Show").on_hover_text("Zoom to this region: measurements inside it use its scale").clicked() {
                        show = Some(r);
                    }
                    if ui.small_button("Remove").clicked() {
                        remove = Some(*i);
                    }
                });
                // A region set at one scale round a detail whose title says another.
                let written = measure::region_mismatch(s, &found_at);
                if !written.is_empty() {
                    let names: Vec<&str> = written.iter().map(|(l, _)| l.as_str()).collect();
                    ui.colored_label(Color32::from_rgb(230, 120, 0), format!("⚠ Written inside region {}: {}. Measurements there use {}.", n + 1, names.join(", "), s.label));
                    ui.horizontal_wrapped(|ui| {
                        for (label, ratio) in &written {
                            if ui.small_button(format!("Use {label} for region {}", n + 1)).clicked() {
                                fix = Some((*i, *ratio, label.clone()));
                            }
                        }
                    });
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Units");
                for (u, name) in [(Units::Imperial, "Feet-inches"), (Units::Metric, "Metric")] {
                    if ui.selectable_value(&mut self.prefs.units, u, name).changed() {
                        self.prefs_dirty = true;
                    }
                }
            });
            if current.is_some() && self.pages.len() > 1 && ui.button(format!("Use on all {} pages", self.pages.len())).on_hover_text("This page's scale on every page; regions stay as they are").clicked() {
                copy_all = true;
            }
            let size = self.pages[page] / 72.0;
            let size_text = format!("{} × {} in", trim_num(size.x), trim_num(size.y));
            if size.x.max(size.y) < 16.5 {
                ui.colored_label(Color32::from_rgb(230, 120, 0), format!("This sheet is {size_text}, smaller than a drawing sheet. If it's a reduced print, the scale written on it is wrong here: calibrate instead."));
            } else {
                ui.weak(format!("Sheet {size_text}. A drawing scale assumes the PDF is at its printed size; a reduced or scanned set needs calibrating."));
            }
            ui.weak("Check a known dimension before relying on measurements.");
        });
        if !open {
            self.scale_win.open = false;
            self.scale_win.calib = None;
            self.scale_win.target = None;
            if matches!(self.tool, Tool::Calibrate | Tool::ScaleRegion) {
                self.set_tool(Tool::Select);
            }
        }
        if let Some((per_pt, label)) = apply {
            self.apply_scale(page, per_pt, label);
        }
        if let Some(i) = remove {
            self.snapshot();
            self.scales.remove(i);
            self.changed();
        }
        if let Some(r) = show {
            self.zoom_to(page, r);
        }
        if let Some((i, ratio, label)) = fix {
            if i < self.scales.len() {
                self.snapshot();
                let s = &mut self.scales[i];
                *s = Scale::from_ratio(s.page, s.region, ratio, &label);
                self.changed();
                self.toast(format!("Region scale now {label}"));
            }
        }
        if copy_all {
            if let Some(s) = self.scales.iter().find(|s| s.page == page && s.region.is_none()).cloned() {
                self.snapshot();
                self.scales.retain(|t| t.region.is_some());
                self.scales.extend((0..self.pages.len()).map(|p| Scale { page: p, ..s.clone() }));
                self.changed();
                self.toast(format!("{} on all {} pages", s.label, self.pages.len()));
            }
        }
    }

    /// Writes `<name>_measurements.csv` next to the PDF: one row per
    /// measurement in page order, each value as text and as a number.
    fn export_measurements(&mut self) {
        self.commit_edit();
        let Some(src) = &self.path else { return };
        let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
        let out = src.with_file_name(format!("{stem}_measurements.csv"));
        let units = self.prefs.units;
        // Written-in dimensions are annotations, not part of a takeoff.
        let mut order: Vec<&Annot> = self.annots.iter().filter(|a| measure::takeoff(a)).collect();
        if order.is_empty() {
            self.toast("No measurements yet (D for length, E for area)".into());
            return;
        }
        order.sort_by_key(|a| page_order(a));
        let csv = measure::csv(&order, &self.scales, units);
        let unscaled = order.iter().filter(|a| measure::measured(a, &self.scales).is_none()).count();
        match std::fs::write(&out, csv) {
            Ok(()) => {
                let more = if unscaled > 0 { format!("\n{unscaled} with no scale") } else { String::new() };
                self.notify("Measurements exported", file_and_folder(&out) + &more, Some(out), true);
            }
            Err(e) => self.notify("Measurements not exported", format!("Could not write {}: {e}", out.display()), None, false),
        }
    }

    // -----------------------------------------------------------------------
    // Proposals (agents' markups for review)

    /// Rereads the proposals file when it changes (checked once a second);
    /// opens the review panel when new ones arrive.
    fn poll_proposals(&mut self, now: f64) {
        if now - self.props_checked < 1.0 {
            return;
        }
        self.props_checked = now;
        let Some(file) = self.props_path.clone() else { return };
        if proposals::modified(&file) == self.props_mtime {
            return;
        }
        let before = self.props.count();
        self.reload_proposals();
        let n = self.props.count();
        if n > before {
            self.show_review = true;
            let who: Vec<&str> = self.props.batches.iter().map(|b| b.agent.as_str()).collect();
            self.toast(format!("{} proposed by {} to review (Y)", n - before, who.last().copied().unwrap_or("an agent")));
        }
    }

    /// Reads the proposals file as it is now.
    fn reload_proposals(&mut self) {
        let Some(file) = self.props_path.clone() else { return };
        self.props_mtime = proposals::modified(&file);
        match proposals::load_file(&file) {
            Ok(p) => self.props = p,
            Err(e) => self.toast(format!("Couldn't read the proposals: {e}")),
        }
        self.relabel_proposals();
    }

    /// Accepted scales with every batch's scales over them, as the proposals would leave things.
    fn proposed_scales(&self) -> Vec<Scale> {
        self.props.batches.iter().filter(|b| self.proposed_now(b)).fold(self.scales.clone(), |acc, b| crate::ops::merged_scales(&acc, &b.scales))
    }

    /// Whether a batch's pages count in the arrangement shown (one made for
    /// another can't be accepted, and isn't drawn on the sheets).
    fn proposed_now(&self, b: &proposals::Proposal) -> bool {
        b.layout == crate::pages::fingerprint(self.layout.as_ref())
    }

    fn relabel_proposals(&mut self) {
        let scales = self.proposed_scales();
        let units = self.prefs.units;
        for b in &mut self.props.batches {
            measure::relabel(&mut b.annots, &scales, units);
        }
    }

    /// Takes markups (`None`: all of them) and scales out of batch `id`.
    /// Accepted ones are added to the markups, saved, and only then taken out
    /// of the proposals, all under the proposals' lock: a failed save changes
    /// nothing, and a batch arriving meanwhile isn't lost. One undo step.
    fn settle(&mut self, id: &str, annot: Option<u64>, scale: Option<Scale>, accept: bool) {
        let (Some(path), Some(file)) = (self.path.clone(), self.props_path.clone()) else { return };
        if accept && (self.read_only || self.markups_file.is_none()) {
            self.toast(format!("Can't accept while not autosaving ({})", self.read_only_why));
            return;
        }
        let whole = annot.is_none() && scale.is_none();
        let markups_file = self.markups_file.clone();
        let (mut annots_now, mut scales_now, mut accepted_now) = (self.annots.clone(), self.scales.clone(), self.accepted.clone());
        let fields_now = self.fields.clone();
        let mut next_id = self.next_id;
        let (author, now) = (self.author(), chrono::Utc::now().timestamp());
        let mut next_group = self.next_group();
        // Set once the markups file has the accepted work, whatever happens to the proposals write.
        let mut saved = false;
        let taken = proposals::update_file(&file, &path, |p| {
            // Keys for batches that are gone can go; this batch's stay until it's written.
            accepted_now.retain(|k| k.split_once('/').is_some_and(|(bid, _)| p.batches.iter().any(|b| b.id == bid)));
            let Some(b) = p.batches.iter_mut().find(|b| b.id == id) else { return Ok(0) };
            if accept && b.layout != crate::pages::fingerprint(self.layout.as_ref()) {
                anyhow::bail!("it was proposed for the pages in an earlier order; reject it and ask for it again");
            }
            // Markups an accept took in before its proposals write failed are
            // skipped below; first recover, from the whole batch, the groups they
            // joined, so the rest of each group joins them too.
            let receipt = |bid: &str, a: &Annot| accepted_now.iter().find_map(|k| k.strip_prefix(&format!("{bid}/{}:", a.id)).and_then(|n| n.parse::<u64>().ok()));
            let done: Vec<(u64, u64)> = b.annots.iter().filter_map(|a| receipt(&b.id, a).map(|n| (a.id, n))).collect();
            for (pid, new_id) in &done {
                let g = b.annots.iter().find(|a| a.id == *pid).and_then(|a| a.group);
                if let (Some(g), Some(ng)) = (g, annots_now.iter().find(|x| x.id == *new_id).and_then(|x| x.group)) {
                    b.accepted_groups.insert(g, ng);
                }
            }
            let annots: Vec<Annot> = match annot {
                Some(aid) => {
                    // A break line and its erased area go together, in the batch's order
                    // (the erasure under the line), as they move and delete together.
                    let pair = |a: &Annot| (a.style.breakline || a.style.erase).then_some((a.page, a.group?));
                    let of = b.annots.iter().find(|a| a.id == aid).and_then(pair).filter(|k| b.annots.iter().any(|a| a.style.breakline && pair(a) == Some(*k)));
                    let take = |a: &Annot| a.id == aid || of.is_some() && pair(a) == of;
                    let (taken, kept): (Vec<Annot>, Vec<Annot>) = std::mem::take(&mut b.annots).into_iter().partition(|a| take(a));
                    b.annots = kept;
                    taken
                }
                None if whole => std::mem::take(&mut b.annots),
                None => Vec::new(),
            };
            // By value, not row: the file may have changed since the row was drawn.
            let scales: Vec<Scale> = match scale {
                Some(want) => b.scales.iter().position(|s| *s == want).map(|i| vec![b.scales.remove(i)]).unwrap_or_default(),
                None if whole => std::mem::take(&mut b.scales),
                None => Vec::new(),
            };
            let n = annots.len() + scales.len();
            if accept && n > 0 {
                for a in annots {
                    if done.iter().any(|(pid, _)| *pid == a.id) {
                        continue;
                    }
                    accepted_now.push(format!("{}/{}:{}", b.id, a.id, next_id));
                    let group = a.group.map(|g| {
                        *b.accepted_groups.entry(g).or_insert_with(|| {
                            next_group += 1;
                            next_group - 1
                        })
                    });
                    // Made now, by the reviewer who accepts it (as it's saved right here).
                    let mut a = Annot { id: next_id, group, info: a.info.copied(), ..a };
                    crate::annot::Info::stamp(&mut a, &author, now, false);
                    annots_now.push(a);
                    next_id += 1;
                }
                for s in scales {
                    // Receipts for scales too: a retry mustn't put back a scale the
                    // reviewer has since changed.
                    let key = format!("{}/scale:{}", b.id, serde_json::to_string(&s).unwrap_or_default());
                    if accepted_now.contains(&key) {
                        continue;
                    }
                    accepted_now.push(key);
                    scales_now.retain(|t| !(t.page == s.page && t.region == s.region));
                    scales_now.push(s);
                }
                if let Some(f) = &markups_file {
                    // After any autosave still on its way, so it can't land on top.
                    self.saver.flush();
                    sidecar::save_file(f, &path, &annots_now, &scales_now, &accepted_now, self.layout.as_ref(), &fields_now, self.synced.as_ref())?;
                    saved = true;
                }
            }
            p.batches.retain(|b| !b.annots.is_empty() || !b.scales.is_empty());
            Ok(n)
        });
        // Reread: the file is the truth, including anything added meanwhile.
        self.reload_proposals();
        let n = match taken {
            Ok(n) => n,
            // The markups are saved; only the proposals couldn't be rewritten.
            // Show what's on disk: a later accept skips what's already in.
            Err(e) if saved => {
                self.snapshot();
                self.annots = annots_now;
                self.scales = scales_now;
                self.accepted = accepted_now;
                self.next_id = next_id;
                self.selected.clear();
                self.dirty = false;
                self.toast(format!("Accepted, but couldn't update the proposals ({e}): they still show, and accepting them again adds nothing twice"));
                return;
            }
            Err(e) => {
                let what = if accept { "accept" } else { "reject" };
                self.toast(format!("Couldn't {what}: {e}"));
                return;
            }
        };
        if !accept {
            self.toast(format!("Rejected {n}"));
            return;
        }
        if n == 0 {
            return;
        }
        self.snapshot();
        self.annots = annots_now;
        self.scales = scales_now;
        self.accepted = accepted_now;
        self.next_id = next_id;
        self.selected.clear();
        // Saved above.
        self.dirty = false;
        self.toast(format!("Accepted {n} · Ctrl+Z takes {} back out of your markups", if n == 1 { "it" } else { "them" }));
    }

    /// Scrolls a proposed markup into the middle of the view.
    fn focus_proposal(&mut self, a: &Annot) {
        if a.page >= self.pages.len() {
            return;
        }
        let c = self.page_doc_rect(a.page).min + a.bounds().center().to_vec2();
        self.overview = false;
        self.offset = c.to_vec2() - self.canvas.size() / (2.0 * self.zoom);
    }

    fn review_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.strong(format!("Review ({})", self.props.count()));
        });
        ui.separator();
        if self.props.batches.is_empty() {
            ui.weak("Nothing to review. Markups an agent proposes with greenline-cli appear here (and on the sheets, outlined in orange) for you to accept or reject.");
            return;
        }
        if self.read_only {
            ui.colored_label(Color32::from_rgb(230, 80, 60), format!("Not autosaving ({}): you can look, but not accept.", self.read_only_why));
        }
        let mut action: Option<(String, Option<u64>, Option<Scale>, bool)> = None;
        let mut focus: Option<Annot> = None;
        let batches = self.props.batches.clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for b in &batches {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(format!("{} · {}", b.agent, b.created.get(..16).unwrap_or(&b.created).replace('T', " "))).strong());
                if !b.summary.is_empty() {
                    ui.label(&b.summary);
                }
                let now = self.proposed_now(b);
                if !now {
                    ui.colored_label(Color32::from_rgb(230, 80, 60), "Made for the pages in an earlier order: reject it and ask again.");
                }
                let can_accept = !self.read_only && now;
                ui.horizontal(|ui| {
                    if ui.add_enabled(can_accept, egui::Button::new("Accept all")).clicked() {
                        action = Some((b.id.clone(), None, None, true));
                    }
                    if ui.button("Reject all").clicked() {
                        action = Some((b.id.clone(), None, None, false));
                    }
                });
                for s in &b.scales {
                    ui.horizontal(|ui| {
                        let what = if s.region.is_some() { "region scale" } else { "scale" };
                        ui.label(format!("Page {} {what}: {}", s.page + 1, s.label));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Reject").clicked() {
                                action = Some((b.id.clone(), None, Some(s.clone()), false));
                            }
                            if ui.add_enabled(can_accept, egui::Button::new("Accept").small()).clicked() {
                                action = Some((b.id.clone(), None, Some(s.clone()), true));
                            }
                        });
                    });
                }
                let mut order: Vec<&Annot> = b.annots.iter().collect();
                order.sort_by_key(|a| page_order(a));
                for a in order {
                    let r = ui.horizontal(|ui| {
                        let (sw, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                        ui.painter().rect_filled(sw, 2.0, Color32::from_rgb(a.color[0], a.color[1], a.color[2]));
                        let text = format!("p{} {}", a.page + 1, if note_of(a).trim().is_empty() { a.kind_name().to_string() } else { note_of(a).replace('\n', " ") });
                        let label = ui.add(egui::Label::new(text).truncate().sense(Sense::click())).on_hover_text("Click to show it");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Reject").clicked() {
                                action = Some((b.id.clone(), Some(a.id), None, false));
                            }
                            if ui.add_enabled(can_accept, egui::Button::new("Accept").small()).clicked() {
                                action = Some((b.id.clone(), Some(a.id), None, true));
                            }
                        });
                        label
                    });
                    if r.inner.clicked() {
                        focus = Some(a.clone());
                    }
                    if r.response.hovered() || r.inner.hovered() {
                        self.props_hover = Some((b.id.clone(), a.id));
                    }
                }
                ui.separator();
            }
        });
        if let Some(a) = focus {
            self.focus_proposal(&a);
        }
        if let Some((id, annot, scale, accept)) = action {
            self.settle(&id, annot, scale, accept);
        }
    }

    // -----------------------------------------------------------------------
    // Stamps

    fn start_placing(&mut self, place: Place) {
        self.commit_edit();
        let what = match &place {
            Place::Image { name, .. } => format!("\"{name}\""),
            Place::Date => "the date".into(),
            Place::Tool(t) => format!("\"{}\"", t.name),
        };
        let size = match &place {
            Place::Tool(t) if t.count.is_some() => ", click after click, each a numbered mark",
            Place::Tool(_) => "",
            _ => " (drag to size it)",
        };
        self.placing = Some(place);
        self.selected.clear();
        self.toast(format!("Click on the sheet to place {what}{size} · Esc cancels"));
    }

    /// The markup `place` puts down for a press at `start` released at `end`:
    /// centered on a click, or (images) sized by the drag.
    fn placed_kind(&self, place: &Place, start: Pos2, end: Pos2) -> Kind {
        let dragged = (end - start).length() * self.zoom > 6.0;
        match place {
            Place::Image { image, name, aspect, width } => {
                let rect = if dragged { annot::aspect_rect(start, end, *aspect) } else { Rect::from_center_size(start, vec2(*width, *width / aspect)) };
                Kind::Image { rect, image: image.clone(), name: name.clone() }
            }
            Place::Date => {
                let size = self.text_size;
                let text = self.date_text.trim().to_string();
                let box_w = (annot::text_width(&text, size) + 2.0 * annot::pad(size) + 0.5).max(4.0 * size);
                let h = annot::box_rect(Pos2::ZERO, box_w, &text, size).height();
                Kind::Text { pos: start - vec2(box_w, h) / 2.0, box_w, text, size }
            }
            // Not asked for: a tool places its own markups (`Saved::placed`).
            Place::Tool(_) => Kind::Rect { rect: Rect::from_two_pos(start, end) },
        }
    }

    fn place(&mut self, page: usize, start: Pos2, end: Pos2) {
        let Some(place) = self.placing.take() else { return };
        if let Place::Tool(t) = &place {
            let Some(&sheet) = self.pages.get(page) else { return };
            self.to_select();
            let mut placed = t.placed(page, start, sheet);
            if let Some(set) = &t.count {
                // A mark of its count, numbered on from the last: one group, so it moves,
                // deletes and counts as one.
                let n = self.next_mark(&t.id, set, page);
                let one = placed.len() > 1;
                let mark = annot::Count::fresh_mark();
                for a in &mut placed {
                    annot::Count::mark(a, &t.id, &t.name, mark, set, n);
                    if one {
                        a.group = Some(u64::MAX);
                    }
                }
            }
            // As copies are: unlocked, new, grouped as they were saved.
            self.add_copies_as(placed, Some(page), Vec2::ZERO, false);
            if t.count.is_some() {
                // Counting goes on, click after click, until Esc.
                self.placing = Some(place);
            }
            return;
        }
        if matches!(place, Place::Date) && self.date_text.trim().is_empty() {
            self.toast("Type a date in the stamp panel first".into());
            return;
        }
        let kind = self.placed_kind(&place, start, end);
        if let (Place::Image { image, .. }, Kind::Image { rect, .. }) = (&place, &kind) {
            if (end - start).length() * self.zoom > 6.0 {
                self.remember_width(image, rect.width());
            }
        }
        self.snapshot();
        let id = self.add(page, kind);
        if let Some(a) = self.find_mut(id) {
            // Placed as previewed: no fill from whatever tool was last used.
            a.style = Style::default();
            if matches!(place, Place::Date) {
                a.color = DATE_COLOR;
            }
        }
        // Ready to nudge it into the box.
        self.to_select();
        self.selected = vec![id];
        if let Some(next) = self.queued_pictures.pop_front() {
            self.start_placing(next);
        }
    }

    fn remember_width(&mut self, image: &str, width: f32) {
        for e in self.library.entries.iter_mut().filter(|e| e.image == image) {
            e.width = width;
        }
        for e in self.team_stamps.iter_mut().filter(|e| e.image == image) {
            e.width = width;
            self.library.team_widths.insert(image.to_string(), width);
        }
        if let Err(e) = self.library.save() {
            self.toast(format!("Could not save the stamp library: {e}"));
        }
    }

    fn import_images(&mut self, kind: stamps::Use, paths: Vec<PathBuf>) {
        let mut msgs = Vec::new();
        for p in paths {
            let file = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            match self.library.import(&p, kind) {
                Ok((_, true)) => msgs.push(format!("Added {file} (white background made transparent)")),
                Ok((_, false)) => msgs.push(format!("Added {file}")),
                Err(e) => msgs.push(format!("Could not add {file}: {e}")),
            }
        }
        self.toast(msgs.join(" · "));
    }

    /// Copies the selection on the lead's page to `targets` at the same spot
    /// (measured from the nearest page corner), one group per page. Pages that
    /// already carry one of the selected images are skipped. One undo step.
    fn copy_selection_to(&mut self, targets: &[usize]) {
        let Some(src_page) = self.lead().map(|a| a.page) else { return };
        let src: Vec<Annot> = self.annots.iter().filter(|a| a.page == src_page && self.selected.contains(&a.id)).cloned().collect();
        let bounds = src.iter().fold(Rect::NOTHING, |r, a| r.union(a.bounds()));
        let images: Vec<&String> = src.iter().filter_map(|a| if let Kind::Image { image, .. } = &a.kind { Some(image) } else { None }).collect();
        let stamped = |p: usize| self.annots.iter().any(|a| a.page == p && matches!(&a.kind, Kind::Image { image, .. } if images.contains(&image)));
        let (pages, skipped): (Vec<usize>, Vec<usize>) = targets.iter().copied().filter(|&p| p != src_page && p < self.pages.len()).partition(|&p| !stamped(p));
        if pages.is_empty() {
            let why = if skipped.is_empty() { "no other pages chosen" } else { "every chosen page already has this stamp" };
            self.toast(format!("Nothing copied: {why}"));
            return;
        }
        self.snapshot();
        let mut g = self.next_group();
        let grouped = src.len() > 1;
        // The original set becomes a group too, so it moves as one like the copies.
        if grouped {
            for a in self.annots.iter_mut().filter(|a| a.page == src_page && self.selected.contains(&a.id)) {
                a.group = Some(g);
            }
            g += 1;
        }
        for &p in &pages {
            let d = stamps::corner_offset(bounds, self.pages[src_page], self.pages[p]);
            let from = self.annots.len();
            for a in &src {
                let mut b = Annot { id: self.next_id, page: p, group: grouped.then_some(g), info: a.info.copied(), ..a.clone() };
                b.style.locked = false;
                self.next_id += 1;
                b.translate(d);
                self.annots.push(b);
            }
            annot::Count::refresh_marks(&mut self.annots[from..]);
            g += 1;
        }
        self.changed();
        let list = |v: &[usize]| v.iter().map(|p| (p + 1).to_string()).collect::<Vec<_>>().join(", ");
        let mut msg = format!("Copied to {} page{}", pages.len(), if pages.len() == 1 { "" } else { "s" });
        if !skipped.is_empty() {
            msg += &format!(" · skipped page {} (already stamped)", list(&skipped));
        }
        self.toast(msg + " · check them in the overview (O)");
    }

    // -----------------------------------------------------------------------
    // My toolbar

    /// Pages a page button acts on: those picked in the overview, else the one in view.
    fn action_pages(&self) -> Vec<usize> {
        if self.overview && !self.page_sel.is_empty() {
            self.page_sel.iter().copied().collect()
        } else {
            vec![self.current_page()]
        }
    }

    fn action_tool(a: Action) -> Option<Tool> {
        Some(match a {
            Action::Select => Tool::Select,
            Action::Callout => Tool::Callout,
            Action::Text => Tool::Text,
            Action::Cloud => Tool::Cloud,
            Action::Rect => Tool::Rect,
            Action::Ellipse => Tool::Ellipse,
            Action::Highlight => Tool::Highlight,
            Action::Arrow => Tool::Arrow,
            Action::Line => Tool::Line,
            Action::Pen => Tool::Pen,
            Action::Polyline => Tool::Polyline,
            Action::Polygon => Tool::Polygon,
            Action::Length => Tool::Length,
            Action::Area => Tool::Area,
            Action::Erase => Tool::Erase,
            Action::Snapshot => Tool::Snapshot,
            Action::Cut => Tool::Cut,
            Action::Dimension => Tool::Dimension,
            Action::Breakline => Tool::Breakline,
            _ => return None,
        })
    }

    /// Whether the button shows as on (its tool or panel is).
    fn action_on(&self, a: Action) -> bool {
        match a {
            Action::Stamps => self.show_stamps,
            Action::Scale => self.scale_win.open,
            Action::Split => self.other.is_some(),
            Action::SyncSplit => self.prefs.split_sync != SplitSync::Off,
            Action::Properties => self.info_pop.is_some() || self.prefs.props_pinned,
            Action::Notify => self.notify.is_some(),
            Action::SetDefault | Action::SaveTool | Action::Renumber => false,
            Action::Snap => self.prefs.snap,
            Action::Overview => self.overview,
            Action::Find => self.find.open,
            Action::Pages => self.show_sidebar,
            Action::Markups => self.show_markups,
            Action::Review => self.show_review,
            Action::Help => self.show_help,
            Action::Commands => self.palette.is_some(),
            Action::MatchFormat => self.matching.is_some(),
            _ => Self::action_tool(a).is_some_and(|t| t == self.tool),
        }
    }

    /// A key as the menus name it (a command's own key), or the one its
    /// command was given instead.
    fn live(&self, default: &str) -> String {
        crate::keys::shown(&self.prefs.keys, default).unwrap_or_else(|| default.to_string())
    }

    /// `live`, as a menu item puts it after its name ("" for no key).
    fn keyed(&self, default: &str) -> String {
        match self.live(default) {
            k if k.is_empty() => String::new(),
            k => format!("   ({k})"),
        }
    }

    /// A command's key now ("" for none).
    fn action_key(&self, a: Action) -> String {
        crate::keys::chord(&self.prefs.keys, a).map(|c| c.text()).unwrap_or_default()
    }

    /// A command's name with its key now.
    fn action_title(&self, a: Action) -> String {
        match self.action_key(a) {
            k if k.is_empty() => crate::keys::plain_name(a).to_string(),
            k => format!("{} ({k})", crate::keys::plain_name(a)),
        }
    }

    /// Keys changed in Settings, before Greenline's own keys are read: a key
    /// given to a command runs it, and a key a command no longer has does
    /// nothing (unless given to another). In the overview, while a measurement
    /// is clicked out or a page number typed, which read their own keys, a key
    /// given to a command stands in for its own key instead, doing what that key
    /// does there (a changed Delete takes pages in the overview, not markups).
    fn remap_keys(&mut self, ctx: &egui::Context) {
        if self.prefs.keys.is_empty() {
            return;
        }
        let stand_in = self.overview || self.building.is_some() || self.goto.is_some();
        let keys = &self.prefs.keys;
        let changed: Vec<Action> = Action::ALL.into_iter().filter(|a| keys.contains_key(&crate::keys::id(*a))).collect();
        let mut run = Vec::new();
        let mut taken = HashSet::new();
        let mut held = None;
        let mut stood = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain_mut(|e| {
                let egui::Event::Key { key, pressed: true, modifiers, .. } = e else { return true };
                let c = crate::keys::Chord::of(*key, *modifiers);
                if let Some(a) = changed.iter().find(|a| crate::keys::chord(keys, **a) == Some(c)) {
                    let own = crate::keys::default_chord(*a).filter(|_| stand_in);
                    let Some(own) = own else {
                        taken.insert(*key);
                        if !stand_in {
                            run.push(*a);
                        }
                        return false;
                    };
                    let m = egui::Modifiers { alt: own.alt, ctrl: own.ctrl, shift: own.shift, mac_cmd: false, command: own.ctrl };
                    stood.push((*key, own.key));
                    *key = own.key;
                    *modifiers = m;
                    held = Some(m);
                    return true;
                }
                let old = changed.iter().any(|a| crate::keys::default_chord(*a) == Some(c));
                if old {
                    taken.insert(*key);
                }
                !old
            });
            // Greenline reads a key's modifiers from the frame's (`i.modifiers`): the stand-in's,
            // until `shortcuts` puts them back.
            if let Some(m) = held {
                i.modifiers = m;
                self.stood_in = true;
            }
            // A stand-in's release comes up as its own key's (V's release on its own pastes a picture).
            for e in i.events.iter_mut() {
                if let egui::Event::Key { key, pressed: false, .. } = e {
                    if let Some(at) = stood.iter().position(|(raw, _)| raw == key) {
                        *key = stood.remove(at).1;
                    }
                }
            }
            Self::drop_releases(&mut i.events, &mut taken);
        });
        self.swallowed.extend(taken);
        for (raw, own) in stood {
            // A key pressed again stands in afresh (its earlier release lost).
            self.stood.retain(|(k, _)| *k != raw);
            self.stood.push((raw, own));
        }
        for a in run {
            if self.action_enabled(a) {
                self.run_action(a);
            }
        }
    }

    /// Gives `a` the key `c` (none, for `None`): a key Greenline keeps for
    /// itself is refused, and a command that had it is left without one.
    fn set_key(&mut self, a: Action, c: Option<crate::keys::Chord>) {
        use crate::keys;
        // (A command's own key, though kept, can be put back.)
        if let Some(why) = c.filter(|c| Some(*c) != keys::default_chord(a)).and_then(keys::kept) {
            self.toast(format!("{} is kept for {why}: pick another key", c.map(|c| c.text()).unwrap_or_default()));
            return;
        }
        let mut freed = Vec::new();
        if let Some(c) = c {
            for b in Action::ALL.into_iter().filter(|b| *b != a) {
                if keys::chord(&self.prefs.keys, b) == Some(c) {
                    self.prefs.keys.insert(keys::id(b), String::new());
                    freed.push(keys::plain_name(b));
                }
            }
        }
        if c == keys::default_chord(a) {
            self.prefs.keys.remove(&keys::id(a));
        } else {
            self.prefs.keys.insert(keys::id(a), c.map(|c| c.text()).unwrap_or_default());
        }
        self.prefs_dirty = true;
        let now = match c {
            Some(c) => format!("{}: {}", keys::plain_name(a), c.text()),
            None => format!("{}: no key", keys::plain_name(a)),
        };
        if freed.is_empty() {
            self.toast(now);
        } else {
            self.toast(format!("{now} ({} no longer has a key)", freed.join(", ")));
        }
    }

    /// Drops the releases among `events` of keys in `taken` (whose presses
    /// were taken), leaving in `taken` those still to come up.
    fn drop_releases(events: &mut Vec<egui::Event>, taken: &mut HashSet<Key>) {
        events.retain(|e| match e {
            egui::Event::Key { key, pressed: false, .. } if taken.contains(key) => {
                taken.remove(key);
                false
            }
            _ => true,
        });
    }

    /// Before anything sees a frame's keys (`raw_input_hook`): the releases of
    /// keys whose presses were taken are dropped, and a key being pressed for a
    /// command is taken: the next one, with its modifiers (Esc leaves it as it
    /// was). Settings' keys no longer shown, nothing is being pressed for.
    fn capture_key(&mut self, events: &mut Vec<egui::Event>) {
        let mut swallowed = std::mem::take(&mut self.swallowed);
        Self::drop_releases(events, &mut swallowed);
        self.swallowed = swallowed;
        for e in events.iter_mut() {
            if let egui::Event::Key { key, pressed: false, .. } = e {
                if let Some(at) = self.stood.iter().position(|(raw, _)| raw == key) {
                    *key = self.stood.remove(at).1;
                }
            }
        }
        // Keys let go while the window is away may never say so: none is waited for after.
        // (A press can't tell a key pressed again from one held: both come as presses.)
        if events.iter().any(|e| matches!(e, egui::Event::WindowFocused(false))) {
            self.swallowed.clear();
            self.stood.clear();
        }
        if !std::mem::take(&mut self.keys_shown) {
            self.capturing = None;
        }
        let Some(a) = self.capturing else { return };
        let mut got = None;
        let mut clipboard = false;
        events.retain(|e| match e {
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                if got.is_none() {
                    got = Some((crate::keys::Chord::of(*key, *modifiers), *key));
                }
                false
            }
            egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => {
                clipboard = true;
                false
            }
            egui::Event::Key { .. } | egui::Event::Text(_) => false,
            _ => true,
        });
        if let Some((c, raw)) = got {
            self.capturing = None;
            self.swallowed.insert(raw);
            Self::drop_releases(events, &mut self.swallowed);
            if c != crate::keys::Chord::of(Key::Escape, egui::Modifiers::NONE) {
                self.set_key(a, Some(c));
            }
        } else if clipboard {
            self.toast("That key is kept for copy, cut and paste: pick another".into());
        }
    }

    fn action_enabled(&self, a: Action) -> bool {
        let doc = !self.pages.is_empty();
        let sel = !self.selected.is_empty();
        let pages = doc && self.path.is_some() && !self.read_only;
        match a {
            Action::Undo => !self.undo.is_empty(),
            Action::Redo => !self.redo.is_empty(),
            Action::Flatten | Action::BringToFront | Action::BringForward | Action::SendBackward | Action::SendToBack | Action::Group | Action::Ungroup | Action::Lock | Action::SaveTool => sel,
            Action::TurnClockwise | Action::TurnCounterclockwise | Action::FlipHorizontal | Action::FlipVertical | Action::Duplicate | Action::Delete | Action::FitBox => sel,
            Action::MatchFormat => self.selected.len() == 1 || self.matching.is_some(),
            Action::Open | Action::New | Action::Commands | Action::Help | Action::Pages | Action::Markups | Action::Review => true,
            Action::ExportEditable => self.path.is_some(),
            Action::InsertPage | Action::DuplicatePage | Action::RotateClockwise | Action::RotateCounterclockwise | Action::Rotate180 | Action::RotatePages => pages,
            Action::DeletePage => pages && self.pages.len() > 1,
            Action::ExtractPages => doc && self.path.is_some(),
            Action::Export => self.path.is_some(),
            Action::Stamps => true,
            Action::SyncSplit => self.other.is_some(),
            Action::Renumber => self.annots.iter().any(|a| a.info.count.is_some()),
            _ => doc,
        }
    }

    fn run_action(&mut self, a: Action) {
        if let Some(t) = Self::action_tool(a) {
            if self.overview {
                self.toggle_overview();
            }
            self.set_tool(t);
            return;
        }
        match a {
            Action::InsertImage => self.ask = Some(Pick::Picture),
            Action::Stamps => self.toggle_right_panel(true),
            Action::Scale => self.scale_win.open = !self.scale_win.open,
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::Flatten => self.set_flat(true),
            Action::BringToFront => self.restack(Stack::Front),
            Action::BringForward => self.restack(Stack::Forward),
            Action::SendBackward => self.restack(Stack::Backward),
            Action::SendToBack => self.restack(Stack::Back),
            Action::Group => self.group_selected(),
            Action::Ungroup => self.ungroup_selected(),
            Action::Lock => self.toggle_lock(),
            Action::Properties => self.toggle_info(),
            Action::Notify => self.open_notify(),
            Action::SetDefault => self.set_default(),
            Action::SaveTool => self.save_tool(),
            Action::Renumber => self.renumber(),
            Action::InsertPage => {
                let last = *self.action_pages().last().unwrap_or(&0);
                self.insert_blank(last, true);
            }
            Action::DeletePage => {
                let pages = self.action_pages();
                self.delete_pages(&pages);
            }
            Action::DuplicatePage => {
                let pages = self.action_pages();
                self.duplicate_pages(&pages);
            }
            Action::ExtractPages => {
                let pages = self.action_pages();
                self.extract(&pages);
            }
            Action::RotateClockwise | Action::RotateCounterclockwise | Action::Rotate180 => {
                let deg = match a {
                    Action::RotateClockwise => 90,
                    Action::RotateCounterclockwise => -90,
                    _ => 180,
                };
                let pages = self.action_pages();
                self.rotate_pages(&pages, deg);
            }
            Action::RotatePages => {
                let pages = self.action_pages();
                self.ask_rotate(&pages);
            }
            Action::Split => self.toggle_split(),
            Action::SyncSplit if self.other.is_none() => self.status = "Split the screen first (\\), then its sides can scroll together".into(),
            Action::SyncSplit => {
                let all = SplitSync::ALL;
                let next = all[(all.iter().position(|&m| m == self.prefs.split_sync).unwrap_or(0) + 1) % all.len()];
                self.set_split_sync(next);
            }
            Action::Snap => self.toggle_snap(),
            Action::Overview => self.toggle_overview(),
            Action::FitWidth => self.fit_width(),
            Action::FitPage => self.fit_page(),
            Action::Find => {
                self.find.open = true;
                self.find.focus = true;
            }
            Action::Export => self.export(ExportMode::Flatten, false),
            Action::ExportEditable => self.export(ExportMode::Editable, false),
            Action::MatchFormat => {
                if self.matching.is_some() {
                    self.matching = None;
                } else {
                    self.start_matching();
                }
            }
            Action::TurnClockwise => self.turn_selected(Turn::Clockwise),
            Action::TurnCounterclockwise => self.turn_selected(Turn::Counterclockwise),
            Action::FlipHorizontal => self.turn_selected(Turn::FlipHorizontal),
            Action::FlipVertical => self.turn_selected(Turn::FlipVertical),
            Action::Duplicate => self.duplicate_selected(),
            Action::FitBox => self.fit_box_to_text(),
            Action::Delete => self.delete_selected(),
            Action::Pages => self.show_sidebar = !self.show_sidebar,
            Action::Markups => self.toggle_right_panel(false),
            Action::Review => self.show_review = !self.show_review,
            Action::Open => self.ask = Some(Pick::Open),
            Action::New => {
                self.new_doc.get_or_insert_with(NewDoc::default);
            }
            Action::Commands => self.palette = if self.palette.is_some() { None } else { Some(Palette::default()) },
            Action::Help => self.show_help = !self.show_help,
            _ => {}
        }
    }

    /// Copies of the selected markups, a little down and to the right (Ctrl+D).
    fn duplicate_selected(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        let d = vec2(12.0, 12.0) / self.zoom.max(0.1);
        let copies: Vec<Annot> = self.annots.iter().filter(|a| self.selected.contains(&a.id)).cloned().collect();
        self.add_copies(copies, None, d);
    }

    // -----------------------------------------------------------------------
    // Tool panel

    fn tool_panel_on(&self) -> bool {
        self.prefs.tool_panel == Some(true)
    }

    /// The tool panel's buttons and the ones a line comes before: the team's while
    /// it's followed and there, else one's own.
    fn panel_bar(&self) -> (Vec<Action>, Option<Vec<Action>>) {
        match &self.team_panel {
            Some(p) if self.prefs.toolbar_team => (p.buttons.clone(), p.lines.clone()),
            _ => (self.prefs.toolbar.clone(), self.prefs.toolbar_lines.clone()),
        }
    }

    /// Takes the team's tool panel, to follow (a copy kept as one's own for when it's gone).
    fn use_team_panel(&mut self) {
        let Some(p) = self.team_panel.clone() else { return };
        self.prefs.toolbar = p.buttons;
        self.prefs.toolbar_lines = p.lines;
        self.prefs.toolbar_team = true;
        self.prefs_dirty = true;
    }

    /// Shows or hides the tool panel (turned on with no buttons yet: the team's, else the suggested set).
    fn set_tool_panel(&mut self, on: bool) {
        if on && self.prefs.toolbar.is_empty() {
            if self.team_panel.is_some() {
                self.use_team_panel();
            } else {
                self.prefs.toolbar = crate::quickbar::STARTER.to_vec();
            }
        }
        self.prefs.tool_panel = Some(on);
        self.prefs_dirty = true;
    }

    /// Makes these the tool panel's buttons and lines, one's own (no longer the team's).
    fn set_panel(&mut self, bar: Vec<Action>, lines: Option<Vec<Action>>) {
        self.prefs.toolbar = bar;
        self.prefs.toolbar_lines = lines;
        self.prefs.toolbar_team = false;
        self.prefs_dirty = true;
    }

    fn set_tool_dock(&mut self, dock: Dock) {
        self.prefs.tool_dock = dock;
        self.prefs_dirty = true;
    }

    /// The tool panel: its grip, the buttons picked for it and its options, down the
    /// panel at a side or floating, across it at the top or bottom.
    fn tool_panel(&mut self, ui: &mut Ui, room: f32) {
        let upright = self.prefs.tool_dock.upright();
        let names = self.prefs.tool_names;
        let buttons = |app: &mut Self, ui: &mut Ui| {
            let (bar, lines) = app.panel_bar();
            for (i, &a) in bar.iter().enumerate() {
                if crate::quickbar::line_before(&bar, lines.as_deref(), i) {
                    ui.separator();
                }
                let icon = egui::RichText::new(a.icon()).size(16.0);
                let on = app.action_on(a);
                let b = if names {
                    let w = if upright { ui.available_width() } else { 0.0 };
                    egui::Button::selectable(on, (icon, a.short(), egui::Atom::grow())).min_size(vec2(w, 26.0))
                } else {
                    egui::Button::selectable(on, icon).min_size(vec2(30.0, 26.0))
                };
                let r = ui.add_enabled(app.action_enabled(a), b);
                let title = app.action_title(a);
                let r = if names { r } else { r.on_hover_text(&title).on_disabled_hover_text(&title) };
                if r.clicked() {
                    app.run_action(a);
                }
            }
        };
        let options = |app: &mut Self, ui: &mut Ui| {
            let face = if names { "⏷ Panel" } else { "⏷" };
            ui.menu_button(face, |ui| app.tool_panel_menu(ui)).response.on_hover_text("Tool panel: where it docks, names, and which buttons it has");
        };
        // The grip and the options stay put; the buttons scroll between them when they don't fit.
        if upright {
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                self.tool_grip(ui, true);
                let room = (room - 50.0).max(60.0);
                egui::ScrollArea::vertical().id_salt("tool-panel").max_height(room).auto_shrink([false, true]).show(ui, |ui| buttons(self, ui));
                ui.separator();
                options(self, ui);
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                self.tool_grip(ui, false);
                buttons(self, ui);
                ui.separator();
                options(self, ui);
            });
        }
    }

    /// The handle the panel is dragged by: to an edge of the window to dock it there,
    /// anywhere else to float it. Right-click for its options.
    fn tool_grip(&mut self, ui: &mut Ui, upright: bool) {
        let size = if upright { vec2(ui.available_width().max(30.0), 12.0) } else { vec2(12.0, 26.0) };
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let color = if resp.hovered() || resp.dragged() { ui.visuals().strong_text_color() } else { ui.visuals().weak_text_color() };
        let (cols, rows) = if upright { (3, 2) } else { (2, 3) };
        let step = 4.0;
        let origin = rect.center() - vec2((cols - 1) as f32, (rows - 1) as f32) * step / 2.0;
        for i in 0..cols {
            for j in 0..rows {
                ui.painter().circle_filled(origin + vec2(i as f32, j as f32) * step, 1.2, color);
            }
        }
        let resp = resp.on_hover_text("Drag to move the panel: to an edge of the window to dock it there, anywhere else to float it · right-click for options");
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if resp.drag_started() {
            self.tool_drag = true;
        }
        if resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            // Floating, it follows the pointer.
            if self.prefs.tool_dock == Dock::Float {
                if let Some([x, y]) = self.prefs.tool_float {
                    let d = resp.drag_delta();
                    self.prefs.tool_float = Some([x + d.x, y + d.y]);
                }
            }
        }
        if resp.drag_stopped() {
            self.tool_drag = false;
            if let Some(p) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                let window = ui.ctx().content_rect();
                let dock = crate::quickbar::dock_at(window, p, DOCK_REACH);
                if dock == Dock::Float && self.prefs.tool_dock != Dock::Float {
                    self.prefs.tool_float = Some([p.x - 15.0, p.y - 6.0]);
                }
                self.set_tool_dock(dock);
            }
        }
        resp.context_menu(|ui| self.tool_panel_menu(ui));
    }

    /// Where the tool panel docks, whether it shows names, and its buttons.
    fn tool_panel_menu(&mut self, ui: &mut Ui) {
        ui.label("Dock");
        for d in Dock::ALL {
            if ui.radio(self.prefs.tool_dock == d, d.name()).clicked() {
                self.set_tool_dock(d);
                ui.close();
            }
        }
        ui.separator();
        if ui.checkbox(&mut self.prefs.tool_names, "Show names").changed() {
            self.prefs_dirty = true;
        }
        if ui.button("Customize buttons…").clicked() {
            self.customize_bar = true;
            ui.close();
        }
        ui.separator();
        if ui.add(egui::Button::new("Hide the tool panel").shortcut_text("Ctrl+Shift+T")).clicked() {
            self.set_tool_panel(false);
            ui.close();
        }
    }

    /// Lays the tool panel out where it docks (called in turn with the other panels,
    /// so it sits outside them on its edge).
    fn tool_panel_at(&mut self, ui: &mut Ui, edge: Dock) {
        if !self.tool_panel_on() || self.prefs.tool_dock != edge || self.panel_bar().0.is_empty() {
            return;
        }
        let frame = egui::Frame::side_top_panel(ui.style());
        let side = if self.prefs.tool_names { 150.0 } else { 46.0 };
        match edge {
            Dock::Top => {
                egui::Panel::top("tool-panel").frame(frame).show(ui, |ui| self.tool_panel(ui, 0.0));
            }
            Dock::Bottom => {
                egui::Panel::bottom("tool-panel").frame(frame).show(ui, |ui| self.tool_panel(ui, 0.0));
            }
            Dock::Left => {
                egui::Panel::left("tool-panel").resizable(false).exact_size(side).frame(frame).show(ui, |ui| {
                    let room = ui.available_height();
                    self.tool_panel(ui, room)
                });
            }
            Dock::Right => {
                egui::Panel::right("tool-panel").resizable(false).exact_size(side).frame(frame).show(ui, |ui| {
                    let room = ui.available_height();
                    self.tool_panel(ui, room)
                });
            }
            Dock::Float => {}
        }
    }

    /// The floating tool panel, and while the grip is dragged the edges it can dock on.
    fn tool_panel_float(&mut self, ctx: &egui::Context) {
        let window = ctx.content_rect();
        if self.tool_panel_on() && self.prefs.tool_dock == Dock::Float && !self.panel_bar().0.is_empty() {
            let [x, y] = *self.prefs.tool_float.get_or_insert([window.min.x + 60.0, window.min.y + 110.0]);
            let width = if self.prefs.tool_names { 150.0 } else { 34.0 };
            egui::Window::new("Tools")
                .id(egui::Id::unique("greenline-tool-panel"))
                .title_bar(false)
                .resizable(false)
                .fixed_pos(pos2(x, y))
                .default_width(width)
                .max_height((window.height() - 40.0).max(120.0))
                .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(6.0))
                .show(ctx, |ui| {
                    ui.set_width(width);
                    // Down to the bottom of the window at most.
                    self.tool_panel(ui, window.max.y - y - 30.0);
                });
        }
        if !self.tool_drag {
            return;
        }
        let Some(p) = ctx.input(|i| i.pointer.interact_pos()) else { return };
        let target = crate::quickbar::dock_at(window, p, DOCK_REACH);
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("greenline-dock-targets")));
        let accent = crate::theme::accent(&ctx.global_style().visuals);
        let thick = 46.0;
        for d in [Dock::Left, Dock::Right, Dock::Top, Dock::Bottom] {
            let r = match d {
                Dock::Left => Rect::from_min_max(window.min, pos2(window.min.x + thick, window.max.y)),
                Dock::Right => Rect::from_min_max(pos2(window.max.x - thick, window.min.y), window.max),
                Dock::Top => Rect::from_min_max(window.min, pos2(window.max.x, window.min.y + thick)),
                _ => Rect::from_min_max(pos2(window.min.x, window.max.y - thick), window.max),
            };
            if d == target {
                painter.rect_filled(r, 4.0, accent.gamma_multiply(0.30));
                painter.rect_stroke(r.shrink(1.0), 4.0, Stroke::new(2.0, accent), egui::StrokeKind::Inside);
            } else {
                // A thin line where each edge is.
                let line = match d {
                    Dock::Left => Rect::from_min_max(r.min, pos2(r.min.x + 4.0, r.max.y)),
                    Dock::Right => Rect::from_min_max(pos2(r.max.x - 4.0, r.min.y), r.max),
                    Dock::Top => Rect::from_min_max(r.min, pos2(r.max.x, r.min.y + 4.0)),
                    _ => Rect::from_min_max(pos2(r.min.x, r.max.y - 4.0), r.max),
                };
                painter.rect_filled(line, 2.0, accent.gamma_multiply(0.45));
            }
        }
        let what = match target {
            Dock::Float => "Float here".to_string(),
            d => format!("Dock {}", d.name().to_lowercase()),
        };
        let galley = painter.layout_no_wrap(what, FontId::proportional(13.0), ctx.global_style().visuals.strong_text_color());
        let at = p + vec2(16.0, 14.0);
        let bg = Rect::from_min_size(at, galley.size()).expand(5.0);
        painter.rect_filled(bg, 4.0, ctx.global_style().visuals.window_fill);
        painter.rect_stroke(bg, 4.0, Stroke::new(1.0, accent), egui::StrokeKind::Inside);
        painter.galley(at, galley, Color32::PLACEHOLDER);
        ctx.request_repaint();
    }

    /// Picks and orders the tool panel's buttons, and where it sits.
    fn customize_bar_win(&mut self, ctx: &egui::Context) {
        if !self.customize_bar {
            return;
        }
        let mut open = true;
        egui::Window::new("Tool panel").open(&mut open).collapsible(false).resizable(true).default_width(540.0).show(ctx, |ui| {
            ui.label("Buttons for the tools and actions you use most. Drag the panel by its grip to any edge of the window, or leave it floating. Page buttons act on the page in view (or the pages picked in the overview).");
            ui.horizontal(|ui| {
                let mut on = self.tool_panel_on();
                if ui.checkbox(&mut on, "Show the tool panel").on_hover_text("Ctrl+Shift+T").changed() {
                    self.set_tool_panel(on);
                }
                ui.separator();
                ui.label("Dock:");
                for d in Dock::ALL {
                    if ui.selectable_label(self.prefs.tool_dock == d, d.name()).clicked() {
                        self.set_tool_dock(d);
                    }
                }
                ui.separator();
                if ui.checkbox(&mut self.prefs.tool_names, "Names").changed() {
                    self.prefs_dirty = true;
                }
            });
            if let Some(team) = self.team_panel.clone() {
                ui.horizontal(|ui| {
                    if self.prefs.toolbar_team {
                        ui.weak("Following the team's panel: a change here makes it your own.");
                    } else if ui.button("Use the team's panel").on_hover_text(format!("{} buttons, from the team folder's {}; followed as the team changes it", team.buttons.len(), crate::team::PANEL)).clicked() {
                        self.use_team_panel();
                    }
                });
            }
            ui.separator();
            let (was_bar, was_lines) = self.panel_bar();
            let (mut bar, mut lines) = (was_bar.clone(), was_lines.clone());
            ui.columns(2, |cols| {
                cols[0].strong("On the panel");
                if bar.is_empty() {
                    cols[0].weak("Nothing yet: add from the list, or start with a suggested set.");
                }
                cols[0].horizontal(|ui| {
                    if ui.add_enabled(bar != crate::quickbar::STARTER, egui::Button::new("Use the suggested set").small()).clicked() {
                        bar = crate::quickbar::STARTER.to_vec();
                        lines = None;
                    }
                    if ui.add_enabled(lines.is_some(), egui::Button::new("Lines by kind").small()).on_hover_text("Lines wherever the kind of button changes (tools, markups, pages, view), instead of where you put them").clicked() {
                        lines = None;
                    }
                });
                egui::ScrollArea::vertical().id_salt("bar-on").max_height(380.0).show(&mut cols[0], |ui| {
                    let mut change: Option<(usize, i32)> = None;
                    let n = bar.len();
                    let mut line_at = None;
                    for (i, a) in bar.iter().enumerate() {
                        let line = crate::quickbar::line_before(&bar, lines.as_deref(), i);
                        if line {
                            ui.separator();
                        }
                        ui.horizontal(|ui| {
                            let tip = if line { "Take away the line before it" } else { "A line before it, to set it apart from those above" };
                            if ui.add_enabled(i > 0, egui::Button::selectable(line, "—").small()).on_hover_text(tip).clicked() {
                                line_at = Some(i);
                            }
                            if ui.add_enabled(i > 0, egui::Button::new("⏶").small()).on_hover_text("Earlier").clicked() {
                                change = Some((i, -1));
                            }
                            if ui.add_enabled(i + 1 < n, egui::Button::new("⏷").small()).on_hover_text("Later").clicked() {
                                change = Some((i, 1));
                            }
                            if ui.small_button("✖").on_hover_text("Take off the panel").clicked() {
                                change = Some((i, 0));
                            }
                            ui.label(format!("{}  {}", a.icon(), self.action_title(*a)));
                        });
                    }
                    if let Some(i) = line_at {
                        // Placed by hand from here on, starting from where they are now.
                        let mut l = crate::quickbar::lines_of(&bar, lines.as_deref());
                        match l.iter().position(|x| *x == bar[i]) {
                            Some(k) => {
                                l.remove(k);
                            }
                            None => l.push(bar[i]),
                        }
                        lines = Some(l);
                    }
                    match change {
                        Some((i, 0)) => {
                            bar.remove(i);
                        }
                        Some((i, d)) => bar.swap(i, (i as i32 + d) as usize),
                        None => {}
                    }
                });
                cols[1].strong("Add");
                egui::ScrollArea::vertical().id_salt("bar-all").max_height(400.0).show(&mut cols[1], |ui| {
                    let mut last = None;
                    for a in Action::ALL {
                        if last.is_some_and(|p| p != a.part()) {
                            ui.separator();
                        }
                        last = Some(a.part());
                        if bar.contains(&a) {
                            continue;
                        }
                        if ui.button(format!("{}  {}", a.icon(), self.action_title(a))).clicked() {
                            bar.push(a);
                        }
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_enabled(!bar.is_empty(), egui::Button::new("Clear")).on_hover_text("Take every button off").clicked() {
                    bar.clear();
                    lines = None;
                }
                if ui.add_enabled(!bar.is_empty(), egui::Button::new("Share…")).on_hover_text(format!("Save these buttons and lines as a file: put it in the team folder as {} and it's everyone's starting panel", crate::team::PANEL)).clicked() {
                    self.ask = Some(Pick::SharePanel);
                }
                if ui.button("Done").clicked() {
                    self.customize_bar = false;
                }
            });
            if let Some(l) = lines.as_mut() {
                l.retain(|a| bar.contains(a));
            }
            if bar != was_bar || lines != was_lines {
                self.set_panel(bar, lines);
            }
        });
        if !open {
            self.customize_bar = false;
        }
    }

    // -----------------------------------------------------------------------
    // Command finder

    /// Ctrl+K: type a few letters of what you want; Enter (or a click) does it.
    /// Every action the tool panel can hold, each with its shortcut, so it also teaches them.
    fn palette_win(&mut self, ctx: &egui::Context) {
        let Some(query) = self.palette.as_ref().map(|p| p.query.clone()) else { return };
        // Those that can be done now first, keeping their order.
        let (now, later): (Vec<Action>, Vec<Action>) = crate::quickbar::find(&query).into_iter().partition(|a| self.action_enabled(*a));
        // Saved tools by name, after what can be done now (first when typed for and nothing else is).
        let tools: Vec<Hit> = if query.trim().is_empty() { Vec::new() } else { self.tool_refs().into_iter().filter(|&r| self.tool_at(r).is_some_and(|t| crate::chest::matches(&t.name, &query))).map(Hit::Tool).collect() };
        let mut hits: Vec<Hit> = now.into_iter().map(Hit::Act).collect();
        hits.extend(tools);
        hits.extend(later.into_iter().map(Hit::Act));
        let Some(pal) = self.palette.as_mut() else { return };
        let (up, down, enter, esc) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, Key::Enter),
                i.consume_key(egui::Modifiers::NONE, Key::Escape),
            )
        });
        if down {
            pal.pick = (pal.pick + 1).min(hits.len().saturating_sub(1));
        }
        if up {
            pal.pick = pal.pick.saturating_sub(1);
        }
        pal.pick = pal.pick.min(hits.len().saturating_sub(1));
        let mut run = if enter { hits.get(pal.pick).copied() } else { None };
        let mut close = esc;
        let enabled: Vec<bool> = hits.iter().map(|h| if let Hit::Act(a) = h { self.action_enabled(*a) } else { !self.pages.is_empty() }).collect();
        let names: Vec<(String, &'static str, String)> = hits
            .iter()
            .map(|h| match h {
                Hit::Act(a) => (crate::keys::plain_name(*a).to_string(), a.icon(), self.action_key(*a)),
                Hit::Tool(r) => {
                    let name = self.tool_at(*r).map(|t| t.name.as_str()).unwrap_or("");
                    let label = match r {
                        ToolRef::Own(_) => format!("Place tool: {name}"),
                        ToolRef::Team(s, _) => format!("Place team tool: {name} ({})", self.team_tools[*s].name),
                    };
                    (label, Action::SaveTool.icon(), String::new())
                }
            })
            .collect();
        let Some(pal) = self.palette.as_mut() else { return };
        let shown = egui::Area::new(egui::Id::unique("greenline-palette")).order(egui::Order::Foreground).anchor(Align2::CENTER_TOP, vec2(0.0, 80.0)).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).inner_margin(8.0).show(ui, |ui| {
                ui.set_width(460.0);
                let edit = ui.add(egui::TextEdit::singleline(&mut pal.query).hint_text("Find a command: a tool, an action, a panel…").desired_width(f32::INFINITY));
                edit.request_focus();
                if edit.changed() {
                    pal.pick = 0;
                }
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    if hits.is_empty() {
                        ui.weak("Nothing by that name. Try another word, or F1 for help.");
                    }
                    for (i, a) in hits.iter().enumerate() {
                        let (name, icon, key) = &names[i];
                        let b = egui::Button::selectable(i == pal.pick, (egui::RichText::new(*icon).size(15.0), name.as_str(), egui::Atom::grow())).shortcut_text(key.as_str()).min_size(vec2(ui.available_width(), 24.0));
                        let r = ui.add_enabled(enabled[i], b);
                        if i == pal.pick && (up || down) {
                            r.scroll_to_me(None);
                        }
                        if r.clicked() {
                            run = Some(*a);
                        }
                        if r.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                            pal.pick = i;
                        }
                    }
                });
            });
        });
        // A click anywhere else closes it.
        let outside = ctx.input(|i| i.pointer.press_origin()).is_some_and(|p| !shown.response.rect.contains(p));
        if ctx.input(|i| i.pointer.any_pressed()) && outside {
            close = true;
        }
        if let Some(h) = run {
            self.palette = None;
            match h {
                Hit::Act(a) if self.action_enabled(a) => self.run_action(a),
                Hit::Tool(r) => self.place_tool(r),
                _ => {}
            }
        } else if close {
            self.palette = None;
        }
    }

    fn toggle_right_panel(&mut self, stamps: bool) {
        self.show_review = false;
        if stamps {
            self.show_stamps = !self.show_stamps;
            self.show_markups &= !self.show_stamps;
        } else {
            self.show_markups = !self.show_markups;
            self.show_stamps &= !self.show_markups;
        }
    }

    /// Uploads library images used by markups or listed in the panel.
    fn load_textures(&mut self, ctx: &egui::Context) {
        let names: HashSet<String> = self
            .annots
            .iter()
            .filter_map(|a| if let Kind::Image { image, .. } = &a.kind { Some(image) } else { None })
            .chain(self.library.entries.iter().map(|e| &e.image))
            .chain(self.team_stamps.iter().map(|e| &e.image))
            // The image being placed, so its preview shows it.
            .chain(match &self.placing {
                Some(Place::Image { image, .. }) => Some(image),
                _ => None,
            })
            // Pictures in saved tools, for their previews.
            .chain(self.chest.tools.iter().chain(self.team_tools.iter().flat_map(|s| s.tools.iter())).flat_map(|t| t.markups.iter()).filter_map(|a| if let Kind::Image { image, .. } = &a.kind { Some(image) } else { None }))
            .filter(|n| !self.textures.contains_key(*n) && !self.tex_failed.contains(*n))
            .cloned()
            .collect();
        // Decoded on threads of their own (a photo takes a while); a pale square
        // stands in meanwhile.
        for name in names {
            let blank = egui::ColorImage::filled([1, 1], Color32::from_gray(235));
            self.textures.insert(name.clone(), ctx.load_texture(format!("img-{name}"), blank, TextureOptions::LINEAR));
            // One decoder thread, in turn: a document with many photos mustn't decode them all at once.
            let decoder = self.decoder.get_or_insert_with(|| {
                let (tx, rx) = mpsc::channel::<String>();
                let (done, ctx) = (self.decoding.0.clone(), ctx.clone());
                std::thread::spawn(move || {
                    for name in rx {
                        let img = stamps::decode(&name).map(|img| egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())).map_err(|e| e.to_string());
                        if done.send((name, img)).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                });
                tx
            });
            let _ = decoder.send(name);
        }
        while let Ok((name, img)) = self.decoding.1.try_recv() {
            match img {
                Ok(ci) => {
                    let opts = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
                    self.textures.insert(name.clone(), ctx.load_texture(format!("img-{name}"), ci, opts));
                }
                Err(e) => {
                    self.textures.remove(&name);
                    self.tex_failed.insert(name);
                    self.toast(format!("Stamp image missing: {e}"));
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Painting

    fn text_metrics(&mut self, painter: &Painter) -> (f32, f32) {
        if let Some(k) = self.text_k {
            return k;
        }
        let sample = "Hamburgefonstiv Quick review 0123";
        let g = painter.layout_no_wrap(sample.into(), FontId::new(100.0, helv()), Color32::BLACK);
        let k = annot::text_width(sample, 100.0) / g.size().x.max(1.0);
        let g = painter.layout_no_wrap("H".into(), FontId::new(100.0 * k, helv()), Color32::BLACK);
        let baseline = g.rows.first().and_then(|r| r.row.glyphs.first().map(|gl| r.pos.y + gl.pos.y)).unwrap_or(80.0);
        self.text_k = Some((k, baseline / 100.0));
        self.text_k.unwrap()
    }

    fn paint(&mut self, ui: &mut Ui) {
        let ppp = ui.ctx().pixels_per_point();
        let painter = ui.painter_at(self.canvas);
        painter.rect_filled(self.canvas, 0.0, crate::theme::canvas(ui.visuals()));
        let k = self.text_metrics(&painter);
        let shadow = crate::theme::page_shadow(ui.visuals());
        let vis = self.visible_pages();
        for &i in &vis {
            let pr = self.page_doc_rect(i);
            let sr = Rect::from_min_max(self.to_screen(pr.min), self.to_screen(pr.max));
            painter.add(shadow.as_shape(sr, 0.0));
            painter.rect_filled(sr, 0.0, Color32::WHITE);
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            let base_scale = self.base.get(&i).map(|t| t.scale).unwrap_or(0.0);
            if let Some(t) = self.base.get(&i) {
                painter.image(t.tex.id(), sr, uv, Color32::WHITE);
            } else if let Some(t) = self.thumbs.get(&i) {
                // Its thumbnail, blown up, until the page itself is rendered.
                painter.image(t.tex.id(), sr, uv, Color32::WHITE);
            }
            // Tiles over it, any left at an old zoom first and the current ones on top.
            let mut tiles: Vec<&PageTex> = self.patch.iter().filter(|(k, t)| k.0 == i && t.scale > base_scale).map(|(_, t)| t).collect();
            tiles.sort_by(|a, b| (a.scale == self.zoom * ppp).cmp(&(b.scale == self.zoom * ppp)).then(a.scale.total_cmp(&b.scale)));
            for t in tiles {
                let min = pr.min + vec2(t.origin[0] as f32, t.origin[1] as f32) / t.scale;
                let max = min + vec2(t.size[0] as f32, t.size[1] as f32) / t.scale;
                let r = Rect::from_min_max(self.to_screen(min), self.to_screen(max));
                if r.intersects(self.canvas) {
                    painter.image(t.tex.id(), r, uv, Color32::WHITE);
                }
            }
        }
        // Markups over all the sheets, so one running off its page (a note too
        // long for where it is) still shows past the edge rather than being cut off.
        let pp = painter.with_clip_rect(self.canvas);
        let mut drawn = 0;
        for &i in &vis {
            // The part of the page on screen (page points), with room for strokes
            // drawn wider than their width when zoomed far out: markups wholly
            // outside it aren't drawn at all.
            let shown = Rect::from_min_max(self.screen_to_page(i, self.canvas.min), self.screen_to_page(i, self.canvas.max)).expand(4.0 / self.zoom);
            // Flattened markups and erased areas first: part of the sheet, so kept on it.
            let sheet = Rect::from_min_max(self.page_to_screen(i, Pos2::ZERO), self.page_to_screen(i, self.pages[i].to_pos2()));
            let on_sheet = pp.with_clip_rect(sheet.intersect(self.canvas));
            let on_page = self.annots.iter().filter(|a| a.page == i);
            // Drawn into the sheet's renders, under the PDF's own comments as in an export
            // (proposed ones too, where accepting them would put them); painted here only
            // until renders with them as they are now arrive.
            let flat_rendered = self.flat_rendered(i);
            let flat = self.flat_iter(i, true).map(|(a, _)| a).filter(|_| !flat_rendered);
            for a in flat.chain(on_page.filter(|a| !a.style.flat)) {
                let g = a.geom();
                if !g.bounds.intersects(shown) {
                    continue;
                }
                drawn += 1;
                let pp = batch(&pp, drawn);
                if a.style.flat {
                    paint_prims(&on_sheet, self.page_to_screen(i, Pos2::ZERO), self.zoom, &g.prims, k, 1.0, &self.textures);
                    continue;
                }
                if Some(a.id) == self.editing && !self.inactive {
                    // The editor draws the text and its underlines.
                    let mut plain = a.clone();
                    plain.style.underline = false;
                    plain.style.runs.iter_mut().for_each(|r| r.fmt.underline = false);
                    let prims: Vec<Prim> = plain.geom().prims.iter().filter(|p| !matches!(p, Prim::Text { .. })).cloned().collect();
                    if let Kind::Text { .. } = a.kind {
                        let r = a.text_box().unwrap();
                        let r = Rect::from_min_max(self.page_to_screen(i, r.min), self.page_to_screen(i, r.max));
                        pp.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_gray(150)), egui::StrokeKind::Outside);
                    }
                    paint_prims(&pp, self.page_to_screen(i, Pos2::ZERO), self.zoom, &prims, k, 1.0, &self.textures);
                    continue;
                }
                if speck(&pp, self.page_to_screen(i, Pos2::ZERO), self.zoom, a, &g, 3.0) {
                    continue;
                }
                paint_prims(&pp, self.page_to_screen(i, Pos2::ZERO), self.zoom, &g.prims, k, 1.0, &self.textures);
            }
            // Live preview (of a gesture in the active pane only).
            let drag = if self.inactive { &Drag::None } else { &self.drag };
            match drag {
                Drag::Create { page, start, cur } if *page == i && self.building.is_none() => {
                    let cur = if self.shift && matches!(self.tool, Tool::Length | Tool::Dimension | Tool::Calibrate | Tool::Polyline | Tool::Line | Tool::Arrow) {
                        straight_on(self.pages[i], *start, *cur)
                    } else if self.shift && squares(self.tool) {
                        square_on(self.pages[i], *start, *cur)
                    } else {
                        *cur
                    };
                    let along_text = if self.tool == Tool::Highlight { self.text_hl_lines(i, cur) } else { None };
                    let preview = if along_text.is_some() { None } else { self.preview_kind(*start, cur) };
                    for r in along_text.unwrap_or_default() {
                        let a = self.sketch(i, self.color(), Kind::Highlight { rect: r });
                        paint_prims(&pp, self.page_to_screen(i, Pos2::ZERO), self.zoom, &a.prims(), k, 0.7, &self.textures);
                    }
                    if let Some(kind) = preview {
                        let color = if matches!(self.tool, Tool::Calibrate | Tool::ScaleRegion | Tool::Erase | Tool::Snapshot | Tool::Cut) { [0, 150, 255] } else { self.color() };
                        let mut a = self.sketch(i, color, kind);
                        measure::relabel(std::slice::from_mut(&mut a), &self.scales, self.prefs.units);
                        paint_prims(&pp, self.page_to_screen(i, Pos2::ZERO), self.zoom, &a.prims(), k, 0.7, &self.textures);
                    }
                }
                Drag::Pen { page, pts } if *page == i => {
                    let a = Annot { id: 0, page: i, color: self.color(), width: self.width, kind: Kind::Pen { pts: pts.clone() }, wrap_w: None, group: None, info: Default::default(), style: Default::default() };
                    paint_prims(&pp, self.page_to_screen(i, Pos2::ZERO), self.zoom, &a.prims(), k, 1.0, &self.textures);
                }
                Drag::Marquee { page, start, cur } if *page == i => {
                    let r = Rect::from_two_pos(self.page_to_screen(i, *start), self.page_to_screen(i, *cur));
                    if crossing(*start, *cur) {
                        // Dashed: anything it touches.
                        pp.rect_filled(r, 0.0, SEL.gamma_multiply(0.06));
                        let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                        pp.extend(Shape::dashed_line(&pts, Stroke::new(1.0, SEL), 5.0, 3.0));
                    } else {
                        pp.rect(r, 0.0, SEL.gamma_multiply(0.12), Stroke::new(1.0, SEL), egui::StrokeKind::Middle);
                    }
                }
                Drag::Lasso { page, pts } if *page == i && pts.len() > 1 => {
                    let s: Vec<Pos2> = pts.iter().map(|p| self.page_to_screen(i, *p)).collect();
                    pp.add(Shape::closed_line(s, Stroke::new(1.0, SEL)));
                }
                _ => {}
            }
            // Proposed markups: drawn as they'd be accepted, each over a faint orange
            // wash and in a dashed orange outline.
            for b in self.props.batches.iter().filter(|b| self.proposed_now(b)) {
                for a in b.annots.iter().filter(|a| a.page == i) {
                    let r = a.bounds();
                    let r = Rect::from_min_max(self.page_to_screen(i, r.min), self.page_to_screen(i, r.max)).expand(4.0);
                    let hot = self.props_hover.as_ref().is_some_and(|(bid, id)| *bid == b.id && *id == a.id);
                    pp.rect_filled(r, 0.0, PROPOSED.gamma_multiply(if hot { 0.14 } else { 0.08 }));
                    // A flattened one (an erasure) is in the sheet already, under the markups.
                    if !a.style.flat {
                        paint_prims(&pp, self.page_to_screen(i, Pos2::ZERO), self.zoom, &a.geom().prims, k, 0.85, &self.textures);
                    }
                    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                    pp.extend(Shape::dashed_line(&pts, Stroke::new(if hot { 2.5 } else { 1.2 }, PROPOSED), 5.0, 3.0));
                }
            }
            // Where the pointer snaps to: a small square there (worked out once, for the preview too).
            let hover_snap = self.hover.filter(|h| !self.shift && !self.inactive && self.snapping() && self.page_at(*h) == Some(i)).map(|h| self.snap(i, self.screen_to_page(i, h)));
            // Or a point being dragged by its handle.
            let hover_snap = hover_snap.or_else(|| {
                let (pg, id) = self.snap_handle().filter(|(pg, _)| *pg == i && !self.shift && !self.inactive)?;
                self.hover.map(|h| self.snap_near(pg, self.screen_to_page(pg, h), Some(id)))
            });
            if let Some((q, hit)) = hover_snap {
                if hit {
                    let c = self.page_to_screen(i, q);
                    pp.rect_stroke(Rect::from_center_size(c, Vec2::splat(9.0)), 0.0, Stroke::new(1.5, SEL), egui::StrokeKind::Middle);
                }
            }
            // The measurement being clicked out, running to the pointer.
            if let Some((page, pts)) = self.building.as_ref().filter(|(p, _)| *p == i && !self.inactive) {
                let mut pts = pts.clone();
                // Over the first point, where a click would close the outline: it snaps there.
                let mut closing = false;
                if let Some(h) = self.hover.filter(|h| self.page_at(*h) == Some(*page)) {
                    let h = self.screen_to_page(i, h);
                    let h = if self.shift {
                        straight_on(self.pages[i], *pts.last().unwrap(), h)
                    } else {
                        hover_snap.map_or(h, |(q, _)| q)
                    };
                    closing = self.closes_on(&pts, h);
                    if !closing {
                        pts.push(h);
                    }
                }
                let calibrating = self.tool == Tool::Calibrate;
                let color = if calibrating || matches!(self.tool, Tool::Erase | Tool::Snapshot | Tool::Cut) { [0, 150, 255] } else { self.color() };
                // A break line: drawn to the pointer, then the part it would hide, washed over.
                let broken = (self.tool == Tool::Breakline && pts.len() == 3).then(|| annot::breakline(pts[0], pts[1], pts[2], self.pages[i])).flatten();
                if self.tool == Tool::Breakline {
                    let origin = self.page_to_screen(i, Pos2::ZERO);
                    let line = match &broken {
                        Some((line, hidden)) => {
                            let outline: Vec<Pos2> = hidden.iter().map(|p| self.page_to_screen(i, *p)).collect();
                            pp.add(Shape::convex_polygon(outline.clone(), Color32::WHITE.gamma_multiply(0.85), Stroke::NONE));
                            pp.add(Shape::closed_line(outline, Stroke::new(1.0, Color32::from_rgb(0, 150, 255))));
                            line.clone()
                        }
                        None => pts[..pts.len().min(2)].to_vec(),
                    };
                    let a = self.sketch(i, self.color(), Kind::Poly { pts: line, closed: false });
                    paint_prims(&pp, origin, self.zoom, &a.prims(), k, 0.9, &self.textures);
                    for p in &pts[..pts.len().min(2)] {
                        pp.circle_stroke(self.page_to_screen(i, *p), 3.0, Stroke::new(1.0, SEL));
                    }
                }
                let kind = if self.tool == Tool::Breakline {
                    Kind::Poly { pts: Vec::new(), closed: false }
                } else if self.outlining() {
                    Kind::Poly { pts: pts.clone(), closed: (self.tool == Tool::Polygon || closing) && pts.len() >= 3 }
                } else {
                    let typed = (self.tool == Tool::Dimension).then(String::new);
                    Kind::Measure { pts: pts.clone(), area: self.tool == Tool::Area && pts.len() >= 3, name: String::new(), value: String::new(), typed, size: self.text_size }
                };
                let mut a = self.sketch(i, color, kind);
                if !calibrating && !self.outlining() {
                    measure::relabel(std::slice::from_mut(&mut a), &self.scales, self.prefs.units);
                }
                paint_prims(&pp, self.page_to_screen(i, Pos2::ZERO), self.zoom, &a.prims(), k, 0.8, &self.textures);
                for p in &pts {
                    pp.circle_stroke(self.page_to_screen(i, *p), 3.0, Stroke::new(1.0, SEL));
                }
                if closing {
                    let c = self.page_to_screen(i, pts[0]);
                    pp.circle_filled(c, 6.0, SEL.gamma_multiply(0.35));
                    pp.circle_stroke(c, 6.0, Stroke::new(2.0, SEL));
                }
            }
            // Scale regions and the calibration line while the scale window is up.
            if self.scale_win.open || self.tool == Tool::ScaleRegion {
                let regions = self.scales.iter().filter(|s| s.page == i).filter_map(|s| s.region.map(|r| (r, s.label.as_str())));
                let target = self.scale_win.target.filter(|(p, _)| *p == i).map(|(_, r)| (r, "New region"));
                for (r, label) in regions.chain(target) {
                    let r = Rect::from_min_max(self.page_to_screen(i, r.min), self.page_to_screen(i, r.max));
                    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                    pp.extend(Shape::dashed_line(&pts, Stroke::new(1.5, SEL), 6.0, 4.0));
                    pp.text(r.left_top() + vec2(4.0, 3.0), Align2::LEFT_TOP, label, FontId::proportional(12.0), SEL);
                }
            }
            if let Some((_, a, b)) = self.scale_win.calib.filter(|(p, ..)| *p == i) {
                pp.line_segment([self.page_to_screen(i, a), self.page_to_screen(i, b)], Stroke::new(2.0, SEL));
                for p in [a, b] {
                    pp.circle_stroke(self.page_to_screen(i, p), 4.0, Stroke::new(1.5, SEL));
                }
            }
            // Where a stamp being placed will land: the drag so far, or centered on the pointer.
            if let Some(place) = self.placing.as_ref().filter(|_| !self.inactive) {
                let at = match &self.drag {
                    Drag::Place { page, start, cur } => (*page == i).then_some((*start, *cur)),
                    _ => self.hover.filter(|h| self.page_at(*h) == Some(i)).map(|h| self.screen_to_page(i, h)).map(|p| (p, p)),
                };
                if let (Some((start, _)), Place::Tool(t)) = (at, place) {
                    let placed = t.placed(i, start, self.pages[i]);
                    let mut bb = Rect::NOTHING;
                    for a in &placed {
                        let mut a = a.clone();
                        measure::relabel(std::slice::from_mut(&mut a), &self.scales, self.prefs.units);
                        paint_prims(&pp, self.page_to_screen(i, Pos2::ZERO), self.zoom, &a.prims(), k, 0.6, &self.textures);
                        bb = bb.union(a.bounds());
                    }
                    pp.rect_stroke(Rect::from_min_max(self.page_to_screen(i, bb.min), self.page_to_screen(i, bb.max)), 0.0, Stroke::new(1.0, SEL), egui::StrokeKind::Outside);
                } else if let Some((start, cur)) = at {
                    let color = if matches!(place, Place::Date) { DATE_COLOR } else { self.color() };
                    let a = Annot { id: 0, page: i, color, width: self.width, kind: self.placed_kind(place, start, cur), wrap_w: None, group: None, info: Default::default(), style: Default::default() };
                    paint_prims(&pp, self.page_to_screen(i, Pos2::ZERO), self.zoom, &a.prims(), k, 0.6, &self.textures);
                    let b = a.bounds();
                    pp.rect_stroke(Rect::from_min_max(self.page_to_screen(i, b.min), self.page_to_screen(i, b.max)), 0.0, Stroke::new(1.0, SEL), egui::StrokeKind::Outside);
                }
            }
            // Search matches: a soft wash on each, the current one outlined.
            if self.find.open {
                let cur = self.find.cur.and_then(|c| self.find.hits.get(c)).map(|h| h as *const _);
                for h in self.find.hits.iter().filter(|(p, _)| *p == i) {
                    let current = cur == Some(h as *const _);
                    for r in &h.1 {
                        let r = Rect::from_min_max(self.page_to_screen(i, r.min), self.page_to_screen(i, r.max)).expand(1.5);
                        pp.rect_filled(r, 2.0, FOUND.gamma_multiply(if current { 0.45 } else { 0.25 }));
                        if current {
                            pp.rect_stroke(r, 2.0, Stroke::new(2.0, FOUND), egui::StrokeKind::Outside);
                        }
                    }
                }
            }
            // Selection, plus what a marquee in progress would add.
            let pending = |a: &Annot| match drag {
                Drag::Marquee { page, start, cur } if *page == i => boxed(a, *start, *cur),
                Drag::Lasso { page, pts } if *page == i => lassoed(a, pts),
                _ => false,
            };
            // What the box or lasso would add on release, with the rest of each caught group.
            let mut caught: HashSet<u64> = HashSet::new();
            let mut caught_groups: HashSet<u64> = HashSet::new();
            if matches!(drag, Drag::Marquee { page, .. } | Drag::Lasso { page, .. } if *page == i) {
                for a in self.annots.iter().filter(|a| a.page == i && !a.style.flat && pending(a)) {
                    caught.insert(a.id);
                    // Match format gives its look to just what it catches.
                    if self.matching.is_none() {
                        caught_groups.extend(a.group);
                    }
                }
            }
            let sole = self.sole().map(|a| a.id);
            // A wholly selected group: one outline round it, not one round each piece.
            // (Flattened pieces are part of the sheet: a group of their own.)
            let mut groups: HashMap<(u64, bool), (Rect, bool)> = HashMap::new();
            for a in self.annots.iter().filter(|a| a.page == i) {
                if let Some(g) = a.group {
                    let e = groups.entry((g, a.style.flat)).or_insert((Rect::NOTHING, true));
                    e.0 = e.0.union(a.bounds());
                    e.1 &= self.selected.contains(&a.id);
                }
            }
            let in_group = |a: &Annot| a.group.is_some_and(|g| groups.get(&(g, a.style.flat)).is_some_and(|e| e.1)) && sole != Some(a.id);
            for a in self.annots.iter().filter(|a| a.page == i && (self.selected.contains(&a.id) || caught.contains(&a.id) || (!a.style.flat || a.style.erase) && a.group.is_some_and(|g| caught_groups.contains(&g)))) {
                if !in_group(a) {
                    let b = a.bounds();
                    let r = Rect::from_min_max(self.page_to_screen(i, b.min), self.page_to_screen(i, b.max)).expand(3.0);
                    pp.rect_stroke(r, 0.0, Stroke::new(1.0, SEL), egui::StrokeKind::Outside);
                }
                if a.style.locked && self.selected.contains(&a.id) {
                    // No handles: a lock at its corner says why.
                    let b = a.bounds();
                    let at = self.page_to_screen(i, pos2(b.max.x, b.min.y)) + vec2(4.0, -4.0);
                    painter.circle(at, 8.0, Color32::WHITE, Stroke::new(1.0, SEL));
                    painter.text(at, egui::Align2::CENTER_CENTER, "🔒", egui::FontId::proportional(10.0), SEL);
                } else if sole == Some(a.id) {
                    for (_, hp) in Self::handles(a) {
                        let c = self.page_to_screen(i, hp);
                        painter.rect(Rect::from_center_size(c, Vec2::splat(8.0)), 1.0, Color32::WHITE, Stroke::new(1.5, SEL), egui::StrokeKind::Middle);
                    }
                }
            }
            for (b, all) in groups.into_values() {
                if all {
                    let r = Rect::from_min_max(self.page_to_screen(i, b.min), self.page_to_screen(i, b.max)).expand(3.0);
                    pp.rect_stroke(r, 0.0, Stroke::new(1.0, SEL), egui::StrokeKind::Outside);
                }
            }
        }
    }

    fn preview_kind(&self, start: Pos2, cur: Pos2) -> Option<Kind> {
        let rect = Rect::from_two_pos(start, cur);
        let size = self.text_size;
        Some(match self.tool {
            Tool::Callout => {
                let box_w = annot::default_box_w(size);
                let h = annot::box_rect(Pos2::ZERO, box_w, "", size).height();
                let x = if cur.x >= start.x { cur.x } else { cur.x - box_w };
                Kind::Callout { anchor: start, pos: pos2(x, cur.y - h / 2.0), box_w, text: String::new(), size, leaders: Vec::new() }
            }
            Tool::Text => Kind::Rect { rect },
            Tool::Cloud => Kind::Cloud { rect },
            Tool::Rect => Kind::Rect { rect },
            Tool::Ellipse => Kind::Ellipse { rect },
            Tool::Highlight => Kind::Highlight { rect },
            Tool::Arrow => Kind::Arrow { a: start, b: cur },
            Tool::Line => Kind::Line { a: start, b: cur },
            Tool::Length => Kind::Measure { pts: vec![start, cur], area: false, name: String::new(), value: String::new(), typed: None, size },
            Tool::Dimension => Kind::Measure { pts: vec![start, cur], area: false, name: String::new(), value: String::new(), typed: Some(String::new()), size },
            Tool::Area => Kind::Measure { pts: annot::rect_pts(rect), area: true, name: String::new(), value: String::new(), typed: None, size },
            Tool::Calibrate | Tool::Breakline => Kind::Line { a: start, b: cur },
            Tool::Polyline => Kind::Poly { pts: vec![start, cur], closed: false },
            Tool::Polygon | Tool::Erase | Tool::Snapshot | Tool::Cut => Kind::Poly { pts: annot::rect_pts(rect), closed: true },
            Tool::ScaleRegion => Kind::Rect { rect },
            Tool::Select | Tool::Pen => return None,
        })
    }

    fn text_editor(&mut self, ctx: &egui::Context) {
        let Some(id) = self.editing else { return };
        let Some(a) = self.find(id) else {
            self.editing = None;
            return;
        };
        let (page, size, color) = (a.page, a.text_size().unwrap(), a.color);
        let r = a.text_box().unwrap();
        let halign = match a.style.align {
            annot::HAlign::Left => egui::Align::LEFT,
            annot::HAlign::Center => egui::Align::Center,
            annot::HAlign::Right => egui::Align::RIGHT,
        };
        let drop = a.text_drop();
        let k = self.text_k.unwrap_or((1.0, 0.8));
        let z = self.zoom;
        let pad = annot::pad(size);
        let pos = self.page_to_screen(page, r.min + vec2(pad, pad + drop));
        let width = (r.width() - 2.0 * pad) * z;
        let fs = (size * z * k.0).max(6.0);
        let mut text = text_of(a).to_string();
        // The note as it was, for carrying each word's formatting through the edit.
        let (old_text, whole) = (text.clone(), a.style.whole());
        let old_fmts = a.style.fmts(old_text.chars().count());
        let typing = self.typing;
        let needs_focus = std::mem::take(&mut self.edit_needs_focus);
        for (i, k) in [Key::B, Key::I, Key::U].into_iter().enumerate() {
            if ctx.input_mut(|inp| inp.consume_key(egui::Modifiers::COMMAND, k)) {
                self.toggle_format(i);
            }
        }
        // Formatting may have just changed (B / I / U): lay out with it.
        let fmts_now = self.find(id).map(|a| a.style.fmts(old_text.chars().count())).unwrap_or(old_fmts);
        let typing = self.typing.or(typing);
        let ink = Color32::from_rgb(color[0], color[1], color[2]);
        // Misspelled words, but not the one being typed (the cursor at its end).
        let check = self.prefs.spellcheck;
        let cursor_at = self.edit_sel.as_ref().map(|r| r.end);
        let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
            let t = buf.as_str();
            // The cursor isn't known until the edit is shown: a frame laid out
            // by inference at most, then by what's stored.
            let f = annot::carry_fmts(&old_text, &fmts_now, t, typing, whole, None);
            let bad: Vec<std::ops::Range<usize>> = if check { crate::spell::misspelled(t).into_iter().filter(|r| Some(r.end) != cursor_at).collect() } else { Vec::new() };
            let mut job = note_job_checked(t, &f, fs, ink, wrap, &bad);
            job.halign = halign;
            ui.painter().layout_job(job)
        };
        let out = egui::Area::new(egui::Id::unique("greenline-edit"))
            .fixed_pos(pos)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                // Areas default to a narrow max width; wrap exactly at the box's text width.
                let w = width.max(20.0);
                ui.set_min_width(w);
                ui.set_max_width(w);
                // A line of the note's text high, not a button's (egui 0.37's floor for text boxes).
                ui.spacing_mut().interact_size.y = 0.0;
                egui::TextEdit::multiline(&mut text)
                    .id(egui::Id::unique(("greenline-edit", self.generation, id)))
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO)
                    .desired_width(width.max(20.0))
                    .desired_rows(1)
                    .align(Align2([halign, egui::Align::Min]))
                    // Its row height sizes the editor and the caret, even with a layouter
                    // (which still picks each word's face; the styled faces share this height).
                    .font(FontId::new(fs, helv()))
                    .layouter(&mut layouter)
                    .show(ui)
            })
            .inner;
        let resp = out.response.response.clone();
        if needs_focus {
            resp.request_focus();
        }
        // Right-click: what the word at the cursor might be, or keep it as it is.
        let mut menu_open = false;
        if self.prefs.spellcheck {
            let at = out.cursor_range.map(|c| c.primary.index.0).or(self.edit_sel.as_ref().map(|r| r.start));
            let chars: Vec<char> = text.chars().collect();
            let word = at.and_then(|at| crate::spell::words(&text).into_iter().find(|r| r.start <= at && at <= r.end));
            let mut keep_focus = false;
            let mut replaced_to = None;
            resp.context_menu(|ui| {
                keep_focus = true;
                let Some(r) = word.clone() else {
                    ui.weak("Click into a word for spelling suggestions");
                    return;
                };
                let w: String = chars[r.clone()].iter().collect();
                match crate::spell::dict() {
                    None => {
                        ui.weak("The dictionary is still loading");
                    }
                    Some(d) if d.ok(&w) => {
                        ui.weak(format!("“{w}” is spelled right"));
                    }
                    Some(d) => {
                        let sugg = d.suggest(&w, 6);
                        if sugg.is_empty() {
                            ui.weak("No suggestions");
                        }
                        for sg in sugg {
                            if ui.button(&sg).clicked() {
                                let mut c = chars.clone();
                                c.splice(r.clone(), sg.chars());
                                text = c.into_iter().collect();
                                replaced_to = Some(r.start + sg.chars().count());
                                ui.close();
                            }
                        }
                        ui.separator();
                        if ui.button(format!("Add “{w}” to my dictionary")).clicked() {
                            crate::spell::add_word(&w);
                            ui.close();
                        }
                    }
                }
            });
            // Typing goes on after the word put in.
            if let Some(at) = replaced_to {
                let tid = egui::Id::unique(("greenline-edit", self.generation, id));
                if let Some(mut st) = egui::TextEdit::load_state(ctx, tid) {
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
                    st.store(ctx, tid);
                }
                self.edit_sel = Some(at..at);
            }
            if keep_focus {
                // The menu took the focus for a moment: typing goes on after it.
                self.edit_needs_focus = true;
                menu_open = true;
            }
        }
        let sel = out.cursor_range.map(|c| c.as_sorted_char_range()).map(|r| r.start.0..r.end.0);
        if text != old_text {
            let cursor = out.cursor_range.map(|c| c.primary.index.0);
            let fmts = annot::carry_fmts(&old_text, &fmts_now, &text, typing, whole, cursor);
            if let Some(a) = self.find_mut(id) {
                if let Some(t) = a.text_mut() {
                    *t = text;
                }
                if !fmts.is_empty() {
                    a.style.set_fmts(&fmts);
                }
                self.dirty = true;
            }
        } else if sel.is_some() && self.edit_sel.is_some() && sel != self.edit_sel {
            // The cursor moved without typing: what's typed next takes its formatting from there.
            self.typing = None;
        }
        // No cursor while a click on B / I / U has the focus for a moment: keep the last.
        if sel.is_some() {
            self.edit_sel = sel;
        }
        let done = ctx.input(|i| i.key_pressed(Key::Escape) || (i.modifiers.command && i.key_pressed(Key::Enter)));
        if done || (!needs_focus && !menu_open && resp.lost_focus()) {
            self.commit_edit();
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("New").on_hover_text("A blank document to mark up (Ctrl+N)").clicked() {
                self.new_doc.get_or_insert_with(NewDoc::default);
            }
            if ui.button("Open").on_hover_text("Ctrl+O").clicked() {
                self.ask = Some(Pick::Open);
            }
            ui.add_enabled_ui(self.path.is_some(), |ui| {
                ui.menu_button("Export ⏷", |ui| {
                    if ui.button(format!("Flattened PDF{}", self.keyed("Ctrl+E"))).on_hover_text("Markups burned in → <name>_markup.pdf").clicked() {
                        self.export(ExportMode::Flatten, false);
                        ui.close();
                    }
                    if ui.button("Flattened PDF as…   (Ctrl+Shift+E)").clicked() {
                        self.export(ExportMode::Flatten, true);
                        ui.close();
                    }
                    if ui.button(format!("Editable PDF{}", self.keyed("Ctrl+Alt+E"))).on_hover_text("Each markup a movable comment in Bluebeam/Acrobat → <name>_markup_editable.pdf").clicked() {
                        self.export(ExportMode::Editable, false);
                        ui.close();
                    }
                    if ui.button("Comment list (CSV)").on_hover_text("<name>_comments.csv: page, type, comment").clicked() {
                        self.export_csv(false);
                        ui.close();
                    }
                    if ui.button("Measurements (CSV)").on_hover_text("<name>_measurements.csv: page, name, length, area, width, height").clicked() {
                        self.export_measurements();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Smaller copy (PDF)").on_hover_text("<name>_smaller.pdf: big scans and photos brought down to 200 dpi and recompressed; the original stays as it is").clicked() {
                        self.smaller_copy();
                        ui.close();
                    }
                });
            });
            ui.separator();
            // Panels in one menu, so the bar stays a single row on normal windows.
            ui.menu_button("Panels ⏷", |ui| {
                if ui.selectable_label(self.show_sidebar, format!("Pages{}", self.keyed("S"))).on_hover_text("Thumbnail sidebar").clicked() {
                    self.show_sidebar = !self.show_sidebar;
                    ui.close();
                }
                if ui.selectable_label(self.overview, format!("Overview{}", self.keyed("O"))).on_hover_text("All pages at a glance").clicked() && !self.pages.is_empty() {
                    self.toggle_overview();
                    ui.close();
                }
                if ui.selectable_label(self.other.is_some(), "Split screen   (\\)").on_hover_text("Two places side by side: click a pane to work in it, and pick a tab to show another document there").clicked() && !self.pages.is_empty() {
                    self.toggle_split();
                    ui.close();
                }
                if ui.selectable_label(self.show_markups, format!("Markups{}", self.keyed("M"))).on_hover_text("List of markups").clicked() {
                    self.toggle_right_panel(false);
                    ui.close();
                }
                if ui.selectable_label(self.show_stamps, format!("Stamps{}", self.keyed("I"))).on_hover_text("Seals, signatures and dates").clicked() {
                    self.toggle_right_panel(true);
                    ui.close();
                }
                let n = self.props.count();
                let review = if n > 0 { format!("Review{}  ·  {n}", self.keyed("Y")) } else { format!("Review{}", self.keyed("Y")) };
                if ui.selectable_label(self.show_review, review).on_hover_text("Markups proposed by agents, to accept or reject").clicked() {
                    self.show_review = !self.show_review;
                    ui.close();
                }
                ui.separator();
                if ui.selectable_label(self.tool_panel_on(), "Tool panel   (Ctrl+Shift+T)").on_hover_text("Buttons for tools and actions, for working by mouse: drag it by its grip to any edge, or leave it floating").clicked() {
                    let on = !self.tool_panel_on();
                    self.set_tool_panel(on);
                    ui.close();
                }
                if ui.button("Customize tool panel…").on_hover_text("Pick its buttons and where it sits").clicked() {
                    self.customize_bar = true;
                    ui.close();
                }
                ui.separator();
                if ui.button(format!("Find a command…{}", self.keyed("Ctrl+K"))).on_hover_text("Type what you want to do: every tool and action, with its shortcut").clicked() {
                    self.palette = Some(Palette::default());
                    ui.close();
                }
            });
            // The active tool labels its menu, so what clicks will draw stays in sight.
            let label = match self.tool {
                Tool::Calibrate => "Calibrate",
                Tool::ScaleRegion => "Scale region",
                Tool::Erase => "Erase",
                Tool::Snapshot => "Snapshot",
                Tool::Cut => "Cut content",
                t => TOOLS.iter().find(|(x, ..)| *x == t).map_or("Select", |(_, label, _)| *label),
            };
            ui.menu_button(format!("{label} ⏷"), |ui| {
                for (t, label, k) in TOOLS {
                    if t == Tool::Length {
                        ui.separator();
                    }
                    let key = match Action::ALL.into_iter().find(|a| Self::action_tool(*a) == Some(t)) {
                        Some(a) => self.action_key(a),
                        None if shifted(t) => format!("Shift+{}", k.name()),
                        None => k.name().to_string(),
                    };
                    let label = if key.is_empty() { label.to_string() } else { format!("{label}   ({key})") };
                    if ui.selectable_label(self.tool == t, label).clicked() {
                        self.set_tool(t);
                        ui.close();
                    }
                }
                ui.separator();
                if ui.selectable_label(self.tool == Tool::Erase, format!("Erase{}", self.keyed("Shift+E"))).on_hover_text("Erase part of the sheet and its flattened markups (not the other markups): drag a box, or click out an outline").clicked() {
                    self.set_tool(Tool::Erase);
                    ui.close();
                }
                if ui.selectable_label(self.tool == Tool::Snapshot, "Snapshot   (Shift+S)").on_hover_text("Copy part of the sheet (with its flattened markups) to the clipboard as a picture: drag a box, or click out an outline. Ctrl+V pastes it").clicked() {
                    self.set_tool(Tool::Snapshot);
                    ui.close();
                }
                if ui.selectable_label(self.tool == Tool::Cut, "Cut content   (Shift+X)").on_hover_text("Move part of the sheet: it goes to the clipboard as a picture and is erased here; Ctrl+V pastes it where it should go").clicked() {
                    self.set_tool(Tool::Cut);
                    ui.close();
                }
                ui.separator();
                if ui.add_enabled(!self.pages.is_empty(), egui::Button::new("Insert image…   (Shift+I)")).on_hover_text("A photo or sketch as a markup (or drop a PNG/JPEG on a sheet)").clicked() {
                    self.ask = Some(Pick::Picture);
                    ui.close();
                }
                if ui.selectable_label(self.scale_win.open, format!("Scale{}", self.keyed("U"))).on_hover_text("Set the drawing scale for measuring").clicked() {
                    self.scale_win.open = !self.scale_win.open;
                    ui.close();
                }
            })
            .response
            .on_hover_text("Markup tool: the button shows the active one");
            ui.add_enabled_ui(!self.selected.is_empty(), |ui| {
                ui.menu_button("Arrange ⏷", |ui| {
                    self.align_buttons(ui);
                    ui.separator();
                    self.turn_buttons(ui);
                    ui.separator();
                    self.stack_buttons(ui);
                })
                .response
                .on_hover_text("Line selected markups up: with each other, or one (or one group) with the page");
            });
            ui.separator();
            let cur = self.lead().map(|a| a.color).unwrap_or(self.color());
            for (i, (c, name)) in COLORS.iter().enumerate() {
                let col = Color32::from_rgb(c[0], c[1], c[2]);
                let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                let rect = rect.round_to_pixels(ui.pixels_per_point());
                if *c == cur {
                    swatch_ring(ui, rect);
                }
                ui.painter().rect_filled(rect.shrink(2.0), 3.0, col);
                if resp.on_hover_text(format!("{name} ({})", i + 1)).clicked() {
                    self.set_color(i);
                }
            }
            self.more_colors_button(ui, cur);
            self.fill_button(ui);
            ui.separator();
            let mut w = self.width;
            if ui.add(egui::DragValue::new(&mut w).range(0.5..=12.0).speed(0.1).prefix("Line ").suffix(" pt")).on_hover_text("[ / ]").changed() {
                self.set_width(w);
            }
            self.line_type_button(ui);
            self.end_button(ui);
            // Any size in range by dragging or typing; the presets and fitting in its menu.
            let cur_size = self.lead_text_size().unwrap_or(self.text_size);
            let mut size = cur_size;
            let r = ui.add(egui::DragValue::new(&mut size).range(annot::TEXT_SIZE_MIN..=annot::TEXT_SIZE_MAX).speed(0.2).max_decimals(1).prefix("Text ").suffix(" pt"));
            if r.on_hover_text(format!("Text size, {} to {} pt (Shift+[ / Shift+])", annot::TEXT_SIZE_MIN, annot::TEXT_SIZE_MAX)).changed() {
                self.set_text_size(size);
            }
            ui.menu_button("⏷", |ui| {
                for s in TEXT_SIZES {
                    if ui.selectable_label(s == cur_size, format!("{s} pt")).clicked() {
                        self.set_text_size(s);
                        ui.close();
                    }
                }
                ui.separator();
                let notes = self.selected.iter().filter_map(|&id| self.find(id)).any(|a| a.text_box().is_some());
                if ui.add_enabled(notes, egui::Button::new("Fit text to box")).on_hover_text("The biggest text that fits the selected notes' boxes (drag a box's bottom edge or corner to give it a height; without one, the text fills its width)").clicked() {
                    self.fit_text_to_box();
                    ui.close();
                }
                if ui.add_enabled(notes, egui::Button::new("Fit box to text (Alt+Z)")).on_hover_text("The selected notes' boxes drawn tight around their text").clicked() {
                    self.fit_box_to_text();
                    ui.close();
                }
            })
            .response
            .on_hover_text("Text size presets, and fitting text to its box");
            let fmt = self.shown_format();
            let labels = [
                (egui::RichText::new("B").strong(), "Bold (Ctrl+B)"),
                (egui::RichText::new("I").italics(), "Italic (Ctrl+I)"),
                (egui::RichText::new("U").underline(), "Underline (Ctrl+U)"),
            ];
            for (i, (label, tip)) in labels.into_iter().enumerate() {
                if ui.add(egui::Button::selectable(fmt[i], label).min_size(vec2(20.0, 0.0))).on_hover_text(tip).clicked() {
                    self.toggle_format(i);
                }
            }
            let (h, v) = self.shown_align();
            use annot::{HAlign, VAlign};
            let shown = match h {
                HAlign::Left => "Left ⏷",
                HAlign::Center => "Center ⏷",
                HAlign::Right => "Right ⏷",
            };
            ui.menu_button(shown, |ui| {
                for (a, name) in [(HAlign::Left, "Left"), (HAlign::Center, "Center"), (HAlign::Right, "Right")] {
                    if ui.selectable_label(h == a, name).clicked() {
                        self.set_align(Some(a), None);
                    }
                }
                ui.separator();
                for (a, name) in [(VAlign::Top, "Top"), (VAlign::Middle, "Middle"), (VAlign::Bottom, "Bottom")] {
                    if ui.selectable_label(v == a, name).on_hover_text("In a box taller than its text (drag its bottom edge)").clicked() {
                        self.set_align(None, Some(a));
                    }
                }
            })
            .response
            .on_hover_text("Text alignment in notes and callouts: left, center or right; top, middle or bottom");
        });
    }

    /// The swatch after the six colors: more named colors, recent custom ones, and a picker.
    fn more_colors_button(&mut self, ui: &mut Ui, cur: Rgb) {
        let named = COLORS.iter().any(|c| c.0 == cur);
        let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
        let rect = rect.round_to_pixels(ui.pixels_per_point());
        if !named {
            swatch_ring(ui, rect);
            ui.painter().rect_filled(rect.shrink(2.0), 3.0, Color32::from_rgb(cur[0], cur[1], cur[2]));
        } else {
            // A little wheel of colors: there are more here.
            let c = rect.center();
            for (k, (rgb, _)) in annot::MORE_COLORS.iter().take(8).enumerate() {
                let a = k as f32 / 8.0 * std::f32::consts::TAU;
                ui.painter().circle_filled(c + vec2(a.cos(), a.sin()) * 5.0, 2.2, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
            }
        }
        let tip = if named { "More colors".to_string() } else { format!("{} · more colors", annot::color_name(cur).unwrap_or("Custom color")) };
        let resp = resp.on_hover_text(tip);
        egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.label("Color");
            if let Some(c) = self.color_grid(ui, Some(cur)) {
                self.set_rgb(c);
            }
        });
    }

    /// The extra named colors, the recent custom ones, and a custom picker;
    /// the color clicked or picked, if any.
    fn color_grid(&mut self, ui: &mut Ui, cur: Option<Rgb>) -> Option<Rgb> {
        let mut out = None;
        let edge = ui.visuals().widgets.inactive.fg_stroke.color.gamma_multiply(0.5);
        let mut swatch = |ui: &mut Ui, c: Rgb, name: &str| {
            let (r, sw) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
            let r = r.round_to_pixels(ui.pixels_per_point());
            if cur == Some(c) {
                swatch_ring(ui, r);
            }
            ui.painter().rect_filled(r.shrink(2.0), 3.0, Color32::from_rgb(c[0], c[1], c[2]));
            if cur != Some(c) {
                ui.painter().rect_stroke(r.shrink(2.0), 3.0, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
            }
            if sw.on_hover_text(name).clicked() {
                out = Some(c);
            }
        };
        for row in annot::MORE_COLORS.chunks(6) {
            ui.horizontal(|ui| {
                for (c, name) in row {
                    swatch(ui, *c, name);
                }
            });
        }
        let recent = self.prefs.recent_colors.clone();
        if !recent.is_empty() {
            ui.weak("Recent");
            ui.horizontal(|ui| {
                for c in recent {
                    swatch(ui, c, &format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]));
                }
            });
        }
        ui.collapsing("Custom…", |ui| {
            egui::color_picker::color_picker_color32(ui, &mut self.custom_color, egui::color_picker::Alpha::Opaque);
            if ui.button("Use this color").clicked() {
                let c = [self.custom_color.r(), self.custom_color.g(), self.custom_color.b()];
                self.prefs.recent_colors.retain(|x| *x != c);
                self.prefs.recent_colors.insert(0, c);
                self.prefs.recent_colors.truncate(6);
                self.prefs_dirty = true;
                out = Some(c);
            }
        });
        out
    }

    /// Fill swatch: opens a picker for the fill color (or none) and its opacity.
    fn fill_button(&mut self, ui: &mut Ui) {
        let shown = self.shown_fill();
        let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 18.0), Sense::click());
        let r = rect.shrink2(vec2(4.0, 2.0));
        let edge = ui.visuals().widgets.inactive.fg_stroke.color;
        paint_swatch(ui.painter(), r, shown);
        ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        let resp = resp.on_hover_text(match shown {
            Some(f) => format!("Fill: {} at {}% — for shapes and text boxes", fill_name(f.color), (f.alpha as f32 / 2.55).round()),
            None => "Fill: none — for shapes and text boxes".into(),
        });
        egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.label("Fill");
            ui.horizontal(|ui| {
                let (r, none) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                let r = r.round_to_pixels(ui.pixels_per_point());
                if shown.is_none() {
                    swatch_ring(ui, r);
                }
                paint_swatch(ui.painter(), r.shrink(2.0), None);
                if none.on_hover_text("None").clicked() {
                    self.set_fill(None);
                }
                for i in 0..=COLORS.len() {
                    let c = fill_color(i);
                    let (r, sw) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                    let r = r.round_to_pixels(ui.pixels_per_point());
                    let chosen = shown.is_some_and(|f| f.color == c);
                    if chosen {
                        swatch_ring(ui, r);
                    }
                    paint_swatch(ui.painter(), r.shrink(2.0), Some(Fill { color: c, alpha: 255 }));
                    if !chosen {
                        ui.painter().rect_stroke(r.shrink(2.0), 3.0, Stroke::new(1.0, edge.gamma_multiply(0.5)), egui::StrokeKind::Inside);
                    }
                    if sw.on_hover_text(fill_name(c)).clicked() {
                        self.set_fill(Some(i));
                    }
                }
            });
            ui.collapsing("More colors", |ui| {
                if let Some(c) = self.color_grid(ui, shown.map(|f| f.color)) {
                    self.set_fill_rgb(Some(c));
                }
            });
            // While dragging, the slider shows the value it will set on release (one undo step per drag).
            let mut pct = self.fill_pending.unwrap_or_else(|| (shown.map_or(self.fill_alpha, |f| f.alpha) as f32 / 2.55).round());
            let slider = ui.add_enabled(shown.is_some(), egui::Slider::new(&mut pct, 0.0..=100.0).suffix("%").text("Opacity"));
            if slider.changed() {
                self.fill_pending = Some(pct);
            }
            if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                if let Some(p) = self.fill_pending.take() {
                    self.set_fill_alpha((p * 2.55).round() as u8);
                }
            }
            ui.separator();
            self.hatch_picker(ui);
        });
    }

    /// Hatch list in the fill picker: none, then each library hatch with a sample.
    fn hatch_picker(&mut self, ui: &mut Ui) {
        let shown = self.shown_hatch();
        ui.horizontal(|ui| {
            ui.label("Hatch");
            if let Some(h) = &shown {
                // Shows the value being dragged; applied on release, as one undo step.
                let mut s = self.hatch_scale_pending.unwrap_or(h.scale);
                let r = ui.add(egui::DragValue::new(&mut s).range(0.1..=20.0).speed(0.02).prefix("Scale ").suffix("×"));
                if r.changed() {
                    self.hatch_scale_pending = Some(s);
                }
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    if let Some(s) = self.hatch_scale_pending.take() {
                        self.set_hatch(Some(HatchFill { pattern: h.pattern.clone(), scale: s }));
                    }
                }
            }
        });
        let dense = self.selected.iter().filter_map(|&id| self.find(id)).any(|a| {
            a.hatchable() && a.style.hatch.as_ref().is_some_and(|h| patterns::too_dense(a.bounds(), &h.pattern, h.scale))
        });
        if dense {
            ui.colored_label(ui.visuals().warn_fg_color, "Too fine for a shape this big: raise the scale");
        }
        let mut pick: Option<Option<Arc<Hatch>>> = None;
        egui::ScrollArea::vertical().id_salt("hatches").max_height(260.0).show(ui, |ui| {
            if ui.selectable_label(shown.is_none(), "None").clicked() {
                pick = Some(None);
            }
            let mut last_set: Option<&str> = None;
            for (set, h) in &self.patterns.hatches {
                if last_set != Some(set.as_str()) && !set.is_empty() {
                    ui.weak(set);
                }
                last_set = Some(set.as_str());
                let on = shown.as_ref().is_some_and(|s| *s.pattern == **h);
                let row = ui.horizontal(|ui| {
                    let (r, sample) = ui.allocate_exact_size(vec2(28.0, 18.0), Sense::click());
                    paint_hatch_sample(ui.painter(), r, h, &self.textures);
                    sample_hover(ui, &sample);
                    ui.selectable_label(on, h.name.trim()).clicked() || sample.clicked()
                });
                if row.inner {
                    pick = Some(Some(h.clone()));
                }
            }
        });
        if ui.button("Import hatches (.bhx)…").on_hover_text("Add Bluebeam hatch files to your own library. The team folder's Patterns are listed too (Help (F1) ▸ Settings).").clicked() {
            self.ask = Some(Pick::Patterns);
        }
        if let Some(p) = pick {
            let scale = shown.map_or(1.0, |s| s.scale);
            self.set_hatch(p.map(|pattern| HatchFill { pattern, scale }));
        }
    }

    /// Line type button beside the width: a sample of the current one; opens the list.
    fn line_type_button(&mut self, ui: &mut Ui) {
        let shown = self.shown_line_type();
        let ink = ui.visuals().strong_text_color();
        let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 18.0), Sense::click());
        paint_line_sample(ui.painter(), rect.shrink2(vec2(3.0, 0.0)), shown.as_deref(), ink, &self.textures);
        if resp.hovered() {
            ui.painter().rect_stroke(rect, 3.0, Stroke::new(1.0, ui.visuals().widgets.hovered.bg_stroke.color), egui::StrokeKind::Inside);
        }
        let resp = resp.on_hover_text(format!("Line type: {}", shown.as_ref().map_or("solid", |l| l.name.as_str())));
        egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            let mut pick: Option<Option<Arc<LineType>>> = None;
            egui::ScrollArea::vertical().id_salt("linetypes").max_height(360.0).show(ui, |ui| {
                let row = |ui: &mut Ui, lt: Option<&LineType>, name: &str, on: bool| {
                    ui.horizontal(|ui| {
                        let (r, sample) = ui.allocate_exact_size(vec2(90.0, 18.0), Sense::click());
                        paint_line_sample(ui.painter(), r, lt, ink, &self.textures);
                        sample_hover(ui, &sample);
                        ui.selectable_label(on, name).clicked() || sample.clicked()
                    })
                    .inner
                };
                if row(ui, None, "Solid", shown.is_none()) {
                    pick = Some(None);
                }
                let mut last_set: Option<&str> = None;
                for (set, lt) in &self.patterns.line_types {
                    if last_set != Some(set.as_str()) && !set.is_empty() {
                        ui.weak(set);
                    }
                    last_set = Some(set.as_str());
                    if row(ui, Some(lt), &lt.name, shown.as_ref().is_some_and(|s| **s == **lt)) {
                        pick = Some(Some(lt.clone()));
                    }
                }
            });
            if ui.button("Import line types (.blx)…").on_hover_text("Add Bluebeam line type files to your own library. The team folder's Patterns are listed too (Help (F1) ▸ Settings).").clicked() {
                self.ask = Some(Pick::Patterns);
                ui.close();
            }
            if let Some(p) = pick {
                self.set_line_type(p);
                ui.close();
            }
        });
    }

    fn status_bar(&mut self, ui: &mut Ui, now: f64) {
        if self.status_until.is_nan() {
            self.status_until = now + 5.0;
        }
        ui.horizontal(|ui| {
            // The help button holds the right edge; the path truncates before it.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("?").on_hover_text(format!("Help and settings{}", self.keyed("F1"))).clicked() {
                    self.show_help = !self.show_help;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if !self.pages.is_empty() {
                        ui.label(format!("Page {} / {}", self.current_page() + 1, self.pages.len()));
                        ui.separator();
                        ui.add_enabled_ui(!self.overview, |ui| {
                            ui.menu_button(format!("{:.0}% ⏷", self.zoom * 100.0), |ui| {
                                if ui.button(format!("Fit width{}", self.keyed("W"))).clicked() {
                                    self.fit_width();
                                    ui.close();
                                }
                                if ui.button(format!("Fit page{}", self.keyed("F"))).clicked() {
                                    self.fit_page();
                                    ui.close();
                                }
                                if ui.button("Actual size").clicked() {
                                    self.set_zoom(1.0, self.canvas.center());
                                    ui.close();
                                }
                                if ui.add_enabled(!self.selected.is_empty(), egui::Button::new(format!("Zoom to selection{}", self.keyed("Z")))).clicked() {
                                    self.zoom_to_selection();
                                    ui.close();
                                }
                                ui.separator();
                                for pct in [50, 100, 200, 400] {
                                    if ui.button(format!("{pct}%")).clicked() {
                                        self.set_zoom(pct as f32 / 100.0, self.canvas.center());
                                        ui.close();
                                    }
                                }
                            })
                            .response
                            .on_hover_text("Zoom: fit width, fit page, actual size or a preset");
                        });
                        ui.separator();
                        let page = self.current_page();
                        let scale = self.scales.iter().find(|s| s.page == page && s.region.is_none()).map_or("No scale".to_string(), |s| s.label.clone());
                        if ui.link(scale).on_hover_text(format!("Drawing scale for measuring{}", self.keyed("U"))).clicked() {
                            self.scale_win.open = true;
                        }
                        ui.separator();
                        ui.label(match self.annots.len() { 1 => "1 markup".to_string(), n => format!("{n} markups") });
                        ui.separator();
                        if self.selected.len() > 1 {
                            ui.label(format!("{} selected", self.selected.len()));
                            ui.separator();
                        }
                        if let Some(c) = self.count_status() {
                            ui.label(c).on_hover_text("A count: each mark the tool places, numbered as placed · Renumber puts them in reading order");
                            ui.separator();
                        }
                    }
                    if self.read_only && self.path.is_some() {
                        ui.colored_label(Color32::from_rgb(230, 80, 60), format!("NOT AUTOSAVING: {}", self.read_only_why));
                        ui.separator();
                    }
                    if now < self.status_until {
                        ui.label(&self.status);
                    } else if let Some(hint) = self.hint() {
                        // What the tool in hand does, and its modifiers: the help, where it's needed.
                        ui.add(egui::Label::new(egui::RichText::new(hint).weak()).truncate());
                    } else if let Some(p) = &self.path {
                        let shown = p.display().to_string();
                        ui.add(egui::Label::new(egui::RichText::new(&shown).weak()).truncate()).on_hover_text(shown);
                    }
                });
            });
        });
    }

    /// A line on how to use the tool in hand (none for selecting, with nothing selected:
    /// the file's path shows instead).
    fn hint(&self) -> Option<&'static str> {
        if self.pages.is_empty() || self.overview {
            return None;
        }
        if self.matching.is_some() {
            return Some("Match format: click markups, or drag a box round them, to give them the look · Esc ends");
        }
        if self.building.is_some() {
            return Some("Click the next point · double-click or Enter finishes · Backspace takes back a point · Esc cancels");
        }
        match &self.placing {
            Some(Place::Tool(t)) if t.count.is_some() => return Some("Counting: click to place the next mark · Esc ends"),
            Some(_) => return Some("Click on the sheet to place it · Esc cancels"),
            None => {}
        }
        Some(match self.tool {
            Tool::Select if self.selected.is_empty() && self.form.iter().any(|f| !f.read_only) => "Click a form field to fill it in · Tab goes on to the next",
            Tool::Select if self.selected.is_empty() => return None,
            Tool::Select => "Drag to move · handles resize · Ctrl+R rotates · Q matches format · right-click for more",
            Tool::Callout => "Callout: press on what it points at and drag to where the note goes · a click makes a quick note",
            Tool::Text => "Text box: click and type, or drag for its width · Esc or Ctrl+Enter finishes",
            Tool::Cloud | Tool::Rect => "Drag to draw · Shift: a square",
            Tool::Ellipse => "Drag to draw · Shift: a circle",
            Tool::Highlight => "Drag across text to highlight its lines · Alt+drag: a plain box",
            Tool::Arrow | Tool::Line => "Drag to draw · Shift keeps it straight or at 45°",
            Tool::Pen => "Drag to draw freehand",
            Tool::Polyline => "Click the corners · double-click or Enter finishes · click the first point to close it",
            Tool::Polygon => "Click the corners · click the first point or double-click to close it",
            Tool::Dimension => "Dimension: drag or click its two ends, then type its value · Shift keeps it straight",
            Tool::Breakline => "Break line: drag across the drawing (or click its two ends), then click on the side to hide",
            Tool::Length => "Click the points · double-click or Enter finishes · drag: one segment",
            Tool::Area => "Click the corners · close on the first or double-click · drag: a rectangle",
            Tool::Erase => "Erase: drag a box, or click out an outline · erases the sheet and its flattened markups",
            Tool::Snapshot => "Snapshot: drag a box, or click out an outline · copies it to the clipboard",
            Tool::Cut => "Cut content: drag a box, or click out an outline · copies it to the clipboard and erases it here; Ctrl+V pastes it",
            Tool::Calibrate => "Calibrate: draw a line along a dimension you know",
            Tool::ScaleRegion => "Drag a box round the detail that has its own scale",
        })
    }

    /// Page-number entry after `G`: digits, Backspace, Enter to jump, Esc to cancel.
    /// Reads key events directly (no text box), so the `G` itself is never typed in.
    fn goto_keys(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        let Some(s) = self.goto.as_mut() else { return };
        let mut jump = None;
        let mut close = false;
        for e in events {
            match e {
                egui::Event::Text(t) => s.extend(t.chars().filter(|c| c.is_ascii_digit())),
                egui::Event::Key { key, pressed: true, .. } => match key {
                    Key::Backspace => {
                        s.pop();
                    }
                    Key::Enter => {
                        jump = s.parse::<usize>().ok();
                        close = true;
                    }
                    Key::Escape => close = true,
                    _ => {}
                },
                _ => {}
            }
        }
        if s.len() > 5 {
            s.truncate(5);
        }
        if let Some(n) = jump {
            self.goto_page(n.clamp(1, self.pages.len().max(1)) - 1);
        }
        if close {
            self.goto = None;
        }
    }

    fn goto_overlay(&self, ctx: &egui::Context) {
        let Some(s) = &self.goto else { return };
        egui::Area::new(egui::Id::unique("greenline-goto"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 70.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Go to page").strong());
                        let shown = if s.is_empty() { "_".to_string() } else { format!("{s}_") };
                        ui.label(egui::RichText::new(shown).monospace().size(18.0));
                        ui.weak(format!("of {}   ·   Enter / Esc", self.pages.len()));
                    });
                });
            });
    }

    // -----------------------------------------------------------------------
    // Pages: moved, deleted, inserted (the PDF itself is never changed)

    /// The shown document's arrangement, the PDF's own order if it has none.
    fn layout_now(&self) -> Layout {
        self.layout.clone().unwrap_or_else(|| Layout::identity(self.pages.len()))
    }

    fn anchor(&self, page: usize, after: bool) -> Option<Anchor> {
        let page = self.layout.as_ref().map_or_else(|| (page < self.pages.len()).then_some(crate::pages::PageRef { id: page as u64, src: Src::Source { page }, rotate: 0 }), |l| l.pages.get(page).cloned())?;
        Some(Anchor { page, after })
    }

    /// Where pages inserted at `a` go now (the end if its page has gone).
    fn anchor_index(&self, a: &Anchor) -> usize {
        let l = self.layout_now();
        l.pages.iter().position(|p| p.id == a.page.id && p.src == a.page.src).map_or(l.pages.len(), |i| i + a.after as usize)
    }

    /// The pages a menu or drag on page `i` is for: the overview's picked pages if it's one of them.
    fn pages_for(&self, i: usize) -> Vec<usize> {
        if self.page_sel.contains(&i) { self.page_sel.iter().copied().collect() } else { vec![i] }
    }

    fn can_arrange(&mut self) -> bool {
        if self.path.is_none() || self.pages.is_empty() {
            return false;
        }
        if self.read_only {
            self.toast(format!("Can't change pages while not autosaving ({})", self.read_only_why));
            return false;
        }
        true
    }

    /// Rearranges the shown document's pages as `new` (page sizes `sizes`): its
    /// markups and scales go with their pages (those on deleted pages go too),
    /// in one undo step.
    fn arrange(&mut self, new: Layout, sizes: Vec<Vec2>, done: String) {
        self.arrange_with(new, sizes, done, |_| {});
    }

    /// `arrange`, with `adjust` making changes of its own to the markups and
    /// scales (counted in the old order) within the same undo step.
    fn arrange_with(&mut self, new: Layout, sizes: Vec<Vec2>, done: String, adjust: impl FnOnce(&mut Self)) {
        self.arrange_then(new, sizes, done, adjust, |_| {});
    }

    /// `arrange_with`, and then `add` adding markups and scales counted in the
    /// new order (on pages that are new), within the same undo step.
    fn arrange_then(&mut self, new: Layout, sizes: Vec<Vec2>, done: String, adjust: impl FnOnce(&mut Self), add: impl FnOnce(&mut Self)) {
        self.commit_edit();
        if matches!(self.drag, Drag::Move { .. } | Drag::Handle { .. }) {
            self.end_drag();
        }
        if !matches!(self.drag, Drag::None) {
            self.drag = Drag::Ignore;
        }
        let old = self.layout_now();
        let map = crate::pages::remap(&old.pages, &new.pages);
        let before = (self.annots.clone(), self.scales.clone(), old, self.pages.clone());
        adjust(self);
        let len = new.pages.len();
        let to = |p: usize| moved_to(&map, len, p);
        self.annots.retain_mut(|a| to(a.page).map(|n| a.page = n).is_some());
        self.scales.retain_mut(|x| to(x.page).map(|n| x.page = n).is_some());
        add(self);
        let ids: HashSet<u64> = self.annots.iter().map(|a| a.id).collect();
        self.selected.retain(|id| ids.contains(id));
        self.changed();
        let epoch = self.picture_epoch;
        let taken = self.set_layout(new, sizes);
        let done = if epoch != self.picture_epoch { format!("{done} (the image still being added was let go: drop it again)") } else { done };
        let (annots, scales, layout, sizes) = before;
        self.undo.push((annots, scales, Some(PageStep { layout, sizes, proposals: taken }), None));
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.toast(format!("{done} · Ctrl+Z to undo"));
    }

    /// Shows the shown document's pages arranged as `new` (page sizes `sizes`):
    /// what's rendered or found follows its page, the view stays on the page it
    /// showed, and the worker arranges its copy anew (as a new generation, so
    /// renders still on their way for the old order are dropped). The markups
    /// and scales must count in `new` already. Saves, and carries proposals
    /// made for the old order over; those on deleted pages are taken out and
    /// returned (for undo to put back).
    fn set_layout(&mut self, new: Layout, sizes: Vec<Vec2>) -> Vec<proposals::Proposal> {
        let old = self.layout_now();
        let map = crate::pages::remap(&old.pages, &new.pages);
        let to = |p: usize| map.get(p).copied().flatten();
        // Pages turned: what was rendered or read of them doesn't follow them.
        let turned: HashSet<usize> = (0..old.pages.len()).filter_map(|p| to(p).filter(|&n| new.pages.get(n).is_some_and(|q| q.rotate != old.pages[p].rotate))).collect();
        let kept = |p: usize| to(p).filter(|n| !turned.contains(n));
        // How far each old page turns, and its size before: proposals on it turn with it.
        let turns: Vec<Option<(i32, Vec2)>> = (0..old.pages.len())
            .map(|p| {
                let n = to(p)?;
                let d = new.pages.get(n)?.rotate as i32 - old.pages[p].rotate as i32;
                (d.rem_euclid(360) != 0).then(|| (d, self.pages.get(p).copied().unwrap_or_default()))
            })
            .collect();
        let keep_view = (!self.pages.is_empty()).then(|| {
            let c = self.current_page();
            (c, self.offset.y - self.page_y[c])
        });
        // So do the document's other tabs.
        let (from_gen, old_y) = (self.generation, self.page_y.clone());
        let keep_tabs: Vec<(usize, usize, f32)> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(k, t)| t.view_of.as_ref().filter(|v| v.0 == from_gen).map(|v| (k, &v.1)))
            .filter(|_| !old_y.is_empty())
            .map(|(k, v)| {
                let c = page_in_middle(&old_y, v.offset, v.canvas, v.zoom);
                (k, c, v.offset.y - old_y[c])
            })
            .collect();
        // Split screen's other view of this document stays on its page too.
        let keep_other = if self.other.as_ref().is_some_and(|o| o.doc.is_none()) && !self.pages.is_empty() {
            self.with_other(|app| {
                let c = app.current_page();
                (c, app.offset.y - app.page_y[c])
            })
        } else {
            None
        };
        follow(&mut self.base, |k| kept(*k));
        follow(&mut self.patch, |k| kept(k.0).map(|p| (p, k.1, k.2)));
        follow(&mut self.thumbs, |k| kept(*k));
        follow(&mut self.scale_win.found, |k| kept(*k));
        // Where it's written moves with its page.
        follow(&mut self.scale_win.found_at, |k| kept(*k));
        self.scale_win.asked = self.scale_win.found.keys().copied().collect();
        self.failed = self.failed.iter().filter_map(|&p| to(p)).collect();
        self.page_sel = self.page_sel.iter().filter_map(|&p| to(p)).collect();
        self.overview_cursor = to(self.overview_cursor).unwrap_or(self.overview_cursor).min(sizes.len().saturating_sub(1));
        self.req_base.clear();
        self.req_patch.clear();
        self.req_thumb.clear();
        if let Some(o) = self.other.as_mut().filter(|o| o.doc.is_none()) {
            follow(&mut o.view.base, |k| kept(*k));
            follow(&mut o.view.patch, |k| kept(k.0).map(|p| (p, k.1, k.2)));
            o.view.req_base.clear();
            o.view.req_patch.clear();
        }
        self.page_drag = None;
        // An image on its way to a sheet would land by its old page number: let it go.
        if self.pictures_in_flight > 0 {
            self.picture_epoch += 1;
        }
        self.building = None;
        self.scale_win.target = None;
        self.scale_win.calib = None;
        self.sidebar_synced = None;

        self.last_generation += 1;
        let from = std::mem::replace(&mut self.generation, self.last_generation);
        // Replies being written follow the document into its new generation.
        let drafts: Vec<((u64, u64), String)> = self.reply_drafts.iter().filter(|(k, _)| k.0 == from).map(|(k, v)| (*k, v.clone())).collect();
        for ((_, id), text) in drafts {
            self.reply_drafts.remove(&(from, id));
            self.reply_drafts.insert((self.generation, id), text);
        }
        self.layout = (!new.is_identity()).then_some(new);
        if let (Some(w), Some(path)) = (&self.worker, &self.path) {
            w.send(Req::Relayout { from, generation: self.generation, path: path.clone(), layout: self.layout.clone(), fields: self.fields.clone() });
        }
        (self.page_y, self.doc_w, self.doc_h) = layout(&sizes);
        self.pages = sizes;
        if let Some((c, dy)) = keep_view {
            if let Some(n) = to(c) {
                self.offset.y = self.page_y[n] + dy;
            }
        }
        if let (Some((c, dy)), Some(o)) = (keep_other, self.other.as_mut()) {
            if let Some(n) = to(c) {
                o.view.offset.y = self.page_y[n] + dy;
            }
        }
        for t in self.tabs.iter_mut().filter_map(|t| t.view_of.as_mut()).filter(|v| v.0 == from) {
            t.0 = self.generation;
            follow(&mut t.1.base, |k| kept(*k));
            follow(&mut t.1.patch, |k| kept(k.0).map(|p| (p, k.1, k.2)));
            t.1.req_base.clear();
            t.1.req_patch.clear();
        }
        for (k, c, dy) in keep_tabs {
            if let (Some(n), Some(v)) = (to(c), self.tabs[k].view_of.as_mut()) {
                v.1.offset.y = self.page_y[n] + dy;
            }
        }
        // Found again on the new pages (the old search's answers are dropped with its generation).
        if self.find.open {
            self.start_search();
        } else {
            self.find.hits.clear();
            self.find.cur = None;
        }
        self.dirty = true;
        self.save_sidecar();
        self.carry_proposals(crate::pages::fingerprint(Some(&old)), &map, &turns)
    }

    /// Proposals made for the arrangement `old` follow their pages to the
    /// current one, once it's saved (agents read the arrangement from the
    /// markups file, and mark what they propose with it).
    /// Those on pages deleted are taken out and returned, as partial batches
    /// (with their old page numbers).
    fn carry_proposals(&mut self, old: u64, map: &[Option<usize>], turns: &[Option<(i32, Vec2)>]) -> Vec<proposals::Proposal> {
        let new = crate::pages::fingerprint(self.layout.as_ref());
        let (Some(path), Some(file)) = (self.path.clone(), self.props_path.clone()) else { return Vec::new() };
        if old == new || self.dirty || !file.exists() {
            return Vec::new();
        }
        let len = self.pages.len();
        let to = |p: usize| moved_to(map, len, p);
        let carried = proposals::update_file(&file, &path, |p| {
            let mut taken = Vec::new();
            for b in p.batches.iter_mut().filter(|b| b.layout == old) {
                let (annots, gone_annots): (Vec<Annot>, Vec<Annot>) = std::mem::take(&mut b.annots).into_iter().partition(|a| to(a.page).is_some());
                let (scales, gone_scales): (Vec<Scale>, Vec<Scale>) = std::mem::take(&mut b.scales).into_iter().partition(|x| to(x.page).is_some());
                let turn = |p: usize| turns.get(p).copied().flatten();
                b.annots = annots
                    .into_iter()
                    .map(|mut a| {
                        if let Some((d, size)) = turn(a.page) {
                            a.turn(d, size);
                        }
                        Annot { page: to(a.page).unwrap(), ..a }
                    })
                    .collect();
                b.scales = scales
                    .into_iter()
                    .map(|mut x| {
                        if let (Some((d, size)), Some(r)) = (turn(x.page), x.region.as_mut()) {
                            *r = Rect::from_two_pos(annot::turn_point(r.min, d, size), annot::turn_point(r.max, d, size));
                        }
                        Scale { page: to(x.page).unwrap(), ..x }
                    })
                    .collect();
                if !gone_annots.is_empty() || !gone_scales.is_empty() {
                    taken.push(proposals::Proposal { annots: gone_annots, scales: gone_scales, ..b.clone() });
                }
                b.layout = new;
            }
            p.batches.retain(|b| !b.annots.is_empty() || !b.scales.is_empty());
            Ok(taken)
        });
        let taken = carried.unwrap_or_else(|e| {
            self.toast(format!("Couldn't carry the proposals over to the new page order: {e}"));
            Vec::new()
        });
        self.reload_proposals();
        taken
    }

    /// Puts proposed markups and scales a page change took out back into their
    /// batches (undoing it brought their pages back), counting in the arrangement now.
    fn put_back_proposals(&mut self, back: Vec<proposals::Proposal>) {
        let (Some(path), Some(file)) = (self.path.clone(), self.props_path.clone()) else { return };
        if back.is_empty() {
            return;
        }
        let now = crate::pages::fingerprint(self.layout.as_ref());
        let put = proposals::update_file(&file, &path, |p| {
            for mut d in back {
                d.layout = now;
                match p.batches.iter_mut().find(|b| b.id == d.id) {
                    Some(b) if b.layout == now => {
                        b.annots.extend(d.annots);
                        b.scales.extend(d.scales);
                    }
                    // Since made for another order: these can't join it.
                    Some(_) => {}
                    // Emptied by the change (or since rejected or withdrawn whole): back as it was.
                    None => p.batches.push(d),
                }
            }
            Ok(())
        });
        if let Err(e) = put {
            self.toast(format!("Couldn't put the proposals back: {e}"));
        }
        self.reload_proposals();
    }

    /// The PDF couldn't be read to arrange its pages anew (moved, or its share
    /// gone): its pages can't show, and markups stop saving (they're saved
    /// up to the change) until it's opened again, so nothing is lost unseen.
    fn relayout_failed(&mut self, generation: u64, error: String) {
        let why = format!("the PDF couldn't be read to rearrange its pages ({error}); close and reopen it");
        if generation == self.generation {
            self.read_only = true;
            self.read_only_why = why.clone();
            self.status = format!("Not autosaving: {why}");
            self.status_until = f64::INFINITY;
        } else if let Some(p) = self.tabs.iter_mut().filter_map(|t| t.parked.as_mut()).find(|p| p.generation == generation) {
            p.read_only = true;
            p.read_only_why = why;
        }
    }

    /// The worker's arrangement arrived: its page sizes are the truth.
    fn relaid(&mut self, pages: Vec<Vec2>) {
        if pages != self.pages {
            (self.page_y, self.doc_w, self.doc_h) = layout(&pages);
            self.pages = pages;
            self.base.clear();
            self.patch.clear();
            self.thumbs.clear();
        }
    }

    /// Moves `pages` to before page `before` (the page count for the end).
    fn move_pages(&mut self, pages: &[usize], before: usize) {
        if !self.can_arrange() {
            return;
        }
        let old = self.layout_now();
        let new = crate::pages::move_pages(&old, pages, before);
        if new == old {
            return;
        }
        let sizes = crate::pages::moved(&self.pages, pages, before);
        let what = if pages.len() == 1 { format!("Moved page {}", pages[0] + 1) } else { format!("Moved {} pages", pages.len()) };
        self.arrange(new, sizes, what);
    }

    /// Turns `pages` clockwise by `degrees` (90, 180 or -90): their markups and
    /// scale regions turn with them, notes staying upright. One undo step.
    fn rotate_pages(&mut self, pages: &[usize], degrees: i32) {
        if !self.can_arrange() {
            return;
        }
        let pages: Vec<usize> = pages.iter().copied().filter(|&p| p < self.pages.len()).collect();
        if pages.is_empty() {
            return;
        }
        let new = crate::pages::rotate_pages(&self.layout_now(), &pages, degrees);
        let quarter = degrees.rem_euclid(180) == 90;
        let old_sizes = self.pages.clone();
        let sizes: Vec<Vec2> = old_sizes.iter().enumerate().map(|(i, s)| if quarter && pages.contains(&i) { vec2(s.y, s.x) } else { *s }).collect();
        let what = match degrees.rem_euclid(360) {
            90 => "clockwise",
            180 => "180°",
            _ => "counterclockwise",
        };
        let done = if pages.len() == 1 { format!("Turned page {} {what}", pages[0] + 1) } else { format!("Turned {} pages {what}", pages.len()) };
        self.arrange_with(new, sizes, done, |app| {
            for a in app.annots.iter_mut().filter(|a| pages.contains(&a.page)) {
                // Turned with its page: no change to the markup (if it had none since saved).
                let current = crate::annot::Info::current(a);
                a.turn(degrees, old_sizes[a.page]);
                if current {
                    crate::annot::Info::stamp(a, "", 0, true);
                }
            }
            for x in app.scales.iter_mut().filter(|x| pages.contains(&x.page)) {
                if let Some(r) = &mut x.region {
                    let size = old_sizes[x.page];
                    *r = Rect::from_two_pos(annot::turn_point(r.min, degrees, size), annot::turn_point(r.max, degrees, size));
                }
            }
        });
    }

    fn delete_pages(&mut self, pages: &[usize]) {
        if !self.can_arrange() {
            return;
        }
        if pages.len() >= self.pages.len() {
            self.toast("A document keeps at least one page".into());
            return;
        }
        let marks = self.annots.iter().filter(|a| pages.contains(&a.page)).count();
        let new = crate::pages::delete_pages(&self.layout_now(), pages);
        let sizes = crate::pages::without(&self.pages, pages);
        let what = if pages.len() == 1 { format!("Deleted page {}", pages[0] + 1) } else { format!("Deleted {} pages", pages.len()) };
        let with = match marks {
            0 => String::new(),
            1 => " and its markup".into(),
            m => format!(" and their {m} markups"),
        };
        self.page_sel.clear();
        self.arrange(new, sizes, format!("{what}{with}"));
    }

    /// A blank page the size of page `i`, before or after it.
    fn insert_blank(&mut self, i: usize, after: bool) {
        if !self.can_arrange() || i >= self.pages.len() {
            return;
        }
        let s = self.pages[i];
        let at = i + after as usize;
        let new = crate::pages::insert_pages(&self.layout_now(), at, vec![Src::Blank { width: s.x, height: s.y }]);
        let mut sizes = self.pages.clone();
        sizes.insert(at, s);
        self.page_sel.clear();
        self.arrange(new, sizes, format!("Inserted a blank page {}", at + 1));
    }

    /// Copies of `pages`, in their order, after the last of them: the same
    /// sheet turned the same way, with copies of its markups (groups kept
    /// apart from the originals') and scales. One undo step.
    fn duplicate_pages(&mut self, pages: &[usize]) {
        if !self.can_arrange() {
            return;
        }
        // The note being typed and the markup being dragged are settled first,
        // so their copies are what the originals end up as.
        self.commit_edit();
        if matches!(self.drag, Drag::Move { .. } | Drag::Handle { .. }) {
            self.end_drag();
        }
        let mut pages: Vec<usize> = pages.iter().copied().filter(|&p| p < self.pages.len()).collect();
        pages.sort_unstable();
        pages.dedup();
        let Some(&last) = pages.last() else { return };
        let old = self.layout_now();
        let at = last + 1;
        let mut new = crate::pages::insert_pages(&old, at, pages.iter().map(|&p| old.pages[p].src.clone()).collect());
        for (k, &p) in pages.iter().enumerate() {
            new.pages[at + k].rotate = old.pages[p].rotate;
        }
        let mut sizes = self.pages.clone();
        sizes.splice(at..at, pages.iter().map(|&p| self.pages[p]));
        // Pages before `at` keep their places, so the copy of page p is at `at` + its rank.
        let copy_of = |p: usize| pages.iter().position(|&q| q == p).map(|k| at + k);
        let annots: Vec<Annot> = self.annots.iter().filter(|a| copy_of(a.page).is_some()).cloned().collect();
        let scales: Vec<Scale> = self.scales.iter().filter_map(|x| copy_of(x.page).map(|page| Scale { page, ..x.clone() })).collect();
        let marks = annots.len();
        let what = if pages.len() == 1 { format!("Duplicated page {} as page {}", pages[0] + 1, at + 1) } else { format!("Duplicated {} pages as pages {}–{}", pages.len(), at + 1, at + pages.len()) };
        let with = match marks {
            0 => String::new(),
            1 => " with its markup".into(),
            m => format!(" with {m} markups"),
        };
        self.page_sel.clear();
        self.arrange_then(new, sizes, format!("{what}{with}"), |_| {}, |app| {
            let mut groups = HashMap::new();
            let mut next_group = app.next_group();
            for a in annots {
                let page = copy_of(a.page).unwrap_or(a.page);
                let id = app.next_id;
                app.next_id += 1;
                let group = a.group.map(|g| {
                    *groups.entry((g, a.page)).or_insert_with(|| {
                        next_group += 1;
                        next_group - 1
                    })
                });
                app.annots.push(Annot { id, page, group, info: a.info.copied(), ..a });
            }
            app.scales.extend(scales);
        });
    }

    /// Asks for a PDF to insert pages from, before or after page `i`.
    fn ask_insert(&mut self, i: usize, after: bool) {
        if !self.can_arrange() {
            return;
        }
        if self.inserting.is_some() {
            self.toast("Still reading the last PDF picked: a moment".into());
            return;
        }
        if let Some(a) = self.anchor(i, after) {
            self.ask = Some(Pick::InsertPages(a));
        }
    }

    /// The PDF to insert pages from was read: which of its pages?
    fn probed(&mut self, file: PathBuf, r: Result<(String, Vec<Vec2>), String>) {
        if self.inserting.as_ref().is_none_or(|i| i.2 != file) {
            return;
        }
        let Some((doc, anchor, _)) = self.inserting.take() else { return };
        self.status_until = f64::NAN;
        if self.path.as_ref() != Some(&doc) {
            return;
        }
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match r {
            Ok((_, sizes)) if sizes.is_empty() => self.toast(format!("{name} has no pages")),
            Ok((stored, sizes)) => self.insert_win = Some(InsertWin { doc, anchor, file: stored, name, sizes, range: "all".into(), error: None }),
            Err(e) => self.toast(format!("Could not read {name}: {e}")),
        }
    }

    fn insert_window(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.insert_win else { return };
        if self.path.as_ref() != Some(&w.doc) {
            self.insert_win = None;
            return;
        }
        let n = w.sizes.len();
        let anchor = self.layout.as_ref().map_or_else(
            || match w.anchor.page.src {
                Src::Source { page } => Some(page),
                _ => None,
            },
            |l| l.pages.iter().position(|p| *p == w.anchor.page),
        );
        let place = match anchor {
            Some(i) => format!("{} page {}", if w.anchor.after { "after" } else { "before" }, i + 1),
            None => "at the end".into(),
        };
        let (mut open, mut go, mut cancel) = (true, false, false);
        egui::Window::new("Insert pages").open(&mut open).resizable(false).collapsible(false).anchor(Align2::CENTER_TOP, vec2(0.0, 80.0)).show(ctx, |ui| {
            ui.label(format!("From {}  ({n} page{}), {place}", w.name, if n == 1 { "" } else { "s" }));
            ui.horizontal(|ui| {
                ui.label("Pages");
                let edit = ui.add(egui::TextEdit::singleline(&mut w.range).desired_width(160.0));
                if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    go = true;
                }
            });
            ui.weak("all, or e.g. 1-3, 7");
            if let Some(e) = &w.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            ui.horizontal(|ui| {
                if ui.button("Insert").clicked() {
                    go = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if !open || cancel {
            self.insert_win = None;
            return;
        }
        if !go {
            return;
        }
        match crate::pages::parse_range(&w.range, n) {
            Ok(picked) if picked.is_empty() => w.error = Some("No pages chosen".into()),
            Ok(picked) => {
                let w = self.insert_win.take().unwrap();
                self.insert_from(w, picked);
            }
            Err(e) => w.error = Some(e),
        }
    }

    /// Opens the Rotate pages window with `pages` (the page shown, or those
    /// picked in the overview) filled in.
    fn ask_rotate(&mut self, pages: &[usize]) {
        if !self.can_arrange() || self.pages.is_empty() {
            return;
        }
        let range = crate::pages::range_text(pages);
        self.rotate_win = Some(RotateWin { doc: self.path.clone(), layout: (self.layout.clone(), self.pages.len()), focus: true, range: if range.is_empty() { "all".into() } else { range }, degrees: 90, odd: None, error: None });
    }

    /// The pages the Rotate pages window would turn, from 0, in page order.
    fn rotate_targets(w: &RotateWin, n: usize) -> Result<Vec<usize>, String> {
        if w.range.trim().is_empty() {
            return Err("Type the pages, or all".into());
        }
        let mut pages = crate::pages::parse_range(&w.range, n)?;
        pages.sort_unstable();
        pages.dedup();
        // Page numbers count from 1: page index 0 is page 1, an odd one.
        pages.retain(|p| w.odd.map_or(true, |odd| (p % 2 == 0) == odd));
        if pages.is_empty() {
            return Err("No pages chosen".into());
        }
        Ok(pages)
    }

    fn rotate_window(&mut self, ctx: &egui::Context) {
        let n = self.pages.len();
        let Some(w) = &mut self.rotate_win else { return };
        if w.doc != self.path || w.layout.0 != self.layout || w.layout.1 != self.pages.len() {
            self.rotate_win = None;
            return;
        }
        let (mut open, mut go, mut cancel) = (true, false, false);
        egui::Window::new("Rotate pages").open(&mut open).resizable(false).collapsible(false).anchor(Align2::CENTER_TOP, vec2(0.0, 80.0)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Pages");
                let mut out = egui::TextEdit::singleline(&mut w.range).desired_width(160.0).show(ui);
                let edit = out.response.clone();
                if std::mem::take(&mut w.focus) {
                    // All of it chosen: typing replaces what was filled in.
                    edit.request_focus();
                    let len = w.range.chars().count();
                    out.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(len))));
                    out.state.store(ui.ctx(), edit.id);
                }
                if edit.changed() {
                    w.error = None;
                }
                if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    go = true;
                }
            });
            ui.weak(format!("all, or e.g. 1-3, 7 (of {n})"));
            ui.horizontal(|ui| {
                for (odd, name) in [(None, "All of them"), (Some(true), "Odd pages"), (Some(false), "Even pages")] {
                    if ui.radio_value(&mut w.odd, odd, name).changed() {
                        w.error = None;
                    }
                }
            });
            ui.horizontal(|ui| {
                for (deg, name) in [(90, "90° clockwise"), (180, "180°"), (-90, "90° counterclockwise")] {
                    ui.radio_value(&mut w.degrees, deg, name);
                }
            });
            if let Some(e) = &w.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            ui.horizontal(|ui| {
                if ui.button("Rotate").clicked() {
                    go = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if !open || cancel {
            self.rotate_win = None;
            return;
        }
        if go {
            self.apply_rotate_win();
        }
    }

    /// Turns the pages the Rotate pages window names, closing it, or says
    /// why it can't.
    fn apply_rotate_win(&mut self) {
        let Some(w) = &mut self.rotate_win else { return };
        match Self::rotate_targets(w, self.pages.len()) {
            Ok(pages) => {
                let degrees = w.degrees;
                self.rotate_win = None;
                self.rotate_pages(&pages, degrees);
            }
            Err(e) => {
                w.error = Some(e);
                w.focus = true;
            }
        }
    }

    fn insert_from(&mut self, w: InsertWin, picked: Vec<usize>) {
        if !self.can_arrange() {
            return;
        }
        let at = self.anchor_index(&w.anchor);
        let srcs = picked.iter().map(|&page| Src::File { file: w.file.clone(), name: w.name.clone(), page }).collect();
        let new = crate::pages::insert_pages(&self.layout_now(), at, srcs);
        let mut sizes = self.pages.clone();
        sizes.splice(at..at, picked.iter().map(|&p| w.sizes[p]));
        let k = picked.len();
        self.page_sel.clear();
        self.arrange(new, sizes, format!("Inserted {k} page{} from {} at page {}", if k == 1 { "" } else { "s" }, w.name, at + 1));
    }

    /// The right-click menu on page `i`'s thumbnail.
    fn page_menu(&mut self, ui: &mut Ui, i: usize) {
        let pages = self.pages_for(i);
        let mut op = None;
        if ui.button("Open in new tab").on_hover_text("Another view of this document, sharing its markups").clicked() {
            op = Some(PageOp::Tab(i));
        }
        if ui.button("Open in split view").clicked() {
            op = Some(PageOp::Split(i));
        }
        ui.separator();
        if ui.button("Insert blank page before").clicked() {
            op = Some(PageOp::Blank(i, false));
        }
        if ui.button("Insert blank page after").clicked() {
            op = Some(PageOp::Blank(i, true));
        }
        if ui.button("Insert pages from file before…").clicked() {
            op = Some(PageOp::FromFile(i, false));
        }
        if ui.button("Insert pages from file after…").clicked() {
            op = Some(PageOp::FromFile(i, true));
        }
        let label = if pages.len() == 1 { "Duplicate page".to_string() } else { format!("Duplicate {} pages", pages.len()) };
        if ui.button(label).on_hover_text("Copies after it, with its markups").clicked() {
            op = Some(PageOp::Duplicate(pages.clone()));
        }
        let label = if pages.len() == 1 { "Extract page…".to_string() } else { format!("Extract {} pages…", pages.len()) };
        if ui.button(label).on_hover_text("Saves a PDF of just these pages, with their markups (editable in Revu)").clicked() {
            op = Some(PageOp::Extract(pages.clone()));
        }
        ui.separator();
        for (deg, name) in [(90, "Rotate 90° clockwise"), (180, "Rotate 180°"), (-90, "Rotate 90° counterclockwise")] {
            let name = if pages.len() == 1 { name.to_string() } else { format!("{name} ({} pages)", pages.len()) };
            if ui.button(name).clicked() {
                op = Some(PageOp::Rotate(pages.clone(), deg));
            }
        }
        if ui.button("Rotate pages…").on_hover_text("A range of pages, or only the odd or even ones").clicked() {
            op = Some(PageOp::RotateMany(pages.clone()));
        }
        ui.separator();
        let label = if pages.len() == 1 { format!("Delete page {}", i + 1) } else { format!("Delete {} pages", pages.len()) };
        if ui.button(label).clicked() {
            op = Some(PageOp::Delete(pages));
        }
        if op.is_some() {
            self.page_op = op;
            ui.close();
        }
    }

    /// Makes the change a page menu asked for (after the thumbnails are drawn).
    fn page_op(&mut self) {
        match self.page_op.take() {
            Some(PageOp::Tab(i)) => self.open_page_in_tab(i),
            Some(PageOp::Split(i)) => self.open_page_in_split(i),
            Some(PageOp::Blank(i, after)) => self.insert_blank(i, after),
            Some(PageOp::FromFile(i, after)) => self.ask_insert(i, after),
            Some(PageOp::Delete(pages)) => self.delete_pages(&pages),
            Some(PageOp::Duplicate(pages)) => self.duplicate_pages(&pages),
            Some(PageOp::Rotate(pages, deg)) => self.rotate_pages(&pages, deg),
            Some(PageOp::RotateMany(pages)) => self.ask_rotate(&pages),
            Some(PageOp::Extract(pages)) => self.extract(&pages),
            None => {}
        }
    }

    /// A thumbnail's part in dragging pages: starts a drag from it, and while
    /// one is under way, marks where the pages would go with the pointer over
    /// `hit` (before or after page `i`, by which half; `across`: side by side).
    fn page_drop(&mut self, resp: &egui::Response, hit: Rect, i: usize, across: bool) {
        if resp.drag_started() {
            self.page_drag = Some(PageDrag { pages: self.pages_for(i), to: None });
        }
        let Some(d) = &mut self.page_drag else { return };
        let Some(p) = resp.ctx.pointer_latest_pos().filter(|p| hit.contains(*p)) else { return };
        let r = resp.rect;
        let after = if across { p.x > r.center().x } else { p.y > r.center().y };
        d.to = Some(i + after as usize);
    }

    /// While pages are dragged in a list or grid (`slots`: each page's place
    /// drawn this frame): the mark where they'd go, scrolling near the edges,
    /// and the pages, by the pointer.
    fn page_drag_marks(&mut self, ui: &Ui, slots: &[(usize, Rect)], across: bool) {
        let Some(d) = &self.page_drag else { return };
        let ctx = ui.ctx().clone();
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        ctx.request_repaint();
        let accent = crate::theme::accent(ui.visuals());
        if let Some(t) = d.to {
            // Before page t, or after the one before it: in a grid, whichever is in the pointer's row.
            let before = slots.iter().find(|(i, _)| *i == t).map(|(_, r)| (r, false));
            let after = slots.iter().find(|(i, _)| *i + 1 == t).map(|(_, r)| (r, true));
            let y = ctx.pointer_latest_pos().map_or(f32::NAN, |p| p.y);
            let line = match (before, after) {
                (Some(b), Some(a)) if across && a.0.y_range().contains(y) && !b.0.y_range().contains(y) => Some(a),
                (b, a) => b.or(a),
            };
            if let Some((r, end)) = line {
                let (a, b) = match (across, end) {
                    (true, false) => (pos2(r.min.x - 6.0, r.min.y), pos2(r.min.x - 6.0, r.max.y)),
                    (true, true) => (pos2(r.max.x + 6.0, r.min.y), pos2(r.max.x + 6.0, r.max.y)),
                    (false, false) => (pos2(r.min.x, r.min.y - 2.0), pos2(r.max.x, r.min.y - 2.0)),
                    (false, true) => (pos2(r.min.x, r.max.y + 2.0), pos2(r.max.x, r.max.y + 2.0)),
                };
                ui.painter().line_segment([a, b], Stroke::new(3.0, accent));
            }
        }
        if let Some(p) = ctx.pointer_latest_pos() {
            let clip = ui.clip_rect();
            let edge = 40.0;
            if clip.x_range().contains(p.x) {
                if p.y < clip.min.y + edge {
                    ui.scroll_with_delta(vec2(0.0, (clip.min.y + edge - p.y).min(edge) * 0.5));
                } else if p.y > clip.max.y - edge {
                    ui.scroll_with_delta(vec2(0.0, -(p.y - clip.max.y + edge).min(edge) * 0.5));
                }
            }
            let label = if d.pages.len() == 1 { format!("Page {}", d.pages[0] + 1) } else { format!("{} pages", d.pages.len()) };
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("greenline-page-drag")));
            let galley = painter.layout_no_wrap(label, FontId::proportional(13.0), Color32::WHITE);
            let r = Rect::from_min_size(p + vec2(14.0, 10.0), galley.size() + vec2(14.0, 8.0));
            painter.rect_filled(r, 4.0, accent);
            painter.galley(r.min + vec2(7.0, 4.0), galley, Color32::WHITE);
        }
    }

    /// Pages dropped: moved where marked (nowhere if the pointer left the pages).
    fn finish_page_drag(&mut self, ctx: &egui::Context) {
        if self.page_drag.is_none() || ctx.input(|i| i.pointer.primary_down()) {
            return;
        }
        let d = self.page_drag.take().unwrap();
        if let Some(to) = d.to {
            self.move_pages(&d.pages, to);
        }
    }

    // -----------------------------------------------------------------------
    // Thumbnails, overview, markup list

    fn markup_count(&self, page: usize) -> usize {
        self.annots.iter().filter(|a| a.page == page).count()
    }

    /// Height/width of the tallest page, so thumbnail slots are uniform.
    fn max_aspect(&self) -> f32 {
        self.pages.iter().map(|s| s.y / s.x.max(1.0)).fold(0.2, f32::max).min(1.6)
    }

    /// Draws page `i` fitted inside `slot`, with its markups and a count badge.
    fn paint_thumb(&mut self, ui: &Ui, slot: Rect, i: usize, current: bool) {
        self.thumbs_wanted.push(i);
        let s = self.pages[i];
        let z = (slot.width() / s.x).min(slot.height() / s.y);
        let r = Rect::from_center_size(slot.center(), s * z);
        let painter = ui.painter_at(slot.expand(6.0));
        let mut shadow = crate::theme::page_shadow(ui.visuals());
        (shadow.offset, shadow.blur) = ([0, 1], 6);
        painter.add(shadow.as_shape(r, 0.0));
        painter.rect_filled(r, 0.0, Color32::WHITE);
        if let Some(t) = self.thumbs.get(&i) {
            painter.image(t.tex.id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        }
        let k = self.text_k.unwrap_or((1.0, 0.8));
        let clip = painter.with_clip_rect(r);
        // Flattened ones first, as on the canvas and in exports: they're part of the sheet.
        let on_page = self.annots.iter().filter(|a| a.page == i);
        for (n, a) in on_page.clone().filter(|a| a.style.flat).chain(on_page.filter(|a| !a.style.flat)).enumerate() {
            let g = a.geom();
            let clip = batch(&clip, n);
            // In a thumbnail markups show where they are, not what they say.
            if !speck(&clip, r.min, z, a, &g, 6.0) {
                paint_prims(&clip, r.min, z, &g.prims, k, 1.0, &self.textures);
            }
        }
        if current {
            painter.rect_stroke(r.expand(2.0), 2.0, Stroke::new(2.5, crate::theme::accent(ui.visuals())), egui::StrokeKind::Outside);
        }
        let n = self.markup_count(i);
        if n > 0 {
            let c = pos2(r.max.x - 9.0, r.min.y + 9.0);
            painter.circle_filled(c, 9.0, crate::theme::accent(ui.visuals()));
            painter.text(c, Align2::CENTER_CENTER, n.to_string(), FontId::proportional(11.0), Color32::WHITE);
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let w = (ui.available_width() - 8.0).max(40.0);
        let slot_h = w * self.max_aspect();
        let row_h = slot_h + 24.0;
        let cur = self.current_page();
        let n = self.pages.len();
        // Follow the main view: scroll the strip when the current page changes.
        let follow = self.sidebar_synced != Some(cur);
        let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if follow {
            let top = (cur as f32 * (row_h + ui.spacing().item_spacing.y) - ui.available_height() / 2.0 + row_h / 2.0).max(0.0);
            area = area.vertical_scroll_offset(top);
            self.sidebar_synced = Some(cur);
        }
        if let Some(d) = &mut self.page_drag {
            d.to = None;
        }
        area.show_rows(ui, row_h, n, |ui, range| {
            let gap = ui.spacing().item_spacing.y;
            let mut slots = Vec::new();
            for i in range {
                let (rect, resp) = ui.allocate_exact_size(vec2(w, row_h), Sense::click_and_drag());
                let slot = Rect::from_min_size(rect.min + vec2(0.0, 4.0), vec2(w, slot_h));
                self.paint_thumb(ui, slot, i, i == cur);
                ui.painter().text(pos2(rect.center().x, rect.max.y - 9.0), Align2::CENTER_CENTER, (i + 1).to_string(), FontId::proportional(12.0), ui.visuals().text_color());
                if resp.clicked() {
                    self.goto_page(i);
                    self.sidebar_synced = Some(i);
                }
                // Drag to move the page; right-click to insert or delete pages.
                self.page_drop(&resp, rect.expand2(vec2(8.0, gap / 2.0 + 0.5)), i, false);
                resp.context_menu(|ui| self.page_menu(ui, i));
                slots.push((i, rect));
            }
            self.page_drag_marks(ui, &slots, false);
        });
    }

    fn toggle_overview(&mut self) {
        self.commit_edit();
        // Its release will land in the other view: keep a move/resize already
        // made (recorded for undo and autosave), drop a half-drawn new markup.
        if matches!(self.drag, Drag::Move { .. } | Drag::Handle { .. }) {
            self.end_drag();
        }
        if !matches!(self.drag, Drag::None) {
            self.drag = Drag::Ignore;
        }
        self.overview = !self.overview;
        self.page_sel.clear();
        self.page_drag = None;
        if self.overview {
            self.overview_cursor = self.current_page();
            self.overview_scroll = true;
        }
    }

    fn overview_keys(&mut self, ctx: &egui::Context) {
        let n = self.pages.len();
        if n == 0 {
            return;
        }
        let cols = self.overview_cols.max(1);
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        let mut c = self.overview_cursor as i64;
        if pressed(Key::ArrowRight) {
            c += 1;
        }
        if pressed(Key::ArrowLeft) {
            c -= 1;
        }
        if pressed(Key::ArrowDown) || pressed(Key::PageDown) {
            c += cols as i64;
        }
        if pressed(Key::ArrowUp) || pressed(Key::PageUp) {
            c -= cols as i64;
        }
        if pressed(Key::Home) {
            c = 0;
        }
        if pressed(Key::End) {
            c = n as i64 - 1;
        }
        let c = c.clamp(0, n as i64 - 1) as usize;
        if c != self.overview_cursor {
            self.overview_cursor = c;
            self.overview_scroll = true;
        }
        if pressed(Key::Enter) || pressed(Key::Space) {
            self.overview = false;
            self.page_sel.clear();
            self.goto_page(c);
        } else if pressed(Key::Escape) && self.page_drag.take().is_some() {
            // A page drag is cancelled first, then the picked pages let go.
        } else if pressed(Key::Escape) {
            if self.page_sel.is_empty() {
                self.overview = false;
            }
            self.page_sel.clear();
        } else if pressed(Key::Delete) || pressed(Key::Backspace) {
            let pages = self.pages_for(c);
            self.delete_pages(&pages);
        }
    }

    fn overview_grid(&mut self, ui: &mut Ui) {
        if let Some(h) = ui.input(|i| i.pointer.hover_pos()) {
            let z = ui.input(|i| i.zoom_delta());
            if z != 1.0 && ui.max_rect().contains(h) {
                self.overview_tile = (self.overview_tile * z).clamp(100.0, 900.0);
            }
        }
        let gap = 18.0;
        let tile = self.overview_tile;
        let slot_h = tile * self.max_aspect();
        let row_h = slot_h + 26.0;
        let cols = (((ui.available_width() + gap) / (tile + gap)).floor() as usize).max(1);
        self.overview_cols = cols;
        let n = self.pages.len();
        let rows = n.div_ceil(cols);
        let cur = self.overview_cursor;
        let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if std::mem::take(&mut self.overview_scroll) {
            let row = cur / cols;
            let top = (row as f32 * (row_h + ui.spacing().item_spacing.y) - ui.available_height() / 2.0 + row_h / 2.0).max(0.0);
            area = area.vertical_scroll_offset(top);
        }
        let mut open = None;
        if let Some(d) = &mut self.page_drag {
            d.to = None;
        }
        let right = ui.max_rect().max.x;
        let mods = ui.input(|i| i.modifiers);
        area.show_rows(ui, row_h, rows, |ui, range| {
            let vgap = ui.spacing().item_spacing.y;
            let mut slots = Vec::new();
            for row in range {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    let last = ((row + 1) * cols).min(n) - 1;
                    for i in row * cols..=last {
                        let (rect, resp) = ui.allocate_exact_size(vec2(tile, row_h), Sense::click_and_drag());
                        let slot = Rect::from_min_size(rect.min + vec2(0.0, 4.0), vec2(tile, slot_h));
                        if self.page_sel.contains(&i) {
                            ui.painter().rect_filled(slot.expand(8.0), 6.0, crate::theme::accent(ui.visuals()).gamma_multiply(0.3));
                        }
                        self.paint_thumb(ui, slot, i, i == cur);
                        let label = match self.markup_count(i) {
                            0 => format!("{}", i + 1),
                            m => format!("{}  ·  {m} markup{}", i + 1, if m == 1 { "" } else { "s" }),
                        };
                        ui.painter().text(pos2(rect.center().x, rect.max.y - 10.0), Align2::CENTER_CENTER, label, FontId::proportional(13.0), ui.visuals().text_color());
                        if resp.hovered() {
                            ui.painter().rect_stroke(slot.expand(3.0), 3.0, Stroke::new(1.0, ui.visuals().weak_text_color()), egui::StrokeKind::Outside);
                        }
                        if resp.clicked() && mods.command {
                            // Ctrl+click picks pages, Shift+click a run of them, to move or delete together.
                            if !self.page_sel.remove(&i) {
                                self.page_sel.insert(i);
                            }
                            self.overview_cursor = i;
                        } else if resp.clicked() && mods.shift {
                            let (a, b) = (self.overview_cursor.min(i), self.overview_cursor.max(i));
                            self.page_sel.extend(a..=b);
                            self.overview_cursor = i;
                        } else if resp.clicked() {
                            open = Some(i);
                        }
                        // A right-click outside the picked pages is for that page alone.
                        if resp.secondary_clicked() && !self.page_sel.contains(&i) {
                            self.page_sel.clear();
                        }
                        // The pointer anywhere in the row past its last page drops at the end of the row.
                        let mut hit = rect.expand2(vec2(gap / 2.0 + 0.5, vgap / 2.0 + 0.5));
                        if i == last {
                            hit.max.x = right;
                        }
                        self.page_drop(&resp, hit, i, true);
                        resp.context_menu(|ui| self.page_menu(ui, i));
                        slots.push((i, slot));
                    }
                });
            }
            self.page_drag_marks(ui, &slots, true);
        });
        if let Some(i) = open {
            self.overview = false;
            self.page_sel.clear();
            self.goto_page(i);
        }
    }

    /// Selects a markup and scrolls it into the middle of the view.
    fn focus_annot(&mut self, id: u64) {
        let Some(a) = self.find(id) else { return };
        if a.page >= self.pages.len() {
            self.toast(format!("That markup is on page {}, which this PDF doesn't have", a.page + 1));
            return;
        }
        let c = self.page_doc_rect(a.page).min + a.bounds().center().to_vec2();
        self.commit_edit();
        self.overview = false;
        self.set_tool(Tool::Select);
        self.selected = vec![id];
        self.offset = c.to_vec2() - self.canvas.size() / (2.0 * self.zoom);
    }

    fn stamp_panel(&mut self, ui: &mut Ui) {
        ui.strong("Tools & stamps");
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong("Tools");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let tip = "Save your tools as a file, with the pictures they use, to put in the team folder's Tools folder";
                    if ui.add_enabled(!self.chest.tools.is_empty(), egui::Button::new("Share…")).on_hover_text(tip).clicked() {
                        self.ask = Some(Pick::ShareTools);
                    }
                });
            });
            if self.chest.tools.is_empty() {
                ui.weak("Select markups you use again and again (a typical note, a callout with its cloud), right-click, Save as tool.");
            }
            let mut gone = None;
            let mut moved = None;
            for i in 0..self.chest.tools.len() {
                match self.tool_row(ui, ToolRef::Own(i)) {
                    ToolRow::Remove => gone = Some(i),
                    ToolRow::Up if i > 0 => moved = Some((i, i - 1)),
                    ToolRow::Down if i + 1 < self.chest.tools.len() => moved = Some((i, i + 1)),
                    _ => {}
                }
            }
            if let Some(i) = gone {
                // The file as it was, kept aside, so a removal can be taken back by hand.
                let file = self.chest.path.clone().unwrap_or_else(crate::chest::file);
                let kept = std::fs::copy(&file, file.with_extension("json.before-remove"));
                let t = self.chest.tools.remove(i);
                self.renaming_tool = None;
                match self.chest.save() {
                    Ok(()) => {
                        let note = if kept.is_ok() { " (the list as it was is kept as tools.json.before-remove in the data folder)" } else { "" };
                        self.toast(format!("Removed the tool \"{}\"; markups already placed stay{note}", t.name));
                    }
                    Err(e) => self.toast(format!("Could not save the tools: {e}")),
                }
            }
            if let Some((a, b)) = moved {
                self.chest.tools.swap(a, b);
                self.renaming_tool = None;
                self.save_chest();
            }
            ui.add_space(10.0);
            // The team folder's sets, as they are there.
            for s in 0..self.team_tools.len() {
                ui.strong(format!("Team: {}", self.team_tools[s].name)).on_hover_text(self.prefs.team_dir.as_ref().map(|d| d.join(crate::team::TOOLS).display().to_string()).unwrap_or_default());
                for i in 0..self.team_tools[s].tools.len() {
                    self.tool_row(ui, ToolRef::Team(s, i));
                }
                ui.add_space(10.0);
            }
            let mut remove = None;
            for kind in [stamps::Use::Stamp, stamps::Use::Signature] {
                ui.horizontal(|ui| {
                    ui.strong(if kind == stamps::Use::Stamp { "Seals" } else { "Signatures" });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Add…").on_hover_text("PNG or JPEG. A scan's white background is made transparent.").clicked() {
                            self.ask = Some(Pick::Images(kind));
                        }
                    });
                });
                let rows: Vec<usize> = (0..self.library.entries.len()).filter(|&i| self.library.entries[i].kind == kind).collect();
                if rows.is_empty() && (kind == stamps::Use::Signature || self.team_stamps.is_empty()) {
                    ui.weak(if kind == stamps::Use::Stamp { "Add a scan of each state's seal." } else { "Add a scan of your signature." });
                }
                for i in rows {
                    if self.library_row(ui, self.library.entries[i].clone(), Some(i)) {
                        remove = Some(i);
                    }
                }
                ui.add_space(10.0);
            }
            // The team folder's seals, as they are there (renamed or removed there).
            if !self.team_stamps.is_empty() {
                ui.strong("Team").on_hover_text(self.prefs.team_dir.as_ref().map(|d| d.join(crate::team::STAMPS).display().to_string()).unwrap_or_default());
                for e in self.team_stamps.clone() {
                    self.library_row(ui, e, None);
                }
                ui.add_space(10.0);
            }
            if let Some(i) = remove {
                let e = self.library.entries.remove(i);
                self.renaming = None;
                let saved = self.library.save().map_err(|err| format!(" (could not save the library: {err})")).err().unwrap_or_default();
                self.toast(format!("Removed \"{}\" from the library; copies already placed keep their image{saved}", e.name));
            }

            ui.strong("Date");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.date_text).desired_width(110.0));
                let cur = self.prefs.date_format.clone();
                egui::ComboBox::from_id_salt("datefmt").selected_text("Format").show_ui(ui, |ui| {
                    for f in stamps::DATE_FORMATS {
                        if ui.selectable_label(f == cur, stamps::today(f)).clicked() {
                            self.prefs.date_format = f.to_string();
                            self.prefs_dirty = true;
                            self.date_text = stamps::today(f);
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                let active = matches!(self.placing, Some(Place::Date));
                if ui.add(egui::Button::new("Place date").selected(active)).on_hover_text("Then click on the sheet; uses the current text size").clicked() {
                    if self.pages.is_empty() { self.toast("Open a PDF first".into()) } else { self.start_placing(Place::Date) }
                }
                if ui.button("Today").clicked() {
                    self.date_text = stamps::today(&self.prefs.date_format);
                }
            });
            ui.add_space(10.0);
            ui.separator();
            self.copy_controls(ui);
        });
    }

    /// One library image: click to place, right-click to rename or remove
    /// one's own (`own`: its place in the library). Returns true when removal was asked for.
    fn library_row(&mut self, ui: &mut Ui, e: stamps::Entry, own: Option<usize>) -> bool {
        let width = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(width, 52.0), Sense::click());
        let active = matches!(&self.placing, Some(Place::Image { image, .. }) if *image == e.image);
        if active || resp.hovered() {
            let bg = if active { ui.visuals().selection.bg_fill } else { ui.visuals().widgets.hovered.weak_bg_fill };
            ui.painter().rect_filled(rect, 3.0, bg);
        }
        let slot = Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(64.0, 44.0));
        ui.painter().rect_filled(slot, 2.0, Color32::WHITE);
        let inner = slot.shrink(2.0);
        let size = if e.aspect > inner.aspect_ratio() { vec2(inner.width(), inner.width() / e.aspect) } else { vec2(inner.height() * e.aspect, inner.height()) };
        if let Some(t) = self.textures.get(&e.image) {
            ui.painter().image(t.id(), Rect::from_center_size(inner.center(), size), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        }
        let name_rect = Rect::from_min_max(pos2(slot.max.x + 8.0, rect.min.y + 4.0), pos2(rect.max.x - 4.0, rect.max.y - 4.0));
        if let Some((i, (_, buf))) = own.zip(self.renaming.as_mut()).filter(|(i, (r, _))| r == i) {
            let edit = ui.put(Rect::from_center_size(name_rect.center(), vec2(name_rect.width(), 20.0)), egui::TextEdit::singleline(buf));
            // Enter or Esc ends the name here, and does nothing else.
            let esc = edit.lost_focus() && ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, Key::Enter);
                i.consume_key(egui::Modifiers::NONE, Key::Escape)
            });
            if esc {
                self.renaming = None;
            } else if edit.lost_focus() {
                let name = buf.trim().to_string();
                self.renaming = None;
                if !name.is_empty() {
                    self.library.entries[i].name = name;
                    if let Err(err) = self.library.save() {
                        self.toast(format!("Could not save the stamp library: {err}"));
                    }
                }
            } else if !edit.has_focus() {
                edit.request_focus();
            }
        } else {
            let color = ui.visuals().text_color();
            let galley = ui.painter().layout(e.name.clone(), FontId::proportional(13.0), color, name_rect.width());
            ui.painter().galley(pos2(name_rect.min.x, rect.center().y - galley.size().y / 2.0), galley, color);
        }
        let resp = resp.on_hover_text(if own.is_some() {
            "Click, then click on the sheet to place it (or drag to size it). Right-click to rename or remove."
        } else {
            "Click, then click on the sheet to place it (or drag to size it). From the team folder."
        });
        if resp.clicked() {
            if self.pages.is_empty() {
                self.toast("Open a PDF first".into());
            } else {
                self.start_placing(Place::Image { image: e.image.clone(), name: e.name.clone(), aspect: e.aspect, width: e.width });
            }
        }
        let mut remove = false;
        let Some(i) = own else { return false };
        resp.context_menu(|ui| {
            if ui.button("Rename").clicked() {
                self.renaming = Some((i, e.name.clone()));
                ui.close();
            }
            if ui.button("Remove from library").on_hover_text("Copies already placed keep their image").clicked() {
                remove = true;
                ui.close();
            }
        });
        remove
    }

    /// One saved tool: a small picture of it and its name. Click to place it;
    /// right-click to rename, move or remove it.
    fn tool_row(&mut self, ui: &mut Ui, r: ToolRef) -> ToolRow {
        // Only one's own are renamed, moved or removed here.
        let i = match r {
            ToolRef::Own(i) => Some(i),
            ToolRef::Team(..) => None,
        };
        let width = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(width, 52.0), Sense::click());
        // Scrolled out of sight: nothing to draw (unless its name is being typed, which brings it into view).
        let naming = i.is_some() && self.renaming_tool.as_ref().map(|n| n.0) == i;
        if !naming && !ui.is_rect_visible(rect) {
            return ToolRow::None;
        }
        let Some(t) = self.tool_at(r).cloned() else { return ToolRow::None };
        let active = matches!(&self.placing, Some(Place::Tool(p)) if *p == t);
        if active || resp.hovered() {
            let bg = if active { ui.visuals().selection.bg_fill } else { ui.visuals().widgets.hovered.weak_bg_fill };
            ui.painter().rect_filled(rect, 3.0, bg);
        }
        let slot = Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(64.0, 44.0));
        ui.painter().rect_filled(slot, 2.0, Color32::WHITE);
        let inner = slot.shrink(3.0);
        let bb = t.bounds();
        if bb.is_finite() {
            let z = (inner.width() / bb.width().max(1.0)).min(inner.height() / bb.height().max(1.0)).min(1.0);
            let origin = inner.center() - bb.center().to_vec2() * z;
            let k = self.text_k.unwrap_or((1.0, 0.8));
            let painter = ui.painter().with_clip_rect(slot);
            for a in &t.markups {
                paint_prims(&painter, origin, z, &a.geom().prims, k, 1.0, &self.textures);
            }
        }
        let name_rect = Rect::from_min_max(pos2(slot.max.x + 8.0, rect.min.y + 4.0), pos2(rect.max.x - 4.0, rect.max.y - 4.0));
        if let Some((i, (_, buf))) = i.zip(self.renaming_tool.as_mut()).filter(|(i, (r, _))| r == i) {
            let len = buf.chars().count();
            let edit_id = ui.scope_id().with(("tool-name", i));
            let edit = ui.put(Rect::from_center_size(name_rect.center(), vec2(name_rect.width(), 20.0)), egui::TextEdit::singleline(buf).id(edit_id));
            // Enter or Esc ends the name here, and does nothing else (open the selected note, say).
            let enter = edit.lost_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
            let esc = edit.lost_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
            if esc {
                self.renaming_tool = None;
            } else if edit.lost_focus() || enter {
                let name = buf.trim().to_string();
                self.renaming_tool = None;
                if !name.is_empty() && name != t.name {
                    self.chest.tools[i].name = name;
                    self.save_chest();
                }
            } else if !edit.has_focus() {
                // Shown, focused and selected whole, so typing replaces the name it was given.
                edit.request_focus();
                edit.scroll_to_me(None);
                if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit_id) {
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(len))));
                    state.store(ui.ctx(), edit_id);
                } else {
                    let mut state = egui::text_edit::TextEditState::default();
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(len))));
                    state.store(ui.ctx(), edit_id);
                }
            }
        } else {
            let color = ui.visuals().text_color();
            let galley = ui.painter().layout(t.name.clone(), FontId::proportional(13.0), color, name_rect.width());
            ui.painter().galley(pos2(name_rect.min.x, rect.center().y - galley.size().y / 2.0), galley, color);
        }
        let n = t.markups.len();
        let more = if i.is_some() { "Right-click to rename, move, count with or remove it." } else { "From the team folder." };
        let more = match &t.count {
            Some(c) => format!("Counts what it places (next here: {}). {more}", c.label(self.next_mark(&t.id, c, self.current_page()))),
            None => more.to_string(),
        };
        let resp = resp.on_hover_text(format!("{n} markup{}. Click, then click on the sheet to place it. {more}", if n == 1 { "" } else { "s" }));
        if resp.clicked() {
            self.place_tool(r);
        }
        let mut out = ToolRow::None;
        let Some(i) = i else { return out };
        resp.context_menu(|ui| {
            if ui.button("Rename").clicked() {
                self.renaming_tool = Some((i, t.name.clone()));
                ui.close();
            }
            if ui.button("Move up").clicked() {
                out = ToolRow::Up;
                ui.close();
            }
            if ui.button("Move down").clicked() {
                out = ToolRow::Down;
                ui.close();
            }
            if ui.button("Count…").on_hover_text("Number each mark it places, with a label if you like").clicked() {
                self.count_tool = Some(t.id.clone());
                ui.close();
            }
            if ui.button("Remove").on_hover_text("Markups already placed stay").clicked() {
                out = ToolRow::Remove;
                ui.close();
            }
        });
        out
    }

    /// Every saved tool: one's own, then the team's.
    fn tool_refs(&self) -> Vec<ToolRef> {
        let own = (0..self.chest.tools.len()).map(ToolRef::Own);
        let team = self.team_tools.iter().enumerate().flat_map(|(s, set)| (0..set.tools.len()).map(move |i| ToolRef::Team(s, i)));
        own.chain(team).collect()
    }

    fn tool_at(&self, r: ToolRef) -> Option<&crate::chest::Saved> {
        match r {
            ToolRef::Own(i) => self.chest.tools.get(i),
            ToolRef::Team(s, i) => self.team_tools.get(s).and_then(|set| set.tools.get(i)),
        }
    }

    /// The number the next mark of the count `id` gets on `page`: one past the
    /// highest there is (gaps kept, as placed), else the count's start.
    fn next_mark(&self, id: &str, set: &annot::CountSet, page: usize) -> u32 {
        let marks = self.annots.iter().filter_map(|a| a.info.count.as_ref().filter(|c| c.tool == id).map(|c| (a.page, c.n)));
        marks.filter(|(p, _)| !set.per_page || *p == page).map(|(_, n)| n).max().map_or(set.start, |n| n.saturating_add(1))
    }

    /// How many marks of the count `id` there are on `page` and in all (a
    /// placing's markups counted once).
    fn count_of(&self, id: &str, page: usize) -> (usize, usize) {
        let marks: HashSet<(usize, u64)> = self.annots.iter().filter_map(|a| a.info.count.as_ref().filter(|c| c.tool == id).map(|c| (a.page, c.mark))).collect();
        (marks.iter().filter(|m| m.0 == page).count(), marks.len())
    }

    /// The status bar's line on a count: of the counting tool being placed, else
    /// of the selected marks (one count's).
    fn count_status(&self) -> Option<String> {
        let page = self.current_page();
        if let Some(Place::Tool(t)) = &self.placing {
            let set = t.count.as_ref()?;
            let (here, all) = self.count_of(&t.id, page);
            return Some(format!("{}: {here} on this page · {all} in all · next {}", t.name, set.label(self.next_mark(&t.id, set, page))));
        }
        let mut counts = self.annots.iter().filter(|a| self.selected.contains(&a.id)).filter_map(|a| a.info.count.as_ref());
        let c = counts.next()?;
        if counts.any(|d| d.tool != c.tool) {
            return None;
        }
        let (here, all) = self.count_of(&c.tool, page);
        Some(format!("{}: {here} on this page · {all} in all", c.name))
    }

    /// The count settings of one's own tool `count_tool`, in a window of their own.
    fn count_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.count_tool.clone() else { return };
        let Some((i, t)) = self.chest.tools.iter().enumerate().find(|(_, t)| t.id == id).map(|(i, t)| (i, t.clone())) else {
            self.count_tool = None;
            return;
        };
        let mut open = true;
        let mut set = t.count.clone();
        egui::Window::new(format!("Count: {}", t.name)).id(egui::Id::unique("greenline-count")).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
            let mut on = set.is_some();
            if ui.checkbox(&mut on, "Count what it places").on_hover_text("Each placing a numbered mark; the status bar shows how many").changed() {
                set = on.then(annot::CountSet::default);
            }
            if let Some(c) = set.as_mut() {
                ui.checkbox(&mut c.sequence, "Label each mark").on_hover_text("Prefix, number and suffix in its subject; a note's {n} becomes the label too");
                ui.add_enabled_ui(c.sequence, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Prefix");
                        ui.add(egui::TextEdit::singleline(&mut c.prefix).desired_width(60.0).char_limit(MAX_COUNT_AFFIX));
                        ui.label("Suffix");
                        ui.add(egui::TextEdit::singleline(&mut c.suffix).desired_width(60.0).char_limit(MAX_COUNT_AFFIX));
                    });
                });
                ui.horizontal(|ui| {
                    ui.label("Start at");
                    ui.add(egui::DragValue::new(&mut c.start).range(0..=999_999));
                });
                ui.checkbox(&mut c.per_page, "Start again on each page");
                ui.weak(format!("First mark: {}", c.label(c.start)));
            }
        });
        if set != t.count {
            self.chest.tools[i].count = set;
            // Being placed: on with the new count.
            if matches!(&self.placing, Some(Place::Tool(p)) if *p == t) {
                self.placing = Some(Place::Tool(self.chest.tools[i].clone()));
            }
            self.save_chest();
        }
        if !open {
            self.count_tool = None;
        }
    }

    /// The count settings of the tool `id`, if it's one's own or the team's.
    fn count_set(&self, id: &str) -> Option<annot::CountSet> {
        let team = self.team_tools.iter().flat_map(|s| s.tools.iter());
        self.chest.tools.iter().chain(team).find(|t| t.id == id).and_then(|t| t.count.clone())
    }

    /// Renumbers the counts of the selected marks (every count, with none
    /// selected) in reading order, page by page, from each count's start (on
    /// each page again, if it counts per page), as its tool counts now (else as
    /// its marks were). Locked and flattened marks keep their numbers, which
    /// the others go round.
    fn renumber(&mut self) {
        let of_selected: HashSet<String> = self.annots.iter().filter(|a| self.selected.contains(&a.id)).filter_map(|a| a.info.count.as_ref().map(|c| c.tool.clone())).collect();
        let picked = if of_selected.is_empty() { self.annots.iter().filter_map(|a| a.info.count.as_ref().map(|c| c.tool.clone())).collect() } else { of_selected };
        if picked.is_empty() {
            self.toast("No counted marks to renumber: place them with a tool that counts (right-click a tool ▸ Count…)".into());
            return;
        }
        let sets: HashMap<String, annot::CountSet> = picked
            .iter()
            .map(|t| {
                let marked = self.annots.iter().find_map(|a| a.info.count.as_ref().filter(|c| &c.tool == t)).map(|c| c.set.clone()).unwrap_or_default();
                (t.clone(), self.count_set(t).unwrap_or(marked))
            })
            .collect();
        // Each mark (a count's placing) on its page: where it reaches, its
        // number, and whether it's held (locked or flattened).
        struct Mark {
            tool: String,
            page: usize,
            mark: u64,
            at: Rect,
            n: u32,
            held: bool,
        }
        let mut marks: Vec<Mark> = Vec::new();
        let mut index: HashMap<(String, usize, u64), usize> = HashMap::new();
        for a in &self.annots {
            let Some(c) = a.info.count.as_ref().filter(|c| picked.contains(&c.tool)) else { continue };
            let held = a.style.locked || a.style.flat;
            match index.get(&(c.tool.clone(), a.page, c.mark)) {
                Some(&k) => {
                    marks[k].at = marks[k].at.union(a.bounds());
                    marks[k].held |= held;
                }
                None => {
                    index.insert((c.tool.clone(), a.page, c.mark), marks.len());
                    marks.push(Mark { tool: c.tool.clone(), page: a.page, mark: c.mark, at: a.bounds(), n: c.n, held });
                }
            }
        }
        // Reading order: rows down the page (a mark joins the row whose first
        // mark its middle falls beside), left to right along each.
        let mut order: Vec<usize> = (0..marks.len()).collect();
        order.sort_by(|&a, &b| (&marks[a].tool, marks[a].page).cmp(&(&marks[b].tool, marks[b].page)).then(marks[a].at.min.y.total_cmp(&marks[b].at.min.y)));
        let mut row_of = vec![0usize; marks.len()];
        let mut row = 0;
        let mut reach = f32::NEG_INFINITY;
        let mut last: Option<(&String, usize)> = None;
        for &k in &order {
            let m = &marks[k];
            // Measured against the row's first (topmost) mark, so a tall one can't draw a column in.
            if last != Some((&m.tool, m.page)) || m.at.center().y > reach {
                row += 1;
                reach = m.at.max.y;
                last = Some((&m.tool, m.page));
            }
            row_of[k] = row;
        }
        order.sort_by(|&a, &b| row_of[a].cmp(&row_of[b]).then(marks[a].at.min.x.total_cmp(&marks[b].at.min.x)));
        // Numbers held marks keep, which the rest skip.
        let scope = |m: &Mark| (m.tool.clone(), sets[&m.tool].per_page.then_some(m.page));
        let mut held: HashMap<(String, Option<usize>), HashSet<u32>> = HashMap::new();
        for m in marks.iter().filter(|m| m.held) {
            held.entry(scope(m)).or_default().insert(m.n);
        }
        let mut next: HashMap<(String, Option<usize>), u32> = HashMap::new();
        let mut numbers: HashMap<(String, usize, u64), u32> = HashMap::new();
        for &k in &order {
            let m = &marks[k];
            if m.held {
                continue;
            }
            let s = scope(m);
            let taken = held.get(&s);
            let n = next.entry(s).or_insert(sets[&m.tool].start);
            while taken.is_some_and(|t| t.contains(n)) {
                *n = n.saturating_add(1);
            }
            numbers.insert((m.tool.clone(), m.page, m.mark), *n);
            *n = n.saturating_add(1);
        }
        let mut changes = Vec::new();
        for (k, a) in self.annots.iter().enumerate() {
            let Some(c) = a.info.count.as_ref() else { continue };
            if let Some(&n) = numbers.get(&(c.tool.clone(), a.page, c.mark)) {
                if n != c.n || c.set != sets[&c.tool] {
                    changes.push((k, n));
                }
            }
        }
        let kept = marks.iter().filter(|m| m.held).count();
        let kept = if kept > 0 { format!(" ({kept} locked or flattened kept theirs)") } else { String::new() };
        if changes.is_empty() {
            self.toast(format!("Already numbered in order{kept}"));
            return;
        }
        self.snapshot();
        for &(k, n) in &changes {
            let set = self.annots[k].info.count.as_ref().map(|c| sets[&c.tool].clone()).unwrap_or_default();
            annot::Count::number(&mut self.annots[k], n, &set);
        }
        self.changed();
        let n = changes.len();
        self.toast(format!("Renumbered {n} markup{}{kept}", if n == 1 { "" } else { "s" }));
    }

    /// Starts placing a saved tool.
    fn place_tool(&mut self, r: ToolRef) {
        let Some(t) = self.tool_at(r).cloned() else { return };
        if self.pages.is_empty() {
            self.toast("Open a PDF first".into());
        } else {
            self.start_placing(Place::Tool(t));
        }
    }

    /// Group / ungroup and copy-to-pages for the current selection.
    fn copy_controls(&mut self, ui: &mut Ui) {
        ui.strong("Selection");
        let Some(page) = self.lead().map(|a| a.page) else {
            ui.weak("Place the seal, signature and date on one sheet, then select them (with Select V, drag a box around them) to group them or copy them to the other sheets.");
            return;
        };
        let n = self.annots.iter().filter(|a| a.page == page && self.selected.contains(&a.id)).count();
        ui.label(format!("{n} markup{} on page {}", if n == 1 { "" } else { "s" }, page + 1));
        ui.horizontal(|ui| {
            if ui.add_enabled(n > 1, egui::Button::new("Group")).on_hover_text("Ctrl+G: select and move them as one").clicked() {
                self.group_selected();
            }
            let grouped = self.annots.iter().any(|a| self.selected.contains(&a.id) && a.group.is_some());
            if ui.add_enabled(grouped, egui::Button::new("Ungroup")).on_hover_text("Ctrl+Shift+G").clicked() {
                self.ungroup_selected();
            }
            if ui.button("Save as tool").on_hover_text("Keep them under Tools, to place again in one click").clicked() {
                self.save_tool();
            }
        });
        ui.add_space(6.0);
        ui.label("Copy to the same spot on");
        ui.radio_value(&mut self.copy_all, true, format!("All other pages ({})", self.pages.len().saturating_sub(1)));
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.copy_all, false, "Pages");
            let r = ui.add(egui::TextEdit::singleline(&mut self.copy_pages).hint_text("e.g. 2-14, 16").desired_width(110.0));
            if r.gained_focus() || r.changed() {
                self.copy_all = false;
            }
        });
        let tip = "Placed the same distance from the nearest page corner, so it stays in the title block on other sheet sizes. Pages that already have this stamp are skipped. One undo step.";
        if ui.button("Copy to pages").on_hover_text(tip).clicked() {
            let targets = if self.copy_all { Ok((0..self.pages.len()).collect()) } else { stamps::parse_pages(&self.copy_pages, self.pages.len()) };
            match targets {
                Ok(t) => self.copy_selection_to(&t),
                Err(e) => self.toast(format!("Pages: {e}")),
            }
        }
        ui.add_space(4.0);
        ui.weak("Each copy is grouped on its own sheet. Check them in the overview (O); drag one to move its set, Alt+drag to move one piece.");
    }

    fn markup_list(&mut self, ui: &mut Ui) {
        let filter = crate::filter::Filter::parse_as(&self.list_filter, &self.author());
        let shown = if filter.is_empty() { self.annots.len() } else { self.annots.iter().filter(|a| filter.matches(a, note_of(a))).count() };
        ui.horizontal(|ui| {
            let n = self.annots.len();
            ui.strong(if filter.is_empty() { format!("Markups ({n})") } else { format!("Markups ({shown} of {n})") });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("⏷", |ui| self.list_view_menu(ui)).response.on_hover_text("Sort the list, and what each row shows");
                let tip = if filter.is_empty() { "Save comment list → <name>_comments.csv" } else { "Save the markups listed (filtered) → <name>_comments.csv" };
                if ui.add_enabled(self.path.is_some(), egui::Button::new("CSV")).on_hover_text(tip).clicked() {
                    self.export_csv(true);
                }
            });
        });
        ui.horizontal(|ui| {
            let clear = !self.list_filter.is_empty() && ui.small_button("✖").on_hover_text("Clear the filter").clicked();
            if clear {
                self.list_filter.clear();
            }
            let r = ui.add(egui::TextEdit::singleline(&mut self.list_filter).id_salt("greenline-list-filter").hint_text("Filter: words, author:sean page:4").desired_width(f32::INFINITY));
            // Its Enter and Esc are its own, not the drawing's (the list is drawn before `shortcuts`).
            self.info_keys |= r.has_focus() || r.lost_focus();
            r.on_hover_text(format!("Words in the text, type, subject or author; or {}", crate::filter::KEYS));
        });
        ui.separator();
        let filter = crate::filter::Filter::parse_as(&self.list_filter, &self.author());
        let order = listed(&self.annots, &filter, self.prefs.list_sort);
        let cols = self.prefs.list_cols;
        let by_page = self.prefs.list_sort == crate::filter::Sort::Page;
        let items: Vec<(u64, usize, Rgb, &'static str, &str, String)> = order.iter().map(|a| (a.id, a.page, a.color, a.kind_name(), note_of(a), self.row_details(a, cols, by_page))).collect();
        let mut clicked = None;
        let mut heights = std::mem::take(&mut self.list_heights);
        // Rows of deleted markups linger harmlessly (ids aren't reused); now and then let them go.
        if heights.len() > 2 * self.annots.len() + 100 {
            heights.clear();
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut last_page = None;
            // Rows out of sight in a run take their room in one step, not one each.
            let gap = ui.spacing().item_spacing.y;
            let mut skipped = 0.0;
            for (id, page, color, kind, text, details) in &items {
                if by_page && last_page != Some(*page) {
                    if skipped > 0.0 {
                        ui.add_space(std::mem::take(&mut skipped));
                    }
                    last_page = Some(*page);
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(format!("Page {}", page + 1)).strong());
                }
                // Custom row: swatch + note wrapped to the panel width (max 4 lines).
                let note = text.trim();
                let width = ui.available_width();
                // A row scrolled out of sight takes the height it had when last laid
                // out, without laying out its text again.
                let key = (row_key(note, details, width), *kind);
                if let Some(&(k, h)) = heights.get(id) {
                    let probe = Rect::from_min_size(ui.cursor().min + vec2(0.0, skipped), vec2(width, h));
                    if k == key && !ui.is_rect_visible(probe) {
                        skipped += h + gap;
                        // Its id used as laying it out would, so the rows after keep theirs.
                        ui.skip_ahead_auto_ids(1);
                        continue;
                    }
                }
                if skipped > 0.0 {
                    ui.add_space(std::mem::take(&mut skipped));
                }
                let (label, ink) = if note.is_empty() {
                    (kind.to_string(), ui.visuals().weak_text_color())
                } else {
                    (note.replace('\n', " "), ui.visuals().text_color())
                };
                let mut job = egui::text::LayoutJob::simple(label, FontId::proportional(13.0), ink, (width - 26.0).max(40.0));
                job.wrap.max_rows = 4;
                job.wrap.overflow_character = Some('…');
                let galley = ui.painter().layout_job(job);
                // The details switched on, a line under it.
                let below = (!details.is_empty()).then(|| {
                    let mut job = egui::text::LayoutJob::simple(details.clone(), FontId::proportional(11.5), ui.visuals().weak_text_color(), (width - 26.0).max(40.0));
                    job.wrap.max_rows = 2;
                    job.wrap.overflow_character = Some('…');
                    ui.painter().layout_job(job)
                });
                let h = galley.size().y + below.as_ref().map_or(0.0, |g| g.size().y + 1.0) + 6.0;
                heights.insert(*id, (key, h));
                let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
                let selected = self.selected.contains(id);
                if selected || resp.hovered() {
                    let bg = if selected { ui.visuals().selection.bg_fill } else { ui.visuals().widgets.hovered.weak_bg_fill };
                    ui.painter().rect_filled(rect, 3.0, bg);
                }
                if resp.has_focus() {
                    ui.painter().rect_stroke(rect, 3.0, ui.visuals().selection.stroke, egui::StrokeKind::Inside);
                }
                let sw = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(9.0, 9.0));
                ui.painter().rect_filled(sw, 2.0, Color32::from_rgb(color[0], color[1], color[2]));
                let text_h = galley.size().y;
                ui.painter().galley(rect.min + vec2(22.0, 3.0), galley, ink);
                if let Some(g) = below {
                    ui.painter().galley(rect.min + vec2(22.0, 4.0 + text_h), g, ink);
                }
                // Who made it and when, worked out only while hovered.
                let made = if resp.hovered() { self.find(*id).and_then(|a| self.made_by(a)) } else { None };
                let resp = match (note.is_empty(), made) {
                    (true, None) => resp,
                    (false, None) => resp.on_hover_text(note),
                    (true, Some(m)) => resp.on_hover_text(m),
                    (false, Some(m)) => resp.on_hover_text(format!("{note}\n\n{m}")),
                };
                if resp.clicked() {
                    clicked = Some(*id);
                }
            }
            if skipped > 0.0 {
                // (No gap after the last.)
                ui.add_space(skipped - gap);
            }
            if items.is_empty() {
                ui.weak(if self.annots.is_empty() { "No markups yet." } else { "No markups match the filter." });
            }
        });
        self.list_heights = heights;
        if let Some(id) = clicked {
            if ui.input(|i| i.modifiers.command || i.modifiers.shift) {
                self.commit_edit();
                self.set_tool(Tool::Select);
                self.toggle_selected(id);
            } else {
                self.focus_annot(id);
            }
        }
    }

    /// The line under a row: the details switched on (the page, unless under its heading).
    fn row_details(&self, a: &Annot, cols: crate::filter::Columns, by_page: bool) -> String {
        let mut parts: Vec<String> = Vec::new();
        if cols.page && !by_page {
            parts.push(format!("p. {}", a.page + 1));
        }
        if cols.kind {
            parts.push(a.kind_name().to_string());
        }
        if cols.subject {
            parts.push(annot::Info::subject_of(a).to_string());
        }
        if cols.author && !a.info.author.trim().is_empty() {
            parts.push(a.info.author.trim().to_string());
        }
        if cols.date {
            if let Some(t) = a.info.when() {
                parts.push(self.local_date(t));
            }
        }
        if let Some(c) = &a.info.count {
            parts.push(format!("{} {}", c.name, c.set.label(c.n)));
        }
        if cols.lock && a.style.locked {
            parts.push("🔒".into());
        }
        if cols.replies && !a.info.replies.is_empty() {
            let n = a.info.replies.len();
            parts.push(format!("{n} repl{}", if n == 1 { "y" } else { "ies" }));
        }
        parts.join(" · ")
    }

    /// The list's ⏷ menu: how it's sorted, and which details its rows show.
    fn list_view_menu(&mut self, ui: &mut Ui) {
        ui.weak("Sort by");
        for s in crate::filter::Sort::ALL {
            if ui.radio(self.prefs.list_sort == s, s.name()).clicked() {
                self.prefs.list_sort = s;
                self.prefs_dirty = true;
            }
        }
        ui.separator();
        ui.weak("Show under each");
        let mut cols = self.prefs.list_cols;
        let mut changed = false;
        for (name, on) in cols.each() {
            changed |= ui.checkbox(on, name).changed();
        }
        if changed {
            self.prefs.list_cols = cols;
            self.prefs_dirty = true;
        }
    }

    /// Writes `<name>_comments.csv` next to the PDF: one row per markup the list shows, in its order.
    fn export_csv(&mut self, as_listed: bool) {
        self.commit_edit();
        let Some(src) = &self.path else { return };
        let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
        let out = src.with_file_name(format!("{stem}_comments.csv"));
        // From the list's own button, what it shows (filtered, in its order); else all, by page.
        let order = if as_listed { listed(&self.annots, &crate::filter::Filter::parse_as(&self.list_filter, &self.author()), self.prefs.list_sort) } else { listed(&self.annots, &Default::default(), crate::filter::Sort::Page) };
        let what = if order.len() < self.annots.len() { format!("{} of {} markups: ", order.len(), self.annots.len()) } else { String::new() };
        let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let mut csv = String::from("No,Page,Type,Color,Comment,Subject,Author,Date,Replies\n");
        for (n, a) in order.iter().enumerate() {
            let color = annot::color_name(a.color).unwrap_or("Custom");
            let date = a.info.when().map(|t| self.local_date(t)).unwrap_or_default();
            let replies: Vec<String> = a.info.replies.iter().map(|r| format!("{} ({}): {}", r.author.trim(), self.local_date(r.at), r.text.trim())).collect();
            csv += &format!("{},{},{},{},{},{},{},{},{}\n", n + 1, a.page + 1, a.kind_name(), color, q(note_of(a).trim()), q(annot::Info::subject_of(a)), q(&a.info.author), q(&date), q(&replies.join(" | ")));
        }
        match std::fs::write(&out, csv) {
            Ok(()) => self.notify("Comment list exported", format!("{what}{}", file_and_folder(&out)), Some(out), true),
            Err(e) => self.notify("Comment list not exported", format!("Could not write {}: {e}", out.display()), None, false),
        }
    }

    /// The notice in the corner after an export: what was written, with
    /// buttons to open it or show it in its folder.
    fn notice(&mut self, ctx: &egui::Context, now: f64) {
        let Some(n) = &mut self.notice else { return };
        if n.until.is_nan() {
            n.until = now + 10.0;
        }
        if now >= n.until {
            self.notice = None;
            return;
        }
        let ok = n.ok;
        let mut close = false;
        let mut open = None;
        let area = egui::Area::new(egui::Id::unique("greenline-notice")).order(egui::Order::Foreground).anchor(Align2::RIGHT_BOTTOM, vec2(-14.0, -40.0)).show(ctx, |ui| {
            let color = if ok { crate::theme::accent(ui.visuals()) } else { Color32::from_rgb(200, 60, 45) };
            egui::Frame::popup(ui.style()).stroke(Stroke::new(1.5, color)).inner_margin(12.0).show(ui, |ui| {
                ui.set_max_width(420.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(if ok { "✔" } else { "⚠" }).size(22.0).color(color));
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(&n.title).strong().color(color));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add(egui::Button::new("×").frame(false)).on_hover_text("Close").clicked() {
                                    close = true;
                                }
                            });
                        });
                        ui.add(egui::Label::new(&n.body).wrap());
                        if let Some(f) = &n.file {
                            ui.horizontal(|ui| {
                                if ui.button("Open").clicked() {
                                    open = Some((f.clone(), false));
                                }
                                if ui.button("Show in folder").clicked() {
                                    open = Some((f.clone(), true));
                                }
                            });
                        }
                    });
                });
            });
        });
        // Kept up while the pointer is on it.
        if area.response.contains_pointer() && n.until.is_finite() {
            n.until = n.until.max(now + 3.0);
        }
        if n.until.is_finite() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((n.until - now).max(0.05)));
        }
        if let Some((f, reveal)) = open {
            close = true;
            if let Err(e) = open_in_system(&f, reveal) {
                self.toast(format!("Could not open {}: {e}", f.display()));
            }
        }
        if close {
            self.notice = None;
        }
    }

    fn help(&mut self, ctx: &egui::Context) {
        if !self.show_help {
            return;
        }
        let mut open = true;
        let title = format!("Greenline {} — help", env!("CARGO_PKG_VERSION"));
        egui::Window::new(title).open(&mut open).collapsible(false).resizable(true).default_size([860.0, 580.0]).min_size([560.0, 320.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.help_query).hint_text("🔍 Search the help").desired_width(240.0));
                if !self.help_query.is_empty() && ui.small_button("Clear").clicked() {
                    self.help_query.clear();
                }
            });
            ui.add_space(4.0);
            ui.separator();
            let height = ui.available_height();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(170.0);
                    crate::help::nav(ui, &mut self.help_page, &mut self.help_query);
                });
                ui.separator();
                egui::ScrollArea::vertical().id_salt(("help", self.help_page, self.help_query.clone())).auto_shrink(false).max_height(height).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.add_space(2.0);
                        if crate::help::page(ui, &mut self.help_page, &mut self.help_query, &self.prefs.keys) {
                            self.settings(ui);
                        }
                    });
                });
            });
        });
        if !open {
            self.show_help = false;
        }
    }

    /// Settings ▸ Keyboard shortcuts: each command's key, to change (click it,
    /// press the new one), take away or put back.
    fn keys_ui(&mut self, ui: &mut Ui) {
        use crate::keys;
        ui.label("Click a command's key, then press the one you'd like (Esc keeps it as it was). A key another command had is taken from it.");
        self.keys_shown = true;
        ui.horizontal(|ui| {
            let search = ui.add(egui::TextEdit::singleline(&mut self.keys_query).hint_text("🔍 Find a command or key").desired_width(220.0));
            if search.gained_focus() || search.has_focus() {
                self.capturing = None;
            }
            let changed = self.prefs.keys.len();
            if changed > 0 && ui.button("Put all back").on_hover_text(format!("{changed} changed")).clicked() {
                self.prefs.keys.clear();
                self.capturing = None;
                self.prefs_dirty = true;
                self.toast("Every command has its own key again".into());
            }
        });
        let q = self.keys_query.trim().to_lowercase();
        let mut give = None;
        egui::Grid::new("greenline-keys").num_columns(3).striped(true).spacing(vec2(12.0, 4.0)).show(ui, |ui| {
            for a in Action::ALL {
                let key = self.action_key(a);
                let name = keys::plain_name(a);
                if !q.is_empty() && !name.to_lowercase().contains(&q) && !key.to_lowercase().contains(&q) {
                    continue;
                }
                ui.label(format!("{}  {name}", a.icon()));
                let shown = if self.capturing == Some(a) {
                    "Press a key…".to_string()
                } else if key.is_empty() {
                    "—".to_string()
                } else {
                    key.clone()
                };
                if ui.add(egui::Button::new(shown).min_size(vec2(110.0, 0.0)).selected(self.capturing == Some(a))).on_hover_text("Click, then press the new key").clicked() {
                    self.capturing = if self.capturing == Some(a) { None } else { Some(a) };
                }
                ui.horizontal(|ui| {
                    if !key.is_empty() && ui.small_button("No key").clicked() {
                        give = Some((a, None));
                    }
                    if self.prefs.keys.contains_key(&keys::id(a)) {
                        let own = keys::default_chord(a);
                        let tip = own.map_or("It came with no key".to_string(), |c| format!("Back to {}", c.text()));
                        if ui.small_button("Put back").on_hover_text(tip).clicked() {
                            give = Some((a, own));
                        }
                    }
                });
                ui.end_row();
            }
        });
        if let Some((a, c)) = give {
            self.capturing = None;
            self.set_key(a, c);
        }
    }

    /// The help guide's Settings page.
    fn settings(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let group = |ui: &mut Ui, title: &str| {
            ui.add_space(12.0);
            ui.label(egui::RichText::new(title).strong().size(15.0));
            ui.add_space(2.0);
        };
        ui.label(egui::RichText::new("Settings").size(20.0).strong().color(crate::theme::accent(ui.visuals())));

        group(ui, "You");
        ui.horizontal(|ui| {
            ui.label("Your name on your markups:");
            let hint = default_author();
            if ui.add(egui::TextEdit::singleline(&mut self.prefs.author).hint_text(hint).desired_width(180.0)).changed() {
                self.prefs_dirty = true;
            }
        });

        group(ui, "Appearance");
        ui.horizontal(|ui| {
            for (t, name) in [(egui::ThemePreference::System, "Follow the system"), (egui::ThemePreference::Light, "Light"), (egui::ThemePreference::Dark, "Dark")] {
                if ui.selectable_value(&mut self.prefs.theme, t, name).changed() {
                    ctx.set_theme(t);
                    self.prefs_dirty = true;
                }
            }
        });

        group(ui, "Wheel and zoom");
        if ui.checkbox(&mut self.prefs.wheel_zooms, "The wheel zooms, and Ctrl+wheel scrolls (as in Revu)").changed() {
            self.prefs_dirty = true;
        }
        ui.horizontal(|ui| {
            ui.label("Wheel speed:");
            if ui.add(egui::Slider::new(&mut self.prefs.wheel_speed, sidecar::WHEEL_SPEEDS).step_by(0.05).fixed_decimals(2).suffix("×")).changed() {
                self.prefs_dirty = true;
            }
            if self.prefs.wheel_speed != 1.0 && ui.small_button("Reset").clicked() {
                self.prefs.wheel_speed = 1.0;
                self.prefs_dirty = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label("A document opens at:");
            for z in OpenZoom::ALL {
                if ui.selectable_value(&mut self.prefs.open_zoom, z, z.name()).changed() {
                    self.prefs_dirty = true;
                }
            }
        });

        group(ui, "Snapping");
        if ui.checkbox(&mut self.prefs.snap, "Measurements and lines catch the drawing's line ends and the markups' corners (F8)").changed() {
            self.prefs_dirty = true;
        }

        group(ui, "Spelling");
        if ui.checkbox(&mut self.prefs.spellcheck, "Check spelling while typing notes (right-click a word for suggestions)").changed() {
            self.prefs_dirty = true;
            crate::spell::warm();
        }

        group(ui, "Team folder");
        ui.weak("One shared folder for the firm, on a synced drive: its Patterns (.blx, .bhx), Templates (PDFs), Stamps (PNG, JPEG), Tools (sets saved with Share… in the Stamps pane), words.txt (spelling) and staff.txt (who replies can tag) show for everyone pointed at it.");
        ui.horizontal(|ui| {
            ui.label("Team folder:");
            match &self.prefs.team_dir {
                Some(d) => ui.monospace(d.display().to_string()),
                None => ui.weak("none"),
            };
        });
        ui.horizontal(|ui| {
            if ui.button("Choose…").on_hover_text("The firm's shared folder, such as a synced Google Drive or SharePoint folder").clicked() {
                self.ask = Some(Pick::TeamDir);
            }
            if self.prefs.team_dir.is_some() && ui.button("Clear").clicked() {
                self.prefs.team_dir = None;
                self.prefs_dirty = true;
                self.reload_team();
            }
            if ui.button("Reload").on_hover_text("Read it again after its files change").clicked() {
                self.reload_team();
            }
        });
        if self.prefs.team_dir.is_some() {
            if self.team_rx.is_some() {
                ui.weak("Reading…");
            } else {
                ui.weak(&self.team_summary);
            }
        }
        // Folders chosen one by one before there was a team folder: still read, until cleared.
        let mut cleared = false;
        for (what, dir) in [("Line types and hatches also from", &mut self.prefs.pattern_dir), ("Templates also from", &mut self.prefs.template_dir)] {
            if let Some(d) = dir.clone() {
                ui.horizontal(|ui| {
                    ui.label(what);
                    ui.monospace(d.display().to_string());
                    if ui.small_button("Clear").clicked() {
                        *dir = None;
                        cleared = true;
                    }
                });
            }
        }
        if cleared {
            self.prefs_dirty = true;
            self.reload_patterns();
        }
        let (nl, nh) = (self.patterns.line_types.len(), self.patterns.hatches.len());
        ui.weak(format!("{nl} line types and {nh} hatches. Your own imports are kept in {}.", patterns::own_dir().display()));
        for p in self.patterns.problems.iter().take(3) {
            ui.colored_label(ui.visuals().warn_fg_color, format!("Couldn't read {p}"));
        }

        group(ui, "Keyboard shortcuts");
        self.keys_ui(ui);

        group(ui, "Where your work is kept");
        ui.weak(format!("Markups save as you go to {}. The original PDF is never changed.", sidecar::dir().display()));
        ui.add_space(8.0);
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.capture_key(&mut raw.events);
        raw.system_theme = crate::system::theme().or(raw.system_theme);
        self.adjust_wheel(ctx, raw);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        self.new_frame();
        self.poll_worker(&ctx);
        self.settle_cut();
        self.poll_dialog();
        self.poll_patterns();
        self.poll_team();
        self.poll_cli();
        self.poll_copying(&ctx);
        while let Ok((stored, target, generation, exact)) = self.pictures.1.try_recv() {
            self.pictures_in_flight = self.pictures_in_flight.saturating_sub(1);
            self.picture_ready(stored, target, generation, exact);
        }

        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if !dropped.is_empty() {
            let at = ctx.input(|i| i.pointer.hover_pos());
            if let Some(pos) = at {
                self.activate_pane_at(pos);
            }
            for p in dropped {
                // An image dropped on a sheet is placed there; each PDF opens in a tab.
                if stamps::is_picture(&p) && !self.pages.is_empty() {
                    self.place_picture(&p, at);
                } else {
                    self.open(p);
                }
            }
        }
        // Files another launch handed over (`instance`): each opens in a tab, and the window comes forward.
        if let Some(paths) = crate::instance::received() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            for p in paths {
                self.open(p);
            }
        }

        // Measurements read from the scales as they are now (cheap: measurements only).
        measure::relabel(&mut self.annots, &self.scales, self.prefs.units);
        self.relabel_proposals();
        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        self.tool_panel_at(ui, Dock::Top);
        if self.tabs.len() > 1 {
            egui::Panel::top("tabs").show(ui, |ui| self.tab_strip(ui));
        }
        if std::mem::take(&mut self.title_dirty) {
            let title = if self.path.is_some() { format!("{} — Greenline", self.file_name()) } else { "Greenline".into() };
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui, now));
        self.tool_panel_at(ui, Dock::Bottom);
        self.tool_panel_at(ui, Dock::Left);
        self.tool_panel_at(ui, Dock::Right);
        let has_doc = !self.pages.is_empty();
        let sheets = crate::theme::sheets(ui.visuals());
        if has_doc && self.show_sidebar && !self.overview {
            egui::Panel::left("thumbs")
                .resizable(true)
                .default_size(170.0)
                .size_range(90.0..=420.0)
                .frame(egui::Frame::side_top_panel(ui.style()).fill(sheets))
                .show(ui, |ui| self.sidebar(ui));
        }
        self.load_textures(&ctx);
        self.poll_proposals(now);
        // The review row under the pointer is set while its panel draws; start
        // each frame clear so a closed panel leaves no hung highlight.
        self.props_hover = None;
        if self.prefs.props_pinned && has_doc && !self.overview {
            egui::Panel::right("properties").resizable(true).default_size(260.0).size_range(200.0..=500.0).frame(egui::Frame::side_top_panel(ui.style()).fill(sheets)).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.info_ui(ui));
            });
        }
        if self.show_review {
            egui::Panel::right("review").resizable(true).default_size(300.0).size_range(220.0..=600.0).frame(egui::Frame::side_top_panel(ui.style()).fill(sheets)).show(ui, |ui| self.review_panel(ui));
        } else if self.show_stamps {
            egui::Panel::right("stamps").resizable(true).default_size(280.0).size_range(220.0..=600.0).frame(egui::Frame::side_top_panel(ui.style()).fill(sheets)).show(ui, |ui| self.stamp_panel(ui));
        } else if self.show_markups {
            egui::Panel::right("markups").resizable(true).default_size(280.0).size_range(180.0..=600.0).frame(egui::Frame::side_top_panel(ui.style()).fill(sheets)).show(ui, |ui| self.markup_list(ui));
        }
        if self.overview && has_doc {
            self.shortcuts(&ctx);
            egui::CentralPanel::default().frame(egui::Frame::central_panel(ui.style()).fill(sheets)).show(ui, |ui| self.overview_grid(ui));
        } else {
        egui::CentralPanel::no_frame().show(ui, |ui| self.panes(ui, now));
        }
        self.text_editor(&ctx);
        self.dim_editor(&ctx);
        self.info_popover(&ctx);
        self.field_editor(&ctx);
        self.scale_window(&ctx);
        self.goto_overlay(&ctx);
        self.find_bar(&ctx);
        self.new_doc_window(&ctx);
        self.leftover_window(&ctx);
        self.notify_window(&ctx);
        self.count_window(&ctx);
        self.insert_window(&ctx);
        self.rotate_window(&ctx);
        self.page_op();
        self.finish_page_drag(&ctx);
        self.help(&ctx);
        self.customize_bar_win(&ctx);
        self.tool_panel_float(&ctx);
        self.palette_win(&ctx);
        self.notice(&ctx, now);
        self.request_all_renders(&ctx, now);
        self.show_dialog(&ctx, frame);

        let shown = (self.show_sidebar, self.show_markups, self.show_stamps);
        if shown != (self.prefs.show_sidebar, self.prefs.show_markups, self.prefs.show_stamps) || self.prefs_dirty {
            self.prefs.show_sidebar = self.show_sidebar;
            self.prefs.show_markups = self.show_markups;
            self.prefs.show_stamps = self.show_stamps;
            self.prefs_dirty = false;
            sidecar::save_prefs(&self.prefs);
        }
        self.now = now;
        self.poll_saves();
        if !matches!(self.drag, Drag::Move { .. } | Drag::Handle { .. }) && self.editing.is_none() && now >= self.save_retry_at {
            self.autosave();
        }
        self.save_parked(now);
        // Background tabs still unsaved: keep retrying even when nothing else wakes the window.
        if self.tabs.iter().filter_map(|t| t.parked.as_ref()).any(|p| p.dirty && !p.read_only) {
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
        }
        // Wake once a second to notice proposals an agent adds.
        if self.path.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        if now < self.status_until && self.status_until.is_finite() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(self.status_until - now));
        }
    }

    fn on_exit(&mut self) {
        // No more files taken from other launches; any not opened yet go to one of their own.
        crate::instance::closing();
        self.settle_new();
        self.commit_edit();
        // Background saves finish (the process mustn't end mid-write), and any that failed get another go.
        self.settle_saves();
        self.save_sidecar();
        // Background tabs were saved when parked; one whose save failed then gets another go.
        for i in 0..self.tabs.len() {
            if self.tabs[i].parked.as_ref().is_some_and(|p| p.dirty && !p.read_only) {
                self.switch_tab(i);
                self.save_sidecar();
            }
        }
    }
}

/// "test.pdf in Downloads".
fn name_in_folder(p: &std::path::Path) -> String {
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match p.parent().filter(|d| !d.as_os_str().is_empty()) {
        Some(d) => format!("{name} in {}", d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| d.display().to_string())),
        None => name,
    }
}

/// "name.pdf" and, under it, the folder it's in.
fn file_and_folder(p: &std::path::Path) -> String {
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match p.parent().filter(|d| !d.as_os_str().is_empty()) {
        Some(d) => format!("{name}\nin {}", d.display()),
        None => name,
    }
}

/// Opens `path` with the system's own program for it, or (`reveal`) shows it in its folder.
/// Takes a press of Enter with no modifier keys (not Shift+Enter or Ctrl+Enter) out of `events`, if there's one.
fn take_plain_enter(events: &mut Vec<egui::Event>) -> bool {
    let i = events.iter().position(|e| matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.is_none()));
    if let Some(i) = i {
        events.remove(i);
    }
    i.is_some()
}

/// Opens a link (`mailto:`) with the system's handler for it.
fn open_url(url: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    let mut cmd = {
        // Not through cmd, which would take the link's & for its own.
        let mut c = std::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    let mut child = cmd.stdin(std::process::Stdio::null()).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn open_in_system(path: &std::path::Path, reveal: bool) -> std::io::Result<()> {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("explorer");
        if reveal {
            c.raw_arg(format!("/select,\"{}\"", path.display()));
        } else {
            c.arg(path);
        }
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        if reveal {
            c.arg("-R");
        }
        c.arg(path);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        // xdg-open can't pick out a file: its folder is opened.
        let mut c = std::process::Command::new("xdg-open");
        c.arg(if reveal { path.parent().unwrap_or(path) } else { path });
        c
    };
    let mut child = cmd.stdin(std::process::Stdio::null()).spawn()?;
    // Reaped in the background, so no zombie is left.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Gives `a` the look of `src` as far as it takes it: color and width, fill,
/// line type and hatch, line ends, and a note's text size, formatting and alignment.
fn match_format(src: &Annot, a: &mut Annot) {
    a.color = src.color;
    a.width = src.width;
    if a.fillable() {
        a.set_fill(src.effective_fill());
    }
    if a.takes_line_type() {
        a.style.line = src.style.line.clone();
    }
    if a.hatchable() {
        a.style.hatch = src.style.hatch.clone();
    }
    if a.takes_end() && src.takes_end() {
        a.style.end = src.style.end;
    }
    let note = |k: &Kind| matches!(k, Kind::Callout { .. } | Kind::Text { .. });
    if note(&a.kind) && note(&src.kind) {
        let whole = src.style.whole();
        let n = a.text().chars().count();
        a.style.set_fmts(&vec![whole; n.max(1)]);
        a.style.align = src.style.align;
        a.style.valign = src.style.valign;
        if let (Kind::Callout { size, .. } | Kind::Text { size, .. }, Some(s)) = (&mut a.kind, src.text_size()) {
            *size = s;
        }
        a.fit_box_w();
    } else if let (Kind::Measure { size, .. }, Kind::Measure { size: s, .. }) = (&mut a.kind, &src.kind) {
        *size = *s;
    }
}

/// Turning or mirroring the selected markups.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Turn {
    Clockwise,
    Counterclockwise,
    FlipHorizontal,
    FlipVertical,
}

/// Where `restack` moves the selected markups in the drawing order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stack {
    Front,
    Forward,
    Backward,
    Back,
}

/// How `App::arrange` lines markups up.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Arrange {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
    /// The whole selection to the middle of its page.
    PageCenter,
}

/// The page in the middle of a view of a document laid out at `page_y`.
fn page_in_middle(page_y: &[f32], offset: Vec2, canvas: Rect, zoom: f32) -> usize {
    let mid = offset.y + canvas.height() / (2.0 * zoom);
    (0..page_y.len()).rev().find(|&i| page_y[i] - GAP <= mid).unwrap_or(0)
}

/// `11`, `8.5`: a sheet dimension without trailing zeros.
fn trim_num(v: f32) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

/// `from` copied to `to`, a path that mustn't exist: into a file of its own
/// beside it first, then put in place without writing over anything that has
/// come to be there since, so nothing already at `to` is touched (and, where
/// the drive has hard links, `to` never holds part of a copy). Only what this
/// made is ever taken away. Not put in place once `dropped` is set.
fn copy_new(from: &std::path::Path, to: &std::path::Path, dropped: &std::sync::atomic::AtomicBool) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let part = to.with_file_name(format!(".{name}.{}-{}.part", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let mut ours = false;
    let made = (|| {
        let mut src = std::fs::File::open(from)?;
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&part)?;
        ours = true;
        std::io::copy(&mut src, &mut out)?;
        out.flush()?;
        out.sync_all()?;
        if dropped.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("another was asked for"));
        }
        Ok(())
    })();
    let placed = made.and_then(|()| match std::fs::hard_link(&part, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(std::io::Error::new(e.kind(), format!("{} has appeared since it was chosen", to.display()))),
        // (No hard links there: a new file, still never over one.)
        Err(_) => {
            let mut done = std::fs::File::open(&part)?;
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(to)?;
            let copied = std::io::copy(&mut done, &mut out).and_then(|_| out.sync_all());
            if copied.is_err() {
                drop(out);
                // Made just now by this, and left part written.
                let _ = std::fs::remove_file(to);
            }
            copied
        }
    });
    if ours {
        let _ = std::fs::remove_file(&part);
    }
    placed
}

/// The markups the list shows: those passing `filter`, in the list's order.
fn listed<'a>(annots: &'a [Annot], filter: &crate::filter::Filter, sort: crate::filter::Sort) -> Vec<&'a Annot> {
    use crate::filter::Sort;
    // (No filter: every markup, without asking each.)
    let mut order: Vec<&Annot> = if filter.is_empty() { annots.iter().collect() } else { annots.iter().filter(|a| filter.matches(a, note_of(a))).collect() };
    order.sort_by_cached_key(|a| page_order(a));
    // (Stable: each kind of sort keeps page order within it.)
    match sort {
        Sort::Page => {}
        Sort::Type => order.sort_by_key(|a| a.kind_name()),
        Sort::Subject => order.sort_by_cached_key(|a| annot::Info::subject_of(a).to_lowercase()),
        // Unknown authors last.
        Sort::Author => order.sort_by_cached_key(|a| (a.info.author.trim().is_empty(), a.info.author.to_lowercase())),
        Sort::Date => order.sort_by_key(|a| std::cmp::Reverse(a.info.when())),
    }
    order
}

/// What a list row's height depends on besides its kind: its note, its
/// details line and the panel's width (foldhash: it's asked for every row each
/// frame, and FNV a byte at a time showed with thousands of markups).
fn row_key(note: &str, details: &str, width: f32) -> u64 {
    use std::hash::{BuildHasher, Hasher};
    static SEED: foldhash::fast::FixedState = foldhash::fast::FixedState::with_seed(0x51_7cc1_b727_220a);
    let mut h = SEED.build_hasher();
    h.write(note.as_bytes());
    h.write(details.as_bytes());
    h.write_u32(width.to_bits());
    h.finish()
}

/// Sort key for lists and CSVs: page, then top to bottom, left to right.
fn page_order(a: &Annot) -> (usize, i64, i64) {
    let b = a.bounds();
    (a.page, b.min.y as i64, b.min.x as i64)
}

fn cross(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    (b - a).x * (c - b).y - (b - a).y * (c - b).x
}

/// Whether every turn of the closed outline goes the same way.
fn convex(pts: &[Pos2]) -> bool {
    let n = pts.len();
    let mut sign = 0.0f32;
    for i in 0..n {
        let c = cross(pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
        if c.abs() > 1e-3 {
            if sign != 0.0 && c.signum() != sign {
                return false;
            }
            sign = c.signum();
        }
    }
    true
}

/// `annot::triangulate_within`, held to `annot::SCREEN_TRIANGLES` of work, so
/// no outline (a team tool's or a document's) can stall the screen; one that
/// needs more isn't filled.
fn triangulate(pts: &[Pos2]) -> Option<Vec<[usize; 3]>> {
    annot::triangulate_within(pts, annot::SCREEN_TRIANGLES).0
}

type Triangles = std::rc::Rc<Vec<[usize; 3]>>;

/// `triangulate` remembered by outline, so a filled cloud or polygon isn't
/// re-triangulated every frame (the triangles don't change with pan or zoom):
/// by its exact points, else by shape wherever it sits (points within a
/// hundredth of a point of it, measured from its first point, as moving a
/// markup rounds its points a little differently), so moving one or placing a
/// tool doesn't cut it into triangles again.
fn cached_triangles(pts: &[Pos2]) -> Option<Triangles> {
    use std::cell::RefCell;
    // Two generations of each map: once the newer passes `KEEP`, it becomes the
    // older and the older is dropped; what's still drawn moves back up when
    // it's next asked for. So a frame of up to `KEEP` outlines is never cut up
    // again, however many there are (clearing it all at once had a frame of
    // more than that cut every outline into triangles again, every frame).
    const KEEP: usize = 8192;
    // And no more than this many points of outlines in a generation (memory).
    const KEEP_POINTS: usize = 1 << 20;
    type Shapes = HashMap<(usize, i64, i64), Vec<(Vec<Pos2>, Option<Triangles>)>>;
    #[derive(Default)]
    struct Cache {
        exact: [HashMap<u64, Option<Triangles>>; 2],
        // By point count and size (to a point), the outlines from their first point.
        shapes: [Shapes; 2],
        kept: usize,
        kept_points: usize,
    }
    thread_local! {
        static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    }
    // (`sidecar::fnv` of the points' bytes, without gathering them first.)
    let mut key: u64 = 0xcbf29ce484222325;
    for p in pts {
        for b in p.x.to_bits().to_le_bytes().into_iter().chain(p.y.to_bits().to_le_bytes()) {
            key = (key ^ b as u64).wrapping_mul(0x100000001b3);
        }
    }
    CACHE.with(|c| {
        let c = &mut *c.borrow_mut();
        if let Some(t) = c.exact[0].get(&key) {
            return t.clone();
        }
        if c.exact[0].len() >= KEEP {
            c.exact[1] = std::mem::take(&mut c.exact[0]);
        }
        if let Some(t) = c.exact[1].remove(&key) {
            c.exact[0].insert(key, t.clone());
            return t;
        }
        if c.kept >= KEEP || c.kept_points >= KEEP_POINTS {
            c.shapes[1] = std::mem::take(&mut c.shapes[0]);
            (c.kept, c.kept_points) = (0, 0);
        }
        let o = pts.first().copied().unwrap_or(Pos2::ZERO);
        let rel: Vec<Pos2> = pts.iter().map(|p| pos2(p.x - o.x, p.y - o.y)).collect();
        let size = Rect::from_points(&rel).size();
        let bucket = (rel.len(), size.x.round() as i64, size.y.round() as i64);
        let same = |a: &[Pos2]| a.iter().zip(&rel).all(|(a, b)| (a.x - b.x).abs() <= 0.01 && (a.y - b.y).abs() <= 0.01);
        let found = c.shapes[0].get(&bucket).and_then(|v| v.iter().find(|(a, _)| same(a)).map(|(_, t)| t.clone()));
        let tris = match found {
            Some(t) => t,
            None => {
                // From the older generation (moved up), else cut into triangles now.
                let old = c.shapes[1].get_mut(&bucket).and_then(|v| v.iter().position(|(a, _)| same(a)).map(|k| v.swap_remove(k)));
                let (rel, t) = old.unwrap_or_else(|| {
                    let t = triangulate(&rel).map(std::rc::Rc::new);
                    (rel, t)
                });
                c.kept_points += rel.len();
                c.shapes[0].entry(bucket).or_default().push((rel, t.clone()));
                c.kept += 1;
                t
            }
        };
        c.exact[0].insert(key, tris.clone());
        tris
    })
}

/// The point on the way from `from` (on the page) to `to` where it leaves
/// `bounds`, or `to` if it stays inside.
fn clip_along(from: Pos2, to: Pos2, bounds: Rect) -> Pos2 {
    let from = bounds.clamp(from);
    let d = to - from;
    let mut t: f32 = 1.0;
    for (dv, lo, hi, f) in [(d.x, bounds.min.x, bounds.max.x, from.x), (d.y, bounds.min.y, bounds.max.y, from.y)] {
        if dv > 0.0 {
            t = t.min((hi - f) / dv);
        } else if dv < 0.0 {
            t = t.min((lo - f) / dv);
        }
    }
    from + d * t.max(0.0)
}

/// `straight`, stopped where it leaves a page of `size` (cut short along itself,
/// so it keeps its angle).
/// With Shift, a rectangle dragged from `from` to `p` is square: as big as
/// the longer side of the drag, toward `p`, kept on a page of `size`.
fn square_on(size: Vec2, from: Pos2, p: Pos2) -> Pos2 {
    let d = p - from;
    let room = |v: f32, at: f32, max: f32| if v >= 0.0 { max - at } else { at };
    let side = d.x.abs().max(d.y.abs()).min(room(d.x, from.x, size.x)).min(room(d.y, from.y, size.y)).max(0.0);
    let sign = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
    from + vec2(sign(d.x) * side, sign(d.y) * side)
}

/// The tools whose drag is a rectangle, made square with Shift.
fn squares(tool: Tool) -> bool {
    matches!(tool, Tool::Rect | Tool::Ellipse | Tool::Cloud | Tool::Highlight | Tool::Area)
}

fn straight_on(size: Vec2, from: Pos2, p: Pos2) -> Pos2 {
    clip_along(from, straight(from, p), Rect::from_min_size(Pos2::ZERO, size))
}

/// `p` brought round to the nearest of across, up and down, or a 45° diagonal
/// from `from` (Shift while drawing, measuring or moving).
fn straight(from: Pos2, p: Pos2) -> Pos2 {
    let d = p - from;
    if d == Vec2::ZERO {
        return p;
    }
    // Exactly across, up and down or at 45° (not by way of sin and cos, which
    // leave a vertical line a hair off).
    let k = ((d.y.atan2(d.x) / std::f32::consts::FRAC_PI_4).round() as i32).rem_euclid(8);
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let dir = [vec2(1.0, 0.0), vec2(h, h), vec2(0.0, 1.0), vec2(-h, h), vec2(-1.0, 0.0), vec2(-h, -h), vec2(0.0, -1.0), vec2(h, -h)][k as usize];
    let p = from + dir * d.dot(dir);
    match k {
        0 | 4 => pos2(p.x, from.y),
        2 | 6 => pos2(from.x, p.y),
        _ => p,
    }
}

/// A markup too small on screen to make out (under `below` pixels across, zoomed
/// far out or in a thumbnail) drawn as a mark of its color, and true; drawing all
/// its lines, text and hatching there would cost far more and show nothing more.
fn speck(painter: &Painter, origin: Pos2, z: f32, a: &Annot, g: &annot::Geom, below: f32) -> bool {
    let size = g.bounds.size() * z;
    // Pictures, and erasures (paper white, not their tool color), are drawn as they are.
    if size.x.max(size.y) >= below || matches!(a.kind, Kind::Image { .. }) || a.style.erase {
        return false;
    }
    let c = origin + g.bounds.center().to_vec2() * z;
    let alpha = if matches!(a.kind, Kind::Highlight { .. }) { 90 } else { 230 };
    painter.rect_filled(Rect::from_center_size(c, size.max(Vec2::splat(1.5))), 0.0, Color32::from_rgba_unmultiplied(a.color[0], a.color[1], a.color[2], alpha));
    true
}

/// Drops points of a screen polyline closer than half a pixel to the last one
/// kept (a cloud's or pen stroke's when zoomed out): fewer to tessellate, and
/// no visible change. The ends always stay.
fn thin(pts: Vec<Pos2>) -> Vec<Pos2> {
    if pts.len() <= 3 {
        return pts;
    }
    let last = pts[pts.len() - 1];
    let mut out = Vec::with_capacity(pts.len());
    for p in pts {
        if out.last().is_none_or(|q: &Pos2| (p - *q).length_sq() >= 0.25) {
            out.push(p);
        }
    }
    if out.last() != Some(&last) {
        if out.len() > 1 && (last - out[out.len() - 1]).length_sq() < 0.25 {
            out.pop();
        }
        out.push(last);
    }
    out
}

/// Fill of a convex outline. egui anti-aliases a fill's edge with unlimited
/// mitres too, so a sliver (say, a polygon just begun, its third point by the
/// second) would shoot out far past its corners: one with a corner sharper
/// than 30° is filled without that, its edge left to the outline drawn over it.
fn convex_fill(pts: Vec<Pos2>, color: Color32) -> Shape {
    let n = pts.len();
    let sharp = n >= 3
        && (0..n).any(|i| {
            let (a, p, b) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
            let (u, v) = ((a - p).normalized(), (b - p).normalized());
            u.dot(v) > 30.0_f32.to_radians().cos()
        });
    if !sharp {
        return Shape::convex_polygon(pts, color, Stroke::NONE);
    }
    let mut mesh = egui::Mesh::default();
    for p in &pts {
        mesh.colored_vertex(*p, color);
    }
    for i in 1..n.saturating_sub(1) {
        mesh.add_triangle(0, i as u32, i as u32 + 1);
    }
    Shape::mesh(mesh)
}

/// A stroke through screen points `pts`, its sharp corners rounded
/// (`round_corners`). Closed with only two points left, it's the line between them:
/// egui would mitre the loop's two reversals into spikes.
fn stroke_shape(pts: Vec<Pos2>, closed: bool, stroke: Stroke) -> Shape {
    let pts = round_corners(pts, closed, stroke.width);
    if closed && pts.len() > 2 {
        Shape::closed_line(pts, stroke)
    } else {
        Shape::line(pts, stroke)
    }
}

/// egui joins a stroke's segments with unlimited mitres, so a sharp corner
/// spikes far past its point. A sharp turn gets a tiny arc instead (points
/// within a pixel of the corner), which egui draws as a round join, as the
/// export does (PDF line join round). The arc takes only as many steps as a
/// stroke `width` pixels wide needs for each step's own mitre to stay within
/// a fifth of a pixel of the round join (a thin line's corner, or a cloud's
/// bumps, two or three; a rectangle's corners in the hundreds a frame were
/// eight each before).
fn round_corners(pts: Vec<Pos2>, closed: bool, width: f32) -> Vec<Pos2> {
    // Points under half a pixel apart first become one: such a stub (the
    // pointer by the point just placed) turns the line back on itself, and
    // egui mitres that reversal into a spike across the sheet.
    let mut pts = pts;
    pts.dedup_by(|b, a| (*b - *a).length_sq() < 0.25);
    while closed && pts.len() > 1 && (pts[pts.len() - 1] - pts[0]).length_sq() < 0.25 {
        pts.pop();
    }
    let n = pts.len();
    // Thin lines too: zoomed out, a 1 px line's mitre on a sliver still runs
    // many pixels past the point.
    if n < 3 {
        return pts;
    }
    // Sharper than this turn, round the corner (mitres up to about 1.3 × the half-width).
    const MAX_TURN: f32 = 80.0_f32.to_radians();
    let mut out = Vec::with_capacity(n + 8);
    for i in 0..n {
        let p = pts[i];
        let (prev, next) = match (i, closed) {
            (0, false) => (None, None),
            (_, false) if i == n - 1 => (None, None),
            _ => (Some(pts[(i + n - 1) % n]), Some(pts[(i + 1) % n])),
        };
        let (Some(a), Some(b)) = (prev, next) else {
            out.push(p);
            continue;
        };
        let (din, dout) = (p - a, b - p);
        let (lin, lout) = (din.length(), dout.length());
        if lin < 1e-3 || lout < 1e-3 {
            out.push(p);
            continue;
        }
        let (uin, uout) = (din / lin, dout / lout);
        let turn = uin.dot(uout).clamp(-1.0, 1.0).acos();
        if turn <= MAX_TURN {
            out.push(p);
            continue;
        }
        // A tiny arc round the corner, turning a few degrees at each step
        // (even a full reversal, which a curve through the corner would cusp).
        let steps = arc_steps(turn, width);
        let side = if uin.x * uout.y - uin.y * uout.x < 0.0 { -1.0 } else { 1.0 };
        let step = 0.05;
        let mut q = p - uin * (step * steps as f32 / 2.0);
        out.push(q);
        for k in 1..=steps {
            q += Vec2::angled(uin.angle() + side * turn * k as f32 / steps as f32) * step;
            out.push(q);
        }
    }
    out
}

/// Steps for `round_corners`' arc round a corner turning `turn` radians on a
/// stroke `width` pixels wide: egui mitres each step, reaching
/// (half-width) × (1 / cos(step / 2) − 1) past the round join, held here to a
/// fifth of a pixel. At least two (one step would be the corner as it was), at
/// most one per 12°.
fn arc_steps(turn: f32, width: f32) -> usize {
    const TOLERANCE: f32 = 0.2;
    let r = (width / 2.0).max(0.5);
    let step = 2.0 * (1.0 / (1.0 + TOLERANCE / r)).acos();
    let most = (turn / 12.0_f32.to_radians()).ceil().max(2.0);
    (turn / step).ceil().clamp(2.0, most) as usize
}

/// `painter`, its clip a hair taller for every other run of `BATCH` markups
/// (the `n`th being drawn). egui puts everything drawn in a row under one clip
/// and texture into one mesh; with a thousand markups or more in view that
/// mesh runs to hundreds of thousands of vertices, and growing it (copying, and
/// fresh memory each frame) cost more than tessellating it (a frame's
/// tessellation took 22–35% less once split). The renderer rounds the clip to
/// whole pixels: a thousandth of a point more moves an edge's rounding only if
/// it lies just below a half pixel, and then adds at most a row (a thousandth
/// less would drop a row wherever an edge lies on a half pixel, as often at 150%
/// scaling). So it only starts a new mesh (another draw call).
fn batch(painter: &Painter, n: usize) -> Painter {
    const BATCH: usize = 64;
    let mut p = painter.clone();
    if (n / BATCH) % 2 == 1 {
        let c = painter.clip_rect();
        p.set_clip_rect(Rect::from_min_max(c.min, c.max + vec2(0.0, 1e-3)));
    }
    p
}

/// Paints prims for a page whose top-left is at `origin` on screen, drawn at
/// `z` screen points per PDF point. `k` is the text calibration from `text_metrics`.
fn paint_prims(painter: &Painter, origin: Pos2, z: f32, prims: &[Prim], k: (f32, f32), alpha_mul: f32, images: &HashMap<String, TextureHandle>) {
    let col = |c: Rgb, a: u8| Color32::from_rgba_unmultiplied(c[0], c[1], c[2], (a as f32 * alpha_mul) as u8);
    let to = |p: Pos2| origin + p.to_vec2() * z;
    let map = |pts: &[Pos2]| pts.iter().map(|p| to(*p)).collect::<Vec<_>>();
    let min_w = if z < 0.3 { 0.7 } else { 1.0 };
    for prim in prims {
        match prim {
            Prim::Stroke { pts, width, color, .. } if pts.len() == 2 && pts[0] == pts[1] => {
                // A dot in a dotted line.
                painter.circle_filled(to(pts[0]), (width * z / 2.0).max(min_w / 2.0), col(*color, 255));
            }
            Prim::Segments { segs, offset, width, color, tile, tint } => {
                // A hatch too fine to make out at this zoom: a tint of its ink instead
                // (also far cheaper than thousands of sub-pixel lines).
                if tile * z < 4.0 {
                    if let Some((outline, alpha)) = tint {
                        let pts = map(outline);
                        let c = col(*color, *alpha);
                        if convex(&pts) {
                            painter.add(convex_fill(pts, c));
                        } else if let Some(tris) = cached_triangles(outline) {
                            let mut mesh = egui::Mesh::default();
                            for p in &pts {
                                mesh.colored_vertex(*p, c);
                            }
                            for [a, b, c] in tris.iter() {
                                mesh.add_triangle(*a as u32, *b as u32, *c as u32);
                            }
                            painter.add(Shape::mesh(mesh));
                        }
                    }
                    continue;
                }
                let w = (width * z).max(0.6);
                let c = col(*color, 255);
                let s = Stroke::new(w, c);
                let view = painter.clip_rect();
                let o = to(Pos2::ZERO + *offset);
                for [a, b] in segs.iter() {
                    let (a, b) = (o + a.to_vec2() * z, o + b.to_vec2() * z);
                    if !view.intersects(Rect::from_two_pos(a, b).expand(w)) {
                        continue;
                    }
                    if a == b {
                        painter.rect_filled(Rect::from_center_size(a, Vec2::splat(w)), 0.0, c);
                    } else {
                        painter.line_segment([a, b], s);
                    }
                }
            }
            Prim::Stroke { pts, closed, width, color } => {
                let s = Stroke::new((width * z).max(min_w), col(*color, 255));
                painter.add(stroke_shape(thin(map(pts)), *closed, s));
            }
            Prim::Fill { pts: page_pts, color, alpha, outline } => {
                let stroke = outline.map(|(c, w)| Stroke::new((w * z).max(min_w), col(c, 255))).unwrap_or(Stroke::NONE);
                let pts = map(page_pts);
                if convex(&pts) {
                    painter.add(convex_fill(pts.clone(), col(*color, *alpha)));
                    if stroke != Stroke::NONE {
                        painter.add(stroke_shape(pts, true, stroke));
                    }
                } else {
                    // An L- or U-shaped area or a cloud: egui fills convex outlines only, so fill triangles.
                    if let Some(tris) = cached_triangles(page_pts) {
                        let mut mesh = egui::Mesh::default();
                        for p in &pts {
                            mesh.colored_vertex(*p, col(*color, *alpha));
                        }
                        for [a, b, c] in tris.iter() {
                            mesh.add_triangle(*a as u32, *b as u32, *c as u32);
                        }
                        painter.add(Shape::mesh(mesh));
                    }
                    if stroke != Stroke::NONE {
                        painter.add(stroke_shape(pts, true, stroke));
                    }
                }
            }
            Prim::Text { origin: o, text, size, color, bold, italic } => {
                let fs = size * z * k.0;
                let o = to(*o);
                if fs < 3.0 {
                    // Too small to read: a gray bar where the line of text is.
                    let w = annot::text_width_b(text, *size, *bold) * z;
                    painter.line_segment([o - vec2(0.0, fs * 0.3), o + vec2(w, -fs * 0.3)], Stroke::new(fs.max(0.7), col(*color, 120)));
                    continue;
                }
                painter.text(o - vec2(0.0, k.1 * size * z), Align2::LEFT_TOP, text, FontId::new(fs, helv_styled(*bold, *italic)), col(*color, 255));
            }
            Prim::Image { rect, image } => {
                let r = Rect::from_min_max(to(rect.min), to(rect.max));
                if let Some(t) = images.get(image) {
                    painter.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE.gamma_multiply(alpha_mul));
                } else {
                    // Image file missing: a crossed box, so the gap can't be missed.
                    let s = Stroke::new(1.0, Color32::from_rgb(200, 0, 0));
                    painter.rect_stroke(r, 0.0, s, egui::StrokeKind::Inside);
                    painter.line_segment([r.left_top(), r.right_bottom()], s);
                    painter.line_segment([r.right_top(), r.left_bottom()], s);
                }
            }
        }
    }
}

/// A short sample of line type `lt` (solid when `None`) across `r`.
fn paint_line_sample(p: &Painter, r: Rect, lt: Option<&LineType>, ink: Color32, images: &HashMap<String, TextureHandle>) {
    let c = [ink.r(), ink.g(), ink.b()];
    let y = r.center().y;
    // Symbols are drawn in points; fit the tallest across the row's height.
    let z = 1.0;
    let mut prims = Vec::new();
    let path = [pos2(0.0, 0.0), pos2(r.width() / z, 0.0)];
    match lt {
        Some(lt) => patterns::pattern_prims(&mut prims, &path, false, lt, 1.0, c),
        None => prims.push(Prim::Stroke { pts: path.to_vec(), closed: false, width: 1.0, color: c }),
    }
    let p = p.with_clip_rect(r);
    paint_prims(&p, pos2(r.min.x, y), z, &prims, (1.0, 0.0), 1.0, images);
}

/// A swatch of hatch `h` filling `r`, at a size that shows its pattern.
/// A short arrow across `r` ending as `end`, drawn as markups draw it.
fn paint_end_sample(p: &Painter, r: Rect, end: annot::End, ink: Color32) {
    let k = r.height() / 18.0;
    let mut a = Annot {
        id: 0,
        page: 0,
        color: [ink.r(), ink.g(), ink.b()],
        width: 1.2,
        kind: Kind::Arrow { a: pos2(0.0, 9.0), b: pos2(r.width() / k - 3.0, 9.0) },
        wrap_w: None,
        group: None,
        info: Default::default(),
        style: Default::default(),
    };
    a.style.end = end;
    paint_prims(p, r.min, k, &a.prims(), (1.0, 0.0), 1.0, &HashMap::new());
}

/// A pattern sample in a list answers clicks like its name: outlined under the pointer.
fn sample_hover(ui: &Ui, sample: &egui::Response) {
    if sample.hovered() {
        ui.painter().rect_stroke(sample.rect, 3.0, Stroke::new(1.0, ui.visuals().widgets.hovered.bg_stroke.color), egui::StrokeKind::Inside);
    }
}

fn paint_hatch_sample(p: &Painter, r: Rect, h: &Hatch, images: &HashMap<String, TextureHandle>) {
    p.rect_filled(r, 2.0, Color32::WHITE);
    // Show about two tiles across.
    let z = r.width() / (2.0 * h.tile.x.max(1.0));
    let outline = annot::rect_pts(Rect::from_min_size(Pos2::ZERO, r.size() / z));
    let (groups, offset) = patterns::cached_hatch(&outline, h, 1.0);
    let prims: Vec<Prim> = groups.iter().map(|(w, segs)| Prim::Segments { segs: segs.clone(), offset, width: *w, color: [40, 40, 40], tile: f32::INFINITY, tint: None }).collect();
    paint_prims(&p.with_clip_rect(r), r.min, z, &prims, (1.0, 0.0), 1.0, images);
    p.rect_stroke(r, 2.0, Stroke::new(1.0, Color32::from_gray(160)), egui::StrokeKind::Inside);
}

/// Lowest fill opacity the slider sets (5%); a fill is removed with None.
const MIN_FILL_ALPHA: u8 = 13;

/// Fill colors: the markup colors, then white.
fn fill_color(i: usize) -> Rgb {
    COLORS.get(i).map_or(WHITE, |c| c.0)
}

fn fill_name(c: Rgb) -> &'static str {
    annot::color_name(c).unwrap_or("Custom")
}

/// The ring round the chosen swatch, drawn first: a pixel-aligned rounded block
/// that the swatch (`rect.shrink(2.0)`, corner radius 3) is then painted over,
/// leaving a 2 px ring whose corners round 2 px more. Filling under the swatch,
/// rather than stroking round it, leaves no anti-aliased seam or corner gap.
fn swatch_ring(ui: &Ui, rect: Rect) {
    ui.painter().rect_filled(rect, 5.0, ui.visuals().strong_text_color());
}

/// A fill swatch: the color at its opacity over a light checker, or a red slash for none.
fn paint_swatch(p: &Painter, r: Rect, fill: Option<Fill>) {
    p.rect_filled(r, 3.0, Color32::WHITE);
    match fill {
        Some(f) => {
            let h = r.height() / 2.0;
            let mut x = r.min.x;
            let mut odd = false;
            while x < r.max.x && f.alpha < 255 {
                let w = h.min(r.max.x - x);
                p.rect_filled(Rect::from_min_size(pos2(x, if odd { r.min.y } else { r.min.y + h }), vec2(w, h)), 0.0, Color32::from_gray(205));
                x += h;
                odd = !odd;
            }
            p.rect_filled(r, 3.0, Color32::from_rgba_unmultiplied(f.color[0], f.color[1], f.color[2], f.alpha));
        }
        None => {
            p.line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.5, Color32::from_rgb(220, 0, 0)));
        }
    }
}

/// The arrangement of just `pages` (indices into `layout`, ascending), and
/// the markups and scales on them, renumbered to their places there.
fn extracted(layout: &Layout, annots: &[Annot], scales: &[Scale], pages: &[usize]) -> (Layout, Vec<Annot>, Vec<Scale>) {
    let at = |p: usize| pages.iter().position(|&q| q == p);
    let kept = Layout { source: layout.source, pages: pages.iter().filter_map(|&p| layout.pages.get(p).cloned()).collect() };
    let annots = annots.iter().filter_map(|a| at(a.page).map(|page| Annot { page, ..a.clone() })).collect();
    let scales = scales.iter().filter_map(|s| at(s.page).map(|page| Scale { page, ..s.clone() })).collect();
    (kept, annots, scales)
}

/// `<name>_page 3.pdf`, `<name>_pages 3-5.pdf` or `<name>_pages 2, 4.pdf` beside the original.
fn extract_name(src: &std::path::Path, pages: &[usize]) -> PathBuf {
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
    let run = pages.windows(2).all(|w| w[1] == w[0] + 1);
    let which = match pages {
        [] => String::new(),
        [p] => format!("page {}", p + 1),
        [a, .., b] if run => format!("pages {}-{}", a + 1, b + 1),
        _ if pages.len() <= 4 => format!("pages {}", pages.iter().map(|p| (p + 1).to_string()).collect::<Vec<_>>().join(", ")),
        _ => format!("{} pages", pages.len()),
    };
    src.with_file_name(format!("{stem}_{which}.pdf"))
}

fn default_export(src: &std::path::Path, mode: ExportMode) -> PathBuf {
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
    let suffix = if mode == ExportMode::Editable { "_markup_editable" } else { "_markup" };
    src.with_file_name(format!("{stem}{suffix}.pdf"))
}

/// Default name on editable-export comments when none is set in Shortcuts:
/// $GREENLINE_AUTHOR, else the account's full name (Linux /etc/passwd), else the login name.
fn default_author() -> String {
    if let Ok(a) = std::env::var("GREENLINE_AUTHOR") {
        return a;
    }
    #[cfg(windows)]
    {
        std::env::var("USERNAME").unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        let user = std::env::var("USER").unwrap_or_default();
        std::fs::read_to_string("/etc/passwd")
            .ok()
            .and_then(|p| {
                p.lines().find(|l| l.split(':').next() == Some(user.as_str())).and_then(|l| l.split(':').nth(4)).map(|g| g.split(',').next().unwrap_or("").to_string())
            })
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(user)
    }
}

/// The note text, or a stamp's name: what the markup list and CSV show.
fn note_of(a: &Annot) -> &str {
    match &a.kind {
        _ if crate::annot::Info::takes_comment(a) && !a.info.comment.trim().is_empty() => &a.info.comment,
        Kind::Image { name, .. } => name,
        Kind::Measure { .. } => a.label(),
        _ => a.text(),
    }
}

/// The first markup id after every markup's and every accept receipt's (an
/// undone accept's id must not come back for something else).
/// Takes in the markups an opened editable export carries, if the document has
/// none yet (they'd be twice over otherwise). Returns how many came in.
/// An editable export's markups `c`, opened as a document: taken as its
/// markups if it has none of its own yet (`take_carried`), else (`sync`: it
/// has, taken from it before) what was changed in the file since merged into
/// them (`carry::merge`); either way what was taken goes in `synced`, saved
/// with the markups. Whether to save, and what to say of a merge.
#[allow(clippy::too_many_arguments)]
fn sync_carried(c: carry::Carried, sync: Option<bool>, annots: &mut Vec<Annot>, scales: &mut Vec<Scale>, next_id: &mut u64, accepted: &[String], synced: &mut Option<carry::Synced>, units: measure::Units) -> (bool, Option<String>) {
    match (sync, synced.as_ref()) {
        (Some(true), Some(base)) => {
            let Some((m, now)) = carry::merge(&c, annots, base, next_id) else { return (false, None) };
            let moved = now != *base;
            *synced = Some(now);
            // What came in measured to its scale as exported: to the document's now.
            if m.changed() {
                measure::relabel(annots, scales, units);
            }
            (m.changed() || moved, merged_note(&m, annots))
        }
        (Some(true), None) => (false, None),
        _ => {
            let ids: Vec<u64> = c.annots.iter().map(|a| a.id).collect();
            let snap = carry::Synced::of(&c, ids);
            let took = take_carried(c, annots, scales, next_id, accepted) > 0;
            if took {
                *synced = Some(snap);
            }
            (took, None)
        }
    }
}

/// What a merge of changes made to an export elsewhere took in, and the edits
/// of Greenline's it kept over changes there (Greenline's win), for the status bar.
fn merged_note(m: &carry::Merged, annots: &[Annot]) -> Option<String> {
    if m.pages_moved {
        return Some("pages were added, removed or moved in this file elsewhere, so changes made to its markups there weren't taken in".into());
    }
    if !m.changed() && m.kept.is_empty() {
        return None;
    }
    let n = |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
    let mut took = Vec::new();
    if m.taken > 0 {
        took.push(format!("{} changed", n(m.taken, "markup", "markups")));
    }
    if m.added > 0 {
        took.push(format!("{} added", m.added));
    }
    if m.removed > 0 {
        took.push(format!("{} deleted", m.removed));
    }
    if m.replies > 0 {
        took.push(n(m.replies, "reply", "replies"));
    }
    let mut said = if took.is_empty() { String::new() } else { format!("took in changes made to this file elsewhere ({})", took.join(", ")) };
    if !m.kept.is_empty() {
        let named: Vec<String> = m.kept.iter().map(|id| annots.iter().find(|a| a.id == *id).map_or_else(|| "one you deleted".to_string(), |a| format!("{} on p. {}", a.kind_name(), a.page + 1))).collect();
        if !said.is_empty() {
            said.push_str("; ");
        }
        said.push_str(&format!("kept your edits where they were changed there too: {}", named.join(", ")));
    }
    Some(said)
}

fn take_carried(c: carry::Carried, annots: &mut Vec<Annot>, scales: &mut Vec<Scale>, next_id: &mut u64, accepted: &[String]) -> usize {
    if !annots.is_empty() || !scales.is_empty() || c.annots.is_empty() && c.scales.is_empty() {
        return 0;
    }
    *annots = c.annots;
    adopt(annots);
    *scales = c.scales;
    *next_id = first_free_id(annots, accepted);
    annots.len().max(1)
}

/// Markups as opened, taken as they are: only what's made or changed since is stamped.
fn adopt(annots: &mut [Annot]) {
    for a in annots {
        crate::annot::Info::stamp(a, "", 0, true);
    }
}

fn first_free_id(annots: &[Annot], accepted: &[String]) -> u64 {
    let receipts = accepted.iter().filter_map(|k| k.rsplit_once(':').and_then(|(_, n)| n.parse::<u64>().ok()));
    annots.iter().map(|a| a.id).chain(receipts).max().map_or(1, |m| m + 1)
}

/// Text size of a note, or of a measurement's value label.
fn label_size(a: &Annot) -> Option<f32> {
    match &a.kind {
        Kind::Measure { size, .. } => Some(*size),
        _ => a.text_size(),
    }
}

fn text_of(a: &Annot) -> &str {
    match &a.kind {
        Kind::Callout { text, .. } | Kind::Text { text, .. } => text,
        _ => "",
    }
}

/// A note's text for the editor, each stretch in its own face and underlined where it is,
/// with the words at `bad` (character ranges) underlined in red: misspelled.
fn note_job_checked(text: &str, fmts: &[annot::Fmt], size: f32, color: Color32, wrap: f32, bad: &[std::ops::Range<usize>]) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap;
    let mut start = 0;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let is_bad = |j: usize| bad.iter().any(|r| r.contains(&j));
    while start < chars.len() {
        let f = fmts.get(start).copied().unwrap_or_default();
        let b = is_bad(start);
        let end = (start..chars.len()).find(|&j| fmts.get(j).copied().unwrap_or_default() != f || is_bad(j) != b).unwrap_or(chars.len());
        let (b0, b1) = (chars[start].0, chars.get(end).map_or(text.len(), |c| c.0));
        let underline = if b {
            Stroke::new((size * 0.08).max(1.5), Color32::from_rgb(220, 30, 30))
        } else if f.underline {
            Stroke::new((size * 0.06).max(1.0), color)
        } else {
            Stroke::NONE
        };
        job.append(&text[b0..b1], 0.0, egui::TextFormat { font_id: FontId::new(size, helv_styled(f.bold, f.italic)), color, underline, ..Default::default() });
        start = end;
    }
    if text.is_empty() {
        // An empty note still needs a line's height for the cursor.
        job.append("", 0.0, egui::TextFormat { font_id: FontId::new(size, helv()), color, ..Default::default() });
    }
    job
}

fn helv() -> FontFamily {
    FontFamily::Name("helv".into())
}

/// Markup text family for a style: the styled face where the system has one,
/// falling back to the plain family.
fn helv_styled(bold: bool, italic: bool) -> FontFamily {
    match (bold, italic) {
        (false, false) => helv(),
        (true, false) => FontFamily::Name("helv-b".into()),
        (false, true) => FontFamily::Name("helv-i".into()),
        (true, true) => FontFamily::Name("helv-bi".into()),
    }
}

/// Markup text in the same fonts and order export uses (Liberation Sans, then
/// the Noto fallbacks in `fonts`), so what's on screen is what gets embedded.
/// UI text is Montserrat (`theme`).
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut family = Vec::new();
    for (i, face) in crate::fonts::faces().iter().enumerate() {
        let name = format!("sys{i}");
        fonts.font_data.insert(name.clone(), std::sync::Arc::new(egui::FontData::from_owned(face.data().to_vec())));
        family.push(name);
    }
    family.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    for (b, i) in [(true, false), (false, true), (true, true)] {
        let mut styled = Vec::new();
        if let Some(face) = crate::fonts::styled(b, i) {
            let name = format!("styled-{b}-{i}");
            fonts.font_data.insert(name.clone(), std::sync::Arc::new(egui::FontData::from_owned(face.data().to_vec())));
            styled.push(name);
        }
        styled.extend(family.iter().cloned());
        fonts.families.insert(helv_styled(b, i), styled);
    }
    fonts.families.insert(helv(), family);
    crate::theme::add_font(&mut fonts);
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One 600×800 page drawn at 100% with its top-left at the canvas origin,
    /// so screen points equal page points.
    fn app() -> App {
        let mut app = App::with(None, String::new(), sidecar::Prefs::default());
        app.pages = vec![vec2(600.0, 800.0)];
        app.page_y = vec![0.0];
        app.doc_w = 600.0;
        app.canvas = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1000.0));
        app.set_tool(Tool::Select);
        app
    }

    fn rect(app: &mut App, x: f32, y: f32) -> u64 {
        app.add(0, Kind::Rect { rect: Rect::from_min_size(pos2(x, y), vec2(100.0, 100.0)) })
    }

    /// Alt+Enter opens the properties beside the selection; what's typed goes on the
    /// markups as one undo step (not on locked ones, not a note's comment), changes
    /// their modified date, and Pin keeps them open as a pane.
    #[test]
    fn properties_are_typed_in_beside_the_selection() {
        let (mut app, _dir) = reviewing("properties");
        app.prefs.author = "Matt".into();
        let a = rect(&mut app, 10.0, 10.0);
        let b = rect(&mut app, 200.0, 10.0);
        let n = app.add(0, Kind::Text { pos: pos2(10.0, 300.0), box_w: 200.0, text: "Note".into(), size: 12.0 });
        app.changed();
        app.save_sidecar();
        let ctx = egui::Context::default();
        let frame = |app: &mut App, events: Vec<egui::Event>| {
            let events = if matches!(events.first(), Some(egui::Event::ModifiersChanged(_))) { events } else { [vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)], events].concat() };
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| {
                app.shortcuts(ui.ctx());
                app.info_popover(ui.ctx());
            })
            .textures_delta.clear();
        };
        let alt_enter = || vec![egui::Event::ModifiersChanged(egui::Modifiers::ALT), egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::ALT }];
        // Nothing selected: nothing opens.
        frame(&mut app, alt_enter());
        assert!(app.info_pop.is_none());
        app.selected = vec![a, b];
        frame(&mut app, alt_enter());
        let pop = app.info_pop.as_mut().expect("open");
        assert_eq!((pop.ids.clone(), pop.author.as_str()), (vec![a, b], "Matt"));
        pop.subject = "Flashing".into();
        pop.comment = "Lap 4\" min".into();
        pop.edited = [true, true, false];
        let steps = app.undo.len();
        frame(&mut app, vec![]);
        app.commit_info();
        assert_eq!(app.undo.len(), steps + 1, "one undo step");
        let info = |app: &App, id: u64| app.find(id).unwrap().info.clone();
        assert_eq!((info(&app, a).subject.as_str(), info(&app, b).comment.as_str()), ("Flashing", "Lap 4\" min"));
        // Saved: changed, by the same author.
        app.save_sidecar();
        assert!(info(&app, a).modified.is_some() && info(&app, a).author == "Matt");
        app.undo();
        assert_eq!(info(&app, a).subject, "");
        assert_eq!(app.info_pop.as_ref().unwrap().subject, "", "the fields follow the undo");
        // A note's text is its comment; a locked markup is left alone.
        app.selected = vec![b];
        app.toggle_lock();
        app.selected = vec![a, b, n];
        frame(&mut app, vec![]);
        let pop = app.info_pop.as_mut().unwrap();
        assert_eq!(pop.ids, vec![a, b, n]);
        pop.comment = "x".into();
        pop.subject = "Roof".into();
        pop.edited = [true, true, false];
        app.commit_info();
        assert_eq!((info(&app, a).subject.as_str(), info(&app, a).comment.as_str()), ("Roof", "x"));
        assert_eq!(info(&app, b).subject, "", "locked");
        assert_eq!((info(&app, n).subject.as_str(), info(&app, n).comment.as_str()), ("Roof", ""));
        // Escape closes it; the selection stays.
        frame(&mut app, vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
        assert!(app.info_pop.is_none());
        assert_eq!(app.selected.len(), 3);
        // Pinned: open with nothing selected, and kept in prefs.
        app.set_props_pinned(true);
        app.selected.clear();
        frame(&mut app, vec![]);
        assert!(app.info_pop.is_some() && app.prefs.props_pinned && app.prefs_dirty);
        frame(&mut app, alt_enter());
        assert!(app.info_pop.is_none() && !app.prefs.props_pinned);
        // A name typed in before the first save stays.
        let c = rect(&mut app, 400.0, 10.0);
        app.selected = vec![c];
        app.open_info();
        let pop = app.info_pop.as_mut().unwrap();
        pop.author = "Derrick".into();
        pop.edited = [false, false, true];
        app.close_info();
        app.save_sidecar();
        assert_eq!(info(&app, c).author, "Derrick");
        // A field the markups differ in, typed in and emptied again, keeps each one's.
        app.selected = vec![a, c];
        app.open_info();
        let pop = app.info_pop.as_mut().unwrap();
        assert_eq!(pop.author, "", "Matt and Derrick");
        pop.edited = [false, false, true];
        app.close_info();
        assert_eq!((info(&app, a).author.as_str(), info(&app, c).author.as_str()), ("Matt", "Derrick"));
        // What was typed for another document's markups (same ids) isn't put on these.
        app.open_info();
        let pop = app.info_pop.as_mut().unwrap();
        pop.subject = "Elsewhere".into();
        pop.edited = [true, false, false];
        pop.generation += 1;
        app.commit_info();
        assert_eq!(info(&app, a).subject, "Roof");
        // While a properties field has the keyboard, Enter and Esc are its own.
        app.close_info();
        app.selected = vec![n];
        app.info_keys = true;
        ctx.run_ui(egui::RawInput { events: vec![egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }], ..Default::default() }, |ui| app.shortcuts(ui.ctx())).textures_delta.clear();
        assert!(app.editing.is_none(), "the note isn't opened for typing");
    }

    /// Replies go under a markup (a locked one too) by you, now, as an undo step; they
    /// don't make the markup changed, aren't copied with it, and show in the list and CSV.
    /// Set as default: a markup's look is its tool's from then on, after a restart too.
    #[test]
    fn changed_keys_run_their_commands_and_free_the_old_ones() {
        use crate::keys::Chord;
        let mut app = app();
        app.pages.push(vec2(600.0, 800.0));
        app.page_y.push(820.0);
        let a = app.add(0, Kind::Rect { rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(20.0, 20.0)) });
        app.selected = vec![a];
        let ctx = egui::Context::default();
        let press = |app: &mut App, c: &str| {
            let c = Chord::parse(c).unwrap();
            let modifiers = egui::Modifiers { ctrl: c.ctrl, command: c.ctrl, shift: c.shift, alt: c.alt, ..Default::default() };
            let mut events = vec![egui::Event::ModifiersChanged(modifiers), egui::Event::Key { key: c.key, physical_key: None, pressed: true, repeat: false, modifiers }];
            app.capture_key(&mut events);
            let input = egui::RawInput { events, ..Default::default() };
            ctx.run_ui(input, |ui| app.shortcuts(ui.ctx())).textures_delta.clear();
        };
        let locked = |app: &App| app.find(a).unwrap().style.locked;
        press(&mut app, "Ctrl+L");
        assert!(locked(&app), "its own key");
        // Given another key, pressed in Settings.
        app.capturing = Some(Action::Lock);
        app.keys_shown = true;
        press(&mut app, "Ctrl+Shift+L");
        assert!(app.capturing.is_none() && locked(&app), "the key pressed to give it isn't run");
        assert_eq!(app.action_key(Action::Lock), "Ctrl+Shift+L");
        press(&mut app, "Ctrl+L");
        assert!(locked(&app), "the old key does nothing now");
        press(&mut app, "Ctrl+Shift+L");
        assert!(!locked(&app), "the new one runs it");
        assert_eq!(app.live("Ctrl+L"), "Ctrl+Shift+L", "menus show the new key");
        // A key another command had: taken from it.
        app.set_key(Action::Lock, Chord::parse("K"));
        assert_eq!(app.action_key(Action::Cloud), "", "the cloud tool has no key now");
        press(&mut app, "K");
        assert!(locked(&app) && app.tool != Tool::Cloud, "K locks, and picks no tool");
        // Keys Greenline keeps, and Esc while pressing one, leave it as it was.
        app.set_key(Action::Lock, Chord::parse("Ctrl+C"));
        assert_eq!(app.action_key(Action::Lock), "K");
        app.capturing = Some(Action::Lock);
        app.keys_shown = true;
        press(&mut app, "Esc");
        assert_eq!(app.action_key(Action::Lock), "K");
        // Put back: its own key again, and the cloud's K back with it.
        app.set_key(Action::Lock, crate::keys::default_chord(Action::Lock));
        app.set_key(Action::Cloud, crate::keys::default_chord(Action::Cloud));
        assert!(app.prefs.keys.is_empty(), "{:?}", app.prefs.keys);
        // Kept with the preferences, and read back leniently.
        app.set_key(Action::Notify, Chord::parse("Ctrl+Shift+M"));
        let json = serde_json::to_string(&app.prefs).unwrap();
        let back: sidecar::Prefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back.keys, app.prefs.keys);
        let odd: sidecar::Prefs = serde_json::from_str(r#"{"keys": {"Lock": "Ctrl+C", "Nothing": "K", "Notify": "Hyper+Q", "Snap": ""}}"#).unwrap();
        assert_eq!(odd.keys.len(), 1, "only a command it knows, given a key it can take: {:?}", odd.keys);
        app.prefs.keys.clear();
        // Every command's own key can be put back, kept ones too (Alt+Enter).
        for a in Action::ALL {
            let own = crate::keys::default_chord(a);
            app.set_key(a, None);
            app.set_key(a, own);
            assert_eq!(crate::keys::chord(&app.prefs.keys, a), own, "{a:?}");
            assert!(app.prefs.keys.is_empty(), "{a:?}: {:?}", app.prefs.keys);
        }
        // A key pressed for a command while Settings isn't showing: nothing's being given one.
        app.capturing = Some(Action::Lock);
        app.keys_shown = false;
        let mut events = vec![egui::Event::Key { key: Key::K, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
        app.capture_key(&mut events);
        assert!(app.capturing.is_none() && events.len() == 1 && app.prefs.keys.is_empty(), "K goes on to pick the cloud tool");
        // V's press taken (Select given another key): its release, a frame later, pastes nothing.
        app.set_key(Action::Select, Chord::parse("Shift+F9"));
        let v = |pressed: bool| egui::Event::Key { key: Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let mut events = vec![v(true)];
        app.capture_key(&mut events);
        ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.shortcuts(ui.ctx())).textures_delta.clear();
        let mut events = vec![v(false)];
        app.capture_key(&mut events);
        assert!(events.is_empty(), "its release is dropped");
        ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.shortcuts(ui.ctx())).textures_delta.clear();
        assert_eq!(app.pictures_in_flight, 0, "no picture pasted");
        // In the overview, keys are the overview's own: a changed Delete key deletes no markup there.
        app.set_key(Action::Delete, Chord::parse("Ctrl+Shift+M"));
        app.selected = vec![a];
        app.overview = true;
        press(&mut app, "Ctrl+Shift+M");
        assert!(app.find(a).is_some());
        // There a changed key stands in for its command's own: the overview's own key closes it, the old one doesn't.
        app.overview = false;
        app.set_key(Action::Overview, Chord::parse("Shift+F9"));
        press(&mut app, "Shift+F9");
        assert!(app.overview, "opened");
        press(&mut app, "O");
        assert!(app.overview, "the old key does nothing there");
        press(&mut app, "Shift+F9");
        assert!(!app.overview, "and closed again by its new one");
        // A key freed in the overview does nothing there: Ctrl+D, given to turning pages, copies no markup.
        app.set_key(Action::RotateClockwise, Chord::parse("Ctrl+D"));
        app.overview = true;
        let n = app.annots.len();
        press(&mut app, "Ctrl+D");
        assert_eq!(app.annots.len(), n);
        // A stand-in's modifiers last only while it's read: F9 standing in for Ctrl+L leaves no Ctrl held.
        app.set_key(Action::Lock, Chord::parse("F9"));
        app.swallowed.clear(); // (the releases the presses above never sent)
        let before = locked(&app);
        let mut events = vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE), egui::Event::Key { key: Key::F9, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
        app.capture_key(&mut events);
        ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.shortcuts(ui.ctx())).textures_delta.clear();
        assert_ne!(locked(&app), before, "F9 does what Ctrl+L does there");
        assert!(!ctx.input(|i| i.modifiers.ctrl), "and Ctrl isn't left held");
        // Its release comes up as its own key's.
        let mut events = vec![egui::Event::Key { key: Key::F9, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }];
        app.capture_key(&mut events);
        assert!(matches!(events[..], [egui::Event::Key { key: Key::L, pressed: false, .. }]), "{events:?}");
        assert!(!app.stood.iter().any(|(k, _)| *k == Key::F9));
        // A key whose release was lost while the window was away isn't waited for after.
        app.swallowed.insert(Key::V);
        let mut events = vec![egui::Event::WindowFocused(false)];
        app.capture_key(&mut events);
        assert!(app.swallowed.is_empty());
    }

    /// A new document from a template is copied off the UI thread, then opened;
    /// a copy that fails leaves nothing behind.
    #[test]
    fn a_template_is_copied_on_a_thread() {
        let dir = std::env::temp_dir().join(format!("greenline-template-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let template = dir.join("template.pdf");
        std::fs::write(&template, b"%PDF-1.7 template").unwrap();
        let ctx = egui::Context::default();
        let mut app = app();
        let wait = |app: &mut App| {
            for _ in 0..500 {
                app.poll_copying(&ctx);
                if app.copying.is_none() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("still copying");
        };
        // One asked for while another's on its way takes its place: the first isn't put in place.
        let first = dir.join("first.pdf");
        assert!(copy_new(&template, &first, &std::sync::atomic::AtomicBool::new(true)).is_err());
        assert!(!first.exists());
        let new = dir.join("new.pdf");
        app.create_from(first.clone(), first.clone(), &template);
        app.create_from(new.clone(), new.clone(), &template);
        assert!(app.copying.is_some());
        wait(&mut app);
        assert_eq!(std::fs::read(&new).unwrap(), b"%PDF-1.7 template");
        let bad = dir.join("bad.pdf");
        app.create_from(bad.clone(), bad.clone(), &dir.join("missing.pdf"));
        wait(&mut app);
        assert!(app.status.contains("Could not create the document"), "{}", app.status);
        assert!(!bad.exists());
        // Something put at the name meanwhile is neither written over nor taken away.
        let taken = dir.join("taken.pdf");
        std::fs::write(&taken, b"someone else's").unwrap();
        assert!(copy_new(&template, &taken, &Default::default()).is_err());
        assert_eq!(std::fs::read(&taken).unwrap(), b"someone else's");
        // And nothing of the copy is left beside it.
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(".taken.pdf") && n.ends_with(".part")).collect();
        assert!(left.is_empty(), "{left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Markups saved for a PDF since gone don't take its name for good: New says
    /// what's there and starts without them, setting them aside, and puts them
    /// back if the document isn't made. A file at the name is never replaced.
    #[test]
    fn a_new_document_can_take_the_name_of_one_thats_gone() {
        let dir = std::env::temp_dir().join(format!("greenline-leftover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dunce::canonicalize(&dir).unwrap();
        let template = dir.join("template.pdf");
        std::fs::write(&template, b"%PDF-1.7 template").unwrap();
        let new = dir.join("test.pdf");
        let (file, props) = (sidecar::file_for(&new), proposals::file_for(&new));
        let aside = || -> Vec<PathBuf> {
            let stem = file.file_stem().unwrap().to_string_lossy().into_owned();
            std::fs::read_dir(sidecar::dir()).unwrap().flatten().map(|e| e.path()).filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(&stem) && p.to_string_lossy().contains(".before-new-")).collect()
        };
        let ctx = egui::Context::default();
        let mut app = app();
        let wait = |app: &mut App| {
            for _ in 0..500 {
                app.poll_copying(&ctx);
                if app.copying.is_none() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("still copying");
        };
        rect(&mut app, 10.0, 10.0);
        rect(&mut app, 200.0, 10.0);
        let save = |annots: &[Annot]| sidecar::save_file(&file, &new, annots, &[], &[], None, &Default::default(), None).unwrap();
        save(&app.annots);
        std::fs::write(&props, serde_json::to_vec(&Proposals::default()).unwrap()).unwrap();
        let old = std::fs::read(&file).unwrap();

        // Asked about, nothing made; Escape leaves it all as it was.
        app.picked(Pick::NewFrom(template.clone()), vec![dir.join("test")]);
        assert_eq!(app.leftover.as_ref().unwrap().what, "2 markups");
        assert!(app.copying.is_none());
        let key = |app: &mut App, k: Key| {
            let events = vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| {
                app.shortcuts(ui.ctx());
                app.leftover_window(ui.ctx());
            }).textures_delta.clear();
        };
        key(&mut app, Key::Escape);
        assert!(app.leftover.is_none() && app.copying.is_none());
        assert_eq!(std::fs::read(&file).unwrap(), old);

        // The document can't be made: its markups are put back.
        app.picked(Pick::NewFrom(dir.join("missing.pdf")), vec![new.clone()]);
        key(&mut app, Key::Enter);
        wait(&mut app);
        assert!(app.status.contains("Could not create"), "{}", app.status);
        assert_eq!(std::fs::read(&file).unwrap(), old);
        assert!(props.exists() && aside().is_empty());

        // Started fresh (asked for twice over: the second takes the first's place).
        app.picked(Pick::NewFrom(template.clone()), vec![new.clone()]);
        key(&mut app, Key::Enter);
        app.create_from(new.clone(), new.clone(), &template);
        wait(&mut app);
        assert!(new.exists() && !file.exists() && !props.exists());
        assert_eq!(aside().len(), 2);
        assert!(aside().iter().any(|p| std::fs::read(p).unwrap() == old), "kept as it was");

        // Now there's a file: refused, and the message says that alone.
        app.picked(Pick::NewFrom(template.clone()), vec![new.clone()]);
        assert!(app.leftover.is_none() && app.copying.is_none());
        assert!(app.status.starts_with("There's already a test.pdf in greenline-leftover-"), "{}", app.status);

        // Closed with the copy made but not opened yet: the old markups don't go onto it.
        std::fs::remove_file(&new).unwrap();
        save(&app.annots);
        app.picked(Pick::NewFrom(template.clone()), vec![new.clone()]);
        app.start_fresh();
        for _ in 0..500 {
            if new.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        app.settle_new();
        assert!(new.exists() && !file.exists() && app.copying.is_none());
        // A blank one: put back if it wasn't written, not if it was.
        for made in [false, true] {
            let _ = std::fs::remove_file(&new);
            save(&app.annots);
            app.creating = Some((new.clone(), sidecar::Claim::take(&new).unwrap().unwrap()));
            assert!(!file.exists());
            if made {
                std::fs::write(&new, b"%PDF-1.7").unwrap();
            }
            app.settle_new();
            assert_eq!(file.exists(), !made);
        }

        // Open in another tab, its file gone: that tab still saves there.
        std::fs::remove_file(&new).unwrap();
        app.path = Some(new.clone());
        let parked = app.park();
        app.tabs.push(Tab { parked: Some(parked), ..Default::default() });
        app.path = None;
        app.picked(Pick::NewFrom(template.clone()), vec![new.clone()]);
        assert!(app.leftover.is_none() && app.copying.is_none());
        assert!(app.status.contains("open in another tab"), "{}", app.status);
        app.tabs.pop();
        std::fs::write(&new, b"").unwrap();

        // A markups file with nothing in it isn't worth a question.
        std::fs::remove_file(&new).unwrap();
        save(&[]);
        app.picked(Pick::NewFrom(template.clone()), vec![new.clone()]);
        assert!(app.leftover.is_none() && app.copying.is_some());
        wait(&mut app);
        assert!(new.exists() && !file.exists());
        for p in aside() {
            let _ = std::fs::remove_file(p);
        }
        let _ = std::fs::remove_file(file.with_extension("lock"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn counting_tools_number_what_they_place() {
        let mut app = app();
        let dir = std::env::temp_dir().join(format!("greenline-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        app.chest.path = Some(dir.join("tools.json"));
        app.pages.push(vec2(600.0, 800.0));
        app.page_y.push(820.0);
        app.pages.push(vec2(600.0, 800.0));
        app.page_y.push(820.0 * 2.0);
        let a = app.add(0, Kind::Ellipse { rect: Rect::from_min_size(pos2(100.0, 100.0), vec2(20.0, 20.0)) });
        let b = app.add(0, Kind::Text { pos: pos2(125.0, 100.0), box_w: 60.0, text: "Test {n}".into(), size: 10.0 });
        app.find_mut(a).unwrap().info.subject = "Test cut".into();
        app.selected = vec![a, b];
        app.save_tool();
        app.renaming_tool = None;
        let mut t = app.chest.tools[0].clone();
        assert!(!t.id.is_empty());
        t.count = Some(annot::CountSet { sequence: true, prefix: "T-".into(), ..Default::default() });
        app.chest.tools[0] = t.clone();
        app.annots.clear();
        app.start_placing(Place::Tool(t.clone()));
        for (page, at) in [(0, pos2(300.0, 300.0)), (0, pos2(100.0, 100.0)), (1, pos2(200.0, 200.0))] {
            app.place(page, at, at);
            assert!(app.placing.is_some(), "counting goes on");
        }
        let mark = |app: &App, page: usize, at: Pos2| {
            let a: Vec<&Annot> = app.annots.iter().filter(|a| a.page == page && a.bounds().expand(30.0).contains(at)).collect();
            (a.iter().map(|a| a.info.count.as_ref().unwrap().n).collect::<Vec<_>>(), a.iter().map(|a| a.info.subject.clone()).collect::<Vec<_>>(), a.iter().map(|a| a.text().to_string()).collect::<Vec<_>>())
        };
        let (n, subj, text) = mark(&app, 0, pos2(300.0, 300.0));
        assert_eq!(n, vec![1, 1], "one placing, one number");
        assert_eq!(subj, vec!["Test cut T-1".to_string(), "T-1".to_string()]);
        assert!(text.contains(&"Test T-1".to_string()));
        assert_eq!(mark(&app, 1, pos2(200.0, 200.0)).0, vec![3, 3], "counted across pages");
        assert_eq!(app.count_of(&t.id, 0), (2, 3), "a group counts once");
        assert!(app.annots.iter().all(|a| a.group.is_some()));
        assert!(app.count_status().unwrap().contains("next T-4"));
        // Reading order: the one placed second (higher up) becomes 1.
        app.selected.clear();
        app.renumber();
        assert_eq!(mark(&app, 0, pos2(100.0, 100.0)).0, vec![1, 1]);
        assert_eq!(mark(&app, 0, pos2(300.0, 300.0)).2.iter().filter(|t| t.as_str() == "Test T-2").count(), 1);
        // Words changed by hand stay as they are.
        let k = app.annots.iter().position(|a| a.page == 1 && !a.text().is_empty()).unwrap();
        app.annots[k].kind = Kind::Text { pos: pos2(200.0, 200.0), box_w: 60.0, text: "Moved here".into(), size: 10.0 };
        let gone: Vec<u64> = app.annots.iter().filter(|a| a.page == 0 && a.info.count.as_ref().unwrap().n == 1).map(|a| a.id).collect();
        app.annots.retain(|a| !gone.contains(&a.id));
        app.renumber();
        assert_eq!(mark(&app, 1, pos2(200.0, 200.0)).0, vec![2, 2]);
        assert!(app.annots.iter().any(|a| a.text() == "Moved here"));
        app.undo();
        assert_eq!(mark(&app, 1, pos2(200.0, 200.0)).0, vec![3, 3], "one undo step");
        // Copies are marks of their own: pasted, copied to a page, or pasted back after cutting and undoing.
        let before = app.count_of(&t.id, 0).1;
        app.selected = app.annots.iter().filter(|a| a.page == 0).map(|a| a.id).take(2).collect();
        let lead_page = app.lead().unwrap().page;
        app.copy_selection_to(&[1]);
        app.copy_selection_to(&[1]);
        assert_eq!(app.count_of(&t.id, 0).1, before + 2, "copied to a page twice: two more (page {lead_page})");
        let ctx = egui::Context::default();
        app.selected = app.annots.iter().filter(|a| a.page == 0).map(|a| a.id).take(2).collect();
        let n0 = app.count_of(&t.id, 0).1;
        app.copy_selection(&ctx, true);
        assert_eq!(app.count_of(&t.id, 0).1, n0 - 1, "cut");
        app.undo();
        let text = app.clip.as_ref().unwrap().0.clone();
        app.paste(text, None);
        assert_eq!(app.count_of(&t.id, 0).1, n0 + 1, "back after an undo, and pasted: two marks");
        // Part of a mark cut and pasted back stays part of it.
        let piece = app.annots.iter().find(|a| a.page == 0).unwrap();
        let (piece, of) = (piece.id, piece.info.count.as_ref().unwrap().mark);
        let n1 = app.count_of(&t.id, 0).1;
        app.selected = vec![piece];
        app.copy_selection(&ctx, true);
        assert_eq!(app.count_of(&t.id, 0).1, n1, "the rest still counts");
        let text = app.clip.as_ref().unwrap().0.clone();
        app.paste(text, None);
        assert_eq!(app.count_of(&t.id, 0).1, n1, "one mark still");
        assert_eq!(app.annots.last().unwrap().info.count.as_ref().unwrap().mark, of);
        // That paste undone and made again: moved again, still part of it.
        app.undo();
        assert_eq!(app.count_of(&t.id, 0).1, n1, "the rest still counts");
        let text = app.clip.as_ref().unwrap().0.clone();
        app.paste(text.clone(), None);
        assert_eq!(app.count_of(&t.id, 0).1, n1, "one mark still, after an undone paste");
        assert_eq!(app.annots.last().unwrap().info.count.as_ref().unwrap().mark, of);
        // Pasted once more while that one's here: a copy, a mark of its own.
        app.paste(text.clone(), None);
        assert_eq!(app.count_of(&t.id, 0).1, n1 + 1, "a copy");
        app.undo();
        // A paste deleted, pasted again, and the deletion undone: what's pasted after is a copy.
        let first = app.annots.last().unwrap().id;
        app.selected = vec![first];
        app.delete_selected();
        app.paste(text.clone(), None);
        assert_eq!(app.count_of(&t.id, 0).1, n1, "moved again once deleted");
        app.undo();
        app.undo();
        assert!(app.find(first).is_some());
        app.paste(text.clone(), None);
        assert_eq!(app.count_of(&t.id, 0).1, n1 + 1, "the first paste is back: a copy");
        app.undo();
        // Into another document, once pasted in this one: a copy (that one can't look in this).
        app.markups_file = Some(dir.join("other.json"));
        app.paste(text, None);
        assert_ne!(app.annots.last().unwrap().info.count.as_ref().unwrap().mark, of, "a copy there");
        // Each page on its own.
        let mut per = t.clone();
        per.count = Some(annot::CountSet { per_page: true, start: 10, ..Default::default() });
        assert_eq!(app.next_mark(&per.id, per.count.as_ref().unwrap(), 1), 4, "on from the highest on that page");
        app.annots.retain(|a| a.page == 0);
        assert_eq!(app.next_mark(&per.id, per.count.as_ref().unwrap(), 1), 10, "from its start on a page with none");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renumbering_goes_round_held_marks_and_other_counts() {
        let mut app = app();
        app.pages.push(vec2(600.0, 800.0));
        app.page_y.push(820.0);
        let set = annot::CountSet::default();
        let place = |app: &mut App, tool: &str, at: Pos2, n: u32| -> u64 {
            let id = app.add(0, Kind::Ellipse { rect: Rect::from_min_size(at, vec2(10.0, 10.0)) });
            let a = app.find_mut(id).unwrap();
            annot::Count::mark(a, tool, tool, id, &set, n);
            id
        };
        // Down the page: a locked 3, then 1 and 2.
        let l = place(&mut app, "a", pos2(100.0, 100.0), 3);
        let x = place(&mut app, "a", pos2(100.0, 200.0), 1);
        let y = place(&mut app, "a", pos2(100.0, 300.0), 2);
        app.find_mut(l).unwrap().style.locked = true;
        // Another count's mark grouped with one of these.
        let b = place(&mut app, "b", pos2(150.0, 300.0), 1);
        app.selected = vec![y, b];
        app.group_selected();
        assert_eq!(app.count_of("a", 0), (3, 3), "grouping doesn't change a count");
        app.selected.clear();
        app.renumber();
        let n = |app: &App, id: u64| app.find(id).unwrap().info.count.as_ref().unwrap().n;
        assert_eq!((n(&app, l), n(&app, x), n(&app, y), n(&app, b)), (3, 1, 2, 1), "1 and 2 go round the locked 3, and b keeps its own");
        // Grouping two marks of one count: still two marks, numbered apart.
        app.selected = vec![x, y];
        app.group_selected();
        assert_eq!(app.count_of("a", 0), (3, 3));
        app.find_mut(x).unwrap().info.count.as_mut().unwrap().n = 7;
        app.selected.clear();
        app.renumber();
        assert_eq!((n(&app, x), n(&app, y)), (1, 2));
        // A row: marks level with each other number left to right, though their tops differ a little.
        let r = place(&mut app, "c", pos2(300.0, 500.0), 1);
        let q = place(&mut app, "c", pos2(200.0, 504.0), 2);
        app.renumber();
        assert_eq!((n(&app, q), n(&app, r)), (1, 2));
    }

    #[test]
    fn a_numbered_note_keeps_its_formatting() {
        let mut app = app();
        let id = app.add(0, Kind::Text { pos: Pos2::ZERO, box_w: 200.0, text: "{n} BOLD".into(), size: 10.0 });
        let mut a = app.find(id).unwrap().clone();
        let plain = annot::Fmt::default();
        let bold = annot::Fmt { bold: true, ..plain };
        let mut f = vec![plain; 4];
        f.extend([bold; 4]);
        a.style.set_fmts(&f);
        let set = annot::CountSet { sequence: true, prefix: "LONG-PREFIX-".into(), ..Default::default() };
        annot::Count::mark(&mut a, "t", "t", 1, &set, 1);
        assert_eq!(a.text(), "LONG-PREFIX-1 BOLD");
        let f = a.style.fmts(a.text().chars().count());
        assert!(f[..14].iter().all(|x| !x.bold) && f[14..].iter().all(|x| x.bold), "{f:?}");
        annot::Count::number(&mut a, 10, &set);
        assert_eq!(a.text(), "LONG-PREFIX-10 BOLD");
        let f = a.style.fmts(a.text().chars().count());
        assert!(f[..15].iter().all(|x| !x.bold) && f[15..].iter().all(|x| x.bold), "{f:?}");
        // Saved as a tool again: its {n} back.
        let t = crate::chest::make("x", std::slice::from_ref(&a));
        assert_eq!(t.markups[0].text(), "{n} BOLD");
        assert!(t.markups[0].info.count.is_none() && t.markups[0].info.subject.is_empty());
        // A subject cleared by hand stays cleared.
        a.info.subject.clear();
        annot::Count::number(&mut a, 11, &set);
        assert!(a.info.subject.is_empty());
    }

    #[test]
    fn count_settings_take_typing() {
        let mut app = app();
        let dir = std::env::temp_dir().join(format!("greenline-countwin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        app.chest.path = Some(dir.join("tools.json"));
        let e = app.add(0, Kind::Ellipse { rect: Rect::from_min_size(Pos2::ZERO, vec2(10.0, 10.0)) });
        let e = app.find(e).unwrap().clone();
        app.annots.clear();
        let mut t = crate::chest::make("Test", &[e]);
        t.id = "t1".into();
        t.count = Some(annot::CountSet { sequence: true, ..Default::default() });
        app.chest.tools.push(t);
        app.count_tool = Some("t1".into());
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let frame = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.count_window(ui.ctx())).textures_delta.clear();
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        // The prefix box: focused by a click on it, then typed in.
        assert!(ctx.memory(|m| m.focused()).is_none());
        let win = ctx.memory(|m| m.area_rect(egui::Id::unique("greenline-count"))).expect("the window shows");
        // Click where the prefix box sits: the row after the two checkboxes.
        let mut at = None;
        for y in (win.min.y as i32..win.max.y as i32).step_by(2) {
            let p = pos2(win.min.x + 70.0, y as f32);
            frame(&mut app, vec![egui::Event::PointerMoved(p), egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }, egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
            if ctx.memory(|m| m.focused()).is_some() {
                at = Some(p);
                break;
            }
        }
        assert!(at.is_some(), "a box takes the click");
        frame(&mut app, vec![egui::Event::Text("T-".into())]);
        frame(&mut app, vec![]);
        assert_eq!(app.chest.tools[0].count.as_ref().unwrap().prefix, "T-", "typed, kept, saved");
        assert_eq!(app.count_tool.as_deref(), Some("t1"), "still open");
        assert_eq!(crate::chest::Chest::load_from(&dir.join("tools.json")).tools[0].count, app.chest.tools[0].count);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_tools_place_their_markups_together() {
        let mut app = app();
        let dir = std::env::temp_dir().join(format!("greenline-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        app.chest.path = Some(dir.join("tools.json"));
        app.pages.push(vec2(600.0, 800.0));
        app.page_y.push(820.0);
        app.save_tool();
        assert!(app.chest.tools.is_empty(), "nothing selected, nothing saved");
        let a = app.add(0, Kind::Rect { rect: Rect::from_min_size(pos2(100.0, 100.0), vec2(40.0, 20.0)) });
        let b = app.add(0, Kind::Text { pos: pos2(160.0, 100.0), box_w: 80.0, text: "Typical sealant joint".into(), size: 12.0 });
        let other = app.add(1, Kind::Rect { rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(5.0, 5.0)) });
        app.selected = vec![a, b];
        app.group_selected();
        app.selected = vec![other, a, b];
        app.find_mut(a).unwrap().style.locked = true;
        app.show_review = true;
        app.save_tool();
        assert!(!app.show_review, "the name box shows");
        assert_eq!(app.chest.tools.len(), 1);
        let t = app.chest.tools[0].clone();
        assert_eq!(t.markups.len(), 2, "only the lead's page");
        assert_eq!(app.renaming_tool.as_ref().map(|r| r.0), Some(0));
        assert!(app.show_stamps);
        assert_eq!(crate::chest::Chest::load_from(&dir.join("tools.json")).tools, app.chest.tools);
        // Its name typed over the one it was given; Enter ends it, and goes no further.
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let key = |k: Key| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let frame = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { events, ..Default::default() };
            let mut left = false;
            ctx.run_ui(input, |ui| {
                app.stamp_panel(ui);
                left = ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Escape));
            })
            .textures_delta
            .clear();
            left
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        frame(&mut app, vec![egui::Event::Text("Flashing".into())]);
        assert!(!frame(&mut app, vec![key(Key::Enter)]), "Enter is the name box's");
        assert_eq!(app.chest.tools[0].name, "Flashing");
        assert!(app.renaming_tool.is_none());
        frame(&mut app, vec![]);
        app.renaming_tool = Some((0, "Flashing".into()));
        frame(&mut app, vec![]);
        frame(&mut app, vec![egui::Event::Text("Nope".into())]);
        let left = frame(&mut app, vec![key(Key::Escape)]);
        assert!(!left, "Esc is the name box's");
        assert_eq!(app.chest.tools[0].name, "Flashing", "Esc keeps the name");

        let before = app.annots.len();
        app.set_tool(Tool::Rect);
        app.place_tool(ToolRef::Own(0));
        assert!(matches!(app.placing, Some(Place::Tool(_))));
        app.place(1, pos2(300.0, 400.0), pos2(300.0, 400.0));
        assert_eq!(app.annots.len(), before + 2);
        assert_eq!(app.tool, Tool::Select);
        let placed: Vec<Annot> = app.selected.iter().map(|&id| app.find(id).unwrap().clone()).collect();
        assert_eq!(placed.len(), 2);
        assert!(placed.iter().all(|p| p.page == 1 && !p.style.locked));
        let bb = placed.iter().map(|p| p.bounds()).reduce(|x, y| x.union(y)).unwrap();
        assert!((bb.center() - pos2(300.0, 400.0)).length() < 0.01);
        let orig = app.find(a).unwrap().clone();
        assert!(placed[0].group.is_some() && placed[0].group == placed[1].group && placed[0].group != orig.group, "a group of its own");
        assert_eq!(placed[1].bounds().min - placed[0].bounds().min, app.find(b).unwrap().bounds().min - orig.bounds().min);
        // One undo step takes them away.
        app.undo();
        assert_eq!(app.annots.len(), before);
        // The team's, listed after one's own, are placed the same way.
        app.team_tools = vec![crate::chest::TeamSet { name: "Envelope".into(), tools: vec![t.clone(), t.clone()] }];
        assert_eq!(app.tool_refs(), vec![ToolRef::Own(0), ToolRef::Team(0, 0), ToolRef::Team(0, 1)]);
        assert!(app.tool_at(ToolRef::Team(0, 2)).is_none());
        app.place_tool(ToolRef::Team(0, 1));
        app.place(0, pos2(300.0, 300.0), pos2(300.0, 300.0));
        assert_eq!(app.annots.len(), before + 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_as_default_keeps_a_tools_look() {
        let mut app = app();
        app.set_tool(Tool::Rect);
        let a = app.add(0, Kind::Rect { rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(50.0, 50.0)) });
        {
            let m = app.annots.iter_mut().find(|m| m.id == a).unwrap();
            m.color = [10, 20, 30];
            m.width = 4.5;
            m.set_fill(Some(annot::Fill { color: [200, 200, 0], alpha: 90 }));
            m.info.comment = "not this".into();
        }
        app.set_tool(Tool::Select);
        app.selected = vec![a];
        app.set_default();
        assert_eq!(app.prefs.tool_defaults.len(), 1);
        assert!(app.prefs.tool_defaults[0].look.info.comment.is_empty(), "its look alone");
        // After a restart: a new rectangle looks like it; an ellipse doesn't.
        let prefs: sidecar::Prefs = serde_json::from_slice(&serde_json::to_vec(&app.prefs).unwrap()).unwrap();
        let mut again = App::with(None, String::new(), prefs);
        again.pages = vec![vec2(600.0, 800.0)];
        again.page_y = vec![0.0];
        again.set_tool(Tool::Ellipse);
        let e = again.add(0, Kind::Ellipse { rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(50.0, 50.0)) });
        again.set_tool(Tool::Rect);
        let r = again.add(0, Kind::Rect { rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(50.0, 50.0)) });
        let (e, r) = (again.find(e).unwrap().clone(), again.find(r).unwrap().clone());
        assert_eq!((r.color, r.width, r.style.fill.map(|f| (f.color, f.alpha))), ([10, 20, 30], 4.5, Some(([200, 200, 0], 90))));
        assert_ne!(e.color, [10, 20, 30]);
        // Forgotten: not kept from then on.
        again.selected = vec![r.id];
        assert!(again.has_default());
        again.forget_default();
        assert!(again.prefs.tool_defaults.is_empty() && !again.has_default());
        // The width it set is its own: other tools keep theirs, and it's back on leaving.
        again.set_tool(Tool::Arrow);
        assert_eq!(again.width, 2.0, "an arrow keeps the width in use before");
        again.set_tool(Tool::Rect);
        again.set_width(7.0);
        again.set_tool(Tool::Rect);
        assert_eq!(again.width, 7.0, "picking the tool in hand again changes nothing");
        // A no-fill look: no fill, and fills chosen elsewhere still show.
        let mut c = app.add(0, Kind::Callout { anchor: pos2(5.0, 5.0), pos: pos2(50.0, 50.0), box_w: 80.0, text: "x".into(), size: 24.0, leaders: vec![] });
        app.find_mut(c).unwrap().set_fill(None);
        app.find_mut(c).unwrap().style.bold = true;
        app.selected = vec![c];
        app.set_default();
        let prefs: sidecar::Prefs = serde_json::from_slice(&serde_json::to_vec(&app.prefs).unwrap()).unwrap();
        let mut third = App::with(None, String::new(), prefs);
        third.pages = vec![vec2(600.0, 800.0)];
        third.page_y = vec![0.0];
        assert_eq!(third.tool, Tool::Callout);
        assert_eq!((third.text_size, third.text_format[0]), (24.0, true), "the tool it starts with, as set");
        third.set_tool(Tool::Rect);
        third.set_tool(Tool::Callout);
        c = third.add(0, Kind::Callout { anchor: pos2(5.0, 5.0), pos: pos2(50.0, 50.0), box_w: 80.0, text: "y".into(), size: 24.0, leaders: vec![] });
        assert!(third.find(c).unwrap().style.fill.is_none_or(|f| f.alpha == 0), "{:?}", third.find(c).unwrap().style.fill);
        third.set_tool(Tool::Ellipse);
        assert!(third.fill_alpha > 0);
        // A break line's look is the Break line tool's, though its erased area is the lead.
        third.set_tool(Tool::Select);
        third.add_breakline(0, pos2(100.0, 300.0), pos2(400.0, 300.0), pos2(250.0, 100.0));
        assert_eq!(third.default_source().map(|(_, t)| t), Some(Tool::Breakline));
        // Clicking a markup with a drawing tool in hand goes to Select, giving the look back.
        third.set_tool(Tool::Select);
        let general = third.width;
        third.set_tool(Tool::Callout);
        third.to_select();
        assert!(third.general.is_none() && third.width == general);
        // Prefs from a newer version with a tool this one lacks still load.
        let newer: sidecar::Prefs = serde_json::from_str(r#"{"tool_defaults": [{"tool": "Hologram", "look": 5}], "author": "M"}"#).unwrap();
        assert_eq!((newer.tool_defaults.len(), newer.author.as_str()), (0, "M"));
        // A stamp has no tool to set.
        assert!(tool_for(&Annot { kind: Kind::Image { rect: Rect::NOTHING, image: String::new(), name: String::new() }, ..r.clone() }).is_none());
    }

    #[test]
    fn tags_and_notify() {
        let (mut app, _dir) = reviewing("tags");
        app.prefs.author = "Matt".into();
        app.staff = vec![crate::team::Person { name: "Derrick Jones".into(), email: "derrick@example.com".into() }];
        let a = rect(&mut app, 10.0, 10.0);
        app.add_reply(a, "Over to @Derrick Jones");
        app.prefs.author = "Derrick Jones".into();
        assert_eq!(listed(&app.annots, &crate::filter::Filter::parse_as("tag:me", &app.author()), crate::filter::Sort::Page).len(), 1);
        // The window shows what's new, to Derrick.
        app.open_notify();
        assert!(app.notify.is_some());
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| app.notify_window(ui.ctx())).textures_delta.clear();
        assert!(app.notify.is_some(), "stays open");
        // The reply box offers names as an @ is typed (drawn without trouble).
        app.selected = vec![a];
        app.open_info();
        app.reply_drafts.insert((app.generation, a), "cc @der".into());
        ctx.run_ui(egui::RawInput::default(), |ui| app.info_ui(ui)).textures_delta.clear();
        assert_eq!(app.reply_drafts.get(&(app.generation, a)).map(String::as_str), Some("cc @der"), "not changed without a pick");
        // Typed into: names offered, Enter takes the first, and the cursor's after it.
        let id = app.reply_box.unwrap();
        ctx.memory_mut(|m| m.request_focus(id));
        app.reply_drafts.remove(&(app.generation, a));
        let key = |k: Key, modifiers: egui::Modifiers| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers };
        let frame = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { events, ..Default::default() };
            ctx.run_ui(input, |ui| app.info_ui(ui)).textures_delta.clear();
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![egui::Event::Text("cc @der".into())]);
        frame(&mut app, vec![]);
        frame(&mut app, vec![key(Key::Enter, egui::Modifiers::NONE)]);
        frame(&mut app, vec![egui::Event::Text("see".into())]);
        assert_eq!(app.reply_drafts.get(&(app.generation, a)).map(String::as_str), Some("cc @Derrick Jones see"));
        // Shift+Enter is a new line, even with names offered.
        frame(&mut app, vec![egui::Event::Text(" @de".into())]);
        frame(&mut app, vec![]);
        frame(&mut app, vec![key(Key::Enter, egui::Modifiers::SHIFT)]);
        assert_eq!(app.reply_drafts.get(&(app.generation, a)).map(String::as_str), Some("cc @Derrick Jones see @de\n"));
        // Closed with no document.
        app.path = None;
        ctx.run_ui(egui::RawInput::default(), |ui| app.notify_window(ui.ctx())).textures_delta.clear();
        assert!(app.notify.is_none());
    }

    #[test]
    fn replies_thread_under_a_markup() {
        let (mut app, dir) = reviewing("replies");
        app.prefs.author = "Matt".into();
        let a = rect(&mut app, 10.0, 10.0);
        app.changed();
        app.save_sidecar();
        app.selected = vec![a];
        app.toggle_lock();
        app.save_sidecar();
        let steps = app.undo.len();
        app.add_reply(a, "Lap it 4\"");
        app.prefs.author = "Derrick".into();
        app.add_reply(a, "Agreed");
        assert_eq!(app.undo.len(), steps + 2);
        app.save_sidecar();
        let m = app.find(a).unwrap().clone();
        assert_eq!(m.info.replies.iter().map(|r| (r.author.as_str(), r.text.as_str())).collect::<Vec<_>>(), [("Matt", "Lap it 4\""), ("Derrick", "Agreed")]);
        assert_ne!(m.info.replies[0].id, m.info.replies[1].id);
        assert!(m.info.modified.is_none(), "a reply doesn't change the markup");
        // Kept in the file, found by the filter, in the CSV.
        let saved = sidecar::load_file(&dir.join("doc.json")).unwrap();
        assert_eq!(saved.annots[0].info.replies.len(), 2);
        assert_eq!(listed(&app.annots, &crate::filter::Filter::parse("has:reply derrick"), crate::filter::Sort::Page).len(), 1);
        app.path = Some(dir.join("doc.pdf"));
        app.export_csv(false);
        let csv = std::fs::read_to_string(dir.join("doc_comments.csv")).unwrap();
        assert!(csv.contains("Matt (") && csv.contains(" | Derrick ("), "{csv}");
        // Drawn in the popover without trouble.
        app.open_info();
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| app.info_ui(ui)).textures_delta.clear();
        // A reply being written outlasts autosave, the selection and the popover closing.
        app.reply_drafts.insert((app.generation, a), "Half a tho".into());
        app.selected.clear();
        app.close_info();
        app.changed();
        app.autosave();
        app.selected = vec![a];
        app.open_info();
        ctx.run_ui(egui::RawInput::default(), |ui| app.info_ui(ui)).textures_delta.clear();
        assert_eq!(app.reply_drafts.get(&(app.generation, a)).map(String::as_str), Some("Half a tho"));
        // Not copied with it; moved (cut and pasted), kept with who made it.
        let src = vec![m.clone()];
        app.add_copies(src, None, vec2(20.0, 20.0));
        assert!(app.annots.last().unwrap().info.replies.is_empty());
        app.clip_cut.insert(a);
        // (As a cut leaves it: taken away.)
        app.snapshot();
        app.annots.retain(|x| x.id != a);
        app.add_copies_as(vec![m.clone()], None, vec2(20.0, 20.0), true);
        let moved = app.annots.last().unwrap().clone();
        assert_eq!((moved.info.replies.len(), moved.info.author.as_str()), (2, "Matt"));
        app.changed();
        app.save_sidecar();
        assert_eq!(app.annots.last().unwrap().info.author, "Matt", "as it was, though Derrick pasted it");
        // Pasted again with its thread here already: a copy.
        app.add_copies_as(vec![m.clone()], None, vec2(40.0, 40.0), true);
        assert!(app.annots.last().unwrap().info.replies.is_empty());
        // Replied to since, and pasted again: still here, a copy.
        let moved_id = moved.id;
        app.add_reply(moved_id, "One more");
        app.add_copies_as(vec![m.clone()], None, vec2(60.0, 60.0), true);
        assert!(app.annots.last().unwrap().info.replies.is_empty());
        app.undo();
        app.undo();
        // Undone.
        for _ in 0..6 {
            app.undo();
        }
        assert_eq!(app.find(a).unwrap().info.replies.len(), 0);
        // Cut with a locked one: the one taken away moves with its thread, the locked one stays.
        app.add_reply(a, "Keep this");
        let locked = rect(&mut app, 300.0, 10.0);
        app.selected = vec![locked];
        app.toggle_lock();
        let i = app.annots.iter().position(|x| x.id == a).unwrap();
        app.annots[i].style.locked = false;
        app.selected = vec![a, locked];
        app.copy_selection(&ctx, true);
        assert!(app.find(a).is_none() && app.find(locked).is_some());
        let (text, copies) = app.clip.clone().unwrap();
        assert_eq!(copies.len(), 2);
        app.paste(text, None);
        let pasted: Vec<&Annot> = app.annots.iter().rev().take(2).collect();
        assert_eq!(pasted.iter().map(|x| x.info.replies.len()).sum::<usize>(), 1, "the thread moved once");
        // A draft follows the document through a page turn (a new generation).
        let id = pasted[0].id;
        app.reply_drafts.insert((app.generation, id), "Half".into());
        app.rotate_pages(&[0], 90);
        assert_eq!(app.reply_drafts.get(&(app.generation, id)).map(String::as_str), Some("Half"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The popover grows with a markup's thread and stays in the window, low on it too.
    #[test]
    fn the_properties_popover_fits_its_thread_in_the_window() {
        let (mut app, dir) = reviewing("popover");
        let a = rect(&mut app, 10.0, 10.0);
        for k in 0..12 {
            app.add_reply(a, &format!("Reply {k}: a sentence or two about the flashing lap at the sill"));
        }
        app.selected = vec![a];
        app.open_info();
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0));
        for low in [false, true] {
            // Low: the markup drawn near the bottom of the window.
            app.canvas = screen;
            app.offset = if low { vec2(0.0, -650.0) / app.zoom } else { Vec2::ZERO };
            for _ in 0..4 {
                let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                ctx.run_ui(input, |ui| app.info_popover(ui.ctx())).textures_delta.clear();
            }
            let r = ctx.memory(|m| m.area_rect(egui::Id::unique("greenline-properties"))).expect("shown");
            assert!(r.max.y <= screen.max.y + 0.5 && r.min.y >= screen.min.y, "{r:?}");
            assert!(r.height() > 400.0, "grown to the thread: {r:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The markup list filters by its box, sorts as chosen, shows the details switched
    /// on, and its CSV holds what it shows.
    #[test]
    fn the_markup_list_filters_sorts_and_shows_details() {
        use crate::filter::{Columns, Filter, Sort};
        let (mut app, dir) = reviewing("list");
        app.prefs.author = "Matt".into();
        let a = rect(&mut app, 10.0, 300.0);
        let b = rect(&mut app, 10.0, 10.0);
        app.changed();
        app.save_sidecar();
        let i = app.annots.iter().position(|x| x.id == a).unwrap();
        app.annots[i].info.author = "Sean".into();
        app.annots[i].info.subject = "Flashing".into();
        app.annots[i].style.locked = true;
        let ids = |app: &App, q: &str, sort: Sort| listed(&app.annots, &Filter::parse(q), sort).iter().map(|x| x.id).collect::<Vec<_>>();
        assert_eq!(ids(&app, "", Sort::Page), vec![b, a], "top to bottom");
        assert_eq!(ids(&app, "author:sean", Sort::Page), vec![a]);
        assert_eq!(ids(&app, "flashing", Sort::Page), vec![a]);
        assert_eq!(ids(&app, "", Sort::Author), vec![b, a], "Matt before Sean");
        assert_eq!(ids(&app, "", Sort::Subject), vec![a, b], "Flashing before Rectangle");
        let cols = Columns { page: true, kind: true, subject: true, author: true, date: false, lock: true, replies: false };
        let la = app.find(a).unwrap().clone();
        assert_eq!(app.row_details(&la, cols, false), "p. 1 · Rectangle · Flashing · Sean · 🔒");
        assert_eq!(app.row_details(&la, cols, true), "Rectangle · Flashing · Sean · 🔒", "the page is its heading");
        assert_eq!(app.row_details(&la, Columns::default(), false), "");
        // Drawn with all of it on, without trouble.
        app.prefs.list_cols = Columns { date: true, ..cols };
        app.prefs.list_sort = Sort::Date;
        app.list_filter = "-is:locked".into();
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| app.markup_list(ui)).textures_delta.clear();
        // Typed into the box letter by letter (it keeps the keyboard as it fills), and
        // its Enter isn't the drawing's.
        app.list_filter.clear();
        let mut at = None;
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(pos2(150.0, 34.0)), egui::Event::PointerButton { pos: pos2(150.0, 34.0), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
            vec![egui::Event::PointerButton { pos: pos2(150.0, 34.0), button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
            vec![egui::Event::Text("s".into())],
            vec![egui::Event::Text("e".into())],
            vec![egui::Event::Text("an".into())],
        ] {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 600.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| {
                app.markup_list(ui);
                at = ui.ctx().memory(|m| m.focused());
            })
            .textures_delta.clear();
        }
        assert!(at.is_some(), "the box has the keyboard");
        assert_eq!(app.list_filter, "sean");
        assert!(app.info_keys, "so Enter and Esc there aren't the drawing's");
        app.list_filter = "-is:locked".into();
        // The CSV holds what's listed.
        app.path = Some(dir.join("doc.pdf"));
        app.export_csv(true);
        let csv = std::fs::read_to_string(dir.join("doc_comments.csv")).unwrap();
        assert_eq!(csv.lines().count(), 2, "{csv}");
        assert!(csv.contains("\"Matt\""));
        // The Export menu's comment list holds them all.
        app.export_csv(false);
        assert_eq!(std::fs::read_to_string(dir.join("doc_comments.csv")).unwrap().lines().count(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Markups get their author and dates as they're saved: made by whoever made them,
    /// changed when changed; a copy is new; those opened as they were aren't touched.
    #[test]
    fn markups_are_stamped_with_author_and_dates_as_saved() {
        let (mut app, dir) = reviewing("stamped");
        app.prefs.author = "Matt".into();
        let a = rect(&mut app, 10.0, 10.0);
        app.changed();
        app.save_sidecar();
        let at = |app: &App, id: u64| app.annots.iter().position(|x| x.id == id).unwrap();
        let info = app.annots[at(&app, a)].info.clone();
        assert_eq!(info.author, "Matt");
        assert!(info.created.is_some() && info.modified.is_none());
        // Saved again unchanged: as it was.
        app.changed();
        app.save_sidecar();
        assert_eq!(app.annots[at(&app, a)].info, info);
        // Changed by someone else: still Matt's, modified now.
        app.prefs.author = "Sean".into();
        let i = at(&app, a);
        app.annots[i].color = [200, 0, 0];
        app.changed();
        app.save_sidecar();
        let i = at(&app, a);
        assert_eq!(app.annots[i].info.author, "Matt");
        assert!(app.annots[i].info.modified.is_some());
        // A copy is Sean's, new.
        let mut copy = app.annots[i].clone();
        copy.id = app.next_id;
        app.next_id += 1;
        let c = copy.id;
        app.annots.push(copy);
        app.changed();
        app.save_sidecar();
        let j = at(&app, c);
        assert_eq!((app.annots[j].info.author.as_str(), app.annots[j].info.modified), ("Sean", None));
        // Kept in the file; markups from before 2.4 opened as they are.
        let saved = sidecar::load_file(&dir.join("doc.json")).unwrap();
        assert_eq!(saved.annots[0].info.author, "Matt");
        let mut old = saved.annots.clone();
        for a in &mut old {
            a.info = Default::default();
        }
        adopt(&mut old);
        assert!(old.iter().all(|a| a.info.author.is_empty() && a.info.created.is_none() && a.info.seen.is_some()));
        // A page moved, a markup grouped or locked: not changes to it.
        let mut moved = app.annots[at(&app, a)].clone();
        let before = moved.info.clone();
        moved.page = 3;
        moved.group = Some(9);
        moved.style.locked = true;
        assert!(!crate::annot::Info::stamp(&mut moved, "Sean", 5, false));
        assert_eq!(moved.info, before);
        // Opened again changed (back from an export edited elsewhere): taken as it is.
        moved.color = [0, 0, 200];
        crate::annot::Info::stamp(&mut moved, "", 0, true);
        assert_eq!((moved.info.author.as_str(), moved.info.modified), ("Matt", before.modified));
        // Pasted: new, by whoever pastes it, keeping its subject and comment.
        let i = at(&app, a);
        app.annots[i].info.subject = "Flashing".into();
        app.changed();
        app.save_sidecar();
        let src = vec![app.annots[at(&app, a)].clone()];
        app.add_copies(src, None, vec2(20.0, 20.0));
        app.changed();
        app.save_sidecar();
        let pasted = app.annots.last().unwrap();
        assert_eq!((pasted.info.author.as_str(), pasted.info.modified, pasted.info.subject.as_str()), ("Sean", None, "Flashing"));
        // The comment list has them.
        app.export_csv(true);
        let csv = std::fs::read_to_string(dir.join("doc_comments.csv")).unwrap();
        assert!(csv.starts_with("No,Page,Type,Color,Comment,Subject,Author,Date") && csv.contains("\"Flashing\",\"Matt\""), "{csv}");
        std::fs::remove_dir_all(&dir).ok();
    }

    fn callout(app: &mut App, anchor: Pos2, pos: Pos2) -> u64 {
        app.add(0, Kind::Callout { anchor, pos, box_w: 120.0, text: "Check".into(), size: 12.0, leaders: vec![] })
    }

    fn leaders(app: &App, id: u64) -> Vec<Pos2> {
        match &app.find(id).unwrap().kind {
            Kind::Callout { leaders, .. } => leaders.clone(),
            _ => panic!("not a callout"),
        }
    }

    const PLAIN: Mods = Mods { add: false, single: false, ctrl: false, shift: false };
    const ADD: Mods = Mods { add: true, single: false, ctrl: false, shift: false };
    const ALT: Mods = Mods { add: false, single: true, ctrl: false, shift: false };
    const CTRL: Mods = Mods { add: true, single: false, ctrl: true, shift: false };

    fn drag(app: &mut App, from: Pos2, to: Pos2, mods: Mods) {
        app.begin_drag(from, false, mods);
        app.update_drag(to, to - from);
        app.end_drag();
    }

    #[test]
    fn markups_off_the_sheet_can_be_picked_and_moved_back() {
        let mut app = app();
        let a = rect(&mut app, 650.0, 100.0);
        let at = app.page_to_screen(0, pos2(700.0, 102.0));
        assert!(app.page_at(at).is_none(), "off the sheet");
        app.click(at, false, PLAIN);
        assert_eq!(app.selected, vec![a]);
        let to = app.page_to_screen(0, pos2(300.0, 102.0));
        drag(&mut app, at, to, PLAIN);
        assert!((app.find(a).unwrap().bounds().min.x - 248.0).abs() < 0.01, "{:?}", app.find(a).unwrap().bounds());
        // Empty space off the sheet still pans.
        let empty = app.page_to_screen(0, pos2(900.0, 500.0));
        app.begin_drag(empty, false, PLAIN);
        assert!(matches!(app.drag, Drag::Pan));
    }

    #[test]
    fn click_and_modifier_click_select() {
        let mut app = app();
        let (a, b) = (rect(&mut app, 100.0, 100.0), rect(&mut app, 300.0, 300.0));
        app.click(pos2(100.0, 150.0), false, PLAIN);
        assert_eq!(app.selected, vec![a]);
        app.click(pos2(300.0, 350.0), false, ADD);
        assert_eq!(app.selected, vec![a, b]);
        app.click(pos2(300.0, 350.0), false, ADD);
        assert_eq!(app.selected, vec![a], "modifier-click toggles off");
        app.set_tool(Tool::Select);
        app.click(pos2(300.0, 350.0), false, PLAIN);
        assert_eq!(app.selected, vec![b], "plain click replaces");
        app.click(pos2(550.0, 50.0), false, PLAIN);
        assert!(app.selected.is_empty(), "click on empty page clears");
    }

    #[test]
    fn ctrl_click_adds_callout_leaders_and_their_tips_drag() {
        let mut app = app();
        let id = callout(&mut app, pos2(100.0, 100.0), pos2(300.0, 300.0));
        let r = rect(&mut app, 500.0, 500.0);
        app.selected = vec![id];
        app.click(pos2(80.0, 80.0), false, CTRL);
        assert_eq!(leaders(&app, id), vec![pos2(80.0, 80.0)]);
        app.click(pos2(200.0, 60.0), false, CTRL);
        assert_eq!(leaders(&app, id), vec![pos2(80.0, 80.0), pos2(200.0, 60.0)], "a third leader is fine");
        app.click(pos2(50.0, 50.0), false, ADD);
        assert_eq!(leaders(&app, id).len(), 2, "Shift/plain clicks on empty space add nothing");
        app.click(pos2(500.0, 550.0), false, CTRL);
        assert_eq!(app.selected, vec![id, r], "Ctrl+click on a markup still toggles the selection");
        assert_eq!(leaders(&app, id).len(), 2);

        app.selected = vec![id];
        let tip = pos2(80.0, 80.0);
        app.begin_drag(tip, false, PLAIN);
        app.update_drag(pos2(90.0, 70.0), vec2(10.0, -10.0));
        app.end_drag();
        assert_eq!(leaders(&app, id)[0], pos2(90.0, 70.0), "the tip handle moves that leader");
        app.undo();
        assert_eq!(leaders(&app, id)[0], tip, "one undo step");
    }

    #[test]
    fn ctrl_click_that_ends_typing_also_adds_a_leader() {
        let mut app = app();
        let id = callout(&mut app, pos2(100.0, 100.0), pos2(300.0, 300.0));
        app.start_edit(id);
        app.click(pos2(80.0, 80.0), false, PLAIN);
        assert!(app.editing.is_none() && app.selected == vec![id], "a plain click just ends typing, keeping the callout selected");
        assert!(leaders(&app, id).is_empty());
        app.start_edit(id);
        app.click(pos2(80.0, 80.0), false, CTRL);
        assert!(app.editing.is_none(), "Ctrl+click ends typing…");
        assert_eq!(leaders(&app, id), vec![pos2(80.0, 80.0)], "…and adds the leader");
    }

    #[test]
    fn ctrl_click_after_placing_with_c_adds_a_leader() {
        let mut app = app();
        app.set_tool(Tool::Callout);
        app.click(pos2(100.0, 100.0), false, PLAIN);
        let id = app.annots.last().unwrap().id;
        assert_eq!(app.editing, Some(id), "a quick note opens the editor");
        app.find_mut(id).unwrap().text_mut().unwrap().push_str("Check");
        app.click(pos2(80.0, 80.0), false, CTRL);
        assert_eq!(leaders(&app, id), vec![pos2(80.0, 80.0)], "Ctrl+click right after placing adds a leader");
        assert_eq!(app.tool, Tool::Select, "ready to drag the new tip");
    }

    #[test]
    fn marquee_selects_and_group_moves() {
        let mut app = app();
        let (a, b) = (rect(&mut app, 100.0, 100.0), rect(&mut app, 300.0, 300.0));
        let c = rect(&mut app, 450.0, 600.0);
        drag(&mut app, pos2(50.0, 50.0), pos2(420.0, 420.0), PLAIN);
        assert_eq!(app.selected, vec![a, b]);
        drag(&mut app, pos2(470.0, 620.0), pos2(440.0, 580.0), ADD);
        assert_eq!(app.selected, vec![a, b, c], "modifier marquee adds");

        app.selected = vec![a, b];
        let before = app.offset;
        drag(&mut app, pos2(100.0, 150.0), pos2(110.0, 170.0), PLAIN);
        assert_eq!(app.offset, before, "no pan");
        assert_eq!(app.find(a).unwrap().bounds().min, pos2(108.0, 118.0));
        assert_eq!(app.find(b).unwrap().bounds().min, pos2(308.0, 318.0));
        assert_eq!(app.find(c).unwrap().bounds().min, pos2(448.0, 598.0), "unselected stays");

        app.set_color(2);
        assert!(app.annots.iter().filter(|x| x.id != c).all(|x| x.color == COLORS[2].0));
        app.delete_selected();
        assert_eq!(app.annots.iter().map(|x| x.id).collect::<Vec<_>>(), vec![c]);
        app.undo();
        assert_eq!(app.annots.len(), 3, "delete is one undo step");
    }

    #[test]
    fn box_direction_and_lasso_choose_what_is_selected() {
        let mut app = app();
        let (a, b) = (rect(&mut app, 100.0, 100.0), rect(&mut app, 300.0, 100.0));
        // a wholly inside, b only partly.
        drag(&mut app, pos2(50.0, 50.0), pos2(350.0, 250.0), PLAIN);
        assert_eq!(app.selected, vec![a], "dragged right: only what it takes in");
        drag(&mut app, pos2(350.0, 250.0), pos2(50.0, 50.0), PLAIN);
        assert_eq!(app.selected, vec![a, b], "dragged left: whatever it touches");
        // The empty inside of a rectangle isn't caught by a box crossing it.
        drag(&mut app, pos2(340.0, 160.0), pos2(320.0, 140.0), PLAIN);
        assert!(app.selected.is_empty());

        // Lasso: a loop round b alone, then one that cuts through a.
        let lasso = |app: &mut App, pts: &[Pos2], mods: Mods| {
            app.begin_drag(pts[0], false, mods);
            for w in pts.windows(2) {
                app.update_drag(w[1], w[1] - w[0]);
            }
            app.end_drag();
        };
        let round_b = [pos2(280.0, 80.0), pos2(420.0, 80.0), pos2(440.0, 160.0), pos2(420.0, 230.0), pos2(280.0, 230.0)];
        lasso(&mut app, &round_b, ALT);
        assert_eq!(app.selected, vec![b], "Alt+drag lassos");
        lasso(&mut app, &[pos2(80.0, 80.0), pos2(150.0, 80.0), pos2(150.0, 230.0), pos2(80.0, 230.0)], Mods { single: true, add: true, ..PLAIN });
        assert_eq!(app.selected, vec![b], "a loop through a markup leaves it");
        // A U whose arms take in both ends of a line but not its middle.
        let l = app.add(0, Kind::Line { a: pos2(100.0, 400.0), b: pos2(300.0, 400.0) });
        let u = [pos2(80.0, 380.0), pos2(120.0, 380.0), pos2(120.0, 450.0), pos2(280.0, 450.0), pos2(280.0, 380.0), pos2(320.0, 380.0), pos2(320.0, 470.0), pos2(80.0, 470.0)];
        lasso(&mut app, &u, ALT);
        assert!(app.selected.is_empty(), "the line leaves the U, so it isn't lassoed");
        // Traced finely, the loop has points right on the line; still not lassoed.
        let mut fine = vec![u[0]];
        for w in u.iter().chain(std::iter::once(&u[0])).collect::<Vec<_>>().windows(2) {
            let (p, q) = (*w[0], *w[1]);
            let steps = (q - p).length().ceil() as usize;
            fine.extend((1..=steps).map(|k| p + (q - p) * (k as f32 / steps as f32)));
        }
        assert!(!app.find(l).unwrap().lassoed(&fine), "finely traced U");
        assert!(app.find(l).unwrap().lassoed(&[pos2(50.0, 350.0), pos2(350.0, 350.0), pos2(350.0, 500.0), pos2(50.0, 500.0)]));
        let mut o = u;
        o[2].y = 380.0;
        o[3].y = 380.0;
        lasso(&mut app, &o, ALT);
        assert_eq!(app.selected, vec![l]);
        assert!(matches!(app.drag, Drag::None));
    }

#[test]
    fn locked_markups_stay_put_until_unlocked() {
        let mut app = app();
        let (a, b) = (rect(&mut app, 100.0, 100.0), rect(&mut app, 300.0, 300.0));
        let at = |app: &App, id| app.find(id).unwrap().bounds().min;
        let (a0, b0) = (at(&app, a), at(&app, b));
        app.selected = vec![a];
        app.toggle_lock();
        assert!(app.find(a).unwrap().style.locked);
        // Picked, but not moved, nudged, resized, restyled or deleted.
        app.click(pos2(100.0, 150.0), false, PLAIN);
        assert_eq!(app.selected, vec![a], "still selectable");
        drag(&mut app, pos2(100.0, 150.0), pos2(160.0, 190.0), PLAIN);
        assert_eq!(at(&app, a), a0, "not moved");
        app.nudge(vec2(5.0, 0.0), 0.0);
        assert_eq!(at(&app, a), a0, "not nudged");
        assert!(app.hit_handle(0, pos2(200.0, 200.0)).is_none(), "no handles");
        app.set_color(2);
        assert_ne!(app.find(a).unwrap().color, COLORS[2].0, "not restyled");
        app.delete_selected();
        assert!(app.find(a).is_some(), "not deleted");
        // None of that made an undo step (or lost the redo).
        app.undo.clear();
        app.click(pos2(100.0, 150.0), true, PLAIN);
        app.nudge(vec2(5.0, 0.0), 10.0);
        drag(&mut app, pos2(100.0, 150.0), pos2(160.0, 190.0), PLAIN);
        app.set_flat(true);
        assert!(app.undo.is_empty() && !app.find(a).unwrap().style.flat, "no empty undo steps, not flattened");
        // Lining up: the locked one is where the other goes.
        app.selected = vec![a, b];
        app.arrange_markups(Arrange::Left);
        assert_eq!((at(&app, a), at(&app, b).x), (a0, a0.x), "lined up with the locked one");
        app.undo();
        // Even when it isn't the leftmost; centering on the page leaves them all.
        let c = rect(&mut app, 20.0, 400.0);
        app.selected = vec![a, b, c];
        app.arrange_markups(Arrange::Left);
        assert_eq!((at(&app, a), at(&app, b).x, at(&app, c).x), (a0, a0.x, a0.x));
        app.undo();
        let (n, c0) = (app.undo.len(), at(&app, c));
        app.arrange_markups(Arrange::PageCenter);
        assert_eq!((app.undo.len(), at(&app, c)), (n, c0));
        app.annots.retain(|x| x.id != c);
        // A style change the selection already has: no undo step.
        app.selected = vec![b];
        app.set_color(1);
        let n = app.undo.len();
        app.set_color(1);
        assert_eq!(app.undo.len(), n);
        // With another, unlocked: that one moves and goes; the locked one stays.
        app.selected = vec![a, b];
        drag(&mut app, pos2(300.0, 350.0), pos2(310.0, 360.0), PLAIN);
        assert_eq!((at(&app, a), at(&app, b)), (a0, b0 + vec2(10.0, 10.0)));
        app.delete_selected();
        assert!(app.find(a).is_some() && app.find(b).is_none());
        assert_eq!(app.selected, vec![a]);
        // A copy starts unlocked.
        app.duplicate_selected();
        assert!(app.selected.iter().all(|&id| !app.find(id).unwrap().style.locked));
        // Unlocked (all of what's selected was locked): free again; one undo step back.
        app.selected = vec![a];
        app.toggle_lock();
        assert!(!app.find(a).unwrap().style.locked);
        app.undo();
        assert!(app.find(a).unwrap().style.locked);
        app.redo();
        drag(&mut app, pos2(100.0, 150.0), pos2(110.0, 160.0), PLAIN);
        assert_eq!(at(&app, a), a0 + vec2(10.0, 10.0));
        // A break line locked: its erased area stays with it.
        app.add_breakline(0, pos2(100.0, 500.0), pos2(300.0, 500.0), pos2(200.0, 560.0));
        let line = app.annots.iter().find(|x| x.style.breakline).unwrap().id;
        let hidden = app.annots.iter().find(|x| x.style.erase).unwrap().id;
        app.selected = vec![line];
        app.toggle_lock();
        assert!(app.find(hidden).unwrap().style.locked, "locked with its line");
        app.selected = vec![hidden];
        app.toggle_lock();
        assert!(!app.find(line).unwrap().style.locked && !app.find(hidden).unwrap().style.locked, "and unlocked with it");
        app.selected = vec![line];
        app.toggle_lock();
        app.selected = app.with_group(line, false);
        assert_eq!(app.selected.len(), 2);
        app.delete_selected();
        assert!(app.find(line).is_some() && app.find(hidden).is_some(), "both kept");
    }

    fn seal(app: &mut App, page: usize, x: f32, y: f32) -> u64 {
        app.add(page, Kind::Image { rect: Rect::from_min_size(pos2(x, y), vec2(100.0, 100.0)), image: "ab.png".into(), name: "Seal".into() })
    }

    #[test]
    fn groups_select_and_move_together_alt_picks_one() {
        let mut app = app();
        let (a, b, c) = (rect(&mut app, 100.0, 100.0), rect(&mut app, 300.0, 300.0), rect(&mut app, 450.0, 600.0));
        app.selected = vec![a, b];
        app.group_selected();
        app.selected.clear();
        app.click(pos2(100.0, 150.0), false, PLAIN);
        assert_eq!(app.selected, vec![a, b], "click selects the whole group");
        app.click(pos2(100.0, 150.0), false, ALT);
        assert_eq!(app.selected, vec![a], "Alt+click picks one piece");
        app.click(pos2(450.0, 650.0), false, PLAIN);
        drag(&mut app, pos2(300.0, 350.0), pos2(310.0, 360.0), PLAIN);
        assert_eq!(app.selected, vec![a, b]);
        assert_eq!(app.find(a).unwrap().bounds().min, pos2(108.0, 108.0), "moved with its group");
        assert_eq!(app.find(c).unwrap().bounds().min, pos2(448.0, 598.0));
        drag(&mut app, pos2(310.0, 360.0), pos2(320.0, 360.0), ALT);
        assert_eq!(app.find(b).unwrap().bounds().min, pos2(318.0, 308.0), "Alt-drag moves one piece");
        assert_eq!(app.find(a).unwrap().bounds().min, pos2(108.0, 108.0));
        app.selected = vec![a, b];
        app.ungroup_selected();
        app.click(pos2(108.0, 150.0), false, PLAIN);
        assert_eq!(app.selected, vec![a]);
    }

    #[test]
    fn nudges_move_selection_and_coalesce_undo() {
        let mut app = app();
        let (a, b) = (rect(&mut app, 100.0, 100.0), rect(&mut app, 300.0, 300.0));
        app.zoom = 2.0;
        app.selected = vec![a];
        app.nudge(vec2(0.5, 0.0), 10.0);
        app.nudge(vec2(0.5, 0.0), 10.4);
        app.nudge(vec2(0.0, -5.0), 10.8);
        assert_eq!(app.find(a).unwrap().bounds().min, pos2(99.0, 93.0));
        assert_eq!(app.find(b).unwrap().bounds().min, pos2(298.0, 298.0), "unselected stays");
        app.selected = vec![b];
        app.nudge(vec2(1.0, 0.0), 11.0);
        app.undo();
        assert_eq!(app.find(b).unwrap().bounds().min, pos2(298.0, 298.0), "other selection: its own step");
        app.undo();
        assert_eq!(app.find(a).unwrap().bounds().min, pos2(98.0, 98.0), "a held key is one step");
        app.selected = vec![a];
        app.nudge(vec2(1.0, 0.0), 20.0);
        app.nudge(vec2(1.0, 0.0), 21.5);
        app.undo();
        assert_eq!(app.find(a).unwrap().bounds().min, pos2(99.0, 98.0), "a pause starts a new step");
    }

    /// Zoomed in past the whole-page render, tiles cover the view (nearest the
    /// middle first) and a ring round it; a small pan keeps nearly all of them.
    #[test]
    fn tiles_cover_the_view_and_survive_a_pan() {
        let mut app = busy_app();
        app.set_zoom(4.0, app.canvas.center());
        let need = app.zoom;
        let vis = app.visible_pages();
        let tiles = app.wanted_tiles(need, &vis);
        assert!(!tiles.is_empty() && tiles[0].3, "the middle first");
        assert!(tiles.windows(2).all(|w| w[0].2 <= w[1].2));
        // Every point of the view is under a tile that's in view.
        let pr = app.page_doc_rect(vis[0]);
        let view = Rect::from_min_size(app.offset.to_pos2(), app.canvas.size() / app.zoom).intersect(pr);
        for (fx, fy) in [(0.01, 0.01), (0.5, 0.5), (0.99, 0.99), (0.99, 0.01)] {
            let p = view.min + view.size() * vec2(fx, fy) - pr.min.to_vec2();
            let px = [(p.x * need) as i32, (p.y * need) as i32];
            assert!(tiles.iter().any(|((pg, o, _), s, _, inside)| *inside && *pg == vis[0] && (o[0]..o[0] + s[0] as i32).contains(&px[0]) && (o[1]..o[1] + s[1] as i32).contains(&px[1])), "{fx},{fy}");
        }
        assert!(tiles.iter().any(|t| !t.3), "a ring round the view");
        let before: HashSet<TileKey> = tiles.iter().map(|t| t.0).collect();
        app.offset += vec2(40.0, 25.0);
        let after: HashSet<TileKey> = app.wanted_tiles(need, &app.visible_pages()).iter().map(|t| t.0).collect();
        assert!(after.intersection(&before).count() * 10 >= before.len() * 7, "{} of {} kept", after.intersection(&before).count(), before.len());
        // A whole-page render sharp enough needs no tiles.
        app.set_zoom(0.3, app.canvas.center());
        assert!(app.wanted_tiles(0.3, &app.visible_pages()).iter().all(|t| !app.base.contains_key(&t.0.0)));
    }

    /// While zooming, a page already rendered waits for zooming to pause before
    /// it's rendered again at the new scale; one not yet rendered doesn't wait.
    #[test]
    fn whole_page_renders_wait_for_zooming_to_pause() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.pages = vec![vec2(600.0, 800.0); 2];
        (app.page_y, app.doc_w, app.doc_h) = layout(&app.pages);
        app.zoom = 0.5;
        app.base.insert(0, PageTex { tex: ctx.load_texture("t", egui::ColorImage::filled([4, 4], Color32::WHITE), TextureOptions::LINEAR), scale: 0.5, origin: [0, 0], size: [4, 4], flat: 0 });
        app.set_zoom(1.0, app.canvas.center());
        app.last_view_change = 10.0;
        let bases = |w: &Wanted| w.reqs.iter().filter_map(|r| if let Req::Render { page, layer: Layer::Base, .. } = r { Some(*page) } else { None }).collect::<Vec<_>>();
        let mut w = Wanted::default();
        app.request_renders(&ctx, 10.05, &mut w, false);
        assert_eq!(bases(&w), [1], "page 0 keeps its render for now; page 1 has none");
        let mut w = Wanted::default();
        app.request_renders(&ctx, 10.5, &mut w, false);
        assert_eq!(bases(&w), [0], "zooming paused: page 0 at the new scale");
    }

    /// Flattened markups are drawn into the sheet's renders (under the PDF's own
    /// comments, as in an export): asked for with them, and again when they
    /// change; painted over the sheet only until such a render arrives.
    #[test]
    fn renders_carry_the_flattened_markups_and_follow_their_changes() {
        let ctx = egui::Context::default();
        let mut app = with_pages(app(), &[vec2(600.0, 800.0)]);
        let base = |w: &Wanted| {
            w.reqs.iter().find_map(|r| if let Req::Render { layer: Layer::Base, flat, flat_key, scale, .. } = r { Some((flat.len(), *flat_key, *scale)) } else { None })
        };
        let img = || Arc::new(egui::ColorImage::filled([4, 4], Color32::WHITE));
        let mut w = Wanted::default();
        app.request_renders(&ctx, 100.0, &mut w, false);
        let (n, key, scale) = base(&w).expect("a whole-page render");
        assert_eq!((n, key), (0, 0), "nothing flattened yet");
        app.take_render(&ctx, 0, scale, [0, 0], Layer::Base, img(), key);
        assert!(app.flat_rendered(0));
        // An area erased: the render shown lacks it, so it's painted for now, and asked for with it.
        let e = app.annots.len();
        app.set_tool(Tool::Erase);
        drag(&mut app, pos2(90.0, 90.0), pos2(150.0, 150.0), PLAIN);
        assert_eq!(app.annots.len(), e + 1);
        assert!(!app.flat_rendered(0), "painted over the sheet until the new render comes");
        let mut w = Wanted::default();
        app.request_renders(&ctx, 100.0, &mut w, false);
        let (n, key, scale) = base(&w).expect("asked for again, with the erasure");
        assert!(n == 1 && key != 0);
        assert_eq!(key, app.flat_key(0, true));
        app.take_render(&ctx, 0, scale, [0, 0], Layer::Base, img(), key);
        assert!(app.flat_rendered(0), "drawn in: not painted again");
        let mut w = Wanted::default();
        app.request_renders(&ctx, 100.0, &mut w, false);
        assert!(base(&w).is_none(), "and not asked for again");
        // Undone: back to the sheet without it, so the render with it is redone too.
        app.undo();
        assert_eq!((app.annots.len(), app.flat_key(0, true)), (e, 0));
        assert!(!app.flat_rendered(0));
        // A proposed erasure is shown in the sheet too, where accepting it would put it;
        // a snapshot (the sheet as accepted) leaves it out.
        let ops = serde_json::json!([{"op": "erase", "page": 1, "rect": [90, 90, 150, 150]}, {"op": "cloud", "page": 1, "rect": [10, 10, 50, 50]}]);
        let b = crate::ops::parse(&ops, &app.pages, 1, 1).unwrap();
        app.props.batches.push(proposals::Proposal { id: "1".into(), agent: "test".into(), summary: String::new(), created: String::new(), annots: b.annots, scales: b.scales, accepted_groups: Default::default(), layout: crate::pages::fingerprint(app.layout.as_ref()) });
        assert_eq!((app.flat_on(0, true).len(), app.flat_on(0, false).len(), app.flat_key(0, false)), (1, 0, 0));
        let mut w = Wanted::default();
        app.request_renders(&ctx, 100.0, &mut w, false);
        let (n, key, _) = base(&w).expect("asked for with the proposed erasure");
        assert!(n == 1 && key != 0 && key == app.flat_key(0, true));
        // Rejected: gone from the sheet again.
        app.props.batches.clear();
        assert_eq!(app.flat_key(0, true), 0);
    }

    #[test]
    fn fit_width_and_fit_page_fit_the_canvas() {
        let mut app = app();
        app.zoom = 0.4;
        app.fit_width();
        assert!((app.zoom - (1000.0 - 24.0) / 600.0).abs() < 1e-4);
        let r = app.page_doc_rect(0);
        assert!((app.to_screen(r.min).x - 12.0).abs() < 0.01, "12 px margin on the left");
        assert!((app.to_screen(r.max).x - (1000.0 - 12.0)).abs() < 0.01, "and on the right");

        app.fit_page();
        assert!((app.zoom - (1000.0 - 24.0) / 800.0).abs() < 1e-4, "the height binds");
        assert!((app.to_screen(r.center()) - app.canvas.center()).length() < 0.5, "the page is centered");
    }

    #[test]
    fn set_zoom_keeps_the_point_under_the_screen_position() {
        let mut app = app();
        let at = pos2(250.0, 300.0);
        let before = app.to_doc(at);
        app.set_zoom(3.0, at);
        assert_eq!(app.zoom, 3.0);
        assert!((app.to_doc(at) - before).length() < 1e-3);
        app.set_zoom(1000.0, at);
        assert_eq!(app.zoom, 40.0, "clamped like zoom_at");
        app.set_zoom(0.0, at);
        assert_eq!(app.zoom, 0.02);
    }

    #[test]
    fn place_image_clicked_or_dragged_then_select() {
        let mut app = app();
        app.placing = Some(Place::Image { image: "ab.png".into(), name: "Seal".into(), aspect: 2.0, width: 120.0 });
        app.click(pos2(300.0, 300.0), false, PLAIN);
        let a = app.annots.last().unwrap();
        assert!(matches!(&a.kind, Kind::Image { rect, .. } if *rect == Rect::from_center_size(pos2(300.0, 300.0), vec2(120.0, 60.0))));
        assert_eq!(app.selected, vec![a.id]);
        assert!(app.placing.is_none(), "one-shot");

        app.placing = Some(Place::Image { image: "ab.png".into(), name: "Seal".into(), aspect: 2.0, width: 120.0 });
        drag(&mut app, pos2(100.0, 100.0), pos2(180.0, 110.0), PLAIN);
        assert!(matches!(&app.annots.last().unwrap().kind, Kind::Image { rect, .. } if *rect == Rect::from_min_size(pos2(100.0, 100.0), vec2(80.0, 40.0))));
        app.undo();
        assert_eq!(app.annots.len(), 1);

        app.date_text = "10/29/2026".into();
        app.placing = Some(Place::Date);
        app.click(pos2(200.0, 500.0), false, PLAIN);
        let d = app.annots.last().unwrap();
        assert_eq!((d.text(), d.color), ("10/29/2026", DATE_COLOR));
        assert!((d.bounds().center() - pos2(200.0, 500.0)).length() < 0.5, "centered on the click");
    }

    #[test]
    fn copy_to_pages_keeps_corner_offset_groups_per_page_and_skips_stamped() {
        let mut app = app();
        app.pages = vec![vec2(600.0, 800.0), vec2(600.0, 800.0), vec2(500.0, 700.0), vec2(600.0, 800.0)];
        app.page_y = vec![0.0, 812.0, 1624.0, 2336.0];
        let s = seal(&mut app, 0, 450.0, 650.0);
        let d = app.add(0, Kind::Text { pos: pos2(450.0, 760.0), box_w: 80.0, text: "10/29/2026".into(), size: 12.0 });
        seal(&mut app, 3, 10.0, 10.0);
        app.selected = vec![s, d];
        app.copy_selection_to(&[0, 1, 2, 3]);
        let on = |p: usize| app.annots.iter().filter(|a| a.page == p).collect::<Vec<_>>();
        assert_eq!(on(3).len(), 1, "page 4 already had the seal");
        let (p1, p2) = (on(1), on(2));
        assert_eq!(p1.len(), 2);
        assert_eq!(p1[0].bounds().min, pos2(450.0, 650.0), "same size: same place");
        assert_eq!(p2[0].bounds().min, pos2(350.0, 550.0), "smaller sheet: same distance from bottom-right");
        let groups: HashSet<_> = app.annots.iter().filter(|a| a.page < 3).map(|a| a.group.unwrap()).collect();
        assert_eq!(groups.len(), 3, "a group per page, originals included");
        assert!(p1.iter().all(|a| a.group == p1[0].group));
        app.undo();
        assert_eq!(app.annots.len(), 3, "one undo step");
        assert!(app.annots.iter().all(|a| a.group.is_none()));
    }

    #[test]
    fn duplicating_a_page_copies_its_sheet_markups_and_scales_after_it() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0), vec2(800.0, 600.0), vec2(600.0, 800.0)]);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        app.rotate_pages(&[1], 90);
        let a = app.add(1, Kind::Rect { rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(50.0, 40.0)) });
        let b = app.add(1, Kind::Text { pos: pos2(100.0, 100.0), box_w: 80.0, text: "Repair".into(), size: 12.0 });
        app.add(2, Kind::Text { pos: pos2(100.0, 100.0), box_w: 80.0, text: "Other".into(), size: 12.0 });
        app.selected = vec![a, b];
        app.group_selected();
        app.scales.push(Scale::from_ratio(1, None, 48.0, "1/4\" = 1'-0\""));
        let before = app.annots.len();
        app.page_op = Some(PageOp::Duplicate(vec![1]));
        app.page_op();
        let l = app.layout.clone().unwrap();
        assert_eq!(app.pages.len(), 4);
        assert_eq!(l.pages[2].src, l.pages[1].src, "the same sheet");
        assert_ne!(l.pages[2].id, l.pages[1].id, "a page of its own");
        assert_eq!(l.pages[2].rotate, 90, "turned the same way");
        assert_eq!(app.pages[2], app.pages[1]);
        let on = |app: &App, p: usize| app.annots.iter().filter(|a| a.page == p).cloned().collect::<Vec<_>>();
        let (orig, copy) = (on(&app, 1), on(&app, 2));
        assert_eq!(copy.len(), 2);
        assert_eq!(on(&app, 3).len(), 1, "the next page moved along");
        for (o, c) in orig.iter().zip(&copy) {
            assert_eq!((o.bounds(), o.kind_name()), (c.bounds(), c.kind_name()));
            assert_ne!(o.id, c.id);
        }
        assert!(copy[0].group.is_some() && copy[0].group == copy[1].group, "the copies stay grouped");
        assert_ne!(copy[0].group, orig[0].group, "apart from the originals");
        assert!(app.scales.iter().any(|x| x.page == 1) && app.scales.iter().any(|x| x.page == 2));
        app.undo();
        assert_eq!((app.pages.len(), app.annots.len(), app.scales.len()), (3, before, 1), "one undo step");
        // In the overview, several picked pages are copied, in order, after the last of them.
        app.overview = true;
        app.page_sel = [0, 2].into_iter().collect();
        app.run_action(Action::DuplicatePage);
        let l = app.layout.clone().unwrap();
        assert_eq!(app.pages.len(), 5);
        assert_eq!((&l.pages[3].src, &l.pages[4].src), (&l.pages[0].src, &l.pages[2].src));
        assert_eq!(on(&app, 4).len(), 1);
    }

    #[test]
    fn extracting_pages_takes_them_as_shown_with_their_markups_and_scales() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0), vec2(800.0, 600.0), vec2(600.0, 800.0)]);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        app.rotate_pages(&[2], 90);
        app.add(0, Kind::Rect { rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(50.0, 40.0)) });
        let b = app.add(2, Kind::Text { pos: pos2(100.0, 100.0), box_w: 80.0, text: "Repair".into(), size: 12.0 });
        app.scales.push(Scale::from_ratio(2, None, 48.0, "1/4\" = 1'-0\""));
        app.scales.push(Scale::from_ratio(0, None, 96.0, "1/8\" = 1'-0\""));
        // The menu asks where to save, pages in order.
        app.page_op = Some(PageOp::Extract(vec![2, 1, 2]));
        app.page_op();
        assert!(matches!(&app.ask, Some(Pick::Extract(src, pages, _)) if src == &PathBuf::from("/nowhere/set.pdf") && pages == &[1, 2]));
        // From the command finder: the page in view.
        app.ask = None;
        app.run_action(Action::ExtractPages);
        assert!(matches!(&app.ask, Some(Pick::Extract(_, pages, _)) if pages.len() == 1));
        let (l, annots, scales) = extracted(&app.layout_now(), &app.annots, &app.scales, &[1, 2]);
        let all = app.layout_now();
        assert_eq!(l.pages, all.pages[1..].to_vec(), "the pages as shown, turned as they are");
        assert_eq!(l.pages[1].rotate, 90);
        assert_eq!(annots.iter().map(|a| (a.id, a.page)).collect::<Vec<_>>(), [(b, 1)]);
        assert_eq!(scales.iter().map(|s| (s.page, s.label.as_str())).collect::<Vec<_>>(), [(1, "1/4\" = 1'-0\"")]);
        assert_eq!(app.annots.len(), 2, "nothing changes here");
        let src = std::path::Path::new("/d/set.pdf");
        assert_eq!(extract_name(src, &[2]), PathBuf::from("/d/set_page 3.pdf"));
        assert_eq!(extract_name(src, &[1, 2, 3]), PathBuf::from("/d/set_pages 2-4.pdf"));
        assert_eq!(extract_name(src, &[0, 4]), PathBuf::from("/d/set_pages 1, 5.pdf"));
        assert_eq!(extract_name(src, &[0, 2, 4, 6, 8]), PathBuf::from("/d/set_5 pages.pdf"));
    }

    fn measures(app: &App) -> Vec<(Vec<Pos2>, bool, String)> {
        app.annots.iter().filter_map(|a| match &a.kind {
            Kind::Measure { pts, area, value, .. } => Some((pts.clone(), *area, value.clone())),
            _ => None,
        }).collect()
    }

    #[test]
    fn measuring_snaps_to_line_ends_corners_and_lines() {
        let mut app = app();
        let r = rect(&mut app, 300.0, 300.0);
        // The sheet's own lines: one from (100, 100) to (100, 260).
        app.page_segs.insert((app.generation, 0), Arc::new(vec![[pos2(100.0, 100.0), pos2(100.0, 260.0)]]));
        app.set_tool(Tool::Length);
        app.click(pos2(103.0, 98.0), false, PLAIN);
        app.click(pos2(297.0, 304.0), false, PLAIN);
        app.click(pos2(297.0, 304.0), true, PLAIN);
        let corner = app.find(r).unwrap().snap_points()[0];
        assert_eq!(measures(&app)[0].0, vec![pos2(100.0, 100.0), corner], "a line's end, a markup's corner");
        // Along the line, near no end: onto it.
        app.click(pos2(102.0, 180.0), false, PLAIN);
        assert_eq!(app.building.as_ref().unwrap().1[0], pos2(100.0, 180.0));
        app.building = None;
        // F8: off, the point is where clicked.
        app.toggle_snap();
        app.click(pos2(103.0, 98.0), false, PLAIN);
        assert_eq!(app.building.as_ref().unwrap().1[0], pos2(103.0, 98.0));
        app.building = None;
        app.toggle_snap();
        // A line drawn by dragging snaps at both ends; Shift keeps it straight instead.
        app.set_tool(Tool::Line);
        drag(&mut app, pos2(98.0, 103.0), pos2(298.0, 297.0), PLAIN);
        let l = app.annots.last().unwrap();
        assert!(matches!(l.kind, Kind::Line { a, b } if a == pos2(100.0, 100.0) && b == corner), "{:?}", l.kind);
        // An area closes on its first point, though a line's end is near it.
        app.page_segs.insert((app.generation, 0), Arc::new(vec![[pos2(100.0, 100.0), pos2(100.0, 260.0)], [pos2(106.0, 405.0), pos2(200.0, 405.0)]]));
        app.set_tool(Tool::Area);
        for q in [pos2(100.0, 399.0), pos2(200.0, 450.0), pos2(150.0, 500.0), pos2(101.0, 400.0)] {
            app.click(q, false, PLAIN);
        }
        assert!(app.building.is_none(), "closed");
        assert_eq!(measures(&app).last().unwrap().0.len(), 3);
        // A break line's side click is where it's clicked.
        app.set_tool(Tool::Breakline);
        app.click(pos2(150.0, 300.0), false, PLAIN);
        app.click(pos2(250.0, 300.0), false, PLAIN);
        app.page_segs.insert((app.generation, 0), Arc::new(vec![[pos2(200.0, 296.0), pos2(200.0, 200.0)]]));
        assert_eq!(app.snap(0, pos2(200.0, 302.0)), (pos2(200.0, 302.0), false));
        app.building = None;
        // A line's end off the sheet: caught at the sheet's edge.
        app.page_segs.insert((app.generation, 0), Arc::new(vec![[pos2(-4.0, 100.0), pos2(-4.0, 200.0)]]));
        app.set_tool(Tool::Line);
        assert_eq!(app.snap(0, pos2(1.0, 101.0)).0.x, 0.0);
        // Select doesn't snap.
        app.set_tool(Tool::Select);
        assert_eq!(app.snap(0, pos2(103.0, 98.0)), (pos2(103.0, 98.0), false));
    }

    #[test]
    fn a_handle_dragged_snaps_but_not_to_its_own_markup() {
        let mut app = app();
        let r = rect(&mut app, 300.0, 300.0);
        let corner = app.find(r).unwrap().snap_points()[0];
        app.page_segs.insert((app.generation, 0), Arc::new(vec![[pos2(100.0, 400.0), pos2(200.0, 400.0)]]));
        app.prefs.snap = false;
        app.set_tool(Tool::Line);
        drag(&mut app, pos2(50.0, 50.0), pos2(150.0, 50.0), PLAIN);
        app.prefs.snap = true;
        let id = app.annots.last().unwrap().id;
        let end = |app: &App| match app.find(id).unwrap().kind {
            Kind::Line { a, b } => (a, b),
            _ => unreachable!(),
        };
        // With Select in hand: its end dragged near the rectangle's corner catches it.
        app.set_tool(Tool::Select);
        app.click(app.page_to_screen(0, pos2(100.0, 50.0)), false, PLAIN);
        // The drawing's lines are asked for on its page, for a drag to come.
        app.page_segs.clear();
        app.ask_segments();
        assert!(app.segs_asked.contains(&(app.generation, 0)));
        app.page_segs.insert((app.generation, 0), Arc::new(vec![[pos2(100.0, 400.0), pos2(200.0, 400.0)]]));
        let hdrag = |app: &mut App, from: Pos2, to: Pos2, mods: Mods| {
            let (from, to) = (app.page_to_screen(0, from), app.page_to_screen(0, to));
            drag(app, from, to, mods)
        };
        hdrag(&mut app, pos2(150.0, 50.0), corner + vec2(3.0, -2.0), PLAIN);
        assert_eq!(end(&app).1, corner);
        // And the drawing's line end; Shift keeps it straight instead.
        hdrag(&mut app, corner, pos2(198.0, 403.0), PLAIN);
        assert_eq!(end(&app).1, pos2(200.0, 400.0));
        app.shift = true;
        hdrag(&mut app, pos2(200.0, 400.0), pos2(103.0, 398.0), Mods { shift: true, ..PLAIN });
        app.shift = false;
        assert_ne!(end(&app).1, pos2(100.0, 400.0), "Shift: not snapped");
        // Its own other end doesn't hold it back: a short drag beside it moves freely.
        let (a, _) = end(&app);
        let b = end(&app).1;
        hdrag(&mut app, b, a + vec2(4.0, 3.0), PLAIN);
        assert_eq!(end(&app).1, a + vec2(4.0, 3.0));
        // F8 off: as dragged.
        app.toggle_snap();
        hdrag(&mut app, a + vec2(4.0, 3.0), corner + vec2(3.0, -2.0), PLAIN);
        assert_eq!(end(&app).1, corner + vec2(3.0, -2.0));
    }

    #[test]
    fn a_gesture_that_left_the_window_is_ended_by_a_wheel_notch() {
        let mut app = app();
        app.prefs.wheel_zooms = true;
        let ctx = egui::Context::default();
        let ev = |d: Vec2, unit, phase| egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit, delta: d, modifiers: egui::Modifiers::NONE, phase };
        let mut raw = egui::RawInput { events: vec![ev(Vec2::ZERO, egui::MouseWheelUnit::Point, egui::TouchPhase::Start), ev(vec2(0.0, -40.0), egui::MouseWheelUnit::Point, egui::TouchPhase::Move), egui::Event::PointerGone], ..Default::default() };
        app.adjust_wheel(&ctx, &mut raw);
        assert!(app.wheel_turn.is_some_and(|t| t.gesture), "kept past the pointer leaving");
        let mut raw = egui::RawInput { events: vec![ev(vec2(0.0, -1.0), egui::MouseWheelUnit::Line, egui::TouchPhase::Move)], ..Default::default() };
        app.adjust_wheel(&ctx, &mut raw);
        assert!(matches!(raw.events[0], egui::Event::MouseWheel { phase: egui::TouchPhase::End, .. }), "{:?}", raw.events);
        assert_eq!(raw.events.len(), 2);
        // A gesture whose End never comes is over after a quiet second; until then its movements keep it.
        let mut raw = egui::RawInput { events: vec![ev(Vec2::ZERO, egui::MouseWheelUnit::Point, egui::TouchPhase::Start), ev(vec2(0.0, -4.0), egui::MouseWheelUnit::Point, egui::TouchPhase::Move)], ..Default::default() };
        app.adjust_wheel(&ctx, &mut raw);
        let back = |app: &mut App, s: f32| app.wheel_turn.as_mut().unwrap().at -= std::time::Duration::from_secs_f32(s);
        back(&mut app, GESTURE_QUIET * 0.6);
        let mut raw = egui::RawInput { events: vec![ev(vec2(0.0, -4.0), egui::MouseWheelUnit::Point, egui::TouchPhase::Move)], ..Default::default() };
        app.adjust_wheel(&ctx, &mut raw);
        back(&mut app, GESTURE_QUIET * 0.6);
        let mut raw = egui::RawInput { events: vec![ev(vec2(0.0, -4.0), egui::MouseWheelUnit::Point, egui::TouchPhase::Move)], ..Default::default() };
        app.adjust_wheel(&ctx, &mut raw);
        assert!(app.wheel_turn.is_some_and(|t| t.gesture), "kept by its movements");
        back(&mut app, GESTURE_QUIET + 0.1);
        let mut raw = egui::RawInput { events: vec![ev(vec2(0.0, -4.0), egui::MouseWheelUnit::Point, egui::TouchPhase::Move)], ..Default::default() };
        app.adjust_wheel(&ctx, &mut raw);
        assert!(!app.wheel_turn.is_some_and(|t| t.gesture), "over");
    }

    #[test]
    fn snap_skips_erased_lines_and_catches_points_already_clicked() {
        let mut app = app();
        app.page_segs.insert((app.generation, 0), Arc::new(vec![[pos2(100.0, 100.0), pos2(100.0, 300.0)]]));
        app.set_tool(Tool::Length);
        assert_eq!(app.snap(0, pos2(103.0, 98.0)), (pos2(100.0, 100.0), true));
        assert_eq!(app.snap(0, pos2(102.0, 200.0)), (pos2(100.0, 200.0), true));
        // Erased where its top end and middle are: neither catches; its bottom end still does.
        app.add_erase(0, vec![pos2(80.0, 80.0), pos2(120.0, 80.0), pos2(120.0, 250.0), pos2(80.0, 250.0)]);
        assert_eq!(app.snap(0, pos2(103.0, 98.0)), (pos2(103.0, 98.0), false));
        assert_eq!(app.snap(0, pos2(102.0, 200.0)), (pos2(102.0, 200.0), false));
        assert_eq!(app.snap(0, pos2(102.0, 297.0)), (pos2(100.0, 300.0), true));
        // A length catches its own points.
        app.click(pos2(300.0, 300.0), false, PLAIN);
        app.click(pos2(400.0, 300.0), false, PLAIN);
        assert_eq!(app.snap(0, pos2(303.0, 302.0)), (pos2(300.0, 300.0), true));
        assert_eq!(app.snap(0, pos2(403.0, 302.0)), (pos2(400.0, 300.0), true));
        // A double-click to finish beside the last point doesn't catch the one before.
        app.click(pos2(405.0, 302.0), false, PLAIN);
        app.click(pos2(405.0, 302.0), true, PLAIN);
        assert!(app.building.is_none());
        let pts = measures(&app).last().unwrap().0.clone();
        assert!(pts.iter().filter(|q| **q == pos2(400.0, 300.0)).count() <= 1, "{pts:?}");
        // Nor does one finishing on an earlier point leave a spur past it.
        for q in [pos2(100.0, 500.0), pos2(200.0, 500.0), pos2(200.0, 600.0)] {
            app.click(q, false, PLAIN);
        }
        app.click(pos2(104.0, 503.0), false, PLAIN);
        app.click(pos2(104.0, 503.0), true, PLAIN);
        assert!(app.building.is_none(), "{:?}", app.building);
        assert_eq!(measures(&app).last().unwrap().0, vec![pos2(100.0, 500.0), pos2(200.0, 500.0), pos2(200.0, 600.0), pos2(100.0, 500.0)]);
        // A flattened line under an erasure made after it is hidden there; one made after it isn't.
        app.annots.clear();
        app.page_segs.clear();
        app.set_tool(Tool::Line);
        let flat = |app: &mut App, y: f32| {
            app.prefs.snap = false;
            drag(app, pos2(500.0, y), pos2(500.0, y + 100.0), PLAIN);
            app.prefs.snap = true;
            app.annots.last_mut().unwrap().style.flat = true;
        };
        flat(&mut app, 400.0);
        app.add_erase(0, vec![pos2(480.0, 380.0), pos2(520.0, 380.0), pos2(520.0, 420.0), pos2(480.0, 380.0 + 40.0)]);
        app.set_tool(Tool::Length);
        assert!(!app.snap(0, pos2(502.0, 402.0)).1);
        app.set_tool(Tool::Line);
        flat(&mut app, 401.0);
        app.set_tool(Tool::Length);
        assert_eq!(app.snap(0, pos2(502.0, 402.0)), (pos2(500.0, 401.0), true));
    }

    #[test]
    fn length_by_clicks_finishes_on_double_click() {
        let mut app = app();
        app.scales.push(Scale::from_ratio(0, None, 48.0, "1/4\" = 1'-0\""));
        app.set_tool(Tool::Length);
        app.click(pos2(100.0, 100.0), false, PLAIN);
        app.click(pos2(154.0, 100.0), false, PLAIN);
        // Shift squares the next point to the last one.
        app.click(pos2(156.0, 172.0), false, Mods { shift: true, ..PLAIN });
        app.click(pos2(156.0, 172.0), true, PLAIN);
        assert!(app.building.is_none());
        measure::relabel(&mut app.annots, &app.scales, app.prefs.units);
        let m = measures(&app);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].0, vec![pos2(100.0, 100.0), pos2(154.0, 100.0), pos2(154.0, 172.0)]);
        assert_eq!(m[0].2, "7'-0\"", "3 ft + 4 ft at 1/4\" = 1'-0\"");
        assert_eq!(app.tool, Tool::Length, "stays ready for the next one");
        app.undo();
        assert!(measures(&app).is_empty(), "one undo step");
    }

    #[test]
    fn area_closes_on_its_first_point_and_backspace_takes_one_back() {
        let mut app = app();
        app.set_tool(Tool::Area);
        for p in [pos2(100.0, 100.0), pos2(200.0, 100.0), pos2(300.0, 300.0)] {
            app.click(p, false, PLAIN);
        }
        app.building.as_mut().unwrap().1.pop();
        app.click(pos2(200.0, 200.0), false, PLAIN);
        app.click(pos2(100.0, 200.0), false, PLAIN);
        app.click(pos2(102.0, 101.0), false, PLAIN);
        assert!(app.building.is_none());
        let m = measures(&app);
        assert_eq!(m.len(), 1);
        assert!(m[0].1);
        assert_eq!(m[0].0.len(), 4, "closing click isn't a point");
        // A bow-tie isn't finished: it stays open for Backspace.
        for p in [pos2(300.0, 300.0), pos2(400.0, 400.0), pos2(300.0, 400.0), pos2(400.0, 300.0)] {
            app.click(p, false, PLAIN);
        }
        app.click(pos2(400.0, 300.0), true, PLAIN);
        assert_eq!(measures(&app).len(), 1);
        assert_eq!(app.building.as_ref().map(|b| b.1.len()), Some(4));
        // Changing tools doesn't carry it over to the new one.
        app.set_tool(Tool::Length);
        assert!(app.building.is_none());
        assert_eq!(measures(&app).len(), 1);
        app.set_tool(Tool::Area);
        // Two points isn't an area.
        app.click(pos2(400.0, 400.0), false, PLAIN);
        app.click(pos2(450.0, 400.0), false, PLAIN);
        app.finish_measure();
        assert_eq!(measures(&app).len(), 1);
    }

    fn polys(app: &App) -> Vec<(Vec<Pos2>, bool)> {
        app.annots.iter().filter_map(|a| match &a.kind {
            Kind::Poly { pts, closed } => Some((pts.clone(), *closed)),
            _ => None,
        }).collect()
    }

    /// A sharp corner drawn on screen ends near its point, as the export's round
    /// join does, not in a mitre spike far beyond it.
    #[test]
    fn sharp_corners_dont_spike_on_screen() {
        let reach = |pts: Vec<Pos2>| {
            let mut t = egui::epaint::Tessellator::new(1.0, Default::default(), [1, 1], vec![]);
            let mut mesh = egui::Mesh::default();
            t.tessellate_shape(Shape::closed_line(pts, Stroke::new(10.0, Color32::BLACK)), &mut mesh);
            mesh.vertices.iter().map(|v| v.pos.x).fold(f32::MIN, f32::max)
        };
        // A sliver: its tip at x = 300, the width 10.
        let sliver = vec![pos2(0.0, 0.0), pos2(300.0, 10.0), pos2(0.0, 20.0)];
        assert!(reach(sliver.clone()) > 400.0, "egui alone mitres far past the tip");
        let r = reach(round_corners(sliver, true, 10.0));
        assert!(r < 300.0 + 5.0 + 2.0, "rounded: within the half-width of the tip, got {r}");
        // Gentle corners are left alone; so is a full reversal's neighbourhood.
        let square = vec![pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(100.0, 100.0), pos2(0.0, 100.0)];
        assert_eq!(round_corners(square.clone(), true, 10.0).len(), 4 * (1 + arc_steps(std::f32::consts::FRAC_PI_2, 10.0)));
        assert_eq!(arc_steps(std::f32::consts::FRAC_PI_2, 10.0), 3);
        assert_eq!(arc_steps(std::f32::consts::FRAC_PI_2, 1.0), 2);
        assert_eq!(arc_steps(85.0_f32.to_radians(), 1.0), 2, "at least two, though one would do");
        assert_eq!(arc_steps(std::f32::consts::PI, 400.0), 15, "never more than before");
        let gentle = vec![pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(200.0, 30.0)];
        assert_eq!(round_corners(gentle.clone(), false, 10.0), gentle);
        // Zoomed out, a 1 px outline on a sliver too.
        let thin_reach = |pts: Vec<Pos2>| {
            let mut t = egui::epaint::Tessellator::new(1.0, Default::default(), [1, 1], vec![]);
            let mut mesh = egui::Mesh::default();
            t.tessellate_shape(Shape::closed_line(pts, Stroke::new(1.2, Color32::BLACK)), &mut mesh);
            mesh.vertices.iter().map(|v| v.pos.x).fold(f32::MIN, f32::max)
        };
        let sliver = vec![pos2(0.0, 0.0), pos2(300.0, 2.0), pos2(0.0, 4.0)];
        assert!(thin_reach(sliver.clone()) > 310.0, "egui alone mitres past the tip");
        let r = thin_reach(round_corners(sliver, true, 1.2));
        assert!(r < 300.0 + 3.0, "rounded: at the tip, got {r}");
        // A polygon just begun, the pointer a pixel or two off its second point:
        // nothing reaches past its two points.
        for off in [vec2(0.6, 0.0), vec2(1.0, 0.3), vec2(2.0, -1.0), vec2(0.3, 0.8), vec2(3.0, 0.2)] {
            let (a, b) = (pos2(160.0, 395.0), pos2(183.0, 262.0));
            let tri = vec![a, b, b + off];
            let mut t = egui::epaint::Tessellator::new(1.0, Default::default(), [1, 1], vec![]);
            let mut mesh = egui::Mesh::default();
            t.tessellate_shape(convex_fill(tri.clone(), Color32::BLACK), &mut mesh);
            t.tessellate_shape(Shape::closed_line(round_corners(thin(tri), true, 2.0), Stroke::new(2.0, Color32::BLACK)), &mut mesh);
            let bounds = Rect::from_two_pos(a, b + off).expand(4.0);
            assert!(mesh.vertices.iter().all(|v| bounds.contains(v.pos)), "{off:?}: reaches past its points");
        }
        let back = vec![pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(0.0, 0.0)];
        assert!(reach(round_corners(back, false, 10.0)) < 100.0 + 5.0 + 2.0);
        // Fewer steps, still round: past a square's corner (both its edges), the
        // outline stays within the half-width (and egui's half-pixel feather)
        // of the corner, give or take the fifth of a pixel allowed.
        for w in [0.7, 1.0, 2.0, 4.0, 10.0, 30.0] {
            let mut t = egui::epaint::Tessellator::new(1.0, Default::default(), [1, 1], vec![]);
            let mut mesh = egui::Mesh::default();
            t.tessellate_shape(stroke_shape(square.clone(), true, Stroke::new(w, Color32::BLACK)), &mut mesh);
            let far = mesh.vertices.iter().filter(|v| v.pos.x > 100.0 && v.pos.y < 0.0).map(|v| v.pos.distance(pos2(100.0, 0.0))).fold(0.0, f32::max);
            assert!(far <= w.max(1.0) / 2.0 + 0.5 + 0.2 + 0.01, "{w} wide: {far} from the corner");
        }
    }

    /// A sliver's fill stays on the sliver: egui's anti-aliased fill would
    /// mitre its sharp corners hundreds of pixels out.
    #[test]
    fn a_slivers_fill_stays_put() {
        let reach = |shape: Shape| {
            let mut t = egui::epaint::Tessellator::new(1.0, Default::default(), [1, 1], vec![]);
            let mut mesh = egui::Mesh::default();
            t.tessellate_shape(shape, &mut mesh);
            mesh.vertices.iter().map(|v| v.pos.x.abs()).fold(0.0, f32::max)
        };
        let sliver = vec![pos2(0.0, 0.0), pos2(300.0, 0.0), pos2(301.0, 0.5)];
        assert!(reach(Shape::convex_polygon(sliver.clone(), Color32::BLACK, Stroke::NONE)) > 400.0, "egui alone");
        assert!(reach(convex_fill(sliver, Color32::BLACK)) <= 301.0);
        let square = vec![pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(100.0, 100.0), pos2(0.0, 100.0)];
        assert!(matches!(convex_fill(square, Color32::BLACK), Shape::Path(_)), "ordinary shapes keep anti-aliasing");
    }

    /// A polygon just begun, the pointer anywhere from on its second point to a
    /// few pixels off: neither outline nor fill reaches past its points.
    #[test]
    fn a_polygon_just_begun_stays_on_its_points() {
        for (a, b) in [(pos2(160.0, 395.0), pos2(183.0, 262.0)), (pos2(10.0, 10.0), pos2(300.0, 10.0)), (pos2(10.0, 10.0), pos2(10.0, 300.0))] {
            for r in [0.0, 0.001, 0.01, 0.05, 0.1, 0.2, 0.3, 0.45, 0.5, 0.7, 1.0, 1.5, 2.0, 3.0, 5.0] {
                for k in 0..16 {
                    let c = b + Vec2::angled(k as f32 * std::f32::consts::TAU / 16.0) * r;
                    let tri = vec![a, b, c];
                    let within = |mesh: &egui::Mesh, pad: f32| {
                        let bounds = Rect::from_points(&tri).expand(pad);
                        mesh.vertices.iter().all(|v| bounds.contains(v.pos))
                    };
                    for w in [1.0, 2.0, 4.0] {
                        let mut t = egui::epaint::Tessellator::new(1.0, Default::default(), [1, 1], vec![]);
                        let mut mesh = egui::Mesh::default();
                        t.tessellate_shape(stroke_shape(thin(tri.clone()), true, Stroke::new(w, Color32::BLACK)), &mut mesh);
                        assert!(within(&mesh, w + 2.0), "outline, {r} px off at {k}/16, {w} wide");
                    }
                    let mut t = egui::epaint::Tessellator::new(1.0, Default::default(), [1, 1], vec![]);
                    let mut mesh = egui::Mesh::default();
                    t.tessellate_shape(convex_fill(tri.clone(), Color32::BLACK), &mut mesh);
                    assert!(within(&mesh, 2.0), "fill, {r} px off at {k}/16");
                }
            }
        }
    }

    #[test]
    fn polylines_and_polygons_are_clicked_out() {
        let mut app = app();
        app.set_tool(Tool::Polyline);
        for p in [pos2(100.0, 100.0), pos2(200.0, 100.0), pos2(200.0, 200.0)] {
            app.click(p, false, PLAIN);
        }
        app.click(pos2(200.0, 200.0), true, PLAIN);
        assert!(app.building.is_none());
        assert_eq!(polys(&app), vec![(vec![pos2(100.0, 100.0), pos2(200.0, 100.0), pos2(200.0, 200.0)], false)]);
        // Quick clicks on different corners (egui calls the second a double-click)
        // keep the line going: only a double-click on the last point finishes it.
        app.click(pos2(100.0, 500.0), false, PLAIN);
        app.click(pos2(200.0, 500.0), true, PLAIN);
        app.click(pos2(200.0, 600.0), true, PLAIN);
        assert_eq!(app.building.as_ref().map(|(_, p)| p.len()), Some(3), "still one line");
        app.click(pos2(200.0, 600.0), true, PLAIN);
        assert!(app.building.is_none());
        assert_eq!(polys(&app)[1], (vec![pos2(100.0, 500.0), pos2(200.0, 500.0), pos2(200.0, 600.0)], false));
        app.annots.pop();
        // A polyline clicked back to its first point closes, as a polygon.
        for p in [pos2(100.0, 300.0), pos2(150.0, 300.0), pos2(150.0, 350.0), pos2(101.0, 301.0)] {
            app.click(p, false, PLAIN);
        }
        assert!(app.building.is_none());
        assert_eq!(polys(&app)[1], (vec![pos2(100.0, 300.0), pos2(150.0, 300.0), pos2(150.0, 350.0)], true));
        app.annots.pop();
        // A polygon closes on its first point and takes the tool's fill.
        app.set_tool(Tool::Polygon);
        app.fill_alpha = 100;
        app.set_fill(Some(1));
        for p in [pos2(300.0, 300.0), pos2(400.0, 300.0), pos2(350.0, 400.0), pos2(301.0, 301.0)] {
            app.click(p, false, PLAIN);
        }
        let ps = polys(&app);
        assert_eq!(ps.len(), 2);
        assert_eq!(ps[1], (vec![pos2(300.0, 300.0), pos2(400.0, 300.0), pos2(350.0, 400.0)], true));
        let a = app.annots.last().unwrap().clone();
        assert_eq!(a.style.fill, Some(Fill { color: COLORS[1].0, alpha: 100 }));
        // Filled, so clicking inside selects it; the open polyline's inside doesn't count.
        app.set_tool(Tool::Select);
        app.click(pos2(350.0, 330.0), false, PLAIN);
        assert_eq!(app.selected, vec![a.id]);
        app.click(pos2(150.0, 150.0), false, PLAIN);
        assert!(app.selected.is_empty());
        // Vertices are handles.
        app.selected = vec![a.id];
        let id = a.id;
        drag(&mut app, pos2(350.0, 400.0), pos2(350.0, 450.0), PLAIN);
        assert_eq!(polys(&app)[1].0[2], pos2(350.0, 450.0));
        assert_eq!(app.find(id).unwrap().kind_name(), "Polygon");
    }

    #[test]
    fn fill_applies_to_selected_shapes_that_take_one() {
        let mut app = app();
        let r = rect(&mut app, 100.0, 100.0);
        let l = app.add(0, Kind::Line { a: pos2(0.0, 0.0), b: pos2(50.0, 50.0) });
        assert!(app.find(r).unwrap().style.fill.is_none(), "no fill until one is chosen");
        app.selected = vec![r, l];
        app.set_fill(Some(COLORS.len()));
        assert_eq!(app.find(r).unwrap().style.fill.map(|f| f.color), Some(WHITE));
        assert!(app.find(l).unwrap().style.fill.is_none(), "lines take no fill");
        app.set_fill_alpha(255);
        assert_eq!(app.find(r).unwrap().style.fill.map(|f| f.alpha), Some(255));
        app.undo();
        assert_eq!(app.find(r).unwrap().style.fill.map(|f| f.alpha), Some(128), "opacity undoes on its own");
        // A new color keeps the markup's opacity.
        app.selected = vec![r];
        app.fill_alpha = 10;
        app.set_fill(Some(1));
        assert_eq!(app.find(r).unwrap().style.fill, Some(Fill { color: COLORS[1].0, alpha: 128 }));
        app.set_fill(None);
        assert!(app.find(r).unwrap().style.fill.is_none());
        assert!(app.find(r).unwrap().style.is_plain(), "plain style is left out of the markups file");
        // None clears a callout's white box too, and the toolbar says so.
        let c = callout(&mut app, pos2(300.0, 300.0), pos2(400.0, 400.0));
        app.selected = vec![c];
        assert_eq!(app.shown_fill(), Some(Fill { color: WHITE, alpha: 255 }));
        app.set_fill(None);
        assert_eq!(app.shown_fill(), None);
        let box_fill = app.find(c).unwrap().prims().into_iter().find_map(|p| match p {
            Prim::Fill { alpha, outline: Some(_), .. } => Some(alpha),
            _ => None,
        });
        assert_eq!(box_fill, Some(0), "the box keeps its outline but no fill");
        // Opacity never reaches zero, so a fill can always be turned back up.
        let r2 = rect(&mut app, 400.0, 100.0);
        app.selected = vec![r2];
        app.set_fill(Some(2));
        app.set_fill_alpha(0);
        assert!(app.shown_fill().is_some_and(|f| f.alpha == MIN_FILL_ALPHA));
        // With nothing selected, a callout's opacity sticks for the next ones.
        app.selected.clear();
        app.set_tool(Tool::Callout);
        app.set_fill_alpha(51);
        assert_eq!(app.shown_fill(), Some(Fill { color: WHITE, alpha: 51 }));
        let c2 = callout(&mut app, pos2(300.0, 500.0), pos2(400.0, 600.0));
        assert_eq!(app.find(c2).unwrap().effective_fill(), Some(Fill { color: WHITE, alpha: 51 }));
    }

    #[test]
    fn line_types_and_hatches_go_where_they_fit() {
        let mut app = app();
        let r = rect(&mut app, 100.0, 100.0);
        let t = app.add(0, Kind::Text { pos: pos2(300.0, 300.0), box_w: 100.0, text: "x".into(), size: 12.0 });
        let dashed = Arc::new(patterns::builtin_line_types()[0].clone());
        let hatch = Arc::new(patterns::builtin_hatches()[1].clone());
        app.selected = vec![r, t];
        app.set_line_type(Some(dashed.clone()));
        app.set_hatch(Some(HatchFill { pattern: hatch.clone(), scale: 1.0 }));
        let (ra, ta) = (app.find(r).unwrap().clone(), app.find(t).unwrap().clone());
        assert_eq!(ra.style.line.as_deref(), Some(&*dashed));
        assert!(ra.style.hatch.is_some());
        assert!(ta.style.line.is_none() && ta.style.hatch.is_none(), "text takes neither");
        assert!(ra.prims().iter().any(|p| matches!(p, Prim::Segments { .. })), "hatched");
        assert!(ra.prims().iter().filter(|p| matches!(p, Prim::Stroke { .. })).count() > 4, "dashed outline");
        // Hatched insides select on click, like filled ones.
        assert_eq!(ra.distance(pos2(150.0, 150.0)), 0.0);
        // The markups file carries the whole pattern, and reads back the same.
        let json = serde_json::to_string(&ra).unwrap();
        let back: Annot = serde_json::from_str(&json).unwrap();
        assert_eq!(back.style, ra.style);
        // New markups with the tool get its line type.
        app.set_tool(Tool::Line);
        app.set_line_type(Some(dashed.clone()));
        let l = app.add(0, Kind::Line { a: pos2(0.0, 0.0), b: pos2(50.0, 0.0) });
        assert!(app.find(l).unwrap().style.line.is_some());
        app.set_tool(Tool::Arrow);
        let ar = app.add(0, Kind::Arrow { a: pos2(0.0, 0.0), b: pos2(50.0, 0.0) });
        assert!(app.find(ar).unwrap().style.line.is_none(), "per tool");
    }

    #[test]
    fn search_results_arrive_in_any_order_and_step_round() {
        let mut app = app();
        app.pages = vec![vec2(600.0, 800.0); 3];
        app.page_y = vec![0.0, 812.0, 1624.0];
        app.find.pending = 3;
        app.find_from = 1;
        let r = |y: f32| vec![Rect::from_min_size(pos2(100.0, y), vec2(40.0, 10.0))];
        // Searched from page 2 (index 1) on: its match is shown first.
        app.on_found(1, vec![r(100.0), r(300.0)]);
        assert_eq!(app.find.cur, Some(0));
        assert!(app.zoom >= 1.4 - 1e-3, "zoomed in to read 10 pt text");
        app.on_found(2, vec![]);
        app.on_found(0, vec![r(50.0)]);
        assert_eq!(app.find.hits.iter().map(|h| h.0).collect::<Vec<_>>(), vec![0, 1, 1]);
        assert_eq!(app.find.cur, Some(1), "still the same match after page 1's arrived");
        app.step_hit(1);
        app.step_hit(1);
        assert_eq!(app.find.cur, Some(0), "wraps round");
        app.step_hit(-1);
        assert_eq!(app.find.cur, Some(2));
        let y = app.offset.y + app.canvas.height() / (2.0 * app.zoom);
        assert!((y - (812.0 + 305.0)).abs() < 1.0, "centered on it: {y}");
    }

    #[test]
    fn esc_closes_the_find_bar_before_anything_else() {
        let mut app = app();
        let a = rect(&mut app, 100.0, 100.0);
        app.selected = vec![a];
        app.find.open = true;
        app.find.hits = vec![(0, vec![Rect::from_min_size(pos2(0.0, 0.0), vec2(5.0, 5.0))])];
        app.escape();
        assert!(!app.find.open && app.find.hits.is_empty());
        assert_eq!(app.selected, vec![a], "the selection stays for the next Esc");
        app.escape();
        assert!(app.selected.is_empty());
    }

    #[test]
    fn z_zooms_to_the_selection() {
        let mut app = app();
        let a = rect(&mut app, 100.0, 100.0);
        let b = rect(&mut app, 300.0, 100.0);
        app.selected = vec![a, b];
        app.zoom_to_selection();
        let r = app.annots.iter().fold(Rect::NOTHING, |r, x| r.union(x.bounds()));
        let (tl, br) = (app.page_to_screen(0, r.min), app.page_to_screen(0, r.max));
        assert!(app.canvas.contains(tl) && app.canvas.contains(br));
        assert!((br.x - tl.x) > app.canvas.width() - 80.0, "fills the width");
    }

    #[test]
    fn bold_italic_underline_apply_to_notes_and_new_ones() {
        let mut app = app();
        let c = callout(&mut app, pos2(100.0, 100.0), pos2(200.0, 200.0));
        let r = rect(&mut app, 300.0, 300.0);
        app.selected = vec![c, r];
        app.toggle_format(0);
        assert!(app.find(c).unwrap().style.bold);
        assert!(!app.find(r).unwrap().style.bold, "shapes have no text");
        assert_eq!(app.shown_format(), [true, false, false]);
        app.undo();
        assert!(!app.find(c).unwrap().style.bold);
        // With nothing selected it's for the next note.
        app.selected.clear();
        app.toggle_format(2);
        app.set_tool(Tool::Text);
        app.click(pos2(400.0, 100.0), false, PLAIN);
        let t = app.editing.unwrap();
        assert!(app.find(t).unwrap().style.underline);
        // While typing, the toggle is for that note, with the edit's own undo step,
        // and typing carries on.
        let steps = app.undo.len();
        app.edit_needs_focus = false;
        app.toggle_format(1);
        assert!(app.find(t).unwrap().style.italic);
        assert_eq!(app.undo.len(), steps);
        assert!(app.edit_needs_focus);
    }

    /// While typing, B / I / U format the words selected, or else what's typed
    /// next; the toolbar shows the selection's formatting. A whole note toggled
    /// keeps its words' other formatting.
    #[test]
    fn bold_on_the_words_selected_while_typing() {
        let mut app = app();
        let t = app.add(0, Kind::Text { pos: pos2(100.0, 100.0), box_w: 300.0, text: "Seal the sill".into(), size: 12.0 });
        app.start_edit(t);
        app.edit_sel = Some(5..8);
        app.toggle_format(0);
        let fmts = app.find(t).unwrap().style.fmts(13);
        assert!(fmts[5..8].iter().all(|f| f.bold) && !fmts[4].bold && !fmts[8].bold);
        assert_eq!(app.shown_format(), [true, false, false]);
        app.edit_sel = Some(4..9);
        assert_eq!(app.shown_format(), [false, false, false], "not all of it bold");
        // Nothing selected: for what's typed next.
        app.edit_sel = Some(13..13);
        app.toggle_format(1);
        assert_eq!(app.typing, Some(annot::Fmt { italic: true, ..Default::default() }));
        assert_eq!(app.shown_format(), [false, true, false]);
        assert!(app.find(t).unwrap().style.fmts(13).iter().all(|f| !f.italic), "nothing typed yet");
        app.commit_edit();
        // The whole note underlined: the bold word stays bold.
        app.selected = vec![t];
        app.toggle_format(2);
        let fmts = app.find(t).unwrap().style.fmts(13);
        assert!(fmts.iter().all(|f| f.underline) && fmts[5].bold && !fmts[0].bold);
        assert_eq!(app.shown_format(), [false, false, true]);
    }

    #[test]
    fn bold_on_and_off_leaves_a_fitted_note_as_it_was() {
        let mut app = app();
        let t = app.add(0, Kind::Text { pos: pos2(100.0, 100.0), box_w: 192.0, text: "Window head".into(), size: 12.0 });
        app.find_mut(t).unwrap().fit_box_w();
        let before = app.find(t).unwrap().text_box().unwrap();
        // A measurement last in the selection doesn't confuse the toggle.
        let m = app.add(0, Kind::Measure { pts: vec![pos2(0.0, 0.0), pos2(50.0, 0.0)], area: false, name: String::new(), value: String::new(), typed: None, size: 10.0 });
        app.selected = vec![t, m];
        app.toggle_format(0);
        assert_eq!(app.shown_format()[0], true);
        let bold = app.find(t).unwrap().text_box().unwrap();
        assert_eq!(bold.height(), before.height(), "still one line");
        app.toggle_format(0);
        assert!(!app.find(t).unwrap().style.bold);
        assert_eq!(app.find(t).unwrap().text_box().unwrap(), before);
    }

    #[test]
    fn a_snapshot_pastes_back_at_the_size_it_was_taken() {
        let mut app = app();
        // 400 pt wide on a 600 pt sheet: more than a dropped picture's 60%, kept for its scale.
        let px = vec2(400.0, 100.0) / 72.0 * 150.0;
        app.picture_ready(Ok(("sn.png".into(), "Snapshot".into(), px)), Some((0, pos2(300.0, 400.0))), app.picture_epoch, true);
        let Kind::Image { rect, .. } = &app.annots.last().unwrap().kind else { panic!() };
        assert!((rect.width() - 400.0).abs() < 0.01 && (rect.height() - 100.0).abs() < 0.01, "{rect:?}");
    }

    #[test]
    fn a_dropped_picture_fits_the_sheet_and_stays_on_it() {
        let mut app = app();
        // A tall image dropped near the bottom-right corner.
        app.picture_ready(Ok(("ab.png".into(), "Photo".into(), vec2(600.0, 2400.0))), Some((0, pos2(590.0, 790.0))), app.picture_epoch, false);
        let a = app.annots.last().unwrap();
        let Kind::Image { rect, name, .. } = &a.kind else { panic!() };
        assert_eq!(name, "Photo");
        assert!(rect.height() <= 800.0 * 0.6 + 0.01, "{rect:?}");
        assert!(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 800.0)).contains_rect(*rect), "{rect:?}");
        assert!((rect.width() / rect.height() - 0.25).abs() < 1e-3);
        // Two without a spot: placed one after the other.
        app.picture_ready(Ok(("e1.png".into(), "One".into(), vec2(100.0, 100.0))), None, app.picture_epoch, false);
        app.picture_ready(Ok(("e2.png".into(), "Two".into(), vec2(100.0, 100.0))), None, app.picture_epoch, false);
        assert!(matches!(&app.placing, Some(Place::Image { name, .. }) if name == "One"));
        app.click(pos2(200.0, 200.0), false, PLAIN);
        assert!(matches!(&app.placing, Some(Place::Image { name, .. }) if name == "Two"));
        app.click(pos2(300.0, 300.0), false, PLAIN);
        assert!(app.placing.is_none());
        // A very narrow, tall one still fits.
        app.picture_ready(Ok(("f.png".into(), "Tall".into(), vec2(60.0, 2400.0))), Some((0, pos2(300.0, 400.0))), app.picture_epoch, false);
        let Kind::Image { rect, .. } = &app.annots.last().unwrap().kind else { panic!() };
        assert!(rect.height() <= 480.01, "{rect:?}");
        // One still being stored when placing was cancelled is let go.
        let n = app.annots.len();
        let started = app.picture_epoch;
        app.set_tool(Tool::Rect);
        app.picture_ready(Ok(("cd.png".into(), "Old".into(), vec2(100.0, 100.0))), Some((0, pos2(100.0, 100.0))), started, false);
        assert_eq!(app.annots.len(), n);
        assert!(app.placing.is_none());
    }

    #[test]
    fn dragging_a_tab_reorders_and_keeps_the_shown_one_shown() {
        let mut app = app();
        // Four documents, "c" shown; the others parked.
        let mut parked = |name: &str| {
            let mut p = app.park();
            p.path = Some(PathBuf::from(format!("/{name}.pdf")));
            Tab { parked: Some(p), view_of: None }
        };
        let (a, b, d) = (parked("a"), parked("b"), parked("d"));
        app.tabs = vec![a, b, Tab::default(), d];
        app.cur_tab = 2;
        app.path = Some(PathBuf::from("/c.pdf"));
        let names = |app: &App| (0..app.tabs.len()).map(|i| app.tab_name(i)).collect::<Vec<_>>().join(" ").replace(".pdf", "");
        let shown = |app: &App| app.tab_name(app.cur_tab).replace(".pdf", "");
        assert_eq!(names(&app), "a b c d");
        // The shown tab itself.
        app.move_tab(2, 0);
        assert_eq!((names(&app).as_str(), shown(&app).as_str()), ("c a b d", "c"));
        // Others across it, both ways.
        app.move_tab(3, 0);
        assert_eq!((names(&app).as_str(), shown(&app).as_str()), ("d c a b", "c"));
        app.move_tab(0, 3);
        assert_eq!((names(&app).as_str(), shown(&app).as_str()), ("c a b d", "c"));
        // Others not crossing it.
        app.move_tab(1, 2);
        assert_eq!((names(&app).as_str(), shown(&app).as_str()), ("c b a d", "c"));
        // Out of range or in place: nothing.
        app.move_tab(1, 1);
        app.move_tab(9, 0);
        app.move_tab(0, 9);
        assert_eq!((names(&app).as_str(), shown(&app).as_str()), ("c b a d", "c"));
        // Switching still finds each document.
        app.switch_tab(3);
        assert_eq!((names(&app).as_str(), shown(&app).as_str()), ("c b a d", "d"));
        assert!(app.tabs[3].parked.is_none() && app.tabs[0].parked.is_some());
    }

    #[test]
    fn tabs_keep_each_documents_markups_view_and_undo() {
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        let a = rect(&mut app, 100.0, 100.0);
        app.snapshot();
        app.zoom = 2.0;
        app.selected = vec![a];
        // A second document opens in a tab of its own.
        let parked = app.park();
        assert!(app.annots.is_empty() && app.path.is_none() && app.selected.is_empty());
        app.tabs[0].parked = Some(parked);
        app.tabs.push(Tab::default());
        app.cur_tab = 1;
        app.path = Some(PathBuf::from("/b.pdf"));
        app.pages = vec![vec2(600.0, 800.0)];
        app.page_y = vec![0.0];
        app.zoom = 0.5;
        rect(&mut app, 300.0, 300.0);
        rect(&mut app, 400.0, 300.0);
        assert_eq!(app.tab_name(0), "a.pdf");
        assert_eq!(app.tab_name(1), "b.pdf");
        // Back to the first: its markups, zoom, selection and undo come back.
        app.switch_tab(0);
        assert_eq!(app.annots.len(), 1);
        assert_eq!((app.zoom, app.selected.clone()), (2.0, vec![a]));
        assert_eq!(app.undo.len(), 1);
        app.switch_tab(1);
        assert_eq!(app.annots.len(), 2);
        assert_eq!(app.zoom, 0.5);
        // Closing the shown tab shows its neighbour.
        app.close_tab(1);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.path, Some(PathBuf::from("/a.pdf")));
        assert_eq!(app.annots.len(), 1);
        // And closing the last leaves an empty window.
        app.close_tab(0);
        assert!(app.path.is_none() && app.annots.is_empty() && app.tabs.len() == 1);
    }

    /// A tab switched back to shows the pages it had rendered; only the latest
    /// few background tabs keep theirs.
    #[test]
    fn background_tabs_keep_their_rendered_pages() {
        let ctx = egui::Context::default();
        let tex = |name: &str| PageTex { tex: ctx.load_texture(name, egui::ColorImage::filled([4, 4], Color32::WHITE), TextureOptions::LINEAR), scale: 1.0, origin: [0, 0], size: [4, 4], flat: 0 };
        let mut app = app();
        for (i, name) in ["/a.pdf", "/b.pdf", "/c.pdf", "/d.pdf"].iter().enumerate() {
            if i > 0 {
                let parked = app.park();
                app.tabs[app.cur_tab].parked = Some(parked);
                app.trim_parked_tex();
                app.tabs.push(Tab::default());
                app.cur_tab = i;
                app.pages = vec![vec2(600.0, 800.0)];
                app.page_y = vec![0.0];
            }
            app.path = Some(PathBuf::from(name));
            app.base.insert(0, tex(name));
            app.thumbs.insert(0, tex(name));
        }
        let kept: Vec<bool> = app.tabs[..3].iter().map(|t| !t.parked.as_ref().unwrap().view.base.is_empty()).collect();
        assert_eq!(kept, [false, true, true], "the two latest background tabs keep theirs");
        app.switch_tab(2);
        assert!(app.base.contains_key(&0) && app.thumbs.contains_key(&0), "shown at once");
        app.switch_tab(0);
        assert!(app.base.is_empty(), "rendered again");
    }

    /// Split screen: a second view of the document, each pane with its own
    /// place and renders; picking another tab in the active pane leaves the
    /// first document in the other; clicking its tab (or pane) swaps them.
    #[test]
    fn split_screen_shows_two_places_or_two_documents() {
        let ctx = egui::Context::default();
        let img = || Arc::new(egui::ColorImage::filled([4, 4], Color32::WHITE));
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 1;
        let a = rect(&mut app, 100.0, 100.0);
        app.zoom = 2.0;
        app.toggle_split();
        let (ga, va) = (app.generation, app.view_id);
        let vb = app.other.as_ref().unwrap().view.id;
        assert_ne!(va, vb, "two views, told apart");
        assert_eq!(app.with_other(|o| (o.zoom, o.annots.len())), Some((2.0, 1)), "the same document, where this one is");
        // Each pane's renders go to it.
        app.route_render(&ctx, ga, vb, 0, 1.0, [0, 0], Layer::Base, img(), 0);
        assert!(app.base.is_empty());
        assert_eq!(app.with_other(|o| o.base.len()), Some(1));
        app.route_render(&ctx, ga, va, 0, 1.0, [0, 0], Layer::Base, img(), 0);
        assert_eq!(app.base.len(), 1);
        // The other pane becomes the active one: views trade places, the document stays.
        app.with_other(|o| o.zoom = 0.5);
        app.activate_other();
        assert!(!app.active_left);
        assert_eq!((app.zoom, app.view_id), (0.5, vb));
        assert_eq!(app.with_other(|o| (o.zoom, o.view_id)), Some((2.0, va)));
        // A second document in the active pane: the first stays in the other, at its place.
        let parked = app.park();
        let mut parked = parked;
        app.leaving_shown_doc(&mut parked);
        app.tabs[0].parked = Some(parked);
        app.tabs.push(Tab::default());
        app.cur_tab = 1;
        app.path = Some(PathBuf::from("/b.pdf"));
        app.generation = 2;
        app.pages = vec![vec2(600.0, 800.0)];
        app.page_y = vec![0.0];
        rect(&mut app, 300.0, 300.0);
        rect(&mut app, 400.0, 300.0);
        assert_eq!(app.other.as_ref().unwrap().doc, Some(ga));
        assert_eq!(app.with_other(|o| (o.path.clone(), o.annots.len(), o.zoom, o.view_id)), Some((Some(PathBuf::from("/a.pdf")), 1, 2.0, va)));
        assert_eq!(app.annots.len(), 2, "b's markups here");
        // Renders for a's view reach it in the other pane.
        app.route_render(&ctx, ga, va, 0, 2.0, [0, 0], Layer::Base, img(), 0);
        assert_eq!(app.with_other(|o| o.base.get(&0).map(|t| t.scale)), Some(Some(2.0)));
        // Clicking a's tab makes its pane the active one; b goes to the other,
        // its thumbnails on their way forgotten (the worker drops them) so
        // they're asked for again when it's back.
        app.req_thumb.insert(0);
        app.switch_tab(0);
        assert_eq!(app.with_other(|o| o.req_thumb.len()), Some(0));
        assert_eq!((app.cur_tab, app.path.clone(), app.annots.len()), (0, Some(PathBuf::from("/a.pdf")), 1));
        assert!(app.find(a).is_some());
        assert_eq!(app.other.as_ref().unwrap().doc, Some(2));
        assert_eq!(app.with_other(|o| o.annots.len()), Some(2));
        // A shown document's tab dropped on the other side: the two trade sides.
        let left = app.active_left;
        app.drop_tab_on_pane(1, false);
        assert_eq!((app.active_left, app.cur_tab, app.other.as_ref().unwrap().doc), (!left, 0, Some(2)), "b to the side it was dropped on");
        app.drop_tab_on_pane(0, true);
        assert_eq!(app.active_left, left, "and a back");
        // Dropped on its own side: stays.
        app.drop_tab_on_pane(1, true);
        app.drop_tab_on_pane(0, false);
        assert_eq!((app.active_left, app.cur_tab, app.other.as_ref().unwrap().doc), (left, 0, Some(2)));
        // Closing b, shown in the other pane: that pane shows a again.
        app.close_tab(1);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.other.as_ref().unwrap().doc, None);
        assert_eq!(app.with_other(|o| o.annots.len()), Some(1));
        app.toggle_split();
        assert!(app.other.is_none() && app.active_left);
    }

    /// Split screen scrolling together: same page moves the other side only
    /// when the page changes; same view matches place and zoom on the page,
    /// whichever side moved; off leaves them alone.
    #[test]
    fn split_sides_scroll_together_by_page_or_view() {
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 1;
        three_pages(&mut app);
        app.canvas = Rect::from_min_size(Pos2::ZERO, vec2(700.0, 500.0));
        app.zoom = 1.0;
        app.goto_page(0);
        app.toggle_split();
        app.with_other(|o| o.canvas = Rect::from_min_size(pos2(700.0, 0.0), vec2(700.0, 500.0)));
        let other_page = |app: &mut App| app.with_other(|o| o.current_page()).unwrap();
        // Off: the other side stays.
        app.goto_page(2);
        app.sync_split(false);
        assert_eq!(other_page(&mut app), 0);
        // Same page: it follows to page 3, and scrolling within that page doesn't drag it along.
        app.set_split_sync(SplitSync::Page);
        app.sync_split(false);
        assert_eq!(other_page(&mut app), 2);
        let there = app.with_other(|o| o.offset).unwrap();
        app.offset.y += 40.0;
        app.sync_split(false);
        assert_eq!(app.with_other(|o| o.offset), Some(there), "same page: no nudge");
        // The other side going to page 2 brings this one along.
        app.with_other(|o| o.goto_page(1));
        app.sync_split(false);
        assert_eq!(app.current_page(), 1);
        // Same view: the other side takes this one's place on the page and zoom.
        app.set_split_sync(SplitSync::View);
        app.zoom = 2.0;
        app.offset = app.page_doc_rect(1).min.to_vec2() + vec2(50.0, 120.0);
        app.sync_split(false);
        let mine = (app.zoom, app.offset);
        assert_eq!(app.with_other(|o| (o.zoom, o.offset)), Some(mine));
        // And the other way round, when only the other side moves.
        app.with_other(|o| o.offset.y += 30.0);
        app.sync_split(false);
        assert_eq!(app.offset.y, mine.1.y + 30.0);
        assert_eq!(app.with_other(|o| (o.zoom, o.offset)), Some((app.zoom, app.offset)));
        // Making the other side active moves nothing, nor does a fit of a document just opened.
        app.with_other(|o| o.offset.x -= 25.0);
        let before = (app.offset, app.with_other(|o| o.offset).unwrap());
        app.activate_other();
        app.sync_split(false);
        assert_eq!((app.with_other(|o| o.offset).unwrap(), app.offset), before, "a click on a side moves neither");
        app.zoom = 0.7;
        app.sync_split(true);
        assert_eq!(app.with_other(|o| o.zoom), Some(2.0), "fitted: not followed");
        app.activate_other();
        // The other side sent somewhere by the app (a page opened there): absorbed, not followed.
        app.with_other(|o| o.goto_page(2));
        let (v, p) = app.with_other(|o| ((o.zoom, o.offset), o.top_page())).unwrap();
        app.sync_absorb_other(v, p);
        let mine = app.offset;
        app.sync_split(false);
        assert_eq!(app.offset, mine);
        assert!(app.prefs_dirty, "the choice is saved");
        // Off again: independent.
        app.set_split_sync(SplitSync::Off);
        app.offset.y += 100.0;
        app.sync_split(false);
        assert_ne!(app.with_other(|o| o.offset), Some(app.offset));
    }

    /// Same page with short landscape sheets (the page in the middle of a fit-width
    /// view is the next one): the other side goes to the page brought to the top.
    #[test]
    fn same_page_matches_the_page_at_the_top() {
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 1;
        app.pages = vec![vec2(2592.0, 1728.0); 8];
        (app.page_y, app.doc_w, app.doc_h) = layout(&app.pages);
        app.canvas = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 900.0));
        app.fit_width();
        app.toggle_split();
        app.with_other(|o| {
            o.canvas = Rect::from_min_size(pos2(400.0, 0.0), vec2(1000.0, 900.0));
            o.fit_width();
        });
        app.set_split_sync(SplitSync::Page);
        app.sync_split(false);
        assert_eq!((app.top_page(), app.with_other(|o| o.top_page())), (0, Some(0)));
        app.goto_page(3);
        app.clamp_offset();
        app.sync_split(false);
        assert_eq!(app.with_other(|o| o.top_page()), Some(3));
        // Nudging the other side within its page leaves this one where it is.
        let mine = app.offset;
        app.with_other(|o| o.offset.y += 5.0);
        app.sync_split(false);
        assert_eq!(app.offset, mine);
        // The last page: the wide side can't bring it to its top. Nudging it doesn't pull this one back.
        app.goto_page(7);
        app.clamp_offset();
        app.sync_split(false);
        let mine = app.offset;
        let theirs = app.with_other(|o| o.top_page()).unwrap();
        app.with_other(|o| {
            o.offset.y -= 5.0;
            o.clamp_offset();
        });
        app.sync_split(false);
        assert_eq!(app.offset, mine, "the other side stayed on page {theirs}");
        // Resized (the window, the divider, a panel shown): a new start, nothing follows.
        app.set_split_sync(SplitSync::View);
        app.sync_split(false);
        let theirs = app.with_other(|o| (o.zoom, o.offset));
        app.canvas = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 900.0));
        app.clamp_offset();
        app.sync_split(false);
        assert_eq!(app.with_other(|o| (o.zoom, o.offset)), theirs);
        // Another page tab of the same document in this side: nothing follows either.
        app.view_id += 1;
        app.goto_page(1);
        app.sync_split(false);
        assert_eq!(app.with_other(|o| (o.zoom, o.offset)), theirs);
    }

    /// The top page stays the one brought to the top however far out the view is.
    #[test]
    fn the_top_page_is_the_one_brought_there_at_any_zoom() {
        let mut app = app();
        app.pages = vec![vec2(2592.0, 1728.0); 12];
        (app.page_y, app.doc_w, app.doc_h) = layout(&app.pages);
        for (w, h) in [(400.0, 1300.0), (200.0, 900.0), (540.0, 1800.0), (1400.0, 600.0)] {
            app.canvas = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
            app.fit_width();
            for i in [0, 3, 8] {
                app.goto_page(i);
                assert_eq!(app.top_page(), i, "{w}x{h}");
            }
        }
        app.zoom = 0.02;
        app.goto_page(5);
        assert_eq!(app.top_page(), 5);
    }

    fn three_pages(app: &mut App) {
        app.pages = vec![vec2(600.0, 800.0); 3];
        (app.page_y, app.doc_w, app.doc_h) = layout(&app.pages);
    }

    /// A page opened in a new tab: another view of the same document, sharing
    /// its markups; closing one of its tabs leaves the document open.
    #[test]
    fn a_page_opens_in_a_tab_of_its_own_on_the_same_document() {
        let mut app = app();
        three_pages(&mut app);
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 1;
        let a = rect(&mut app, 100.0, 100.0);
        app.zoom = 2.0;
        let first_view = app.view_id;
        app.open_page_in_tab(2);
        assert_eq!((app.tabs.len(), app.cur_tab), (2, 1));
        assert_eq!(app.current_page(), 2);
        assert_ne!(app.view_id, first_view, "a view of its own");
        assert_eq!(app.tab_name(0), "a.pdf");
        assert_eq!((app.tab_page(0), app.tab_page(1)), (Some(0), Some(2)), "told apart by page");
        // Markups are shared: one added here is there in the first tab.
        let b = rect(&mut app, 200.0, 2 as f32 * 810.0 + 100.0);
        app.switch_tab(0);
        assert_eq!((app.cur_tab, app.view_id, app.current_page()), (0, first_view, 0));
        assert!(app.find(a).is_some() && app.find(b).is_some());
        // A second document, then back to the page tab: the document comes with it.
        let mut parked = app.park();
        app.leaving_shown_doc(&mut parked);
        app.tabs[0].parked = Some(parked);
        app.tabs.push(Tab::default());
        app.cur_tab = 2;
        app.path = Some(PathBuf::from("/b.pdf"));
        app.generation = 2;
        app.switch_tab(1);
        assert_eq!((app.cur_tab, app.path.clone(), app.current_page(), app.annots.len()), (1, Some(PathBuf::from("/a.pdf")), 2, 2));
        assert!(app.tabs[0].view_of.is_some() && app.tabs[0].parked.is_none(), "the first tab keeps only its view");
        assert_eq!(app.tab_name(0), "a.pdf");
        assert_eq!(app.tab_page(0), Some(0));
        // Closing a background tab that holds a document's state hands it on.
        app.switch_tab(2);
        assert!(app.tabs[1].parked.is_some());
        app.close_tab(1);
        assert_eq!(app.tabs.len(), 2);
        assert!(app.tabs[0].parked.is_some(), "the remaining tab of a.pdf holds it now");
        assert_eq!(app.tab_page(0), None, "one tab: no page shown");
        app.switch_tab(0);
        assert_eq!((app.path.clone(), app.annots.len(), app.current_page()), (Some(PathBuf::from("/a.pdf")), 2, 0));
        // And closing the shown one of two tabs on a document keeps the document.
        app.open_page_in_tab(1);
        app.close_tab(1);
        assert_eq!((app.tabs.len(), app.cur_tab, app.current_page(), app.annots.len()), (2, 0, 0, 2));
        assert!(app.tabs.iter().all(|t| t.view_of.is_none()));
    }

    /// Closing the shown document's tab when its neighbour is another view of a
    /// background document shows that document.
    #[test]
    fn closing_beside_a_page_tab_brings_its_document() {
        let mut app = app();
        three_pages(&mut app);
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 1;
        rect(&mut app, 100.0, 100.0);
        app.open_page_in_tab(2);
        // b.pdf opens after a's two tabs, and is closed.
        let parked = app.park();
        app.tabs[1].parked = Some(parked);
        app.tabs.push(Tab::default());
        app.cur_tab = 2;
        app.path = Some(PathBuf::from("/b.pdf"));
        app.generation = 2;
        app.close_tab(2);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.cur_tab, 1);
        assert_eq!((app.path.clone(), app.annots.len()), (Some(PathBuf::from("/a.pdf")), 1));
    }

    /// Settings for the wheel: it scrolls (Ctrl zooms) or, as in Revu, zooms
    /// (Ctrl scrolls), at the speed chosen; a document opens fitted as chosen.
    #[test]
    fn the_wheel_scrolls_or_zooms_as_set_and_documents_open_as_set() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let mut t = 0.0;
        // The panes take the window but a 150-point strip on the left (the sidebar).
        let mut frame = |app: &mut App, events: Vec<egui::Event>, modifiers: egui::Modifiers| {
            t += 1.0 / 60.0;
            let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1350.0, 900.0))), time: Some(t), predicted_dt: 1.0 / 60.0, events: [vec![egui::Event::ModifiersChanged(modifiers)], events].concat(), ..Default::default() };
            app.adjust_wheel(&ctx, &mut input);
            ctx.run_ui(input, |ui| {
                let r = Rect::from_min_max(pos2(150.0, 0.0), pos2(1350.0, 900.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| app.panes(ui, t));
            })
            .textures_delta
            .clear();
        };
        type Frame<'a> = dyn FnMut(&mut App, Vec<egui::Event>, egui::Modifiers) + 'a;
        // A notch of the wheel at `at` with `held` down, then `after` held while it eases out over the drawing.
        let turn = |app: &mut App, frame: &mut Frame, at: Pos2, held: egui::Modifiers, after: egui::Modifiers| {
            let before = (app.zoom, app.offset);
            let wheel = egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -120.0), modifiers: held, phase: egui::TouchPhase::Move };
            frame(app, vec![egui::Event::PointerMoved(at), wheel], held);
            for _ in 0..40 {
                frame(app, vec![egui::Event::PointerMoved(pos2(700.0, 400.0))], after);
            }
            (app.zoom / before.0, (app.offset.y - before.1.y) * app.zoom)
        };
        let on = pos2(700.0, 400.0);
        let (none, ctrl) = (egui::Modifiers::NONE, egui::Modifiers::COMMAND);
        let fresh = |frame: &mut Frame, f: &dyn Fn(&mut App)| {
            let mut app = with_pages(app(), &[vec2(600.0, 800.0); 6]);
            app.path = Some(PathBuf::from("/a.pdf"));
            f(&mut app);
            frame(&mut app, vec![egui::Event::PointerMoved(on)], egui::Modifiers::NONE);
            app.goto_page(2);
            app
        };
        // As it was: the wheel scrolls, Ctrl+wheel zooms.
        let mut app = fresh(&mut frame, &|_| {});
        let (z, plain) = turn(&mut app, &mut frame, on, none, none);
        assert!(z == 1.0 && plain > 0.0, "{z} {plain}");
        let (z, _) = turn(&mut app, &mut frame, on, ctrl, ctrl);
        assert!(z < 1.0, "Ctrl+wheel down zooms out: {z}");
        // The wheel zooms, Ctrl+wheel scrolls (as far as the wheel did).
        let mut app = fresh(&mut frame, &|a| a.prefs.wheel_zooms = true);
        let (z, dy) = turn(&mut app, &mut frame, on, none, none);
        assert!(z < 1.0, "the wheel down zooms out: {z} {dy}");
        app.goto_page(2);
        let (z, dy) = turn(&mut app, &mut frame, on, ctrl, ctrl);
        assert!(z == 1.0 && (dy - plain).abs() < plain * 0.02, "Ctrl+wheel scrolls: {z} {dy} vs {plain}");
        // Ctrl let go while it eases out: still a scroll; pressed during a zoom: still a zoom.
        app.goto_page(2);
        let (z, dy) = turn(&mut app, &mut frame, on, ctrl, none);
        assert!(z == 1.0 && (dy - plain).abs() < plain * 0.02, "{z} {dy}");
        let (z, _) = turn(&mut app, &mut frame, on, none, ctrl);
        assert!(z < 1.0, "{z}");
        // Turned over the sidebar, easing out over the drawing: the drawing stays.
        app.goto_page(2);
        let (z, dy) = turn(&mut app, &mut frame, pos2(60.0, 400.0), none, none);
        assert!(z == 1.0 && dy == 0.0, "{z} {dy}");
        // A touchpad's swipe: sideways first, then a little upright, is a scroll (no zoom);
        // upright first, then sideways, a zoom that the sideways part doesn't add to.
        let swipe_with = |app: &mut App, frame: &mut Frame, parts: [Vec2; 2], keys: [egui::Modifiers; 3]| {
            let z = app.zoom;
            let ev = |d: Vec2, phase, modifiers| egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit: egui::MouseWheelUnit::Point, delta: d, modifiers, phase };
            frame(app, vec![egui::Event::PointerMoved(on), ev(Vec2::ZERO, egui::TouchPhase::Start, keys[0]), ev(parts[0], egui::TouchPhase::Move, keys[1]), ev(parts[1], egui::TouchPhase::Move, keys[2])], keys[2]);
            for _ in 0..5 {
                frame(app, vec![], keys[2]);
            }
            frame(app, vec![ev(Vec2::ZERO, egui::TouchPhase::End, keys[2])], none);
            app.zoom / z
        };
        let swipe = |app: &mut App, frame: &mut Frame, parts: [Vec2; 2]| swipe_with(app, frame, parts, [none; 3]);
        // With Ctrl, a swipe scrolls, however Ctrl comes and goes during it; without, it zooms throughout.
        let down = [vec2(0.0, -40.0), vec2(0.0, -40.0)];
        for keys in [[ctrl; 3], [ctrl, none, none], [ctrl, ctrl, none], [none, ctrl, ctrl]] {
            assert_eq!(swipe_with(&mut app, &mut frame, down, keys), 1.0, "{keys:?}");
        }
        // A gesture whose End came after the pointer left: a Ctrl+wheel notch later still scrolls.
        let ev = |d: Vec2, phase, modifiers| egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit: egui::MouseWheelUnit::Point, delta: d, modifiers, phase };
        frame(&mut app, vec![ev(Vec2::ZERO, egui::TouchPhase::Start, none), ev(vec2(0.0, -40.0), egui::TouchPhase::Move, none), egui::Event::PointerGone, ev(Vec2::ZERO, egui::TouchPhase::End, none)], none);
        for _ in 0..30 {
            frame(&mut app, vec![], none);
        }
        app.goto_page(2);
        let (z, _) = turn(&mut app, &mut frame, on, ctrl, ctrl);
        assert_eq!(z, 1.0);
        let z = swipe_with(&mut app, &mut frame, [vec2(0.0, -40.0), vec2(-30.0, -40.0)], [none, none, ctrl]);
        assert!((z - (-80.0f32 / 200.0).exp()).abs() < 0.01, "Ctrl pressed after it started: still a zoom, upright only: {z}");
        std::thread::sleep(std::time::Duration::from_millis(350));
        assert_eq!(swipe(&mut app, &mut frame, [vec2(-60.0, 0.0), vec2(0.0, -5.0)]), 1.0);
        std::thread::sleep(std::time::Duration::from_millis(350));
        let z = swipe(&mut app, &mut frame, [vec2(0.0, -20.0), vec2(-200.0, 0.0)]);
        assert!((z - (-20.0f32 / 200.0).exp()).abs() < 0.01, "{z}");
        // The overview (over the panes) scrolls with the wheel and keeps Ctrl+wheel to size its pages.
        std::thread::sleep(std::time::Duration::from_millis(350));
        app.toggle_overview();
        let mut input = egui::RawInput {
            events: vec![egui::Event::PointerMoved(on), egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -120.0), modifiers: none, phase: egui::TouchPhase::Move }],
            ..Default::default()
        };
        assert!(!app.pane_rects.is_empty());
        app.new_frame();
        app.adjust_wheel(&ctx, &mut input);
        assert!(matches!(input.events[1], egui::Event::MouseWheel { modifiers, .. } if modifiers == none), "left as it is");
        let ev = |d: Vec2, phase, modifiers| egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit: egui::MouseWheelUnit::Point, delta: d, modifiers, phase };
        let mut input = egui::RawInput { events: vec![ev(Vec2::ZERO, egui::TouchPhase::Start, ctrl), ev(vec2(0.0, -40.0), egui::TouchPhase::Move, ctrl)], ..Default::default() };
        app.adjust_wheel(&ctx, &mut input);
        assert!(matches!(input.events[1], egui::Event::MouseWheel { modifiers, .. } if modifiers.command), "Ctrl+swipe still sizes the overview's pages");
        // A wheel's notch after that gesture (its End lost): egui is told it ended first.
        let mut input = egui::RawInput { events: vec![egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, -1.0), modifiers: ctrl, phase: egui::TouchPhase::Move }], ..Default::default() };
        app.adjust_wheel(&ctx, &mut input);
        assert!(matches!(input.events[0], egui::Event::MouseWheel { phase: egui::TouchPhase::End, .. }) && input.events.len() == 2);
        app.toggle_overview();
        // Faster: further for the same turn.
        let mut fast = fresh(&mut frame, &|a| a.prefs.wheel_speed = 2.0);
        let (_, b) = turn(&mut fast, &mut frame, on, none, none);
        assert!((b - plain * 2.0).abs() < plain * 0.1, "{plain} {b}");
        // Opening: fit width, fit page, actual size.
        for (z, want) in [(OpenZoom::FitWidth, (1200.0 - 24.0) / 600.0), (OpenZoom::FitPage, (900.0 - 24.0) / 800.0), (OpenZoom::ActualSize, 1.0)] {
            let mut app = fresh(&mut frame, &|a| a.prefs.open_zoom = z);
            app.fit_pending = true;
            frame(&mut app, vec![], egui::Modifiers::NONE);
            assert!((app.zoom - want).abs() < 1e-3, "{z:?}: {}", app.zoom);
        }
    }

    /// Carmen: scrolling the page thumbnails, then crossing the inactive pane on the
    /// way back, made that pane the active one. Only a press does now; the wheel
    /// turned over a pane scrolls that pane (the inactive one too) and no other.
    /// And the divider drags to give one side more room.
    #[test]
    fn only_a_press_makes_a_pane_active_and_the_divider_moves() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0); 6]);
        app.path = Some(PathBuf::from("/a.pdf"));
        app.toggle_split();
        app.activate_other();
        assert!(!app.active_left, "the right pane is the active one");
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let mut t = 0.0;
        // The panes take the window but a 150-point strip on the left (the sidebar).
        let mut frame = |app: &mut App, events: Vec<egui::Event>| {
            t += 1.0 / 60.0;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1350.0, 900.0))), time: Some(t), predicted_dt: 1.0 / 60.0, events, ..Default::default() };
            ctx.run_ui(input, |ui| {
                let r = Rect::from_min_max(pos2(150.0, 0.0), pos2(1350.0, 900.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| app.panes(ui, t));
            })
            .textures_delta
            .clear();
        };
        let at = |x: f32, y: f32| egui::Event::PointerMoved(pos2(x, y));
        let wheel = |p: Pos2| vec![egui::Event::PointerMoved(p), egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -120.0), modifiers: egui::Modifiers::NONE, phase: egui::TouchPhase::Move }];
        let other_offset = |app: &mut App| app.with_other(|o| o.offset).unwrap();
        frame(&mut app, vec![at(900.0, 400.0)]);
        frame(&mut app, vec![]);
        let (mine, theirs) = (app.offset, other_offset(&mut app));
        // The wheel over the sidebar, then across the left (inactive) pane while it eases out.
        frame(&mut app, wheel(pos2(60.0, 400.0)));
        for _ in 0..20 {
            frame(&mut app, vec![at(400.0, 400.0)]);
        }
        assert!(!app.active_left, "passing over it changed nothing");
        assert_eq!((app.offset, other_offset(&mut app)), (mine, theirs), "neither pane scrolled");
        // The wheel over the inactive pane scrolls it, and it stays inactive.
        frame(&mut app, wheel(pos2(400.0, 400.0)));
        for _ in 0..20 {
            frame(&mut app, vec![at(900.0, 400.0)]);
        }
        assert!(!app.active_left);
        assert_eq!(app.offset, mine, "the active pane stays put");
        assert!(other_offset(&mut app).y > theirs.y, "the pane it was turned over scrolled");
        // Over the active pane: that one scrolls.
        frame(&mut app, wheel(pos2(900.0, 400.0)));
        for _ in 0..20 {
            frame(&mut app, vec![]);
        }
        assert!(app.offset.y > mine.y);
        // A press makes the left pane the active one.
        let press = |p: Pos2, pressed: bool| egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frame(&mut app, vec![at(400.0, 400.0), press(pos2(400.0, 400.0), true)]);
        frame(&mut app, vec![press(pos2(400.0, 400.0), false)]);
        assert!(app.active_left);
        // The divider (at 750, the middle) taken just right of it, in the right pane's
        // edge, and dragged to 450: the left pane has a quarter.
        frame(&mut app, vec![at(753.0, 400.0)]);
        frame(&mut app, vec![press(pos2(753.0, 400.0), true)]);
        for x in [700.0, 600.0, 450.0] {
            frame(&mut app, vec![at(x, 400.0)]);
        }
        frame(&mut app, vec![press(pos2(450.0, 400.0), false)]);
        assert!((app.split - 0.25).abs() < 0.01, "{}", app.split);
        assert!(app.active_left, "dragging the divider picks no pane");
        assert!((app.canvas.max.x - 449.0).abs() < 1.5, "{:?}", app.canvas);
        // Never past 15%; a double-click evens them again.
        frame(&mut app, vec![at(450.0, 400.0)]);
        frame(&mut app, vec![press(pos2(450.0, 400.0), true)]);
        frame(&mut app, vec![at(160.0, 400.0)]);
        frame(&mut app, vec![press(pos2(160.0, 400.0), false)]);
        assert!((app.split - SPLIT_MIN).abs() < 0.001);
        let x = app.split_x(Rect::from_min_max(pos2(150.0, 22.0), pos2(1350.0, 900.0)));
        // (A second's pause first: clicks before would make it a triple click.)
        for _ in 0..60 {
            frame(&mut app, vec![at(x, 400.0)]);
        }
        for _ in 0..2 {
            frame(&mut app, vec![press(pos2(x, 400.0), true)]);
            frame(&mut app, vec![press(pos2(x, 400.0), false)]);
        }
        assert_eq!(app.split, 0.5);
        // ⇄ swaps the sides, and each keeps its room.
        app.split = 0.3;
        let x = app.split_x(Rect::from_min_max(pos2(150.0, 0.0), pos2(1350.0, 900.0)));
        for _ in 0..60 {
            frame(&mut app, vec![at(x, 11.0)]);
        }
        frame(&mut app, vec![press(pos2(x, 11.0), true)]);
        frame(&mut app, vec![press(pos2(x, 11.0), false)]);
        assert!(!app.active_left);
        assert!((app.split - 0.7).abs() < 1e-6);
    }

    /// A page opened in split view: the other pane shows it, this one stays put.
    #[test]
    fn a_page_opens_in_split_view() {
        let mut app = app();
        three_pages(&mut app);
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 1;
        let view = app.view_id;
        app.overview = true;
        app.open_page_in_split(2);
        assert!(!app.overview);
        assert_eq!(app.other.as_ref().map(|o| (o.doc, o.page)), Some((None, Some(2))));
        let ui_ctx = egui::Context::default();
        install_fonts(&ui_ctx);
        let _ = ui_ctx.run_ui(Default::default(), |ui| {
            app.paint_other(ui, Rect::from_min_size(pos2(500.0, 0.0), vec2(500.0, 1000.0)), 0.0);
        })
        .textures_delta
        .clear();
        assert_eq!(app.with_other(|o| o.current_page()), Some(2));
        assert_eq!((app.view_id, app.current_page(), app.active_left), (view, 0, true));
    }

    #[test]
    fn exports_say_so_in_a_notice_with_the_file() {
        let mut app = app();
        app.status = "Exporting…".into();
        app.status_until = f64::INFINITY;
        app.exported(Ok((PathBuf::from("/x/a_marked.pdf"), Default::default())));
        let n = app.notice.as_ref().unwrap();
        assert!(n.ok && n.until.is_nan() && n.file == Some(PathBuf::from("/x/a_marked.pdf")));
        assert!(n.body.starts_with("a_marked.pdf"));
        assert_eq!(app.status_until, 0.0, "Exporting… is cleared");
        app.exported(Err("disk full".into()));
        let n = app.notice.as_ref().unwrap();
        assert!(!n.ok && n.until == f64::INFINITY && n.file.is_none(), "failures stay until closed");
    }

    #[test]
    fn text_sizes_go_from_4_to_72_and_fit_the_box() {
        let mut app = app();
        app.set_text_size(2.0);
        assert_eq!(app.text_size, annot::TEXT_SIZE_MIN);
        app.set_text_size(100.0);
        assert_eq!(app.text_size, annot::TEXT_SIZE_MAX);
        app.set_text_size(30.0);
        app.step_text_size(1);
        assert_eq!(app.text_size, 32.0);
        app.step_text_size(-1);
        app.step_text_size(-1);
        assert_eq!(app.text_size, 18.0);
        app.set_text_size(12.0);
        // A note in a box drawn wider than its words: fitting grows them to fill it.
        app.set_tool(Tool::Text);
        // (Drawn no taller than a line: no height of its own, so the text fills the width.)
        let (from, to) = (app.page_to_screen(0, pos2(100.0, 100.0)), app.page_to_screen(0, pos2(500.0, 115.0)));
        drag(&mut app, from, to, Mods::default());
        let id = app.editing.unwrap();
        app.find_mut(id).unwrap().kind = Kind::Text { pos: pos2(100.0, 100.0), box_w: 400.0, text: "Seal the sill".into(), size: 12.0 };
        app.commit_edit();
        app.selected = vec![id];
        app.fit_text_to_box();
        let a = app.find(id).unwrap();
        let size = a.text_size().unwrap();
        assert!(size > 24.0, "grew to {size}");
        assert!(a.text_box().unwrap().width() <= 400.0 && a.wrap_w == Some(400.0));
        let lines = annot::NoteLayout::new("Seal the sill", size, a.text_box().unwrap().width(), &a.style).lines.len();
        assert_eq!(lines, 1, "still on one line");
        assert_eq!(app.text_size, size, "the toolbar shows it");
        app.undo();
        assert_eq!(app.find(id).unwrap().text_size(), Some(12.0));
    }

    /// A click with T puts the first line of text where it was clicked, not the box's corner.
    #[test]
    fn a_clicked_note_starts_where_it_was_clicked() {
        let mut app = app();
        app.set_tool(Tool::Text);
        let at = pos2(200.0, 300.0);
        app.click(app.page_to_screen(0, at), false, Mods::default());
        let a = app.find(app.editing.unwrap()).unwrap();
        let Kind::Text { pos, size, .. } = a.kind else { panic!() };
        let first_line_mid = pos + vec2(annot::pad(size), annot::pad(size) + annot::line_h(size) / 2.0);
        assert!((first_line_mid - at).length() < 0.01);
    }

    #[test]
    fn paste_in_place_lands_where_they_were_copied_from() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        app.pages = vec![vec2(600.0, 800.0), vec2(600.0, 800.0)];
        (app.page_y, app.doc_w, app.doc_h) = layout(&app.pages);
        app.canvas = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 2000.0));
        let a = rect(&mut app, 100.0, 100.0);
        app.selected = vec![a];
        app.copy_selection(&ctx, false);
        let text = app.clip.clone().unwrap().0;
        let bb = app.find(a).unwrap().bounds();
        // A step-beside paste first doesn't move where "in place" is.
        app.paste(text.clone(), None);
        // Onto the second page, under the pointer: same spot on that page.
        let at = app.page_to_screen(1, pos2(400.0, 500.0));
        app.paste_in_place(text, Some(at));
        let b = app.find(app.selected[0]).unwrap();
        assert_eq!(b.page, 1);
        assert!((b.bounds().min - bb.min).length() < 0.01, "{:?} vs {:?}", b.bounds(), bb);
    }

    /// Ctrl+Shift+V as egui-winit 0.37 sends it: its key alone (no paste event). It asks
    /// for the clipboard's text, which then pastes in place; with only a picture there,
    /// its release places the picture and the ask is dropped.
    #[test]
    fn ctrl_shift_v_pastes_in_place() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        app.pages = vec![vec2(600.0, 800.0)];
        (app.page_y, app.doc_w, app.doc_h) = layout(&app.pages);
        app.canvas = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 2000.0));
        let a = rect(&mut app, 100.0, 100.0);
        app.selected = vec![a];
        app.copy_selection(&ctx, false);
        let text = app.clip.clone().unwrap().0;
        let m = egui::Modifiers { ctrl: true, command: true, shift: true, ..Default::default() };
        let key = |pressed| egui::Event::Key { key: Key::V, physical_key: None, pressed, repeat: false, modifiers: m };
        let run = |app: &mut App, events| ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.shortcuts(ui.ctx())).textures_delta.clear();
        run(&mut app, vec![egui::Event::ModifiersChanged(m), key(true)]);
        assert_eq!(app.paste_req, Some((true, None)), "the text asked for");
        // eframe answers two frames after the ask.
        run(&mut app, vec![]);
        run(&mut app, vec![egui::Event::Paste(text)]);
        assert_eq!(app.annots.len(), 2);
        let b = app.find(app.selected[0]).unwrap();
        assert!((b.bounds().min - app.find(a).unwrap().bounds().min).length() < 0.01, "in place");
        run(&mut app, vec![key(false)]);
        assert_eq!(app.pictures_in_flight, 0, "and no picture after");
        // A quick tap, press and release in one frame: the text that comes after still goes in place.
        let n = app.annots.len();
        run(&mut app, vec![egui::Event::ModifiersChanged(m), key(true), key(false), egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
        assert_eq!(app.pictures_in_flight, 0);
        let text = app.clip.clone().unwrap().0;
        run(&mut app, vec![]);
        run(&mut app, vec![egui::Event::Paste(text)]);
        assert_eq!(app.annots.len(), n + 1);
        let c = app.find(app.selected[0]).unwrap();
        assert!((c.bounds().min - app.find(a).unwrap().bounds().min).length() < 0.01, "in place");
        assert_eq!(app.v_key, (false, false), "a Ctrl+V's picture after isn't held back");
        // Only a picture there: it comes as such, and is placed.
        run(&mut app, vec![egui::Event::ModifiersChanged(m), key(true), key(false)]);
        let img = std::sync::Arc::new(egui::ColorImage::filled([1, 1], Color32::RED));
        run(&mut app, vec![]);
        run(&mut app, vec![egui::Event::PasteImage(img.clone())]);
        assert_eq!(app.pictures_in_flight, 1);
        assert_eq!(app.paste_req, None);
        // One unasked (a Ctrl+V's, read again as its key comes up) isn't placed twice.
        run(&mut app, vec![egui::Event::PasteImage(img.clone())]);
        assert_eq!(app.pictures_in_flight, 1);
        // An ask with nothing on the clipboard to answer it is dropped: a Ctrl+V's picture later is placed once.
        run(&mut app, vec![key(true), key(false)]);
        run(&mut app, vec![]);
        run(&mut app, vec![]);
        assert!(app.paste_req.is_some(), "still waited for when its answer would come");
        run(&mut app, vec![]);
        assert_eq!(app.paste_req, None);
        run(&mut app, vec![egui::Event::PasteImage(img.clone())]);
        assert_eq!(app.pictures_in_flight, 1);
        // Held, it asks once: its repeats ask nothing more.
        run(&mut app, vec![key(true)]);
        run(&mut app, vec![key(true)]);
        run(&mut app, vec![egui::Event::PasteImage(img.clone())]);
        run(&mut app, vec![egui::Event::PasteImage(img)]);
        run(&mut app, vec![key(false)]);
        assert_eq!(app.pictures_in_flight, 2);
    }

    #[test]
    fn copied_markups_paste_where_the_pointer_is_and_text_becomes_a_note() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        let a = rect(&mut app, 100.0, 100.0);
        app.selected = vec![a];
        app.copy_selection(&ctx, false);
        let (text, _) = app.clip.clone().unwrap();
        assert_eq!(text, "Rectangle");
        let bb = app.find(a).unwrap().bounds();
        let at = app.page_to_screen(0, pos2(300.0, 400.0));
        app.paste(text.clone(), Some(at));
        assert_eq!(app.annots.len(), 2);
        let b = app.selected[0];
        assert_ne!(a, b);
        assert!((app.find(b).unwrap().bounds().min - pos2(300.0, 400.0)).length() < 0.01);
        assert_eq!(app.find(b).unwrap().bounds().size(), bb.size());
        // Pointer off the sheets: beside the original, a step further each time.
        app.paste(text.clone(), None);
        app.paste(text, None);
        let mins: Vec<Pos2> = app.annots[2..].iter().map(|a| a.bounds().min).collect();
        assert!(mins[0] != bb.min && mins[1] != mins[0]);
        // Cut takes them away.
        app.selected = vec![a];
        app.copy_selection(&ctx, true);
        assert!(app.find(a).is_none());
        // Text copied in another program: a note with it, at the pointer.
        app.paste("Check flashing\r".into(), Some(at));
        let n = app.find(app.selected[0]).unwrap();
        assert_eq!(n.text(), "Check flashing");
        assert!(n.text_box().unwrap().contains(pos2(300.0, 400.0)));
        assert!(app.editing.is_none());
    }

    /// A note's box takes a drag on any side or corner, the sides across from
    /// it staying put; the top stops where the text needs it.
    #[test]
    fn a_note_box_resizes_from_every_side() {
        let mut app = app();
        let id = app.add(0, Kind::Text { pos: pos2(100.0, 100.0), box_w: 200.0, text: "Seal the head flashing".into(), size: 12.0 });
        let handle = |app: &App, x: i8, y: i8| App::handles(app.find(id).unwrap()).into_iter().find(|(h, _)| matches!(h, Handle::Box { x: hx, y: hy } if *hx == x && *hy == y)).unwrap();
        assert_eq!(App::handles(app.find(id).unwrap()).len(), 8, "every side's middle and every corner");
        let r = app.find(id).unwrap().text_box().unwrap();
        // The left edge out by 50: wider, the right edge where it was.
        let (h, at) = handle(&app, -1, 0);
        assert_eq!(at, pos2(r.min.x, r.center().y));
        App::apply_handle(app.find_mut(id).unwrap(), h, pos2(50.0, 0.0));
        let b = app.find(id).unwrap().text_box().unwrap();
        assert_eq!((b.min.x, b.max.x, b.min.y), (50.0, r.max.x, r.min.y));
        // The left edge past the right: four letters wide at least.
        App::apply_handle(app.find_mut(id).unwrap(), h, pos2(1000.0, 0.0));
        let b = app.find(id).unwrap().text_box().unwrap();
        assert_eq!((b.width(), b.max.x), (48.0, r.max.x));
        App::apply_handle(app.find_mut(id).unwrap(), h, pos2(r.min.x, 0.0));
        // The top up by 60: taller, the bottom where it was.
        let (h, _) = handle(&app, 0, -1);
        App::apply_handle(app.find_mut(id).unwrap(), h, pos2(0.0, r.min.y - 60.0));
        let b = app.find(id).unwrap().text_box().unwrap();
        assert_eq!((b.min.y, b.max.y, b.width()), (r.min.y - 60.0, r.max.y, r.width()));
        // Down past the text: it stops where the text needs it.
        App::apply_handle(app.find_mut(id).unwrap(), h, pos2(0.0, r.max.y));
        let b = app.find(id).unwrap().text_box().unwrap();
        assert_eq!(b.max.y, r.max.y);
        assert!((b.height() - r.height()).abs() < 0.01, "{} vs {}", b.height(), r.height());
        // A callout's top-left corner: its bottom-right stays, its leader still reaches the box.
        let c = app.add(0, Kind::Callout { anchor: pos2(500.0, 500.0), pos: pos2(200.0, 300.0), box_w: 150.0, text: "Flashing".into(), size: 12.0, leaders: vec![] });
        let r = app.find(c).unwrap().text_box().unwrap();
        let (h, _) = App::handles(app.find(c).unwrap()).into_iter().find(|(h, _)| matches!(h, Handle::Box { x: -1, y: -1 })).unwrap();
        App::apply_handle(app.find_mut(c).unwrap(), h, pos2(150.0, 250.0));
        let b = app.find(c).unwrap().text_box().unwrap();
        assert_eq!((b.min, b.max), (pos2(150.0, 250.0), r.max));
        assert!(app.find(c).unwrap().leader_path().is_some());
    }

    /// Alt+Z draws a note's box tight around its text: a height and width set
    /// by hand go, and the text wraps as it did.
    #[test]
    fn alt_z_fits_a_note_box_to_its_text() {
        let mut app = app();
        let id = app.add(0, Kind::Text { pos: pos2(100.0, 100.0), box_w: 400.0, text: "Seal the head flashing\nat each window".into(), size: 12.0 });
        {
            let a = app.find_mut(id).unwrap();
            a.style.box_h = Some(300.0);
            a.wrap_w = Some(400.0);
        }
        let fits = app.find(id).unwrap().text_box().unwrap();
        assert_eq!(fits.size(), vec2(400.0, 300.0));
        app.selected = vec![id];
        app.run_action(Action::FitBox);
        let a = app.find(id).unwrap();
        let r = a.text_box().unwrap();
        assert!(r.width() < 250.0 && r.height() < 60.0, "{r:?}");
        assert_eq!(r.min, fits.min, "the box stays put");
        assert_eq!((a.style.box_h, a.wrap_w), (None, Some(r.width())));
        let l = annot::NoteLayout::new(a.text(), 12.0, r.width(), &a.style);
        assert_eq!(l.lines.len(), 2, "the text wraps as it did");
        app.undo();
        assert_eq!(app.find(id).unwrap().text_box().unwrap().size(), vec2(400.0, 300.0), "one undo step");
    }

    /// On a box too small for its handles to stand apart, the nearest is picked.
    #[test]
    fn the_nearest_handle_is_picked() {
        let mut app = app();
        let id = app.add(0, Kind::Text { pos: pos2(100.0, 100.0), box_w: 30.0, text: "x".into(), size: 4.0 });
        app.selected = vec![id];
        let r = app.find(id).unwrap().text_box().unwrap();
        assert!(r.height() * app.zoom < 2.0 * HIT_PX, "small enough for handles to overlap");
        let corner = app.hit_handle(0, r.left_top()).map(|(_, h)| h);
        assert!(matches!(corner, Some(Handle::Box { x: -1, y: -1 })), "{corner:?}");
        let corner = app.hit_handle(0, r.right_top()).map(|(_, h)| h);
        assert!(matches!(corner, Some(Handle::Box { x: 1, y: -1 })), "{corner:?}");
    }

    /// A note's box given a height (its bottom edge dragged) keeps its size,
    /// and fitting finds the biggest text that wraps into it.
    #[test]
    fn a_box_with_a_height_keeps_it_and_fits_its_text() {
        let mut app = app();
        let id = app.add(0, Kind::Text { pos: pos2(100.0, 100.0), box_w: 200.0, text: "Seal the head flashing to the jamb at each window".into(), size: 12.0 });
        app.selected = vec![id];
        let r = app.find(id).unwrap().text_box().unwrap();
        // Drag the bottom edge down to make it 150 tall.
        let (h, _) = App::handles(app.find(id).unwrap()).into_iter().find(|(h, _)| matches!(h, Handle::Box { x: 0, y: 1 })).unwrap();
        App::apply_handle(app.find_mut(id).unwrap(), h, pos2(r.center().x, r.min.y + 150.0));
        let a = app.find_mut(id).unwrap();
        a.fit_box_w();
        assert_eq!(a.text_box().unwrap().size(), vec2(200.0, 150.0), "kept, not shrunk to the text");
        app.fit_text_to_box();
        let a = app.find(id).unwrap();
        let size = a.text_size().unwrap();
        assert!(size > 12.0, "grew to {size}");
        assert_eq!(a.text_box().unwrap().size(), vec2(200.0, 150.0), "the box stays as it was");
        // The biggest: half a point more wouldn't fit.
        let mut bigger = a.clone();
        if let Kind::Text { size: s, .. } = &mut bigger.kind {
            *s += 0.5;
        }
        assert!(bigger.text_box().unwrap().height() > 150.0 || {
            let l = annot::NoteLayout::new(bigger.text(), size + 0.5, 200.0, &bigger.style);
            (0..l.lines.len()).any(|i| l.line_width(i) + 2.0 * annot::pad(size + 0.5) > 200.0)
        });
    }

    /// Text set left, center or right across its box, top, middle or bottom down it.
    #[test]
    fn note_text_aligns_in_its_box() {
        use annot::{HAlign, VAlign};
        let mut app = app();
        let id = app.add(0, Kind::Text { pos: pos2(100.0, 100.0), box_w: 300.0, text: "Short".into(), size: 12.0 });
        app.find_mut(id).unwrap().style.box_h = Some(120.0);
        app.selected = vec![id];
        let first = |app: &App| {
            app.find(id).unwrap().prims().iter().find_map(|p| match p {
                Prim::Text { origin, .. } => Some(*origin),
                _ => None,
            })
        };
        let left = first(&app).unwrap();
        app.set_align(Some(HAlign::Right), Some(VAlign::Bottom));
        let right = first(&app).unwrap();
        let w = annot::text_width("Short", 12.0);
        assert!((right.x - (100.0 + 300.0 - annot::pad(12.0) - w)).abs() < 0.01);
        assert!((right.y - (100.0 + 120.0 - annot::pad(12.0) - annot::line_h(12.0) + annot::ascent(12.0))).abs() < 0.01);
        app.set_align(Some(HAlign::Center), Some(VAlign::Middle));
        let mid = first(&app).unwrap();
        assert!((mid.x - (left.x + right.x) / 2.0).abs() < 0.01);
        assert!((mid.y - (left.y + right.y) / 2.0).abs() < 0.01);
        // New notes take it too, and it's saved with the markups.
        assert_eq!(app.text_align, (HAlign::Center, VAlign::Middle));
        let json = serde_json::to_string(app.find(id).unwrap()).unwrap();
        assert!(json.contains("\"align\":\"center\"") && json.contains("\"valign\":\"middle\""), "{json}");
        let back: Annot = serde_json::from_str(&json).unwrap();
        assert_eq!(back.style, app.find(id).unwrap().style);
    }

    #[test]
    fn arrange_lines_markups_up_with_each_other_or_the_page() {
        let mut app = app();
        let a = rect(&mut app, 100.0, 100.0);
        let b = rect(&mut app, 300.0, 400.0);
        app.selected = vec![a, b];
        let left = |app: &App, id| app.find(id).unwrap().bounds().min.x;
        app.arrange_markups(Arrange::Left);
        assert_eq!(left(&app, a), left(&app, b));
        app.arrange_markups(Arrange::Bottom);
        assert_eq!(app.find(a).unwrap().bounds().max.y, app.find(b).unwrap().bounds().max.y);
        // One on its own: with the page.
        app.selected = vec![a];
        app.arrange_markups(Arrange::Right);
        assert!((app.find(a).unwrap().bounds().max.x - 600.0).abs() < 0.01);
        // The selection as a whole in the middle of the page, laid out as it was.
        app.selected = vec![a, b];
        let gap = app.find(b).unwrap().bounds().min - app.find(a).unwrap().bounds().min;
        app.arrange_markups(Arrange::PageCenter);
        let all = app.find(a).unwrap().bounds().union(app.find(b).unwrap().bounds());
        assert!((all.center() - pos2(300.0, 400.0)).length() < 0.01);
        assert_eq!(app.find(b).unwrap().bounds().min - app.find(a).unwrap().bounds().min, gap);
        app.undo();
        assert!((app.find(a).unwrap().bounds().max.x - 600.0).abs() < 0.01, "one undo step");
    }

    /// Codex's review: the three things it found, each staying fixed.
    #[test]
    fn a_tab_left_when_its_other_closes_keeps_its_own_view() {
        let mut app = app();
        three_pages(&mut app);
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 1;
        app.last_generation = 1;
        app.zoom = 2.0;
        app.open_page_in_tab(2);
        app.switch_tab(0);
        // a's first tab in the other pane, b shown in this one.
        app.toggle_split();
        let mut parked = app.park();
        app.leaving_shown_doc(&mut parked);
        app.tabs[0].parked = Some(parked);
        app.tabs.push(Tab::default());
        app.cur_tab = 2;
        app.path = Some(PathBuf::from("/b.pdf"));
        app.generation = 2;
        app.close_tab(0);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.tab_page(0), None);
        assert_eq!(app.with_other(|o| o.current_page()), Some(2), "a's remaining tab, on its own page, in the pane");
    }

    #[test]
    fn pasted_and_arranged_callouts_take_their_arrows_along() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        let id = callout(&mut app, pos2(100.0, 100.0), pos2(200.0, 50.0));
        app.commit_edit();
        if let Some(Kind::Callout { text, .. }) = app.find_mut(id).map(|a| &mut a.kind) {
            *text = "Seal".into();
        }
        let anchor = |a: &Annot| match a.kind {
            Kind::Callout { anchor, pos, .. } => anchor - pos,
            _ => panic!(),
        };
        let before = anchor(app.find(id).unwrap());
        app.selected = vec![id];
        app.copy_selection(&ctx, false);
        let text = app.clip.clone().unwrap().0;
        app.paste(text, Some(app.page_to_screen(0, pos2(300.0, 500.0))));
        let copy = app.selected[0];
        assert_eq!(anchor(app.find(copy).unwrap()), before, "arrow and box moved together");
        // Lined up, the box goes and the arrow tip stays where it points.
        let tip = |a: &Annot| match a.kind {
            Kind::Callout { anchor, .. } => anchor,
            _ => panic!(),
        };
        let at = tip(app.find(copy).unwrap());
        app.selected = vec![copy];
        app.arrange_markups(Arrange::Left);
        assert_eq!(tip(app.find(copy).unwrap()), at);
        assert!(app.find(copy).unwrap().text_box().unwrap().min.x.abs() < 0.01);
        // Centered on the page, it all goes: arrow and box together.
        let rel = anchor(app.find(copy).unwrap());
        app.arrange_markups(Arrange::PageCenter);
        assert_eq!(anchor(app.find(copy).unwrap()), rel);
        assert_ne!(tip(app.find(copy).unwrap()), at);
    }

    #[test]
    fn ellipses_draw_round_and_shift_makes_a_circle() {
        let mut app = app();
        app.set_tool(Tool::Ellipse);
        app.shift = true;
        let shift = Mods { shift: true, add: true, ..Default::default() };
        let (from, to) = (app.page_to_screen(0, pos2(100.0, 100.0)), app.page_to_screen(0, pos2(300.0, 160.0)));
        drag(&mut app, from, to, shift);
        let a = &app.annots[0];
        let Kind::Ellipse { rect } = a.kind else { panic!() };
        assert_eq!(rect, Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 300.0)), "a circle");
        // Picked on its line, not in its empty middle or its box's corner; filled, anywhere inside.
        let id = a.id;
        assert_eq!(app.hit(0, pos2(200.0, 100.0)), Some(id));
        assert_eq!(app.hit(0, pos2(200.0, 200.0)), None);
        assert_eq!(app.hit(0, pos2(104.0, 104.0)), None);
        app.selected = vec![id];
        app.set_fill(Some(1));
        assert_eq!(app.hit(0, pos2(200.0, 200.0)), Some(id));
    }

    #[test]
    fn shift_draws_and_resizes_rectangles_square() {
        assert_eq!(square_on(vec2(600.0, 800.0), pos2(100.0, 100.0), pos2(200.0, 150.0)), pos2(200.0, 200.0));
        assert_eq!(square_on(vec2(600.0, 800.0), pos2(100.0, 100.0), pos2(40.0, 300.0)), pos2(0.0, 200.0), "kept on the page");
        let mut app = app();
        app.set_tool(Tool::Rect);
        app.shift = true;
        let shift = Mods { shift: true, add: true, ..Default::default() };
        let (from, to) = (app.page_to_screen(0, pos2(100.0, 100.0)), app.page_to_screen(0, pos2(300.0, 160.0)));
        drag(&mut app, from, to, shift);
        let Kind::Rect { rect } = app.annots[0].kind else { panic!() };
        assert_eq!(rect, Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 300.0)));
    }

    #[test]
    fn flattened_markups_and_erasing_are_part_of_the_sheet() {
        let mut app = app();
        let a = rect(&mut app, 100.0, 100.0);
        let b = rect(&mut app, 300.0, 300.0);
        app.selected = vec![a];
        app.set_flat(true);
        assert!(app.find(a).unwrap().style.flat);
        assert!(app.selected.is_empty());
        // Not picked on the sheet, by click, box or Ctrl+A.
        app.click(pos2(100.0, 150.0), false, PLAIN);
        assert!(app.selected.is_empty());
        drag(&mut app, pos2(50.0, 50.0), pos2(500.0, 500.0), PLAIN);
        assert_eq!(app.selected, vec![b]);
        // Erasing: a box dragged with the tool, flattened, paper white, not selected.
        app.set_tool(Tool::Erase);
        drag(&mut app, pos2(90.0, 90.0), pos2(150.0, 150.0), PLAIN);
        let e = app.annots.last().unwrap();
        assert!(e.style.erase && e.style.flat && e.kind_name() == "Erased area");
        assert!(matches!(e.prims()[..], [Prim::Fill { color: annot::WHITE, alpha: 255, .. }]));
        // Undone, and unflattened from the list (picked there).
        app.undo();
        assert!(!app.annots.last().unwrap().style.erase);
        app.selected = vec![a];
        app.set_flat(false);
        assert!(!app.find(a).unwrap().style.flat);
        // Half a group flattened: picking the other half leaves it be.
        app.selected = vec![a, b];
        app.group_selected();
        app.selected = vec![a];
        app.set_flat(true);
        app.selected.clear();
        app.set_tool(Tool::Select);
        app.click(pos2(300.0, 350.0), false, PLAIN);
        assert_eq!(app.selected, vec![b], "the flattened half is part of the sheet now");
    }

    #[test]
    fn ctrl_click_adds_and_takes_away_corners() {
        let mut app = app();
        let id = app.add(0, Kind::Poly { pts: vec![pos2(100.0, 100.0), pos2(300.0, 100.0), pos2(300.0, 300.0)], closed: false });
        app.selected = vec![id];
        let ctrl = Mods { ctrl: true, add: true, ..Default::default() };
        let pts = |app: &App| match &app.find(id).unwrap().kind {
            Kind::Poly { pts, .. } => pts.clone(),
            _ => panic!(),
        };
        // Beside the second side: a corner put into it.
        app.click(app.page_to_screen(0, pos2(310.0, 200.0)), false, ctrl);
        assert_eq!(pts(&app), vec![pos2(100.0, 100.0), pos2(300.0, 100.0), pos2(310.0, 200.0), pos2(300.0, 300.0)]);
        assert_eq!(app.selected, vec![id]);
        // On the line itself too.
        app.click(app.page_to_screen(0, pos2(200.0, 100.0)), false, ctrl);
        assert_eq!(pts(&app)[1], pos2(200.0, 100.0));
        // A corner Ctrl+clicked goes; one undo step brings it back.
        app.click(app.page_to_screen(0, pos2(200.0, 100.0)), false, ctrl);
        assert_eq!(pts(&app).len(), 4);
        app.undo();
        assert_eq!(pts(&app).len(), 5);
        // A line keeps its two ends.
        let line = app.add(0, Kind::Poly { pts: vec![pos2(100.0, 500.0), pos2(300.0, 500.0)], closed: false });
        app.selected = vec![line];
        app.click(app.page_to_screen(0, pos2(100.0, 500.0)), false, ctrl);
        assert!(matches!(&app.find(line).unwrap().kind, Kind::Poly { pts, .. } if pts.len() == 2));
        // Nor may a closed outline end up crossing itself (y = x would cut the side back from the notch).
        let arrow = app.add(0, Kind::Poly { pts: vec![pos2(100.0, 100.0), pos2(300.0, 100.0), pos2(300.0, 300.0), pos2(200.0, 120.0), pos2(100.0, 300.0)], closed: true });
        app.selected = vec![arrow];
        app.click(app.page_to_screen(0, pos2(300.0, 100.0)), false, ctrl);
        assert!(matches!(&app.find(arrow).unwrap().kind, Kind::Poly { pts, .. } if pts.len() == 5), "left as it was");
    }

    #[test]
    fn a_picture_pasted_from_another_tool_isnt_dropped_as_cancelled() {
        let mut app = app();
        app.set_tool(Tool::Pen);
        app.paste_picture(None);
        // Whatever the clipboard held (nothing, here), it comes back for the epoch it's placed in.
        let (_, _, epoch, _) = app.pictures.1.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(epoch, app.picture_epoch);
        assert_eq!(app.tool, Tool::Select);
    }

    #[test]
    fn ctrl_v_reads_a_picture_whichever_key_comes_up_first() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0)]);
        let ctx = egui::Context::default();
        let key = |pressed: bool, command: bool| egui::Event::Key { key: Key::V, physical_key: None, pressed, repeat: false, modifiers: if command { egui::Modifiers::COMMAND } else { egui::Modifiers::NONE } };
        let frame = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| app.shortcuts(ui.ctx())).textures_delta.clear();
            std::mem::take(&mut app.pictures_in_flight)
        };
        // Ctrl+V with a picture alone: its press comes as nothing; V up, Ctrl already up.
        assert_eq!(frame(&mut app, vec![key(false, false)]), 1);
        // V alone (the Select tool): not a paste.
        assert_eq!(frame(&mut app, vec![key(true, false)]), 0);
        assert_eq!(frame(&mut app, vec![key(false, false)]), 0);
        // Text pasted, then V up: that was the paste.
        assert_eq!(frame(&mut app, vec![egui::Event::Paste("note".into())]), 0);
        assert_eq!(frame(&mut app, vec![key(false, true)]), 0);
        // And a picture straight after it still pastes.
        assert_eq!(frame(&mut app, vec![key(false, true)]), 1);
        // Text pasted with Shift+Insert doesn't hold off the next picture.
        let insert_up = egui::Event::Key { key: Key::Insert, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::SHIFT };
        assert_eq!(frame(&mut app, vec![egui::Event::Paste("note".into()), insert_up]), 0);
        assert_eq!(frame(&mut app, vec![key(false, true)]), 1);
    }

    #[test]
    fn snapshots_are_known_by_their_opaque_pixels() {
        let a = [10, 20, 30, 255, 0, 0, 0, 0];
        assert_eq!(pixel_print(&a), pixel_print(&[10, 20, 30, 255, 99, 99, 99, 0]), "see-through pixels don't count");
        assert_ne!(pixel_print(&a), pixel_print(&[10, 20, 31, 255, 0, 0, 0, 0]));
    }

    #[test]
    fn restacking_moves_markups_up_and_down_the_drawing_order() {
        let mut app = app();
        let (a, b, c) = (rect(&mut app, 100.0, 100.0), rect(&mut app, 150.0, 150.0), rect(&mut app, 400.0, 600.0));
        let d = rect(&mut app, 120.0, 120.0);
        let ids = |app: &App| app.annots.iter().map(|x| x.id).collect::<Vec<_>>();
        app.selected = vec![a];
        // Forward: past the next one it overlaps (b), not the far-off c.
        app.restack(Stack::Forward);
        assert_eq!(ids(&app), vec![b, a, c, d]);
        app.restack(Stack::Front);
        assert_eq!(ids(&app), vec![b, c, d, a]);
        app.restack(Stack::Backward);
        assert_eq!(ids(&app), vec![b, c, a, d]);
        app.restack(Stack::Back);
        assert_eq!(ids(&app), vec![a, b, c, d]);
        // Each one undo step.
        app.undo();
        assert_eq!(ids(&app), vec![b, c, a, d]);
        // Already at the back: no undo step for nothing.
        app.redo();
        let n = app.undo.len();
        app.restack(Stack::Back);
        assert_eq!(app.undo.len(), n);
        // One layer at a time from the command finder and tool panel too.
        app.selected = vec![a];
        app.run_action(Action::BringForward);
        assert_eq!(ids(&app), vec![b, a, c, d]);
        app.run_action(Action::SendBackward);
        assert_eq!(ids(&app), vec![a, b, c, d]);
        assert!(Action::BringForward.short().len() <= 20 && Action::SendBackward.short().len() <= 20);
    }

    #[test]
    fn aligned_callouts_line_up_by_their_boxes() {
        let mut app = app();
        let a = callout(&mut app, pos2(50.0, 100.0), pos2(200.0, 80.0));
        let b = callout(&mut app, pos2(400.0, 300.0), pos2(260.0, 280.0));
        app.selected = vec![a, b];
        app.arrange_markups(Arrange::Left);
        let (ra, rb) = (app.find(a).unwrap().text_box().unwrap(), app.find(b).unwrap().text_box().unwrap());
        assert!((ra.min.x - 200.0).abs() < 0.01 && (rb.min.x - 200.0).abs() < 0.01, "{ra:?} {rb:?}");
        let Kind::Callout { anchor, .. } = app.find(b).unwrap().kind else { panic!() };
        assert_eq!(anchor, pos2(400.0, 300.0), "the tip stays");
    }

    #[test]
    fn a_straight_line_stopped_at_the_page_edge_stays_straight() {
        let mut app = app();
        app.set_tool(Tool::Line);
        app.shift = true;
        let (from, to) = (app.page_to_screen(0, pos2(300.0, 100.0)), app.page_to_screen(0, pos2(590.0, 600.0)));
        drag(&mut app, from, to, Mods { shift: true, add: true, ..Default::default() });
        let Kind::Line { a, b } = app.annots[0].kind else { panic!() };
        assert!(((b.x - a.x) - (b.y - a.y)).abs() < 0.01, "45 degrees: {a:?} {b:?}");
        assert!((b.x - 600.0).abs() < 0.01, "stopped at the edge");
    }

    #[test]
    fn a_straight_measurement_stops_at_the_page_edge() {
        let mut app = app();
        app.set_tool(Tool::Length);
        app.shift = true;
        let (from, to) = (app.page_to_screen(0, pos2(300.0, 100.0)), app.page_to_screen(0, pos2(590.0, 600.0)));
        drag(&mut app, from, to, Mods { shift: true, add: true, ..Default::default() });
        let Some(Kind::Measure { pts, .. }) = app.annots.last().map(|a| &a.kind) else { panic!("a measurement") };
        let (a, b) = (pts[0], pts[1]);
        assert!(((b.x - a.x) - (b.y - a.y)).abs() < 0.01, "45 degrees: {a:?} {b:?}");
        assert!((b.x - 600.0).abs() < 0.01, "stopped at the edge: {b:?}");
        // Clicked out point by point, the next point stops at the edge too.
        assert!((straight_on(vec2(600.0, 800.0), pos2(300.0, 100.0), pos2(590.0, 600.0)) - pos2(600.0, 400.0)).length() < 0.01);
    }

    /// Ctrl+V on split screen goes to the pane under the pointer, even when
    /// that isn't the active one.
    #[test]
    fn paste_goes_to_the_pane_under_the_pointer() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 1;
        app.toggle_split();
        let (left, right) = (Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 800.0)), Rect::from_min_max(pos2(402.0, 0.0), pos2(800.0, 800.0)));
        app.canvas = left;
        app.other.as_mut().unwrap().view.canvas = right;
        // a in the other pane on the right, b here on the left.
        app.activate_other();
        let mut parked = app.park();
        app.leaving_shown_doc(&mut parked);
        app.tabs[0].parked = Some(parked);
        app.tabs.push(Tab::default());
        app.cur_tab = 1;
        app.path = Some(PathBuf::from("/b.pdf"));
        app.generation = 2;
        app.pages = vec![vec2(600.0, 800.0)];
        app.page_y = vec![0.0];
        app.canvas = left;
        app.with_other(|o| o.canvas = right);
        let r = rect(&mut app, 100.0, 100.0);
        app.selected = vec![r];
        app.copy_selection(&ctx, false);
        let text = app.clip.clone().unwrap().0;
        let b_count = app.annots.len();
        let over_a = pos2(500.0, 100.0);
        app.paste(text, Some(over_a));
        assert_eq!(app.path, Some(PathBuf::from("/a.pdf")), "a is the active one now");
        assert_eq!(app.annots.len(), 1, "pasted into a");
        app.activate_other();
        assert_eq!((app.path.clone(), app.annots.len()), (Some(PathBuf::from("/b.pdf")), b_count), "b unchanged");
    }

    #[test]
    fn shift_keeps_lines_and_moves_straight() {
        assert_eq!(straight(pos2(0.0, 0.0), pos2(100.0, 8.0)), pos2(100.0, 0.0));
        assert_eq!(straight(pos2(0.0, 0.0), pos2(-6.0, 50.0)).x.abs() < 1e-4, true);
        let d = straight(pos2(0.0, 0.0), pos2(90.0, 110.0));
        assert!((d.x - d.y).abs() < 1e-3 && d.x > 90.0, "45 degrees: {d:?}");
        let mut app = app();
        app.set_tool(Tool::Line);
        app.shift = true;
        let (from, to) = (app.page_to_screen(0, pos2(100.0, 100.0)), app.page_to_screen(0, pos2(300.0, 120.0)));
        drag(&mut app, from, to, Mods { shift: true, add: true, ..Default::default() });
        let Kind::Line { a, b } = app.annots[0].kind else { panic!() };
        assert_eq!(a.y, b.y, "level");
        // Moving with Shift: straight across from where it started.
        app.set_tool(Tool::Select);
        let id = app.annots[0].id;
        app.selected = vec![id];
        let before = app.annots[0].bounds().min;
        let (from, to) = (app.page_to_screen(0, pos2(200.0, 100.0)), app.page_to_screen(0, pos2(205.0, 180.0)));
        drag(&mut app, from, to, Mods { shift: true, add: true, ..Default::default() });
        let after = app.annots[0].bounds().min;
        assert!((after.x - before.x).abs() < 0.01 && (after.y - before.y - 80.0).abs() < 1.0, "{before:?} → {after:?}");
    }

    /// An image dropped on split screen goes to the pane it was dropped on,
    /// and lands on a sheet only where that pane shows it.
    #[test]
    fn images_dropped_go_to_the_pane_under_them() {
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 1;
        app.pages = vec![vec2(2000.0, 800.0)];
        app.page_y = vec![0.0];
        app.toggle_split();
        let (left, right) = (Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 800.0)), Rect::from_min_max(pos2(402.0, 0.0), pos2(800.0, 800.0)));
        app.canvas = left;
        app.other.as_mut().unwrap().view.canvas = right;
        let vb = app.other.as_ref().unwrap().view.id;
        // On the active pane: stays.
        app.activate_pane_at(pos2(100.0, 100.0));
        assert!(app.active_left);
        // On the other: it becomes the active one.
        app.activate_pane_at(pos2(500.0, 100.0));
        assert!(!app.active_left);
        assert_eq!(app.view_id, vb);
        // A wide sheet reaches past its pane: dropped beyond the pane, it's not placed on it.
        app.canvas = left;
        let target = |app: &mut App, at: Pos2| {
            app.place_picture(std::path::Path::new("/nowhere/missing.png"), Some(at));
            app.pictures.1.recv_timeout(std::time::Duration::from_secs(5)).unwrap().1
        };
        assert!(target(&mut app, pos2(100.0, 100.0)).is_some());
        assert!(target(&mut app, pos2(600.0, 100.0)).is_none());
        // Two documents: b here on the left, a in the other pane on the right.
        app.activate_other();
        assert!(app.active_left);
        let mut parked = app.park();
        app.leaving_shown_doc(&mut parked);
        app.tabs[0].parked = Some(parked);
        app.tabs.push(Tab::default());
        app.cur_tab = 1;
        app.path = Some(PathBuf::from("/b.pdf"));
        app.generation = 2;
        app.pages = vec![vec2(600.0, 800.0)];
        app.page_y = vec![0.0];
        app.canvas = left;
        app.with_other(|o| o.canvas = right);
        app.activate_pane_at(pos2(100.0, 100.0));
        assert_eq!(app.path, Some(PathBuf::from("/b.pdf")));
        app.activate_pane_at(pos2(500.0, 100.0));
        assert_eq!((app.path.clone(), app.active_left), (Some(PathBuf::from("/a.pdf")), false), "dropped on a: a is the active one");
    }

    #[test]
    fn a_move_under_way_is_finished_before_its_tab_is_parked() {
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        let a = rect(&mut app, 100.0, 100.0);
        app.dirty = false;
        app.undo.clear();
        // Read-only here so the test keeps the unsaved flag to look at.
        app.read_only = true;
        app.begin_drag(pos2(100.0, 150.0), false, PLAIN);
        app.update_drag(pos2(140.0, 150.0), vec2(40.0, 0.0));
        let p = app.park();
        assert!(p.dirty, "the move is kept to be saved");
        assert_eq!(p.undo.len(), 1, "and can be undone");
        assert_eq!(p.annots[0].bounds().min.x, 138.0);
        let _ = a;
    }

    #[test]
    fn a_document_loaded_in_the_background_is_ready_when_shown() {
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 5;
        let mut p = app.park();
        p.pages.clear();
        app.tabs[0].parked = Some(p);
        app.tabs.push(Tab::default());
        app.cur_tab = 1;
        app.generation = 6;
        // What the worker sends for the first tab's document arrives while the second is shown.
        if let Some(p) = app.tabs[0].parked.as_mut() {
            (p.page_y, p.doc_w, p.doc_h) = layout(&[vec2(612.0, 792.0), vec2(1224.0, 792.0)]);
            p.pages = vec![vec2(612.0, 792.0), vec2(1224.0, 792.0)];
            p.view.fit_pending = true;
        }
        app.switch_tab(0);
        assert_eq!(app.pages.len(), 2);
        assert_eq!(app.doc_w, 1224.0);
        assert_eq!(app.page_y, vec![GAP, GAP + 792.0 + GAP]);
        assert!(app.fit_pending);
    }

    #[test]
    fn placed_dates_take_no_tool_fill() {
        let mut app = app();
        app.set_tool(Tool::Text);
        app.set_fill(Some(COLORS.len()));
        app.date_text = "2026-11-19".into();
        app.start_placing(Place::Date);
        app.click(pos2(100.0, 100.0), false, PLAIN);
        let a = app.annots.last().unwrap();
        assert!(matches!(a.kind, Kind::Text { .. }));
        assert!(a.style.fill.is_none());
    }

    #[test]
    fn a_vertex_drag_cant_make_a_polygon_cross_itself() {
        let mut app = app();
        let id = app.add(0, Kind::Poly { pts: annot::rect_pts(Rect::from_min_max(pos2(100.0, 100.0), pos2(200.0, 200.0))), closed: true });
        app.selected = vec![id];
        drag(&mut app, pos2(200.0, 100.0), pos2(50.0, 150.0), PLAIN);
        assert_eq!(polys(&app)[0].0[1], pos2(200.0, 100.0), "put back");
        assert!(app.undo.is_empty(), "and nothing to undo");
        drag(&mut app, pos2(200.0, 100.0), pos2(250.0, 80.0), PLAIN);
        assert_eq!(polys(&app)[0].0[1], pos2(250.0, 80.0));
    }

    #[test]
    fn many_outlines_stay_cut_into_triangles() {
        // Thousands of outlines (more than the cache once held), each a different shape, drawn
        // twice over, moved too: each cut into triangles once.
        let shape = |j: usize| vec![pos2(0.0, 0.0), pos2(10.0 + j as f32, 0.0), pos2(10.0 + j as f32, 5.0), pos2(3.0, 9.0)];
        let n = 5000;
        let first: Vec<Triangles> = (0..n).map(|j| cached_triangles(&shape(j)).unwrap()).collect();
        for (j, t) in first.iter().enumerate().chain(first.iter().enumerate()) {
            assert!(std::rc::Rc::ptr_eq(t, &cached_triangles(&shape(j)).unwrap()), "{j}");
            let moved: Vec<Pos2> = shape(j).iter().map(|p| *p + vec2(7.5, 2.25)).collect();
            assert!(std::rc::Rc::ptr_eq(t, &cached_triangles(&moved).unwrap()), "moved {j}");
        }
        // Past one generation of shapes: the older ones are moved back up, not cut again.
        let shape = |j: usize| vec![pos2(0.0, 0.0), pos2(20000.0 + j as f32, 0.0), pos2(20000.0 + j as f32, 5.0), pos2(3.0, 9.0)];
        let first: Vec<Triangles> = (0..9000).map(|j| cached_triangles(&shape(j)).unwrap()).collect();
        for (j, t) in first.iter().enumerate() {
            assert!(std::rc::Rc::ptr_eq(t, &cached_triangles(&shape(j)).unwrap()), "past a generation: {j}");
        }
    }

    /// Timing: many distinct filled outlines drawn frame after frame
    /// (`GREENLINE_BENCH_OUTLINES`, default 3000).
    #[test]
    #[ignore]
    fn bench_triangles() {
        let n = std::env::var("GREENLINE_BENCH_OUTLINES").ok().and_then(|v| v.parse().ok()).unwrap_or(3000);
        let clouds: Vec<Vec<Pos2>> = (0..n).map(|j| annot::cloud_pts(Rect::from_min_size(pos2(j as f32, 0.0), vec2(100.0 + (j % 500) as f32, 60.0 + (j / 500) as f32)))).collect();
        for p in &clouds {
            cached_triangles(p);
        }
        let frames = 10;
        let t = std::time::Instant::now();
        for _ in 0..frames {
            for p in &clouds {
                std::hint::black_box(cached_triangles(p));
            }
        }
        eprintln!("{n} outlines: {:?}/frame", t.elapsed() / frames);
    }

    #[test]
    fn filled_clouds_triangulate() {
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 250.0));
        let pts = annot::cloud_pts(rect);
        let tris = cached_triangles(&pts).expect("a cloud outline is simple");
        let area: f32 = tris.iter().map(|[a, b, c]| cross(pts[*a], pts[*b], pts[*c]).abs() / 2.0).sum();
        assert!((area as f64 - measure::area_pt2(&pts)).abs() < 1.0, "{area}");
        assert!(std::rc::Rc::ptr_eq(&tris, &cached_triangles(&pts).unwrap()), "second call is cached");
        for d in [vec2(0.37, 811.13), vec2(1234.567, 0.01), vec2(-3.3, 77.7)] {
            let moved: Vec<Pos2> = pts.iter().map(|p| *p + d).collect();
            assert!(std::rc::Rc::ptr_eq(&tris, &cached_triangles(&moved).unwrap()), "moved by {d:?}");
        }
        // Many clouds of one point count, drawn frame after frame: each cut into triangles once.
        let clouds: Vec<Vec<Pos2>> = (0..100).map(|j| annot::cloud_pts(Rect::from_min_size(pos2(j as f32, 0.0), vec2(500.0 + j as f32 * 0.5, 300.0)))).collect();
        let first: Vec<Triangles> = clouds.iter().map(|p| cached_triangles(p).unwrap()).collect();
        for (p, t) in clouds.iter().zip(&first) {
            assert!(std::rc::Rc::ptr_eq(t, &cached_triangles(p).unwrap()));
            let moved: Vec<Pos2> = p.iter().map(|q| *q + vec2(3.21, 0.7)).collect();
            assert!(std::rc::Rc::ptr_eq(t, &cached_triangles(&moved).unwrap()));
        }
    }

    #[test]
    fn drags_make_a_segment_or_a_rectangle() {
        let mut app = app();
        app.set_tool(Tool::Length);
        drag(&mut app, pos2(100.0, 100.0), pos2(300.0, 100.0), PLAIN);
        app.set_tool(Tool::Area);
        drag(&mut app, pos2(100.0, 200.0), pos2(200.0, 300.0), PLAIN);
        let m = measures(&app);
        assert_eq!(m[0].0, vec![pos2(100.0, 100.0), pos2(300.0, 100.0)]);
        assert_eq!(m[1].0, annot::rect_pts(Rect::from_min_max(pos2(100.0, 200.0), pos2(200.0, 300.0))));
        assert!(m.iter().all(|m| m.2 == "no scale"));
    }

    #[test]
    fn calibration_sets_the_scale_and_relabels() {
        let mut app = app();
        app.set_tool(Tool::Length);
        drag(&mut app, pos2(100.0, 100.0), pos2(244.0, 100.0), PLAIN);
        app.set_tool(Tool::Calibrate);
        drag(&mut app, pos2(100.0, 400.0), pos2(172.0, 400.0), PLAIN);
        assert_eq!(app.tool, Tool::Select);
        let (page, a, b) = app.scale_win.calib.unwrap();
        // 72 pt (1 paper inch) is 4 ft: 1/4" = 1'-0".
        let real = measure::parse_length("4'", Units::Imperial).unwrap();
        app.apply_scale(page, real / (b - a).length() as f64, "Calibrated: 4'-0\"".into());
        measure::relabel(&mut app.annots, &app.scales, app.prefs.units);
        assert_eq!(measures(&app)[0].2, "8'-0\"");
        assert!(app.dirty, "scales are saved");
        // A region for a detail at its own scale only covers what's inside it.
        app.scale_win.target = Some((0, Rect::from_min_max(pos2(50.0, 50.0), pos2(400.0, 150.0))));
        app.apply_scale(0, 8.0 / 72.0, "1 1/2\" = 1'-0\"".into());
        measure::relabel(&mut app.annots, &app.scales, app.prefs.units);
        assert_eq!(measures(&app)[0].2, "1'-4\"");
        assert_eq!(app.scales.len(), 2);
        app.undo();
        assert_eq!(app.scales.len(), 1, "a scale change is one undo step");
        assert_eq!(measures(&app).len(), 1, "and leaves the measurements alone");
        // A region on one page can't be calibrated from another.
        app.pages.push(vec2(600.0, 800.0));
        app.scale_win.target = Some((1, Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0))));
        app.set_calibration(0, pos2(0.0, 500.0), pos2(200.0, 500.0));
        assert!(app.scale_win.calib.is_none());
        // Nor does a calibration left pending on page 1 take over a region drawn on page 2.
        app.scale_win.target = None;
        app.set_calibration(0, pos2(0.0, 500.0), pos2(200.0, 500.0));
        app.set_tool(Tool::ScaleRegion);
        app.create_measure(1, pos2(10.0, 10.0), pos2(200.0, 200.0));
        assert!(app.scale_win.calib.is_none());
        assert_eq!(app.scale_page(), 1);
    }

    #[test]
    fn text_size_applies_to_measurement_labels() {
        let mut app = app();
        app.set_tool(Tool::Length);
        drag(&mut app, pos2(100.0, 100.0), pos2(300.0, 100.0), PLAIN);
        let id = app.annots[0].id;
        app.set_tool(Tool::Select);
        app.selected = vec![id];
        app.set_text_size(18.0);
        assert!(matches!(app.annots[0].kind, Kind::Measure { size, .. } if size == 18.0));
    }

    #[test]
    fn esc_drops_a_measurement_in_progress() {
        let mut app = app();
        app.set_tool(Tool::Length);
        app.click(pos2(100.0, 100.0), false, PLAIN);
        assert!(app.building.is_some());
        app.building = None; // what Esc does
        app.set_tool(Tool::Select);
        assert!(measures(&app).is_empty());
        // Switching tools keeps one that's long enough.
        app.set_tool(Tool::Length);
        app.click(pos2(100.0, 100.0), false, PLAIN);
        app.click(pos2(200.0, 100.0), false, PLAIN);
        app.set_tool(Tool::Rect);
        assert_eq!(measures(&app).len(), 1);
    }

    #[test]
    fn concave_outlines_triangulate() {
        let l = [pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(100.0, 40.0), pos2(40.0, 40.0), pos2(40.0, 100.0), pos2(0.0, 100.0)];
        assert!(!convex(&l));
        let tris = triangulate(&l).unwrap();
        let area: f32 = tris.iter().map(|[a, b, c]| ((l[*b] - l[*a]).x * (l[*c] - l[*a]).y - (l[*b] - l[*a]).y * (l[*c] - l[*a]).x).abs() / 2.0).sum();
        assert!((area - 6400.0).abs() < 0.1, "{area}");
        assert!(convex(&annot::rect_pts(Rect::from_min_max(pos2(0.0, 0.0), pos2(5.0, 5.0)))));
    }


    /// An app on a 600x800 page whose proposals file is in a temp folder, with
    /// two batches: one markup and a scale, then a grouped cloud and callout.
    fn reviewing(name: &str) -> (App, PathBuf) {
        let dir = std::env::temp_dir().join(format!("greenline-review-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("doc.proposals.json");
        let mut app = app();
        app.path = Some(dir.join("doc.pdf"));
        app.props_path = Some(file.clone());
        app.markups_file = Some(dir.join("doc.json"));
        let ops = serde_json::json!([
            {"op": "scale", "page": 1, "ratio": 48},
            {"op": "area", "page": 1, "rect": [100, 100, 154, 190], "name": "W1"}
        ]);
        let b1 = crate::ops::parse(&ops, &app.pages, 1, 1).unwrap();
        let ops = serde_json::json!([
            {"op": "cloud", "page": 1, "rect": [300, 300, 400, 400], "group": "g"},
            {"op": "callout", "page": 1, "target": [400, 350], "at": [420, 300], "text": "Gap in air barrier", "group": "g"}
        ]);
        let b2 = crate::ops::parse(&ops, &app.pages, 3, 2).unwrap();
        let mk = |id: &str, b: crate::ops::Batch| proposals::Proposal { id: id.into(), agent: "test".into(), summary: String::new(), created: "2026-11-13T12:00:00-05:00".into(), annots: b.annots, scales: b.scales, accepted_groups: Default::default(), layout: 0 };
        let p = Proposals { pdf: dir.join("doc.pdf"), batches: vec![mk("1", b1), mk("2", b2)], seq: 2 };
        std::fs::write(&file, serde_json::to_vec(&p).unwrap()).unwrap();
        (app, dir)
    }

    /// `app` with pages of these sizes.
    fn with_pages(mut app: App, sizes: &[Vec2]) -> App {
        app.pages = sizes.to_vec();
        (app.page_y, app.doc_w, app.doc_h) = layout(&app.pages);
        app
    }

    fn sources(app: &App) -> Vec<String> {
        app.layout_now()
            .pages
            .iter()
            .map(|p| match &p.src {
                Src::Source { page } => page.to_string(),
                Src::Blank { .. } => "b".into(),
                Src::File { page, .. } => format!("f{page}"),
            })
            .collect()
    }

    /// A document's other tabs follow it when its pages are moved or added,
    /// staying on the page they showed.
    #[test]
    fn other_tabs_on_a_document_follow_its_pages() {
        let sizes = [vec2(600.0, 800.0); 3];
        let mut app = with_pages(app(), &sizes);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        app.zoom = 2.0;
        app.open_page_in_tab(2);
        app.switch_tab(0);
        assert_eq!(app.tab_page(1), Some(2));
        app.insert_blank(0, false);
        assert_eq!(app.tabs[1].view_of.as_ref().map(|v| v.0), Some(app.generation), "on the document's new generation");
        assert_eq!(app.tab_page(1), Some(3), "still on the page it showed, now page 4");
        app.switch_tab(1);
        assert_eq!((app.cur_tab, app.current_page(), app.pages.len()), (1, 3, 4));
    }

    #[test]
    fn pages_move_delete_and_insert_with_their_markups_in_undo_steps() {
        let sizes = [vec2(600.0, 800.0), vec2(800.0, 600.0), vec2(300.0, 400.0)];
        let mut app = with_pages(app(), &sizes);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        let on0 = rect(&mut app, 10.0, 10.0);
        let on2 = app.add(2, Kind::Rect { rect: Rect::from_min_size(pos2(5.0, 5.0), vec2(20.0, 20.0)) });
        let page_of = |app: &App, id: u64| app.find(id).map(|a| a.page);
        let g0 = app.generation;

        app.move_pages(&[0], 3);
        assert_eq!(sources(&app), ["1", "2", "0"]);
        assert_eq!(app.pages, [sizes[1], sizes[2], sizes[0]], "page sizes go with their pages");
        assert_eq!((page_of(&app, on0), page_of(&app, on2)), (Some(2), Some(1)), "markups go with their pages");
        assert_ne!(app.generation, g0, "renders for the old order are told apart");

        app.delete_pages(&[1]);
        assert_eq!(sources(&app), ["1", "0"]);
        assert_eq!(page_of(&app, on2), None, "a deleted page's markups go with it");
        assert_eq!(page_of(&app, on0), Some(1));

        app.insert_blank(1, false);
        assert_eq!(sources(&app), ["1", "b", "0"]);
        assert_eq!(app.pages[1], sizes[0], "a blank page is the size of the page it was asked on");
        assert_eq!(page_of(&app, on0), Some(2));

        app.delete_pages(&[0, 1, 2]);
        assert_eq!(app.pages.len(), 3, "the last page can't go");

        app.undo();
        app.undo();
        assert_eq!(sources(&app), ["1", "2", "0"]);
        assert_eq!(page_of(&app, on2), Some(1), "undoing a delete brings its markups back");
        app.undo();
        assert!(app.layout.is_none(), "back to the PDF's own order");
        assert_eq!(app.pages, sizes);
        assert_eq!((page_of(&app, on0), page_of(&app, on2)), (Some(0), Some(2)));
        app.redo();
        assert_eq!(sources(&app), ["1", "2", "0"]);
        assert_eq!(page_of(&app, on0), Some(2));
    }

    #[test]
    fn turned_pages_take_their_markups_round_with_them() {
        let sizes = [vec2(600.0, 800.0), vec2(800.0, 600.0)];
        let mut app = with_pages(app(), &sizes);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        let line = app.add(1, Kind::Line { a: pos2(10.0, 20.0), b: pos2(110.0, 20.0) });
        let note = app.add(1, Kind::Text { pos: pos2(100.0, 100.0), box_w: 120.0, text: "Check".into(), size: 12.0 });
        let box_before = app.find(note).unwrap().text_box().unwrap();
        app.scales.push(Scale::from_ratio(1, Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 50.0))), 48.0, "1/4\" = 1'-0\""));
        app.rotate_pages(&[1], 90);
        assert_eq!(app.pages, [sizes[0], vec2(600.0, 800.0)], "turned a quarter, it's the other way up");
        assert_eq!(app.layout.as_ref().unwrap().pages[1].rotate, 90);
        // Top-left of an 800 x 600 sheet goes to the top-right of the 600 x 800 one.
        let Kind::Line { a, b } = app.find(line).unwrap().kind else { panic!() };
        assert_eq!((a, b), (pos2(580.0, 10.0), pos2(580.0, 110.0)));
        let r = app.find(note).unwrap().text_box().unwrap();
        assert!((r.size() - box_before.size()).length() < 1e-3, "notes stay upright");
        assert!((r.center() - pos2(600.0 - box_before.center().y, box_before.center().x)).length() < 1e-3);
        assert_eq!(app.scales[0].region, Some(Rect::from_min_max(pos2(550.0, 0.0), pos2(600.0, 100.0))));
        // Turning back round: where it all was.
        app.rotate_pages(&[1], -90);
        assert!(app.layout.is_none(), "back to the PDF's own");
        let Kind::Line { a, .. } = app.find(line).unwrap().kind else { panic!() };
        assert!((a - pos2(10.0, 20.0)).length() < 1e-3);
        app.undo();
        app.undo();
        assert_eq!(app.pages, sizes);
        let Kind::Line { a, .. } = app.find(line).unwrap().kind else { panic!() };
        assert_eq!(a, pos2(10.0, 20.0));
    }

    #[test]
    fn cut_content_erases_only_once_its_picture_is_on_the_clipboard() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0), vec2(600.0, 800.0)]);
        let pts = annot::rect_pts(Rect::from_min_max(pos2(100.0, 100.0), pos2(200.0, 150.0)));
        let erasures = |app: &App| app.annots.iter().filter(|a| a.style.erase).count();
        let grab = ([10, 5], vec2(100.0, 50.0), 7);
        // The clipboard refused: nothing erased.
        app.snapshot_copied(Err("busy".into()), Some((app.generation, 1, pts.clone())));
        assert_eq!(erasures(&app), 0);
        // The picture couldn't be taken: nothing erased.
        app.snapshot_taken(Err("the document changed; take it again".into()), Some((app.generation, 1, pts.clone())));
        assert_eq!(erasures(&app), 0);
        // Taken from sheets since rearranged: copied, not erased.
        app.snapshot_copied(Ok(grab), Some((app.generation + 1, 1, pts.clone())));
        assert_eq!(erasures(&app), 0);
        // Back mid-drag: erased once the drag is over, not under it.
        app.drag = Drag::Create { page: 0, start: pos2(1.0, 1.0), cur: pos2(2.0, 2.0) };
        app.snapshot_copied(Ok(grab), Some((app.generation, 1, pts.clone())));
        app.settle_cut();
        assert_eq!(erasures(&app), 0);
        app.drag = Drag::None;
        app.settle_cut();
        assert_eq!(erasures(&app), 1);
        app.undo();
        // Esc leaves nothing under way: a cut after it is erased straight away.
        app.escape();
        app.snapshot_copied(Ok(grab), Some((app.generation, 1, pts.clone())));
        assert_eq!(erasures(&app), 1);
        app.undo();
        // A newer picture on the clipboard while one is parked: that one stays.
        app.drag = Drag::Create { page: 0, start: pos2(1.0, 1.0), cur: pos2(2.0, 2.0) };
        app.snapshot_copied(Ok(grab), Some((app.generation, 1, pts.clone())));
        app.snapshot_copied(Ok(grab), None);
        assert!(app.status.contains("the cut before it stays"), "{}", app.status);
        app.drag = Drag::None;
        app.settle_cut();
        assert_eq!(erasures(&app), 0);
        app.undo();
        assert_eq!(erasures(&app), 0);
        // On the clipboard: that area of that page erased, as one undo step, and known when pasted.
        app.snapshot_copied(Ok(grab), Some((app.generation, 1, pts.clone())));
        let e = app.annots.iter().find(|a| a.style.erase).unwrap();
        assert_eq!((e.page, e.style.flat), (1, true));
        assert_eq!(e.kind, Kind::Poly { pts: pts.clone(), closed: true });
        assert_eq!(app.grab, Some(grab));
        app.undo();
        assert_eq!(erasures(&app), 0);
        // A plain snapshot erases nothing.
        app.snapshot_copied(Ok(grab), None);
        assert_eq!(erasures(&app), 0);
        // Shift+X takes up the tool.
        app.set_tool(Tool::Cut);
        assert!(app.action_on(Action::Cut));
    }

    #[test]
    fn turning_a_page_is_no_change_to_its_markups() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0); 2]);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        let a = rect(&mut app, 10.0, 10.0);
        let b = rect(&mut app, 200.0, 10.0);
        app.stamp_markups();
        // b changed, not yet saved: it stays changed.
        let i = app.annots.iter().position(|x| x.id == b).unwrap();
        app.annots[i].color = [1, 2, 3];
        app.rotate_pages(&[0], 90);
        app.stamp_markups();
        let info = |app: &App, id: u64| app.annots.iter().find(|x| x.id == id).unwrap().info.clone();
        assert!(info(&app, a).modified.is_none(), "turned with its page");
        assert!(info(&app, b).modified.is_some(), "changed before");
    }

    #[test]
    fn rotate_pages_turns_a_range_or_its_odd_or_even_pages() {
        let sizes = [vec2(600.0, 800.0); 6];
        let mut app = with_pages(app(), &sizes);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        let turned = |app: &App| -> Vec<u16> { (0..6).map(|i| app.layout.as_ref().map_or(0, |l| l.pages[i].rotate)).collect() };
        // Opened from the overview's picks, they're filled in.
        app.overview = true;
        app.page_sel = [1, 2, 4].into_iter().collect();
        app.run_action(Action::RotatePages);
        assert_eq!(app.rotate_win.as_ref().unwrap().range, "2-3, 5");
        // Odd pages of 1-5, counterclockwise: 1, 3 and 5.
        let w = app.rotate_win.as_mut().unwrap();
        w.range = "1-5".into();
        w.odd = Some(true);
        w.degrees = -90;
        app.apply_rotate_win();
        assert!(app.rotate_win.is_none());
        assert_eq!(turned(&app), [270, 0, 270, 0, 270, 0]);
        assert_eq!(app.pages[0], vec2(800.0, 600.0));
        // Even pages of all of them, 180°, as one undo step.
        app.ask_rotate(&[]);
        let w = app.rotate_win.as_mut().unwrap();
        assert_eq!(w.range, "all");
        w.odd = Some(false);
        w.degrees = 180;
        app.apply_rotate_win();
        assert_eq!(turned(&app), [270, 180, 270, 180, 270, 180]);
        app.undo();
        assert_eq!(turned(&app), [270, 0, 270, 0, 270, 0]);
        // A range with no page left in it, or one that isn't there, says so and stays open.
        app.ask_rotate(&[1]);
        let w = app.rotate_win.as_mut().unwrap();
        w.odd = Some(true);
        app.apply_rotate_win();
        assert_eq!(app.rotate_win.as_ref().unwrap().error.as_deref(), Some("No pages chosen"));
        app.rotate_win.as_mut().unwrap().range = "9".into();
        app.apply_rotate_win();
        assert!(app.rotate_win.as_ref().unwrap().error.as_deref().unwrap().contains("isn't there"));
        assert_eq!(turned(&app), [270, 0, 270, 0, 270, 0]);
        app.rotate_win.as_mut().unwrap().range = " ".into();
        app.apply_rotate_win();
        assert_eq!(app.rotate_win.as_ref().unwrap().error.as_deref(), Some("Type the pages, or all"), "an emptied range isn't every page");
        // Keys while it's up are its own: Backspace doesn't delete the picked pages, Escape only closes it.
        let ctx = egui::Context::default();
        let key = |k: Key| vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
        let frame = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| app.shortcuts(ui.ctx())).textures_delta.clear();
        };
        app.page_sel = [1, 2].into_iter().collect();
        frame(&mut app, key(Key::Backspace));
        frame(&mut app, key(Key::Delete));
        assert_eq!(app.pages.len(), 6);
        frame(&mut app, key(Key::Escape));
        assert!(app.rotate_win.is_none());
        assert_eq!(app.page_sel.len(), 2, "the picks stay");
        // Enter turns them; a change to the pages closes it first.
        app.ask_rotate(&[1]);
        frame(&mut app, key(Key::Enter));
        assert!(app.rotate_win.is_none());
        assert_eq!(turned(&app)[1], 90);
        app.ask_rotate(&[3]);
        app.delete_pages(&[0]);
        app.rotate_window(&ctx);
        assert!(app.rotate_win.is_none(), "its page numbers would name other sheets now");
        // Typing replaces what was filled in.
        app.ask_rotate(&[0, 1]);
        let window = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| {
                app.shortcuts(ui.ctx());
                app.rotate_window(ui.ctx());
            }).textures_delta.clear();
        };
        window(&mut app, vec![]);
        window(&mut app, vec![]);
        window(&mut app, vec![egui::Event::Text("4".into())]);
        assert_eq!(app.rotate_win.as_ref().unwrap().range, "4");
    }

    #[test]
    fn my_toolbar_buttons_pick_tools_and_act_on_pages() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0), vec2(800.0, 600.0), vec2(600.0, 800.0)]);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        assert!(!app.action_enabled(Action::Undo) && !app.action_enabled(Action::Flatten));
        app.run_action(Action::Cloud);
        assert_eq!(app.tool, Tool::Cloud);
        assert!(app.action_on(Action::Cloud) && !app.action_on(Action::Pen));
        // Page buttons act on the pages picked in the overview.
        app.overview = true;
        app.page_sel = [1].into_iter().collect();
        app.run_action(Action::RotateClockwise);
        assert_eq!(app.layout.as_ref().unwrap().pages[1].rotate, 90);
        assert_eq!(app.pages[1], vec2(600.0, 800.0));
        app.run_action(Action::InsertPage);
        assert_eq!(app.pages.len(), 4, "a blank page after the picked one");
        app.page_sel = [2].into_iter().collect();
        app.run_action(Action::DeletePage);
        assert_eq!(app.pages.len(), 3);
        assert!(app.action_enabled(Action::Undo));
        app.run_action(Action::Undo);
        app.run_action(Action::Undo);
        app.run_action(Action::Undo);
        assert_eq!(app.pages[1], vec2(800.0, 600.0), "each a step of its own");
        // Picking a tool from the bar leaves the overview for the sheets.
        app.run_action(Action::Pen);
        assert!(!app.overview && app.tool == Tool::Pen);
    }

    #[test]
    fn the_overview_picks_pages_to_move_or_delete_together() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0); 5]);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        app.page_sel = [1, 3].into_iter().collect();
        assert_eq!(app.pages_for(3), [1, 3], "a drag or menu on a picked page is for all of them");
        assert_eq!(app.pages_for(0), [0]);
        app.page_drag = Some(PageDrag { pages: app.pages_for(1), to: Some(0) });
        app.finish_page_drag(&egui::Context::default());
        assert_eq!(sources(&app), ["1", "3", "0", "2", "4"]);
        assert_eq!(app.page_sel, [0, 1].into_iter().collect(), "the picked pages stay picked where they went");
        app.delete_pages(&app.pages_for(0));
        assert_eq!(sources(&app), ["0", "2", "4"]);
        assert!(app.page_sel.is_empty());
    }

    #[test]
    fn pages_cant_change_without_autosave() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0); 2]);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        app.read_only = true;
        app.move_pages(&[0], 2);
        assert!(app.layout.is_none());
    }

    #[test]
    fn proposals_follow_their_pages_and_older_ones_cant_be_accepted() {
        let (app, dir) = reviewing("pages");
        let mut app = with_pages(app, &[vec2(600.0, 800.0); 3]);
        app.poll_proposals(10.0);
        assert_eq!(app.props.batches[0].annots[0].page, 0);
        // Saved first, so an agent reading the markups file then counts pages the new way.
        app.move_pages(&[0], 3);
        let saved = sidecar::load_file(&dir.join("doc.json")).unwrap();
        assert_eq!(saved.pages, app.layout);
        let fp = crate::pages::fingerprint(app.layout.as_ref());
        let props = proposals::load_file(&dir.join("doc.proposals.json")).unwrap();
        assert!(props.batches.iter().all(|b| b.layout == fp && b.annots.iter().all(|a| a.page == 2)), "carried to the page's new place");
        app.settle("1", None, None, true);
        assert_eq!(app.annots.iter().map(|a| a.page).collect::<Vec<_>>(), [2]);

        // One proposed for the old order meanwhile (read before the move was saved) is refused.
        proposals::update_file(&dir.join("doc.proposals.json"), &dir.join("doc.pdf"), |p| {
            p.batches[0].layout = 0;
            Ok(())
        })
        .unwrap();
        app.reload_proposals();
        app.settle("2", None, None, true);
        assert_eq!(app.annots.len(), 1, "not accepted");
        assert!(app.status.contains("earlier order"), "{}", app.status);

        // Undone: carried back.
        app.undo();
        app.undo();
        assert!(app.layout.is_none());
        let props = proposals::load_file(&dir.join("doc.proposals.json")).unwrap();
        assert_eq!(props.batches[0].layout, 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn proposals_turn_with_their_page() {
        let (app, dir) = reviewing("turn");
        let mut app = with_pages(app, &[vec2(600.0, 800.0); 3]);
        app.poll_proposals(10.0);
        let file = dir.join("doc.proposals.json");
        let before = proposals::load_file(&file).unwrap().batches[0].annots[0].clone();
        assert_eq!(before.page, 0);
        app.rotate_pages(&[0], 90);
        let turned = proposals::load_file(&file).unwrap().batches[0].annots[0].clone();
        let mut want = before.clone();
        want.turn(90, vec2(600.0, 800.0));
        assert_eq!(turned.bounds(), want.bounds(), "where it points on the turned sheet");
        app.undo();
        let back = proposals::load_file(&file).unwrap().batches[0].annots[0].clone();
        assert!((back.bounds().min - before.bounds().min).length() < 1e-3 && (back.bounds().max - before.bounds().max).length() < 1e-3);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn deleting_a_page_with_proposals_on_it_undoes_with_them() {
        let (app, dir) = reviewing("delete");
        let mut app = with_pages(app, &[vec2(600.0, 800.0); 2]);
        app.poll_proposals(10.0);
        let before = app.props.count();
        app.delete_pages(&[0]);
        assert_eq!(app.props.count(), 0, "their page is gone");
        app.undo();
        assert_eq!(app.props.count(), before, "and back with it");
        assert!(app.props.batches.iter().all(|b| b.layout == 0 && b.annots.iter().all(|a| a.page == 0)));
        app.redo();
        assert_eq!(app.props.count(), 0);
        app.undo();
        assert_eq!(app.props.count(), before);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn markups_past_the_last_page_stay_past_it() {
        // Markups for page 3 of a PDF that now has two.
        let mut app = with_pages(app(), &[vec2(600.0, 800.0); 2]);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        let lost = app.add(2, Kind::Rect { rect: Rect::from_min_size(pos2(5.0, 5.0), vec2(20.0, 20.0)) });
        app.insert_blank(1, true);
        assert_eq!(app.pages.len(), 3);
        assert_eq!(app.find(lost).map(|a| a.page), Some(3), "not on the page just added");
        app.delete_pages(&[0]);
        assert_eq!(app.find(lost).map(|a| a.page), Some(2));
    }

    #[test]
    fn gestures_dont_outlive_their_pages() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0); 2]);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        app.insert_blank(1, true);
        // Drawing on the page just added when its insert is undone.
        app.drag = Drag::Create { page: 2, start: pos2(10.0, 10.0), cur: pos2(50.0, 50.0) };
        app.undo();
        assert_eq!(app.pages.len(), 2);
        assert!(matches!(app.drag, Drag::Ignore), "the rest of the gesture is swallowed");

        // Esc drops pages being dragged.
        app.page_drag = Some(PageDrag { pages: vec![0], to: Some(2) });
        app.escape();
        app.finish_page_drag(&egui::Context::default());
        assert!(app.layout.is_none(), "nothing moved");

        // A PDF read for inserting is only taken for the request it answers.
        let anchor = app.anchor(0, false).unwrap();
        app.inserting = Some((PathBuf::from("/nowhere/set.pdf"), anchor, PathBuf::from("/a.pdf")));
        app.probed(PathBuf::from("/b.pdf"), Ok(("x.pdf".into(), vec![vec2(1.0, 1.0)])));
        assert!(app.insert_win.is_none() && app.inserting.is_some());
        app.probed(PathBuf::from("/a.pdf"), Ok(("x.pdf".into(), vec![vec2(1.0, 1.0)])));
        assert!(app.insert_win.is_some());

        // An image dropped on a sheet and still being stored when pages move is let go.
        app.pictures_in_flight = 1;
        let epoch = app.picture_epoch;
        app.move_pages(&[0], 2);
        assert_ne!(app.picture_epoch, epoch);
        assert!(app.status.contains("drop it again"));

        // The PDF gone when rearranging: markups stop saving, and it says so.
        let g = app.generation;
        app.relayout_failed(g, "not found".into());
        assert!(app.read_only && app.read_only_why.contains("reopen"));
        assert!(app.path.is_some(), "still open, its markups shown");
    }

    #[test]
    fn picked_pages_stay_with_their_pane() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0); 4]);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        app.toggle_split();
        app.page_sel = [0, 2].into_iter().collect();
        app.page_drag = Some(PageDrag { pages: vec![0, 2], to: Some(4) });
        app.activate_other();
        assert!(app.page_sel.is_empty() && app.page_drag.is_none());
    }

    #[test]
    fn a_page_menu_choice_waits_for_the_thumbnails() {
        let mut app = with_pages(app(), &[vec2(600.0, 800.0); 2]);
        app.path = Some(PathBuf::from("/nowhere/set.pdf"));
        app.page_op = Some(PageOp::Delete(vec![0]));
        assert_eq!(app.pages.len(), 2);
        app.page_op();
        assert_eq!(app.pages.len(), 1);
        assert!(app.page_op.is_none());
    }

    #[test]
    fn proposals_arrive_and_are_accepted_or_rejected() {
        let (mut app, dir) = reviewing("accept");
        rect(&mut app, 10.0, 10.0);
        app.poll_proposals(10.0);
        assert!(app.show_review, "new proposals open the review panel");
        assert_eq!(app.props.count(), 4);
        assert_eq!(app.props.batches[0].annots[0].label(), "W1: 15.00 sf", "measured with the proposed scale");

        // One markup from batch 2, then the rest of it rejected.
        let callout = app.props.batches[1].annots[1].id;
        app.prefs.author = "Reviewer".into();
        app.settle("2", Some(callout), None, true);
        assert_eq!(app.annots.len(), 2);
        // Made now by the reviewer, as saved on accepting.
        let saved = sidecar::load_file(&dir.join("doc.json")).unwrap();
        assert!(saved.annots.iter().any(|a| a.info.author == "Reviewer" && a.info.created.is_some()), "stamped as accepted");
        assert_eq!(app.props.batches[1].annots.len(), 1, "the file keeps the rest");
        app.settle("2", None, None, false);
        assert_eq!(app.annots.len(), 2, "rejecting adds nothing");
        assert_eq!(app.props.batches.len(), 1);

        // Batch 1 whole: its markup and its scale.
        app.settle("1", None, None, true);
        assert!(app.props.batches.is_empty());
        assert_eq!(app.annots.len(), 3);
        let saved = sidecar::load_file(&dir.join("doc.json")).unwrap();
        assert_eq!((saved.annots.len(), saved.scales.len()), (3, 1), "accepted work is saved before it leaves the proposals");
        assert!(!app.dirty);
        // Ids aren't reused once their batch is gone.
        assert_eq!(proposals::load_file(&dir.join("doc.proposals.json")).unwrap().take_id(), "3");
        assert_eq!(app.scales.len(), 1);
        assert!(app.annots.iter().map(|a| a.id).collect::<HashSet<_>>().len() == 3, "fresh ids");
        measure::relabel(&mut app.annots, &app.scales, app.prefs.units);
        assert_eq!(app.annots[2].label(), "W1: 15.00 sf");

        // Accepting is one undo step, scale included.
        app.undo();
        assert_eq!((app.annots.len(), app.scales.len()), (2, 0));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn accepted_groups_stay_together_and_read_only_cant_accept() {
        let (mut app, dir) = reviewing("groups");
        app.annots.push(Annot { id: 50, page: 0, color: [0; 3], width: 1.0, wrap_w: None, group: Some(2), info: Default::default(), style: Default::default(), kind: Kind::Rect { rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(10.0, 10.0)) } });
        app.next_id = 51;
        app.poll_proposals(10.0);
        app.read_only = true;
        app.settle("2", None, None, true);
        assert_eq!(app.props.count(), 4, "nothing taken while not autosaving");
        app.read_only = false;
        // One at a time: the callout joins the cloud's group.
        let (cloud, callout) = (app.props.batches[1].annots[0].id, app.props.batches[1].annots[1].id);
        app.settle("2", Some(cloud), None, true);
        app.settle("2", Some(callout), None, true);
        let groups: Vec<Option<u64>> = app.annots.iter().skip(1).map(|a| a.group).collect();
        assert_eq!(groups.len(), 2);
        assert!(groups[0].is_some());
        assert_eq!(groups[0], groups[1], "the cloud and its callout stay grouped");
        assert_ne!(groups[0], Some(2), "without joining an existing group");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_break_line_is_accepted_with_its_erasure() {
        let (mut app, dir) = reviewing("breakline");
        let ops = serde_json::json!([
            {"op": "breakline", "page": 1, "from": [100, 300], "to": [400, 300], "side": [250, 400], "group": "g"},
            {"op": "cloud", "page": 1, "rect": [50, 50, 90, 90], "group": "g"}
        ]);
        let b = crate::ops::parse(&ops, &app.pages, 10, 5).unwrap();
        let file = dir.join("doc.proposals.json");
        let mut p: Proposals = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        p.batches.push(proposals::Proposal { id: "3".into(), agent: "test".into(), summary: String::new(), created: String::new(), annots: b.annots, scales: b.scales, accepted_groups: Default::default(), layout: 0 });
        std::fs::write(&file, serde_json::to_vec(&p).unwrap()).unwrap();
        app.poll_proposals(10.0);
        let n = app.annots.len();
        // The line alone, asked for: its erasure comes first, then the line; the cloud waits.
        let line = app.props.batches.iter().find(|b| b.id == "3").unwrap().annots.iter().find(|a| a.style.breakline).unwrap().id;
        app.settle("3", Some(line), None, true);
        let added: Vec<_> = app.annots[n..].iter().map(|a| (a.style.erase, a.style.breakline)).collect();
        assert_eq!(added, [(true, false), (false, true)]);
        assert_eq!(app.annots[n].group, app.annots[n + 1].group);
        assert_eq!(app.props.batches.iter().find(|b| b.id == "3").unwrap().annots.len(), 1, "the cloud is still proposed");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_failed_save_accepts_nothing() {
        let (mut app, dir) = reviewing("savefail");
        app.poll_proposals(10.0);
        // The markups file's folder is a file: saving fails.
        std::fs::write(dir.join("blocker"), b"").unwrap();
        app.markups_file = Some(dir.join("blocker").join("doc.json"));
        app.settle("1", None, None, true);
        assert!(app.annots.is_empty() && app.scales.is_empty());
        assert_eq!(app.props.count(), 4, "still proposed");
        assert!(app.undo.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Autosave writes in the background; a failure comes back and leaves the
    /// markups unsaved, and a save that waits sees every background one land first.
    #[test]
    fn autosave_writes_in_the_background_and_reports_failures() {
        let (mut app, dir) = reviewing("autosave");
        let file = dir.join("doc.json");
        for i in 0..20 {
            rect(&mut app, 10.0 * i as f32, 10.0);
            app.changed();
            app.autosave();
            assert!(!app.dirty);
        }
        app.saver.flush();
        assert_eq!(sidecar::load_file(&file).unwrap().annots.len(), 20, "the last background save landed");
        app.poll_saves();
        assert!(!app.dirty && !app.status.contains("FAILED"));

        // The file's folder is a file: the background save fails, and says so.
        std::fs::write(dir.join("blocker"), b"").unwrap();
        app.markups_file = Some(dir.join("blocker").join("doc.json"));
        rect(&mut app, 300.0, 300.0);
        app.changed();
        app.autosave();
        app.saver.flush();
        app.poll_saves();
        assert!(app.dirty && app.status.contains("AUTOSAVE FAILED"), "{}", app.status);

        // Back to a good place: a waiting save goes after the background ones.
        app.markups_file = Some(file.clone());
        rect(&mut app, 400.0, 400.0);
        app.changed();
        app.autosave();
        rect(&mut app, 500.0, 400.0);
        app.changed();
        app.save_sidecar();
        assert!(!app.dirty);
        assert_eq!(sidecar::load_file(&file).unwrap().annots.len(), 23);
        app.poll_saves();
        assert!(!app.dirty, "an older background result doesn't undo the newer save");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Long jobs handed to greenline-cli: the markups are saved first (or the
    /// job stays in the app), and its answers read as the worker's would be.
    #[test]
    fn jobs_for_the_command_line_save_first_and_report_back() {
        let (mut app, dir) = reviewing("cli");
        rect(&mut app, 10.0, 10.0);
        assert!(app.markups_saved());
        assert_eq!(sidecar::load_file(&dir.join("doc.json")).unwrap().annots.len(), 1, "on disk for the command line to read");
        app.read_only = true;
        assert!(!app.markups_saved(), "not saving: the app exports what it has");
        app.cli_done.0.send((CliJob::Export, Ok(serde_json::json!({"file": "/x/doc_markup.pdf", "markups": 1, "characters_without_font": 0})))).unwrap();
        app.poll_cli();
        let n = app.notice.take().unwrap();
        assert!(n.ok && n.file == Some(PathBuf::from("/x/doc_markup.pdf")), "{}", n.body);
        app.cli_done.0.send((CliJob::Shrink, Ok(serde_json::json!({"file": "/x/doc_smaller.pdf", "bytes_before": 10_485_760, "bytes_after": 2_097_152, "images_recompressed": 3, "images_kept": 1, "check_pages": [2]})))).unwrap();
        app.poll_cli();
        let n = app.notice.take().unwrap();
        assert!(n.body.contains("10.0 MB → 2.0 MB (3 images); check page 2"), "{}", n.body);
        app.cli_done.0.send((CliJob::Export, Err("disk full".into()))).unwrap();
        app.poll_cli();
        let n = app.notice.take().unwrap();
        assert!(!n.ok && n.title == "Export failed" && n.body == "disk full");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_retried_accept_doesnt_add_twice_and_scales_match_by_value() {
        let (mut app, dir) = reviewing("retry");
        app.poll_proposals(10.0);
        // As if an earlier accept saved W1 but couldn't rewrite the proposals.
        let w1 = app.props.batches[0].annots[0].clone();
        app.annots.push(Annot { id: 77, ..w1.clone() });
        app.accepted = vec![format!("1/{}:77", w1.id)];
        app.settle("1", Some(w1.id), None, true);
        assert_eq!(app.annots.len(), 1, "not added again");
        assert!(app.props.batches[0].annots.is_empty(), "but taken out of the proposals");
        // A scale row that no longer matches the file does nothing.
        let mut stale = app.props.batches[0].scales[0].clone();
        stale.per_pt *= 2.0;
        app.settle("1", None, Some(stale), true);
        assert!(app.scales.is_empty());
        let s = app.props.batches[0].scales[0].clone();
        app.settle("1", None, Some(s), true);
        assert_eq!(app.scales.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_retried_accept_keeps_groups_together() {
        let (mut app, dir) = reviewing("retrygroup");
        app.poll_proposals(10.0);
        // The cloud was taken in (as markup 90, group 9) but the proposals write failed.
        let cloud = app.props.batches[1].annots[0].clone();
        app.annots.push(Annot { id: 90, group: Some(9), ..cloud.clone() });
        app.accepted = vec![format!("2/{}:90", cloud.id)];
        app.next_id = 91;
        app.settle("2", None, None, true);
        assert_eq!(app.annots.len(), 2, "the cloud isn't added again");
        assert_eq!(app.annots[1].group, Some(9), "the callout joins the cloud's group");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn accepting_one_row_recovers_its_groups_receipt_from_the_batch() {
        let (mut app, dir) = reviewing("retryrow");
        app.poll_proposals(10.0);
        let (cloud, callout) = (app.props.batches[1].annots[0].clone(), app.props.batches[1].annots[1].id);
        app.annots.push(Annot { id: 90, group: Some(9), ..cloud.clone() });
        app.accepted = vec![format!("2/{}:90", cloud.id)];
        app.next_id = 91;
        app.settle("2", Some(callout), None, true);
        assert_eq!(app.annots.last().unwrap().group, Some(9));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_failed_proposals_write_still_shows_what_was_saved() {
        let (mut app, dir) = reviewing("propfail");
        app.poll_proposals(10.0);
        // The proposals temp file's name is taken by a folder: the rewrite fails after the markups save.
        std::fs::create_dir_all(dir.join(format!("doc.proposals.json.{}.tmp", std::process::id()))).unwrap();
        app.settle("1", None, None, true);
        assert_eq!(app.annots.len(), 1, "saved, so shown");
        assert_eq!(sidecar::load_file(&dir.join("doc.json")).unwrap().annots.len(), 1);
        assert_eq!(app.props.batches.len(), 2, "still proposed");
        // The reviewer changes the scale meanwhile.
        app.scales[0].per_pt *= 2.0;
        let mine = app.scales[0].clone();
        // Accepting again once the file can be written adds nothing twice, and keeps their scale.
        std::fs::remove_dir_all(dir.join(format!("doc.proposals.json.{}.tmp", std::process::id()))).unwrap();
        app.settle("1", None, None, true);
        assert_eq!(app.annots.len(), 1);
        assert_eq!(app.scales, vec![mine]);
        assert_eq!(app.props.batches.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn receipt_ids_arent_handed_out_again() {
        let a = Annot { id: 3, page: 0, color: [0; 3], width: 1.0, wrap_w: None, group: None, info: Default::default(), style: Default::default(), kind: Kind::Rect { rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(5.0, 5.0)) } };
        assert_eq!(first_free_id(&[a.clone()], &["1/5:12".into(), "1/scale:{\"page\":0}".into()]), 13);
        assert_eq!(first_free_id(&[a], &[]), 4);
        assert_eq!(first_free_id(&[], &[]), 1);
    }

    #[test]
    fn reserved_groups_arent_handed_out_again() {
        let (mut app, dir) = reviewing("reserved");
        app.poll_proposals(10.0);
        let cloud = app.props.batches[1].annots[0].id;
        app.settle("2", Some(cloud), None, true);
        let g = app.annots[0].group.unwrap();
        app.undo();
        assert!(app.annots.is_empty());
        assert!(app.next_group() > g, "the callout still waits to join group {g}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A busy review sheet: about 400 markups of every kind on an ARCH D page.
    fn busy_app() -> App {
        busy_app_with(400)
    }

    fn busy_app_with(n: usize) -> App {
        let mut app = App::with(None, String::new(), sidecar::Prefs::default());
        app.pages = vec![vec2(2592.0, 1728.0); 3];
        (app.page_y, app.doc_w, app.doc_h) = layout(&app.pages);
        app.canvas = Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0));
        app.fit_width();
        let dashed = Arc::new(patterns::builtin_line_types()[0].clone());
        let hatch = HatchFill { pattern: Arc::new(patterns::builtin_hatches()[0].clone()), scale: 1.0 };
        for i in 0..n {
            let (x, y) = (40.0 + (i % 20) as f32 * 125.0, 40.0 + (i / 20 % 20) as f32 * 80.0);
            let r = Rect::from_min_size(pos2(x, y), vec2(100.0, 60.0));
            let kind = match i % 8 {
                0 => Kind::Callout { anchor: pos2(x + 110.0, y + 70.0), pos: pos2(x, y), box_w: 100.0, text: "Confirm flashing lap at sill and jamb, typ.".into(), size: 10.0, leaders: vec![] },
                1 => Kind::Cloud { rect: r },
                2 => Kind::Rect { rect: r },
                3 => Kind::Poly { pts: vec![pos2(x, y), pos2(x + 100.0, y), pos2(x + 100.0, y + 60.0), pos2(x + 50.0, y + 30.0), pos2(x, y + 60.0)], closed: true },
                4 => Kind::Measure { pts: vec![pos2(x, y), pos2(x + 100.0, y + 40.0)], area: false, name: String::new(), value: String::new(), typed: None, size: 10.0 },
                5 => Kind::Pen { pts: (0..120).map(|k| pos2(x + k as f32 * 0.8, y + 30.0 + (k as f32 * 0.3).sin() * 20.0)).collect() },
                6 => Kind::Text { pos: pos2(x, y), box_w: 110.0, text: "Provide backer rod and sealant at all control joints".into(), size: 10.0 },
                _ => Kind::Arrow { a: pos2(x, y), b: pos2(x + 90.0, y + 50.0) },
            };
            let id = app.add(0, kind);
            let a = app.find_mut(id).unwrap();
            match i % 8 {
                1 if i % 16 == 1 => a.style.fill = Some(Fill { color: [228, 0, 0], alpha: 60 }),
                2 => a.style.line = Some(dashed.clone()),
                3 => a.style.hatch = Some(hatch.clone()),
                _ => {}
            }
        }
        app.scales = vec![Scale::from_ratio(0, None, 48.0, "1/4\" = 1'-0\"")];
        app.show_markups = true;
        app
    }

    /// The note editor is a line of the note's own text high, caret and all,
    /// zoomed out or in: not a line of menu text.
    #[test]
    fn note_editor_is_sized_to_the_note() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        for zoom in [0.5, 3.0] {
            let mut app = app();
            app.zoom = zoom;
            let id = callout(&mut app, pos2(50.0, 50.0), pos2(200.0, 200.0));
            app.start_edit(id);
            let generation = app.generation;
            for _ in 0..2 {
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0))), ..Default::default() };
                ctx.run_ui(input, |ui| app.text_editor(ui.ctx())).textures_delta.clear();
            }
            let fs = (12.0 * zoom * app.text_k.unwrap_or((1.0, 0.8)).0).max(6.0);
            let row = ctx.fonts_mut(|f| f.row_height(&FontId::new(fs, helv())));
            let r = ctx.read_response(egui::Id::unique(("greenline-edit", generation, id))).expect("the editor").rect;
            assert!((r.height() - row).abs() < 1.0, "at {zoom}x: {} high for a {row} line", r.height());
        }
    }

    /// cargo test --release --lib bench_frames -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_frames() {
        let n = std::env::var("GREENLINE_BENCH_MARKUPS").ok().and_then(|v| v.parse().ok()).unwrap_or(400);
        let mut app = busy_app_with(n);
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let frames = 60;
        let (mut ui_t, mut tess_t, mut prims) = (std::time::Duration::ZERO, std::time::Duration::ZERO, 0usize);
        let mut parts = [std::time::Duration::ZERO; 5];
        for f in 0..frames {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1900.0, 1000.0))), ..Default::default() };
            let t = std::time::Instant::now();
            let out = ctx.run_ui(input, |ui| {
                let t = std::time::Instant::now();
                egui::Panel::left("thumbs").default_size(170.0).show(ui, |ui| app.sidebar(ui));
                parts[0] += t.elapsed();
                let t = std::time::Instant::now();
                egui::Panel::right("markups").default_size(280.0).show(ui, |ui| app.markup_list(ui));
                parts[1] += t.elapsed();
                egui::CentralPanel::no_frame().show(ui, |ui| {
                    app.canvas = ui.max_rect();
                    // Hovering in Select runs the hit test, as moving the pointer does.
                    let t = std::time::Instant::now();
                    let h = pos2(300.0 + f as f32, 300.0);
                    let over = app.page_at(h).map(|pg| (pg, app.screen_to_page(pg, h)));
                    if let Some((pg, p)) = over {
                        std::hint::black_box(app.hit(pg, p));
                    }
                    parts[2] += t.elapsed();
                    let t = std::time::Instant::now();
                    app.paint(ui);
                    parts[3] += t.elapsed();
                });
                let t = std::time::Instant::now();
                measure::relabel(&mut app.annots, &app.scales, app.prefs.units);
                parts[4] += t.elapsed();
            });
            ui_t += t.elapsed();
            let t = std::time::Instant::now();
            let prim = ctx.tessellate(out.shapes, 1.0);
            tess_t += t.elapsed();
            prims = prim.len();
            // Pan a little each frame, as scrolling does.
            app.offset.y += 1.0;
        }
        eprintln!("{} markups: ui {:?}/frame, tessellate {:?}/frame ({prims} clipped prims)", app.annots.len(), ui_t / frames, tess_t / frames);
        let names = ["thumbnails", "markup list", "hover hit test", "paint", "relabel"];
        for (n, t) in names.iter().zip(parts) {
            eprintln!("  {n}: {:?}/frame", t / frames);
        }
    }

    /// Many markups in view are tessellated into several meshes (`batch`), not
    /// one huge one.
    #[test]
    fn many_markups_draw_in_several_meshes() {
        let mut app = busy_app_with(400);
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::no_frame().show(ui, |ui| {
                app.canvas = ui.max_rect();
                app.paint(ui);
            });
        });
        out.textures_delta.clear();
        let meshes = ctx.tessellate(out.shapes, 1.0).into_iter().filter(|p| matches!(p.primitive, egui::epaint::Primitive::Mesh(_))).count();
        assert!(meshes >= 400 / 64, "{meshes} meshes");
        assert_eq!(batch(&ctx.layer_painter(egui::LayerId::background()), 0).clip_rect(), ctx.layer_painter(egui::LayerId::background()).clip_rect());
    }

    /// What a merge brought in and was then deleted here stays deleted, and a
    /// merge that only kept Greenline's edits isn't made again each time.
    #[test]
    fn what_a_merge_brought_in_can_be_deleted() {
        let rect = |id: u64, x: f32| Annot { id, page: 0, color: [0, 0, 0], width: 2.0, kind: Kind::Rect { rect: Rect::from_min_size(pos2(x, 0.0), vec2(10.0, 10.0)) }, wrap_w: None, group: None, style: Default::default(), info: Default::default() };
        let c = |annots: Vec<Annot>, origins: Vec<[usize; 3]>| carry::Carried { token: "t".into(), annots, origins, edits_read: true, ..Default::default() };
        let (mut annots, mut scales, mut next, mut synced) = (Vec::new(), Vec::new(), 1, None);
        let (took, _) = sync_carried(c(vec![rect(1, 0.0), rect(2, 50.0)], vec![[0, 0, 0], [1, 0, 0]]), None, &mut annots, &mut scales, &mut next, &[], &mut synced, measure::Units::Imperial);
        assert!(took && synced.is_some());
        // Here: the second moved. There: a copy of the first, the second moved too.
        annots[1] = rect(2, 60.0);
        let back = c(vec![rect(9, 0.0), rect(9, 20.0), rect(9, 70.0)], vec![[0, 0, 0], [0, 1, 0], [1, 0, 0]]);
        let (dirty, note) = sync_carried(back.clone(), Some(true), &mut annots, &mut scales, &mut next, &[], &mut synced, measure::Units::Imperial);
        assert!(dirty);
        assert!(note.unwrap().contains("kept your edits"));
        assert_eq!(annots.len(), 3);
        // The copy deleted here; opened again (as saved together): stays gone, nothing said.
        annots.retain(|a| a.id != 3);
        let (dirty, note) = sync_carried(back, Some(true), &mut annots, &mut scales, &mut next, &[], &mut synced, measure::Units::Imperial);
        assert!(!dirty && note.is_none(), "{note:?}");
        assert_eq!(annots.len(), 2);
        assert_eq!(annots[1], rect(2, 60.0));
    }

    /// A measurement changed in Revu comes in measured to the document's
    /// scale now, not the one it was exported with; and what was taken in is
    /// saved with the markups and kept with the tab.
    #[test]
    fn a_merged_measurement_reads_the_scale_now_and_the_snapshot_saves() {
        let m = |id: u64, color: Rgb, value: &str| Annot { id, page: 0, color, width: 2.0, kind: Kind::Measure { pts: vec![pos2(0.0, 0.0), pos2(72.0, 0.0)], area: false, name: String::new(), value: value.into(), typed: None, size: 10.0 }, wrap_w: None, group: None, style: Default::default(), info: Default::default() };
        let c = |annots: Vec<Annot>| carry::Carried { token: "t".into(), origins: vec![[0, 0, 0]], annots, edits_read: true, ..Default::default() };
        let (mut annots, mut next, mut synced) = (Vec::new(), 1, None);
        let mut scales = Vec::new();
        sync_carried(c(vec![m(1, [0, 0, 0], "4'-0\"")]), None, &mut annots, &mut scales, &mut next, &[], &mut synced, measure::Units::Imperial);
        // The scale here now: 1" = 1'-0" (an inch on paper, a foot).
        scales = vec![Scale::from_ratio(0, None, 12.0, "1\" = 1'-0\"")];
        measure::relabel(&mut annots, &scales, measure::Units::Imperial);
        let here = annots[0].label().to_string();
        assert_ne!(here, "4'-0\"");
        sync_carried(c(vec![m(9, [255, 0, 0], "4'-0\"")]), Some(true), &mut annots, &mut scales, &mut next, &[], &mut synced, measure::Units::Imperial);
        assert_eq!(annots[0].color, [255, 0, 0]);
        assert_eq!(annots[0].label(), here);
        // Saved with the markups, and carried with the tab.
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        app.markups_file = Some(PathBuf::from("/tmp/a.json"));
        app.synced = synced.clone();
        assert_eq!(app.sidecar_now().map(|(_, s)| s.synced), Some(synced.clone()));
        let mut parked = Parked::default();
        app.swap_doc(&mut parked);
        assert_eq!(parked.synced, synced);
        assert!(app.synced.is_none());
    }

    #[test]
    fn a_document_left_in_the_other_pane_renders_when_shown_again() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 1;
        app.toggle_split();
        // B in the active pane, A in the other.
        let mut parked = app.park();
        app.leaving_shown_doc(&mut parked);
        app.tabs[0].parked = Some(parked);
        app.tabs.push(Tab::default());
        app.cur_tab = 1;
        app.path = Some(PathBuf::from("/b.pdf"));
        app.generation = 2;
        app.pages = vec![vec2(600.0, 800.0)];
        app.page_y = vec![0.0];
        app.doc_w = 600.0;
        app.canvas = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1000.0));
        // The other pane (A) asks for its page.
        let mut w = Wanted::default();
        app.with_other(|o| { o.canvas = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1000.0)); o.request_renders(&ctx, 100.0, &mut w, false) });
        let n_other = w.reqs.len();
        assert!(n_other > 0);
        // Unsplit before the render arrives; the worker drops it (not in keep any more).
        app.toggle_split();
        app.switch_tab(0);
        assert_eq!(app.path, Some(PathBuf::from("/a.pdf")));
        let mut w = Wanted::default();
        app.request_renders(&ctx, 200.0, &mut w, true);
        assert!(w.reqs.iter().any(|r| matches!(r, Req::Render { layer: Layer::Base, .. })), "page never re-requested");
    }

    #[test]
    fn a_failed_save_still_counts_after_another_documents_save() {
        let (mut app, dir) = reviewing("seq");
        std::fs::write(dir.join("blocker"), b"").unwrap();
        app.markups_file = Some(dir.join("blocker").join("a.json"));
        rect(&mut app, 300.0, 300.0);
        app.changed();
        app.autosave(); // seq 1, will fail
        app.saver.flush(); // (stands for a slow write: result not yet polled)
        // Switch to B, edit, autosave, switch back to A before polling.
        let mut parked = app.park();
        app.leaving_shown_doc(&mut parked);
        app.tabs[0].parked = Some(parked);
        app.tabs.push(Tab::default());
        app.cur_tab = 1;
        app.path = Some(dir.join("b.pdf"));
        app.markups_file = Some(dir.join("b.json"));
        app.pages = vec![vec2(600.0, 800.0)];
        app.page_y = vec![0.0];
        rect(&mut app, 100.0, 100.0);
        app.changed();
        app.autosave(); // seq 2
        app.switch_tab(0);
        app.poll_saves();
        assert!(app.dirty, "A's failed save was silently taken as saved");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_tab_whose_background_save_failed_stays_open() {
        let (mut app, dir) = reviewing("close");
        std::fs::write(dir.join("blocker"), b"").unwrap();
        // B open in another tab, A shown.
        let mut parked = app.park();
        parked.path = Some(dir.join("b.pdf"));
        app.tabs[0].parked = Some(parked);
        app.tabs.push(Tab::default());
        app.cur_tab = 1;
        app.path = Some(dir.join("a.pdf"));
        app.markups_file = Some(dir.join("blocker").join("a.json"));
        app.pages = vec![vec2(600.0, 800.0)];
        app.page_y = vec![0.0];
        rect(&mut app, 300.0, 300.0);
        app.changed();
        app.autosave();
        app.saver.flush();
        app.close_tab(1);
        app.poll_saves();
        assert_eq!(app.tabs.len(), 2, "tab closed with its only save failed");
        assert!(app.dirty && app.status.contains("Autosave failed"), "{}", app.status);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_calibration_line_stays_with_its_document() {
        let mut app = app();
        app.path = Some(PathBuf::from("/b.pdf"));
        app.generation = 1;
        app.toggle_split();
        let mut parked = app.park();
        app.leaving_shown_doc(&mut parked);
        app.tabs[0].parked = Some(parked);
        app.tabs.push(Tab::default());
        app.cur_tab = 1;
        app.path = Some(PathBuf::from("/a.pdf"));
        app.generation = 2;
        app.pages = vec![vec2(600.0, 800.0); 3];
        (app.page_y, app.doc_w, app.doc_h) = layout(&app.pages);
        app.scale_win.open = true;
        app.scale_win.calib = Some((2, pos2(0.0, 0.0), pos2(300.0, 0.0)));
        app.activate_other();
        assert_eq!(app.path, Some(PathBuf::from("/b.pdf")));
        assert!(app.scale_win.calib.is_none(), "a's line isn't b's");
        assert!(app.scale_page() < app.pages.len(), "scale window would index pages[{}]", app.scale_page());
    }

    #[test]
    fn selected_markups_rotate_and_flip_about_their_middle() {
        let mut app = app();
        let l = app.add(0, Kind::Line { a: pos2(100.0, 100.0), b: pos2(300.0, 100.0) });
        let r = app.add(0, Kind::Rect { rect: Rect::from_min_max(pos2(100.0, 200.0), pos2(300.0, 300.0)) });
        app.selected = vec![l, r];
        // Together they span 100..300 x 100..300: the middle is (200, 200).
        app.turn_selected(Turn::Clockwise);
        let Kind::Line { a, b } = app.find(l).unwrap().kind else { panic!() };
        assert_eq!((a, b), (pos2(300.0, 100.0), pos2(300.0, 300.0)));
        let Kind::Rect { rect } = app.find(r).unwrap().kind else { panic!() };
        assert_eq!(rect, Rect::from_min_max(pos2(100.0, 100.0), pos2(200.0, 300.0)));
        app.turn_selected(Turn::Counterclockwise);
        let Kind::Line { a, b } = app.find(l).unwrap().kind else { panic!() };
        assert_eq!((a, b), (pos2(100.0, 100.0), pos2(300.0, 100.0)));
        app.turn_selected(Turn::FlipVertical);
        let Kind::Rect { rect } = app.find(r).unwrap().kind else { panic!() };
        assert_eq!(rect, Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 200.0)));
        // A note stays upright, its middle following.
        let t = app.add(0, Kind::Text { pos: pos2(400.0, 100.0), box_w: 100.0, text: "Hi".into(), size: 10.0 });
        let before = app.find(t).unwrap().text_box().unwrap();
        app.selected = vec![l, t];
        app.turn_selected(Turn::FlipHorizontal);
        let after = app.find(t).unwrap().text_box().unwrap();
        assert_eq!(after.size(), before.size());
        // About the middle of the line and the note's middle.
        assert!((after.center().x - 100.0).abs() < 0.01, "{after:?}");
        // One undo step each.
        app.undo();
        assert_eq!(app.find(t).unwrap().text_box().unwrap(), before);
    }

    #[test]
    fn a_wide_callout_turned_and_turned_back_is_where_it_was() {
        let mut app = app();
        let c = callout(&mut app, pos2(150.0, 200.0), pos2(220.0, 190.0));
        if let Some(Kind::Callout { box_w, .. }) = app.find_mut(c).map(|a| &mut a.kind) {
            *box_w = 160.0;
        }
        let before = app.find(c).unwrap().clone();
        app.selected = vec![c];
        for (there, back) in [(Turn::Clockwise, Turn::Counterclockwise), (Turn::Counterclockwise, Turn::Clockwise)] {
            app.turn_selected(there);
            app.turn_selected(back);
            let now = app.find(c).unwrap();
            let (Kind::Callout { anchor, .. }, Kind::Callout { anchor: was, .. }) = (&now.kind, &before.kind) else { panic!() };
            assert!((*anchor - *was).length() < 0.01, "tip at {anchor:?}, was {was:?}");
            assert!((now.text_box().unwrap().center() - before.text_box().unwrap().center()).length() < 0.01);
        }
    }

    #[test]
    fn shift_straightens_exactly() {
        let from = pos2(10.0, 10.0);
        assert_eq!(straight(from, pos2(13.0, 410.0)).x, 10.0);
        assert_eq!(straight(from, pos2(410.0, 7.0)).y, 10.0);
        let d = straight(from, pos2(110.0, 104.0)) - from;
        assert!((d.x - d.y).abs() < 1e-4);
    }

    #[test]
    fn clicking_into_a_note_keeps_its_box() {
        let mut app = app();
        let t = app.add(0, Kind::Text { pos: pos2(100.0, 100.0), box_w: 60.0, text: "Short".into(), size: 10.0 });
        let before = app.find(t).unwrap().text_box().unwrap();
        app.start_edit(t);
        assert_eq!(app.find(t).unwrap().text_box().unwrap(), before);
        app.commit_edit();
        // A new, empty one gets room to type in.
        app.set_tool(Tool::Text);
        app.click(app.page_to_screen(0, pos2(200.0, 400.0)), false, Mods::default());
        let w = app.find(app.editing.unwrap()).unwrap().text_box().unwrap().width();
        assert_eq!(w, annot::default_box_w(app.text_size));
    }

    #[test]
    fn more_colors_and_custom_ones_color_the_selection() {
        let mut app = app();
        let r = rect(&mut app, 10.0, 10.0);
        app.selected = vec![r];
        app.set_rgb(annot::MORE_COLORS[4].0);
        assert_eq!(app.find(r).unwrap().color, annot::MORE_COLORS[4].0);
        app.set_fill_rgb(Some([1, 2, 3]));
        assert_eq!(app.find(r).unwrap().style.fill.map(|f| f.color), Some([1, 2, 3]));
        // A new markup takes the tool's color.
        app.set_tool(Tool::Rect);
        app.set_rgb([9, 9, 9]);
        assert_eq!(app.color(), [9, 9, 9]);
    }

    #[test]
    fn the_tool_panel_starts_off_and_turns_on_with_the_suggested_set() {
        let mut app = app();
        assert!(!app.tool_panel_on());
        app.set_tool_panel(true);
        assert!(app.tool_panel_on());
        assert_eq!(app.prefs.toolbar, crate::quickbar::STARTER.to_vec());
        // Picked buttons stay when it's hidden and shown again.
        app.prefs.toolbar = vec![Action::Pen];
        app.set_tool_panel(false);
        app.set_tool_panel(true);
        assert_eq!(app.prefs.toolbar, vec![Action::Pen]);
    }

    #[test]
    fn the_team_panel_is_taken_and_followed_until_changed() {
        use crate::quickbar::Panel;
        let mut app = app();
        let team = Panel { buttons: vec![Action::Select, Action::Cloud, Action::Undo], lines: Some(vec![Action::Undo]) };
        app.team_panel = Some(team.clone());
        app.set_tool_panel(true);
        assert!(app.prefs.toolbar_team);
        assert_eq!(app.panel_bar(), (team.buttons.clone(), team.lines.clone()), "turned on with no buttons: the team's");
        // The team changes it: followed.
        app.team_panel = Some(Panel { buttons: vec![Action::Pen], lines: None });
        assert_eq!(app.panel_bar().0, vec![Action::Pen]);
        // The team folder gone: the copy taken stays, as last read.
        let v2 = Panel { buttons: vec![Action::Rect, Action::Cloud], lines: None };
        let (tx, rx) = mpsc::channel();
        tx.send(TeamLoad { stamps: vec![], problems: vec![], words: vec![], summary: String::new(), templates: None, staff: vec![], tools: vec![], panel: Some(Ok(v2.clone())) }).unwrap();
        app.team_rx = Some(rx);
        app.poll_team();
        app.team_panel = None;
        assert_eq!(app.panel_bar().0, v2.buttons);
        // Changed by hand: one's own from then on.
        app.team_panel = Some(team.clone());
        app.set_panel(vec![Action::Pen, Action::Rect], Some(vec![Action::Rect]));
        assert!(!app.prefs.toolbar_team);
        assert_eq!(app.panel_bar(), (vec![Action::Pen, Action::Rect], Some(vec![Action::Rect])));
        app.use_team_panel();
        assert_eq!(app.panel_bar().0, team.buttons, "until the team's is picked again");
        // Saved and read back.
        let back: sidecar::Prefs = serde_json::from_str(&serde_json::to_string(&app.prefs).unwrap()).unwrap();
        assert!(back.toolbar_team && back.toolbar_lines == team.lines);
    }

    #[test]
    fn panel_buttons_act_on_the_selection() {
        let mut app = app();
        let id = app.add(0, Kind::Line { a: pos2(100.0, 100.0), b: pos2(200.0, 100.0) });
        assert!(!app.action_enabled(Action::TurnClockwise));
        app.selected = vec![id];
        assert!(app.action_enabled(Action::TurnClockwise));
        app.run_action(Action::TurnClockwise);
        match &app.find(id).unwrap().kind {
            Kind::Line { a, b, .. } => {
                assert!((a.x - 150.0).abs() < 0.01 && (b.x - 150.0).abs() < 0.01, "{a:?} {b:?}");
            }
            _ => panic!(),
        }
        app.run_action(Action::Duplicate);
        assert_eq!(app.annots.len(), 2);
        app.run_action(Action::Delete);
        assert_eq!(app.annots.len(), 1);
        app.run_action(Action::Dimension);
        assert_eq!(app.tool, Tool::Dimension);
        assert!(app.action_on(Action::Dimension));
        app.run_action(Action::Commands);
        assert!(app.palette.is_some());
    }

    #[test]
    fn match_format_gives_clicked_markups_the_look() {
        let mut app = app();
        let src = rect(&mut app, 10.0, 10.0);
        let dst = rect(&mut app, 300.0, 300.0);
        let line = app.add(0, Kind::Line { a: pos2(10.0, 500.0), b: pos2(200.0, 500.0) });
        if let Some(a) = app.find_mut(src) {
            a.color = COLORS[1].0;
            a.width = 4.0;
            a.style.fill = Some(Fill { color: COLORS[2].0, alpha: 100 });
        }
        app.selected = vec![src];
        app.start_matching();
        assert!(app.matching.is_some());
        app.click(app.page_to_screen(0, pos2(300.0, 350.0)), false, Mods::default());
        let d = app.find(dst).unwrap();
        assert_eq!((d.color, d.width, d.style.fill), (COLORS[1].0, 4.0, Some(Fill { color: COLORS[2].0, alpha: 100 })));
        // A line takes the color and width, not the fill; still matching until Esc.
        app.click(app.page_to_screen(0, pos2(100.0, 500.0)), false, Mods::default());
        let l = app.find(line).unwrap();
        assert_eq!((l.color, l.width, l.style.fill), (COLORS[1].0, 4.0, None));
        app.escape();
        assert!(app.matching.is_none());
        app.undo();
        assert_eq!(app.find(line).unwrap().color, COLORS[0].0);
    }

    #[test]
    fn a_break_line_hides_the_drawing_past_it_and_moves_with_it() {
        let mut app = app();
        app.set_tool(Tool::Breakline);
        // Across the sheet at y = 300, then a click below it, 200 out.
        let (a, b) = (app.page_to_screen(0, pos2(100.0, 300.0)), app.page_to_screen(0, pos2(400.0, 300.0)));
        drag(&mut app, a, b, PLAIN);
        assert!(app.annots.is_empty(), "the side comes next");
        let side = app.page_to_screen(0, pos2(250.0, 500.0));
        app.click(side, false, PLAIN);
        assert_eq!(app.annots.len(), 2);
        let erase = app.annots.iter().find(|a| a.style.erase).unwrap().clone();
        let line = app.annots.iter().find(|a| !a.style.erase).unwrap().clone();
        assert!(erase.style.flat && erase.group.is_some() && erase.group == line.group);
        let r = erase.extent();
        assert!((r.min.y - 300.0).abs() < 1.0 && (r.max.y - 500.0).abs() < 1.0 && (r.min.x - 100.0).abs() < 1.0 && (r.max.x - 400.0).abs() < 1.0, "{r:?}");
        // One undo step takes both.
        app.undo();
        assert!(app.annots.is_empty());
        app.redo();
        // Picking the line picks the erased area with it: moved together, deleted together.
        app.set_tool(Tool::Select);
        app.selected.clear();
        let on = app.page_to_screen(0, pos2(120.0, 300.0));
        app.click(on, false, PLAIN);
        assert_eq!(app.selected.len(), 2);
        let to = on + vec2(0.0, 50.0) * app.zoom;
        drag(&mut app, on, to, PLAIN);
        let moved = app.annots.iter().find(|a| a.style.erase).unwrap().extent();
        assert!((moved.min.y - 350.0).abs() < 1.0, "{moved:?}");
        app.delete_selected();
        assert!(app.annots.is_empty());
        // Ctrl+A takes the erased area along too.
        app.undo();
        app.selected = app.all_on(0);
        assert_eq!(app.selected.len(), 2);
        app.delete_selected();
        assert!(app.annots.is_empty(), "nothing left erased");
    }

    #[test]
    fn form_fields_are_filled_in_by_clicking_and_undone() {
        let mut app = app();
        let field = |name: &str, kind: forms::Kind, value: &str, at: Rect, on: Option<&str>| FormField { name: name.into(), kind, value: value.into(), read_only: false, page: 0, rect: at, on: on.map(Into::into) };
        let r = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), vec2(w, h));
        app.form = vec![
            field("agree", forms::Kind::Check, "Off", r(20.0, 120.0, 12.0, 12.0), Some("Yes")),
            field("size", forms::Kind::Radio, "S", r(20.0, 160.0, 12.0, 12.0), Some("S")),
            field("size", forms::Kind::Radio, "S", r(60.0, 160.0, 12.0, 12.0), Some("L")),
            field("name", forms::Kind::Text { multiline: false, max_len: None, password: false }, "", r(20.0, 72.0, 280.0, 20.0), None),
        ];
        let at = |app: &App, x: f32, y: f32| app.page_to_screen(0, pos2(x, y));
        // A box ticks, and clears back to the file's own value (nothing kept).
        app.click(at(&app, 25.0, 125.0), false, PLAIN);
        assert_eq!(app.fields.get("agree").map(String::as_str), Some("Yes"));
        assert!(app.dirty);
        app.click(at(&app, 25.0, 125.0), false, PLAIN);
        assert!(!app.fields.contains_key("agree"));
        // A button is chosen.
        app.click(at(&app, 65.0, 165.0), false, PLAIN);
        assert_eq!(app.fields.get("size").map(String::as_str), Some("L"));
        // Text opens to be typed into; what's kept is one undo step.
        app.click(at(&app, 100.0, 80.0), false, PLAIN);
        assert_eq!(app.field_edit.as_ref().map(|e| e.at), Some(3));
        app.field_edit = None;
        // The page's thumbnail stays shown, and is asked for again with the field filled in.
        let ctx = egui::Context::default();
        app.path = Some(PathBuf::from("form.pdf"));
        app.thumbs.insert(0, PageTex { tex: ctx.load_texture("t", egui::ColorImage::filled([4, 4], Color32::WHITE), TextureOptions::LINEAR), scale: 0.5, origin: [0, 0], size: [4, 4], flat: 0 });
        app.set_field("name", "Carmen Ruiz".into());
        assert_eq!(app.fields.get("name").map(String::as_str), Some("Carmen Ruiz"));
        assert_eq!(app.thumbs.get(&0).map(|t| t.flat), Some(STALE));
        app.undo();
        assert!(!app.fields.contains_key("name"));
        assert_eq!(app.fields.get("size").map(String::as_str), Some("L"));
        app.redo();
        assert_eq!(app.fields.get("name").map(String::as_str), Some("Carmen Ruiz"));
        // A markup over a field is picked, not the field; and a read-only document isn't filled in.
        let id = rect(&mut app, 10.0, 60.0);
        app.click(at(&app, 110.0, 80.0), false, PLAIN);
        assert_eq!((app.selected.clone(), app.field_edit.is_none()), (vec![id], true));
        // A password field (read-only, as the worker lists it) is never opened or kept.
        app.form.push(FormField { read_only: true, ..field("pin", forms::Kind::Text { multiline: false, max_len: None, password: true }, "", r(20.0, 300.0, 120.0, 20.0), None) });
        app.click(at(&app, 40.0, 310.0), false, PLAIN);
        assert!(app.field_edit.is_none());
        app.set_field("pin", "1234".into());
        assert!(!app.fields.contains_key("pin"));
        app.read_only = true;
        app.click(at(&app, 25.0, 125.0), false, PLAIN);
        assert!(!app.fields.contains_key("agree"));
    }

    #[test]
    fn a_dimension_reads_as_typed_whatever_the_scale() {
        let mut app = app();
        app.set_tool(Tool::Dimension);
        let (a, b) = (app.page_to_screen(0, pos2(100.0, 100.0)), app.page_to_screen(0, pos2(300.0, 100.0)));
        drag(&mut app, a, b, PLAIN);
        let (id, _) = app.dim_edit.clone().expect("typing its value");
        app.dim_edit.as_mut().unwrap().1 = "12'-6\"".into();
        app.commit_dim_edit();
        let d = app.find(id).unwrap();
        assert_eq!(d.label(), "12'-6\"");
        assert_eq!(d.kind_name(), "Dimension");
        // A scale on the page changes nothing.
        app.apply_scale(0, 4.0, "1/4\" = 1'-0\"".into());
        assert_eq!(app.find(id).unwrap().label(), "12'-6\"");
        // Left empty, a new one goes.
        app.set_tool(Tool::Dimension);
        let c = app.page_to_screen(0, pos2(100.0, 300.0));
        drag(&mut app, a, c, PLAIN);
        let (other, _) = app.dim_edit.clone().unwrap();
        app.commit_dim_edit();
        assert!(app.find(other).is_none());
        // Still being typed when its document goes to the background: kept, and done with.
        drag(&mut app, a, c, PLAIN);
        let (typed, _) = app.dim_edit.clone().unwrap();
        app.dim_edit.as_mut().unwrap().1 = "3'-0\"".into();
        let parked = app.park();
        assert!(app.dim_edit.is_none(), "no typing carried into the next document");
        assert_eq!(parked.annots.iter().find(|a| a.id == typed).map(|a| a.label()), Some("3'-0\""));
    }

    #[test]
    fn page_characters_let_go_are_asked_for_again() {
        let mut app = app();
        assert!(app.ask_chars((1, 0)));
        assert!(!app.ask_chars((1, 0)), "once while on its way");
        app.took_chars(1, 0, Arc::new(Vec::new()));
        assert!(!app.ask_chars((1, 0)), "kept");
        for page in 1..70 {
            app.took_chars(1, page, Arc::new(Vec::new()));
        }
        assert!(app.ask_chars((1, 0)), "let go from the cache: asked again");
    }

    #[test]
    fn a_highlight_started_on_text_follows_its_lines() {
        let mut app = app();
        // Two lines of five characters, 10 pt apart.
        let mut chars = Vec::new();
        for (line, y) in [(0, 100.0), (1, 112.0)] {
            for i in 0..5 {
                let x = 100.0 + i as f32 * 6.0;
                chars.push((char::from(b'a' + line * 5 + i as u8), Rect::from_min_size(pos2(x, y), vec2(6.0, 10.0))));
            }
        }
        app.page_chars.insert((app.generation, 0), Arc::new(chars));
        app.set_tool(Tool::Highlight);
        // From the third character of the first line to the second of the next.
        let (a, b) = (app.page_to_screen(0, pos2(115.0, 105.0)), app.page_to_screen(0, pos2(108.0, 117.0)));
        drag(&mut app, a, b, PLAIN);
        let mut hl: Vec<(Rect, Option<u64>)> = app.annots.iter().map(|a| match a.kind { Kind::Highlight { rect } => (rect, a.group), _ => panic!() }).collect();
        hl.sort_by(|x, y| x.0.min.y.total_cmp(&y.0.min.y));
        assert_eq!(hl.len(), 2);
        assert_eq!(hl[0].0, Rect::from_min_max(pos2(112.0, 100.0), pos2(130.0, 110.0)));
        assert_eq!(hl[1].0, Rect::from_min_max(pos2(100.0, 112.0), pos2(112.0, 122.0)));
        assert!(hl[0].1.is_some() && hl[0].1 == hl[1].1, "one group");
        // Off the text it's a box as before.
        let (c, d) = (app.page_to_screen(0, pos2(300.0, 300.0)), app.page_to_screen(0, pos2(350.0, 320.0)));
        drag(&mut app, c, d, PLAIN);
        assert!(app.annots.iter().any(|a| matches!(a.kind, Kind::Highlight { rect } if rect == Rect::from_min_max(pos2(300.0, 300.0), pos2(350.0, 320.0)))));
    }
}
