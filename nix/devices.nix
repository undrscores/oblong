# A virtual machine with radios that only pretend: NetworkManager with an access point to connect to, BlueZ with something
# to pair with, and a real program in the tray.
#     nix build .#checks.x86_64-linux.devices -L
{ testers, modules }:
testers.runNixOSTest {
  name = "oblong-devices";

  nodes.machine =
    { lib, pkgs, ... }:
    let
      # Of a school: who signs, and the server that has the names and passwords.
      school = pkgs.runCommand "school" { nativeBuildInputs = [ pkgs.openssl ]; } ''
        mkdir $out && cd $out
        openssl req -x509 -newkey rsa:2048 -nodes -days 36500 -keyout ca.key -out ca.pem -subj "/CN=School CA"
        openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr -subj "/CN=radius.school.example"
        echo "subjectAltName=DNS:radius.school.example" > names
        openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 36500 -extfile names -out server.pem
        echo '"ann@school.example" PEAP' > users
        echo '"ann@school.example" MSCHAPV2 "correct horse" [2]' >> users
      '';
    in
    {
      imports = modules ++ [ ./machine.nix ];
      boot.kernelModules = [
        "mac80211_hwsim"
        "hci_vhci"
      ];
      boot.extraModprobeConfig = "options mac80211_hwsim radios=4";
      networking = {
        firewall.enable = false;
        # (nixpkgs turns it off in virtual machines, as if there never were radios.)
        wireless.enable = lib.mkOverride 5 true;
        networkmanager = {
          enable = true;
          unmanaged = map (i: "interface-name:${i}") [
            "eth*"
            "wlan1"
            "wlan2"
            "wlan3"
          ];
        };
        interfaces.wlan1.ipv4.addresses = [
          {
            address = "10.9.1.1";
            prefixLength = 24;
          }
        ];
      };
      services.hostapd = {
        enable = true;
        radios.wlan1.networks.wlan1 = {
          ssid = "Home";
          authentication = {
            mode = "wpa2-sha1";
            wpaPassword = "correct horse";
          };
        };
        radios.wlan2.networks.wlan2 = {
          ssid = "Without address";
          # (It is there, and does not say its name.)
          ignoreBroadcastSsid = "empty";
          authentication = {
            mode = "wpa3-sae";
            saePasswords = [ { password = "battery staple"; } ];
          };
        };
      };
      services.hostapd.radios.wlan3.networks.wlan3 = {
        ssid = "School";
        authentication.mode = "none";
        settings = {
          wpa = 2;
          wpa_key_mgmt = "WPA-EAP";
          rsn_pairwise = "CCMP";
          ieee8021x = true;
          eap_server = true;
          eap_user_file = "${school}/users";
          ca_cert = "${school}/ca.pem";
          server_cert = "${school}/server.pem";
          private_key = "${school}/server.key";
        };
      };
      security.pki.certificateFiles = [ "${school}/ca.pem" ];
      services.dnsmasq = {
        enable = true;
        settings = {
          port = 0;
          interface = "wlan1";
          bind-dynamic = true;
          dhcp-range = "10.9.1.10,10.9.1.100";
        };
      };
      hardware.bluetooth.enable = true;
      environment.systemPackages = [ pkgs.networkmanagerapplet ];
      # Looking for networks takes longer than a list stays without use.
      programs.oblong.config = ''lists { timeout "10m"; }'';
      # Two controllers of a computer that has none.
      systemd.services.btvirt = {
        wantedBy = [ "multi-user.target" ];
        after = [ "systemd-modules-load.service" ];
        serviceConfig.ExecStart = "${
          pkgs.bluez.overrideAttrs (o: {
            pname = "bluez-with-btvirt";
            configureFlags = o.configureFlags ++ [ "--enable-testing" ];
            doCheck = false;
            postInstall = o.postInstall + "install -Dm755 emulator/btvirt -t $out/bin";
          })
        }/bin/btvirt -l2";
      };
    };

  testScript = builtins.readFile ./machine.py + ''
    import json
    import time

    def rows():
        found = json.loads(machine.succeed(alice("oblong state")))["list"]
        names = [(r or {}).get("text") or "" for r in found["rows"]]
        return names, found["at"]

    def choose(text):
        """The row with this text. Rows come and go meanwhile, and a key can take many seconds to arrive."""
        there = 0
        for _ in range(200):
            names, at = rows()
            if text in names and at is not None and names[at] == text:
                there += 1
                if there == 3:
                    return
            elif text in names:
                there = 0
                machine.send_key("down" if at is None or at < names.index(text) else "up")
                for _ in range(30):
                    if rows()[1] != at:
                        break
                    time.sleep(0.3)
            time.sleep(0.3)
        raise Exception("not chosen: " + text)

    def answer(text):
        """An answer. The keyboard of the machine loses keys when it is slow, and they come fast."""
        oblong(".list.letters == 0")
        for i, letter in enumerate(text):
            machine.send_chars(letter)
            oblong(f".list.letters == {i + 1}")
        machine.send_key("ret")

    def row(text, what, timeout=60):
        oblong(f'.list.rows | any(.text == "{text}" and {what})', timeout)

    machine.wait_for_file("/run/user/1000/uwc-wayland-1.sock")
    machine.wait_for_unit("hostapd")
    # (Not connected, and there is no cable: the bar says so.)
    bar = '.panels[] | select(.panel == "bar") | .contents | any(.text == "%s")'
    oblong(bar % "offline", 120)
    machine.succeed(alice("oblong network"))
    choose("Home")
    machine.send_key("ret")
    answer("wrong horse")
    oblong('.list.note == "Home: it did not connect: is the password right?" and .list.letters == 0', 90)
    machine.screenshot("wrong")
    assert "Home" not in machine.succeed("nmcli -g NAME connection show")
    answer("correct horse")
    row("Home", ".on")
    oblong(bar % "Home")
    machine.succeed("nmcli -g GENERAL.STATE device show wlan0 | grep -w 100")
    # (She may not save it for everybody, and was not asked for her password either.)
    machine.succeed("nmcli -g connection.permissions connection show Home | grep alice")
    # It is known, but its password is another one now: only that is asked for, and the rest of how it is set up stays.
    machine.succeed("nmcli connection modify Home ipv4.dns-search her.example wifi-sec.psk 'an old horse'")
    machine.succeed("nmcli connection down Home")
    row("Home", ".on == false")
    choose("Home")
    machine.send_key("ret")
    oblong('.list.note == "Home: it did not connect: is the password right?" and .list.letters == 0', 90)
    answer("correct horse")
    row("Home", ".on")
    machine.succeed("nmcli -g ipv4.dns-search connection show Home | grep her.example")
    choose("Hidden network")
    machine.send_key("ret")
    answer("Without address")
    # (It has answered: that it wants the newer way with passwords is known from there.)
    oblong('.list.letters == 0 and (.list.rows | any(.text == "Without address"))', 120)
    answer("battery staple")
    oblong('.list.note == "Without address: it lets you in, but gives no address"', 120)
    machine.screenshot("network")
    # One that is known asks for nothing.
    choose("Home")
    machine.send_key("ret")
    row("Home", ".on")
    machine.send_key("ret")
    row("Home", ".on == false")
    # (The list may still be changing.)
    choose("Home")
    machine.send_key("delete")
    row("Home", '(.right | test("known") | not)')
    # A school: a name too, and its server has to be the right one.
    choose("School")
    machine.send_key("ret")
    oblong('.list.title == "School"')
    answer("ann@school.example")
    oblong('.list.rows | any(.right == "ann@school.example")')
    answer("correct horse")
    choose("Name of the server")
    machine.send_key("ret")
    oblong(".list.letters == 14")
    machine.send_key("ctrl-u")
    answer("other.example")
    choose("Connect")
    machine.send_key("ret")
    wrong = "School: it did not connect: are the name, the password and its server right?"
    oblong(f'.list.title == "School" and .list.note == "{wrong}"', 120)
    machine.screenshot("school")
    choose("Name of the server")
    machine.send_key("ret")
    oblong(".list.letters == 13")
    machine.send_key("ctrl-u")
    answer("school.example")
    choose("Connect")
    machine.send_key("ret")
    oblong('.list.note == "School: it lets you in, but gives no address"', 120)
    machine.succeed("nmcli -g 802-1x.identity connection show School | grep ann@school.example")
    choose("Wi-Fi")
    machine.send_key("ret")
    row("Wi-Fi", ".on == false")
    machine.succeed("nmcli radio wifi | grep disabled")
    machine.send_key("ret")
    row("Wi-Fi", ".on")
    machine.send_key("esc")
    oblong(".list == null")

    # A real program in the tray, and its menu.
    machine.succeed(alice("sh -c \"nm-applet --indicator > applet.log 2>&1 &\""))
    machine.succeed(alice("oblong tray"))
    oblong(".list.rows | length == 1")
    machine.send_key("right")
    oblong(".list.rows | length > 3")
    machine.sleep(1)
    machine.screenshot("tray")
    print(machine.succeed(alice("oblong state") + " | jq -c '.panels[] | select(.panel == \"bar\") | .contents'"))
    print(machine.succeed(alice("oblong state") + " | jq -c .list"))
    machine.send_key("esc")
    machine.succeed("pkill -f nm-applet")
    machine.succeed(alice("oblong tray"))
    oblong(".list.rows == []")

    # Bluetooth: the other controller is the other device.
    machine.succeed(alice("oblong bluetooth"))
    print(machine.succeed("bluetoothctl list"))
    oblong(".list.title == \"Bluetooth\"")
    machine.screenshot("bluetooth")
    # (It may say which uwc it found, and nothing else.)
    journal = machine.succeed(alice("journalctl --user -u oblong -o cat --no-pager"))
    said = [line for line in journal.splitlines() if line.startswith("oblong:")]
    assert all(line.startswith("oblong: uwc ") for line in said), journal
  '';
}
