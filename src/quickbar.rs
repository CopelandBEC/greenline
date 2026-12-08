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
    InsertImage,
    Stamps,
    Scale,
    Undo,
    Redo,
    Flatten,
    BringToFront,
    SendToBack,
    Group,
    Ungroup,
    InsertPage,
    DeletePage,
    RotateClockwise,
    RotateCounterclockwise,
    Rotate180,
    Split,
    Overview,
    FitWidth,
    FitPage,
    Find,
    Export,
}

impl Action {
    /// Every action, in the order the picker lists them (tools, markups, pages, view).
    pub const ALL: [Action; 37] = [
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
        Action::Length,
        Action::Area,
        Action::Erase,
        Action::Snapshot,
        Action::InsertImage,
        Action::Stamps,
        Action::Scale,
        Action::Undo,
        Action::Redo,
        Action::Flatten,
        Action::BringToFront,
        Action::SendToBack,
        Action::Group,
        Action::Ungroup,
        Action::InsertPage,
        Action::DeletePage,
        Action::RotateClockwise,
        Action::RotateCounterclockwise,
        Action::Rotate180,
        Action::Split,
        Action::Overview,
        Action::FitWidth,
        Action::FitPage,
        Action::Find,
        Action::Export,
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
            Action::InsertImage => "Insert image (Shift+I)",
            Action::Stamps => "Stamps (I)",
            Action::Scale => "Scale (U)",
            Action::Undo => "Undo (Ctrl+Z)",
            Action::Redo => "Redo (Ctrl+Y)",
            Action::Flatten => "Flatten the selected markups",
            Action::BringToFront => "Bring to front (Ctrl+Shift+])",
            Action::SendToBack => "Send to back (Ctrl+Shift+[)",
            Action::Group => "Group (Ctrl+G)",
            Action::Ungroup => "Ungroup (Ctrl+Shift+G)",
            Action::InsertPage => "Insert a blank page after this one",
            Action::DeletePage => "Delete this page",
            Action::RotateClockwise => "Rotate this page 90° clockwise",
            Action::RotateCounterclockwise => "Rotate this page 90° counterclockwise",
            Action::Rotate180 => "Rotate this page 180°",
            Action::Split => "Split screen (\\)",
            Action::Overview => "Overview (O)",
            Action::FitWidth => "Fit width (W)",
            Action::FitPage => "Fit page (F)",
            Action::Find => "Find text (Ctrl+F)",
            Action::Export => "Export flattened PDF (Ctrl+E)",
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
            Action::InsertImage => "🖼",
            Action::Stamps => "⎆",
            Action::Scale => "⚖",
            Action::Undo => "⟲",
            Action::Redo => "⟳",
            Action::Flatten => "📌",
            Action::BringToFront => "⏫",
            Action::SendToBack => "⏬",
            Action::Group => "🔗",
            Action::Ungroup => "✂",
            Action::InsertPage => "➕",
            Action::DeletePage => "🗑",
            Action::RotateClockwise => "↻",
            Action::RotateCounterclockwise => "↺",
            Action::Rotate180 => "⇅",
            Action::Split => "◫",
            Action::Overview => "▦",
            Action::FitWidth => "↔",
            Action::FitPage => "⛶",
            Action::Find => "🔍",
            Action::Export => "📤",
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

/// A starting set for someone who turns the bar on without picking.
pub const STARTER: [Action; 12] = [
    Action::Select,
    Action::Callout,
    Action::Cloud,
    Action::Rect,
    Action::Highlight,
    Action::Pen,
    Action::Length,
    Action::Undo,
    Action::Redo,
    Action::InsertPage,
    Action::DeletePage,
    Action::RotateClockwise,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_is_listed_once_and_saves_by_name() {
        let mut seen = std::collections::HashSet::new();
        assert!(Action::ALL.iter().all(|a| seen.insert(*a)));
        assert_eq!(serde_json::to_value(Action::RotateCounterclockwise).unwrap(), "rotate_counterclockwise");
        assert!(Action::ALL.iter().all(|a| !a.icon().is_empty() && !a.name().is_empty()));
    }

    #[test]
    fn unknown_buttons_are_skipped_not_fatal() {
        let p: crate::sidecar::Prefs = serde_json::from_str(r#"{"toolbar":["pen","teleport","pen","delete_page"],"show_sidebar":false}"#).unwrap();
        assert_eq!(p.toolbar, vec![Action::Pen, Action::DeletePage]);
        assert!(!p.show_sidebar);
    }
}
