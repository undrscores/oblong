//! The wallpaper: the pictures of a folder in a list, and the one that is chosen becomes uwc's `background-image`, which
//! uwc draws. It goes into uwc's config, so that it is there the next time too, the way the settings window writes there;
//! where that file is not for us to change, it is only for now. One tag can have its own, in a `tag N { }` block there.
//! The small pictures in the list are made in a thread, and are let go of with the list.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

use super::*;
use crate::edit::{self, way};
use crate::settings::Described;
use crate::shot::Picture;

/// Of a small picture: twice what shows, for a screen with a scale.
const SMALL: (usize, usize) = (256, 136);
/// Nothing larger is opened for that: a side, and the bytes of the file.
const SIDE: usize = 16384;
const BYTES: u64 = 64 << 20;

#[derive(Default)]
pub struct Wallpapers {
    /// Those that there were when the list was opened, or a key asked for the next one.
    pub files: Vec<PathBuf>,
    /// The folders with pictures in that folder, and how many.
    pub sets: Vec<(String, usize)>,
    pub small: HashMap<PathBuf, Arc<Picture>>,
    /// Small pictures arrive in the shell this way.
    pub arrived: Option<Sender<(PathBuf, Picture)>>,
    /// Tells the thread that makes them that nobody waits for them.
    enough: Arc<AtomicBool>,
    /// The one for every tag, as uwc says it: a path, or empty for none.
    pub current: String,
    /// The tag that shows where it was asked for, and its own, if it has one.
    pub tag: u32,
    pub own: Option<String>,
    /// Whether what is chosen is for that tag only; None: as it is now.
    only: Option<bool>,
    /// uwc's config.
    file: Option<PathBuf>,
    /// Which way the next or previous one was asked for, until uwc has said which one shows.
    step: Option<isize>,
    /// When the next one by chance comes, and how long that was for.
    due: Option<(Instant, Duration)>,
    /// Those that have had their turn, the last one at the end; of a tag with a set of its own, and (0) of the others.
    had: HashMap<u32, Vec<PathBuf>>,
    /// Of tags with a set of their own: the set, and which of it shows (None: there are no pictures in it).
    pub(super) of_tags: BTreeMap<u32, (String, Option<PathBuf>)>,
    /// What was written: does uwc say so too?
    expect: Option<String>,
}

impl Wallpapers {
    pub fn only_here(&self) -> bool {
        self.only.unwrap_or(self.own.is_some() || self.of_tags.contains_key(&self.tag))
    }

    /// The one that what is chosen takes the place of.
    pub fn shown(&self) -> &str {
        let by_chance = self.of_tags.get(&self.tag).map(|t| t.1.as_ref().and_then(|p| p.to_str()).unwrap_or_default());
        self.own.as_deref().or(by_chance).filter(|_| self.only_here()).unwrap_or(&self.current)
    }

    /// The tag that shows has something of its own.
    pub fn has_own(&self) -> bool {
        self.own.is_some() || self.of_tags.contains_key(&self.tag)
    }

    pub fn forget(&mut self) {
        self.enough.store(true, Relaxed);
        self.small.clear();
    }
}

/// PNG and JPEG, which uwc reads, by name.
fn pictures(folder: &Path) -> Vec<PathBuf> {
    let known = |p: &PathBuf| {
        let end = p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
        let hidden = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
        !hidden && ["png", "jpg", "jpeg"].contains(&end.as_str()) && p.is_file()
    };
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut all: Vec<_> = entries.map(|e| e.path()).filter(known).collect();
    all.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    all
}

/// The folders in it that have pictures. (Not those in them in turn.)
fn sets(folder: &Path) -> Vec<(String, usize)> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let named =
        |p: PathBuf| Some((p.file_name()?.to_str().filter(|n| !n.starts_with('.'))?.to_string(), pictures(&p).len()));
    let mut all: Vec<_> = entries.filter(|p| p.is_dir()).filter_map(named).filter(|s| s.1 > 0).collect();
    all.sort_by_key(|s| s.0.to_lowercase());
    all
}

/// Those of one set; without one, all.
fn of_set(folder: &Path, set: &str) -> Vec<PathBuf> {
    if !set.is_empty() {
        return pictures(&folder.join(set));
    }
    let mut all = pictures(folder);
    all.extend(sets(folder).iter().flat_map(|s| pictures(&folder.join(&s.0))));
    all
}

/// A picture, small. None: it cannot be read, or is too large to try.
fn small(file: &Path) -> Option<Picture> {
    let mut data = Vec::new();
    std::fs::File::open(file).ok()?.take(BYTES + 1).read_to_end(&mut data).ok()?;
    if data.len() as u64 > BYTES {
        return None;
    }
    let mut p = if data.starts_with(b"\x89PNG") {
        Picture::decode(&data, SIDE)?
    } else {
        let options = DecoderOptions::default().set_max_width(SIDE).set_max_height(SIDE);
        let options = options.jpeg_set_out_colorspace(ColorSpace::BGRA);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
        let px = d.decode().ok()?;
        let (w, h) = d.dimensions()?;
        (px.len() == w * h * 4).then_some(Picture { w, h, px })?
    };
    p.px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
    Some(p.small(SMALL.0, SMALL.1))
}

/// One that has not had its turn yet, chosen by `chance`; when all have, they start again, not with the last one.
fn any<'a>(all: &'a [PathBuf], had: &mut Vec<PathBuf>, chance: u64) -> Option<&'a PathBuf> {
    had.retain(|p| all.contains(p));
    let mut left: Vec<_> = all.iter().filter(|p| !had.contains(p)).collect();
    if left.is_empty() {
        let last = had.pop();
        had.clear();
        left = all.iter().filter(|p| all.len() < 2 || Some(*p) != last.as_ref()).collect();
    }
    let next = *left.get((chance % left.len().max(1) as u64) as usize)?;
    had.push(next.clone());
    Some(next)
}

/// Different every time, which is all that a wallpaper needs.
fn chance() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

/// The one `by` further than this one, round and round; from none, the first or the last.
fn stepped<'a>(all: &'a [PathBuf], current: &str, by: isize) -> Option<&'a PathBuf> {
    let n = all.len() as isize;
    let at = all.iter().position(|p| p.to_str() == Some(current));
    let next = at.map_or(if by > 0 { 0 } else { n - 1 }, |i| (i as isize + by).rem_euclid(n.max(1)));
    all.get(usize::try_from(next).ok()?)
}

/// A path as it is in the config, written out.
fn written_out(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    shots::folder(path).to_string_lossy().into_owned()
}

/// What a tag has of its own there.
fn own_of(config: &str, tag: u32) -> Option<String> {
    let raw = edit::get(config, &way(&[&format!("tag {tag}"), "background-image"]))?;
    let node = crate::kdl::parse(&format!("x {raw}")).ok()?;
    node.first()?.arg_str(0).map(written_out)
}

impl Shell {
    /// The set that the list is about: of this tag, if it has one, or that of all.
    pub(super) fn set_shown(&self) -> Option<&String> {
        let c = &self.config.wallpaper;
        if self.wallpapers.only_here() {
            c.tags.get(&self.wallpapers.tag)
        } else {
            Some(&c.set)
        }
    }

    fn find_wallpapers(&mut self) {
        let folder = shots::folder(&self.config.wallpaper.folder);
        let set = self.set_shown().unwrap_or(&self.config.wallpaper.set);
        self.wallpapers.files = of_set(&folder, set);
    }

    /// Looks for the pictures, and asks uwc which one shows: the answer is [`Self::wallpaper_is`].
    pub(super) fn ask_wallpaper(&mut self, step: Option<isize>) -> Result<(), String> {
        let folder = shots::folder(&self.config.wallpaper.folder);
        (self.wallpapers.tag, self.wallpapers.only) = (self.tag_shown(), None);
        self.find_wallpapers();
        self.wallpapers.sets = sets(&folder);
        if step.is_some() && self.wallpapers.files.is_empty() {
            return Err(t!("there are no pictures in {}", folder.display()));
        }
        if self.state.protocol < 2 {
            return Err(t!("this uwc is too old to say which wallpaper it has").into());
        }
        self.wallpapers.step = step;
        self.uwc.send("describe");
        Ok(())
    }

    /// Another one by chance: of the tag that shows, if that has a set of its own.
    pub(super) fn random_wallpaper(&mut self) -> Result<(), String> {
        let tag = self.tag_shown();
        if self.config.wallpaper.tags.contains_key(&tag) && self.state.protocol >= 8 {
            return self.random_of_tag(tag);
        }
        self.random_of_all()
    }

    fn random_of_tag(&mut self, tag: u32) -> Result<(), String> {
        let set = self.config.wallpaper.tags.get(&tag).cloned().unwrap_or_default();
        let folder = shots::folder(&self.config.wallpaper.folder);
        let next = any(&of_set(&folder, &set), self.wallpapers.had.entry(tag).or_default(), chance()).cloned();
        let there = next.is_some();
        self.put_on_tag(tag, set.clone(), next);
        if there {
            Ok(())
        } else {
            Err(t!("there are no pictures in {}", folder.join(set).display()))
        }
    }

    fn put_on_tag(&mut self, tag: u32, set: String, picture: Option<PathBuf>) {
        self.uwc.send(&match picture.as_ref().and_then(|p| p.to_str()) {
            Some(p) => format!("tag-picture {tag} {p}"),
            None => format!("tag-picture {tag} off"),
        });
        if self.wallpapers.of_tags.insert(tag, (set, picture)).is_none() {
            self.uwc.send("get background-image-mode");
        }
        self.dirty(Kind::List);
    }

    /// uwc has read its config, or an option was set: how pictures lie may have changed.
    pub(super) fn wallpapers_again(&mut self) {
        if !self.wallpapers.of_tags.is_empty() {
            self.uwc.send("get background-image-mode");
        }
    }

    /// (Only when it is another one: setting it is such a change too, and would go round and round.)
    pub(super) fn wallpaper_mode(&mut self, is: &str) {
        if is != "fill" && !self.wallpapers.of_tags.is_empty() {
            self.uwc.send("set background-image-mode \"fill\"");
        }
    }

    /// Tags have a picture out of their own set, as the config says.
    fn turn_tags(&mut self) {
        // (An older uwc cannot do that; it said so at the start.)
        if self.state.monitors.is_empty() || self.state.protocol < 8 {
            return;
        }
        let gone = |(t, _): &(&u32, &(String, _))| !self.config.wallpaper.tags.contains_key(t);
        for tag in self.wallpapers.of_tags.iter().filter(gone).map(|t| *t.0).collect::<Vec<_>>() {
            self.uwc.send(&format!("tag-picture {tag} off"));
            self.wallpapers.of_tags.remove(&tag);
        }
        for (tag, set) in self.config.wallpaper.tags.clone() {
            if self.wallpapers.of_tags.get(&tag).is_none_or(|t| t.0 != set) {
                let _ = self.random_of_tag(tag);
            }
        }
    }

    /// For every tag that has none of its own. Only for now: uwc's config stays as it is.
    fn random_of_all(&mut self) -> Result<(), String> {
        let folder = shots::folder(&self.config.wallpaper.folder);
        let all = of_set(&folder, &self.config.wallpaper.set);
        // (What shows now has had its turn.)
        let current = PathBuf::from(&self.wallpapers.current);
        let had = self.wallpapers.had.entry(0).or_default();
        if had.is_empty() && all.contains(&current) {
            had.push(current);
        }
        let next = any(&all, had, chance()).and_then(|p| p.to_str());
        let next = next.ok_or_else(|| t!("there are no pictures in {}", folder.display()))?.to_string();
        self.uwc.send(&format!("set background-image {}", edit::quoted(&next)));
        self.uwc.send("set background-image-mode \"fill\"");
        self.wallpapers.current = next;
        self.dirty(Kind::List);
        Ok(())
    }

    pub(super) fn turn_wallpaper(&mut self, now: Instant, wake: &mut Wake) {
        self.turn_tags();
        let Some(every) = self.config.wallpaper.every else {
            self.wallpapers.due = None;
            return;
        };
        // (Its turn comes after the game.)
        if self.game.on {
            return;
        }
        if self.wallpapers.due.is_none_or(|(at, was)| at <= now || was != every) {
            // (A folder without pictures: looked in again the next time.)
            let _ = self.random_of_all();
            for tag in self.wallpapers.of_tags.keys().copied().collect::<Vec<_>>() {
                let _ = self.random_of_tag(tag);
            }
            self.wallpapers.due = Some((now + every, every));
        }
        if let Some((at, _)) = self.wallpapers.due {
            wake.at(at);
        }
    }

    /// Turns that on or off, in oblong's config.
    pub(super) fn wallpaper_by_chance(&mut self) {
        let on = self.config.wallpaper.every.is_none();
        let every = on.then(|| Duration::from_secs(10 * 60));
        if let Err(e) = self.write_own(&["wallpaper", "every"], Some(if on { "\"10m\"" } else { "\"never\"" })) {
            self.wallpaper_note(t!("{}. It is like this only for now", e));
        }
        self.config.wallpaper.every = every;
        self.dirty(Kind::List);
    }

    /// Only the pictures of this folder from now on, or (empty) all of them.
    pub(super) fn wallpaper_set(&mut self, to: &str) {
        if self.wallpapers.only_here() {
            return self.tag_set(Some(to));
        }
        let value = edit::quoted(to);
        if let Err(e) = self.write_own(&["wallpaper", "set"], (!to.is_empty()).then_some(&value[..])) {
            self.wallpaper_note(t!("{}. It is like this only for now", e));
        }
        self.config.wallpaper.set = to.into();
        // (What comes by chance is one of these at once.)
        self.wallpapers.due = None;
        self.wallpapers.files = of_set(&shots::folder(&self.config.wallpaper.folder), to);
        self.make_small();
        self.dirty(Kind::List);
    }

    /// The tag that shows has a set of its own from now on, or (None) no longer.
    fn tag_set(&mut self, to: Option<&str>) {
        let tag = self.wallpapers.tag;
        if to.is_some() && self.state.protocol < 8 {
            return self.wallpaper_note(t!("this uwc is too old for that").into());
        }
        let value = to.map(edit::quoted);
        if let Err(e) = self.write_own(&["wallpaper", &format!("tag {tag}"), "set"], value.as_deref()) {
            self.wallpaper_note(t!("{}. It is like this only for now", e));
        }
        // (One in uwc's config goes before what comes by chance.)
        if to.is_some() && self.wallpapers.own.is_some() {
            self.set_own(None);
        }
        match to {
            Some(set) => drop(self.config.wallpaper.tags.insert(tag, set.into())),
            None => drop(self.config.wallpaper.tags.remove(&tag)),
        }
        self.turn_tags();
        self.wallpapers.only = None;
        self.find_wallpapers();
        self.make_small();
        self.dirty(Kind::List);
    }

    /// The tag that shows has what the others have.
    pub(super) fn wallpaper_shared(&mut self) {
        if self.config.wallpaper.tags.contains_key(&self.wallpapers.tag) {
            self.tag_set(None);
        }
        if self.wallpapers.own.is_some() {
            self.set_own(None);
        }
    }

    /// One setting in oblong's config; None: as it comes.
    pub(super) fn write_own(&self, setting: &[&str], value: Option<&str>) -> Result<(), String> {
        let file = self.file.as_ref().ok_or(t!("oblong has no config file"))?;
        let was = crate::config::read_text(file)?.unwrap_or_default();
        let new = match value {
            Some(v) => edit::set(&was, &way(setting), v)?,
            None => edit::unset(&was, &way(setting))?,
        };
        let check = |f: &Path| {
            let text = crate::config::read_text(f)?.unwrap_or_default();
            Config::default().with(&text).map(drop)
        };
        edit::write(file, &new, check).map_err(|w| w.what)
    }

    fn tag_shown(&self) -> u32 {
        let m = self.state.monitor(&self.state.selmon);
        m.and_then(|m| m.tags.iter().find(|t| t.active)).map_or(1, |t| t.n)
    }

    /// Makes the small pictures, one after the other, as long as they are wanted.
    pub(super) fn make_small(&mut self) {
        let Some(to) = self.wallpapers.arrived.clone() else { return };
        self.wallpapers.forget();
        self.wallpapers.enough = Arc::default();
        let (files, enough) = (self.wallpapers.files.clone(), self.wallpapers.enough.clone());
        std::thread::spawn(move || {
            for file in files {
                if enough.load(Relaxed) {
                    break;
                }
                if let Some(p) = small(&file) {
                    let _ = to.send((file, p));
                }
            }
        });
    }

    pub fn small_wallpaper(&mut self, (file, picture): (PathBuf, Picture)) {
        if !self.wallpapers.enough.load(Relaxed) {
            self.wallpapers.small.insert(file, Arc::new(picture));
            self.dirty(Kind::List);
        }
    }

    pub(super) fn wallpaper_is(&mut self, d: &Described) {
        self.wallpapers.current = written_out(&d.text("background-image").unwrap_or_default());
        self.wallpapers.file.clone_from(&d.config);
        // (Again: a change of tag just before it was asked may only have been heard of now.)
        self.wallpapers.tag = self.tag_shown();
        let config = d.config.as_ref().and_then(|f| crate::config::read_text(f).ok().flatten());
        self.wallpapers.own = config.and_then(|c| own_of(&c, self.wallpapers.tag));
        if let Some(expected) = self.wallpapers.expect.take() {
            if expected != self.wallpapers.current {
                self.wallpaper_note(
                    t!("uwc's config sets another wallpaper further down, or in a file it includes").into(),
                );
            }
        }
        if let Some(by) = self.wallpapers.step.take() {
            if let Some(next) = stepped(&self.wallpapers.files, self.wallpapers.shown(), by).cloned() {
                let tag = self.wallpapers.tag;
                match self.config.wallpaper.tags.get(&tag).cloned() {
                    Some(set) if self.wallpapers.own.is_none() => self.put_on_tag(tag, set, Some(next)),
                    _ => self.set_wallpaper(Some(&next)),
                }
            }
        }
        self.dirty(Kind::List);
    }

    /// For the tag that shows only, or for all of them again.
    pub(super) fn wallpaper_only(&mut self) {
        self.wallpapers.only = Some(!self.wallpapers.only_here());
        self.find_wallpapers();
        self.make_small();
        self.dirty(Kind::List);
    }

    /// None: no picture.
    pub(super) fn set_wallpaper(&mut self, to: Option<&Path>) {
        let Some(value) = to.map_or(Some(""), Path::to_str).map(String::from) else { return };
        if self.wallpapers.only_here() {
            // (One that was chosen takes the place of those by chance.)
            if self.config.wallpaper.tags.contains_key(&self.wallpapers.tag) {
                self.tag_set(None);
            }
            return self.set_own(Some(value));
        }
        // What was chosen by hand stays as long as one by chance would; "no wallpaper" stays for good.
        if value.is_empty() && self.config.wallpaper.every.is_some() {
            self.wallpaper_by_chance();
        }
        self.wallpapers.due = self.config.wallpaper.every.map(|e| (Instant::now() + e, e));
        match self.write_wallpaper(&value, None) {
            Ok(()) => {
                self.wallpapers.expect = Some(value.clone());
                self.uwc.send("reload");
                self.uwc.send("describe");
            }
            Err(e) => {
                // (Only for now: until uwc reads its config again.)
                self.uwc.send(&format!("set background-image {}", edit::quoted(&value)));
                if !value.is_empty() {
                    self.uwc.send("set background-image-mode \"fill\"");
                }
                self.wallpaper_note(t!("{}. It is like this only for now", e));
            }
        }
        self.wallpapers.current = value;
        self.dirty(Kind::List);
    }

    /// Of the tag that shows. None: it has no own one any more.
    pub(super) fn set_own(&mut self, value: Option<String>) {
        match self.write_wallpaper(value.as_deref().unwrap_or_default(), Some((self.wallpapers.tag, value.is_some()))) {
            Ok(()) => {
                // (Without one of its own the choice is for all again.)
                (self.wallpapers.own, self.wallpapers.only) = (value, None);
                self.uwc.send("reload");
                self.uwc.send("describe");
            }
            // (uwc takes no change for one tag while it runs.)
            Err(e) => self.wallpaper_note(e),
        }
        self.dirty(Kind::List);
    }

    /// `tag`: for this one only, and whether it is to have its own.
    fn write_wallpaper(&self, value: &str, tag: Option<(u32, bool)>) -> Result<(), String> {
        let file = self.wallpapers.file.as_ref().ok_or(t!("uwc has no config file"))?;
        let was = crate::config::read_text(file)?.unwrap_or_default();
        let mut new = match tag {
            None => edit::set(&was, &way(&["options", "background-image"]), &edit::quoted(value))?,
            Some((n, own)) => {
                let at = way(&[&format!("tag {n}"), "background-image"]);
                if own {
                    edit::set(&was, &at, &edit::quoted(value))?
                } else {
                    edit::unset(&was, &at)?
                }
            }
        };
        if !value.is_empty() {
            new = edit::set(&new, &way(&["options", "background-image-mode"]), "\"fill\"")?;
        }
        let checker = crate::uwc::program_of(&self.uwc);
        edit::write(file, &new, |f| crate::settings::check(&checker, f)).map_err(|w| w.what)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_and_round() {
        let all: Vec<PathBuf> = ["/a.png", "/b.jpg", "/c.png"].iter().map(PathBuf::from).collect();
        let at = |current, by| stepped(&all, current, by).and_then(|p| p.to_str());
        assert_eq!(
            (at("/a.png", 1), at("/c.png", 1), at("/a.png", -1)),
            (Some("/b.jpg"), Some("/a.png"), Some("/c.png"))
        );
        assert_eq!((at("", 1), at("/elsewhere.png", -1)), (Some("/a.png"), Some("/c.png")));
        assert_eq!(stepped(&[], "", 1), None);
    }

    #[test]
    fn small_ones() {
        let dir = std::env::temp_dir().join(format!("oblong-small-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = Picture { w: 1024, h: 512, px: [0, 0, 200, 255].repeat(1024 * 512) };
        std::fs::write(dir.join("red.png"), p.png().unwrap()).unwrap();
        let small_one = small(&dir.join("red.png")).unwrap();
        assert_eq!((small_one.w, small_one.h, &small_one.px[..4]), (256, 128, &[0, 0, 200, 255][..]));
        std::fs::write(dir.join("broken.jpg"), "no picture").unwrap();
        assert_eq!(small(&dir.join("broken.jpg")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_tag_has() {
        let config = "options { background-image \"/all.png\"; }\ntag 2 {\n    background-image \"/two.png\"\n}\n";
        assert_eq!((own_of(config, 2), own_of(config, 1)), (Some("/two.png".into()), None));
    }

    #[test]
    fn each_has_its_turn() {
        let all: Vec<PathBuf> = ["a", "b", "c"].iter().map(PathBuf::from).collect();
        let mut had = Vec::new();
        let mut seen: Vec<_> = (0..300).map(|i| any(&all, &mut had, i * 7 + i / 3).unwrap().clone()).collect();
        assert!(seen.windows(2).all(|w| w[0] != w[1]), "never the same twice in a row");
        for round in seen.chunks_mut(3) {
            round.sort();
            assert_eq!(round, all);
        }
        assert_eq!((any(&all[..1], &mut had, 5), any(&[], &mut had, 5)), (Some(&all[0]), None));
    }

    #[test]
    fn folders_are_sets() {
        let dir = std::env::temp_dir().join(format!("oblong-sets-{}", std::process::id()));
        for name in ["b", "Nature", ".hidden", "empty"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        for name in ["top.png", "Nature/1.jpg", "Nature/2.jpg", "b/3.png", ".hidden/4.png", "empty/x.txt"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        assert_eq!(sets(&dir), [("b".to_string(), 1), ("Nature".into(), 2)]);
        let names = |set: &str| {
            let of = |p: &PathBuf| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned();
            of_set(&dir, set).iter().map(of).collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["top.png", "b/3.png", "Nature/1.jpg", "Nature/2.jpg"]);
        assert_eq!((names("Nature").len(), names("gone").len()), (2, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_pictures() {
        let dir = std::env::temp_dir().join(format!("oblong-wallpapers-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder.png")).unwrap();
        for name in ["b.PNG", "A.jpeg", "c.jpg", ".hidden.png", "notes.txt"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let names: Vec<_> =
            pictures(&dir).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["A.jpeg", "b.PNG", "c.jpg"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
