# Changes

## 0.1.0-alpha (not released yet)

The first release of the desktop shell for [uwc](https://github.com/undrscores/uwc): rectangles and text, black for
OLED monitors, and everything in one file.

### What it is

- **A bar** with tags, title, clock and your own commands; always there, or only while you hold Mod. What is in it
  moves about by a few px, so that nothing burns in.
- **The canvas** on a map: windows, zones and bookmarks, with the mouse or the keyboard.
- **The wallpaper** of uwc from a list of your pictures, for every tag or for one, or by chance every so often,
  each tag out of a folder of its own if you like.
- **A game mode**, by itself while a game fills the screen.
- **The computer** in the bar: processor, memory, how warm the video card is; and a list of what runs, to end a program.
- **A launcher** for programs, windows, places on the canvas, sums, units, timers, reminders,
  notes, emoji and commands, and a list of all keys that you can search.
- **Presets**: which windows are open and where, with the places on the canvas, saved under a name and brought back.
- **Rules for a program** from a list: its tag, floating, on top, without editing uwc's config.
- **Notifications** with a list of the missed ones, do not disturb, and muting single programs; who sees your shared
  screen does not see them.
- **A lock screen**, a login screen for greetd, and dimming, locking and turning the screen off without use.
- **Controls**: volume per program, microphone, brightness (the monitor's own), HDR, night light, networks, Bluetooth,
  power profiles, what plays.
- **Screenshots, drawing on them, the text in them, films, a color from the screen, clipboard history**, and a list to choose from when a program wants
  to see the screen.
- **A settings window** for oblong and uwc, their keys too, that changes one line in your config and leaves the rest as you wrote it.

It is one program with a font of your system and few dependencies: no dot files of other programs are touched.
[README.md](README.md) has the installation, on NixOS and elsewhere.

### Known limits

- **It is for uwc only**, and for the uwc in `flake.lock` or a later one (protocol 8). With an older one parts are
  missing, and it says which.
- **Not tried on a real computer yet**: several monitors, a fingerprint reader or a second factor at the lock screen,
  the login screen on NVIDIA, real Wi-Fi and Bluetooth hardware, power profiles, a laptop's battery, aarch64. The
  tests do these in virtual machines, or with something that pretends. [docs/CHECKLIST.md](docs/CHECKLIST.md) is what
  to try.
- **Locked out**: a lock screen that crashes comes back by itself, and nothing shows until the password was right. If
  all processes of the lock screen are killed at once the screen stays blank: log in on Ctrl+Alt+F3, where `loginctl
  terminate-session` ends the session, with everything in it.
- **It never makes the computer sleep**, on purpose.
- **Networks** that want more than a password have to be set up with `nmtui` once.
- **Brightness of a monitor** needs DDC/CI, which some monitors have off; in HDR mode it is how bright white is.
- **Films** need wf-recorder or gpu-screen-recorder, and the text in a screenshot needs tesseract.
- **Presets** do not choose the monitor that a window opens on.
- **Dutch, German, French and Spanish** are there besides English, but nobody who grew up with them has read them yet.
  What options are called and what they do is in English, as in the file, and so is what uwc says itself.
- **The settings window** has no window rules, mouse buttons or bar items of your own: those are in the files. Where
  something else makes uwc's config (Home Manager), that needs one line at its end before changes of it can be kept.
- **The config may change** before 1.0.

### If it fails

`oblong doctor` says what does not work on your computer and why; `journalctl --user -u oblong` has what it said
itself.
