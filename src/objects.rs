//! Services that have all they know as objects with properties on the system's D-Bus: NetworkManager and BlueZ.

use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc;

use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type;
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Value};
use zbus::Message;

const DBUS: &str = "org.freedesktop.DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

pub type Props = HashMap<String, OwnedValue>;

/// Every object by its path, with the properties of each of its interfaces.
#[derive(Default)]
pub struct Objects(BTreeMap<String, HashMap<String, Props>>);

impl Objects {
    /// Those that have this interface.
    pub fn with<'a>(&'a self, interface: &'a str) -> impl Iterator<Item = (&'a str, &'a Props)> {
        self.0.iter().filter_map(move |(path, all)| Some((path.as_str(), all.get(interface)?)))
    }

    pub fn get(&self, path: &str, interface: &str) -> Option<&Props> {
        self.0.get(path)?.get(interface)
    }
}

/// A property, if it is there and of this type.
pub fn get<T: TryFrom<OwnedValue>>(p: &Props, name: &str) -> Option<T> {
    T::try_from(p.get(name)?.try_clone().ok()?).ok()
}

/// A property that is the path of an object, unless that is none ("/").
pub fn path(p: &Props, name: &str) -> Option<String> {
    get::<OwnedObjectPath>(p, name).map(|p| p.to_string()).filter(|p| p != "/")
}

#[derive(Clone)]
pub struct Service {
    pub bus: Connection,
    name: &'static str,
    /// Where its object manager is.
    root: &'static str,
}

impl Service {
    /// `news` hears of every signal of the service, of its start and its end, and of the calls to us.
    pub fn connect<J: Send + 'static>(
        name: &'static str,
        root: &'static str,
        jobs: mpsc::Sender<J>,
        news: impl Fn(Message) -> Option<J> + Send + 'static,
    ) -> zbus::Result<Self> {
        let bus = Connection::system()?;
        let messages = MessageIterator::from(&bus);
        let rules = [
            format!("type='signal',sender='{DBUS}',member='NameOwnerChanged',arg0='{name}'"),
            format!("type='signal',sender='{name}'"),
        ];
        for rule in rules {
            bus.call_method(Some(DBUS), "/org/freedesktop/DBus", Some(DBUS), "AddMatch", &(rule,))?;
        }
        std::thread::spawn(move || {
            for m in messages.flatten().filter(|m| matches!(m.message_type(), Type::Signal | Type::MethodCall)) {
                if let Some(j) = news(m) {
                    if jobs.send(j).is_err() {
                        return;
                    }
                }
            }
        });
        Ok(Self { bus, name, root })
    }

    /// Who it is on the bus while it runs: another one after it was started again. (Asking it something could start it.)
    pub fn runs(&self) -> Option<String> {
        let answer =
            self.bus.call_method(Some(DBUS), "/org/freedesktop/DBus", Some(DBUS), "GetNameOwner", &(self.name,));
        answer.ok()?.body().deserialize().ok()
    }

    pub fn objects(&self) -> zbus::Result<Objects> {
        let manager = "org.freedesktop.DBus.ObjectManager";
        let answer = self.bus.call_method(Some(self.name), self.root, Some(manager), "GetManagedObjects", &())?;
        let all = answer.body().deserialize::<HashMap<OwnedObjectPath, HashMap<String, Props>>>()?;
        Ok(Objects(all.into_iter().map(|(path, o)| (path.to_string(), o)).collect()))
    }

    pub fn call<B: serde::Serialize + DynamicType>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &B,
    ) -> zbus::Result<Message> {
        self.bus.call_method(Some(self.name), path, Some(interface), method, body)
    }

    pub fn set(&self, path: &str, interface: &str, name: &str, to: Value) -> zbus::Result<()> {
        self.call(path, PROPERTIES, "Set", &(interface, name, to)).map(drop)
    }
}

/// What to tell somebody about an error: without the name that programs have for it.
pub fn plain(e: &zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(_, Some(text), _) if !text.is_empty() => text.clone(),
        zbus::Error::MethodError(name, ..) => name.rsplit('.').next().unwrap_or(name).into(),
        _ => e.to_string(),
    }
}
