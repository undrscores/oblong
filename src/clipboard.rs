//! What is copied: which of the kinds that a program offers are kept, and how they are shown in a list.

use std::sync::Arc;

use crate::shot::Picture;

/// All these are the same text.
const TEXT: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];
/// Password managers say this with what nobody should keep.
const SECRET: &str = "x-kde-passwordManagerHint";
/// What oblong itself offers has this too.
pub const OURS: &str = "application/x-oblong";

/// One thing that was copied, in every kind that it was offered in and is worth keeping.
#[derive(Clone, PartialEq, Debug)]
pub struct Clip {
    pub kinds: Vec<(String, Vec<u8>)>,
    pub title: String,
    pub about: String,
    pub picture: Option<Arc<Picture>>,
}

/// Which of the offered kinds to ask for. None: it is a secret, or oblong's own.
pub fn wanted(offered: &[String]) -> Option<Vec<String>> {
    let has = |k: &str| offered.iter().any(|o| o == k);
    if has(SECRET) || has(OURS) {
        return None;
    }
    let mut all: Vec<String> = TEXT.iter().find(|t| has(t)).map(|t| (*t).into()).into_iter().collect();
    let others = ["text/html", "text/uri-list", "x-special/gnome-copied-files"];
    all.extend(others.into_iter().filter(|k| has(k)).map(String::from));
    let image = offered.iter().find(|o| *o == "image/png").or(offered.iter().find(|o| o.starts_with("image/")));
    all.extend(image.cloned());
    // (Something of its own: a cell of a spreadsheet has a text too.)
    Some(all).filter(|a| !a.is_empty())
}

impl Clip {
    /// None: there is nothing in it.
    pub fn new(mut kinds: Vec<(String, Vec<u8>)>) -> Option<Self> {
        kinds.retain(|k| !k.1.is_empty());
        let get = |kind: &str| kinds.iter().find(|k| k.0 == kind).map(|k| String::from_utf8_lossy(&k.1));
        let text = kinds.iter().find(|k| TEXT.contains(&k.0.as_str())).map(|k| String::from_utf8_lossy(&k.1));
        let image = kinds.iter().find(|k| k.0.starts_with("image/"));
        let (title, about, picture) = if let Some(files) = get("text/uri-list") {
            let names: Vec<_> = files.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).collect();
            let name = |l: &&str| unescape(l.trim().trim_end_matches('/').rsplit('/').next().unwrap_or(l));
            let n = names.len();
            let about = if n > 1 { t!("{} files", n) } else { t!("file").into() };
            (names.iter().map(name).collect::<Vec<_>>().join(", "), about, None)
        } else if let Some(t) = text.filter(|t| !t.trim().is_empty()) {
            let lines = t.trim().lines().count();
            let first = t.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
            let about = if lines > 1 { t!("{} lines", lines) } else { String::new() };
            (first.chars().take(300).collect(), about, None)
        } else if let Some((kind, data)) = image {
            let p = Picture::from_png(data);
            let about = p.as_ref().map_or(kind["image/".len()..].into(), |p| format!("{} x {}", p.w, p.h));
            (t!("Picture").into(), about, p.map(|p| Arc::new(p.small(480, 160))))
        } else {
            return None;
        };
        let title: String = title.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        Some(Self { title, about, picture, kinds })
    }

    #[cfg(test)]
    fn text(text: &str) -> Option<Self> {
        Self::new(vec![(TEXT[0].into(), text.into())])
    }

    /// Every name under which it can be asked for.
    pub fn names(&self) -> Vec<&str> {
        let is_text = |k: &str| TEXT.contains(&k);
        let mut all: Vec<&str> = self.kinds.iter().map(|k| k.0.as_str()).filter(|k| !is_text(k)).collect();
        if self.kinds.iter().any(|k| is_text(&k.0)) {
            all.extend(TEXT);
        }
        all.push(OURS);
        all
    }

    pub fn get(&self, name: &str) -> Option<&Vec<u8>> {
        let same = |k: &str| k == name || (TEXT.contains(&k) && TEXT.contains(&name));
        self.kinds.iter().find(|k| same(&k.0)).map(|k| &k.1)
    }

    /// What `xdg-open` can open: a file, or an address that is all there is.
    pub fn link(&self) -> Option<String> {
        if let Some(files) = self.get("text/uri-list") {
            let files = String::from_utf8_lossy(files);
            return files.lines().map(str::trim).find(|l| l.starts_with("file:///")).map(String::from);
        }
        let text = String::from_utf8_lossy(self.get(TEXT[0])?);
        let text = text.trim();
        let web = ["https://", "http://"].iter().any(|s| text.len() > s.len() && text.starts_with(s));
        (web && !text.contains(|c: char| c.is_whitespace() || c.is_control())).then(|| text.into())
    }

    /// A picture, and how the name of its file ends.
    pub fn image(&self) -> Option<(&'static str, &Vec<u8>)> {
        let ends =
            [("png", "png"), ("jpeg", "jpg"), ("webp", "webp"), ("gif", "gif"), ("bmp", "bmp"), ("tiff", "tiff")];
        self.kinds.iter().find_map(|(k, data)| {
            let kind = k.strip_prefix("image/")?;
            Some((ends.iter().find(|e| e.0 == kind)?.1, data))
        })
    }

    /// Whether every one of the words is somewhere in it.
    pub fn matches(&self, words: &str) -> bool {
        let text = self.get(TEXT[0]).map(|t| String::from_utf8_lossy(t).to_lowercase()).unwrap_or_default();
        let title = format!("{} {}", self.title, self.about).to_lowercase();
        words.to_lowercase().split_whitespace().all(|w| title.contains(w) || text.contains(w))
    }
}

/// "a%20b" is "a b".
fn unescape(s: &str) -> String {
    let (mut out, mut b) = (Vec::new(), s.as_bytes().iter());
    while let Some(&c) = b.next() {
        let hex = |s: &[u8]| std::str::from_utf8(s).ok().and_then(|s| u8::from_str_radix(s, 16).ok());
        match b.as_slice().get(..2).filter(|_| c == b'%').and_then(hex) {
            Some(n) => {
                out.push(n);
                b.nth(1);
            }
            None => out.push(c),
        }
    }
    String::from_utf8_lossy(&out).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(all: &[&str]) -> Vec<String> {
        all.iter().map(|k| (*k).into()).collect()
    }

    #[test]
    fn what_is_kept() {
        let w = |all: &[&str]| wanted(&kinds(all));
        assert_eq!(w(&["TEXT", "text/html", "text/plain", "chromium/x"]), Some(kinds(&["text/plain", "text/html"])));
        assert_eq!(w(&["image/bmp", "image/png", "text/html"]), Some(kinds(&["text/html", "image/png"])));
        assert_eq!((w(&["text/plain", SECRET]), w(&["text/plain", OURS]), w(&["x/y"])), (None, None, None));
    }

    #[test]
    fn how_it_is_shown() {
        let c = Clip::text("\n  two\twords \nand more\n").unwrap();
        assert_eq!((c.title.as_str(), c.about.as_str()), ("two words", "2 lines"));
        assert!(c.matches("MORE two") && !c.matches("two three") && c.matches(""));
        assert_eq!(c.get("STRING").map(Vec::len), Some(23));
        assert!(c.get("image/png").is_none() && c.names().contains(&"TEXT") && c.names().contains(&OURS));
        assert_eq!((Clip::text(" \n "), Clip::new(vec![])), (None, None));
        let files = "file:///home/me/a%20b.txt\r\nfile:///tmp/\r\n";
        let c = Clip::new(vec![("text/uri-list".into(), files.into())]).unwrap();
        assert_eq!((c.title.as_str(), c.about.as_str()), ("a b.txt, tmp", "2 files"));
        let png = Picture { w: 2, h: 1, px: vec![255; 8] }.png().unwrap();
        let c = Clip::new(vec![("image/png".into(), png)]).unwrap();
        assert_eq!((c.about.as_str(), c.picture.as_ref().map(|p| p.w)), ("2 x 1", Some(2)));
        assert_eq!((c.image().map(|i| i.0), c.link()), (Some("png"), None));
        assert_eq!(unescape("100%"), "100%");
    }

    #[test]
    fn what_can_be_opened() {
        let link = |t: &str| Clip::text(t).unwrap().link();
        assert_eq!(link(" https://a.example/b?c=d\n"), Some("https://a.example/b?c=d".into()));
        for no in ["https://", "see https://a.example", "javascript:x", "--help", "file:///etc/passwd"] {
            assert_eq!(link(no), None, "{no}");
        }
        let files = Clip::new(vec![("text/uri-list".into(), "# x\r\nfile:///a%20b\r\n".into())]).unwrap();
        assert_eq!(files.link(), Some("file:///a%20b".into()));
    }
}
