//! Markup model and geometry.
//!
//! Annotations live in page-local *view points*: the page as displayed (after
//! /Rotate and CropBox), origin top-left, y down, 1 unit = 1 PDF point.
//! Every annotation is reduced to a list of `Prim`s; the screen painter and
//! the PDF exporter both draw from those, so export matches the screen.

use crate::patterns::{HatchFill, LineType};
use egui::{pos2, vec2, Pos2, Rect, Vec2};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

pub type Rgb = [u8; 3];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annot {
    pub id: u64,
    pub page: usize,
    pub color: Rgb,
    pub width: f32,
    pub kind: Kind,
    /// Text-box width the user chose (drag or handle); the box widens back to
    /// this while editing and is shrunk to fit the text on commit.
    #[serde(default)]
    pub wrap_w: Option<f32>,
    /// Markups sharing a group id on one page select and move together.
    #[serde(default)]
    pub group: Option<u64>,
    /// Fill and other looks beyond color and width; files from before 1.6 have none.
    #[serde(default, skip_serializing_if = "Style::is_plain")]
    pub style: Style,
    /// Who made it and when, its subject and comment (`/T`, `/CreationDate`, `/M`,
    /// `/Subj`, `/Contents` in an editable export); files from before 2.4 have none.
    #[serde(default, skip_serializing_if = "Info::is_empty")]
    pub info: Info,
}

/// A markup's properties beyond its look: who made it and when, and what it's
/// about. Kept up to date as markups are saved (`Info::stamp`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Info {
    /// Who made it (empty: before 2.4, or not yet saved).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// When it was made and last changed (seconds since 1970, UTC).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<i64>,
    /// Its subject (empty: its kind's, as Revu names it).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subject: String,
    /// A comment on a shape (a note's text is its own).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// The markup as last stamped (its id and a hash of the rest): another id is
    /// a new markup (a copy, say), another hash a change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen: Option<(u64, u64)>,
    /// The thread under it: replies, oldest first. Not part of the markup's look
    /// (a reply doesn't change it), and not copied with it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<Reply>,
    /// Placed by a counting tool: which count, and its number there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<Count>,
}

/// How a tool counts what it places (`chest::Saved::count`): numbered from
/// `start` (on each page again, if `per_page`), and with a sequence each mark
/// labelled `prefix` + number + `suffix` in its subject and in its notes'
/// `{n}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CountSet {
    pub sequence: bool,
    pub prefix: String,
    pub suffix: String,
    pub start: u32,
    pub per_page: bool,
}

impl Default for CountSet {
    fn default() -> Self {
        CountSet { sequence: false, prefix: String::new(), suffix: String::new(), start: 1, per_page: false }
    }
}

impl CountSet {
    /// What mark `n` is called: its number, with a sequence's prefix and suffix.
    pub fn label(&self, n: u32) -> String {
        if self.sequence {
            format!("{}{n}{}", self.prefix, self.suffix)
        } else {
            n.to_string()
        }
    }
}

/// A mark of a count: placed by the tool `tool` (its id; `name` as it was
/// then) as mark `mark` (the same in each markup it put down, one placing),
/// number `n`, counted as the tool said (`set`). `subject` and `text` are its
/// subject and words as saved (`{n}` where the number goes), to number again
/// by `Renumber` while they're still as numbered.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Count {
    pub tool: String,
    pub name: String,
    pub mark: u64,
    pub n: u32,
    pub set: CountSet,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subject: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Count {
    /// A mark id not given before (time and a running number, hashed).
    pub fn fresh_mark() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let k = NEXT.fetch_add(1, Ordering::Relaxed);
        crate::sidecar::fnv(format!("{now}\u{0}{k}\u{0}{}", std::process::id()).as_bytes()) | 1
    }

    /// Gives the marks among `copies` (copies just made) marks of their own,
    /// one per mark copied, the markups of each placing kept together.
    pub fn refresh_marks<'a>(copies: impl IntoIterator<Item = &'a mut Annot>) {
        let mut fresh: HashMap<(String, u64, usize), u64> = HashMap::new();
        for a in copies {
            let page = a.page;
            if let Some(c) = a.info.count.as_mut() {
                c.mark = *fresh.entry((c.tool.clone(), c.mark, page)).or_insert_with(Count::fresh_mark);
            }
        }
    }

    /// Mark `n`'s subject, with a sequence: the saved one's `{n}` filled in, or
    /// the label after it (alone, if it had none); without, the saved one.
    pub fn subject_for(&self, n: u32) -> String {
        let label = self.set.label(n);
        if !self.set.sequence {
            self.subject.clone()
        } else if self.subject.contains("{n}") {
            self.subject.replace("{n}", &label)
        } else if self.subject.trim().is_empty() {
            label
        } else {
            format!("{} {label}", self.subject.trim_end())
        }
    }

    /// Numbers `a` (a mark) as mark `n` counted as `set`: its subject and its
    /// words' `{n}`, each left alone once changed by hand from what it was
    /// numbered (and its formatting kept on the same words).
    pub fn number(a: &mut Annot, n: u32, set: &CountSet) {
        Self::numbered(a, n, set, false);
    }

    fn numbered(a: &mut Annot, n: u32, set: &CountSet, fresh: bool) {
        let Some(c) = a.info.count.as_mut() else { return };
        let (old_subject, old_label) = (c.subject_for(c.n), c.set.label(c.n));
        c.n = n;
        c.set = set.clone();
        let (subject, label) = (c.subject_for(n), c.set.label(n));
        let saved = c.text.clone();
        if fresh || a.info.subject == old_subject {
            a.info.subject = subject;
        }
        let Some(saved) = saved else { return };
        let token = if a.text() == saved {
            "{n}".to_string()
        } else if !fresh && a.text() == saved.replace("{n}", &old_label) {
            old_label
        } else {
            return;
        };
        Self::swap(a, &saved, &token, &label);
    }

    /// `a`'s words, which are `saved` with `from` for each `{n}`, with `to`
    /// instead: the words around each keep their formatting, and each `to`
    /// takes its `from`'s.
    fn swap(a: &mut Annot, saved: &str, from: &str, to: &str) {
        let fmts = a.style.fmts(a.text().chars().count());
        let whole = a.style.whole();
        let mut out = Vec::new();
        let mut at = 0;
        for (i, piece) in saved.split("{n}").enumerate() {
            if i > 0 {
                let f = fmts.get(at).or(if at > 0 { fmts.get(at - 1) } else { None }).copied().unwrap_or(whole);
                out.extend(std::iter::repeat_n(f, to.chars().count()));
                at += from.chars().count();
            }
            let k = piece.chars().count();
            out.extend((at..at + k).map(|j| fmts.get(j).copied().unwrap_or(whole)));
            at += k;
        }
        if let Some(text) = a.text_mut() {
            *text = saved.replace("{n}", to);
        }
        if !a.style.runs.is_empty() {
            a.style.set_fmts(&out);
        }
    }

    /// Makes `a` (as a tool placed it) mark `mark`, number `n`, of the tool
    /// `id` (`name`).
    pub fn mark(a: &mut Annot, id: &str, name: &str, mark: u64, set: &CountSet, n: u32) {
        let text = a.text().contains("{n}").then(|| a.text().to_string());
        a.info.count = Some(Count { tool: id.into(), name: name.into(), mark, n, set: set.clone(), subject: a.info.subject.clone(), text });
        Self::numbered(a, n, set, true);
    }

    /// `a` as its tool saved it: its subject and words with `{n}` again, where
    /// they're still as numbered.
    pub fn unnumber(a: &mut Annot) {
        let Some(c) = a.info.count.take() else { return };
        if a.info.subject == c.subject_for(c.n) {
            a.info.subject = c.subject.clone();
        }
        if let Some(saved) = &c.text {
            let label = c.set.label(c.n);
            if a.text() == saved.replace("{n}", &label) {
                Self::swap(a, saved, &label, "{n}");
            }
        }
    }
}

/// A reply on a markup: who wrote what, when.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reply {
    /// Its own, unique among the markup's replies (for finding it again in an export).
    pub id: u64,
    pub author: String,
    /// When it was written (seconds since 1970, UTC).
    pub at: i64,
    pub text: String,
}

impl Reply {
    /// A new reply by `author` now, with an id none of `others` has.
    pub fn new(author: &str, at: i64, text: &str, others: &[Reply]) -> Reply {
        let mut id = (at as u64).wrapping_mul(0x9E3779B97F4A7C15) ^ crate::sidecar::fnv(text.as_bytes());
        while id == 0 || others.iter().any(|r| r.id == id) {
            id = id.wrapping_add(1);
        }
        Reply { id, author: author.to_string(), at, text: text.to_string() }
    }
}

impl Info {
    pub fn is_empty(&self) -> bool {
        *self == Info::default()
    }

    /// Keeps `a`'s properties up to date, at `now` by `author`: a markup never
    /// seen (made since, or a copy) is made now by `author`; one that changed,
    /// modified now. `adopt`: taken as it is (as opened: from before 2.4, renumbered
    /// coming back from an export, or changed elsewhere).
    /// Returns whether anything changed.
    pub fn stamp(a: &mut Annot, author: &str, now: i64, adopt: bool) -> bool {
        let look = Self::look(a);
        match a.info.seen {
            Some((id, h)) if id == a.id && h == look => false,
            _ if adopt => {
                a.info.seen = Some((a.id, look));
                true
            }
            Some((id, _)) if id == a.id => {
                a.info.modified = Some(now);
                a.info.seen = Some((a.id, look));
                true
            }
            _ => {
                // (A name typed in before it was first saved stays; a copy's is replaced.)
                if a.info.seen.is_some() || a.info.author.trim().is_empty() {
                    a.info.author = author.to_string();
                }
                a.info.created = Some(now);
                a.info.modified = None;
                a.info.seen = Some((a.id, look));
                true
            }
        }
    }

    /// A hash of what `a` is, its subject and comment included: not its id, page,
    /// group, lock, author or dates (a page moved, markups grouped or locked change
    /// nothing about them), nor a
    /// measurement's value (worked out from its points, in the units shown).
    /// Hashed as it's written out, without a copy.
    fn look(a: &mut Annot) -> u64 {
        struct Fnv(u64);
        impl std::io::Write for Fnv {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                for &x in b {
                    self.0 = (self.0 ^ x as u64).wrapping_mul(0x100000001b3);
                }
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut info = std::mem::take(&mut a.info);
        a.info.subject = std::mem::take(&mut info.subject);
        a.info.comment = std::mem::take(&mut info.comment);
        let kept = (a.id, a.page, a.group.take(), std::mem::replace(&mut a.style.locked, false));
        (a.id, a.page) = (0, 0);
        let value = match &mut a.kind {
            Kind::Measure { value, .. } => Some(std::mem::take(value)),
            _ => None,
        };
        let mut h = Fnv(0xcbf29ce484222325);
        let _ = serde_json::to_writer(&mut h, &*a);
        (a.id, a.page, a.group, a.style.locked) = kept;
        if let (Kind::Measure { value: v, .. }, Some(value)) = (&mut a.kind, value) {
            *v = value;
        }
        info.subject = std::mem::take(&mut a.info.subject);
        info.comment = std::mem::take(&mut a.info.comment);
        a.info = info;
        h.0
    }

    /// Whether `a` is as last stamped (unchanged since saved).
    pub fn current(a: &mut Annot) -> bool {
        let look = Self::look(a);
        a.info.seen == Some((a.id, look))
    }

    /// A copy's properties: its subject and comment; who made it and when are the copy's own.
    pub fn copied(&self) -> Info {
        Info { subject: self.subject.clone(), comment: self.comment.clone(), count: self.count.clone(), ..Info::default() }
    }

    /// Whether it has a comment of its own: not a note (its text is) nor a
    /// measurement (its `/Contents` is its value).
    pub fn takes_comment(a: &Annot) -> bool {
        a.text_size().is_none() && !matches!(a.kind, Kind::Measure { .. })
    }

    /// Its subject: the one given, else its kind's.
    pub fn subject_of(a: &Annot) -> &str {
        if a.info.subject.trim().is_empty() {
            a.revu_subject()
        } else {
            &a.info.subject
        }
    }

    /// When it was last changed (else made).
    pub fn when(&self) -> Option<i64> {
        self.modified.or(self.created)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    /// Color inside a closed shape or text box. `None`: shapes stay open,
    /// callouts keep their white box, text has no box.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Fill>,
    /// Dashes or symbols along the outline; solid when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<Arc<LineType>>,
    /// Hatch inside a closed shape, in the markup's color.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hatch: Option<HatchFill>,
    /// Text in a callout or text box: bold, italic, underlined (the whole note).
    #[serde(skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub underline: bool,
    /// Formatting word by word: runs of characters through the note, in
    /// order. Empty: the whole note as the flags above say. When there are
    /// runs, the flags say what the whole note has (all of it bold, say), which
    /// is also how a version without runs shows it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<Run>,
    /// Where a note's lines sit across its box, and its text up and down it.
    #[serde(skip_serializing_if = "is_default")]
    pub align: HAlign,
    #[serde(skip_serializing_if = "is_default")]
    pub valign: VAlign,
    /// A note box's height as the user set it (the box is never shorter than
    /// its text); `None`: as tall as the text. A box with a height keeps its width.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub box_h: Option<f32>,
    /// How a callout's leaders and an arrow end at their tips.
    #[serde(skip_serializing_if = "is_default")]
    pub end: End,
    /// Flattened: part of the sheet now (drawn under the other markups, not
    /// picked on the sheet, taken by a snapshot, painted over by erasing).
    /// The source PDF is still never changed.
    #[serde(skip_serializing_if = "is_false")]
    pub flat: bool,
    /// An erased area of the sheet (a closed outline, flattened): paper white,
    /// over the sheet and the flattened markups under it.
    #[serde(skip_serializing_if = "is_false")]
    pub erase: bool,
    /// A break line's symbol: the line that owns the erased area grouped with
    /// it (an editable export fixes the two in the page together).
    #[serde(default, skip_serializing_if = "is_false")]
    pub breakline: bool,
    /// Locked: it can be selected (and unlocked, Ctrl+L) but not moved,
    /// resized, restyled, retyped or deleted. An editable export sets the
    /// annotation's Locked flag, as Revu and Acrobat do.
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

/// The end of a callout leader or an arrow, at its tip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    #[default]
    Arrow,
    OpenArrow,
    Dot,
    OpenDot,
    /// A short bar across the line.
    Dash,
    /// A short stroke at 45°, as on dimension lines.
    Slash,
    None,
}

impl End {
    pub const ALL: [End; 7] = [End::Arrow, End::OpenArrow, End::Dot, End::OpenDot, End::Dash, End::Slash, End::None];

    pub fn name(self) -> &'static str {
        match self {
            End::Arrow => "Arrow",
            End::OpenArrow => "Open arrow",
            End::Dot => "Dot",
            End::OpenDot => "Open dot",
            End::Dash => "Dash",
            End::Slash => "Slash",
            End::None => "None",
        }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// A note's lines: against the box's left, centered, or against its right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// A note's text in a box taller than it: at the top, in the middle, or at the bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// How a character of a note is set: bold, italic, underlined.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Fmt {
    #[serde(skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub underline: bool,
}

impl Fmt {
    /// Bold (0), italic (1) or underline (2).
    pub fn get(&self, which: usize) -> bool {
        [self.bold, self.italic, self.underline][which]
    }

    pub fn set(&mut self, which: usize, on: bool) {
        *[&mut self.bold, &mut self.italic, &mut self.underline][which] = on;
    }
}

/// `len` characters of a note set alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Run {
    pub len: usize,
    #[serde(flatten)]
    pub fmt: Fmt,
}

impl Style {
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// The whole note's flags.
    pub fn whole(&self) -> Fmt {
        Fmt { bold: self.bold, italic: self.italic, underline: self.underline }
    }

    /// Each character's formatting, for a note of `n` characters (any beyond
    /// the runs take the whole note's flags).
    pub fn fmts(&self, n: usize) -> Vec<Fmt> {
        let mut v = Vec::with_capacity(n);
        for r in &self.runs {
            let k = r.len.min(n - v.len());
            v.extend(std::iter::repeat_n(r.fmt, k));
        }
        v.resize(n, self.whole());
        v
    }

    /// Sets each character's formatting: one throughout goes in the flags, and
    /// a mix in runs, with the flags then saying what all of it has.
    pub fn set_fmts(&mut self, f: &[Fmt]) {
        self.runs.clear();
        let Some(&first) = f.first() else { return };
        if f.iter().all(|x| *x == first) {
            (self.bold, self.italic, self.underline) = (first.bold, first.italic, first.underline);
            return;
        }
        for x in f {
            match self.runs.last_mut() {
                Some(r) if r.fmt == *x => r.len += 1,
                _ => self.runs.push(Run { len: 1, fmt: *x }),
            }
        }
        self.bold = f.iter().all(|x| x.bold);
        self.italic = f.iter().all(|x| x.italic);
        self.underline = f.iter().all(|x| x.underline);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fill {
    pub color: Rgb,
    /// 0..=255.
    pub alpha: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    /// Text box with a leader arrow pointing at `anchor`; `leaders` are extra
    /// arrowheads whose tails meet the first leader's bend. `pos` is the box's
    /// top-left; height follows the wrapped text.
    Callout { anchor: Pos2, pos: Pos2, box_w: f32, text: String, size: f32, #[serde(default)] leaders: Vec<Pos2> },
    Text { pos: Pos2, box_w: f32, text: String, size: f32 },
    Cloud { rect: Rect },
    Rect { rect: Rect },
    /// An ellipse in `rect` (a circle in a square).
    Ellipse { rect: Rect },
    Highlight { rect: Rect },
    Arrow { a: Pos2, b: Pos2 },
    Line { a: Pos2, b: Pos2 },
    Pen { pts: Vec<Pos2> },
    /// Straight segments through `pts`: a polyline, or a polygon when `closed`.
    Poly { pts: Vec<Pos2>, closed: bool },
    /// Stamp or signature from the image library (`stamps`), drawn into `rect`.
    /// `image` is the stored file's name; `name` is what the markup list shows.
    Image { rect: Rect, image: String, name: String },
    /// Measurement: a length along open `pts`, or the area inside them when
    /// `area`. `value` is the text drawn on the sheet (`name: 12'-6"`), kept up
    /// to date from the page's scale by `measure::relabel`.
    ///
    /// `typed`: a dimension written in rather than measured (drawings not to
    /// scale): drawn as it is, whatever the page's scale.
    Measure {
        pts: Vec<Pos2>,
        area: bool,
        #[serde(default)]
        name: String,
        #[serde(default)]
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        typed: Option<String>,
        size: f32,
    },
}

#[derive(Clone, Debug)]
pub enum Prim {
    Stroke { pts: Vec<Pos2>, closed: bool, width: f32, color: Rgb },
    /// Closed polygon fill with optional outline. `alpha` 0..=255.
    Fill { pts: Vec<Pos2>, color: Rgb, alpha: u8, outline: Option<(Rgb, f32)> },
    /// One line of Helvetica text; `origin` is the left end of the baseline.
    Text { origin: Pos2, text: String, size: f32, color: Rgb, bold: bool, italic: bool },
    /// Library image stretched over `rect` (it keeps its aspect when resized).
    Image { rect: Rect, image: String },
    /// Many separate segments of one width and color (a hatch), placed at
    /// `offset`; a zero-length one is a dot. `tile` is the pattern's repeat:
    /// when that's too small to make out on screen, the screen shows a tint
    /// of `tint` (the outline, with an opacity for the ink) instead.
    Segments { segs: Arc<Vec<[Pos2; 2]>>, offset: Vec2, width: f32, color: Rgb, tile: f32, tint: Option<(Arc<Vec<Pos2>>, u8)> },
}

/// A markup's prims and bounds, worked out once per look and position (`Annot::geom`).
pub struct Geom {
    pub prims: Vec<Prim>,
    pub bounds: Rect,
    /// The patterns it was made with, kept alive so their addresses (part of
    /// the cache key) can't be reused by different ones.
    _pins: (Option<Arc<LineType>>, Option<Arc<crate::patterns::Hatch>>),
}

/// Markups remembered per generation of the geometry cache.
const GEOM_GENERATION: usize = 4096;

pub const WHITE: Rgb = [255, 255, 255];

/// Opacity of an area measurement's tint when it has no fill of its own.
pub const AREA_TINT: u8 = 40;

/// Markup colors, by name. The first is the default for new markups: CopelandBEC medium green.
pub const COLORS: [(Rgb, &str); 6] = [
    ([0x6B, 0x9A, 0x1E], "Green"),
    ([228, 0, 0], "Red"),
    ([0, 88, 220], "Blue"),
    ([20, 20, 20], "Black"),
    ([240, 120, 0], "Orange"),
    ([255, 214, 0], "Yellow"),
];

/// More markup colors, in the color menu beside the six above (which keep keys 1–6).
pub const MORE_COLORS: [(Rgb, &str); 12] = [
    ([0x44, 0x69, 0x04], "Dark green"),
    ([0, 150, 136], "Teal"),
    ([0, 170, 230], "Cyan"),
    ([20, 40, 120], "Navy"),
    ([120, 60, 200], "Purple"),
    ([220, 0, 150], "Magenta"),
    ([255, 120, 170], "Pink"),
    ([140, 0, 20], "Dark red"),
    ([130, 80, 30], "Brown"),
    ([120, 120, 120], "Gray"),
    ([190, 190, 190], "Light gray"),
    ([255, 255, 255], "White"),
];

/// A color's name if it's one of the named ones.
pub fn color_name(c: Rgb) -> Option<&'static str> {
    COLORS.iter().chain(MORE_COLORS.iter()).find(|x| x.0 == c).map(|x| x.1)
}

// ---------------------------------------------------------------------------
// Text layout (Helvetica metrics; Liberation Sans on screen is metric-compatible)

/// Helvetica-Bold AFM advance widths for ASCII 32..=126, in 1/1000 em.
const HELV_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, // ' '..'/'
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // 0-9
    333, 333, 584, 584, 584, 611, 975, // :;<=>?@
    722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, // A-M
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, // N-Z
    333, 278, 333, 584, 556, 333, // [\]^_`
    556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, // a-m
    611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, // n-z
    389, 280, 389, 584, // {|}~
];

/// Helvetica AFM advance widths for ASCII 32..=126, in 1/1000 em.
const HELV: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // ' '..'/'
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // 0-9
    278, 278, 584, 584, 584, 556, 1015, // :;<=>?@
    667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, // A-M
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, // N-Z
    278, 278, 278, 469, 556, 333, // [\]^_`
    556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, // a-m
    556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, // n-z
    334, 260, 334, 584, // {|}~
];

pub fn char_width(c: char, size: f32) -> f32 {
    char_width_b(c, size, false)
}

/// Advance of `c` in Helvetica, or Helvetica-Bold when `bold` (italic doesn't change widths).
pub fn char_width_b(c: char, size: f32, bold: bool) -> f32 {
    let w = match c as u32 {
        32..=126 if bold => HELV_BOLD[(c as u32 - 32) as usize] as f32,
        32..=126 => HELV[(c as u32 - 32) as usize] as f32,
        _ if bold => crate::fonts::advance_bold(c).unwrap_or(611.0),
        _ => crate::fonts::advance(c).unwrap_or(556.0),
    };
    w * size / 1000.0
}

pub fn text_width(s: &str, size: f32) -> f32 {
    text_width_b(s, size, false)
}

pub fn text_width_b(s: &str, size: f32, bold: bool) -> f32 {
    s.chars().map(|c| char_width_b(c, size, bold)).sum()
}

/// Greedy word wrap. Explicit newlines are kept; over-long words are broken.
pub fn wrap(text: &str, size: f32, max_w: f32) -> Vec<String> {
    wrap_b(text, size, max_w, false)
}

pub fn wrap_b(text: &str, size: f32, max_w: f32, bold: bool) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let w: Vec<f32> = chars.iter().map(|&c| char_width_b(c, size, bold)).collect();
    wrap_ranges(&chars, &w, max_w).into_iter().map(|r| chars[r].iter().collect()).collect()
}

/// Greedy word wrap into lines given as ranges of `chars`; `w` is each
/// character's width. Lines break at spaces (the space belongs to neither
/// line) and at newlines (kept as breaks); a word too wide alone is broken.
pub fn wrap_ranges(chars: &[char], w: &[f32], max_w: f32) -> Vec<std::ops::Range<usize>> {
    // Summed in order, character by character, as the lines' text would be:
    // a line's width is kept as it grows (the same sums, in the same order),
    // so long text wraps in time proportional to its length.
    let more = |from: f32, r: std::ops::Range<usize>| -> f32 { w[r].iter().fold(from, |s, x| s + x) };
    let mut out = Vec::new();
    let mut start = 0;
    for para in chars.split(|&c| c == '\n') {
        let end = start + para.len();
        let mut line = start..start;
        let mut lw = 0.0f32;
        let mut ws = start;
        for word in para.split(|&c| c == ' ') {
            let word_r = ws..ws + word.len();
            ws = word_r.end + 1;
            let (candidate, cw) = if line.is_empty() { (word_r.clone(), more(0.0, word_r.clone())) } else { (line.start..word_r.end, more(lw, line.end..word_r.end)) };
            if cw <= max_w || line.is_empty() && more(0.0, word_r.clone()) <= max_w {
                line = candidate;
                lw = cw;
                continue;
            }
            if !line.is_empty() {
                out.push(std::mem::replace(&mut line, word_r.start..word_r.start));
                lw = 0.0;
            }
            // Break a word that alone is too wide.
            for i in word_r {
                if !line.is_empty() && lw + w[i] > max_w {
                    out.push(std::mem::replace(&mut line, i..i));
                    lw = 0.0;
                }
                line = if line.is_empty() { i..i + 1 } else { line.start..i + 1 };
                lw += w[i];
            }
        }
        out.push(line);
        start = end + 1;
    }
    out
}

/// Work an outline may take to cut into triangles for the screen
/// (`triangulate_within`), a few hundred milliseconds at most, once (the
/// triangles are remembered): enough for a filled cloud over a big sheet.
pub const SCREEN_TRIANGLES: f64 = 100_000_000.0;

fn tri_cross(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    (b - a).x * (c - b).y - (b - a).y * (c - b).x
}

/// Ear-clipping triangulation of a simple polygon (vertex indices). `None`
/// for one that crosses itself, or that would take more than `budget` work
/// (corners looked at and points tested against an ear, at most about
/// points cubed); and the work done.
pub fn triangulate_within(pts: &[Pos2], budget: f64) -> (Option<Vec<[usize; 3]>>, f64) {
    let n = pts.len();
    let area: f32 = (0..n).map(|i| pts[i].x * pts[(i + 1) % n].y - pts[(i + 1) % n].x * pts[i].y).sum();
    let ccw = area > 0.0;
    let in_tri = |p: Pos2, a: Pos2, b: Pos2, c: Pos2| {
        let (d1, d2, d3) = (tri_cross(a, b, p), tri_cross(b, c, p), tri_cross(c, a, p));
        !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
    };
    let mut idx: Vec<usize> = (0..n).collect();
    let mut tris = Vec::new();
    let mut work = 0.0f64;
    while idx.len() > 3 {
        let m = idx.len();
        let mut over = false;
        let ear = (0..m).find_map(|i| {
            work += 1.0;
            if work > budget {
                over = true;
                return Some((i, None));
            }
            let (a, b, c) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let t = tri_cross(pts[a], pts[b], pts[c]);
            if t.abs() < 1e-6 {
                return Some((i, None)); // a straight-through point: drop it
            }
            let ok = (t > 0.0) == ccw
                && !idx.iter().any(|&j| {
                    work += 1.0;
                    j != a && j != b && j != c && in_tri(pts[j], pts[a], pts[b], pts[c])
                });
            ok.then_some((i, Some([a, b, c])))
        });
        let ear = match ear {
            Some(e) if !over => e,
            _ => return (None, work),
        };
        tris.extend(ear.1);
        idx.remove(ear.0);
    }
    if idx.len() == 3 {
        tris.push([idx[0], idx[1], idx[2]]);
    }
    (Some(tris), work)
}

/// The margin between a note's box and its text (kept tight, as on a drawing).
pub fn pad(size: f32) -> f32 {
    0.25 * size
}
pub fn line_h(size: f32) -> f32 {
    1.2 * size
}
/// Distance from a line's top to its baseline.
pub fn ascent(size: f32) -> f32 {
    0.88 * size
}

pub fn text_lines(text: &str, size: f32, box_w: f32) -> Vec<String> {
    text_lines_b(text, size, box_w, false)
}

pub fn text_lines_b(text: &str, size: f32, box_w: f32, bold: bool) -> Vec<String> {
    wrap_b(text, size, (box_w - 2.0 * pad(size)).max(size), bold)
}

pub fn box_rect(pos: Pos2, box_w: f32, text: &str, size: f32) -> Rect {
    box_rect_b(pos, box_w, text, size, false)
}

pub fn box_rect_b(pos: Pos2, box_w: f32, text: &str, size: f32, bold: bool) -> Rect {
    let n = text_lines_b(text, size, box_w, bold).len().max(1) as f32;
    box_of(pos, box_w, n, size)
}

fn box_of(pos: Pos2, box_w: f32, lines: f32, size: f32) -> Rect {
    Rect::from_min_size(pos, vec2(box_w, 2.0 * pad(size) + lines * line_h(size)))
}

/// A note's characters, their formatting and widths, and its lines in a box `box_w` wide.
pub struct NoteLayout {
    pub chars: Vec<char>,
    pub fmts: Vec<Fmt>,
    pub widths: Vec<f32>,
    pub lines: Vec<std::ops::Range<usize>>,
}

impl NoteLayout {
    pub fn new(text: &str, size: f32, box_w: f32, style: &Style) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let fmts = style.fmts(chars.len());
        let widths: Vec<f32> = chars.iter().zip(&fmts).map(|(&c, f)| char_width_b(c, size, f.bold)).collect();
        let lines = wrap_ranges(&chars, &widths, (box_w - 2.0 * pad(size)).max(size));
        Self { chars, fmts, widths, lines }
    }

    /// Width of line `i` without the spaces at its end.
    pub fn line_width(&self, i: usize) -> f32 {
        let r = self.lines[i].clone();
        let end = r.start + self.chars[r.clone()].iter().rposition(|c| !c.is_whitespace()).map_or(0, |k| k + 1);
        self.widths[r.start..end].iter().sum()
    }
}

/// The text sizes a note or label may have, in points.
pub const TEXT_SIZE_MIN: f32 = 4.0;
pub const TEXT_SIZE_MAX: f32 = 72.0;

pub fn default_box_w(size: f32) -> f32 {
    16.0 * size
}

// ---------------------------------------------------------------------------

impl Annot {
    /// Rect of the text box for Callout/Text kinds.
    pub fn text_box(&self) -> Option<Rect> {
        match &self.kind {
            Kind::Callout { pos, box_w, text, size, .. } | Kind::Text { pos, box_w, text, size } => {
                let r = box_of(*pos, *box_w, NoteLayout::new(text, *size, *box_w, &self.style).lines.len().max(1) as f32, *size);
                Some(match self.style.box_h {
                    Some(h) if h > r.height() => Rect::from_min_size(r.min, vec2(r.width(), h)),
                    _ => r,
                })
            }
            _ => None,
        }
    }

    /// Change a text box's width, keeping the edge nearest a callout's target fixed.
    pub fn set_box_w(&mut self, new_w: f32) {
        match &mut self.kind {
            Kind::Callout { anchor, pos, box_w, .. } => {
                if anchor.x > pos.x + *box_w {
                    pos.x += *box_w - new_w;
                }
                *box_w = new_w;
            }
            Kind::Text { box_w, .. } => *box_w = new_w,
            _ => {}
        }
    }

    /// Fit box to text (Alt+Z): a note's box drawn tight around its text, as
    /// tall as its lines and as wide as the widest, its text staying as it wraps.
    /// False if it isn't a note.
    pub fn fit_box_to_text(&mut self) -> bool {
        if self.text_box().is_none() {
            return false;
        }
        self.style.box_h = None;
        self.fit_box_w();
        self.wrap_w = self.text_box().map(|r| r.width());
        true
    }

    /// Shrink a text box to its widest wrapped line.
    pub fn fit_box_w(&mut self) {
        // A box sized by hand keeps its size.
        if self.style.box_h.is_some() {
            return;
        }
        let (Some(r), Some(size)) = (self.text_box(), self.text_size()) else { return };
        let text = match &self.kind {
            Kind::Callout { text, .. } | Kind::Text { text, .. } => text.clone(),
            _ => return,
        };
        let layout = NoteLayout::new(&text, size, r.width(), &self.style);
        let widest = (0..layout.lines.len()).map(|i| layout.line_width(i)).fold(0.0, f32::max);
        // A little slack so float rounding never re-wraps the last word.
        let fit = (widest + 2.0 * pad(size) + 0.5).max(4.0 * size);
        if fit < r.width() {
            self.set_box_w(fit);
        }
    }

    /// Sizes a note's text to the biggest that fits its box. A box with a
    /// height set: the text wraps in its width and fits its height. Otherwise
    /// it fills the width it was given (else the box as it is), each line as
    /// typed on one line. False if it isn't a note with text.
    pub fn fit_text_to_box(&mut self) -> bool {
        let (Some(r), Some(size)) = (self.text_box(), self.text_size()) else { return false };
        let text = match &self.kind {
            Kind::Callout { text, .. } | Kind::Text { text, .. } if !text.trim().is_empty() => text.clone(),
            _ => return false,
        };
        let fit = if let Some(h) = self.style.box_h {
            let w = r.width();
            // Fits: as many lines as wrap at size s, none wider than the box (a long word can't wrap).
            let fits = |s: f32| {
                let l = NoteLayout::new(&text, s, w, &self.style);
                let widest = (0..l.lines.len()).map(|i| l.line_width(i)).fold(0.0, f32::max);
                2.0 * pad(s) + l.lines.len().max(1) as f32 * line_h(s) <= h + 0.01 && widest + 2.0 * pad(s) <= w + 0.01
            };
            // Half points, from the largest down: wrapping makes it no simple formula.
            let mut s = TEXT_SIZE_MAX;
            while s > TEXT_SIZE_MIN && !fits(s) {
                s -= 0.5;
            }
            s
        } else {
            let target = self.wrap_w.unwrap_or(r.width());
            // Widths go with the size: measure at this one, unwrapped, and scale.
            let layout = NoteLayout::new(&text, size, 1e7, &self.style);
            let widest = (0..layout.lines.len()).map(|i| layout.line_width(i)).fold(0.0, f32::max);
            if widest <= 0.0 {
                return false;
            }
            let per_pt = widest / size + 2.0 * pad(1.0);
            self.set_box_w(target);
            self.wrap_w = Some(target);
            ((((target - 0.5) / per_pt) * 2.0).floor() / 2.0).clamp(TEXT_SIZE_MIN, TEXT_SIZE_MAX)
        };
        if let Kind::Callout { size, .. } | Kind::Text { size, .. } = &mut self.kind {
            *size = fit;
        }
        self.fit_box_w();
        true
    }

    /// How far down its box a note's first line starts, past the padding (its
    /// text set top, middle or bottom in a box taller than the text).
    pub fn text_drop(&self) -> f32 {
        let (Some(r), Some(size)) = (self.text_box(), self.text_size()) else { return 0.0 };
        let (Kind::Callout { text, box_w, .. } | Kind::Text { text, box_w, .. }) = &self.kind else { return 0.0 };
        let lines = NoteLayout::new(text, size, *box_w, &self.style).lines.len().max(1) as f32;
        let room = (r.height() - 2.0 * pad(size) - lines * line_h(size)).max(0.0);
        match self.style.valign {
            VAlign::Top => 0.0,
            VAlign::Middle => room / 2.0,
            VAlign::Bottom => room,
        }
    }

    /// Give a box room to grow while typing (it is shrunk to fit again on commit).
    pub fn widen_for_edit(&mut self) {
        if let (Some(r), Some(size)) = (self.text_box(), self.text_size()) {
            let w = self.wrap_w.unwrap_or_else(|| default_box_w(size));
            if r.width() < w {
                self.set_box_w(w);
            }
        }
    }

    /// What lists and exported comments call it: the note, the image name, or the kind.
    pub fn label(&self) -> &str {
        match &self.kind {
            Kind::Image { name, .. } if !name.trim().is_empty() => name,
            Kind::Measure { value, .. } => value,
            _ if !self.text().trim().is_empty() => self.text(),
            _ => self.kind_name(),
        }
    }

    /// Note text ("" for shapes).
    pub fn text(&self) -> &str {
        match &self.kind {
            Kind::Callout { text, .. } | Kind::Text { text, .. } => text,
            _ => "",
        }
    }

    /// Its kind's subject, as an editable export writes it (`/Subj`) and Revu names it.
    pub fn revu_subject(&self) -> &'static str {
        match &self.kind {
            Kind::Callout { .. } => "Callout",
            Kind::Text { .. } => "Text Box",
            Kind::Measure { typed: Some(_), .. } => "Dimension",
            Kind::Measure { area: true, .. } => "Area Measurement",
            Kind::Measure { area: false, .. } => "Length Measurement",
            _ => self.kind_name(),
        }
    }

    pub fn kind_name(&self) -> &'static str {
        if self.style.erase {
            return "Erased area";
        }
        match self.kind {
            Kind::Callout { .. } => "Callout",
            Kind::Text { .. } => "Text",
            Kind::Cloud { .. } => "Cloud",
            Kind::Rect { .. } => "Rectangle",
            Kind::Ellipse { .. } => "Ellipse",
            Kind::Highlight { .. } => "Highlight",
            Kind::Arrow { .. } => "Arrow",
            Kind::Line { .. } => "Line",
            Kind::Pen { .. } => "Pen",
            Kind::Poly { closed: false, .. } => "Polyline",
            Kind::Poly { closed: true, .. } => "Polygon",
            Kind::Image { .. } => "Stamp",
            Kind::Measure { typed: Some(_), .. } => "Dimension",
            Kind::Measure { area: false, .. } => "Length",
            Kind::Measure { area: true, .. } => "Area",
        }
    }

    pub fn text_mut(&mut self) -> Option<&mut String> {
        match &mut self.kind {
            Kind::Callout { text, .. } | Kind::Text { text, .. } => Some(text),
            _ => None,
        }
    }

    pub fn text_size(&self) -> Option<f32> {
        match &self.kind {
            Kind::Callout { size, .. } | Kind::Text { size, .. } => Some(*size),
            _ => None,
        }
    }

    /// Everything the markup draws, with the box round it, remembered by content
    /// (see `Geom`): painting, hit-testing and lists ask every frame.
    pub fn geom(&self) -> Rc<Geom> {
        type GeomMap = HashMap<u64, Rc<Geom>, foldhash::fast::FixedState>;
        thread_local! {
            // (foldhash, not SipHash: the keys are hashes already, and it's asked several times a frame per markup.)
            static CACHE: RefCell<[GeomMap; 2]> = RefCell::new([GeomMap::default(), GeomMap::default()]);
        }
        let key = self.fingerprint();
        if let Some(g) = CACHE.with(|c| {
            let mut c = c.borrow_mut();
            let hit = c[0].get(&key).cloned().or_else(|| c[1].remove(&key));
            if let Some(g) = &hit {
                c[0].entry(key).or_insert_with(|| g.clone());
            }
            hit
        }) {
            return g;
        }
        let g = Rc::new(Geom {
            prims: self.prims(),
            bounds: self.bounds_uncached(),
            _pins: (self.style.line.clone(), self.style.hatch.as_ref().map(|h| h.pattern.clone())),
        });
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            // Two generations: the one filling up, and the last, whose entries
            // move back over when used. Whatever went unused for a whole
            // generation is let go.
            if c[0].len() >= GEOM_GENERATION {
                c[1] = std::mem::take(&mut c[0]);
            }
            c[0].insert(key, g.clone());
        });
        g
    }

    /// A hash of everything `prims` and `bounds` depend on. Patterns count by
    /// identity: a `Geom` holds on to the ones it was made with, so a pattern
    /// it saw can't be freed and another put in its place.
    pub(crate) fn fingerprint(&self) -> u64 {
        use std::hash::{BuildHasher, Hash, Hasher};
        type H = foldhash::quality::FoldHasher<'static>;
        // A fast, well-mixed 64-bit hash, seeded the same every run (it's asked
        // for several times a frame per markup, so SipHash showed in profiles).
        static SEED: foldhash::quality::FixedState = foldhash::quality::FixedState::with_seed(0x9e37_79b9_7f4a_7c15);
        let mut h: H = SEED.build_hasher();
        let f = |h: &mut H, v: f32| h.write_u32(v.to_bits());
        let p = |h: &mut H, q: Pos2| {
            f(h, q.x);
            f(h, q.y);
        };
        let r = |h: &mut H, r: Rect| {
            p(h, r.min);
            p(h, r.max);
        };
        // A line of points as one run of bytes (their bits, as `p` takes
        // them): a pen stroke has hundreds, and foldhash takes a run in big
        // steps where it takes each number in one.
        let pts = |h: &mut H, v: &[Pos2]| {
            const _: () = assert!(std::mem::size_of::<Pos2>() == 8 && std::mem::align_of::<Pos2>() == 4);
            h.write_usize(v.len());
            // SAFETY: `Pos2` is `#[repr(C)]` of two `f32`s (8 bytes, no
            // padding, checked above), so its slice is plain initialized bytes.
            h.write(unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), std::mem::size_of_val(v)) });
        };
        self.color.hash(&mut h);
        f(&mut h, self.width);
        std::mem::discriminant(&self.kind).hash(&mut h);
        match &self.kind {
            Kind::Callout { anchor, pos, box_w, text, size, leaders } => {
                p(&mut h, *anchor);
                p(&mut h, *pos);
                f(&mut h, *box_w);
                text.hash(&mut h);
                f(&mut h, *size);
                pts(&mut h, leaders);
            }
            Kind::Text { pos, box_w, text, size } => {
                p(&mut h, *pos);
                f(&mut h, *box_w);
                text.hash(&mut h);
                f(&mut h, *size);
            }
            Kind::Cloud { rect } | Kind::Rect { rect } | Kind::Ellipse { rect } | Kind::Highlight { rect } => r(&mut h, *rect),
            Kind::Arrow { a, b } | Kind::Line { a, b } => {
                p(&mut h, *a);
                p(&mut h, *b);
            }
            Kind::Pen { pts: v } => pts(&mut h, v),
            Kind::Poly { pts: v, closed } => {
                pts(&mut h, v);
                closed.hash(&mut h);
            }
            Kind::Image { rect, image, name } => {
                r(&mut h, *rect);
                image.hash(&mut h);
                name.hash(&mut h);
            }
            Kind::Measure { pts: v, area, name, value, typed, size } => {
                pts(&mut h, v);
                area.hash(&mut h);
                name.hash(&mut h);
                value.hash(&mut h);
                typed.hash(&mut h);
                f(&mut h, *size);
            }
        }
        let s = &self.style;
        s.fill.map(|x| (x.color, x.alpha)).hash(&mut h);
        s.line.as_ref().map(Arc::as_ptr).hash(&mut h);
        s.hatch.as_ref().map(|x| Arc::as_ptr(&x.pattern)).hash(&mut h);
        s.hatch.as_ref().map(|x| x.scale.to_bits()).hash(&mut h);
        (s.bold, s.italic, s.underline).hash(&mut h);
        s.runs.hash(&mut h);
        (s.align, s.valign).hash(&mut h);
        s.box_h.map(f32::to_bits).hash(&mut h);
        (s.end, s.erase).hash(&mut h);
        h.finish()
    }

    pub fn bounds(&self) -> Rect {
        self.geom().bounds
    }

    fn bounds_uncached(&self) -> Rect {
        self.bounds_reaching(arrow_len)
    }

    /// Its bounds as 2.3.0-rc.1 had them, before arrowheads took Revu's
    /// proportions: what that version's editable exports placed each
    /// annotation's rectangle by (`native::bounds`).
    pub fn bounds_as_rc1(&self) -> Rect {
        self.bounds_reaching(head_room)
    }

    /// Its bounds with its line's ends reaching `reach` (of the width) from their tips.
    fn bounds_reaching(&self, reach: fn(f32) -> f32) -> Rect {
        let b = self.shape_bounds(reach);
        match self.style.line.as_deref().filter(|_| self.takes_line_type()) {
            Some(lt) => b.expand(lt.reach(self.width)),
            None => b,
        }
    }

    fn shape_bounds(&self, arrow_len: fn(f32) -> f32) -> Rect {
        let w = self.width.max(1.0);
        match &self.kind {
            // The leaders lie between box, anchor and extra tips; each arrowhead spreads up to arrow_len around its tip.
            Kind::Callout { anchor, leaders, .. } => {
                let mut b = self.text_box().unwrap().union(Rect::from_center_size(*anchor, Vec2::splat(2.0 * arrow_len(w))));
                for tip in leaders {
                    b = b.union(Rect::from_center_size(*tip, Vec2::splat(2.0 * arrow_len(w))));
                }
                b
            }
            Kind::Text { .. } => self.text_box().unwrap(),
            Kind::Cloud { rect } => rect.expand(cloud_radius(*rect) + w),
            Kind::Rect { rect } | Kind::Ellipse { rect } | Kind::Highlight { rect } => rect.expand(w),
            Kind::Image { rect, .. } => *rect,
            Kind::Arrow { a, b } | Kind::Line { a, b } => Rect::from_two_pos(*a, *b).expand(arrow_len(w) + w),
            Kind::Pen { pts } | Kind::Poly { pts, .. } => {
                let mut r = Rect::NOTHING;
                for p in pts {
                    r.extend_with(*p);
                }
                r.expand(w)
            }
            Kind::Measure { pts, .. } => {
                let r = pts.iter().fold(Rect::NOTHING, |r, p| r.union(Rect::from_min_max(*p, *p))).expand(tick_len(w) + w);
                self.value_box().map_or(r, |(b, _)| r.union(b))
            }
        }
    }

    /// A measurement's value label: its box and the text's baseline origin.
    pub fn value_box(&self) -> Option<(Rect, Pos2)> {
        let Kind::Measure { pts, area, value, size, .. } = &self.kind else { return None };
        if value.is_empty() || pts.len() < 2 {
            return None;
        }
        let at = if *area {
            centroid(pts)
        } else {
            // Middle of the longest segment.
            let w = pts.windows(2).max_by(|a, b| (a[1] - a[0]).length().total_cmp(&(b[1] - b[0]).length()))?;
            w[0] + (w[1] - w[0]) * 0.5
        };
        let p = 0.3 * size;
        let half = vec2(text_width(value, *size) / 2.0 + p, line_h(*size) / 2.0 + p);
        let r = Rect::from_center_size(at, half * 2.0);
        Some((r, pos2(r.min.x + p, r.min.y + p + ascent(*size))))
    }

    pub fn translate(&mut self, d: Vec2) {
        match &mut self.kind {
            Kind::Callout { pos, .. } | Kind::Text { pos, .. } => *pos += d,
            Kind::Cloud { rect } | Kind::Rect { rect } | Kind::Ellipse { rect } | Kind::Highlight { rect } | Kind::Image { rect, .. } => *rect = rect.translate(d),
            Kind::Arrow { a, b } | Kind::Line { a, b } => {
                *a += d;
                *b += d;
            }
            Kind::Pen { pts } | Kind::Poly { pts, .. } | Kind::Measure { pts, .. } => pts.iter_mut().for_each(|p| *p += d),
        }
    }

    /// Follows its page turned clockwise by `degrees` (a multiple of 90; the
    /// page `size` before turning): its points go where they are on the
    /// turned page. Notes and images stay upright, centered where they were.
    pub fn turn(&mut self, degrees: i32, size: Vec2) {
        self.map_points(|p| turn_point(p, degrees, size));
    }

    /// The box round the markup's own points (no line width or arrowheads):
    /// what turning and mirroring go round, so a turn and its undo agree.
    pub fn extent(&self) -> Rect {
        let pts = |v: &[Pos2]| v.iter().fold(Rect::NOTHING, |r, p| r.union(Rect::from_min_max(*p, *p)));
        match &self.kind {
            Kind::Callout { anchor, leaders, .. } => {
                let mut r = self.text_box().unwrap_or(Rect::NOTHING).union(Rect::from_min_max(*anchor, *anchor));
                for t in leaders {
                    r = r.union(Rect::from_min_max(*t, *t));
                }
                r
            }
            Kind::Text { .. } => self.text_box().unwrap_or(Rect::NOTHING),
            Kind::Cloud { rect } | Kind::Rect { rect } | Kind::Ellipse { rect } | Kind::Highlight { rect } | Kind::Image { rect, .. } => *rect,
            Kind::Arrow { a, b } | Kind::Line { a, b } => pts(&[*a, *b]),
            Kind::Pen { pts: v } | Kind::Poly { pts: v, .. } | Kind::Measure { pts: v, .. } => pts(v),
        }
    }

    /// The box turning and mirroring go round: `extent`, but with notes and
    /// images (which stay upright) as their centers, the points that do turn.
    /// A quarter turn about its center turns it into itself, so a turn one way
    /// and then the other goes round the same center and puts everything back.
    pub fn turn_extent(&self) -> Rect {
        let at = |p: Pos2| Rect::from_min_max(p, p);
        let note = self.text_box().map(|r| at(r.center()));
        match &self.kind {
            Kind::Callout { anchor, leaders, .. } => leaders.iter().fold(note.unwrap_or(Rect::NOTHING).union(at(*anchor)), |r, t| r.union(at(*t))),
            Kind::Text { .. } => note.unwrap_or(Rect::NOTHING),
            Kind::Image { rect, .. } => at(rect.center()),
            _ => self.extent(),
        }
    }

    /// Turns the markup a quarter about `c`, clockwise on the sheet (or
    /// counterclockwise). Notes and images stay upright, centered where they go.
    pub fn rotate_about(&mut self, c: Pos2, clockwise: bool) {
        self.map_points(|p| {
            let d = p - c;
            if clockwise { c + vec2(-d.y, d.x) } else { c + vec2(d.y, -d.x) }
        });
    }

    /// Mirrors the markup across the vertical line through `c` (`horizontal`:
    /// left and right swap) or the horizontal one. Text and images stay readable.
    pub fn mirror_about(&mut self, c: Pos2, horizontal: bool) {
        self.map_points(|p| if horizontal { pos2(2.0 * c.x - p.x, p.y) } else { pos2(p.x, 2.0 * c.y - p.y) });
    }

    /// Moves each point through `f`, a quarter turn or a mirror (rectangles stay
    /// rectangles); notes and images move so their centers follow.
    fn map_points(&mut self, f: impl Fn(Pos2) -> Pos2) {
        let fr = |r: Rect| Rect::from_two_pos(f(r.min), f(r.max));
        let note = self.text_box();
        match &mut self.kind {
            Kind::Callout { anchor, pos, leaders, .. } => {
                *anchor = f(*anchor);
                leaders.iter_mut().for_each(|t| *t = f(*t));
                if let Some(r) = note {
                    *pos += f(r.center()) - r.center();
                }
            }
            Kind::Text { pos, .. } => {
                if let Some(r) = note {
                    *pos += f(r.center()) - r.center();
                }
            }
            Kind::Image { rect, .. } => *rect = rect.translate(f(rect.center()) - rect.center()),
            Kind::Cloud { rect } | Kind::Rect { rect } | Kind::Ellipse { rect } | Kind::Highlight { rect } => *rect = fr(*rect),
            Kind::Arrow { a, b } | Kind::Line { a, b } => {
                *a = f(*a);
                *b = f(*b);
            }
            Kind::Pen { pts } | Kind::Poly { pts, .. } | Kind::Measure { pts, .. } => pts.iter_mut().for_each(|p| *p = f(*p)),
        }
    }

    /// Moves the whole markup, a callout's arrow tips too (`translate` moves
    /// only its box, so dragging a note leaves its arrows on what they point at).
    pub fn translate_whole(&mut self, d: Vec2) {
        if let Kind::Callout { anchor, leaders, .. } = &mut self.kind {
            *anchor += d;
            leaders.iter_mut().for_each(|t| *t += d);
        }
        self.translate(d);
    }

    /// Distance (view points) from `p` to the annotation; 0 when inside a filled area.
    pub fn distance(&self, p: Pos2) -> f32 {
        if let Some(r) = self.text_box() {
            if r.contains(p) {
                return 0.0;
            }
        }
        if let Kind::Highlight { rect } | Kind::Image { rect, .. } = &self.kind {
            if rect.contains(p) {
                return 0.0;
            }
        }
        if self.value_box().is_some_and(|(r, _)| r.contains(p)) {
            return 0.0;
        }
        if let Some(o) = self.filled_outline() {
            if inside(&o, p) {
                return 0.0;
            }
        }
        let mut best = f32::INFINITY;
        for prim in self.geom().prims.iter() {
            let (pts, closed) = match prim {
                Prim::Stroke { pts, closed, .. } => (pts, *closed),
                Prim::Fill { pts, .. } => (pts, true),
                Prim::Image { rect, .. } => {
                    best = best.min(polyline_dist(&rect_pts(*rect), true, p));
                    continue;
                }
                Prim::Text { .. } | Prim::Segments { .. } => continue,
            };
            best = best.min(polyline_dist(pts, closed, p));
        }
        (best - self.width / 2.0).max(0.0)
    }

    /// Whether a marquee `r` crosses the markup: its drawn lines, text box or
    /// highlight. Like clicking, the empty inside of a rectangle doesn't count.
    pub fn touches(&self, r: Rect) -> bool {
        if !self.bounds().intersects(r) {
            return false;
        }
        if self.text_box().is_some_and(|b| b.intersects(r)) {
            return true;
        }
        if let Kind::Highlight { rect } | Kind::Image { rect, .. } = &self.kind {
            if rect.intersects(r) {
                return true;
            }
        }
        if self.value_box().is_some_and(|(b, _)| b.intersects(r)) {
            return true;
        }
        if let Some(o) = self.filled_outline() {
            if inside(&o, r.center()) || o.iter().any(|p| r.contains(*p)) {
                return true;
            }
        }
        let r = r.expand(self.width / 2.0);
        self.geom().prims.iter().any(|prim| match prim {
            Prim::Stroke { pts, closed, .. } => polyline_hits(pts, *closed, r),
            Prim::Fill { pts, .. } => polyline_hits(pts, true, r),
            Prim::Text { .. } | Prim::Image { .. } | Prim::Segments { .. } => false,
        })
    }

    /// The markup's drawn lines and fills, its text, value and picture boxes,
    /// as outlines (closed or not): what box and lasso selection test.
    fn outlines(&self) -> Vec<(Vec<Pos2>, bool)> {
        let corners = |r: Rect| (vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()], true);
        let mut out: Vec<(Vec<Pos2>, bool)> = Vec::new();
        out.extend(self.text_box().map(corners));
        out.extend(self.value_box().map(|(b, _)| corners(b)));
        for prim in &self.geom().prims {
            match prim {
                Prim::Stroke { pts, closed, .. } => out.push((pts.clone(), *closed)),
                Prim::Fill { pts, .. } => out.push((pts.clone(), true)),
                Prim::Image { rect, .. } => out.push(corners(*rect)),
                Prim::Text { .. } | Prim::Segments { .. } => {}
            }
        }
        if let Kind::Highlight { rect } = &self.kind {
            out.push(corners(*rect));
        }
        if out.iter().all(|(p, _)| p.is_empty()) {
            out.push(corners(self.bounds()));
        }
        out
    }

    /// Whether every point of the markup's outlines is in `r` (a box dragged
    /// to the right).
    pub fn enclosed(&self, r: Rect) -> bool {
        r.contains_rect(self.bounds()) || self.bounds().intersects(r) && self.outlines().iter().all(|(p, _)| p.iter().all(|q| r.contains(*q)))
    }

    /// Whether the markup lies wholly inside the closed loop `lasso`: each of
    /// its points inside, and none of its outlines' edges crossing the loop
    /// (a loop can be concave, so points alone could straddle a notch).
    pub fn lassoed(&self, lasso: &[Pos2]) -> bool {
        if lasso.len() < 3 {
            return false;
        }
        let bounds = self.bounds();
        if !Rect::from_points(lasso).intersects(bounds) {
            return false;
        }
        // Only the loop's edges near the markup can cut it; with none, it's
        // wholly in or wholly out, and its middle says which.
        let n = lasso.len();
        let near: Vec<(Pos2, Pos2)> = (0..n).map(|i| (lasso[i], lasso[(i + 1) % n])).filter(|&(c, d)| Rect::from_two_pos(c, d).intersects(bounds)).collect();
        if near.is_empty() {
            return inside(lasso, bounds.center());
        }
        self.outlines().iter().all(|(pts, closed)| {
            let m = pts.len();
            let k = if *closed && m > 2 { m } else { m.saturating_sub(1) };
            pts.iter().all(|q| inside(lasso, *q))
                && (0..k).all(|i| {
                    let (a, b) = (pts[i], pts[(i + 1) % m]);
                    let e = Rect::from_two_pos(a, b);
                    near.iter().all(|&(c, d)| !e.intersects(Rect::from_two_pos(c, d)) || !segments_cross(a, b, c, d))
                })
        })
    }

    /// The points another markup's point can snap to: its ends and corners
    /// (an ellipse's, the four points on it across and up and down).
    pub fn snap_points(&self) -> Vec<Pos2> {
        let corners = |r: &Rect| vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
        match &self.kind {
            Kind::Arrow { a, b } | Kind::Line { a, b } => vec![*a, *b],
            Kind::Poly { pts, .. } | Kind::Measure { pts, .. } => pts.clone(),
            Kind::Rect { rect } | Kind::Cloud { rect } | Kind::Highlight { rect } | Kind::Image { rect, .. } => corners(rect),
            Kind::Ellipse { rect } => vec![rect.center_top(), rect.right_center(), rect.center_bottom(), rect.left_center()],
            Kind::Callout { anchor, leaders, .. } => std::iter::once(*anchor).chain(leaders.iter().copied()).collect(),
            Kind::Text { .. } | Kind::Pen { .. } => Vec::new(),
        }
    }

    pub fn prims(&self) -> Vec<Prim> {
        if self.style.erase {
            return match &self.kind {
                Kind::Poly { pts, .. } if pts.len() >= 3 => vec![Prim::Fill { pts: pts.clone(), color: WHITE, alpha: 255, outline: None }],
                _ => Vec::new(),
            };
        }
        let mut out = self.shape_prims();
        if let Some(lt) = self.style.line.as_deref().filter(|_| self.takes_line_type()) {
            out = out
                .into_iter()
                .flat_map(|p| match p {
                    Prim::Stroke { pts, closed, width, color } => {
                        let mut v = Vec::new();
                        crate::patterns::pattern_prims(&mut v, &pts, closed, lt, width, color);
                        v
                    }
                    // A callout's box: its fill, then the outline in the pattern.
                    Prim::Fill { pts, color, alpha, outline: Some((oc, ow)) } => {
                        let mut v = vec![Prim::Fill { pts: pts.clone(), color, alpha, outline: None }];
                        crate::patterns::pattern_prims(&mut v, &pts, true, lt, ow, oc);
                        v
                    }
                    p => vec![p],
                })
                .collect();
        }
        out
    }

    /// A callout's first leader before it reaches its anchor: where it leaves
    /// the box (square to the side facing the anchor), and the bend after a
    /// short landing, where it turns to the anchor and extra leaders start.
    pub fn leader_path(&self) -> Option<(Pos2, Pos2)> {
        let Kind::Callout { anchor, size, .. } = &self.kind else { return None };
        let (start, normal) = leader_start(self.text_box()?, *anchor);
        let room = (*anchor - start).dot(normal) - head_room(self.width) - 1.0;
        Some((start, start + normal * landing(*size).min(room.max(0.0))))
    }

    /// Whether its tips take an end style (`Style::end`): callouts and arrows.
    pub fn takes_end(&self) -> bool {
        matches!(self.kind, Kind::Callout { .. } | Kind::Arrow { .. })
    }

    /// Whether the outline can be dashed or patterned.
    pub fn takes_line_type(&self) -> bool {
        matches!(self.kind, Kind::Callout { .. } | Kind::Cloud { .. } | Kind::Rect { .. } | Kind::Ellipse { .. } | Kind::Arrow { .. } | Kind::Line { .. } | Kind::Pen { .. } | Kind::Poly { .. })
    }

    /// Whether the markup can be hatched: closed shapes.
    pub fn hatchable(&self) -> bool {
        match &self.kind {
            Kind::Cloud { .. } | Kind::Rect { .. } | Kind::Ellipse { .. } => true,
            Kind::Poly { closed, .. } => *closed,
            Kind::Measure { area, .. } => *area,
            _ => false,
        }
    }

    /// The closed outline a fill or hatch goes inside.
    pub(crate) fn outline(&self) -> Option<Vec<Pos2>> {
        match &self.kind {
            Kind::Cloud { rect } => Some(cloud_pts(*rect)),
            Kind::Rect { rect } => Some(rect_pts(*rect)),
            Kind::Ellipse { rect } => Some(ellipse_pts(*rect)),
            Kind::Poly { pts, closed: true } | Kind::Measure { pts, area: true, .. } if pts.len() >= 3 => Some(pts.clone()),
            _ => None,
        }
    }

    fn shape_prims(&self) -> Vec<Prim> {
        let c = self.color;
        let w = self.width;
        let mut out = Vec::new();
        match &self.kind {
            Kind::Callout { anchor, text, size, leaders, .. } => {
                let r = self.text_box().unwrap();
                let (start, knee) = self.leader_path().unwrap();
                let end = self.style.end;
                if !r.contains(*anchor) {
                    arrow_path_prims(&mut out, &[start, knee], *anchor, w, c, end);
                }
                for tip in leaders {
                    arrow_path_prims(&mut out, &[knee], *tip, w, c, end);
                }
                let fill = self.style.fill.unwrap_or(Fill { color: WHITE, alpha: 255 });
                out.push(Prim::Fill { pts: rect_pts(r), color: fill.color, alpha: fill.alpha, outline: Some((c, w)) });
                text_prims(&mut out, r, self.text_drop(), text, *size, c, &self.style);
            }
            Kind::Text { text, size, .. } => {
                let r = self.text_box().unwrap();
                self.fill_prims(&mut out, rect_pts(r));
                text_prims(&mut out, r, self.text_drop(), text, *size, c, &self.style);
            }
            Kind::Cloud { rect } => {
                let pts = cloud_pts(*rect);
                self.fill_prims(&mut out, pts.clone());
                out.push(Prim::Stroke { pts, closed: true, width: w, color: c });
            }
            Kind::Rect { rect } => {
                self.fill_prims(&mut out, rect_pts(*rect));
                out.push(Prim::Stroke { pts: rect_pts(*rect), closed: true, width: w, color: c });
            }
            Kind::Ellipse { rect } => {
                let pts = ellipse_pts(*rect);
                self.fill_prims(&mut out, pts.clone());
                out.push(Prim::Stroke { pts, closed: true, width: w, color: c });
            }
            Kind::Poly { pts, closed } => {
                if *closed && pts.len() >= 3 {
                    self.fill_prims(&mut out, pts.clone());
                }
                out.push(Prim::Stroke { pts: pts.clone(), closed: *closed, width: w, color: c });
            }
            Kind::Highlight { rect } => out.push(Prim::Fill { pts: rect_pts(*rect), color: c, alpha: HIGHLIGHT_ALPHA, outline: None }),
            Kind::Arrow { a, b } => arrow_path_prims(&mut out, &[*a], *b, w, c, self.style.end),
            Kind::Line { a, b } => out.push(Prim::Stroke { pts: vec![*a, *b], closed: false, width: w, color: c }),
            Kind::Pen { pts } => out.push(Prim::Stroke { pts: pts.clone(), closed: false, width: w, color: c }),
            Kind::Image { rect, image, .. } => out.push(Prim::Image { rect: *rect, image: image.clone() }),
            Kind::Measure { pts, area, value, size, .. } => {
                if *area && pts.len() >= 3 {
                    let fill = self.style.fill.unwrap_or(Fill { color: c, alpha: AREA_TINT });
                    out.push(Prim::Fill { pts: pts.clone(), color: fill.color, alpha: fill.alpha, outline: None });
                    self.hatch_prims(&mut out, pts);
                    out.push(Prim::Stroke { pts: pts.clone(), closed: true, width: w, color: c });
                } else if pts.len() >= 2 {
                    out.push(Prim::Stroke { pts: pts.clone(), closed: false, width: w, color: c });
                    // Ticks square to the line at both ends, like a dimension.
                    for (end, next) in [(pts[0], pts[1]), (pts[pts.len() - 1], pts[pts.len() - 2])] {
                        let d = next - end;
                        if d.length() > 0.01 {
                            let n = vec2(-d.y, d.x).normalized() * tick_len(w);
                            out.push(Prim::Stroke { pts: vec![end - n, end + n], closed: false, width: w, color: c });
                        }
                    }
                }
                if let Some((r, origin)) = self.value_box() {
                    out.push(Prim::Fill { pts: rect_pts(r), color: WHITE, alpha: 235, outline: None });
                    out.push(Prim::Text { origin, text: value.clone(), size: *size, color: c, bold: false, italic: false });
                }
            }
        }
        out
    }

    /// The fill a markup has when none is chosen: a callout's white box, an area's tint.
    pub fn default_fill(&self) -> Option<Fill> {
        match self.kind {
            Kind::Callout { .. } => Some(Fill { color: WHITE, alpha: 255 }),
            Kind::Measure { area: true, .. } => Some(Fill { color: self.color, alpha: AREA_TINT }),
            _ => None,
        }
    }

    /// The fill that's drawn, if any.
    pub fn effective_fill(&self) -> Option<Fill> {
        self.style.fill.or_else(|| self.default_fill()).filter(|f| f.alpha > 0)
    }

    /// Sets the fill; `None` clears even a default one (a transparent fill is stored).
    pub fn set_fill(&mut self, fill: Option<Fill>) {
        self.style.fill = match fill {
            None if self.default_fill().is_some() => Some(Fill { color: WHITE, alpha: 0 }),
            f => f,
        };
    }

    /// Whether the markup can take a fill: closed shapes and text boxes.
    pub fn fillable(&self) -> bool {
        match &self.kind {
            Kind::Callout { .. } | Kind::Text { .. } | Kind::Cloud { .. } | Kind::Rect { .. } | Kind::Ellipse { .. } => true,
            Kind::Poly { closed, .. } => *closed,
            Kind::Measure { area, .. } => *area,
            _ => false,
        }
    }

    /// The closed outline whose inside is filled, when the markup has a fill.
    /// (A callout's box always counts, through `text_box`.)
    fn filled_outline(&self) -> Option<Vec<Pos2>> {
        let hatched = self.style.hatch.is_some() && self.hatchable();
        if !self.style.fill.is_some_and(|f| f.alpha > 0) && !hatched {
            return None;
        }
        self.outline()
    }

    /// Fill, then hatch, inside `pts` (the outline is drawn after, on top).
    fn fill_prims(&self, out: &mut Vec<Prim>, pts: Vec<Pos2>) {
        if let Some(f) = self.style.fill.filter(|f| f.alpha > 0) {
            out.push(Prim::Fill { pts: pts.clone(), color: f.color, alpha: f.alpha, outline: None });
        }
        self.hatch_prims(out, &pts);
    }

    fn hatch_prims(&self, out: &mut Vec<Prim>, pts: &[Pos2]) {
        if let Some(h) = self.style.hatch.as_ref().filter(|_| self.hatchable()) {
            let (groups, offset) = crate::patterns::cached_hatch(pts, &h.pattern, h.scale);
            let tile = h.pattern.tile.min_elem() * h.scale;
            // Ink per tile, for the tint shown when zoomed out too far to see the lines.
            let t = h.pattern.tile * h.scale;
            let ink: f32 = h.pattern.lines.iter().map(|[a, b]| (vec2((b.x - a.x) * t.x, (b.y - a.y) * t.y)).length() * h.pattern.line_width).sum::<f32>()
                + h.pattern.dots.iter().map(|(_, d)| d * d).sum::<f32>();
            let alpha = (ink / (t.x * t.y).max(1.0) * 255.0).clamp(20.0, 160.0) as u8;
            let mut tint = Some((Arc::new(pts.to_vec()), alpha));
            for (width, segs) in groups.iter() {
                out.push(Prim::Segments { segs: segs.clone(), offset, width: *width, color: self.color, tile, tint: tint.take() });
            }
        }
    }
}

fn text_prims(out: &mut Vec<Prim>, r: Rect, drop: f32, text: &str, size: f32, color: Rgb, style: &Style) {
    let note = NoteLayout::new(text, size, r.width(), style);
    let inner = r.width() - 2.0 * pad(size);
    for (i, line) in note.lines.iter().enumerate() {
        let chars = &note.chars[line.clone()];
        if chars.iter().all(|c| c.is_whitespace()) {
            continue;
        }
        let x0 = r.min.x
            + pad(size)
            + match style.align {
                HAlign::Left => 0.0,
                HAlign::Center => ((inner - note.line_width(i)) / 2.0).max(0.0),
                HAlign::Right => (inner - note.line_width(i)).max(0.0),
            };
        let y = r.min.y + pad(size) + drop + i as f32 * line_h(size) + ascent(size);
        // Spaces at the end of a line aren't underlined.
        let ink_end = line.start + chars.iter().rposition(|c| !c.is_whitespace()).map_or(0, |k| k + 1);
        // One text prim per stretch set alike.
        let mut x = x0;
        let mut k = line.start;
        while k < line.end {
            let f = note.fmts[k];
            let e = (k..line.end).find(|&j| note.fmts[j] != f).unwrap_or(line.end);
            let w: f32 = note.widths[k..e].iter().sum();
            if f.underline && k < ink_end {
                // Helvetica's underline: 0.1 em below the baseline, 0.05 em thick.
                let uw: f32 = note.widths[k..e.min(ink_end)].iter().sum();
                let uy = y + 0.1 * size;
                out.push(Prim::Stroke { pts: vec![pos2(x, uy), pos2(x + uw, uy)], closed: false, width: 0.05 * size, color });
            }
            let run: String = note.chars[k..e].iter().collect();
            if !run.trim().is_empty() {
                out.push(Prim::Text { origin: pos2(x, y), text: run, size, color, bold: f.bold, italic: f.italic });
            }
            x += w;
            k = e;
        }
    }
}

/// Formatting carried through an edit of a note from `old` (formatted `fmts`)
/// to `new`: characters kept keep theirs, and typed ones take `typed`, or else
/// the formatting of the character before them (at the start, of the first).
/// `cursor` (a character index into `new`, where the cursor ended up) places
/// the edit: typing, deleting and pasting all leave the cursor where the
/// change ends, which tells repeated text apart ("go go" losing its first
/// "go " keeps the second's formatting). The edit is the smallest change
/// from `old` to `new`, keeping what's the same at both ends; the cursor only
/// picks between equally small ones, so a cursor elsewhere (put back by an
/// undo, say) can't make the change look bigger than it is.
pub fn carry_fmts(old: &str, fmts: &[Fmt], new: &str, typed: Option<Fmt>, whole: Fmt, cursor: Option<usize>) -> Vec<Fmt> {
    let (o, n): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let fmt = |i: usize| fmts.get(i).copied().unwrap_or(whole);
    let same = o.iter().zip(&n).take_while(|(a, b)| a == b).count();
    let inferred = (same, o[same..].iter().rev().zip(n[same..].iter().rev()).take_while(|(a, b)| a == b).count());
    let at_cursor = cursor.filter(|&c| c <= n.len() && n.len() - c <= o.len() && o[o.len() - (n.len() - c)..] == n[c..]).map(|c| {
        let s = n.len() - c;
        (same.min(c).min(o.len() - s), s)
    });
    let (p, s) = at_cursor.filter(|&(p, s)| p + s == inferred.0 + inferred.1).unwrap_or(inferred);
    let at = typed.unwrap_or_else(|| if p > 0 { fmt(p - 1) } else { fmt(0) });
    let mut out: Vec<Fmt> = (0..p).map(fmt).collect();
    out.extend(std::iter::repeat_n(at, n.len() - p - s));
    out.extend((o.len() - s..o.len()).map(fmt));
    out
}

/// Rect with one corner at `fixed`, reaching towards `p`, with width/height
/// `aspect`: the larger of the two drags wins.
pub fn aspect_rect(fixed: Pos2, p: Pos2, aspect: f32) -> Rect {
    let d = p - fixed;
    let (mut w, mut h) = (d.x.abs(), d.y.abs());
    if w > h * aspect {
        h = w / aspect;
    } else {
        w = h * aspect;
    }
    let (w, h) = if w < 4.0 { (4.0, 4.0 / aspect) } else { (w, h) };
    Rect::from_two_pos(fixed, fixed + vec2(d.x.signum() * w, d.y.signum() * h))
}

/// Half-length of a length measurement's end ticks.
pub fn tick_len(width: f32) -> f32 {
    4.0 + 1.5 * width
}

/// Area centroid of a polygon, or the middle of its bounds when that falls
/// outside it (an L or U shape) or the polygon has no area.
pub fn centroid(pts: &[Pos2]) -> Pos2 {
    let bounds = pts.iter().fold(Rect::NOTHING, |r, p| r.union(Rect::from_min_max(*p, *p)));
    let (mut a, mut cx, mut cy) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..pts.len() {
        let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
        let cross = p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64;
        a += cross;
        cx += (p.x + q.x) as f64 * cross;
        cy += (p.y + q.y) as f64 * cross;
    }
    if a.abs() < 1e-6 {
        return bounds.center();
    }
    let c = pos2((cx / (3.0 * a)) as f32, (cy / (3.0 * a)) as f32);
    if inside(pts, c) { c } else { bounds.center() }
}

/// Whether segments a–b and c–d cross. Sides are half-open (a point on a
/// line counts as below it), so a path crossing exactly at a vertex of the
/// other is caught by one of the two segments meeting there; merely touching
/// may count too, which for a lasso errs towards leaving a markup out.
fn segments_cross(a: Pos2, b: Pos2, c: Pos2, d: Pos2) -> bool {
    let side = |p: Pos2, q: Pos2, r: Pos2| (q - p).x * (r - p).y - (q - p).y * (r - p).x > 0.0;
    side(c, d, a) != side(c, d, b) && side(a, b, c) != side(a, b, d)
}

/// Even-odd point-in-polygon test.
pub fn inside(pts: &[Pos2], p: Pos2) -> bool {
    let mut odd = false;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + pts.len() - 1) % pts.len()]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            odd = !odd;
        }
    }
    odd
}

/// An ellipse in `r` as a closed outline, smooth at any size it's drawn
/// (points about every 2 page points round it, between 32 and 360).
pub fn ellipse_pts(r: Rect) -> Vec<Pos2> {
    let (c, a, b) = (r.center(), r.width() / 2.0, r.height() / 2.0);
    let around = std::f32::consts::PI * (3.0 * (a + b) - ((3.0 * a + b) * (a + 3.0 * b)).max(0.0).sqrt());
    let n = ((around / 2.0) as usize).clamp(32, 360);
    (0..n).map(|k| {
        let t = k as f32 * std::f32::consts::TAU / n as f32;
        pos2(c.x + a * t.cos(), c.y + b * t.sin())
    }).collect()
}

/// A highlight's tint: its color this opaque (of 255).
pub const HIGHLIGHT_ALPHA: u8 = 90;

pub fn rect_pts(r: Rect) -> Vec<Pos2> {
    vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

/// How far from its tip a line's end can reach: a closed or open arrowhead's
/// corners (`head_side`), or a dash, slash or dot.
pub fn arrow_len(width: f32) -> f32 {
    head_side(width).max(head_room(width))
}

/// An arrowhead's sides, as long as Revu draws them (9 line widths, at 30°
/// to the line), so one edited there keeps its shape.
fn head_side(width: f32) -> f32 {
    9.0 * width
}

/// The room a dash or slash end takes, and that a callout's leader leaves
/// for its end before it bends.
fn head_room(width: f32) -> f32 {
    6.0 + 3.5 * width
}

/// Polyline through `path` to `tip`, ending there as `end` says (a filled
/// arrowhead by default). Every end stays within `arrow_len` of the tip.
fn arrow_path_prims(out: &mut Vec<Prim>, path: &[Pos2], tip: Pos2, w: f32, c: Rgb, end: End) {
    // Head direction from the last path point that isn't the tip itself.
    let Some(&from) = path.iter().rev().find(|p| (tip - **p).length() >= 0.01) else { return };
    let d = tip - from;
    let len = d.length();
    let dir = d / len;
    let n = vec2(-dir.y, dir.x);
    // An arrowhead as Revu draws one: its sides `head_side` long, 30° off the line.
    let hl = (head_side(w) * 0.866).min(len);
    let hw = hl * 0.577;
    let base = tip - dir * hl;
    let mut pts = path.to_vec();
    pts.dedup_by(|a, b| (*a - *b).length() < 0.01);
    // A dot as Revu draws one (3 line widths across, each side); a dash or slash as wide as before.
    let r = (3.0 * w).min(len);
    let dw = head_room(w).min(len) * 0.38;
    // Where the line stops: under a filled head, at a dot's edge, else at the tip.
    let stop = match end {
        End::Arrow => base + dir * (w * 0.5),
        End::Dot | End::OpenDot => tip - dir * r.min(len),
        _ => tip,
    };
    pts.push(stop);
    out.push(Prim::Stroke { pts, closed: false, width: w, color: c });
    match end {
        End::Arrow => {
            // Filled and outlined a line width wide, as Revu draws it (with mitred
            // corners): the same triangle grown by half a width all round, from the
            // middle (its sides are alike, so a third of its height in).
            let mid = tip - dir * (hl * 2.0 / 3.0);
            let k = 1.0 + (w * 0.5) / (hl / 3.0).max(0.01);
            let grow = |p: Pos2| mid + (p - mid) * k;
            out.push(Prim::Fill { pts: vec![grow(tip), grow(base + n * hw), grow(base - n * hw)], color: c, alpha: 255, outline: None });
        }
        End::OpenArrow => out.push(Prim::Stroke { pts: vec![base + n * hw, tip, base - n * hw], closed: false, width: w, color: c }),
        End::Dot | End::OpenDot => {
            let ring: Vec<Pos2> = (0..24).map(|k| tip + Vec2::angled(k as f32 * std::f32::consts::TAU / 24.0) * r).collect();
            if end == End::Dot {
                out.push(Prim::Fill { pts: ring, color: c, alpha: 255, outline: None });
            } else {
                out.push(Prim::Stroke { pts: ring, closed: true, width: w, color: c });
            }
        }
        End::Dash => out.push(Prim::Stroke { pts: vec![tip + n * dw, tip - n * dw], closed: false, width: w, color: c }),
        End::Slash => {
            let s = (n + dir).normalized() * dw * 1.2;
            out.push(Prim::Stroke { pts: vec![tip + s, tip - s], closed: false, width: w, color: c });
        }
        End::None => {}
    }
}

/// Where `p` on a page of `size` is once the page is turned clockwise by
/// `degrees` (a multiple of 90).
pub fn turn_point(p: Pos2, degrees: i32, size: Vec2) -> Pos2 {
    match degrees.rem_euclid(360) {
        90 => pos2(size.y - p.y, p.x),
        180 => pos2(size.x - p.x, size.y - p.y),
        270 => pos2(p.y, size.x - p.x),
        _ => p,
    }
}

/// Length of the straight landing segment on a callout leader.
pub fn landing(size: f32) -> f32 {
    2.0 * size
}

/// Middle of the box side facing the anchor, and that side's outward normal.
/// Left/right sides are used unless the anchor sits within the box's width.
fn leader_start(r: Rect, p: Pos2) -> (Pos2, Vec2) {
    let c = r.center();
    if p.x > r.max.x {
        (pos2(r.max.x, c.y), Vec2::X)
    } else if p.x < r.min.x {
        (pos2(r.min.x, c.y), -Vec2::X)
    } else if p.y > c.y {
        (pos2(c.x, r.max.y), Vec2::Y)
    } else {
        (pos2(c.x, r.min.y), -Vec2::Y)
    }
}

pub fn cloud_radius(rect: Rect) -> f32 {
    (rect.width().min(rect.height()) / 6.0).clamp(4.0, 12.0)
}

/// Scalloped outline: perimeter split into chords, each replaced by an outward arc.
pub fn cloud_pts(rect: Rect) -> Vec<Pos2> {
    let r = rect;
    let chord = cloud_radius(r) * 2.0;
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    let mut perim = Vec::new();
    for i in 0..4 {
        let (a, b) = (corners[i], corners[(i + 1) % 4]);
        let n = ((b - a).length() / chord).round().max(1.0) as usize;
        for k in 0..n {
            perim.push(a + (b - a) * (k as f32 / n as f32));
        }
    }
    let mut pts = Vec::new();
    let center = r.center();
    for i in 0..perim.len() {
        let (a, b) = (perim[i], perim[(i + 1) % perim.len()]);
        let mid = a + (b - a) * 0.5;
        let half = (b - a).length() / 2.0;
        if half < 0.01 {
            continue;
        }
        let mut n = vec2(-(b - a).y, (b - a).x).normalized();
        if n.dot(mid - center) < 0.0 {
            n = -n;
        }
        // Arc through a and b with sagitta s (bulging outward).
        let s = half * 0.8;
        let rad = (half * half + s * s) / (2.0 * s);
        let cc = mid + n * (s - rad);
        let a0 = (a - cc).angle();
        let mut a1 = (b - cc).angle();
        // Sweep the short way round through the bulge.
        let mut sweep = a1 - a0;
        while sweep > std::f32::consts::PI {
            sweep -= std::f32::consts::TAU;
        }
        while sweep < -std::f32::consts::PI {
            sweep += std::f32::consts::TAU;
        }
        let mid_ang = a0 + sweep / 2.0;
        let probe = cc + Vec2::angled(mid_ang) * rad;
        if (probe - mid).dot(n) < 0.0 {
            sweep = if sweep > 0.0 { sweep - std::f32::consts::TAU } else { sweep + std::f32::consts::TAU };
        }
        a1 = a0 + sweep;
        let steps = 10;
        for k in 0..steps {
            let t = a0 + (a1 - a0) * (k as f32 / steps as f32);
            pts.push(cc + Vec2::angled(t) * rad);
        }
    }
    pts
}

pub fn seg_dist(a: Pos2, b: Pos2, p: Pos2) -> f32 {
    (p - nearest_on(a, b, p)).length()
}

/// The point of segment a–b nearest `p`.
pub fn nearest_on(a: Pos2, b: Pos2, p: Pos2) -> Pos2 {
    let ab = b - a;
    let l2 = ab.length_sq();
    if l2 < 1e-6 {
        return a;
    }
    let t = ((p - a).dot(ab) / l2).clamp(0.0, 1.0);
    a + ab * t
}

fn polyline_dist(pts: &[Pos2], closed: bool, p: Pos2) -> f32 {
    let mut best = f32::INFINITY;
    if pts.len() == 1 {
        return (p - pts[0]).length();
    }
    for w in pts.windows(2) {
        best = best.min(seg_dist(w[0], w[1], p));
    }
    if closed && pts.len() > 2 {
        best = best.min(seg_dist(pts[pts.len() - 1], pts[0], p));
    }
    best
}

/// Liang–Barsky: does segment `a`–`b` pass through `r`?
fn seg_hits(a: Pos2, b: Pos2, r: Rect) -> bool {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [(-d.x, a.x - r.min.x), (d.x, r.max.x - a.x), (-d.y, a.y - r.min.y), (d.y, r.max.y - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    t0 <= t1
}

fn polyline_hits(pts: &[Pos2], closed: bool, r: Rect) -> bool {
    if pts.len() == 1 {
        return r.contains(pts[0]);
    }
    pts.windows(2).any(|w| seg_hits(w[0], w[1], r)) || (closed && pts.len() > 2 && seg_hits(pts[pts.len() - 1], pts[0], r))
}

/// Ramer–Douglas–Peucker simplification for pen strokes.
pub fn simplify(pts: &[Pos2], eps: f32) -> Vec<Pos2> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let (a, b) = (pts[0], pts[pts.len() - 1]);
    let (mut idx, mut dmax) = (0, 0.0);
    for (i, p) in pts.iter().enumerate().take(pts.len() - 1).skip(1) {
        let d = seg_dist(a, b, *p);
        if d > dmax {
            idx = i;
            dmax = d;
        }
    }
    if dmax > eps {
        let mut left = simplify(&pts[..=idx], eps);
        let right = simplify(&pts[idx..], eps);
        left.pop();
        left.extend(right);
        left
    } else {
        vec![a, b]
    }
}

/// The break-line symbols (by index) that go into the sheet with the erased
/// area grouped with them: an editable export burns them in too, as a line
/// movable elsewhere would leave its erasure behind. Other markups in the
/// group stay markups.
pub fn burned_with_erasure(annots: &[Annot]) -> std::collections::HashSet<usize> {
    let erased: std::collections::HashSet<(usize, u64)> = annots.iter().filter(|a| a.style.erase && a.style.flat).filter_map(|a| a.group.map(|g| (a.page, g))).collect();
    (0..annots.len()).filter(|&i| annots[i].style.breakline && !annots[i].style.flat && annots[i].group.is_some_and(|g| erased.contains(&(annots[i].page, g)))).collect()
}

/// A break line from `a` to `b` cutting a drawing short, the drawing hidden on the side
/// `side` is on, as far from the line as `side` is: the line's points (straight, with the
/// standard Z in its middle) and the outline of the part it hides, kept on a `page` that
/// size. None while `side` is (nearly) on the line or the line is too short.
pub fn breakline(a: Pos2, b: Pos2, side: Pos2, page: Vec2) -> Option<(Vec<Pos2>, Vec<Pos2>)> {
    let len = (b - a).length();
    if len < 4.0 {
        return None;
    }
    let u = (b - a) / len;
    let mut n = u.rot90();
    let mut depth = (side - a).dot(n);
    if depth < 0.0 {
        n = -n;
        depth = -depth;
    }
    if depth < 1.0 {
        return None;
    }
    // The Z: a little more than a tenth of the line, kept readable on short and long ones.
    let w = (len * 0.06).clamp(3.0, 12.0);
    let mid = a + (b - a) / 2.0;
    let line = vec![a, mid - u * w, mid - u * (w / 3.0) + n * (w * 1.6), mid + u * (w / 3.0) - n * (w * 1.6), mid + u * w, b];
    let sheet = Rect::from_min_size(Pos2::ZERO, page);
    let hidden = [a, b, b + n * depth, a + n * depth].into_iter().map(|p| sheet.clamp(p)).collect();
    Some((line, hidden))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A markup's points are hashed as a run of bytes: still every point, in
    /// order, and how many there are.
    #[test]
    fn a_fingerprint_tells_points_apart() {
        let pen = |pts: Vec<Pos2>| Annot { id: 1, page: 0, color: [0, 0, 0], width: 1.0, kind: Kind::Pen { pts }, wrap_w: None, group: None, style: Default::default(), info: Default::default() };
        let pts: Vec<Pos2> = (0..200).map(|k| pos2(k as f32, (k as f32 * 0.3).sin())).collect();
        let a = pen(pts.clone());
        assert_eq!(a.fingerprint(), pen(pts.clone()).fingerprint());
        let mut moved = pts.clone();
        moved[137].y += 0.001;
        assert_ne!(a.fingerprint(), pen(moved).fingerprint());
        let mut swapped = pts.clone();
        swapped.swap(3, 4);
        assert_ne!(a.fingerprint(), pen(swapped).fingerprint());
        assert_ne!(a.fingerprint(), pen(pts[..199].to_vec()).fingerprint());
        // A polyline's points and whether it's closed both count.
        let poly = |closed| Annot { kind: Kind::Poly { pts: pts.clone(), closed }, ..a.clone() };
        assert_ne!(poly(true).fingerprint(), poly(false).fingerprint());
        assert_ne!(poly(false).fingerprint(), a.fingerprint());
    }

    #[test]
    fn a_break_line_hides_the_side_clicked_as_far_as_the_click() {
        let page = vec2(600.0, 800.0);
        let (line, hidden) = breakline(pos2(100.0, 300.0), pos2(400.0, 300.0), pos2(250.0, 100.0), page).unwrap();
        // Above the line, up to y = 100.
        assert_eq!(hidden, vec![pos2(100.0, 300.0), pos2(400.0, 300.0), pos2(400.0, 100.0), pos2(100.0, 100.0)]);
        // Straight to the Z in its middle, which crosses the line.
        assert_eq!((line[0], line[5]), (pos2(100.0, 300.0), pos2(400.0, 300.0)));
        assert!(line[2].y < 300.0 && line[3].y > 300.0);
        // Kept on the sheet.
        let (_, hidden) = breakline(pos2(100.0, 300.0), pos2(400.0, 300.0), pos2(250.0, 900.0), page).unwrap();
        assert_eq!(hidden[2], pos2(400.0, 800.0));
        // On the line, or a line too short: nothing yet.
        assert!(breakline(pos2(100.0, 300.0), pos2(400.0, 300.0), pos2(250.0, 300.2), page).is_none());
        assert!(breakline(pos2(100.0, 300.0), pos2(101.0, 300.0), pos2(250.0, 100.0), page).is_none());
    }

    #[test]
    fn arrow_ends_stay_near_the_tip() {
        let tip = pos2(200.0, 100.0);
        for end in End::ALL {
            let mut a = Annot { id: 1, page: 0, color: [0, 0, 0], width: 2.0, kind: Kind::Arrow { a: pos2(100.0, 100.0), b: tip }, wrap_w: None, group: None, info: Default::default(), style: Style::default() };
            a.style.end = end;
            let prims = a.prims();
            // The line reaches the tip (or a dot's edge) and the end shape is within arrow_len of it.
            let pts: Vec<Pos2> = prims
                .iter()
                .flat_map(|p| match p {
                    Prim::Stroke { pts, .. } | Prim::Fill { pts, .. } => pts.clone(),
                    _ => Vec::new(),
                })
                .collect();
            assert!(pts.iter().all(|p| p.x <= tip.x + arrow_len(2.0) + 0.01), "{end:?}");
            assert!(pts.iter().any(|p| (p.x - tip.x).abs() < arrow_len(2.0) && p.x > 150.0), "{end:?}");
            assert!(a.bounds().contains(tip), "{end:?}");
            let shapes = prims.len();
            assert_eq!(shapes, if end == End::None { 1 } else { 2 }, "{end:?}");
        }
        // Saved only when not the default.
        let mut s = Style::default();
        assert!(s.is_plain());
        s.end = End::OpenDot;
        assert_eq!(serde_json::to_value(&s).unwrap()["end"], "open_dot");
    }

    /// A filled arrowhead as Revu draws one once edited (Revu 20 and 21, sample 3):
    /// sides 9 line widths long, filled and outlined a line width wide with mitred
    /// corners, so its point lies a line width past the tip.
    #[test]
    fn arrowheads_are_drawn_as_revu_draws_them() {
        for w in [0.5, 1.5, 4.0] {
            let tip = pos2(400.0, 100.0);
            let a = Annot { id: 1, page: 0, color: [0, 0, 0], width: w, kind: Kind::Arrow { a: pos2(100.0, 100.0), b: tip }, wrap_w: None, group: None, info: Default::default(), style: Style::default() };
            let head = a.prims().into_iter().find_map(|p| if let Prim::Fill { pts, .. } = p { Some(pts) } else { None }).unwrap();
            let far = head.iter().map(|p| p.x).fold(f32::MIN, f32::max);
            assert!((far - (tip.x + w)).abs() < 0.01, "{w}: point at {far}");
            // Revu's path: 7.8 widths long, 9 across; the outline adds half a width all round.
            let back = head.iter().map(|p| p.x).fold(f32::MAX, f32::min);
            let across = head.iter().map(|p| p.y).fold(f32::MIN, f32::max) - head.iter().map(|p| p.y).fold(f32::MAX, f32::min);
            assert!(((far - back) - (7.794 * w + 1.5 * w)).abs() < 0.05, "{w}: {} long", far - back);
            assert!((across - (9.0 * w + 1.732 * w)).abs() < 0.05, "{w}: {across} across");
        }
    }

    #[test]
    fn wrap_breaks_on_width() {
        let lines = wrap("check this dimension against the structural set please", 12.0, 120.0);
        assert!(lines.len() > 1);
        for l in &lines {
            assert!(text_width(l, 12.0) <= 120.0, "{l}");
        }
        assert_eq!(wrap("a\n\nb", 12.0, 100.0), vec!["a", "", "b"]);
    }

    /// The wrap as it was before lines became character ranges: every note
    /// must still break where it did.
    fn old_wrap(text: &str, size: f32, max_w: f32, bold: bool) -> Vec<String> {
        let text_width = |s: &str, size: f32| text_width_b(s, size, bold);
        let char_width = |c: char, size: f32| char_width_b(c, size, bold);
        let mut out = Vec::new();
        for para in text.split('\n') {
            let mut line = String::new();
            for word in para.split(' ') {
                let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if text_width(&candidate, size) <= max_w || line.is_empty() && text_width(word, size) <= max_w {
                    line = candidate;
                    continue;
                }
                if !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                }
                for c in word.chars() {
                    if !line.is_empty() && text_width(&line, size) + char_width(c, size) > max_w {
                        out.push(std::mem::take(&mut line));
                    }
                    line.push(c);
                }
            }
            out.push(line);
        }
        out
    }

    #[test]
    fn long_text_wraps_in_time() {
        let text = "a ".repeat(20000);
        let started = std::time::Instant::now();
        let lines = wrap(&text, 4.0, 9000.0);
        assert!(started.elapsed().as_secs_f32() < 0.5, "{:?}", started.elapsed());
        assert!(!lines.is_empty());
    }

    #[test]
    fn wrap_breaks_where_it_always_did() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let pieces = ["a", "flashing", "WWWWWWWWWWWWWWWWWWWWWW", " ", " ", "  ", "\n", "sill", "Ø25", "—", "jamb,", "i"];
        for _ in 0..3000 {
            let text: String = (0..rnd(14)).map(|_| pieces[rnd(pieces.len() as u64) as usize]).collect();
            let (size, max_w, bold) = ([8.0, 10.0, 12.0, 18.0][rnd(4) as usize], 5.0 + rnd(300) as f32, rnd(2) == 1);
            assert_eq!(wrap_b(&text, size, max_w, bold), old_wrap(&text, size, max_w, bold), "{text:?} {size} {max_w} {bold}");
        }
    }

    #[test]
    fn fit_box_shrinks_and_keeps_callout_edge() {
        let mut a = Annot { id: 1, page: 0, color: [0, 0, 0], width: 2.0, wrap_w: None, group: None, info: Default::default(), style: Default::default(), kind: Kind::Callout { anchor: pos2(500.0, 0.0), pos: pos2(100.0, 0.0), box_w: 300.0, text: "Short".into(), size: 12.0, leaders: vec![] } };
        let right = a.text_box().unwrap().max.x;
        a.fit_box_w();
        let r = a.text_box().unwrap();
        assert!(r.width() < 100.0);
        assert!((r.max.x - right).abs() < 0.01, "edge facing the anchor stays put");
        assert_eq!(text_lines("Short", 12.0, r.width()).len(), 1);
        a.widen_for_edit();
        assert!((a.text_box().unwrap().width() - default_box_w(12.0)).abs() < 0.01);
    }

    #[test]
    fn extra_leaders_meet_the_first_bend() {
        let a = Annot {
            id: 1, page: 0, color: [0, 0, 0], width: 2.0, wrap_w: None, group: None, info: Default::default(), style: Default::default(),
            kind: Kind::Callout {
                anchor: pos2(500.0, 0.0), pos: pos2(100.0, 0.0), box_w: 300.0,
                text: "Note".into(), size: 12.0, leaders: vec![pos2(200.0, 400.0), pos2(600.0, 300.0)],
            },
        };
        let strokes: Vec<Vec<Pos2>> = a.prims().iter().filter_map(|p| match p {
            Prim::Stroke { pts, closed: false, .. } => Some(pts.clone()),
            _ => None,
        }).collect();
        assert_eq!(strokes.len(), 3, "the first leader plus two extra ones");
        let knee = strokes[0][1];
        for extra in &strokes[1..] {
            assert_eq!(extra[0], knee, "extra leaders start at the first leader's bend");
        }
        // The tips are where the user clicked: bounds, hit-testing and export see them.
        for tip in [pos2(200.0, 400.0), pos2(600.0, 300.0)] {
            assert!(a.bounds().contains(tip));
            assert_eq!(a.distance(tip), 0.0);
        }
        // Sidecar files written before leaders existed still load.
        let old: Kind = serde_json::from_str(r#"{"Callout":{"anchor":[500.0,0.0],"pos":[100.0,0.0],"box_w":300.0,"text":"Note","size":12.0}}"#).unwrap();
        assert!(matches!(old, Kind::Callout { ref leaders, .. } if leaders.is_empty()));
    }

    #[test]
    fn marquee_touches_lines_not_empty_space() {
        let ann = |kind| Annot { id: 1, page: 0, color: [0, 0, 0], width: 2.0, wrap_w: None, group: None, info: Default::default(), style: Default::default(), kind };
        let box_at = |x: f32, y: f32| Rect::from_min_size(pos2(x, y), vec2(10.0, 10.0));
        let diag = ann(Kind::Line { a: pos2(0.0, 0.0), b: pos2(100.0, 100.0) });
        assert!(diag.touches(box_at(45.0, 45.0)));
        assert!(!diag.touches(box_at(80.0, 5.0)), "inside the bounding box but off the line");
        assert!(diag.touches(Rect::from_min_max(pos2(-10.0, -10.0), pos2(200.0, 200.0))), "fully enclosed");
        let rect = ann(Kind::Rect { rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0)) });
        assert!(!rect.touches(box_at(45.0, 45.0)), "empty interior");
        assert!(rect.touches(box_at(95.0, 45.0)), "crosses the edge");
        let hl = ann(Kind::Highlight { rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 20.0)) });
        assert!(hl.touches(box_at(45.0, 5.0)));
        let note = ann(Kind::Text { pos: pos2(200.0, 200.0), box_w: 100.0, text: "Check".into(), size: 12.0 });
        assert!(note.touches(box_at(220.0, 205.0)));
        assert!(!note.touches(box_at(0.0, 300.0)));
    }

    #[test]
    fn aspect_rect_keeps_shape_and_corner() {
        let r = aspect_rect(pos2(100.0, 100.0), pos2(40.0, 90.0), 2.0);
        assert_eq!(r.max, pos2(100.0, 100.0), "fixed corner stays");
        assert!((r.width() - 60.0).abs() < 1e-3 && (r.height() - 30.0).abs() < 1e-3, "{r:?}");
        let r = aspect_rect(pos2(0.0, 0.0), pos2(10.0, 50.0), 2.0);
        assert!((r.width() - 100.0).abs() < 1e-3 && (r.height() - 50.0).abs() < 1e-3, "{r:?}");
    }

    #[test]
    fn image_hits_inside_and_labels_by_name() {
        let a = Annot { id: 1, page: 0, color: [0, 0, 0], width: 2.0, wrap_w: None, group: None, info: Default::default(), style: Default::default(), kind: Kind::Image { rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(50.0, 50.0)), image: "x.png".into(), name: "NC seal".into() } };
        assert_eq!(a.distance(pos2(30.0, 30.0)), 0.0);
        assert!((a.distance(pos2(100.0, 30.0)) - 39.0).abs() < 1e-3, "outline distance less half the line width");
        assert!(a.touches(Rect::from_min_size(pos2(20.0, 20.0), vec2(5.0, 5.0))));
        assert_eq!(a.bounds(), Rect::from_min_size(pos2(10.0, 10.0), vec2(50.0, 50.0)));
        assert_eq!(a.label(), "NC seal");
    }

    #[test]
    fn a_line_types_symbols_count_in_the_bounds() {
        let mut a = Annot { id: 1, page: 0, color: [0, 0, 0], width: 1.0, wrap_w: None, group: None, info: Default::default(), style: Default::default(), kind: Kind::Line { a: pos2(0.0, 100.0), b: pos2(200.0, 100.0) } };
        let plain = a.bounds();
        let symbol = crate::patterns::Comp::Symbol { left: 5.0, right: 5.0, stretch: 1.0, fill: false, paths: vec![vec![pos2(0.0, -20.0), pos2(0.0, 20.0)]] };
        a.style.line = Some(Arc::new(crate::patterns::LineType { name: "tall".into(), scale_with_width: false, lines: vec![crate::patterns::LinePattern { offset: 0.0, comps: vec![symbol] }] }));
        let b = a.bounds();
        assert!(b.min.y <= 80.0 && b.max.y >= 120.0 && plain.height() < b.height(), "{plain:?} {b:?}");
        for p in a.prims() {
            if let Prim::Stroke { pts, .. } = p {
                assert!(pts.iter().all(|q| b.contains(*q)));
            }
        }
    }

    #[test]
    fn bold_text_is_wider_and_underline_runs_under_each_line() {
        assert!(text_width_b("Window head", 12.0, true) > text_width("Window head", 12.0));
        assert_eq!(text_width_b("ll", 10.0, true), 2.0 * 2.78);
        let mut a = Annot { id: 1, page: 0, color: [0, 0, 0], width: 1.0, wrap_w: None, group: None, info: Default::default(), style: Default::default(), kind: Kind::Text { pos: pos2(0.0, 0.0), box_w: 120.0, text: "Seal the head flashing to the jamb".into(), size: 12.0 } };
        let plain = a.text_box().unwrap();
        a.style.bold = true;
        a.style.underline = true;
        assert!(a.text_box().unwrap().height() >= plain.height(), "bold wraps sooner");
        let prims = a.prims();
        let lines = prims.iter().filter(|p| matches!(p, Prim::Text { bold: true, .. })).count();
        let unders = prims.iter().filter(|p| matches!(p, Prim::Stroke { .. })).count();
        assert!(lines >= 2 && unders == lines, "{lines} lines, {unders} underlines");
        // Old files without the flags read as plain.
        let s: Style = serde_json::from_str("{}").unwrap();
        assert!(!s.bold && !s.italic && !s.underline && s.is_plain());
    }

    /// The cached geometry follows every change to a markup: text, position,
    /// style, and a pattern swapped for another of the same name.
    #[test]
    fn cached_geometry_follows_changes() {
        let mut a = Annot { id: 1, page: 0, color: [0, 0, 0], width: 1.0, wrap_w: None, group: None, info: Default::default(), style: Default::default(), kind: Kind::Text { pos: pos2(0.0, 0.0), box_w: 120.0, text: "Short".into(), size: 12.0 } };
        let texts = |a: &Annot| a.geom().prims.iter().filter_map(|p| if let Prim::Text { text, .. } = p { Some(text.clone()) } else { None }).collect::<Vec<_>>();
        assert_eq!(texts(&a), ["Short"]);
        let h1 = a.bounds().height();
        *a.text_mut().unwrap() = "Seal the head flashing to the jamb at every opening".into();
        assert!(texts(&a).len() > 1 && a.bounds().height() > h1, "new text, taller box");
        a.translate(vec2(10.0, 0.0));
        assert_eq!(a.bounds().min.x, 10.0);
        a.style.bold = true;
        assert!(a.geom().prims.iter().any(|p| matches!(p, Prim::Text { bold: true, .. })));
        a.color = [255, 0, 0];
        assert!(a.geom().prims.iter().all(|p| !matches!(p, Prim::Text { color, .. } if *color != [255, 0, 0])));
        let mut l = Annot { kind: Kind::Line { a: pos2(0.0, 100.0), b: pos2(200.0, 100.0) }, ..a.clone() };
        let tall = |h: f32| Arc::new(crate::patterns::LineType { name: "same".into(), scale_with_width: false, lines: vec![crate::patterns::LinePattern { offset: 0.0, comps: vec![crate::patterns::Comp::Symbol { left: 5.0, right: 5.0, stretch: 1.0, fill: false, paths: vec![vec![pos2(0.0, -h), pos2(0.0, h)]] }] }] });
        l.style.line = Some(tall(10.0));
        let short = l.bounds();
        l.style.line = Some(tall(30.0));
        assert!(l.bounds().height() > short.height() + 30.0, "{short:?} {:?}", l.bounds());
    }

    /// Words formatted on their own: laid out run by run (a bold word is wider,
    /// the next run starts where it ends), underlined only where they are,
    /// carried through typing, and saved compactly.
    #[test]
    fn formatting_word_by_word() {
        let b = Fmt { bold: true, ..Default::default() };
        let u = Fmt { underline: true, ..Default::default() };
        let p = Fmt::default();
        let mut a = Annot { id: 1, page: 0, color: [0, 0, 0], width: 1.0, wrap_w: None, group: None, info: Default::default(), style: Default::default(), kind: Kind::Text { pos: pos2(0.0, 0.0), box_w: 400.0, text: "Seal the sill".into(), size: 10.0 } };
        let mut f = vec![p; 13];
        f[5..8].iter_mut().for_each(|x| *x = b);
        f[9..13].iter_mut().for_each(|x| *x = u);
        a.style.set_fmts(&f);
        assert_eq!(a.style.runs.len(), 4);
        assert!(!a.style.bold && !a.style.underline, "the flags say what all of it has");
        assert_eq!(a.style.fmts(13), f);
        let texts: Vec<(String, f32, bool)> = a.geom().prims.iter().filter_map(|p| if let Prim::Text { text, origin, bold, .. } = p { Some((text.clone(), origin.x, *bold)) } else { None }).collect();
        // The plain space between two runs needs no text of its own.
        assert_eq!(texts.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["Seal ", "the", "sill"]);
        let x0 = pad(10.0);
        assert!((texts[1].1 - (x0 + text_width("Seal ", 10.0))).abs() < 1e-3 && texts[1].2);
        assert!((texts[2].1 - (texts[1].1 + text_width_b("the", 10.0, true) + text_width(" ", 10.0))).abs() < 1e-3, "after the bold word, by its bold width");
        let unders: Vec<f32> = a.geom().prims.iter().filter_map(|p| if let Prim::Stroke { pts, .. } = p { Some(pts[1].x - pts[0].x) } else { None }).collect();
        assert_eq!(unders.len(), 1);
        assert!((unders[0] - text_width("sill", 10.0)).abs() < 1e-3);
        // All one way: back to the flags, no runs.
        a.style.set_fmts(&[b; 13]);
        assert!(a.style.runs.is_empty() && a.style.bold);
        // Saved and read back; an old file has no runs.
        a.style.set_fmts(&f);
        let json = serde_json::to_string(&a.style).unwrap();
        assert!(json.contains(r#""runs":[{"len":5},{"len":3,"bold":true}"#), "{json}");
        assert_eq!(serde_json::from_str::<Style>(&json).unwrap(), a.style);
    }

    #[test]
    fn typing_carries_formatting() {
        let b = Fmt { bold: true, ..Default::default() };
        let p = Fmt::default();
        let f = [p, p, b, b, p];
        // Typed inside the bold word: bold. At the start: as the first. Deleted: gone.
        assert_eq!(carry_fmts("ab12c", &f, "ab1x2c", None, p, None), [p, p, b, b, b, p]);
        assert_eq!(carry_fmts("ab12c", &f, "zab12c", None, p, None), [p, p, p, b, b, p]);
        assert_eq!(carry_fmts("ab12c", &f, "abc", None, p, None), [p, p, p]);
        // Typing with B turned on at the cursor.
        assert_eq!(carry_fmts("ab12c", &f, "abYY12c", Some(b), p, None), [p, p, b, b, b, b, p]);
        // Replacing a selection takes the formatting before it.
        assert_eq!(carry_fmts("ab12c", &f, "aQc", None, p, None), [p, p, p]);
        assert_eq!(carry_fmts("", &[], "new", None, b, None), [b, b, b]);
        // Repeated text: where the cursor ends up says which copy changed.
        let g = [p, p, p, b, b];
        assert_eq!(carry_fmts("go go", &g, "go", None, p, Some(0)), [b, b], "the first \"go \" deleted");
        assert_eq!(carry_fmts("go go", &g, "go", None, p, Some(2)), [p, p], "the last \" go\" deleted");
        assert_eq!(carry_fmts("go go", &g, "go go go", None, p, Some(6)), [p, p, p, p, p, p, b, b], "\"go \" typed at the start of the second");
        assert_eq!(carry_fmts("go go", &g, "go gogo", None, p, Some(7)), [p, p, p, b, b, b, b], "\"go\" typed at the end");
        assert_eq!(carry_fmts("go go", &g, "go o", None, p, Some(3)), [p, p, p, b], "forward delete: the cursor stays");
        // A cursor away from the change (put back by an undo): "X" taken out of
        // "aXbc", the bold after it kept.
        assert_eq!(carry_fmts("aXbc", &[p, p, b, b], "abc", None, p, Some(3)), [p, b, b]);
        // A cursor that can't be where the edit ended: as without one.
        assert_eq!(carry_fmts("ab12c", &f, "ab1x2c", None, p, Some(0)), [p, p, b, b, b, p]);
        assert_eq!(carry_fmts("ab12c", &f, "abc", None, p, Some(9)), [p, p, p]);
    }

    #[test]
    fn cloud_is_closed_and_outside() {
        let r = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 60.0));
        let pts = cloud_pts(r);
        assert!(pts.len() > 20);
        // Scallops bulge outward: nothing meaningfully inside the rect's interior.
        for p in &pts {
            assert!(!r.shrink(1.0).contains(*p), "{p:?}");
        }
    }
}
