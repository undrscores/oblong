//! What draws on a screenshot: teken, which gets the picture and gives it back, or a command from the config that does so.

use std::process::Command;

use crate::config::{Color, Config, Rgba};
use crate::shot::Picture;

pub fn there() -> bool {
    crate::apps::in_path("teken")
}

/// The words of its command. None: oblong draws on it itself.
pub fn command(c: &Config, uwc: Rgba) -> Option<Vec<String>> {
    match c.screenshot.draw_program.as_str() {
        "own" => None,
        "auto" => there().then(|| teken(c, uwc)),
        command => Some(["sh", "-c", command].map(String::from).into()),
    }
}

/// With the colors and sizes of oblong, so that they are written down once.
fn teken(c: &Config, uwc: Rgba) -> Vec<String> {
    let s = &c.screenshot;
    let colors = [
        ("background", Color::Background),
        ("text", Color::Text),
        ("dim", Color::Dim),
        ("accent", Color::Accent),
        ("line", Color::Line),
        ("mark", s.mark_color),
    ];
    let colors = colors.map(|(name, color)| {
        let [r, g, b, _] = c.colors.get(color, uwc);
        format!("{name} = #{r:02x}{g:02x}{b:02x}")
    });
    // (What it takes at most.)
    let width = format!("width = {}", s.mark_width.min(40.0));
    let size = format!("text-size = {}", s.mark_font_size.max(8.0));
    let settings = colors.into_iter().chain([width, size]).flat_map(|line| ["-c".into(), line]);
    ["teken".into()].into_iter().chain(settings).chain(["-o", "-", "-"].map(String::from)).collect()
}

/// Waits until it is done. The picture as a PNG, or None when it was closed without one.
pub fn draw(p: &Picture, words: &[String]) -> Result<Option<Vec<u8>>, String> {
    let out = crate::ocr::pipe(Command::new(&words[0]).args(&words[1..]), p.png()?)?;
    if out.status.success() && out.stdout.starts_with(b"\x89PNG") {
        return Ok(Some(out.stdout));
    }
    // (Who closes it is not told that there is no picture; a program that could not start says why.)
    let said = String::from_utf8_lossy(&out.stderr);
    match said.lines().last() {
        Some(why) => Err(why.into()),
        None if out.status.success() && !out.stdout.is_empty() => Err(format!("{}: no PNG", words.join(" "))),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_our_colors() {
        let mut c = Config::default();
        c.screenshot.mark_color = Color::Accent;
        c.screenshot.mark_width = 90.0;
        c.screenshot.mark_font_size = 4.5;
        let words = teken(&c, [1, 2, 0xff, 9]).join(" ");
        assert!(words.starts_with("teken -c background = #"), "{words}");
        assert!(words.ends_with("-c mark = #0102ff -c width = 40 -c text-size = 8 -o - -"), "{words}");
    }

    #[test]
    fn which_one() {
        let mut c = Config::default();
        c.screenshot.draw_program = "own".into();
        assert_eq!(command(&c, [0; 4]), None);
        c.screenshot.draw_program = "satty -f -".into();
        assert_eq!(command(&c, [0; 4]), Some(vec!["sh".into(), "-c".into(), "satty -f -".into()]));
    }

    #[test]
    fn what_comes_back() {
        let p = Picture { w: 1, h: 1, px: vec![0, 0, 0, 255] };
        let run = |command: &str| draw(&p, &["sh".into(), "-c".into(), command.into()]);
        assert_eq!(run("cat"), p.png().map(Some));
        assert_eq!(run("exit 1"), Ok(None), "it was closed");
        assert_eq!(run("cat; exit 1"), Ok(None));
        assert_eq!(run("true"), Ok(None));
        assert_eq!(run("echo no >&2; exit 1"), Err("no".into()));
        assert!(run("echo hello").is_err());
    }
}
