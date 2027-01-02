# What to try

The tests go through most of this by themselves: `tests/run.py` in a uwc inside another display, and three virtual machines
(`session`, `devices`, `greeter`) that log in, lock and unlock with a real PAM, connect to a real access point and start
oblong again. What is left are the things that only a real computer has: a monitor with HDR and its own brightness, a
video card, a trackpad, sound that somebody hears. Ten minutes, on a new computer or after a big update.

First `oblong doctor`: everything there, or a word about what does not work without it.

| Do this | It should | If not |
|---|---|---|
| Log in | show the bar on every monitor within a second or two | `journalctl --user -u oblong -b` |
| Open a terminal, move it, pan and zoom with the mouse and with the trackpad | keep the bar as it is; the zoom shows in it | |
| Mod+Shift+C; pull a window on the map, press Enter | move the window; go to what is chosen | |
| The brightness keys, on a monitor without HDR | change the monitor's own brightness, and show a slider | `ls -l /dev/i2c-*`; DDC/CI in the monitor's menu |
| Turn HDR on in the settings, then the same keys | change how bright white is, not the monitor | `uwc msg state`, `hdr` of the monitor |
| Save uwc's `config.kdl`, and oblong's | keep that brightness; nothing flashes | |
| `oblong night on`, with and without HDR | make everything warmer; whites not cut off | |
| The volume keys, and Mod+Shift+A | a slider; every program that plays has its own | |
| `notify-send Hello`, `notify-send -u critical Hello` | show for 6 s, and for 30 s with a red edge | another notification daemon |
| Mod+Escape, and your password | lock at once, on every monitor; open again | log in on Ctrl+Alt+F3; `loginctl terminate-session` ends the locked one, with everything in it |
| Lock, leave it for two minutes, move the mouse | turn the screen off after one; be back with the clock, without a flash of the desktop | |
| Lock, turn the monitor off and on, or pull its cable | still be locked, and take your password | |
| A game in fullscreen for longer than `idle` | not dim or lock | `idle { fullscreen false; }` is the default |
| `systemctl --user restart oblong` with a timer, a notification and a film | go on with all three | |
| Alt+Shift+Print, choose a part, draw on it in teken, Enter | be sharp, with the marks in the right size; one file in `Screenshots`, and on the clipboard | `oblong doctor`, "drawing" |
| Share the screen from a browser: a call, or any "share screen" test page | ask which monitor or window; the others see it, and the bar says "sharing", and what, until you stop | `journalctl --user -u xdg-desktop-portal-wlr -b` |
| `uwc msg timing`, drag a window about for ten seconds, `uwc msg timing` again | say `missed` 0 or a few, and `shown` less than two frames (at 280 Hz: 7 ms) | send both answers: which part is slow is in them |
| The same during a game in fullscreen, with and without the bar | say the same; `uwc msg state` has `direct` true for the monitor | |
| `capture-dmabuf true` in uwc's options; record with OBS and `wf-recorder`, share from Firefox and Chromium | give a right picture, with less work for the processor. If the driver refuses, uwc says so in its log and goes on in the old way | `grep dmabuf ~/.local/state/uwc.log`; `capture-dmabuf "auto"` |
| Put two windows in one frame (Mod+Ctrl+Shift+H), click the tabs, resize | keep both the same size | |
| Pair a Bluetooth device, connect to Wi-Fi with a wrong password and then the right one | ask, say what was wrong, ask again | `oblong doctor` |
| Blender: turn the view by dragging, pull a slider, at zoom 1 and 0.5 | not jump, and not lose the pointer | |
| `pkexec true` | ask for your password | another polkit agent |
| The power menu: restart | restart | polkit |
| After some weeks: a grey picture over the whole screen | show no shadow of the bar | `bar { shift 8; }`, or `show "hold-mod"` |

Never tried on a real computer yet: several real monitors, a fingerprint reader or a second factor at the lock screen,
the login screen on NVIDIA, power profiles, a laptop's battery, and anything on aarch64.
