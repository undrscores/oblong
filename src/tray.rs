//! The tray: programs that go on without a window say here that they are there (StatusNotifierItem), and what is in their
//! menu (com.canonical.dbusmenu). A thread of its own: a program may be slow to answer.

use std::collections::HashMap;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use smithay_client_toolkit::reexports::calloop::channel::Sender;
use zbus::blocking::{connection::Builder, Connection, MessageIterator};
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::message::{Header, Type};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Structure, Value};

use crate::list::Row;
use crate::objects::{get, Props};
use crate::shot::Picture;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const DBUS: &str = "org.freedesktop.DBus";
/// How long a program may take to answer.
const PATIENCE: Duration = Duration::from_secs(3);

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    /// Who it is on the bus, and where.
    pub bus: String,
    path: String,
    pub name: String,
    pub picture: Option<Arc<Picture>>,
    /// It has something to say.
    pub urgent: bool,
    /// It wants not to be seen now.
    pub hidden: bool,
    menu: Option<String>,
    /// A click is for the menu too.
    only_menu: bool,
}

impl Item {
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn has_menu(&self) -> bool {
        self.menu.is_some()
    }

    pub fn same(&self, bus: &str, path: &str) -> bool {
        self.bus == bus && self.path == path
    }
}

/// A line of a menu, with those of its own menu.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Entry {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    line: bool,
    mark: Option<bool>,
    pub more: bool,
    pub kids: Vec<Entry>,
}

impl Entry {
    pub fn row(&self) -> Row {
        Row {
            text: self.label.clone(),
            right: if self.more { ">".into() } else { String::new() },
            mark: self.mark,
            dim: !self.enabled,
            line: self.line,
            ..Row::default()
        }
    }

    /// The menu inside the menu inside ... of these entries.
    pub fn inside(&self, path: &[i32]) -> Option<&Self> {
        path.iter().try_fold(self, |e, id| e.kids.iter().find(|k| k.id == *id))
    }
}

pub enum Do {
    /// As a click on it does.
    Activate(Item),
    Scroll(Item, i32),
    /// What is in its menu, when this one in it is opened (0: the menu itself).
    Menu(Item, i32),
    /// This line of the menu was chosen.
    Choose(Item, i32),
}

pub enum Event {
    Items(Vec<Item>),
    /// The whole menu of this one.
    Menu(Item, Entry),
    /// It has none, or does not answer.
    NoMenu(Item, String),
}

enum Job {
    Add(String, String),
    /// This program said something new, about the item or the menu.
    Changed(String),
    MenuChanged(String),
    Gone(String),
    Do(Do),
}

pub struct Tray(mpsc::Sender<Job>);

impl Tray {
    pub fn ask(&self, d: Do) {
        let _ = self.0.send(Job::Do(d));
    }
}

/// Where programs say that they have an item. (zbus calls it from its own thread.)
struct Watcher(mpsc::Sender<Job>);

#[allow(clippy::needless_pass_by_value)] // (That is how zbus gives the header.)
#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: &str, #[zbus(header)] head: Header<'_>) {
        // (Some send where their item is, others who they are.)
        let path = if service.starts_with('/') { service } else { "/StatusNotifierItem" };
        if let Some(from) = head.sender() {
            let _ = self.0.send(Job::Add(from.to_string(), path.into()));
        }
    }

    #[allow(clippy::unused_self)]
    fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_host_registered(e: &zbus::object_server::SignalEmitter<'_>) -> zbus::Result<()>;
}

pub fn start(to: Sender<Event>) -> Tray {
    let (jobs, work) = mpsc::channel();
    let signals = jobs.clone();
    std::thread::spawn(move || {
        match connect(signals) {
            Ok(bus) => serve(&bus, &work, &to),
            Err(e) => eprintln!("oblong: no tray: {e}"),
        };
    });
    Tray(jobs)
}

fn connect(jobs: mpsc::Sender<Job>) -> zbus::Result<Connection> {
    let bus = Builder::session()?
        .method_timeout(PATIENCE)
        .serve_at("/StatusNotifierWatcher", Watcher(jobs.clone()))?
        .build()?;
    let messages = MessageIterator::from(&bus);
    let rules = [
        format!("type='signal',interface='{ITEM}'"),
        format!("type='signal',interface='{MENU}'"),
        format!("type='signal',sender='{DBUS}',member='NameOwnerChanged',arg2=''"),
    ];
    for rule in rules {
        bus.call_method(Some(DBUS), "/org/freedesktop/DBus", Some(DBUS), "AddMatch", &(rule,))?;
    }
    std::thread::spawn(move || {
        for m in messages.flatten().filter(|m| m.message_type() == Type::Signal) {
            let head = m.header();
            let from = head.sender().map(ToString::to_string).unwrap_or_default();
            let job = match head.interface().map(zbus::names::InterfaceName::as_str) {
                Some(ITEM) => Job::Changed(from),
                Some(MENU) => Job::MenuChanged(from),
                Some(DBUS) if from == DBUS => match m.body().deserialize::<(String, String, String)>() {
                    Ok((name, _, new)) if new.is_empty() => Job::Gone(name),
                    _ => continue,
                },
                _ => continue,
            };
            if jobs.send(job).is_err() {
                return;
            }
        }
    });
    // Another program that does this keeps it. When it ends, it is oblong's turn.
    if bus.request_name_with_flags(WATCHER, RequestNameFlags::AllowReplacement.into())? == RequestNameReply::InQueue {
        eprintln!("oblong: another program has the tray already");
    }
    // Those that were there before: they come again when they hear this.
    let none = ();
    let _ = bus.emit_signal(None::<&str>, "/StatusNotifierWatcher", WATCHER, "StatusNotifierHostRegistered", &none);
    Ok(bus)
}

fn serve(bus: &Connection, work: &mpsc::Receiver<Job>, to: &Sender<Event>) {
    let mut items: Vec<Item> = Vec::new();
    // Whose menu is on the screen, maybe.
    let mut open: Option<Item> = None;
    for job in work {
        let before = items.clone();
        match job {
            Job::Add(from, path) => {
                if let Some(i) = read(bus, &from, &path) {
                    items.retain(|i| !i.same(&from, &path));
                    items.push(i);
                }
            }
            Job::Changed(from) => {
                for i in items.iter_mut().filter(|i| i.bus == from) {
                    if let Some(new) = read(bus, &from, &i.path) {
                        *i = new;
                    }
                }
            }
            Job::Gone(name) => {
                items.retain(|i| i.bus != name);
                open.take_if(|i| i.bus == name);
            }
            Job::MenuChanged(from) => {
                if let Some(Ok((i, m))) =
                    open.as_ref().filter(|i| i.bus == from).map(|i| menu(bus, i, None).map(|m| (i, m)))
                {
                    let _ = to.send(Event::Menu(i.clone(), m));
                }
            }
            Job::Do(Do::Activate(i)) => {
                // (Those that have nothing to do then answer with an error, or say before that they have only a menu.)
                let done =
                    !i.only_menu && bus.call_method(Some(&*i.bus), &*i.path, Some(ITEM), "Activate", &(0, 0)).is_ok();
                if !done {
                    show(bus, &i, 0, to);
                    open = Some(i);
                }
            }
            Job::Do(Do::Scroll(i, by)) => {
                let _ = bus.call_method(Some(&*i.bus), &*i.path, Some(ITEM), "Scroll", &(by, "vertical"));
            }
            Job::Do(Do::Menu(i, id)) => {
                show(bus, &i, id, to);
                open = Some(i);
            }
            Job::Do(Do::Choose(i, id)) => {
                if let Some(m) = &i.menu {
                    // (0: now, in the time that uwc has, which it does not say.)
                    let what = (id, "clicked", Value::from(0i32), 0u32);
                    let _ = bus.call_method(Some(&*i.bus), &**m, Some(MENU), "Event", &what);
                }
            }
        }
        if items != before && to.send(Event::Items(items.clone())).is_err() {
            return;
        }
    }
}

fn show(bus: &Connection, i: &Item, id: i32, to: &Sender<Event>) {
    let _ = to.send(match menu(bus, i, Some(id)) {
        Ok(m) => Event::Menu(i.clone(), m),
        Err(e) => Event::NoMenu(i.clone(), e),
    });
}

fn read(bus: &Connection, from: &str, path: &str) -> Option<Item> {
    let answer = bus.call_method(Some(from), path, Some("org.freedesktop.DBus.Properties"), "GetAll", &(ITEM,)).ok()?;
    let p = answer.body().deserialize::<Props>().ok()?;
    let text = |name: &str| get::<String>(&p, name).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let tip = || {
        let tip = get::<Structure>(&p, "ToolTip")?;
        let title = tip.fields().get(2).and_then(|t| String::try_from(t.try_clone().ok()?).ok())?;
        title.lines().next().map(|l| l.trim().to_string()).filter(|s| !s.is_empty())
    };
    let program = || {
        let pid =
            bus.call_method(Some(DBUS), "/org/freedesktop/DBus", Some(DBUS), "GetConnectionUnixProcessID", &(from,));
        let pid = pid.ok()?.body().deserialize::<u32>().ok()?;
        std::fs::read_to_string(format!("/proc/{pid}/comm")).ok().map(|s| s.trim().to_string())
    };
    // (Programs made with Electron are all called "chrome_status_icon_1".)
    let id = || text("Id").filter(|i| !i.starts_with("chrome_status_icon"));
    let name = text("Title").or_else(tip).or_else(id).or_else(program).unwrap_or("?".into());
    let status = text("Status").unwrap_or_default();
    let menu = get::<OwnedObjectPath>(&p, "Menu").map(|m| m.to_string());
    let urgent = status == "NeedsAttention";
    // (What it wants to be seen for has a picture of its own, maybe.)
    let picture = |of: &str| {
        let sent = get::<Vec<(i32, i32, Vec<u8>)>>(&p, &format!("{of}Pixmap")).and_then(crate::icon::sent);
        sent.or_else(|| crate::icon::named(&text(&format!("{of}Name"))?, text("IconThemePath").as_deref()))
    };
    let picture = urgent.then(|| picture("AttentionIcon")).flatten().or_else(|| picture("Icon"));
    Some(Item {
        bus: from.into(),
        path: path.into(),
        name,
        picture: picture.map(Arc::new),
        urgent,
        hidden: status == "Passive",
        menu: menu.filter(|m| !matches!(m.as_str(), "/" | "/NO_DBUSMENU")),
        only_menu: get::<bool>(&p, "ItemIsMenu") == Some(true),
    })
}

type Layout = (u32, (i32, Props, Vec<OwnedValue>));

/// `open`: this line of it is opened, so what is in there may have to be made first.
fn menu(bus: &Connection, i: &Item, open: Option<i32>) -> Result<Entry, String> {
    let path = i.menu.as_deref().ok_or("it has no menu")?;
    if let Some(id) = open {
        // (Some know only one of the two.)
        let _ = bus.call_method(Some(&*i.bus), path, Some(MENU), "AboutToShow", &(id,));
        let _ = bus.call_method(Some(&*i.bus), path, Some(MENU), "Event", &(id, "opened", Value::from(0i32), 0u32));
    }
    let all = (0i32, -1i32, Vec::<&str>::new());
    let answer =
        bus.call_method(Some(&*i.bus), path, Some(MENU), "GetLayout", &all).map_err(|e| crate::objects::plain(&e))?;
    let (_, (id, props, kids)) = answer.body().deserialize::<Layout>().map_err(|e| e.to_string())?;
    Ok(entry(id, &props, kids.iter().map(|k| &**k), 0))
}

fn entry<'a>(id: i32, p: &Props, kids: impl Iterator<Item = &'a Value<'a>>, deep: u32) -> Entry {
    let text = |name| get::<String>(p, name).unwrap_or_default();
    let is = |name| get::<bool>(p, name).unwrap_or(true);
    let kids: Vec<Entry> = kids.filter(|_| deep < 10).filter_map(|k| kid(k, deep + 1)).collect();
    let on = get::<i32>(p, "toggle-state") == Some(1);
    Entry {
        id,
        label: label(&text("label")),
        enabled: is("enabled"),
        line: text("type") == "separator",
        mark: (!text("toggle-type").is_empty()).then_some(on),
        more: !kids.is_empty() || text("children-display") == "submenu",
        kids: tidy(kids),
    }
}

fn kid(v: &Value, deep: u32) -> Option<Entry> {
    let v = if let Value::Value(inner) = v { inner } else { v };
    let Value::Structure(s) = v else { return None };
    let [Value::I32(id), Value::Dict(p), Value::Array(kids)] = s.fields() else { return None };
    let p: HashMap<String, OwnedValue> = p.try_clone().ok()?.try_into().ok()?;
    (get::<bool>(&p, "visible") != Some(false)).then(|| entry(*id, &p, kids.iter(), deep))
}

/// No lines at the ends, or two after each other: what was between them does not show.
fn tidy(kids: Vec<Entry>) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    for k in kids {
        if !(k.line && all.last().is_none_or(|l| l.line)) {
            all.push(k);
        }
    }
    all.pop_if(|l| l.line);
    all
}

/// "_File" has an F that is a key for it, "__" is one "_".
fn label(s: &str) -> String {
    let mut out = String::new();
    let mut letters = s.chars();
    while let Some(c) = letters.next() {
        if c != '_' {
            out.push(if c.is_control() { ' ' } else { c });
        } else if letters.as_str().starts_with('_') {
            out.push('_');
            letters.next();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu() {
        assert_eq!((label("_File"), label("a__b_c"), label("x_")), ("File".into(), "a_bc".into(), "x".into()));
        let line = |id| Entry { id, line: true, ..Entry::default() };
        let word = |id| Entry { id, label: "x".into(), ..Entry::default() };
        let all = tidy(vec![line(1), word(2), line(3), line(4), word(5), line(6)]);
        assert_eq!(all.iter().map(|e| e.id).collect::<Vec<_>>(), [2, 3, 5]);
        let menu = Entry { kids: vec![Entry { id: 7, kids: all, ..Entry::default() }], ..Entry::default() };
        assert_eq!(menu.inside(&[7]).map(|m| m.kids.len()), Some(3));
        assert!(menu.inside(&[7, 9]).is_none() && menu.inside(&[]) == Some(&menu));
    }
}
