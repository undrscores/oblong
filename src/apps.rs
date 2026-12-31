//! The applications: `.desktop` files, which of them fit what is typed, and how each is started.
//! (https://specifications.freedesktop.org/desktop-entry-spec)

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, PartialEq, Debug, Default)]
pub struct App {
    /// The name of its file, which is how it is remembered.
    pub id: String,
    pub name: String,
    /// What it is ("Web Browser").
    pub about: String,
    pub keywords: String,
    pub exec: String,
    pub terminal: bool,
    /// The directory it is started in.
    pub path: Option<String>,
    /// Of a session: what it is called in `XDG_CURRENT_DESKTOP`.
    pub desktops: String,
}

pub fn dir(variable: &str, home: &str) -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set(variable).or_else(|| Some(set("HOME")?.join(home)))
}

pub fn all() -> Vec<App> {
    in_dirs("applications")
}

/// Where programs put what comes with them, yours first.
pub fn data_dirs() -> Vec<PathBuf> {
    let data = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty());
    let data = data.unwrap_or("/usr/local/share:/usr/share".into());
    dir("XDG_DATA_HOME", ".local/share").into_iter().chain(data.split(':').map(PathBuf::from)).collect()
}

/// All of them in the directories of this name, by name. A file hides those of the same name in the directories after it.
pub fn in_dirs(kind: &str) -> Vec<App> {
    let language =
        ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|v| !v.is_empty()));
    let (mut seen, mut apps) = (HashSet::new(), Vec::new());
    for d in data_dirs() {
        let root = d.join(kind);
        let mut files = Vec::new();
        find(&root, 0, &mut files);
        for f in files {
            let id = f.strip_prefix(&root).unwrap_or(&f).to_string_lossy().replace('/', "-");
            if seen.contains(&id) {
                continue;
            }
            if let Ok(text) = std::fs::read(&f) {
                apps.extend(parse(&id, &String::from_utf8_lossy(&text), language.as_deref().unwrap_or("")));
                seen.insert(id);
            }
        }
    }
    apps.sort_by_cached_key(|a| a.name.to_lowercase());
    apps
}

fn find(dir: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()) {
        if f.extension().is_some_and(|e| e == "desktop") {
            files.push(f);
        } else if depth < 4 && f.is_dir() {
            find(&f, depth + 1, files);
        }
    }
}

/// None: it is not for a menu, or not for here.
fn parse(id: &str, text: &str, language: &str) -> Option<App> {
    let lines = text.lines().map(str::trim).skip_while(|l| *l != "[Desktop Entry]").skip(1);
    let entries: HashMap<&str, &str> = lines
        .take_while(|l| !l.starts_with('['))
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim_end(), v.trim_start()))
        .collect();
    let get = |key: &str| entries.get(key).map(|v| unescape(v)).unwrap_or_default();
    // nl_NL.UTF-8: `Name[nl_NL]`, or `Name[nl]`.
    let country = language.split(['.', '@']).next().unwrap_or("");
    let short = country.split('_').next().unwrap_or("");
    let local = |key: &str| {
        let own =
            [country, short].iter().filter(|l| !l.is_empty()).find_map(|l| entries.get(format!("{key}[{l}]").as_str()));
        own.map_or_else(|| get(key), |v| unescape(v))
    };
    let yes = |key: &str| get(key) == "true";
    let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or("uwc".into());
    let here = |key: &str| get(key).split(';').any(|d| !d.is_empty() && desktops.split(':').any(|c| c == d));
    let there = |program: &str| program.is_empty() || in_path(program);
    let app = App {
        id: id.into(),
        name: local("Name"),
        about: local("GenericName"),
        // (Its English names too: they are what one finds on the web.)
        keywords: [local("Keywords"), local("Comment"), get("Name"), get("Keywords")].join(";").to_lowercase(),
        exec: get("Exec"),
        terminal: yes("Terminal"),
        path: Some(get("Path")).filter(|p| !p.is_empty()),
        desktops: get("DesktopNames"),
    };
    let shown = !yes("NoDisplay") && !yes("Hidden") && !here("NotShowIn");
    let shown = shown && (!entries.contains_key("OnlyShowIn") || here("OnlyShowIn")) && there(&get("TryExec"));
    (get("Type") == "Application" && shown && !app.name.is_empty() && !app.exec.is_empty()).then_some(app)
}

fn unescape(v: &str) -> String {
    let (mut out, mut chars) = (String::new(), v.chars());
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, true) => match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                // Not one of its own: for whoever reads the value next.
                Some(c) => out.extend(['\\', c]),
                None => (),
            },
            _ => out.push(c),
        }
    }
    out
}

pub fn in_path(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let runs = |p: PathBuf| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if program.contains('/') {
        return runs(program.into());
    }
    std::env::var_os("PATH").is_some_and(|all| std::env::split_paths(&all).any(|d| runs(d.join(program))))
}

impl App {
    /// The program and its arguments, without the files that it could open.
    pub fn command(&self) -> Vec<String> {
        let (mut words, mut word, mut quoted) = (Vec::new(), None::<String>, false);
        let mut chars = self.exec.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    quoted = !quoted;
                    word.get_or_insert_default();
                }
                '\\' if quoted => word.get_or_insert_default().extend(chars.next()),
                ' ' | '\t' if !quoted => words.extend(word.take()),
                '%' => match chars.next() {
                    Some('%') => word.get_or_insert_default().push('%'),
                    Some('c') => word.get_or_insert_default().push_str(&self.name),
                    _ => (), // files, addresses, an icon
                },
                c => word.get_or_insert_default().push(c),
            }
        }
        words.extend(word);
        words
    }

    /// How well it fits what is typed, in small letters. Every word has to be somewhere.
    fn fits(&self, typed: &str) -> Option<f64> {
        let (name, about) = (self.name.to_lowercase(), self.about.to_lowercase());
        let program =
            self.command().first().and_then(|p| p.rsplit('/').next().map(str::to_lowercase)).unwrap_or_default();
        let starts = |text: &str, w: &str| text.split(|c: char| !c.is_alphanumeric()).any(|t| t.starts_with(w));
        let mut sum = 0.0;
        for w in typed.split_whitespace() {
            sum += match w {
                w if name == w => 120.0,
                w if name.starts_with(w) => 100.0,
                w if starts(&name, w) => 80.0,
                w if program.starts_with(w) => 70.0,
                w if name.contains(w) => 60.0,
                w if starts(&about, w) => 45.0,
                w if starts(&self.keywords, w) => 35.0,
                w if initials(&name).starts_with(w) => 30.0,
                w if spread(&name, w) => 10.0,
                _ => return None,
            };
        }
        // Of two that fit as well, the shorter name.
        Some(sum - name.chars().count() as f64 / 100.0)
    }
}

/// What starts the windows with this app-id: the file of that name, or else the program.
pub fn of_window<'a>(all: &'a [App], app_id: &str) -> Option<&'a App> {
    let small = |s: &str| s.to_lowercase();
    let id = small(app_id);
    let file = |a: &&App| small(a.id.trim_end_matches(".desktop")) == id;
    let last = |a: &&App| small(a.id.trim_end_matches(".desktop")).rsplit('.').next() == Some(&id);
    let runs = |a: &&App| a.command().first().and_then(|p| p.rsplit('/').next().map(small)).as_ref() == Some(&id);
    all.iter().find(file).or_else(|| all.iter().find(last)).or_else(|| all.iter().find(runs))
}

fn initials(name: &str) -> String {
    name.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).collect()
}

/// All letters of `w` in this order, with others between them, from the first letter on.
fn spread(name: &str, w: &str) -> bool {
    let mut rest = name.chars();
    w.chars().count() > 1 && name.chars().next() == w.chars().next() && w.chars().all(|c| rest.any(|n| n == c))
}

/// How often everything was started, and when last: `~/.local/state/oblong/launched`.
#[derive(Default)]
pub struct Used {
    file: Option<PathBuf>,
    apps: HashMap<String, (f64, u64)>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Used {
    pub fn read() -> Self {
        let file = dir("XDG_STATE_HOME", ".local/state").map(|d| d.join("oblong/launched"));
        let text = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let line = |l: &str| {
            let mut w = l.splitn(3, ' ');
            let (times, last) = (w.next()?.parse().ok()?, w.next()?.parse().ok()?);
            Some((w.next()?.to_owned(), (times, last)))
        };
        Self { file, apps: text.lines().filter_map(line).collect() }
    }

    /// It is worth half as much after a month.
    pub fn worth(&self, id: &str) -> f64 {
        let Some((times, last)) = self.apps.get(id) else { return 0.0 };
        times * 0.5f64.powf(now().saturating_sub(*last) as f64 / (30.0 * 86400.0))
    }

    pub fn started(&mut self, id: &str) {
        let worth = self.worth(id) + 1.0;
        self.apps.insert(id.into(), (worth, now()));
        let Some(file) = &self.file else { return };
        let text: String = self.apps.iter().map(|(id, (n, last))| format!("{n:.3} {last} {id}\n")).collect();
        write(file, &text);
    }
}

/// Something to remember. A new file takes the place of the old one: there is never half of one.
pub fn write(file: &Path, text: &str) {
    let new = file.with_extension("new");
    let done = file.parent().map_or(Ok(()), std::fs::create_dir_all);
    if let Err(e) = done.and_then(|()| std::fs::write(&new, text)).and_then(|()| std::fs::rename(&new, file)) {
        eprintln!("oblong: {}: {e}", file.display());
    }
}

/// Those that fit, the best first: what is typed counts most, and then what is used most.
pub fn search(apps: &[App], used: &Used, typed: &str) -> Vec<usize> {
    let typed = typed.to_lowercase();
    let score = |a: &App| a.fits(&typed).map(|s| s + 15.0 * (1.0 + used.worth(&a.id)).ln());
    let mut found: Vec<_> = apps.iter().enumerate().filter_map(|(i, a)| Some((i, score(a)?))).collect();
    if typed.trim().is_empty() {
        found.iter_mut().for_each(|f| f.1 = used.worth(&apps[f.0].id));
    }
    found.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    found.into_iter().map(|f| f.0).collect()
}

/// What programs without a window of their own run in, with what comes before their command.
pub fn terminal(wanted: &str) -> Option<Vec<String>> {
    let mut words: Vec<String> =
        if wanted == "auto" { Vec::new() } else { wanted.split_whitespace().map(Into::into).collect() };
    if words.is_empty() {
        let own = std::env::var("TERMINAL").ok().filter(|t| !t.is_empty() && in_path(t));
        let known = ["xdg-terminal-exec", "foot", "kitty", "alacritty", "ghostty", "wezterm", "konsole", "xterm"];
        words = vec![own.or_else(|| known.iter().find(|t| in_path(t)).map(ToString::to_string))?];
    }
    // The rest take the command as it is.
    if let Some("alacritty" | "ghostty" | "konsole" | "xterm") = words[0].rsplit('/').next() {
        words.push("-e".into());
    } else if words[0].ends_with("wezterm") && words.len() == 1 {
        words.extend(["start".into(), "--".into()]);
    }
    Some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, more: &str) -> App {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={}\n{more}", name.to_lowercase());
        parse(&format!("{name}.desktop"), &text, "nl_NL.UTF-8").unwrap()
    }

    #[test]
    fn reads_a_file() {
        let a = app(
            "Files",
            "Name[nl]=Bestanden\nGenericName=File Manager\n# no\nTerminal=true\n[Desktop Action x]\nName=No",
        );
        assert_eq!((a.name.as_str(), a.about.as_str(), a.terminal), ("Bestanden", "File Manager", true));
        assert!(a.fits("files").is_some(), "by its English name too");
        let no = |more: &str| {
            parse("a", &format!("[Desktop Entry]\nType=Application\nName=A\nExec=a\n{more}"), "").is_none()
        };
        assert!(no("NoDisplay=true") && no("Hidden=true") && no("OnlyShowIn=GNOME;") && no("TryExec=/no/such"));
        assert!(!no("OnlyShowIn=uwc;GNOME;") && !no("NotShowIn=KDE;") && no("Type=Link"));
    }

    #[test]
    fn makes_a_command() {
        let c = |exec: &str| App { exec: unescape(exec), name: "My App".into(), ..Default::default() }.command();
        assert_eq!(c("firefox --name firefox %U"), ["firefox", "--name", "firefox"]);
        assert_eq!(
            c(r#""/opt/a b/run" --title %c "it's 100%%" "" --x=%f"#),
            ["/opt/a b/run", "--title", "My App", "it's 100%", "", "--x="]
        );
        assert_eq!(c(r#"sh -c "echo \\"\\$HOME\\"""#), ["sh", "-c", "echo \"$HOME\""]);
    }

    #[test]
    fn finds_what_is_meant() {
        let apps = [
            app("Firefox", "GenericName=Web Browser"),
            app("File Roller", "Keywords=zip;archive;"),
            app("Visual Studio Code", ""),
            app("Discord", ""),
            app("Steam", "Comment=Play games"),
        ];
        let find = |typed: &str, used: &Used| {
            search(&apps, used, typed).into_iter().map(|i| apps[i].name.as_str()).collect::<Vec<_>>()
        };
        let mut used = Used::default();
        assert_eq!(find("fi", &used), ["Firefox", "File Roller"]);
        assert_eq!((find("browser", &used), find("ZIP", &used)), (vec!["Firefox"], vec!["File Roller"]));
        assert_eq!(
            (find("vsc", &used), find("code studio", &used)),
            (vec!["Visual Studio Code"], vec!["Visual Studio Code"])
        );
        assert_eq!(
            (find("dscrd", &used), find("games", &used), find("xyz", &used)),
            (vec!["Discord"], vec!["Steam"], vec![])
        );
        for _ in 0..3 {
            used.started("File Roller.desktop");
        }
        assert_eq!(find("fi", &used)[0], "File Roller", "it is used more");
        assert_eq!((find("", &used)[0], find("", &used).len()), ("File Roller", 5));
        assert_eq!(find("firefox", &used), ["Firefox"]);
    }
}
