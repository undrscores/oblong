# oblong

<img src="data/oblong.svg" width="96" alt="">

A desktop shell for [uwc](https://github.com/undrscores/uwc), made of rectangles: plain untouched, and made to be tinkered
with. It is black and moves its bar's contents about by a few px, because OLED monitors remember what stays.

![The launcher, over a canvas with terminals](docs/launcher.png)

It is young. [docs/PLAN.md](docs/PLAN.md) says what there is and what comes next, and [CHANGELOG.md](CHANGELOG.md) what its
limits are.

## Highlights

- **A bar** with your tags, the window's title, the clock, a small map of the canvas, the processor, the memory, how warm
  the video card is, and anything a command of yours can print.
- **A launcher** for programs, the windows of every tag, the zones and bookmarks of uwc, sums and commands.
- **The canvas:** a map of it, to go to windows and places, or to move windows about.
- **Wallpapers** from a list with small pictures of them, for every tag or for one, or another one by chance every so often.
- **Notifications**, do not disturb, and a history of what you copied.
- **Controls** for sound, brightness, HDR, the night light, networks, Bluetooth and the tray.
- **A game mode** that keeps everything out of the way while you play.
- **Screenshots, films and sharing the screen.**
- **A lock screen and a login screen**, in the same font as the rest.
- **A settings window** for oblong and uwc. It speaks English, Dutch, German, French and Spanish.

## NixOS

In your `flake.nix`:

```nix
inputs.oblong.url = "github:undrscores/oblong";
inputs.oblong.inputs.nixpkgs.follows = "nixpkgs";
inputs.uwc.follows = "oblong/uwc";   # the uwc that this oblong was tested with
```

and in the `modules` of your system, with `uwc` and `oblong` as arguments of `outputs`:

```nix
uwc.nixosModules.default
oblong.nixosModules.default
{
  programs.uwc.enable = true;
  programs.oblong.enable = true;   # starts it with uwc, and gives uwc its keys

  # All of this can stay away. The words are those of ~/.config/oblong/config.kdl and
  # ~/.config/uwc/config.kdl, which go over it: use either, or both.
  programs.oblong.theme = true;    # the canvas and uwc's windows look like oblong
  programs.oblong.config = ''
    font "Inter" size=14
  '';
  programs.uwc.config = ''
    monitor "DP-1" { mode 3440 1440 175; }
  '';
}
```

A mistake in one of the two stops `nixos-rebuild`, and what runs takes a new one over at once.

`nix flake update oblong` then updates both. (With an input of its own for uwc,
`inputs.oblong.inputs.uwc.follows = "uwc";`, update the two together.) It is a systemd service:
`systemctl --user restart oblong`, `journalctl --user -u oblong`.

## Elsewhere

`cargo build --release` needs Rust 1.88, libxkbcommon and PAM (with their headers); `fc-match` (fontconfig) finds your
system's font. Start `target/release/oblong` from uwc's startup script; `data/oblong-settings.desktop` belongs in
`~/.local/share/applications`, and its icon, `data/oblong.svg`, in `~/.local/share/icons/hicolor/scalable/apps`. Take the uwc that `flake.lock` names, or a later one.

Volume needs PipeWire with `pipewire-pulse`, or PulseAudio.

## Use

| | |
|---|---|
| Mod+B | hide the bar, or have it always there |
| Mod+F1 | what every key does: type to search ("overview", "super+t"). It shows by itself the first time you use oblong, and has what your config says |
| hold Mod, or the pointer at the top of the screen | the bar, while it is hidden |
| Mod+D | the launcher: type a part of a name, or of what it does; arrows or Tab choose, Enter starts, Ctrl+W and Ctrl+U take back, Escape closes. What you use most comes first |
| volume and brightness keys | they show a slider for a moment |
| Mod+I, or a click on "missed" in the bar | the notifications you missed. Arrows choose, Enter opens, 1 to 9 press its buttons, Delete removes, C clears all, D is do not disturb. M (or a middle click) mutes the program it is from: its notifications go into the list without a sign, urgent ones too, until M again |
| Mod+Shift+I, or a right click on "missed" | do not disturb: only urgent ones show, the others are in the list |
| a click on a notification | what its program wants then, or else to its window. A right click: gone. While the pointer is on them they stay |
| Mod+P, or a click on "game" in the bar | game mode, on or off. It comes by itself with a game. See [below](#game-mode) |
| Mod+Escape | lock the screen. Type your password and Enter; Escape takes back all of it |
| Mod+X | the power menu: lock, log out, restart, shut down. Arrows and Enter, or a click; Escape closes |
| Mod+comma, or "Settings" in the launcher | the settings of oblong and uwc: monitors, keyboard and mouse, looks, everything. See [below](#settings) |
| in the launcher | a part of the title or program of a window goes to it, on any tag; the name of a zone, or "bookmark", goes there on the canvas |
| in the launcher | a calculation (`12.5 * 3`, `20% of 80`, `5 km in mi`): Enter copies the answer. `> command` runs it, `timer 10m tea` starts one, and oblong's own things are found too: "screenshot", "night light", "stay awake" |
| in the launcher | `note buy milk` writes that down, one on a line in `notes.txt` in your folder for documents (`launcher { notes "..."; }`). Type a part of it, or `note` for all, to find it again: Enter copies it, Delete takes it away |
| in the launcher | `:heart` finds an emoji or another sign by its name (`:arrow`, `:euro`, `:alpha`), in your language and in English: Enter copies it |
| in the launcher | `remind 15:00 call mom` says so then; `remind tomorrow 9:00 ...`, `friday` and `2027-02-28` work too. Reminders stay when the computer is off: what you missed is said when you log in. `remind` alone shows them all, Delete takes one away. `oblong remind` does the same |
| in the launcher | `save work` remembers which windows are open and where; type `work` later and Enter brings them back. See [below](#presets) |
| "Rules for a program" in the launcher | choose a program that is open, and then on which tag it opens from now on, whether it floats, stays on top, and so on. oblong writes that as a `rule` into uwc's config |
| Mod+Shift+A, or a click on the volume | the controls: volume (of every program that plays, too), speakers, microphone, what plays, brightness, HDR, night light, staying awake, do not disturb, game mode, the power profile, network, Bluetooth. Pull, scroll or use the arrows; Enter, or a right click on a slider, switches |
| play, next and previous on the keyboard | they are for what plays, or played last |
| a click on the clock | the month. Left and Right, or the wheel, go to another; Enter goes back |
| scroll on the volume, right click | louder and softer, silent |
| click a tag, right click | show it, show it as well |
| Mod+W, or a click on it in the bar | networks: Wi-Fi, cables and VPNs. Enter connects or disconnects, and asks for a password when it needs one; Delete forgets it |
| Mod+Shift+B | Bluetooth: Enter connects, or pairs what is new; Delete forgets it |
| Mod+Shift+T, or a click on a program in the bar | the tray: Enter does what a click does, Right opens the menu (so does a right click in the bar) |
| "cpu", "mem" and "gpu" in the bar | how busy the processor is, the memory in use and how warm the video card is. Leave them out of `bar { right ... }` if you do not want them |
| a click on "cpu", "mem" or "gpu", or Ctrl+Shift+Escape | the programs that run, those first that take most of the processor; Right is by memory, and typing finds one. Enter goes to its window. Delete twice asks it to stop, Shift+Delete twice ends it without asking. It is measured only while this is open |
| Mod+Shift+W, or "Wallpaper" in the launcher | the pictures of your wallpaper folder: Enter puts one behind everything. See [below](#wallpaper) |
| Mod+V | what you copied: type to find it, Enter copies it again. Right (or a right click) pins one: it stays on top, also after a restart. Shift+Enter (or a middle click) opens an address or a file, and saves a picture. Delete forgets one, Shift+Delete all that is not pinned |
| Print | a screenshot: click a window, draw a part, or Enter for the whole monitor. It is saved and copied; a click on the line that says so opens it |
| Shift+Print, Mod+Print | of this monitor or of the window, at once |
| Alt+Shift+Print, or E while you choose | to draw on it first, in [teken](https://github.com/undrscores/teken): arrows, boxes, text, blur, or a part that is made unreadable. Enter saves and copies, Escape is nothing. Without teken oblong does it itself, with fewer tools |
| Ctrl+Print, with Shift | a film of this monitor, or of a part that you draw: "rec" is in the bar, and the same key or a click on it ends it |
| Alt+Print | copies the text in a part that you draw, or in a window that you click |
| Mod+Shift+Print | copies the color of the point that you click |
| Mod+Shift+C, or a click on the small map or the zoom in the bar | the map of the canvas: windows, the zones and bookmarks of uwc, and what the screen shows |
| on the map, with the pointer | click a window, a place or the name of a zone to go there; drag a window to move it, onto a tag to send it there; drag beside the windows, or anywhere with the right button, to move the view; scroll to zoom |
| on the map, with the keyboard | Tab goes from one to the next and Enter goes there; arrows or HJKL move the view, 1-9 show a tag, Alt+1-9 a bookmark, A shows everything. Z gives what the screen shows now a name: a zone. X takes it away. S saves all of it as a [preset](#presets), P lists those |
| in every panel | arrows, HJKL or Tab choose, Enter does it, Delete or X takes away, Escape closes. Where text is typed, letters do that with Ctrl |

![The map of the canvas](docs/canvas.png)

The bar has a small map too, while there is a window: a filled rectangle for each, and a frame around what the screen
shows. So what is off the screen is seen without zooming, or with zoom off in uwc.

On NixOS uwc has these keys by itself; what you bind in `~/.config/uwc/config.kdl` with `binds defaults=true { }` goes
over them. Elsewhere they come from a line in that file. With the second line the canvas and uwc's windows look like
oblong too, black with thin lines:

```kdl
include "/path/to/oblong/binds.kdl"
include "/path/to/oblong/theme.kdl"
```

`oblong --help` has the commands behind the keys.

## Settings

`oblong settings` is a window with everything that can be set, in oblong and in uwc. Type to search all of it; Tab goes
from page to page. Left and Right change what is chosen, Enter types it or shows the choices, Delete makes it as it
comes, Ctrl+Z takes the last change back. What differs from the default has a mark on the left.

It changes that one line in `~/.config/oblong/config.kdl` or `~/.config/uwc/config.kdl` and nothing else: your comments
and the rest stay as you wrote them, and what you write there shows in the window. Nothing is written that oblong or uwc
would not take. After another resolution or scale it asks whether the picture is right, and goes back when nobody says
so.

If something else makes those files (Home Manager, the Nix store), your changes go into a file of oblong's own that is read
after yours, `~/.local/state/oblong/changes.kdl`: they stay, and your config is not touched. Delete makes one as your config
says again. For changes to uwc this line has to be at the end of uwc's config, once:

```kdl
include "~/.local/state/oblong/uwc.kdl" optional=true
```

Window rules, your own bar items and settings for one input device are only in the files.

The page "Keys" has every key that uwc has something on. Enter on one, and the next key you press is it; Delete instead
of a key leaves it without one, and Delete on its line makes it as it comes. A key that is taken already is only given
away when you say so. "New: run a command" is for a key of your own. Mouse buttons, the wheel and the keys inside a mode
(like the one for resizing) are in the file.

`oblong settings night` opens it with what is found for that, `oblong settings bar` at that page.

## Wallpaper

![The list of wallpapers, with a folder of them chosen](docs/wallpaper.png)

Put PNG or JPEG pictures in `Wallpapers` in your folder for pictures (`wallpaper { folder "..."; }` is another one).
`oblong wallpaper` lists them, with small pictures of them, and Enter puts the chosen one behind everything. With "Only
for tag 2" on, it is for that tag only: a `tag 2 { background-image ... }` block in uwc's config.
`oblong wallpaper next` and `previous` go through them without a list, and `random` takes one by chance, for a key of your own.
Folders in that folder are sets: the list has them, and with one chosen (`wallpaper { set "Nature"; }`) there are only its
pictures, by chance too. "Random, every 10m" in the list (`wallpaper { every "10m"; }`) changes it by itself: each picture has its turn before one
comes again. A tag can have a set of its own: choose one with "Only for tag 2" on, or write `wallpaper { tag 1 { set "Nature"; }; tag 2 { set "Space"; }; }`.
It gets another picture out of it with the others, or at every login when `every` is "never". That is only for now, so uwc's config is left as it is, and a tag with a wallpaper of its own keeps it. uwc draws it: oblong writes `background-image` in
`~/.config/uwc/config.kdl`, as the settings window does, and `background-image-mode "fill"`. How else it can lie on the
canvas is on the settings page about the background.

## Presets

`save work` in the launcher (or `oblong preset save work`) remembers every window: its program, tag, place, size, and
whether it is pinned, on top, maximized or fullscreen; the zones and bookmarks of the canvas; and what the screen shows
of it. On the map S does the same. `work` (or `oblong preset work`, for a key of your own) brings
them back: windows that are open go to their places, the other programs are started, and their windows go where they were
when they open. What is in the windows is up to the programs. Other windows are left alone, and with several monitors a
window goes to its place on the monitor that it opens on. P on the map (or `oblong presets`) is the list of them: Enter
brings one back, and Delete takes it away. Zones and bookmarks that you made since then stay, unless they have the same
name or number.

## Game mode

While a game fills the screen, notifications wait, the bar is away on every monitor, the computer uses its fast power
profile (with power-profiles-daemon), and the wallpaper does not change. When the game ends, or another tag shows, all is
as it was. Mod+B or `oblong quiet` still do what they always do, also during a game.

Games of Steam, Windows programs in Wine, gamescope and Minecraft are known. For another one, add its `app_id` from
`uwc msg state` to `game { auto ...; }`, or press Mod+P. By hand it also keeps the screen on, until you turn it off.

## Locking

After 4 minutes without use the screen is dimmed as a warning, after 5 it is locked, and after 6 it is off; `idle { }`
in the config changes that. Not while a film asks for it or `oblong record` makes one, and not while a fullscreen window
shows: uwc does not see a gamepad. (To have that for some programs only: `idle { fullscreen true; awake "mpv"
"steam_app_*"; }`, which counts their windows as use while they are on the screen, fullscreen or not.) Before the
computer sleeps, and for `loginctl lock-session`, it is locked too.

`oblong lock` is a process of its own, and returns when the screen is locked. If it crashes it is started again, also when
what starts it again was killed itself, and uwc shows nothing until the password was right. PAM says whether it is, with the rules in `/etc/pam.d/oblong` (the NixOS
module makes them), or else those of `login`; without either it does not lock. Should you ever be locked out: log in on
another console (Ctrl+Alt+F3), and `loginctl terminate-session` ends the session, with everything in it.

oblong never makes the computer sleep: it is on or it is off.

## Logging in

oblong has a login screen too: the lock screen, with your name on it. It is for
[greetd](https://sr.ht/~kennylevinsen/greetd), in place of SDDM or GDM. On NixOS:

```nix
programs.oblong.greeter.enable = true;   # and the one you have off: services.displayManager.sddm.enable = false;
programs.oblong.greeter.uwcConfig = ''
  monitor "DP-1" { mode 3440 1440 175; }
'';
```

It draws with the font of who logged in last: oblong writes that down in `/var/lib/oblong-looks`, since the login
screen cannot read your home. A font that is installed only for you is not there for it; install it for the system. A
`font` in `programs.oblong.greeter.config` goes over all that.

Type your password and Enter. With more users or sessions, Up and Down choose the user and Tab the session; it remembers
both. F11 restarts the computer and F12 turns it off. It looks as `programs.oblong.config` says, and
`programs.oblong.greeter.config` is for what has to be different there: it cannot read what is in your home. Should it
ever fail: log in on another console (Ctrl+Alt+F3), or start the previous generation from the boot menu.

Elsewhere, in `/etc/greetd/config.toml`: `command = "systemd-cat oblong greet"`, with `oblong` and `uwc` in the `PATH`,
`/etc/oblong/greeter.kdl` and `/etc/oblong/greeter-uwc.kdl` for the two configs, and `/var/lib/oblong-greeter` as a
directory that greetd's user may write to. For the font, make `/var/lib/oblong-looks` with mode 1777.

## Screenshots and the clipboard

Screenshots go to `Screenshots` in your folder for pictures, and to the clipboard; `screenshot { }` changes that. For the
text in one (Alt+Print) tesseract is needed: the NixOS module brings it (`programs.oblong.textReader`), elsewhere install
`tesseract` and the data for your language. It runs on your own computer; nothing is sent anywhere. What
you copy is kept in memory only, and is gone when oblong ends, except what you pin: that is written to
`~/.local/state/oblong/pinned`, which only you can read. What a password manager marks as secret is not kept at all.
A program that ends leaves what you copied from it behind.

To draw on a screenshot first, oblong gives it to [teken](https://github.com/undrscores/teken), with its own colors, and
saves and copies what comes back. Before that nothing is written or copied, so what you redact was never in a file. The
NixOS module brings teken (`programs.oblong.drawer`, for a nixpkgs with Zig 0.17); elsewhere install it.
`screenshot { draw-program "own"; }` draws in oblong itself, right on the screen; a command of your own gets a PNG and
gives one back. If you have teken's own NixOS module too, update both together.

Films need [wf-recorder](https://github.com/ammen99/wf-recorder) or
[gpu-screen-recorder](https://git.dec05eba.com/gpu-screen-recorder/about/), which is lighter while a game runs;
`record { program "..."; }` chooses, or runs a command of your own.

## Sharing the screen

When a browser, a call or OBS wants to see the screen, oblong shows a list of the monitors and windows it may see; Escape
is no. For as long as a program looks, the bar says "sharing", and what; a click goes to the window. Chromium asks twice,
the second time when you press "Share" in its own dialog: the list then starts at what you chose, so Enter does.

Your notifications, and the list of the missed ones, stay on your screen and out of every picture of it, your own
screenshots as well; `notifications { private false; }` changes that. For the lists of oblong, such as the clipboard, this in
uwc's config does the same:

```kdl
rule { match namespace="oblong-list"; hide-from-capture true; }
```

On NixOS the list is set up. Elsewhere tell the portal, in `~/.config/xdg-desktop-portal-wlr/config` (0.8 or newer for
windows):

```ini
[screencast]
chooser_type=dmenu
chooser_cmd=oblong share
```

`oblong choose` is that list for your own scripts: it reads lines, and prints the one you choose.

```sh
systemctl --user restart "$(systemctl --user list-units --plain --no-legend | cut -d ' ' -f 1 | oblong choose Restart)"
```

## Timers, staying awake

`oblong timer 10m tea`, or `oblong timer 18:30 train`: the bar counts down, and when the time is up there is a
notification over everything and three tones. A right click on it stops it. `oblong awake` keeps the screen on until you
turn that off (a click on "awake" in the bar), `oblong awake 45m` for some time.

## Programs that need more rights

When a program wants to change something of the system, polkit asks oblong for a password. The question says what it is
for and which program wants it; Escape is no. Another program that does this (hyprpolkitagent, polkit-gnome) has to go:
polkit takes only one. Without polkit there is nothing to ask, and restarting may be refused too.

## Networks, Bluetooth and the tray

- **Networks** are NetworkManager's (`networking.networkmanager.enable = true;` on NixOS). The bar has the name of the
  wireless network and of tunnels that are on, "offline" when there is nothing, and nothing when a cable simply works. A
  network that does not say its name: "Hidden network" in the list asks for it. One that wants more than a password (at a
  school, an office) asks for your user name too, and checks that it talks to the right server: the one after the @ of
  your name, or as the site of the school says. One that wants a certificate of your own: `nmtui`, once.
- **Bluetooth** is BlueZ's (`hardware.bluetooth.enable = true;`). It looks for new devices while the list is open. The bar
  only has it when a battery is nearly empty.
- **The tray** has the pictures of programs, on the accent color when one wants attention. One that is black on black is
  drawn in the color of text. A program whose picture is not found is there by name, and with
  `bar { tray { pictures false; }; }` all are.
- **What plays** comes from the players themselves (MPRIS): browsers, Spotify, mpv with mpv-mpris. Add `media` to the bar to
  have it there.
- **Power profiles** are those of power-profiles-daemon (`services.power-profiles-daemon.enable = true;`), and a laptop has
  its battery in the bar.

Without these services the lists are not there, and nothing else changes.

## Brightness

- **A laptop's screen**: its backlight, through logind. Nothing to set up.
- **Any other monitor**: its own brightness, as its buttons do it, over the cable (DDC/CI; some have it off in their menu).
  That needs access to `/dev/i2c-*`. On NixOS the module gives it to whoever sits at the computer
  (`programs.oblong.monitorBrightness`); elsewhere, load the module `i2c-dev` and add the udev rule
  `SUBSYSTEM=="i2c-dev", TAG+="uaccess"` in a file before `73-seat-late.rules`.
- **In HDR mode** most monitors lock theirs; there it is how bright white is, which uwc does. oblong remembers what you
  chose for the next time you log in, until you write another `hdr-white` in uwc's config.

The night light is off unless you turn it on, or give it a schedule: `night { schedule "21:00" "7:00"; }`. In HDR mode uwc
makes the picture warmer itself, because the video card's color ramps would spoil its light.

## Another uwc than it was tested with

oblong asks uwc which protocol it speaks when it starts, and writes that in its journal. With one that is too old it says
so on the screen too, and goes on without what that uwc cannot do: holding Mod to show a hidden bar, the brightness of
HDR, places on the canvas, uwc's settings and keys in the settings window. An older oblong with a newer uwc does what it always
did. After an update uwc itself only changes when you log in again; `oblong doctor` has the version of the one that runs.

[docs/CHECKLIST.md](docs/CHECKLIST.md) is what to try on a new computer, and what the tests cannot know.

## When something does not work

`oblong doctor` looks at what is there on your computer (uwc and its version, PAM, polkit, the sound server,
NetworkManager, BlueZ, access to the monitor's brightness, who shows notifications) and says what does not work without
it. What is missing costs only that one thing: the rest goes on. What oblong itself has to say is in `journalctl --user
-u oblong`.

## Make it yours

When oblong itself is started again (`systemctl --user restart oblong`, after an update), the programs that you started
stay, and so do timers, staying awake, do not disturb, the notifications that you missed and a film that is being made.

`~/.config/oblong/config.kdl` is read again when you save it; [config.def.kdl](config.def.kdl) has every option. What it
does not say comes from `/etc/xdg/oblong/config.kdl`, if that is there.

```kdl
colors { accent "#ff8800"; }
font "JetBrains Mono" size=14
bar {
    position "bottom"
    right "load" "zoom"
    custom "load" { run "cut -d' ' -f1 /proc/loadavg"; every "5s"; click "foot -e top"; }
}
```

`oblong set 'bar height=40'` tries something without the file.

It speaks the language of the system (`LANG`), if that is English, Dutch, German, French or Spanish; `language "en"` in
the config is another one. A new one is a file in [lang](lang) and a line in `src/words.rs`.

Anything that a command can print can be in the bar. What is free on the disk, for example, or the weather:

```kdl
custom "disk" { run "df -h --output=avail / | tail -n 1"; every "1m"; }
custom "weather" { run "curl -s 'wttr.in/?format=%t'"; every "30m"; click "xdg-open https://wttr.in"; }
```
