//! polkit's question whether a program may do something that needs more rights ("wants to change the network"). oblong
//! only shows it and passes on what is typed: a helper of polkit's own checks the password, and tells polkit.

use std::collections::HashMap;
use std::ffi::CString;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use smithay_client_toolkit::reexports::calloop::channel::Sender;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type;
use zbus::zvariant::{OwnedValue, Value};
use zbus::Message;

use crate::pam::{self, Said, Secret};

const POLKIT: &str = "org.freedesktop.PolicyKit1";
const AGENT: &str = "org.freedesktop.PolicyKit1.AuthenticationAgent";
const OURS: &str = "/org/undrscores/oblong/PolicyKit1/AuthenticationAgent";
const DBUS: &str = "org.freedesktop.DBus";

pub enum Event {
    /// polkit knows that it can ask here.
    Ready,
    Ask(Box<Asked>),
    /// The program does not need it any more.
    Cancel(String),
    /// polkit has gone, with everything it asked.
    Gone,
}

/// A question, which waits for its answer.
pub struct Asked {
    pub cookie: String,
    /// "Authentication is required to ...", from the one who made the action.
    pub message: String,
    pub action: String,
    /// The program that wants it.
    pub program: String,
    /// Whose password it takes, and whether that is you.
    pub user: CString,
    pub own: bool,
    bus: Connection,
    call: Message,
}

impl Asked {
    /// polkit knows from its helper whether it was right. This only says that it is over.
    pub fn done(&self) {
        let _ = self.bus.reply(&self.call.header(), &());
    }

    pub fn refuse(&self) {
        let _ = self.bus.reply_error(&self.call.header(), "org.freedesktop.PolicyKit1.Error.Cancelled", &"dismissed");
    }
}

pub fn start(to: Sender<Event>) {
    std::thread::spawn(move || {
        let mut wait = Duration::from_secs(1);
        loop {
            match serve(&to) {
                Ok(()) => wait = Duration::from_secs(1),
                // (At first the session may not be known yet. And another program may do this already.)
                Err(e) if wait == Duration::from_secs(8) => {
                    eprintln!("oblong: no password prompt for programs that need more rights: {e}");
                }
                Err(_) => (),
            }
            if to.send(Event::Gone).is_err() {
                return;
            }
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_secs(600));
        }
    });
}

/// Until polkit goes, or is started again.
fn serve(to: &Sender<Event>) -> zbus::Result<()> {
    let bus = Connection::system()?;
    let messages = MessageIterator::from(&bus);
    let watch = format!("type='signal',sender='{DBUS}',member='NameOwnerChanged',arg0='{POLKIT}'");
    bus.call_method(Some(DBUS), "/org/freedesktop/DBus", Some(DBUS), "AddMatch", &(watch,))?;
    let (session, _) = crate::session::ours(&bus).ok_or(zbus::Error::Failure("this is no session".into()))?;
    let session = HashMap::from([("session-id", Value::from(session))]);
    let words = (("unix-session", session), std::env::var("LANG").unwrap_or("C".into()), OURS);
    let authority = "/org/freedesktop/PolicyKit1/Authority";
    let interface = "org.freedesktop.PolicyKit1.Authority";
    bus.call_method(Some(POLKIT), authority, Some(interface), "RegisterAuthenticationAgent", &words)?;
    let owner = bus.call_method(Some(DBUS), "/org/freedesktop/DBus", Some(DBUS), "GetNameOwner", &(POLKIT,))?;
    let owner = owner.body().deserialize::<String>()?;
    let _ = to.send(Event::Ready);
    for m in messages {
        let m = m?;
        let head = m.header();
        let is = |i: &str| head.interface().is_some_and(|n| n == i);
        let member = head.member().map(ToString::to_string).unwrap_or_default();
        if m.message_type() == Type::Signal && is(DBUS) && member == "NameOwnerChanged" {
            // (Not when it is about the start that we waited for.)
            if m.body().deserialize::<(String, String, String)>()?.2 == owner {
                continue;
            }
            return Ok(());
        }
        if m.message_type() != Type::MethodCall {
            continue;
        }
        // (Nobody else may put a question on the screen that looks like polkit's.)
        let known = is(AGENT) && head.sender().is_some_and(|s| *s == *owner);
        match member.as_str() {
            "BeginAuthentication" if known => match asked(&bus, &m) {
                Some(a) => drop(to.send(Event::Ask(Box::new(a)))),
                None => bus.reply_error(&head, "org.freedesktop.PolicyKit1.Error.Failed", &"nobody can allow this")?,
            },
            "CancelAuthentication" if known => {
                let _ = to.send(Event::Cancel(m.body().deserialize::<String>()?));
                bus.reply(&head, &())?;
            }
            _ => bus.reply_error(&head, "org.freedesktop.DBus.Error.UnknownMethod", &"there is no such method")?,
        }
    }
    Ok(())
}

type Question = (String, String, String, HashMap<String, String>, String, Vec<(String, HashMap<String, OwnedValue>)>);

fn asked(bus: &Connection, call: &Message) -> Option<Asked> {
    let (action, message, _, details, cookie, who) = call.body().deserialize::<Question>().ok()?;
    let users = who.iter().filter(|w| w.0 == "unix-user").filter_map(|w| u32::try_from(w.1.get("uid")?).ok());
    let users: Vec<u32> = users.collect();
    // Your own password if that is enough, else that of the first who can.
    let me = pam::me();
    let own = users.contains(&me);
    let user = pam::name_of(if own { me } else { *users.first()? }).ok()?;
    let pid = ["polkit.subject-pid", "polkit.caller-pid"].iter().find_map(|k| details.get(*k)?.parse::<u32>().ok());
    let program = pid.map_or(String::new(), |p| {
        let read = |what| std::fs::read_to_string(format!("/proc/{p}/{what}")).unwrap_or_default();
        called(&read("comm"), &read("cmdline"))
    });
    Some(Asked { cookie, message, action, program, user, own, bus: bus.clone(), call: call.clone() })
}

/// The name of a program. NixOS starts many from a wrapper, and then the kernel knows `.name-wrapped`, or the first 15
/// letters of that; how it was started has all of it.
fn called(comm: &str, line: &str) -> String {
    let comm = comm.trim();
    if !comm.starts_with('.') {
        return comm.into();
    }
    let first = line.split('\0').next().unwrap_or_default().rsplit('/').next().unwrap_or_default();
    let name = if first.is_empty() { comm } else { first };
    let name = name.trim_start_matches('.');
    name.strip_suffix("-wrapped").unwrap_or(name).into()
}

/// Where the helper is that may ask PAM about anybody.
const HELPERS: [&str; 5] = [
    "/run/wrappers/bin/polkit-agent-helper-1",
    "/usr/lib/polkit-1/polkit-agent-helper-1",
    "/usr/libexec/polkit-agent-helper-1",
    "/usr/lib/policykit-1/polkit-agent-helper-1",
    "/usr/libexec/polkit-1/polkit-agent-helper-1",
];

/// Says `Right` or `Wrong` in the end.
pub fn check(user: &CString, cookie: &str, typed: Secret, say: &dyn Fn(Said), answers: &Receiver<Secret>) {
    let name = user.to_string_lossy();
    // Newer ones are a service behind a socket; older ones are started, with more rights than we have.
    let result = if let Ok(mut s) = UnixStream::connect("/run/polkit/agent-helper.socket") {
        s.try_clone().map_err(|e| e.to_string()).and_then(|from| {
            writeln!(s, "{name}").map_err(|e| e.to_string())?;
            talk(cookie, typed, &mut s, from, say, answers)
        })
    } else {
        spawned(&name, cookie, typed, say, answers)
    };
    say(match result {
        Ok(()) => Said::Right,
        Err(e) => Said::Wrong(e),
    });
}

fn spawned(
    user: &str,
    cookie: &str,
    typed: Secret,
    say: &dyn Fn(Said),
    answers: &Receiver<Secret>,
) -> Result<(), String> {
    let helper = HELPERS.iter().find(|h| std::path::Path::new(h).exists()).ok_or("polkit's helper is not there")?;
    let mut c = Command::new(helper);
    c.arg(user).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = c.spawn().map_err(|e| format!("{helper}: {e}"))?;
    let result = match (child.stdin.take(), child.stdout.take()) {
        (Some(mut to), Some(from)) => talk(cookie, typed, &mut to, from, say, answers),
        _ => Err("polkit's helper does not listen".into()),
    };
    // (It ends by itself when nobody listens any more.)
    let _ = child.wait();
    result
}

fn talk(
    cookie: &str,
    typed: Secret,
    to: &mut dyn Write,
    from: impl Read,
    say: &dyn Fn(Said),
    answers: &Receiver<Secret>,
) -> Result<(), String> {
    let gone = |e: std::io::Error| format!("polkit's helper: {e}");
    writeln!(to, "{cookie}").and_then(|()| to.flush()).map_err(gone)?;
    let mut first = Some(typed);
    for line in BufReader::new(from).lines() {
        let line = unescape(&line.map_err(gone)?);
        let (word, text) = line.split_once(' ').unwrap_or((&line, ""));
        let text = text.trim().to_string();
        match word {
            "SUCCESS" => return Ok(()),
            "FAILURE" => return Err(t!("wrong password").into()),
            "PAM_PROMPT_ECHO_OFF" | "PAM_PROMPT_ECHO_ON" => {
                let answer = match first.take_if(|_| word == "PAM_PROMPT_ECHO_OFF") {
                    Some(a) => a,
                    None => {
                        say(Said::Ask(text));
                        answers.recv().map_err(|_| "dismissed")?
                    }
                };
                answer.write_line(to).map_err(gone)?;
            }
            "PAM_ERROR_MSG" | "PAM_TEXT_INFO" => say(Said::Text(text)),
            _ => (),
        }
    }
    Err("polkit's helper has ended".into())
}

/// As GLib writes text on one line: `\n`, `\"`, and `\303` for a byte that is no ASCII.
fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        if b[i] != b'\\' || i + 1 == b.len() {
            out.push(b[i]);
            i += 1;
            continue;
        }
        i += 1;
        let digits = b[i..].iter().take(3).take_while(|d| (b'0'..b'8').contains(d)).count();
        if digits > 0 {
            out.push(b[i..i + digits].iter().fold(0u8, |n, d| n.wrapping_mul(8).wrapping_add(d - b'0')));
            i += digits;
            continue;
        }
        out.push(match b[i] {
            b'n' => b'\n',
            b't' | b'v' | b'f' | b'r' | b'b' => b' ',
            c => c,
        });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn names_of_programs() {
        assert_eq!(called("nm-applet\n", "/usr/bin/nm-applet\0--indicator\0"), "nm-applet");
        assert_eq!(called(".oblong-wrapped\n", "/nix/store/x-oblong/bin/oblong\0"), "oblong");
        assert_eq!(called(".telegram-deskt\n", "/nix/store/x/bin/.telegram-desktop-wrapped\0-a\0"), "telegram-desktop");
        assert_eq!(called(".x-wrapped\n", ""), "x");
    }

    #[test]
    fn the_words_of_the_helper() {
        assert_eq!(unescape(r#"PAM_TEXT_INFO caf\303\251 \"x\"\n"#), "PAM_TEXT_INFO café \"x\"\n");
        assert_eq!((unescape("a\\"), unescape(r"\\1")), ("a\\".into(), r"\1".into()));
        let secret = |t: &str| {
            let mut s = Secret::new();
            t.chars().for_each(|c| s.push(c));
            s
        };
        let run = |helper: &str| {
            let (to, answers) = std::sync::mpsc::channel();
            to.send(secret("123")).unwrap();
            drop(to);
            let (said, mut out) = (RefCell::new(Vec::new()), Vec::new());
            let say = |s| {
                said.borrow_mut().push(match s {
                    Said::Text(t) => format!("text {t}"),
                    Said::Ask(t) => format!("ask {t}"),
                    _ => "end".into(),
                });
            };
            let end = talk("cookie", secret("pass"), &mut out, helper.as_bytes(), &say, &answers);
            (end, String::from_utf8(out).unwrap(), said.into_inner())
        };
        let (end, out, said) =
            run("PAM_PROMPT_ECHO_OFF Password: \nPAM_TEXT_INFO hi\nPAM_PROMPT_ECHO_OFF Code: \nSUCCESS\n");
        assert_eq!((end, &out[..]), (Ok(()), "cookie\npass\n123\n"));
        assert_eq!(said, ["text hi", "ask Code:"]);
        assert_eq!(run("PAM_PROMPT_ECHO_OFF Password: \nFAILURE\n").0, Err("wrong password".into()));
        assert!(run("").0.is_err() && run("PAM_PROMPT_ECHO_ON a\nPAM_PROMPT_ECHO_ON b\nSUCCESS").0.is_err());
    }
}
