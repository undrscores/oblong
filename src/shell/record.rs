//! Films of the screen. Another program makes them (wf-recorder, or gpu-screen-recorder): oblong starts it, shows that it
//! runs, and ends it.

use super::stays::Film;
use super::*;
use crate::config;

#[derive(Default)]
pub struct Record {
    on: Option<On>,
    /// To tell the shell that it has ended: its number, whether it went well, and what it said last.
    pub done: Option<Sender<(u32, bool, String)>>,
}

struct On {
    film: Film,
    since: Instant,
}

/// When a process began, in the kernel's own count; None: it is not there.
fn began(pid: u32) -> Option<u64> {
    // (The name before it may have anything in it, but no last bracket. A zombie has ended too.)
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut words = stat.rsplit_once(')')?.1.split_whitespace();
    let state = words.next()?;
    words.nth(18).filter(|_| state != "Z")?.parse().ok()
}

impl Record {
    pub(super) fn film(&self) -> Option<Film> {
        self.on.as_ref().map(|on| on.film.clone())
    }

    /// Whether this process is there for the film. (Its command may have started others: they are one group.)
    pub(super) fn makes(&self, pid: i32) -> bool {
        let group = rustix::process::Pid::from_raw(pid).and_then(|p| rustix::process::getpgid(Some(p)).ok());
        group.zip(self.on.as_ref()).is_some_and(|(g, on)| g.as_raw_nonzero().get() == on.film.pid as i32)
    }

    /// One that the oblong before this one began.
    pub(super) fn go_on(&mut self, film: &Film) {
        if began(film.pid) != Some(film.began) {
            return;
        }
        let ran = (jiff::Timestamp::now().as_millisecond() - film.since).max(0) as u64;
        let now = Instant::now();
        let since = now.checked_sub(Duration::from_millis(ran)).unwrap_or(now);
        self.on = Some(On { film: film.clone(), since });
        self.watch(film, None);
    }

    /// Tells the shell when it has ended.
    fn watch(&self, film: &Film, child: Option<std::process::Child>) {
        let (done, pid, said) = (self.done.clone(), film.pid, film.said.clone());
        std::thread::spawn(move || {
            let right = match child {
                Some(mut c) => c.wait().is_ok_and(|s| s.success()),
                // (Not a child of this oblong: nobody tells it how that went.)
                None => {
                    let id = rustix::process::Pid::from_raw(pid as i32);
                    let end =
                        id.and_then(|i| rustix::process::pidfd_open(i, rustix::process::PidfdFlags::empty()).ok());
                    if let Some(end) = end {
                        let mut on = [rustix::event::PollFd::new(&end, rustix::event::PollFlags::IN)];
                        while rustix::event::poll(&mut on, None) == Err(rustix::io::Errno::INTR) {}
                    }
                    true
                }
            };
            let text = std::fs::read(&said).unwrap_or_default();
            let _ = std::fs::remove_file(&said);
            let text = String::from_utf8_lossy(&text);
            let last = text.lines().rfind(|l| !l.trim().is_empty()).unwrap_or_default().to_string();
            let _ = done.map(|d| d.send((pid, right, last)));
        });
    }

    /// For the bar: how long it runs already.
    pub(super) fn text(&self, now: Instant, wake: &mut Wake) -> String {
        let Some(on) = &self.on else { return String::new() };
        let ran = now.saturating_duration_since(on.since).as_secs();
        wake.at(on.since + Duration::from_secs(ran + 1));
        t!("rec {}", format!("{}:{:02}", ran / 60, ran % 60))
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
        let file = shots::free(&folder, t!("Recording"), "mp4");
        // (Where it is among all monitors, in px as programs count them.)
        let origin = self.output(output).and_then(|o| self.outputs.info(&o)).and_then(|i| i.logical_position);
        let (x, y) = origin.unwrap_or_default();
        // An even number of px: most kinds of film can do nothing else.
        let even = |v: f32| ((v / 2.0).floor() * 2.0).max(2.0);
        let part = part.map(|r| (x + r.x.round() as i32, y + r.y.round() as i32, even(r.w) as i32, even(r.h) as i32));
        let hears = self.sound.as_ref().and_then(|s| Some(s.output.used()?.name.clone())).filter(|_| c.sound);
        let mut run = command(c, output, part, &file, hears.as_deref())?;
        // (What it says is only of interest when it fails. In a file: a pipe would end with this oblong, and the film
        // with it. It is a group of its own, to end all of it.)
        let since = jiff::Timestamp::now().as_millisecond();
        let said = crate::ipc::path()?.with_file_name(format!("oblong-film-{since}"));
        let out = std::fs::File::create(&said).map_err(|e| format!("{}: {e}", said.display()))?;
        let child = std::os::unix::process::CommandExt::process_group(&mut run, 0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(out)
            .spawn();
        let child = child.map_err(|e| {
            let _ = std::fs::remove_file(&said);
            t!("cannot start the recording: {}", e)
        })?;
        let pid = child.id();
        let film = Film { pid, began: began(pid).unwrap_or(0), since, file, said };
        self.record.watch(&film, Some(child));
        self.record.on = Some(On { film, since: Instant::now() });
        Ok(())
    }

    /// It writes the end of the file, and then it is gone.
    pub(super) fn stop_recording(&mut self) {
        if let Some(pid) = self.record.on.as_ref().and_then(|on| rustix::process::Pid::from_raw(on.film.pid as i32)) {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::INT);
        }
    }

    pub fn recorded(&mut self, (pid, right, said): (u32, bool, String)) {
        let Some(on) = self.record.on.take_if(|on| on.film.pid == pid) else { return };
        let there = on.film.file.metadata().is_ok_and(|m| m.len() > 0);
        if there {
            let name = on.film.file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let text = if right {
                t!("{}. Click to open it", name)
            } else {
                t!("{}, which may have no end. Click to open it", name)
            };
            self.tell(text, Some(on.film.file));
        } else {
            let why = if said.is_empty() { t!("it made no file").into() } else { said };
            self.say(t!("nothing was recorded: {}", why));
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
