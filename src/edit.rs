//! Changes one setting in a config file, and nothing else in it: comments, order and spaces stay as somebody wrote them.

use std::io::Write;
use std::path::Path;

use crate::kdl::{self, Node};

/// A block or a setting: its name, and the text after that when there can be more of them (`monitor "DP-1"`).
#[derive(Clone, PartialEq, Debug)]
pub struct Step {
    pub name: String,
    pub of: Option<String>,
}

pub type Way = Vec<Step>;

/// `way(&["bar", "height"])`; "monitor DP-1" is the monitor of that name.
pub fn way(steps: &[&str]) -> Way {
    let step = |s: &&str| match s.split_once(' ') {
        Some((name, of)) => Step { name: name.into(), of: Some(of.into()) },
        None => Step { name: (*s).into(), of: None },
    };
    steps.iter().map(step).collect()
}

/// A text as it is written there.
pub fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
}

fn fits(n: &Node, s: &Step) -> bool {
    n.name == s.name
        && s.of.as_ref().is_none_or(|of| {
            let number = n.args.first().and_then(kdl::Val::as_num);
            n.arg_str(0) == Some(of) || number.is_some_and(|x| of.parse() == Ok(x))
        })
}

/// A setting: on a line of its own in a block, or `name=value` behind the name of that.
enum Found<'a> {
    Line(&'a Node),
    Property(&'a Node, usize),
}

/// The last place where it is set: that one counts.
fn find<'a>(nodes: &'a [Node], way: &[Step]) -> Option<Found<'a>> {
    let (first, rest) = way.split_first()?;
    nodes.iter().rev().filter(|n| fits(n, first)).find_map(|n| match rest {
        [] => Some(Found::Line(n)),
        [last] => find(&n.kids, rest).or_else(|| {
            let i = n.props.iter().rposition(|p| p.0 == last.name && last.of.is_none())?;
            Some(Found::Property(n, i))
        }),
        _ => find(&n.kids, rest),
    })
}

/// How it is written there now, if it is.
pub fn get(text: &str, way: &[Step]) -> Option<String> {
    let nodes = kdl::parse(text).ok()?;
    Some(match find(&nodes, way)? {
        // (The text after a name that tells which one it is, is no value.)
        Found::Line(n) => text[n.at.args.clone()].trim().to_string(),
        Found::Property(n, i) => text[n.at.props[i].clone()].to_string(),
    })
}

/// The deepest block on the way that is there, and how many steps that is.
fn deepest<'a>(nodes: &'a [Node], way: &[Step]) -> Option<(&'a Node, usize)> {
    let (first, rest) = way.split_first().filter(|w| !w.1.is_empty())?;
    let all = nodes.iter().rev().filter(|n| fits(n, first));
    all.map(|n| deepest(&n.kids, rest).map_or((n, 1), |(n, deep)| (n, deep + 1))).max_by_key(|f| f.1)
}

/// The spaces that a line begins with.
fn indent(text: &str, at: usize) -> &str {
    let line = &text[text[..at].rfind('\n').map_or(0, |i| i + 1)..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

pub fn put(text: &str, at: std::ops::Range<usize>, new: &str) -> String {
    format!("{}{new}{}", &text[..at.start], &text[at.end..])
}

/// A block in a block, and in the last of them the setting: on lines of their own that begin with `before`, or (None)
/// all on one.
fn blocks(way: &[Step], value: &str, before: Option<&str>) -> String {
    let (first, rest) = way.split_first().expect("a way has steps");
    let name = match &first.of {
        // (A tag is told apart by its number, which is written as one.)
        Some(of) if of.parse::<u32>().is_ok() => format!("{} {of}", first.name),
        Some(of) => format!("{} {}", first.name, quoted(of)),
        None => first.name.clone(),
    };
    match (rest, before) {
        ([], _) => format!("{}{} {value}", before.unwrap_or(""), first.name).trim_end().to_string(),
        (_, Some(b)) => format!("{b}{name} {{\n{}\n{b}}}", blocks(rest, value, Some(&format!("{b}    ")))),
        (_, None) => format!("{name} {{ {}; }}", blocks(rest, value, None)),
    }
}

/// Puts something new at the end of a block. `new` gets what its lines begin with, or None if it is to be one line.
pub fn into_block(text: &str, n: &Node, new: impl Fn(Option<&str>) -> String) -> String {
    match &n.at.block {
        Some(b) if text[b.clone()].contains('\n') => {
            // On a line of its own at the end, as far in as the others.
            let end = b.start + text[b.clone()].trim_end().len();
            // (There may be a comment behind the last one.)
            let end = end.max(text[..b.end].rfind('\n').unwrap_or(end));
            let before = n.kids.last().map_or_else(
                || format!("{}    ", indent(text, n.at.all.start)),
                |k| indent(text, k.at.all.start).to_string(),
            );
            put(text, end..end, &format!("\n{}", new(Some(&before))))
        }
        Some(b) => {
            let inside = text[b.clone()].trim();
            let end = if inside.is_empty() || inside.ends_with([';', '}']) { "" } else { ";" };
            let new = new(None);
            let gap = if inside.is_empty() { "" } else { " " };
            let last = if new.ends_with('}') { "" } else { ";" };
            put(text, b.clone(), &format!(" {inside}{end}{gap}{new}{last} "))
        }
        None => {
            let before = indent(text, n.at.all.start).to_string();
            let inside = new(Some(&format!("{before}    ")));
            put(text, n.at.all.end..n.at.all.end, &format!(" {{\n{inside}\n{before}}}"))
        }
    }
}

/// Puts a new block or setting at the end of the file.
pub fn at_the_end(text: &str, new: &str) -> String {
    let gap = if text.is_empty() || text.ends_with("\n\n") {
        ""
    } else if text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    format!("{text}{gap}{new}\n")
}

/// The text with this setting set to `value`, which is written as it is in the file.
pub fn set(text: &str, way: &[Step], value: &str) -> Result<String, String> {
    let nodes = kdl::parse(text)?;
    let one = kdl::parse(&format!("x {value}")).is_ok_and(|n| n.len() == 1 && n[0].args.len() == 1);
    let new = match find(&nodes, way) {
        Some(Found::Line(n)) if n.args.is_empty() => put(text, n.at.args.clone(), &format!(" {value}")),
        Some(Found::Line(n)) => put(text, n.at.args.clone(), value),
        Some(Found::Property(n, i)) if one => put(text, n.at.props[i].clone(), value),
        // (More than one value has no room there.)
        Some(Found::Property(..)) => return set(&unset(text, way)?, way, value),
        None => match deepest(&nodes, way) {
            Some((n, deep)) => into_block(text, n, |before| blocks(&way[deep..], value, before)),
            None => at_the_end(text, &blocks(way, value, Some(""))),
        },
    };
    // (It is somebody's file: better nothing than something else.)
    let same = |s: &str| kdl::parse(&format!("x {s}")).ok().map(|n| n[0].args.clone());
    match get(&new, way) {
        Some(now) if same(&now) == same(value) => Ok(new),
        _ => Err("it could not be put into the file".into()),
    }
}

/// From `start` to `end`, and what only belonged to that: its line, and the comment behind it, if there is nothing else
/// on that.
fn with_line(text: &str, start: usize, mut end: usize) -> std::ops::Range<usize> {
    end += text[end..].len() - text[end..].trim_start_matches([' ', '\t', ';']).len();
    let line = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let rest = text[end..].find('\n').map_or(text.len(), |i| end + i);
    if text[line..start].trim().is_empty() && (rest == end || text[end..].starts_with("//")) {
        line..(rest + 1).min(text.len())
    } else {
        start..end
    }
}

/// The text without this, its line and the empty line that came before it.
pub fn take(text: &str, n: &Node) -> String {
    let mut at = with_line(text, n.at.all.start, n.at.all.end);
    let rest = &text[at.end..];
    if text[..at.start].ends_with("\n\n") && (rest.is_empty() || rest.starts_with('\n')) {
        at.start -= 1;
    }
    put(text, at, "")
}

/// A block at the end of the way that has nothing in it, not even a comment.
fn empty<'a>(nodes: &'a [Node], text: &str, way: &[Step]) -> Option<&'a Node> {
    let (first, rest) = way.split_first()?;
    nodes.iter().filter(|n| fits(n, first)).find_map(|n| {
        let bare = n.props.is_empty() && n.args.len() == usize::from(first.of.is_some());
        let nothing = n.at.block.as_ref().is_some_and(|b| text[b.clone()].trim().is_empty());
        if rest.is_empty() {
            (bare && nothing).then_some(n)
        } else {
            empty(&n.kids, text, rest)
        }
    })
}

/// The text without it: every place where it is set, and the blocks around it that have nothing else in them.
pub fn unset(text: &str, way: &[Step]) -> Result<String, String> {
    let mut text = text.to_string();
    for _ in 0..100 {
        let nodes = kdl::parse(&text)?;
        let at = match find(&nodes, way) {
            None => return Ok(text),
            Some(Found::Line(n)) => with_line(&text, n.at.all.start, n.at.all.end),
            Some(Found::Property(n, i)) => {
                let value = n.at.props[i].clone();
                // Its name is before that, and the space before that.
                let from = text[..value.start].trim_end_matches('=').trim_end_matches(|c: char| !c.is_whitespace());
                from.trim_end().len()..value.end
            }
        };
        text = put(&text, at, "");
        for deep in (1..way.len()).rev() {
            let nodes = kdl::parse(&text)?;
            let Some(n) = empty(&nodes, &text, &way[..deep]) else { break };
            text = take(&text, n);
        }
    }
    Err("it is in there too often".into())
}

#[derive(Debug)]
pub struct Wrong {
    pub what: String,
    /// The file is not for us to change.
    pub read_only: bool,
}

impl<T: Into<String>> From<T> for Wrong {
    fn from(what: T) -> Self {
        Self { what: what.into(), read_only: false }
    }
}

/// Writes it to the file that this is or leads to (a link into somebody's dotfiles stays a link), if `check` finds
/// nothing wrong with it: that gets a file next to it, so that what it includes is found.
pub fn write(file: &Path, text: &str, check: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), Wrong> {
    let wrong = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => Wrong {
            what: format!("{} cannot be changed: something else makes it (Home Manager?)", file.display()),
            read_only: true,
        },
        _ => format!("{}: {e}", file.display()).into(),
    };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(wrong)?;
    }
    let real = std::fs::canonicalize(file).unwrap_or(file.into());
    let new = real.with_extension("kdl-new");
    // (On the disk before it takes the place of the old one: after a power cut there is one or the other, whole.)
    let save =
        || std::fs::File::create(&new).and_then(|mut f| f.write_all(text.as_bytes()).and_then(|()| f.sync_all()));
    let done = save().map_err(wrong).and_then(|()| Ok(check(&new)?)).and_then(|()| {
        if let Ok(old) = std::fs::metadata(&real) {
            std::fs::set_permissions(&new, old.permissions()).map_err(wrong)?;
        }
        std::fs::rename(&new, &real).map_err(wrong)
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "\
// Mine.
bar {
    height 30 // px
    // Not here:
    // position \"bottom\"
    left \"tags\" \"title\"
}
colors background=\"#102030\" accent=\"#ff0000\"
canvas { width 500; tags false }
options {
    gap 1
}
options { gap 2; }
";

    #[test]
    fn a_tag_by_its_number() {
        let at = way(&["tag 2", "background-image"]);
        let new = set("tag 1 { name \"a\"; }\n", &at, "\"/p.png\"").unwrap();
        assert!(new.contains("tag 2 {\n    background-image \"/p.png\"\n}"), "{new}");
        let other = set(&new, &at, "\"/q.png\"").unwrap();
        assert_eq!(get(&other, &at), Some("\"/q.png\"".into()));
        assert_eq!(get(&other, &way(&["tag 1", "background-image"])), None);
        assert_eq!(unset(&other, &at).unwrap().trim_end(), "tag 1 { name \"a\"; }");
    }

    #[test]
    fn a_value_is_replaced_where_it_is() {
        let s = |w: &[&str], v: &str| set(FILE, &way(w), v).unwrap();
        assert_eq!(s(&["bar", "height"], "40"), FILE.replace("height 30 // px", "height 40 // px"));
        assert_eq!(s(&["bar", "left"], "\"title\""), FILE.replace("\"tags\" \"title\"", "\"title\""));
        assert_eq!(s(&["colors", "background"], "\"#000\""), FILE.replace("#102030", "#000"));
        assert_eq!(s(&["options", "gap"], "3"), FILE.replace("gap 2", "gap 3"), "the last one counts");
        assert_eq!(get(FILE, &way(&["bar", "left"])).as_deref(), Some("\"tags\" \"title\""));
        assert_eq!(get(FILE, &way(&["colors", "accent"])).as_deref(), Some("\"#ff0000\""));
        assert_eq!(get(FILE, &way(&["bar", "position"])), None);
    }

    #[test]
    fn a_new_one_comes_with_the_others() {
        let s = |w: &[&str], v: &str| set(FILE, &way(w), v).unwrap();
        let one = s(&["bar", "position"], "\"bottom\"");
        assert_eq!(one, FILE.replace("\"title\"\n}", "\"title\"\n    position \"bottom\"\n}"));
        assert_eq!(
            s(&["canvas", "height"], "9"),
            FILE.replace("{ width 500; tags false }", "{ width 500; tags false; height 9; }")
        );
        assert_eq!(s(&["colors", "text"], "\"#fff\""), {
            FILE.replace("\"#ff0000\"\n", "\"#ff0000\" {\n    text \"#fff\"\n}\n")
        });
        assert_eq!(s(&["idle", "dim"], "\"5m\""), format!("{FILE}\nidle {{\n    dim \"5m\"\n}}\n"));
        assert_eq!(set("", &way(&["border"]), "2").unwrap(), "border 2\n");
        let monitor = way(&["monitor DP-1", "scale"]);
        let text = set("monitor \"DP-2\" {\n  scale 1\n}\n", &monitor, "2").unwrap();
        assert_eq!(text, "monitor \"DP-2\" {\n  scale 1\n}\n\nmonitor \"DP-1\" {\n    scale 2\n}\n");
        let deep = way(&["input", "keyboard", "xkb-layout"]);
        let text = set("input {\n  mouse { x 1; }\n}", &deep, "\"us,de\"").unwrap();
        assert_eq!(text, "input {\n  mouse { x 1; }\n  keyboard {\n      xkb-layout \"us,de\"\n  }\n}");
        assert_eq!(set("a { }", &way(&["a", "b"]), "1").unwrap(), "a { b 1; }");
        assert_eq!(set("a {\n}\n", &way(&["a", "b"]), "1").unwrap(), "a {\n    b 1\n}\n");
        assert_eq!(
            set("a {\n    c 1 // one\n}\n", &way(&["a", "b"]), "1").unwrap(),
            "a {\n    c 1 // one\n    b 1\n}\n"
        );
    }

    #[test]
    fn a_flag_and_a_property_with_more_values() {
        assert_eq!(set("m { hdr; }", &way(&["m", "hdr"]), "false").unwrap(), "m { hdr false; }");
        assert_eq!(get("m { hdr; }", &way(&["m", "hdr"])).as_deref(), Some(""));
        assert_eq!(set("b left=\"a\" x=1", &way(&["b", "left"]), "\"a\" \"b\"").unwrap(), {
            "b x=1 {\n    left \"a\" \"b\"\n}"
        });
    }

    #[test]
    fn taken_away_with_its_line() {
        let u = |w: &[&str]| unset(FILE, &way(w)).unwrap();
        assert_eq!(u(&["bar", "height"]), FILE.replace("    height 30 // px\n", ""));
        assert_eq!(u(&["canvas", "width"]), FILE.replace("width 500; ", ""));
        assert_eq!(u(&["canvas", "tags"]), FILE.replace("tags false ", ""));
        assert_eq!(u(&["colors", "background"]), FILE.replace(" background=\"#102030\"", ""));
        assert_eq!(u(&["options", "gap"]), FILE.replace("options {\n    gap 1\n}\noptions { gap 2; }\n", ""));
        assert_eq!(u(&["not", "there"]), FILE);
        let u = |text: &str, w: &[&str]| unset(text, &way(w)).unwrap();
        assert_eq!(u("a {\n    // why\n    b 1\n}\n", &["a", "b"]), "a {\n    // why\n}\n");
        assert_eq!(u("a c=1 { b 1; }\n", &["a", "b"]), "a c=1 { }\n");
    }

    #[test]
    fn as_it_was_after_there_and_back() {
        for text in [FILE, "", "a 1\n", "bar { left \"x\"; }\n", "monitor \"DP-1\" {\n    scale 1\n}\n"] {
            for w in
                [&["idle", "dim"][..], &["bar", "tags", "show"], &["monitor DP-1", "mode"], &["input", "keyboard", "a"]]
            {
                let there = set(text, &way(w), "1").unwrap();
                assert_eq!(unset(&there, &way(w)).unwrap(), text, "{w:?} in\n{there}");
            }
        }
        let one = set("bar { left \"x\"; }", &way(&["bar", "tags", "show"]), "\"all\"").unwrap();
        assert_eq!(one, "bar { left \"x\"; tags { show \"all\"; } }");
        let two = set(&one, &way(&["bar", "height"]), "3").unwrap();
        assert_eq!(two, "bar { left \"x\"; tags { show \"all\"; } height 3; }");
    }

    #[test]
    fn a_link_stays_a_link() {
        let dir = std::env::temp_dir().join(format!("oblong-edit-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("dots")).unwrap();
        let (real, link) = (dir.join("dots/config.kdl"), dir.join("config.kdl"));
        std::fs::write(&real, "a 1").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write(&link, "a 2", |_| Ok(())).unwrap();
        assert_eq!(write(&link, "a 3", |_| Err("no".into())).unwrap_err().what, "no");
        assert!(link.is_symlink() && std::fs::read_to_string(&real).unwrap() == "a 2");
        write(&dir.join("new/config.kdl"), "b", |f| f.exists().then_some(()).ok_or(String::new())).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("new/config.kdl")).unwrap(), "b");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
