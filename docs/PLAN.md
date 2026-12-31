# What oblong is

The desktop shell for [uwc](https://github.com/undrscores/uwc), and only for uwc: what a compositor leaves out, in one
program. It is made to be tinkered with, and looks good untouched.

## Rules

1. **Rectangles and text.** No rounded corners, shadows, blur, gradients, icon fonts or animations, and no options for
   them: that is its face.
2. **Kind to an OLED monitor**, which remembers what does not move. Black by default, because those pixels are off. Only the
   bar stays on the screen, and what is in it moves about by a few px; Mod+B hides it. All else comes when it is asked for
   and goes by itself.
3. **Everything can be changed** in `~/.config/oblong/config.kdl`, written like uwc's config and read again when it is
   saved: colors, font, sizes, what is where, and parts of your own. It works without one. A mistake in it says where it
   is, and what was there before stays.
4. **Other programs are left alone.** It never writes their files, and changes nothing by itself. (Only what you change
   in the settings window goes into uwc's config.)
5. **The system's font, and few dependencies.** It talks to PipeWire, D-Bus and PAM itself instead of calling programs.
6. **It sleeps** while nothing changes.

## What there is, and what comes

| | | |
|---|---|---|
| 1 | **Bar**: tags, title, clock, a small map, zoom, layout, keyboard, and your own commands; always there, or only while Mod is held, at the edge of the screen and after a tag switch | done |
| | **Canvas**: a map of the windows on every tag, with uwc's zones and bookmarks; click, drag windows and the view, zoom, keys | done |
| 2 | **Launcher** for applications: by name or what they do, those used most first | done |
| 3 | **Volume** (and which speakers and microphone), **brightness** (the monitor's own; in HDR uwc's `hdr-white`), **HDR** on and off, **night light**: a panel with sliders, and one that shows after a key | done |
| 4 | **Notifications**, a list of the missed ones, do not disturb | done |
| 5 | **Lock screen**, a process of its own: black, with a dim clock that moves. **Idle**: dim, lock, screen off; not during a film or a game | done |
| 6 | **Power menu**: lock, log out, restart, shut down (no sleep: the computer is on or off). **Password prompt** for programs that need more rights | done |
| 7 | **Tray** with the menus of its programs, **network** (NetworkManager), **Bluetooth** (BlueZ): lists | done |
| 8 | **Screenshots** of the screen, a window or an area; **clipboard history** | done |
| 9 | **Greeter**: the lock screen as login screen, with greetd | done |
| 10 | **Settings**: a window for everything that can be set, in oblong and in uwc. It changes one line in your config and leaves the rest as you wrote it | done |
| 11 | What ushell had, the shell before this one: **what plays** with its keys, a **volume for every program**, **calendar**, **timer**, staying **awake**, the **battery** and power profiles, **films** of the screen, a **color** from the screen, sums and commands in the launcher | done |

Not planned, because uwc has them: a window switcher and drawing the wallpaper (oblong only chooses it). And because this is a shell and
not a desktop: a dock, widgets, themes for other programs. The weather and the like can be a `custom` item in the bar.

Needed in uwc: `mod_held` in its state (done), changing `hdr-white` while it runs (done), and `describe`, which tells what all its
options are (done).
