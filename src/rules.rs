//! Rules for the windows of a program, in uwc's config: `rule { match app-id="mpv"; open { tag 3; } }`. Only rules that
//! match nothing else are looked at and changed; what else is in them stays as it is.

use crate::edit::{self, quoted, way};
use crate::kdl::{self, Node};

/// What can be turned on and off, in `open { }`: its name there, the value that says so, and what it is called.
pub const SWITCHES: [(&str, &str, &str); 6] = [
    ("float", "true", "Not in the tiling layouts"),
    ("above", "true", "Over the other windows"),
    ("pinned", "true", "Stays on the screen"),
    ("maximized", "true", "Opens as large as the screen"),
    ("minimized", "true", "Opens hidden"),
    ("focus", "false", "Does not take the keyboard"),
];

/// It is for this program, and for nothing more particular.
fn is_for(n: &Node, app: &str) -> bool {
    let matches: Vec<_> = n.kids.iter().filter(|k| k.name == "match").collect();
    let [m] = matches[..] else { return false };
    let only = matches!(&m.props[..], [(name, v)] if name == "app-id" && v.as_str() == Some(app));
    n.name == "rule" && only && m.args.is_empty() && !n.kids.iter().any(|k| k.name == "exclude")
}

fn part<'a>(text: &'a str, n: &Node) -> &'a str {
    &text[n.at.all.clone()]
}

/// What is set for it, as it is written there: the last rule that says so counts.
pub fn get(text: &str, app: &str, name: &str) -> Option<String> {
    let nodes = kdl::parse(text).ok()?;
    let all = nodes.iter().rev().filter(|n| is_for(n, app));
    all.filter_map(|n| edit::get(part(text, n), &way(&["rule", "open", name]))).next()
}

/// Whether that switch is on. (`pinned` alone is as good as `pinned true`.)
pub fn is_on(text: &str, app: &str, (name, value, _): (&str, &str, &str)) -> bool {
    get(text, app, name).is_some_and(|v| v == value || (v.is_empty() && value == "true"))
}

/// Those that have something of this set.
pub fn programs(text: &str) -> Vec<String> {
    let mut all = Vec::new();
    for n in kdl::parse(text).unwrap_or_default() {
        let app = n.kids.iter().find(|k| k.name == "match").and_then(|m| m.props.first()?.1.as_str().map(String::from));
        let Some(app) = app.filter(|a| is_for(&n, a) && !all.contains(a)) else { continue };
        if tag(text, &app).is_some() || SWITCHES.iter().any(|s| is_on(text, &app, *s)) {
            all.push(app);
        }
    }
    all
}

/// The tag that they open on, if it is one.
pub fn tag(text: &str, app: &str) -> Option<u32> {
    get(text, app, "tag")?.parse().ok()
}

/// The text with that set, or (None) not set any more.
pub fn set(text: &str, app: &str, name: &str, value: Option<&str>) -> Result<String, String> {
    let to = way(&["rule", "open", name]);
    let ours =
        |text: &str| Ok::<_, String>(kdl::parse(text)?.into_iter().filter(|n| is_for(n, app)).collect::<Vec<_>>());
    let Some(value) = value else {
        let mut text = text.to_string();
        // (From the last one on, so that the places of those before it stay right.)
        for n in ours(&text)?.iter().rev() {
            let left = edit::unset(part(&text, n), &to)?;
            let bare = kdl::parse(&left)?.first().is_some_and(|n| n.kids.iter().all(|k| k.name == "match"));
            // (A comment in it is a reason to leave it.)
            text = if bare && !left.contains("//") {
                edit::take(&text, n)
            } else {
                edit::put(&text, n.at.all.clone(), &left)
            };
        }
        return Ok(text);
    };
    let ours = ours(text)?;
    let has = |n: &&Node| edit::get(part(text, n), &to).is_some();
    let new = match ours.iter().rev().find(has).or(ours.last()) {
        Some(n) => edit::put(text, n.at.all.clone(), &edit::set(part(text, n), &to, value)?),
        None => {
            let rule =
                format!("rule {{\n    match app-id={}\n    open {{\n        {name} {value}\n    }}\n}}", quoted(app));
            edit::at_the_end(text, &rule)
        }
    };
    match get(&new, app, name) {
        Some(v) if v == value => Ok(new),
        _ => Err("it could not be put into the file".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "// mine\noptions { border-width 2; }\nrule {\n    match app-id=\"mpv\"\n    open { pinned; size 640 360; }\n    opacity 1\n}\nrule { match app-id=\"mpv\" title=\"x\"; open { tag 9; }; }\n";

    #[test]
    fn read() {
        assert!(is_on(FILE, "mpv", SWITCHES[2]) && !is_on(FILE, "mpv", SWITCHES[0]));
        assert_eq!((tag(FILE, "mpv"), tag(FILE, "foot")), (None, None), "that one is for a title too");
    }

    #[test]
    fn a_new_one_comes_and_goes() {
        let new = set(FILE, "org.foot", "tag", Some("3")).unwrap();
        assert_eq!(
            new,
            format!("{FILE}\nrule {{\n    match app-id=\"org.foot\"\n    open {{\n        tag 3\n    }}\n}}\n")
        );
        let both = set(&new, "org.foot", "focus", Some("false")).unwrap();
        assert!(tag(&both, "org.foot") == Some(3) && is_on(&both, "org.foot", SWITCHES[5]));
        assert_eq!(tag(&set(&both, "org.foot", "tag", Some("5")).unwrap(), "org.foot"), Some(5));
        assert_eq!(set(&set(&both, "org.foot", "focus", None).unwrap(), "org.foot", "tag", None).unwrap(), FILE);
    }

    #[test]
    fn what_else_is_in_it_stays() {
        let new = set(FILE, "mpv", "tag", Some("2")).unwrap();
        assert!(
            new.contains("open { pinned; size 640 360; tag 2; }") && new.contains("title=\"x\"; open { tag 9; }"),
            "{new}"
        );
        assert_eq!(set(&new, "mpv", "tag", None).unwrap().matches("tag").count(), 1);
        let off = set(FILE, "mpv", "pinned", None).unwrap();
        assert!(!is_on(&off, "mpv", SWITCHES[2]) && off.contains("size 640 360") && off.contains("opacity 1"), "{off}");
    }
}
