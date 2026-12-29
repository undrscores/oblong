//! Volume, and which speakers and microphone are used. PulseAudio's protocol: PipeWire speaks it too (pipewire-pulse), it
//! needs no library, and its server says when something changes.

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use pulseaudio::protocol::{self as pa, Command, CommandTag};

/// Speakers and the like, or a microphone.
#[derive(Clone, PartialEq, Debug)]
pub struct Device {
    /// How the server calls it, and how people do.
    pub name: String,
    pub label: String,
    pub muted: bool,
    channels: Vec<u32>,
}

const FULL: f32 = 0x10000 as f32;

impl Device {
    /// That of its loudest channel; 1 is 100%.
    pub fn volume(&self) -> f32 {
        self.channels.iter().max().map_or(0.0, |v| *v as f32 / FULL)
    }

    /// Louder or softer, with the same balance.
    fn set(&mut self, to: f32) {
        let (was, to) = (self.volume(), to.max(0.0));
        for c in &mut self.channels {
            *c = if was > 0.0 { (*c as f32 * to / was).round() } else { to * FULL } as u32;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    Output,
    Input,
}

/// The devices of one side, and the one in use.
#[derive(Default, PartialEq, Debug)]
pub struct Devices {
    pub all: Vec<Device>,
    used: String,
}

impl Devices {
    pub fn used(&self) -> Option<&Device> {
        self.all.iter().find(|d| d.name == self.used)
    }
}

enum Asked {
    Auth,
    Server,
    Devices(Side),
}

pub struct Sound {
    pub socket: UnixStream,
    unread: Vec<u8>,
    version: u16,
    number: u32,
    asked: HashMap<u32, Asked>,
    /// The last question that changed something. Answers to questions from before it are old.
    changed: u32,
    /// Something changed while there were questions: ask once more after them.
    again: bool,
    pub output: Devices,
    pub input: Devices,
}

fn text(s: &CStr) -> String {
    s.to_string_lossy().into_owned()
}

fn path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(server) = var("PULSE_SERVER") {
        let server = server.to_str()?;
        return Some(server.strip_prefix("unix:").unwrap_or(server).into());
    }
    Some(var("XDG_RUNTIME_DIR")?.join("pulse/native"))
}

/// PulseAudio itself wants to see it from those who are not its user; PipeWire does not care.
fn cookie() -> Vec<u8> {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let config = config.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")));
    let file = config.and_then(|c| std::fs::read(c.join("pulse/cookie")).ok());
    file.filter(|c| c.len() == 256).unwrap_or(vec![0; 256])
}

impl Sound {
    pub fn connect() -> Result<Self> {
        let socket = UnixStream::connect(path().ok_or(ErrorKind::NotFound)?)?;
        socket.set_nonblocking(true)?;
        let mut s = Self {
            socket,
            unread: Vec::new(),
            version: pa::MAX_VERSION,
            number: 0,
            asked: HashMap::new(),
            changed: 0,
            again: false,
            output: Devices::default(),
            input: Devices::default(),
        };
        let version = pa::MAX_VERSION;
        let auth = pa::AuthParams { version, supports_shm: false, supports_memfd: false, cookie: cookie() };
        s.ask(&Command::Auth(auth), Some(Asked::Auth))?;
        Ok(s)
    }

    /// (None: its answer does not matter.)
    fn ask(&mut self, c: &Command, asked: Option<Asked>) -> Result<()> {
        self.number += 1;
        let mut m = Vec::new();
        pa::write_command_message(&mut m, self.number, c, self.version).map_err(Error::other)?;
        self.asked.extend(asked.map(|a| (self.number, a)));
        // (These are small, and there are few of them: there is always room.)
        self.socket.write_all(&m)
    }

    fn ask_all(&mut self) -> Result<()> {
        if !self.asked.is_empty() {
            self.again = true;
            return Ok(());
        }
        self.ask(&Command::GetServerInfo, Some(Asked::Server))?;
        self.ask(&Command::GetSinkInfoList, Some(Asked::Devices(Side::Output)))?;
        self.ask(&Command::GetSourceInfoList, Some(Asked::Devices(Side::Input)))
    }

    /// What has arrived: whether something is different now. `Err` when the server is gone.
    pub fn read(&mut self) -> Result<bool> {
        let mut chunk = [0; 16384];
        loop {
            match self.socket.read(&mut chunk) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.unread.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => (),
                Err(e) => return Err(e),
            }
        }
        let mut news = false;
        while let Some(length) = self.unread.first_chunk::<4>().map(|l| u32::from_be_bytes(*l) as usize) {
            let end = pa::DESCRIPTOR_SIZE + length;
            if length > 1 << 24 {
                return Err(ErrorKind::InvalidData.into());
            }
            if self.unread.len() < end {
                break;
            }
            let message: Vec<u8> = self.unread.drain(..end).collect();
            news |= self.message(&message)?;
        }
        Ok(news)
    }

    fn message(&mut self, m: &[u8]) -> Result<bool> {
        // `L`, what it is, `L`, the number of the question.
        let number = |at: usize| Some(u32::from_be_bytes(m.get(at..at + 4)?.try_into().ok()?));
        let (Some(what), Some(question)) = (number(21), number(26)) else { return Ok(false) };
        if what == CommandTag::SubscribeEvent as u32 {
            self.ask_all()?;
            return Ok(false);
        }
        let Some(asked) = self.asked.remove(&question) else { return Ok(false) };
        let old = question < self.changed;
        self.again |= old;
        let news = match asked {
            Asked::Auth => {
                // Without it there is nothing more to say.
                let (_, reply) =
                    pa::read_reply_message::<pa::AuthReply>(&mut &m[..], self.version).map_err(Error::other)?;
                self.version = self.version.min(reply.version);
                let mut props = pa::Props::new();
                props.set(pa::Prop::ApplicationName, c"oblong");
                self.ask(&Command::SetClientName(props), None)?;
                let mask = pa::SubscriptionMask::SINK | pa::SubscriptionMask::SOURCE | pa::SubscriptionMask::SERVER;
                self.ask(&Command::Subscribe(mask), None)?;
                self.again = true;
                false
            }
            Asked::Server => match pa::read_reply_message::<pa::ServerInfo>(&mut &m[..], self.version) {
                Ok((_, s)) if !old => {
                    let name = |n: Option<CString>| n.map(|n| text(&n)).unwrap_or_default();
                    let (output, input) = (name(s.default_sink_name), name(s.default_source_name));
                    let news = (&output, &input) != (&self.output.used, &self.input.used);
                    (self.output.used, self.input.used) = (output, input);
                    news
                }
                _ => false,
            },
            Asked::Devices(side) => match self.devices(side, m) {
                Some(all) if !old => {
                    let was = &mut self.side(side).all;
                    let news = *was != all;
                    *was = all;
                    news
                }
                _ => false,
            },
        };
        if self.asked.is_empty() && std::mem::take(&mut self.again) {
            self.ask_all()?;
        }
        Ok(news)
    }

    fn devices(&self, side: Side, m: &[u8]) -> Option<Vec<Device>> {
        let device = |name: &CStr, label: &Option<CString>, muted: bool, volume: &pa::ChannelVolume| Device {
            name: text(name),
            label: label.as_deref().map_or_else(|| text(name), text),
            muted,
            channels: volume.channels().iter().map(pa::Volume::as_u32).collect(),
        };
        Some(match side {
            Side::Output => {
                let all = pa::read_reply_message::<pa::SinkInfoList>(&mut &m[..], self.version).ok()?.1;
                all.iter().map(|d| device(&d.name, &d.description, d.muted, &d.cvolume)).collect()
            }
            Side::Input => {
                let all = pa::read_reply_message::<pa::SourceInfoList>(&mut &m[..], self.version).ok()?.1;
                // (What the speakers play can be recorded too; that is no microphone.)
                let own = all.iter().filter(|d| d.monitor_of_sink_index.is_none());
                own.map(|d| device(&d.name, &d.description, d.muted, &d.cvolume)).collect()
            }
        })
    }

    pub fn side(&mut self, side: Side) -> &mut Devices {
        match side {
            Side::Output => &mut self.output,
            Side::Input => &mut self.input,
        }
    }

    fn change(&mut self, c: &Command) {
        // (If the server is gone, reading says so.)
        let _ = self.ask(c, None);
        self.changed = self.number;
    }

    /// Of the device in use; 1 is 100%.
    pub fn set_volume(&mut self, side: Side, to: f32) {
        let used = self.side(side).used.clone();
        let Some(d) = self.side(side).all.iter_mut().find(|d| d.name == used) else { return };
        d.set(to);
        let mut volume = pa::ChannelVolume::empty();
        d.channels.iter().for_each(|c| volume.push(pa::Volume::from_u32_clamped(*c)));
        let p = pa::SetDeviceVolumeParams { device_index: None, device_name: CString::new(used).ok(), volume };
        self.change(&match side {
            Side::Output => Command::SetSinkVolume(p),
            Side::Input => Command::SetSourceVolume(p),
        });
    }

    pub fn mute(&mut self, side: Side, mute: bool) {
        let used = self.side(side).used.clone();
        let Some(d) = self.side(side).all.iter_mut().find(|d| d.name == used) else { return };
        d.muted = mute;
        let p = pa::SetDeviceMuteParams { device_index: None, device_name: CString::new(used).ok(), mute };
        self.change(&match side {
            Side::Output => Command::SetSinkMute(p),
            Side::Input => Command::SetSourceMute(p),
        });
    }

    /// Use this one from now on; the server moves what plays to it.
    pub fn choose(&mut self, side: Side, name: &str) {
        let Ok(c) = CString::new(name) else { return };
        self.side(side).used = name.into();
        self.change(&match side {
            Side::Output => Command::SetDefaultSink(c),
            Side::Input => Command::SetDefaultSource(c),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_keeps_the_balance() {
        let mut d = Device { name: "a".into(), label: "A".into(), muted: false, channels: vec![0x8000, 0x4000] };
        assert_eq!(d.volume(), 0.5);
        d.set(1.0);
        assert_eq!(d.channels, [0x10000, 0x8000]);
        d.set(0.0);
        d.set(0.25);
        assert_eq!(d.channels, [0x4000, 0x4000], "after silence there is no balance left");
    }
}
