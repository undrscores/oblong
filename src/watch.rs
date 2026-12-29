//! Tells when the config was saved. Editors write a new file and give it the name of the old one, so it is the
//! directories that are watched: the one the file is in, and the one it really is in when it is a link.

use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

pub fn new() -> Option<OwnedFd> {
    inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).ok()
}

pub fn add(watch: &OwnedFd, file: &Path) {
    let on = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::CREATE | WatchFlags::DELETE;
    let real = file.canonicalize().ok();
    for file in [Some(file), real.as_deref()].into_iter().flatten() {
        // Up to the first directory there is: one that is made later is noticed too.
        for dir in file.ancestors().skip(1).take(2) {
            if inotify::add_watch(watch, dir, on).is_ok() {
                break;
            }
        }
    }
}

/// Forget what happened: that something did is enough.
pub fn drain(watch: &OwnedFd) {
    let mut buffer = [0; 4096];
    while rustix::io::read(watch, &mut buffer).is_ok_and(|n| n > 0) {}
}
