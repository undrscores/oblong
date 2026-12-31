//! Notifications: what comes over the bus, and what clicks and keys do with them.

use smithay_client_toolkit::activation::{ActivationHandler, RequestDataExt};
use smithay_client_toolkit::reexports::client::protocol::{wl_seat::WlSeat, wl_surface::WlSurface};
use smithay_client_toolkit::shell::WaylandSurface;

use super::*;
use crate::bus::{self, Said, Why};
use crate::notes::{self, Hit, Note, Notes};

/// The list of them, while it is there.
pub(super) struct Inbox {
    pub output: String,
    pub used: Instant,
    /// Which is chosen: where it was, counted from the newest, and its number. (New ones come above it.)
    at: usize,
    on: Option<u32>,
    /// The first that shows.
    top: usize,
}

#[derive(Default)]
pub struct Notices {
    pub(super) notes: Notes,
    bus: Option<zbus::blocking::Connection>,
    /// The monitor that they show on.
    output: String,
    pub(super) inbox: Option<Inbox>,
}

/// An action that waits for uwc's word that its program may take the focus.
pub struct Ticket {
    id: u32,
    action: String,
    close: bool,
    from: Option<(WlSeat, u32)>,
    surface: Option<WlSurface>,
}

impl RequestDataExt for Ticket {
    fn app_id(&self) -> Option<&str> {
        None
    }
    fn seat_and_serial(&self) -> Option<(&WlSeat, u32)> {
        self.from.as_ref().map(|(seat, serial)| (seat, *serial))
    }
    fn surface(&self) -> Option<&WlSurface> {
        self.surface.as_ref()
    }
}

impl ActivationHandler for Shell {
    type RequestData = Ticket;
    fn new_token(&mut self, token: String, t: &Ticket) {
        self.invoked(t, Some(&token));
    }
}

impl Shell {
    pub fn said(&mut self, s: Said) {
        match s {
            Said::Ready(bus) => self.notices.bus = Some(bus),
            Said::Failed(e) => eprintln!("oblong: no notifications: {e}"),
            Said::Note(n) => {
                // (A key may have moved to another one just now: that one stays chosen, not its place.)
                self.listed();
                if self.notices.notes.showing(1).is_empty() {
                    self.notices.output = self.state.selmon.clone();
                }
                let gone = self.notices.notes.add(*n, Instant::now(), &self.config.notifications);
                self.gone(gone);
            }
            Said::Close(id) => {
                if self.notices.notes.remove(id).is_some() {
                    self.gone(vec![(id, Why::Closed)]);
                }
            }
        }
    }

    fn gone(&mut self, all: Vec<(u32, Why)>) {
        if let Some(bus) = &self.notices.bus {
            all.into_iter().for_each(|(id, why)| bus::closed(bus, id, why));
        }
        self.dirty(Kind::Notes);
        self.dirty(Kind::Inbox);
    }

    fn invoked(&mut self, t: &Ticket, token: Option<&str>) {
        let Some(bus) = &self.notices.bus else { return };
        bus::invoked(bus, t.id, &t.action, token);
        if t.close {
            bus::closed(bus, t.id, Why::Dismissed);
        }
    }

    /// Tell the program that this was chosen, and that it may come to the front.
    fn invoke(&mut self, id: u32, action: &str, kind: Kind) {
        let resident = self.notices.notes.all.iter().any(|n| n.id == id && n.resident);
        if !resident {
            self.notices.notes.remove(id);
        }
        self.gone(Vec::new());
        let seat = self.seats.seats().next();
        let ticket = Ticket {
            id,
            action: action.into(),
            close: !resident,
            from: seat.zip(self.serial),
            surface: self.panels.iter().find(|p| p.kind == kind).map(|p| p.layer.wl_surface().clone()),
        };
        match &self.activation {
            Some(a) => a.request_token_with_data(&self.qh, ticket),
            None => self.invoked(&ticket, None),
        }
    }

    /// A click on all of one: what its program wants then, or else to its window.
    fn open(&mut self, id: u32, kind: Kind) {
        let Some(n) = self.notices.notes.all.iter().find(|n| n.id == id) else { return };
        if n.has_default() {
            return self.invoke(id, "default", kind);
        }
        if let Some(w) = window_of(&self.state, n) {
            self.uwc.send(&format!("focus {w}"));
        }
        self.drop_note(id);
    }

    fn drop_note(&mut self, id: u32) {
        if self.notices.notes.remove(id).is_some() {
            self.gone(vec![(id, Why::Dismissed)]);
        }
    }

    fn drop_all(&mut self) {
        let gone = self.notices.notes.all.drain(..).map(|n| (n.id, Why::Dismissed)).collect();
        self.gone(gone);
    }

    pub(super) fn set_quiet(&mut self, on: Option<bool>) {
        let notes = &mut self.notices.notes;
        notes.quiet = on.unwrap_or(!notes.is_quiet());
        // (Asked for during a game: as it was asked.)
        notes.held = false;
        self.dirty(Kind::Inbox);
    }

    /// The program that this is from says nothing any more, or does again. It is in oblong's config.
    fn mute(&mut self, id: u32) {
        let Some(n) = self.notices.notes.all.iter().find(|n| n.id == id) else { return };
        let (name, was) = (if n.app.is_empty() { n.desktop.clone() } else { n.app.clone() }, n.clone());
        if name.is_empty() {
            return self.say(t!("it does not say which program it is from").into());
        }
        let muted = was.is_muted(&self.config.notifications);
        let all = &mut self.config.notifications.mute;
        if muted {
            all.retain(|m| !notes::same(m, &was.app) && !notes::same(m, &was.desktop));
        } else {
            all.push(name.clone());
        }
        let value = all.iter().map(|m| crate::edit::quoted(m)).collect::<Vec<_>>().join(" ");
        let done = self.write_own(&["notifications", "mute"], Some(value.as_str()).filter(|v| !v.is_empty()));
        match done {
            Err(e) => self.say(t!("{}. It is like this only for now", e)),
            Ok(()) if muted => self.tell(t!("{} is not muted any more", name), None),
            Ok(()) => self.tell(t!("{} is muted: its notifications are only in the list", name), None),
        }
        self.dirty(Kind::Inbox);
    }

    /// `oblong dismiss`: those that show are seen.
    pub(super) fn dismiss(&mut self) {
        let shown: Vec<_> = self.notices.notes.showing(usize::MAX).iter().map(|n| n.id).collect();
        shown.into_iter().for_each(|id| self.drop_note(id));
    }

    pub(super) fn toggle_inbox(&mut self, output: &str) {
        let was = self.notices.inbox.take();
        self.close_all();
        if was.is_none() {
            // They are all in the list now.
            let gone = self.notices.notes.hide();
            self.gone(gone);
            self.notices.inbox = Some(Inbox { output: output.into(), used: Instant::now(), at: 0, on: None, top: 0 });
        }
    }

    // ---- how they lie on the screen ------------------------------------------------------------

    /// The scale that a panel is drawn at: text can take another line in another one.
    fn scale_of(&self, kind: Kind) -> f32 {
        self.panels.iter().find(|p| p.kind == kind).map_or(1.0, |p| p.scale)
    }

    /// The new ones, if there are any: on which monitor, how high, and whether one is urgent.
    pub(super) fn popups(&mut self, now: Instant, wake: &mut Wake) -> Option<(String, f32, bool)> {
        let held = self.at.as_ref().is_some_and(|a| a.kind == Kind::Notes);
        // (New ones while the list is open are at its top.)
        let mut gone = self.notices.notes.expire(now, held);
        if self.notices.inbox.is_some() {
            gone.extend(self.notices.notes.hide());
        }
        if !gone.is_empty() {
            self.gone(gone);
        }
        if let Some(t) = self.notices.notes.next() {
            wake.at(t);
        }
        if self.state.monitor(&self.notices.output).is_none() {
            self.notices.output = self.state.selmon.clone();
        }
        let scale = self.scale_of(Kind::Notes);
        let shown = self.notices.notes.showing(self.config.notifications.most);
        let (_, height) = notes::stack(&shown, &self.config, &mut self.fonts, scale);
        let urgent = shown.iter().any(|n| n.urgent);
        (!shown.is_empty()).then(|| (self.notices.output.clone(), height, urgent))
    }

    /// The list, as it is now. The chosen one is in it.
    pub(super) fn listed(&mut self) -> Option<notes::List> {
        let scale = self.scale_of(Kind::Inbox);
        let Notices { notes, inbox, .. } = &mut self.notices;
        let i = inbox.as_mut()?;
        let most = self.state.monitor(&i.output).map_or(600.0, |m| m.height * 0.7);
        let there = notes.all.iter().rev().position(|n| Some(n.id) == i.on);
        i.at = there.unwrap_or(i.at).min(notes.all.len().saturating_sub(1));
        i.on = notes.all.iter().nth_back(i.at).map(|n| n.id);
        i.top = i.top.min(i.at);
        loop {
            let l = notes::list(notes, i.top, most, &self.config, &mut self.fonts, scale);
            if l.cards.is_empty() || i.at < i.top + l.cards.len() {
                return Some(l);
            }
            i.top += 1;
        }
    }

    pub(super) fn chosen_note(&self) -> Option<u32> {
        let i = self.notices.inbox.as_ref()?;
        i.on.or_else(|| self.notices.notes.all.iter().nth_back(i.at).map(|n| n.id))
    }

    // ---- the pointer and the keyboard ----------------------------------------------------------

    pub(super) fn notes_button(&mut self, p: (f32, f32), left: bool) {
        let scale = self.scale_of(Kind::Notes);
        let shown = self.notices.notes.showing(self.config.notifications.most);
        let (cards, _) = notes::stack(&shown, &self.config, &mut self.fonts, scale);
        self.note_hit(notes::hit(&cards, p), left, Kind::Notes);
    }

    fn note_hit(&mut self, hit: Option<Hit>, left: bool, kind: Kind) {
        match hit {
            Some(Hit::Button(id, action)) if left => self.invoke(id, &action, kind),
            Some(Hit::Note(id)) if left => {
                self.open(id, kind);
                self.notices.inbox = None;
            }
            Some(Hit::Button(id, _) | Hit::Note(id)) => self.drop_note(id),
            Some(Hit::Quiet) => self.set_quiet(None),
            Some(Hit::Clear) => {
                self.drop_all();
                self.notices.inbox = None;
            }
            None => (),
        }
    }

    pub(super) fn inbox_button(&mut self, p: (f32, f32), left: bool, middle: bool) {
        if let Some(l) = self.listed() {
            self.touch();
            if let (Some(Hit::Note(id) | Hit::Button(id, _)), true) = (l.hit(p), middle) {
                return self.mute(id);
            }
            self.note_hit(l.hit(p), left, Kind::Inbox);
        }
    }

    fn touch(&mut self) {
        if let Some(i) = &mut self.notices.inbox {
            i.used = Instant::now();
        }
        self.dirty(Kind::Inbox);
    }

    pub(super) fn inbox_moved(&mut self, p: (f32, f32)) {
        let Some(l) = self.listed() else { return };
        self.touch();
        if let (Some(n), Some(i)) = (l.cards.iter().position(|c| c.all.has(p)), &mut self.notices.inbox) {
            (i.at, i.on) = (i.top + n, None);
        }
    }

    pub(super) fn inbox_scroll(&mut self, by: i32) {
        self.touch();
        let n = self.notices.notes.all.len();
        if let Some(i) = &mut self.notices.inbox {
            i.top = i.top.saturating_add_signed(by as isize).min(n.saturating_sub(1));
            (i.at, i.on) = (i.top, None);
        }
    }

    pub(super) fn inbox_key(&mut self, e: Keysym) {
        self.touch();
        self.listed(); // (It says where the chosen one is now.)
        let n = self.notices.notes.all.len();
        let chosen = self.chosen_note();
        let Some(i) = &mut self.notices.inbox else { return };
        match (key(e, self.modifiers, false), chosen) {
            (Some(Key::Close), _) => self.notices.inbox = None,
            (Some(Key::Choose), Some(id)) => {
                self.open(id, Kind::Inbox);
                self.notices.inbox = None;
            }
            (Some(Key::Remove), Some(id)) => self.drop_note(id),
            (Some(k), _) => (i.at, i.on) = (step(i.at, n, k).unwrap_or(i.at), None),
            _ if e == Keysym::c => self.note_hit(Some(Hit::Clear), true, Kind::Inbox),
            _ if e == Keysym::d => self.set_quiet(None),
            (None, Some(id)) if e == Keysym::m => self.mute(id),
            // Its buttons, from the left.
            (None, Some(id)) => {
                let Some(n) = e.key_char().and_then(|c| c.to_digit(10)?.checked_sub(1)) else { return };
                let note = self.notices.notes.all.iter().find(|n| n.id == id);
                if let Some(action) = note.and_then(|b| Some(b.buttons().nth(n as usize)?.0.clone())) {
                    self.invoke(id, &action, Kind::Inbox);
                }
            }
            _ => (),
        }
    }

    /// For `oblong state`.
    pub(super) fn notes_json(&self) -> serde_json::Value {
        let one = |n: &Note| {
            serde_json::json!({ "id": n.id, "app": n.app, "summary": n.summary, "body": n.body,
                "urgent": n.urgent, "progress": n.progress, "showing": n.until.is_some() })
        };
        self.notices.notes.all.iter().rev().map(one).collect()
    }
}

/// The window that a notification is from: called like its `.desktop` file, or like the program. Of several the one
/// that asks for attention, or else the last that was used.
fn window_of(s: &State, n: &Note) -> Option<u32> {
    let is = |w: &&crate::uwc::Window, name: &str| !name.is_empty() && w.app_id.eq_ignore_ascii_case(name);
    let named = |name: &str| s.windows.iter().filter(|w| is(w, name)).max_by_key(|w| w.urgent).map(|w| w.id);
    named(&n.desktop).or_else(|| named(&n.app))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_window() {
        let state = r#"{"windows": [{"id": 3, "app_id": "firefox"}, {"id": 4, "app_id": "org.mail.Mail"},
            {"id": 5, "app_id": "a", "urgent": true}, {"id": 6, "app_id": "a"}, {"id": 7, "app_id": "firefox"}]}"#;
        let state: State = serde_json::from_str(state).unwrap();
        let note = |app: &str, desktop: &str| Note { app: app.into(), desktop: desktop.into(), ..Default::default() };
        assert_eq!(window_of(&state, &note("Firefox", "")), Some(7));
        assert_eq!(window_of(&state, &note("Mail", "org.mail.Mail")), Some(4));
        assert_eq!((window_of(&state, &note("a", "")), window_of(&state, &note("", ""))), (Some(5), None));
    }
}
