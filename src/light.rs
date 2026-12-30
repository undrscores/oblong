//! How bright a monitor is. That of a laptop: the kernel's backlight, through logind. Any other: DDC/CI, what the buttons
//! on the monitor do too, over the i2c bus in its cable. Both can take a while, so a thread of its own does it.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use smithay_client_toolkit::reexports::calloop::channel::Sender;

pub enum Ask {
    /// Find out about these monitors.
    Look(Vec<String>),
    /// From 0 to 1.
    Set(String, f32),
}

/// A monitor, and how bright it is or why that is not known.
pub type Found = (String, Result<f32, String>);

/// A monitor that is only just on does not answer for some seconds. So long after a failure it is asked again.
const AGAIN: [Duration; 4] =
    [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(4), Duration::from_secs(8)];

/// What failed, and is tried again: how often it did, when that is, and to which level if it was to be set.
struct Failed {
    times: usize,
    at: Instant,
    set: Option<f32>,
}

pub fn start(to: Sender<Found>) -> mpsc::Sender<Ask> {
    let (ask, asked) = mpsc::channel::<Ask>();
    let system = System { sys: "/sys".into(), dev: "/dev".into() };
    std::thread::spawn(move || serve(&system, &asked, &AGAIN, &|f| to.send(f).is_ok()));
    ask
}

/// Until nobody listens any more.
fn serve(system: &System, asked: &mpsc::Receiver<Ask>, again: &[Duration], tell: &dyn Fn(Found) -> bool) {
    let mut known: HashMap<String, Light> = HashMap::new();
    let mut failed: HashMap<String, Failed> = HashMap::new();
    loop {
        let next = failed.values().map(|f| f.at).min();
        let first = match next.map(|t| asked.recv_timeout(t.saturating_duration_since(Instant::now()))) {
            None => asked.recv().map(Some).map_err(|_| ()),
            Some(Err(mpsc::RecvTimeoutError::Timeout)) => Ok(None),
            Some(r) => r.map(Some).map_err(|_| ()),
        };
        let Ok(first) = first else { return };
        // A slider asks faster than a monitor answers: only the last counts.
        let mut todo: HashMap<String, (Option<f32>, usize)> = HashMap::new();
        for a in first.into_iter().chain(std::iter::from_fn(|| asked.try_recv().ok())) {
            match a {
                Ask::Look(all) => {
                    failed.retain(|name, _| all.contains(name));
                    for n in all {
                        todo.entry(n).or_default();
                    }
                }
                Ask::Set(name, level) => drop(todo.insert(name, (Some(level), 0))),
            }
        }
        // (What it was to be set to is still wanted when somebody only looks.)
        let now = Instant::now();
        for (name, f) in &failed {
            match todo.get_mut(name) {
                Some(t) if t.0.is_none() => t.0 = f.set,
                None if f.at <= now => drop(todo.insert(name.clone(), (f.set, f.times))),
                _ => (),
            }
        }
        for (name, (set, times)) in todo {
            failed.remove(&name);
            let find = || {
                let mut l = system.find(&name)?;
                let level = l.get()?;
                Ok((l, level))
            };
            let done = match (set, known.get_mut(&name)) {
                (Some(level), Some(l)) => l.set(level).map(|()| None),
                _ => find().and_then(|(mut l, is)| {
                    set.map_or(Ok(()), |level| l.set(level))?;
                    known.insert(name.clone(), l);
                    Ok(Some(set.unwrap_or(is)))
                }),
            };
            let more = done.as_ref().err().and(again.get(times));
            if let Some(wait) = more {
                failed.insert(name.clone(), Failed { times: times + 1, at: Instant::now() + *wait, set });
            }
            let told = match done {
                Ok(None) => true, // (as it was told already when it was asked for)
                Ok(Some(level)) => tell((name, Ok(level))),
                // (One that did answer before may only be waking up.)
                Err(_) if more.is_some() && known.contains_key(&name) => true,
                Err(e) => {
                    known.remove(&name);
                    tell((name, Err(e)))
                }
            };
            if !told {
                return;
            }
        }
    }
}

/// For `oblong doctor`, which has the time to wait for it.
pub fn now(output: &str) -> Result<f32, String> {
    System { sys: "/sys".into(), dev: "/dev".into() }.find(output)?.get()
}

struct System {
    sys: PathBuf,
    dev: PathBuf,
}

#[derive(Debug)]
enum Light {
    Backlight { dir: PathBuf, most: u32 },
    Monitor { bus: File, most: u32 },
}

fn list(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).collect();
    all.sort();
    all
}

fn name(p: &Path) -> &str {
    p.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

fn number(file: &Path) -> Option<u32> {
    fs::read_to_string(file).ok()?.trim().parse().ok()
}

impl System {
    fn find(&self, output: &str) -> Result<Light, String> {
        if ["eDP", "LVDS", "DSI"].iter().any(|p| output.starts_with(p)) {
            return self.backlight().ok_or("the kernel has no backlight for it".into());
        }
        let bus = self.bus(output)?;
        let (_, most) = ask(&bus)?;
        Ok(Light::Monitor { bus, most })
    }

    fn backlight(&self) -> Option<Light> {
        let mut all = list(&self.sys.join("class/backlight"));
        // Where there are several, the kernel says to believe the firmware's most.
        all.sort_by_key(|d| match fs::read_to_string(d.join("type")).unwrap_or_default().trim() {
            "firmware" => 0,
            "platform" => 1,
            _ => 2,
        });
        let dir = all.into_iter().next()?;
        let most = number(&dir.join("max_brightness")).filter(|m| *m > 0)?;
        Some(Light::Backlight { dir, most })
    }

    /// The bus in the cable of this monitor.
    fn bus(&self, output: &str) -> Result<File, String> {
        let is = |d: &PathBuf| name(d).split_once('-').is_some_and(|(card, o)| card.starts_with("card") && o == output);
        let connector = list(&self.sys.join("class/drm")).into_iter().find(is).ok_or("the kernel does not know it")?;
        // Its own directory has it, or a link; NVIDIA's driver does not tell.
        let own = list(&connector).into_iter().find(|d| name(d).starts_with("i2c-"));
        if let Some(bus) = own.or_else(|| fs::canonicalize(connector.join("ddc")).ok()) {
            return self.open(name(&bus));
        }
        let edid = fs::read(connector.join("edid")).unwrap_or_default();
        let Some(edid) = edid.first_chunk::<128>() else { return Err("it does not say what it is".into()) };
        let mut why = "its cable has no i2c bus that is known".to_string();
        for d in list(&self.sys.join("class/i2c-dev")) {
            // (Only the video card's: other buses have other things on them.)
            if !fs::read_to_string(d.join("name")).is_ok_and(|n| n.starts_with("NVIDIA i2c adapter")) {
                continue;
            }
            match self.open(name(&d)) {
                Ok(bus) if edid_of(&bus).is_some_and(|e| e == *edid) => return Ok(bus),
                Ok(_) => (),
                Err(e) => why = e,
            }
        }
        Err(why)
    }

    fn open(&self, bus: &str) -> Result<File, String> {
        let path = self.dev.join(bus);
        OpenOptions::new().read(true).write(true).open(&path).map_err(|e| match e.kind() {
            ErrorKind::PermissionDenied => {
                format!("no access to {} (see `brightness` in oblong's README)", path.display())
            }
            ErrorKind::NotFound => format!("no {}: the kernel module i2c-dev is not loaded", path.display()),
            _ => format!("{}: {e}", path.display()),
        })
    }
}

/// The first 128 bytes of what the monitor says about itself.
fn edid_of(bus: &File) -> Option<[u8; 128]> {
    let mut edid = [0; 128];
    talk_to(bus, 0x50).ok()?;
    (&*bus).write_all(&[0]).ok()?;
    (&*bus).read_exact(&mut edid).ok()?;
    Some(edid)
}

fn talk_to(bus: &File, address: usize) -> std::io::Result<()> {
    const I2C_SLAVE: rustix::ioctl::Opcode = 0x0703;
    // SAFETY: I2C_SLAVE takes a number, no pointer.
    unsafe { rustix::ioctl::ioctl(bus, rustix::ioctl::IntegerSetter::<I2C_SLAVE>::new_usize(address))? }
    Ok(())
}

/// "Luminance", in the list of what a monitor has (VESA MCCS).
const BRIGHTNESS: u8 = 0x10;
/// The monitor needs this between two messages.
const PAUSE: Duration = Duration::from_millis(50);

/// A message for the monitor's address, 0x37 (which is 0x6e with the bit for writing).
fn message(data: &[u8]) -> Vec<u8> {
    let mut m = vec![0x51, 0x80 | data.len() as u8];
    m.extend(data);
    m.push(m.iter().fold(0x6e, |sum, b| sum ^ b));
    m
}

/// The value and the most it can be, from the answer to a question about brightness.
fn answer(m: &[u8; 11]) -> Option<(u32, u32)> {
    let right = m.iter().fold(0x50, |sum, b| sum ^ b) == 0;
    let two = |i: usize| u32::from(m[i]) << 8 | u32::from(m[i + 1]);
    let most = two(6);
    (right && m[1..5] == [0x88, 2, 0, BRIGHTNESS] && most > 0).then(|| (two(8).min(most), most))
}

fn ask(bus: &File) -> Result<(u32, u32), String> {
    let try_it = || {
        let mut m = [0; 11];
        talk_to(bus, 0x37)?;
        (&*bus).write_all(&message(&[1, BRIGHTNESS]))?;
        sleep(PAUSE);
        (&*bus).read_exact(&mut m)?;
        std::io::Result::Ok(answer(&m))
    };
    // They miss one now and then.
    for _ in 0..4 {
        if let Ok(Some(found)) = try_it() {
            return Ok(found);
        }
        sleep(PAUSE);
    }
    Err("the monitor does not answer (DDC/CI may be off in its own menu)".into())
}

impl Light {
    fn get(&mut self) -> Result<f32, String> {
        let (value, most) = match self {
            Light::Backlight { dir, most } => (number(&dir.join("brightness")).ok_or("it cannot be read")?, *most),
            Light::Monitor { bus, most } => (ask(bus)?.0, *most),
        };
        Ok(value as f32 / most as f32)
    }

    fn set(&mut self, level: f32) -> Result<(), String> {
        let of = |most: u32| (level.clamp(0.0, 1.0) * most as f32).round() as u32;
        match self {
            Light::Backlight { dir, most } => {
                // (0 is no light at all on some.)
                let value = of(*most).max(1);
                // Without logind it may be allowed all the same.
                let direct = || fs::write(dir.join("brightness"), value.to_string());
                logind(name(dir), value).or_else(|e| direct().map_err(|_| e))
            }
            Light::Monitor { bus, most } => {
                let [high, low] = (of(*most) as u16).to_be_bytes();
                let m = message(&[3, BRIGHTNESS, high, low]);
                let done = (0..4).any(|n| {
                    if n > 0 {
                        sleep(PAUSE);
                    }
                    talk_to(bus, 0x37).and_then(|()| (&*bus).write_all(&m)).is_ok()
                });
                sleep(PAUSE);
                done.then_some(()).ok_or("the monitor does not answer".into())
            }
        }
    }
}

/// It lets whoever sits at the computer do this.
fn logind(backlight: &str, value: u32) -> Result<(), String> {
    let call = || {
        let bus = zbus::blocking::Connection::system()?;
        bus.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/session/auto",
            Some("org.freedesktop.login1.Session"),
            "SetBrightness",
            &("backlight", backlight, value),
        )
    };
    call().map(|_| ()).map_err(|e| format!("logind: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages() {
        // (As in the standard, and as ddcutil sends them.)
        assert_eq!(message(&[1, 0x10]), [0x51, 0x82, 0x01, 0x10, 0xac]);
        assert_eq!(message(&[3, 0x10, 0, 50]), [0x51, 0x84, 0x03, 0x10, 0x00, 0x32, 0x9a]);
        let mut m = [0x6e, 0x88, 2, 0, 0x10, 0, 0, 100, 0, 50, 0];
        m[10] = m.iter().fold(0x50, |sum, b| sum ^ b);
        assert_eq!(answer(&m), Some((50, 100)));
        m[9] = 51;
        assert_eq!(answer(&m), None, "damaged on the way");
        assert_eq!(answer(&[0x6e, 0x80, 0xbe, 0, 0, 0, 0, 0, 0, 0, 0]), None, "it is not ready");
    }

    #[test]
    fn one_that_is_only_just_on_is_asked_again() {
        let root = std::env::temp_dir().join(format!("oblong-again-{}", std::process::id()));
        let light = root.join("sys/class/backlight/a");
        let file = |name: &str, text: &str| {
            fs::create_dir_all(&light).unwrap();
            fs::write(light.join(name), text).unwrap();
        };
        let system = System { sys: root.join("sys"), dev: root.join("dev") };
        let ((ask, asked), (tell, told)) = (mpsc::channel(), mpsc::channel());
        let again = [Duration::from_millis(10); 200];
        let t = std::thread::spawn(move || serve(&system, &asked, &again, &|f| tell.send(f).is_ok()));
        let hear = || told.recv_timeout(Duration::from_secs(5)).unwrap().1;
        ask.send(Ask::Look(vec!["eDP-1".into()])).unwrap();
        assert!(hear().is_err() && hear().is_err());
        for (name, text) in [("type", "raw"), ("max_brightness", "200"), ("brightness", "50")] {
            file(name, text);
        }
        while hear() != Ok(0.25) {}
        // (Nothing more to ask.)
        assert!(told.recv_timeout(Duration::from_millis(50)).is_err());
        drop(ask);
        t.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_what_belongs_to_a_monitor() {
        let root = std::env::temp_dir().join(format!("oblong-light-{}", std::process::id()));
        let file = |path: &str, text: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let s = System { sys: root.join("sys"), dev: root.join("dev") };
        file("sys/class/backlight/a_raw/type", "raw\n");
        file("sys/class/backlight/b_acpi/type", "firmware\n");
        file("sys/class/backlight/b_acpi/max_brightness", "200\n");
        file("sys/class/backlight/b_acpi/brightness", "50\n");
        assert_eq!(s.find("eDP-1").unwrap().get(), Ok(0.25));

        file("sys/class/drm/card1-DP-1/i2c-7/name", "aux");
        file("sys/class/drm/card1-DP-12/edid", "");
        assert!(s.find("DP-1").unwrap_err().contains("i2c-7"), "no such device");
        file("dev/i2c-7", "");
        assert!(s.bus("DP-1").is_ok());
        assert!(s.find("DP-1").unwrap_err().contains("does not answer"));
        assert!(s.find("DP-12").is_err() && s.find("DP-3").unwrap_err().contains("does not know"));
        // NVIDIA's: every bus of the card, and no others.
        file("sys/class/drm/card1-HDMI-A-1/edid", &"x".repeat(128));
        file("sys/class/i2c-dev/i2c-1/name", "SMBus I801\n");
        assert!(s.find("HDMI-A-1").unwrap_err().contains("no i2c bus"));
        file("sys/class/i2c-dev/i2c-2/name", "NVIDIA i2c adapter 2 at 1:00.0\n");
        assert!(s.find("HDMI-A-1").unwrap_err().contains("i2c-2"));
        fs::remove_dir_all(root).unwrap();
    }
}
