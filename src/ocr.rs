//! The text in a picture of the screen, read by tesseract or by a command from the config.

use std::io::Write;
use std::process::{Command, Output, Stdio};

use crate::shot::Picture;

/// What tesseract calls the languages of oblong.
const NAMES: [&str; 5] = ["eng", "nld", "deu", "fra", "spa"];

/// Whether there is something that reads.
pub fn there() -> bool {
    crate::apps::in_path("tesseract")
}

/// `program`: "auto", or a command that gets a PNG and prints the text. `languages`: "auto", or as tesseract has them,
/// "eng+nld". `own`: the number of the language that oblong is in.
pub fn read(p: &Picture, program: &str, languages: &str, own: usize) -> Result<String, String> {
    if program != "auto" {
        return run(Command::new("sh").args(["-c", program]), p.png()?).map(|t| clean(&t));
    }
    if !there() {
        return Err(t!("tesseract is not installed: that is what reads text").into());
    }
    let languages = match languages {
        "auto" => known(&run(Command::new("tesseract").arg("--list-langs"), Vec::new())?, own),
        l => Some(l.to_string()),
    };
    let languages = languages.ok_or(t!("tesseract has no languages: install one, like English"))?;
    // (`--psm 6`: a block of text, whose lines stay in their order.)
    // (Its threads wait for each other by spinning: with one it is as fast here, and nothing else stutters.)
    let mut c = Command::new("tesseract");
    c.env("OMP_THREAD_LIMIT", "1");
    run(c.args(["stdin", "stdout", "--psm", "6", "-l", &languages]), grey(p)).map(|t| clean(&t))
}

/// Of those that it lists: the one that oblong is in, and English; or else the first.
fn known(list: &str, own: usize) -> Option<String> {
    let has = |l: &&str| list.lines().any(|h| h.trim() == *l);
    let own = NAMES.get(own).filter(|_| own > 0).copied();
    let all: Vec<_> = own.into_iter().chain([NAMES[0]]).filter(has).collect();
    if !all.is_empty() {
        return Some(all.join("+"));
    }
    // (Its first line says where they are; `osd` is no language.)
    list.lines().skip(1).map(str::trim).find(|l| !l.is_empty() && *l != "osd").map(String::from)
}

/// Dark on light and larger, as it reads best: a letter on a screen has far fewer pixels than one from a scanner.
fn grey(p: &Picture) -> Vec<u8> {
    let light = |x: usize, y: usize| {
        let i = (y * p.w + x) * 4;
        (u32::from(p.px[i]) * 29 + u32::from(p.px[i + 1]) * 150 + u32::from(p.px[i + 2]) * 77) >> 8
    };
    let sum: u64 = (0..p.h).flat_map(|y| (0..p.w).map(move |x| (x, y))).map(|(x, y)| u64::from(light(x, y))).sum();
    let dark = sum < (p.w * p.h) as u64 * 128;
    let by = match p.w * p.h {
        0..2_000_000 => 3,
        2_000_000..6_000_000 => 2,
        _ => 1,
    };
    let (w, h) = (p.w * by, p.h * by);
    let mut out = format!("P5 {w} {h} 255\n").into_bytes();
    out.reserve(w * h);
    // Between the middles of four pixels.
    let at = |i: usize, all: usize| {
        let v = ((2 * i + 1) as f32 / (2 * by) as f32 - 0.5).clamp(0.0, (all - 1) as f32);
        (v as usize, (v as usize + 1).min(all - 1), v.fract())
    };
    for y in 0..h {
        let (y0, y1, fy) = at(y, p.h);
        for x in 0..w {
            let (x0, x1, fx) = at(x, p.w);
            let across = |y| light(x0, y) as f32 * (1.0 - fx) + light(x1, y) as f32 * fx;
            let v = (across(y0) * (1.0 - fy) + across(y1) * fy).round() as u8;
            out.push(if dark { 255 - v } else { v });
        }
    }
    out
}

fn run(c: &mut Command, input: Vec<u8>) -> Result<String, String> {
    let out = pipe(c, input)?;
    if !out.status.success() {
        let (name, said) = (c.get_program().to_string_lossy(), String::from_utf8_lossy(&out.stderr));
        return Err(format!("{name}: {}", said.lines().last().unwrap_or("failed")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Runs it with this as its input, and waits until it ends.
pub fn pipe(c: &mut Command, input: Vec<u8>) -> Result<Output, String> {
    let name = c.get_program().to_string_lossy().into_owned();
    let wrong = |e: std::io::Error| format!("{name}: {e}");
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(wrong)?;
    let stdin = child.stdin.take();
    // (By another thread: it may print before it has read everything. If it does not read at all, that is its business.)
    let writes = std::thread::spawn(move || stdin.map(|mut s| s.write_all(&input)));
    let out = child.wait_with_output().map_err(wrong)?;
    let _ = writes.join();
    Ok(out)
}

/// Without spaces at the ends of lines, and with one empty line where there are more.
fn clean(text: &str) -> String {
    let mut out = String::new();
    for l in text.replace('\u{c}', "").lines().map(str::trim_end) {
        if !l.is_empty() || !(out.is_empty() || out.ends_with("\n\n")) {
            out += l;
            out.push('\n');
        }
    }
    out.trim_end().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages() {
        let list = "List of available languages in \"/x\" (4):\neng\nnld\nosd\nfra\n";
        assert_eq!(known(list, 0).as_deref(), Some("eng"));
        assert_eq!(known(list, 1).as_deref(), Some("nld+eng"));
        assert_eq!(known(list, 2).as_deref(), Some("eng"), "German is not there");
        assert_eq!(known("List (2):\nosd\njpn\n", 1).as_deref(), Some("jpn"));
        assert_eq!(known("List (1):\nosd\n", 1), None);
    }

    #[test]
    fn a_dark_picture_is_turned_around() {
        let p = Picture { w: 2, h: 1, px: vec![0, 0, 0, 255, 0, 0, 90, 255] };
        let g = grey(&p);
        assert!(g.starts_with(b"P5 6 3 255\n"));
        let px = &g[b"P5 6 3 255\n".len()..];
        assert_eq!((px.len(), px[0], px[5]), (18, 255, 255 - 27));
        assert!(px[2] > px[3] && px[3] > px[5], "it goes over smoothly");
    }

    #[test]
    fn tidy() {
        assert_eq!(clean("\n\na  \n\n\n\nb\nc\n\u{c}"), "a\n\nb\nc");
    }

    #[test]
    fn a_command_of_your_own() {
        let p = Picture { w: 1, h: 1, px: vec![0, 0, 0, 255] };
        assert_eq!(read(&p, "head -c 4 | tail -c 3", "auto", 0).as_deref(), Ok("PNG"));
        assert!(read(&p, "echo no >&2; exit 1", "auto", 0).is_err_and(|e| e.ends_with("no")));
    }
}
