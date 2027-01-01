//! The keys of uwc in the settings window: which there are, and another key for one of them in uwc's config. uwc tells
//! how each is written (`uwc msg binds`), and what would be there without the config; the file is changed here.

use serde::Deserialize;
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use xkbcommon::xkb;

use super::model::{App, Item, Kind, PAGES};
use crate::edit::{self, way};
use crate::kdl::{self, Node};

/// The answer to `binds`.
#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Binds {
    /// For people to read: those that belong together are one line.
    pub lines: Vec<crate::uwc::Bind>,
    binds: Vec<One>,
    /// What there would be without the `binds { }` in the config file itself.
    under: Vec<One>,
    mod_key: String,
}

#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
struct One {
    mode: Option<String>,
    shown: String,
    what: String,
    group: String,
    action: String,
    /// `Mod+T title="Terminal" { spawn "foot"; }`
    config: String,
}

/// A bind that can get another key.
#[derive(Clone, PartialEq, Debug)]
pub struct Bind {
    /// The key it has now, as it is written, if it has one.
    pub key: Option<String>,
    /// The key it comes with, when that is not the one it has.
    first: Option<String>,
    /// What is written after the key.
    rest: String,
    /// Whether the config itself has something for its key.
    own: bool,
}

impl Bind {
    /// A new one that runs a command.
    pub fn command(command: &str) -> Self {
        let rest = format!("{{ spawn-sh {}; }}", edit::quoted(command));
        Self { key: None, first: None, rest, own: false }
    }

    pub fn line(&self, key: &str) -> String {
        format!("{key} {}", self.rest)
    }
}

/// What sets a bind off: Super, Alt, Ctrl and Shift, the key, and whether it is about letting go.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Trigger([bool; 4], u32, bool);

const MODS: [(&str, usize); 7] =
    [("Super", 0), ("Logo", 0), ("Win", 0), ("Alt", 1), ("Ctrl", 2), ("Control", 2), ("Shift", 3)];

fn lower(k: u32) -> u32 {
    if (0x41..=0x5a).contains(&k) {
        k + 0x20
    } else {
        k
    }
}

/// None: a button of the mouse, or nothing that is known.
fn trigger(key: &str, mod_key: &str, release: Option<bool>) -> Option<Trigger> {
    let of = |m: &str| {
        let m = if m == "Mod" { mod_key } else { m };
        MODS.iter().find(|o| o.0 == m).map(|o| o.1)
    };
    let (before, last) = key.rsplit_once('+').unwrap_or(("", key));
    let mut mods = [false; 4];
    for m in before.split('+').filter(|m| !m.is_empty()) {
        mods[of(m)?] = true;
    }
    let tap = of(last).map(|m| ["Super_L", "Alt_L", "Control_L", "Shift_L"][m]);
    let name = tap.unwrap_or(last);
    if name.contains('\0') {
        return None;
    }
    let sym = xkb::keysym_from_name(name, xkb::KEYSYM_CASE_INSENSITIVE).raw();
    (sym != 0).then(|| Trigger(mods, lower(sym), release.unwrap_or(tap.is_some())))
}

fn trigger_of(n: &Node, mod_key: &str) -> Option<Trigger> {
    let release = n.props.iter().find(|p| p.0 == "on-release").map(|p| p.1 == kdl::Val::Bool(true));
    trigger(&n.name, mod_key, release)
}

fn is_none(n: &Node) -> bool {
    n.kids.first().is_some_and(|k| k.name == "none")
}

/// Its key as it is written, and what comes after that.
fn parts(line: &str) -> Option<(Node, String)> {
    let n = kdl::parse(line).ok()?.into_iter().next()?;
    let rest = line[n.at.args.start..].trim().to_string();
    Some((n, rest))
}

/// The `binds { }` in the file itself.
fn sections(nodes: &[Node]) -> impl DoubleEndedIterator<Item = &Node> {
    nodes.iter().filter(|n| n.name == "binds")
}

/// They take the place of the ones that uwc comes with, instead of going over them.
fn only_these(nodes: &[Node]) -> bool {
    let over = |n: &Node| n.props.iter().any(|p| p.0 == "defaults" && p.1 == kdl::Val::Bool(true));
    sections(nodes).next().is_some() && !sections(nodes).any(over)
}

/// Whether a file has keys at all.
pub fn any_in(text: &str) -> bool {
    sections(&kdl::parse(text).unwrap_or_default()).next().is_some()
}

/// Whether the keys in a file are the only ones.
pub fn only_in(text: &str) -> bool {
    only_these(&kdl::parse(text).unwrap_or_default())
}

impl Binds {
    /// Those that always work, with their key and the rest of them.
    fn read<'a>(&self, all: &'a [One]) -> Vec<(Trigger, Node, String, &'a One)> {
        let one = |o: &'a One| {
            let (n, rest) = parts(&o.config)?;
            Some((trigger_of(&n, &self.mod_key)?, n, rest, o))
        };
        let mut seen = Vec::new();
        let all = all.iter().filter(|o| o.mode.is_none()).filter_map(one);
        // (Of two for one key the first works.)
        all.filter(|b| {
            !seen.contains(&b.0) && {
                seen.push(b.0);
                true
            }
        })
        .collect()
    }

    /// What is on such a key now, other than `but`, and as which of them.
    pub fn on<'a>(&self, keys: &'a [String], but: &Bind) -> Option<(&'a String, String)> {
        let mine = but.key.as_ref().and_then(|k| self.trigger(k, but));
        let all = self.read(&self.binds);
        keys.iter().find_map(|k| {
            let wanted = self.trigger(k, but).filter(|t| Some(*t) != mine)?;
            Some((k, all.iter().find(|b| b.0 == wanted)?.3.what.clone()))
        })
    }

    /// The key of this bind, or that of it if it were on this key.
    fn trigger(&self, key: &str, bind: &Bind) -> Option<Trigger> {
        trigger_of(&parts(&bind.line(key))?.0, &self.mod_key)
    }

    pub fn same(&self, key: &str, bind: &Bind) -> bool {
        bind.key.as_ref().is_some_and(|k| self.trigger(k, bind) == self.trigger(key, bind))
    }

    /// For the page. `text` is uwc's config.
    pub fn items(&self, text: &str) -> Vec<Item> {
        if self.binds.iter().all(|b| b.config.is_empty()) {
            return Vec::new();
        }
        let nodes = kdl::parse(text).unwrap_or_default();
        let own: Vec<_> = sections(&nodes).flat_map(|n| &n.kids).filter_map(|n| trigger_of(n, &self.mod_key)).collect();
        let now = self.read(&self.binds);
        let under = if only_these(&nodes) { Vec::new() } else { self.read(&self.under) };
        let stays = |u: &(Trigger, Node, String, &One)| now.iter().any(|b| b.0 == u.0 && b.2 == u.2);
        // The ones that lost their key: they may have another now.
        let mut lost: Vec<_> = under.iter().filter(|u| !stays(u)).collect();
        let mut all = vec![Item {
            app: App::Uwc,
            way: way(&["binds"]),
            page: page(),
            group: "A key of your own".into(),
            name: "New: run a command".into(),
            kind: Kind::Command,
            value: String::new(),
            default: String::new(),
            about: t!("what it runs is typed first, and then you press the key for it").into(),
            more: String::new(),
        }];
        let mut add =
            |key: Option<&Node>, first: Option<&(Trigger, Node, String, &One)>, rest: &str, one: &One, own| {
                let value = if key.is_some() { one.shown.clone() } else { String::new() };
                let mut what = one.what.chars();
                all.push(Item {
                    app: App::Uwc,
                    way: way(&["binds", &key.or(first.map(|f| &f.1)).map_or(String::new(), |n| n.name.clone())]),
                    page: page(),
                    group: one.group.clone(),
                    name: what.next().map_or(String::new(), |c| c.to_uppercase().chain(what).collect()),
                    default: first
                        .map_or_else(|| if own { String::new() } else { value.clone() }, |f| f.3.shown.clone()),
                    value,
                    about: one.action.clone(),
                    more: String::new(),
                    kind: Kind::Key(Box::new(Bind {
                        key: key.map(|n| n.name.clone()),
                        first: first.map(|f| f.1.name.clone()),
                        rest: rest.into(),
                        own,
                    })),
                });
            };
        for (t, n, rest, one) in &now {
            let own = own.contains(t) && !under.iter().any(|u| u.0 == *t && u.2 == *rest);
            let first = if own { lost.iter().position(|u| u.2 == *rest).map(|i| lost.remove(i)) } else { None };
            add(Some(n), first, rest, one, own);
        }
        for u in lost {
            add(None, Some(u), &u.2, u.3, false);
        }
        all
    }

    /// The config with this bind on another key (None: on none).
    pub fn moved(&self, text: &str, bind: &Bind, to: Option<&str>) -> Result<String, String> {
        let from = bind.key.as_ref().and_then(|k| self.trigger(k, bind));
        let new = to.and_then(|k| self.trigger(k, bind));
        if from.is_some() && from == new {
            return Ok(text.into());
        }
        // Whatever the file says about the new key: that is of this one now.
        let mut text = self.without(text, |t, _| Some(t) == new)?;
        let nodes = kdl::parse(&text)?;
        let is_it = |n: &&Node| from.is_some() && trigger_of(n, &self.mod_key) == from && !is_none(n);
        let written = sections(&nodes).rev().find_map(|s| s.kids.iter().find(is_it)).map(|n| n.at.clone());
        match (&written, to) {
            // The line that somebody wrote stays, with another key.
            (Some(at), Some(to)) => text = edit::put(&text, at.all.start..at.args.start, to),
            (_, Some(to)) => text = add(&text, &bind.line(to))?,
            _ => (),
        }
        text = self.without(&text, |t, _| Some(t) == from)?;
        // Without the file there is something on the old key, or there may be.
        let includes = nodes.iter().any(|n| n.name == "include");
        let under = !only_these(&nodes) && self.read(&self.under).iter().any(|u| Some(u.0) == from);
        if let Some(key) = bind.key.as_ref().filter(|_| under || includes || written.is_none()) {
            let release = from.is_some_and(|f| f.2) && trigger(key, &self.mod_key, None).is_some_and(|t| !t.2);
            text = add(&text, &format!("{key}{} {{ none; }}", if release { " on-release=true" } else { "" }))?;
        }
        Ok(text)
    }

    /// The config with this bind as it comes.
    pub fn back(&self, text: &str, bind: &Bind) -> Result<String, String> {
        let key = bind.key.as_ref().filter(|_| bind.own).and_then(|k| self.trigger(k, bind));
        let first = bind.first.as_ref().and_then(|k| self.trigger(k, bind));
        if let Some((_, what)) = bind.first.as_ref().and_then(|f| self.on(std::slice::from_ref(f), bind)) {
            return Err(t!("Its key is of \"{}\" now: give that another one first.", what));
        }
        self.without(text, |t, n| Some(t) == key || (Some(t) == first && is_none(n)))
    }

    /// The config without some of its binds, and without a `binds { }` that has nothing in it because of that.
    fn without(&self, text: &str, which: impl Fn(Trigger, &Node) -> bool) -> Result<String, String> {
        let mut text = text.to_string();
        loop {
            let nodes = kdl::parse(&text)?;
            let gone = |n: &&Node| trigger_of(n, &self.mod_key).is_some_and(|t| which(t, n));
            let Some((section, n)) = sections(&nodes).find_map(|s| s.kids.iter().find(gone).map(|n| (s, n))) else {
                return Ok(text);
            };
            let start = section.at.all.start;
            text = edit::take(&text, n);
            let nodes = kdl::parse(&text)?;
            // (An empty one without `defaults=true` still means something: no keys at all.)
            let empty = |n: &&Node| n.at.block.as_ref().is_some_and(|b| text[b.clone()].trim().is_empty());
            if let Some(n) =
                nodes.iter().filter(|_| !only_these(&nodes)).filter(empty).find(|n| n.at.all.start == start)
            {
                text = edit::take(&text, n);
            }
        }
    }
}

/// Puts a bind into the last `binds { }` if nothing after that can change it again, or into a new one.
fn add(text: &str, line: &str) -> Result<String, String> {
    let nodes = kdl::parse(text)?;
    let last = nodes.iter().rposition(|n| n.name == "binds" && n.at.block.is_some());
    let include = nodes.iter().rposition(|n| n.name == "include");
    Ok(match last.filter(|l| include.is_none_or(|i| i < *l)) {
        Some(l) => edit::into_block(text, &nodes[l], |before| format!("{}{line}", before.unwrap_or(""))),
        None => {
            let over = if only_these(&nodes) { "" } else { " defaults=true" };
            edit::at_the_end(text, &format!("binds{over} {{\n    {line}\n}}"))
        }
    })
}

fn page() -> usize {
    PAGES.iter().position(|p| *p == "Keys").unwrap_or(0)
}

/// What somebody pressed: how it is written, first by what is on the key and then by what it gives with the modifiers
/// that are held (uwc knows it by both).
pub fn pressed(on_it: Keysym, gives: Keysym, held: Modifiers, mod_key: &str) -> Vec<String> {
    let of = |m: &str| if MODS.iter().any(|o| o.0 == mod_key && o.0 == m) { "Mod" } else { m }.to_string();
    let mods = [(held.logo, "Super"), (held.ctrl, "Ctrl"), (held.alt, "Alt"), (held.shift, "Shift")];
    let mut mods: Vec<_> = mods.iter().filter(|m| m.0).map(|m| of(m.1)).collect();
    mods.sort_by_key(|m| m != "Mod");
    let mut all: Vec<String> = Vec::new();
    for sym in [on_it, gives].into_iter().filter(|s| s.raw() != 0) {
        let name = xkb::keysym_get_name(sym);
        let name = if name.len() == 1 { name.to_uppercase() } else { name };
        let key = mods.iter().chain([&name]).map(String::as_str).collect::<Vec<_>>().join("+");
        if !all.contains(&key) {
            all.push(key);
        }
    }
    all
}

/// Whether a key can be a bind without Super, Ctrl or Alt: it is not one to type or to move with.
pub fn alone(k: Keysym) -> bool {
    let k = k.raw();
    let rest = [Keysym::Print, Keysym::Pause, Keysym::Scroll_Lock, Keysym::Menu, Keysym::Sys_Req, Keysym::Help];
    (Keysym::F1.raw()..=Keysym::F35.raw()).contains(&k)
        || (0x1008_0000..0x1100_0000).contains(&k)
        || rest.iter().any(|r| r.raw() == k)
}

impl Binds {
    pub fn pressed(&self, on_it: Keysym, gives: Keysym, held: Modifiers) -> Vec<String> {
        pressed(on_it, gives, held, &self.mod_key)
    }

    /// `Mod+D` as it is on the keyboard.
    pub fn shown(&self, key: &str) -> String {
        key.split('+').map(|p| if p == "Mod" { &self.mod_key } else { p }).collect::<Vec<_>>().join("+")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// uwc with these keys, and with those of a config over them.
    fn binds(text: &str) -> Binds {
        let one = |key: &str, rest: &str| One {
            shown: key.replace("Mod", "Super"),
            what: {
                let n = parts(&format!("{key} {rest}")).unwrap().0;
                let title = n.props.first().and_then(|p| p.1.as_str().map(String::from));
                title.unwrap_or_else(|| n.kids[0].name.replace('-', " "))
            },
            config: format!("{key} {rest}"),
            ..Default::default()
        };
        let under = vec![
            one("Mod+T", "title=\"Terminal\" { spawn-terminal; }"),
            one("Mod+Q", "{ close-window; }"),
            one("Mod", "{ show-binds; }"),
            one("Mod+MouseLeft", "{ drag-move; }"),
        ];
        let mut b = Binds { mod_key: "Super".into(), under, ..Default::default() };
        let nodes = kdl::parse(text).unwrap();
        let mut now = if only_these(&nodes) { Vec::new() } else { b.under.clone() };
        for n in sections(&nodes).flat_map(|n| &n.kids) {
            let t = trigger_of(n, "Super");
            now.retain(|o| trigger_of(&parts(&o.config).unwrap().0, "Super") != t);
            if !is_none(n) {
                now.push(one(&n.name, text[n.at.args.start..n.at.all.end].trim()));
            }
        }
        b.binds = now;
        b
    }

    fn rows(text: &str) -> Vec<String> {
        let row = |i: &Item| format!("{}: {} ({})", i.name, i.value, i.default);
        binds(text).items(text).iter().skip(1).map(row).collect()
    }

    fn bind(text: &str, name: &str) -> Bind {
        let all = binds(text).items(text);
        match all.into_iter().find(|i| i.name.contains(name)).map(|i| i.kind) {
            Some(Kind::Key(b)) => *b,
            other => panic!("{name}: {other:?}"),
        }
    }

    fn moved(text: &str, name: &str, to: Option<&str>) -> String {
        binds(text).moved(text, &bind(text, name), to).unwrap()
    }

    fn back(text: &str, name: &str) -> Result<String, String> {
        binds(text).back(text, &bind(text, name))
    }

    #[test]
    fn another_key_and_back() {
        for text in
            ["", "options { gap 1; }\n", "// Mine\nbinds defaults=true {\n    Mod+X { zoom-reset; } // here\n}\n"]
        {
            let one = moved(text, "Terminal", Some("Mod+D"));
            assert!(one.contains("    Mod+D title=\"Terminal\" { spawn-terminal; }\n    Mod+T { none; }\n}"), "{one}");
            assert!(rows(&one).contains(&"Terminal: Super+D (Super+T)".into()), "{:?}", rows(&one));
            assert_eq!(rows(&one).len(), rows(text).len());
            let two = moved(&one, "Terminal", Some("Mod+Shift+D"));
            assert_eq!(two, one.replace("Mod+D", "Mod+Shift+D"));
            assert_eq!(back(&two, "Terminal").unwrap(), text);
            // By hand to where it was.
            let there = moved(&two, "Terminal", Some("Mod+T"));
            assert!(!there.contains("none") && there.contains("Mod+T title"), "{there}");
            assert_eq!(rows(&there).len(), rows(text).len());
        }
    }

    #[test]
    fn the_key_of_another_one() {
        let one = moved("", "Close", Some("Mod+T"));
        assert_eq!(one, "binds defaults=true {\n    Mod+T { close-window; }\n    Mod+Q { none; }\n}\n");
        assert_eq!(binds(&one).on(&["Super+t".into()], &bind(&one, "Show")).unwrap().1, "close window");
        // Written as what it gives with Shift: that is the key that it loses.
        let two = "binds { Mod+Shift+exclam { quit; }; Mod+K { overview; }; }\n";
        let keys = ["Mod+Shift+1", "Mod+Shift+exclam"].map(String::from);
        assert_eq!(binds(two).on(&keys, &bind(two, "Overview")), Some((&keys[1], "quit".into())));
        assert!(rows(&one).contains(&"Terminal:  (Super+T)".into()), "{:?}", rows(&one));
        assert!(back(&one, "Terminal").unwrap_err().contains("close window"));
        let two = moved(&one, "Terminal", Some("Mod+Q"));
        assert_eq!(rows(&two).len(), 3);
        assert!(!two.contains("none"), "{two}");
        assert_eq!(back(&one, "Close").unwrap(), "");
    }

    #[test]
    fn no_key_a_tap_and_a_command() {
        let one = moved("", "Close", None);
        assert_eq!(one, "binds defaults=true {\n    Mod+Q { none; }\n}\n");
        assert_eq!(back(&one, "Close").unwrap(), "");
        let tap = moved("", "Show", Some("Mod+F2"));
        assert_eq!(tap, "binds defaults=true {\n    Mod+F2 { show-binds; }\n    Mod { none; }\n}\n");
        let new = Bind::command("foot -e \"htop\"");
        let one = binds("").moved("", &new, Some("Mod+H")).unwrap();
        assert_eq!(one, "binds defaults=true {\n    Mod+H { spawn-sh \"foot -e \\\"htop\\\"\"; }\n}\n");
        assert_eq!(back(&one, "Spawn sh").unwrap(), "");
        let two = moved(&one, "Spawn sh", Some("Mod+J"));
        assert_eq!(two, one.replace("Mod+H", "Mod+J"), "nothing was on its key");
        assert_eq!(moved(&one, "Spawn sh", None), "");
    }

    #[test]
    fn only_your_own_keys_and_included_ones() {
        let text = "binds { Mod+K { quit; }; Mod+L { overview; }; }\n";
        assert_eq!(rows(text), ["Quit: Super+K ()", "Overview: Super+L ()"]);
        assert_eq!(moved(text, "Quit", Some("Mod+M")), text.replace("Mod+K", "Mod+M"));
        assert_eq!(moved(text, "Quit", Some("Mod+L")), "binds { Mod+L { quit; }; }\n");
        let text = "binds defaults=true { Mod+K { quit; }; }\ninclude \"a.kdl\"\n";
        let one = moved(text, "Terminal", Some("Mod+D"));
        assert!(one.starts_with(text) && one.contains("\n\nbinds defaults=true {\n    Mod+D"), "after it: {one}");
    }

    #[test]
    fn what_is_pressed() {
        let held = Modifiers { logo: true, shift: true, ..Default::default() };
        assert_eq!(pressed(Keysym::_1, Keysym::exclam, held, "Super"), ["Mod+Shift+1", "Mod+Shift+exclam"]);
        assert_eq!(pressed(Keysym::d, Keysym::D, held, "Alt"), ["Super+Shift+D"]);
        let held = Modifiers { alt: true, ctrl: true, ..Default::default() };
        assert_eq!(pressed(Keysym::d, Keysym::d, held, "Alt"), ["Mod+Ctrl+D"]);
        let all = [Keysym::F5, Keysym::Print, Keysym::XF86_AudioMute, Keysym::a, Keysym::Return, Keysym::Left];
        assert_eq!(all.map(alone), [true, true, true, false, false, false]);
    }
}
