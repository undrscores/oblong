def alice(command):
    return f"su - alice -c 'XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-1 {command}'"


def oblong(what, timeout=60):
    machine.wait_until_succeeds(alice("oblong state") + f" | jq -e '{what}'", timeout=timeout)


