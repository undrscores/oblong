#!/usr/bin/env python3
"""oblong in a real uwc: uwc runs as a window in Xvfb with software OpenGL, xdotool moves the pointer, and the checks
read px from the screen and the state of both programs.

    cargo build && python3 tests/run.py [SECTION...]

Needs Xvfb, xdotool, python3-pil, fontconfig, for `controls` pulseaudio and pactl, for `notes` dbus-daemon, gdbus and
notify-send, and a uwc: UWC=PATH, or `uwc` in the PATH. Sections have an X screen, a uwc and temporary directories of
their own, and run at the same time. Never sleep for something to happen: `check` polls.
"""
import atexit, json, os, re, shutil, socket, struct, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
OBLONG = os.environ.get("OBLONG", HERE + "/../target/debug/oblong")
UWC = os.environ.get("UWC") or shutil.which("uwc") or sys.exit("no uwc: set UWC=PATH")
TIMEOUT = 15
W, H = 1280, 800   # what uwc makes its window
SUPER, ESC, K2 = 125, 1, 3   # evdev codes
BLACK, ACCENT, LINE, URGENT = (0, 0, 0), (0x00, 0x55, 0x77), (0x2c, 0x2c, 0x2c), (0xb0, 0x3a, 0x3a)

DIR = env = ipc = lines = None
started, failed = [], 0


def poll(fn, want=None):
    end = time.monotonic() + TIMEOUT
    while True:
        got = fn()
        if (got == want if want is not None else got) or time.monotonic() > end:
            return got
        time.sleep(0.03)


def check(what, fn, want=True):
    """Whether `fn()` becomes `want`."""
    global failed
    got = poll(fn, want)
    failed += got != want
    print(f"  {'ok  ' if got == want else 'FAIL'} {what}" + ("" if got == want else f": {got!r}, not {want!r}"), flush=True)


def stays(what, fn, want, seconds=0.5):
    """Whether it is that, and still is after a moment."""
    time.sleep(seconds)
    check(what, fn, want)


def spawn(args, **kw):
    p = subprocess.Popen(args, **{"env": env, "stdout": log, "stderr": log, **kw})
    started.append(p)
    return p


def clean():
    for p in reversed(started):
        p.kill()
        p.wait()
    if failed:
        print(open(DIR + "/log").read()[-3000:])
    shutil.rmtree(DIR, ignore_errors=True)


def start(config="", before=lambda: None):
    """An X screen, uwc in it, and oblong."""
    global DIR, env, log
    DIR = tempfile.mkdtemp(prefix="oblong-test-")
    log = open(DIR + "/log", "a")
    atexit.register(clean)
    for d in ("run", "config/oblong", "state", "cache"):
        os.makedirs(f"{DIR}/{d}", 0o700)
    r, w = os.pipe()
    env = dict(os.environ)
    spawn(["Xvfb", "-displayfd", str(w), "-screen", "0", f"{W}x{H}x24", "-fbdir", DIR], pass_fds=[w])
    os.close(w)
    display = os.fdopen(r).readline().strip() or sys.exit("Xvfb did not start")
    env.update(DISPLAY=":" + display, XDG_RUNTIME_DIR=DIR + "/run", XDG_STATE_HOME=DIR + "/state", HOME=DIR, LC_ALL="C.UTF-8",
               RUST_LOG="error", XDG_CACHE_HOME=DIR + "/cache", XDG_CONFIG_HOME=DIR + "/config", LIBGL_ALWAYS_SOFTWARE="1",
               UWC_DEBUG_INPUT="1", LP_NUM_THREADS="1", TZ="UTC")
    # (Never the bus of whoever runs this: oblong would take their notifications.)
    env.update(DBUS_SESSION_BUS_ADDRESS=f"unix:path={DIR}/no-bus", DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={DIR}/no-bus")
    env.pop("WAYLAND_DISPLAY", None)
    write("uwc.kdl", "options { open-ms 0; view-ms 0; root-color \"#406040\"; }\n")
    spawn([UWC, "-c", DIR + "/uwc.kdl"])
    connect()
    poll(lambda: px(640, 400) == (0x40, 0x60, 0x40))
    if config is not None:
        write("config/oblong/config.kdl", config)
    before()
    # (Without Xvfb's display, which a session does not have: a program has uwc's or none.)
    spawn([OBLONG], env={k: v for k, v in env.items() if k != "DISPLAY"})
    poll(lambda: oblong("state").returncode == 0) or sys.exit("oblong did not start\n" + open(DIR + "/log").read())


def connect():
    """To the uwc that has just been started."""
    global ipc, lines
    find = lambda: next((f for f in os.listdir(DIR + "/run") if f.startswith("uwc-") and f.endswith(".sock")), None)
    name = poll(find) or sys.exit("uwc did not start\n" + open(DIR + "/log").read())
    env.update(UWC_SOCKET=f"{DIR}/run/{name}", WAYLAND_DISPLAY=name[4:-5])
    ipc = socket.socket(socket.AF_UNIX)
    ipc.settimeout(TIMEOUT)
    poll(lambda: ipc.connect_ex(env["UWC_SOCKET"]) == 0)
    lines = ipc.makefile()


def write(name, text):
    with open(f"{DIR}/{name}", "w") as f:
        f.write(text)


def uwc(command):
    ipc.sendall(command.encode() + b"\n")
    return json.loads(lines.readline())


def oblong(*args):
    return subprocess.run([OBLONG, *args], env=env, capture_output=True, text=True, timeout=TIMEOUT)


def panels(kind=None):
    all = json.loads(oblong("state").stdout)["panels"]
    return [p for p in all if kind in (None, p["panel"])]


def bar():
    """The texts in the bar, or None when there is none."""
    b = panels("bar")
    return [c["text"] for c in b[0]["contents"]] if b else None


def cell(text):
    """The middle of what shows this in the bar."""
    c = next(c for c in panels("bar")[0]["contents"] if text in c["text"])
    return c["x"] + c["width"] / 2


def shot():
    with open(DIR + "/Xvfb_screen0", "rb") as f:
        data = f.read()
    h = struct.unpack(">25I", data[:100])
    return Image.frombytes("RGB", (h[4], h[5]), data[h[0] + 12 * h[19]:], "raw", "BGRX", h[12])


def px(x, y):
    return shot().getpixel((int(x), int(y)))


def move(x, y):
    subprocess.run(["xdotool", "mousemove", str(int(x)), str(int(y))], env=env, check=True)
    at = lambda: (c := uwc("state")["cursor"], (c["x"], c["y"]))[1]
    poll(at, (int(x), int(y)))


def click(x, y, button=1):
    move(x, y)
    subprocess.run(["xdotool", "click", str(button)], env=env, check=True)


def key(code, down):
    uwc(f"key {'down' if down else 'up'} {code}")


def window(title, x, y, w, h):
    """A window of uwc's test program, or of foot: whatever there is."""
    paint = os.path.join(os.path.dirname(UWC), "examples/paint")
    if not os.path.exists(paint):
        paint = os.path.join(os.path.dirname(UWC), "../debug/examples/paint")
    spawn([paint, title, str(w), str(h), "884422"])
    find = lambda: next((v["id"] for v in uwc("state")["windows"] if v["title"] == title), None)
    i = poll(find) or sys.exit(f"no window {title}")
    uwc(f"move {i} {x} {y}")
    return i


def tags():
    return [t["n"] for t in uwc("state")["monitors"][0]["tags"] if t["active"]]


def picture(name):
    if os.environ.get("PICTURES"):
        time.sleep(0.4)
        shot().save(f"{os.environ['PICTURES']}/{name}.png")


# ---- the sections -----------------------------------------------------------------------------------------------------


def shows():
    """The bar as it comes, and one that hides: hold Mod, the edge, another tag."""
    start()
    check("it is there", lambda: len(panels("bar")), 1)
    check("windows are beside it", lambda: uwc("state")["monitors"][0]["work_area"]["height"], H - 28)
    oblong("bar")
    move(640, 400)
    window("One", 100, 100, 300, 200)
    check("no config is needed: nothing is wrong", lambda: json.loads(oblong("state").stdout)["config_error"], None)
    stays("nothing is on the screen", panels, [])
    check("and the background is", lambda: px(640, 5), (0x40, 0x60, 0x40))
    key(SUPER, True)
    check("Mod held: the bar", lambda: (bar() or [None])[0], "1")
    check("black", lambda: px(400, 5), BLACK)
    check("with a line under it", lambda: px(400, 27), LINE)
    check("the tag in uwc's color", lambda: px(8, 5), ACCENT)
    check("the title", lambda: bar()[1], "One")
    check("windows stay where they are", lambda: uwc("state")["monitors"][0]["work_area"]["height"], H)
    picture("bar")
    key(SUPER, False)
    check("let go: gone", panels, [])
    check("from the screen too", lambda: px(400, 5), (0x40, 0x60, 0x40))
    key(SUPER, True), key(SUPER, False)
    stays("a tap of Mod does nothing", panels, [], 0.3)
    move(700, 0)
    check("the pointer at the edge: the bar", lambda: len(panels("bar")), 1)
    move(700, 14)
    stays("it stays while the pointer is on it", lambda: len(panels("bar")), 1, 0.8)
    move(700, 300)
    check("and goes after it", panels, [])
    uwc("view 3")
    check("another tag: the bar", lambda: "3" in (bar() or []), True)
    check("which goes again", panels, [])
    key(SUPER, True)
    check("Mod once more", lambda: len(panels("bar")), 1)
    oblong("bar")
    key(SUPER, False)
    stays("`oblong bar` while it shows: it stays", lambda: len(panels("bar")), 1)
    check("and windows are beside it again", lambda: uwc("state")["monitors"][0]["work_area"]["height"], H - 28)


def clicks():
    """What a click in the bar does, also with Mod down."""
    start('bar { right "me" "zoom"; custom "me" { run "echo hello; echo no"; click "touch $HOME/clicked"; scroll-up "echo >> $HOME/up"; } }')
    move(640, 400)
    window("One", 100, 100, 300, 200)
    uwc("view 2")
    window("Two", 100, 100, 300, 200)
    oblong("bar", "show")
    check("both tags", lambda: bar()[:2], ["1", "2"])
    check("what a command prints", lambda: "hello" in bar(), True)
    click(cell("1"), 14)
    check("a click on a tag shows it", tags, [1])
    click(cell("2"), 14, 3)
    check("a right click shows it too", tags, [1, 2])
    uwc("view 1")
    key(SUPER, True)
    click(cell("2"), 14)
    key(SUPER, False)
    check("a click with Mod down is for the bar", tags, [2])
    click(cell("hello"), 14)
    check("a command of your own", lambda: os.path.exists(DIR + "/clicked"))
    click(cell("hello"), 14, 4)
    # (xdotool's click can be two steps in X.)
    check("a step of the wheel is a command", lambda: os.path.exists(DIR + "/up") and os.path.getsize(DIR + "/up") in (1, 2))
    uwc("zoom 0.5")
    check("the zoom", lambda: "50%" in bar(), True)
    move(cell("50%"), 14)
    check("what the pointer is on is lighter", lambda: px(cell("50%") - 20, 5), LINE)
    click(cell("50%"), 14, 3)
    check("a right click on it: 100%", lambda: uwc("state")["monitors"][0]["viewport"]["zoom"], 1.0)


def canvas():
    """The map: click, drag, keys, and that it goes away."""
    start('canvas timeout="3s"; bar { show "tag-switch"; }')
    move(20, 780)
    a = window("Alpha", 100, 100, 500, 300)
    window("Beta", 1500, 300, 500, 300)
    uwc("view 2"), window("Gamma", 0, 0, 500, 300), uwc("view 1")
    uwc(f"focus {a}"), uwc("panto 0 0")
    view = lambda: (v := uwc("state")["monitors"][0]["viewport"], (v["x"], v["y"]))[1]
    check("at the origin", view, (0, 0))
    check("the bar of the tag switch has gone", lambda: panels("bar"), [])
    check("it answers", lambda: oblong("canvas").returncode, 0)
    check("the map", lambda: [(p["width"], p["height"]) for p in panels("canvas")], [(720, 440)])
    check("black", lambda: px(290, 200), BLACK)
    check("it has the keyboard", lambda: uwc("state")["keyboard_focus"], {"layer": "oblong-canvas"})
    picture("canvas")
    # Where Beta is on it: the canvas from 0,0 to 2000,800, with a tenth more, in 696 x 332.
    k = 696 / 2200
    x, y = 640 + (1750 - 1000) * k, 180 + 12 + 332 / 2 + (450 - 400) * k
    click(x, y)
    check("a click on a window goes there", lambda: next(w["focused"] for w in uwc("state")["windows"] if w["title"] == "Beta"))
    check("and the map is gone", panels, [])
    check("the window has the keyboard", lambda: "window" in uwc("state")["keyboard_focus"])
    uwc(f"focus {a}"), uwc("panto 0 0"), oblong("canvas")
    check("again", lambda: len(panels("canvas")), 1)
    check("drawn", lambda: px(290, 200), BLACK)
    move(640, 420)
    subprocess.run(["xdotool", "mousedown", "1"], env=env)
    move(700, 420)
    move(760, 440)
    subprocess.run(["xdotool", "mouseup", "1"], env=env)
    check("a drag moves the view", lambda: view()[0] > 300)
    was, now = None, view()
    while was != now:   # until the last of the drag has arrived
        time.sleep(0.3)
        was, now = now, view()
    middle = lambda: (v := uwc("state")["monitors"][0]["viewport"], round(v["x"] + W / 2 / v["zoom"], -1))[1]
    was = middle()
    click(760, 440, 5)
    check("the wheel zooms out", lambda: uwc("state")["monitors"][0]["viewport"]["zoom"] < 0.95)
    check("about the middle of the screen", middle, was)
    key(ESC, True), key(ESC, False)
    check("Escape puts it away", panels, [])
    oblong("canvas")
    check("and once more", lambda: uwc("state")["keyboard_focus"], {"layer": "oblong-canvas"})
    key(K2, True), key(K2, False)
    check("a digit shows a tag", tags, [2])
    move(20, 780)
    check("it goes by itself", lambda: panels("canvas"), [])


def launcher():
    """Typing, choosing, starting; the most used first."""
    entry = lambda name, more: f"[Desktop Entry]\nType=Application\nName={name}\n{more}\n"
    def files():
        os.makedirs(DIR + "/data/applications")
        out = 'sh -c "echo $DISPLAY $PWD > $HOME/%s"'
        write("data/applications/one.desktop", entry("Alpha Editor", "GenericName=Text Editor\nExec=" + out.replace("%s", "alpha")))
        write("data/applications/two.desktop", entry("Beta Browser", "Path=/usr\nExec=" + out.replace("%s", "beta")))
        write("data/applications/three.desktop", entry("Gamma", "Exec=/no/such/program"))
        write("data/applications/four.desktop", entry("Delta", "Terminal=true\nExec=delta %U"))
        write("data/applications/five.desktop", entry("Hidden", "NoDisplay=true\nExec=x"))
        write("term", '#!/bin/sh\necho "$@" > $HOME/term.out\n')
        os.chmod(DIR + "/term", 0o755)
        env.update(XDG_DATA_HOME=DIR + "/data", XDG_DATA_DIRS=DIR + "/none")
    start('launcher { terminal "sh ' + "term" + '"; lines 3; }', before=files)
    l = lambda: (panels("launcher") or [{}])[0]
    ready = lambda: check("it has the keyboard", lambda: uwc("state")["keyboard_focus"], {"layer": "oblong-launcher"})
    def typed(text):
        subprocess.run(["xdotool", "type", text], env=env, check=True)
    def press(name):
        subprocess.run(["xdotool", "key", name], env=env, check=True)
    move(W / 2, H / 2)   # on the list, where it must not be in the way of the keys
    subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    oblong("launcher")
    ready()
    check("the applications", lambda: l().get("applications"), ["Alpha Editor", "Beta Browser", "Delta"])
    picture("launcher")
    check("the first is chosen", lambda: px(W / 2 - 250, H / 2 - 52 + 26 + 13 + 3), ACCENT)
    typed("brow")
    check("typed: found", lambda: (l().get("typed"), l().get("applications")), ("brow", ["Beta Browser"]))
    press("Return")
    check("started where it wants to be, with X11's display", lambda: open(DIR + "/beta").read().split() if os.path.exists(DIR + "/beta") else None,
          [uwc("state")["x11_display"], "/usr"] if uwc("state")["x11_display"] else ["/usr"])
    check("and the launcher is gone", lambda: panels("launcher"), [])
    oblong("launcher")
    ready()
    check("what was used comes first", lambda: l().get("applications"), ["Beta Browser", "Alpha Editor", "Delta"])
    press("Down"), press("Down")
    check("down", lambda: l().get("chosen"), "Delta")
    typed("xy"), press("ctrl+u"), typed("delta"), press("Return")
    check("one for a terminal", lambda: os.path.exists(DIR + "/term.out") and open(DIR + "/term.out").read(), "delta\n")
    oblong("launcher")
    ready()
    typed("gamma"), press("Return")
    check("one that is not there: a message", lambda: len(panels("message")), 1)
    oblong("launcher")
    ready()
    check("a list", lambda: len(l().get("applications", [])), 3)
    click(W / 2, H / 2 - 52 + 26 + 3 + 26 + 13)
    check("a click starts the second", lambda: panels("launcher"), [])
    oblong("launcher")
    ready()
    press("Escape")
    check("Escape", lambda: panels("launcher"), [])
    oblong("launcher"), oblong("launcher")
    stays("the key again puts it away", lambda: panels("launcher"), [])
    check("only its own file was written", lambda: os.listdir(DIR + "/state/oblong"), ["launched"])


def pactl(*args):
    return subprocess.run(["pactl", *args], env=env, capture_output=True, text=True, timeout=TIMEOUT).stdout


def levels():
    return json.loads(oblong("state").stdout)["levels"]


def controls():
    """Volume, speakers and a microphone in a real PulseAudio: keys, sliders, and what others change. (PipeWire is in
    nix/test.nix.)"""
    def server():
        env.pop("PULSE_SERVER", None)
        env.update(DBUS_SESSION_BUS_ADDRESS="disabled:")
        spawn(["pulseaudio", "-n", "--daemonize=no", "--exit-idle-time=-1", "--use-pid-file=no", "-L", "module-native-protocol-unix",
               *(a for n in ("One", "Two") for a in ("-L", f"module-null-sink sink_name={n} sink_properties=device.description={n}")),
               "-L", "module-null-source source_name=mic description=Mic"])
        poll(lambda: "Server Name" in pactl("info"))
        pactl("set-default-sink", "One"), pactl("set-default-source", "mic")
        check("the server", lambda: pactl("get-default-sink").strip(), "One")
    start("bar { right \"volume\"; }")
    check("without a sound server there is no volume", lambda: ("vol" in " ".join(bar()), levels()["output"]) == (False, None))
    check("and a command says so", lambda: "no sound server" in oblong("volume", "+5").stderr)
    server()
    pactl("set-sink-volume", "One", "40%")
    check("one that starts later is found", lambda: levels()["output"], {"volume": 40, "muted": False})
    check("in the bar", lambda: "vol 40%" in bar())
    server_says = lambda: re.findall(r"(\d+)%", pactl("get-sink-volume", "One"))[:2]
    oblong("volume", "+5")
    check("the slider", lambda: (panels("level") or [{}])[0].get("level", {}).get("text"), "45%")
    picture("level")
    check("the server has it", server_says, ["45", "45"])
    for _ in range(4):
        subprocess.Popen([OBLONG, "volume", "+5"], env=env)
    check("quickly after each other: all count", server_says, ["65", "65"])
    check("the slider goes away", lambda: panels("level"), [])
    oblong("volume", "300")
    check("not louder than 100%", server_says, ["100", "100"])
    pactl("set-sink-volume", "One", "30%")
    check("what another program changes", lambda: "vol 30%" in bar())
    click(cell("vol"), 14, 3)
    check("a right click: no sound", lambda: "yes" in pactl("get-sink-mute", "One"))
    check("in the bar", lambda: "muted" in bar())
    oblong("volume", "+5")
    check("louder is sound again", lambda: "no" in pactl("get-sink-mute", "One"))
    oblong("microphone", "mute")
    check("the microphone", lambda: "yes" in pactl("get-source-mute", "mic"))

    click(cell("vol"), 14)
    c = lambda: (panels("controls") or [{}])[0]
    row = lambda label: next((r for r in c().get("rows", []) if r["label"] == label), {})
    check("a click: the controls", lambda: [r["label"] for r in c().get("rows", [])], ["Volume", "One", "Two", "Microphone", "Night light"])
    check("which speakers", lambda: (row("One").get("on"), row("Two").get("on")), (True, False))
    picture("controls")
    p = c()
    left, top, high = (W - p["width"]) / 2, 28 + (H - 28 - p["height"]) / 2, (p["height"] - 12) / 5
    at = lambda i: top + 6 + (i + 0.5) * high
    end = left + p["width"] - 65
    move(left + 130, at(0))
    subprocess.run(["xdotool", "mousedown", "1"], env=env)
    move(end, at(0))
    check("pulling the slider", lambda: server_says()[0], "100")
    subprocess.run(["xdotool", "mouseup", "1"], env=env)
    move(left + 200, at(0))
    stays("let go: it stays", lambda: server_says()[0], "100")
    click(left + 200, at(2))
    check("a click on other speakers", lambda: pactl("get-default-sink").strip(), "Two")
    check("and the panel knows", lambda: row("Two").get("on"))
    focus = lambda: subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    focus()
    for k in ("Up", "Up", "Left"):
        subprocess.run(["xdotool", "key", k], env=env)
    check("keys", lambda: row("Volume").get("text"), "95%")
    subprocess.run(["xdotool", "key", "Escape"], env=env)
    check("Escape", lambda: panels("controls"), [])
    started[-1].kill()
    check("the server ends: no volume", lambda: levels()["output"] is None)


def notes():
    """Notifications of real programs over a real D-Bus: they show, go, wait in the list, and answer."""
    def bus():
        out = open(DIR + "/bus", "w")
        spawn(["dbus-daemon", "--session", "--nofork", "--print-address", f"--address=unix:path={DIR}/run/bus"], stdout=out)
        env.update(DBUS_SESSION_BUS_ADDRESS=f"unix:path={DIR}/run/bus")
        poll(lambda: os.path.exists(DIR + "/run/bus"))
    start('notifications { timeout "3s"; urgent-timeout "5s"; }', before=bus)
    log_ = open(DIR + "/signals", "w")
    owned = lambda: "true" in subprocess.run(["gdbus", "call", "--session", "-d", "org.freedesktop.DBus", "-o", "/", "-m",
        "org.freedesktop.DBus.NameHasOwner", "org.freedesktop.Notifications"], env=env, capture_output=True, text=True).stdout
    check("the service", owned)
    spawn(["gdbus", "monitor", "--session", "-d", "org.freedesktop.Notifications"], stdout=log_)
    signals = lambda: open(DIR + "/signals").read()
    check("somebody listens", lambda: "is owned by" in signals())
    def send(*args):
        return subprocess.run(["notify-send", "-p", *args], env=env, capture_output=True, text=True, timeout=TIMEOUT).stdout.strip()
    all_ = lambda: json.loads(oblong("state").stdout)["notifications"]
    summaries = lambda showing=True: [n["summary"] for n in all_() if n["showing"] == showing]
    pop = lambda: (panels("notes") or [{}])[0]
    window("Mail", 100, 200, 300, 200)
    window("Other", 500, 300, 300, 200)
    app = next(w for w in uwc("state")["windows"] if w["title"] == "Mail")["app_id"]
    move(300, 700)

    one = send("-a", "Mail", "Hello <b>you</b>", "A text that is &lt;long&gt;, " + "word " * 60)
    check("one shows", lambda: (pop().get("width"), summaries()), (400, ["Hello you"]))
    height = pop()["height"]
    check("its text has several lines, and no more than six", lambda: 80 < height < 160)
    send("-h", "int:value:40", "-h", "string:x-canonical-private-synchronous:x", "Copying")
    check("two", lambda: summaries(), ["Copying", "Hello you"])
    check("below each other", lambda: pop()["height"] > height + 40)
    send("-u", "critical", "Battery", "Nearly empty")
    picture("notes")
    x = W - 10 - 200
    check("black, at the right", lambda: px(W - 12 - 3, 28 + 10 + 4), BLACK)
    send("-h", "int:value:70", "-h", "string:x-canonical-private-synchronous:x", "Copying more")
    check("one with the same tag takes its place", lambda: sorted(summaries()), ["Battery", "Copying more", "Hello you"])
    check("the older ones go, the urgent one stays longer", lambda: summaries(), ["Battery"])
    check("they are in the bar", lambda: "2 missed" in bar())
    check("in the end it goes as well", lambda: (panels("notes"), summaries(False)), ([], ["Copying more", "Battery", "Hello you"]))
    check("nobody was told that they are closed", lambda: f"NotificationClosed (uint32 {one}" not in signals())

    click(cell("missed"), 14)
    inbox = lambda: panels("inbox")
    check("a click: the list", lambda: len(inbox()), 1)
    picture("inbox")
    focus = lambda: subprocess.run("xdotool search --onlyvisible --name '' | tail -1 | xargs xdotool windowfocus --sync", shell=True, env=env)
    press = lambda *k: [subprocess.run(["xdotool", "key", n], env=env, check=True) for n in k]
    focus()
    press("Down", "Down", "Delete")
    check("a key removes the last", lambda: summaries(False), ["Copying more", "Battery"])
    check("its program is told", lambda: f"NotificationClosed (uint32 {one}, uint32 2)" in signals())
    press("d")
    check("do not disturb", lambda: json.loads(oblong("state").stdout)["quiet"])
    press("c")
    check("all gone, and the list too", lambda: (all_(), inbox()), ([], []))
    send("Not now")
    check("quiet: straight to the list", lambda: (summaries(False), "quiet, 1 missed" in bar(), panels("notes")), (["Not now"], True, []))
    send("-u", "critical", "Now")
    check("an urgent one shows", lambda: summaries(), ["Now"])
    oblong("dismiss")
    check("seen", lambda: (summaries(), summaries(False)), ([], ["Not now"]))
    oblong("quiet", "off")

    p = subprocess.Popen(["notify-send", "-w", "-A", "default=Open", "-A", "later=Later", "-t", "0", "Meeting", "now"], env=env,
                         stdout=subprocess.PIPE, text=True)
    started.append(p)
    check("one with buttons", lambda: summaries(), ["Meeting"])
    picture("buttons")
    h = pop()["height"]
    click(W - 10 - 400 + 30, 28 + 10 + h - 20)
    check("a click on a button", lambda: p.poll() is not None and p.stdout.read(), "later\n")
    check("with a token for the focus", lambda: "ActivationToken" in signals())
    check("and it is gone", lambda: panels("notes"), [])

    focused = lambda: next((w["title"] for w in uwc("state")["windows"] if w["focused"]), None)
    uwc("close " + str(next(w["id"] for w in uwc("state")["windows"] if w["title"] == "Other")))
    check("one window", lambda: len(uwc("state")["windows"]), 1)
    uwc("view 2")
    check("on another tag", lambda: (tags(), focused()), ([2], None))
    send("-h", "string:desktop-entry:" + app, "Mail for you")
    check("it shows", lambda: summaries(), ["Mail for you"])
    on_it = lambda: uwc("state")["cursor"].get("under") == "layer:oblong-notifications"
    move(x, 28 + 10 + 10)
    check("the pointer is on it", on_it)
    click(x, 28 + 10 + 10)
    check("a click goes to its window", lambda: (tags(), focused(), all_()[0]["summary"], panels("notes")), ([1], "Mail", "Not now", []))
    # (uwc has put its pointer on the window; the one of X is where it was.)
    move(300, 700)
    move(x, 28 + 10 + 10)
    send("Stay")
    check("the pointer is on it", on_it)
    pid = next(p.pid for p in started if p.args == [OBLONG])
    ticks = lambda: sum(map(int, open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[11:13]))
    was = ticks()
    stays("the pointer on it: it stays", lambda: summaries(), ["Stay"], 4)
    check("and costs next to nothing", lambda: ticks() - was < 40)
    click(x, 28 + 10 + 10, 3)
    check("a right click: gone", lambda: "Stay" not in str(all_()))
    move(300, 700)
    send("-e", "Passing")
    check("one that is not worth keeping", lambda: "Passing" in str(all_()))
    check("is not kept", lambda: "Passing" not in str(all_()))


def lockers(how="--screen"):
    """The processes of this section's lock screen."""
    found = []
    for p in filter(str.isdigit, os.listdir("/proc")):
        try:
            words = open(f"/proc/{p}/cmdline").read().split("\0")
        except OSError:
            continue
        if how in words and any(DIR in w for w in words):
            found.append(int(p))
    return found


def seen(color, box=None):
    """How many px of the screen have about this color."""
    im = shot() if box is None else shot().crop(box)
    return sum(n for n, c in im.getcolors(1 << 24) if all(abs(a - b) < 40 for a, b in zip(c, color)))


def lock():
    """The lock screen: nothing shows through it, a wrong password is wrong, and a crash does not open it. (The right
    password is typed in nix/test.nix: this must not ask for yours.)"""
    start('lock { screen-off "never"; }')
    window("Secret", 100, 100, 300, 200)
    paint = (0x88, 0x44, 0x22)
    check("a window", lambda: seen(paint) > 20000)
    again = lambda: subprocess.run([OBLONG, "-c", DIR + "/config/oblong/config.kdl", "lock"], env=env, capture_output=True, text=True, timeout=TIMEOUT)
    r = again()
    check("locked", lambda: (r.returncode, r.stderr), (0, ""))
    check("the window is gone", lambda: seen(paint), 0)
    check("a dim clock", lambda: seen((0x70, 0x70, 0x70)) > 100)
    picture("lock")
    check("and little else: this is what OLED likes", lambda: seen(BLACK) > W * H * 0.97)
    one = lockers()
    check("one lock screen", lambda: len(one), 1)
    check("locked already", lambda: (again().returncode, lockers()), (0, one))
    def tap(*codes):
        for c in codes:
            key(c, True)
            key(c, False)
    light = lambda: seen((0xc8, 0xc8, 0xc8))
    before = light()
    tap(30, 48, 46)
    check("three squares", lambda: light() > before + 100)
    picture("lock-typed")
    tap(14, 14, 14, 14)
    check("taken back", lambda: light() <= before + 20)
    tap(30, 48, 28)
    check("a wrong password", lambda: seen(URGENT) > 20)
    picture("lock-wrong")
    check("still locked", lambda: (lockers(), seen(paint)), (one, 0))
    os.kill(one[0], 9)
    check("it crashes: another one comes", lambda: len(new := lockers()) == 1 and new != one)
    check("with its clock", lambda: seen((0x70, 0x70, 0x70)) > 100)
    check("and shows nothing else", lambda: seen(paint), 0)
    tap(30)
    check("it takes the keyboard", lambda: light() > 20)
    started[1].kill()
    check("without uwc they end", lambda: lockers() + lockers("--hold"), [])


def idle():
    """Nobody is there: dim, lock, screen off."""
    start('idle { dim "2s"; lock "5s"; }; lock { screen-off "2s"; }')
    i = window("Film", 100, 100, 300, 200)
    grey = lambda: px(W - 60, H - 60)
    move(640, 700)
    bright = grey()
    check("something to see", lambda: bright != BLACK)
    check("dimmed", lambda: 0 < sum(grey()) < sum(bright) * 0.5)
    move(660, 700)
    check("someone is there", grey, bright)
    uwc(f"fullscreen {i}")
    move(640, 700)
    stays("not while a film fills the screen", lambda: (panels("dim"), lockers()), ([], []), 3)
    uwc(f"unfullscreen {i}")
    check("then it is locked", lambda: len(lockers()), 1)
    lit = lambda: uwc("state")["monitors"][0]["powered"]
    check("the screen goes off", lambda: not lit())
    move(700, 720)
    check("and comes back, locked", lambda: (lit(), len(lockers())), (True, 1))


def power():
    """The power menu. (That it turns the computer off, and polkit's questions: nix/test.nix.)"""
    start('power { show "lock" "Mine" "log-out"; custom "Mine" { run "touch $HOME/mine"; }; timeout "4s"; }')
    menu = lambda: json.loads(oblong("state").stdout)["power"]
    press = lambda c: (key(c, True), key(c, False))
    up, down, enter = 103, 108, 28
    oblong("power")
    check("it opens at the harmless one", menu, "lock")
    check("in the middle", lambda: seen((0x2c, 0x2c, 0x2c), (W // 2 - 99, H // 2 - 80, W // 2 + 99, H // 2 + 80)) > 3000)
    picture("power")
    press(down)
    check("arrows", menu, "Mine")
    press(ESC)
    check("Escape", lambda: (menu(), panels("power")), (None, []))
    oblong("power")
    check("again", menu, "lock")
    oblong("power")
    check("the same command closes it", lambda: menu() is None)
    oblong("power")
    check("not used", menu, "lock")
    check("it goes away", lambda: menu() is None)
    oblong("power")
    check("and once more", menu, "lock")
    check("it takes the keyboard", lambda: (press(down), menu())[1] == "Mine")
    press(enter)
    check("your own", lambda: os.path.exists(DIR + "/mine") and menu() is None)
    oblong("power")
    check("with the pointer", lambda: len(panels("power")), 1)
    # (Where the pointer happens to be when it opens chooses nothing: it has to move on it.)
    move(W // 2, H // 2)
    move(W // 2, H // 2 + 34)
    check("what is under it", menu, "log-out")
    click(W // 2, H // 2 + 34)
    check("log out: uwc ends", lambda: started[1].poll() is not None)
    write("config/oblong/config.kdl", 'power { show "sleep"; }')
    r = subprocess.run([OBLONG], env=env, capture_output=True, text=True, timeout=TIMEOUT)
    check("without uwc there is no oblong", lambda: r.returncode != 0)


def light():
    """HDR, its brightness and the night light, in a uwc without a screen: only that one can do these here."""
    start(None)
    [p.kill() for p in started[1:]], [p.wait() for p in started[1:]]
    for f in os.listdir(DIR + "/run"):
        os.remove(f"{DIR}/run/{f}")
    write("config/oblong/config.kdl", "night { temperature 3000; }")
    spawn([UWC, "--headless", "1000x600", "-c", DIR + "/uwc.kdl"])
    connect()
    spawn([OBLONG])
    check("it runs", lambda: oblong("state").returncode, 0)
    monitor = lambda: uwc("state")["monitors"][0]
    check("a monitor without HDR and without a bus", lambda: "brightness" not in oblong("brightness", "+5").stderr
          and "does not know" in oblong("brightness", "+5").stderr)
    oblong("hdr")
    check("HDR on", lambda: (monitor()["hdr"] or {}).get("white"), 203)
    poll(lambda: oblong("brightness", "75").returncode, 0)
    check("brightness is that of white", lambda: monitor()["hdr"]["white"], 300)
    for _ in range(3):
        subprocess.Popen([OBLONG, "brightness", "-5"], env=env)
    check("and darker", lambda: monitor()["hdr"]["white"], 240)
    check("shown in nits", lambda: (panels("level") or [{}])[0].get("level", {}).get("text"), "240 nits")
    oblong("brightness", "0")
    check("never black", lambda: monitor()["hdr"]["white"], 40)
    oblong("controls")
    labels = lambda: [(r["label"], r.get("on")) for r in (panels("controls") or [{}])[0].get("rows", [])]
    check("the controls", labels, [("Brightness", None), ("HDR", True), ("Night light", False)])
    oblong("hdr", "off")
    check("HDR off", lambda: monitor()["hdr"] is None)

    blue = lambda: (monitor()["white_point"] or [1, 1, 1])[2]
    check("day", blue, 1)
    oblong("night")
    check("night: less blue", lambda: 0.3 < blue() < 0.7)
    check("the switch", labels, [("HDR", False), ("Night light", True)])
    was = blue()
    oblong("set", "night { temperature 5000; }")
    check("another temperature", lambda: blue() > was + 0.1)
    oblong("night", "off")
    check("day again", blue, 1)
    now = int(uwc_time())
    clock = lambda t: f'"{t // 3600 % 24}:{t // 60 % 60:02}"'
    oblong("set", f"night {{ schedule {clock(now - 7200)} {clock(now + 7200)}; fade \"1s\"; }}")
    check("on a schedule", lambda: blue() < 0.9)
    oblong("night")
    check("off by hand all the same", blue, 1)
    oblong("night", "on")
    check("and on", lambda: blue() < 0.9)
    started[-1].kill()
    check("oblong ends: the colors are as they were", blue, 1)


def uwc_time():
    """Seconds of the day, as oblong's clock has it (TZ is UTC here)."""
    return time.time() % 86400


def config():
    """Saving the config, mistakes in it, `set`."""
    start(None)
    move(640, 400)
    oblong("bar", "show")
    check("as it comes", lambda: panels("bar")[0]["height"], 28)
    write("config/oblong/config.kdl", 'bar { height 40; position "bottom"; }\ncolors background="#102030" accent="#ff0000"')
    check("saved: read", lambda: panels("bar")[0]["height"], 40)
    check("at the bottom, in its color", lambda: px(400, H - 5), (0x10, 0x20, 0x30))
    check("the accent", lambda: px(8, H - 5), (255, 0, 0))
    write("new.kdl", "bar { heigth 3; }")
    os.rename(DIR + "/new.kdl", DIR + "/config/oblong/config.kdl")
    check("a mistake (by an editor that renames)", lambda: json.loads(oblong("state").stdout)["config_error"],
          "config.kdl, line 1: `bar` has no option `heigth`")
    check("a message about it", lambda: len(panels("message")), 1)
    check("the rest stays", lambda: (panels("bar")[0]["height"], bar()[0]), (40, "config error"))
    picture("error")
    write("config/oblong/config.kdl", "")
    check("put right", lambda: (len(panels("message")), panels("bar")[0]["height"], "config error" in bar()), (0, 28, False))
    check("set", lambda: oblong("set", 'bar { height 50; }').returncode, 0)
    check("changes it", lambda: panels("bar")[0]["height"], 50)
    r = oblong("set", "bar height=x")
    check("a wrong one says why", lambda: (r.returncode, "a number from 8 to 400" in r.stderr), (1, True))
    oblong("reload")
    check("reload forgets it", lambda: panels("bar")[0]["height"], 28)
    uwc('set focus-color "#00ff00"'), oblong("reload")
    write("uwc.kdl", 'options { focus-color "#00ff00"; root-color "#406040"; }'), uwc("reload")
    check("uwc's color changes: the accent too", lambda: px(8, 5), (0, 255, 0))
    second = subprocess.run([OBLONG], env=env, capture_output=True, text=True, timeout=TIMEOUT)
    check("only one runs", lambda: (second.returncode, "runs already" in second.stderr), (1, True))


def scale():
    """A clock with seconds, and a scale that is not whole."""
    start('bar { clock format="%H:%M:%S"; }')
    move(640, 400)
    check("there from the start", lambda: len(panels("bar")), 1)
    clock = lambda: next(t for t in bar() if t.count(":") == 2)
    was = clock()
    check("the seconds go on", lambda: clock() != was)
    output = uwc("state")["monitors"][0]["name"]
    uwc(f"scale {output} 1.5")
    check("a scale of 1.5", lambda: panels("bar")[0]["scale"], 1.5)
    check("fills the width", lambda: (px(W - 3, 5), px(W - 3, 41), px(W - 3, 43)), (BLACK, LINE, (0x40, 0x60, 0x40)))
    picture("scale")


ALL = [shows, clicks, canvas, launcher, controls, light, notes, lock, idle, power, config, scale]


def one(name):
    p = subprocess.run([sys.executable, __file__, "--one", name], capture_output=True, text=True, timeout=150)
    print(f"{name}\n{p.stdout}{p.stderr}", flush=True)
    return p.returncode == 0


if sys.argv[1:2] == ["--one"]:
    globals()[sys.argv[2]]()
    sys.exit(failed > 0)
names = sys.argv[1:] or [s.__name__ for s in ALL]
with ThreadPoolExecutor(min(4, os.cpu_count() or 1)) as pool:
    good = list(pool.map(one, names))
print("ALL OK" if all(good) else "FAILED: " + " ".join(n for n, g in zip(names, good) if not g))
sys.exit(not all(good))
