# oblong

A desktop shell for [uwc](https://github.com/undrscores/uwc), made of rectangles: plain untouched, and made to be tinkered
with. It is black and moves its bar's contents about by a few px, because OLED monitors remember what stays.

It is young. [docs/PLAN.md](docs/PLAN.md) says what there is and what comes next.

## NixOS

In your `flake.nix`:

```nix
inputs.uwc.url = "github:undrscores/uwc";
inputs.uwc.inputs.nixpkgs.follows = "nixpkgs";
inputs.oblong.url = "github:undrscores/oblong";
inputs.oblong.inputs.nixpkgs.follows = "nixpkgs";
inputs.oblong.inputs.uwc.follows = "uwc";
```

and in the `modules` of your system, with `uwc` and `oblong` as arguments of `outputs`:

```nix
uwc.nixosModules.default
oblong.nixosModules.default
{
  programs.uwc.enable = true;
  programs.oblong.enable = true;   # starts it with uwc
}
```

It is a systemd service: `systemctl --user restart oblong`, `journalctl --user -u oblong`.

## Elsewhere

`cargo build --release` needs Rust 1.88, libxkbcommon and PAM (with their headers); `fc-match` (fontconfig) finds your
system's font. Start `target/release/oblong` from uwc's startup script. uwc has to be from 30 December 2026 or later for
holding Mod to show the hidden bar, and for the brightness of HDR.

Volume needs PipeWire with `pipewire-pulse`, or PulseAudio.

## Use

| | |
|---|---|
| Mod+B | hide the bar, or have it always there |
| hold Mod, or the pointer at the top of the screen | the bar, while it is hidden |
| Mod+D | the launcher: type a part of a name, or of what it does; arrows or Tab choose, Enter starts, Ctrl+W and Ctrl+U take back, Escape closes. What you use most comes first |
| volume and brightness keys | they show a slider for a moment |
| Mod+I, or a click on "missed" in the bar | the notifications you missed. Arrows choose, Enter opens, Delete removes, C clears all, D is do not disturb |
| Mod+Shift+I, or a right click on "missed" | do not disturb: only urgent ones show, the others are in the list |
| a click on a notification | what its program wants then, or else to its window. A right click: gone. While the pointer is on them they stay |
| Mod+Escape | lock the screen. Type your password and Enter; Escape takes back all of it |
| Mod+X | the power menu: lock, log out, restart, shut down. Arrows and Enter, or a click; Escape closes |
| Mod+Shift+A, or a click on the volume | the controls: volume, speakers, microphone, brightness, HDR, night light, network, Bluetooth. Pull, scroll or use the arrows; Enter, or a right click on a slider, switches |
| scroll on the volume, right click | louder and softer, silent |
| click a tag, right click | show it, show it as well |
| Mod+W, or a click on it in the bar | networks: Wi-Fi, cables and VPNs. Enter connects or disconnects, and asks for a password when it needs one; Delete forgets it |
| Mod+Shift+B | Bluetooth: Enter connects, or pairs what is new; Delete forgets it |
| Mod+Shift+T, or a click on a program in the bar | the tray: Enter does what a click does, Right opens the menu (so does a right click in the bar) |
| Mod+V | what you copied: type to find it, Enter copies it again. Delete forgets one, Shift+Delete all |
| Print | a screenshot: click a window, draw a part, or Enter for the whole monitor. It is saved and copied; a click on the line that says so opens it |
| Shift+Print, Mod+Print | of this monitor or of the window, at once |
| Mod+Shift+C, or a click on the zoom | the map of the canvas |
| on the map | click a window or a place to go there, drag to pan, scroll to zoom; arrows or HJKL pan, 1-9 show a tag, Escape closes |

The keys come from a line in `~/.config/uwc/config.kdl` (on NixOS; elsewhere, the path of the file in this repository).
With the second line uwc's windows are rectangles too:

```kdl
include "/run/current-system/sw/share/oblong/binds.kdl"
include "/run/current-system/sw/share/oblong/theme.kdl"
```

`oblong --help` has the commands behind the keys.

## Locking

After 4 minutes without use the screen is dimmed as a warning, after 5 it is locked, and after 6 it is off; `idle { }` in
the config changes that. Not while a film asks for it, and not while a fullscreen window shows: uwc does not see a
gamepad. Before the computer sleeps, and for `loginctl lock-session`, it is locked too.

`oblong lock` is a process of its own, and returns when the screen is locked. If it crashes it is started again, and uwc
shows nothing until the password was right. PAM says whether it is, with the rules in `/etc/pam.d/oblong` (the NixOS
module makes them), or else those of `login`; without either it does not lock. Should you ever be locked out: log in on
another console (Ctrl+Alt+F3), and `loginctl terminate-session` ends the session, with everything in it.

oblong never makes the computer sleep: it is on or it is off.

## Logging in

oblong has a login screen too: the lock screen, with your name on it. It is for [greetd](https://sr.ht/~kennylevinsen/greetd),
in place of SDDM or GDM. On NixOS:

```nix
programs.oblong.greeter.enable = true;   # and the one you have off: services.displayManager.sddm.enable = false;
programs.oblong.greeter.uwcConfig = ''
  monitor "DP-1" { mode 3440 1440 175; }
'';
```

Type your password and Enter. With more users or sessions, Up and Down choose the user and Tab the session; it remembers
both. F11 restarts the computer and F12 turns it off. `programs.oblong.greeter.config` is how it looks, in the words of
[config.def.kdl](config.def.kdl): it cannot read what is in your home. Should it ever fail: log in on another console
(Ctrl+Alt+F3), or start the previous generation from the boot menu.

Elsewhere, in `/etc/greetd/config.toml`: `command = "systemd-cat oblong greet"`, with `oblong` and `uwc` in the `PATH`,
`/etc/oblong/greeter.kdl` and `/etc/oblong/greeter-uwc.kdl` for the two configs, and `/var/lib/oblong-greeter` as a
directory that greetd's user may write to.

## Screenshots and the clipboard

Screenshots go to `Screenshots` in your folder for pictures, and to the clipboard; `screenshot { }` changes that. What
you copy is kept in memory only, and is gone when oblong ends. What a password manager marks as secret is not kept at all.
A program that ends leaves what you copied from it behind.

## Programs that need more rights

When a program wants to change something of the system, polkit asks oblong for a password. The question says what it is
for and which program wants it; Escape is no. Another program that does this (hyprpolkitagent, polkit-gnome) has to go:
polkit takes only one. Without polkit there is nothing to ask, and restarting may be refused too.

## Networks, Bluetooth and the tray

- **Networks** are NetworkManager's (`networking.networkmanager.enable = true;` on NixOS). The bar has the name of the
  wireless network and of tunnels that are on, "offline" when there is nothing, and nothing when a cable simply works. A
  network that wants more than a password (at a school, an office) or is hidden: set it up with `nmtui` once.
- **Bluetooth** is BlueZ's (`hardware.bluetooth.enable = true;`). It looks for new devices while the list is open. The bar
  only has it when a battery is nearly empty.
- **The tray** has programs by name, not with their pictures. A program that wants attention is in the accent color.

Without these services the lists are not there, and nothing else changes.

## Brightness

- **A laptop's screen**: its backlight, through logind. Nothing to set up.
- **Any other monitor**: its own brightness, as its buttons do it, over the cable (DDC/CI; some have it off in their menu).
  That needs access to `/dev/i2c-*`. On NixOS the module gives it to whoever sits at the computer
  (`programs.oblong.monitorBrightness`); elsewhere, load the module `i2c-dev` and add the udev rule
  `SUBSYSTEM=="i2c-dev", TAG+="uaccess"` in a file before `73-seat-late.rules`.
- **In HDR mode** most monitors lock theirs; there it is how bright white is, which uwc does. HDR and its brightness are as
  uwc's config says again after its next reload or start.

The night light is off unless you turn it on, or give it a schedule: `night { schedule "21:00" "7:00"; }`.

## Make it yours

`~/.config/oblong/config.kdl` is read again when you save it; [config.def.kdl](config.def.kdl) has every option.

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
