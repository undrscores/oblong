//! oblong: a desktop shell for uwc, made of rectangles. A Wayland client without a toolkit that draws with the CPU, and
//! only when something that shows has changed.

#[macro_use]
mod words;

mod apps;
mod bar;
mod battery;
mod bluetooth;
mod bus;
mod calc;
mod calendar;
mod clipboard;
mod config;
mod controls;
mod doctor;
mod draw;
mod drawer;
mod edit;
mod entry;
mod files;
mod greet;
mod icon;
mod ipc;
mod jots;
mod kdl;
mod keys;
mod launcher;
mod light;
mod list;
mod lock;
mod looks;
mod map;
mod marks;
mod media;
mod network;
mod night;
mod notes;
mod objects;
mod ocr;
mod pam;
mod panel;
mod polkit;
mod power;
mod presets;
mod profiles;
mod reminders;
mod rules;
mod session;
mod settings;
mod shell;
mod shot;
mod sound;
mod stats;
mod symbols;
mod tasks;
mod tray;
mod uwc;
mod watch;
mod wayland;
mod white;

use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "oblong: a desktop shell for uwc

  oblong                    start it
  oblong -c FILE            with this config instead of ~/.config/oblong/config.kdl
  oblong -t [-c FILE]       only say whether the config is right
  oblong settings [WORDS]   a window with all settings of oblong and uwc; at a page, or what is found with these words
  oblong doctor             look what is missing on this computer, and what does not work without it
  oblong --version

  To the oblong that runs:
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match start(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("oblong: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Prints the line that is chosen of those that it reads.
fn choose(command: &str) -> Result<ExitCode, String> {
    let input = std::io::stdin();
    if input.is_terminal() {
        return Err("it reads what there is to choose from: ls | oblong choose File".into());
    }
    let mut all = Vec::new();
    input.lock().read_to_end(&mut all).map_err(|e| e.to_string())?;
    let all = String::from_utf8_lossy(&all);
    let lines: Vec<&str> = all.lines().filter(|l| !l.trim().is_empty()).collect();
    let chosen = ipc::choose(command, &lines)?;
    Ok(match chosen.and_then(|i| lines.get(i)) {
        Some(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        None => ExitCode::FAILURE,
    })
}

fn start(args: &[String]) -> Result<ExitCode, String> {
    let done = Ok(ExitCode::SUCCESS);
    let (mut file, mut test) = (config::path(), false);
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                for (command, what) in ipc::COMMANDS {
                    println!("  oblong {command:26} {what}");
                }
                return done;
            }
            "-V" | "--version" => {
                println!(
                    "oblong {}{}",
                    env!("CARGO_PKG_VERSION"),
                    option_env!("OBLONG_COMMIT").map_or(String::new(), |c| format!(" ({c})"))
                );
                return done;
            }
            "-c" => file = Some(PathBuf::from(rest.next().ok_or("-c needs a file")?)),
            "-t" => test = true,
            a if a.starts_with('-') => return Err(format!("there is no option {a} (oblong --help lists them)")),
            // (By itself: it works without an oblong that runs, too.)
            "lock" => {
                match rest.next().map(String::as_str) {
                    None => lock::start(file.as_deref())?,
                    Some("--hold") => lock::hold(file.as_deref(), rest.next().is_some_and(|a| a == "--again"))?,
                    Some("--screen") => return Ok(lock::screen(file.as_deref(), false)),
                    Some(a) => return Err(format!("`lock` takes no `{a}`")),
                }
                return done;
            }
            "doctor" | "--check" => {
                return Ok(if doctor::run(file.as_deref()) { ExitCode::SUCCESS } else { ExitCode::FAILURE });
            }
            // (A window, and a program of its own.)
            "settings" => {
                let open = rest.map(String::as_str).collect::<Vec<_>>().join(" ");
                settings::run(file, &open).map_err(|e| e.to_string())?;
                return done;
            }
            "greet" => {
                let file = file.filter(|_| args.iter().any(|a| a == "-c")).unwrap_or(greet::CONFIG.into());
                greet::start(Some(&file).filter(|f| f.exists()).map(PathBuf::as_path))?;
                return Ok(match rest.next().map(String::as_str) {
                    None => lock::greet(&file),
                    Some("--screen") => lock::screen(Some(&file), true),
                    Some(a) => return Err(format!("`greet` takes no `{a}`")),
                });
            }
            "choose" | "share" => {
                return choose(&args.join(" "));
            }
            _ => {
                print!("{}", ipc::ask(&args.join(" "))?);
                return done;
            }
        }
    }
    if test {
        let file = file.ok_or("no config")?;
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        return config::under(Some(&file))?
            .with(&text)
            .map(|_| ExitCode::SUCCESS)
            .map_err(|e| format!("{}: {e}", file.display()));
    }
    wayland::run(file).map_err(|e| e.to_string())?;
    done
}
