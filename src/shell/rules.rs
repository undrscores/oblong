//! The list of rules for the windows of a program, which are written into uwc's config: which program, and then what is
//! so for it.

use super::*;
use crate::edit;
use crate::rules;

#[derive(Default)]
pub struct Rules {
    /// uwc's config, and what is in it.
    file: Option<PathBuf>,
    pub text: String,
}

impl Rules {
    pub fn is(&mut self, file: Option<&PathBuf>) {
        self.file = file.cloned();
        self.text = file.and_then(|f| crate::config::read_text(f).ok().flatten()).unwrap_or_default();
    }
}

impl Shell {
    /// The programs with a window, that with the focus first, each with the title of one.
    pub(super) fn programs(&self) -> Vec<(String, String)> {
        let mut all: Vec<(String, String)> = Vec::new();
        let mut windows: Vec<_> = self.state.windows.iter().filter(|w| !w.app_id.is_empty()).collect();
        windows.sort_by_key(|w| !w.focused);
        for w in windows {
            if !all.iter().any(|a| a.0 == w.app_id) {
                all.push((w.app_id.clone(), w.name()));
            }
        }
        all
    }

    /// `value`: as it is written there; None: it is not set any more. `or`: what to say meanwhile, where the config is
    /// not for us to change. The error is for the list.
    pub(super) fn set_rule(&mut self, app: &str, name: &str, value: Option<&str>, or: &str) -> Result<(), String> {
        let new = rules::set(&self.rules.text, app, name, value)?;
        let done = self.rules.file.as_ref().ok_or(t!("uwc has no config file").to_string()).and_then(|file| {
            // (Somebody may have changed it since it was read.)
            let was = crate::config::read_text(file)?.unwrap_or_default();
            let new = rules::set(&was, app, name, value)?;
            let checker = crate::uwc::program_of(&self.uwc);
            edit::write(file, &new, |f| crate::settings::check(&checker, f)).map_err(|w| w.what)?;
            Ok(new)
        });
        match done {
            Ok(now) => {
                self.rules.text = now;
                self.uwc.send("reload");
                Ok(())
            }
            Err(e) => {
                let value = value.unwrap_or(or);
                if value.is_empty() {
                    return Err(e);
                }
                self.uwc.send(&format!("rule {{ match app-id={}; open {{ {name} {value}; }}; }}", edit::quoted(app)));
                self.rules.text = new;
                Err(t!("{}. It is like this only for now", e))
            }
        }
    }
}
