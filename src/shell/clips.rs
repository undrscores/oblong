//! The clipboard: what programs copy is read and kept, and given again when it is asked for.

use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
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
/// Nothing larger is pinned: all of it is written down.
const PINNED_MOST: usize = 4 << 20;

type Kinds = Vec<(String, Vec<u8>)>;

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
    /// Those that stay, also when oblong is started again: the one pinned last first.
    pinned: Vec<Arc<Clip>>,
    /// Where those are written down.
    file: Option<PathBuf>,
    /// What is in the clipboard now, if it is known.
    now: Option<Arc<Clip>>,
}

impl Clips {
    pub fn matching(&self, words: &str) -> impl Iterator<Item = &Arc<Clip>> {
        let words = words.to_string();
        self.pinned.iter().chain(&self.all).filter(move |c| c.matches(&words))
    }

    pub fn is_pinned(&self, c: &Arc<Clip>) -> bool {
        self.pinned.iter().any(|a| Arc::ptr_eq(a, c))
    }

    /// Reads what was pinned, and remembers where.
    pub fn load(&mut self, file: Option<PathBuf>) {
        let kept = file.as_ref().and_then(|f| std::fs::read(f).ok());
        let kept: Vec<Kinds> = kept.and_then(|k| serde_json::from_slice(&k).ok()).unwrap_or_default();
        self.pinned = kept.into_iter().filter_map(Clip::new).map(Arc::new).collect();
        self.file = file;
    }

    /// Written down for the next time. (What was copied can be anybody's business: nobody else may read it.)
    fn save(&self) {
        let Some(file) = &self.file else { return };
        let kinds: Vec<_> = self.pinned.iter().map(|c| &c.kinds).collect();
        let new = file.with_extension("new");
        let write = || -> std::io::Result<()> {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let _ = std::fs::remove_file(&new);
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
            f.write_all(&serde_json::to_vec(&kinds)?)?;
            f.sync_all()?;
            std::fs::rename(&new, file)
        };
        if let Err(e) = write() {
            eprintln!("oblong: {}: {e}", file.display());
        }
    }

    /// Pins it, or unpins what is pinned. False: it is too large to keep.
    pub fn pin(&mut self, c: &Arc<Clip>) -> bool {
        if self.is_pinned(c) {
            self.pinned.retain(|a| !Arc::ptr_eq(a, c));
            self.all.insert(0, c.clone());
        } else {
            if c.kinds.iter().map(|k| k.1.len()).sum::<usize>() > PINNED_MOST {
                return false;
            }
            self.all.retain(|a| !Arc::ptr_eq(a, c));
            self.pinned.insert(0, c.clone());
        }
        self.save();
        true
    }

    pub fn remove(&mut self, c: &Arc<Clip>) {
        self.all.retain(|a| !Arc::ptr_eq(a, c));
        if self.is_pinned(c) {
            self.pinned.retain(|a| !Arc::ptr_eq(a, c));
            self.save();
        }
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
        // (What is pinned is in the list already.)
        if !self.clips.pinned.iter().any(|a| a.kinds == c.kinds) {
            self.clips.all.insert(usize::from(late).min(self.clips.all.len()), c.clone());
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_pinned_stays() {
        let dir = std::env::temp_dir().join(format!("oblong-pinned-{}", std::process::id()));
        let file = dir.join("pinned");
        let text = |t: &str| Arc::new(Clip::new(vec![("text/plain".into(), t.into())]).unwrap());
        let (a, b) = (text("a"), text("b"));
        let mut c = Clips { all: vec![b, a.clone()], ..Default::default() };
        c.load(Some(file.clone()));
        let titles = |c: &Clips| c.matching("").map(|c| c.title.clone()).collect::<Vec<_>>();
        assert!(c.pin(&a));
        assert_eq!(titles(&c), ["a", "b"], "pinned first");
        c.clear();
        assert_eq!(titles(&c), ["a"], "not forgotten with the rest");
        let mut again = Clips::default();
        again.load(Some(file.clone()));
        assert_eq!(titles(&again), ["a"]);
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions()) & 0o777,
            0o600
        );
        let large = Arc::new(Clip::new(vec![("text/plain".into(), vec![b'x'; PINNED_MOST + 1])]).unwrap());
        assert!(!again.pin(&large));
        let first = again.matching("").next().unwrap().clone();
        again.remove(&first);
        again.load(Some(file));
        assert_eq!(titles(&again), Vec::<String>::new());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
