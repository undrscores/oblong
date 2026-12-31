//! What oblong says, in the language of whoever uses it. The English text in the code is the key: `t!("Network")`, or
//! with something in it `t!("the password of {}", name)`. The other languages are in lang/, a line for each text; one
//! that is not there is in English. Config, commands, the journal and `oblong doctor` are always English.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::LazyLock;

use crate::kdl;

/// A text on the screen, in the language that is set.
macro_rules! t {
    ($text:literal) => { crate::words::get($text) };
    ($text:literal, $($with:expr),+ $(,)?) => { crate::words::fill($text, &[$(&$with),+]) };
}

pub const LANGUAGES: [&str; 6] = ["system", "en", "nl", "de", "fr", "es"];

struct Language {
    texts: HashMap<String, String>,
    /// From Monday and from January, whole and short.
    days: [Vec<String>; 2],
    months: [Vec<String>; 2],
}

static ALL: [LazyLock<Language>; 4] = [
    LazyLock::new(|| read(include_str!("../lang/nl.kdl"))),
    LazyLock::new(|| read(include_str!("../lang/de.kdl"))),
    LazyLock::new(|| read(include_str!("../lang/fr.kdl"))),
    LazyLock::new(|| read(include_str!("../lang/es.kdl"))),
];
/// Which of them, from 1; 0 is English. Dates can have another one, as for `date`.
static TEXTS: AtomicUsize = AtomicUsize::new(0);
static DATES: AtomicUsize = AtomicUsize::new(0);

fn read(text: &str) -> Language {
    let mut l = Language { texts: HashMap::new(), days: Default::default(), months: Default::default() };
    for n in kdl::parse(text).unwrap_or_default() {
        let args = || n.args.iter().filter_map(|a| a.as_str().map(String::from)).collect();
        match n.name.as_str() {
            "days" => l.days[0] = args(),
            "short-days" => l.days[1] = args(),
            "months" => l.months[0] = args(),
            "short-months" => l.months[1] = args(),
            _ => drop(l.texts.insert(n.name.clone(), n.arg_str(0).unwrap_or("").into())),
        }
    }
    l
}

/// The one that the system is set to: `nl_NL.UTF-8` is Dutch.
fn of_system(var: impl Fn(&str) -> Option<String>, what: &str) -> usize {
    let set = ["LC_ALL", what, "LANG"].iter().find_map(|v| var(v).filter(|v| !v.is_empty()));
    number(set.unwrap_or_default().split(['_', '.', '@']).next().unwrap_or(""))
}

fn number(name: &str) -> usize {
    LANGUAGES.iter().position(|l| *l == name).map_or(0, |i| i.saturating_sub(1))
}

/// `language` of the config.
pub fn set(name: &str) {
    let var = |v: &str| std::env::var(v).ok();
    let system = name == "system";
    TEXTS.store(if system { of_system(var, "LC_MESSAGES") } else { number(name) }, Relaxed);
    DATES.store(if system { of_system(var, "LC_TIME") } else { number(name) }, Relaxed);
}

fn language(which: &AtomicUsize) -> Option<&'static Language> {
    Some(&**ALL.get(which.load(Relaxed).checked_sub(1)?)?)
}

/// Which one it speaks: its place in [`LANGUAGES`] without "system", so 0 is English.
pub fn number_now() -> usize {
    TEXTS.load(Relaxed)
}

pub fn get(text: &'static str) -> &'static str {
    language(&TEXTS).and_then(|l| l.texts.get(text)).map_or(text, |t| t)
}

/// One that is not from the code, if it is known.
pub fn known(text: &str) -> &str {
    language(&TEXTS).and_then(|l| l.texts.get(text)).map_or(text, |t| t)
}

/// `{}` is the next of `with`, `{1}` the second one.
pub fn fill(text: &'static str, with: &[&dyn Display]) -> String {
    filled(get(text), with)
}

fn filled(text: &str, with: &[&dyn Display]) -> String {
    let (mut out, mut rest, mut next) = (String::new(), text, 0);
    while let Some((before, after)) = rest.split_once('{') {
        let Some((which, after)) = after.split_once('}') else { break };
        let n = which.parse().map_or(next, |n: usize| n.saturating_sub(1));
        next = n + 1;
        out += before;
        out += &with.get(n).map_or(String::new(), ToString::to_string);
        rest = after;
    }
    out + rest
}

/// `strftime`, which has only English names for days and months itself.
pub fn time(format: &str, at: &jiff::Zoned) -> Result<String, String> {
    let named = match language(&DATES) {
        Some(l) => names(format, at.date(), l),
        None => format.into(),
    };
    jiff::fmt::strtime::format(named, at).map_err(|e| e.to_string())
}

fn names(format: &str, at: jiff::civil::Date, l: &Language) -> String {
    let day = |n: usize| l.days[n].get(at.weekday().to_monday_zero_offset() as usize).cloned();
    let month = |n: usize| l.months[n].get(at.month() as usize - 1).cloned();
    let (mut out, mut all) = (String::new(), format.chars());
    while let Some(c) = all.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let what = all.next();
        let name = match what {
            Some('A') => day(0),
            Some('a') => day(1),
            Some('B') => month(0),
            Some('b' | 'h') => month(1),
            _ => None,
        };
        out += &name.unwrap_or_else(|| ['%'].into_iter().chain(what).collect());
    }
    out
}

/// Of a day, without a time.
pub fn date(format: &str, at: jiff::civil::Date) -> String {
    let named = language(&DATES).map_or(format.into(), |l| names(format, at, l));
    at.strftime(&named).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Every text in the code that is translated.
    fn texts() -> BTreeSet<String> {
        let mut all = BTreeSet::new();
        let mut dirs = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        while let Some(dir) = dirs.pop() {
            for f in std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()) {
                if f.is_dir() {
                    dirs.push(f);
                    continue;
                }
                if f.ends_with("words.rs") {
                    continue;
                }
                let code = std::fs::read_to_string(&f).unwrap();
                let own = |i: usize| !code[..i].ends_with(|c: char| c.is_alphanumeric());
                for i in code.match_indices("t!(").map(|m| m.0).filter(|i| own(*i)) {
                    let rest = &code[i + 3..];
                    // (The parser knows how a text in quotes ends.)
                    let rest = rest.trim_start();
                    let end = (1..rest.len())
                        .find(|i| rest.as_bytes()[*i] == b'"' && kdl::parse(&format!("x {}", &rest[..=*i])).is_ok());
                    let Some(end) = end.filter(|_| rest.starts_with('"')) else { continue };
                    all.insert(kdl::parse(&format!("x {}", &rest[..=end])).unwrap()[0].arg_str(0).unwrap().into());
                }
            }
        }
        all.extend(crate::power::ITEMS.iter().map(|n| n.1.into()));
        all.extend(crate::launcher::OWN.iter().map(|n| n.0.into()));
        all.extend(crate::rules::SWITCHES.iter().map(|s| s.2.into()));
        all.extend(crate::settings::headings().map(String::from));
        // From other programs: power-profiles-daemon, the groups of keys of uwc.
        all.extend(
            ["power saver", "balanced", "performance", "Programs", "Tiling", "Tags", "System"].map(String::from),
        );
        all
    }

    #[test]
    fn every_text_is_in_every_language() {
        let texts = texts();
        assert!(texts.len() > 150, "{}", texts.len());
        let holes = |s: &str| (0..4).filter(|n| filled(s, &marks()).contains(MARKS[*n])).collect::<Vec<_>>();
        for (name, l) in LANGUAGES[2..].iter().zip(&ALL) {
            let missing: Vec<_> = texts.iter().filter(|t| !l.texts.contains_key(*t)).collect();
            assert!(missing.is_empty(), "lang/{name}.kdl has not: {missing:#?}");
            let old: Vec<_> = l.texts.keys().filter(|t| !texts.contains(*t)).collect();
            assert!(old.is_empty(), "nothing says this any more, in lang/{name}.kdl: {old:#?}");
            for (en, other) in &l.texts {
                assert_eq!(holes(en), holes(other), "{name}: {en}");
                assert!(!other.is_empty() && en.ends_with(' ') == other.ends_with(' '), "{name}: {en}");
            }
            for (all, n) in [(&l.days, 7), (&l.months, 12)] {
                assert!(all.iter().all(|a| a.len() == n && !a.iter().any(|w| w.contains('%'))), "{name}");
            }
        }
    }

    const MARKS: [&str; 4] = ["<1>", "<2>", "<3>", "<4>"];
    fn marks() -> [&'static dyn Display; 4] {
        [&MARKS[0], &MARKS[1], &MARKS[2], &MARKS[3]]
    }

    #[test]
    fn texts_with_something_in_them() {
        assert_eq!(filled("{} of {}", &[&1, &"b"]), "1 of b");
        assert_eq!(filled("{2} van {1}, {", &[&1, &"{}"]), "{} van 1, {");
        assert_eq!((fill("missed {}", &[&3]), get("Keys")), ("missed 3".into(), "Keys"));
    }

    #[test]
    fn the_language_of_the_system() {
        let with = |all: &'static [(&str, &str)]| move |v: &str| all.iter().find(|a| a.0 == v).map(|a| a.1.to_string());
        assert_eq!(of_system(with(&[("LANG", "nl_NL.UTF-8")]), "LC_TIME"), 1);
        assert_eq!(of_system(with(&[("LANG", "en_US.UTF-8"), ("LC_TIME", "de_AT")]), "LC_TIME"), 2);
        assert_eq!(of_system(with(&[("LC_ALL", "C"), ("LANG", "nl")]), "LC_TIME"), 0);
        assert_eq!(of_system(with(&[("LC_ALL", ""), ("LANG", "es")]), "LC_MESSAGES"), 4);
        assert_eq!((of_system(with(&[]), "LC_TIME"), number("system"), number("en")), (0, 0, 0));
    }

    #[test]
    fn names_of_days_and_months() {
        let day = jiff::civil::date(2026, 12, 30);
        assert_eq!(names("%a %-d %b, %A %B %%a %H", day, &ALL[0]), "wo %-d dec, woensdag december %%a %H");
        assert_eq!(names("%A %-d %B", day, &ALL[2]), "mercredi %-d décembre");
        assert_eq!(date("%A %-d %B", day), "Wednesday 30 December");
    }
}
