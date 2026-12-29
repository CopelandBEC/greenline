//! The markup list's filter box and view: plain words and `key:value` terms
//! (`author:sean page:4 has:comment`), how the list is sorted, and which details
//! each row shows.

use crate::annot::{color_name, Annot, Info};
use serde::{Deserialize, Serialize};

/// What the filter box holds, read into terms that all have to match.
#[derive(Debug, Default, PartialEq)]
pub struct Filter {
    terms: Vec<(bool, Term)>,
}

#[derive(Debug, PartialEq)]
enum Term {
    /// In its text, type, subject or author.
    Word(String),
    Author(String),
    Subject(String),
    Type(String),
    Color(String),
    /// Pages from and to, counted from 1.
    Page(usize, usize),
    Locked,
    Comment,
    Replies,
    /// Someone tagged (`@Name`) in its comment or a reply.
    Tag(String),
    /// A mark of a count whose tool's name has this.
    Count(String),
    Counted,
}

/// The keys a term can start with, for the box's hint and the help.
pub const KEYS: &str = "author: subject: type: color: page:4 or page:2-5, count:name, is:counted, is:locked, has:comment, has:reply, tag:name or tag:me; - in front leaves out";

impl Filter {
    /// Reads the box: words and terms split at spaces ("quoted words" stay together),
    /// lower case. Terms it doesn't know are taken as words.
    pub fn parse(text: &str) -> Filter {
        Self::parse_as(text, "")
    }

    /// `parse`, with `tag:me` meaning a tag of `me` (one's name).
    pub fn parse_as(text: &str, me: &str) -> Filter {
        let mut terms = Vec::new();
        for raw in split(text) {
            let (not, t) = match raw.strip_prefix('-') {
                Some(rest) if !rest.is_empty() => (true, rest.to_string()),
                _ => (false, raw.clone()),
            };
            let t = t.to_lowercase();
            let term = match t.split_once(':') {
                Some(("author" | "by", v)) if !v.is_empty() => Term::Author(v.into()),
                Some(("subject" | "subj", v)) if !v.is_empty() => Term::Subject(v.into()),
                Some(("type" | "kind", v)) if !v.is_empty() => Term::Type(v.into()),
                Some(("color" | "colour", v)) if !v.is_empty() => Term::Color(v.into()),
                Some(("count", v)) if !v.is_empty() => Term::Count(v.into()),
                Some(("is", "counted")) => Term::Counted,
                Some(("is", "locked")) => Term::Locked,
                Some(("is", "unlocked")) => {
                    terms.push((!not, Term::Locked));
                    continue;
                }
                Some(("has", "comment" | "comments" | "text")) => Term::Comment,
                Some(("has", "reply" | "replies" | "thread")) => Term::Replies,
                Some(("tag" | "tagged" | "for", "me")) if !me.trim().is_empty() => Term::Tag(me.trim().to_lowercase()),
                Some(("tag" | "tagged" | "for", v)) if !v.is_empty() => Term::Tag(v.trim_start_matches('@').into()),
                Some(("page" | "p", v)) => match page_range(v) {
                    Some((a, b)) => Term::Page(a, b),
                    None => Term::Word(t.clone()),
                },
                _ => Term::Word(t.clone()),
            };
            terms.push((not, term));
        }
        Filter { terms }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Whether `a` (whose comment or text is `note`) passes every term.
    pub fn matches(&self, a: &Annot, note: &str) -> bool {
        let has = |hay: &str, needle: &str| hay.to_lowercase().contains(needle);
        self.terms.iter().all(|(not, t)| {
            let yes = match t {
                Term::Word(w) => has(note, w) || has(a.kind_name(), w) || has(Info::subject_of(a), w) || has(&a.info.author, w) || a.info.replies.iter().any(|r| has(&r.text, w) || has(&r.author, w)),
                Term::Author(w) => has(&a.info.author, w),
                Term::Subject(w) => has(Info::subject_of(a), w),
                Term::Type(w) => has(a.kind_name(), w),
                Term::Color(w) => has(color_name(a.color).unwrap_or("custom"), w),
                Term::Page(from, to) => (*from..=*to).contains(&(a.page + 1)),
                Term::Locked => a.style.locked,
                Term::Count(w) => a.info.count.as_ref().is_some_and(|c| has(&c.name, w)),
                Term::Counted => a.info.count.is_some(),
                Term::Comment => !note.trim().is_empty(),
                Term::Replies => !a.info.replies.is_empty(),
                Term::Tag(w) => {
                    let tag = format!("@{w}");
                    has(note, &tag) || a.info.replies.iter().any(|r| has(&r.text, &tag))
                }
            };
            yes != *not
        })
    }
}

/// `4` or `2-5` (either way round).
fn page_range(v: &str) -> Option<(usize, usize)> {
    let n = |s: &str| s.trim().parse::<usize>().ok().filter(|&n| n > 0);
    match v.split_once('-') {
        Some((a, b)) => {
            let (a, b) = (n(a)?, n(b)?);
            Some((a.min(b), a.max(b)))
        }
        None => n(v).map(|p| (p, p)),
    }
}

/// Splits at spaces, keeping "quoted words" (or key:"quoted words") together. A
/// quote opens only at a word's start or after its key, and only with one to close
/// it; any other stays as it is (an inch mark: `4"`).
fn split(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '"' if quoted => quoted = false,
            '"' if (cur.is_empty() || cur == "-" || cur.ends_with(':')) && chars[i + 1..].contains(&'"') => quoted = true,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// How the markup list is sorted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    /// By page, top to bottom (under a heading for each page). (Also what an
    /// unknown sort, from a later version, is read as.)
    #[default]
    Page,
    Type,
    Subject,
    Author,
    /// Latest change first.
    Date,
}

/// Reads a sort as saved in prefs (one from a later version: by page).
pub fn lenient_sort<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Sort, D::Error> {
    let name = String::deserialize(d)?;
    Ok(Sort::ALL.into_iter().find(|s| format!("{s:?}") == name).unwrap_or_default())
}

impl Sort {
    pub const ALL: [Sort; 5] = [Sort::Page, Sort::Type, Sort::Subject, Sort::Author, Sort::Date];

    pub fn name(self) -> &'static str {
        match self {
            Sort::Page => "Page",
            Sort::Type => "Type",
            Sort::Subject => "Subject",
            Sort::Author => "Author",
            Sort::Date => "Date",
        }
    }
}

/// The details shown under each row's text (none: the list as it always was).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Columns {
    pub page: bool,
    pub kind: bool,
    pub subject: bool,
    pub author: bool,
    pub date: bool,
    pub lock: bool,
    pub replies: bool,
}

impl Columns {
    /// Each one's name and switch, for the menu.
    pub fn each(&mut self) -> [(&'static str, &mut bool); 7] {
        [("Page", &mut self.page), ("Type", &mut self.kind), ("Subject", &mut self.subject), ("Author", &mut self.author), ("Date", &mut self.date), ("Locked", &mut self.lock), ("Replies", &mut self.replies)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annot::Kind;
    use egui::{pos2, vec2, Rect};

    fn markup(page: usize, author: &str, subject: &str, locked: bool) -> Annot {
        let mut a = Annot { id: 1, page, kind: Kind::Rect { rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(10.0, 10.0)) }, color: crate::annot::COLORS[0].0, width: 1.0, wrap_w: None, group: None, style: Default::default(), info: Default::default() };
        a.info.author = author.into();
        a.info.subject = subject.into();
        a.style.locked = locked;
        a
    }

    #[test]
    fn terms_and_words_all_have_to_match() {
        let sean = markup(3, "Sean Smith", "Flashing", false);
        let matt = markup(0, "Matt", "", true);
        let f = |q: &str| Filter::parse(q);
        assert!(f("").is_empty() && f("").matches(&sean, ""));
        assert!(f("author:sean page:4").matches(&sean, ""));
        assert!(!f("author:sean page:5").matches(&sean, ""));
        assert!(f("page:2-5").matches(&sean, "") && f("p:5-2").matches(&sean, ""));
        assert!(f("BY:SEAN").matches(&sean, ""));
        // Plain words look in the text, type, subject and author.
        assert!(f("flash").matches(&sean, "") && f("rectangle").matches(&matt, "") && f("lap").matches(&matt, "Lap 4\" min"));
        assert!(f("subject:rectangle").matches(&matt, ""), "its kind's subject when it has none");
        assert!(f("\"lap 4\"").matches(&matt, "Lap 4 min") && !f("\"lap 5\"").matches(&matt, "Lap 4 min"));
        // Flags, and - to leave out.
        assert!(f("is:locked").matches(&matt, "") && !f("is:locked").matches(&sean, ""));
        assert!(f("is:unlocked").matches(&sean, "") && f("-is:locked").matches(&sean, ""));
        assert!(f("has:comment").matches(&sean, "x") && !f("has:comment").matches(&sean, " "));
        assert!(!f("-author:sean").matches(&sean, "") && f("-author:sean").matches(&matt, ""));
        assert!(f("color:green").matches(&sean, ""));
        let mut thread = markup(0, "Matt", "", false);
        thread.info.replies.push(crate::annot::Reply::new("Derrick", 1, "Agreed, lap it", &[]));
        assert!(f("has:reply").matches(&thread, "") && !f("has:reply").matches(&sean, ""));
        let mut tagged = thread.clone();
        tagged.info.replies[0].text = "Over to @Derrick Jones".into();
        assert!(f("tag:derrick").matches(&tagged, "") && !f("tag:derrick").matches(&thread, ""));
        assert!(f("tag:\"derrick jones\"").matches(&tagged, ""));
        assert!(Filter::parse_as("tag:me", "Derrick").matches(&tagged, "") && !Filter::parse_as("tag:me", "Sean").matches(&tagged, ""));
        assert!(f("tag:sean").matches(&sean, "see @sean"), "in its comment too");
        assert!(f("derrick").matches(&thread, "") && f("lap").matches(&thread, ""), "words in the thread");
        // Not a term it knows: a word.
        assert!(f("page:x").matches(&sean, "see page:x") && !f("page:x").matches(&sean, ""));
        assert!(f("-").matches(&sean, "a - b") && !f("-").matches(&sean, ""));
        // Inch marks are inch marks.
        assert!(f("4\" lap").matches(&sean, "4\" lap at the sill") && !f("4\"").matches(&sean, "4 lap"));
        assert!(f("author:\"sean smith\"").matches(&sean, ""));
        assert!(!f("-\"lap 4\"").matches(&sean, "Lap 4 min") && f("-\"lap 4\"").matches(&sean, "Lap 5"));
        // A sort from a later version reads as by page.
        #[derive(Deserialize)]
        struct P {
            #[serde(deserialize_with = "lenient_sort")]
            s: Sort,
        }
        assert_eq!(serde_json::from_str::<P>(r#"{"s":"Sheet"}"#).unwrap().s, Sort::Page);
        assert_eq!(serde_json::from_str::<P>(r#"{"s":"Date"}"#).unwrap().s, Sort::Date);
    }
}
