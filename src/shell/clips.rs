//! The clipboard: what programs copy is read and kept, and given again when it is asked for.

use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};

use smithay_client_toolkit::reexports::client::{delegate_noop, event_created_child, Connection, Dispatch, Proxy};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_device_v1::{self, ExtDataControlDeviceV1};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_offer_v1::{self, ExtDataControlOfferV1};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_source_v1::{self, ExtDataControlSourceV1};

use super::*;
use crate::clipboard::{wanted, Clip, OURS};

/// Nothing larger is kept, and nobody may take longer to give it.
const MOST: u64 = 64 << 20;
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Clips {
    pub manager: Option<ExtDataControlManagerV1>,
    device: Option<ExtDataControlDeviceV1>,
    /// What was read arrives in the shell this way, with the number that it had.
    pub arrived: Option<Sender<(u64, Clip)>>,
    /// Of what was copied last: something large can take longer to read than what was copied after it.
    last: u64,
    /// The newest first.
    all: Vec<Arc<Clip>>,
    /// What is in the clipboard now, if it is known.
    now: Option<Arc<Clip>>,
}

impl Clips {
    pub fn matching(&self, words: &str) -> impl Iterator<Item = &Arc<Clip>> {
        let words = words.to_string();
        self.all.iter().filter(move |c| c.matches(&words))
    }

    pub fn remove(&mut self, c: &Arc<Clip>) {
        self.all.retain(|a| !Arc::ptr_eq(a, c));
    }

    pub fn clear(&mut self) {
        self.all.clear();
    }
}

impl Shell {
    /// Listens to the clipboard, as soon as there is a seat.
    pub(super) fn turn_clips(&mut self, qh: &QueueHandle<Self>) {
        if let (Some(m), None, Some(seat)) = (&self.clips.manager, &self.clips.device, self.seats.seats().next()) {
            self.clips.device = Some(m.get_data_device(&seat, qh, ()));
        }
    }

    pub fn copied(&mut self, (number, c): (u64, Clip)) {
        let c = Arc::new(c);
        let keep = self.config.clipboard.keep;
        self.clips.all.retain(|a| a.kinds != c.kinds);
        let late = number != self.clips.last && !self.clips.all.is_empty();
        self.clips.all.insert(usize::from(late), c.clone());
        if !late {
            self.clips.now = Some(c);
        }
        self.clips.all.truncate(keep);
        self.dirty(Kind::List);
    }

    /// Puts it into the clipboard.
    pub(super) fn copy(&mut self, kinds: Vec<(String, Vec<u8>)>) {
        if let Some(c) = Clip::new(kinds) {
            self.copy_this(c);
        }
    }

    pub(super) fn copy_again(&mut self, c: &Arc<Clip>) {
        self.copy_this((**c).clone());
    }

    fn copy_this(&mut self, c: Clip) {
        self.clips.last += 1;
        self.copied((self.clips.last, c));
        self.offer();
    }

    fn offer(&mut self) {
        let (Some(m), Some(d), Some(c)) = (&self.clips.manager, &self.clips.device, &self.clips.now) else { return };
        let source = m.create_data_source(&self.qh, c.clone());
        c.names().into_iter().for_each(|n| source.offer(n.into()));
        d.set_selection(Some(&source));
    }

    fn selected(&mut self, offer: Option<ExtDataControlOfferV1>) {
        let Some(offer) = offer else {
            // The program that had it has ended: what it had stays.
            if self.config.clipboard.keep > 0 {
                self.offer();
            }
            return;
        };
        let kinds = offer.data::<Mutex<Vec<String>>>().map(|k| k.lock().unwrap().clone()).unwrap_or_default();
        if kinds.iter().any(|k| k == OURS) {
            return offer.destroy();
        }
        self.clips.now = None;
        self.clips.last += 1;
        let number = self.clips.last;
        let focused = self.state.windows.iter().find(|w| w.focused).map(|w| w.app_id.to_lowercase());
        let skip = &self.config.clipboard.skip;
        let secret = focused.is_some_and(|f| skip.iter().any(|s| f.contains(&s.to_lowercase())));
        let kinds = wanted(&kinds).filter(|_| !secret && self.config.clipboard.keep > 0);
        if let (Some(kinds), Some(to)) = (kinds, self.clips.arrived.clone()) {
            let ask = |kind: String| {
                let (from, end) = std::io::pipe().ok()?;
                offer.receive(kind.clone(), std::os::fd::AsFd::as_fd(&end));
                Some((kind, OwnedFd::from(from)))
            };
            let pipes: Vec<_> = kinds.into_iter().filter_map(ask).collect();
            std::thread::spawn(move || {
                // (Without a kind that is too large, or that does not come.)
                let all = pipes.into_iter().filter_map(|(k, p)| Some((k, read(p)?))).collect();
                if let Some(c) = Clip::new(all) {
                    let _ = to.send((number, c));
                }
            });
        }
        offer.destroy();
    }
}

/// None: it is too much, or takes too long.
fn read(from: OwnedFd) -> Option<Vec<u8>> {
    let (until, mut all) = (Instant::now() + PATIENCE, Vec::new());
    let mut file = std::fs::File::from(from);
    loop {
        let left = until.checked_duration_since(Instant::now())?;
        let mut wait = [rustix::event::PollFd::new(&file, rustix::event::PollFlags::IN)];
        let left = rustix::event::Timespec::try_from(left).ok()?;
        if rustix::event::poll(&mut wait, Some(&left)).ok()? == 0 {
            return None;
        }
        let mut some = [0; 65536];
        match file.read(&mut some).ok()? {
            0 => return Some(all),
            n => all.extend_from_slice(&some[..n]),
        }
        if all.len() as u64 > MOST {
            return None;
        }
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for Shell {
    fn event(
        s: &mut Self,
        _: &ExtDataControlDeviceV1,
        e: ext_data_control_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_data_control_device_v1::Event as E;
        match e {
            E::Selection { id } => s.selected(id),
            // (What is selected with the mouse is none of its business.)
            E::PrimarySelection { id: Some(offer) } => offer.destroy(),
            E::Finished => s.clips.device = None,
            _ => (),
        }
    }

    event_created_child!(Shell, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, Mutex::new(Vec::new())),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, Mutex<Vec<String>>> for Shell {
    fn event(
        _: &mut Self,
        _: &ExtDataControlOfferV1,
        e: ext_data_control_offer_v1::Event,
        kinds: &Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = e {
            kinds.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, Arc<Clip>> for Shell {
    fn event(
        _: &mut Self,
        source: &ExtDataControlSourceV1,
        e: ext_data_control_source_v1::Event,
        clip: &Arc<Clip>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                let clip = clip.clone();
                // (It may take its time to read it.)
                std::thread::spawn(move || {
                    if let Some(data) = clip.get(&mime_type) {
                        let _ = std::fs::File::from(fd).write_all(data);
                    }
                });
            }
            ext_data_control_source_v1::Event::Cancelled => source.destroy(),
            _ => (),
        }
    }
}

delegate_noop!(Shell: ExtDataControlManagerV1);
