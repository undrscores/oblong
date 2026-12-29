//! oblong: a desktop shell for uwc, made of rectangles. A Wayland client without a toolkit that draws with the CPU, and
//! only when something that shows has changed.

mod apps;
mod bar;
mod bus;
mod config;
mod controls;
mod draw;
mod ipc;
mod kdl;
mod launcher;
mod light;
mod map;
mod night;
mod notes;
mod panel;
mod shell;
mod sound;
mod uwc;
mod watch;
mod wayland;

use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "oblong: a desktop shell for uwc

  oblong                    start it
  oblong -c FILE            with this config instead of ~/.config/oblong/config.kdl
  oblong -t [-c FILE]       only say whether the config is right
  oblong --version

  To the oblong that runs:
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match start(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("oblong: {e}");
            ExitCode::FAILURE
        }
    }
}

fn start(args: &[String]) -> Result<(), String> {
    let (mut file, mut test) = (config::path(), false);
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                for (command, what) in ipc::COMMANDS {
                    println!("  oblong {command:26} {what}");
                }
                return Ok(());
            }
            "-V" | "--version" => {
                println!(
                    "oblong {}{}",
                    env!("CARGO_PKG_VERSION"),
                    option_env!("OBLONG_COMMIT").map_or(String::new(), |c| format!(" ({c})"))
                );
                return Ok(());
            }
            "-c" => file = Some(PathBuf::from(rest.next().ok_or("-c needs a file")?)),
            "-t" => test = true,
            a if a.starts_with('-') => return Err(format!("there is no option {a} (oblong --help lists them)")),
            _ => {
                print!("{}", ipc::ask(&args.join(" "))?);
                return Ok(());
            }
        }
    }
    if test {
        let file = file.ok_or("no config")?;
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        return config::Config::default().with(&text).map(|_| ()).map_err(|e| format!("{}: {e}", file.display()));
    }
    wayland::run(file).map_err(|e| e.to_string())
}
