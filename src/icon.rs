//! The pictures of programs in the tray: they send one, or say what it is called. Pictures made of lines (SVG) are not
//! read: that would take a library larger than all of oblong. Such a program has its name.

use std::path::{Path, PathBuf};

use crate::config::Rgba;
use crate::shot::Picture;

/// Larger than any shows, also on a monitor with a high scale.
const SIDE: usize = 64;
/// What is larger than this is no such picture.
const MOST: usize = 1024;
const BYTES: u64 = 4 << 20;

/// The best of what a program sent: width, height, and alpha, red, green, blue for every px.
pub fn sent(all: Vec<(i32, i32, Vec<u8>)>) -> Option<Picture> {
    let read = |(w, h, from): (i32, i32, Vec<u8>)| {
        let (w, h) = (usize::try_from(w).ok()?, usize::try_from(h).ok()?);
        if w == 0 || h == 0 || w > MOST || h > MOST || from.len() < w * h * 4 {
            return None;
        }
        let of = |v: u8, a: u8| (u16::from(v) * u16::from(a) / 255) as u8;
        let px =
            from[..w * h * 4].as_chunks::<4>().0.iter().flat_map(|&[a, r, g, b]| [of(b, a), of(g, a), of(r, a), a]);
        Some(Picture { w, h, px: px.collect() })
    };
    // (The smallest that is large enough, or else the largest.)
    let all = all.into_iter().filter_map(read);
    all.min_by_key(|p| if p.h >= SIDE / 2 { p.h } else { 2 * MOST - p.h }).and_then(|p| seen(&p))
}

/// The one that is called this: a file, or a name for which there is one, maybe in a directory of the program's own.
pub fn named(name: &str, own: Option<&str>) -> Option<Picture> {
    if name.starts_with('/') {
        return load(Path::new(name));
    }
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let file = format!("{name}.png");
    let own = own.filter(|o| o.starts_with('/')).map(PathBuf::from);
    let home = std::env::var_os("HOME").map(|h| Path::new(&h).join(".icons"));
    let data = crate::apps::data_dirs();
    let dirs = own.into_iter().chain(home).chain(data.iter().map(|d| d.join("icons")));
    dirs.chain(data.iter().map(|d| d.join("pixmaps"))).find_map(|d| in_dir(&d, &file))
}

/// In it, or in the theme that every program puts its pictures in: hicolor/48x48/apps.
fn in_dir(dir: &Path, file: &str) -> Option<Picture> {
    if let Some(p) = load(&dir.join(file)) {
        return Some(p);
    }
    let names = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let side = |d: &PathBuf| d.file_name()?.to_str()?.split_once('x')?.0.parse::<usize>().ok();
    let mut sizes: Vec<_> = names(&dir.join("hicolor")).into_iter().filter_map(|d| Some((side(&d)?, d))).collect();
    sizes.sort_by_key(|(s, _)| if *s >= SIDE / 2 { *s } else { 2 * MOST - s.min(&MOST) });
    sizes.iter().flat_map(|(_, d)| names(d)).find_map(|d| load(&d.join(file)))
}

fn load(file: &Path) -> Option<Picture> {
    // (The name comes from a program: nothing is read that has no end, or takes all memory.)
    std::fs::metadata(file).ok().filter(|m| m.is_file() && m.len() <= BYTES)?;
    Picture::decode(&std::fs::read(file).ok()?, MOST).and_then(|p| seen(&p))
}

/// As small as is of use, if there is anything to see on it.
fn seen(p: &Picture) -> Option<Picture> {
    p.px.as_chunks::<4>().0.iter().any(|c| c[3] > 30).then(|| p.small(SIDE, SIDE))
}

/// Whether all of it is nearly the color that is behind it: black on black, made for a bar of another color.
pub fn hides(p: &Picture, behind: Rgba) -> bool {
    let near = |c: &[u8; 4]| {
        let a = u16::from(c[3]);
        let of = |v: u8| (u16::from(v) * 255 / a) as i16;
        [(c[2], 0), (c[1], 1), (c[0], 2)].into_iter().all(|(v, i)| (of(v) - i16::from(behind[i])).abs() < 60)
    };
    p.px.as_chunks::<4>().0.iter().filter(|c| c[3] > 100).all(near)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_of_them() {
        let one = |side: i32, argb: [u8; 4]| (side, side, argb.repeat((side * side) as usize));
        let p = sent(vec![one(16, [255; 4]), one(200, [255; 4]), one(48, [128, 255, 0, 10])]).unwrap();
        assert_eq!((p.w, &p.px[..4]), (48, &[5, 0, 128, 128][..]), "blue, green, red, premultiplied");
        assert_eq!(sent(vec![one(16, [255; 4]), one(22, [255; 4])]).unwrap().w, 22);
        assert_eq!(sent(vec![one(200, [255; 4])]).unwrap().w, SIDE);
        assert!(sent(vec![one(32, [0, 255, 255, 255])]).is_none(), "nothing to see");
        for wrong in [(-1, 5, vec![1; 99]), (5, 5, vec![1; 99]), (i32::MAX, i32::MAX, vec![1; 99]), (0, 0, vec![])] {
            assert!(sent(vec![wrong]).is_none());
        }
    }

    #[test]
    fn black_on_black() {
        let p = |argb: [u8; 4]| sent(vec![(1, 1, argb.into())]).unwrap();
        assert!(hides(&p([255, 20, 20, 20]), [0, 0, 0, 255]) && hides(&p([128, 250, 250, 250]), [255; 4]));
        assert!(!hides(&p([255, 20, 20, 90]), [0, 0, 0, 255]) && !hides(&p([255, 20, 20, 20]), [255; 4]));
    }

    #[test]
    fn a_file_by_its_name() {
        let dir = std::env::temp_dir().join(format!("oblong-icons-{}", std::process::id()));
        for (side, sub) in [(16, "hicolor/16x16/apps"), (48, "hicolor/48x48/status"), (128, "hicolor/128x128/apps")] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
            let png = Picture { w: side, h: side, px: vec![255; side * side * 4] }.png().unwrap();
            std::fs::write(dir.join(sub).join("mine.png"), png).unwrap();
        }
        let own = dir.to_str();
        assert_eq!(named("mine", own).map(|p| p.w), Some(48));
        let file = dir.join("hicolor/16x16/apps/mine.png");
        assert_eq!(named(file.to_str().unwrap(), None).map(|p| p.w), Some(16));
        assert!(named("/dev/zero", None).is_none() && named("../mine", own).is_none() && named("", own).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
