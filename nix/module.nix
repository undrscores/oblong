# `programs.oblong.enable = true;` on NixOS: oblong in every uwc session.
# `oblong` is this repository, as a flake input or from `builtins.fetchGit`.
oblong:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.oblong;
  login = cfg.greeter;
in
{
  options.programs.oblong = {
    enable = lib.mkEnableOption "oblong, a desktop shell for uwc";

    package = lib.mkOption {
      type = lib.types.package;
      default = pkgs.callPackage ./package.nix {
        commit = oblong.shortRev or oblong.dirtyShortRev or null;
      };
      defaultText = lib.literalMD "oblong from this repository, built with your nixpkgs";
      description = "The oblong to use.";
    };

    autoStart = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Whether to start it with uwc.";
    };

    monitorBrightness = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Whether oblong may change the brightness of monitors that are not a laptop's own: gives whoever sits at the
        computer access to the i2c buses in their cables (`hardware.i2c.enable`).
      '';
    };
  };

  options.programs.oblong.recorder = lib.mkOption {
    type = lib.types.nullOr lib.types.package;
    default = pkgs.wf-recorder;
    defaultText = lib.literalExpression "pkgs.wf-recorder";
    description = ''
      What films the screen for `oblong record`, or null for nothing. With `programs.gpu-screen-recorder.enable` oblong
      uses that one, which is lighter while a game runs.
    '';
  };

  options.programs.oblong.greeter = {
    enable = lib.mkEnableOption "the login screen of oblong. greetd shows it: turn off the one you have (SDDM, GDM)";

    config = lib.mkOption {
      type = lib.types.lines;
      default = "";
      example = ''
        font "Inter"
        lock { size 96; }
        greeter { users "me"; }
      '';
      description = "How it looks, as in {file}`~/.config/oblong/config.kdl`: it cannot read yours.";
    };

    uwcConfig = lib.mkOption {
      type = lib.types.lines;
      default = "";
      example = ''
        monitor "DP-1" { mode 3440 1440 175; }
        input { keyboard { xkb-layout "de"; } }
      '';
      description = "What uwc has to know there, as in {file}`~/.config/uwc/config.kdl`: your monitors, your keyboard.";
    };
  };

  config = lib.mkMerge [
    (lib.mkIf login.enable {
      services.greetd = {
        enable = true;
        # (What it says is in the journal: `journalctl -t oblong-greeter`.)
        settings.default_session.command = lib.concatStringsSep " " [
          (lib.getExe' config.systemd.package "systemd-cat")
          "--identifier=oblong-greeter"
          (lib.getExe cfg.package)
          "greet"
        ];
      };
      environment.etc = {
        "oblong/greeter.kdl".text = login.config;
        "oblong/greeter-uwc.kdl".text = login.uwcConfig;
      };
      # Who logged in last.
      systemd.tmpfiles.settings.oblong-greeter."/var/lib/oblong-greeter".d = {
        user = "greeter";
        group = "greeter";
        mode = "0700";
      };
      assertions = [
        {
          assertion = config.programs.uwc.enable or false;
          message = "programs.oblong.greeter needs programs.uwc.enable: uwc shows it.";
        }
      ];
    })
    (lib.mkIf cfg.enable {
      environment.systemPackages = [ cfg.package ] ++ lib.optional (cfg.recorder != null) cfg.recorder;
      hardware.i2c.enable = lib.mkIf cfg.monitorBrightness (lib.mkDefault true);
      # The lock screen asks PAM whether a password is right.
      security.pam.services.oblong = { };
      environment.pathsToLink = [ "/share/oblong" ]; # binds.kdl, theme.kdl

      systemd.user.services.oblong = lib.mkIf cfg.autoStart {
        description = "oblong, the desktop shell";
        documentation = [ "https://github.com/undrscores/oblong" ];
        # With uwc, not with another desktop that is installed too.
        wantedBy = [ "uwc-session.service" ];
        partOf = [ "graphical-session.target" ];
        after = [ "graphical-session.target" ];
        # What it starts for you needs the PATH that you have.
        enableDefaultPath = false;
        serviceConfig = {
          ExecStart = lib.getExe cfg.package;
          Restart = "on-failure";
          RestartSec = 1;
          # Programs that it started stay when it is started again.
          KillMode = "process";
        };
      };
    })
  ];
}
