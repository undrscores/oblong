//! The keys that do the same in every panel: who knows one of them knows them all.

use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    /// Away with it, or back out of what it asks.
    Close,
    /// Do what the chosen one is for.
    Choose,
    Next,
    Previous,
    Left,
    Right,
    First,
    Last,
    /// As many as show.
    Down,
    Up,
    /// Take the chosen one away.
    Remove,
}

/// `typing`: letters are text there, and mean this only with Ctrl.
pub fn key(k: Keysym, held: Modifiers, typing: bool) -> Option<Key> {
    let letter = if typing { held.ctrl } else { !held.ctrl && !held.alt && !held.logo };
    Some(match k {
        Keysym::Escape => Key::Close,
        Keysym::Return | Keysym::KP_Enter => Key::Choose,
        Keysym::Tab if held.shift => Key::Previous,
        Keysym::Down | Keysym::KP_Down | Keysym::Tab => Key::Next,
        Keysym::Up | Keysym::KP_Up | Keysym::ISO_Left_Tab => Key::Previous,
        Keysym::Page_Down | Keysym::KP_Page_Down => Key::Down,
        Keysym::Page_Up | Keysym::KP_Page_Up => Key::Up,
        Keysym::j if letter => Key::Next,
        Keysym::k if letter => Key::Previous,
        // (In a shell these are for what is typed: where text is, n and p do it too, and c and g end it.)
        Keysym::n if typing && letter => Key::Next,
        Keysym::p if typing && letter => Key::Previous,
        Keysym::c | Keysym::g if typing && letter => Key::Close,
        Keysym::Home | Keysym::KP_Home => Key::First,
        Keysym::End | Keysym::KP_End => Key::Last,
        Keysym::Delete | Keysym::KP_Delete => Key::Remove,
        _ if typing => return None,
        Keysym::space => Key::Choose,
        Keysym::Left | Keysym::KP_Left => Key::Left,
        Keysym::Right | Keysym::KP_Right => Key::Right,
        Keysym::h if letter => Key::Left,
        Keysym::l if letter => Key::Right,
        Keysym::x if letter => Key::Remove,
        _ => return None,
    })
}

/// Whether holding this key does it again and again. What decides or takes away happens once: a switch would go on and off,
/// and the second thing would go away with the first.
pub fn repeats(k: Keysym) -> bool {
    !matches!(
        k,
        Keysym::Return
            | Keysym::KP_Enter
            | Keysym::Escape
            | Keysym::space
            | Keysym::Delete
            | Keysym::KP_Delete
            | Keysym::Menu
    )
}

/// The place in a list of `n` after this key, around its ends.
pub fn step(at: usize, n: usize, k: Key) -> Option<usize> {
    let last = n.saturating_sub(1);
    Some(match k {
        Key::Next if at >= last => 0,
        Key::Next => at + 1,
        Key::Previous if at == 0 => last,
        Key::Previous => at - 1,
        Key::First => 0,
        Key::Last => last,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_text_where_there_is_text() {
        let (none, ctrl) = (Modifiers::default(), Modifiers { ctrl: true, ..Default::default() });
        let shift = Modifiers { shift: true, ..Default::default() };
        assert_eq!((key(Keysym::j, none, false), key(Keysym::j, none, true)), (Some(Key::Next), None));
        assert_eq!((key(Keysym::j, ctrl, false), key(Keysym::j, ctrl, true)), (None, Some(Key::Next)));
        assert_eq!((key(Keysym::space, none, true), key(Keysym::x, none, true)), (None, None));
        assert_eq!((key(Keysym::ISO_Left_Tab, shift, true), key(Keysym::Tab, shift, true)), {
            (Some(Key::Previous), Some(Key::Previous))
        });
        assert_eq!((step(2, 3, Key::Next), step(0, 3, Key::Previous), step(0, 0, Key::Next)), {
            (Some(0), Some(2), Some(0))
        });
    }
}
