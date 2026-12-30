def alice(command):
    return f"su - alice -c 'XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-1 {command}'"


def oblong(what, timeout=60):
    try:
        machine.wait_until_succeeds(alice("oblong state") + f" | jq -e '{what}'", timeout=timeout)
    except Exception:
        print("oblong says:", machine.execute(alice("oblong state"))[1])
        print(machine.execute(alice("journalctl --user -u oblong -o cat --no-pager"))[1])
        raise


