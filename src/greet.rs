//! The login screen. greetd starts `oblong greet`, which starts a uwc of its own and, in there, the lock screen (lock.rs)
//! with this behind it: greetd says whether the password is right instead of PAM, and starts the session.
//! (greetd-ipc(7): a length, and that many bytes of JSON.)

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Receiver;

use serde::Deserialize;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use smithay_client_toolkit::seat::keyboard::Keysym;

use crate::apps::{self, App};
use crate::config::Greeter;
use crate::pam::{Said, Secret};

/// What somebody else may write there: how the login screen looks, and how uwc does its monitors.
pub const CONFIG: &str = "/etc/oblong/greeter.kdl";
const UWC_CONFIG: &str = "/etc/oblong/greeter-uwc.kdl";
/// Without `XDG_STATE_HOME`: who logged in last, and to what.
const STATE: &str = "/var/lib/oblong-greeter";

/// For uwc: nothing but the login screen. (VT switching is all that its keys do.)
fn uwc_config() -> String {
    let vt: String = (1..=12).map(|n| format!("    Ctrl+Alt+XF86Switch_VT_{n} {{ switch-vt {n}; }}\n")).collect();
    format!(
        "options {{\n    root-color \"#000000\"\n    corner-radius 0\n    layer-ms 0\n    xwayland false\n    \
         session-restore false\n}}\nbinds {{\n{vt}}}\ninclude \"{UWC_CONFIG}\" optional=true\n"
    )
}

/// `'` around it, for sh.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// In a uwc: false. Otherwise it becomes that uwc, which starts this again.
pub fn start(file: Option<&Path>) -> Result<(), String> {
    if std::env::var_os("GREETD_SOCK").is_none() {
        return Err("greetd starts this: `command = \"oblong greet\"` in its config".into());
    }
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return Ok(());
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).ok_or("XDG_RUNTIME_DIR is not set")?;
    let config = dir.join("oblong-greeter.kdl");
    std::fs::write(&config, uwc_config()).map_err(|e| format!("{}: {e}", config.display()))?;
    let mut again = quoted(&std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy());
    if let Some(f) = file {
        again += &format!(" -c {}", quoted(&f.to_string_lossy()));
    }
    let mut c = Command::new("uwc");
    c.args(["--backend", "udev", "-s", &format!("{again} greet"), "-c"]).arg(config);
    if std::env::var_os("XDG_STATE_HOME").is_none() {
        c.env("XDG_STATE_HOME", STATE);
    }
    Err(format!("cannot start uwc: {}", c.exec()))
}

pub struct Greet {
    users: Vec<String>,
    sessions: Vec<App>,
    user: usize,
    session: usize,
    /// Where the last ones are kept.
    last: PathBuf,
}

impl Greet {
    pub fn new(c: &Greeter) -> Self {
        let last = std::env::var_os("XDG_STATE_HOME").map_or(STATE.into(), PathBuf::from).join("last");
        let kept = std::fs::read_to_string(&last).unwrap_or_default();
        let mut kept = kept.lines();
        let (users, sessions) =
            (if c.users.is_empty() { users() } else { c.users.clone() }, apps::in_dirs("wayland-sessions"));
        let known = kept.next().and_then(|l| users.iter().position(|u| u == l));
        let session = kept.next().and_then(|l| sessions.iter().position(|s| s.id == l));
        let name = |s: &App| s.id.trim_end_matches(".desktop").to_lowercase();
        let session = session.or_else(|| sessions.iter().position(|s| name(s) == c.session.to_lowercase()));
        Self { user: known.unwrap_or(0), session: session.unwrap_or(0), users, sessions, last }
    }

    /// How the login screen looks: as `shared` and its own `file` say, with the font of who logged in last (or else of
    /// the first) in between, so that it goes over what is for everybody and not over what is for the login screen.
    pub fn looks(&self, file: &Path, shared: crate::config::Config, dir: &Path) -> Option<crate::config::Config> {
        let user = self.users.get(self.user)?;
        let (family, size) = crate::looks::of(dir, user, id_of(user)?)?;
        let mut under = shared;
        (under.font, under.font_size) = (family, size);
        crate::config::over(&under, file).ok()
    }

    pub fn who(&self) -> &str {
        self.users.get(self.user).map_or(t!("nobody can log in here"), |u| u)
    }

    pub fn session(&self) -> &str {
        self.sessions.get(self.session).map_or(t!("no sessions in $XDG_DATA_DIRS/wayland-sessions"), |s| &s.name)
    }

    /// What the keys do, in two lines.
    pub fn help(&self) -> [String; 2] {
        let user = if self.users.len() > 1 { t!("Up, Down: another user    ") } else { "" };
        let session = if self.sessions.len() > 1 { t!("Tab: another session") } else { "" };
        let end = t!("F11: restart    F12: shut down").to_string();
        if user.len() + session.len() == 0 {
            [end, String::new()]
        } else {
            [format!("{user}{session}"), end]
        }
    }

    /// Whether it was one of its own.
    pub fn key(&mut self, key: Keysym, failed: &Sender<String>) -> bool {
        let step = |at: &mut usize, n: usize, by: usize| *at = (*at + by) % n.max(1);
        let (users, sessions) = (self.users.len(), self.sessions.len());
        match key {
            Keysym::Down => step(&mut self.user, users, 1),
            Keysym::Up => step(&mut self.user, users, users.max(1) - 1),
            Keysym::Tab => step(&mut self.session, sessions, 1),
            Keysym::ISO_Left_Tab => step(&mut self.session, sessions, sessions.max(1) - 1),
            Keysym::F11 => crate::session::end("Reboot", Some(failed.clone())),
            Keysym::F12 => crate::session::end("PowerOff", Some(failed.clone())),
            _ => return false,
        }
        true
    }

    /// Asks greetd about it, and has it start the session when this ends.
    pub fn check(&self, typed: Secret, say: Sender<Said>, answers: Receiver<Secret>) {
        let (Some(user), Some(s)) = (self.users.get(self.user), self.sessions.get(self.session)) else {
            return drop(say.send(Said::Wrong(t!("there is nothing to log in to").into())));
        };
        let command = s.command().iter().map(|w| quoted(w)).collect::<Vec<_>>().join(" ");
        let id = s.id.trim_end_matches(".desktop");
        let mut variables = vec!["XDG_SESSION_TYPE=wayland".into(), format!("XDG_SESSION_DESKTOP={id}")];
        if !s.desktops.is_empty() {
            variables.push(format!("XDG_CURRENT_DESKTOP={}", s.desktops.trim_end_matches(';').replace(';', ":")));
        }
        let start = serde_json::json!({ "type": "start_session", "cmd": [command], "env": variables });
        let (user, last, keep) = (user.clone(), self.last.clone(), format!("{user}\n{}\n", s.id));
        std::thread::spawn(move || {
            let end = match ask(&user, &start, typed, &say, &answers) {
                Ok(()) => {
                    if let Err(e) = std::fs::write(&last, keep) {
                        eprintln!("oblong: {}: {e}", last.display());
                    }
                    Said::Right
                }
                Err(e) => Said::Wrong(e),
            };
            let _ = say.send(end);
        });
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Answer {
    Success,
    Error { error_type: String, description: String },
    AuthMessage { auth_message_type: String, auth_message: String },
}

fn say_to(greetd: &mut UnixStream, message: &[u8]) -> Result<Answer, String> {
    let mut talk = || {
        greetd.write_all(&(message.len() as u32).to_ne_bytes())?;
        greetd.write_all(message)?;
        let mut length = [0; 4];
        greetd.read_exact(&mut length)?;
        let mut answer = vec![0; (u32::from_ne_bytes(length) as usize).min(1 << 20)];
        greetd.read_exact(&mut answer)?;
        Ok(serde_json::from_slice(&answer)?)
    };
    talk().map_err(|e: std::io::Error| format!("greetd: {e}"))
}

fn ask(
    user: &str,
    start: &serde_json::Value,
    typed: Secret,
    say: &Sender<Said>,
    answers: &Receiver<Secret>,
) -> Result<(), String> {
    const GONE: &str = "the login screen is gone";
    let socket = std::env::var_os("GREETD_SOCK").ok_or("GREETD_SOCK is not set")?;
    let mut greetd = UnixStream::connect(socket).map_err(|e| format!("greetd: {e}"))?;
    let mut first = Some(typed);
    let hello = serde_json::json!({ "type": "create_session", "username": user }).to_string();
    let mut answer = say_to(&mut greetd, hello.as_bytes())?;
    let mut started = false;
    loop {
        answer = match answer {
            Answer::Success if started => return Ok(()),
            Answer::Success => {
                started = true;
                say_to(&mut greetd, start.to_string().as_bytes())?
            }
            Answer::Error { error_type, description } => {
                let _ = say_to(&mut greetd, br#"{"type":"cancel_session"}"#);
                return Err(if error_type == "auth_error" { t!("wrong password").into() } else { description });
            }
            Answer::AuthMessage { auth_message_type: kind, auth_message: text } => {
                let text = text.trim().to_string();
                let secret = match kind.as_str() {
                    "secret" if first.is_some() => first.take(),
                    "secret" | "visible" => {
                        say.send(Said::Ask(text)).map_err(|_| GONE)?;
                        Some(answers.recv().map_err(|_| GONE)?)
                    }
                    _ => {
                        say.send(Said::Text(text)).map_err(|_| GONE)?;
                        None
                    }
                };
                let before = r#"{"type":"post_auth_message_response","response":"#;
                match secret {
                    Some(s) => say_to(&mut greetd, s.in_json(before, "}").bytes())?,
                    None => say_to(&mut greetd, format!("{before}null}}").as_bytes())?,
                }
            }
        }
    }
}

/// Who can log in: people, that is, and not services.
fn id_of(user: &str) -> Option<u32> {
    let user = std::ffi::CString::new(user).ok()?;
    let mut buffer = vec![0; 16384];
    let mut found = std::ptr::null_mut();
    // SAFETY: passwd is plain data, for which zeros are valid. getpwnam_r fills it with pointers into `buffer`, which
    // is as long as it is told and outlives them; `found` is null when there is no such user.
    unsafe {
        let mut entry: libc::passwd = std::mem::zeroed();
        libc::getpwnam_r(user.as_ptr(), &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found);
        (!found.is_null()).then_some(entry.pw_uid)
    }
}

fn users() -> Vec<String> {
    let defs = std::fs::read_to_string("/etc/login.defs").unwrap_or_default();
    let limit = |name: &str, or: u32| {
        let mut lines = defs.lines().map(str::split_whitespace);
        lines.find_map(|mut l| l.next().filter(|n| *n == name).and(l.next())?.parse().ok()).unwrap_or(or)
    };
    let ids = limit("UID_MIN", 1000)..=limit("UID_MAX", 60000);
    let mut all = Vec::new();
    // SAFETY: nothing else in this process goes through the list of users (`name_of` asks for one, in another way). Each
    // entry and its texts are good until the next call, and copied before that.
    unsafe {
        libc::setpwent();
        while let Some(p) = libc::getpwent().as_ref() {
            let text = |t: *const libc::c_char| {
                if t.is_null() {
                    "".into()
                } else {
                    std::ffi::CStr::from_ptr(t).to_string_lossy()
                }
            };
            let shell = text(p.pw_shell);
            if ids.contains(&p.pw_uid) && !["/nologin", "/false"].iter().any(|s| shell.ends_with(s)) {
                all.push(text(p.pw_name).into_owned());
            }
        }
        libc::endpwent();
    }
    all.sort();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str) -> App {
        App { id: id.into(), name: id.to_uppercase(), exec: "run \"it's\" me".into(), ..App::default() }
    }

    #[test]
    fn choosing() {
        let (failed, _hear) = smithay_client_toolkit::reexports::calloop::channel::channel();
        let users = ["ann", "bob"].map(String::from).to_vec();
        let mut g = Greet { users, sessions: vec![app("a"), app("b")], user: 0, session: 1, last: PathBuf::new() };
        assert_eq!((g.who(), g.session()), ("ann", "B"));
        assert!(g.key(Keysym::Up, &failed) && g.key(Keysym::Tab, &failed) && !g.key(Keysym::a, &failed));
        assert_eq!((g.who(), g.session()), ("bob", "A"));
        assert!(g.help()[0].contains("another user") && g.help()[0].contains("another session"));
        (g.users, g.sessions) = (vec![], vec![]);
        assert!(g.key(Keysym::Up, &failed) && g.key(Keysym::ISO_Left_Tab, &failed));
        assert!(!g.help()[0].contains("another"));
    }

    #[test]
    fn for_sh() {
        let words = app("a").command();
        assert_eq!(words.iter().map(|w| quoted(w)).collect::<Vec<_>>().join(" "), r"'run' 'it'\''s' 'me'");
    }
}
