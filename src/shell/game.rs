//! Game mode: nothing in the way of a game. Do not disturb, no bar, the fast power profile, the wallpaper stays; by
//! itself while a game fills the screen, or by hand. What it changes it only holds: your own settings are under it, and
//! show again when it ends, also when oblong did not get to say so.

use super::*;

#[derive(Default)]
pub struct Game {
    /// What was said by hand; None: as the windows say.
    pub(super) by_hand: Option<bool>,
    pub(super) on: bool,
    /// It keeps the bar away. (Not any more once somebody asks for that.)
    pub(super) hides_bar: bool,
}

/// A window of one of these programs fills a screen, and is to be seen.
fn playing(s: &State, games: &[String]) -> bool {
    let mut full = s.windows.iter().filter(|w| w.fullscreen && !w.hidden());
    full.any(|w| {
        let there = w.pinned || s.monitor(&w.monitor).is_some_and(|m| m.shown() & w.tags != 0);
        there && games.iter().any(|g| idle::fits(g, &w.app_id))
    })
}

impl Shell {
    pub(super) fn set_game(&mut self, on: Option<bool>) {
        let on = on.unwrap_or(!self.game.on);
        self.game.by_hand = Some(on);
        self.tell(if on { t!("Game mode is on") } else { t!("Game mode is off") }.into(), None);
    }

    pub(super) fn turn_game(&mut self) {
        let c = &self.config.game;
        let there = playing(&self.state, &c.auto);
        // Off by hand is for this game, not for the next one.
        self.game.by_hand.take_if(|on| !*on && !there);
        let on = self.game.by_hand.unwrap_or(there);
        if on == self.game.on {
            return;
        }
        self.game.on = on;
        self.game.hides_bar = on && c.hide_bar;
        self.notices.notes.held = on && c.quiet;
        if let Some(p) = &self.profiles.it {
            p.hold(on && c.performance);
        }
        self.dirty(Kind::Inbox);
        self.dirty(Kind::Controls);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_fills_the_screen() {
        let with = |window: &str| {
            let state = format!(
                r#"{{"monitors": [{{"name": "A", "tags": [{{"n": 1, "active": true}}, {{"n": 2}}]}}],
                    "windows": [{{"monitor": "A", {window}}}]}}"#
            );
            playing(&serde_json::from_str(&state).unwrap(), &Config::default().game.auto)
        };
        assert!(with(r#""app_id": "steam_app_570", "tags": 1, "fullscreen": true"#));
        assert!(with(r#""app_id": "Game.exe", "tags": 1, "fullscreen": true"#));
        assert!(!with(r#""app_id": "steam_app_570", "tags": 1, "fullscreen": false"#));
        assert!(!with(r#""app_id": "steam_app_570", "tags": 2, "fullscreen": true"#), "on a tag that does not show");
        assert!(!with(r#""app_id": "firefox", "tags": 1, "fullscreen": true"#), "a film");
    }
}
