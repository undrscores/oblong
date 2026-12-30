# What the tests' machines have in common: alice logs in to uwc by herself, and oblong starts.
{ lib, pkgs, ... }:
{
  programs.uwc.enable = true;
  programs.oblong.enable = true;
  users.users.alice = {
    isNormalUser = true;
    extraGroups = [ "wheel" ];
    password = "secret";
  };
  systemd.tmpfiles.settings.alice =
    let
      mine.user = "alice";
    in
    {
      "/home/alice/.config".d = mine;
      "/home/alice/.config/uwc".d = mine;
      "/home/alice/.config/uwc/config.kdl".f = mine // {
        argument =
          lib.concatMapStringsSep "\n" (f: ''include "/run/current-system/sw/share/oblong/${f}.kdl"'')
            [
              "binds"
              "theme"
            ];
      };
    };
  services.displayManager = {
    defaultSession = "uwc";
    autoLogin = {
      enable = true;
      user = "alice";
    };
    sddm = {
      enable = true;
      wayland.enable = true;
    };
  };
  environment.systemPackages = [ pkgs.jq ];
  virtualisation = {
    memorySize = 2048;
    qemu.options = [ "-vga none -device virtio-gpu-pci" ];
  };
}
