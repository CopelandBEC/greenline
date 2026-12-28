//! Spell checking for notes: the en_US Hunspell dictionary from SCOWL
//! (`assets/dict`, its licence beside it), its affixes expanded here into a
//! word set (en_US uses plain prefix and suffix rules only), plus building
//! envelope terms and the words each person adds (`<data dir>/words.txt`).
//! Numbers, words with digits and anything hyphenated into parts it knows are
//! left alone.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock, RwLock};

const AFF: &str = include_str!("../assets/dict/en_US.aff");
const DIC: &str = include_str!("../assets/dict/en_US.dic");

/// Words the general dictionary lacks that come up in building envelope notes.
const TRADE: &[&str] = &[
    "avb", "wrb", "cmu", "eifs", "epdm", "tpo", "pvc", "sbs", "app", "xps", "eps", "polyiso", "pir", "osb", "gwb", "gyp", "cfmf",
    "typ", "sim", "nts", "eq", "ea", "oc", "o.c", "min", "max", "dia", "thk", "ga", "galv", "ss", "alum", "fin", "sqft",
    "sealant", "sealants", "backer", "flashings", "counterflashing", "counterflashings", "coping", "copings", "parapet", "parapets",
    "fenestration", "fenestrations", "mullion", "mullions", "transom", "transoms", "sill", "sills", "subsill", "subsills", "jamb", "jambs",
    "substrate", "substrates", "underlayment", "underlayments", "membrane", "membranes", "scupper", "scuppers", "cricket", "crickets",
    "termination", "terminations", "reglet", "reglets", "nailer", "nailers", "shim", "shims", "drainable", "weep", "weeps",
    "airtightness", "vapor", "permeance", "perm", "perms", "midspan", "rainscreen", "rainscreens", "furring", "girt", "girts",
    "cladding", "claddings", "soffit", "soffits", "fascia", "fascias", "wythe", "wythes", "efflorescence", "spall", "spalls", "spalled",
    "spalling", "tuckpoint", "tuckpointing", "repoint", "repointing", "lintel", "lintels", "bitumen", "bituminous", "self-adhered",
    "fluid-applied", "silicone", "silicones", "polyurethane", "butyl", "glazing", "reglaze", "curtainwall", "storefront", "storefronts",
    "envelope", "gc", "rfi", "rfis", "submittal", "submittals", "mockup", "mockups", "precon", "copelandbec", "greenline", "revu", "bluebeam",
];

/// The dictionary, read once in the background (`warm`); `None` until it's ready.
pub fn dict() -> Option<Arc<Dict>> {
    STATE.get().and_then(|s| s.read().ok().and_then(|d| d.clone()))
}

static STATE: OnceLock<RwLock<Option<Arc<Dict>>>> = OnceLock::new();

/// The team folder's words (`team::words`), taken in with one's own.
static TEAM: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Counts the dictionaries asked for, so one made from words since replaced isn't kept.
static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Makes the dictionary from one's own words and the team's, on a thread, unless another's asked for meanwhile.
fn make() {
    let n = MADE.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    std::thread::Builder::new()
        .name("spell".into())
        .spawn(move || {
            let d = Dict::new(&all_words());
            if let Some(s) = STATE.get() {
                if let Ok(mut w) = s.write() {
                    if MADE.load(std::sync::atomic::Ordering::SeqCst) == n {
                        *w = Some(Arc::new(d));
                    }
                }
            }
        })
        .ok();
}

/// Takes the team folder's words in place of those taken before (a moment's work, on a thread).
pub fn set_team_words(words: Vec<String>) {
    if TEAM.read().is_ok_and(|w| *w == words) {
        return;
    }
    if let Ok(mut w) = TEAM.write() {
        *w = words;
    }
    // Made again if it's been made (else `warm` takes them in).
    if STATE.get().is_some() {
        make();
    }
}

/// One's own words and the team's.
fn all_words() -> Vec<String> {
    let mut words = own_words();
    words.extend(TEAM.read().map(|w| w.clone()).unwrap_or_default());
    words
}

/// Starts reading the dictionary on its own thread (a moment's work), once.
pub fn warm() {
    let mut first = false;
    STATE.get_or_init(|| {
        first = true;
        RwLock::new(None)
    });
    if first {
        make();
    }
}

fn own_file() -> std::path::PathBuf {
    crate::sidecar::dir().join("words.txt")
}

fn own_words() -> Vec<String> {
    std::fs::read_to_string(own_file()).map(|s| s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
}

/// Adds `word` to one's own words (kept in `<data dir>/words.txt`) and to the dictionary in use.
pub fn add_word(word: &str) {
    let word = word.trim();
    if word.is_empty() {
        return;
    }
    let mut words = own_words();
    if !words.iter().any(|w| w == word) {
        words.push(word.to_string());
        let _ = std::fs::create_dir_all(crate::sidecar::dir());
        let _ = std::fs::write(own_file(), words.join("\n") + "\n");
    }
    if let Some(s) = STATE.get() {
        if let Ok(mut w) = s.write() {
            if let Some(d) = w.as_ref() {
                let mut d = (**d).clone();
                d.words.insert(word.to_lowercase());
                d.exact.insert(word.to_string());
                *w = Some(Arc::new(d));
            }
        }
    }
}

#[derive(Clone)]
pub struct Dict {
    /// Every word, lowercased.
    words: HashSet<String>,
    /// Words as the dictionary spells them (proper nouns keep their capital).
    exact: HashSet<String>,
}

struct Affix {
    strip: String,
    add: String,
    cond: Vec<Class>,
}

/// One position of an affix condition: any character, a set, or not a set.
enum Class {
    Any,
    In(Vec<char>, bool),
}

fn parse_cond(c: &str) -> Vec<Class> {
    let mut out = Vec::new();
    let mut it = c.chars().peekable();
    while let Some(ch) = it.next() {
        match ch {
            '.' => out.push(Class::Any),
            '[' => {
                let neg = it.peek() == Some(&'^');
                if neg {
                    it.next();
                }
                let mut set = Vec::new();
                for x in it.by_ref() {
                    if x == ']' {
                        break;
                    }
                    set.push(x);
                }
                out.push(Class::In(set, !neg));
            }
            x => out.push(Class::In(vec![x], true)),
        }
    }
    out
}

fn matches(cls: &Class, ch: char) -> bool {
    match cls {
        Class::Any => true,
        Class::In(set, yes) => set.contains(&ch) == *yes,
    }
}

impl Dict {
    pub fn new(extra: &[String]) -> Self {
        // Affix rules by flag: (is prefix, cross product, rules).
        let mut rules: std::collections::HashMap<char, (bool, bool, Vec<Affix>)> = Default::default();
        for line in AFF.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 4 || (f[0] != "PFX" && f[0] != "SFX") {
                continue;
            }
            let Some(flag) = f[1].chars().next() else { continue };
            let prefix = f[0] == "PFX";
            if f.len() == 4 && (f[2] == "Y" || f[2] == "N") {
                rules.insert(flag, (prefix, f[2] == "Y", Vec::new()));
            } else if f.len() >= 5 {
                let strip = if f[2] == "0" { String::new() } else { f[2].to_string() };
                let add = if f[3] == "0" { String::new() } else { f[3].split('/').next().unwrap_or("").to_string() };
                if let Some(r) = rules.get_mut(&flag) {
                    r.2.push(Affix { strip, add, cond: parse_cond(f[4]) });
                }
            }
        }
        let suffixed = |w: &str, a: &Affix| -> Option<String> {
            let chars: Vec<char> = w.chars().collect();
            let n = a.cond.len();
            if chars.len() < n || !w.ends_with(&a.strip) {
                return None;
            }
            if !a.cond.iter().zip(&chars[chars.len() - n..]).all(|(c, ch)| matches(c, *ch)) {
                return None;
            }
            Some(format!("{}{}", &w[..w.len() - a.strip.len()], a.add))
        };
        let prefixed = |w: &str, a: &Affix| -> Option<String> {
            let chars: Vec<char> = w.chars().collect();
            if chars.len() < a.cond.len() || !w.starts_with(&a.strip) || !a.cond.iter().zip(&chars).all(|(c, ch)| matches(c, *ch)) {
                return None;
            }
            Some(format!("{}{}", a.add, &w[a.strip.len()..]))
        };
        let mut words = HashSet::with_capacity(200_000);
        let mut exact = HashSet::with_capacity(200_000);
        let mut put = |w: String| {
            words.insert(w.to_lowercase());
            exact.insert(w);
        };
        for line in DIC.lines().skip(1) {
            let (stem, flags) = line.split_once('/').unwrap_or((line, ""));
            let stem = stem.trim();
            if stem.is_empty() {
                continue;
            }
            put(stem.to_string());
            let flags: Vec<char> = flags.chars().collect();
            let mut with_suffix = vec![];
            for fl in &flags {
                if let Some((false, cross, list)) = rules.get(fl) {
                    for a in list {
                        if let Some(w) = suffixed(stem, a) {
                            if *cross {
                                with_suffix.push(w.clone());
                            }
                            put(w);
                        }
                    }
                }
            }
            for fl in &flags {
                if let Some((true, cross, list)) = rules.get(fl) {
                    for a in list {
                        if let Some(w) = prefixed(stem, a) {
                            put(w);
                        }
                        if *cross {
                            for s in &with_suffix {
                                if let Some(w) = prefixed(s, a) {
                                    put(w);
                                }
                            }
                        }
                    }
                }
            }
        }
        for w in TRADE.iter().map(|s| s.to_string()).chain(extra.iter().cloned()) {
            put(w);
        }
        Self { words, exact }
    }

    /// Whether `word` is spelled right: as the dictionary has it, in lower case,
    /// capitalized (a sentence's first word) or in capitals (a heading). Words
    /// with digits, single letters and hyphenated words whose parts are known pass.
    pub fn ok(&self, word: &str) -> bool {
        let w = word.trim_matches('\'');
        if w.chars().count() < 2 || w.chars().any(|c| c.is_ascii_digit()) {
            return true;
        }
        if self.exact.contains(w) || self.words.contains(&w.to_lowercase()) && !has_inner_capital(w) {
            return true;
        }
        // Possessives and plurals of known words: "contractor's", "GC's".
        if let Some(stem) = w.strip_suffix("'s").or_else(|| w.strip_suffix("’s")) {
            return self.ok(stem);
        }
        if w.contains('-') {
            return w.split('-').all(|p| p.is_empty() || self.ok(p));
        }
        false
    }

    /// Up to `n` likely words for a misspelled `word`, cased like it.
    /// Up to `n` known words near `word`, nearest first, in its capitals. A
    /// compound (`roof-to-wall`) is mended part by part. Remembered for the
    /// last few words asked about (a menu asks again each time it's drawn).
    pub fn suggest(&self, word: &str, n: usize) -> Vec<String> {
        type Seen = Vec<((String, usize), Vec<String>)>;
        static SEEN: std::sync::Mutex<Seen> = std::sync::Mutex::new(Vec::new());
        let key = (word.to_string(), n);
        if let Some(hit) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == key) {
            return hit.1.clone();
        }
        let got = self.suggest_now(word, n);
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() >= 32 {
            seen.remove(0);
        }
        seen.push((key, got.clone()));
        got
    }

    fn suggest_now(&self, word: &str, n: usize) -> Vec<String> {
        // A compound: its first misspelled part mended, the rest kept.
        if word.contains('-') {
            let parts: Vec<&str> = word.split('-').collect();
            let Some(i) = parts.iter().position(|p| !p.is_empty() && !self.ok(p)) else { return Vec::new() };
            return self
                .suggest_now(parts[i], n)
                .into_iter()
                .map(|fix| {
                    let mut v: Vec<&str> = parts.clone();
                    v[i] = &fix;
                    v.join("-")
                })
                .collect();
        }
        let lower = word.to_lowercase();
        let one = edits(&lower);
        let mut found: Vec<String> = Vec::new();
        for e in &one {
            if self.words.contains(e) && !found.contains(e) {
                found.push(e.clone());
            }
        }
        // Two edits away: a bounded search (a long word has millions of them).
        let mut budget: usize = 400_000;
        if found.len() < n {
            for e in &one {
                let two = edits(e);
                budget = match budget.checked_sub(two.len()) {
                    Some(b) => b,
                    None => break,
                };
                for e2 in two {
                    if self.words.contains(&e2) && !found.contains(&e2) && e2 != lower {
                        found.push(e2);
                    }
                }
                if found.len() >= 3 * n {
                    break;
                }
            }
        }
        // Nearest first: fewest edits, then the longest start in common, then length.
        let common = |s: &str| s.chars().zip(lower.chars()).take_while(|(a, b)| a == b).count();
        // The same letters swapped round ("teh") beats a letter changed.
        let letters = |s: &str| {
            let mut v: Vec<char> = s.chars().collect();
            v.sort_unstable();
            v
        };
        let mine = letters(&lower);
        found.sort_by_key(|s| (distance(s, &lower), letters(s) != mine, std::cmp::Reverse(common(s)), (s.len() as i32 - lower.len() as i32).abs()));
        found.truncate(n);
        let caps = word.chars().all(|c| !c.is_lowercase());
        let cap = word.chars().next().is_some_and(char::is_uppercase);
        found
            .into_iter()
            .map(|s| {
                if caps && word.chars().count() > 1 {
                    s.to_uppercase()
                } else if cap {
                    let mut c = s.chars();
                    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
                } else {
                    s
                }
            })
            .collect()
    }
}

fn has_inner_capital(w: &str) -> bool {
    let mut c = w.chars();
    c.next();
    let rest: Vec<char> = c.collect();
    rest.iter().any(|c| c.is_uppercase()) && rest.iter().any(|c| c.is_lowercase())
}

/// Every string one edit from `w`: a letter deleted, swapped with the next,
/// changed or added.
fn edits(w: &str) -> Vec<String> {
    let c: Vec<char> = w.chars().collect();
    let letters = "abcdefghijklmnopqrstuvwxyz'";
    let mut out = Vec::new();
    for i in 0..=c.len() {
        if i < c.len() {
            out.push(c[..i].iter().chain(&c[i + 1..]).collect());
        }
        if i + 1 < c.len() {
            let mut s = c.clone();
            s.swap(i, i + 1);
            out.push(s.into_iter().collect());
        }
        for l in letters.chars() {
            if i < c.len() && c[i] != l {
                let mut s = c.clone();
                s[i] = l;
                out.push(s.into_iter().collect());
            }
            let mut s = c.clone();
            s.insert(i, l);
            out.push(s.into_iter().collect());
        }
    }
    out
}

/// Edit distance (with swaps of neighbours as one).
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// The words of `text` as character ranges (letters, digits and inner
/// apostrophes or hyphens), for checking.
pub fn words(text: &str) -> Vec<std::ops::Range<usize>> {
    let c: Vec<char> = text.chars().collect();
    let part = |i: usize| c[i].is_alphanumeric();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if !part(i) {
            i += 1;
            continue;
        }
        let s = i;
        while i < c.len() && (part(i) || (matches!(c[i], '\'' | '’' | '-') && i + 1 < c.len() && part(i + 1) && i > s)) {
            i += 1;
        }
        out.push(s..i);
    }
    out
}

/// The misspelled words of `text` (character ranges), none until the dictionary is ready.
pub fn misspelled(text: &str) -> Vec<std::ops::Range<usize>> {
    let Some(d) = dict() else { return Vec::new() };
    let c: Vec<char> = text.chars().collect();
    words(text).into_iter().filter(|r| !d.ok(&c[r.clone()].iter().collect::<String>())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_compounds_are_mended_part_by_part_and_quickly() {
        let d = Dict::new(&[]);
        for w in ["roof", "to", "wall", "air", "barrier", "transition", "membrane"] {
            assert!(d.ok(w), "{w}");
        }
        let t = std::time::Instant::now();
        let got = d.suggest("roof-to-wall-air-barrier-transition-membraine", 5);
        assert!(got.iter().any(|s| s == "roof-to-wall-air-barrier-transition-membrane"), "{got:?}");
        // A long run of letters that's no word at all is given up on in time.
        d.suggest("qzxwvkjqzxwvkjqzxwvkjqzxwvkjqzxwvkjqzxwvkj", 5);
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
    }

    #[test]
    fn knows_words_their_forms_and_trade_terms() {
        let d = Dict::new(&["Fooblex".into()]);
        for w in ["flashing", "flashings", "installed", "reinstalled", "Seal", "SEAL", "joints", "contractor's", "WRB", "typ", "self-adhered", "Fooblex", "12'-6", "unsealed", "it's", "membranes"] {
            assert!(d.ok(w), "{w}");
        }
        for w in ["flasing", "instaled", "teh", "sealnt"] {
            assert!(!d.ok(w), "{w}");
        }
        assert_eq!(d.suggest("flasing", 3)[0], "flashing");
        assert_eq!(d.suggest("Instaled", 3)[0], "Installed");
        assert_eq!(d.suggest("TEH", 5).first().map(String::as_str), Some("THE"));
    }

    #[test]
    fn words_are_split_out_of_notes() {
        let t = "Seal joints, typ. — don't over-tighten 3x";
        let got: Vec<String> = words(t).into_iter().map(|r| t.chars().skip(r.start).take(r.len()).collect()).collect();
        assert_eq!(got, ["Seal", "joints", "typ", "don't", "over-tighten", "3x"]);
    }
}
