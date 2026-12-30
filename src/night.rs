//! The night light: less blue, on a schedule or by hand. uwc applies it to what a monitor gets (wlr-gamma-control), so
//! pictures of the screen do not have it.

use std::collections::HashMap;
use std::io::Write;
use std::os::fd::AsFd;
use std::time::Duration;

use smithay_client_toolkit::reexports::client::{
    delegate_noop, protocol::wl_output::WlOutput, Connection, Dispatch, QueueHandle,
};
use wayland_protocols_wlr::gamma_control::v1::client::zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1;
use wayland_protocols_wlr::gamma_control::v1::client::zwlr_gamma_control_v1::{Event, ZwlrGammaControlV1};

use crate::config;
use crate::shell::Shell;

/// Daylight: no difference.
const DAY: f64 = 6500.0;

struct Control {
    it: ZwlrGammaControlV1,
    /// How many steps from dark to light its ramps have; 0 while uwc has not said that.
    size: usize,
    /// What it has now.
    kelvin: u32,
    failed: bool,
}

#[derive(Default)]
pub struct Night {
    pub manager: Option<ZwlrGammaControlManagerV1>,
    controls: HashMap<String, Control>,
    /// `oblong night`: on or off, and what the schedule said then. It holds until the schedule says something else.
    by_hand: Option<(bool, bool)>,
}

/// How much of the night there is, from 0 to 1, at this second of the day.
fn scheduled(n: &config::Night, now: u32) -> f64 {
    const DAY: u32 = 86400;
    let Some((from, to)) = n.schedule else { return 0.0 };
    let (long, since) = ((to + DAY - from) % DAY, (now + DAY - from) % DAY);
    if since >= long {
        return 0.0;
    }
    let fade = n.fade.as_secs_f64().min(f64::from(long) / 2.0).max(1.0);
    // (It begins with something, so that it is on.)
    (f64::from(since.min(long - since)) / fade).clamp(0.001, 1.0)
}

fn now() -> u32 {
    let t = jiff::Zoned::now();
    t.hour() as u32 * 3600 + t.minute() as u32 * 60 + t.second() as u32
}

impl Night {
    /// How much of it, 0 to 1, and when that has to be asked again.
    fn amount(&mut self, n: &config::Night) -> (f64, Option<Duration>) {
        let by_schedule = scheduled(n, now());
        self.by_hand.take_if(|h| h.1 != (by_schedule > 0.0));
        // (The clock can be set, or the computer sleep: it is not trusted for longer than this.)
        let wake = n.schedule.map(|_| Duration::from_secs(30));
        (self.by_hand.map_or(by_schedule, |(on, _)| f64::from(on)), wake)
    }

    pub fn set(&mut self, n: &config::Night, on: bool) {
        self.by_hand = Some((on, scheduled(n, now()) > 0.0));
        // Another program may have had it before.
        self.controls.retain(|_, c| {
            if c.failed {
                c.it.destroy();
            }
            !c.failed
        });
    }

    pub fn on(&mut self, n: &config::Night) -> bool {
        self.amount(n).0 > 0.0
    }

    /// uwc does not let it: another program has it, or this is no real monitor.
    pub fn failed(&self) -> bool {
        self.controls.values().any(|c| c.failed)
    }

    /// Bring every monitor up to date.
    pub fn turn(
        &mut self,
        n: &config::Night,
        outputs: &[(String, WlOutput)],
        qh: &QueueHandle<Shell>,
    ) -> Option<Duration> {
        let (amount, wake) = self.amount(n);
        let Some(manager) = self.manager.as_ref().filter(|_| amount > 0.0) else {
            self.clear();
            return wake;
        };
        let kelvin = (DAY - amount * (DAY - f64::from(n.temperature))).round() as u32;
        self.controls.retain(|name, c| {
            let there = outputs.iter().any(|o| o.0 == *name);
            if !there {
                c.it.destroy();
            }
            there
        });
        for (name, output) in outputs {
            let new = || Control {
                it: manager.get_gamma_control(output, qh, name.clone()),
                size: 0,
                kelvin: 0,
                failed: false,
            };
            let c = self.controls.entry(name.clone()).or_insert_with(new);
            if c.size > 0 && !c.failed && c.kelvin != kelvin {
                c.kelvin = kelvin;
                if let Err(e) = send(c, f64::from(kelvin)) {
                    eprintln!("oblong: the night light: {e}");
                    c.failed = true;
                }
            }
        }
        wake
    }

    /// The colors as they were.
    fn clear(&mut self) {
        self.controls.drain().for_each(|(_, c)| c.it.destroy());
    }
}

fn send(c: &Control, kelvin: f64) -> std::io::Result<()> {
    let ramps: Vec<u8> = ramps(kelvin, c.size).into_iter().flat_map(u16::to_ne_bytes).collect();
    let mut file = std::fs::File::from(rustix::fs::memfd_create("oblong-gamma", rustix::fs::MemfdFlags::CLOEXEC)?);
    file.write_all(&ramps)?;
    std::io::Seek::rewind(&mut file)?;
    c.it.set_gamma(file.as_fd());
    Ok(())
}

/// Red, green and blue, one after the other, from dark to light.
fn ramps(kelvin: f64, size: usize) -> Vec<u16> {
    let step = |i: usize| i as f64 / (size.max(2) - 1) as f64;
    let ramp = |c: f64| (0..size).map(move |i| (step(i) * c * f64::from(u16::MAX)).round() as u16);
    white(kelvin).into_iter().flat_map(ramp).collect()
}

/// How much of a monitor's red, green and blue makes white of this temperature, for one whose own is that of daylight.
fn white(kelvin: f64) -> [f64; 3] {
    let (light, day) = (glow(kelvin), glow(DAY));
    let parts: [f64; 3] = std::array::from_fn(|i| light[i].max(0.0) / day[i]);
    let most = parts.into_iter().fold(0.0, f64::max);
    parts.map(|p| (p / most).powf(1.0 / 2.2))
}

/// The light of something that hot, as amounts of sRGB's red, green and blue. (Its place in the diagram of colors: Kim et
/// al., 2002, from 1667 K.)
fn glow(kelvin: f64) -> [f64; 3] {
    let t = 1000.0 / kelvin.clamp(1667.0, 25000.0);
    let cubic = |[a, b, c, d]: [f64; 4], v: f64| ((a * v + b) * v + c) * v + d;
    let x = cubic(
        if kelvin < 4000.0 {
            [-0.2661239, -0.2343589, 0.8776956, 0.179910]
        } else {
            [-3.0258469, 2.1070379, 0.2226347, 0.240390]
        },
        t,
    );
    let y = cubic(
        match kelvin {
            k if k < 2222.0 => [-1.1063814, -1.34811020, 2.18555832, -0.20219683],
            k if k < 4000.0 => [-0.9549476, -1.37418593, 2.09137015, -0.16748867],
            _ => [3.0817580, -5.87338670, 3.75112997, -0.37001483],
        },
        x,
    );
    let (x, z) = (x / y, (1.0 - x - y) / y);
    [3.2406 * x - 1.5372 - 0.4986 * z, -0.9689 * x + 1.8758 + 0.0415 * z, 0.0557 * x - 0.2040 + 1.0570 * z]
}

impl Dispatch<ZwlrGammaControlV1, String> for Shell {
    fn event(s: &mut Self, it: &ZwlrGammaControlV1, e: Event, name: &String, _: &Connection, _: &QueueHandle<Self>) {
        // (One that is gone may still have something to say.)
        let Some(c) = s.night.controls.get_mut(name).filter(|c| c.it == *it) else { return };
        match e {
            Event::GammaSize { size } => c.size = size as usize,
            Event::Failed => c.failed = true,
            _ => (),
        }
    }
}
delegate_noop!(Shell: ZwlrGammaControlManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_night() {
        let n = |schedule, fade| config::Night { temperature: 3500, schedule, fade: Duration::from_secs(fade) };
        let h = 3600;
        let long = n(Some((21 * h, 7 * h)), 1800);
        let at = |t: f64| scheduled(&long, (t * f64::from(h)) as u32);
        assert_eq!((at(20.9), at(21.25), at(21.5), at(0.0), at(6.75), at(7.0)), (0.0, 0.5, 1.0, 1.0, 0.5, 0.0));
        assert!(at(21.0) > 0.0);
        let short = n(Some((10 * h, 11 * h)), 7200);
        assert_eq!(scheduled(&short, 10 * h + 1800), 1.0, "no longer than half of it");
        assert_eq!((scheduled(&n(None, 60), 5), scheduled(&n(Some((5, 5)), 60), 5)), (0.0, 0.0));
    }

    #[test]
    fn warm_is_less_blue() {
        assert_eq!(white(DAY), [1.0; 3]);
        let (warm, hot) = (white(3500.0), white(2000.0));
        assert!(warm[0] == 1.0 && warm[1] < 0.95 && warm[2] < warm[1] && hot[2] < warm[2], "{warm:?} {hot:?}");
        // What others make of it (redshift's table: 1, 0.77, 0.55), nearly.
        assert!((warm[1] - 0.8).abs() < 0.08 && (warm[2] - 0.58).abs() < 0.08, "{warm:?}");
        let r = ramps(3500.0, 256);
        assert_eq!((r.len(), r[0], r[255], r[256]), (768, 0, 65535, 0));
        assert!(white(1000.0).iter().all(|c| (0.0..=1.0).contains(c)));
        // No jump where one formula takes over from the other.
        for k in [2222.0, 4000.0] {
            let (a, b) = (white(k - 1.0), white(k + 1.0));
            assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01), "{k}: {a:?} {b:?}");
        }
    }
}
