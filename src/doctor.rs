//! `oblong doctor`: what is there on this computer, and what does not work without it. It changes nothing.

use std::path::Path;

use zbus::blocking::Connection;

use crate::config::Config;

#[derive(Clone, Copy, PartialEq)]
enum Is {
    Good,
    /// Something is missing that only one thing needs.
    Less,
    Bad,
}

struct Report(bool);

impl Report {
    fn say(&mut self, is: Is, what: &str, text: &str) {
        let mark = match is {
            Is::Good => "ok",
            Is::Less => "--",
            Is::Bad => "NO",
        };
        self.0 |= is == Is::Bad;
        println!("  {mark}  {what:14} {text}");
    }
}

/// Whether everything that matters is there.
pub fn run(file: Option<&Path>) -> bool {
    let mut r = Report(false);
    println!("oblong {}\n", env!("CARGO_PKG_VERSION"));
    let config = check_config(&mut r, file);
    let monitors = check_uwc(&mut r);
    match crate::pam::service() {
        Ok("oblong") => r.say(Is::Good, "passwords", "PAM has rules for oblong"),
        Ok(other) => r.say(Is::Good, "passwords", &format!("PAM has no rules for oblong: those of `{other}` are used")),
        Err(e) => r.say(Is::Bad, "passwords", &format!("{e}. The screen cannot be locked")),
    }
    let session = check_bus(&mut r);
    if let Some(bus) = session {
        check_names(&mut r, &bus);
    }
    match crate::sound::Sound::connect() {
        Ok(_) => r.say(Is::Good, "sound", "there is a sound server"),
        Err(e) => {
            r.say(
                Is::Less,
                "sound",
                &format!("no sound server ({e}): no volume. It wants PipeWire with pipewire-pulse"),
            );
        }
    }
    for m in &monitors {
        let what = format!("light {}", m.name);
        match crate::light::now(&m.name) {
            Ok(v) => r.say(Is::Good, &what, &format!("{:.0}%", v * 100.0)),
            Err(e) if m.hdr.is_some() => r.say(Is::Good, &what, &format!("by uwc, in HDR mode (without that: {e})")),
            Err(e) => r.say(Is::Less, &what, &format!("no brightness: {e}")),
        }
    }
    match crate::apps::terminal(&config.launcher.terminal) {
        Some(words) => r.say(Is::Good, "terminal", &words.join(" ")),
        None => r.say(Is::Less, "terminal", "none: programs without a window cannot be started from the launcher"),
    }
    match crate::shell::recorder() {
        _ if config.record.program != "auto" => r.say(Is::Good, "recording", &config.record.program),
        Some(p) => r.say(Is::Good, "recording", p),
        None => r.say(Is::Less, "recording", "no wf-recorder or gpu-screen-recorder: no films of the screen"),
    }
    match crate::ocr::there() {
        _ if config.screenshot.text_program != "auto" => r.say(Is::Good, "text", &config.screenshot.text_program),
        true => r.say(Is::Good, "text", "tesseract"),
        false => r.say(Is::Less, "text", "no tesseract: no text out of a screenshot"),
    }
    match crate::drawer::there() {
        _ if config.screenshot.draw_program == "own" => r.say(Is::Good, "drawing", "oblong itself"),
        _ if config.screenshot.draw_program != "auto" => r.say(Is::Good, "drawing", &config.screenshot.draw_program),
        true => r.say(Is::Good, "drawing", "teken"),
        false => r.say(Is::Less, "drawing", "no teken: fewer tools to draw on a screenshot"),
    }
    println!("\n{}", if r.0 { "What says NO has to be repaired." } else { "Everything that oblong needs is there." });
    !r.0
}

fn check_config(r: &mut Report, file: Option<&Path>) -> Config {
    let under = match crate::config::under(file) {
        Ok(c) => {
            if let Some(f) = file.and_then(crate::config::system).filter(|f| f.exists()) {
                r.say(Is::Good, "config", &format!("{}, under yours", f.display()));
            }
            c
        }
        Err(e) => {
            r.say(Is::Bad, "config", &e);
            Config::default()
        }
    };
    let read = file.map(|f| (f, std::fs::read_to_string(f)));
    match read {
        Some((f, Ok(text))) => match under.with(&text) {
            Ok(c) => {
                r.say(Is::Good, "config", &f.display().to_string());
                return with_changes(r, c, f);
            }
            Err(e) => r.say(Is::Bad, "config", &format!("{}: {e}", f.display())),
        },
        Some((f, Err(e))) if e.kind() != std::io::ErrorKind::NotFound => {
            r.say(Is::Bad, "config", &format!("{}: {e}", f.display()));
        }
        Some((f, _)) => {
            r.say(Is::Good, "config", &format!("none, which is fine: it would be {}", f.display()));
            return with_changes(r, under, f);
        }
        None => r.say(Is::Less, "config", "HOME is not set, so it cannot be found"),
    }
    under
}

/// What oblong changed itself, where the config is not for it to change.
fn with_changes(r: &mut Report, c: Config, file: &Path) -> Config {
    let Some(f) = crate::files::changes(file).filter(|f| f.exists()) else { return c };
    match crate::config::over(&c, &f) {
        Ok(c) => {
            r.say(Is::Good, "config", &format!("{}, over yours", f.display()));
            c
        }
        Err(e) => {
            r.say(Is::Bad, "config", &format!("{}: {e}", f.display()));
            c
        }
    }
}

fn check_uwc(r: &mut Report) -> Vec<crate::uwc::Monitor> {
    match crate::uwc::now() {
        Ok(s) => {
            let version = s.version.as_deref().unwrap_or("?");
            match s.missing() {
                None => r.say(Is::Good, "uwc", &format!("{version}, protocol {}", s.protocol)),
                Some(what) => r.say(Is::Less, "uwc", &format!("{version} is older than this oblong: {what}")),
            }
            s.monitors
        }
        Err(e) => {
            r.say(Is::Bad, "uwc", &format!("{e}. oblong is for uwc only, and has to be started in it"));
            Vec::new()
        }
    }
}

/// The services of the computer. Returns the bus of the session.
fn check_bus(r: &mut Report) -> Option<Connection> {
    let system = Connection::system();
    let services = [
        ("log in", "org.freedesktop.login1", "logind", "no restart or shut down, and no lock before sleep"),
        ("polkit", "org.freedesktop.PolicyKit1", "polkit", "programs cannot ask for more rights"),
        ("network", "org.freedesktop.NetworkManager", "NetworkManager", "no list of networks"),
        ("Bluetooth", "org.bluez", "BlueZ", "no list of devices"),
        ("profiles", "net.hadess.PowerProfiles", "power-profiles-daemon", "no choice of power profile"),
    ];
    match system {
        Ok(bus) => {
            for (what, name, called, without) in services {
                if there(&bus, name) {
                    r.say(Is::Good, what, called);
                } else {
                    r.say(Is::Less, what, &format!("no {called}: {without}"));
                }
            }
        }
        Err(e) => r.say(Is::Less, "system bus", &format!("{e}: no network, Bluetooth, restart or shut down")),
    }
    Connection::session()
        .map_err(|e| r.say(Is::Less, "session bus", &format!("{e}: no notifications and no tray")))
        .ok()
}

/// It runs, or can be started by asking for it.
fn there(bus: &Connection, name: &str) -> bool {
    let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(bus) else { return false };
    let can = |all: zbus::fdo::Result<Vec<zbus::names::OwnedBusName>>| all.is_ok_and(|a| a.iter().any(|n| *n == name));
    can(dbus.list_names()) || can(dbus.list_activatable_names())
}

/// Two things on the session's bus that one program can be at a time.
fn check_names(r: &mut Report, bus: &Connection) {
    let who = |name: &str, path: &str, ask: &str| {
        let reply = bus.call_method(Some(name), path, Some(name), ask, &()).ok()?;
        reply.body().deserialize::<(String, String, String, String)>().ok().map(|s| s.0)
    };
    let notes = who("org.freedesktop.Notifications", "/org/freedesktop/Notifications", "GetServerInformation");
    match notes.as_deref() {
        Some("oblong") => r.say(Is::Good, "notifications", "oblong shows them"),
        Some(other) => r.say(Is::Less, "notifications", &format!("{other} shows them, so oblong does not")),
        None => r.say(Is::Less, "notifications", "nobody shows them: oblong does not run"),
    }
    // (Through these a program in a sandbox, a browser or OBS sees the screen.)
    let (portal, wlr) = ("org.freedesktop.portal.Desktop", "org.freedesktop.impl.portal.desktop.wlr");
    match (there(bus, portal), there(bus, wlr)) {
        (true, true) => r.say(Is::Good, "sharing", "xdg-desktop-portal with xdg-desktop-portal-wlr"),
        (true, false) => {
            r.say(Is::Less, "sharing", "no xdg-desktop-portal-wlr: browsers and OBS cannot share the screen");
        }
        _ => r.say(Is::Less, "sharing", "no xdg-desktop-portal: browsers and OBS cannot share the screen"),
    }
}
