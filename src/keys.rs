//! Keyboard shortcuts one can change (Settings ▸ Keyboard shortcuts): each
//! command's key, as its name gives it (`quickbar::Action::name`, "Lock
//! (Ctrl+L)"), unless `Prefs::keys` gives it another or none. The app
//! answers a changed key by running its command, and lets the key it
//! replaced do nothing (`App::remap_keys`), before its own keys are read.

use crate::quickbar::Action;
use egui::{Key, Modifiers};
use std::collections::BTreeMap;

/// A key with the modifiers held for it (Ctrl is Cmd on a Mac).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Chord {
    /// Reads "Ctrl+Shift+G", "Del", "F8", "[" or "\\".
    pub fn parse(s: &str) -> Option<Chord> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        let mut c = Chord { key: Key::A, ctrl: false, shift: false, alt: false };
        let mut parts: Vec<&str> = s.split('+').collect();
        // "Ctrl++" ends in an empty part: the key is "+".
        let last = if s.ends_with("++") || s == "+" {
            parts.retain(|p| !p.is_empty());
            "+"
        } else {
            parts.pop()?
        };
        for p in parts {
            match p.to_ascii_lowercase().as_str() {
                "ctrl" | "cmd" | "command" => c.ctrl = true,
                "shift" => c.shift = true,
                "alt" | "option" => c.alt = true,
                _ => return None,
            }
        }
        c.key = match last {
            "Del" | "Delete" => Key::Delete,
            "Esc" => Key::Escape,
            "\\" => Key::Backslash,
            "[" => Key::OpenBracket,
            "]" => Key::CloseBracket,
            "+" => Key::Plus,
            "-" => Key::Minus,
            "=" => Key::Equals,
            "?" => Key::Questionmark,
            k => Key::from_name(k)?,
        };
        Some(c)
    }

    /// As the guide and the command finder show it.
    pub fn text(&self) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                s.push_str(name);
            }
        }
        s.push_str(match self.key {
            Key::Delete => "Del",
            Key::Escape => "Esc",
            Key::Backslash => "\\",
            Key::OpenBracket => "[",
            Key::CloseBracket => "]",
            Key::Plus => "+",
            Key::Minus => "-",
            Key::Equals => "=",
            Key::Questionmark => "?",
            k => k.name(),
        });
        s
    }

    /// The chord of a key pressed with `m` held.
    pub fn of(key: Key, m: Modifiers) -> Chord {
        Chord { key: same_key(key), ctrl: m.command || m.ctrl, shift: m.shift, alt: m.alt }
    }
}

/// Keys that are one key on the keyboard: `{` is Shift+`[`.
fn same_key(k: Key) -> Key {
    match k {
        Key::OpenCurlyBracket => Key::OpenBracket,
        Key::CloseCurlyBracket => Key::CloseBracket,
        k => k,
    }
}

/// The key a command has as it comes: the one its name gives.
pub fn default_chord(a: Action) -> Option<Chord> {
    let name = a.name();
    let (_, k) = name.rsplit_once(" (")?;
    Chord::parse(k.strip_suffix(')')?)
}

/// A command's name without its key.
pub fn plain_name(a: Action) -> &'static str {
    let name = a.name();
    match name.rsplit_once(" (") {
        Some((n, k)) if k.ends_with(')') && default_chord(a).is_some() => n,
        _ => name,
    }
}

/// How a command is stored in `Prefs::keys`.
pub fn id(a: Action) -> String {
    format!("{a:?}")
}

/// A command's key now: the one set for it (none, if set to none), else its own.
pub fn chord(keys: &BTreeMap<String, String>, a: Action) -> Option<Chord> {
    match keys.get(&id(a)) {
        Some(set) => Chord::parse(set),
        None => default_chord(a),
    }
}

/// What a key the guide names (as a command's name gives it) is now: the
/// key its command was given instead ("" for none), if it was changed.
pub fn shown(keys: &BTreeMap<String, String>, default: &str) -> Option<String> {
    if keys.is_empty() {
        return None;
    }
    let d = Chord::parse(default)?;
    let a = Action::ALL.into_iter().find(|a| default_chord(*a) == Some(d) && keys.contains_key(&id(*a)))?;
    Some(chord(keys, a).map(|c| c.text()).unwrap_or_default())
}

/// Keys Greenline keeps for what isn't a command (moving about, typing,
/// colors, tabs, the clipboard), which no command can take, and what they do.
pub fn kept(c: Chord) -> Option<&'static str> {
    let bare = !c.ctrl && !c.alt;
    Some(match c.key {
        Key::Escape => "Esc (cancel)",
        // The keyboard's own: locks, media, volume, browser and power keys.
        Key::CapsLock | Key::NumLock | Key::ScrollLock | Key::PrintScreen | Key::Pause | Key::Fn | Key::Menu | Key::Help | Key::Clear | Key::Eject | Key::Power | Key::Sleep | Key::AudioVolumeDown | Key::AudioVolumeMute | Key::AudioVolumeUp | Key::MediaPlayPause | Key::MediaStop | Key::MediaTrackNext | Key::MediaTrackPrevious | Key::BrowserBack | Key::BrowserFavorites | Key::BrowserForward | Key::BrowserHome | Key::BrowserRefresh | Key::BrowserSearch | Key::BrowserStop | Key::LaunchApp1 | Key::LaunchApp2 | Key::LaunchMail => "the keyboard's own keys",
        Key::Tab => "Tab",
        Key::Enter if !c.ctrl => "Enter (edit, finish)",
        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown | Key::Home | Key::End => "moving about the pages",
        Key::Backspace => "Backspace (delete)",
        Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 | Key::Num5 | Key::Num6 | Key::Num7 | Key::Num8 | Key::Num9 | Key::Num0 if bare => "the color keys",
        Key::OpenBracket | Key::CloseBracket if bare => "line width and text size",
        Key::Plus | Key::Minus | Key::Equals if bare => "zooming",
        Key::C | Key::X | Key::V if c.ctrl && !c.alt => "copy, cut and paste",
        // Ctrl+W is read before changed keys are, with Shift or Alt too.
        Key::W if c.ctrl => "close tab",
        Key::A | Key::B | Key::I | Key::U | Key::Num0 if c.ctrl && !c.alt && !c.shift => "select all, bold, italic, underline and fit width",
        Key::T if c.ctrl && c.shift => "the tool panel",
        Key::G | Key::Z | Key::F3 if bare && !c.shift => "go to page, zoom to selection and find next",
        Key::F3 if bare => "find previous",
        Key::Space => "Space (pan)",
        Key::Questionmark if bare => "? (help)",
        Key::E | Key::Z if c.ctrl && c.shift && !c.alt => "export to a place you pick, and redo",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_key_reads_back_as_written() {
        for a in Action::ALL {
            let name = a.name();
            let Some((_, k)) = name.rsplit_once(" (").filter(|(_, k)| k.ends_with(')')) else { continue };
            let k = k.trim_end_matches(')');
            let c = default_chord(a).unwrap_or_else(|| panic!("{name}: {k} isn't read"));
            assert_eq!(c.text(), k, "{name}");
            assert!(!plain_name(a).contains('('), "{name}");
        }
        assert_eq!(Chord::parse("Ctrl+Shift+["), Some(Chord { key: Key::OpenBracket, ctrl: true, shift: true, alt: false }));
        assert_eq!(Chord::of(Key::OpenCurlyBracket, Modifiers::COMMAND | Modifiers::SHIFT), Chord::parse("Ctrl+Shift+[").unwrap());
    }

    #[test]
    fn a_changed_key_shows_where_the_old_one_did() {
        // Closing a tab is read with Shift or Alt too, before changed keys: none of them can be given.
        for c in ["Ctrl+W", "Ctrl+Shift+W", "Ctrl+Alt+W"] {
            assert!(kept(Chord::parse(c).unwrap()).is_some(), "{c}");
        }
        let mut keys = BTreeMap::new();
        assert_eq!(shown(&keys, "Ctrl+L"), None);
        keys.insert(id(Action::Lock), "Ctrl+Shift+L".to_string());
        assert_eq!(chord(&keys, Action::Lock).map(|c| c.text()).as_deref(), Some("Ctrl+Shift+L"));
        assert_eq!(shown(&keys, "Ctrl+L").as_deref(), Some("Ctrl+Shift+L"));
        keys.insert(id(Action::Lock), String::new());
        assert_eq!(chord(&keys, Action::Lock), None);
        assert_eq!(shown(&keys, "Ctrl+L").as_deref(), Some(""));
        assert!(kept(Chord::parse("Ctrl+C").unwrap()).is_some() && kept(Chord::parse("Ctrl+Shift+L").unwrap()).is_none());
    }
}
