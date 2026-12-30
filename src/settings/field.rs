//! A line to type in, with a place in it.

use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym, Modifiers};

#[derive(Default, Clone, PartialEq, Debug)]
pub struct Field {
    pub text: String,
    /// In bytes.
    pub at: usize,
}

impl Field {
    pub fn new(text: String) -> Self {
        Self { at: text.len(), text }
    }

    fn left(&self) -> usize {
        self.text[..self.at].char_indices().next_back().map_or(0, |c| c.0)
    }

    fn right(&self) -> usize {
        self.at + self.text[self.at..].chars().next().map_or(0, char::len_utf8)
    }

    fn word(&self) -> usize {
        self.text[..self.at].trim_end().rfind(' ').map_or(0, |i| i + 1)
    }

    /// Whether it changed something, or the place.
    pub fn key(&mut self, e: &KeyEvent, held: Modifiers) -> bool {
        let was = self.clone();
        let cut = |s: &mut Self, from: usize| {
            s.text.replace_range(from..s.at, "");
            s.at = from;
        };
        match e.keysym {
            Keysym::BackSpace if held.ctrl => cut(self, self.word()),
            Keysym::w if held.ctrl => cut(self, self.word()),
            Keysym::u if held.ctrl => cut(self, 0),
            Keysym::BackSpace => cut(self, self.left()),
            Keysym::Delete | Keysym::KP_Delete => drop(self.text.drain(self.at..self.right())),
            Keysym::Left | Keysym::KP_Left if held.ctrl => self.at = self.word(),
            Keysym::Left | Keysym::KP_Left => self.at = self.left(),
            Keysym::Right | Keysym::KP_Right => self.at = self.right(),
            Keysym::Home | Keysym::KP_Home => self.at = 0,
            Keysym::End | Keysym::KP_End => self.at = self.text.len(),
            _ if held.ctrl || held.alt || held.logo => (),
            _ => {
                let new = e.utf8.as_deref().unwrap_or("");
                if !new.contains(char::is_control) && self.text.len() < 1000 {
                    self.text.insert_str(self.at, new);
                    self.at += new.len();
                }
            }
        }
        *self != was
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing() {
        let mut f = Field::new("héllo wörld".into());
        let mut press = |keysym, text: &str, ctrl| {
            let e = KeyEvent { time: 0, raw_code: 0, keysym, utf8: Some(text.into()) };
            f.key(&e, Modifiers { ctrl, ..Default::default() });
            (f.text.clone(), f.at)
        };
        assert_eq!(press(Keysym::w, "", true), ("héllo ".into(), 7));
        assert_eq!(press(Keysym::Left, "", false).1, 6);
        assert_eq!(press(Keysym::BackSpace, "", false).0, "héll ");
        assert_eq!(press(Keysym::Home, "", false).1, 0);
        press(Keysym::Right, "", false);
        assert_eq!(press(Keysym::Delete, "", false), ("hll ".into(), 1));
        assert_eq!(press(Keysym::a, "ä", false), ("häll ".into(), 3));
        assert_eq!(press(Keysym::u, "", true), ("ll ".into(), 0));
        assert_eq!(press(Keysym::BackSpace, "", false), ("ll ".into(), 0));
    }
}
