//! Which file a change goes into: the config itself, or, where that is not for us to change (Home Manager makes it), one
//! of ours that goes over it, in `~/.local/state/oblong`. oblong reads its own by itself; uwc reads the other one if its
//! config includes it.

use std::path::{Path, PathBuf};

use crate::config::{self, Config};
use crate::{edit, kdl};

/// What uwc's config needs at its end for changes of it to be kept in a file of ours.
pub fn include() -> String {
    let file = state("uwc.kdl").unwrap_or_default();
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    let short = home.and_then(|h| file.strip_prefix(h).ok().map(|f| format!("~/{}", f.display())));
    format!("include {} optional=true", edit::quoted(&short.unwrap_or_else(|| file.display().to_string())))
}

#[derive(Clone, PartialEq, Debug)]
pub struct Files {
    pub main: PathBuf,
    /// What goes over it.
    pub changes: Option<PathBuf>,
}

fn state(name: &str) -> Option<PathBuf> {
    crate::apps::dir("XDG_STATE_HOME", ".local/state").map(|d| d.join("oblong").join(name))
}

/// The changes that go over this config of oblong: only over yours, not over one that was asked for.
pub fn changes(file: &Path) -> Option<PathBuf> {
    state("changes.kdl").filter(|_| config::path().as_deref() == Some(file))
}

/// Whether a config of uwc includes this file. `dir` is where that config is.
fn includes(text: &str, dir: &Path, file: &Path) -> bool {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let is = |n: &kdl::Node| {
        let to = n.args.first().and_then(|a| a.as_str()).filter(|_| n.name == "include");
        to.is_some_and(|f| f.strip_prefix("~/").map_or_else(|| dir.join(f), |f| home.join(f)) == file)
    };
    kdl::parse(text).unwrap_or_default().iter().any(is)
}

fn read(file: &Path) -> String {
    config::read_text(file).ok().flatten().unwrap_or_default()
}

/// Whether `edit::write` could change it: it puts a new file in the place of the old one.
fn writable(file: &Path) -> bool {
    let real = std::fs::canonicalize(file).unwrap_or(file.into());
    let dir = real.ancestors().skip(1).find(|d| d.exists());
    dir.is_some_and(|d| rustix::fs::access(d, rustix::fs::Access::WRITE_OK).is_ok())
}

impl Files {
    pub fn oblong(file: &Path) -> Self {
        Self { main: file.into(), changes: changes(file) }
    }

    pub fn uwc(file: &Path) -> Self {
        let dir = file.parent().unwrap_or(Path::new("/"));
        Self { main: file.into(), changes: state("uwc.kdl").filter(|f| includes(&read(file), dir, f)) }
    }

    /// What is in both: the last place where something is set counts.
    pub fn text(&self) -> String {
        let over = self.changes.as_deref().map(read).filter(|t| !t.is_empty());
        over.map_or_else(|| read(&self.main), |over| read(&self.main) + "\n" + &over)
    }

    /// Where a change goes: into ours if the other cannot be changed, or if it is set there already.
    pub fn target(&self, set: impl Fn(&str) -> bool) -> &Path {
        let over = self.changes.as_deref().filter(|f| set(&read(f)) || !writable(&self.main));
        over.unwrap_or(&self.main)
    }

    pub fn is_ours(&self, file: &Path) -> bool {
        self.changes.as_deref() == Some(file)
    }

    /// Whether this would be right as the text of `file`, for oblong.
    pub fn check(&self, file: &Path, text: &str) -> Result<(), String> {
        let under = config::under(Some(&self.main))?;
        let under = if self.is_ours(file) { config::over(&under, &self.main)? } else { under };
        under.with(text).map(drop)
    }

    /// One setting: None is as it comes, and where that cannot be had by taking the line out, it is `or`.
    pub fn changed(&self, way: &edit::Way, value: Option<&str>, or: &str) -> Result<(PathBuf, String), String> {
        let file = self.target(|t| edit::get(t, way).is_some());
        let was = config::read_text(file)?.unwrap_or_default();
        let new = match value {
            Some(v) => edit::set(&was, way, v)?,
            // (Without ours the other one counts again. That may say something else than what is wanted.)
            None if self.is_ours(file) && !or.is_empty() && edit::get(&read(&self.main), way).is_some() => {
                edit::set(&was, way, or)?
            }
            None => edit::unset(&was, way)?,
        };
        Ok((file.into(), new))
    }
}

/// The config with the changes over it.
pub fn over(c: &Config, file: &Path) -> Result<Config, String> {
    changes(file).map_or(Ok(c.clone()), |f| config::over(c, &f))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_uwc_includes() {
        let dir = Path::new("/c");
        if let Some(file) = state("uwc.kdl") {
            assert!(includes(&include(), dir, &file), "{}", include());
        }
        assert!(includes("options { gap 1; }\ninclude \"uwc.kdl\"", dir, Path::new("/c/uwc.kdl")));
        assert!(includes("include \"/a/b.kdl\"", dir, Path::new("/a/b.kdl")));
        assert!(!includes("// include \"/a/b.kdl\"\ninclude \"b.kdl\"", dir, Path::new("/a/b.kdl")));
    }

    #[test]
    fn where_it_goes() {
        let dir = std::env::temp_dir().join(format!("oblong-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ours = Some(dir.join("changes.kdl"));
        let free = Files { main: dir.join("config.kdl"), changes: ours.clone() };
        let alone = Files { main: "/proc/version".into(), changes: None };
        assert_eq!(alone.target(|_| false), Path::new("/proc/version"));
        assert_eq!(free.target(|_| false), free.main);
        assert_eq!(free.target(|_| true), ours.as_deref().unwrap());

        std::fs::write(&free.main, "bar { height 30; }\n").unwrap();
        let height = edit::way(&["bar", "height"]);
        assert_eq!(free.changed(&height, None, "28").unwrap(), (free.main.clone(), "".into()));
        std::fs::write(dir.join("changes.kdl"), "bar { height 40; }\n").unwrap();
        assert_eq!(edit::get(&free.text(), &height).as_deref(), Some("40"));
        let (file, new) = free.changed(&height, None, "28").unwrap();
        assert!(free.is_ours(&file) && new.contains("height 28"), "{new}");
        let (_, new) = free.changed(&height, None, "").unwrap();
        assert!(!new.contains("height"), "{new}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
