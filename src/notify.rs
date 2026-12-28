//! Tags and Notify: a reply can tag people from the team's staff list
//! (`@Name`, `team::staff`), and Notify writes up what's new in a document's
//! threads since it was last sent, for an email to those tagged (`mailto:`)
//! or to paste into Slack. Greenline has no server: nothing is sent by itself.

use crate::annot::{Annot, Info};
use crate::team::Person;
use std::path::{Path, PathBuf};

/// The staff list names `text` tags (`@Name`, any case), longest name first, in the list's order.
pub fn tagged<'a>(text: &str, staff: &'a [Person]) -> Vec<&'a Person> {
    let low = text.to_lowercase();
    let mut by_len: Vec<&Person> = staff.iter().collect();
    by_len.sort_by_key(|p| std::cmp::Reverse(p.name.chars().count()));
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut found: Vec<&Person> = Vec::new();
    for p in by_len {
        let tag = format!("@{}", p.name.to_lowercase());
        let mut from = 0;
        while let Some(i) = low[from..].find(&tag).map(|i| i + from) {
            let end = i + tag.len();
            // A whole name: not the start of a longer word, and not inside a longer name's tag.
            let whole = !low[end..].chars().next().is_some_and(|c| c.is_alphanumeric()) && !low[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric());
            if whole && !taken.iter().any(|&(a, b)| i < b && a < end) {
                taken.push((i, end));
                if !found.iter().any(|f| std::ptr::eq(*f, p)) {
                    found.push(p);
                }
            }
            from = end;
        }
    }
    found.sort_by_key(|p| staff.iter().position(|s| std::ptr::eq(s, *p)));
    found
}

/// The `@` being typed just before `cursor` (a char index) in `text`: where it
/// starts (a byte index) and what follows it so far, if it's one.
pub fn typing_tag(text: &str, cursor: usize) -> Option<(usize, String)> {
    let end = text.char_indices().nth(cursor).map_or(text.len(), |(i, _)| i);
    let before = &text[..end];
    let at = before.rfind('@')?;
    let so_far = &before[at + 1..];
    // On its own line, at a word's start, and not too long ago (a name or two).
    let starts = before[..at].chars().next_back().is_none_or(|c| c.is_whitespace() || "([,".contains(c));
    let edged = so_far.starts_with(char::is_whitespace) || so_far.ends_with(char::is_whitespace);
    (starts && !edged && !so_far.contains('\n') && so_far.chars().count() <= 30 && so_far.split_whitespace().count() <= 2).then(|| (at, so_far.to_string()))
}

/// Puts `@name ` in place of the `@` at byte `at` and what was typed after it
/// up to `cursor` (a char index). Where the cursor goes then (a char index).
pub fn complete(text: &mut String, at: usize, cursor: usize, name: &str) -> usize {
    let end = text.char_indices().nth(cursor).map_or(text.len(), |(i, _)| i).max(at);
    let put = format!("@{name} ");
    // (A space already after it isn't doubled.)
    let end = if text[end..].starts_with(' ') { end + 1 } else { end };
    text.replace_range(at..end, &put);
    text[..at].chars().count() + put.chars().count()
}

/// Who on the staff list `so_far` could be: names starting with it, then names with a word starting with it.
pub fn completions<'a>(so_far: &str, staff: &'a [Person]) -> Vec<&'a Person> {
    let q = so_far.trim_start().to_lowercase();
    let mut first: Vec<&Person> = staff.iter().filter(|p| p.name.to_lowercase().starts_with(&q)).collect();
    if !q.is_empty() && !q.contains(' ') {
        first.extend(staff.iter().filter(|p| !p.name.to_lowercase().starts_with(&q) && p.name.to_lowercase().split_whitespace().any(|w| w.starts_with(&q))));
    }
    first.truncate(6);
    first
}

/// What Notify says: the document's markups with replies (or comments) new since `since`.
#[derive(Debug, Default, PartialEq)]
pub struct Summary {
    pub subject: String,
    pub body: String,
    /// Those tagged in what's new, from the staff list.
    pub to: Vec<Person>,
    /// How many replies and comments it takes in.
    pub count: usize,
}

/// Writes up what's new in `annots` since `since` (unix seconds): new replies,
/// and markups made since with a comment (a note's or callout's own text);
/// `date` formats a time.
pub fn summary(doc: &Path, annots: &[Annot], since: i64, staff: &[Person], date: &dyn Fn(i64) -> String) -> Summary {
    let name = doc.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut order: Vec<&Annot> = annots.iter().collect();
    order.sort_by_key(|a| a.page);
    let mut body = String::new();
    let mut texts = String::new();
    let mut count = 0;
    for a in order {
        // (Made since: a markup moved or restyled since isn't news.)
        let made = a.info.created.is_some_and(|t| t > since);
        let comment = comment_of(a).trim();
        let new: Vec<_> = a.info.replies.iter().filter(|r| r.at > since).collect();
        let shows_comment = made && !comment.is_empty();
        if new.is_empty() && !shows_comment {
            continue;
        }
        let subject = Info::subject_of(a);
        let what = if subject.is_empty() || subject.eq_ignore_ascii_case(a.kind_name()) { a.kind_name().to_string() } else { format!("{} · {subject}", a.kind_name()) };
        body += &format!("Page {} · {what}\n", a.page + 1);
        if !comment.is_empty() {
            let by = a.info.author.trim();
            body += &format!("  {}{}\n", if by.is_empty() { String::new() } else { format!("{by}: ") }, one_line(comment));
            if shows_comment {
                count += 1;
                texts += comment;
                texts.push('\n');
            }
        }
        // The thread's earlier replies, for what the new ones answer, are left out: it's in the file.
        for r in new {
            let by = if r.author.trim().is_empty() { "Someone" } else { r.author.trim() };
            body += &format!("  {by} ({}): {}\n", date(r.at), one_line(&r.text));
            texts += &r.text;
            texts.push('\n');
            count += 1;
        }
        body.push('\n');
    }
    let to: Vec<Person> = tagged(&texts, staff).into_iter().cloned().collect();
    let subject = format!("Markup comments: {name}");
    let head = format!("New on {name}{}:\n\n", if since > 0 { format!(" since {}", date(since)) } else { String::new() });
    Summary { subject, body: if count == 0 { String::new() } else { format!("{head}{body}") }, to, count }
}

/// What a markup says: its comment, or a note's or callout's text (not a measurement's value, nor a stamp's name).
fn comment_of(a: &Annot) -> &str {
    if Info::takes_comment(a) {
        &a.info.comment
    } else {
        a.text()
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A `mailto:` link for `s`: to those tagged who have an address. A body
/// longer than mail apps take in a link is cut short, saying so (`cut`: true).
pub fn mailto(s: &Summary) -> (String, bool) {
    const MOST: usize = 1800;
    let to: Vec<String> = s.to.iter().filter(|p| !p.email.is_empty()).map(|p| enc(&p.email)).collect();
    let mut body = s.body.clone();
    let mut cut = false;
    let note = "\n… (the rest is on the clipboard)";
    let head = format!("mailto:{}?subject={}&body=", to.join(","), enc(&s.subject)).len();
    while !body.is_empty() && head + enc(&body).len() > MOST {
        cut = true;
        let keep = body.char_indices().map(|(i, _)| i).nth(body.chars().count() * 9 / 10).unwrap_or(0);
        body.truncate(keep);
    }
    if cut {
        // Room for the note too.
        while !body.is_empty() && head + enc(&body).len() + enc(note).len() > MOST {
            let keep = body.char_indices().map(|(i, _)| i).nth(body.chars().count() * 9 / 10).unwrap_or(0);
            body.truncate(keep);
        }
        body += note;
    }
    (format!("mailto:{}?subject={}&body={}", to.join(","), enc(&s.subject), enc(&body)), cut)
}

/// Percent-encoded for a URL's query (line breaks as CRLF, as mail wants).
fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.replace("\r\n", "\n").replace('\n', "\r\n").bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'@' => out.push(b as char),
            b => out += &format!("%{b:02X}"),
        }
    }
    out
}

/// When Notify was last used for each document (`<data dir>/notified.json`, by markups file).
fn sent_file() -> PathBuf {
    crate::sidecar::dir().join("notified.json")
}

/// When Notify last went out for the document whose markups file is `markups`, if ever.
pub fn last_sent(markups: &Path) -> Option<i64> {
    let all: std::collections::HashMap<String, i64> = std::fs::read(sent_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.get(&markups.to_string_lossy().into_owned()).copied()
}

/// Notes that Notify went out for `markups` at `at`.
pub fn sent(markups: &Path, at: i64) -> anyhow::Result<()> {
    let f = sent_file();
    let mut all: std::collections::HashMap<String, i64> = std::fs::read(&f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.insert(markups.to_string_lossy().into_owned(), at);
    std::fs::create_dir_all(crate::sidecar::dir())?;
    std::fs::write(f, serde_json::to_vec(&all)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annot::{Kind, Reply};

    fn staff() -> Vec<Person> {
        let p = |n: &str, e: &str| Person { name: n.into(), email: e.into() };
        vec![p("Derrick Jones", "derrick@example.com"), p("Sean", "sean@example.com"), p("Sean Smith", "ssmith@example.com"), p("Edward", "")]
    }

    #[test]
    fn tags_are_whole_names_from_the_staff_list() {
        let s = staff();
        let names = |t: &str| tagged(t, &s).iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("@derrick jones and @Sean Smith, see this"), ["Derrick Jones", "Sean Smith"]);
        assert_eq!(names("@Sean? @Seanna"), ["Sean"]);
        assert_eq!(names("email sean@example.com"), Vec::<String>::new());
        assert_eq!(names("bob@edward.com"), Vec::<String>::new());
        assert_eq!(names("@Edward"), ["Edward"]);
    }

    #[test]
    fn an_at_being_typed_offers_names() {
        let s = staff();
        assert_eq!(typing_tag("Lap it @se", 10), Some((7, "se".into())));
        assert_eq!(typing_tag("Lap it @Sean Sm and", 15), Some((7, "Sean Sm".into())));
        assert_eq!(typing_tag("mail sean@exa", 13), None, "an address");
        assert_eq!(typing_tag("@a\nb", 4), None);
        assert_eq!(typing_tag("cc @ ", 5), None, "a space after the @");
        assert_eq!(typing_tag("cc @Sean ", 9), None, "a name and a space: done");
        assert_eq!(typing_tag("é @d", 4), Some((3, "d".into())), "chars, not bytes");
        let mut t = "Lap it @se and done".to_string();
        assert_eq!(complete(&mut t, 7, 10, "Sean Smith"), 19);
        assert_eq!(t, "Lap it @Sean Smith and done");
        let mut t = "é @d".to_string();
        complete(&mut t, 3, 4, "Derrick Jones");
        assert_eq!(t, "é @Derrick Jones ");
        let names = |q: &str| completions(q, &s).iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("se"), ["Sean", "Sean Smith"]);
        assert_eq!(names("jo"), ["Derrick Jones"]);
        assert_eq!(names("").len(), 4);
    }

    #[test]
    fn notify_writes_up_whats_new_for_those_tagged() {
        let kind = Kind::Rect { rect: egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(10.0, 10.0)) };
        let mut a = Annot { id: 1, page: 2, color: [255, 0, 0], width: 2.0, kind, wrap_w: None, group: None, info: Default::default(), style: Default::default() };
        a.info.subject = "Flashing".into();
        a.info.replies = vec![Reply::new("Matt", 100, "old one", &[]), Reply::new("Matt", 300, "Lap it @derrick jones", &[])];
        let mut b = a.clone();
        b.info.replies = vec![Reply::new("Sean", 50, "old", &[])];
        let s = staff();
        let doc = Path::new("/jobs/Bauer Labs.pdf");
        let out = summary(doc, &[b.clone(), a.clone()], 200, &s, &|t| format!("t{t}"));
        assert_eq!(out.count, 1);
        assert_eq!(out.to, [s[0].clone()]);
        assert!(out.body.starts_with("New on Bauer Labs.pdf since t200:\n\nPage 3 · Rectangle · Flashing\n  Matt (t300): Lap it @derrick jones\n"), "{}", out.body);
        assert!(!out.body.contains("old"));
        let (link, cut) = mailto(&out);
        assert!(!cut);
        assert!(link.starts_with("mailto:derrick@example.com?subject=Markup%20comments%3A%20Bauer%20Labs.pdf&body=New%20on"), "{link}");
        assert!(link.contains("%0D%0A"));
        // Nothing new: nothing to say.
        assert_eq!(summary(doc, &[], 0, &s, &|t| t.to_string()).count, 0);
        // A callout made since, tagging someone, is news; a seal placed isn't; nor a shape moved since.
        let mut callout = a.clone();
        callout.info.replies.clear();
        callout.kind = Kind::Callout { anchor: egui::pos2(0.0, 0.0), pos: egui::pos2(5.0, 5.0), box_w: 50.0, text: "@Edward fix this".into(), size: 12.0, leaders: vec![] };
        callout.info.created = Some(250);
        let mut seal = callout.clone();
        seal.kind = Kind::Image { image: "0123.png".into(), name: "Oregon seal".into(), rect: egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(9.0, 9.0)) };
        let mut moved = b.clone();
        moved.info.comment = "old note".into();
        moved.info.created = Some(10);
        moved.info.modified = Some(260);
        let out = summary(doc, &[callout, seal, moved], 200, &s, &|t| t.to_string());
        assert_eq!((out.count, out.to.iter().map(|p| p.name.as_str()).collect::<Vec<_>>()), (1, vec!["Edward"]), "{}", out.body);
        // Too long for a link: cut short, saying so.
        let long = Summary { body: "word ".repeat(2000), ..out };
        let (link, cut) = mailto(&long);
        assert!(cut && link.len() < 2200 && link.ends_with(&enc("\n… (the rest is on the clipboard)")));
    }
}
