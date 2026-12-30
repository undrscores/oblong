//! Films of the screen. Another program makes them (wf-recorder, or gpu-screen-recorder): oblong starts it, shows that it
//! runs, and ends it.

use super::*;
use crate::config;

#[derive(Default)]
pub struct Record {
    on: Option<On>,
    /// To tell the shell that it has ended: its number, whether it went well, and what it said last.
    pub done: Option<Sender<(u32, bool, String)>>,
}

struct On {
    pid: u32,
    since: Instant,
    file: PathBuf,
}

impl Record {
    /// For the bar: how long it runs already.
    pub(super) fn text(&self, now: Instant, wake: &mut Wake) -> String {
        let Some(on) = &self.on else { return String::new() };
        let ran = now.saturating_duration_since(on.since).as_secs();
        wake.at(on.since + Duration::from_secs(ran + 1));
        format!("rec {}:{:02}", ran / 60, ran % 60)
    }
}

impl Shell {
    pub(super) fn recording(&self) -> bool {
        self.record.on.is_some()
    }

    /// `part`: of the monitor. None: all of it.
    pub(super) fn record(&mut self, output: &str, part: Option<Rect>) -> Result<(), String> {
        let c = &self.config.record;
        let folder = shots::folder(&c.folder);
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let file = shots::free(&folder, "Recording", "mp4");
        // (Where it is among all monitors, in px as programs count them.)
        let origin = self.output(output).and_then(|o| self.outputs.info(&o)).and_then(|i| i.logical_position);
        let (x, y) = origin.unwrap_or_default();
        // An even number of px: most kinds of film can do nothing else.
        let even = |v: f32| ((v / 2.0).floor() * 2.0).max(2.0);
        let part = part.map(|r| (x + r.x.round() as i32, y + r.y.round() as i32, even(r.w) as i32, even(r.h) as i32));
        let hears = self.sound.as_ref().and_then(|s| Some(s.output.used()?.name.clone())).filter(|_| c.sound);
        let mut run = command(c, output, part, &file, hears.as_deref())?;
        // (What it says is only of interest when it fails. It is a group of its own, to end all of it.)
        let said = Stdio::piped();
        let child = std::os::unix::process::CommandExt::process_group(&mut run, 0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(said)
            .spawn();
        let mut child = child.map_err(|e| format!("cannot start the recording: {e}"))?;
        let pid = child.id();
        self.record.on = Some(On { pid, since: Instant::now(), file });
        let done = self.record.done.clone();
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let mut last = String::new();
            for l in child.stderr.take().map(BufReader::new).into_iter().flat_map(|r| r.lines().map_while(Result::ok)) {
                if !l.trim().is_empty() {
                    last = l;
                }
            }
            let right = child.wait().is_ok_and(|s| s.success());
            let _ = done.map(|d| d.send((pid, right, last)));
        });
        Ok(())
    }

    /// It writes the end of the file, and then it is gone.
    pub(super) fn stop_recording(&mut self) {
        if let Some(pid) = self.record.on.as_ref().and_then(|on| rustix::process::Pid::from_raw(on.pid as i32)) {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::INT);
        }
    }

    pub fn recorded(&mut self, (pid, right, said): (u32, bool, String)) {
        let Some(on) = self.record.on.take_if(|on| on.pid == pid) else { return };
        let there = on.file.metadata().is_ok_and(|m| m.len() > 0);
        if there {
            let name = on.file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let but = if right { "" } else { ", which may have no end" };
            self.tell(format!("{name}{but}. Click to open it"), Some(on.file));
        } else {
            let why = if said.is_empty() { "it made no file".into() } else { said };
            self.say(format!("nothing was recorded: {why}"));
        }
    }
}

/// The program that is there to film with.
pub fn recorder() -> Option<&'static str> {
    ["gpu-screen-recorder", "wf-recorder"].into_iter().find(|p| apps::in_path(p))
}

type Part = (i32, i32, i32, i32);

fn command(
    c: &config::Record,
    output: &str,
    part: Option<Part>,
    file: &std::path::Path,
    hears: Option<&str>,
) -> Result<Command, String> {
    let program = match c.program.as_str() {
        "auto" => recorder().ok_or("a recording needs wf-recorder or gpu-screen-recorder")?,
        p => p,
    };
    let area = |(x, y, w, h): Part| (format!("{x},{y}"), format!("{w}x{h}"));
    let mut run = Command::new(program);
    match program {
        "wf-recorder" => {
            match part.map(area) {
                Some((at, size)) => run.args(["-g", &format!("{at} {size}")]),
                None => run.args(["-o", output]),
            };
            run.args(hears.map(|h| format!("--audio={h}.monitor"))).arg("-f").arg(file);
        }
        "gpu-screen-recorder" => {
            match part {
                Some((x, y, w, h)) => run.args(["-w", "region", "-region", &format!("{w}x{h}+{x}+{y}")]),
                None => run.args(["-w", output]),
            };
            if hears.is_some() {
                run.args(["-a", "default_output"]);
            }
            run.args(["-f", "60", "-o"]).arg(file);
        }
        _ => {
            // Your own, which has the rest in variables.
            run = Command::new("sh");
            run.args(["-c", program]).env("FILE", file).env("MONITOR", output);
            run.env("AREA", part.map(area).map_or(String::new(), |(at, size)| format!("{at} {size}")));
            run.env("SOUND", hears.map_or(String::new(), |h| format!("{h}.monitor")));
        }
    }
    Ok(run)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_run() {
        let run = |program: &str, part, hears| {
            let c = config::Record { program: program.into(), ..Config::default().record };
            let run = command(&c, "DP-1", part, "/tmp/a b.mp4".as_ref(), hears).unwrap();
            let words = std::iter::once(run.get_program()).chain(run.get_args());
            words.map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        assert_eq!(run("wf-recorder", None, None), ["wf-recorder", "-o", "DP-1", "-f", "/tmp/a b.mp4"]);
        assert_eq!(
            run("wf-recorder", Some((10, 20, 300, 200)), Some("speakers")),
            ["wf-recorder", "-g", "10,20 300x200", "--audio=speakers.monitor", "-f", "/tmp/a b.mp4"]
        );
        assert_eq!(
            run("gpu-screen-recorder", Some((1, 2, 4, 6)), None)[..5],
            ["gpu-screen-recorder", "-w", "region", "-region", "4x6+1+2"]
        );
        assert_eq!(run("mine \"$FILE\"", None, None), ["sh", "-c", "mine \"$FILE\""]);
    }
}
