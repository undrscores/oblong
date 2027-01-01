//! Presets: which windows are open and where, with the zones and bookmarks of the canvas and what the screen shows of it,
//! under a name, to bring them back later. In a file in the state directory.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::uwc::{State, Viewport, Window, Zone};

/// What `oblong preset` is asked.
#[derive(Clone, PartialEq, Debug)]
pub enum Do {
    List,
    Save(String),
    Bring(String),
    Forget(String),
}

/// A window as it was.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Placed {
    pub app_id: String,
    pub title: String,
    /// The `.desktop` file that starts it, if one was found.
    pub app: Option<String>,
    pub tag: u32,
    /// On the canvas; of a pinned one on the screen.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    /// Not in a tiling layout.
    pub floating: bool,
    pub pinned: bool,
    pub above: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    pub minimized: bool,
}

/// A bookmark of uwc, or what the screen showed.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Mark {
    pub tag: u32,
    /// Its number; 0 for the screen.
    #[serde(default)]
    pub n: u32,
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(from = "Stored")]
pub struct Preset {
    pub windows: Vec<Placed>,
    /// Those that were made while uwc ran. (The others are in its config anyway.)
    pub zones: Vec<Zone>,
    pub bookmarks: Vec<Mark>,
    pub view: Option<Mark>,
}

/// As it is in the file: once it was only the windows.
#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Windows(Vec<Placed>),
    All {
        windows: Vec<Placed>,
        #[serde(default)]
        zones: Vec<Zone>,
        #[serde(default)]
        bookmarks: Vec<Mark>,
        view: Option<Mark>,
    },
}

impl From<Stored> for Preset {
    fn from(s: Stored) -> Self {
        match s {
            Stored::Windows(windows) => Self { windows, ..Self::default() },
            Stored::All { windows, zones, bookmarks, view } => Self { windows, zones, bookmarks, view },
        }
    }
}

pub type Presets = BTreeMap<String, Preset>;

pub fn file() -> Option<PathBuf> {
    crate::apps::dir("XDG_STATE_HOME", ".local/state").map(|d| d.join("oblong/presets.json"))
}

pub fn read() -> Presets {
    let text = file().and_then(|f| std::fs::read(f).ok()).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

pub fn write(all: &Presets) {
    if let (Some(f), Ok(text)) = (file(), serde_json::to_string_pretty(all)) {
        crate::apps::write(&f, &text);
    }
}

fn view(s: &State, monitor: &str) -> Viewport {
    s.monitor(monitor).map(|m| m.viewport).filter(|v| v.zoom > 0.0).unwrap_or(Viewport { x: 0.0, y: 0.0, zoom: 1.0 })
}

/// How everything is now.
pub fn now(s: &State, app: impl Fn(&str) -> Option<String>) -> Preset {
    let m = s.monitor(&s.selmon);
    let mark = |tag, n, v: Viewport| Mark { tag, n, x: v.x, y: v.y, zoom: v.zoom };
    let tags = m.map(|m| &m.tags[..]).unwrap_or_default();
    Preset {
        windows: windows(s, app),
        zones: s.zones.iter().filter(|z| z.saved).cloned().collect(),
        bookmarks: tags.iter().flat_map(|t| t.bookmarks.iter().map(|b| mark(t.n, b.n, b.view))).collect(),
        view: m.zip(tags.iter().find(|t| t.active)).map(|(m, t)| mark(t.n, 0, m.viewport)).filter(|v| v.zoom > 0.0),
    }
}

impl Preset {
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty() && self.zones.is_empty() && self.bookmarks.is_empty()
    }

    /// What uwc is told to have the zones and bookmarks. (Others that are there stay.)
    pub fn places(&self, protocol: u32) -> Vec<String> {
        let zone = |z: &Zone| format!("zone set {} {} {} {} {} {}", z.tag, z.x, z.y, z.width, z.height, z.name);
        let mark = |b: &Mark| format!("bookmark set {} {} {} {} {}", b.tag, b.n, b.x, b.y, b.zoom);
        let marks = self.bookmarks.iter().filter(|_| protocol >= 9).map(mark);
        self.zones.iter().map(zone).chain(marks).collect()
    }

    /// And for the screen to show what it did.
    pub fn look(&self, protocol: u32) -> Vec<String> {
        let to = |v: &Mark| {
            let zoom = if protocol >= 9 { format!(" {}", v.zoom) } else { String::new() };
            [format!("view {}", v.tag), format!("panto {} {}{zoom}", v.x, v.y)]
        };
        self.view.iter().flat_map(to).collect()
    }
}

/// The windows that are open now. `app`: the `.desktop` file for an app-id.
fn windows(s: &State, app: impl Fn(&str) -> Option<String>) -> Vec<Placed> {
    let ours = |w: &&Window| !w.app_id.is_empty() && w.tags != 0 && !w.widget && w.swallowed_by.is_none();
    let one = |w: &Window| {
        let v = view(s, &w.monitor);
        let (x, y) = if w.pinned { ((w.x - v.x) * v.zoom, (w.y - v.y) * v.zoom) } else { (w.x, w.y) };
        Placed {
            app_id: w.app_id.clone(),
            title: w.title.clone(),
            app: app(&w.app_id),
            tag: w.tags.trailing_zeros() + 1,
            x,
            y,
            width: w.width,
            height: w.height,
            scale: w.scale,
            floating: w.floating,
            pinned: w.pinned,
            above: w.above,
            maximized: w.maximized,
            fullscreen: w.fullscreen,
            minimized: w.minimized,
        }
    };
    s.windows.iter().filter(ours).map(one).collect()
}

/// Which window that is open takes which place: one with the same title if there is, or else any of that program.
pub fn assign(all: &[Placed], windows: &[Window]) -> Vec<Option<u32>> {
    let mut out = vec![None; all.len()];
    for exact in [true, false] {
        for (i, p) in all.iter().enumerate() {
            let fits = |w: &&Window| w.app_id == p.app_id && (!exact || w.title == p.title);
            if out[i].is_none() {
                out[i] = windows.iter().filter(fits).map(|w| w.id).find(|id| !out.contains(&Some(*id)));
            }
        }
    }
    out
}

impl Placed {
    /// What uwc is told to have this window like that.
    pub fn commands(&self, w: &Window, s: &State) -> Vec<String> {
        let id = w.id;
        let mut all = Vec::new();
        let mut when = |yes: bool, what: String| {
            if yes {
                all.push(what);
            }
        };
        when(w.minimized && !self.minimized, format!("restore {id}"));
        when(w.fullscreen && !self.fullscreen, format!("unfullscreen {id}"));
        when(w.maximized && !self.maximized, format!("unmaximize {id}"));
        when(w.pinned && !self.pinned, format!("unpin {id}"));
        when(w.above != self.above, format!("{} {id}", if self.above { "above" } else { "unabove" }));
        when((1..=9).contains(&self.tag), format!("send {id} {}", self.tag));
        when(self.scale > 0.0 && w.scale != self.scale, format!("window-scale {id} {}", self.scale));
        if self.floating || self.pinned {
            when(self.pinned && !w.pinned, format!("pin {id}"));
            let v = view(s, &w.monitor);
            let (x, y) = if self.pinned { (v.x + self.x / v.zoom, v.y + self.y / v.zoom) } else { (self.x, self.y) };
            when(self.width >= 1.0 && self.height >= 1.0, format!("resize {id} {} {}", self.width, self.height));
            when(true, format!("move {id} {x} {y}"));
        } else {
            when(w.floating, format!("unfloat {id}"));
        }
        when(self.maximized && !w.maximized, format!("maximize {id}"));
        when(self.fullscreen && !w.fullscreen, format!("fullscreen {id}"));
        when(self.minimized && !w.minimized, format!("minimize {id}"));
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uwc::Monitor;

    fn window(id: u32, app_id: &str, title: &str) -> Window {
        Window {
            id,
            app_id: app_id.into(),
            title: title.into(),
            tags: 1,
            scale: 1.0,
            floating: true,
            monitor: "A".into(),
            width: 300.0,
            height: 200.0,
            ..Window::default()
        }
    }

    fn state(windows: Vec<Window>, viewport: Viewport) -> State {
        State {
            windows,
            monitors: vec![Monitor { name: "A".into(), viewport, ..Monitor::default() }],
            ..State::default()
        }
    }

    #[test]
    fn who_takes_which_place() {
        let was = [window(1, "foot", "a"), window(2, "foot", "b"), window(3, "mpv", "film")];
        let was = windows(&state(was.into(), Viewport::default()), |_| None);
        let is = [window(7, "foot", "b"), window(8, "foot", "other"), window(9, "foot", "c")];
        assert_eq!(assign(&was, &is), [Some(8), Some(7), None]);
    }

    #[test]
    fn a_pinned_one_keeps_its_place_on_the_screen() {
        let at = |x, y, zoom| Viewport { x, y, zoom };
        let w = Window { pinned: true, x: 150.0, y: 100.0, ..window(1, "mpv", "film") };
        let was = windows(&state(vec![w], at(100.0, 100.0, 2.0)), |_| None);
        assert_eq!((was[0].x, was[0].y), (100.0, 0.0));
        let w = window(5, "mpv", "film");
        let to = was[0].commands(&w, &state(vec![w.clone()], at(0.0, 0.0, 1.0)));
        assert_eq!(to, ["send 5 1", "pin 5", "resize 5 300 200", "move 5 100 0"]);
    }

    #[test]
    fn the_canvas_too() {
        let text = r#"{"selmon": "A", "monitors": [{"name": "A", "viewport": {"x": 10, "y": -20, "zoom": 0.5},
                "tags": [{"n": 1}, {"n": 2, "active": true, "bookmarks": [{"n": 3, "x": 1, "y": 2, "zoom": 1.5}]}]}],
            "zones": [{"name": "my mail", "tag": 2, "x": 0, "y": 5, "width": 800, "height": 600, "saved": true},
                {"name": "fixed", "tag": 1, "x": 0, "y": 0, "width": 8, "height": 6, "saved": false}]}"#;
        let was = now(&serde_json::from_str(text).unwrap(), |_| None);
        assert!(!was.is_empty() && was.windows.is_empty());
        assert_eq!(was.places(9), ["zone set 2 0 5 800 600 my mail", "bookmark set 2 3 1 2 1.5"]);
        assert_eq!(was.look(9), ["view 2", "panto 10 -20 0.5"]);
        assert_eq!((was.places(8).len(), was.look(8)[1].as_str()), (1, "panto 10 -20"));
        let file = serde_json::to_string(&BTreeMap::from([("a", &was)])).unwrap();
        assert_eq!(serde_json::from_str::<Presets>(&file).unwrap()["a"], was);
        // From before there was more than windows.
        let old: Presets = serde_json::from_str(r#"{"b": [{"app_id": "foot", "tag": 2}]}"#).unwrap();
        assert_eq!((old["b"].windows.len(), old["b"].view), (1, None));
    }

    #[test]
    fn a_tiled_one_goes_back_into_the_layout() {
        let was = windows(
            &state(vec![Window { floating: false, tags: 4, ..window(1, "foot", "") }], Viewport::default()),
            |_| None,
        );
        let w = Window { minimized: true, ..window(2, "foot", "") };
        assert_eq!(
            was[0].commands(&w, &state(vec![w.clone()], Viewport::default())),
            ["restore 2", "send 2 3", "unfloat 2"]
        );
    }
}
