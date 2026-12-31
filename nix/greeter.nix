# The login screen, with the real greetd and PAM.
#     nix build .#checks.x86_64-linux.greeter -L
{ testers, modules }:
testers.runNixOSTest {
  name = "oblong-greeter";

  nodes.machine =
    { pkgs, ... }:
    {
      imports = modules;
      programs.uwc.enable = true;
      programs.oblong = {
        enable = true;
        greeter.enable = true;
        greeter.config = "lock { size 100; }";
      };
      users.users = {
        alice = {
          isNormalUser = true;
          password = "secret";
        };
        bob = {
          isNormalUser = true;
          password = "hidden";
        };
      };
      environment.systemPackages = [ pkgs.jq ];
      virtualisation = {
        memorySize = 2048;
        qemu.options = [ "-vga none -device virtio-gpu-pci" ];
      };
    };

  testScript = builtins.readFile ./machine.py + ''
    screen = "pgrep -u greeter -f 'greet --screen'"

    def shown():
        """The login screen has the keyboard."""
        machine.wait_until_succeeds(screen, timeout=120)
        machine.wait_until_succeeds("journalctl -b -t oblong-greeter | grep -q .", timeout=60)
        machine.sleep(8) # (It is drawn, which nothing tells.)

    # The font that alice chose for herself, before she ever logged in.
    machine.succeed("""su - alice -c 'mkdir -p ~/.config/oblong && echo "font \\"DejaVu Serif\\" size=19" > ~/.config/oblong/config.kdl'""")

    shown()
    machine.screenshot("greeter")
    machine.send_chars("wrong\n", delay=0.1)
    machine.wait_until_succeeds("journalctl -b | grep -i 'authentication failure.*alice'", timeout=30)
    machine.sleep(3) # (PAM waits a moment before it says no.)
    machine.screenshot("wrong")
    machine.succeed(screen)
    machine.fail("test -e /run/user/1000/uwc-wayland-1.sock")

    # (More than once: a computer that is busy with other things makes two letters of one.)
    for _ in range(3):
        machine.send_chars("secret\n", delay=0.1)
        if machine.execute("timeout 40 sh -c 'until test -e /run/user/1000/uwc-wayland-1.sock; do sleep 1; done'")[0] == 0:
            break
    else:
        raise Exception("alice cannot log in")
    machine.wait_until_fails(screen, timeout=30)
    oblong('.panels | any(.panel == "bar" and .contents[0].text == "1")', 120)
    machine.succeed("tr '\\0' '\\n' < /proc/$(pgrep -u alice -f -- '--backend udev' | head -1)/environ | grep -x XDG_CURRENT_DESKTOP=uwc")
    machine.succeed("grep -x alice /var/lib/oblong-greeter/last && grep -x uwc.desktop /var/lib/oblong-greeter/last")
    machine.screenshot("session")
    # It is written down for the login screen.
    machine.wait_until_succeeds("grep -x 19 /var/lib/oblong-looks/alice", timeout=60)
    machine.succeed("grep -x 'DejaVu Serif' /var/lib/oblong-looks/alice")

    # Logging out is the login screen again, and bob can be next.
    machine.succeed(alice("uwc msg quit"))
    machine.wait_until_fails("pgrep -u alice -f -- '--backend udev'", timeout=60)
    shown()
    machine.screenshot("with-her-font")
    machine.send_key("down")
    machine.send_chars("hidden\n", delay=0.1)
    machine.wait_until_succeeds("pgrep -u bob -f -- '--backend udev'", timeout=60)
    machine.succeed("grep -x bob /var/lib/oblong-greeter/last")

    # The computer can be turned off from there.
    machine.succeed("su - bob -c 'XDG_RUNTIME_DIR=/run/user/$(id -u bob) uwc msg quit'")
    shown()
    machine.send_key("f12")
    machine.wait_for_shutdown()
  '';
}
