# A virtual machine with NixOS, uwc and oblong, which somebody logs in to.
#     nix build .#checks.x86_64-linux.session -L
{
  testers,
  modules,
  share,
}:
testers.runNixOSTest {
  name = "oblong";

  nodes.machine =
    { lib, pkgs, ... }:
    {
      imports = modules ++ [ ./machine.nix ];
      programs.oblong.config = "bar { height 30; }";
      # What `nixos-rebuild switch` does with a session that runs.
      specialisation.other.configuration = {
        programs.oblong.config = lib.mkForce "bar { height 36; }";
        programs.uwc.config = "options { border-width 5; }";
      };
      security.polkit.enablePkexecWrapper = true; # for the test's program that asks for rights
      services.pipewire = {
        enable = true;
        pulse.enable = true;
      };
      # It says that it sleeps, and is awake again.
      systemd.services.systemd-suspend.serviceConfig.ExecStart = [
        ""
        "${pkgs.coreutils}/bin/true"
      ];
      environment.systemPackages = [
        pkgs.grim
        (pkgs.writeShellScriptBin "ask-for-rights" ''
          cd
          pkexec id -u > who.new
          echo $? >> who.new
          mv who.new who
        '')
        pkgs.libnotify
        (pkgs.writers.writePython3Bin "share" {
          libraries = [ pkgs.python3Packages.jeepney ];
          doCheck = false;
        } (builtins.readFile share))
      ];
    };

  testScript = builtins.readFile ./machine.py + ''
    # It starts with uwc: the bar is there.
    machine.wait_for_file("/run/user/1000/uwc-wayland-1.sock")
    machine.wait_until_succeeds(alice("uwc msg state") + " | jq -e '.config_error == null'", timeout=60)
    oblong('.config_error == null and (.panels | any(.panel == "bar" and .contents[0].text == "1"))', 120)

    # uwc's own keys are still there.
    machine.succeed(alice("uwc msg binds") + " | grep -q close-window")
    # And windows are rectangles.
    machine.succeed(alice("uwc msg get corner-radius") + " | grep -w 0")

    # The config of the system, and another one.
    height = lambda px: oblong(f'.config_error == null and (.panels | any(.panel == "bar" and .height == {px}))')
    height(30)
    pid = lambda: machine.succeed(alice("systemctl --user show -P MainPID oblong"))
    was = pid()
    print(machine.succeed("/run/current-system/specialisation/other/bin/switch-to-configuration test 2>&1"))
    height(36)
    machine.wait_until_succeeds(alice("uwc msg get border-width") + " | jq -e '.value == 5'", timeout=30)
    assert was == pid(), "it was started again"

    # A real keyboard: its keys work, and Mod held is the bar.
    machine.send_key("meta_l-b")
    oblong(".panels == []")
    machine.send_monitor_command("sendkey meta_l 5000")
    oblong('.panels | any(.panel == "bar")')
    machine.sleep(1) # (The state is ahead of the screen.)
    machine.succeed(alice("grim -g \"400,5 1x1\" -t ppm bar.ppm") + " && tail -c 3 ~alice/bar.ppm | cmp - <(printf \"\\0\\0\\0\")")
    machine.screenshot("bar")
    oblong(".panels == []")
    machine.send_key("meta_l-shift-c")
    oblong('.panels | any(.panel == "canvas")')
    machine.sleep(1)
    machine.screenshot("canvas")
    machine.send_key("esc")
    oblong(".panels == []")

    # The sound of PipeWire (which makes silent speakers when there are none), with the keys of a keyboard.
    oblong(".levels.output.volume != null")
    machine.succeed(alice("oblong volume 30"))
    oblong(".levels.output.volume == 30")
    machine.send_key("volumeup")
    oblong('.levels.output.volume == 35 and (.panels | any(.panel == "level" and .level.text == "35%"))')
    machine.succeed(alice("wpctl get-volume @DEFAULT_AUDIO_SINK@") + " | grep -q 0.35")
    machine.send_key("audiomute")
    oblong(".levels.output.muted")
    machine.send_key("meta_l-shift-a")
    oblong('.panels | any(.panel == "controls" and .rows[0].label == "Volume")')
    machine.send_key("esc")
    # The monitor's own brightness: this one has none, but oblong may ask.
    machine.succeed(alice("sh -c \"for f in /dev/i2c-*; do test -w \$f || exit 1; done\""))
    assert "no access" not in machine.fail(alice("oblong brightness 50") + " 2>&1")

    # A notification, over the session's own bus.
    machine.succeed(alice("notify-send -u critical Hello 'from a program'"))
    oblong('(.panels | any(.panel == "notes")) and (.notifications | any(.summary == "Hello" and .showing))')
    machine.sleep(1)
    machine.screenshot("notification")
    machine.send_key("meta_l-i")
    oblong('.panels | any(.panel == "inbox")')
    machine.send_key("delete")
    oblong(".notifications == []")
    machine.send_key("esc")
    oblong('.panels | all(.panel != "inbox")')

    # The lock screen: only the password opens it, whoever asked for it.
    screen = "pgrep -f 'lock --[s]creen'" # (not the shell that runs this)
    def unlock():
        machine.wait_until_succeeds(screen, timeout=30)
        machine.sleep(1)
        machine.send_chars("secret\n", delay=0.1)
        machine.wait_until_fails(screen, timeout=30)
        machine.succeed(alice("uwc msg action focus-next-window"))
    machine.send_key("meta_l-esc")
    machine.wait_until_succeeds(screen, timeout=30)
    machine.sleep(1)
    machine.fail(alice("uwc msg action focus-next-window"))
    machine.send_chars("wrong\n", delay=0.1)
    machine.sleep(5)
    machine.screenshot("lock")
    machine.succeed(screen)
    # Whoever would start another one after a crash dies: a new one does that, and it too knows when it is over.
    machine.succeed("pkill -9 -f 'lock --[h]old'")
    machine.wait_until_succeeds("pgrep -f 'lock --[h]old --again'", timeout=30)
    unlock()
    machine.sleep(2)
    machine.fail(screen)
    machine.fail("pgrep -f 'lock --[h]old'")
    machine.succeed("loginctl lock-sessions")
    unlock()
    machine.succeed("systemd-inhibit --list | grep oblong")
    machine.succeed("systemctl suspend")
    unlock()
    machine.wait_until_succeeds("systemd-inhibit --list | grep oblong", timeout=30)

    # A program from the launcher: foot, which uwc's module installs.
    machine.send_key("meta_l-d")
    oblong('.panels | any(.panel == "launcher")')
    machine.sleep(1)
    machine.send_chars("foot", delay=0.1)
    oblong('.panels | any(.typed == "foot" and .chosen == "Foot")')
    machine.sleep(1)
    machine.screenshot("launcher")
    machine.send_key("ret")
    machine.wait_until_succeeds(alice("uwc msg state") + " | jq -e '.windows | any(.app_id == \"foot\")'", timeout=60)

    # Somebody in a call shares the screen, or a window of it: oblong asks which.
    def share(want):
        machine.succeed(alice("sh -c \"rm -f shared; share > shared.new 2>&1; mv shared.new shared\"") + " >&2 &")
        oblong('.list.title == "Share" and (.list.rows | any(.right == "monitor") and any(.right == "window"))', 60)
        machine.sleep(2)
        machine.screenshot("share")
        for k in want:
            machine.send_key(k)
        machine.wait_for_file("/home/alice/shared", timeout=30)
        said = machine.succeed("cat /home/alice/shared")
        print(said)
        return said
    assert '"source_type": ["u", 1]' in share(["ret"])
    assert '"source_type": ["u", 2]' in share(["up", "ret"])
    assert "refused" in share(["esc"])

    # A program that needs more rights: polkit asks, and what is typed is that user's password.
    def rights():
        oblong(".polkit")
        machine.succeed("rm -f /home/alice/who")
        machine.send_chars("ask-for-rights\n", delay=0.1) # in foot
        oblong('.password.message | test("run")')
        oblong('.panels | any(.panel == "password")')
        machine.sleep(1)
    rights()
    machine.send_chars("wrong\n", delay=0.1)
    oblong('.password.note == "wrong password"')
    machine.send_chars("sec", delay=0.1)
    oblong('.password.letters == 3')
    machine.screenshot("password")
    machine.send_chars("ret\n", delay=0.1)
    oblong('.password == null')
    machine.wait_until_succeeds("test \"$(cat /home/alice/who | xargs)\" = '0 0'", timeout=30)
    rights()
    machine.send_key("esc")
    oblong('.password == null')
    machine.wait_until_succeeds("test \"$(cat /home/alice/who | xargs)\" = 126", timeout=30)
    # polkit is started again: it still knows whom to ask.
    machine.succeed("systemctl restart polkit")
    machine.sleep(1)
    rights()
    machine.send_chars("secret\n", delay=0.1)
    machine.wait_until_succeeds("test \"$(cat /home/alice/who | xargs)\" = '0 0'", timeout=30)

    # A screenshot to draw on: teken gets it, and what it gives back is saved.
    teken = alice("uwc msg state") + " | jq -e '[.. | objects | select(.app_id? == \"teken\" and .focused and .width > 0)] | length > 0'"
    machine.succeed(alice("oblong screenshot screen edit"))
    machine.wait_until_succeeds(teken, timeout=60)
    machine.sleep(2)
    machine.screenshot("teken")
    machine.succeed("test -z \"$(find /home/alice/Pictures -name '*.png')\"")
    machine.send_key("ret")
    machine.wait_until_succeeds("test \"$(find /home/alice/Pictures -name 'Screenshot*.png' | wc -l)\" = 1", timeout=30)
    machine.wait_until_fails(teken, timeout=30)
    oblong('.panels | all(.panel != "message")')

    # It is a service that ends with uwc's session, and says nothing but what uwc it found.
    print(machine.succeed("ps -eo rss,comm | grep oblong"))
    machine.succeed(alice("systemctl --user restart oblong"))
    # (The bar was put away at the start: that stays so.)
    oblong(".polkit and .panels == []")
    machine.send_key("meta_l-b")
    oblong('.panels | any(.panel == "bar")')
    machine.succeed("pgrep foot") # what it started stays
    journal = machine.succeed(alice("journalctl --user -u oblong -o cat --no-pager"))
    print(journal)
    said = [line for line in journal.splitlines() if line.startswith("oblong:")]
    assert all(line.startswith("oblong: uwc ") for line in said), journal

    # The power menu: up from the first one is the last one.
    machine.send_key("meta_l-x")
    oblong('.power == "lock"')
    machine.sleep(1)
    machine.send_key("up")
    oblong('.power == "shut-down"')
    machine.screenshot("power")
    machine.send_key("ret")
    machine.wait_for_shutdown()
  '';
}
