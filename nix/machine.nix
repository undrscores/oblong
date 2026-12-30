# What the tests' machines have in common: alice logs in to uwc by herself, and oblong starts.
{ pkgs, ... }:
{
  programs.uwc.enable = true;
  programs.oblong.enable = true;
  programs.oblong.theme = true;
  users.users.alice = {
    isNormalUser = true;
    extraGroups = [ "wheel" ];
    password = "secret";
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
  # (The list of the keys shows by itself the first time, and takes the keyboard.)
  systemd.tmpfiles.settings.keys-shown =
    let
      mine = {
        user = "alice";
        group = "users";
      };
    in
    {
      "/home/alice/.local".d = mine;
      "/home/alice/.local/state".d = mine;
      "/home/alice/.local/state/oblong".d = mine;
      "/home/alice/.local/state/oblong/keys-shown".f = mine;
    };
  environment.systemPackages = [ pkgs.jq ];
  virtualisation = {
    memorySize = 2048;
    qemu.options = [ "-vga none -device virtio-gpu-pci" ];
  };
}
