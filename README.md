# oblong

A desktop shell for [uwc](https://github.com/undrscores/uwc), made of rectangles. Nothing of it stays on the screen: the
bar is there while you hold Mod, when the pointer touches the top of the screen, and for a moment when you go to another
tag.

It is young. There is a bar and a map of the canvas; [docs/PLAN.md](docs/PLAN.md) says what comes next.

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
the bar to show while Mod is held.

## Use

| | |
|---|---|
| hold Mod | the bar |
| the pointer at the top of the screen | the bar, until the pointer leaves it |
| click a tag, right click | show it, show it as well |
| Mod+Shift+C, or a click on the zoom | the map of the canvas |
| on the map | click a window or a place to go there, drag to pan, scroll to zoom; arrows or HJKL pan, 1-9 show a tag, Escape closes |
| Mod+B | keep the bar on the screen, or not |

The two keys come from one line in `~/.config/uwc/config.kdl` (on NixOS; elsewhere, the path of `binds.kdl` in this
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
