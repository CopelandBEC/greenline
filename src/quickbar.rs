//! "My toolbar": a row of buttons each person picks for themselves, for the
//! tools and actions they use most (saved in prefs, in their order).

use serde::{Deserialize, Serialize};

/// Something a button on "My toolbar" does: pick a tool, or act.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Select,
    Callout,
    Text,
    Cloud,
    Rect,
    Ellipse,
    Highlight,
    Arrow,
    Line,
    Pen,
    Polyline,
    Polygon,
    Length,
    Area,
    Erase,
    Snapshot,
    Cut,
    InsertImage,
    Stamps,
    Scale,
    Snap,
    Undo,
    Redo,
    Flatten,
    BringToFront,
    BringForward,
    SendBackward,
    SendToBack,
    Group,
    Ungroup,
    Lock,
    Properties,
    Notify,
    SetDefault,
    SaveTool,
    Renumber,
    InsertPage,
    DuplicatePage,
    ExtractPages,
    DeletePage,
    RotateClockwise,
    RotateCounterclockwise,
    Rotate180,
    RotatePages,
    Split,
    SyncSplit,
    Overview,
    FitWidth,
    FitPage,
    Find,
    Export,
    Dimension,
    Breakline,
    MatchFormat,
    TurnClockwise,
    TurnCounterclockwise,
    FlipHorizontal,
    FlipVertical,
    Duplicate,
    FitBox,
    Delete,
    Pages,
    Markups,
    Review,
    Open,
    New,
    ExportEditable,
    Commands,
    Help,
}

impl Action {
    /// Every action, in the order the picker lists them (tools, markups, pages, view).
    pub const ALL: [Action; 69] = [
        Action::Select,
        Action::Callout,
        Action::Text,
        Action::Cloud,
        Action::Rect,
        Action::Ellipse,
        Action::Highlight,
        Action::Arrow,
        Action::Line,
        Action::Pen,
        Action::Polyline,
        Action::Polygon,
        Action::Dimension,
        Action::Breakline,
        Action::Length,
        Action::Area,
        Action::Erase,
        Action::Snapshot,
        Action::Cut,
        Action::InsertImage,
        Action::Stamps,
        Action::Scale,
        Action::Snap,
        Action::Undo,
        Action::Redo,
        Action::Flatten,
        Action::BringToFront,
        Action::BringForward,
        Action::SendBackward,
        Action::SendToBack,
        Action::Group,
        Action::Ungroup,
        Action::Lock,
        Action::Properties,
        Action::Notify,
        Action::SetDefault,
        Action::SaveTool,
        Action::Renumber,
        Action::MatchFormat,
        Action::TurnClockwise,
        Action::TurnCounterclockwise,
        Action::FlipHorizontal,
        Action::FlipVertical,
        Action::Duplicate,
        Action::FitBox,
        Action::Delete,
        Action::InsertPage,
        Action::DuplicatePage,
        Action::ExtractPages,
        Action::DeletePage,
        Action::RotateClockwise,
        Action::RotateCounterclockwise,
        Action::Rotate180,
        Action::RotatePages,
        Action::Split,
        Action::SyncSplit,
        Action::Overview,
        Action::FitWidth,
        Action::FitPage,
        Action::Find,
        Action::Pages,
        Action::Markups,
        Action::Review,
        Action::Open,
        Action::New,
        Action::Export,
        Action::ExportEditable,
        Action::Commands,
        Action::Help,
    ];

    /// What the button is, said in full (its tooltip, and the picker's list).
    pub fn name(self) -> &'static str {
        match self {
            Action::Select => "Select (V)",
            Action::Callout => "Callout (C)",
            Action::Text => "Text box (T)",
            Action::Cloud => "Revision cloud (K)",
            Action::Rect => "Rectangle (R)",
            Action::Ellipse => "Ellipse (B)",
            Action::Highlight => "Highlight (H)",
            Action::Arrow => "Arrow (A)",
            Action::Line => "Line (L)",
            Action::Pen => "Pen (P)",
            Action::Polyline => "Polyline (N)",
            Action::Polygon => "Polygon (Shift+N)",
            Action::Length => "Measure length (D)",
            Action::Area => "Measure area (E)",
            Action::Erase => "Erase part of the sheet (Shift+E)",
            Action::Snapshot => "Snapshot to the clipboard (Shift+S)",
            Action::Cut => "Cut content to move it (Shift+X)",
            Action::InsertImage => "Insert image (Shift+I)",
            Action::Stamps => "Stamps (I)",
            Action::Scale => "Scale (U)",
            Action::Snap => "Snap to the drawing and markups (F8)",
            Action::Undo => "Undo (Ctrl+Z)",
            Action::Redo => "Redo (Ctrl+Y)",
            Action::Flatten => "Flatten the selected markups",
            Action::BringToFront => "Bring to front (Ctrl+Shift+])",
            Action::BringForward => "Bring forward one layer (Ctrl+])",
            Action::SendBackward => "Send backward one layer (Ctrl+[)",
            Action::SendToBack => "Send to back (Ctrl+Shift+[)",
            Action::Group => "Group (Ctrl+G)",
            Action::Ungroup => "Ungroup (Ctrl+Shift+G)",
            Action::Lock => "Lock or unlock (Ctrl+L)",
            Action::Properties => "Properties: subject, comment, author and dates (Alt+Enter)",
            Action::Notify => "Notify: what's new in the replies, to those tagged",
            Action::SetDefault => "Set as default: new markups of its kind look like the selected one",
            Action::SaveTool => "Save as tool: keep the selected markups to place again in one click",
            Action::Renumber => "Renumber the counted marks in reading order",
            Action::InsertPage => "Insert a blank page after this one",
            Action::DuplicatePage => "Duplicate this page with its markups",
            Action::ExtractPages => "Extract this page: save it as a PDF of its own, with its markups",
            Action::DeletePage => "Delete this page",
            Action::RotateClockwise => "Rotate this page 90° clockwise",
            Action::RotateCounterclockwise => "Rotate this page 90° counterclockwise",
            Action::Rotate180 => "Rotate this page 180°",
            Action::RotatePages => "Rotate pages…: a range, or only odd or even pages",
            Action::Split => "Split screen (\\)",
            Action::SyncSplit => "Scroll split sides together: off, same page, same view",
            Action::Overview => "Overview (O)",
            Action::FitWidth => "Fit width (W)",
            Action::FitPage => "Fit page (F)",
            Action::Find => "Find text (Ctrl+F)",
            Action::Export => "Export flattened PDF (Ctrl+E)",
            Action::Dimension => "Dimension, not to scale (Shift+D)",
            Action::Breakline => "Break line: hides the drawing past it (Shift+L)",
            Action::MatchFormat => "Match format: give other markups the selected one's look (Q)",
            Action::TurnClockwise => "Rotate the selected markups 90° clockwise (Ctrl+R)",
            Action::TurnCounterclockwise => "Rotate the selected markups 90° counterclockwise (Ctrl+Shift+R)",
            Action::FlipHorizontal => "Flip the selected markups horizontally (Ctrl+Shift+H)",
            Action::FlipVertical => "Flip the selected markups vertically (Ctrl+Shift+J)",
            Action::Duplicate => "Duplicate the selected markups (Ctrl+D)",
            Action::FitBox => "Fit box to text: notes' boxes tight around their text (Alt+Z)",
            Action::Delete => "Delete the selected markups (Del)",
            Action::Pages => "Page thumbnails (S)",
            Action::Markups => "Markup list (M)",
            Action::Review => "Review agents' proposals (Y)",
            Action::Open => "Open a PDF (Ctrl+O)",
            Action::New => "New document, blank or from a template (Ctrl+N)",
            Action::ExportEditable => "Export editable PDF (Ctrl+Alt+E)",
            Action::Commands => "Find a command (Ctrl+K)",
            Action::Help => "Help and settings (F1)",
        }
    }

    /// The button's face: a symbol from the bundled fonts.
    pub fn icon(self) -> &'static str {
        match self {
            Action::Select => "⬉",
            Action::Callout => "💬",
            Action::Text => "T",
            Action::Cloud => "☁",
            Action::Rect => "⬜",
            Action::Ellipse => "⭕",
            Action::Highlight => "▬",
            Action::Arrow => "➡",
            Action::Line => "╱",
            Action::Pen => "✏",
            Action::Polyline => "〰",
            Action::Polygon => "⬟",
            Action::Length => "📏",
            Action::Area => "📐",
            Action::Erase => "⊟",
            Action::Snapshot => "📷",
            Action::Cut => "⬚",
            Action::InsertImage => "🖼",
            Action::Stamps => "⎆",
            Action::Scale => "⚖",
            Action::Snap => "⌖",
            Action::Undo => "⟲",
            Action::Redo => "⟳",
            Action::Flatten => "📌",
            Action::BringToFront => "⏫",
            Action::BringForward => "🔼",
            Action::SendBackward => "🔽",
            Action::SendToBack => "⏬",
            Action::Group => "🔗",
            Action::Ungroup => "✂",
            Action::Lock => "🔒",
            Action::Properties => "🏷",
            Action::Notify => "✉",
            Action::SetDefault => "★",
            Action::SaveTool => "🛠",
            Action::Renumber => "🔢",
            Action::InsertPage => "➕",
            Action::DuplicatePage => "📄",
            Action::ExtractPages => "📑",
            Action::DeletePage => "🗑",
            Action::RotateClockwise => "↻",
            Action::RotateCounterclockwise => "↺",
            Action::Rotate180 => "⇅",
            Action::RotatePages => "🔃",
            Action::Split => "◫",
            Action::SyncSplit => "⇶",
            Action::Overview => "▦",
            Action::FitWidth => "↔",
            Action::FitPage => "⛶",
            Action::Find => "🔍",
            Action::Export => "📤",
            Action::Dimension => "⟷",
            Action::Breakline => "↯",
            Action::MatchFormat => "⎘",
            Action::TurnClockwise => "↷",
            Action::TurnCounterclockwise => "↶",
            Action::FlipHorizontal => "⇄",
            Action::FlipVertical => "⇵",
            Action::Duplicate => "🗐",
            Action::FitBox => "⊡",
            Action::Delete => "✖",
            Action::Pages => "◧",
            Action::Markups => "☰",
            Action::Review => "✔",
            Action::Open => "🗁",
            Action::New => "🗋",
            Action::ExportEditable => "🖹",
            Action::Commands => "⌨",
            Action::Help => "?",
        }
    }

    /// A short name for the button when the panel shows names.
    pub fn short(self) -> &'static str {
        match self {
            Action::InsertImage => "Insert image",
            Action::Snapshot => "Snapshot",
            Action::Cut => "Cut content",
            Action::Erase => "Erase",
            Action::Breakline => "Break line",
            Action::Flatten => "Flatten",
            Action::InsertPage => "Insert page",
            Action::DuplicatePage => "Duplicate page",
            Action::ExtractPages => "Extract page",
            Action::DeletePage => "Delete page",
            Action::RotateClockwise => "Rotate page right",
            Action::RotateCounterclockwise => "Rotate page left",
            Action::Rotate180 => "Rotate page 180°",
            Action::RotatePages => "Rotate pages…",
            Action::TurnClockwise => "Rotate right",
            Action::TurnCounterclockwise => "Rotate left",
            Action::FlipHorizontal => "Flip across",
            Action::FlipVertical => "Flip up/down",
            Action::Duplicate => "Duplicate",
            Action::Lock => "Lock",
            Action::Properties => "Properties",
            Action::Notify => "Notify",
            Action::SetDefault => "Set as default",
            Action::SaveTool => "Save as tool",
            Action::Renumber => "Renumber",
            Action::FitBox => "Fit box to text",
            Action::BringForward => "Bring forward",
            Action::SendBackward => "Send backward",
            Action::Delete => "Delete",
            Action::Review => "Review",
            Action::Open => "Open",
            Action::New => "New",
            Action::Export => "Export",
            Action::ExportEditable => "Export editable",
            Action::Commands => "Commands",
            Action::Help => "Help",
            Action::Find => "Find",
            Action::Length => "Length",
            Action::Area => "Area",
            Action::Text => "Text box",
            Action::Cloud => "Cloud",
            Action::Split => "Split screen",
            Action::SyncSplit => "Sync split",
            Action::Snap => "Snap",
            // Up to the shortcut in brackets, a comma or a colon.
            _ => {
                let n = self.name();
                let end = [n.find(" ("), n.find(','), n.find(':')].into_iter().flatten().min().unwrap_or(n.len());
                &n[..end]
            }
        }
    }
}

/// Reads the saved list, skipping buttons this version doesn't know (saved by a newer one)
/// rather than losing every preference over them.
pub fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Action>, D::Error> {
    let v: Vec<serde_json::Value> = Deserialize::deserialize(d)?;
    let mut out = Vec::new();
    for a in v.into_iter().filter_map(|x| serde_json::from_value::<Action>(x).ok()) {
        if !out.contains(&a) {
            out.push(a);
        }
    }
    Ok(out)
}

/// `lenient`, for a list that may be left out (`None`: lines where the kind of button changes).
pub fn lenient_some<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<Action>>, D::Error> {
    let v: Option<Vec<serde_json::Value>> = Deserialize::deserialize(d)?;
    Ok(v.map(|v| {
        let mut out = Vec::new();
        for a in v.into_iter().filter_map(|x| serde_json::from_value::<Action>(x).ok()) {
            if !out.contains(&a) {
                out.push(a);
            }
        }
        out
    }))
}

/// A tool panel as a team shares it (`panel.json` in the team folder) and
/// Share… writes it: its buttons in order, and the buttons a line comes
/// before (left out: wherever the kind of button changes).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Panel {
    #[serde(default, deserialize_with = "lenient")]
    pub buttons: Vec<Action>,
    #[serde(default, deserialize_with = "lenient_some", skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<Action>>,
}

/// Whether a line goes before `bar[i]`: before each button in `lines` if
/// they're set, else wherever the kind of button changes.
pub fn line_before(bar: &[Action], lines: Option<&[Action]>, i: usize) -> bool {
    if i == 0 || i >= bar.len() {
        return false;
    }
    match lines {
        Some(l) => l.contains(&bar[i]),
        None => bar[i - 1].part() != bar[i].part(),
    }
}

/// The buttons in `bar` a line comes before, as `line_before` has them.
pub fn lines_of(bar: &[Action], lines: Option<&[Action]>) -> Vec<Action> {
    (1..bar.len()).filter(|i| line_before(bar, lines, *i)).map(|i| bar[i]).collect()
}

/// Where the tool panel sits: along an edge of the window, or floating.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dock {
    #[default]
    Left,
    Right,
    Top,
    Bottom,
    Float,
}

impl Dock {
    /// Buttons run down the panel (docked at a side, or floating).
    pub fn upright(self) -> bool {
        matches!(self, Dock::Left | Dock::Right | Dock::Float)
    }

    pub fn name(self) -> &'static str {
        match self {
            Dock::Left => "Left",
            Dock::Right => "Right",
            Dock::Top => "Top",
            Dock::Bottom => "Bottom",
            Dock::Float => "Floating",
        }
    }

    pub const ALL: [Dock; 5] = [Dock::Left, Dock::Right, Dock::Top, Dock::Bottom, Dock::Float];
}

/// Where a panel dropped at `p` goes: the window edge it's within `reach` of
/// (the nearest, in a corner), else floating there.
pub fn dock_at(window: egui::Rect, p: egui::Pos2, reach: f32) -> Dock {
    let edges = [(p.x - window.min.x, Dock::Left), (window.max.x - p.x, Dock::Right), (p.y - window.min.y, Dock::Top), (window.max.y - p.y, Dock::Bottom)];
    let (d, dock) = edges.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or((f32::INFINITY, Dock::Float));
    if d <= reach { dock } else { Dock::Float }
}

impl Action {
    /// Which part of the panel a button belongs to (a line falls between parts):
    /// tools, markup edits, pages, then view and file.
    pub fn part(self) -> u8 {
        use Action::*;
        match self {
            Select | Callout | Text | Cloud | Rect | Ellipse | Highlight | Arrow | Line | Pen | Polyline | Polygon | Dimension | Breakline | Length | Area | Erase | Snapshot | Cut | InsertImage | Stamps | Scale | Snap => 0,
            Undo | Redo | Flatten | BringToFront | BringForward | SendBackward | SendToBack | Group | Ungroup | Lock | Properties | Notify | SetDefault | SaveTool | Renumber | MatchFormat | TurnClockwise | TurnCounterclockwise | FlipHorizontal | FlipVertical | Duplicate | FitBox | Delete => 1,
            InsertPage | DuplicatePage | ExtractPages | DeletePage | RotateClockwise | RotateCounterclockwise | Rotate180 | RotatePages => 2,
            _ => 3,
        }
    }

    /// Other words someone might look for it by (the command finder searches these too).
    pub fn keywords(self) -> &'static str {
        use Action::*;
        match self {
            Select => "pick choose arrow pointer move",
            Callout => "note leader comment",
            Text => "note type words label",
            Cloud => "revision bubble",
            Rect => "box square",
            Ellipse => "circle oval",
            Highlight => "marker highlighter text",
            Pen => "freehand ink draw sketch",
            Polyline => "lines path",
            Polygon => "shape outline",
            Dimension => "nts not to scale typed",
            Breakline => "break cut short hide crop detail continues",
            Length => "distance measure",
            Area => "square feet measure",
            Erase => "white out remove sheet",
            Snapshot => "copy picture clipboard crop",
            Cut => "cut move relocate content drawing area erase paste clipboard",
            InsertImage => "photo picture png jpeg",
            Stamps => "seal signature date tools chest saved typical",
            Scale => "calibrate measure units",
            Flatten => "burn",
            BringToFront | BringForward | SendBackward | SendToBack => "layer order stack arrange over under above below raise lower",
            MatchFormat => "format painter copy style look",
            TurnClockwise | TurnCounterclockwise => "rotate turn markups",
            FlipHorizontal | FlipVertical => "mirror flip markups",
            Duplicate => "copy clone",
            Lock => "unlock protect freeze pin fix keep",
            SetDefault => "default style look remember keep save tool properties configuration preset",
            SaveTool => "tool chest typical detail note reuse favorite save library preset group place",
            Renumber => "count sequence number takeoff tally order label marks",
            Notify => "email mail send tell team tag mention slack comments replies summary assigned",
            Properties => "info details subject comment description note author who date created modified changed inspector panel",
            FitBox => "shrink tight size note text box callout",
            Delete => "remove erase markups",
            DuplicatePage => "page sheet copy clone repeat",
            ExtractPages => "page sheet save split pull out separate export",
            RotatePages => "page sheet range odd even all scan landscape portrait turn",
            InsertPage | DeletePage | RotateClockwise | RotateCounterclockwise | Rotate180 => "page sheet",
            Split => "side by side compare two",
            SyncSplit => "split screen sync synchronize link lock scroll together compare revisions issues same page view zoom",
            Snap => "snap content endpoint corner osnap catch magnet measure accurate",
            Overview => "all pages grid",
            Pages => "thumbnails sidebar",
            Markups => "list comments",
            Review => "agents proposals accept",
            New => "template blank sketch",
            Export | ExportEditable => "save pdf bluebeam revu acrobat",
            Commands => "palette search",
            Help => "help guide manual how shortcuts keys settings preferences",
            _ => "",
        }
    }

    /// How well `query` names it: every word must start a word of its name or keywords
    /// (or appear in them); more and earlier name matches rank higher. None: no match.
    pub fn score(self, query: &str) -> Option<u32> {
        let name = self.name().to_lowercase();
        let keys = self.keywords();
        let mut score = 0;
        for w in query.to_lowercase().split_whitespace() {
            let starts = |s: &str| s.split(|c: char| !c.is_alphanumeric()).any(|x| x.starts_with(w));
            score += if starts(&name) {
                3
            } else if starts(keys) {
                2
            } else if name.contains(w) || keys.contains(w) {
                1
            } else {
                return None;
            };
        }
        Some(score)
    }
}

/// Actions matching `query`, best first (all of them for an empty query, in the panel's order).
pub fn find(query: &str) -> Vec<Action> {
    let mut hits: Vec<(u32, usize, Action)> = Action::ALL.iter().enumerate().filter_map(|(i, a)| a.score(query).map(|s| (s, i, *a))).collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|h| h.2).collect()
}

/// A starting set for someone who turns the panel on without picking.
pub const STARTER: [Action; 18] = [
    Action::Select,
    Action::Callout,
    Action::Text,
    Action::Cloud,
    Action::Rect,
    Action::Ellipse,
    Action::Highlight,
    Action::Arrow,
    Action::Pen,
    Action::Dimension,
    Action::Length,
    Action::Area,
    Action::Stamps,
    Action::Undo,
    Action::Redo,
    Action::MatchFormat,
    Action::InsertPage,
    Action::Export,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_go_where_placed_or_between_kinds() {
        let bar = [Action::Select, Action::Pen, Action::Undo, Action::Redo];
        assert_eq!(lines_of(&bar, None), vec![Action::Undo], "between tools and actions");
        assert_eq!(lines_of(&bar, Some(&[Action::Pen, Action::Select])), vec![Action::Pen], "never before the first");
        assert!(lines_of(&bar, Some(&[])).is_empty());
        // A shared panel: unknown buttons skipped; lines left out mean by kind.
        let p: Panel = serde_json::from_str(r#"{"buttons":["pen","warp","undo"],"lines":["undo","warp"]}"#).unwrap();
        assert_eq!(p, Panel { buttons: vec![Action::Pen, Action::Undo], lines: Some(vec![Action::Undo]) });
        let p: Panel = serde_json::from_str(r#"{"buttons":["pen"]}"#).unwrap();
        assert_eq!(p.lines, None);
        assert_eq!(serde_json::to_string(&p).unwrap(), r#"{"buttons":["pen"]}"#);
    }

    #[test]
    fn every_action_is_listed_once_and_saves_by_name() {
        let mut seen = std::collections::HashSet::new();
        assert!(Action::ALL.iter().all(|a| seen.insert(*a)));
        let mut icons = std::collections::HashSet::new();
        assert!(Action::ALL.iter().all(|a| icons.insert(a.icon())), "each icon tells its command apart");
        assert_eq!(serde_json::to_value(Action::RotateCounterclockwise).unwrap(), "rotate_counterclockwise");
        assert!(Action::ALL.iter().all(|a| !a.icon().is_empty() && !a.name().is_empty()));
        assert_eq!(Action::Pen.short(), "Pen");
        assert_eq!(Action::MatchFormat.short(), "Match format");
        assert_eq!(Action::Dimension.short(), "Dimension");
        assert_eq!(Action::InsertPage.short(), "Insert page");
        assert!(Action::ALL.iter().all(|a| a.short().len() <= 20), "names fit a narrow panel");
    }

    #[test]
    fn every_icon_is_in_a_bundled_font() {
        use skrifa::MetadataProvider;
        let mut faces: Vec<Vec<u8>> = egui::FontDefinitions::default().font_data.values().map(|d| (*d.font).as_ref().to_vec()).collect();
        faces.push(include_bytes!("../assets/fonts/Montserrat-Regular.ttf").to_vec());
        let has = |c: char| faces.iter().any(|f| skrifa::FontRef::new(f).is_ok_and(|f| f.charmap().map(c).is_some()));
        let missing: Vec<(Action, char)> = Action::ALL.iter().flat_map(|a| a.icon().chars().filter(|c| !has(*c)).map(move |c| (*a, c))).collect();
        assert!(missing.is_empty(), "drawn as boxes: {missing:?}");
    }

    #[test]
    fn dropping_near_an_edge_docks_there() {
        let w = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0));
        assert_eq!(dock_at(w, egui::pos2(10.0, 400.0), 60.0), Dock::Left);
        assert_eq!(dock_at(w, egui::pos2(990.0, 400.0), 60.0), Dock::Right);
        assert_eq!(dock_at(w, egui::pos2(500.0, 20.0), 60.0), Dock::Top);
        assert_eq!(dock_at(w, egui::pos2(500.0, 790.0), 60.0), Dock::Bottom);
        assert_eq!(dock_at(w, egui::pos2(500.0, 400.0), 60.0), Dock::Float);
        // In a corner, the nearer edge.
        assert_eq!(dock_at(w, egui::pos2(30.0, 10.0), 60.0), Dock::Top);
    }

    #[test]
    fn commands_are_found_by_name_or_other_words() {
        assert_eq!(find("match")[0], Action::MatchFormat);
        assert_eq!(find("format painter")[0], Action::MatchFormat);
        assert_eq!(find("nts")[0], Action::Dimension);
        assert_eq!(find("ellipse")[0], Action::Ellipse);
        assert!(find("circle").contains(&Action::Ellipse));
        assert!(find("rotate").starts_with(&[Action::RotateClockwise]) || find("rotate").contains(&Action::TurnClockwise));
        assert!(find("xyzzy").is_empty());
        assert_eq!(find("").len(), Action::ALL.len());
    }

    #[test]
    fn old_prefs_keep_their_bar_new_ones_start_without() {
        let old: crate::sidecar::Prefs = serde_json::from_str(r#"{"toolbar":["pen"]}"#).unwrap();
        let old = old.settled();
        assert_eq!((old.tool_panel, old.tool_dock), (Some(true), Dock::Top));
        let none: crate::sidecar::Prefs = serde_json::from_str(r#"{"toolbar":[]}"#).unwrap();
        assert_eq!(none.settled().tool_panel, Some(false));
        assert_eq!(crate::sidecar::Prefs::default().settled().tool_panel, Some(false));
        // Set since 2.3: kept as it is.
        let set: crate::sidecar::Prefs = serde_json::from_str(r#"{"toolbar":["pen"],"tool_panel":false,"tool_dock":"right"}"#).unwrap();
        let set = set.settled();
        assert_eq!((set.tool_panel, set.tool_dock), (Some(false), Dock::Right));
    }

    #[test]
    fn unknown_buttons_are_skipped_not_fatal() {
        let p: crate::sidecar::Prefs = serde_json::from_str(r#"{"toolbar":["pen","teleport","pen","delete_page"],"show_sidebar":false}"#).unwrap();
        assert_eq!(p.toolbar, vec![Action::Pen, Action::DeletePage]);
        assert!(!p.show_sidebar);
    }
}

