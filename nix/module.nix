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

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];
    hardware.i2c.enable = lib.mkIf cfg.monitorBrightness (lib.mkDefault true);
    # The lock screen asks PAM whether a password is right.
    security.pam.services.oblong = { };
    environment.pathsToLink = [ "/share/oblong" ]; # binds.kdl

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
  };
}
