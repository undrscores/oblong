//! Tells when the config was saved, that of the system under it, or our changes over it. Editors write a new file and give it the name of the
//! old one, and a system changes a link somewhere on the way to it: so it is the directories that are watched, and
//! whether something happened to the files is seen from the files. (uwc's config/watch.rs does the same.)

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

/// Which file it is, when it changed, and how long it is.
type Stamp = (u64, u64, i64, i64, u64);

pub struct Watch {
    file: PathBuf,
    /// As the files were last time.
    stamps: Vec<Option<Stamp>>,
}

/// The first can be read when something happened: then ask the other whether it was to the config.
pub fn new(file: PathBuf) -> Option<(OwnedFd, Watch)> {
    let fd = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).ok()?;
    let mut watch = Watch { file, stamps: Vec::new() };
    watch.look(&fd);
    Some((fd, watch))
}

impl Watch {
    pub fn changed(&mut self, fd: &OwnedFd) -> bool {
        let mut buffer = [0; 4096];
        while rustix::io::read(fd, &mut buffer).is_ok_and(|n| n > 0) {}
        self.look(fd)
    }

    fn look(&mut self, fd: &OwnedFd) -> bool {
        let files = [Some(self.file.clone()), crate::config::system(&self.file), crate::files::changes(&self.file)];
        let files: Vec<_> = files.into_iter().flatten().collect();
        let itself = WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF;
        let inside = WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::ATTRIB;
        // (Again each time: a directory may be a new one, or a link go elsewhere.)
        for (dir, counts) in files.iter().flat_map(|f| directories(f)) {
            let what = WatchFlags::MASK_ADD | itself | if counts { inside } else { WatchFlags::empty() };
            let _ = inotify::add_watch(fd, &dir, what);
        }
        // (After that, so that nothing gets lost in between.)
        let now = files.iter().map(|f| stamp(f)).collect();
        let was = std::mem::replace(&mut self.stamps, now);
        was != self.stamps
    }
}

fn stamp(file: &Path) -> Option<Stamp> {
    // (The time that also changes with who may read it.)
    std::fs::metadata(file).ok().map(|m| (m.dev(), m.ino(), m.ctime(), m.ctime_nsec(), m.size()))
}

/// The directories where a change can make `file` another one, and whether it is what is in them that counts (it itself,
/// a link on the way to it, or what is missing) or only that they stay where they are.
fn directories(file: &Path) -> BTreeMap<PathBuf, bool> {
    let mut found = BTreeMap::new();
    let names = |p: &Path| -> Vec<OsString> {
        let named = |c: &Component| matches!(c, Component::Normal(_) | Component::ParentDir);
        p.components().filter(named).map(|c| c.as_os_str().to_owned()).collect()
    };
    let mut at = PathBuf::from("/");
    let mut left: VecDeque<_> = std::path::absolute(file).map_or(Vec::new(), |f| names(&f)).into();
    let mut links = 0;
    while let Some(name) = left.pop_front() {
        if name == ".." {
            at.pop();
            continue;
        }
        let next = at.join(&name);
        if std::fs::symlink_metadata(&next).is_ok_and(|m| m.is_dir()) {
            found.entry(at).or_insert(false);
            at = next;
            continue;
        }
        found.insert(at.clone(), true);
        // (As many as the kernel follows.)
        let Some(to) = std::fs::read_link(&next).ok().filter(|_| links < 40) else { break };
        links += 1;
        if to.is_absolute() {
            at = "/".into();
        }
        names(&to).into_iter().rev().for_each(|n| left.push_front(n));
    }
    found
}
