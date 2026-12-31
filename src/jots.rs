//! What you write down in the launcher: a text file with one on each line, yours to edit too.

use std::io::Write;
use std::path::Path;

/// More than this is not looked through.
const MOST: usize = 2000;

pub fn read(file: &Path) -> Vec<String> {
    let text = std::fs::read(file).unwrap_or_default();
    let text = String::from_utf8_lossy(&text).into_owned();
    text.lines().map(str::trim).filter(|l| !l.is_empty()).take(MOST).map(String::from).collect()
}

pub fn add(file: &Path, what: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // (Its last line may have been left without an end.)
    let gap = std::fs::read(file).is_ok_and(|t| !t.is_empty() && !t.ends_with(b"\n"));
    let mut f = std::fs::OpenOptions::new().append(true).create(true).open(file)?;
    f.write_all(format!("{}{what}\n", if gap { "\n" } else { "" }).as_bytes())
}

/// Takes the first one away that is this. The rest of the file stays as it is.
pub fn remove(file: &Path, what: &str) -> std::io::Result<()> {
    let text = String::from_utf8(std::fs::read(file)?).map_err(std::io::Error::other)?;
    let mut gone = false;
    let mut first = |l: &&str| l.trim() == what && !std::mem::replace(&mut gone, true);
    let rest: String = text.split_inclusive('\n').filter(|l| !first(l)).collect();
    // (A link into somebody's folder for notes stays a link.)
    let file = std::fs::canonicalize(file)?;
    let new = file.with_extension("part");
    std::fs::write(&new, rest)?;
    std::fs::set_permissions(&new, std::fs::metadata(&file)?.permissions())?;
    std::fs::rename(new, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_come_and_go() {
        let dir = std::env::temp_dir().join(format!("oblong-jots-{}", std::process::id()));
        let file = dir.join("in/notes.txt");
        assert!(read(&file).is_empty() && remove(&file, "x").is_err());
        add(&file, "milk").unwrap();
        std::fs::write(&file, "# mine\n\n  milk \nbread").unwrap();
        add(&file, "milk").unwrap();
        assert_eq!(read(&file), ["# mine", "milk", "bread", "milk"]);
        remove(&file, "milk").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "# mine\n\nbread\nmilk\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
