# oblong

A desktop shell for [uwc](https://github.com/undrscores/uwc), made of rectangles: plain untouched, and made to be tinkered
with. It is black and moves its bar's contents about by a few px, because OLED monitors remember what stays.

It is young. There is a bar, a launcher and a map of the canvas; [docs/PLAN.md](docs/PLAN.md) says what comes next.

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

`cargo build --release` needs Rust 1.88 and libxkbcommon (with its headers); `fc-match` (fontconfig) finds your
system's font. Start `target/release/oblong` from uwc's startup script. uwc has to be from 30 December 2026 or later for
holding Mod to show the hidden bar.

## Use

| | |
|---|---|
| Mod+B | hide the bar, or have it always there |
| hold Mod, or the pointer at the top of the screen | the bar, while it is hidden |
| Mod+D | the launcher: type a part of a name, or of what it does; arrows or Tab choose, Enter starts, Ctrl+W and Ctrl+U take back, Escape closes. What you use most comes first |
| click a tag, right click | show it, show it as well |
| Mod+Shift+C, or a click on the zoom | the map of the canvas |
| on the map | click a window or a place to go there, drag to pan, scroll to zoom; arrows or HJKL pan, 1-9 show a tag, Escape closes |

The keys come from one line in `~/.config/uwc/config.kdl` (on NixOS; elsewhere, the path of `binds.kdl` in this
repository):

```kdl
include "/run/current-system/sw/share/oblong/binds.kdl"
```

`oblong --help` has the commands behind them.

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
