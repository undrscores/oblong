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
  environment.systemPackages = [ pkgs.jq ];
  virtualisation = {
    memorySize = 2048;
    qemu.options = [ "-vga none -device virtio-gpu-pci" ];
  };
}
