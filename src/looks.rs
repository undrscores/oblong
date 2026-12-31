//! The font of each user, for the login screen, which cannot read what is in their home. oblong writes down the one it
//! draws with, in a directory that everybody may put a file of their own in (the NixOS module makes it, with the sticky
//! bit, when the login screen is on); the login screen takes that of who logged in last. Only a name of a font and a
//! size are read, from a file that is that user's own: nobody else gets to say anything on the login screen.

use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const DIR: &str = "/var/lib/oblong-looks";
/// Nothing longer is a name of a font and a size.
const MOST: u64 = 256;

pub fn dir() -> PathBuf {
    std::env::var_os("OBLONG_LOOKS").map_or(DIR.into(), PathBuf::from)
}

/// Without the directory there is no login screen of oblong, and nothing happens.
pub fn tell(dir: &Path, user: &str, family: &str, size: f32) {
    // (Read as carefully as the login screen does: somebody else can have put anything there.)
    if of(dir, user, crate::pam::me()).is_some_and(|was| was == (family.into(), size)) {
        return;
    }
    let (file, text) = (dir.join(user), format!("{family}\n{size}\n"));
    let new = dir.join(format!(".{user}.new"));
    let _ = std::fs::remove_file(&new);
    let mut options = std::fs::OpenOptions::new();
    let done = options.write(true).create_new(true).mode(0o644).open(&new).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        // (Whatever the umask is.)
        f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644))?;
        std::fs::rename(&new, &file)
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
}

/// The font and size that this user, with this number, wrote down.
pub fn of(dir: &Path, user: &str, id: u32) -> Option<(String, f32)> {
    if user.is_empty() || user.starts_with('.') || user.contains('/') {
        return None;
    }
    // (Not through a link, and not waiting for a pipe.)
    let mut options = std::fs::OpenOptions::new();
    let file = options.read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(dir.join(user)).ok()?;
    let about = file.metadata().ok()?;
    if !about.is_file() || about.uid() != id || about.len() > MOST {
        return None;
    }
    let mut text = String::new();
    file.take(MOST).read_to_string(&mut text).ok()?;
    let mut lines = text.lines();
    let family = lines.next()?;
    // (It is given to `fc-match`, which is not to take it for an option.)
    if family.is_empty() || family.starts_with('-') || family.chars().any(char::is_control) {
        return None;
    }
    let size: f32 = lines.next()?.parse().ok()?;
    (4.0..=200.0).contains(&size).then(|| (family.into(), size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_down_is_read() {
        let dir = std::env::temp_dir().join(format!("oblong-looks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let me = crate::pam::me();
        tell(&dir, "ann", "JetBrains Mono", 14.0);
        assert_eq!(of(&dir, "ann", me), Some(("JetBrains Mono".into(), 14.0)));
        tell(&dir, "ann", "Inter", 13.5);
        assert_eq!(of(&dir, "ann", me), Some(("Inter".into(), 13.5)));
        assert_eq!(of(&dir, "ann", me + 1), None, "a file that somebody else made");
        assert_eq!(of(&dir, "bob", me), None);
        std::os::unix::fs::symlink(dir.join("ann"), dir.join("eve")).unwrap();
        assert_eq!(of(&dir, "eve", me), None, "a link");
        for wrong in ["--help\n13\n", "Inter\n900\n", "Inter\n", "\n13\n", &"x".repeat(300)] {
            std::fs::write(dir.join("bob"), wrong).unwrap();
            assert_eq!(of(&dir, "bob", me), None, "{wrong:?}");
        }
        // What is in the way is not waited on.
        let pipe = std::ffi::CString::new(dir.join("cid").into_os_string().into_encoded_bytes()).unwrap();
        // SAFETY: a path that ends in a zero, which lives until after the call.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o644) }, 0);
        assert_eq!(of(&dir, "cid", me), None);
        tell(&dir, "cid", "Inter", 13.0);
        assert_eq!(of(&dir, "cid", me), Some(("Inter".into(), 13.0)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
