//! Emoji and other signs by their names, for the launcher: `:heart`, `:arrow`. The names are in symbols.tsv, a line for
//! each: the sign, its name, other words for it, and its name in Dutch, German, French and Spanish where that differs.

use crate::apps::{App, Used};

/// Before the sign in the `id` of one.
pub const SIGN: &str = "sign:";
/// More than this nobody goes through.
const MOST: usize = 200;

struct Sign {
    it: &'static str,
    name: &'static str,
    /// In the language that is set, if it is another one there.
    own: &'static str,
    words: &'static str,
}

fn all(language: usize) -> impl Iterator<Item = Sign> {
    include_str!("symbols.tsv").lines().filter_map(move |l| {
        let mut parts = l.split('\t');
        let (it, name, words) = (parts.next()?, parts.next()?, parts.next()?);
        let own = language.checked_sub(1).and_then(|n| parts.nth(n)).unwrap_or("");
        Some(Sign { it, name, own, words })
    })
}

/// How well this name fits: all of it, one of its words, or how one begins.
fn fits(name: &str, w: &str) -> f64 {
    let mut parts = name.split(|c: char| !c.is_alphanumeric());
    if name == w {
        100.0
    } else if parts.clone().any(|p| p == w) {
        60.0
    } else if parts.any(|p| p.starts_with(w)) {
        40.0
    } else {
        0.0
    }
}

/// Those that fit what is typed after the colon, the best first; of nothing, those used most and then as they come.
pub fn search(typed: &str, used: &Used, language: usize) -> Vec<App> {
    let typed = typed.to_lowercase();
    let score = |s: &Sign| {
        let (name, own) = (s.name.to_lowercase(), s.own.to_lowercase());
        let mut sum = 0.0;
        for w in typed.split_whitespace() {
            let best = fits(&name, w).max(fits(&own, w)).max(fits(s.words, w).min(60.0) / 2.0);
            if best == 0.0 {
                return None;
            }
            sum += best;
        }
        // Of two that fit as well the shorter name.
        let long = if s.own.is_empty() { &name } else { &own }.chars().count();
        let long = if typed.trim().is_empty() { 0.0 } else { long as f64 / 100.0 };
        Some(sum - long + 15.0 * (1.0 + used.worth(&format!("{SIGN}{}", s.it))).ln())
    };
    let mut found: Vec<_> = all(language).filter_map(|s| Some((score(&s)?, s))).collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let app = |(_, s): (f64, Sign)| App {
        id: format!("{SIGN}{}", s.it),
        name: format!("{}  {}", s.it, if s.own.is_empty() { s.name } else { s.own }),
        ..App::default()
    };
    found.into_iter().take(MOST).map(app).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn found_by_their_names() {
        let first = |typed: &str, language| search(typed, &Used::default(), language).first().map(|a| a.name.clone());
        for (typed, want) in
            [("red heart", "❤️  red heart"), ("rightwards arrow", "→  rightwards arrow"), ("euro sign", "€  euro sign")]
        {
            assert_eq!(first(typed, 0).as_deref(), Some(want), "{typed}");
        }
        assert_eq!(first("rood hart", 1).as_deref(), Some("❤️  rood hart"));
        assert_eq!(first("red heart", 1).as_deref(), Some("❤️  rood hart"), "in English too");
        assert!(first("tada", 0).is_some_and(|n| n.contains("party popper")), "by another word for it");
        assert_eq!((first("no such thing", 0), search("", &Used::default(), 0).len()), (None, MOST));
    }

    #[test]
    fn every_line_is_whole() {
        for l in include_str!("symbols.tsv").lines() {
            assert_eq!(l.split('\t').count(), 7, "{l}");
        }
    }

    #[test]
    fn used_ones_come_first() {
        let mut used = Used::default();
        used.started("sign:→");
        assert_eq!(search("", &used, 0)[0].name, "→  rightwards arrow");
    }
}
