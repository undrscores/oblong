//! The pictures of programs in the tray: they send one, or say what it is called: a PNG, or an SVG, which is drawn here
//! once as large as it can show. One that cannot be read has its name.

use std::path::{Path, PathBuf};

use crate::config::Rgba;
use crate::shot::Picture;

/// Larger than any shows, also on a monitor with a high scale.
const SIDE: usize = 64;
/// What is larger than this is no such picture.
const MOST: usize = 1024;
const BYTES: u64 = 4 << 20;
/// Where programs put their own pictures, and the themes with the ones that they only know by name.
const THEMES: [&str; 4] = ["hicolor", "Adwaita", "breeze-dark", "breeze"];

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
    let own = own.filter(|o| o.starts_with('/')).map(PathBuf::from);
    let home = std::env::var_os("HOME").map(|h| Path::new(&h).join(".icons"));
    let data = crate::apps::data_dirs();
    let dirs = own.into_iter().chain(home).chain(data.iter().map(|d| d.join("icons")));
    let dirs: Vec<_> = dirs.chain(data.iter().map(|d| d.join("pixmaps"))).collect();
    let bare = dirs.iter().find_map(|d| either(d, name));
    bare.or_else(|| THEMES.iter().find_map(|t| dirs.iter().find_map(|d| in_theme(&d.join(t), name))))
}

fn either(dir: &Path, name: &str) -> Option<Picture> {
    ["png", "svg"].iter().find_map(|end| load(&dir.join(format!("{name}.{end}"))))
}

/// In a theme: hicolor/48x48/apps, hicolor/scalable/apps, Adwaita/symbolic/status, breeze/status/22.
fn in_theme(theme: &Path, name: &str) -> Option<Picture> {
    let names = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let side = |d: &PathBuf| d.file_name()?.to_str()?.split('x').next()?.parse::<usize>().ok();
    // (Large enough, then those for every size, then the smaller ones.)
    let rank = |d: &PathBuf| match side(d) {
        Some(s) if s >= SIDE / 2 => s,
        Some(s) => 2 * MOST - s.min(MOST),
        None => MOST - 1,
    };
    let mut sizes = names(theme);
    sizes.sort_by_cached_key(rank);
    let kinds = |d: &PathBuf| {
        let mut all = names(d);
        all.sort_by_cached_key(rank);
        all
    };
    sizes.iter().flat_map(kinds).find_map(|d| either(&d, name))
}

fn load(file: &Path) -> Option<Picture> {
    // (The name comes from a program: nothing is read that has no end, or takes all memory.)
    std::fs::metadata(file).ok().filter(|m| m.is_file() && m.len() <= BYTES)?;
    let data = std::fs::read(file).ok()?;
    let svg = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    let p = if svg { drawn(&data) } else { Picture::decode(&data, MOST) };
    p.and_then(|p| seen(&p))
}

/// An SVG. It gets nothing from elsewhere: no other files, no pictures in it, no text.
fn drawn(data: &[u8]) -> Option<Picture> {
    use resvg::{tiny_skia as skia, usvg};
    let nothing =
        usvg::ImageHrefResolver { resolve_data: Box::new(|_, _, _| None), resolve_string: Box::new(|_, _| None) };
    let options = usvg::Options { image_href_resolver: nothing, ..Default::default() };
    let side = SIDE as f32;
    let draw = || {
        let tree = usvg::Tree::from_data(data, &options).ok()?;
        let (w, h) = (tree.size().width(), tree.size().height());
        let by = side / w.max(h);
        let place = skia::Transform::from_row(by, 0.0, 0.0, by, (side - w * by) / 2.0, (side - h * by) / 2.0);
        let mut map = skia::Pixmap::new(SIDE as u32, SIDE as u32)?;
        resvg::render(&tree, place, &mut map.as_mut());
        let px = map.data().as_chunks::<4>().0.iter().flat_map(|&[r, g, b, a]| [b, g, r, a]);
        Some(Picture { w: SIDE, h: SIDE, px: px.collect() })
    };
    // (Any program can hand one in, and the tray is to outlive what the library did not expect.)
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(draw)).ok().flatten()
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

    #[test]
    fn one_made_of_lines() {
        let svg =
            |inside: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10">{inside}</svg>"#);
        let p = drawn(svg(r##"<path fill="#0080ff" d="M0 0h10v10h-10z"/>"##).as_bytes()).unwrap();
        let at = |x: usize, y: usize| &p.px[(y * SIDE + x) * 4..][..4];
        assert_eq!((at(10, 32), at(40, 32), at(10, 5)), (&[255, 128, 0, 255][..], &[0; 4][..], &[0; 4][..]));
        // The dark ones of a theme are drawn in the color of the text.
        let dark = drawn(svg(r##"<path fill="#2e3436" d="M0 0h20v10z"/>"##).as_bytes()).unwrap();
        assert!(hides(&dark, [0, 0, 0, 255]) && !hides(&p, [0, 0, 0, 255]));
        assert!(drawn(b"<svg").is_none() && drawn(b"").is_none() && drawn(&[255; 99]).is_none());
        let other = svg(r#"<image width="20" height="10" href="/etc/passwd"/>"#);
        assert!(drawn(other.as_bytes()).is_none_or(|p| seen(&p).is_none()));

        let dir = std::env::temp_dir().join(format!("oblong-svg-{}", std::process::id()));
        for sub in ["hicolor/scalable/apps", "Adwaita/symbolic/status", "breeze/status/22"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let write = |at: &str, color: &str| {
            let text = svg(&format!(r#"<path fill="{color}" d="M0 0h20v10H0z"/>"#));
            std::fs::write(dir.join(at), text).unwrap();
        };
        write("hicolor/scalable/apps/a.svg", "red");
        write("Adwaita/symbolic/status/a.svg", "blue");
        write("Adwaita/symbolic/status/b.svg", "blue");
        write("breeze/status/22/c.svg", "lime");
        let of = |name: &str| named(name, dir.to_str()).map(|p| p.px[(32 * SIDE + 32) * 4..][..3].to_vec());
        assert_eq!(
            ["a", "b", "c", "d"].map(of),
            [Some(vec![0, 0, 255]), Some(vec![255, 0, 0]), Some(vec![0, 255, 0]), None]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
