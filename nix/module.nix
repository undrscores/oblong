# `programs.oblong.enable = true;` on NixOS: oblong in every uwc session.
# `oblong` is this repository and `teken` that of teken, as flake inputs or from `builtins.fetchGit`.
oblong: teken:
{
  config,
  options,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.oblong;
  login = cfg.greeter;
  # With a mistake in it there is no new system, instead of one that says so at the login.
  checked =
    name: text:
    pkgs.writeTextFile {
      inherit name text;
      checkPhase = "${lib.getExe cfg.package} -t -c $target";
    };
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

    config = lib.mkOption {
      type = lib.types.lines;
      default = "";
      example = ''
        font "Inter" size=14
        bar { position "bottom"; }
      '';
      description = ''
        The config for everybody, the login screen too, as in {file}`~/.config/oblong/config.kdl`, which goes over it. A
        mistake in it stops the build. An oblong that runs has the new one at once.
      '';
    };

    keys = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Whether uwc has the keys of oblong ({file}`share/oblong/binds.kdl`): those in your own config go over them. Needs
        uwc's module.
      '';
    };

    theme = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Whether the canvas and the windows of uwc look like oblong ({file}`share/oblong/theme.kdl`).";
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

  options.programs.oblong.textReader = lib.mkOption {
    type = lib.types.nullOr lib.types.package;
    default = pkgs.tesseract.override {
      enableLanguages = [
        "eng"
        "nld"
        "deu"
        "fra"
        "spa"
      ];
    };
    defaultText = lib.literalMD "tesseract with English, Dutch, German, French and Spanish";
    example = lib.literalExpression "pkgs.tesseract.override { enableLanguages = [ \"eng\" \"ita\" ]; }";
    description = "What reads the text for `oblong screenshot text`, or null for nothing.";
  };

  options.programs.oblong.drawer = lib.mkOption {
    type = lib.types.nullOr lib.types.package;
    # (What builds it is not in an older nixpkgs. Then oblong draws itself.)
    default =
      if lib.versionAtLeast pkgs.zig.version "0.17" then
        pkgs.callPackage "${teken}/nix/package.nix" { commit = teken.shortRev or null; }
      else
        null;
    defaultText = lib.literalMD "teken, if your nixpkgs has Zig 0.17";
    description = ''
      What draws on a screenshot for `oblong screenshot edit`, or null for oblong itself. With `programs.teken.enable`
      it is that one.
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
      description = ''
        What is different there from {option}`programs.oblong.config`. (It cannot read what is in your home.)
      '';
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
    (lib.mkIf (cfg.config != "") {
      environment.etc."xdg/oblong/config.kdl".source = checked "oblong-config.kdl" cfg.config;
    })
    # (Its module may not be there, or be one from before it had this.)
    (lib.optionalAttrs (options ? programs.uwc.config) {
      programs.uwc.config = lib.mkIf cfg.enable (
        lib.mkBefore (
          lib.concatMapStrings (name: "include \"${cfg.package}/share/oblong/${name}.kdl\"\n") (
            lib.optional cfg.keys "binds" ++ lib.optional cfg.theme "theme"
          )
        )
      );
    })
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
        "oblong/greeter.kdl".source = checked "oblong-greeter.kdl" login.config;
        "oblong/greeter-uwc.kdl".text = login.uwcConfig;
      };
      # Who logged in last.
      systemd.tmpfiles.settings.oblong-greeter."/var/lib/oblong-greeter".d = {
        user = "greeter";
        group = "greeter";
        mode = "0700";
      };
      # The font of each user, for the login screen: theirs to write, in a file of their own.
      systemd.tmpfiles.settings.oblong-looks."/var/lib/oblong-looks".d = {
        user = "root";
        group = "root";
        mode = "1777";
      };
      assertions = [
        {
          assertion = config.programs.uwc.enable or false;
          message = "programs.oblong.greeter needs programs.uwc.enable: uwc shows it.";
        }
      ];
    })
    (lib.mkIf cfg.enable {
      environment.systemPackages = 
        [ cfg.package ]
        ++ lib.optional (cfg.recorder != null) cfg.recorder
        ++ lib.optional (cfg.textReader != null) cfg.textReader
        # (Its module may not be there.)
        ++ lib.optional (cfg.drawer != null && !(config.programs.teken.enable or false)) cfg.drawer;
      hardware.i2c.enable = lib.mkIf cfg.monitorBrightness (lib.mkDefault true);
      # What a program may see of the screen is asked in a list of oblong. (Without it the portal looks for a menu
      # program, and refuses when it finds none.)
      xdg.portal.wlr.settings.screencast = {
        chooser_type = lib.mkDefault "dmenu";
        chooser_cmd = lib.mkDefault "${lib.getExe cfg.package} share";
      };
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
