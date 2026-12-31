//! The help guide (F1): what Greenline does, a page a topic, each a few
//! plain sentences and then its keys, with a search across them all.
//! Settings have a page of their own there, drawn by the app.
//!
//! Every command the command finder lists with a key (`quickbar::Action`)
//! shows that key here too (`every_shortcut_is_in_the_guide`).

use egui::{Color32, RichText, Ui};

/// A topic: its title, a few paragraphs, and its keys.
pub struct Section {
    pub title: &'static str,
    pub intro: &'static [&'static str],
    pub rows: &'static [Row],
}

/// Keys (each a key, a chord or a gesture, alternatives to each other or
/// one each for the things `what` lists in turn) and what they do.
pub struct Row {
    pub keys: &'static [&'static str],
    pub what: &'static str,
}

const fn row(keys: &'static [&'static str], what: &'static str) -> Row {
    Row { keys, what }
}

pub const SECTIONS: &[Section] = &[
    Section {
        title: "Getting started",
        intro: &[
            "Open a PDF with Ctrl+O, or drop it on the window. Each PDF opens in a tab of its own.",
            "Your markups save as you go, in Greenline's own folder. The PDF itself is never changed: to give someone your markups, export a copy (see Exporting).",
            "Pick a tool by its letter, from the tool menu, or from the tool panel. Esc or V goes back to selecting. Can't remember a key? Ctrl+K finds any command from a few letters of its name, and shows its key.",
        ],
        rows: &[
            row(&["Ctrl+O"], "Open a PDF"),
            row(&["Ctrl+N"], "New document: blank pages, or a copy of a template (yours, or the team folder's)"),
            row(&["Ctrl+K"], "Find a command: type a few letters, press Enter"),
            row(&["Ctrl+Shift+T"], "Tool panel: buttons you pick, lines where you like (Panels ⏷ ▸ Customize tool panel…; or the team's). Drag its grip to an edge, or leave it floating"),
            row(&["Ctrl+Z", "Ctrl+Y"], "Undo / redo (Ctrl+Shift+Z redoes too)"),
            row(&["F1"], "This help. Its Settings page changes any command's key (Keyboard shortcuts): click the key, press the new one"),
        ],
    },
    Section {
        title: "Drawing",
        intro: &[
            "Press a tool's key, then drag on the sheet. Hold Shift to keep lines straight (across, up and down, or at 45°) and boxes square.",
            "The new markup takes the current color, line and fill (see Color, line and fill). Esc finishes, and goes back to selecting.",
        ],
        rows: &[
            row(&["C"], "Callout: press on what it points to, then drag to where the note goes. A click makes a quick note"),
            row(&["T"], "Text box: click, or drag for its width"),
            row(&["K", "R", "B"], "Revision cloud / rectangle / ellipse (Shift: square or circle)"),
            row(&["H"], "Highlight: drag from one word to another and each line between is highlighted. Alt+drag draws a plain box"),
            row(&["A", "L", "P"], "Arrow / line / pen"),
            row(&["N", "Shift+N"], "Polyline / polygon: click the corners, then double-click or Enter. Click the first point again to close it"),
            row(&["Shift+L"], "Break line: drag across the drawing, then click on the side to hide. The sheet past it is erased, and goes with the line"),
            row(&["Shift+E", "Shift+S", "Shift+X"], "Erase part of the sheet / snapshot it to the clipboard / cut it to paste elsewhere: drag a box, or click out an outline"),
            row(&["Shift+I"], "Insert a photo or sketch (PNG or JPEG). One dropped on a sheet is placed there"),
            row(&["I"], "Tools & stamps: tools you've saved (right-click markups, Save as tool; Ctrl+K finds them by name), seals and signatures"),
            row(&["Q"], "Match format: select a markup, press Q, then click or box other markups to give them its look"),
            row(&["Ctrl+K"], "Count: right-click a tool ▸ Count… to number each mark it places (a note's {n} too); the status bar totals them. Renumber puts them in reading order"),
        ],
    },
    Section {
        title: "Selecting and editing",
        intro: &[
            "With Select (V or Esc), drag a markup to move it or its handles to resize it. Double-click it, or press Enter, to edit its text.",
            "Right-click a markup for the rest: cut and copy, stack order, grouping, and flatten, which makes it part of the sheet (drawn under the others, and erasable).",
            "Arrange ⏷ in the toolbar lines up the selected markups' edges or middles, or centers them on the page.",
        ],
        rows: &[
            row(&["Ctrl+click", "Shift+click"], "Add to or take from the selection (in the markup list too)"),
            row(&["Drag right", "Drag left", "Alt+drag"], "Select the markups wholly inside a box / every markup a box touches / those inside a loop you draw (Ctrl or Shift adds)"),
            row(&["Ctrl+A"], "Select all on the page"),
            row(&["Del", "Ctrl+D"], "Delete / duplicate"),
            row(&["Ctrl+C", "Ctrl+X", "Ctrl+V"], "Copy / cut / paste, where the pointer is (into another tab too). Text or a picture copied from another program pastes as a note or an image"),
            row(&["Ctrl+Shift+V"], "Paste in place: where they were copied from, on the page under the pointer"),
            row(&["Arrows"], "Nudge the selection 1 pixel at this zoom (Shift: 10)"),
            row(&["Ctrl+G", "Ctrl+Shift+G"], "Group / ungroup. Alt+click picks one piece of a group"),
            row(&["Alt+Enter", "Ctrl+L"], "Properties: subject, comment, author, dates and replies (Pin keeps them at the side) / lock or unlock: selectable, not changeable"),
            row(&["Ctrl+R", "Ctrl+Shift+R"], "Rotate 90° clockwise / counterclockwise"),
            row(&["Ctrl+Shift+H", "Ctrl+Shift+J"], "Flip horizontally / vertically"),
            row(&["Ctrl+]", "Ctrl+["], "Bring forward / send backward"),
            row(&["Ctrl+Shift+]", "Ctrl+Shift+["], "Bring to front / send to back"),
            row(&["Ctrl+click"], "With a callout selected: another leader, its arrowhead at the click. With a polyline or polygon: a corner on a side (on a corner, takes it away)"),
        ],
    },
    Section {
        title: "Text",
        intro: &[
            "Double-click a note (or select it and press Enter) to type in it. Esc or Ctrl+Enter finishes.",
            "Drag any side or corner of a note to size its box. Left ⏷ in the toolbar sets its alignment: left, center or right, and top, middle or bottom. ⏷ ▸ Fit text to box sizes the text to fill it.",
            "Misspelled words are underlined as you type; right-click one for suggestions.",
        ],
        rows: &[
            row(&["Ctrl+B", "Ctrl+I", "Ctrl+U"], "Bold / italic / underline: the words selected while typing, or else the selected notes"),
            row(&["{", "}"], "Smaller / bigger text (4–72 pt; type any size in the toolbar)"),
            row(&["Esc", "Ctrl+Enter"], "Finish typing"),
            row(&["Alt+Z"], "Fit box to text: the selected notes' boxes drawn tight around their text"),
            row(&["@", "Ctrl+K"], "In a reply, tag someone on the team's staff list (Enter takes the first) / Notify: what's new in the replies, for those tagged, to email or paste"),
        ],
    },
    Section {
        title: "Color, line and fill",
        intro: &[
            "The toolbar's color, width, line and fill set the look of what you draw next, and change the selected markups at once.",
            "Line types and hatches come from Bluebeam's own files: import .blx and .bhx files from the line and fill menus, or point Settings at your team folder, whose Patterns folder holds the firm's.",
        ],
        rows: &[
            row(&["1–6"], "Color"),
            row(&["[", "]"], "Thinner / thicker line"),
            row(&["Fill swatch"], "Beside the colors: fill color, opacity and hatch"),
            row(&["Line sample"], "Beside the width: dashed, dotted, or a line type from the library"),
            row(&["Arrow sample"], "Beside the line type: how arrows and callouts end (arrow, open arrow, dot, dash, slash or none)"),
            row(&["Set as default"], "On a markup's right-click menu: new ones of its kind look like it, after a restart too (Forget default lets that go)"),
        ],
    },
    Section {
        title: "Pages and views",
        intro: &[
            "Drag a thumbnail (in the sidebar or the overview) to move its page. Right-click one to insert pages (blank, or from another PDF), duplicate it with its markups, extract it to a PDF of its own, rotate or delete it (Rotate pages… turns a range, or only its odd or even pages), or open it in a new tab or the other side of a split screen.",
            "Moving or deleting pages never touches the PDF: it's how Greenline shows and exports it.",
        ],
        rows: &[
            row(&["Wheel", "Ctrl+wheel"], "Scroll / zoom at the pointer (Settings can swap them, as in Revu, set the wheel's speed and how documents open)"),
            row(&["Space+drag", "Middle drag"], "Pan (right-drag too)"),
            row(&["PgUp", "PgDn"], "Previous / next page (← → Home End too)"),
            row(&["W", "F", "G"], "Fit width / fit page / go to page"),
            row(&["Z"], "Zoom to the selected markups"),
            row(&["S", "O", "M"], "Page thumbnails / overview of all pages / markup list (filter it: author:sean page:4 has:reply; ⏷ sorts it and adds details)"),
            row(&["Ctrl+F"], "Find text: Enter or F3 for the next, Shift+Enter or Shift+F3 the previous"),
            row(&["\\"], "Split screen: two places side by side. Click a side to work in it; pick or drag a tab onto it to show another document there"),
            row(&["Right-click the bar"], "Over a split screen: scroll the sides together, to the same page or the same place and zoom (to compare two issues of a set)"),
            row(&["Ctrl+Tab", "Ctrl+W"], "Next tab (with Shift, the previous) / close the tab"),
            row(&["Zoom %"], "In the status bar: fit width, fit page, actual size and preset zooms"),
            row(&["In the overview"], "Arrows move, Enter opens, Ctrl+wheel resizes, O or Esc closes. Ctrl+ or Shift+click picks pages to drag or delete together"),
        ],
    },
    Section {
        title: "Measuring",
        intro: &[
            "Set the sheet's scale first with U: pick one, use one written on the sheet, or calibrate against a known length. A detail drawn at another scale gets a region of its own.",
            "Measurements keep their scale's units, and measure again when you move their points.",
        ],
        rows: &[
            row(&["U"], "Scale"),
            row(&["D", "E"], "Measure length / area: click the points, then double-click or Enter (drag: one segment / a rectangle)"),
            row(&["Shift+D"], "Dimension, not to scale: drag its two ends, then type its value"),
            row(&["F8"], "Snap on or off: measurements, lines and points dragged by a handle catch line ends and markup corners near the pointer (a square shows where; Shift skips it)"),
        ],
    },
    Section {
        title: "Exporting and Bluebeam",
        intro: &[
            "A flattened export draws your markups into a copy of the PDF, the same for anyone who opens it. What you erased or cut is gone from it for good.",
            "An editable export keeps them as comments, with your name on them (set it in Settings), which Bluebeam Revu and Acrobat can move and edit. Open that file in Greenline again and what was changed there comes back as Greenline markups.",
            "In an editable export, what you erased is only covered. Send a flattened one when it mustn't be found.",
        ],
        rows: &[
            row(&["Ctrl+E"], "Export a flattened PDF next to the original (Ctrl+Shift+E to choose where)"),
            row(&["Ctrl+Alt+E"], "Export an editable PDF"),
        ],
    },
    Section {
        title: "Agents",
        intro: &[
            "Agents (scripts and AI assistants using greenline-cli) can read drawings and propose markups. They never change yours: each batch waits for you to review.",
        ],
        rows: &[row(&["Y"], "Review proposals: accept or reject each, or a whole batch")],
    },
];

/// Words that find the Settings page.
pub const SETTINGS_WORDS: &str = "settings name author appearance theme dark light pattern library folder team folder shared drive stamps seals words line types hatches spelling templates data autosave";

/// Which page the guide shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Page {
    #[default]
    Start,
    Topic(usize),
    Settings,
}

impl Page {
    fn section(self) -> Option<&'static Section> {
        match self {
            Page::Start => SECTIONS.first(),
            Page::Topic(i) => SECTIONS.get(i),
            Page::Settings => None,
        }
    }
}

/// The topic list down the side.
pub fn nav(ui: &mut Ui, page: &mut Page, query: &mut String) {
    for (i, s) in SECTIONS.iter().enumerate() {
        let here = if i == 0 { Page::Start } else { Page::Topic(i) };
        if ui.selectable_label(*page == here && query.is_empty(), s.title).clicked() {
            *page = here;
            query.clear();
        }
    }
    ui.add_space(8.0);
    ui.separator();
    if ui.selectable_label(*page == Page::Settings && query.is_empty(), "⚙ Settings").clicked() {
        *page = Page::Settings;
        query.clear();
    }
}

/// The page shown, or what matches `query` (whichever page is chosen; its
/// link to Settings shows them, the search cleared). Returns whether the app
/// should draw Settings below.
/// `keys`: the keys changed in Settings (`Prefs::keys`), shown in place of those they replaced.
pub fn page(ui: &mut Ui, page: &mut Page, query: &mut String, keys: &std::collections::BTreeMap<String, String>) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        match page.section() {
            Some(s) => section(ui, s, &s.intro.iter().copied().collect::<Vec<_>>(), &s.rows.iter().collect::<Vec<_>>(), keys),
            None => return true,
        }
        return false;
    }
    let found = search(&q);
    for (s, paragraphs, rows) in &found {
        section(ui, s, paragraphs, rows, keys);
        ui.add_space(10.0);
    }
    let any = !found.is_empty();
    let settings = SETTINGS_WORDS.split(' ').any(|w| w.contains(&q) || q.contains(w));
    if !any && !settings {
        ui.weak(format!("Nothing in the help matches “{}”. Try another word, or Ctrl+K to find a command.", query.trim()));
    }
    if settings {
        if any {
            ui.add_space(6.0);
        }
        heading(ui, "Settings");
        if ui.link("Show the settings").clicked() {
            *page = Page::Settings;
            query.clear();
        }
    }
    false
}

/// What a search (`q`, lowercase) finds: each topic with something that
/// matches, and its paragraphs and rows that do (all of them, if its title does).
pub fn search(q: &str) -> Vec<(&'static Section, Vec<&'static str>, Vec<&'static Row>)> {
    let found = |t: &str| t.to_lowercase().contains(q);
    SECTIONS
        .iter()
        .filter_map(|s| {
            let title = found(s.title);
            let paragraphs: Vec<&str> = s.intro.iter().copied().filter(|p| title || found(p)).collect();
            let rows: Vec<&Row> = s.rows.iter().filter(|r| title || found(r.what) || r.keys.iter().any(|k| found(k))).collect();
            (!paragraphs.is_empty() || !rows.is_empty()).then_some((s, paragraphs, rows))
        })
        .collect()
}

fn heading(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).size(20.0).strong().color(crate::theme::accent(ui.visuals())));
    ui.add_space(4.0);
}

/// A topic: its title, and the paragraphs and keys shown (all of them, or
/// those a search found).
fn section(ui: &mut Ui, s: &Section, paragraphs: &[&str], rows: &[&Row], keys: &std::collections::BTreeMap<String, String>) {
    heading(ui, s.title);
    let width = ui.available_width().min(620.0);
    for p in paragraphs {
        ui.scope(|ui| {
            ui.set_max_width(width);
            ui.label(*p);
        });
        ui.add_space(6.0);
    }
    if rows.is_empty() {
        return;
    }
    ui.add_space(6.0);
    let keys_w = 190.0;
    for (n, r) in rows.iter().enumerate() {
        let fill = if n % 2 == 0 { ui.visuals().faint_bg_color } else { Color32::TRANSPARENT };
        egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(6, 4)).corner_radius(4.0).show(ui, |ui| {
            // (Inside its margins: the row is `width` across, those included.)
            let width = width - 12.0;
            ui.set_width(width);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(egui::vec2(keys_w, 0.0), egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true), |ui| {
                    ui.set_width(keys_w);
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for (i, k) in r.keys.iter().enumerate() {
                        if i > 0 {
                            ui.weak("/");
                        }
                        match crate::keys::shown(keys, k) {
                            Some(now) if now.is_empty() => {
                                ui.weak("(no key)");
                            }
                            Some(now) => chip(ui, &now),
                            None => chip(ui, k),
                        }
                    }
                });
                ui.vertical(|ui| {
                    ui.set_width((width - keys_w - 16.0).max(120.0));
                    ui.label(r.what);
                });
            });
        });
    }
}

/// A key, chord or gesture, drawn as a key cap.
fn chip(ui: &mut Ui, k: &str) {
    let v = ui.visuals();
    let (fill, stroke) = (v.widgets.inactive.weak_bg_fill, v.widgets.noninteractive.bg_stroke);
    egui::Frame::new().fill(fill).stroke(stroke).corner_radius(4.0).inner_margin(egui::Margin::symmetric(5, 1)).show(ui, |ui| {
        ui.add(egui::Label::new(RichText::new(k).size(12.5)).wrap_mode(egui::TextWrapMode::Extend));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quickbar::Action;

    /// The key each command shows in the command finder is in the guide too.
    #[test]
    fn every_shortcut_is_in_the_guide() {
        let mut keys: Vec<String> = SECTIONS.iter().flat_map(|s| s.rows).flat_map(|r| r.keys.iter().map(|k| k.to_string())).collect();
        // A row's words name keys too ("(Ctrl+Shift+Z redoes too)").
        let words: String = SECTIONS.iter().flat_map(|s| s.rows).map(|r| r.what).chain(SECTIONS.iter().flat_map(|s| s.intro.iter().copied())).collect::<Vec<_>>().join(" ");
        keys.push(words);
        for a in Action::ALL {
            let name = a.name();
            let Some(key) = name.rsplit_once('(').and_then(|(_, k)| k.strip_suffix(')')) else { continue };
            assert!(keys.iter().any(|k| k == key || k.contains(key)), "{name}: {key} isn't in the help");
        }
    }

    /// A search shows what matches, paragraphs and keys alike: "scale"
    /// finds the Scale key and the paragraph on setting one.
    #[test]
    fn a_search_finds_paragraphs_and_keys() {
        let found = search("scale");
        let (_, paragraphs, rows) = found.iter().find(|(s, ..)| s.title == "Measuring").unwrap();
        assert!(paragraphs.iter().any(|p| p.contains("calibrate")) && rows.iter().any(|r| r.keys == ["U"]));
        // A title found shows its whole topic.
        let found = search("text");
        let (s, paragraphs, rows) = found.iter().find(|(s, ..)| s.title == "Text").unwrap();
        assert_eq!((paragraphs.len(), rows.len()), (s.intro.len(), s.rows.len()));
        assert!(search("zzz").is_empty());
    }

    /// Every topic is short enough to take in: a few paragraphs, a screenful of keys.
    #[test]
    fn topics_stay_short() {
        for s in SECTIONS {
            assert!(s.intro.len() <= 3 && s.rows.len() <= 14, "{}", s.title);
            for r in s.rows {
                assert!(r.what.len() <= 160, "{}: {}", s.title, r.what);
            }
        }
    }
}
