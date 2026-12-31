//! Notifications: which there are, how long each shows, and how they look. bus.rs brings them; shell/notes.rs does what
//! clicks and keys ask.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use zbus::zvariant::{OwnedValue, Value};

use crate::bus::Why;
use crate::config::{self, Color, Config, Rgba};
use crate::draw::{Fonts, Paper, Rect};

/// How much of a program's text is kept.
const LONGEST: usize = 2000;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Note {
    pub id: u32,
    pub app: String,
    /// The program's `.desktop` file, which is mostly what its windows are called too.
    pub desktop: String,
    pub summary: String,
    pub body: String,
    /// What the program calls it, and what people read. "default" is a click on all of it.
    pub actions: Vec<(String, String)>,
    pub urgent: bool,
    /// From 0 to 1.
    pub progress: Option<f32>,
    /// Not worth keeping.
    pub transient: bool,
    /// It stays when one of its actions was chosen.
    pub resident: bool,
    /// Of several with the same, only the last counts.
    pub tag: String,
    /// How long the program wants it to show. None: it does not say; 0: until it is seen.
    pub wants: Option<Duration>,
    pub time: String,
    /// It shows until then; None: it is one of those that were missed.
    pub until: Option<Instant>,
}

impl Note {
    pub fn new(
        id: u32,
        app: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: &HashMap<&str, OwnedValue>,
        timeout: i32,
    ) -> Self {
        let text = |name: &str| hints.get(name).and_then(|v| <&str>::try_from(v).ok()).unwrap_or("").to_string();
        let yes = |name: &str| hints.get(name).and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
        // (Programs are not precise about which kind of number it is.)
        let number = |name: &str| match hints.get(name).map(|v| &**v) {
            Some(Value::U8(n)) => Some(i64::from(*n)),
            Some(Value::I32(n)) => Some(i64::from(*n)),
            Some(Value::U32(n)) => Some(i64::from(*n)),
            Some(Value::I64(n)) => Some(*n),
            _ => None,
        };
        let mut words = actions.into_iter();
        let actions = std::iter::from_fn(|| Some((words.next()?, line(&words.next()?)))).collect();
        let tag =
            ["x-canonical-private-synchronous", "x-dunst-stack-tag"].map(text).into_iter().find(|t| !t.is_empty());
        Self {
            id,
            app: line(app),
            desktop: text("desktop-entry").trim_end_matches(".desktop").into(),
            summary: line(&plain(summary)),
            body: plain(body).trim().into(),
            actions,
            urgent: number("urgency") == Some(2),
            progress: number("value").map(|v| (v as f32 / 100.0).clamp(0.0, 1.0)),
            transient: yes("transient"),
            resident: yes("resident"),
            tag: tag.unwrap_or_default(),
            wants: u64::try_from(timeout).ok().map(Duration::from_millis),
            time: crate::bar::time("%H:%M").unwrap_or_default(),
            until: None,
        }
    }

    fn how_long(&self, c: &config::Notifications) -> Duration {
        let own = if self.urgent { c.urgent_timeout } else { c.timeout };
        match self.wants {
            // Nothing stays on the screen for good: it is in the list then.
            Some(w) if w.is_zero() => c.urgent_timeout,
            Some(w) => w.min(c.urgent_timeout.max(own)),
            None => own,
        }
    }

    /// Its program is one of those that are to be silent.
    pub fn is_muted(&self, c: &config::Notifications) -> bool {
        let is = |name: &String| !name.is_empty() && [&self.app, &self.desktop].iter().any(|n| same(n, name));
        c.mute.iter().any(is)
    }

    pub fn has_default(&self) -> bool {
        self.actions.iter().any(|a| a.0 == "default")
    }

    pub fn buttons(&self) -> impl Iterator<Item = &(String, String)> {
        self.actions.iter().filter(|a| a.0 != "default" && !a.1.is_empty())
    }
}

pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// One line, whatever is in it.
fn line(s: &str) -> String {
    s.split(char::is_control).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").chars().take(LONGEST).collect()
}

/// Without the markup that some programs send without asking whether it is understood.
fn plain(s: &str) -> String {
    // (Before anything is done with it: some megabytes of `<` would take an hour.)
    let s = s.char_indices().nth(4 * LONGEST).map_or(s, |(end, _)| &s[..end]);
    let (mut out, mut rest) = (String::new(), s);
    while let Some(i) = rest.find(['<', '&']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let known = |tag: &str| {
            let name = tag.trim_start_matches('/').split([' ', '/']).next().unwrap_or("");
            ["b", "i", "u", "a", "img", "br", "p", "span"].contains(&name)
        };
        let entity = [("&lt;", '<'), ("&gt;", '>'), ("&amp;", '&'), ("&quot;", '"'), ("&apos;", '\''), ("&#39;", '\'')];
        if let Some((e, c)) = entity.iter().find(|e| rest.starts_with(e.0)) {
            out.push(*c);
            rest = &rest[e.len()..];
        } else if let Some(end) = rest.find('>').filter(|end| rest.starts_with('<') && known(&rest[1..*end])) {
            if rest.starts_with("<br") {
                out.push('\n');
            }
            rest = &rest[end + 1..];
        } else {
            out.push_str(&rest[..1]);
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    // (A carriage return, a tab and the like are no letters of a font.)
    out.replace("\r\n", "\n").replace(|c: char| c.is_control() && c != '\n', " ").chars().take(LONGEST).collect()
}

type Gone = Vec<(u32, Why)>;

/// All of them, the oldest first.
#[derive(Default)]
pub struct Notes {
    pub all: Vec<Note>,
    /// Do not disturb: only urgent ones show, the others are for later.
    pub quiet: bool,
    /// The same, as long as game mode is on.
    pub held: bool,
}

impl Notes {
    pub fn is_quiet(&self) -> bool {
        self.quiet || self.held
    }

    /// Returns which are gone because of it.
    pub fn add(&mut self, mut n: Note, now: Instant, c: &config::Notifications) -> Gone {
        let mut gone = Vec::new();
        self.all.retain(|o| {
            let same = !n.tag.is_empty() && o.tag == n.tag && o.app == n.app;
            if same && o.id != n.id {
                gone.push((o.id, Why::Closed));
            }
            !same && o.id != n.id
        });
        if !n.is_muted(c) && (!self.is_quiet() || n.urgent) {
            n.until = Some(now + n.how_long(c));
        } else if n.transient {
            gone.push((n.id, Why::Expired));
            return gone;
        }
        self.all.push(n);
        let over = self.all.len().saturating_sub(c.history.max(1));
        gone.extend(self.all.drain(..over).map(|n| (n.id, Why::Expired)));
        gone
    }

    pub fn remove(&mut self, id: u32) -> Option<Note> {
        let i = self.all.iter().position(|n| n.id == id)?;
        Some(self.all.remove(i))
    }

    /// Those that have shown long enough join the missed ones, or go. While `held`, the pointer is on them.
    pub fn expire(&mut self, now: Instant, held: bool) -> Gone {
        if held {
            let least = now + Duration::from_secs(2);
            self.all.iter_mut().for_each(|n| n.until = n.until.map(|u| u.max(least)));
        }
        let mut gone = Vec::new();
        self.all.retain_mut(|n| {
            if n.until.is_some_and(|u| u <= now) {
                n.until = None;
                if n.transient {
                    gone.push((n.id, Why::Expired));
                    return false;
                }
            }
            true
        });
        gone
    }

    /// None shows any more.
    pub fn hide(&mut self) -> Gone {
        self.all.iter_mut().for_each(|n| n.until = None);
        let transient = self.all.iter().filter(|n| n.transient).map(|n| (n.id, Why::Expired)).collect();
        self.all.retain(|n| !n.transient);
        transient
    }

    pub fn next(&self) -> Option<Instant> {
        self.all.iter().filter_map(|n| n.until).min()
    }

    /// The newest first.
    pub fn showing(&self, most: usize) -> Vec<&Note> {
        self.all.iter().rev().filter(|n| n.until.is_some()).take(most).collect()
    }

    pub fn missed(&self, c: &config::Notifications) -> usize {
        self.all.iter().filter(|n| n.until.is_none() && !n.is_muted(c)).count()
    }
}

/// Where the parts of one are.
#[derive(Debug)]
pub struct Card {
    pub id: u32,
    pub all: Rect,
    summary: Rect,
    app: Rect,
    body: Vec<(Rect, String)>,
    progress: Rect,
    pub buttons: Vec<(Rect, String, String)>,
}

/// How many lines of its text show: while it is new, and in the list.
const NEW: usize = 6;
const LISTED: usize = 2;

fn card(n: &Note, y: f32, w: f32, lines: usize, c: &Config, fonts: &mut Fonts, scale: f32) -> Card {
    let (font, b) = (c.font_size, c.border.ceil());
    let pad = c.padding + b;
    let line = (font * 1.5).round();
    let inside = w - 2.0 * pad;
    let mut at = y + (c.padding * 0.7).round() + b;
    // Who it is from, and when; the summary has the rest of the line.
    let from = from(n, c);
    let app = fonts.width(&from, font, scale).min(inside / 2.0).ceil();
    let summary = Rect::new(pad, at, (inside - app - c.padding).max(0.0), line);
    let app = Rect::new(pad + inside - app, at, app, line);
    at += line;
    let mut body = Vec::new();
    if !n.body.is_empty() {
        let high = (font * 1.25).round();
        for line in fonts.wrap(&n.body, font, scale, inside, lines) {
            body.push((Rect::new(pad, at, inside, high), line));
            at += high;
        }
    }
    let mut progress = Rect::default();
    if n.progress.is_some() {
        progress = Rect::new(pad, at + (font * 0.5).round(), inside, (font * 0.6).round());
        at += (font * 1.5).round();
    }
    let mut buttons = Vec::new();
    let mut x = pad;
    for (key, label) in n.buttons() {
        let w = (fonts.width(label, font, scale) + 2.0 * c.padding).ceil().min(inside);
        if x + w > pad + inside && x > pad {
            break;
        }
        buttons.push((Rect::new(x, at + (font * 0.5).round(), w, (font * 2.0).round()), key.clone(), label.clone()));
        x += w + (c.padding / 2.0).round();
    }
    if !buttons.is_empty() {
        at += (font * 2.5).round();
    }
    at += (c.padding * 0.7).round() + b;
    Card { id: n.id, all: Rect::new(0.0, y, w, (at - y).ceil()), summary, app, body, progress, buttons }
}

fn from(n: &Note, c: &Config) -> String {
    let muted = if n.is_muted(&c.notifications) { t!("muted") } else { "" };
    [&n.app, muted, &n.time].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ")
}

/// The new ones below each other, and how high that is.
pub fn stack(notes: &[&Note], c: &Config, fonts: &mut Fonts, scale: f32) -> (Vec<Card>, f32) {
    let gap = (c.padding * 0.7).round();
    let mut y = 0.0;
    let place = |n: &&Note| {
        let card = card(n, y, c.notifications.width, NEW, c, fonts, scale);
        y += card.all.h + gap;
        card
    };
    let cards = notes.iter().map(place).collect();
    (cards, (y - gap).max(1.0))
}

pub struct List {
    pub cards: Vec<Card>,
    pub height: f32,
    quiet: Rect,
    clear: Rect,
}

/// What the pointer is on, in the list.
#[derive(PartialEq, Debug)]
pub enum Hit {
    Note(u32),
    Button(u32, String),
    Quiet,
    Clear,
}

const QUIET: &str = "do not disturb";
const CLEAR: &str = "clear";

/// The list from the note `top` on, the newest first, as far as `most` px go.
pub fn list(notes: &Notes, top: usize, most: f32, c: &Config, fonts: &mut Fonts, scale: f32) -> List {
    let (b, w, font) = (c.border.ceil(), c.notifications.width, c.font_size);
    let head = (font * 2.2).round();
    let mut right = w - b;
    let mut button = |text: &str, more: f32| {
        let wide = (fonts.width(text, font, scale) + 2.0 * c.padding).ceil() + more;
        right -= wide;
        Rect::new(right, b, wide, head)
    };
    let clear = button(CLEAR, 0.0);
    let quiet = button(QUIET, mark(font) + (c.padding / 2.0).round());
    let mut y = b + head;
    let mut cards = Vec::new();
    for n in notes.all.iter().rev().skip(top) {
        let card = card(n, y, w, LISTED, c, fonts, scale);
        if y + card.all.h > most && !cards.is_empty() {
            break;
        }
        y += card.all.h;
        cards.push(card);
    }
    if cards.is_empty() {
        y += head;
    }
    List { cards, height: y + b, quiet, clear }
}

fn mark(font: f32) -> f32 {
    (font * 0.6).round()
}

pub fn hit(cards: &[Card], p: (f32, f32)) -> Option<Hit> {
    let c = cards.iter().find(|c| c.all.has(p))?;
    let button = c.buttons.iter().find(|b| b.0.has(p));
    Some(button.map_or(Hit::Note(c.id), |b| Hit::Button(c.id, b.1.clone())))
}

impl List {
    pub fn hit(&self, p: (f32, f32)) -> Option<Hit> {
        match p {
            p if self.quiet.has(p) => Some(Hit::Quiet),
            p if self.clear.has(p) => Some(Hit::Clear),
            p => hit(&self.cards, p),
        }
    }
}

fn draw_card(p: &mut Paper, n: &Note, card: &Card, c: &Config, uwc: Rgba, on: Option<(f32, f32)>) {
    let color = |n| c.colors.get(n, uwc);
    let font = c.font_size;
    p.text(&n.summary, card.summary, font, color(Color::Text));
    p.text(&from(n, c), card.app, font, color(Color::Dim));
    for (r, line) in &card.body {
        p.text(line, *r, font, color(Color::Text));
    }
    if let Some(v) = n.progress {
        let r = card.progress;
        p.fill(Rect { w: (r.w * v).round(), ..r }, color(Color::Accent));
        p.outline(r, 1.0, color(Color::Dim));
    }
    for (r, _, label) in &card.buttons {
        let on = on.is_some_and(|at| r.has(at));
        if on {
            p.fill(*r, color(Color::Accent));
        }
        p.outline(*r, 1.0, color(Color::Dim));
        let look = if on { c.colors.on(Color::Accent, uwc) } else { color(Color::Text) };
        p.text(label, Rect::new(r.x + c.padding, r.y, r.w - 2.0 * c.padding, r.h), font, look);
    }
}

pub fn draw_stack(p: &mut Paper, notes: &[&Note], c: &Config, uwc: Rgba, on: Option<(f32, f32)>) {
    let scale = p.scale();
    let (cards, _) = stack(notes, c, p.fonts, scale);
    for (n, card) in notes.iter().zip(&cards) {
        p.fill(card.all, c.colors.get(Color::Background, uwc));
        let edge = if n.urgent { Color::Urgent } else { Color::Line };
        p.outline(card.all, if n.urgent { c.border.max(1.0) } else { c.border }, c.colors.get(edge, uwc));
        draw_card(p, n, card, c, uwc, on);
    }
}

pub fn draw_list(
    p: &mut Paper,
    notes: &Notes,
    l: &List,
    at: Option<u32>,
    c: &Config,
    uwc: Rgba,
    size: Rect,
    on: Option<(f32, f32)>,
) {
    let color = |n| c.colors.get(n, uwc);
    let (font, pad, b) = (c.font_size, c.padding, c.border.ceil());
    p.fill(size, color(Color::Background));
    for r in [l.quiet, l.clear] {
        if on.is_some_and(|at| r.has(at)) {
            p.fill(r, color(Color::Line));
        }
    }
    p.text(t!("Notifications"), Rect::new(b + pad, b, l.quiet.x - b - pad, l.quiet.h), font, color(Color::Text));
    p.text(CLEAR, Rect::new(l.clear.x + pad, l.clear.y, l.clear.w - pad, l.clear.h), font, color(Color::Dim));
    let (q, m) = (l.quiet, mark(font));
    let square = Rect::new(q.x + pad, q.y + ((q.h - m) / 2.0).round(), m, m);
    if notes.is_quiet() {
        p.fill(square, color(Color::Accent));
    }
    p.outline(square, 1.0, color(if notes.is_quiet() { Color::Accent } else { Color::Dim }));
    let word = square.x + m + (pad / 2.0).round();
    p.text(
        QUIET,
        Rect::new(word, q.y, q.x + q.w - word, q.h),
        font,
        color(if notes.is_quiet() { Color::Text } else { Color::Dim }),
    );
    for card in &l.cards {
        let Some(n) = notes.all.iter().find(|n| n.id == card.id) else { continue };
        let inside = Rect::new(b, card.all.y, size.w - 2.0 * b, card.all.h);
        if at == Some(n.id) {
            p.fill(inside, color(Color::Line));
        }
        if n.urgent {
            p.fill(Rect { w: 3.0, ..inside }, color(Color::Urgent));
        }
        p.fill(Rect { h: c.border, ..inside }, color(Color::Line));
        draw_card(p, n, card, c, uwc, on);
    }
    if l.cards.is_empty() {
        let r = Rect::new(b + pad, b + l.quiet.h, size.w - 2.0 * (b + pad), l.quiet.h);
        p.text(t!("nothing missed"), r, font, color(Color::Dim));
    }
    p.outline(size, c.border, color(Color::Line));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u32) -> Note {
        Note::new(id, "app", &format!("Note {id}"), "Some text", Vec::new(), &HashMap::new(), -1)
    }

    #[test]
    fn text_is_only_text() {
        assert_eq!(
            plain("<b>Hi</b> <a href=\"x\">there</a> &amp; &lt;b&gt;<br/>a < b > c & d"),
            "Hi there & <b>\na < b > c & d"
        );
        let long = Instant::now();
        assert_eq!(plain(&"<".repeat(4_000_000)).len(), LONGEST);
        assert!(long.elapsed() < Duration::from_secs(2), "{:?}", long.elapsed());
        assert_eq!((plain("<3 & é<"), line("a\nb\t\r c")), ("<3 & é<".into(), "a b  c".into()));
        let hints = HashMap::from([
            ("urgency", OwnedValue::from(2u8)),
            ("value", OwnedValue::from(250i32)),
            ("transient", OwnedValue::from(true)),
        ]);
        let actions = ["default", "Open", "reply", "Reply", "odd"].map(String::from).to_vec();
        let n = Note::new(1, "a", "s", "", actions, &hints, 0);
        assert!(n.urgent && n.transient && !n.resident && n.has_default());
        assert_eq!((n.progress, n.buttons().count(), n.wants), (Some(1.0), 1, Some(Duration::ZERO)));
    }

    #[test]
    fn they_come_and_go() {
        let c = Config::default().notifications;
        let (mut all, now) = (Notes::default(), Instant::now());
        for id in 1..=3 {
            assert_eq!(all.add(note(id), now, &c), []);
        }
        let ids = |v: Vec<&Note>| v.iter().map(|n| n.id).collect::<Vec<_>>();
        assert_eq!((ids(all.showing(2)), all.missed(&c)), (vec![3, 2], 0));
        let tagged = |id, transient| Note { tag: "t".into(), transient, ..note(id) };
        all.add(tagged(4, false), now, &c);
        assert_eq!(all.add(tagged(5, true), now, &c), [(4, Why::Closed)]);
        assert_eq!(all.add(tagged(5, true), now, &c), [], "the same one again");
        let later = now + c.timeout;
        assert_eq!(all.expire(later, true), [], "the pointer is on them");
        assert_eq!(all.expire(later + Duration::from_secs(3), false), [(5, Why::Expired)]);
        assert_eq!((all.missed(&c), all.next()), (3, None));
        all.quiet = true;
        all.add(note(6), now, &c);
        all.add(Note { urgent: true, ..note(7) }, now, &c);
        assert_eq!((ids(all.showing(9)), all.missed(&c)), (vec![7], 4));
        assert_eq!(all.add(tagged(8, true), now, &c), [(8, Why::Expired)]);
        for id in 10..100 {
            all.add(note(id), now, &c);
        }
        assert_eq!(all.all.len(), c.history);
    }

    #[test]
    fn some_programs_are_silent() {
        let mut c = Config::default().notifications;
        c.mute = vec!["APP".into(), String::new()];
        let mut all = Notes::default();
        all.add(note(1), Instant::now(), &c);
        all.add(Note { urgent: true, ..note(2) }, Instant::now(), &c);
        all.add(Note { app: "other".into(), ..note(3) }, Instant::now(), &c);
        all.add(Note { app: String::new(), ..note(4) }, Instant::now(), &c);
        assert_eq!(all.showing(9).iter().map(|n| n.id).collect::<Vec<_>>(), [4, 3]);
        assert_eq!((all.all.len(), all.missed(&c)), (4, 0), "they are in the list, and that is all");
    }

    #[test]
    fn nothing_shows_for_good() {
        let c = Config::default().notifications;
        let long = |wants, urgent| Note { wants, urgent, ..note(1) }.how_long(&c);
        assert_eq!((long(None, false), long(None, true)), (c.timeout, c.urgent_timeout));
        assert_eq!(long(Some(Duration::ZERO), false), c.urgent_timeout);
        assert_eq!(long(Some(Duration::from_secs(9999)), false), c.urgent_timeout);
        assert_eq!(long(Some(Duration::from_secs(1)), false), Duration::from_secs(1));
    }

    #[test]
    fn where_everything_is() {
        let (c, mut fonts) = (Config::default(), Fonts::new());
        let mut notes = Notes::default();
        let now = Instant::now();
        let long = Note { body: "many words ".repeat(100), actions: vec![("ok".into(), "OK".into())], ..note(1) };
        notes.add(long, now, &c.notifications);
        notes.add(note(2), now, &c.notifications);
        let (cards, h) = stack(&notes.showing(9), &c, &mut fonts, 1.0);
        assert!(
            cards[1].all.h > cards[0].all.h && cards[1].all.y > cards[0].all.h && h == cards[1].all.y + cards[1].all.h
        );
        let b = cards[1].buttons[0].0;
        assert_eq!(hit(&cards, (b.x + 1.0, b.y + 1.0)), Some(Hit::Button(1, "ok".into())));
        assert_eq!((hit(&cards, (5.0, 5.0)), hit(&cards, (5.0, cards[0].all.h + 1.0))), (Some(Hit::Note(2)), None));
        let l = list(&notes, 0, 9999.0, &c, &mut fonts, 1.0);
        assert_eq!(l.cards.len(), 2);
        assert_eq!(
            (l.hit((l.clear.x + 1.0, 5.0)), l.hit((l.quiet.x + 1.0, 5.0))),
            (Some(Hit::Clear), Some(Hit::Quiet))
        );
        assert_eq!(list(&notes, 0, 10.0, &c, &mut fonts, 1.0).cards.len(), 1, "always one");
        assert_eq!(list(&notes, 1, 9999.0, &c, &mut fonts, 1.0).cards[0].id, 1);
    }
}
