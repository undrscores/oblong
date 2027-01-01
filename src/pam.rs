//! Asking PAM whether a password is right, as login and sudo do. It may ask more than that, and takes its time, so this
//! runs in a thread.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr;
use std::sync::mpsc::Receiver;

use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// What was typed. It never moves to a bigger place, and is overwritten when it is no longer needed.
pub struct Secret(Vec<u8>);

impl Secret {
    const MOST: usize = 512; // (PAM takes no more.)

    pub fn new() -> Self {
        Self(Vec::with_capacity(Self::MOST))
    }

    /// (Text that no longer fits is left out: the password is wrong then anyway.)
    pub fn push(&mut self, c: char) {
        let mut bytes = [0; 4];
        let new = c.encode_utf8(&mut bytes).as_bytes();
        if self.0.len() + new.len() < Self::MOST && c != '\0' {
            self.0.extend_from_slice(new);
        }
    }

    pub fn pop(&mut self) {
        // (A letter is one byte or several; those after the first begin with 10.)
        while let Some(last) = self.0.last_mut() {
            let first = *last & 0xc0 != 0x80;
            *last = 0;
            self.0.pop();
            if first {
                return;
            }
        }
    }

    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or_default()
    }

    pub fn letters(&self) -> usize {
        self.0.iter().filter(|b| **b & 0xc0 != 0x80).count()
    }

    pub fn clear(&mut self) {
        for b in &mut self.0 {
            // SAFETY: a valid reference. Volatile: the compiler would leave out a write that nothing reads.
            unsafe { ptr::write_volatile(b, 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
        self.0.clear();
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// As a text in JSON, between these.
    pub fn in_json(&self, before: &str, after: &str) -> Self {
        // (Room for the longest there can be: six bytes for one.)
        let mut out = Self(Vec::with_capacity(before.len() + 6 * self.0.len() + after.len() + 2));
        out.0.extend_from_slice(before.as_bytes());
        out.0.push(b'"');
        for b in &self.0 {
            match b {
                b'"' | b'\\' => out.0.extend_from_slice(&[b'\\', *b]),
                0..0x20 => out.0.extend_from_slice(format!("\\u{b:04x}").as_bytes()),
                b => out.0.push(*b),
            }
        }
        out.0.push(b'"');
        out.0.extend_from_slice(after.as_bytes());
        out
    }

    /// And the end of a line.
    pub fn write_line(mut self, to: &mut dyn std::io::Write) -> std::io::Result<()> {
        self.0.push(b'\n'); // (There is room: `push` leaves one.)
        to.write_all(&self.0).and_then(|()| to.flush())
    }

    pub fn take(&mut self) -> Self {
        std::mem::take(self)
    }
}

impl Default for Secret {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.clear();
    }
}

pub enum Said {
    /// To read: "place your finger on the reader", "the account is locked for 10 minutes".
    Text(String),
    /// It wants something else too: a code from a phone. The answer goes to `answers`.
    Ask(String),
    Right,
    Wrong(String),
}

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    text: *mut c_char,
    code: c_int,
}

#[repr(C)]
struct Conversation {
    talk: extern "C" fn(c_int, *mut *const Message, *mut *mut Response, *mut c_void) -> c_int,
    with: *mut c_void,
}

#[link(name = "pam")]
extern "C" {
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        with: *const Conversation,
        handle: *mut *mut c_void,
    ) -> c_int;
    fn pam_authenticate(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_setcred(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_end(handle: *mut c_void, status: c_int) -> c_int;
    fn pam_strerror(handle: *mut c_void, error: c_int) -> *const c_char;
}

// As in Linux-PAM's _pam_types.h.
const SUCCESS: c_int = 0;
const BUFFER_ERROR: c_int = 5;
const WRONG: c_int = 7;
const CONVERSATION_ERROR: c_int = 19;
const REFRESH: c_int = 0x10;
const PROMPT_HIDDEN: c_int = 1;
const PROMPT: c_int = 2;

/// Who it talks to.
struct Talk<'a> {
    /// What was typed before it was asked.
    first: Option<Secret>,
    say: &'a Sender<Said>,
    answers: &'a Receiver<Secret>,
}

impl Talk<'_> {
    fn answer(&mut self, style: c_int, text: String) -> Option<Option<Secret>> {
        match style {
            PROMPT_HIDDEN if self.first.is_some() => Some(self.first.take()),
            PROMPT_HIDDEN | PROMPT => {
                self.say.send(Said::Ask(text)).ok()?;
                self.answers.recv().ok().map(Some)
            }
            _ => {
                self.say.send(Said::Text(text)).ok()?;
                Some(None)
            }
        }
    }
}

extern "C" fn talk(n: c_int, messages: *mut *const Message, out: *mut *mut Response, with: *mut c_void) -> c_int {
    let Some(n) = usize::try_from(n).ok().filter(|n| (1..=32).contains(n)) else { return CONVERSATION_ERROR };
    // SAFETY: `with` is the `Talk` that `check` gave to pam_start; it lives as long as the handle, and PAM calls this
    // from inside pam_authenticate only, in the same thread. PAM gives `n` messages, each with a text that ends with 0
    // or is null, and frees the answers, which therefore have to come from calloc.
    unsafe {
        let me = &mut *with.cast::<Talk>();
        let all = libc::calloc(n, size_of::<Response>()).cast::<Response>();
        if all.is_null() {
            return BUFFER_ERROR;
        }
        for i in 0..n {
            let m = &**messages.add(i);
            let text = if m.text.is_null() { "".into() } else { CStr::from_ptr(m.text).to_string_lossy() };
            let given = match me.answer(m.style, text.trim().to_string()) {
                Some(None) => continue,
                Some(Some(secret)) => {
                    let to = libc::calloc(secret.0.len() + 1, 1).cast::<u8>();
                    if !to.is_null() {
                        ptr::copy_nonoverlapping(secret.0.as_ptr(), to, secret.0.len());
                    }
                    to
                }
                None => ptr::null_mut(),
            };
            if given.is_null() {
                for j in 0..i {
                    let text = (*all.add(j)).text;
                    if !text.is_null() {
                        ptr::write_bytes(text, 0, libc::strlen(text));
                        libc::free(text.cast());
                    }
                }
                libc::free(all.cast());
                return CONVERSATION_ERROR;
            }
            (*all.add(i)).text = given.cast();
        }
        *out = all;
    }
    SUCCESS
}

/// The rules that PAM should use: ours, or else those for logging in, which every system has. Without any it would say
/// no to every password.
pub fn service() -> Result<&'static str, String> {
    let there = |name: &&str| {
        ["/etc/pam.d", "/usr/lib/pam.d", "/usr/share/pam.d"].iter().any(|d| Path::new(d).join(name).exists())
    };
    ["oblong", "login"]
        .into_iter()
        .find(there)
        .ok_or("PAM has no rules for it (/etc/pam.d/oblong), so no password would be right".into())
}

/// Who runs this. (Not $USER, which can be anything.)
pub fn me() -> u32 {
    // SAFETY: it only asks, and cannot fail.
    unsafe { libc::getuid() }
}

pub fn name_of(user: u32) -> Result<CString, String> {
    let mut buffer = vec![0; 16384];
    let mut found = ptr::null_mut();
    // SAFETY: passwd is plain data, for which zeros are valid. getpwuid_r fills it with pointers into `buffer`, which
    // is as long as it is told and outlives them; `found` is null when there is no such user.
    unsafe {
        let mut entry: libc::passwd = std::mem::zeroed();
        libc::getpwuid_r(user, &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found);
        if found.is_null() {
            return Err(format!("the system does not know user {user}"));
        }
        Ok(CStr::from_ptr(entry.pw_name).to_owned())
    }
}

/// Says `Right` or `Wrong` in the end.
pub fn check(service: &str, user: &CStr, typed: Secret, say: &Sender<Said>, answers: &Receiver<Secret>) {
    let end = match ask(service, user, typed, say, answers) {
        Ok(()) => Said::Right,
        Err(e) => Said::Wrong(e),
    };
    let _ = say.send(end);
}

fn ask(
    service: &str,
    user: &CStr,
    typed: Secret,
    say: &Sender<Said>,
    answers: &Receiver<Secret>,
) -> Result<(), String> {
    let service = CString::new(service).map_err(|e| e.to_string())?;
    let mut with = Talk { first: Some(typed), say, answers };
    let conversation = Conversation { talk, with: ptr::from_mut(&mut with).cast() };
    let mut handle = ptr::null_mut();
    // SAFETY: the strings, `conversation` and `with` outlive the handle, which ends below and is not used before it is
    // known to be good. pam_strerror's texts are constants.
    unsafe {
        let text = |handle, code| CStr::from_ptr(pam_strerror(handle, code)).to_string_lossy().into_owned();
        let code = pam_start(service.as_ptr(), user.as_ptr(), &conversation, &mut handle);
        if code != SUCCESS || handle.is_null() {
            return Err(format!("PAM does not start: error {code}"));
        }
        let code = pam_authenticate(handle, 0);
        let result = match code {
            SUCCESS => Ok(()),
            WRONG => Err(t!("wrong password").into()),
            _ => Err(text(handle, code)),
        };
        if code == SUCCESS {
            // Tickets of Kerberos and the like may have run out meanwhile. It is right without them too.
            pam_setcred(handle, REFRESH);
        }
        pam_end(handle, code);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_wiped() {
        let mut s = Secret::new();
        "aé€".chars().for_each(|c| s.push(c));
        assert_eq!((s.letters(), s.0.len()), (3, 6));
        s.pop();
        assert_eq!((s.letters(), &s.0[..]), (2, "aé".as_bytes()));
        let at = s.0.as_ptr();
        s.clear();
        s.pop();
        // SAFETY: the memory is still the vector's.
        assert_eq!(unsafe { std::slice::from_raw_parts(at, 6) }, [0; 6]);
        "a\"\\\u{1}é".chars().for_each(|c| s.push(c));
        let json = s.in_json("[", "]");
        assert_eq!(serde_json::from_slice::<Vec<String>>(json.bytes()).unwrap(), [s.text()]);
        s.clear();
        (0..2000).for_each(|_| s.push('x'));
        assert_eq!((s.0.as_ptr(), s.letters()), (at, Secret::MOST - 1), "it did not move");
    }

    #[test]
    fn answers_what_pam_asks() {
        let (say, _said) = smithay_client_toolkit::reexports::calloop::channel::channel();
        let (to, answers) = std::sync::mpsc::channel();
        let secret = |t: &str| {
            let mut s = Secret::new();
            t.chars().for_each(|c| s.push(c));
            s
        };
        let mut with = Talk { first: Some(secret("first")), say: &say, answers: &answers };
        to.send(secret("code")).unwrap();
        let m = |style| Message { style, text: c"Text: ".as_ptr() };
        let all = [m(PROMPT_HIDDEN), m(4), m(PROMPT)];
        let mut pointers = all.each_ref().map(ptr::from_ref);
        let mut out = ptr::null_mut();
        let with: *mut c_void = ptr::from_mut(&mut with).cast();
        assert_eq!(talk(3, pointers.as_mut_ptr(), &mut out, with), SUCCESS);
        // SAFETY: `talk` made three answers, with calloc.
        unsafe {
            let text = |i| (*out.add(i)).text;
            assert_eq!(
                (CStr::from_ptr(text(0)), text(1).is_null(), CStr::from_ptr(text(2))),
                (c"first", true, c"code")
            );
            libc::free(text(0).cast());
            libc::free(text(2).cast());
            libc::free(out.cast());
        }
        drop(to);
        assert_eq!(talk(3, pointers.as_mut_ptr(), &mut out, with), CONVERSATION_ERROR, "nobody answers");
        assert_eq!(talk(0, pointers.as_mut_ptr(), &mut out, with), CONVERSATION_ERROR);
    }
}
