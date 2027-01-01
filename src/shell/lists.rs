//! The lists: the tray and its menus, networks, Bluetooth, and what a program lets you choose from. What is in them, and what keys and clicks do there.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

use super::*;
use crate::bluetooth::{self, Asked, Bluetooth, Device, Wants};
use crate::clipboard::Clip;
use crate::entry::Entry;
use crate::ipc::Choice;
use crate::list::{Row, View};
use crate::network::{self, Check, Is, Lock, Net, Network};
use crate::rules;
use crate::tasks::{pad, size, Task};
use crate::tray::{self, Item, Tray};
use crate::uwc::Bind;
use crate::words;

/// What was done to an item in the bar.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Click {
    Main,
    Menu,
    Scroll(i32),
}

/// So long nobody typed, when Enter is to be the answer to what came by itself.
const STILL: Duration = Duration::from_secs(1);
/// So long the keys stay: they are there to be read.
const READING: Duration = Duration::from_secs(180);

/// Which list.
#[derive(Clone, PartialEq)]
enum What {
    Tray,
    Menu {
        item: Item,
        /// All of it, and how deep in it we are.
        menu: tray::Entry,
        path: Vec<i32>,
        /// It was opened in the list of the tray, and goes back there.
        back: bool,
    },
    Network,
    /// What a network wants to know besides a password.
    Account(Box<Net>),
    Bluetooth,
    /// What was typed: only what matches shows.
    Clipboard(String),
    Wallpaper,
    Keys(String),
    Choice(String),
    /// Programs, to choose one whose rules to change.
    Programs,
    /// Of the windows with this app-id.
    Rules(String),
    /// Windows that were saved.
    Presets,
    /// What runs. What was typed: only what matches shows.
    Tasks(String),
}

impl What {
    fn typed(&self) -> Option<&String> {
        match self {
            Self::Clipboard(t) | Self::Keys(t) | Self::Choice(t) | Self::Tasks(t) => Some(t),
            _ => None,
        }
    }
}

/// `oblong choose`: what there is, and who waits for the number of one of them.
struct Waits {
    of: Choice,
    to: UnixStream,
    since: Instant,
}

/// What a row is for.
#[derive(Clone, PartialEq)]
enum Act {
    Nothing,
    Item(Item),
    Back,
    Entry {
        id: i32,
        more: bool,
    },
    Wifi(bool),
    Net(Box<Net>),
    /// One that does not say its name.
    Hidden,
    Power(bool),
    Device(Box<Device>),
    Clip(Arc<Clip>),
    Line(usize),
    /// A picture, or none.
    Wallpaper(Option<PathBuf>),
    /// Whether the choice is for the tag that shows only.
    WallpaperOnly,
    /// Whether another one comes by chance every so often.
    WallpaperByChance,
    WallpaperSet(String),
    /// That tag has none of its own any more.
    WallpaperShared,
    /// Opens the rules of this program.
    Program(String),
    RuleTag(Option<u32>),
    /// Its place in [`rules::SWITCHES`].
    RuleSwitch(usize),
    Preset(String),
    /// Its name, and whether it is ours.
    Task(String, bool),
    Login(Field),
    /// (There is nothing to do with it.)
    Key(String),
}

impl Act {
    /// It is the same thing, whatever has changed about it.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Item(a), Self::Item(b)) => a.same(&b.bus, b.path()),
            (Self::Entry { id: a, .. }, Self::Entry { id: b, .. }) => a == b,
            (Self::Net(a), Self::Net(b)) => a.same(b),
            (Self::Device(a), Self::Device(b)) => a.path() == b.path(),
            (Self::Clip(a), Self::Clip(b)) => Arc::ptr_eq(a, b),
            (Self::Line(a), Self::Line(b)) => a == b,
            (Self::Wallpaper(a), Self::Wallpaper(b)) => a == b,
            (Self::WallpaperSet(a), Self::WallpaperSet(b)) => a == b,
            (Self::Key(a), Self::Key(b))
            | (Self::Program(a), Self::Program(b))
            | (Self::Preset(a), Self::Preset(b)) => a == b,
            (Self::RuleTag(a), Self::RuleTag(b)) => a == b,
            (Self::RuleSwitch(a), Self::RuleSwitch(b)) => a == b,
            (Self::Task(a, ours), Self::Task(b, of)) => a == b && ours == of,
            (Self::Login(a), Self::Login(b)) => a == b,
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }
}

/// A row of what a network with an account wants.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    User,
    Password,
    Way,
    System,
    File,
    Unchecked,
    Server,
    Connect,
}

/// What the typed text is for.
enum Typing {
    Login(Field),
    /// The name of a network.
    Name,
    Net(Box<Net>),
    Code,
}

struct Listing {
    what: What,
    output: String,
    /// Where in the bar it was asked for.
    near: Option<f32>,
    used: Instant,
    chosen: Act,
    /// Somebody chose that. Until then it is the first that Enter may do something with.
    moved: bool,
    at: usize,
    from: usize,
    typing: Option<(Typing, Entry)>,
    note: Option<(String, bool)>,
    /// A device asked, and nobody had this open: the last key since. Whoever is typing something else is not to say yes
    /// with it.
    came: Option<Instant>,
    /// The hidden network that is looked for, until something else is done.
    finding: Option<String>,
}

impl Listing {
    /// Asks what a network with an account wants: first the name.
    fn account(&mut self, net: Box<Net>) {
        (self.what, self.chosen, self.moved) = (What::Account(net), Act::Login(Field::User), true);
        self.typing = Some((Typing::Login(Field::User), Entry::new()));
    }
}

/// The list of what runs.
#[derive(Default)]
pub struct Tasks {
    pub to: Option<Sender<Vec<Task>>>,
    all: Vec<Task>,
    by_memory: bool,
    /// The one that is to be ended if the same is pressed again, and whether it is asked.
    sure: Option<(Act, bool)>,
    /// Nobody looks any more.
    enough: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Lists {
    pub tasks: Tasks,
    login: network::Login,
    open: Option<Listing>,
    pub tray: Option<Tray>,
    pub network: Option<Network>,
    pub bluetooth: Option<Bluetooth>,
    items: Vec<Item>,
    /// Whose menu was asked for, on which monitor, and where.
    waits: Option<(Item, String, Option<f32>, bool)>,
    /// None: no NetworkManager, no Bluetooth.
    pub net: Option<network::State>,
    pub blue: Option<bluetooth::State>,
    /// What a device that pairs wants to know.
    asked: Option<Asked>,
    choice: Option<Waits>,
    keys: Vec<Bind>,
    /// What a program was last allowed to see.
    shared: String,
    /// Whether the two know that somebody looks.
    looking: (bool, bool),
}

impl Lists {
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| !i.hidden)
    }
}

/// The keys that fit what was typed, by what they are about.
fn key_rows(all: &[Bind], typed: &str) -> Vec<Row> {
    let about = |b: &Bind| match &b.mode {
        Some(m) => t!("In the mode {}", m),
        None if ["spawn oblong ", "spawn-sh oblong "].iter().any(|o| b.action.starts_with(o)) => "oblong".into(),
        None => b.group.clone(),
    };
    let mut groups: Vec<String> =
        ["Programs", "oblong", "Canvas", "Windows", "Tiling", "Tags"].map(String::from).into();
    for b in all {
        if !groups.contains(&about(b)) {
            groups.push(about(b));
        }
    }
    let typed = typed.to_lowercase();
    let mut rows = Vec::new();
    for g in groups {
        let fits = |b: &&Bind| {
            let text = format!("{} {} {g} {}", b.what, b.keys, words::known(&g)).to_lowercase();
            about(b) == g && typed.split_whitespace().all(|w| text.contains(w))
        };
        let mut found = all.iter().filter(fits).peekable();
        if found.peek().is_some() {
            rows.push(Row { text: words::known(&g).into(), ..Row::line() });
            rows.extend(found.map(|b| Row { right: b.keys.clone(), ..Row::new(first_large(&b.what)) }));
        }
    }
    rows
}

/// "view back" is "View back".
fn first_large(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn mark(text: impl Into<String>, on: bool, right: String) -> Row {
    Row { mark: Some(on), right, ..Row::new(text) }
}

fn net_row(n: &Net) -> Row {
    let right = match (&n.kind, n.is) {
        (_, Is::Connecting) => t!("connecting").into(),
        (network::Kind::Wired, Is::Off) if !n.ready() => t!("nothing in it").into(),
        (network::Kind::Wifi { strength, .. }, Is::On) => format!("{strength}%"),
        (network::Kind::Wifi { strength, .. }, _) if n.known() => t!("known, {}%", strength),
        (network::Kind::Wifi { strength, lock: Lock::Open }, _) => t!("open, {}%", strength),
        (network::Kind::Wifi { strength, .. }, _) => format!("{strength}%"),
        (network::Kind::Vpn, _) => t!("tunnel").into(),
        _ => String::new(),
    };
    Row { dim: !n.ready(), ..mark(n.name.clone(), n.is == Is::On, right) }
}

fn device_row(d: &Device) -> Row {
    let right = match d.battery {
        Some(b) => format!("{b}%"),
        None if !d.known => t!("new").into(),
        None => String::new(),
    };
    mark(d.name.clone(), d.is == Is::On, right)
}

impl Shell {
    // ---- open and close ------------------------------------------------------------------------

    fn list(&mut self, what: What, output: &str, near: Option<f32>) {
        self.close_all();
        self.lists.open = Some(Listing {
            what,
            output: output.into(),
            near,
            used: Instant::now(),
            chosen: Act::Nothing,
            moved: false,
            at: 0,
            from: 0,
            typing: None,
            note: None,
            came: None,
            finding: None,
        });
    }

    fn toggle_list(&mut self, what: What, output: &str) {
        let same = |l: &Listing| std::mem::discriminant(&l.what) == std::mem::discriminant(&what);
        let was = self.lists.open.as_ref().is_some_and(same);
        self.close_all();
        if !was {
            self.list(what, output, self.near);
        }
    }

    pub(super) fn toggle_tray(&mut self, output: &str) {
        self.toggle_list(What::Tray, output);
    }

    pub(super) fn toggle_network(&mut self, output: &str) -> Result<(), String> {
        if self.lists.net.is_none() {
            return Err(t!("NetworkManager does not run: that is what oblong asks about networks").into());
        }
        self.toggle_list(What::Network, output);
        Ok(())
    }

    pub(super) fn toggle_bluetooth(&mut self, output: &str) -> Result<(), String> {
        if self.lists.blue.is_none() {
            return Err(t!("there is no Bluetooth: no adapter, or its service (bluez) does not run").into());
        }
        self.toggle_list(What::Bluetooth, output);
        Ok(())
    }

    pub(super) fn toggle_clipboard(&mut self, output: &str) -> Result<(), String> {
        if self.config.clipboard.keep == 0 {
            return Err(t!("oblong remembers nothing: {} in the config", "clipboard { keep 100; }"));
        }
        self.toggle_list(What::Clipboard(String::new()), output);
        Ok(())
    }

    pub(super) fn toggle_wallpapers(&mut self, output: &str) -> Result<(), String> {
        self.ask_wallpaper(None)?;
        self.toggle_list(What::Wallpaper, output);
        if self.lists.open.as_ref().is_some_and(|l| l.what == What::Wallpaper) {
            self.make_small();
        }
        Ok(())
    }

    /// What runs, and how much it takes. With the other order it stays open.
    pub(super) fn toggle_tasks(&mut self, output: &str, by_memory: bool) {
        let open = self.lists.open.as_ref().is_some_and(|l| matches!(l.what, What::Tasks(_)));
        let other = std::mem::replace(&mut self.lists.tasks.by_memory, by_memory) != by_memory;
        if open && other {
            return self.dirty(Kind::List);
        }
        self.toggle_list(What::Tasks(String::new()), output);
        if open {
            return;
        }
        self.lists.tasks.enough = Arc::default();
        if let Some(to) = self.lists.tasks.to.clone() {
            crate::tasks::watch(self.lists.tasks.enough.clone(), move |all| drop(to.send(all)));
        }
    }

    pub fn tasks_are(&mut self, all: Vec<Task>) {
        if self.lists.open.as_ref().is_some_and(|l| matches!(l.what, What::Tasks(_))) {
            self.lists.tasks.all = all;
            self.dirty(Kind::List);
        } else {
            self.lists.tasks.enough.store(true, Relaxed);
        }
    }

    /// The first time it only asks: what is not saved in it is lost.
    fn end_task(&mut self, force: bool) {
        let Some(l) = &mut self.lists.open else { return };
        let Act::Task(name, ours) = l.chosen.clone() else { return };
        let tasks = &mut self.lists.tasks;
        let Some(t) = tasks.all.iter().find(|t| t.name == name && t.ours == ours) else { return };
        let this = (l.chosen.clone(), force);
        l.note = Some(if tasks.sure.take().as_ref() == Some(&this) {
            match t.end(force) {
                Ok(()) if force => (t!("{} is ended", name), false),
                Ok(()) => (t!("{} was asked to stop. If it does not: Shift+Delete", name), false),
                Err(e) => (e, true),
            }
        } else {
            tasks.sure = Some(this);
            if t.is_vital() {
                (t!("Your session may need {}. Once more ends it all the same", name), true)
            } else {
                (t!("Once more ends {}: what is not saved in it is lost", name), true)
            }
        });
    }

    /// The list of the presets.
    pub(super) fn toggle_presets(&mut self, output: &str) {
        self.toggle_list(What::Presets, output);
    }

    pub(super) fn toggle_rules(&mut self, output: &str) -> Result<(), String> {
        if self.state.protocol < 2 {
            return Err(t!("this uwc is too old for that").into());
        }
        if self.lists.open.as_ref().is_some_and(|l| matches!(l.what, What::Rules(_))) {
            self.close_list();
            return Ok(());
        }
        self.uwc.send("describe");
        self.toggle_list(What::Programs, output);
        Ok(())
    }

    /// Said where it is looked at: below the list of the wallpapers, or else by itself.
    pub(super) fn wallpaper_note(&mut self, text: String) {
        match self.lists.open.as_mut().filter(|l| l.what == What::Wallpaper) {
            Some(l) => (l.note, l.used) = (Some((text, true)), Instant::now()),
            None => self.say(text),
        }
    }

    pub(super) fn toggle_keys(&mut self, output: &str) {
        self.toggle_list(What::Keys(String::new()), output);
        self.ask_keys();
    }

    /// (Also when uwc has read its config again.)
    pub(super) fn ask_keys(&mut self) {
        if self.lists.open.as_ref().is_some_and(|l| matches!(l.what, What::Keys(_))) {
            self.uwc.send("binds");
        }
    }

    pub(super) fn keys_are(&mut self, all: Vec<Bind>) {
        self.lists.keys = all;
        self.dirty(Kind::List);
    }

    /// The very first time: whoever has just installed this cannot know any key.
    pub(super) fn greet_with_keys(&mut self, output: &str) {
        let file = apps::dir("XDG_STATE_HOME", ".local/state").map(|d| d.join("oblong/keys-shown"));
        if let Some(f) = file.filter(|f| !f.exists()) {
            apps::write(&f, "");
            self.list(What::Keys(String::new()), output, None);
        }
    }

    pub(super) fn choose(&mut self, of: Choice, to: &UnixStream) -> Result<(), String> {
        if of.rows.is_empty() {
            return Err(t!("there is nothing to choose from").into());
        }
        let to = to.try_clone().map_err(|e| e.to_string())?;
        let output = self.state.selmon.clone();
        self.list(What::Choice(String::new()), &output, None);
        // (A browser asks twice: for the small picture in its own window, and when that is confirmed.)
        let again = of.shares.iter().position(|s| *s == self.lists.shared);
        if let Some((l, i)) = self.lists.open.as_mut().zip(again) {
            (l.chosen, l.moved) = (Act::Line(i), true);
        }
        self.lists.choice = Some(Waits { of, to, since: Instant::now() });
        self.dirty(Kind::List);
        Ok(())
    }

    /// (Whoever waits for a choice hears that there is none.)
    pub(super) fn close_list(&mut self) {
        self.lists.tasks.enough.store(true, Relaxed);
        (self.lists.tasks.sure, self.lists.tasks.all) = (None, Vec::new());
        self.lists.login = network::Login::default();
        self.wallpapers.forget();
        (self.lists.open, self.lists.choice) = (None, None);
        if let Some(a) = self.lists.asked.take() {
            a.no();
        }
    }

    // ---- what the services say ----------------------------------------------------------------

    pub fn tray(&mut self, e: tray::Event) {
        match e {
            tray::Event::Items(all) => {
                // Whose menu this is has ended.
                let there = |i: &Item| all.iter().any(|a| a.same(&i.bus, i.path()));
                if self.lists.open.as_ref().is_some_and(|l| matches!(&l.what, What::Menu { item, .. } if !there(item)))
                {
                    self.close_list();
                }
                self.lists.items = all;
            }
            tray::Event::Menu(item, new) => {
                if let Some(What::Menu { item: is, menu, .. }) = self.lists.open.as_mut().map(|l| &mut l.what) {
                    if is.same(&item.bus, item.path()) {
                        *menu = new;
                        self.dirty(Kind::List);
                        return;
                    }
                }
                // (A menu that has changed is no reason to open it.)
                let waited = self.lists.waits.take_if(|w| w.0.same(&item.bus, item.path()));
                if let Some((_, output, near, back)) = waited {
                    self.list(What::Menu { item, menu: new, path: Vec::new(), back }, &output, near);
                }
            }
            tray::Event::NoMenu(item, why) => {
                if self.lists.waits.take_if(|w| w.0.same(&item.bus, item.path())).is_some() {
                    self.say(format!("{}: {why}", item.name));
                }
            }
        }
        self.dirty(Kind::List);
    }

    pub fn network(&mut self, e: network::Event) {
        match e {
            network::Event::State(s) => {
                self.lists.net = s;
                let ours = |l: &Listing| matches!(l.what, What::Network | What::Account(_));
                if self.lists.net.is_none() && self.lists.open.as_ref().is_some_and(ours) {
                    self.close_list();
                }
                if let Some(l) = self.lists.open.as_mut().filter(|l| l.what == What::Network && l.typing.is_none()) {
                    l.note.take_if(|n| !n.1 && l.finding.is_none());
                }
            }
            network::Event::Found(net, heard) => {
                let ours = |l: &&mut Listing| l.finding.as_ref() == Some(&net.name);
                if let Some(l) = self.lists.open.as_mut().filter(ours) {
                    l.finding = None;
                    l.used = Instant::now();
                    if net.known() || matches!(net.kind, network::Kind::Wifi { lock: Lock::Open, .. }) {
                        l.note = Some((t!("connecting to {}", net.name), false));
                        self.lists.network.iter().for_each(|n| n.ask(network::Do::Connect(net.clone(), None)));
                    } else if matches!(net.kind, network::Kind::Wifi { lock: Lock::Account, .. }) {
                        l.account(net);
                    } else {
                        l.note = (!heard).then(|| {
                            (t!("{} does not answer. Is the name right? Its password tries anyway.", net.name), true)
                        });
                        l.typing = Some((Typing::Net(net), Entry::new()));
                    }
                }
            }
            network::Event::Failed(net, why, password) => match &mut self.lists.open {
                Some(l) if l.what == What::Network && l.typing.is_none() => {
                    l.used = Instant::now();
                    l.note = Some((format!("{}: {why}", net.name), true));
                    if password && matches!(net.kind, network::Kind::Wifi { lock: Lock::Account, .. }) {
                        (l.what, l.moved) = (What::Account(net), false);
                    } else if password {
                        l.typing = Some((Typing::Net(net), Entry::new()));
                    }
                }
                _ => self.say(format!("{}: {why}", net.name)),
            },
        }
        self.dirty(Kind::List);
        self.dirty(Kind::Controls);
    }

    pub fn bluetooth(&mut self, e: bluetooth::Event) {
        let ours = self.lists.open.as_ref().is_some_and(|l| l.what == What::Bluetooth);
        match e {
            bluetooth::Event::State(s) => {
                self.lists.blue = s;
                if ours && self.lists.blue.is_none() {
                    self.close_list();
                }
            }
            bluetooth::Event::Asked(a) => {
                if !ours {
                    let output = self.state.selmon.clone();
                    self.list(What::Bluetooth, &output, None);
                }
                if let Some(old) = self.lists.asked.replace(*a) {
                    old.no();
                }
                let Some((l, a)) = self.lists.open.as_mut().zip(self.lists.asked.as_ref()) else { return };
                l.used = Instant::now();
                l.came = l.came.or((!ours).then_some(l.used));
                let (text, typing) = match &a.wants {
                    Wants::Same(code) => (t!("{} shows {}? Enter: yes, Escape: no", a.device, code), None),
                    Wants::Allow => (t!("Connect to {}? Enter: yes, Escape: no", a.device), None),
                    Wants::Code { .. } => (t!("Type the code of {}", a.device), Some((Typing::Code, Entry::new()))),
                };
                (l.note, l.typing) = (Some((text, false)), typing);
            }
            bluetooth::Event::Show(text) => {
                if let Some(l) = self.lists.open.as_mut().filter(|_| ours) {
                    (l.note, l.used) = (Some((text, false)), Instant::now());
                } else {
                    self.say(text);
                }
            }
            bluetooth::Event::Never => {
                self.lists.asked = None;
                if let Some(l) = self.lists.open.as_mut().filter(|_| ours) {
                    (l.note, l.typing) = (None, None);
                    if l.came.is_some() {
                        self.close_list();
                    }
                }
            }
            bluetooth::Event::Done(why) => match self.lists.open.as_mut().filter(|_| ours) {
                Some(l) => (l.note, l.used) = (why.map(|w| (w, true)), Instant::now()),
                None => why.into_iter().for_each(|w| self.say(format!("Bluetooth: {w}"))),
            },
        }
        self.dirty(Kind::List);
        self.dirty(Kind::Controls);
    }

    // ---- what shows ---------------------------------------------------------------------------

    fn list_rows(&self, l: &Listing) -> (String, Vec<(Row, Act)>) {
        let line = || (Row::line(), Act::Nothing);
        let mut all = Vec::new();
        let title = match &l.what {
            What::Tray => {
                let row = |i: &Item| Row { icon: i.picture.clone(), ..Row::new(&i.name) };
                all.extend(self.lists.items().map(|i| (row(i), Act::Item(i.clone()))));
                t!("Tray").into()
            }
            What::Menu { item, menu, path, back } => {
                let here = menu.inside(path);
                if *back || !path.is_empty() {
                    let from = here.filter(|_| !path.is_empty()).map_or(t!("Tray"), |h| &h.label);
                    all.push((Row { dim: true, ..Row::new(format!("< {from}")) }, Act::Back));
                }
                let kids = here.map(|h| &h.kids[..]).unwrap_or_default();
                all.extend(kids.iter().map(|k| (k.row(), Act::Entry { id: k.id, more: k.more })));
                item.name.clone()
            }
            What::Network => {
                let Some(s) = &self.lists.net else { return (String::new(), all) };
                if let Some(on) = s.wifi {
                    all.push((mark("Wi-Fi", on, String::new()), Act::Wifi(on)));
                }
                let group = |n: &Net| match n.kind {
                    network::Kind::Wired => 0,
                    network::Kind::Wifi { .. } => 1,
                    network::Kind::Vpn => 2,
                };
                for g in 0..3 {
                    let row = |n: &Net| (net_row(n), Act::Net(Box::new(n.clone())));
                    let mut part: Vec<_> = s.nets.iter().filter(|n| group(n) == g).map(row).collect();
                    if g == 1 && s.wifi == Some(true) {
                        part.push((mark(t!("Hidden network"), false, t!("by its name").into()), Act::Hidden));
                    }
                    if !part.is_empty() && !all.is_empty() {
                        all.push(line());
                    }
                    all.extend(part);
                }
                t!("Network").into()
            }
            What::Account(n) => {
                let (i, check) = (&self.lists.login, &self.lists.login.check);
                let or = |t: &str, or: &str| if t.is_empty() { or.to_string() } else { t.to_string() };
                let mut add = |r: Row, f| all.push((r, Act::Login(f)));
                let typed = if i.password.letters() > 0 { t!("typed") } else { t!("to be typed") };
                add(Row { right: or(&i.user, t!("to be typed")), ..Row::new(t!("User name")) }, Field::User);
                add(Row { right: typed.into(), ..Row::new(t!("Password")) }, Field::Password);
                add(Row { right: i.way.name().into(), ..Row::new(t!("How it is sent")) }, Field::Way);
                all.push(line());
                let mut add = |r: Row, f| all.push((r, Act::Login(f)));
                let file = if let Check::File(f) = check { f.clone() } else { String::new() };
                add(mark(t!("A server that the system trusts"), *check == Check::System, String::new()), Field::System);
                add(mark(t!("One with this certificate"), matches!(check, Check::File(_)), file), Field::File);
                add(mark(t!("Any server: not safe"), *check == Check::Nothing, String::new()), Field::Unchecked);
                if *check != Check::Nothing {
                    let or = or(i.server(), if *check == Check::System { t!("to be typed") } else { t!("any") });
                    add(Row { right: or, ..Row::new(t!("Name of the server")) }, Field::Server);
                }
                all.push(line());
                all.push((Row::new(t!("Connect")), Act::Login(Field::Connect)));
                n.name.clone()
            }
            What::Bluetooth => {
                let Some(s) = &self.lists.blue else { return (String::new(), all) };
                all.push((mark("Bluetooth", s.on, String::new()), Act::Power(s.on)));
                let (known, new): (Vec<_>, Vec<_>) = s.devices.iter().partition(|d| d.known || d.is == Is::On);
                for part in [known, new].into_iter().filter(|p| s.on && !p.is_empty()) {
                    all.push(line());
                    all.extend(part.into_iter().map(|d| (device_row(d), Act::Device(Box::new(d.clone())))));
                }
                t!("Bluetooth").into()
            }
            What::Clipboard(typed) => {
                let row = |c: &Arc<Clip>| Row {
                    right: c.about.clone(),
                    picture: c.picture.clone(),
                    mark: self.clips.is_pinned(c).then_some(true),
                    ..Row::new(&c.title)
                };
                all.extend(self.clips.matching(typed).map(|c| (row(c), Act::Clip(c.clone()))));
                t!("Clipboard").into()
            }
            What::Wallpaper => {
                let w = &self.wallpapers;
                let (only, shown) = (w.only_here(), w.shown());
                all.push((mark(t!("Only for tag {}", w.tag), only, String::new()), Act::WallpaperOnly));
                if only && w.has_own() {
                    let row = Row::new(t!("The same as the other tags"));
                    all.push((mark(row.text, false, String::new()), Act::WallpaperShared));
                }
                let every = self.config.wallpaper.every;
                let often = every.map_or(10 * 60, |e| e.as_secs());
                let often = if often.is_multiple_of(60) { format!("{}m", often / 60) } else { format!("{often}s") };
                all.push((mark(t!("Random, every {}", often), every.is_some(), String::new()), Act::WallpaperByChance));
                all.push((mark(t!("No wallpaper"), shown.is_empty(), String::new()), Act::Wallpaper(None)));
                if !w.sets.is_empty() {
                    let set = self.set_shown();
                    all.push(line());
                    all.push((
                        mark(t!("All pictures"), set.is_some_and(String::is_empty), String::new()),
                        Act::WallpaperSet(String::new()),
                    ));
                    let row = |(name, n): &(String, usize)| {
                        (mark(name.clone(), set == Some(name), n.to_string()), Act::WallpaperSet(name.clone()))
                    };
                    all.extend(w.sets.iter().map(row));
                }
                if !w.files.is_empty() {
                    all.push(line());
                }
                all.extend(w.files.iter().map(|f| {
                    let name = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let on = f.to_str() == Some(shown);
                    // The small picture, with its name beside it; the name alone until that is made.
                    let picture = w.small.get(f).cloned();
                    let right = picture.as_ref().map(|_| name.clone()).unwrap_or_default();
                    (Row { picture, ..mark(name, on, right) }, Act::Wallpaper(Some(f.clone())))
                }));
                t!("Wallpaper").into()
            }
            What::Keys(typed) => {
                all.extend(key_rows(&self.lists.keys, typed).into_iter().map(|r| {
                    let act = if r.line { Act::Nothing } else { Act::Key(format!("{} {}", r.right, r.text)) };
                    (r, act)
                }));
                t!("Keys").into()
            }
            What::Programs => {
                let open = self.programs();
                let row = |(app, title): &(String, String)| {
                    let right = if title == app { String::new() } else { title.chars().take(40).collect() };
                    (Row { right, ..Row::new(app) }, Act::Program(app.clone()))
                };
                all.extend(open.iter().map(row));
                let more = rules::programs(&self.rules.text);
                let more: Vec<_> = more.into_iter().filter(|a| !open.iter().any(|o| o.0 == *a)).collect();
                if !more.is_empty() && !all.is_empty() {
                    all.push(line());
                }
                all.extend(more.into_iter().map(|a| (Row::new(&a), Act::Program(a))));
                t!("Rules for a program").into()
            }
            What::Rules(app) => {
                let text = &self.rules.text;
                let tag = rules::tag(text, app);
                all.push((Row { dim: true, ..Row::new(format!("< {}", t!("Programs"))) }, Act::Back));
                all.push((mark(t!("Opens on the tag that shows"), tag.is_none(), String::new()), Act::RuleTag(None)));
                let names = self.state.monitors.first().map(|m| &m.tags[..]).unwrap_or_default();
                all.extend((1..=9).map(|n| {
                    let name = names.iter().find(|t| t.n == n).and_then(|t| t.name.clone()).unwrap_or_default();
                    (mark(t!("Opens on tag {}", n), tag == Some(n), name), Act::RuleTag(Some(n)))
                }));
                all.push(line());
                all.extend(rules::SWITCHES.iter().enumerate().map(|(i, s)| {
                    (mark(words::known(s.2), rules::is_on(text, app, *s), String::new()), Act::RuleSwitch(i))
                }));
                app.clone()
            }
            What::Tasks(typed) => {
                let tasks = &self.lists.tasks;
                let typed = typed.to_lowercase();
                let fits = |t: &&Task| typed.split_whitespace().all(|w| t.name.to_lowercase().contains(w));
                let mut some: Vec<&Task> = tasks.all.iter().filter(fits).collect();
                let by = |t: &Task| {
                    let memory = t.memory as f64;
                    if tasks.by_memory {
                        (memory, 0.0)
                    } else {
                        (f64::from(t.busy.round()), memory)
                    }
                };
                some.sort_by(|a, b| by(b).partial_cmp(&by(a)).unwrap_or(std::cmp::Ordering::Equal));
                all.extend(some.into_iter().map(|t| {
                    let many = if t.many() > 1 { format!(" ({})", t.many()) } else { String::new() };
                    let busy = pad(&format!("{:.0}%", t.busy), 4);
                    let right = format!("{busy}\u{2007}\u{2007}{}", size(t.memory));
                    (Row { right, dim: !t.ours, ..Row::new(t.name.clone() + &many) }, Act::Task(t.name.clone(), t.ours))
                }));
                if tasks.by_memory { t!("Programs, by memory") } else { t!("Programs, by processor") }.into()
            }
            What::Presets => {
                all.extend(crate::presets::read().into_iter().map(|(name, p)| {
                    let right = t!("{} windows", p.windows.len());
                    (Row { right, ..Row::new(&name) }, Act::Preset(name))
                }));
                t!("Presets").into()
            }
            What::Choice(typed) => {
                let Some(c) = &self.lists.choice else { return (String::new(), all) };
                let typed = typed.to_lowercase();
                let fits = |r: &(String, String)| {
                    let row = format!("{} {}", r.0, r.1).to_lowercase();
                    typed.split_whitespace().all(|w| row.contains(w))
                };
                let rows = c.of.rows.iter().enumerate().filter(|r| fits(r.1));
                all.extend(rows.map(|(i, r)| (Row { right: r.1.clone(), ..Row::new(&r.0) }, Act::Line(i))));
                c.of.title.clone()
            }
        };
        (title, all)
    }

    /// The list that is open: what it is for, and how it looks. What was chosen still is, wherever it is now.
    fn listing(&mut self) -> Option<(View, Vec<Act>)> {
        let (title, rows) = self.list_rows(self.lists.open.as_ref()?);
        let (rows, acts): (Vec<Row>, Vec<Act>) = rows.into_iter().unzip();
        let l = self.lists.open.as_mut()?;
        let mut note = l.note.clone();
        if note.is_none() && l.typing.is_none() {
            note = match l.what {
                What::Tray if rows.is_empty() => Some((t!("nothing is there").into(), false)),
                What::Clipboard(ref t) if rows.is_empty() && t.is_empty() => {
                    Some((t!("nothing was copied yet").into(), false))
                }
                What::Wallpaper if self.wallpapers.files.is_empty() => {
                    Some((t!("put pictures in {}", self.config.wallpaper.folder), false))
                }
                What::Programs if rows.is_empty() => Some((t!("no window is open").into(), false)),
                What::Tasks(ref t) if rows.is_empty() && t.is_empty() => Some((t!("one moment").into(), false)),
                What::Presets if rows.is_empty() => Some((t!("none yet: S on the map saves one").into(), false)),
                What::Rules(_) => Some((t!("for windows that open from now on").into(), false)),
                What::Keys(_) if self.lists.keys.is_empty() => Some((t!("one moment").into(), false)),
                What::Clipboard(_) | What::Keys(_) | What::Choice(_) | What::Tasks(_) if rows.is_empty() => {
                    Some((t!("nothing like that").into(), false))
                }
                What::Bluetooth if rows.len() == 1 && self.lists.blue.as_ref().is_some_and(|b| b.on) => {
                    Some((t!("looking for devices").into(), false))
                }
                _ => None,
            };
        }
        let entry = l.typing.as_ref().map(|(t, e)| {
            let hint = match t {
                Typing::Login(Field::User) => t!("your user name, like ann@school.example").into(),
                Typing::Login(Field::File) => t!("the file with the certificate").into(),
                Typing::Login(Field::Server) => t!("the name of the server, like school.example").into(),
                Typing::Login(_) => t!("your password").into(),
                Typing::Name => t!("the name of the network").into(),
                Typing::Net(n) => t!("the password of {}", n.name),
                Typing::Code => t!("the code").into(),
            };
            // (Whose it is stays there to read when something is typed.)
            let open = matches!(t, Typing::Name | Typing::Login(Field::User | Field::File | Field::Server));
            let mut look = if open { e.open_look() } else { e.look() };
            if look.typed > 0 && look.note.is_empty() {
                look.note.clone_from(&hint);
            }
            (look, hint)
        });
        let hint = match l.chosen {
            Act::Net(ref n) if n.known() && matches!(n.kind, network::Kind::Wifi { .. }) => t!("Delete: forget it"),
            Act::Device(ref d) if d.known => t!("Delete: forget it"),
            Act::Item(ref i) if i.has_menu() => t!("Right: its menu"),
            Act::Clip(ref c) if self.clips.is_pinned(c) => t!("Right: unpin it, Delete: forget it"),
            Act::Clip(ref c) if c.link().is_some() => t!("Right: pin it, Shift+Enter: open it"),
            Act::Clip(ref c) if c.image().is_some() => t!("Right: pin it, Shift+Enter: save it"),
            Act::Clip(_) => t!("Right: pin it, Delete: forget it, with Shift: all"),
            Act::Preset(_) => t!("Enter: bring it back, Delete: forget it"),
            Act::Task(..) if self.lists.tasks.by_memory => t!("Delete: end it, Right: by processor"),
            Act::Task(..) => t!("Delete: end it, Right: by memory"),
            Act::Key(_) => t!("Escape: away with it"),
            _ => "",
        };
        let typed = l.what.typed().cloned();
        let wide = matches!(l.what, What::Keys(_) | What::Tasks(_) | What::Account(_));
        let view = View { title, typed, hint: hint.into(), rows, note, wide, entry };
        // (Not on the switch, so that Enter does not turn it off, and not on the way back.)
        if !l.moved {
            let first = |(r, a): (&Row, &Act)| {
                !r.dim
                    && !matches!(
                        a,
                        Act::Nothing
                            | Act::Back
                            | Act::Hidden
                            | Act::Wifi(_)
                            | Act::Power(_)
                            | Act::WallpaperOnly
                            | Act::WallpaperByChance
                            | Act::WallpaperSet(_)
                    )
            };
            l.at = view.rows.iter().zip(&acts).position(first).unwrap_or(0);
            l.chosen = Act::Nothing;
        }
        let there = acts.iter().position(|a| a.same(&l.chosen) && *a != Act::Nothing);
        l.at = there.unwrap_or_else(|| l.at.min(acts.len().saturating_sub(1)));
        if acts.get(l.at).is_none_or(|a| *a == Act::Nothing) {
            l.at = view.step(l.at, 1);
        }
        let now = acts.get(l.at).cloned().unwrap_or(Act::Nothing);
        // What was chosen is gone and only the switch is left, or nothing else is there yet: Enter is not to turn it off.
        let falls_on_switch = matches!(now, Act::Wifi(true) | Act::Power(true)) && !now.same(&l.chosen);
        l.chosen = if falls_on_switch { Act::Nothing } else { now };
        l.from = view.from(l.from, l.at, &self.config);
        Some((view, acts))
    }

    /// The panel, if there should be one.
    pub(super) fn list_panel(&mut self, now: Instant, wake: &mut Wake) -> Option<(String, Place)> {
        let reads = self
            .lists
            .open
            .as_ref()
            .is_some_and(|l| matches!(l.what, What::Keys(_) | What::Tasks(_) | What::Account(_)));
        let timeout = self.config.lists.timeout.max(if reads { READING } else { Duration::ZERO });
        // (It says what it does, which can take longer than that.)
        if let Some(l) = self.lists.open.as_mut().filter(|l| l.finding.is_some()) {
            l.used = now;
        }
        let gone = |l: &Listing| now >= l.used + timeout || self.state.monitor(&l.output).is_none();
        if self.lists.open.as_ref().is_some_and(gone) {
            self.close_list();
        }
        self.look_around();
        let (view, _) = self.listing()?;
        let l = self.lists.open.as_ref()?;
        wake.at(l.used + timeout);
        Some((l.output.clone(), self.beside_bar(view.size(&self.config), &l.output, l.near)))
    }

    /// NetworkManager and BlueZ look for what is there only while somebody wants to see it.
    fn look_around(&mut self) {
        let open = |w: &What| self.lists.open.as_ref().is_some_and(|l| l.what == *w);
        // (Also while one of them is told an account: it goes back to the list.)
        let account = self.lists.open.as_ref().is_some_and(|l| matches!(l.what, What::Account(_)));
        let now = (open(&What::Network) || account, open(&What::Bluetooth));
        let was = std::mem::replace(&mut self.lists.looking, now);
        if let Some(n) = self.lists.network.as_ref().filter(|_| was.0 != now.0) {
            n.ask(network::Do::Look(now.0));
        }
        if let Some(b) = self.lists.bluetooth.as_ref().filter(|_| was.1 != now.1) {
            b.ask(bluetooth::Do::Look(now.1));
        }
    }

    pub(super) fn list_look(&mut self) -> Option<(View, (usize, usize))> {
        let (view, _) = self.listing()?;
        let at = |l: &Listing| if l.chosen == Act::Nothing { usize::MAX } else { l.at };
        self.lists.open.as_ref().map(|l| (view, (l.from, at(l))))
    }

    // ---- what is done with it -----------------------------------------------------------------

    pub(super) fn tray_click(&mut self, item: Item, click: Click, output: &str) {
        let Some(t) = &self.lists.tray else { return };
        let menu = |l: &Listing| matches!(&l.what, What::Menu { item: i, .. } if i.same(&item.bus, item.path()));
        match click {
            Click::Scroll(by) => t.ask(tray::Do::Scroll(item, by)),
            // Again: it goes.
            _ if self.lists.open.as_ref().is_some_and(menu) => self.close_list(),
            _ => {
                let back = self.lists.open.as_ref().is_some_and(|l| l.what == What::Tray);
                self.lists.waits = Some((item.clone(), output.into(), self.near, back));
                t.ask(if click == Click::Main { tray::Do::Activate(item) } else { tray::Do::Menu(item, 0) });
            }
        }
    }

    pub(super) fn list_key(&mut self, e: &KeyEvent) {
        self.dirty(Kind::List);
        let Some((view, acts)) = self.listing() else { return };
        let held = self.modifiers;
        let Some(l) = &mut self.lists.open else { return };
        l.used = Instant::now();
        let typed_on = l.came.as_mut().is_some_and(|t| std::mem::replace(t, l.used).elapsed() < STILL);
        l.moved |= l.chosen != Act::Nothing;
        if let Some((_, entry)) = &mut l.typing {
            if e.keysym == Keysym::Escape {
                (l.typing, l.note) = (None, None);
                if let Some(a) = self.lists.asked.take() {
                    a.no();
                }
                if l.came.is_some() {
                    self.close_list();
                }
                return;
            }
            l.note.take_if(|n| n.1);
            let Some((typed, _)) = entry.key(e, held) else { return };
            match l.typing.take() {
                Some((Typing::Name, _)) => {
                    l.note = Some((t!("looking for {}", typed.text()), false));
                    if let Some(n) = &self.lists.network {
                        l.finding = Some(typed.text().into());
                        n.ask(network::Do::Find(typed.text().into()));
                    }
                }
                Some((Typing::Login(f), _)) => {
                    let i = &mut self.lists.login;
                    let text = typed.text().trim().to_string();
                    let mut next = Field::Connect;
                    match f {
                        Field::User => {
                            i.user = text;
                            if i.password.letters() == 0 {
                                next = Field::Password;
                                l.typing = Some((Typing::Login(next), Entry::new()));
                            }
                        }
                        Field::File => {
                            let home = std::env::var("HOME").unwrap_or_default();
                            let file = text.strip_prefix("~/").map(|f| format!("{home}/{f}"));
                            i.check = Check::File(file.unwrap_or(text));
                        }
                        Field::Server => i.server = Some(text),
                        _ => i.password = typed,
                    }
                    (l.chosen, l.moved) = (Act::Login(next), true);
                }
                Some((Typing::Net(net), _)) => {
                    l.note = Some((t!("connecting to {}", net.name), false));
                    if let Some(n) = &self.lists.network {
                        n.ask(network::Do::Connect(net, Some(typed)));
                    }
                }
                Some((Typing::Code, _)) => {
                    l.note = l.came.take().is_none().then(|| (t!("one moment").into(), false));
                    if let Some(a) = self.lists.asked.take() {
                        a.yes(typed.text());
                    }
                }
                None => (),
            }
            return;
        }
        if let Some(a) = &self.lists.asked {
            match e.keysym {
                Keysym::Return | Keysym::KP_Enter if !typed_on => {
                    a.yes("");
                    // (Whether it worked is only told to whoever began it.)
                    l.note = l.came.take().is_none().then(|| (t!("one moment").into(), false));
                }
                Keysym::Escape if l.came.is_some() => return self.close_list(),
                Keysym::Escape => {
                    a.no();
                    l.note = None;
                }
                _ => return,
            }
            self.lists.asked = None;
            return;
        }
        let typing = l.what.typed().is_some();
        let k = key(e.keysym, held, typing);
        let other = k != Some(Key::Remove) && !e.keysym.is_modifier_key();
        if other && self.lists.tasks.sure.take().is_some() {
            l.note = None;
        }
        let sides = [Keysym::Left, Keysym::Right, Keysym::KP_Left, Keysym::KP_Right];
        if matches!(l.what, What::Tasks(_)) && sides.contains(&e.keysym) {
            self.lists.tasks.by_memory ^= true;
            return;
        }
        if let (What::Clipboard(typed) | What::Keys(typed) | What::Choice(typed) | What::Tasks(typed), None) =
            (&mut l.what, k)
        {
            let was = typed.clone();
            match e.keysym {
                Keysym::BackSpace => drop(typed.pop()),
                Keysym::u if held.ctrl => typed.clear(),
                _ if held.ctrl || held.alt || held.logo => (),
                _ => typed.extend(e.utf8.iter().flat_map(|t| t.chars()).filter(|c| !c.is_control())),
            }
            if *typed != was {
                (l.moved, l.from) = (false, 0);
                return;
            }
        }
        let was = l.at;
        let mut go = |at: usize| {
            (l.at, l.chosen, l.moved) = (at, acts.get(at).cloned().unwrap_or(Act::Nothing), true);
        };
        let last = acts.len().saturating_sub(1);
        let lines = self.config.lists.lines;
        match k {
            Some(Key::Close) if matches!(l.what, What::Account(_)) => self.list_back(),
            Some(Key::Close) => self.close_list(),
            Some(Key::Previous) => go(view.step(was, -1)),
            Some(Key::Next) => go(view.step(was, 1)),
            // (Not onto a line between others.)
            Some(Key::Up) => go(view.step(was.saturating_sub(lines) + 1, -1)),
            Some(Key::Down) => go(view.step((was + lines).min(last + 1).max(1) - 1, 1)),
            Some(Key::First) => go(view.step(last, 1)),
            Some(Key::Last) => go(view.step(0, -1)),
            Some(Key::Choose) if held.shift && matches!(l.what, What::Clipboard(_)) => self.open_clip(),
            Some(Key::Choose) => self.list_choose(false),
            Some(Key::Right) => self.list_choose(true),
            Some(Key::Left) => self.list_back(),
            Some(Key::Remove) if held.shift && matches!(l.what, What::Clipboard(_)) => self.clips.clear(),
            Some(Key::Remove) if matches!(l.what, What::Tasks(_)) => self.end_task(held.shift),
            Some(Key::Remove) => self.list_forget(),
            // (Where text is typed Left and Right are nothing else.)
            None if e.keysym == Keysym::Right && matches!(l.what, What::Clipboard(_)) => self.list_choose(true),
            None if e.keysym == Keysym::Menu => self.list_choose(true),
            None if e.keysym == Keysym::BackSpace => self.list_back(),
            None => (),
        }
    }

    fn change_rule(&mut self, name: &str, value: Option<&str>, or: &str) {
        let Some(What::Rules(app)) = self.lists.open.as_ref().map(|l| l.what.clone()) else { return };
        let done = self.set_rule(&app, name, value, or);
        if let Some(l) = &mut self.lists.open {
            l.note = done.err().map(|e| (e, true));
        }
        self.dirty(Kind::List);
    }

    /// Out of the menu in a menu, and from the menu to the tray.
    fn list_back(&mut self) {
        let Some(l) = &mut self.lists.open else { return };
        if let What::Menu { item, path, back, .. } = &mut l.what {
            if let Some(id) = path.pop() {
                l.chosen = Act::Entry { id, more: true };
            } else if *back {
                l.chosen = Act::Item(item.clone());
                l.what = What::Tray;
            }
        } else if let What::Rules(app) = &l.what {
            (l.chosen, l.note) = (Act::Program(app.clone()), None);
            l.what = What::Programs;
        } else if let What::Account(net) = &l.what {
            (l.chosen, l.note) = (Act::Net(net.clone()), None);
            l.what = What::Network;
            self.lists.login = network::Login::default();
        }
    }

    /// Something of what a network with an account wants.
    fn login(&mut self, f: Field) {
        let (Some(l), i) = (&mut self.lists.open, &mut self.lists.login) else { return };
        let What::Account(net) = &l.what else { return };
        let text = match f {
            Field::Way => return i.way = i.way.next(),
            Field::System => return i.check = Check::System,
            Field::Unchecked => {
                let text = t!("whoever calls a network {} can get your password then", net.name);
                (i.check, l.note) = (Check::Nothing, Some((text, true)));
                return;
            }
            Field::Connect => {
                if let Some(why) = i.lacks() {
                    l.note = Some((why, true));
                } else if let Some(t) = &self.lists.network {
                    t.ask(network::Do::Login(net.clone(), Box::new(i.copy())));
                    l.note = Some((t!("connecting to {}", net.name), false));
                    (l.chosen, l.what) = (Act::Net(net.clone()), What::Network);
                }
                return;
            }
            Field::User => i.user.clone(),
            Field::Server => i.server().into(),
            Field::File => {
                if let Check::File(f) = &i.check {
                    f.clone()
                } else {
                    String::new()
                }
            }
            Field::Password => String::new(),
        };
        l.typing = Some((Typing::Login(f), Entry::with(&text)));
    }

    fn list_forget(&mut self) {
        match self.lists.open.as_ref().map(|l| &l.chosen) {
            Some(Act::Net(n)) if n.known() && matches!(n.kind, network::Kind::Wifi { .. }) => {
                let forget = network::Do::Forget(n.clone());
                self.lists.network.iter().for_each(|t| t.ask(network::Do::Look(true)));
                if let Some(t) = &self.lists.network {
                    t.ask(forget);
                }
            }
            Some(Act::Clip(c)) => {
                let c = c.clone();
                self.clips.remove(&c);
            }
            Some(Act::Preset(name)) => {
                let name = name.clone();
                let _ = self.preset(crate::presets::Do::Forget(name));
            }
            Some(Act::Device(d)) if d.known => {
                let forget = bluetooth::Do::Forget(d.clone());
                if let Some(t) = &self.lists.bluetooth {
                    t.ask(forget);
                }
            }
            _ => (),
        }
    }

    /// Opens an address or a file, saves a picture.
    fn open_clip(&mut self) {
        let Some(l) = &mut self.lists.open else { return };
        let Act::Clip(c) = l.chosen.clone() else { return };
        if let Some(link) = c.link() {
            self.close_list();
            self.spawn(&["xdg-open".into(), link], None);
        } else if let Some((end, data)) = c.image() {
            let saved = shots::save(&self.config.screenshot.folder, t!("Picture"), end, data);
            self.close_list();
            match saved {
                Ok(f) => {
                    let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    self.tell(t!("{}. Click to open it", name), Some(f));
                }
                Err(e) => self.say(t!("the picture is not saved: {}", e)),
            }
        } else {
            l.note = Some((t!("that is no address, file or picture").into(), true));
        }
    }

    /// `more`: what is behind it, not what a click does.
    fn list_choose(&mut self, more: bool) {
        let Some(l) = &mut self.lists.open else { return };
        (l.note, l.finding) = (None, None);
        let (act, output) = (l.chosen.clone(), l.output.clone());
        match act {
            Act::Nothing => (),
            Act::Back => self.list_back(),
            Act::Item(i) => {
                if !more {
                    // What it opens is not under a list.
                    let (tray, near) = (self.lists.tray.as_ref(), l.near);
                    self.lists.waits = Some((i.clone(), output, near, true));
                    tray.into_iter().for_each(|t| t.ask(tray::Do::Activate(i.clone())));
                    self.lists.open = None;
                } else if i.has_menu() {
                    self.near = l.near;
                    self.tray_click(i, Click::Menu, &output);
                    self.near = None;
                }
            }
            Act::Entry { id, more: inside } => {
                let What::Menu { item, path, menu, .. } = &mut l.what else { return };
                let enabled =
                    menu.inside(path).and_then(|m| m.kids.iter().find(|k| k.id == id)).is_some_and(|k| k.enabled);
                let Some(t) = self.lists.tray.as_ref().filter(|_| enabled) else { return };
                if inside {
                    path.push(id);
                    t.ask(tray::Do::Menu(item.clone(), id));
                    (l.from, l.moved) = (0, false);
                } else if !more {
                    t.ask(tray::Do::Choose(item.clone(), id));
                    self.close_list();
                }
            }
            Act::Clip(c) if more => {
                if !self.clips.pin(&c) {
                    l.note = Some((t!("that is too large to keep").into(), true));
                }
                self.dirty(Kind::List);
            }
            Act::Clip(c) => {
                self.close_list();
                self.copy_again(&c);
            }
            Act::Program(app) => {
                l.what = What::Rules(app);
                (l.from, l.moved) = (0, false);
            }
            Act::Task(..) if more => self.end_task(false),
            Act::Task(name, _) => {
                let is = |w: &&crate::uwc::Window| {
                    let id = w.app_id.to_lowercase();
                    let name = name.to_lowercase();
                    id == name || id.rsplit('.').next() == Some(&name)
                };
                let window = self.state.windows.iter().filter(|w| w.tags != 0).find(is).map(|w| w.id);
                let Some(id) = window else {
                    l.note = Some((t!("{} has no window that is known", name), true));
                    return;
                };
                self.close_list();
                self.uwc.send(&format!("focus {id}"));
            }
            _ if more => (),
            Act::RuleTag(tag) => self.change_rule("tag", tag.map(|n| n.to_string()).as_deref(), ""),
            Act::RuleSwitch(i) => {
                let (name, value, _) = rules::SWITCHES[i];
                let What::Rules(app) = &l.what else { return };
                let on = rules::is_on(&self.rules.text, app, rules::SWITCHES[i]);
                let not = if value == "true" { "false" } else { "true" };
                self.change_rule(name, (!on).then_some(value), not);
            }
            Act::Key(_) => self.close_list(),
            Act::Preset(name) => {
                self.close_list();
                if let Err(e) = self.preset(crate::presets::Do::Bring(name)) {
                    self.say(e);
                }
            }
            Act::Wallpaper(to) => self.set_wallpaper(to.as_deref()),
            Act::WallpaperOnly => self.wallpaper_only(),
            Act::WallpaperSet(to) => self.wallpaper_set(&to),
            Act::WallpaperByChance => self.wallpaper_by_chance(),
            Act::WallpaperShared => self.wallpaper_shared(),
            Act::Line(i) => {
                // (It came by itself, and what was done just then was meant for something else.)
                if self.lists.choice.as_ref().is_some_and(|c| !c.of.shares.is_empty() && c.since.elapsed() < STILL) {
                    return;
                }
                if let Some(mut c) = self.lists.choice.take() {
                    if let Some(s) = c.of.shares.get(i) {
                        self.lists.shared.clone_from(s);
                    }
                    let _ = writeln!(c.to, "{i}");
                }
                self.close_list();
            }
            Act::Login(f) => self.login(f),
            Act::Wifi(on) => self.lists.network.iter().for_each(|t| t.ask(network::Do::Wifi(!on))),
            Act::Power(on) => self.lists.bluetooth.iter().for_each(|t| t.ask(bluetooth::Do::Power(!on))),
            Act::Hidden => l.typing = Some((Typing::Name, Entry::new())),
            Act::Net(n) => {
                let Some(t) = &self.lists.network else { return };
                let locked = matches!(n.kind, network::Kind::Wifi { lock: Lock::Password | Lock::Sae, .. });
                let account = matches!(n.kind, network::Kind::Wifi { lock: Lock::Account, .. });
                if n.is != Is::Off {
                    t.ask(network::Do::Disconnect(n));
                } else if !n.ready() {
                    l.note = Some((t!("there is no cable in it").into(), true));
                } else if account && !n.known() {
                    self.lists.login = network::Login::default();
                    l.account(n);
                } else if locked && !n.known() {
                    l.typing = Some((Typing::Net(n), Entry::new()));
                } else {
                    l.note = Some((t!("connecting to {}", n.name), false));
                    t.ask(network::Do::Connect(n, None));
                }
            }
            Act::Device(d) => {
                let Some(t) = &self.lists.bluetooth else { return };
                if d.is == Is::On {
                    t.ask(bluetooth::Do::Disconnect(d));
                } else {
                    l.note = Some((t!("connecting to {}", d.name), false));
                    t.ask(bluetooth::Do::Connect(d));
                }
            }
        }
        self.dirty(Kind::List);
    }

    pub(super) fn list_moved(&mut self, p: (f32, f32)) {
        let Some((view, acts)) = self.listing() else { return };
        let c = &self.config;
        let Some(l) = self.lists.open.as_mut().filter(|l| l.typing.is_none()) else { return };
        if let Some(i) = view.at(p, l.from, c).filter(|i| *i != l.at) {
            (l.at, l.chosen, l.used, l.moved) = (i, acts[i].clone(), Instant::now(), true);
            self.dirty(Kind::List);
        }
    }

    pub(super) fn list_button(&mut self, p: (f32, f32), left: bool, middle: bool) {
        self.list_moved(p);
        let Some((view, _)) = self.listing() else { return };
        let hit = |l: &Listing| l.typing.is_none() && view.at(p, l.from, &self.config).is_some();
        if self.lists.asked.is_none() && self.lists.open.as_ref().is_some_and(hit) {
            if middle {
                return self.open_clip();
            }
            self.list_choose(!left);
        }
    }

    /// Down is more than 0.
    pub(super) fn list_scroll(&mut self, by: i32) {
        let Some((view, acts)) = self.listing() else { return };
        let Some(l) = self.lists.open.as_mut().filter(|l| l.typing.is_none()) else { return };
        for _ in 0..by.abs() {
            let next = view.step(l.at, by.signum());
            // (Not around the ends.)
            if (next > l.at) == (by > 0) {
                l.at = next;
            }
        }
        (l.chosen, l.used) = (acts.get(l.at).cloned().unwrap_or(Act::Nothing), Instant::now());
        self.dirty(Kind::List);
    }

    /// For `oblong state`.
    pub(super) fn list_json(&mut self) -> serde_json::Value {
        let Some((view, _)) = self.listing() else { return serde_json::Value::Null };
        let l = self.lists.open.as_ref();
        let row = |r: &Row| match r.line {
            true if r.text.is_empty() => serde_json::Value::Null,
            true => serde_json::json!({ "about": r.text }),
            false => serde_json::json!({ "text": r.text, "right": r.right, "on": r.mark, "dim": r.dim }),
        };
        serde_json::json!({ "title": view.title, "rows": view.rows.iter().map(row).collect::<Vec<_>>(),
            "at": l.filter(|l| l.chosen != Act::Nothing).map(|l| l.at), "note": view.note.map(|n| n.0), "letters": view.entry.map(|e| e.0.typed) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_by_what_they_are_about() {
        let bind = |mode: Option<&str>, keys: &str, what: &str, group: &str, action: &str| Bind {
            mode: mode.map(String::from),
            keys: keys.into(),
            what: what.into(),
            group: group.into(),
            action: action.into(),
        };
        let all = [
            bind(None, "Super+1-9", "view tag 1-9", "Tags", "view-tag 1"),
            bind(None, "Super+D", "Applications", "Programs", "spawn oblong launcher"),
            bind(None, "Super+Q", "close window", "Windows", "close-window"),
            bind(None, "Super+Shift+Q", "quit", "System", "quit"),
            bind(Some("resize"), "H", "resize window left", "Windows", "resize-window left"),
        ];
        let rows = |typed| {
            let text = |r: Row| if r.line { format!("[{}]", r.text) } else { format!("{}: {}", r.right, r.text) };
            key_rows(&all, typed).into_iter().map(text).collect::<Vec<_>>()
        };
        assert_eq!(rows("")[..4], ["[oblong]", "Super+D: Applications", "[Windows]", "Super+Q: Close window"]);
        assert_eq!(rows("")[8..], ["[In the mode resize]", "H: Resize window left"]);
        assert_eq!(rows("SHIFT q"), ["[System]", "Super+Shift+Q: Quit"]);
        assert_eq!((rows("tags").len(), rows("no such").len()), (2, 0));
    }
}
